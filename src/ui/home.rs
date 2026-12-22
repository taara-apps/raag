//! Home: planned fresh on each visit (smart/home.rs). "Right Now" at the
//! top with its reasons, "A Line for Today" from a song you love, then
//! shelves picked and ordered by what you play from them.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::f64::consts::PI;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use super::common::{CoverThumb, clear, fmt_length, label};
use super::ground::Ground;
use super::widgets::*;
use crate::app::{Ctx, now};
use crate::smart::days::Days;
use crate::smart::home::{Card, Hero, Plan, Shelf};
use crate::ui::heatmap::Heatmap;

/// Back to the window after this long: a new visit.
const AWAY_SECS: i64 = 15 * 60;
/// Back to Home from another part of Raag within this long: the same page.
const KEEP_SECS: i64 = 5 * 60;
/// The sections that are always there when they have something to show:
/// "Show Less" hides one for a month rather than ranking it lower.
const ALWAYS: [&str; 2] = ["different", "forgotten"];

pub struct HomePage {
    pub root: gtk::ScrolledWindow,
    content: gtk::Box,
    plan: RefCell<Option<Plan>>,
    /// Plan again on the next refresh.
    new_visit: Cell<bool>,
    /// When you last looked at Home (to tell a new visit from a glance away).
    seen_at: Cell<i64>,
    /// Bumped on every render, so a late "line for today" lands only on the
    /// page it was found for.
    render: Cell<u32>,
    line: RefCell<Option<crate::app::home::Line>>,
    /// The calendar at the end, as last seen.
    days: RefCell<Option<Days>>,
    /// The parts that change while you look.
    live: RefCell<Option<Live>>,
    /// The clock and the now-playing watcher are set up.
    hooked: Cell<bool>,
    /// Bumped for every new plan, so a slow search for an old one is dropped.
    visit_no: Cell<u32>,
    /// What of this plan has been on screen (see `look`).
    seen: RefCell<HashSet<String>>,
    /// Parts not yet seen: (widget, key, kind).
    unseen: RefCell<Vec<(glib::WeakRef<gtk::Widget>, String, &'static str)>>,
    looking: Cell<bool>,
    /// "Show Less" on the row that follows the song: gone for this visit.
    hide_playing: Cell<bool>,
    /// What of this plan you've played or opened from, counted once.
    used: Rc<RefCell<HashSet<String>>>,
    /// The day today's line was looked for.
    line_day: Cell<i32>,
}

/// The parts of the page that change while you look at it.
struct Live {
    /// "Because You're Playing…", following the current song.
    playing: gtk::Box,
    playing_for: Cell<Option<i64>>,
    /// The songs that row holds, and its heading.
    playing_ids: RefCell<(Vec<i64>, Option<gtk::Label>)>,
}

impl HomePage {
    pub fn new() -> Rc<Self> {
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(32)
            .margin_top(24)
            .margin_bottom(48)
            .css_classes(["page-column"])
            .build();
        // The whole width, like the other pages: wide windows show more
        // of each shelf rather than empty sides.
        let root = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&content)
            .build();
        Rc::new(HomePage {
            root,
            content,
            plan: RefCell::default(),
            new_visit: Cell::new(true),
            seen_at: Cell::new(0),
            render: Cell::new(0),
            line: RefCell::default(),
            days: RefCell::default(),
            live: RefCell::default(),
            hooked: Cell::new(false),
            visit_no: Cell::new(0),
            seen: RefCell::default(),
            unseen: RefCell::default(),
            looking: Cell::new(false),
            hide_playing: Cell::new(false),
            used: Rc::default(),
            line_day: Cell::new(0),
        })
    }

    /// You came to Home from somewhere else, or came back to the window
    /// after a while: the next refresh plans it fresh.
    pub fn visit(&self) {
        self.new_visit.set(true);
    }

    /// Back to the window while Home is showing: a new visit if you were
    /// away long enough.
    pub fn returned(&self) -> bool {
        let away = now() - self.seen_at.get() >= AWAY_SECS;
        if away {
            self.visit();
        }
        away
    }

    pub fn left(&self) {
        self.seen_at.set(now());
    }

    /// You came to Home from another part of Raag: a new visit, unless you
    /// only stepped away for a moment.
    pub fn arrive(&self) -> bool {
        let new = now() - self.seen_at.get() >= KEEP_SECS;
        if new {
            self.visit();
        }
        new
    }

    /// The next refresh will plan afresh.
    pub fn is_new_visit(&self) -> bool {
        self.new_visit.get()
    }

    pub fn unload(&self) {
        self.live.replace(None);
        clear(&self.content);
    }

    pub fn refresh(self: &Rc<Self>, ctx: &Rc<Ctx>) {
        // An empty plan (made before the library was read) isn't worth
        // keeping.
        let visit = self.new_visit.replace(false)
            || self
                .plan
                .borrow()
                .as_ref()
                .is_none_or(|p| p.heroes.is_empty() && p.shelves.is_empty());
        if visit {
            let plan = crate::debug::timed("home: plan", || ctx.plan_home());
            self.plan.replace(Some(plan));
            // The day's line stays up while it's checked again.
            let today = gtk::glib::DateTime::now_local().map_or(0, |d| d.day_of_year());
            if self.line_day.replace(today) != today {
                self.line.replace(None);
            }
            self.used.borrow_mut().clear();
            self.visit_no.set(self.visit_no.get() + 1);
            self.seen.borrow_mut().clear();
            self.hide_playing.set(false);
            self.find_line(ctx);
        }
        self.seen_at.set(now());
        self.render(ctx, visit);
        self.hook(ctx);
    }

    /// Once: follow the current song (the row that follows it, and today's
    /// line lighting up).
    fn hook(self: &Rc<Self>, ctx: &Rc<Ctx>) {
        if self.hooked.replace(true) {
            return;
        }
        let (me, c) = (Rc::downgrade(self), ctx.clone());
        ctx.watch_now(&self.root, move |_, cur, _| {
            if let Some(me) = me.upgrade() {
                me.follow(&c, cur);
            }
        });
        // Not built while Home was out of sight: catch up on the way back.
        let (me, c) = (Rc::downgrade(self), ctx.clone());
        self.root.connect_map(move |_| {
            if let Some(me) = me.upgrade() {
                me.follow(&c, c.player.current());
                me.look_soon(&c);
            }
        });
        // Scrolling, or the page growing, brings more of it into view.
        let adj = self.root.vadjustment();
        let (me, c) = (Rc::downgrade(self), ctx.clone());
        adj.connect_value_changed(move |_| {
            if let Some(me) = me.upgrade() {
                me.look_soon(&c);
            }
        });
        let (me, c) = (Rc::downgrade(self), ctx.clone());
        adj.connect_changed(move |_| {
            if let Some(me) = me.upgrade() {
                me.look_soon(&c);
            }
        });
        self.look_soon(ctx);
    }

