//! Building blocks shared by every page: cards, track rows, hearts, the
//! little equalizer, mosaics and section headings.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use super::common::{CoverThumb, fmt_time, label, set_text};
use super::icons::{icon, set_icon};
use crate::app::Ctx;
use crate::library::{Album, Track};

pub fn icon_button(name: &str, size: i32, tip: &str, classes: &[&str]) -> gtk::Button {
    let b = gtk::Button::builder()
        .child(&icon(name, size))
        .tooltip_text(tip)
        .valign(gtk::Align::Center)
        .build();
    b.update_property(&[gtk::accessible::Property::Label(tip)]);
    for c in classes {
        b.add_css_class(c);
    }
    b
}

/// A button with an optional icon: "Play", "Shuffle Everything"…
pub fn pill(icon_name: Option<&str>, text: &str, suggested: bool) -> gtk::Button {
    let content = gtk::Box::builder()
        .spacing(8)
        .halign(gtk::Align::Center)
        .build();
    if let Some(i) = icon_name {
        content.append(&icon(i, 16));
    }
    content.append(&gtk::Label::new(Some(text)));
    // Ordinary buttons (Taara: .pill is only for a status page's button).
    let b = gtk::Button::builder()
        .child(&content)
        .valign(gtk::Align::Center)
        .build();
    // The padding GTK would give it without a child of its own.
    b.add_css_class(if icon_name.is_some() {
        "image-text-button"
    } else {
        "text-button"
    });
    if suggested {
        b.add_css_class("suggested-action");
    }
    b
}

/// A `pill` that shows only its icon on small windows (`wide_label`), or
/// only its icon on wide ones; its name moves to the tooltip.
pub fn squeeze(b: &gtk::Button, wide_label: bool) {
    let Some(l) = b
        .child()
        .and_then(|c| c.last_child())
        .and_downcast::<gtk::Label>()
    else {
        return;
    };
    let name = l.label().to_string();
    b.update_property(&[gtk::accessible::Property::Label(&name)]);
    on_width(b, move |b, wide| {
        let words = wide == wide_label;
        l.set_visible(words);
        if words {
            b.remove_css_class("circular");
            b.add_css_class("image-text-button");
            b.set_tooltip_text(None);
        } else {
            b.remove_css_class("image-text-button");
            b.add_css_class("circular");
            b.set_tooltip_text(Some(&name));
        }
    });
}

/// A heading above a list or a row of cards.
pub fn section_head(title: &str) -> gtk::Box {
    let bar = gtk::Box::builder()
        .spacing(8)
        .css_classes(["group-head"])
        .build();
    let h = label(title, &["section-title"]);
    h.set_hexpand(true);
    h.set_accessible_role(gtk::AccessibleRole::Heading);
    bar.append(&h);
    bar
}

pub use super::eq::{eq, set_eq_running};

/// What a play button plays: the songs, and where they came from.
type PlaySet = Rc<RefCell<(Rc<Vec<i64>>, String)>>;
/// Repaints a widget for (current song, playing).
type NowPaint = Rc<dyn Fn(Option<i64>, bool)>;

fn playing(ctx: &Ctx) -> bool {
    ctx.player.state() == crate::player::PlayState::Playing
}

/// `live_play_button` whose songs can change later (reused cards): change
/// the set, then call the painter.
fn play_button(
    ctx: &Rc<Ctx>,
    set: PlaySet,
    size: i32,
    classes: &[&str],
) -> (gtk::Button, NowPaint) {
    let b = icon_button(
        "play-filled",
        if size >= 56 { 20 } else { 16 },
        "Play",
        classes,
    );
    b.set_size_request(size, size);
    // On a cover: moving bars while it plays, and Pause under the pointer.
    let face = b.child().and_downcast::<gtk::Image>();
    let bars = classes.contains(&"hp").then(|| {
        let bars = eq();
        bars.set_halign(gtk::Align::Center);
        bars.set_valign(gtk::Align::Center);
        bars.set_can_target(false);
        let both = gtk::Overlay::new();
        b.set_child(gtk::Widget::NONE);
        both.set_child(face.as_ref());
        both.add_overlay(&bars);
        b.set_child(Some(&both));
        bars
    });
    let (c, s) = (ctx.clone(), set.clone());
    b.connect_clicked(move |_| {
        let (ids, source) = s.borrow().clone();
        c.play_collection(&ids, &source);
    });
    let w = b.downgrade();
    let paint: NowPaint = Rc::new(move |cur, playing| {
        let Some(btn) = w.upgrade() else { return };
        let live = cur.is_some_and(|c| set.borrow().0.contains(&c));
        if let Some(bars) = &bars {
            bars.set_visible(live && playing);
            set_eq_running(bars, live && playing);
        }
        if let Some(img) = &face {
            set_icon(
                img,
                if live && playing {
                    "pause"
                } else {
                    "play-filled"
                },
            );
        }
        let name = if live && playing { "Pause" } else { "Play" };
        btn.set_tooltip_text(Some(name));
        btn.update_property(&[gtk::accessible::Property::Label(name)]);
        if live && playing {
            btn.add_css_class("live")
        } else {
            btn.remove_css_class("live")
        }
    });
    let p = paint.clone();
    ctx.watch_now(&b, move |_, cur, playing| p(cur, playing));
    (b, paint)
}

pub fn paint_heart(btn: &gtk::Button, on: bool) {
    if let Some(img) = btn.child().and_downcast::<gtk::Image>() {
        set_icon(&img, if on { "heart-filled" } else { "heart" });
    }
    let say = if on {
        "Remove from Favourites"
    } else {
        "Add to Favourites"
    };
    btn.set_tooltip_text(Some(say));
    btn.update_property(&[gtk::accessible::Property::Label(say)]);
    if on {
        btn.add_css_class("on")
    } else {
        btn.remove_css_class("on")
    }
}

pub fn heart_button(size: i32, classes: &[&str]) -> gtk::Button {
    let b = icon_button(
        "heart",
        if size >= 44 { 20 } else { 16 },
        "Add to Favourites",
        classes,
    );
    b.add_css_class("heart");
    b.set_size_request(size, size);
    b
}

pub fn heart(ctx: &Rc<Ctx>, id: i64, size: i32, classes: &[&str]) -> gtk::Button {
    let b = heart_button(size, classes);
    let c = ctx.clone();
    b.connect_clicked(move |_| c.toggle_fav(id));
    ctx.watch_fav(&b, id, |w, on| {
        if let Some(btn) = w.downcast_ref::<gtk::Button>() {
            paint_heart(btn, on);
        }
    });
    b
}

/// Download → spinner while queued → check once it's in the library.
pub fn download_button(ctx: &Rc<Ctx>, video_id: &str, title: &str, size: i32) -> gtk::Button {
    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .build();
    stack.add_named(&icon("download", 16), Some("available"));
    stack.add_named(&adw::Spinner::new(), Some("queued"));
    stack.add_named(&icon("check", 16), Some("done"));
    let b = gtk::Button::builder()
        .child(&stack)
        .css_classes(["flat", "circular", "dl-btn"])
        .valign(gtk::Align::Center)
        .build();
    b.set_size_request(size, size);
    let (c, vid, t) = (ctx.clone(), video_id.to_string(), title.to_string());
    b.connect_clicked(move |_| c.download(t.clone(), vec![vid.clone()]));
    ctx.watch_dl(&b, video_id, move |w, state| {
        let (page, tip, active) = match state {
            crate::app::DlState::Available => ("available", "Download to your library", true),
            crate::app::DlState::Queued => ("queued", "Downloading…", false),
            crate::app::DlState::InLibrary => ("done", "In your library", false),
        };
        stack.set_visible_child_name(page);
        w.set_tooltip_text(Some(tip));
        w.set_sensitive(active);
        if state == crate::app::DlState::InLibrary {
            w.add_css_class("in-library")
        } else {
            w.remove_css_class("in-library")
        }
    });
    b
}

