//! Home: planned fresh on each visit (smart/home.rs). "Right Now" at the
//! top with its reasons, "A Line for Today" from a song you love, then
//! shelves picked and ordered by what you play from them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use super::common::{CoverThumb, label};
use super::widgets::*;
use crate::app::{Ctx, now};
use crate::smart::home::{Card, Hero, Plan, Shelf};

/// A visit is new when you come back after this long.
const AWAY_SECS: i64 = 15 * 60;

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
    /// The parts that change while you look.
    live: RefCell<Option<Live>>,
    /// The clock and the now-playing watcher are set up.
    hooked: Cell<bool>,
}

/// The parts of the page that change while you look at it.
struct Live {
    /// "Because You're Playing…", following the current song.
    playing: gtk::Box,
    playing_for: Cell<Option<i64>>,
    line: RefCell<Option<LineUi>>,
}

/// Today's line, lit up while its song plays.
struct LineUi {
    track: i64,
    words: gtk::Label,
    /// The line being sung, crossfading as the song goes on.
    sung: gtk::Stack,
    lines: Vec<(u64, String)>,
    hook_ms: u64,
    at: Cell<Option<usize>>,
    /// Lyrics → Script is Latin: the sung line in Latin letters.
    latin: bool,
}

impl HomePage {
    pub fn new() -> Rc<Self> {
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(32)
            .margin_top(24)
            .margin_bottom(56)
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
            live: RefCell::default(),
            hooked: Cell::new(false),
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

    pub fn unload(&self) {
        self.live.replace(None);
        clear(&self.content);
    }

    pub fn refresh(self: &Rc<Self>, ctx: &Rc<Ctx>) {
        let visit = self.new_visit.replace(false) || self.plan.borrow().is_none();
        if visit {
            let plan = crate::debug::timed("home: plan", || ctx.plan_home());
            self.plan.replace(Some(plan));
            self.line.replace(None);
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
    }

    /// The song changed: the row that follows it, and today's line.
    fn follow(&self, ctx: &Rc<Ctx>, cur: Option<i64>) {
        let live = self.live.borrow();
        let Some(live) = live.as_ref() else { return };
        if live.playing_for.replace(cur) == cur {
            return;
        }
        if let Some(l) = live.line.borrow().as_ref()
            && Some(l.track) != cur
        {
            l.words.remove_css_class("accent");
            l.sung.set_visible(false);
            l.at.set(None);
        }
        clear(&live.playing);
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
        let shelf = Shelf {
            kind: "playing",
            title: format!("Because You're Playing {title}"),
            reason: "Songs that go with it, changing as you listen".into(),
            cards: ids.into_iter().take(12).map(Card::Song).collect(),
            note: None,
        };
        if let Some(w) = self.shelf(ctx, &shelf) {
            live.playing.append(&w);
        }
    }

    /// Where the song is: light up today's line while it's sung.
    pub fn position(&self, ctx: &Ctx, pos_ms: u64) {
        let live = self.live.borrow();
        let Some(live) = live.as_ref() else { return };
        let line = live.line.borrow();
        let Some(l) = line.as_ref() else { return };
        if ctx.player.current() != Some(l.track) {
            return;
        }
        let at = l.lines.iter().rposition(|(ms, _)| *ms <= pos_ms);
        if l.at.replace(at) == at {
            return;
        }
        let Some(i) = at else { return };
        let (ms, text) = &l.lines[i];
        if *ms == l.hook_ms {
            l.words.add_css_class("accent");
        } else {
            l.words.remove_css_class("accent");
        }
        // Two labels, taking turns, so each new line crossfades in.
        let name = if i % 2 == 0 { "a" } else { "b" };
        if let Some(lbl) = l.sung.child_by_name(name).and_downcast::<gtk::Label>() {
            if l.latin && crate::smart::translit::has_indic(text) {
                lbl.set_label(&crate::smart::translit::line_to_latin(text));
            } else {
                lbl.set_label(text);
            }
        }
        l.sung.set_visible(!text.trim().is_empty());
        l.sung.set_visible_child_name(name);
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
            line: RefCell::default(),
        }));

