//! Home: filter chips, a grid of quick picks, then shelves of mixes, albums,
//! artists and songs. A colour wash at the top takes the colour of the song
//! that's playing, and of whatever quick pick the pointer rests on.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, graphene, gsk};

use super::backdrop::rgba;
use super::common::{CoverThumb, label};
use super::icons::icon;
use super::widgets::*;
use crate::app::{Ctx, now};
use crate::color;
use crate::library::{Album, Track};
use crate::smart::Mix;

/// What each chip shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Always shown (the ~/Downloads banner).
    Always,
    /// Only under "All".
    Overview,
    Mixes,
    Albums,
    Artists,
}

const CHIPS: [(&str, Option<Kind>); 4] = [
    ("All", None),
    ("Mixes", Some(Kind::Mixes)),
    ("Albums", Some(Kind::Albums)),
    ("Artists", Some(Kind::Artists)),
];

pub struct Home {
    pub root: gtk::ScrolledWindow,
    content: gtk::Box,
    glow: Glow,
    /// The glow's resting colour: the song that's playing.
    rest: Cell<[f32; 3]>,
    filter: Cell<Option<Kind>>,
    sections: RefCell<Vec<(Kind, gtk::Widget)>>,
    narrow: Cell<bool>,
    /// The downloads banner wraps its buttons under the text on phones.
    banner: RefCell<Option<gtk::Box>>,
    /// "Shuffle all" shrinks to its icon on phones.
    shuffle_label: RefCell<Option<gtk::Label>>,
}