pub fn heading(title: &str, subtitle: Option<&str>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.append(&label(title, &["section-title"]));
    if let Some(s) = subtitle {
        b.append(&label(s, &["dim-label", "caption-13"]));
    }
    b
}

pub fn grid(min_cols: u32) -> gtk::FlowBox {
    let g = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .row_spacing(24)
        .min_children_per_line(min_cols)
        .max_children_per_line(12)
        .valign(gtk::Align::Start)
        .css_classes(["card-grid"])
        .build();
    // Closer columns on small windows, so two still fit at 360 px.
    on_width(&g, |g, wide| {
        if let Some(g) = g.downcast_ref::<gtk::FlowBox>() {
            g.set_column_spacing(if wide { 24 } else { 12 });
        }
    });
    g
}

/// Another size for a page's picture on small windows: one cover, or a
/// mix's four. The pictures stay as they were loaded.
pub fn resize_art(art: &gtk::Widget, size: i32) {
    let mut child = art.first_child();
    let each = if art.is::<gtk::Grid>() {
        size / 2
    } else {
        size
    };
    while let Some(c) = child {
        child = c.next_sibling();
        if let Some(img) = c.downcast_ref::<gtk::Image>()
            && (art.is::<gtk::Grid>() || art.has_css_class("cover"))
        {
            img.set_pixel_size(each);
        }
    }
    if !art.is::<gtk::Grid>() {
        art.set_size_request(size, size);
    }
}

/// The ink circle with moving bars on a song's cover while it plays.
pub fn playing_badge(ctx: &Rc<Ctx>, id: i64) -> gtk::Box {
    let bars = eq();
    bars.set_hexpand(true);
    bars.set_halign(gtk::Align::Center);
    let badge = gtk::Box::builder()
        .css_classes(["playing-badge"])
        .halign(gtk::Align::End)
        .valign(gtk::Align::End)
        .margin_end(8)
        .margin_bottom(8)
        .can_target(false)
        .build();
    badge.append(&bars);
    ctx.watch_now(&badge, move |w, cur, playing| {
        let on = cur == Some(id);
        w.set_visible(on);
        set_eq_running(&bars, on && playing);
    });
    badge
}

/// 2×2 grid of distinct covers from a list of songs.
pub fn mosaic(ctx: &Ctx, ids: &[i64], size: i32, classes: &[&str]) -> gtk::Grid {
    let grid = gtk::Grid::builder()
        .overflow(gtk::Overflow::Hidden)
        .halign(gtk::Align::Start)
        .valign(gtk::Align::Start)
        .build();
    grid.add_css_class("mosaic");
    for c in classes {
        grid.add_css_class(c);
    }
    let lib = ctx.lib.borrow();
    let mut keys: Vec<&Track> = Vec::new();
    for id in ids {
        if let Some(t) = lib.get(*id)
            && !keys.iter().any(|k| k.cover_key == t.cover_key)
        {
            keys.push(t);
        }
        if keys.len() == 4 {
            break;
        }
    }
    let half = size / 2;
    for i in 0..4 {
        let img = gtk::Image::builder().pixel_size(half).build();
        if !keys.is_empty() {
            let weak = img.downgrade();
            ctx.covers.with_thumb(
                keys[i % keys.len()],
                super::common::cover_px(half),
                move |tex| {
                    if let (Some(img), Some(tex)) = (weak.upgrade(), tex) {
                        img.set_paintable(Some(tex));
                    }
                },
            );
        }
        grid.attach(&img, (i % 2) as i32, (i / 2) as i32, 1, 1);
    }
    grid
}

/// Album / single card: cover, title, artist, optional note, hover play.
pub fn album_card(ctx: &Rc<Ctx>, a: &Album, size: i32, note: Option<String>) -> gtk::Widget {
    let card = AlbumCard::new(ctx, size);
    card.fill(ctx, a, note.as_deref());
    card.root.upcast()
}

/// An album card that can be refilled with another album, so a scrolling
/// grid reuses its cards instead of building new ones. (New widgets under
/// the pointer made GTK restyle the whole window on every frame.)
pub struct AlbumCard {
    pub root: gtk::Overlay,
    cover: CoverThumb,
    title: gtk::Label,
    artist: gtk::Label,
    note: gtk::Label,
    open: gtk::Button,
    hp: gtk::Button,
    plays: PlaySet,
    paint: NowPaint,
    /// The album's key and first song.
    shown: Rc<RefCell<(String, Option<Track>)>>,
}

/// Gives a card another cover size; false once the card is gone.
pub type Resize = Box<dyn Fn(i32) -> bool>;

/// A card's `Resize`: its picture (what's in it now), its width and where
/// its play button sits.
fn resize_card(art: &gtk::Widget, open: &gtk::Button, hp: Option<&gtk::Button>) -> Resize {
    let (art, open) = (art.downgrade(), open.downgrade());
    let hp = hp.map(|h| h.downgrade());
    Box::new(move |size| {
        let (Some(art), Some(open)) = (art.upgrade(), open.upgrade()) else {
            return false;
        };
        resize_art(&art, size);
        open.set_size_request(size, -1);
        if let Some(hp) = hp.as_ref().and_then(|h| h.upgrade()) {
            hp.set_margin_top(size - 42);
        }
        true
    })
}

impl AlbumCard {
    pub fn resizer(&self) -> Resize {
        resize_card(self.cover.frame.upcast_ref(), &self.open, Some(&self.hp))
    }

    pub fn new(ctx: &Rc<Ctx>, size: i32) -> Self {
        let cover = CoverThumb::new(size);
        cover.frame.add_css_class("card-cover");
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.append(&cover.frame);
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(0)
            .margin_top(8)
            .margin_start(0)
            .margin_end(0)
            .build();
        let title = label("", &["card-title"]);
        title.set_max_width_chars(1);
        title.set_hexpand(true);
        text.append(&title);
        let artist = label("", &["dim-label", "caption-13"]);
        artist.set_max_width_chars(1);
        text.append(&artist);
        let note = label("", &["caption-12", "dim-label"]);
        note.set_max_width_chars(1);
        note.set_visible(false);
        text.append(&note);
        body.append(&text);
        let open = gtk::Button::builder()
            .child(&body)
            .css_classes(["card-body", "flat"])
            .build();
        open.set_size_request(size, -1);
        let shown: Rc<RefCell<(String, Option<Track>)>> = Rc::default();
        let (c, sh) = (ctx.clone(), shown.clone());
        open.connect_clicked(move |_| {
            let key = sh.borrow().0.clone();
            c.ui().show_album(&c, &key);
        });

        let root = gtk::Overlay::builder()
            .css_classes(["card"])
            .halign(gtk::Align::Start)
            .build();
        root.set_child(Some(&open));
        let plays: PlaySet = Rc::default();
        let (sh, pl) = (shown.clone(), plays.clone());
        super::menus::attach(
            &open,
            Rc::new(move || {
                let first = sh.borrow().1.clone()?;
                let ids = pl.borrow().0.clone();
                Some(super::menus::album(&ids, &first.artists, Some(&first)))
            }),
        );
        let (hp, paint) = play_button(ctx, plays.clone(), 34, &["circular", "hp"]);
        hp.set_halign(gtk::Align::End);
        hp.set_valign(gtk::Align::Start);
        hp.set_margin_end(8);
        hp.set_margin_top(size - 42);
        root.add_overlay(&hp);
        AlbumCard {
            root,
            cover,
            title,
            artist,
            note,
            open,
            hp,
            plays,
            paint,
            shown,
        }
    }