        if ctx.lib.borrow().visible().next().is_none() {
            let empty = adw::StatusPage::builder()
                .icon_name("folder-music-symbolic")
                .title("No Music Yet")
                .description("Add a music folder in Preferences, and Home fills up as you listen.")
                .build();
            self.content.append(&empty);
            return;
        }

        if let Some(banner) = banner(ctx, &plan.heroes) {
            self.content.append(&banner);
        }
        // Filled in when today's line is found.
        let slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
        slot.set_widget_name("line-slot");
        self.content.append(&slot);
        if let Some(line) = self.line.borrow().as_ref() {
            self.set_line(fill_line(ctx, &slot, line));
        }
        self.content.append(&playing);
        self.follow(ctx, ctx.player.current());
        // On a new visit, the first shelf now and the rest one at a time
        // once the page shows (below the fold, and idle work comes after
        // drawing), so switching to Home isn't held up by them. A refresh
        // of the page in view builds them all at once, so it keeps its
        // scroll position.
        let mut shelves = plan.shelves.clone().into_iter();
        let first = if progressive { 1 } else { usize::MAX };
        for shelf in shelves.by_ref().take(first) {
            if let Some(w) = self.shelf(ctx, &shelf) {
                self.content.append(&w);
            }
        }
        let rest = RefCell::new(shelves);
        let generation = self.render.get();
        let (me, c) = (Rc::downgrade(self), ctx.clone());
        glib::idle_add_local(move || {
            let Some(me) = me.upgrade().filter(|m| m.render.get() == generation) else {
                return glib::ControlFlow::Break;
            };
            let Some(shelf) = rest.borrow_mut().next() else {
                return glib::ControlFlow::Break;
            };
            if let Some(w) = me.shelf(&c, &shelf) {
                me.content.append(&w);
            }
            glib::ControlFlow::Continue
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

    fn set_line(&self, ui: Option<LineUi>) {
        if let Some(live) = self.live.borrow().as_ref() {
            live.line.replace(ui);
        }
    }

    /// Look for today's line off the main loop, then show it.
    fn find_line(self: &Rc<Self>, ctx: &Rc<Ctx>) {
        let (me, c) = (Rc::downgrade(self), ctx.clone());
        glib::spawn_future_local(async move {
            let Some(line) = c.line_for_today().await else {
                return;
            };
            let Some(me) = me.upgrade() else { return };
            me.line.replace(Some(line.clone()));
            // Into the page that's showing, if it has a place for it.
            let mut child = me.content.first_child();
            while let Some(w) = child {
                if w.widget_name() == "line-slot"
                    && w.is_visible()
                    && let Ok(slot) = w.clone().downcast::<gtk::Box>()
                {
                    me.set_line(fill_line(&c, &slot, &line));
                }
                child = w.next_sibling();
            }
        });
    }

    /// A titled row of cards that scrolls sideways, with arrows.
    fn shelf(&self, ctx: &Rc<Ctx>, shelf: &Shelf) -> Option<gtk::Box> {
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
            .spacing(16)
            .halign(gtk::Align::Start)
            .build();
        on_width(&row, |r, wide| {
            if let Some(r) = r.downcast_ref::<gtk::Box>() {
                r.set_spacing(if wide { 16 } else { 10 });
            }
        });
        let size = 156;
        let mut n = 0;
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
                row.append(&w);
                n += 1;
            }
        }
        if n == 0 {
            return None;
        }

        let sec = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let head = gtk::Box::builder().spacing(6).build();
        let titles = gtk::Box::new(gtk::Orientation::Vertical, 2);
        titles.set_hexpand(true);
        let t = label(&shelf.title, &["title-3"]);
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
        head.append(&less_menu(ctx, &sec, shelf.kind, &shelf.title));
        sec.append(&head);

        let strip = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hscrollbar_policy(gtk::PolicyType::External)
            .child(&row)
            .css_classes(["shelf"])
            .build();
        forward_vertical_scroll(&strip, &self.root);
        learn_from(ctx, &strip, shelf.kind);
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
        Some(sec)
    }
}