impl Home {
    pub fn new() -> Rc<Self> {
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(34)
            .margin_top(18)
            .margin_bottom(56)
            .margin_start(28)
            .margin_end(28)
            .build();
        let clamp = adw::Clamp::builder()
            .maximum_size(1500)
            .tightening_threshold(1500)
            .child(&content)
            .build();
        let glow = Glow::new();
        let stack = gtk::Overlay::new();
        stack.set_child(Some(&glow));
        stack.add_overlay(&clamp);
        stack.set_measure_overlay(&clamp, true);
        let root = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&stack)
            .build();
        let rest = color::tint(color::Palette::default().accent, 0.42, 0.1);
        glow.set_color(rest, false);
        Rc::new(Home {
            root,
            content,
            glow,
            rest: Cell::new(rest),
            filter: Cell::new(None),
            sections: RefCell::default(),
            narrow: Cell::new(false),
            banner: RefCell::new(None),
            shuffle_label: RefCell::new(None),
        })
    }

    pub fn refresh(self: &Rc<Self>, ctx: &Rc<Ctx>) {
        while let Some(c) = self.content.first_child() {
            self.content.remove(&c);
        }
        self.sections.borrow_mut().clear();
        self.banner.replace(None);
        let narrow = self.narrow.get();
        let card = if narrow { 136 } else { 168 };

        self.content.append(&self.chips(ctx));
        let greet = ctx.with_brain(|b| b.greeting());
        let g = gtk::Label::builder()
            .label(greet)
            .xalign(0.0)
            .css_classes(["home-greet", "disp"])
            .build();
        self.add(Kind::Overview, &g);

        if ctx.home_section("downloads")
            && let Some(found) = ctx.downloads.borrow().as_ref()
        {
            let b = downloads_banner(ctx, found);
            b.set_orientation(if narrow {
                gtk::Orientation::Vertical
            } else {
                gtk::Orientation::Horizontal
            });
            self.add(Kind::Always, &b);
            self.banner.replace(Some(b));
        }

        if ctx.home_section("quick") {
            let picks = quick_picks(ctx);
            if !picks.is_empty() {
                let grid = gtk::FlowBox::builder()
                    .selection_mode(gtk::SelectionMode::None)
                    .homogeneous(true)
                    .min_children_per_line(1)
                    .max_children_per_line(4)
                    .column_spacing(10)
                    .row_spacing(10)
                    .css_classes(["quick-grid"])
                    .build();
                for p in picks {
                    grid.append(&self.quick_tile(ctx, p));
                }
                // The "All" view leads with these; give the greeting room.
                self.add(Kind::Overview, &grid);
            }
        }

        let mixes = ctx.mixes.borrow().clone();
        if ctx.home_section("mixes") && !mixes.is_empty() {
            let cards = mixes.iter().map(|m| mix_card(ctx, m, card)).collect();
            self.add(Kind::Mixes, &self.shelf(ctx, "Made for you", None, cards));
        }

        if ctx.home_section("played") {
            let albums = recently_played(ctx);
            if !albums.is_empty() {
                let cards = albums
                    .iter()
                    .map(|(a, _)| album_card(ctx, a, card))
                    .collect();
                self.add(
                    Kind::Albums,
                    &self.shelf(ctx, "Recently played", None, cards),
                );
            }
        }

        if ctx.home_section("artists") {
            let artists = top_artists(ctx);
            if !artists.is_empty() {
                let cards = artists
                    .iter()
                    .map(|(n, ids)| artist_card(ctx, n, ids, card))
                    .collect();
                self.add(
                    Kind::Artists,
                    &self.shelf(ctx, "Your top artists", Some("artists"), cards),
                );
            }
        }

        if ctx.home_section("repeat") {
            let songs = on_repeat(ctx);
            if !songs.is_empty() {
                let ids: Rc<Vec<i64>> = Rc::new(songs.iter().map(|t| t.id).collect());
                let cards = songs
                    .iter()
                    .enumerate()
                    .map(|(i, t)| song_card(ctx, t, i, ids.clone(), card))
                    .collect();
                self.add(Kind::Overview, &self.shelf(ctx, "On repeat", None, cards));
            }
        }

        if ctx.home_section("recent") {
            let albums = recently_added(ctx);
            if !albums.is_empty() {
                let cards = albums.iter().map(|a| album_card(ctx, a, card)).collect();
                self.add(
                    Kind::Albums,
                    &self.shelf(ctx, "Recently added", Some("albums"), cards),
                );
            }
        }

        if ctx.home_section("rediscover") {
            let albums = rediscover(ctx);
            if !albums.is_empty() {
                let cards = albums.iter().map(|a| album_card(ctx, a, card)).collect();
                self.add(Kind::Albums, &self.shelf(ctx, "Jump back in", None, cards));
            }
        }

        // Only the greeting: everything else is switched off.
        if self.sections.borrow().len() <= 1 {
            let empty = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(10)
                .margin_top(48)
                .halign(gtk::Align::Center)
                .build();
            empty.append(
                &gtk::Label::builder()
                    .label("Your Home is empty")
                    .css_classes(["title-2"])
                    .build(),
            );
            empty.append(
                &gtk::Label::builder()
                    .label("Turn sections back on with the Customize button in the header.")
                    .css_classes(["dim-label"])
                    .build(),
            );
            self.add(Kind::Always, &empty);
        }
        self.apply_filter();
    }

    fn add(&self, kind: Kind, w: &impl IsA<gtk::Widget>) {
        self.content.append(w);
        self.sections.borrow_mut().push((kind, w.clone().upcast()));
    }

    fn apply_filter(&self) {
        let f = self.filter.get();
        for (kind, w) in self.sections.borrow().iter() {
            w.set_visible(match f {
                None => true,
                Some(k) => *kind == Kind::Always || *kind == k,
            });
        }
    }

    fn chips(self: &Rc<Self>, ctx: &Rc<Ctx>) -> gtk::Box {
        let row = gtk::Box::builder()
            .spacing(8)
            .css_classes(["chips"])
            .build();
        // Switching how Home is shown: a toggle group (Taara ViewSwitcher card).
        let group = adw::ToggleGroup::builder()
            .valign(gtk::Align::Center)
            .css_classes(["capsule", "small"])
            .build();
        let key = |i: usize| ["all", "mixes", "albums", "artists"][i];
        for (i, (name, kind)) in CHIPS.into_iter().enumerate() {
            group.add(adw::Toggle::builder().name(key(i)).label(name).build());
            if self.filter.get() == kind {
                group.set_active_name(Some(key(i)));
            }
        }
        let me = Rc::downgrade(self);
        group.connect_active_name_notify(move |g| {
            let Some(me) = me.upgrade() else { return };
            let name = g.active_name();
            if let Some(i) = (0..CHIPS.len()).find(|i| Some(key(*i)) == name.as_deref()) {
                me.filter.set(CHIPS[i].1);
                me.apply_filter();
            }
        });
        row.append(&group);
        let spacer = gtk::Box::builder().hexpand(true).build();
        row.append(&spacer);
        let shuffle = gtk::Button::builder()
            .css_classes(["flat"])
            .tooltip_text("Shuffle your whole library")
            .build();
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        inner.append(&icon("shuffle", 14));
        let text = gtk::Label::builder()
            .label("Shuffle All")
            .visible(!self.narrow.get())
            .build();
        inner.append(&text);
        self.shuffle_label.replace(Some(text));
        shuffle.set_child(Some(&inner));
        let c = ctx.clone();
        shuffle.connect_clicked(move |_| c.shuffle_all());
        row.append(&shuffle);
        row
    }

    /// A titled row of cards that scrolls sideways, with arrows and maybe
    /// "Show all" (which opens that library section).
    fn shelf(
        &self,
        ctx: &Rc<Ctx>,
        title: &str,
        show_all: Option<&'static str>,
        cards: Vec<gtk::Widget>,
    ) -> gtk::Box {
        let sec = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let head = gtk::Box::builder().spacing(6).build();
        let t = label(title, &["shelf-title"]);
        t.set_hexpand(true);
        head.append(&t);
        if let Some(root) = show_all {
            let b = gtk::Button::builder()
                .label("Show all")
                .css_classes(["flat", "show-all"])
                .valign(gtk::Align::Center)
                .build();
            let c = ctx.clone();
            b.connect_clicked(move |_| c.ui().go_root(&c, root));
            head.append(&b);
        }
        let back = icon_button(
            "back",
            14,
            "Scroll back",
            &["flat", "circular", "shelf-arrow"],
        );
        let fwd = icon_button(
            "forward",
            14,
            "Scroll forward",
            &["flat", "circular", "shelf-arrow"],
        );
        head.append(&back);
        head.append(&fwd);
        sec.append(&head);

        let row = gtk::Box::builder().spacing(4).build();
        for c in cards {
            row.append(&c);
        }
        let strip = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hscrollbar_policy(gtk::PolicyType::External)
            .child(&row)
            .css_classes(["shelf"])
            .build();
        forward_vertical_scroll(&strip, &self.root);
        let adj = strip.hadjustment();
        let update = {
            let (back, fwd) = (back.clone(), fwd.clone());
            move |a: &gtk::Adjustment| {
                let scrollable = a.upper() - a.page_size() > 1.0;
                back.set_visible(scrollable);
                fwd.set_visible(scrollable);
                back.set_sensitive(a.value() > 1.0);
                fwd.set_sensitive(a.value() < a.upper() - a.page_size() - 1.0);
            }
        };
        update(&adj);
        let u = update.clone();
        adj.connect_changed(move |a| u(a));
        adj.connect_value_changed(move |a| update(a));
        for (b, dir) in [(&back, -1.0), (&fwd, 1.0)] {
            let (adj, strip) = (adj.clone(), strip.clone());
            b.connect_clicked(move |_| {
                let to = (adj.value() + dir * adj.page_size() * 0.85)
                    .clamp(0.0, adj.upper() - adj.page_size());
                let a2 = adj.clone();
                let target = adw::CallbackAnimationTarget::new(move |v| a2.set_value(v));
                let anim = adw::TimedAnimation::new(&strip, adj.value(), to, 450, target);
                anim.set_easing(adw::Easing::EaseOutCubic);
                anim.play();
            });
        }
        sec.append(&strip);
        sec
    }

    fn quick_tile(self: &Rc<Self>, ctx: &Rc<Ctx>, p: Pick) -> gtk::Widget {
        let body = gtk::Box::builder().spacing(12).build();
        body.append(&p.art);
        let name = gtk::Label::builder()
            .label(&p.title)
            .xalign(0.0)
            .wrap(true)
            .lines(2)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(1)
            .hexpand(true)
            .css_classes(["quick-title"])
            .build();
        body.append(&name);
        let open = gtk::Button::builder()
            .child(&body)
            .css_classes(["quick-body", "flat"])
            .tooltip_text(&p.title)
            .build();
        let c = ctx.clone();
        let action = p.open;
        open.connect_clicked(move |_| action(&c));
        let tile = gtk::Overlay::builder()
            .css_classes(["quick-tile"])
            .width_request(176)
            .build();
        tile.set_child(Some(&open));
        if !p.ids.is_empty() {
            let play = live_play_button(
                ctx,
                Rc::new(p.ids),
                p.source,
                36,
                &["osd", "circular", "hp", "quick-play"],
            );
            play.set_halign(gtk::Align::End);
            play.set_valign(gtk::Align::Center);
            play.set_margin_end(10);
            tile.add_overlay(&play);
        }
        // The colour wash follows the pointer.
        let hover = gtk::EventControllerMotion::new();
        let (me, colour) = (Rc::downgrade(self), p.colour);
        hover.connect_enter(move |_, _, _| {
            if let Some(me) = me.upgrade() {
                me.glow.set_color(colour, true);
            }
        });
        let me = Rc::downgrade(self);
        hover.connect_leave(move |_| {
            if let Some(me) = me.upgrade() {
                me.glow.set_color(me.rest.get(), true);
            }
        });
        tile.add_controller(hover);
        tile.upcast()
    }

    /// The song changed: the wash settles on its colour.
    pub fn set_track(&self, t: Option<&Track>) {
        let c = t
            .map(|t| t.palette.accent)
            .unwrap_or(color::Palette::default().accent);
        let c = color::tint(c, 0.42, 0.1);
        self.rest.set(c);
        self.glow.set_color(c, true);
    }

    /// Phones: two quick picks per row, smaller cards, stacked banner.
    pub fn set_narrow(&self, narrow: bool) {
        self.narrow.set(narrow);
        let margin = if narrow { 16 } else { 28 };
        self.content.set_margin_start(margin);
        self.content.set_margin_end(margin);
        if let Some(l) = self.shuffle_label.borrow().as_ref() {
            l.set_visible(!narrow);
        }
        if let Some(b) = self.banner.borrow().as_ref() {
            b.set_orientation(if narrow {
                gtk::Orientation::Vertical
            } else {
                gtk::Orientation::Horizontal
            });
        }
    }
}