    pub fn fill(&self, ctx: &Rc<Ctx>, a: &Album, note: Option<&str>) {
        let first = a
            .tracks
            .first()
            .and_then(|id| ctx.lib.borrow().get(*id).cloned());
        match &first {
            Some(t) => self.cover.load(ctx, t),
            None => self.cover.set(None),
        }
        set_text(&self.title, &a.title);
        let by = match a.year {
            Some(y) if note.is_none() => format!("{} · {y}", a.artist),
            _ => a.artist.clone(),
        };
        set_text(&self.artist, &by);
        set_text(&self.note, note.unwrap_or(""));
        self.note.set_visible(note.is_some());
        self.open
            .set_tooltip_text(Some(&format!("{} — {}", a.title, a.artist)));
        *self.shown.borrow_mut() = (a.key.clone(), first);
        *self.plays.borrow_mut() = (Rc::new(a.tracks.clone()), a.title.clone());
        (self.paint)(ctx.player.current(), playing(ctx));
    }
}

/// A mix in the Mixes grid: four of its covers, its name and artists.
/// Refillable, like `AlbumCard`.
pub struct MixCard {
    pub root: gtk::Overlay,
    art: gtk::Box,
    size: Rc<Cell<i32>>,
    title: gtk::Label,
    artists: gtk::Label,
    /// "For tonight" on the mix that suits the time of day.
    note: gtk::Label,
    open: gtk::Button,
    hp: gtk::Button,
    plays: PlaySet,
    paint: NowPaint,
    /// The mix's id.
    shown: Rc<RefCell<String>>,
}

impl MixCard {
    pub fn resizer(&self) -> Resize {
        let (art, size) = (self.art.downgrade(), self.size.clone());
        let rest = resize_card(self.art.upcast_ref(), &self.open, Some(&self.hp));
        Box::new(move |to| {
            size.set(to);
            if let Some(four) = art.upgrade().and_then(|a| a.first_child()) {
                resize_art(&four, to);
            }
            rest(to)
        })
    }

    pub fn new(ctx: &Rc<Ctx>, size: i32) -> Self {
        let art = gtk::Box::builder()
            .css_classes(["card-cover"])
            .overflow(gtk::Overflow::Hidden)
            .width_request(size)
            .height_request(size)
            .build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.append(&art);
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(0)
            .margin_top(8)
            .margin_start(0)
            .margin_end(0)
            .build();
        let title = label("", &["card-title"]);
        title.set_max_width_chars(1);
        title.set_hexpand(true);
        text.append(&title);
        let artists = label("", &["dim-label", "caption-13"]);
        artists.set_max_width_chars(1);
        text.append(&artists);
        let note = label("", &["caption-12", "dim-label"]);
        note.set_max_width_chars(1);
        note.set_visible(false);
        text.append(&note);
        body.append(&text);
        let open = gtk::Button::builder()
            .child(&body)
            .css_classes(["card-body", "flat"])
            .build();
        open.set_size_request(size, -1);
        let shown: Rc<RefCell<String>> = Rc::default();
        let (c, sh) = (ctx.clone(), shown.clone());
        open.connect_clicked(move |_| {
            let id = sh.borrow().clone();
            c.ui().show_mix(&c, &id);
        });
        let root = gtk::Overlay::builder()
            .css_classes(["card"])
            .halign(gtk::Align::Start)
            .build();
        root.set_child(Some(&open));
        let plays: PlaySet = Rc::default();
        let (hp, paint) = play_button(ctx, plays.clone(), 34, &["circular", "hp"]);
        hp.set_halign(gtk::Align::End);
        hp.set_valign(gtk::Align::Start);
        hp.set_margin_end(8);
        hp.set_margin_top(size - 42);
        root.add_overlay(&hp);
        MixCard {
            root,
            art,
            size: Rc::new(Cell::new(size)),
            title,
            artists,
            note,
            open,
            hp,
            plays,
            paint,
            shown,
        }
    }

    pub fn fill(&self, ctx: &Rc<Ctx>, m: &crate::smart::Mix) {
        if let Some(old) = self.art.first_child() {
            self.art.remove(&old);
        }
        self.art
            .append(&mosaic(ctx, &m.tracks, self.size.get(), &[]));
        set_text(&self.title, &m.name);
        set_text(&self.artists, &m.artists);
        set_text(&self.note, m.now_label.unwrap_or(""));
        self.note.set_visible(m.now_label.is_some());
        self.open
            .set_tooltip_text(Some(&format!("{} — {}", m.name, m.artists)));
        *self.shown.borrow_mut() = m.id.clone();
        *self.plays.borrow_mut() = (Rc::new(m.tracks.clone()), m.name.clone());
        (self.paint)(ctx.player.current(), playing(ctx));
    }
}

/// Artist card: round picture, name, song count. Refillable, like
/// `AlbumCard`.
pub struct ArtistCard {
    pub root: gtk::Button,
    cover: CoverThumb,
    name: gtk::Label,
    count: gtk::Label,
    shown: Rc<RefCell<String>>,
}

impl ArtistCard {
    pub fn resizer(&self) -> Resize {
        resize_card(self.cover.frame.upcast_ref(), &self.root, None)
    }

    pub fn new(ctx: &Rc<Ctx>, size: i32) -> Self {
        let cover = CoverThumb::new(size);
        cover.frame.add_css_class("round");
        cover.frame.set_halign(gtk::Align::Center);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.append(&cover.frame);
        let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let name = gtk::Label::builder()
            .css_classes(["card-title"])
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(1)
            .build();
        text.append(&name);
        let count = gtk::Label::builder()
            .css_classes(["dim-label", "caption-13"])
            .build();
        text.append(&count);
        body.append(&text);
        let root = gtk::Button::builder()
            .child(&body)
            .css_classes(["artist-card", "flat"])
            .build();
        root.set_size_request(size + 22, -1);
        let shown: Rc<RefCell<String>> = Rc::default();
        let (c, sh) = (ctx.clone(), shown.clone());
        root.connect_clicked(move |_| {
            let n = sh.borrow().clone();
            c.ui().show_artist(&c, &n);
        });
        let (c, sh) = (ctx.clone(), shown.clone());
        super::menus::attach(
            &root,
            Rc::new(move || {
                let lib = c.lib.borrow();
                let a = lib.artist(&sh.borrow())?;
                let first = a.tracks.first().and_then(|id| lib.get(*id));
                Some(super::menus::artist(&a.name, &a.tracks, first))
            }),
        );
        ArtistCard {
            root,
            cover,
            name,
            count,
            shown,
        }
    }

