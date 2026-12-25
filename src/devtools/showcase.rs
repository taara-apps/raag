//! `RAAG_PIECES=Showcase:<style>:<size>` (with RAAG_SNAPSHOT and a demo
//! library): every screen and every part of the interface as pictures, for
//! showing the design to someone. Styles: light, dark, album. Parts are cut
//! out of the same window and drawn at twice the size.

use adw::prelude::*;
use gtk::{glib, graphene};
use std::collections::HashSet;
use std::rc::Rc;

use crate::app::Ctx;

pub const SIZES: [(&str, i32, i32); 5] = [
    ("ultrawide", 2560, 1080),
    ("wide", 1920, 1080),
    ("desktop", 1200, 800),
    ("tablet", 760, 900),
    ("phone", 400, 820),
];

/// What to cut out, as small CSS-like selectors: name.class, .!class for
/// "without it", with ancestors before it.
const PARTS: &[(&str, &str)] = &[
    ("sidebar", ".sidebar-pane"),
    ("header-bar", "navigation-view headerbar"),
    ("right-now-banner", ".hero-banner"),
    ("right-now-card", ".hero"),
    ("right-now-facts", ".hero-facts"),
    ("shelf", ".shelf"),
    ("cover-card", ".card-body"),
    ("artist-card", ".artist-card"),
    ("detail-header", ".dhead"),
    ("song-table", ".track-table"),
    ("song-table-header", ".track-table header"),
    ("song-table-row", ".track-table listview row"),
    ("song-list", ".track-list"),
    ("song-row", ".track-list row"),
    ("player-bar", ".pbar"),
    ("player-bar-song-card", ".song-card"),
    ("orbit-bar", ".orbit"),
    ("seek-bar", ".pbar .seek-bar"),
    ("play-button", ".bar-play"),
    ("now-playing-tabs", ".np-head"),
    ("now-playing-seek-bar", ".np .seek-bar"),
    ("now-playing-play-button", ".np-play"),
    ("now-playing-volume", ".np scale"),
    ("queue-row", ".queue-list row.!queue-caption"),
    ("queue-panel", ".np-panel"),
    ("lyrics", ".lyr"),
    ("lyrics-sung-line", ".ly.cur"),
    ("now-playing-views", ".np-views"),
    ("song-details", ".np-details"),
    ("notice", ".notice"),
    ("toast", "toast"),
    ("search-field", "entry.search"),
    ("text-field", "row.entry"),
    ("selection-bar", "actionbar"),
    ("choice-switch", "toggle-group"),
    ("preferences-group", "preferencesgroup"),
    (
        "preferences-sidebar",
        "dialog navigation-split-view .navigation-sidebar",
    ),
    ("drop-down-row", "row.combo"),
    ("switch", "switch"),
    ("log-timeline", ".timeline"),
    ("empty-page", "statuspage"),
    ("primary-button", "button.suggested-action"),
];

/// Controls shown in each state they can be in.
const CONTROLS: &[(&str, &str)] = &[
    ("primary-button", "navigation-view button.suggested-action"),
    (
        "pill-button",
        "navigation-view .hero-banner button.image-text-button.!suggested-action",
    ),
    (
        "icon-button",
        "navigation-view headerbar button.image-button",
    ),
    ("play-button", ".bar-play"),
    ("player-icon-button", ".pbar button.fb"),
    ("sidebar-row", ".sidebar-pane row"),
    ("song-row", ".track-table listview row"),
];

fn matches(w: &gtk::Widget, selector: &str) -> bool {
    let one = |w: &gtk::Widget, s: &str| {
        let mut bits = s.split('.');
        let name = bits.next().unwrap_or_default();
        (name.is_empty() || w.css_name() == name)
            && bits.all(|c| match c.strip_prefix('!') {
                Some(not) => !w.has_css_class(not),
                None => w.has_css_class(c),
            })
    };
    let mut steps = selector.split(' ').rev();
    if !steps.next().is_some_and(|s| one(w, s)) {
        return false;
    }
    let mut at = w.parent();
    for step in steps {
        loop {
            let Some(p) = at else { return false };
            at = p.parent();
            if one(&p, step) {
                break;
            }
        }
    }
    true
}

/// Every widget on screen, front to back order not kept.
fn on_screen(root: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut out = Vec::new();
    let mut todo = vec![root.clone()];
    while let Some(w) = todo.pop() {
        if !w.is_mapped() {
            continue;
        }
        let mut c = w.last_child();
        while let Some(x) = c {
            c = x.prev_sibling();
            todo.push(x);
        }
        out.push(w);
    }
    out
}

struct Camera {
    ctx: Rc<Ctx>,
    dir: String,
    size: &'static str,
    pages: std::cell::Cell<u32>,
    parts: std::cell::RefCell<HashSet<String>>,
}

/// `RAAG_SCREENS_ONLY=1`: whole windows only, and no time to spare. Enough
/// to look over a change.
fn screens_only() -> bool {
    std::env::var_os("RAAG_SCREENS_ONLY").is_some()
}

async fn wait(ms: u64) {
    let ms = if screens_only() { ms * 2 / 5 } else { ms };
    glib::timeout_future(std::time::Duration::from_millis(ms)).await;
}

impl Camera {
    fn window(&self) -> gtk::Widget {
        self.ctx.ui().window.clone().upcast()
    }