/// A menu with "Show Less Like This": hides `part` now, and Home shows
/// that kind less from then on. Undo brings it back.
fn less_menu(
    ctx: &Rc<Ctx>,
    part: &impl IsA<gtk::Widget>,
    kind: &'static str,
    title: &str,
) -> gtk::MenuButton {
    let tip = format!("More Options for {title}");
    let menu = gio::Menu::new();
    menu.append(Some("Show Less Like This"), Some("home.less"));
    let button = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .tooltip_text(&tip)
        .menu_model(&menu)
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    button.update_property(&[gtk::accessible::Property::Label(&tip)]);
    let action = gio::SimpleAction::new("less", None);
    let (c, part, title) = (ctx.clone(), part.as_ref().downgrade(), title.to_string());
    action.connect_activate(move |_, _| {
        c.home_less(kind, true);
        let Some(part) = part.upgrade() else { return };
        // Whatever's around it moves up (a banner page leaves the banner);
        // Undo puts it back.
        let hidden = part;
        let in_banner = hidden.parent().and_downcast::<adw::Carousel>().map(|car| {
            let at = (0..car.n_pages())
                .find(|i| car.nth_page(*i) == hidden)
                .unwrap_or(0);
            car.remove(&hidden);
            (car, at)
        });
        if in_banner.is_none() {
            hidden.set_visible(false);
        }
        let toast = adw::Toast::builder()
            .title(glib::markup_escape_text(&format!(
                "Home will show less like “{title}”"
            )))
            .button_label("Undo")
            .timeout(5)
            .build();
        let c2 = c.clone();
        toast.connect_button_clicked(move |_| {
            c2.home_less(kind, false);
            match &in_banner {
                Some((car, at)) => car.insert(&hidden, (*at).min(car.n_pages()) as i32),
                None => hidden.set_visible(true),
            }
        });
        c.ui().add_toast(toast);
    });
    let group = gio::SimpleActionGroup::new();
    group.add_action(&action);
    button.insert_action_group("home", Some(&group));
    button
}

fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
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

/// Count it when you play or open something from a shelf (by pointer,
/// touch or keyboard), once per visit.
fn learn_from(ctx: &Rc<Ctx>, strip: &impl IsA<gtk::Widget>, kind: &'static str) {
    let done = Rc::new(Cell::new(false));
    let used = {
        let (c, done) = (ctx.clone(), done.clone());
        move || {
            if !done.replace(true) {
                c.home_used(kind);
            }
        }
    };
    let click = gtk::GestureClick::new();
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let u = used.clone();
    click.connect_released(move |_, _, _, _| u());
    strip.add_controller(click);
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, _| {
        use gtk::gdk::Key;
        if matches!(key, Key::Return | Key::KP_Enter | Key::space) {
            used();
        }
        glib::Propagation::Proceed
    });
    strip.add_controller(keys);
}

/// Seconds each "Right Now" pick stays before the next slides in.
const BANNER_SECS: u32 = 8;