    pub fn fill(&self, ctx: &Rc<Ctx>, name: &str, ids: &[i64]) {
        match ids
            .first()
            .and_then(|id| ctx.lib.borrow().get(*id).cloned())
        {
            Some(t) => ctx.show_artist_picture(&self.cover, name, Some(&t)),
            None => self.cover.set(None),
        }
        set_text(&self.name, name);
        set_text(
            &self.count,
            &format!(
                "{} song{}",
                ids.len(),
                if ids.len() == 1 { "" } else { "s" }
            ),
        );
        *self.shown.borrow_mut() = name.to_string();
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum RowMode {
    /// Track number instead of a cover; subtitle is the artist.
    Album,
    /// Subtitle is the album.
    Artist,
    /// Subtitle is "artist · album".
    Both,
}

/// The card of songs used on every collection page.
pub fn track_list(ctx: &Rc<Ctx>, ids: Rc<Vec<i64>>, mode: RowMode, source: &str) -> gtk::ListBox {
    track_list_with_rows(ctx, ids, mode, source).0
}

/// `track_list` that also hands back its rows, in the songs' order, so their
/// covers can be filled in when they arrive.
pub fn track_list_with_rows(
    ctx: &Rc<Ctx>,
    ids: Rc<Vec<i64>>,
    mode: RowMode,
    source: &str,
) -> (gtk::ListBox, Vec<SongRow>) {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["track-list"])
        .valign(gtk::Align::Start)
        .build();
    let mut rows = Vec::with_capacity(ids.len());
    let lib = ctx.lib.borrow();
    for (i, id) in ids.iter().enumerate() {
        let Some(t) = lib.get(*id) else { continue };
        let row = SongRow::new(ctx, mode);
        row.fill(ctx, t, i);
        list.append(
            &gtk::ListBoxRow::builder()
                .child(&row.line)
                .activatable(true)
                .build(),
        );
        rows.push(row);
    }
    drop(lib);
    play_on_activate(ctx, &list, ids, source);
    (list, rows)
}

fn play_on_activate(ctx: &Rc<Ctx>, list: &gtk::ListBox, ids: Rc<Vec<i64>>, source: &str) {
    let (c, src) = (ctx.clone(), source.to_string());
    list.connect_row_activated(move |_, row| {
        let i = row.index().max(0) as usize;
        c.play_or_toggle(&ids, i, &src);
    });
}

/// Songs found by their lyrics: each shows the line that matched where its
/// album would be.
pub fn lyric_list(ctx: &Rc<Ctx>, hits: Vec<(i64, String)>, source: &str) -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["track-list"])
        .valign(gtk::Align::Start)
        .build();
    let lib = ctx.lib.borrow();
    let mut ids = Vec::new();
    for (id, line) in &hits {
        let Some(t) = lib.get(*id) else { continue };
        let row = SongRow::new(ctx, RowMode::Both);
        row.fill(ctx, t, ids.len());
        row.set_note(&format!("“{line}”"));
        list.append(
            &gtk::ListBoxRow::builder()
                .child(&row.line)
                .activatable(true)
                .build(),
        );
        ids.push(*id);
    }
    drop(lib);
    play_on_activate(ctx, &list, Rc::new(ids), source);
    list
}

/// A song in a list of its own kind (the queue, a playlist): a small cover
/// and two lines. What comes before and after is up to the list.
pub struct SongCell {
    pub line: gtk::Box,
    pub cover: CoverThumb,
    /// Holds the two lines.
    pub text: gtk::Box,
    pub title: gtk::Label,
    pub sub: gtk::Label,
}

/// An empty `SongCell`, its second line in the class `quiet`.
pub fn song_cell(quiet: &str) -> SongCell {
    let line = gtk::Box::builder()
        .spacing(12)
        .css_classes(["song-line"])
        .build();
    let cover = CoverThumb::new(40);
    cover.frame.add_css_class("small");
    line.append(&cover.frame);
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    let title = label("", &["row-title"]);
    title.set_max_width_chars(1);
    text.append(&title);
    let sub = label("", &[quiet, "caption-13"]);
    sub.set_max_width_chars(1);
    text.append(&sub);
    line.append(&text);
    SongCell {
        line,
        cover,
        text,
        title,
        sub,
    }
}

/// A song row that can be refilled with another song, so a scrolling list
/// reuses its rows instead of building new ones (see `AlbumCard`).
pub struct SongRow {
    pub line: gtk::Box,
    mode: RowMode,
    num: gtk::Label,
    cover: Option<CoverThumb>,
    title: gtk::Label,
    chip: gtk::Label,
    sub: gtk::Label,
    more: gtk::MenuButton,
    heart: gtk::Button,
    /// Holds a download button while the song is an online one.
    dl: gtk::Box,
    len: gtk::Label,
    paint: NowPaint,
    shown: Rc<RefCell<Option<Track>>>,
}

impl SongRow {
    pub fn new(ctx: &Rc<Ctx>, mode: RowMode) -> Self {
        let shown: Rc<RefCell<Option<Track>>> = Rc::default();
        let id_of = {
            let sh = shown.clone();
            move || sh.borrow().as_ref().map(|t| t.id)
        };
        let line = gtk::Box::builder()
            .spacing(12)
            .margin_start(16)
            .margin_end(16)
            .css_classes(["song-line"])
            .build();
        let num_stack = gtk::Stack::builder().width_request(24).build();
        let num = gtk::Label::builder()
            .css_classes(["dim-label", "numeric"])
            .build();
        num_stack.add_named(&num, Some("num"));
        let eqw = eq();
        eqw.add_css_class("accent-eq");
        eqw.set_halign(gtk::Align::Center);
        num_stack.add_named(&eqw, Some("eq"));
        // Phones: an album's songs keep their numbers; elsewhere the cover
        // comes first.
        if mode != RowMode::Album {
            wide_only(&num_stack);
        }
        line.append(&num_stack);
        let cover = (mode != RowMode::Album).then(|| {
            let cover = CoverThumb::new(40);
            cover.frame.add_css_class("small");
            line.append(&cover.frame);
            cover
        });
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = label("", &["row-title"]);
        top.append(&title);
        let chip = gtk::Label::builder()
            .css_classes(["version-chip"])
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .valign(gtk::Align::Center)
            .visible(false)
            .build();
        top.append(&chip);
        text.append(&top);
        let sub = label("", &["dim-label", "caption-13"]);
        text.append(&sub);
        line.append(&text);

        let heart = heart_button(34, &["flat", "circular"]);
        let hearts = gtk::Box::builder().valign(gtk::Align::Center).build();
        hearts.append(&heart);
        wide_only(&hearts);
        let (c, id) = (ctx.clone(), id_of.clone());
        heart.connect_clicked(move |_| {
            if let Some(id) = id() {
                c.toggle_fav(id);
            }
        });
        let id = id_of.clone();
        ctx.watch_any_fav(&heart, move |w, changed, on| {
            if id() == Some(changed)
                && let Some(btn) = w.downcast_ref::<gtk::Button>()
            {
                paint_heart(btn, on);
            }
        });
        line.append(&hearts);
        let dl = gtk::Box::builder()
            .visible(false)
            .valign(gtk::Align::Center)
            .build();
        line.append(&dl);

        let len = label("", &["dim-label", "numeric", "caption"]);
        len.set_width_chars(5);
        len.set_xalign(1.0);
        wide_only(&len);
        line.append(&len);
        // Phones: the menu has the heart, and everything else.
        let sh = shown.clone();
        let more = super::menus::button(
            "More Options for This Song",
            Rc::new(move || {
                let t = sh.borrow().clone()?;
                Some(super::menus::songs(&[t], super::menus::Place::default()))
            }),
        );
        phone_only(&more);
        line.append(&more);

        let sh = shown.clone();
        attach_track_menu_with(&line, Rc::new(move || sh.borrow().clone()));
        let (w, id) = (line.downgrade(), id_of);
        let paint: NowPaint = Rc::new(move |cur, playing| {
            let Some(line) = w.upgrade() else { return };
            let is_cur = cur.is_some() && cur == id();
            if is_cur {
                line.add_css_class("current")
            } else {
                line.remove_css_class("current")
            }
            num_stack.set_visible_child_name(if is_cur { "eq" } else { "num" });
            set_eq_running(&eqw, playing && is_cur);
        });
        let p = paint.clone();
        ctx.watch_now(&line, move |_, cur, playing| p(cur, playing));
        SongRow {
            line,
            mode,
            num,
            cover,
            title,
            chip,
            sub,
            more,
            heart,
            dl,
            len,
            paint,
            shown,
        }
    }