    /// Save the whole window as it's next painted.
    async fn save(&self, scale: f32, path: String) {
        let win = self.ctx.ui().window.clone();
        let Some(clock) = win.frame_clock() else {
            return;
        };
        let (tx, rx) = async_channel::bounded::<()>(1);
        let done = std::cell::Cell::new(false);
        let id = clock.connect_after_paint(move |_| {
            if done.replace(true) {
                return;
            }
            let (w, h) = (win.width() as f32 * scale, win.height() as f32 * scale);
            let snap = gtk::Snapshot::new();
            gtk::WidgetPaintable::new(Some(&win)).snapshot(&snap, w as f64, h as f64);
            if let (Some(node), Some(renderer)) = (snap.to_node(), win.renderer()) {
                let whole = graphene::Rect::new(0.0, 0.0, w, h);
                let picture = renderer.render_texture(&node, Some(&whole));
                if let Err(e) = picture.save_to_png(&path) {
                    eprintln!("showcase: {path}: {e}");
                }
            }
            let _ = tx.try_send(());
        });
        self.ctx.ui().window.queue_draw();
        super::first_of(
            rx.recv(),
            glib::timeout_future(std::time::Duration::from_secs(8)),
        )
        .await;
        clock.disconnect(id);
    }

    /// Save parts right after a frame is drawn, while every widget still has
    /// its picture: in place with that much room around it, or on its own.
    async fn draw(&self, parts: Vec<(gtk::Widget, Option<f32>, String)>) {
        let win = self.ctx.ui().window.clone();
        let Some(clock) = win.frame_clock() else {
            return;
        };
        let parts: Vec<_> = parts
            .into_iter()
            .map(|(w, room, file)| {
                let r = room.and_then(|room| self.place(&w, room));
                (w, r, file)
            })
            .collect();
        let (tx, rx) = async_channel::bounded::<()>(1);
        let left = std::cell::RefCell::new(parts);
        let w2 = win.clone();
        let id = clock.connect_after_paint(move |_| {
            for (w, r, file) in left.borrow().iter() {
                match r {
                    Some(r) => Self::in_place(&w2, *r, file),
                    None => Self::alone(&w2, w, file),
                }
            }
            // Again on the next frame for any that weren't ready.
            left.borrow_mut()
                .retain(|(_, _, file)| !std::path::Path::new(file).exists());
            if left.borrow().is_empty() {
                let _ = tx.try_send(());
            } else {
                w2.queue_draw();
            }
        });
        win.queue_draw();
        super::first_of(
            rx.recv(),
            glib::timeout_future(std::time::Duration::from_secs(6)),
        )
        .await;
        clock.disconnect(id);
    }

    /// A widget where it is, with just enough around it for a focus ring.
    fn in_place(win: &adw::ApplicationWindow, r: graphene::Rect, path: &str) {
        let Some(renderer) = win.renderer() else {
            return;
        };
        let snap = gtk::Snapshot::new();
        let (ww, wh) = (win.width() as f64 * 2.0, win.height() as f64 * 2.0);
        gtk::WidgetPaintable::new(Some(win)).snapshot(&snap, ww, wh);
        let Some(node) = snap.to_node() else { return };
        let view = graphene::Rect::new(
            (r.x() * 2.0).floor().max(0.0),
            (r.y() * 2.0).floor().max(0.0),
            (r.width() * 2.0).ceil(),
            (r.height() * 2.0).ceil(),
        );
        if let Err(e) = renderer
            .render_texture(&node, Some(&view))
            .save_to_png(path)
        {
            eprintln!("showcase: {path}: {e}");
        }
    }

    /// A widget on its own, over the colour it sits on, twice the size.
    fn alone(win: &adw::ApplicationWindow, w: &gtk::Widget, path: &str) {
        const ROOM: f32 = 24.0;
        let (Some(at), Some(renderer)) = (w.compute_bounds(win), win.renderer()) else {
            return;
        };
        // The window's colour just inside its corner: rounded parts leave
        // that bare, and square ones have their own colour there.
        let snap = gtk::Snapshot::new();
        gtk::WidgetPaintable::new(Some(win)).snapshot(
            &snap,
            win.width() as f64,
            win.height() as f64,
        );
        let Some(behind) = snap.to_node() else { return };
        // (The window's own rounded corners are see-through: look further in.)
        let inset = if at.x() < 2.0 && at.y() < 2.0 {
            14.0
        } else {
            1.0
        };
        let x = (at.x() + inset).clamp(0.0, win.width() as f32 - 2.0);
        let y = (at.y() + inset).clamp(0.0, win.height() as f32 - 2.0);
        let dot = renderer.render_texture(&behind, Some(&graphene::Rect::new(x, y, 1.0, 1.0)));
        let mut px = [0u8; 4];
        dot.download(&mut px, 4);
        let [b, g, r, _] = px.map(|v| f32::from(v) / 255.0);

        let own = gtk::WidgetPaintable::new(Some(w));
        let empty = gtk::Snapshot::new();
        own.snapshot(&empty, 10.0, 10.0);
        if empty.to_node().is_none() {
            return;
        }
        let (ww, wh) = (own.intrinsic_width() as f32, own.intrinsic_height() as f32);
        let full = graphene::Rect::new(0.0, 0.0, (ww + 2.0 * ROOM) * 2.0, (wh + 2.0 * ROOM) * 2.0);
        let snap = gtk::Snapshot::new();
        snap.append_color(&gtk::gdk::RGBA::new(r, g, b, 1.0), &full);
        snap.translate(&graphene::Point::new(ROOM * 2.0, ROOM * 2.0));
        own.snapshot(&snap, ww as f64 * 2.0, wh as f64 * 2.0);
        if let Some(node) = snap.to_node()
            && let Err(e) = renderer
                .render_texture(&node, Some(&full))
                .save_to_png(path)
        {
            eprintln!("showcase: {path}: {e}");
        }
    }