// ---------------------------------------------------------------- picks

type OpenFn = Box<dyn Fn(&Rc<Ctx>)>;

/// A quick-pick tile: art, a name, what clicking does, and what Play plays.
struct Pick {
    title: String,
    art: gtk::Widget,
    open: OpenFn,
    ids: Vec<i64>,
    source: String,
    colour: [f32; 3],
}

const QUICK_ART: i32 = 56;

/// Up to eight: Favourites, your newest playlists, mixes, then what you've
/// been playing, topped up with new downloads for a library that hasn't
/// been played much yet.
fn quick_picks(ctx: &Rc<Ctx>) -> Vec<Pick> {
    let mut out = Vec::new();
    let tinted = |t: Option<&Track>| {
        color::tint(
            t.map(|t| t.palette.accent)
                .unwrap_or(color::Palette::default().accent),
            0.42,
            0.1,
        )
    };
    let favs = ctx.fav_ids();
    if !favs.is_empty() {
        let art = gtk::Box::builder()
            .css_classes(["quick-art", "fav-art"])
            .width_request(QUICK_ART)
            .height_request(QUICK_ART)
            .build();
        let heart = icon("heart-filled", 22);
        heart.set_hexpand(true);
        heart.set_halign(gtk::Align::Center);
        art.append(&heart);
        out.push(Pick {
            title: "Favourites".into(),
            art: art.upcast(),
            open: Box::new(|c| c.ui().go_root(c, "favs")),
            ids: favs,
            source: "Favourites".into(),
            colour: color::tint(color::Palette::default().accent, 0.42, 0.12),
        });
    }
    let lists = ctx.playlists.borrow().clone();
    for p in lists.iter().rev() {
        if out.len() >= 3 {
            break;
        }
        let ids = ctx.playlist_ids(p);
        if ids.is_empty() {
            continue;
        }
        let colour = tinted(ctx.lib.borrow().get(ids[0]));
        let id = p.id;
        out.push(Pick {
            title: p.name.clone(),
            art: mosaic(ctx, &ids, QUICK_ART, &["quick-art"]).upcast(),
            open: Box::new(move |c| c.ui().show_playlist(c, id, false)),
            ids,
            source: p.name.clone(),
            colour,
        });
    }
    for m in ctx.mixes.borrow().iter().take(3) {
        let colour = tinted(ctx.lib.borrow().get(m.tracks[0]));
        let id = m.id.clone();
        out.push(Pick {
            title: m.name.clone(),
            art: mosaic(ctx, &m.tracks, QUICK_ART, &["quick-art"]).upcast(),
            open: Box::new(move |c| c.ui().show_mix(c, &id)),
            ids: m.tracks.clone(),
            source: m.name.clone(),
            colour,
        });
    }
    let mut albums: Vec<Album> = recently_played(ctx).into_iter().map(|(a, _)| a).collect();
    albums.extend(recently_added(ctx));
    let mut seen = std::collections::HashSet::new();
    for a in albums {
        if out.len() >= 8 {
            break;
        }
        if !seen.insert(a.key.clone()) {
            continue;
        }
        let lib = ctx.lib.borrow();
        let first = a.tracks.first().and_then(|id| lib.get(*id)).cloned();
        drop(lib);
        let cover = CoverThumb::new(QUICK_ART);
        cover.frame.add_css_class("quick-art");
        if let Some(t) = &first {
            cover.load(ctx, t);
        }
        let key = a.key.clone();
        out.push(Pick {
            title: a.title.clone(),
            art: cover.frame.upcast(),
            open: Box::new(move |c| c.ui().show_album(c, &key)),
            ids: a.tracks.clone(),
            source: a.title.clone(),
            colour: tinted(first.as_ref()),
        });
    }
    out.truncate(8);
    out
}