    /// Note what has come on screen, once things have settled.
    fn look_soon(self: &Rc<Self>, ctx: &Rc<Ctx>) {
        if self.looking.replace(true) {
            return;
        }
        let (me, c) = (Rc::downgrade(self), ctx.clone());
        glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
            if let Some(me) = me.upgrade() {
                me.looking.set(false);
                me.look(&c);
            }
        });
    }

    /// Count the parts you can see. What stayed below the fold wasn't
    /// passed over, so Home doesn't hold it against it.
    fn look(&self, ctx: &Ctx) {
        if !self.root.is_mapped() {
            return;
        }
        let height = self.root.height() as f32;
        let mut now_seen = Vec::new();
        self.unseen.borrow_mut().retain(|(w, key, kind)| {
            let Some(w) = w.upgrade() else { return false };
            let in_view = w.is_mapped()
                && w.compute_bounds(&self.root).is_some_and(|b| {
                    // At least a good strip of it.
                    b.height() > 0.0 && b.y() + 60.0 < height && b.y() + b.height() > 60.0
                });
            if in_view {
                now_seen.push((key.clone(), *kind));
            }
            !in_view
        });
        self.mark_seen(ctx, now_seen);
    }

    fn mark_seen(&self, ctx: &Ctx, parts: Vec<(String, &str)>) {
        let mut seen = self.seen.borrow_mut();
        let new = parts
            .into_iter()
            .filter(|(key, _)| seen.insert(key.clone()));
        let kinds: Vec<&str> = new.map(|(_, kind)| kind).collect();
        ctx.home_seen(&kinds);
    }

    /// The song changed: the row that follows it.
    fn follow(self: &Rc<Self>, ctx: &Rc<Ctx>, cur: Option<i64>) {
        let live = self.live.borrow();
        let Some(live) = live.as_ref() else { return };
        if live.playing_for.get() == cur {
            return;
        }
        // Out of sight: leave the row until you're back.
        if !self.root.is_mapped() {
            return;
        }
        live.playing_for.set(cur);
        // One of the row's own songs: leave the row as it is, so what you
        // just picked doesn't vanish from under the pointer.
        {
            let held = live.playing_ids.borrow();
            if let (ids, Some(heading)) = (&held.0, &held.1)
                && cur.is_some_and(|c| ids.contains(&c))
            {
                if let Some(from) = heading.label().strip_prefix("Because you're playing ") {
                    heading.set_label(&format!("Because you played {from}"));
                }
                return;
            }
        }
        live.playing_ids.replace(Default::default());
        clear(&live.playing);
        if self.hide_playing.get() {
            return;
        }
        let Some(id) = cur.filter(|id| *id >= 0) else {
            return;
        };
        let Some(title) = ctx.lib.borrow().get(id).map(|t| t.title.clone()) else {
            return;
        };
        let ids = ctx.more_like(&[id]);
        if ids.len() < 4 {
            return;
        }
        let ids: Vec<i64> = ids.into_iter().take(12).collect();
        let shelf = Shelf {
            kind: "playing",
            title: format!("Because you're playing {title}"),
            reason: "Songs that go with it, changing as you listen".into(),
            cards: ids.iter().copied().map(Card::Song).collect(),
            note: None,
        };
        if let Some((w, heading)) = self.shelf(ctx, &shelf) {
            live.playing.append(&w);
            live.playing_ids.replace((ids, Some(heading)));
            self.unseen.borrow_mut().push((
                w.upcast::<gtk::Widget>().downgrade(),
                "playing".into(),
                "playing",
            ));
            self.look_soon(ctx);
        }
    }

    fn render(self: &Rc<Self>, ctx: &Rc<Ctx>, progressive: bool) {
        // The old page is only hidden now; freeing its thousand widgets
        // (~15 ms) waits until the new one is on screen.
        let old: Vec<gtk::Widget> = {
            let mut v = Vec::new();
            let mut c = self.content.first_child();
            while let Some(w) = c {
                c = w.next_sibling();
                w.set_visible(false);
                v.push(w);
            }
            v
        };
        if !old.is_empty() {
            let content = self.content.downgrade();
            glib::idle_add_local_once(move || {
                if let Some(content) = content.upgrade() {
                    for w in old {
                        if w.parent().as_ref() == Some(content.upcast_ref()) {
                            content.remove(&w);
                        }
                    }
                    crate::ui::common::give_back_memory();
                }
            });
        }
        self.render.set(self.render.get() + 1);
        let plan = self.plan.borrow();
        let Some(plan) = plan.as_ref() else { return };

        let playing = gtk::Box::new(gtk::Orientation::Vertical, 0);
        self.live.replace(Some(Live {
            playing: playing.clone(),
            playing_for: Cell::new(None),
            playing_ids: RefCell::default(),
        }));
        self.unseen.borrow_mut().clear();

        if ctx.lib.borrow().visible().next().is_none() {
            let (title, what) = if ctx.is_scanning() {
                (
                    "Looking for Music…",
                    "Your songs show up here as they're found.",
                )
            } else {
                (
                    "No Music Yet",
                    "Add a music folder in Preferences, and Home fills up as you listen.",
                )
            };
            self.content.append(&empty_page(title, what));
            return;
        }
        if plan.heroes.is_empty() && plan.shelves.is_empty() {
            self.content.append(&empty_page(
                "Nothing to Suggest Yet",
                "Play something, and Home fills up as you listen.",
            ));
            return;
        }

        if let Some(banner) = banner(self, ctx, &plan.heroes) {
            self.content.append(&banner);
        }
        // Filled in when today's line is found.
        let slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
        slot.set_widget_name("line-slot");
        self.content.append(&slot);
        if let Some(line) = self.line.borrow().as_ref() {
            fill_line(ctx, &slot, line);
        }
        // On a new visit, the first shelf now and the rest one at a time
        // once the page shows (below the fold, and idle work comes after
        // drawing), so switching to Home isn't held up by them. A refresh
        // of the page in view builds them all at once, so it keeps its
        // scroll position.
        let mut shelves = plan.shelves.clone().into_iter();
        if let Some(first) = shelves.next() {
            self.add_shelf(ctx, &first);
        }
        // The row that follows the song sits below the first shelf, so
        // appearing doesn't move what you were about to press.
        self.content.append(&playing);
        self.follow(ctx, ctx.player.current());
        if !progressive {
            for shelf in shelves.by_ref() {
                self.add_shelf(ctx, &shelf);
            }
            self.add_days(ctx);
        }
        let rest = RefCell::new(shelves);
        let generation = self.render.get();
        let (me, c) = (Rc::downgrade(self), ctx.clone());
        glib::idle_add_local(move || {
            let Some(me) = me.upgrade().filter(|m| m.render.get() == generation) else {
                return glib::ControlFlow::Break;
            };
            let Some(shelf) = rest.borrow_mut().next() else {
                if progressive {
                    me.add_days(&c);
                }
                me.look_soon(&c);
                return glib::ControlFlow::Break;
            };
            me.add_shelf(&c, &shelf);
            glib::ControlFlow::Continue
        });
    }

    fn add_shelf(self: &Rc<Self>, ctx: &Rc<Ctx>, shelf: &Shelf) {
        let Some((w, _)) = self.shelf(ctx, shelf) else {
            return;
        };
        self.content.append(&w);
        self.unseen.borrow_mut().push((
            w.upcast::<gtk::Widget>().downgrade(),
            format!("shelf:{}", shelf.kind),
            shelf.kind,
        ));
    }

    /// Last of all: a calendar of the days you listened, once there are a
    /// few.
    fn add_days(self: &Rc<Self>, ctx: &Rc<Ctx>) {
        let sec = gtk::Box::new(gtk::Orientation::Vertical, 16);
        let titles = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let title = label("Your listening", &["section-title"]);
        title.set_accessible_role(gtk::AccessibleRole::Heading);
        titles.append(&title);
        let line = label("", &["dim-label", "caption"]);
        line.set_wrap(true);
        line.set_ellipsize(gtk::pango::EllipsizeMode::None);
        titles.append(&line);
        sec.append(&titles);
        let map = Heatmap::new(&line);
        let card = gtk::Box::builder().css_classes(["card", "days"]).build();
        map.set_hexpand(true);
        card.append(&map);
        sec.append(&card);
        self.content.append(&sec);
        let show = move |days: Days| {
            sec.set_visible(days.listened() >= 3);
            map.show(days);
        };
        // As it was a moment ago, so a refresh doesn't make the page jump.
        show(
            self.days
                .borrow()
                .clone()
                .unwrap_or_else(|| Days::new([], 0)),
        );
        let (me, c) = (Rc::downgrade(self), ctx.clone());
        glib::spawn_future_local(async move {
            if let Some(days) = c.days_listened().await {
                if let Some(me) = me.upgrade() {
                    me.days.replace(Some(days.clone()));
                }
                show(days);
            }
        });
    }

    /// Test tour: Right Now's carousel.
    #[cfg(feature = "devtools")]
    pub fn banner(&self) -> Option<adw::Carousel> {
        fn find(w: &gtk::Widget) -> Option<adw::Carousel> {
            if !w.is_visible() {
                return None;
            }
            if let Some(c) = w.downcast_ref::<adw::Carousel>() {
                return Some(c.clone());
            }
            let mut child = w.first_child();
            while let Some(c) = child {
                if let Some(found) = find(&c) {
                    return Some(found);
                }
                child = c.next_sibling();
            }
            None
        }
        find(self.content.upcast_ref())
    }

    /// Today's line: (song, where it's sung), for the test tour.
    #[cfg(feature = "devtools")]
    pub fn line_at(&self) -> Option<(i64, u64)> {
        self.line.borrow().as_ref().map(|l| (l.track_id, l.ms))
    }

    /// Look for today's line off the main loop, then show it.
    fn find_line(self: &Rc<Self>, ctx: &Rc<Ctx>) {
        let (me, c) = (Rc::downgrade(self), ctx.clone());
        let visit = self.visit_no.get();
        glib::spawn_future_local(async move {
            let Some(line) = c.line_for_today().await else {
                return;
            };
            let Some(me) = me.upgrade().filter(|m| m.visit_no.get() == visit) else {
                return;
            };
            me.line.replace(Some(line.clone()));
            // Into the page that's showing, if it has a place for it.
            let mut child = me.content.first_child();
            while let Some(w) = child {
                if w.widget_name() == "line-slot"
                    && w.is_visible()
                    && let Ok(slot) = w.clone().downcast::<gtk::Box>()
                {
                    fill_line(&c, &slot, &line);
                }
                child = w.next_sibling();
            }
        });
    }

    /// A titled row of cards that scrolls sideways, with arrows.
    fn shelf(self: &Rc<Self>, ctx: &Rc<Ctx>, shelf: &Shelf) -> Option<(gtk::Box, gtk::Label)> {
        let songs: Rc<Vec<i64>> = Rc::new(
            shelf
                .cards
                .iter()
                .filter_map(|c| match c {
                    Card::Song(id) => Some(*id),
                    _ => None,
                })
                .collect(),
        );
        // Its natural width: a short shelf keeps its cards together at the
        // start instead of spreading them out.
        let row = gtk::Box::builder()
            .spacing(24)
            .halign(gtk::Align::Start)
            .build();
        on_width(&row, |r, wide| {
            if let Some(r) = r.downcast_ref::<gtk::Box>() {
                r.set_spacing(if wide { 24 } else { 12 });
            }
        });
        let size = 156;
        let mut cards: Vec<gtk::Widget> = Vec::new();
        for card in &shelf.cards {
            let w: Option<gtk::Widget> = match card {
                Card::Album(key) => {
                    let a = ctx.lib.borrow().album(key).cloned();
                    a.map(|a| album_card(ctx, &a, size, None))
                }
                Card::Artist(name) => {
                    let ids = ctx.lib.borrow().artist(name).map(|a| a.tracks.clone());
                    ids.filter(|ids| !ids.is_empty()).map(|ids| {
                        let card = ArtistCard::new(ctx, size - 22);
                        card.fill(ctx, name, &ids);
                        card.root.upcast()
                    })
                }
                Card::Mix(id) => {
                    let m = ctx.mixes.borrow().iter().find(|m| m.id == *id).cloned();
                    m.map(|m| {
                        let card = MixCard::new(ctx, size);
                        card.fill(ctx, &m);
                        card.root.upcast()
                    })
                }
                Card::Song(id) => {
                    let start = songs.iter().position(|s| s == id).unwrap_or(0);
                    song_card(ctx, *id, size, songs.clone(), start, &shelf.title)
                }
            };
            if let Some(w) = w {
                // Never stretched to share out spare width (a card's title
                // asks to expand, which would spread a short shelf out).
                w.set_hexpand(false);
                // The cover's Play button is for the pointer; by keyboard
                // the card opens, and Shift+F10 has Play.
                if matches!(card, Card::Album(_)) {
                    each_button(&w, &mut |b| {
                        if b.has_css_class("hp") {
                            b.set_focusable(false);
                        }
                    });
                }
                row.append(&w);
                cards.push(w);
            }
        }
        if cards.is_empty() {
            return None;
        }

        let sec = gtk::Box::new(gtk::Orientation::Vertical, 16);
        let head = gtk::Box::builder().spacing(4).build();
        let titles = gtk::Box::new(gtk::Orientation::Vertical, 2);
        titles.set_hexpand(true);
        let t = label(&shelf.title, &["section-title"]);
        t.set_accessible_role(gtk::AccessibleRole::Heading);
        t.set_wrap(true);
        t.set_ellipsize(gtk::pango::EllipsizeMode::None);
        titles.append(&t);
        let why = label(&shelf.reason, &["dim-label", "caption"]);
        why.set_wrap(true);
        why.set_ellipsize(gtk::pango::EllipsizeMode::None);
        titles.append(&why);
        if let Some(note) = &shelf.note {
            let n = label(note, &["caption-heading", "accent"]);
            n.set_wrap(true);
            n.set_ellipsize(gtk::pango::EllipsizeMode::None);
            titles.append(&n);
        }
        head.append(&titles);
        let back = arrow(
            "go-previous-symbolic",
            &format!("Scroll {} Back", shelf.title),
        );
        let fwd = arrow(
            "go-next-symbolic",
            &format!("Scroll {} Forward", shelf.title),
        );
        head.append(&back);
        head.append(&fwd);
        let target = match shelf.kind {
            "playing" => Target::Playing,
            kind => Target::Shelf(kind),
        };
        head.append(&less_menu(self, ctx, &sec, target, &shelf.title));
        sec.append(&head);

        let strip = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hscrollbar_policy(gtk::PolicyType::External)
            .child(&row)
            .css_classes(["shelf"])
            .build();
        forward_vertical_scroll(&strip, &self.root);
        let used = (self.used.clone(), format!("shelf:{}", shelf.kind));
        learn_from(ctx, &cards, used, shelf.kind);
        // Weak references throughout: the strip owns its adjustment, so a
        // strong one back to the strip (or its arrows) would keep the
        // whole shelf alive after Home is rebuilt.
        let adj = strip.hadjustment();
        let update = {
            let (back, fwd) = (back.downgrade(), fwd.downgrade());
            move |a: &gtk::Adjustment| {
                let (Some(back), Some(fwd)) = (back.upgrade(), fwd.upgrade()) else {
                    return;
                };
                // Phones: a swipe does it.
                let scrollable = a.upper() - a.page_size() > 1.0 && super::widgets::is_wide();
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
            let strip = strip.downgrade();
            b.connect_clicked(move |_| {
                let Some(strip) = strip.upgrade() else { return };
                let adj = strip.hadjustment();
                let to = (adj.value() + dir * adj.page_size() * 0.85)
                    .clamp(0.0, adj.upper() - adj.page_size());
                let a2 = adj.clone();
                let target = adw::CallbackAnimationTarget::new(move |v| a2.set_value(v));
                let anim = adw::TimedAnimation::new(&strip, adj.value(), to, 300, target);
                anim.set_easing(adw::Easing::EaseOutCubic);
                anim.play();
            });
        }
        sec.append(&strip);
        Some((sec, t))
    }
}