    /// Where a widget is in the window, with a little room around it.
    fn place(&self, w: &gtk::Widget, room: f32) -> Option<graphene::Rect> {
        let win = self.window();
        let b = w.compute_bounds(&win)?;
        let whole = graphene::Rect::new(0.0, 0.0, win.width() as f32, win.height() as f32);
        let seen = b.intersection(&whole)?;
        // Mostly off screen: not a picture of it.
        let all = b.width() * b.height();
        if b.width() < 8.0 || b.height() < 4.0 || seen.width() * seen.height() < all * 0.5 {
            return None;
        }
        Some(seen.inset_r(-room, -room))
    }

    /// Demo songs live in a scratch folder: say ~/Music instead.
    fn tidy_paths(&self) {
        let Some(music) = super::music_dir() else {
            return;
        };
        let music = music.display().to_string();
        for w in on_screen(&self.window()) {
            if let Some(l) = w.downcast_ref::<gtk::Label>()
                && l.label().contains(&music)
            {
                l.set_label(&l.label().replace(&music, "~/Music"));
            }
            if let Some(r) = w.downcast_ref::<adw::ActionRow>() {
                let title = r.title().replace(&music, "~/Music");
                if title != r.title() {
                    r.set_title(&title);
                }
                if let Some(s) = r.subtitle()
                    && s.contains(&music)
                {
                    r.set_subtitle(&s.replace(&music, "~/Music"));
                }
            }
        }
    }

    /// The whole window, and any part not yet cut out at this size.
    async fn page(&self, name: &str) {
        self.tidy_paths();
        // Silent, but it should look like someone is listening.
        self.ctx.ui().bar.show_volume(0.7);
        self.ctx.ui().np.show_volume(0.7);
        wait(300).await;
        let n = self.pages.get() + 1;
        self.pages.set(n);
        let scale = if self.size.ends_with("wide") {
            1.0
        } else {
            2.0
        };
        let file = format!("{}/screens/{n:02}-{name}.png", self.dir);
        self.save(scale, file).await;
        if screens_only() {
            return;
        }
        let seen = on_screen(&self.window());
        // With the player or a dialog over the page, only what's in front.
        let front = |w: &gtk::Widget| {
            let under = |sel: &str| {
                let mut at = Some(w.clone());
                while let Some(x) = at {
                    if matches(&x, sel) {
                        return true;
                    }
                    at = x.parent();
                }
                false
            };
            if AdwApplicationWindowExt::visible_dialog(&self.ctx.ui().window).is_some() {
                return under("dialog");
            }
            !self.ctx.ui().debug_sheet().0 || under(".np")
        };
        let mut cuts = Vec::new();
        for (part, selector) in PARTS {
            if self.parts.borrow().contains(*part) {
                continue;
            }
            for w in &seen {
                if matches(w, selector) && front(w) && self.place(w, 0.0).is_some() {
                    self.parts.borrow_mut().insert(part.to_string());
                    let file = format!("{}/parts/{part}.png", self.dir);
                    let room = match *part {
                        "search-field" => Some(6.0),
                        "toast" => Some(0.0),
                        _ => None,
                    };
                    cuts.push((w.clone(), room, file));
                    break;
                }
            }
        }
        if !cuts.is_empty() {
            self.draw(cuts).await;
        }
    }