/// Albums by when you last played anything from them.
fn recently_played(ctx: &Ctx) -> Vec<(Album, i64)> {
    let lib = ctx.lib.borrow();
    let stats = ctx.stats.borrow();
    let mut v: Vec<(Album, i64)> = lib
        .albums
        .iter()
        .filter_map(|a| {
            let last = a
                .tracks
                .iter()
                .filter_map(|id| stats.get(*id))
                .map(|s| s.last_played)
                .max()
                .filter(|t| *t > 0)?;
            Some((a.clone(), last))
        })
        .collect();
    v.sort_by_key(|(_, last)| std::cmp::Reverse(*last));
    v.truncate(14);
    v
}

fn recently_added(ctx: &Ctx) -> Vec<Album> {
    let lib = ctx.lib.borrow();
    let mut v: Vec<&Album> = lib.albums.iter().collect();
    v.sort_by_key(|a| std::cmp::Reverse(a.added_at));
    v.into_iter().take(14).cloned().collect()
}

/// Artists you listen to most (recent listens count more), or with the most
/// songs if nothing's been played yet.
fn top_artists(ctx: &Ctx) -> Vec<(String, Vec<i64>)> {
    let lib = ctx.lib.borrow();
    let stats = ctx.stats.borrow();
    let mut v: Vec<(f32, &crate::library::Artist)> = lib
        .artists
        .iter()
        .map(|a| {
            let heat: f32 = a
                .tracks
                .iter()
                .filter_map(|id| stats.get(*id))
                .map(|s| s.heat + s.plays as f32 * 0.02)
                .sum();
            (heat + a.tracks.len() as f32 * 0.001, a)
        })
        .collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    v.into_iter()
        .take(14)
        .map(|(_, a)| (a.name.clone(), a.tracks.clone()))
        .collect()
}