/// "Right Now": the picks as a banner that slides to the next one every
/// few seconds (not while the pointer or keyboard is on it, nor while Home
/// is out of sight). Swipe, the dots or the arrows move it by hand.
fn banner(ctx: &Rc<Ctx>, heroes: &[Hero]) -> Option<gtk::Widget> {
    let carousel = adw::Carousel::builder()
        .spacing(16)
        .allow_scroll_wheel(false)
        .reveal_duration(200)
        // Rounded at its edges too, so a card sliding past keeps its
        // corners.
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["hero-banner"])
        .build();
    for hero in heroes {
        let Some(w) = hero_card(ctx, hero) else {
            continue;
        };
        learn_from(ctx, &w, hero.kind);
        let page = gtk::Overlay::builder().child(&w).hexpand(true).build();
        let menu = less_menu(ctx, &page, hero.kind, "Right Now");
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
    let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
    root.append(&carousel);

    // Dots, with arrows either side for the keyboard and the pointer.
    let foot = gtk::Box::builder()
        .spacing(10)
        .halign(gtk::Align::Center)
        .build();
    let prev = arrow("go-previous-symbolic", "Previous Pick");
    let next = arrow("go-next-symbolic", "Next Pick");
    let dots = adw::CarouselIndicatorDots::builder()
        .carousel(&carousel)
        .build();
    prev.set_margin_end(8);
    next.set_margin_start(8);
    foot.append(&prev);
    foot.append(&dots);
    foot.append(&next);
    foot.set_visible(carousel.n_pages() > 1);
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
    let f = foot.downgrade();
    carousel.connect_n_pages_notify(move |c| {
        if let Some(f) = f.upgrade() {
            f.set_visible(c.n_pages() > 1);
        }
    });

    // Held still while you're on it; moved on by hand, the wait starts over.
    let held = Rc::new(Cell::new(false));
    let since = Rc::new(Cell::new(0u32));
    let hover = gtk::EventControllerMotion::new();
    let (h1, h2) = (held.clone(), held.clone());
    hover.connect_enter(move |_, _, _| h1.set(true));
    hover.connect_leave(move |_| h2.set(false));
    root.add_controller(hover);
    let focus = gtk::EventControllerFocus::new();
    let s = since.clone();
    focus.connect_enter(move |_| s.set(0));
    root.add_controller(focus);
    let s = since.clone();
    carousel.connect_page_changed(move |_, _| s.set(0));
    let car = carousel.downgrade();
    let r = root.downgrade();
    glib::timeout_add_seconds_local(1, move || {
        let (Some(car), Some(root)) = (car.upgrade(), r.upgrade()) else {
            return glib::ControlFlow::Break;
        };
        let focused = root
            .root()
            .and_then(|w| w.focus())
            .is_some_and(|f| f.is_ancestor(&root));
        if !car.is_mapped() || held.get() || focused {
            since.set(0);
            return glib::ControlFlow::Continue;
        }
        since.set(since.get() + 1);
        if since.get() >= BANNER_SECS {
            since.set(0);
            step(&car, 1);
        }
        glib::ControlFlow::Continue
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
    /// The cover's colours, for the band when Album Colours is on.
    palette: Option<crate::color::Palette>,
}

/// "2m 53s", "38 min", "2 h 5 min".
fn length(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..600 => format!("{}m {}s", s / 60, s % 60),
        600..3600 => format!("{} min", s / 60),
        _ => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
}

/// "Right Now": a card like an album page's header — a colour band with
/// the cover overlapping its edge, the title, facts, and Play / Shuffle /
/// Radio below.
fn hero_card(ctx: &Rc<Ctx>, hero: &Hero) -> Option<gtk::Widget> {
    let size = 200;
    let lib = ctx.lib.borrow();
    let total = |ids: &[i64]| {
        ids.iter()
            .filter_map(|id| lib.get(*id))
            .map(|t| t.duration_ms)
            .sum::<u64>()
    };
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
            facts.push(("audio-x-generic-symbolic", plural(a.tracks.len(), "track")));
            facts.push(("preferences-system-time-symbolic", length(total(&a.tracks))));
            let (c, k) = (ctx.clone(), key.clone());
            HeroInfo {
                art: cover_of(first),
                title: a.title.clone(),
                subtitle: a.artist.clone(),
                facts,
                ids: a.tracks.clone(),
                open: Rc::new(move || c.ui().show_album(&c, &k)),
                palette: first.map(|t| t.palette),
            }
        }
        Card::Artist(name) => {
            let a = lib.artist(name)?;
            let first = a.tracks.first().and_then(|id| lib.get(*id));
            let art = cover_of(first);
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
                    ("preferences-system-time-symbolic", length(total(&a.tracks))),
                ],
                ids: a.tracks.clone(),
                open: Rc::new(move || c.ui().show_artist(&c, &n)),
                palette: first.map(|t| t.palette),
            }
        }
        Card::Mix(id) => {
            let m = ctx.mixes.borrow().iter().find(|m| m.id == *id).cloned()?;
            let palette = m
                .tracks
                .first()
                .and_then(|id| lib.get(*id))
                .map(|t| t.palette);
            let facts = vec![
                ("audio-x-generic-symbolic", plural(m.tracks.len(), "song")),
                ("preferences-system-time-symbolic", length(total(&m.tracks))),
            ];
            drop(lib);
            let art = mosaic(ctx, &m.tracks, size, &[]);
            let (c, i) = (ctx.clone(), id.clone());
            return Some(hero_layout(
                ctx,
                hero,
                HeroInfo {
                    art: art.upcast(),
                    title: m.name.clone(),
                    subtitle: m.artists.clone(),
                    facts,
                    ids: m.tracks.clone(),
                    open: Rc::new(move || c.ui().show_mix(&c, &i)),
                    palette,
                },
            ));
        }
        Card::Song(id) => {
            let t = lib.get(*id)?;
            let mut facts = Vec::new();
            if let Some(y) = t.year {
                facts.push(("x-office-calendar-symbolic", y.to_string()));
            }
            facts.push(("preferences-system-time-symbolic", length(t.duration_ms)));
            let (c, key) = (ctx.clone(), crate::library::album_key(t));
            HeroInfo {
                art: cover_of(Some(t)),
                title: t.title.clone(),
                subtitle: t.artist_line(),
                facts,
                ids: vec![t.id],
                open: Rc::new(move || c.ui().show_album(&c, &key)),
                palette: Some(t.palette),
            }
        }
    };
    drop(lib);
    Some(hero_layout(ctx, hero, info))
}