    /// The page, then the rest of it further down.
    /// The biggest area on screen that scrolls down.
    fn scroller(&self) -> Option<gtk::ScrolledWindow> {
        on_screen(&self.window())
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::ScrolledWindow>().ok())
            .filter(|s| {
                let a = s.vadjustment();
                a.upper() > a.page_size() + 40.0
            })
            .filter(|s| {
                AdwApplicationWindowExt::visible_dialog(&self.ctx.ui().window)
                    .is_none_or(|d| s.is_ancestor(&d))
            })
            .max_by_key(|s| s.width() * s.height())
    }

    /// The page's end.
    async fn end(&self, name: &str) {
        let Some(area) = self.scroller() else { return };
        let a = area.vadjustment();
        a.set_value(a.upper());
        wait(900).await;
        self.page(name).await;
        a.set_value(0.0);
        wait(300).await;
    }

    async fn scrolled(&self, name: &str) {
        self.page(name).await;
        let Some(area) = self.scroller() else { return };
        let a = area.vadjustment();
        for n in 2..=4 {
            let before = a.value();
            a.set_value(before + a.page_size() * 0.85);
            if a.value() <= before + 1.0 {
                break;
            }
            wait(900).await;
            self.page(&format!("{name}-{n}")).await;
        }
        a.set_value(0.0);
        wait(300).await;
    }

    async fn close_dialogs(&self) {
        while let Some(d) = AdwApplicationWindowExt::visible_dialog(&self.ctx.ui().window) {
            d.force_close();
            wait(500).await;
        }
    }

    async fn action(&self, name: &str) {
        gtk::prelude::ActionGroupExt::activate_action(&self.ctx.app, name, None);
        wait(1200).await;
    }

    /// A popover, which is a surface of its own.
    async fn popover(&self, pop: &gtk::Popover, name: &str) {
        wait(900).await;
        let (w, h) = (pop.width() as f64 * 2.0, pop.height() as f64 * 2.0);
        let snap = gtk::Snapshot::new();
        gtk::WidgetPaintable::new(Some(pop)).snapshot(&snap, w, h);
        if let (Some(node), Some(renderer)) = (snap.to_node(), pop.renderer()) {
            let file = format!("{}/menus/{name}.png", self.dir);
            let _ = renderer.render_texture(&node, None).save_to_png(file);
        }
        pop.popdown();
        wait(400).await;
    }

    async fn menu(&self, menu: &gtk::gio::MenuModel, name: &str) {
        let pop = gtk::PopoverMenu::from_model(Some(menu));
        crate::ui::menus::dress(&pop);
        pop.set_parent(&self.ctx.ui().bar.root);
        pop.set_has_arrow(false);
        pop.popup();
        self.popover(pop.upcast_ref(), name).await;
        pop.unparent();
    }

    /// Each control at rest, pointed at, pressed, focused and switched off.
    async fn states(&self) {
        use gtk::StateFlags as F;
        for (name, selector) in CONTROLS {
            let first = format!("{}/states/{name}-1-normal.png", self.dir);
            if std::path::Path::new(&first).exists() {
                continue;
            }
            let found = on_screen(&self.window()).into_iter().find(|w| {
                matches(w, selector)
                    && !w.state_flags().contains(F::SELECTED)
                    && self.place(w, 0.0).is_some()
            });
            let Some(w) = found else {
                eprintln!("showcase: no {name} on this page");
                continue;
            };
            for (state, flags) in [
                ("1-normal", F::empty()),
                ("2-hover", F::PRELIGHT),
                ("3-pressed", F::PRELIGHT | F::ACTIVE),
                ("4-focused", F::FOCUSED | F::FOCUS_VISIBLE),
                ("5-disabled", F::INSENSITIVE),
            ] {
                w.set_state_flags(flags, false);
                wait(450).await;
                let file = format!("{}/states/{name}-{state}.png", self.dir);
                self.draw(vec![(w.clone(), Some(6.0), file)]).await;
                w.unset_state_flags(flags);
            }
        }
    }
}