/// Songs played at least twice, hottest first.
fn on_repeat(ctx: &Ctx) -> Vec<Track> {
    let lib = ctx.lib.borrow();
    let stats = ctx.stats.borrow();
    let mut v: Vec<(f32, &Track)> = lib
        .visible()
        .filter_map(|t| {
            stats
                .get(t.id)
                .filter(|s| s.plays >= 2)
                .map(|s| (s.heat + s.completes as f32 * 0.05, t))
        })
        .collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    v.into_iter().take(14).map(|(_, t)| t.clone()).collect()
}

/// Albums you used to finish, not played for two weeks.
fn rediscover(ctx: &Ctx) -> Vec<Album> {
    let lib = ctx.lib.borrow();
    let stats = ctx.stats.borrow();
    let mut v: Vec<(i64, &Album)> = lib
        .albums
        .iter()
        .filter_map(|a| {
            let last = a
                .tracks
                .iter()
                .filter_map(|id| stats.get(*id))
                .filter(|s| s.completes > 0)
                .map(|s| s.last_played)
                .max()?;
            (now() - last > 14 * 86_400).then_some((last, a))
        })
        .collect();
    v.sort_by_key(|(last, _)| *last);
    v.into_iter().take(14).map(|(_, a)| a.clone()).collect()
}