fn empty_page(title: &str, what: &str) -> adw::StatusPage {
    adw::StatusPage::builder()
        .icon_name("folder-music-symbolic")
        .title(title)
        .description(what)
        .build()
}

/// What a "More Options" menu is for.
#[derive(Clone)]
enum Target {
    /// A shelf of this kind.
    Shelf(&'static str),
    /// The row that follows the song.
    Playing,
    /// A pick in Right Now: (key, kind).
    Pick(String, &'static str),
}

/// What was taken out of the plan, for Undo.
enum Taken {
    Nothing,
    Shelf(usize, Shelf),
    Pick(usize, Hero),
}

impl HomePage {
    /// Out of the plan too, so a redraw doesn't bring it back.
    fn take(&self, target: &Target) -> Taken {
        let mut plan = self.plan.borrow_mut();
        let Some(plan) = plan.as_mut() else {
            return Taken::Nothing;
        };
        match target {
            Target::Shelf(kind) => match plan.shelves.iter().position(|s| s.kind == *kind) {
                Some(i) => Taken::Shelf(i, plan.shelves.remove(i)),
                None => Taken::Nothing,
            },
            Target::Pick(key, _) => match plan.heroes.iter().position(|h| h.key == *key) {
                Some(i) => Taken::Pick(i, plan.heroes.remove(i)),
                None => Taken::Nothing,
            },
            Target::Playing => Taken::Nothing,
        }
    }

    fn put_back(&self, taken: &Taken) {
        let mut plan = self.plan.borrow_mut();
        let Some(plan) = plan.as_mut() else { return };
        match taken {
            Taken::Shelf(i, s) => plan.shelves.insert((*i).min(plan.shelves.len()), s.clone()),
            Taken::Pick(i, h) => plan.heroes.insert((*i).min(plan.heroes.len()), h.clone()),
            Taken::Nothing => {}
        }
    }
}

/// Move the keyboard on before `part` goes away: to what follows it, or
/// what came before.
fn focus_beyond(part: &gtk::Widget) {
    let next = std::iter::successors(part.next_sibling(), |w| w.next_sibling());
    let before = std::iter::successors(part.prev_sibling(), |w| w.prev_sibling());
    let to: Vec<gtk::Widget> = next.chain(before).filter(|w| w.is_visible()).collect();
    // Once the menu has closed and handed the focus back.
    glib::idle_add_local_once(move || {
        for w in to {
            if w.child_focus(gtk::DirectionType::TabForward) {
                break;
            }
        }
    });
}

/// A "More Options" menu: hides `part` now and keeps it out, with Undo.
fn less_menu(
    home: &Rc<HomePage>,
    ctx: &Rc<Ctx>,
    part: &impl IsA<gtk::Widget>,
    target: Target,
    title: &str,
) -> gtk::MenuButton {
    let tip = format!("More Options for {title}");
    let menu = gio::Menu::new();
    if matches!(target, Target::Pick(..)) {
        menu.append(Some("Hide This Pick"), Some("home.hide"));
    }
    menu.append(Some("Show Less Like This"), Some("home.less"));
    let button = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .tooltip_text(&tip)
        .menu_model(&menu)
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    button.update_property(&[gtk::accessible::Property::Label(&tip)]);
    let group = gio::SimpleActionGroup::new();
    for name in ["hide", "less"] {
        let action = gio::SimpleAction::new(name, None);
        let hide_only = name == "hide";
        let (me, c, target) = (Rc::downgrade(home), ctx.clone(), target.clone());
        let (part, title) = (part.as_ref().downgrade(), title.to_string());
        action.connect_activate(move |_, _| {
            let (Some(me), Some(part)) = (me.upgrade(), part.upgrade()) else {
                return;
            };
            // What to remember, and how to say it.
            let (key, kind, said) = match &target {
                Target::Shelf(kind) if ALWAYS.contains(kind) => (
                    Some(format!("shelf:{kind}")),
                    None,
                    format!("“{title}” hidden for a month"),
                ),
                Target::Shelf(kind) => (
                    None,
                    Some(*kind),
                    format!("Home will show less like “{title}”"),
                ),
                Target::Playing => (None, None, "Hidden until your next visit".to_string()),
                Target::Pick(key, _) if hide_only => (
                    Some(key.clone()),
                    None,
                    format!("“{title}” hidden for a month"),
                ),
                Target::Pick(_, kind) => {
                    let what = match *kind {
                        "hero-album" => "albums",
                        "hero-artist" => "artists",
                        "hero-mix" => "mixes",
                        _ => "songs",
                    };
                    (
                        None,
                        Some(*kind),
                        format!("Right now will show fewer {what}"),
                    )
                }
            };
            let apply = {
                let (c, key) = (c.clone(), key.clone());
                move |on: bool| {
                    if let Some(key) = &key {
                        c.home_hide(key, on);
                    }
                    if let Some(kind) = kind {
                        c.home_less(kind, on);
                    }
                }
            };
            apply(true);
            if matches!(target, Target::Playing) {
                me.hide_playing.set(true);
            }
            let taken = me.take(&target);
            // A pick leaves the banner; a shelf just steps out of sight.
            focus_beyond(&part);
            let in_banner = part.parent().and_downcast::<adw::Carousel>().map(|car| {
                let at = (0..car.n_pages())
                    .find(|i| car.nth_page(*i) == part)
                    .unwrap_or(0);
                car.remove(&part);
                (car, at)
            });
            if in_banner.is_none() {
                part.set_visible(false);
            }
            let toast = crate::ui::common::undo_toast(&said);
            let (me, part, target) = (Rc::downgrade(&me), part.clone(), target.clone());
            toast.connect_button_clicked(move |_| {
                apply(false);
                if let Some(me) = me.upgrade() {
                    me.put_back(&taken);
                    if matches!(target, Target::Playing) {
                        me.hide_playing.set(false);
                    }
                }
                match &in_banner {
                    Some((car, at)) => car.insert(&part, (*at).min(car.n_pages()) as i32),
                    None => part.set_visible(true),
                }
            });
            c.ui().add_toast(toast);
        });
        group.add_action(&action);
    }
    button.insert_action_group("home", Some(&group));
    button
}

fn arrow(icon_name: &str, tip: &str) -> gtk::Button {
    let b = gtk::Button::builder()
        .icon_name(icon_name)
        .tooltip_text(tip)
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    b.update_property(&[gtk::accessible::Property::Label(tip)]);
    b
}

/// How long the pick showing has been there, for its dot to fill up.
#[derive(Default)]
struct Turn {
    page: Cell<u32>,
    /// From 0 to 1, when the next one comes.
    gone: Cell<f64>,
    /// No next one is coming by itself: the dot is simply full.
    still: Cell<bool>,
}

impl Turn {
    fn start(&self, page: u32) {
        self.page.set(page);
        self.gone.set(0.0);
    }
}

/// The banner's page indicator: a dot for each pick, and the one showing
/// stretched into a pill, so shape says it as well as colour. The pill fills
/// until the next pick comes, then shrinks back to a dot.
fn page_dots(carousel: &adw::Carousel, turn: &Rc<Turn>) -> gtk::DrawingArea {
    const DOT: f64 = 6.0;
    const GAP: f64 = 8.0;
    const STRETCH: f64 = 18.0;
    let width = |n: u32| (n as f64 * DOT + n.saturating_sub(1) as f64 * GAP + STRETCH) as i32;
    let area = gtk::DrawingArea::builder()
        .accessible_role(gtk::AccessibleRole::Presentation)
        .content_height(DOT as i32)
        .content_width(width(carousel.n_pages()))
        .valign(gtk::Align::Center)
        .build();
    let (car, turn) = (carousel.downgrade(), turn.clone());
    area.set_draw_func(move |area, cr, _, _| {
        let Some(car) = car.upgrade() else { return };
        let (at, c) = (car.position(), area.color());
        let mut x = 0.0;
        for i in 0..car.n_pages() {
            let here = (1.0 - (at - i as f64).abs()).max(0.0);
            let w = DOT + STRETCH * here;
            let pill = |w: f64, alpha: f64| {
                let r = DOT / 2.0;
                cr.new_sub_path();
                cr.arc(x + r, r, r, 0.5 * PI, 1.5 * PI);
                cr.arc(x + w - r, r, r, 1.5 * PI, 0.5 * PI);
                cr.close_path();
                let alpha = alpha * c.alpha() as f64;
                cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, alpha);
                let _ = cr.fill();
            };
            // The control edge's grey, and ink for the page you're on.
            let rest = if c.red() > 0.5 { 0.32 } else { 0.5 };
            if turn.still.get() {
                pill(w, rest + (1.0 - rest) * here);
            } else {
                pill(w, rest);
                let gone = turn.gone.get();
                if i == turn.page.get() && gone > 0.0 {
                    // It comes in softly, and fades as the pill shrinks.
                    pill(DOT + (w - DOT) * gone, (gone * 20.0).min(1.0) * here);
                }
            }
            x += w + GAP;
        }
    });
    let a = area.downgrade();
    carousel.connect_position_notify(move |_| {
        if let Some(a) = a.upgrade() {
            a.queue_draw();
        }
    });
    let a = area.downgrade();
    carousel.connect_n_pages_notify(move |c| {
        if let Some(a) = a.upgrade() {
            a.set_content_width(width(c.n_pages()));
            a.queue_draw();
        }
    });
    area
}

/// Every button inside `w`, including `w` itself.
fn each_button(w: &gtk::Widget, f: &mut impl FnMut(&gtk::Button)) {
    if let Some(b) = w.downcast_ref::<gtk::Button>() {
        f(b);
    }
    let mut child = w.first_child();
    while let Some(c) = child {
        each_button(&c, f);
        child = c.next_sibling();
    }
}

/// Count it when you play or open something from a shelf (by pointer,
/// touch or keyboard), once per visit (`once`: the page's counted set and
/// this part's key in it). `parts` are the cards, or the boxes
/// round the buttons: a click on the space between them says nothing. The
/// watching is done from around each button, so it happens before the
/// button acts and what it starts counts as from here.
fn learn_from(
    ctx: &Rc<Ctx>,
    parts: &[gtk::Widget],
    once: (Rc<RefCell<HashSet<String>>>, String),
    kind: &'static str,
) {
    let used = {
        let c = ctx.clone();
        let (counted, key) = once;
        let key = Rc::new(key);
        move || {
            if counted.borrow_mut().insert(key.to_string()) {
                c.home_used(kind);
            }
        }
    };
    for part in parts {
        let click = gtk::GestureClick::new();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let u = used.clone();
        click.connect_released(move |_, _, _, _| u());
        part.add_controller(click);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let u = used.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            use gtk::gdk::Key;
            if matches!(key, Key::Return | Key::KP_Enter | Key::space) {
                u();
            }
            glib::Propagation::Proceed
        });
        part.add_controller(keys);
    }
}