pub async fn run(ctx: &Rc<Ctx>, dir: &str, spec: &str) {
    let (style, size) = spec.split_once(':').unwrap_or((spec, "desktop"));
    let Some((size, w, h)) = SIZES.into_iter().find(|s| s.0 == size) else {
        return eprintln!("showcase: no size called {size}");
    };
    match style {
        "album" => ctx.set_album_colours(true),
        "light" | "dark" => {
            ctx.set_choice("style", if style == "dark" { "Dark" } else { "Light" });
            crate::ui::apply_style(ctx);
        }
        _ => return eprintln!("showcase: no style called {style}"),
    }
    for folder in ["screens", "parts", "menus", "states"] {
        let _ = std::fs::create_dir_all(format!("{dir}/{folder}"));
    }
    let cam = Camera {
        ctx: ctx.clone(),
        dir: dir.to_string(),
        size,
        pages: Default::default(),
        parts: Default::default(),
    };
    let small = size == "phone";
    let ui = ctx.ui();
    ui.window.set_default_size(w, h);
    wait(2000).await;

    // A song with lyrics plays, with a few of your own next.
    let ids: Vec<i64> = ctx.lib.borrow().visible().take(24).map(|t| t.id).collect();
    let song = ctx
        .lib
        .borrow()
        .visible()
        .find(|t| t.title == "Paper Moons")
        .map_or(ids[0], |t| t.id);
    let mut queue = vec![song];
    queue.extend(ids.iter().filter(|i| **i != song));
    ctx.play_ids(queue, 0, "All Songs");
    ctx.player.set_volume(0.0);
    ctx.player.enqueue(&ids[6..9]);
    wait(2500).await;

    ui.go_root(ctx, "home");
    wait(2000).await;
    if size == "desktop" && !screens_only() {
        cam.states().await;
        ui.go_root(ctx, "all");
        wait(1500).await;
        cam.states().await;
        ui.go_root(ctx, "home");
        wait(1500).await;
    }
    cam.scrolled("home").await;
    cam.end("home-listening").await;
    for (page, name) in [
        ("mixes", "mixes"),
        ("all", "songs"),
        ("albums", "albums"),
        ("artists", "artists"),
        ("favs", "favourites"),
    ] {
        ui.go_root(ctx, page);
        wait(1500).await;
        cam.page(name).await;
    }
    // What a finger can do on a phone.
    if size == "phone" {
        for (page, class, name) in [
            ("all", "track-list", "song"),
            ("albums", "card-gridview", "album"),
        ] {
            ui.go_root(ctx, page);
            wait(1200).await;
            let held = on_screen(&cam.window()).into_iter().find(|w| {
                crate::ui::menus::menu_of(w).is_some()
                    && matches(w, &format!(".{class} {}", w.css_name()))
                    && w.width() > 60
            });
            let Some(w) = held else {
                eprintln!("showcase: nothing to hold on {page}");
                continue;
            };
            let menu = crate::ui::menus::menu_of(&w).and_then(|make| make());
            if let Some(menu) = menu {
                eprintln!("showcase: lifts {}", crate::ui::lift::lift(&w, &menu));
                wait(900).await;
                cam.page(&format!("{name}-held")).await;
                let pop = on_screen(&cam.window())
                    .into_iter()
                    .find_map(|w| w.downcast::<gtk::PopoverMenu>().ok());
                match pop {
                    Some(p) => {
                        let at = p.compute_bounds(&cam.window());
                        eprintln!("showcase: its menu is at {at:?}");
                        p.popdown();
                    }
                    None => eprintln!("showcase: its menu is missing"),
                }
                wait(700).await;
                let left = on_screen(&cam.window())
                    .iter()
                    .any(|w| w.has_css_class("lift-card"));
                eprintln!("showcase: put back {}", !left);
            }
        }
        ui.go_root(ctx, "all");
        ui.pull.debug_pull(170.0);
        cam.page("pulled-down").await;
        ui.pull.let_go(ctx);
        wait(2500).await;
        cam.page("looked-for-music").await;
    }
    // Compact mode, which phones leave alone.
    ctx.set_pref_bool("compact", true);
    ui.apply_dense(ctx);
    for (page, name) in [
        ("home", "home-compact"),
        ("all", "songs-compact"),
        ("albums", "albums-compact"),
        ("favs", "favourites-compact"),
    ] {
        ui.go_root(ctx, page);
        wait(1500).await;
        cam.page(name).await;
    }
    ctx.set_pref_bool("compact", false);
    ui.apply_dense(ctx);
    let key = ctx.lib.borrow().albums.first().map(|a| a.key.clone());
    if let Some(key) = key {
        ui.show_album(ctx, &key);
        wait(1500).await;
        cam.page("album-page").await;
    }
    let artist = ctx.lib.borrow().artists.first().map(|a| a.name.clone());
    if let Some(a) = artist {
        ui.show_artist(ctx, &a);
        wait(1500).await;
        cam.scrolled("artist-page").await;
    }
    let mix = ctx.mixes.borrow().first().map(|m| m.id.clone());
    if let Some(m) = mix {
        ui.show_mix(ctx, &m);
        wait(1500).await;
        cam.page("mix-page").await;
    }
    let playlist = ctx.playlists.borrow().first().map(|p| p.id);
    if let Some(id) = playlist {
        ui.show_playlist(ctx, id, false);
        wait(1500).await;
        cam.page("playlist-page").await;
        let d = crate::ui::pages::add_songs_dialog(ctx, id, ui.window.upcast_ref());
        wait(1800).await;
        cam.page("add-songs").await;
        if let Some(d) = d {
            d.force_close();
        }
        wait(600).await;
    }

    // Search: something, and nothing.
    ui.debug_search("moon", false);
    wait(1500).await;
    cam.page("search").await;
    ui.chips().debug_choose("Songs");
    wait(1200).await;
    cam.page("search-only-songs").await;
    ui.chips().debug_choose("Albums");
    wait(1200).await;
    cam.page("search-only-albums").await;
    ui.chips().debug_choose("All");
    ui.debug_search("zzqqxx", false);
    wait(1500).await;
    cam.page("search-no-results").await;
    ui.debug_search("", false);
    wait(600).await;
    for q in ["karan", "chaand", "night drive"] {
        crate::ui::search::remember(ctx, q);
    }
    ui.toggle_search();
    wait(1200).await;
    cam.page("search-recent").await;
    ui.toggle_search();
    wait(800).await;

    // Letters down the side, and a long page further down.
    ui.go_root(ctx, "albums");
    wait(1000).await;
    ui.albums.debug_letter();
    wait(1000).await;
    cam.page("albums-letter").await;
    ui.go_root(ctx, "all");
    ui.sort_songs("title", false);
    wait(1500).await;
    cam.scrolled("songs-by-title").await;

    // Choosing songs.
    ui.go_root(ctx, "all");
    wait(1000).await;
    ui.debug_choose(&ctx.app, &[1, 2, 4]);
    wait(1000).await;
    cam.page("choosing").await;
    ui.exit_selection(&ctx.app);
    wait(500).await;
    cam.page("chose").await;

    // Getting around without the sidebar beside the page.
    if size == "tablet" {
        cam.action("toggle-sidebar").await;
        cam.page("sidebar-open").await;
        cam.action("toggle-sidebar").await;
    }
    if small {
        for (place, name) in [
            (crate::ui::orbit::Place::Library, "library"),
            (crate::ui::orbit::Place::Playlists, "playlists"),
        ] {
            ui.orbit_to(ctx, place);
            wait(1200).await;
            cam.page(name).await;
        }
        ui.go_root(ctx, "all");
        wait(1000).await;
    }

    // Merging artists: one, and Smart Merge.
    ui.go_root(ctx, "artists");
    wait(1000).await;
    cam.page("artists-header").await;
    // `RAAG_ARTIST_PHOTOS=1`: really look for photos (it asks the add-on `RAAG_ADDON`).
    if std::env::var_os("RAAG_ARTIST_PHOTOS").is_some() {
        ctx.set_pref_bool("offline", false);
        ctx.prefs
            .set_string("addon", &std::env::var("RAAG_ADDON").unwrap_or_default());
        ctx.apply_online();
        ctx.refresh_library_views();
        wait(40_000).await;
        cam.page("artists-photos").await;
        if let Some(d) = crate::ui::covers::choose(ctx, "Karan Aujla") {
            wait(1500).await;
            cam.page("choose-cover").await;
            d.force_close();
        }
        wait(1200).await;
        cam.page("artists-photo-undone").await;
        ctx.prefs.set_string("addon", "");
        ctx.set_pref_bool("offline", true);
        ctx.apply_online();
    }
    let first = ctx.lib.borrow().artists.first().map(|a| a.name.clone());
    if let Some(d) = first.and_then(|n| crate::ui::covers::choose(ctx, &n)) {
        wait(1500).await;
        cam.page("choose-cover").await;
        d.force_close();
        wait(500).await;
    }
    let busiest = {
        let lib = ctx.lib.borrow();
        let a = lib.artists.iter().max_by_key(|a| a.collaborators.len());
        a.map(|a| a.name.clone())
    };
    if let Some(d) = busiest.and_then(|n| crate::ui::merge::open(ctx, &n)) {
        wait(1500).await;
        cam.page("merge-artist").await;
        d.force_close();
        wait(500).await;
    }
    if let Some(d) = crate::ui::merge::smart(ctx) {
        wait(1500).await;
        cam.page("smart-merge").await;
        d.force_close();
        wait(500).await;
    }
    ui.go_root(ctx, "all");
    wait(800).await;

    // The full player.
    ctx.player.seek_ms(20_000);
    if small {
        ui.open_np(None);
        wait(1800).await;
        cam.page("now-playing").await;
    }
    // A song without lyrics: what to do about it.
    let bare = ctx.lib.borrow().get(ids[2]).cloned().map(|mut t| {
        t.path = "/nowhere/05 A Maid in the Meadow.flac".into();
        t
    });
    ui.open_np(Some("lyrics"));
    ui.np.lyrics.set_track(ctx, bare.as_ref());
    wait(1800).await;
    cam.page("now-playing-no-lyrics").await;
    ctx.sleep_own(25);
    wait(600).await;
    cam.page("now-playing-sleep-timer").await;
    ctx.sleep_off();
    ui.dismiss_toasts();
    // Online, Raag offers to look for them itself.
    ctx.set_pref_bool("offline", false);
    ui.np.lyrics.set_track(ctx, bare.as_ref());
    wait(1200).await;
    cam.page("now-playing-find-lyrics").await;
    // `RAAG_FIND_LYRICS=1`: really look (it asks lrclib.net).
    if std::env::var_os("RAAG_FIND_LYRICS").is_some()
        && let Some(t) = &bare
    {
        ctx.find_lyrics(t);
        ui.np.lyrics.set_track(ctx, bare.as_ref());
        wait(1200).await;
        cam.page("now-playing-looking").await;
        wait(12_000).await;
        ui.np.lyrics.set_track(ctx, bare.as_ref());
        wait(1200).await;
        cam.page("now-playing-looked").await;
    }
    ctx.set_pref_bool("offline", true);
    ui.np.lyrics.restyle(ctx);
    for (tab, name) in [
        ("lyrics", "now-playing-lyrics"),
        ("queue", "now-playing-queue"),
        ("details", "now-playing-details"),
    ] {
        ui.open_np(Some(tab));
        wait(1800).await;
        cam.page(name).await;
        if tab == "queue" {
            for (sub, name) in [
                ("related", "now-playing-related"),
                ("random", "now-playing-random"),
            ] {
                ui.np.set_queue_tab(sub);
                wait(1000).await;
                cam.page(name).await;
            }
            ui.np.set_queue_tab("queue");
            wait(600).await;
            ui.np.reorder.hold(1, 2);
            wait(500).await;
            cam.page("now-playing-queue-dragging").await;
            ui.np.reorder.release();
            wait(800).await;
            ui.undo();
            wait(300).await;
        }
    }
    ui.close_np();
    wait(1000).await;
    // The seek bar styles are all in the movement.
    if let Some(s) = gtk::Settings::default() {
        s.set_gtk_enable_animations(true);
    }
    for (style, name) in [
        (crate::app::ProgressStyle::Squiggle, "squiggle"),
        (crate::app::ProgressStyle::Live, "live"),
        (crate::app::ProgressStyle::Comet, "comet"),
        (crate::app::ProgressStyle::Shape, "shape"),
        (crate::app::ProgressStyle::Line, "line"),
    ] {
        if screens_only() {
            break;
        }
        ctx.set_progress_style(style);
        wait(1500).await;
        cam.cut(".pbar .seek-bar", &format!("seek-bar-{name}"))
            .await;
        ui.open_np(Some("details"));
        wait(1800).await;
        cam.cut(".np .seek-bar", &format!("now-playing-seek-bar-{name}"))
            .await;
        ui.close_np();
        wait(1000).await;
    }
    if let Some(s) = gtk::Settings::default() {
        s.set_gtk_enable_animations(false);
    }

    let favs = ctx.fav_ids();
    favs.iter().for_each(|id| ctx.toggle_fav(*id));
    ui.go_root(ctx, "favs");
    wait(1200).await;
    cam.page("no-favourites").await;
    favs.iter().for_each(|id| ctx.toggle_fav(*id));
    ui.go_root(ctx, "all");
    wait(1000).await;

    // Messages.
    ui.show_problem(
        "Couldn’t read your music folder",
        "The disk isn’t connected.",
    );
    ctx.add_to_queue(&ids[..1], "“Chaand Aaya”");
    wait(1200).await;
    cam.page("notice-and-toast").await;
    ui.clear_problem();
    crate::ui::drop::debug_show(true);
    wait(900).await;
    cam.page("dropping-music").await;
    crate::ui::drop::debug_show(false);
    ui.go_root(ctx, "home");
    // Let the toasts go before the dialogs.
    wait(6000).await;

    // Dialogs.
    for page in ["general", "library", "lyrics", "sidebar", "online", "log"] {
        if page == "log" {
            for _ in 0..3 {
                crate::log::warn("lyrics lookup failed: no connection");
            }
            crate::log::warn(
                "cannot read ~/Music/Sitara Collective/Rooftop Ragas/04 Monsoon.m4a: \
                 the file ends before its tags do, so it was left out of the library",
            );
            crate::log::info("listened to 5 songs");
        }
        let d = crate::ui::window::preferences(ctx, page);
        d.present(Some(&ui.window));
        wait(1400).await;
        cam.scrolled(&format!("preferences-{page}")).await;
        cam.close_dialogs().await;
    }
    let check = crate::ui::checkup::open(ctx, &ui.window);
    wait(1400).await;
    cam.page("library-check-up").await;
    let rows: Vec<adw::ActionRow> = on_screen(check.upcast_ref())
        .into_iter()
        .filter_map(|w| w.downcast::<adw::ActionRow>().ok())
        .filter(|r| r.is_activatable() && r.is_mapped())
        .collect();
    for (row, name) in rows
        .iter()
        .zip(["library-check-up-1", "library-check-up-2"])
    {
        adw::prelude::ActionRowExt::activate(row);
        wait(1200).await;
        cam.page(name).await;
        if let Some(nav) = on_screen(check.upcast_ref())
            .into_iter()
            .find_map(|w| w.downcast::<adw::NavigationView>().ok())
        {
            nav.pop();
        }
        wait(1200).await;
    }
    cam.close_dialogs().await;
    crate::ui::window::organize_dialog(ctx, &ui.window);
    wait(1200).await;
    cam.page("organize-library").await;
    cam.close_dialogs().await;
    for (name, n) in [("edit-details", 1), ("edit-details-of-several", 3)] {
        crate::ui::tageditor::open(ctx, &ids[..n]);
        wait(1800).await;
        cam.page(name).await;
        cam.close_dialogs().await;
    }
    gtk::prelude::ActionGroupExt::activate_action(
        &ctx.app,
        "playlist-new",
        Some(&(-1i64).to_variant()),
    );
    wait(1200).await;
    cam.page("new-playlist").await;
    cam.close_dialogs().await;
    for (action, name) in [
        ("about", "about"),
        ("shortcuts", "keyboard-shortcuts"),
        ("whats-new", "whats-new"),
    ] {
        cam.action(action).await;
        wait(600).await;
        cam.page(name).await;
        cam.close_dialogs().await;
    }
    // Check for Updates, with a release that was never made: nothing connects.
    for (name, page) in update_pages() {
        crate::ui::updates::open(ctx, page);
        wait(1200).await;
        cam.page(name).await;
        cam.close_dialogs().await;
    }
    for (child, name) in [
        (crate::ui::window::welcome_page(ctx).upcast(), "first-steps"),
        (
            crate::ui::pages::loading_page("Loading album…")
                .0
                .upcast::<gtk::Widget>(),
            "loading",
        ),
    ] {
        let d = adw::Dialog::builder()
            .content_width(600)
            .content_height(420)
            .child(&child)
            .build();
        d.present(Some(&ui.window));
        wait(1200).await;
        cam.page(name).await;
        cam.close_dialogs().await;
    }

    // Menus look the same at every size.
    if size == "desktop" {
        cam.menu(&crate::ui::sidebar::main_menu(), "main-menu")
            .await;
        let one = ctx.lib.borrow().get(ids[2]).cloned();
        if let Some(t) = one {
            let place = crate::ui::menus::Place {
                queue: Some(2),
                ..Default::default()
            };
            let songs = crate::ui::menus::songs(std::slice::from_ref(&t), place);
            cam.menu(songs.upcast_ref(), "song-menu").await;
            let player = crate::ui::menus::player(&t);
            cam.menu(player.upcast_ref(), "player-menu").await;
            let artist = crate::ui::menus::artist(t.primary_artist(), &[t.id], Some(&t));
            cam.menu(artist.upcast_ref(), "artist-menu").await;
            // From a selected song, as a right-click there opens it.
            let row = on_screen(&cam.window())
                .into_iter()
                .find(|w| w.css_name() == "row" && w.parent().is_some());
            if let Some(row) = row {
                row.set_state_flags(gtk::StateFlags::SELECTED, false);
                crate::ui::menus::pop_up(&row, songs.upcast_ref(), 60.0, 12.0);
                if let Some(pop) = row.last_child().and_downcast::<gtk::Popover>() {
                    cam.popover(&pop, "song-menu-selected").await;
                    pop.popdown();
                }
                row.unset_state_flags(gtk::StateFlags::SELECTED);
            }
        }
        let pop = crate::ui::output::show(ctx, &ui.bar.root);
        wait(600).await;
        // Not this computer's own devices.
        let mut names = ["Speakers", "Desk Speakers", "Headphones", "Living Room"]
            .iter()
            .cycle();
        for card in on_screen(pop.upcast_ref()) {
            if card.has_css_class("output-card") {
                let mut labels = on_screen(&card)
                    .into_iter()
                    .filter_map(|w| w.downcast::<gtk::Label>().ok());
                if let (Some(l), Some(name)) = (labels.next(), names.next()) {
                    l.set_label(name);
                }
                if let Some(l) = labels.next() {
                    l.set_label("Stereo");
                }
            }
        }
        if let Some(volume) = on_screen(pop.upcast_ref())
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Scale>().ok())
            .next_back()
        {
            volume.set_value(volume.adjustment().upper() * 0.7);
        }
        cam.popover(&pop, "playing-on-panel").await;
        if let Some(w) = crate::ui::menus::picker_for(&ids[..1]) {
            let pop = gtk::Popover::builder().child(&w).has_arrow(false).build();
            pop.set_parent(&ui.bar.root);
            pop.popup();
            cam.popover(&pop, "add-to-playlist").await;
            pop.unparent();
        }
    }
    for (part, _) in PARTS {
        if !cam.parts.borrow().contains(*part) {
            eprintln!("showcase: {style} {size}: never saw {part}");
        }
    }
    eprintln!("showcase: {style} {size} done");
}

