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
/// Cache key → every decoded cover still shown somewhere.
type Alive = Rc<RefCell<HashMap<String, glib::WeakRef<gdk::Texture>>>>;

/// How many decoded covers to keep around. Covers on screen stay alive
/// through their widgets either way; this bounds what lingers after.
const KEEP: usize = 100;

/// The largest the playing song's cover is decoded (the full player draws
/// it at most ~360 px, so this is sharp even at twice the scale).
const NOW_PLAYING_PX: u32 = 768;

/// Cover art, decoded off the main thread and cached. Decoding a JPEG per
/// card on the main thread is what made pages stutter. Each cover is
/// decoded at the size it's drawn (in device pixels, in steps of 32), and
/// a cover still on screen anywhere is shared, never decoded twice.
pub struct Covers {
    dir: PathBuf,
    /// Cache key ("key" or "key@small") → (texture, last use).
    thumbs: Thumbs,
    alive: Alive,
    uses: Rc<Cell<u64>>,
    waiting: Rc<RefCell<HashMap<String, Vec<Waiter>>>>,
    requests: async_channel::Sender<(String, String, u32)>,
}

impl Covers {
    pub fn new(dir: PathBuf) -> Self {
        let (req_tx, req_rx) = async_channel::unbounded::<(String, String, u32)>();
        let (res_tx, res_rx) = async_channel::unbounded::<(String, Option<gdk::Texture>)>();
        for _ in 0..3 {
            let (rx, tx, dir) = (req_rx.clone(), res_tx.clone(), dir.clone());
            std::thread::spawn(move || {
                while let Ok((cache_key, key, px)) = rx.recv_blocking() {
                    let tex = decode(&dir, &key, px);
                    if tx.send_blocking((cache_key, tex)).is_err() {
                        break;
                    }
                }
            });
        }
        let thumbs: Thumbs = Rc::default();
        let alive: Alive = Rc::default();
        let uses = Rc::new(Cell::new(0u64));
        let waiting: Rc<RefCell<HashMap<String, Vec<Waiter>>>> = Rc::default();
        let (t, a, w, u) = (thumbs.clone(), alive.clone(), waiting.clone(), uses.clone());
        glib::spawn_future_local(async move {
            while let Ok((key, tex)) = res_rx.recv().await {
                u.set(u.get() + 1);
                if let Some(tex) = &tex {
                    let mut alive = a.borrow_mut();
                    // Forget covers no longer shown, now and then.
                    if alive.len() > 4 * KEEP && alive.len().is_power_of_two() {
                        alive.retain(|_, w| w.upgrade().is_some());
                    }
                    alive.insert(key.clone(), tex.downgrade());
                }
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
            alive,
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

    /// Look again for covers that weren't there: a scan may have made them.
    pub fn forget_missing(&self) {
        self.thumbs.borrow_mut().retain(|_, (tex, _)| tex.is_some());
    }

    fn lookup(&self, cache_key: &str) -> Option<Option<gdk::Texture>> {
        self.uses.set(self.uses.get() + 1);
        let mut cache = self.thumbs.borrow_mut();
        if let Some(entry) = cache.get_mut(cache_key) {
            entry.1 = self.uses.get();
            return Some(entry.0.clone());
        }
        // Gone from the cache but still shown somewhere: share that one.
        let tex = self.alive.borrow().get(cache_key)?.upgrade()?;
        cache.insert(cache_key.to_string(), (Some(tex.clone()), self.uses.get()));
        Some(Some(tex))
    }

    /// Already-decoded thumbnail, if any (never blocks).
    pub fn cached(&self, t: &Track, px: u32) -> Option<gdk::Texture> {
        self.lookup(&cache_key(t.cover_key.as_ref()?, px)).flatten()
    }

    /// Hand the thumbnail to `f` now if decoded, or as soon as it is.
    pub fn with_thumb(&self, t: &Track, px: u32, f: impl FnOnce(Option<&gdk::Texture>) + 'static) {
        match &t.cover_key {
            Some(key) => self.with_key(key, px, f),
            None => f(None),
        }
    }

    /// Like `with_thumb`, for a cover-cache key (online album/artist art).
    pub fn with_key(&self, key: &str, px: u32, f: impl FnOnce(Option<&gdk::Texture>) + 'static) {
        let ck = cache_key(key, px);
        if let Some(tex) = self.lookup(&ck) {
            return f(tex.as_ref());
        }
        let mut waiting = self.waiting.borrow_mut();
        let first = !waiting.contains_key(&ck);
        waiting.entry(ck.clone()).or_default().push(Box::new(f));
        if first {
            let _ = self.requests.send_blocking((ck, key.to_string(), px));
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
            // The file's own cover is often far bigger than it's ever
            // drawn (3000 px is 36 MB decoded): kept to at most 768 px.
            let embedded = lofty::read_from_path(&path).ok().and_then(|f| {
                let tag = f.primary_tag().or_else(|| f.first_tag())?;
                let pic = tag.pictures().first()?;
                let img = image::load_from_memory(pic.data()).ok()?;
                let img = if img.width().max(img.height()) > NOW_PLAYING_PX {
                    img.resize(
                        NOW_PLAYING_PX,
                        NOW_PLAYING_PX,
                        image::imageops::FilterType::CatmullRom,
                    )
                } else {
                    img
                };
                Some(rgb_texture(img.to_rgb8()))
            });
            let full = embedded.or_else(|| gdk::Texture::from_filename(big?).ok());
            let blur = small.and_then(|p| blurred(&p));
            let _ = tx.send_blocking((full, blur));
        });
        rx
    }
}

fn cache_key(key: &str, px: u32) -> String {
    format!("{key}@{px}")
}

/// The device pixels a cover drawn `size` px across needs on this screen,
/// rounded up to a step of 32 (so a few sizes share each decode).
pub fn cover_px(size: i32) -> u32 {
    let px = (size.max(1) as f64 * screen_scale()).ceil() as u32;
    px.div_ceil(32).saturating_mul(32).min(512)
}

/// The largest display scale among the monitors (fractional too).
fn screen_scale() -> f64 {
    thread_local! {
        static SCALE: Cell<f64> = const { Cell::new(0.0) };
    }
    SCALE.with(|s| {
        if s.get() == 0.0 {
            let scale = gdk::Display::default()
                .map(|d| {
                    let ms = d.monitors();
                    (0..ms.n_items())
                        .filter_map(|i| ms.item(i).and_downcast::<gdk::Monitor>())
                        .map(|m| m.scale())
                        .fold(1.0_f64, f64::max)
                })
                .unwrap_or(1.0);
            s.set(scale.clamp(1.0, 4.0));
        }
        s.get()
    })
}

/// Decode a cover at `px` device pixels (worker thread), from the
/// smallest cached image that's big enough. The 128 px image is made from
/// the 256 px one the first time it's needed, then kept on disk.
fn decode(dir: &std::path::Path, key: &str, px: u32) -> Option<gdk::Texture> {
    let card = dir.join(format!("{key}-256.jpg"));
    let source = if px <= 128 {
        let little = dir.join(format!("{key}-128.jpg"));
        if !little.exists()
            && let Ok(img) = image::open(&card)
        {
            let _ = img
                .resize(128, 128, image::imageops::FilterType::Triangle)
                .to_rgb8()
                .save(&little);
        }
        if little.exists() { little } else { card }
    } else if px <= 256 {
        card
    } else {
        let big = dir.join(format!("{key}-512.jpg"));
        if big.exists() { big } else { card }
    };
    let img = image::open(&source).ok()?;
    // Shrink to what's drawn unless it's already about that size.
    let img = if img.width() as f64 > px as f64 * 1.1 {
        img.resize(px, px, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    Some(rgb_texture(img.to_rgb8()))
}

/// A texture from RGB pixels (3 bytes each: no alpha to store).
fn rgb_texture(img: image::RgbImage) -> gdk::Texture {
    let (w, h) = img.dimensions();
    let bytes = glib::Bytes::from_owned(img.into_raw());
    gdk::MemoryTexture::new(
        w as i32,
        h as i32,
        gdk::MemoryFormat::R8g8b8,
        &bytes,
        w as usize * 3,
    )
    .upcast()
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
    /// The device pixels it's drawn at (see `cover_px`).
    px: u32,
    /// Bumped by each load, so a late cover for an earlier song (the
    /// widget was reused meanwhile) is dropped.
    ticket: Rc<Cell<u64>>,
    /// Set by `fade_changes`: the cover underneath and the fade.
    fader: Rc<RefCell<Option<Fader>>>,
}

/// A new cover fading in over the one before it (Motion: an
/// AdwTimedAnimation, so reduced motion makes it a plain swap).
struct Fader {
    under: gtk::Image,
    anim: adw::TimedAnimation,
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
            px: cover_px(size),
            ticket: Rc::default(),
            fader: Rc::default(),
        }
    }

    /// Cross-fade from one cover to the next (for the player bar, where
    /// the song changes; not for list rows, which are reused).
    pub fn fade_changes(&self) {
        use adw::prelude::*;
        if self.fader.borrow().is_some() {
            return;
        }
        self.frame.remove(&self.image);
        let under = gtk::Image::builder()
            .pixel_size(self.image.pixel_size())
            .build();
        let overlay = gtk::Overlay::builder().child(&under).build();
        overlay.add_overlay(&self.image);
        self.frame.append(&overlay);
        let target = adw::PropertyAnimationTarget::new(&self.image, "opacity");
        let anim = adw::TimedAnimation::new(&self.image, 0.0, 1.0, 250, target);
        anim.set_easing(adw::Easing::EaseOutCubic);
        let u = under.downgrade();
        anim.connect_done(move |_| {
            if let Some(u) = u.upgrade() {
                u.set_paintable(gdk::Paintable::NONE);
            }
        });
        self.fader.replace(Some(Fader { under, anim }));
    }

    /// Show the cover for a cache key once decoded.
    pub fn load_key(&self, ctx: &crate::app::Ctx, key: Option<&str>) {
        self.set(None);
        let Some(key) = key else { return };
        let later = self.later();
        ctx.covers.with_key(key, self.px, later);
    }

    /// Show a track's cover; it fades in once decoded.
    pub fn load(&self, ctx: &crate::app::Ctx, t: &Track) {
        if let Some(tex) = ctx.covers.cached(t, self.px) {
            self.ticket.set(self.ticket.get() + 1);
            return self.set(Some(&tex));
        }
        // Fading: the old cover stays until the new one is ready.
        if self.fader.borrow().is_none() {
            self.set(None);
        }
        let later = self.later();
        ctx.covers.with_thumb(t, self.px, later);
    }

    /// This cover later on, if it's still there and shows the same thing.
    pub fn still(&self) -> impl Fn() -> Option<CoverThumb> + 'static {
        let mine = self.ticket.get();
        let (frame, image, px, ticket, fader) = (
            self.frame.downgrade(),
            self.image.downgrade(),
            self.px,
            self.ticket.clone(),
            self.fader.clone(),
        );
        move || {
            if ticket.get() != mine {
                return None;
            }
            Some(CoverThumb {
                frame: frame.upgrade()?,
                image: image.upgrade()?,
                px,
                ticket: ticket.clone(),
                fader: fader.clone(),
            })
        }
    }

    /// Starts a new load: shows the cover when it arrives, unless another
    /// load started since.
    fn later(&self) -> impl FnOnce(Option<&gdk::Texture>) + 'static {
        let mine = self.ticket.get() + 1;
        self.ticket.set(mine);
        let (frame, image, px, ticket, fader) = (
            self.frame.downgrade(),
            self.image.downgrade(),
            self.px,
            self.ticket.clone(),
            self.fader.clone(),
        );
        move |tex| {
            if ticket.get() != mine {
                return;
            }
            if let (Some(frame), Some(image)) = (frame.upgrade(), image.upgrade()) {
                CoverThumb {
                    frame,
                    image,
                    px,
                    ticket,
                    fader,
                }
                .set(tex);
            }
        }
    }

    pub fn set(&self, tex: Option<&gdk::Texture>) {
        match tex {
            Some(t) => {
                if let Some(f) = self.fader.borrow().as_ref() {
                    use adw::prelude::*;
                    let old = self.image.paintable();
                    let new: gdk::Paintable = t.clone().upcast();
                    if let Some(old) = old.filter(|o| *o != new && self.image.is_mapped()) {
                        f.under.set_paintable(Some(&old));
                        self.image.set_opacity(0.0);
                        f.anim.reset();
                        f.anim.play();
                    }
                }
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

/// How long songs take together: "2 min 53 s", "38 min", "2 h 5 min".
pub fn fmt_length(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..60 => format!("{s} s"),
        60..600 if !s.is_multiple_of(60) => format!("{} min {} s", s / 60, s % 60),
        60..3600 => format!("{} min", s / 60),
        _ if (s % 3600) / 60 == 0 => format!("{} h", s / 3600),
        _ => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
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

/// Give memory Raag has freed back to the system. glibc keeps freed memory
/// for reuse, so after a big page is freed the app would otherwise stay as
/// large as it ever was. Called after freeing, a moment later (cheap: a
/// few milliseconds).
pub fn give_back_memory() {
    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> i32;
    }
    glib::timeout_add_local_once(std::time::Duration::from_millis(500), || {
        // SAFETY: glibc's malloc_trim takes a padding size and only
        // returns unused heap pages to the system.
        unsafe {
            malloc_trim(0);
        }
    });
}

/// Take everything out of a box.
pub fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

/// A card of rows.
pub fn boxed_list() -> gtk::ListBox {
    gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build()
}

/// Enter in `entry` presses `button`, as a dialog's default button would.
pub fn enter_presses(entry: &gtk::Entry, button: &gtk::Button) {
    let b = button.downgrade();
    entry.connect_activate(move |_| {
        if let Some(b) = b.upgrade().filter(|b| b.is_sensitive()) {
            b.emit_clicked();
        }
    });
}

/// A toast that can be undone. What Undo does is up to whoever shows it;
/// Ctrl+Z does the same (see `Ui::add_toast`).
pub fn undo_toast(title: &str) -> adw::Toast {
    adw::Toast::builder()
        .title(glib::markup_escape_text(title))
        .button_label("Undo")
        .timeout(5)
        .build()
}

/// Ask for one of the person's files, and read it. None when they didn't
/// choose any.
pub async fn pick_file(
    parent: Option<&gtk::Window>,
    title: &str,
    filter: &gtk::FileFilter,
) -> Option<Result<Vec<u8>, glib::Error>> {
    let filters = gtk::gio::ListStore::new::<gtk::FileFilter>();
    filters.append(filter);
    let chooser = gtk::FileDialog::builder()
        .title(title)
        .modal(true)
        .filters(&filters)
        .default_filter(filter)
        .build();
    let file = chooser.open_future(parent).await.ok()?;
    Some(
        file.load_bytes_future()
            .await
            .map(|(bytes, _)| bytes.to_vec()),
    )
}