// ---------------------------------------------------------------- cards

/// A shelf card: art, a title and a line or two below; the card lights up
/// under the pointer and a play button rises over the art.
fn card(
    ctx: &Rc<Ctx>,
    art: gtk::Widget,
    title: &str,
    sub: &str,
    size: i32,
    open: impl Fn() + 'static,
    play: Option<(Rc<Vec<i64>>, String)>,
) -> gtk::Widget {
    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .build();
    body.append(&art);
    let t = label(title, &["card-title"]);
    t.set_max_width_chars(1);
    body.append(&t);
    let s = gtk::Label::builder()
        .label(sub)
        .xalign(0.0)
        .wrap(true)
        .lines(2)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .max_width_chars(1)
        .css_classes(["dim-label", "caption-13", "card-sub"])
        .build();
    body.append(&s);
    let b = gtk::Button::builder()
        .child(&body)
        .css_classes(["home-card-body", "flat"])
        .tooltip_text(title)
        .build();
    b.set_size_request(size + 24, -1);
    b.connect_clicked(move |_| open());
    let o = gtk::Overlay::builder()
        .css_classes(["home-card"])
        .valign(gtk::Align::Start)
        .build();
    o.set_child(Some(&b));
    if let Some((ids, source)) = play {
        let p = live_play_button(ctx, ids, source, 46, &["osd", "circular", "hp"]);
        p.set_halign(gtk::Align::End);
        p.set_valign(gtk::Align::Start);
        p.set_margin_end(20);
        p.set_margin_top(12 + size - 54);
        o.add_overlay(&p);
    }
    o.upcast()
}

fn cover_art(ctx: &Ctx, t: Option<&Track>, size: i32, round: bool) -> gtk::Widget {
    let c = CoverThumb::new(size);
    c.frame
        .add_css_class(if round { "round" } else { "home-cover" });
    match t {
        Some(t) => c.load(ctx, t),
        None => c.set(None),
    }
    c.frame.upcast()
}

fn album_card(ctx: &Rc<Ctx>, a: &Album, size: i32) -> gtk::Widget {
    let first = a
        .tracks
        .first()
        .and_then(|id| ctx.lib.borrow().get(*id).cloned());
    let sub = match a.year {
        Some(y) => format!("{y} · {}", a.artist),
        None => a.artist.clone(),
    };
    let (c, key) = (ctx.clone(), a.key.clone());
    let w = card(
        ctx,
        cover_art(ctx, first.as_ref(), size, false),
        &a.title,
        &sub,
        size,
        move || c.ui().show_album(&c, &key),
        Some((Rc::new(a.tracks.clone()), a.title.clone())),
    );
    if let (Some(t), Some(b)) = (first, w.first_child()) {
        attach_track_menu(&b, &t);
    }
    w
}

fn mix_card(ctx: &Rc<Ctx>, m: &Mix, size: i32) -> gtk::Widget {
    let art = gtk::Overlay::builder()
        .css_classes(["home-cover", "mix-art"])
        .overflow(gtk::Overflow::Hidden)
        .halign(gtk::Align::Start)
        .build();
    art.set_child(Some(&mosaic(ctx, &m.tracks, size, &[])));
    let name = gtk::Label::builder()
        .label(&m.name)
        .css_classes(["mix-art-name"])
        .wrap(true)
        .xalign(0.0)
        .halign(gtk::Align::Start)
        .valign(gtk::Align::End)
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(10)
        .build();
    art.add_overlay(
        &gtk::Box::builder()
            .css_classes(["mix-shade"])
            .can_target(false)
            .build(),
    );
    art.add_overlay(&name);
    if let Some(l) = m.now_label {
        let chip = gtk::Label::builder()
            .label(l)
            .css_classes(["now-chip"])
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Start)
            .margin_start(10)
            .margin_top(10)
            .build();
        art.add_overlay(&chip);
    }
    let (c, id) = (ctx.clone(), m.id.clone());
    card(
        ctx,
        art.upcast(),
        &m.name,
        &m.artists,
        size,
        move || c.ui().show_mix(&c, &id),
        Some((Rc::new(m.tracks.clone()), m.name.clone())),
    )
}

