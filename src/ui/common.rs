//! Cover loading and small shared widgets.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib};
use lofty::prelude::*;

use crate::library::Track;

type Waiter = Box<dyn FnOnce(Option<&gdk::Texture>)>;
/// Cache key → (decoded cover, when it was last used).
type Thumbs = Rc<RefCell<HashMap<String, (Option<gdk::Texture>, u64)>>>;

/// How many decoded covers to keep around. Covers on screen stay alive
/// through their widgets either way; this bounds what lingers after.
const KEEP: usize = 100;

/// Cover art, decoded off the main thread and cached. Decoding a JPEG per
/// card on the main thread is what made pages stutter. Small covers (lists,
/// the sidebar, the bar) use 128 px images, a quarter of the memory of the
/// 256 px ones cards need.
pub struct Covers {
    dir: PathBuf,
    /// Cache key ("key" or "key@small") → (texture, last use).
    thumbs: Thumbs,
    uses: Rc<Cell<u64>>,
    waiting: Rc<RefCell<HashMap<String, Vec<Waiter>>>>,
    requests: async_channel::Sender<(String, String, bool)>,
}

impl Covers {
    pub fn new(dir: PathBuf) -> Self {
        let (req_tx, req_rx) = async_channel::unbounded::<(String, String, bool)>();
        let (res_tx, res_rx) = async_channel::unbounded::<(String, Option<gdk::Texture>)>();
        for _ in 0..3 {
            let (rx, tx, dir) = (req_rx.clone(), res_tx.clone(), dir.clone());
            std::thread::spawn(move || {
                while let Ok((cache_key, key, small)) = rx.recv_blocking() {
                    let tex = decode(&dir, &key, small);
                    if tx.send_blocking((cache_key, tex)).is_err() {
                        break;
                    }
                }
            });
        }
        let thumbs: Thumbs = Rc::default();
        let uses = Rc::new(Cell::new(0u64));
        let waiting: Rc<RefCell<HashMap<String, Vec<Waiter>>>> = Rc::default();
        let (t, w, u) = (thumbs.clone(), waiting.clone(), uses.clone());
        glib::spawn_future_local(async move {
            while let Ok((key, tex)) = res_rx.recv().await {
                u.set(u.get() + 1);
                let mut cache = t.borrow_mut();
                cache.insert(key.clone(), (tex.clone(), u.get()));
                if cache.len() > KEEP {
                    // Forget the least recently used quarter.
                    let mut ages: Vec<(u64, String)> =
                        cache.iter().map(|(k, v)| (v.1, k.clone())).collect();
                    ages.sort_unstable();
                    for (_, k) in ages.into_iter().take(KEEP / 4) {
                        cache.remove(&k);
                    }
                }
                drop(cache);
                let waiters = w.borrow_mut().remove(&key).unwrap_or_default();
                for f in waiters {
                    f(tex.as_ref());
                }
            }
        });
        Covers {
            dir,
            thumbs,
            uses,
            waiting,
            requests: req_tx,
        }
    }

    pub fn path(&self, key: &str, size: u32) -> PathBuf {
        self.dir.join(format!("{key}-{size}.jpg"))
    }

    pub fn art_uri(&self, t: &Track) -> Option<String> {
        let key = t.cover_key.as_ref()?;
        glib::filename_to_uri(self.path(key, 512), None)
            .ok()
            .map(|u| u.to_string())
    }

    fn lookup(&self, cache_key: &str) -> Option<Option<gdk::Texture>> {
        let mut cache = self.thumbs.borrow_mut();
        let entry = cache.get_mut(cache_key)?;
        self.uses.set(self.uses.get() + 1);
        entry.1 = self.uses.get();
        Some(entry.0.clone())
    }

    /// Already-decoded thumbnail, if any (never blocks).
    pub fn cached(&self, t: &Track, small: bool) -> Option<gdk::Texture> {
        self.lookup(&cache_key(t.cover_key.as_ref()?, small))
            .flatten()
    }

    /// Hand the thumbnail to `f` now if decoded, or as soon as it is.
    pub fn with_thumb(
        &self,
        t: &Track,
        small: bool,
        f: impl FnOnce(Option<&gdk::Texture>) + 'static,
    ) {
        match &t.cover_key {
            Some(key) => self.with_key(key, small, f),
            None => f(None),
        }
    }

    /// Like `with_thumb`, for a cover-cache key (online album/artist art).
    pub fn with_key(
        &self,
        key: &str,
        small: bool,
        f: impl FnOnce(Option<&gdk::Texture>) + 'static,
    ) {
        let ck = cache_key(key, small);
        if let Some(tex) = self.lookup(&ck) {
            return f(tex.as_ref());
        }
        let mut waiting = self.waiting.borrow_mut();
        let first = !waiting.contains_key(&ck);
        waiting.entry(ck.clone()).or_default().push(Box::new(f));
        if first {
            let _ = self.requests.send_blocking((ck, key.to_string(), small));
        }
    }