impl Camera {
    async fn cut(&self, selector: &str, name: &str) {
        let found = on_screen(&self.window())
            .into_iter()
            .find(|w| matches(w, selector));
        if let Some(w) = found {
            let file = format!("{}/parts/{name}.png", self.dir);
            self.draw(vec![(w, None, file)]).await;
        }
    }
}

/// `RAAG_PIECES=Updates`: each page of Check for Updates as it's really
/// reached, from "Checking…", in a window and on a phone. Says which ones
/// don't fit though there's room.
pub async fn updates_fit(ctx: &Rc<Ctx>, dir: &str) {
    let window = &ctx.ui().window;
    for (size, w, h) in [("window", 1280, 800), ("phone", 360, 720)] {
        window.set_default_size(w, h);
        wait(1200).await;
        for (name, page) in update_pages() {
            let d = crate::ui::updates::open(ctx, crate::ui::updates::Page::Looking);
            wait(700).await;
            d.show(page);
            wait(700).await;
            let Some(open) = AdwApplicationWindowExt::visible_dialog(window) else {
                continue;
            };
            let hidden = on_screen(open.upcast_ref())
                .into_iter()
                .filter_map(|w| w.downcast::<gtk::ScrolledWindow>().ok())
                .map(|s| s.vadjustment().upper() - s.vadjustment().page_size())
                .fold(0.0, f64::max);
            let says = if hidden > 0.5 { "CUT OFF" } else { "fits" };
            eprintln!(
                "updates: {size} {name}: {says} ({hidden:.0} px hidden, {} tall)",
                open.child().map_or(0, |c| c.height())
            );
            super::shot(ctx, &format!("{dir}/{size}-{name}.png")).await;
            open.force_close();
            wait(400).await;
        }
    }
}