fn artist_card(ctx: &Rc<Ctx>, name: &str, ids: &[i64], size: i32) -> gtk::Widget {
    let first = ids
        .first()
        .and_then(|id| ctx.lib.borrow().get(*id).cloned());
    let (c, n) = (ctx.clone(), name.to_string());
    card(
        ctx,
        cover_art(ctx, first.as_ref(), size, true),
        name,
        "Artist",
        size,
        move || c.ui().show_artist(&c, &n),
        Some((Rc::new(ids.to_vec()), name.to_string())),
    )
}

fn song_card(ctx: &Rc<Ctx>, t: &Track, i: usize, ids: Rc<Vec<i64>>, size: i32) -> gtk::Widget {
    let (c, ids2) = (ctx.clone(), ids.clone());
    let w = card(
        ctx,
        cover_art(ctx, Some(t), size, false),
        &t.title,
        &t.artist_line(),
        size,
        move || c.play_or_toggle(&ids2, i, "On Repeat"),
        None,
    );
    if let Some(b) = w.first_child() {
        attach_track_menu(&b, t);
        let id = t.id;
        ctx.watch_now(&b, move |w, cur, _| {
            if cur == Some(id) {
                w.add_css_class("current")
            } else {
                w.remove_css_class("current")
            }
        });
    }
    w
}

// ---------------------------------------------------------------- bits