    /// The big cover and the pre-blurred backdrop for a track, decoded on
    /// a worker thread: (full resolution, tiny blurred).
    pub fn now_playing(
        &self,
        t: &Track,
    ) -> async_channel::Receiver<(Option<gdk::Texture>, Option<gdk::Texture>)> {
        let (tx, rx) = async_channel::bounded(1);
        let path = t.path.clone();
        let key = t.cover_key.clone();
        let (big, small) = (
            key.as_ref().map(|k| self.path(k, 512)),
            key.as_ref().map(|k| self.path(k, 256)),
        );
        std::thread::spawn(move || {
            let embedded = lofty::read_from_path(&path).ok().and_then(|f| {
                let tag = f.primary_tag().or_else(|| f.first_tag())?;
                let pic = tag.pictures().first()?;
                gdk::Texture::from_bytes(&glib::Bytes::from(pic.data())).ok()
            });
            let full = embedded.or_else(|| gdk::Texture::from_filename(big?).ok());
            let blur = small.and_then(|p| blurred(&p));
            let _ = tx.send_blocking((full, blur));
        });
        rx
    }
}

fn cache_key(key: &str, small: bool) -> String {
    if small {
        format!("{key}@small")
    } else {
        key.to_string()
    }
}

/// Decode a cover (worker thread). The 128 px version is made from the
/// 256 px one the first time it's needed, then kept on disk.
fn decode(dir: &std::path::Path, key: &str, small: bool) -> Option<gdk::Texture> {
    let card = dir.join(format!("{key}-256.jpg"));
    if !small {
        return gdk::Texture::from_filename(card).ok();
    }
    let little = dir.join(format!("{key}-128.jpg"));
    if !little.exists()
        && let Ok(img) = image::open(&card)
    {
        let _ = img
            .resize(128, 128, image::imageops::FilterType::Triangle)
            .to_rgb8()
            .save(&little);
    }
    gdk::Texture::from_filename(&little)
        .or_else(|_| gdk::Texture::from_filename(&card))
        .ok()
}

/// A tiny pre-blurred version; scaled up it becomes a soft backdrop that
/// costs almost nothing to draw every frame.
fn blurred(path: &std::path::Path) -> Option<gdk::Texture> {
    let img = image::open(path).ok()?;
    let small = img.resize_exact(48, 48, image::imageops::FilterType::Triangle);
    let blurred = small.blur(4.0).to_rgba8();
    let (w, h) = blurred.dimensions();
    let bytes = glib::Bytes::from_owned(blurred.into_raw());
    Some(
        gdk::MemoryTexture::new(
            w as i32,
            h as i32,
            gdk::MemoryFormat::R8g8b8a8,
            &bytes,
            (w * 4) as usize,
        )
        .upcast(),
    )
}

/// Set a label's text only when it differs: an unchanged text still costs a
/// relayout, and positions update ten times a second.
pub fn set_text(l: &gtk::Label, text: &str) {
    if l.label() != text {
        l.set_label(text);
    }
}

/// A rounded square cover that can be updated later.
#[derive(Clone)]
pub struct CoverThumb {
    pub frame: gtk::Box,
    image: gtk::Image,
    small: bool,
    /// Bumped by each load, so a late cover for an earlier song (the
    /// widget was reused meanwhile) is dropped.
    ticket: Rc<Cell<u64>>,
}

impl CoverThumb {
    pub fn new(size: i32) -> Self {
        let frame = gtk::Box::builder()
            .css_classes(["cover"])
            .overflow(gtk::Overflow::Hidden)
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Center)
            .hexpand(false)
            .width_request(size)
            .height_request(size)
            .build();
        if size >= 120 {
            frame.add_css_class("big");
        }
        let image = gtk::Image::builder().pixel_size(size).build();
        frame.append(&image);
        CoverThumb {
            frame,
            image,
            small: size <= 64,
            ticket: Rc::default(),
        }
    }

    /// Show the cover for a cache key once decoded.
    pub fn load_key(&self, ctx: &crate::app::Ctx, key: Option<&str>) {
        self.set(None);
        let Some(key) = key else { return };
        let later = self.later();
        ctx.covers.with_key(key, self.small, later);
    }

    /// Show a track's cover; it fades in once decoded.
    pub fn load(&self, ctx: &crate::app::Ctx, t: &Track) {
        if let Some(tex) = ctx.covers.cached(t, self.small) {
            self.ticket.set(self.ticket.get() + 1);
            return self.set(Some(&tex));
        }
        self.set(None);
        let later = self.later();
        ctx.covers.with_thumb(t, self.small, later);
    }

    /// Starts a new load: shows the cover when it arrives, unless another
    /// load started since.
    fn later(&self) -> impl FnOnce(Option<&gdk::Texture>) + 'static {
        let mine = self.ticket.get() + 1;
        self.ticket.set(mine);
        let (frame, image, small, ticket) = (
            self.frame.downgrade(),
            self.image.downgrade(),
            self.small,
            self.ticket.clone(),
        );
        move |tex| {
            if ticket.get() != mine {
                return;
            }
            if let (Some(frame), Some(image)) = (frame.upgrade(), image.upgrade()) {
                CoverThumb {
                    frame,
                    image,
                    small,
                    ticket,
                }
                .set(tex);
            }
        }
    }

    pub fn set(&self, tex: Option<&gdk::Texture>) {
        match tex {
            Some(t) => {
                self.image.set_paintable(Some(t));
                self.frame.remove_css_class("empty");
            }
            None => {
                self.image.set_paintable(gdk::Paintable::NONE);
                self.frame.add_css_class("empty");
            }
        }
    }
}

pub fn fmt_time(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    for c in classes {
        l.add_css_class(c);
    }
    l
}