    /// Replace the second line (artist · album) with something else.
    pub fn set_note(&self, text: &str) {
        set_text(&self.sub, text);
    }

    /// Show song `t`, the `i`th of its list.
    pub fn shown_id(&self) -> Option<i64> {
        self.shown.borrow().as_ref().map(|t| t.id)
    }

    /// Load the shown song's cover again, once it has one.
    pub fn reload_cover(&self, ctx: &Rc<Ctx>) {
        let Some(t) = self
            .shown_id()
            .and_then(|id| ctx.lib.borrow().get(id).cloned())
        else {
            return;
        };
        if let Some(cover) = &self.cover {
            cover.load(ctx, &t);
        }
        *self.shown.borrow_mut() = Some(t);
    }

    pub fn fill(&self, ctx: &Rc<Ctx>, t: &Track, i: usize) {
        *self.shown.borrow_mut() = Some(t.clone());
        let n = if self.mode == RowMode::Album {
            t.track_no as usize
        } else {
            i + 1
        };
        set_text(&self.num, &n.to_string());
        if let Some(cover) = &self.cover {
            cover.load(ctx, t);
        }
        set_text(&self.title, &t.title);
        set_text(&self.chip, &t.versions.join(" · "));
        self.chip.set_visible(!t.versions.is_empty());
        let sub = match self.mode {
            RowMode::Album => t.artist_line(),
            RowMode::Artist if !t.is_single => t.album.clone(),
            _ if t.is_single || t.album.is_empty() => t.artist_line(),
            _ => format!("{} · {}", t.artist_line(), t.album),
        };
        set_text(&self.sub, &sub);
        let tip = format!("More Options for {}", t.title);
        self.more.set_tooltip_text(Some(&tip));
        self.more
            .update_property(&[gtk::accessible::Property::Label(&tip)]);
        // Online songs get a download button where local ones have a heart.
        super::common::clear(&self.dl);
        let online = t.is_online();
        if online && let Some(v) = t.video_id() {
            self.dl.append(&download_button(ctx, v, &t.title, 34));
        }
        self.dl.set_visible(online);
        self.heart.set_visible(!online);
        if !online {
            paint_heart(&self.heart, ctx.is_fav(t.id));
        }
        set_text(&self.len, &fmt_time(t.duration_ms));
        (self.paint)(ctx.player.current(), playing(ctx));
    }
}

/// What a list view keeps for each of its reusable item widgets.
type Slots<T> = RefCell<std::collections::HashMap<usize, T>>;
/// Refills a reused card with an item.
type Fill<T> = Box<dyn Fn(&T)>;

fn slot(item: &gtk::ListItem) -> usize {
    item.as_ptr() as usize
}

fn index_objects(n: usize) -> Vec<glib::BoxedAnyObject> {
    (0..n).map(glib::BoxedAnyObject::new).collect()
}

/// Virtualized song list: only visible rows exist, and it lives as long as
/// its page. New data is swapped into the same view, so it keeps its size
/// and rebinds only what's on screen (a fresh view builds hundreds of rows
/// just to measure itself).
pub struct SongListView {
    pub view: gtk::ListView,
    store: gio::ListStore,
    ids: Rc<RefCell<Rc<Vec<i64>>>>,
    /// SelectionMode: what's chosen. The view uses it only while choosing.
    plain: gtk::NoSelection,
    chosen: gtk::MultiSelection,
}

/// Songs on phones: tap to choose, while choosing.
impl super::selection::Selectable for SongListView {
    fn set_selecting(&self, on: bool) {
        // Changing the model starts the list at its top: go back.
        let at = self.view.vadjustment();
        let was = at.as_ref().map_or(0.0, |a| a.value());
        self.chosen.unselect_all();
        // With one click to play, pointing at a song would select it.
        self.view.set_single_click_activate(!on);
        if on {
            self.view.set_model(Some(&self.chosen));
        } else {
            self.view.set_model(Some(&self.plain));
        }
        if let Some(a) = at {
            glib::idle_add_local_once(move || a.set_value(was));
        }
    }

    fn select_all(&self) {
        self.chosen.select_all();
    }

    fn selected_songs(&self) -> Vec<i64> {
        let ids = self.ids();
        super::selection::positions(&self.chosen.selection())
            .into_iter()
            .filter_map(|p| ids.get(p as usize).copied())
            .collect()
    }

    fn n_selected(&self) -> u32 {
        self.chosen.selection().size() as u32
    }

    fn on_changed(&self, f: Box<dyn Fn(u32)>) {
        self.chosen
            .connect_selection_changed(move |m, _, _| f(m.selection().size() as u32));
    }

    #[cfg(feature = "devtools")]
    fn choose(&self, positions: &[u32]) {
        for p in positions {
            self.chosen.select_item(*p, false);
        }
    }
}

impl SongListView {
    /// With `header` scrolling along above the first song (a page's cover,
    /// title and buttons), so the whole page is one virtual list.
    pub fn with_header(ctx: &Rc<Ctx>, mode: RowMode, source: &str, header: &gtk::Widget) -> Self {
        Self::build(ctx, mode, source, Some(header))
    }