/// Vertical scrolling over a sideways shelf scrolls the page. GTK's own
/// scroller swallows it (the shelf can scroll, just not that way), so pass
/// it on, with the same step size and the same coasting after a touchpad
/// flick as GTK's scrolling everywhere else.
fn forward_vertical_scroll(strip: &gtk::ScrolledWindow, page: &gtk::ScrolledWindow) {
    let wheel = gtk::EventControllerScroll::new(
        gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::KINETIC,
    );
    wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
    let coast: Rc<RefCell<Option<gtk::TickCallbackId>>> = Rc::default();
    let vertical = Rc::new(Cell::new(false));
    let stop = {
        let coast = coast.clone();
        move || {
            if let Some(id) = coast.borrow_mut().take() {
                id.remove();
            }
        }
    };
    let (s, v) = (stop.clone(), vertical.clone());
    wheel.connect_scroll_begin(move |_| {
        s();
        v.set(false);
    });
    let (p, s, v) = (page.clone(), stop.clone(), vertical.clone());
    wheel.connect_scroll(move |ctl, dx, dy| {
        if dy.abs() <= dx.abs() {
            return glib::Propagation::Proceed;
        }
        s();
        v.set(true);
        let adj = p.vadjustment();
        // GTK's wheel step: a notch moves page height^(2/3).
        let step = if ctl.unit() == gtk::gdk::ScrollUnit::Wheel {
            adj.page_size().powf(2.0 / 3.0)
        } else {
            1.0
        };
        adj.set_value(adj.value() + dy * step);
        glib::Propagation::Stop
    });
    let p = page.clone();
    wheel.connect_decelerate(move |_, vx, vy| {
        if !vertical.get() || vy.abs() <= vx.abs() {
            return;
        }
        stop();
        // GTK's kinetic scrolling: speed decays as e^(-4t).
        let (velocity, last) = (Cell::new(vy), Cell::new(None::<i64>));
        let c2 = coast.clone();
        let id = p.add_tick_callback(move |page, clock| {
            let now = clock.frame_time();
            let dt = last
                .replace(Some(now))
                .map_or(0.0, |l| (now - l) as f64 / 1e6);
            velocity.set(velocity.get() * (-4.0 * dt).exp());
            let adj = page.vadjustment();
            let before = adj.value();
            adj.set_value(before + velocity.get() * dt);
            let stuck = dt > 0.0 && (adj.value() - before).abs() < 0.01;
            if velocity.get().abs() < 20.0 || stuck {
                c2.borrow_mut().take();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
        coast.replace(Some(id));
    });
    strip.add_controller(wheel);
}

fn downloads_banner(ctx: &Rc<Ctx>, found: &crate::library::import::Found) -> gtk::Box {
    let outer = gtk::Box::builder()
        .spacing(16)
        .css_classes(["tile", "banner"])
        .build();
    let b = gtk::Box::builder().spacing(16).hexpand(true).build();
    outer.append(&b);
    let badge = gtk::Box::builder()
        .css_classes(["banner-icon"])
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Start)
        .width_request(48)
        .height_request(48)
        .build();
    let i = icon("download", 20);
    i.set_halign(gtk::Align::Center);
    i.set_valign(gtk::Align::Center);
    badge.set_homogeneous(true);
    badge.set_hexpand(false);
    badge.append(&i);
    b.append(&badge);
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    let importing = ctx.importing.get();
    let n = found.files.len();
    text.append(&label(
        &if importing {
            "Adding to your library…".into()
        } else {
            format!("{} in ~/Downloads", plural(n, "new song"))
        },
        &["heading"],
    ));
    let sub = label(
        &if importing {
            format!(
                "Moving files into {} and reading their tags",
                ctx.music_root_label()
            )
        } else {
            found.summary.clone()
        },
        &["dim-label", "caption-13"],
    );
    sub.set_wrap(true);
    sub.set_ellipsize(gtk::pango::EllipsizeMode::None);
    text.append(&sub);
    if importing {
        let p = gtk::ProgressBar::builder()
            .css_classes(["thin-progress"])
            .margin_top(6)
            .build();
        p.pulse();
        glib::timeout_add_local(std::time::Duration::from_millis(120), {
            let p = p.downgrade();
            move || match p.upgrade() {
                Some(p) => {
                    p.pulse();
                    glib::ControlFlow::Continue
                }
                None => glib::ControlFlow::Break,
            }
        });
        text.append(&p);
    }
    b.append(&text);
    if !importing {
        let buttons = gtk::Box::builder()
            .spacing(8)
            .valign(gtk::Align::Center)
            .build();
        let later = gtk::Button::builder().label("Not Now").build();
        let add = gtk::Button::builder().label("Add to Library").build();
        let c = ctx.clone();
        later.connect_clicked(move |_| c.dismiss_downloads());
        let c = ctx.clone();
        add.connect_clicked(move |_| c.import_downloads());
        buttons.append(&later);
        buttons.append(&add);
        buttons.set_halign(gtk::Align::End);
        outer.append(&buttons);
    }
    outer
}

// ---------------------------------------------------------------- glow

mod glow_imp {
    use super::*;

    #[derive(Default)]
    pub struct Glow {
        pub color: Cell<[f32; 3]>,
        pub anim: RefCell<Option<adw::TimedAnimation>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Glow {
        const NAME: &'static str = "RaagHomeGlow";
        type Type = super::Glow;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Glow {}

    impl WidgetImpl for Glow {
        fn snapshot(&self, s: &gtk::Snapshot) {
            let obj = self.obj();
            let (w, h) = (obj.width() as f32, (obj.height() as f32).min(420.0));
            if w <= 0.0 || h <= 0.0 || !crate::ui::album_colours() {
                return;
            }
            let c = self.color.get();
            let rect = graphene::Rect::new(0.0, 0.0, w, h);
            s.append_linear_gradient(
                &rect,
                &graphene::Point::new(0.0, 0.0),
                &graphene::Point::new(0.0, h),
                &[
                    gsk::ColorStop::new(0.0, rgba(c, 0.62)),
                    gsk::ColorStop::new(0.55, rgba(c, 0.22)),
                    gsk::ColorStop::new(1.0, rgba(c, 0.0)),
                ],
            );
        }
    }
}

glib::wrapper! {
    /// The colour wash behind the top of Home.
    pub struct Glow(ObjectSubclass<glow_imp::Glow>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Glow {
    fn new() -> Self {
        let g: Self = glib::Object::new();
        g.set_can_target(false);
        g
    }

    fn set_color(&self, to: [f32; 3], animate: bool) {
        let imp = self.imp();
        if let Some(a) = imp.anim.take() {
            a.pause();
        }
        if !animate {
            imp.color.set(to);
            self.queue_draw();
            return;
        }
        let from = imp.color.get();
        let weak = self.downgrade();
        let target = adw::CallbackAnimationTarget::new(move |t| {
            if let Some(g) = weak.upgrade() {
                let t = t as f32;
                g.imp().color.set([
                    from[0] + (to[0] - from[0]) * t,
                    from[1] + (to[1] - from[1]) * t,
                    from[2] + (to[2] - from[2]) * t,
                ]);
                g.queue_draw();
            }
        });
        let a = adw::TimedAnimation::new(self, 0.0, 1.0, 600, target);
        a.set_easing(adw::Easing::EaseOutCubic);
        a.play();
        imp.anim.replace(Some(a));
    }
}