/// Seconds each "Right Now" pick stays before the next slides in.
const BANNER_SECS: f64 = 8.0;

/// "Right Now": the picks as a banner that slides to the next one every
/// few seconds (not while the pointer or keyboard is on it, nor while Home
/// is out of sight, the window isn't active or motion is reduced). Swipe, the
/// dots or the arrows move it by hand, and then it stays put for this visit.
/// The pause button stops it for good, until you press it again.
fn banner(home: &Rc<HomePage>, ctx: &Rc<Ctx>, heroes: &[Hero]) -> Option<gtk::Widget> {
    let carousel = adw::Carousel::builder()
        .spacing(16)
        .allow_scroll_wheel(false)
        .reveal_duration(200)
        // Rounded at its edges too, so a card sliding past keeps its
        // corners.
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["hero-banner"])
        .build();
    // (page, key, kind), to count the picks you actually see.
    let mut pages: Vec<(glib::WeakRef<gtk::Widget>, String, &'static str)> = Vec::new();
    for hero in heroes {
        let Some((w, title, buttons)) = hero_card(ctx, hero) else {
            continue;
        };
        learn_from(
            ctx,
            &buttons,
            (home.used.clone(), hero.key.clone()),
            hero.kind,
        );
        let page = gtk::Overlay::builder().child(&w).hexpand(true).build();
        pages.push((
            page.upcast_ref::<gtk::Widget>().downgrade(),
            hero.key.clone(),
            hero.kind,
        ));
        let target = Target::Pick(hero.key.clone(), hero.kind);
        let menu = less_menu(home, ctx, &page, target, &title);
        menu.set_halign(gtk::Align::End);
        menu.set_valign(gtk::Align::Start);
        menu.set_margin_top(8);
        menu.set_margin_end(8);
        page.add_overlay(&menu);
        carousel.append(&page);
    }
    if carousel.n_pages() == 0 {
        return None;
    }
    let over = gtk::Overlay::builder().child(&carousel).build();
    let root = gtk::Box::new(gtk::Orientation::Vertical, 8);

    // Pause, then dots with arrows either side for the keyboard and the
    // pointer.
    let foot = gtk::Box::builder().spacing(8).build();
    let prev = arrow("go-previous-symbolic", "Previous Pick");
    let next = arrow("go-next-symbolic", "Next Pick");
    let turn = Rc::new(Turn::default());
    let dots = page_dots(&carousel, &turn);
    // Nothing moves with motion reduced, so nothing to pause.
    let pause = arrow("media-playback-pause-symbolic", "Pause Picks");
    pause.set_visible(carousel.settings().is_gtk_enable_animations());
    foot.append(&pause);
    foot.append(&prev);
    foot.append(&dots);
    foot.append(&next);
    foot.set_visible(carousel.n_pages() > 1);
    // On the line of a pick's buttons, at its end; under the banner where
    // that's too narrow for both.
    foot.set_halign(gtk::Align::Center);
    let below = Rc::new(Cell::new(true));
    let (o, r, f) = (over.downgrade(), root.downgrade(), foot.downgrade());
    let place = move |under: bool| {
        let (Some(o), Some(r), Some(f)) = (o.upgrade(), r.upgrade(), f.upgrade()) else {
            return;
        };
        if below.replace(under) == under {
            return;
        }
        if under {
            o.remove_overlay(&f);
            f.set_halign(gtk::Align::Center);
            f.set_valign(gtk::Align::Center);
            r.append(&f);
        } else {
            r.remove(&f);
            f.set_halign(gtk::Align::End);
            f.set_valign(gtk::Align::End);
            o.add_overlay(&f);
        }
    };
    let watch = SizeWatch::new(&over, move |w, _| place(w < 760));
    root.append(&watch);
    root.append(&foot);
    let step = |car: &adw::Carousel, by: i32| {
        let n = car.n_pages() as i32;
        if n > 1 {
            let at = (car.position().round() as i32 + by).rem_euclid(n);
            car.scroll_to(&car.nth_page(at as u32), true);
        }
    };
    let car = carousel.clone();
    prev.connect_clicked(move |_| step(&car, -1));
    let car = carousel.clone();
    next.connect_clicked(move |_| step(&car, 1));
    // Pages removed (Show Less) or put back: dots only when there's a choice.
    let (f, t) = (foot.downgrade(), turn.clone());
    carousel.connect_n_pages_notify(move |c| {
        t.start(c.position().round() as u32);
        if let Some(f) = f.upgrade() {
            f.set_visible(c.n_pages() > 1);
        }
    });

    // Held still while you're on it; once you've moved it, left where it is.
    let held = Rc::new(Cell::new(false));
    let paused = Rc::new(Cell::new(
        ctx.db.setting("home.banner-paused").as_deref() == Some("yes"),
    ));
    let by_hand = Rc::new(Cell::new(false));
    let paint = {
        let (pause, paused, by_hand) = (pause.downgrade(), paused.clone(), by_hand.clone());
        Rc::new(move || {
            let Some(pause) = pause.upgrade() else { return };
            let (icon_name, name) = if paused.get() || by_hand.get() {
                ("media-playback-start-symbolic", "Play Picks")
            } else {
                ("media-playback-pause-symbolic", "Pause Picks")
            };
            pause.set_icon_name(icon_name);
            pause.set_tooltip_text(Some(name));
            pause.update_property(&[gtk::accessible::Property::Label(name)]);
        })
    };
    paint();
    {
        let (c, paused, by_hand) = (ctx.clone(), paused.clone(), by_hand.clone());
        let (turn, paint) = (turn.clone(), paint.clone());
        pause.connect_clicked(move |_| {
            let stop = !(paused.get() || by_hand.get());
            paused.set(stop);
            by_hand.set(false);
            turn.gone.set(0.0);
            c.db.set_setting("home.banner-paused", if stop { "yes" } else { "no" });
            paint();
        });
    }
    let hover = gtk::EventControllerMotion::new();
    let (h1, h2) = (held.clone(), held.clone());
    hover.connect_enter(move |_, _, _| h1.set(true));
    hover.connect_leave(move |_| h2.set(false));
    root.add_controller(hover);
    // The page Raag itself asked for; arriving anywhere else was by hand.
    let expected = Rc::new(Cell::new(None::<u32>));
    let t = turn.clone();
    let (e, hand, paint2) = (expected.clone(), by_hand.clone(), paint.clone());
    let (me, c) = (Rc::downgrade(home), ctx.clone());
    // The first pick is seen with the banner; the others as they come.
    if let Some((page, key, kind)) = pages.first().cloned() {
        home.unseen.borrow_mut().push((page, key, kind));
    }
    carousel.connect_page_changed(move |car, page| {
        t.start(page);
        if e.take() != Some(page) {
            hand.set(true);
            paint2();
        }
        let Some(me) = me.upgrade() else { return };
        if page < car.n_pages() {
            let shown = car.nth_page(page);
            if let Some((_, key, kind)) = pages
                .iter()
                .find(|(w, _, _)| w.upgrade().as_ref() == Some(&shown))
                && car.is_mapped()
            {
                me.mark_seen(&c, vec![(key.clone(), kind)]);
            }
        }
    });
    let (car, r, d) = (carousel.downgrade(), root.downgrade(), dots.downgrade());
    glib::spawn_future_local(async move {
        let mut before = std::time::Instant::now();
        let mut sliding = 0.0;
        // Often enough for the dot to fill smoothly; seldom while nothing
        // moves.
        let mut pause_ms = 50;
        loop {
            glib::timeout_future(std::time::Duration::from_millis(pause_ms)).await;
            let (Some(car), Some(root), Some(dots)) = (car.upgrade(), r.upgrade(), d.upgrade())
            else {
                break;
            };
            let past = before.elapsed().as_secs_f64().min(0.25);
            before = std::time::Instant::now();
            let reduced = !root.settings().is_gtk_enable_animations();
            let focused = root
                .root()
                .and_then(|w| w.focus())
                .is_some_and(|f| f.is_ancestor(&root));
            let window = root.root().and_downcast::<gtk::Window>();
            let away = !window.as_ref().is_some_and(|w| w.is_active());
            let still = paused.get() || by_hand.get() || reduced || focused || away;
            if turn.still.replace(still) != still {
                dots.queue_draw();
            }
            let n = car.n_pages();
            if still || !car.is_mapped() || held.get() || n < 2 {
                pause_ms = 250;
                continue;
            }
            pause_ms = 50;
            // The next one is sliding in.
            if expected.get().is_some() {
                sliding += past;
                if sliding > 2.0 {
                    // It never arrived (Home was left meanwhile).
                    expected.set(None);
                    turn.start(car.position().round() as u32);
                }
                continue;
            }
            turn.gone
                .set((turn.gone.get() + past / BANNER_SECS).min(1.0));
            dots.queue_draw();
            if turn.gone.get() >= 1.0 {
                sliding = 0.0;
                expected.set(Some((car.position().round() as u32 + 1) % n));
                step(&car, 1);
            }
        }
    });
    Some(root.upcast())
}