fn hero_layout(ctx: &Rc<Ctx>, hero: &Hero, info: HeroInfo) -> gtk::Widget {
    let HeroInfo {
        art,
        title,
        subtitle,
        facts,
        ids,
        open,
        palette,
    } = info;
    art.add_css_class("card-cover");
    let open_art = gtk::Button::builder()
        .child(&art)
        .css_classes(["flat", "hero-art"])
        .tooltip_text(format!("Open {title}"))
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Start)
        .build();
    let o = open.clone();
    open_art.connect_clicked(move |_| o());

    // On the band: why, the title, who, and the facts. One line each, so
    // every card in the banner is as tall at any width (the banner can't
    // follow text that wraps); what doesn't fit ends in "…".
    let top = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .build();
    let one_line = |text: &str, classes: &[&str]| {
        let l = label(text, classes);
        l.set_max_width_chars(1);
        l.set_hexpand(true);
        l.set_tooltip_text(Some(text));
        l
    };
    top.append(&one_line(
        &format!("Right Now · {}", hero.reason),
        &["caption-heading"],
    ));
    let t = one_line(&title, &["hero-title"]);
    t.set_accessible_role(gtk::AccessibleRole::Heading);
    top.append(&t);
    top.append(&one_line(&subtitle, &["title-4"]));
    let fact_row = gtk::Box::builder()
        .spacing(10)
        .halign(gtk::Align::Start)
        .margin_top(6)
        .css_classes(["hero-facts"])
        .build();
    // The last of three facts (and its line) steps aside on small windows.
    let mut last_fact: Vec<gtk::Widget> = Vec::new();
    for (i, (icon_name, text)) in facts.iter().enumerate() {
        let sep = (i > 0).then(|| gtk::Separator::new(gtk::Orientation::Vertical));
        if let Some(sep) = &sep {
            fact_row.append(sep);
        }
        let f = gtk::Box::builder().spacing(6).build();
        f.append(&gtk::Image::from_icon_name(icon_name));
        f.append(&gtk::Label::new(Some(text)));
        fact_row.append(&f);
        if i == facts.len() - 1 && i > 1 {
            last_fact.push(f.upcast());
            last_fact.extend(sep.map(|s| s.upcast()));
        }
    }
    top.append(&fact_row);

    // Below the band: what to do. On small windows Shuffle and Radio show
    // only their icons (their names move to tooltips).
    let buttons = gtk::Box::builder().spacing(10).margin_top(44).build();
    let mut squeeze: Vec<gtk::Button> = Vec::new();
    let ids = Rc::new(ids);
    let play = pill(Some("play"), "Play", true);
    let (c, i, src) = (ctx.clone(), ids.clone(), title.clone());
    play.connect_clicked(move |_| c.play_ids(i.to_vec(), 0, &src));
    buttons.append(&play);
    if ids.len() > 1 {
        let shuffle = pill(Some("shuffle"), "Shuffle", false);
        let (c, i, src) = (ctx.clone(), ids.clone(), title.clone());
        shuffle.connect_clicked(move |_| c.shuffle_ids(&i, &src));
        buttons.append(&shuffle);
        squeeze.push(shuffle);
    }
    if let Some(&seed) = ids.first() {
        let radio = pill(Some("radio"), "Radio", false);
        let c = ctx.clone();
        radio.connect_clicked(move |_| c.start_radio(seed));
        buttons.append(&radio);
        squeeze.push(radio);
    }

    let info = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .valign(gtk::Align::Center)
        .hexpand(true)
        .build();
    info.append(&top);
    info.append(&buttons);

    let body = gtk::Box::builder()
        .spacing(32)
        .margin_top(28)
        .margin_bottom(24)
        .margin_start(28)
        .margin_end(28)
        .build();
    body.append(&open_art);
    body.append(&info);
    // Cover above the words on small windows.
    let art_btn = open_art.clone();
    on_width(&body, move |b, wide| {
        if let Some(b) = b.downcast_ref::<gtk::Box>() {
            b.set_orientation(if wide {
                gtk::Orientation::Horizontal
            } else {
                gtk::Orientation::Vertical
            });
            b.set_spacing(if wide { 32 } else { 18 });
            let m = if wide { 28 } else { 16 };
            b.set_margin_start(m);
            b.set_margin_end(m);
        }
        art_btn.set_halign(if wide {
            gtk::Align::Start
        } else {
            gtk::Align::Center
        });
        for w in &last_fact {
            w.set_visible(wide);
        }
        for b in &squeeze {
            if let Some(l) = b
                .child()
                .and_then(|c| c.last_child())
                .and_downcast::<gtk::Label>()
            {
                l.set_visible(wide);
                let name = l.label().to_string();
                b.set_tooltip_text(Some(&name));
                b.update_property(&[gtk::accessible::Property::Label(&name)]);
            }
        }
    });

    // The band: from the top down to just under the facts, in the accent
    // colour (the cover's, with Album Colours), fading to the right.
    let band = gtk::DrawingArea::new();
    let top_w = top.downgrade();
    band.set_draw_func(move |area, cr, w, _| {
        let Some(top) = top_w.upgrade() else { return };
        let Some(bounds) = top.compute_bounds(area) else {
            return;
        };
        // Halfway between the facts and the buttons.
        let cut = (bounds.y() + bounds.height()) as f64 + 22.0;
        let grad = gtk::cairo::LinearGradient::new(0.0, 0.0, w as f64, cut);
        // Always the card's own cover colour (a decision of the app's
        // owner, 2026-11-20), from its colour into its depths.
        let rgba = |c: [f32; 3], a: f64| (c[0] as f64, c[1] as f64, c[2] as f64, a);
        let stops = match palette {
            // Album Colours: nearly solid, so the glow behind the page (the
            // playing song's colour) doesn't show through. It's always dark.
            Some(p) if crate::ui::album_colours() => [
                rgba(crate::color::tint(p.accent, 0.46, 0.13), 0.97),
                rgba(crate::color::tint(p.accent, 0.24, 0.06), 0.94),
            ],
            // Otherwise a softer fade that keeps the text readable: deep
            // in the dark style, light in the light one.
            Some(p) if adw::StyleManager::default().is_dark() => [
                rgba(crate::color::tint(p.accent, 0.42, 0.12), 0.9),
                rgba(crate::color::tint(p.accent, 0.30, 0.06), 0.35),
            ],
            Some(p) => [
                rgba(crate::color::tint(p.accent, 0.82, 0.09), 0.95),
                rgba(crate::color::tint(p.accent, 0.92, 0.04), 0.4),
            ],
            // No cover colours known: the accent colour, fading.
            None => {
                let a = adw::StyleManager::default().accent_color_rgba();
                let c = [a.red(), a.green(), a.blue()];
                [rgba(c, 0.55), rgba(c, 0.08)]
            }
        };
        for (at, (r, g, b, a)) in [0.0, 1.0].into_iter().zip(stops) {
            grad.add_color_stop_rgba(at, r, g, b, a);
        }
        // Rounded at the bottom too (the card is clear below the band).
        let (wf, r) = (w as f64, 12.0f64.min(cut / 2.0));
        let quarter = std::f64::consts::FRAC_PI_2;
        cr.new_path();
        cr.arc(wf - r, r, r, -quarter, 0.0);
        cr.arc(wf - r, cut - r, r, 0.0, quarter);
        cr.arc(r, cut - r, r, quarter, 2.0 * quarter);
        cr.arc(r, r, r, 2.0 * quarter, 3.0 * quarter);
        cr.close_path();
        let _ = cr.set_source(&grad);
        let _ = cr.fill();
    });
    let card = gtk::Overlay::builder()
        .child(&band)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["hero"])
        .build();
    card.add_overlay(&body);
    card.set_measure_overlay(&body, true);
    card.upcast()
}