/// Every page of Check for Updates.
fn update_pages() -> Vec<(&'static str, crate::ui::updates::Page)> {
    use crate::ui::updates::{Failure, Page};
    use crate::update::{InstallFiles, Kind, Stage, Update};
    const MB: u64 = 1_000_000;
    let release = |file| Update {
        version: "0.9.0".into(),
        date: Some("2026-12-20".into()),
        notes: "• Lyrics that never miss a beat\n\
                • Playlists open twice as fast\n\
                • The queue remembers where you were"
            .into(),
        page: String::new(),
        download: Some(18 * MB),
        installed: Some(52 * MB),
        file,
    };
    let file = InstallFiles {
        name: String::new(),
        url: String::new(),
        size: 18 * MB,
        sums_url: String::new(),
    };
    let version = || "0.9.0".to_string();
    vec![
        ("update-ask", Page::Ask),
        ("update-looking", Page::Looking),
        (
            "update-available",
            Page::Newer(Kind::Release, release(Some(file)), Some(50 * MB)),
        ),
        (
            "update-installing",
            Page::Updating(version(), 18 * MB, Stage::Downloading(11_200_000)),
        ),
        ("update-ready", Page::Ready(version())),
        (
            "update-current",
            Page::Current(env!("CARGO_PKG_VERSION").into()),
        ),
        (
            "update-flatpak",
            Page::Newer(Kind::Flatpak, release(None), Some(50 * MB)),
        ),
        (
            "update-source",
            Page::Newer(Kind::Source, release(None), None),
        ),
        (
            "update-failed",
            Page::Failed(Failure {
                title: "Couldn’t check for updates",
                why: "No connection. Check your connection and try again.".into(),
                page: None,
            }),
        ),
    ]
}