    fn build(ctx: &Rc<Ctx>, mode: RowMode, source: &str, header: Option<&gtk::Widget>) -> Self {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let ids: Rc<RefCell<Rc<Vec<i64>>>> = Rc::default();
        let i2 = ids.clone();
        let rows: Rc<Slots<SongRow>> = Rc::default();
        let factory = gtk::SignalListItemFactory::new();
        let (c, r) = (ctx.clone(), rows.clone());
        factory.connect_setup(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let row = SongRow::new(&c, mode);
            item.set_child(Some(&row.line));
            r.borrow_mut().insert(slot(item), row);
        });
        let (c, r) = (ctx.clone(), rows.clone());
        factory.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let Some(obj) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
                return;
            };
            let i = *obj.borrow::<usize>();
            let n = ids.borrow().len();
            let t = ids
                .borrow()
                .get(i)
                .and_then(|id| c.lib.borrow().get(*id).cloned());
            if let (Some(t), Some(row)) = (t, r.borrow().get(&slot(item))) {
                // Its place, for choosing (see below).
                row.line.set_widget_name(&i.to_string());
                // The rows make up one card: round at its two ends. Once
                // the list has taken the row in: it's nobody's until then,
                // and asking for it here would be the end of it.
                let line = row.line.downgrade();
                glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
                    if let Some(w) = line.upgrade().and_then(|l| l.parent()) {
                        for (class, on) in [("first", i == 0), ("last", i + 1 == n)] {
                            if on {
                                w.add_css_class(class);
                            } else {
                                w.remove_css_class(class);
                            }
                        }
                    }
                    glib::ControlFlow::Break
                });
                crate::debug::timed_quiet("bind: song row", || row.fill(&c, &t, i));
            }
        });
        let r = rows.clone();
        factory.connect_teardown(move |_, item| {
            if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
                r.borrow_mut().remove(&slot(item));
            }
        });
        // One section spanning every song gives the list a single header.
        let model: gio::ListModel = match header {
            Some(_) => {
                let one = gtk::CustomSorter::new(|_, _| gtk::Ordering::Equal);
                gtk::SortListModel::builder()
                    .model(&store)
                    .section_sorter(&one)
                    .build()
                    .upcast()
            }
            None => store.clone().upcast(),
        };
        let plain = gtk::NoSelection::new(Some(model.clone()));
        let chosen = gtk::MultiSelection::new(Some(model));
        let view = gtk::ListView::builder()
            .model(&plain)
            .factory(&factory)
            .single_click_activate(true)
            .css_classes(["track-list"])
            .build();
        if let Some(h) = header {
            let headers = gtk::SignalListItemFactory::new();
            let h1 = h.clone();
            headers.connect_bind(move |_, item| {
                if let Some(head) = item.downcast_ref::<gtk::ListHeader>() {
                    head.set_child(Some(&h1));
                }
            });
            headers.connect_unbind(|_, item| {
                if let Some(head) = item.downcast_ref::<gtk::ListHeader>() {
                    head.set_child(gtk::Widget::NONE);
                }
            });
            view.set_header_factory(Some(&headers));
            view.add_css_class("song-page");
        }
        let (c, src, i3) = (ctx.clone(), source.to_string(), i2.clone());
        view.connect_activate(move |_, pos| {
            let ids = i3.borrow().clone();
            c.play_or_toggle(&ids, pos as usize, &src);
        });
        // While choosing, a click anywhere on a row chooses it or not.
        let click = gtk::GestureClick::builder().button(1).build();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let sel = chosen.clone();
        click.connect_pressed(move |g, _, x, y| {
            let Some(view) = g.widget().and_downcast::<gtk::ListView>() else {
                return;
            };
            if view.model().as_ref() != Some(sel.upcast_ref()) {
                return;
            }
            let mut w = view.pick(x, y, gtk::PickFlags::DEFAULT);
            while let Some(cur) = w {
                if cur.css_name() == "row" {
                    let pos = cur.first_child().and_then(|l| l.widget_name().parse().ok());
                    if let Some(pos) = pos {
                        g.set_state(gtk::EventSequenceState::Claimed);
                        if sel.is_selected(pos) {
                            sel.unselect_item(pos);
                        } else {
                            sel.select_item(pos, false);
                        }
                    }
                    return;
                }
                w = cur.parent();
            }
        });
        view.add_controller(click);
        SongListView {
            view,
            store,
            ids: i2,
            plain,
            chosen,
        }
    }

    pub fn ids(&self) -> Rc<Vec<i64>> {
        self.ids.borrow().clone()
    }

    pub fn set_ids(&self, ids: Vec<i64>) {
        if **self.ids.borrow() == ids {
            return;
        }
        let n = ids.len();
        *self.ids.borrow_mut() = Rc::new(ids);
        self.store
            .splice(0, self.store.n_items(), &index_objects(n));
    }

    /// Drop every row (their widgets and covers go with them).
    pub fn clear(&self) {
        *self.ids.borrow_mut() = Rc::new(Vec::new());
        self.store.remove_all();
    }
}

/// Virtualized grid of cards (Albums, Artists), reused like `SongListView`.
pub struct CardGrid<T> {
    pub view: gtk::GridView,
    store: gio::ListStore,
    items: Rc<RefCell<Rc<Vec<T>>>>,
    /// SelectionMode: what's chosen, whether choosing, and each card's
    /// round check (shown while choosing).
    selection: gtk::MultiSelection,
    selecting: Rc<Cell<bool>>,
    checks: Rc<RefCell<Vec<glib::WeakRef<gtk::CheckButton>>>>,
    /// How big the covers are, and every card's way to change it.
    size: Rc<Cell<i32>>,
    resizers: Rc<RefCell<Vec<Resize>>>,
}

impl<T: 'static> CardGrid<T> {
    /// `make` builds an empty card, the function that fills it and the one
    /// that gives it another size; cards
    /// are built once and refilled as the grid scrolls.
    pub fn new(make: impl Fn() -> (gtk::Widget, Box<dyn Fn(&T)>, Resize) + 'static) -> Self {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let items: Rc<RefCell<Rc<Vec<T>>>> = Rc::new(RefCell::new(Rc::new(Vec::new())));
        let fills: Rc<Slots<Fill<T>>> = Rc::default();
        let selection = gtk::MultiSelection::new(Some(store.clone()));
        let selecting: Rc<Cell<bool>> = Rc::default();
        let checks: Rc<RefCell<Vec<glib::WeakRef<gtk::CheckButton>>>> = Rc::default();
        let factory = gtk::SignalListItemFactory::new();
        let f = fills.clone();
        let size = Rc::new(Cell::new(160));
        let resizers: Rc<RefCell<Vec<Resize>>> = Rc::default();
        let (sz, rs) = (size.clone(), resizers.clone());
        let (sel, on, cks) = (selection.clone(), selecting.clone(), checks.clone());
        factory.connect_setup(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let (w, fill, resize) = make();
            resize(sz.get());
            rs.borrow_mut().push(resize);
            // A round check in the corner while choosing; chosen cards get
            // the accent outline.
            let card = gtk::Overlay::builder()
                .child(&w)
                .halign(gtk::Align::Center)
                .build();
            // The first column starts where every page does; on small
            // windows the two columns share the space evenly.
            on_width(&card, |card, wide| {
                card.set_halign(if wide {
                    gtk::Align::Start
                } else {
                    gtk::Align::Center
                });
            });
            let check = gtk::CheckButton::builder()
                .can_focus(false)
                .can_target(false)
                .halign(gtk::Align::Start)
                .valign(gtk::Align::Start)
                .margin_top(8)
                .margin_start(8)
                .visible(on.get())
                .css_classes(["selection-mode", "card-check"])
                .build();
            card.add_overlay(&check);
            cks.borrow_mut().push(check.downgrade());
            let (ch, cw) = (check.downgrade(), card.downgrade());
            item.connect_selected_notify(move |it| {
                if let Some(ch) = ch.upgrade() {
                    ch.set_active(it.is_selected());
                }
                if let Some(cw) = cw.upgrade() {
                    if it.is_selected() {
                        cw.add_css_class("chosen");
                    } else {
                        cw.remove_css_class("chosen");
                    }
                }
            });
            // While choosing, a click chooses instead of opening.
            let click = gtk::GestureClick::builder().button(1).build();
            click.set_propagation_phase(gtk::PropagationPhase::Capture);
            let (sel, on, it) = (sel.clone(), on.clone(), item.downgrade());
            click.connect_pressed(move |g, _, _, _| {
                let Some(it) = it.upgrade() else { return };
                if !on.get() {
                    return;
                }
                g.set_state(gtk::EventSequenceState::Claimed);
                let pos = it.position();
                if sel.is_selected(pos) {
                    sel.unselect_item(pos);
                } else {
                    sel.select_item(pos, false);
                }
            });
            card.add_controller(click);
            item.set_child(Some(&card));
            f.borrow_mut().insert(slot(item), fill);
        });
        let (it, f) = (items.clone(), fills.clone());
        factory.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let Some(obj) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
                return;
            };
            let i = *obj.borrow::<usize>();
            let items = it.borrow().clone();
            if let (Some(x), Some(fill)) = (items.get(i), f.borrow().get(&slot(item))) {
                crate::debug::timed_quiet("bind: card", || fill(x));
            }
        });
        factory.connect_teardown(move |_, item| {
            if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
                fills.borrow_mut().remove(&slot(item));
            }
        });
        let view = gtk::GridView::builder()
            .model(&selection)
            .factory(&factory)
            .min_columns(2)
            // GTK pre-builds up to 30 rows × columns, so this only grows with
            // the window (see `fit`).
            .max_columns(7)
            .css_classes(["card-gridview"])
            .build();
        CardGrid {
            view,
            store,
            items,
            selection,
            selecting,
            checks,
            size,
            resizers,
        }
    }

    /// As many columns as fit in `width`, sharing all of it: the covers are
    /// 180 px or a little more (144 in compact mode).
    pub fn fit(&self, width: i32) {
        if width < 100 {
            return;
        }
        // The page's edges and the gap between cards (style.css).
        let has = |class| self.view.root().is_some_and(|r| r.has_css_class(class));
        let (narrow, dense) = (has("narrow"), has("dense"));
        let (edge, gap) = match (is_wide(), narrow, dense) {
            (false, ..) => (16, 16),
            (_, true, true) => (24, 16),
            (_, _, true) => (32, 16),
            (_, true, _) => (24, 24),
            _ => (48, 24),
        };
        let least = if dense { 144 } else { 180 };
        let room = width - 2 * edge;
        let columns = ((room + gap) / (least + gap)).clamp(2, 12);
        let size = ((room - gap * (columns - 1)) / columns).clamp(80, 280);
        if self.view.max_columns() != columns as u32 {
            self.view.set_min_columns(1);
            self.view.set_max_columns(columns as u32);
            self.view.set_min_columns(columns as u32);
        }
        if self.size.replace(size) != size {
            self.resizers.borrow_mut().retain(|r| r(size));
        }
    }

    /// SelectionMode on or off (off clears the selection).
    pub fn set_selecting(&self, on: bool) {
        self.selecting.set(on);
        self.checks.borrow_mut().retain(|c| match c.upgrade() {
            Some(c) => {
                c.set_visible(on);
                true
            }
            None => false,
        });
        if !on {
            self.selection.unselect_all();
        }
    }

    pub fn selection(&self) -> &gtk::MultiSelection {
        &self.selection
    }

    /// The chosen items, in the order shown.
    pub fn chosen(&self) -> Vec<usize> {
        super::selection::positions(&self.selection.selection())
            .into_iter()
            .map(|p| p as usize)
            .collect()
    }

    pub fn items(&self) -> Rc<Vec<T>> {
        self.items.borrow().clone()
    }

    /// Swap in new items; `same` decides if anything visible changed.
    pub fn set_items(&self, items: Vec<T>, same: impl Fn(&[T], &[T]) -> bool) {
        if same(&self.items.borrow(), &items) {
            return;
        }
        let n = items.len();
        *self.items.borrow_mut() = Rc::new(items);
        self.store
            .splice(0, self.store.n_items(), &index_objects(n));
    }

    /// Drop every card (their widgets and covers go with them).
    pub fn clear(&self) {
        *self.items.borrow_mut() = Rc::new(Vec::new());
        self.store.remove_all();
    }
}