/// "A Line for Today": the line, the song, and a way to hear it from there.
fn fill_line(ctx: &Rc<Ctx>, slot: &gtk::Box, line: &crate::app::home::Line) -> Option<LineUi> {
    clear(slot);
    let t = ctx.lib.borrow().get(line.track_id).cloned()?;
    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(18)
        .margin_end(18)
        .build();
    body.append(&label("A Line for Today", &["caption-heading", "accent"]));
    // In quotes, unless the line has its own.
    let quoted = if line.text.contains(['"', '“', '”']) {
        line.text.clone()
    } else {
        format!("“{}”", line.text)
    };
    let words = label(&quoted, &["title-2"]);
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
        &["dim-label"],
    );
    from.set_wrap(true);
    from.set_ellipsize(gtk::pango::EllipsizeMode::None);
    body.append(&from);
    // While the song plays: the line being sung right now.
    let sung = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(300)
        .hhomogeneous(false)
        .visible(false)
        .margin_top(8)
        .build();
    for name in ["a", "b"] {
        let l = label("", &["title-4"]);
        l.set_wrap(true);
        l.set_ellipsize(gtk::pango::EllipsizeMode::None);
        sung.add_named(&l, Some(name));
    }
    body.append(&sung);
    let buttons = gtk::Box::builder().spacing(8).margin_top(10).build();
    let song = pill(Some("play"), "Play Song", false);
    let (c, id, title) = (ctx.clone(), t.id, t.title.clone());
    song.connect_clicked(move |_| {
        c.home_used("line");
        c.play_ids(vec![id], 0, &title);
    });
    buttons.append(&song);
    let play = pill(None, "Play From This Line", false);
    let (c, id, ms, title) = (ctx.clone(), t.id, line.ms, t.title.clone());
    play.connect_clicked(move |_| c.play_from(id, ms, &title));
    buttons.append(&play);
    // One above the other on small windows.
    on_width(&buttons, |b, wide| {
        if let Some(b) = b.downcast_ref::<gtk::Box>() {
            b.set_orientation(if wide {
                gtk::Orientation::Horizontal
            } else {
                gtk::Orientation::Vertical
            });
            b.set_halign(if wide {
                gtk::Align::Fill
            } else {
                gtk::Align::Start
            });
        }
    });
    body.append(&buttons);
    let card = gtk::Box::builder().css_classes(["card"]).build();
    card.append(&body);
    slot.append(&card);
    Some(LineUi {
        track: t.id,
        words,
        sung,
        lines: line.lines.clone(),
        hook_ms: line.ms,
        at: Cell::new(None),
        latin: script == "Latin",
    })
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
    let body = gtk::Box::new(gtk::Orientation::Vertical, 4);
    body.append(&cover.frame);
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(1)
        .margin_top(6)
        .margin_start(2)
        .margin_end(2)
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
    b.connect_clicked(move |_| c.play_or_toggle(&songs, start, &src));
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