/// What a Right Now card shows.
struct HeroInfo {
    art: gtk::Widget,
    title: String,
    subtitle: String,
    /// (icon, text): year, how many songs, how long.
    facts: Vec<(&'static str, String)>,
    ids: Vec<i64>,
    open: Rc<dyn Fn()>,
    /// Its colours, behind the words.
    ground: Ground,
}

/// "Right Now": a card like an album page's header — a colour band with
/// the cover overlapping its edge, the title, facts, and Play / Shuffle /
/// Radio below.
/// (card, its title, the parts holding its buttons).
type HeroCard = (gtk::Widget, String, [gtk::Widget; 2]);

fn hero_card(ctx: &Rc<Ctx>, hero: &Hero) -> Option<HeroCard> {
    let size = BAND_ART;
    let lib = ctx.lib.borrow();
    let cover_of = |t: Option<&crate::library::Track>| {
        let cover = CoverThumb::new(size);
        if let Some(t) = t {
            cover.load(ctx, t);
        }
        cover.frame.clone().upcast::<gtk::Widget>()
    };
    let info = match &hero.card {
        Card::Album(key) => {
            let a = lib.album(key)?;
            let first = a.tracks.first().and_then(|id| lib.get(*id));
            let mut facts = Vec::new();
            if let Some(y) = a.year {
                facts.push(("x-office-calendar-symbolic", y.to_string()));
            }
            facts.push(("audio-x-generic-symbolic", plural(a.tracks.len(), "song")));
            facts.push((
                "preferences-system-time-symbolic",
                super::widgets::total_length(ctx, &a.tracks),
            ));
            let (c, k) = (ctx.clone(), key.clone());
            HeroInfo {
                art: cover_of(first),
                title: a.title.clone(),
                subtitle: a.artist.clone(),
                facts,
                ids: a.tracks.clone(),
                open: Rc::new(move || c.ui().show_album(&c, &k)),
                ground: Ground::of_track(ctx, first),
            }
        }
        Card::Artist(name) => {
            let a = lib.artist(name)?;
            let first = a.tracks.first().and_then(|id| lib.get(*id));
            let cover = CoverThumb::new(size);
            if let Some(t) = first {
                ctx.show_artist_picture(&cover, &a.name, Some(t));
            }
            let art = cover.frame.clone().upcast::<gtk::Widget>();
            art.add_css_class("round");
            let albums = lib
                .albums
                .iter()
                .filter(|al| al.tracks.iter().any(|id| a.tracks.contains(id)))
                .count();
            let (c, n) = (ctx.clone(), name.clone());
            HeroInfo {
                art,
                title: a.name.clone(),
                subtitle: "Artist".into(),
                facts: vec![
                    ("audio-x-generic-symbolic", plural(a.tracks.len(), "song")),
                    ("media-optical-symbolic", plural(albums, "album")),
                    (
                        "preferences-system-time-symbolic",
                        super::widgets::total_length(ctx, &a.tracks),
                    ),
                ],
                ids: a.tracks.clone(),
                open: Rc::new(move || c.ui().show_artist(&c, &n)),
                ground: ctx.artist_ground(&a.name, first),
            }
        }
        Card::Mix(id) => {
            let m = ctx.mixes.borrow().iter().find(|m| m.id == *id).cloned()?;
            let facts = vec![
                ("audio-x-generic-symbolic", plural(m.tracks.len(), "song")),
                (
                    "preferences-system-time-symbolic",
                    super::widgets::total_length(ctx, &m.tracks),
                ),
            ];
            drop(lib);
            let art = mosaic(ctx, &m.tracks, size, &[]);
            let (c, i) = (ctx.clone(), id.clone());
            let card = hero_layout(
                ctx,
                hero,
                HeroInfo {
                    art: art.upcast(),
                    title: m.name.clone(),
                    subtitle: m.artists.clone(),
                    facts,
                    ids: m.tracks.clone(),
                    open: Rc::new(move || c.ui().show_mix(&c, &i)),
                    ground: Ground::of_songs(ctx, &m.tracks),
                },
            );
            return Some((card.0, m.name.clone(), card.1));
        }
        Card::Song(id) => {
            let t = lib.get(*id)?;
            let mut facts = Vec::new();
            if let Some(y) = t.year {
                facts.push(("x-office-calendar-symbolic", y.to_string()));
            }
            facts.push((
                "preferences-system-time-symbolic",
                fmt_length(t.duration_ms),
            ));
            let (c, key) = (ctx.clone(), crate::library::album_key(t));
            HeroInfo {
                art: cover_of(Some(t)),
                title: t.title.clone(),
                subtitle: t.artist_line(),
                facts,
                ids: vec![t.id],
                open: Rc::new(move || c.ui().show_album(&c, &key)),
                ground: Ground::of_track(ctx, Some(t)),
            }
        }
    };
    drop(lib);
    let title = info.title.clone();
    let card = hero_layout(ctx, hero, info);
    Some((card.0, title, card.1))
}

/// Facts in a chip ("2016 | 3 songs | 9 min"), each with its icon. The last
/// of three (and its line) is handed back too, to step aside on small
/// windows.
pub fn fact_chip(facts: &[(&'static str, String)]) -> (gtk::Box, Vec<gtk::Widget>) {
    let row = gtk::Box::builder()
        .spacing(8)
        .halign(gtk::Align::Start)
        .css_classes(["hero-facts"])
        .build();
    let mut last: Vec<gtk::Widget> = Vec::new();
    for (i, (icon_name, text)) in facts.iter().enumerate() {
        let sep = (i > 0).then(|| {
            let s = gtk::Separator::new(gtk::Orientation::Vertical);
            s.set_valign(gtk::Align::Center);
            s
        });
        if let Some(sep) = &sep {
            row.append(sep);
        }
        let f = gtk::Box::builder().spacing(4).build();
        f.append(
            &gtk::Image::builder()
                .icon_name(*icon_name)
                .pixel_size(14)
                .build(),
        );
        f.append(&gtk::Label::new(Some(text)));
        row.append(&f);
        if i == facts.len() - 1 && i > 1 {
            last.push(f.upcast());
            last.extend(sep.map(|s| s.upcast()));
        }
    }
    (row, last)
}

fn hero_layout(ctx: &Rc<Ctx>, hero: &Hero, info: HeroInfo) -> (gtk::Widget, [gtk::Widget; 2]) {
    let HeroInfo {
        art,
        title,
        subtitle,
        facts,
        ids,
        open,
        ground,
    } = info;
    art.add_css_class("card-cover");
    let open_art = gtk::Button::builder()
        .child(&art)
        .css_classes(["flat", "hero-art"])
        .tooltip_text(format!("Open {title}"))
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Start)
        .build();
    open_art.update_property(&[gtk::accessible::Property::Label(&format!("Open {title}"))]);
    let o = open.clone();
    open_art.connect_clicked(move |_| o());

    // On the band: why, the title, who, and the facts, one line each, so
    // every card in the banner is as tall at any width (the banner can't
    // follow text that wraps); what doesn't fit ends in "…".
    let top = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let one_line = |text: &str, classes: &[&str]| {
        let l = label(text, classes);
        l.set_max_width_chars(1);
        l.set_hexpand(true);
        l.set_tooltip_text(Some(text));
        l
    };
    let why = one_line(
        &format!("Right now · {}", hero.reason),
        &["dim-label", "kicker"],
    );
    // Clear of the ⋮ in the corner.
    on_width(&why, |w, wide| {
        gtk::prelude::WidgetExt::set_margin_end(w, if wide { 0 } else { 24 })
    });
    top.append(&why);
    let t = one_line(&title, &["detail-title"]);
    t.set_accessible_role(gtk::AccessibleRole::Heading);
    top.append(&t);
    top.append(&one_line(&subtitle, &["body-17"]));
    let (fact_row, last_fact) = fact_chip(&facts);
    top.append(&fact_row);

    // Below the band: what to do. On small windows Shuffle and Radio show
    // only their icons (their names move to tooltips).
    let ids = Rc::new(ids);
    let buttons = band_buttons(ctx, &ids, &title, "Play", ids.len() > 1);

    // A box of its own round the cover, for what Home learns.
    let art_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
    art_slot.append(&open_art);
    let card = band_layout(BandParts {
        slot: art_slot.clone().upcast(),
        art,
        words: top,
        title: t,
        buttons: buttons.clone(),
        aside: last_fact,
        ground,
    });
    (card.upcast(), [art_slot.upcast(), buttons.upcast()])
}

/// The picture on a band, on wide windows.
pub const BAND_ART: i32 = 176;

/// What goes on a band and under it.
pub struct BandParts {
    /// The picture, and what it sits in (itself, or a button round it).
    pub slot: gtk::Widget,
    pub art: gtk::Widget,
    pub words: gtk::Box,
    pub title: gtk::Label,
    pub buttons: gtk::Box,
    /// Steps aside on phones.
    pub aside: Vec<gtk::Widget>,
    /// The colours behind it all.
    pub ground: Ground,
}

/// What a band offers: play it, shuffle it, or go on from its first song.
/// On phones the last two show only their icons.
pub fn band_buttons(
    ctx: &Rc<Ctx>,
    ids: &Rc<Vec<i64>>,
    source: &str,
    play_label: &str,
    with_shuffle: bool,
) -> gtk::Box {
    let buttons = gtk::Box::builder().spacing(8).build();
    let play = pill(Some("play"), play_label, true);
    play.add_css_class("lg");
    let (c, i, src) = (ctx.clone(), ids.clone(), source.to_string());
    play.connect_clicked(move |_| c.play_ids(i.to_vec(), 0, &src));
    buttons.append(&play);
    if with_shuffle {
        let shuffle = pill(Some("shuffle"), "Shuffle", false);
        shuffle.add_css_class("lg");
        squeeze(&shuffle, true);
        let (c, i, src) = (ctx.clone(), ids.clone(), source.to_string());
        shuffle.connect_clicked(move |_| c.shuffle_ids(&i, &src));
        buttons.append(&shuffle);
    }
    if let Some(&seed) = ids.first() {
        let radio = pill(Some("radio"), "Radio", false);
        radio.add_css_class("lg");
        squeeze(&radio, true);
        let c = ctx.clone();
        radio.connect_clicked(move |_| c.start_radio(seed));
        buttons.append(&radio);
    }
    buttons
}

/// A band of colour with words on it and a picture over its lower edge, and
/// the buttons below. On phones it's all inside the band.
pub fn band_layout(parts: BandParts) -> gtk::Overlay {
    let BandParts {
        slot,
        art,
        words,
        title,
        buttons,
        aside,
        ground,
    } = parts;
    words.set_valign(gtk::Align::Center);
    words.set_hexpand(true);
    let line = gtk::Box::builder().spacing(16).build();
    line.append(&words);
    let inner = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(24)
        .build();
    inner.append(&line);
    let band = gtk::Overlay::builder()
        .child(&ground)
        .css_classes(["hero"])
        .build();
    band.add_overlay(&inner);
    band.set_measure_overlay(&inner, true);
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(16)
        .valign(gtk::Align::Start)
        .build();
    column.append(&band);
    let root = gtk::Overlay::builder().child(&column).build();
    on_width(&root, move |root, wide| {
        let Some(root) = root.downcast_ref::<gtk::Overlay>() else {
            return;
        };
        if let Some(p) = slot.parent() {
            match p.downcast_ref::<gtk::Box>() {
                Some(b) => b.remove(&slot),
                None => root.remove_overlay(&slot),
            }
        }
        if let Some(p) = buttons.parent().and_downcast::<gtk::Box>() {
            p.remove(&buttons);
        }
        resize_art(&art, if wide { BAND_ART } else { 112 });
        slot.set_halign(gtk::Align::Start);
        slot.set_valign(if wide {
            gtk::Align::Start
        } else {
            gtk::Align::Center
        });
        let edge = if wide { 24 } else { 0 };
        slot.set_margin_start(edge);
        slot.set_margin_top(edge);
        // Past the picture.
        let beside = BAND_ART + 48;
        inner.set_margin_start(if wide { beside } else { 16 });
        inner.set_margin_end(if wide { 64 } else { 16 });
        let v = if wide { 24 } else { 16 };
        inner.set_margin_top(v);
        inner.set_margin_bottom(v);
        words.set_spacing(if wide { 8 } else { 4 });
        buttons.set_margin_start(if wide { beside } else { 0 });
        if let Some(play) = buttons.first_child() {
            play.set_hexpand(!wide);
        }
        for w in &aside {
            w.set_visible(wide);
        }
        if wide {
            title.remove_css_class("small");
            root.add_overlay(&slot);
            column.append(&buttons);
        } else {
            title.add_css_class("small");
            line.prepend(&slot);
            inner.append(&buttons);
        }
    });
    root
}

/// "A line for today": the line, the song, and a way to hear it from there.
/// It stays as it is all day, also while its song plays.
fn fill_line(ctx: &Rc<Ctx>, slot: &gtk::Box, line: &crate::app::home::Line) {
    clear(slot);
    let Some(t) = ctx.lib.borrow().get(line.track_id).cloned() else {
        return;
    };
    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .build();
    on_width(&body, |b, wide| {
        let m = if wide { 24 } else { 16 };
        b.set_margin_top(m);
        b.set_margin_bottom(m);
        b.set_margin_start(m);
        b.set_margin_end(m);
    });
    body.append(&label("A line for today", &["kicker", "dim-label"]));
    // In quotes, unless the line has its own.
    let quoted = if line.text.contains(['"', '“', '”']) {
        line.text.clone()
    } else {
        format!("“{}”", line.text)
    };
    let words = label(&quoted, &["section-title"]);
    words.set_wrap(true);
    words.set_ellipsize(gtk::pango::EllipsizeMode::None);
    words.set_selectable(true);
    body.append(&words);
    // Lyrics → Script set to Latin or Both: the line in Latin letters too.
    let script = ctx.choice(
        super::lyrics::SCRIPT.0,
        &super::lyrics::SCRIPT.1,
        super::lyrics::SCRIPT.2,
    );
    let latin = (script != "Original" && crate::smart::translit::has_indic(&line.text))
        .then(|| crate::smart::translit::line_to_latin(&line.text));
    if let Some(l) = &latin {
        let w = label(l, &["title-4", "dim-label"]);
        w.set_wrap(true);
        w.set_ellipsize(gtk::pango::EllipsizeMode::None);
        w.set_selectable(true);
        body.append(&w);
    }
    let from = label(
        &format!("{} — {}", t.title, t.artist_line()),
        &["dim-label", "caption"],
    );
    from.set_wrap(true);
    from.set_ellipsize(gtk::pango::EllipsizeMode::None);
    body.append(&from);
    // One above the other where they don't fit side by side.
    let buttons = adw::WrapBox::builder()
        .child_spacing(8)
        .line_spacing(8)
        .margin_top(8)
        .build();
    let song = pill(Some("play"), "Play Song", false);
    let (c, id, title) = (ctx.clone(), t.id, t.title.clone());
    song.connect_clicked(move |_| {
        c.home_used("line");
        c.play_ids(vec![id], 0, &title);
    });
    song.add_css_class("lg");
    buttons.append(&song);
    let play = pill(None, "Play From This Line", false);
    let (c, id, ms, title) = (ctx.clone(), t.id, line.ms, t.title.clone());
    play.connect_clicked(move |_| c.play_from(id, ms, &title));
    play.add_css_class("lg");
    buttons.append(&play);
    body.append(&buttons);
    let card = gtk::Box::builder().css_classes(["card"]).build();
    card.append(&body);
    slot.append(&card);
}

/// A song on a shelf: its cover, title and artist; plays the shelf from it.
fn song_card(
    ctx: &Rc<Ctx>,
    id: i64,
    size: i32,
    songs: Rc<Vec<i64>>,
    start: usize,
    source: &str,
) -> Option<gtk::Widget> {
    let t = ctx.lib.borrow().get(id).cloned()?;
    let cover = CoverThumb::new(size);
    cover.frame.add_css_class("card-cover");
    cover.load(ctx, &t);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let art = gtk::Overlay::builder().child(&cover.frame).build();
    art.add_overlay(&playing_badge(ctx, id));
    body.append(&art);
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(0)
        .margin_top(8)
        .margin_start(0)
        .margin_end(0)
        .build();
    let title = label(&t.title, &["card-title"]);
    title.set_max_width_chars(1);
    text.append(&title);
    let artist = label(&t.artist_line(), &["dim-label", "caption-13"]);
    artist.set_max_width_chars(1);
    text.append(&artist);
    body.append(&text);
    let b = gtk::Button::builder()
        .child(&body)
        .css_classes(["card-body", "flat"])
        .tooltip_text(format!("Play {} — {}", t.title, t.artist_line()))
        .build();
    b.set_size_request(size, -1);
    let (c, src) = (ctx.clone(), source.to_string());
    b.connect_clicked(move |_| {
        c.play_or_toggle(&songs, start, &src);
        // Not when it only paused a song from somewhere else.
        if *c.source.borrow() == src {
            c.queue_is_raags();
        }
    });
    attach_track_menu(&b, &t);
    let card = gtk::Box::builder()
        .css_classes(["card"])
        .halign(gtk::Align::Start)
        .build();
    card.append(&b);
    Some(card.upcast())
}

/// Vertical wheel and touchpad scrolling over a sideways shelf scrolls
/// the page, so a shelf under the pointer doesn't stop you.
fn forward_vertical_scroll(strip: &gtk::ScrolledWindow, page: &gtk::ScrolledWindow) {
    let wheel = gtk::EventControllerScroll::new(
        gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::KINETIC,
    );
    wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
    let coast: Rc<RefCell<Option<gtk::TickCallbackId>>> = Rc::default();
    let vertical = Rc::new(Cell::new(false));
    // A touchpad gesture keeps the direction it started in, so drifting a
    // little sideways mid-scroll doesn't catch on the shelf.
    let axis: Rc<Cell<Option<bool>>> = Rc::default();
    let stop = {
        let coast = coast.clone();
        move || {
            if let Some(id) = coast.borrow_mut().take() {
                id.remove();
            }
        }
    };
    let (s, v, a) = (stop.clone(), vertical.clone(), axis.clone());
    wheel.connect_scroll_begin(move |_| {
        s();
        v.set(false);
        a.set(None);
    });
    let a = axis.clone();
    wheel.connect_scroll_end(move |_| a.set(None));
    let (p, s, v) = (page.clone(), stop.clone(), vertical.clone());
    wheel.connect_scroll(move |ctl, dx, dy| {
        let wheel = ctl.unit() == gtk::gdk::ScrollUnit::Wheel;
        let up_down = if wheel {
            dy.abs() > dx.abs()
        } else {
            match axis.get() {
                Some(v) => v,
                None if dx == 0.0 && dy == 0.0 => return glib::Propagation::Proceed,
                None => {
                    let v = dy.abs() >= dx.abs();
                    axis.set(Some(v));
                    v
                }
            }
        };
        if !up_down {
            return glib::Propagation::Proceed;
        }
        s();
        v.set(true);
        let adj = p.vadjustment();
        // GTK's wheel step: a notch moves page height^(2/3).
        let step = if wheel {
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