/// Something that follows the window's width: called with true when the
/// window is wide (600 px or more), false on phones.
type OnWidth = Rc<dyn Fn(&gtk::Widget, bool)>;
/// What a widget does when the width changes, kept on the widget itself
/// (so it goes with the widget, and whatever it refers to with it).
type Followers = RefCell<Vec<OnWidth>>;
const FOLLOW_KEY: &str = "raag-on-width";

thread_local! {
    /// Widgets that change at 600 px, so everything still fits at 360 px:
    /// (wide now, the widgets). Only weak references: what they do lives
    /// on them.
    static ON_WIDTH: RefCell<(bool, Vec<glib::WeakRef<gtk::Widget>>)> =
        const { RefCell::new((true, Vec::new())) };
    /// The list's length after its last sweep.
    static PRUNED_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The callbacks kept on `w`.
fn followers(w: &gtk::Widget) -> Vec<OnWidth> {
    // SAFETY: FOLLOW_KEY only ever holds `Followers` (set in `on_width`).
    unsafe {
        w.data::<Followers>(FOLLOW_KEY)
            .map(|f| f.as_ref().borrow().clone())
            .unwrap_or_default()
    }
}

/// Whether the window is wider than a phone's.
pub fn is_wide() -> bool {
    ON_WIDTH.with(|c| c.borrow().0)
}

/// Run `f` on `w` now and whenever the window crosses 600 px.
pub fn on_width(w: &impl IsA<gtk::Widget>, f: impl Fn(&gtk::Widget, bool) + 'static) {
    let w = w.upcast_ref::<gtk::Widget>();
    let wide = ON_WIDTH.with(|c| c.borrow().0);
    f(w, wide);
    let f: OnWidth = Rc::new(f);
    // SAFETY: FOLLOW_KEY only ever holds `Followers`.
    let first = unsafe {
        match w.data::<Followers>(FOLLOW_KEY) {
            Some(list) => {
                list.as_ref().borrow_mut().push(f);
                false
            }
            None => {
                w.set_data::<Followers>(FOLLOW_KEY, RefCell::new(vec![f]));
                true
            }
        }
    };
    if !first {
        return;
    }
    ON_WIDTH.with(|c| {
        let mut c = c.borrow_mut();
        // Drop gone widgets once the list has doubled since the last
        // sweep, not on every call (that made building n cards cost n²).
        let since = PRUNED_AT.get();
        if c.1.len() >= (since * 2).max(64) {
            c.1.retain(|x| x.upgrade().is_some());
            PRUNED_AT.set(c.1.len());
        }
        c.1.push(w.downgrade());
    });
}

/// Show `w` only on wide windows (a row's extra buttons).
pub fn wide_only(w: &impl IsA<gtk::Widget>) {
    on_width(w, |w, wide| w.set_visible(wide));
}

/// Show `w` only on phones.
pub fn phone_only(w: &impl IsA<gtk::Widget>) {
    on_width(w, |w, wide| w.set_visible(!wide));
}

/// The window got wide (600 px or more) or narrow.
pub fn set_wide(on: bool) {
    let live: Vec<gtk::Widget> = ON_WIDTH.with(|c| {
        let mut c = c.borrow_mut();
        c.0 = on;
        c.1.retain(|x| x.upgrade().is_some());
        PRUNED_AT.set(c.1.len());
        c.1.iter().filter_map(|x| x.upgrade()).collect()
    });
    // Outside the borrow: a callback may register more widgets.
    for w in live {
        for f in followers(&w) {
            f(&w, on);
        }
    }
}

/// Right-click / long-press menu for any track widget (ContextMenu). The
/// menu is built when opened, so rows stay cheap to create while scrolling.
pub fn attach_track_menu(widget: &impl IsA<gtk::Widget>, t: &Track) {
    let t = t.clone();
    attach_track_menu_with(widget, Rc::new(move || Some(t.clone())));
}

/// `attach_track_menu` for a widget whose song changes (reused rows).
pub fn attach_track_menu_with(
    widget: &impl IsA<gtk::Widget>,
    track: Rc<dyn Fn() -> Option<Track>>,
) {
    super::menus::attach(
        widget,
        Rc::new(move || track().map(|t| super::menus::songs(&[t], super::menus::Place::default()))),
    );
}

pub fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

/// How long these songs take together.
pub fn total_length(ctx: &Ctx, ids: &[i64]) -> String {
    let lib = ctx.lib.borrow();
    let ms = ids
        .iter()
        .filter_map(|id| lib.get(*id))
        .map(|t| t.duration_ms)
        .sum::<u64>();
    super::common::fmt_length(ms)
}

mod tall_imp {
    use gtk::glib;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;

    #[derive(Default)]
    pub struct Tall;

    #[glib::object_subclass]
    impl ObjectSubclass for Tall {
        const NAME: &'static str = "RaagTall";
        type Type = super::Tall;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Tall {
        fn dispose(&self) {
            while let Some(c) = self.obj().first_child() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for Tall {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let Some(child) = self.obj().first_child().filter(|c| c.is_visible()) else {
                return (0, 0, -1, -1);
            };
            let (min, nat, _, _) = child.measure(orientation, for_size);
            match orientation {
                // As tall as the parent allows: a bottom sheet takes its
                // content's natural height.
                gtk::Orientation::Vertical => (min, nat.max(1 << 20), -1, -1),
                _ => (min, nat, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.obj().first_child() {
                child.allocate(width, height, baseline, None);
            }
        }
    }
}

gtk::glib::wrapper! {
    /// Holds one child and asks for all the height it can get, so the Now
    /// Playing sheet opens to its full height.
    pub struct Tall(ObjectSubclass<tall_imp::Tall>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Tall {
    pub fn new(child: &impl IsA<gtk::Widget>) -> Self {
        let obj: Self = gtk::glib::Object::new();
        child.set_parent(&obj);
        obj
    }
}

mod watch_imp {
    use std::cell::{Cell, RefCell};

    use gtk::glib;
    use gtk::prelude::*;
    use gtk::subclass::prelude::*;

    #[derive(Default)]
    pub struct SizeWatch {
        pub last: Cell<(i32, i32)>,
        #[allow(clippy::type_complexity)]
        pub on_size: RefCell<Option<std::rc::Rc<dyn Fn(i32, i32)>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SizeWatch {
        const NAME: &'static str = "RaagSizeWatch";
        type Type = super::SizeWatch;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for SizeWatch {
        fn dispose(&self) {
            while let Some(c) = self.obj().first_child() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for SizeWatch {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            match self.obj().first_child() {
                Some(c) => c.measure(orientation, for_size),
                None => (0, 0, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.obj().first_child() {
                child.allocate(width, height, baseline, None);
            }
            if self.last.replace((width, height)) != (width, height)
                && let Some(f) = self.on_size.borrow().clone()
            {
                // Not during allocation: the layout it changes is re-measured.
                glib::idle_add_local_once(move || f(width, height));
            }
        }
    }
}

gtk::glib::wrapper! {
    /// Holds one child and reports its size whenever it changes, once GTK is
    /// done laying it out. Raag's
    /// layout depends on width and height together, which a single
    /// AdwBreakpoint at a time can't express.
    pub struct SizeWatch(ObjectSubclass<watch_imp::SizeWatch>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl SizeWatch {
    pub fn new(child: &impl IsA<gtk::Widget>, on_size: impl Fn(i32, i32) + 'static) -> Self {
        use gtk::subclass::prelude::ObjectSubclassIsExt;
        let obj: Self = gtk::glib::Object::new();
        child.set_parent(&obj);
        obj.imp().on_size.replace(Some(std::rc::Rc::new(on_size)));
        obj
    }
}

mod record_imp {
    use std::cell::Cell;

    use gtk::prelude::*;
    use gtk::subclass::prelude::*;
    use gtk::{gdk, glib, graphene, gsk};

    #[derive(Default)]
    pub struct Record {
        pub size: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Record {
        const NAME: &'static str = "RaagRecord";
        type Type = super::Record;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Record {}

    impl WidgetImpl for Record {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            let s = self.size.get();
            (s, s, -1, -1)
        }

        fn snapshot(&self, s: &gtk::Snapshot) {
            let obj = self.obj();
            let r = obj.width().min(obj.height()) as f32 / 2.0;
            let c = graphene::Point::new(obj.width() as f32 / 2.0, obj.height() as f32 / 2.0);
            let circle = |radius: f32| {
                let b = gsk::PathBuilder::new();
                b.add_circle(&c, radius);
                b.to_path()
            };
            // Vinyl is black whatever the theme; the label takes the accent.
            let vinyl = gdk::RGBA::new(0.07, 0.07, 0.08, 1.0);
            s.append_fill(&circle(r), gsk::FillRule::Winding, &vinyl);
            let grooves = ((r / 11.0) as i32).clamp(1, 9);
            let groove = gdk::RGBA::new(1.0, 1.0, 1.0, 0.07);
            let line = gsk::Stroke::new((r / 110.0).max(0.6));
            for i in 0..grooves {
                let at = r * (0.48 + 0.44 * (i as f32 + 0.5) / grooves as f32);
                s.append_stroke(&circle(at), &line, &groove);
            }
            s.append_stroke(
                &circle(r - (r / 60.0).max(0.5)),
                &line,
                &gdk::RGBA::new(1.0, 1.0, 1.0, 0.12),
            );
            let label = crate::ui::ink();
            s.append_fill(&circle(r * 0.34), gsk::FillRule::Winding, &label);
            s.append_fill(&circle((r * 0.06).max(1.0)), gsk::FillRule::Winding, &vinyl);
        }
    }
}

gtk::glib::wrapper! {
    /// A vinyl record: the picture of a playlist with no songs yet.
    pub struct Record(ObjectSubclass<record_imp::Record>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// A record `size` px across, never stretched.
pub fn record_art(size: i32) -> gtk::Widget {
    use gtk::subclass::prelude::ObjectSubclassIsExt;
    let r: Record = gtk::glib::Object::new();
    r.imp().size.set(size);
    r.set_halign(gtk::Align::Start);
    r.set_valign(gtk::Align::Center);
    r.set_hexpand(false);
    r.add_css_class("record");
    // The label is ink: repaint when the style turns light or dark.
    let w = r.downgrade();
    let handler = std::rc::Rc::new(std::cell::RefCell::new(None::<gtk::glib::SignalHandlerId>));
    let id = adw::StyleManager::default().connect_dark_notify(move |_| {
        if let Some(r) = w.upgrade() {
            r.queue_draw();
        }
    });
    handler.replace(Some(id));
    r.connect_destroy(move |_| {
        if let Some(id) = handler.borrow_mut().take() {
            adw::StyleManager::default().disconnect(id);
        }
    });
    r.upcast()
}

/// Shuffle and Repeat show and say what they're set to, in their tooltips
/// and to screen readers ("Shuffle, on").
pub fn show_modes(
    shuffle: &gtk::Button,
    repeat: &gtk::Button,
    repeat_img: &gtk::Image,
    player: &crate::player::Player,
) {
    use crate::player::Repeat;
    let show = |b: &gtk::Button, on: bool, say: &str| {
        if on {
            b.add_css_class("on")
        } else {
            b.remove_css_class("on")
        }
        b.set_tooltip_text(Some(say));
        b.update_property(&[gtk::accessible::Property::Label(say)]);
    };
    let on = player.shuffle();
    show(shuffle, on, if on { "Shuffle, on" } else { "Shuffle, off" });
    let (image, say) = match player.repeat() {
        Repeat::Off => ("repeat", "Repeat, off"),
        Repeat::All => ("repeat", "Repeat all"),
        Repeat::One => ("repeat-one", "Repeat one"),
    };
    show(repeat, player.repeat() != Repeat::Off, say);
    super::icons::set_icon(repeat_img, image);
}
