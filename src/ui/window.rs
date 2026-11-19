//! The window: sidebar + library pages with a living aura, the player bar,
//! and Now Playing sliding up over everything.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use super::backdrop::{Backdrop, Mode};
use super::gestures;
use super::home::Home;
use super::icons::icon;
use super::nowplaying::NowPlaying;
use super::pages::{self, GridKind, GridPage, ListPage};
use super::playerbar::PlayerBar;
use super::sidebar::{self, Sidebar};
use super::widgets::{icon_button, plural};
use crate::app::{Ctx, HOME_SECTIONS, ProgressStyle};
use crate::config::{APP_ID, APP_NAME};
use crate::library::Track;

/// Header title + back history. Library sections switch inside the root
/// page of a NavigationView (so detail pages swipe back like in other GNOME
/// apps); search results sit on their own layer above it.
struct Nav {
    /// "browse" (the navigation view) or "search".
    outer: gtk::Stack,
    view: adw::NavigationView,
    root_page: adw::NavigationPage,
    /// Home, Albums, Artists, Songs, Favourites.
    roots: gtk::Stack,
    title: adw::WindowTitle,
    back: gtk::Button,
    /// Shows or hides the sidebar; Back takes its place on subpages.
    toggle: gtk::Button,
    /// The narrowest windows: page actions move out of the header.
    tiny: Cell<bool>,
    customize: gtk::MenuButton,
    root: RefCell<String>,
    /// (stack child name, title, subtitle)
    history: RefCell<Vec<(String, String, String)>>,
    counter: Cell<u32>,
    searching: Cell<bool>,
}

impl Nav {
    fn update_header(&self, ctx: &Ctx) {
        if self.searching.get() {
            return;
        }
        let (t, s) = match self.history.borrow().last() {
            Some((_, t, s)) => (t.clone(), s.clone()),
            None => root_title(ctx, &self.root.borrow()),
        };
        self.title.set_title(&t);
        self.title.set_subtitle(&s);
        self.back.set_visible(!self.history.borrow().is_empty());
        self.toggle.set_visible(self.history.borrow().is_empty());
        self.customize.set_visible(
            self.root.borrow().as_str() == "home"
                && self.history.borrow().is_empty()
                && !self.tiny.get(),
        );
    }

    fn clear_history(&self) {
        if !self.history.borrow().is_empty() {
            self.history.borrow_mut().clear();
            self.view.replace(std::slice::from_ref(&self.root_page));
        }
    }

    /// The library section on screen, if one is (not a detail page or search).
    fn visible_root(&self) -> Option<String> {
        (!self.searching.get() && self.history.borrow().is_empty())
            .then(|| self.root.borrow().clone())
    }
}

/// A two-finger flick that opens (`open`) or closes the Now Playing sheet:
/// up on the player bar, down on Now Playing.
fn sheet_swipe(sheet: &adw::BottomSheet, open: bool) -> gestures::Drag {
    let moved = Rc::new(Cell::new(0.0f64));
    let (s1, s2, m1, m2, m3) = (
        sheet.clone(),
        sheet.clone(),
        moved.clone(),
        moved.clone(),
        moved,
    );
    // Up is positive; closing goes the other way.
    let dir = if open { 1.0 } else { -1.0 };
    gestures::Drag {
        begin: Box::new(move || {
            m1.set(0.0);
            s1.is_open() != open
        }),
        update: Box::new(move |dy| m2.set(m2.get() + dy)),
        end: Box::new(move |v| {
            if m3.get() * dir > 120.0 || v * dir > 400.0 {
                s2.set_open(open);
            }
        }),
    }
}

/// Show or hide for real: GTK keeps restyling widgets that are only
/// child-invisible (whenever hover or focus changes anywhere in the
/// window).
fn show(w: &gtk::Widget, on: bool) {
    w.set_child_visible(on);
    w.set_visible(on);
}

/// Every page sits on its own tinted surface, so pages never show through
/// each other while one slides over another.
fn with_aura(ctx: &Ctx, page: &impl IsA<gtk::Widget>) -> gtk::Overlay {
    let o = gtk::Overlay::new();
    o.set_child(Some(&Backdrop::new(ctx.vibe.clone(), Mode::Aura)));
    o.add_overlay(page);
    o.set_measure_overlay(page, true);
    o
}

fn root_title(ctx: &Ctx, root: &str) -> (String, String) {
    let lib = ctx.lib.borrow();
    match root {
        "albums" => ("Albums".into(), plural(lib.albums.len(), "album")),
        "artists" => ("Artists".into(), plural(lib.artists.len(), "artist")),
        "songs" => ("Songs".into(), plural(lib.visible().count(), "song")),
        "favs" => {
            drop(lib);
            ("Favourites".into(), plural(ctx.fav_ids().len(), "song"))
        }
        _ => ("Home".into(), "Made from your downloads".into()),
    }
}

pub struct Ui {
    pub window: adw::ApplicationWindow,
    /// Problems you need to act on (Taara: a banner, not a toast).
    banner: adw::Banner,
    #[cfg_attr(not(feature = "devtools"), allow(dead_code))]
    search_entry: gtk::SearchEntry,
    scope: adw::ToggleGroup,
    toasts: adw::ToastOverlay,
    pub sidebar: Rc<Sidebar>,
    pub home: Rc<Home>,
    albums: Rc<GridPage>,
    artists: Rc<GridPage>,
    songs: Rc<ListPage>,
    favs: Rc<ListPage>,
    pub bar: Rc<PlayerBar>,
    pub np: Rc<NowPlaying>,
    np_rev: adw::BottomSheet,
    nav: Rc<Nav>,
    search_btn: gtk::ToggleButton,
    pub split: adw::OverlaySplitView,
    /// Runs the open search again (lyrics search finished building).
    search_again: RefCell<Option<Rc<dyn Fn()>>>,
    /// (compact, narrow, tiny, short) as last applied by `update_layout`.
    layout: Cell<Option<[bool; 4]>>,
    /// Pages whose content is out of date; rebuilt when next shown.
    dirty: RefCell<std::collections::HashSet<&'static str>>,
    /// Navigation tag → playlist id, for open playlist pages.
    playlist_tags: RefCell<std::collections::HashMap<String, i64>>,
    /// The library section last on screen, timers that free the heavy ones
    /// after they've been out of sight a while, and where they were scrolled.
    shown_root: Cell<Option<&'static str>>,
    unload_timers: RefCell<std::collections::HashMap<&'static str, glib::SourceId>>,
    saved_scroll: RefCell<std::collections::HashMap<&'static str, f64>>,
}

impl Ui {
    /// Show a problem under the header bar until the next good scan.
    pub fn show_problem(&self, text: &str) {
        self.banner.set_title(&glib::markup_escape_text(text));
        self.banner.set_revealed(true);
    }

    pub fn clear_problem(&self) {
        self.banner.set_revealed(false);
    }

    pub fn toast(&self, text: &str) {
        self.add_toast(adw::Toast::new(&glib::markup_escape_text(text)));
    }

    pub fn add_toast(&self, toast: adw::Toast) {
        if self.np_rev.is_open() {
            self.np.toasts.add_toast(toast)
        } else {
            self.toasts.add_toast(toast)
        }
    }

    pub fn set_scanning(&self, progress: Option<f64>) {
        self.sidebar.set_scanning(progress);
    }

    /// The library changed: rebuild the page on screen (keeping its scroll
    /// position) and the others only when they're next opened.
    pub fn refresh_library(&self, ctx: &Rc<Ctx>) {
        self.dirty
            .borrow_mut()
            .extend(["home", "albums", "artists", "songs", "favs"]);
        self.refresh_visible(ctx);
        crate::debug::timed("refresh: sidebar", || self.sidebar.refresh(ctx));
        self.np.refresh_queue(ctx);
        self.nav.update_header(ctx);
    }

    /// Home shows playlists among its quick picks: rebuild it now if it's
    /// on screen, else when it's next opened.
    pub fn refresh_home_later(&self, ctx: &Rc<Ctx>) {
        self.dirty.borrow_mut().insert("home");
        self.refresh_visible(ctx);
    }

    fn refresh_visible(&self, ctx: &Rc<Ctx>) {
        let page: Option<&'static str> =
            self.nav
                .visible_root()
                .and_then(|name| match name.as_str() {
                    "home" => Some("home"),
                    "albums" => Some("albums"),
                    "artists" => Some("artists"),
                    "songs" => Some("songs"),
                    "favs" => Some("favs"),
                    _ => None,
                });
        self.note_shown(ctx, page);
        let Some(page) = page else { return };
        if !self.dirty.borrow_mut().remove(page) {
            return;
        }
        let (scroller, refresh): (Option<gtk::ScrolledWindow>, Box<dyn Fn()>) = match page {
            "home" => (
                Some(self.home.root.clone()),
                Box::new(|| self.home.refresh(ctx)),
            ),
            "albums" => (
                Some(self.albums.root.clone()),
                Box::new(|| self.albums.refresh(ctx)),
            ),
            "artists" => (
                Some(self.artists.root.clone()),
                Box::new(|| self.artists.refresh(ctx)),
            ),
            "songs" => (self.songs.scroller(), Box::new(|| self.songs.refresh(ctx))),
            _ => (self.favs.scroller(), Box::new(|| self.favs.refresh(ctx))),
        };
        let saved = self.saved_scroll.borrow_mut().remove(page);
        crate::debug::timed(&format!("refresh: {page}"), || {
            keep_scroll(scroller.as_ref(), saved, refresh)
        });
    }

    /// A heavy section (Albums, Artists, Songs, Favourites) left on screen
    /// for two minutes frees its cards and covers (~100 MB with a big
    /// library); coming back rebuilds it, scrolled where it was.
    fn note_shown(&self, ctx: &Rc<Ctx>, now: Option<&'static str>) {
        let before = self.shown_root.replace(now);
        if before == now {
            return;
        }
        if let Some(page) = now
            && let Some(t) = self.unload_timers.borrow_mut().remove(page)
        {
            t.remove();
        }
        if let Some(page) = before.filter(|p| *p != "home") {
            let c = ctx.clone();
            let id = glib::timeout_add_seconds_local_once(120, move || c.ui().unload_page(page));
            if let Some(old) = self.unload_timers.borrow_mut().insert(page, id) {
                old.remove();
            }
        }
    }

    fn unload_page(&self, page: &'static str) {
        self.unload_timers.borrow_mut().remove(page);
        if self.shown_root.get() == Some(page) {
            return;
        }
        let scroller = match page {
            "albums" => Some(self.albums.root.clone()),
            "artists" => Some(self.artists.root.clone()),
            "songs" => self.songs.scroller(),
            _ => self.favs.scroller(),
        };
        if let Some(sw) = scroller {
            self.saved_scroll
                .borrow_mut()
                .insert(page, sw.vadjustment().value());
        }
        match page {
            "albums" => self.albums.unload(),
            "artists" => self.artists.unload(),
            "songs" => self.songs.unload(),
            _ => self.favs.unload(),
        }
        self.dirty.borrow_mut().insert(page);
        // Freed rows and covers sit in malloc's pools; hand them back.
        glib::idle_add_local_once(crate::app::release_memory);
    }

    pub fn on_favs_changed(&self, ctx: &Rc<Ctx>) {
        self.sidebar.refresh(ctx);
        let showing = self.nav.visible_root().is_some_and(|n| n == "favs");
        // Rebuilding under the pointer would yank rows away; do it once you leave.
        if !showing {
            self.favs.refresh(ctx);
        }
        self.nav.update_header(ctx);
    }

    /// Switch the look, and redraw what draws its own colours.
    pub fn show_album_colours(&self, on: bool) {
        if on {
            self.window.add_css_class("album-colours")
        } else {
            self.window.remove_css_class("album-colours")
        }
        let mut stack = vec![self.window.clone().upcast::<gtk::Widget>()];
        while let Some(w) = stack.pop() {
            w.queue_draw();
            let mut c = w.first_child();
            while let Some(ch) = c {
                c = ch.next_sibling();
                stack.push(ch);
            }
        }
    }

    /// If a library search is showing, run it again.
    pub fn search_again(&self) {
        let again = self.search_again.borrow().clone();
        if self.nav.searching.get()
            && self.scope.active_name().as_deref() != Some("youtube")
            && let Some(f) = again
        {
            f();
        }
    }

    pub fn set_modes(&self, ctx: &Ctx) {
        self.bar.set_modes(ctx);
        self.np.set_modes(ctx);
    }

    pub fn set_progress_style(&self, s: ProgressStyle) {
        self.bar.set_style(s);
        self.np.set_style(s);
    }

    pub fn set_track(&self, ctx: &Rc<Ctx>, t: Option<&Track>) {
        // Taara: never show an empty player.
        self.np_rev.set_reveal_bottom_bar(t.is_some());
        self.np_rev.set_can_open(t.is_some());
        crate::debug::timed("track: bar", || self.bar.set_track(ctx, t));
        crate::debug::timed("track: now playing", || self.np.set_track(ctx, t));
        self.home.set_track(t);
    }

    pub fn set_playing(&self, playing: bool) {
        self.bar.set_playing(playing);
        self.np.set_playing(playing);
    }

    pub fn set_position(&self, pos: u64, dur: u64) {
        self.bar.set_position(pos, dur);
        self.np.set_position(pos, dur);
    }

    pub fn open_np(&self, tab: Option<&str>) {
        if let Some(t) = tab {
            self.np.set_tab(t);
        }
        self.np_rev.set_open(true);
    }

    pub fn close_np(&self) {
        self.np_rev.set_open(false);
    }

    /// Snapshot runs: type a query into search (optionally on YouTube Music).
    #[cfg(feature = "devtools")]
    pub fn debug_search(&self, q: &str, youtube: bool) {
        self.search_btn.set_active(!q.is_empty());
        self.scope
            .set_active_name(Some(if youtube { "youtube" } else { "library" }));
        self.search_entry.set_text(q);
    }

    /// YouTube Music turned on or off: offer it in search and the sidebar.
    pub fn set_youtube(&self, ctx: &Rc<Ctx>, on: bool) {
        self.scope.set_visible(on);
        if !on {
            if self.scope.active_name().as_deref() == Some("youtube") {
                self.scope.set_active_name(Some("library"));
            }
            self.sidebar.clear_youtube(ctx);
        }
    }

    /// For gesture tests: Now Playing state and how deep navigation is.
    #[cfg(feature = "devtools")]
    pub fn debug_state(&self) -> String {
        format!(
            "np={} pages={} title={:?}",
            self.np_open(),
            self.nav.history.borrow().len(),
            self.nav.title.title()
        )
    }

    pub fn np_open(&self) -> bool {
        self.np_rev.is_open()
    }

    // ---- navigation ----

    pub fn go_root(&self, ctx: &Rc<Ctx>, key: &str) {
        self.close_np();
        self.search_btn.set_active(false);
        self.nav.clear_history();
        *self.nav.root.borrow_mut() = key.to_string();
        show_page(&self.nav.roots, key);
        self.sidebar.select_root(key);
        self.nav.update_header(ctx);
        if self.split.is_collapsed() {
            self.split.set_show_sidebar(false);
        }
    }

    fn push(&self, ctx: &Ctx, widget: gtk::Widget, title: String, subtitle: String) -> String {
        self.close_np();
        self.search_btn.set_active(false);
        let n = self.nav.counter.get() + 1;
        self.nav.counter.set(n);
        let name = format!("d{n}");
        let page = adw::NavigationPage::builder()
            .child(&with_aura(ctx, &widget))
            .title(&title)
            .tag(&name)
            .build();
        self.nav
            .history
            .borrow_mut()
            .push((name.clone(), title, subtitle));
        self.nav.view.push(&page);
        self.nav.update_header(ctx);
        name
    }

    /// Update a pushed page's header once its content has loaded.
    fn retitle(&self, ctx: &Ctx, name: &str, title: String, subtitle: String) {
        if let Some(entry) = self
            .nav
            .history
            .borrow_mut()
            .iter_mut()
            .find(|(n, _, _)| n == name)
        {
            entry.1 = title;
            entry.2 = subtitle;
        }
        self.nav.update_header(ctx);
    }

    pub fn show_online_album(&self, ctx: &Rc<Ctx>, browse_id: &str) {
        let Some(ytm) = ctx.ytm() else { return };
        let (sw, content) = pages::loading_page("Loading album…");
        let name = self.push(ctx, sw.upcast(), "Album".into(), "YouTube Music".into());
        let (c, id) = (ctx.clone(), browse_id.to_string());
        glib::spawn_future_local(async move {
            let coll = ytm.album(&id).await;
            if let Some((t, sub)) =
                pages::fill_online_collection(&c, &content, coll, "Album · YouTube Music").await
            {
                c.ui().retitle(
                    &c,
                    &name,
                    t,
                    if sub.is_empty() {
                        "YouTube Music".into()
                    } else {
                        sub
                    },
                );
            }
        });
    }

    pub fn show_online_artist(&self, ctx: &Rc<Ctx>, browse_id: &str) {
        let (sw, content) = pages::loading_page("Loading artist…");
        let name = self.push(ctx, sw.upcast(), "Artist".into(), "YouTube Music".into());
        let (c, id) = (ctx.clone(), browse_id.to_string());
        glib::spawn_future_local(async move {
            if let Some(n) = pages::fill_online_artist(&c, &content, &id).await {
                c.ui()
                    .retitle(&c, &name, n, "Artist · YouTube Music".into());
            }
        });
    }

    /// Liked Songs ("LM") or one of the account's playlists.
    pub fn show_online_playlist(&self, ctx: &Rc<Ctx>, id: &str, from_sidebar: bool) {
        let Some(ytm) = ctx.ytm() else { return };
        if from_sidebar {
            self.nav.clear_history();
        }
        let liked = id == "LM";
        let (sw, content) = pages::loading_page(if liked {
            "Loading your likes…"
        } else {
            "Loading playlist…"
        });
        let name = self.push(
            ctx,
            sw.upcast(),
            if liked {
                "Liked Songs".into()
            } else {
                "Playlist".into()
            },
            "YouTube Music".into(),
        );
        if from_sidebar {
            self.sidebar.select_youtube(id);
            if self.split.is_collapsed() {
                self.split.set_show_sidebar(false);
            }
        }
        let (c, id) = (ctx.clone(), id.to_string());
        glib::spawn_future_local(async move {
            let coll = if liked {
                ytm.liked().await
            } else {
                ytm.playlist(&id).await
            };
            let kicker = if liked {
                "Liked on YouTube Music"
            } else {
                "Playlist · YouTube Music"
            };
            if let Some((t, _)) = pages::fill_online_collection(&c, &content, coll, kicker).await {
                c.ui().retitle(&c, &name, t, "YouTube Music".into());
            }
        });
    }

    /// The header's back button; swipes, Alt+← and the mouse back button
    /// are handled by the navigation view itself. History follows `popped`.
    pub fn back(&self) {
        self.nav.view.pop();
    }

    pub fn show_album(&self, ctx: &Rc<Ctx>, key: &str) {
        if let Some((w, t, s)) = pages::album_page(ctx, key) {
            self.push(ctx, w, t, s);
        }
    }

    pub fn show_artist(&self, ctx: &Rc<Ctx>, name: &str) {
        if let Some((w, t, s)) = pages::artist_page(ctx, name) {
            self.push(ctx, w, t, s);
        }
    }

    pub fn show_playlist(&self, ctx: &Rc<Ctx>, id: i64, from_sidebar: bool) {
        if from_sidebar {
            self.nav.clear_history();
        }
        if let Some((w, t, s)) = pages::playlist_page(ctx, id) {
            let tag = self.push(ctx, w, t, s);
            self.playlist_tags.borrow_mut().insert(tag, id);
        }
        if from_sidebar {
            self.sidebar.select_playlist(id);
            if self.split.is_collapsed() {
                self.split.set_show_sidebar(false);
            }
        }
    }

    pub fn playlist_renamed(&self, ctx: &Ctx, id: i64, name: &str) {
        let tags: Vec<String> = self
            .playlist_tags
            .borrow()
            .iter()
            .filter(|(_, p)| **p == id)
            .map(|(t, _)| t.clone())
            .collect();
        for tag in tags {
            self.retitle(ctx, &tag, name.to_string(), "Playlist".into());
        }
    }

    /// A deleted playlist's page can't stay on screen.
    pub fn playlist_deleted(&self, id: i64) {
        let top = self
            .nav
            .history
            .borrow()
            .last()
            .map(|(tag, _, _)| tag.clone());
        if top.is_some_and(|t| self.playlist_tags.borrow().get(&t) == Some(&id)) {
            self.back();
        }
        self.playlist_tags.borrow_mut().retain(|_, p| *p != id);
    }

    pub fn show_mix(&self, ctx: &Rc<Ctx>, id: &str) {
        if let Some((w, t, s)) = pages::mix_page(ctx, id) {
            self.push(ctx, w, t, s);
        }
    }

    /// From the sidebar: the mix replaces the current section.
    pub fn show_mix_root(&self, ctx: &Rc<Ctx>, id: &str) {
        self.nav.clear_history();
        self.show_mix(ctx, id);
        self.sidebar.select_mix(id);
        if self.split.is_collapsed() {
            self.split.set_show_sidebar(false);
        }
    }

    /// Width, rail and hidden sections from the "Customize Sidebar" settings.
    pub fn apply_sidebar_prefs(&self, ctx: &Rc<Ctx>) {
        let width = self.sidebar.apply_prefs(ctx);
        ctx.load_youtube_sidebar();
        self.split.set_min_sidebar_width(width.px());
        self.split.set_max_sidebar_width(width.px());
        self.update_sidebar_buttons(ctx);
    }

    fn update_sidebar_buttons(&self, ctx: &Ctx) {
        let _ = ctx;
        let hidden = self.split.is_collapsed() || !self.split.shows_sidebar();
        self.nav.toggle.set_tooltip_text(Some(if hidden {
            "Show Sidebar"
        } else {
            "Hide Sidebar"
        }));
    }

    pub fn toggle_sidebar(&self, ctx: &Ctx) {
        let show = !self.split.shows_sidebar();
        self.split.set_show_sidebar(show);
        // Remember it on wide windows; narrow ones always start closed.
        if !self.split.is_collapsed() {
            ctx.prefs.set_bool("sidebar-hidden", !show);
        }
    }

    pub fn show_pin(&self, ctx: &Rc<Ctx>, pin: &sidebar::Pin) {
        self.nav.clear_history();
        match pin.kind.as_str() {
            "album" => self.show_album(ctx, &pin.key),
            _ => self.show_artist(ctx, &pin.key),
        }
        self.sidebar.select_pin(pin);
        if self.split.is_collapsed() {
            self.split.set_show_sidebar(false);
        }
    }

    /// Fit the window, Taara's way: below 550 the sidebar collapses, below
    /// 400 the header and bar keep only the essentials. Raag's wide player
    /// bar and Now Playing also need a compact layout below 880. `level`
    /// counts how many of those apply (from the window's breakpoints).
    pub fn set_width_level(&self, ctx: &Ctx, level: u8) {
        let short = self.layout.get().is_some_and(|l| l[3]);
        self.update_layout(ctx, [level >= 1, level >= 2, level >= 3, short]);
    }

    /// A breakpoint stopped applying; when moving between two, the new one
    /// may apply first, so only reset if this one is still the current.
    pub fn leave_width_level(&self, ctx: &Ctx, level: u8) {
        let current = self
            .layout
            .get()
            .map_or(0, |l| l[..3].iter().filter(|b| **b).count() as u8);
        if current == level {
            self.set_width_level(ctx, 0);
        }
    }

    /// Short windows show only the player in Now Playing.
    pub fn set_height(&self, ctx: &Ctx, height: i32) {
        let [compact, narrow, tiny, _] = self.layout.get().unwrap_or_default();
        self.update_layout(ctx, [compact, narrow, tiny, height <= 560]);
    }

    fn update_layout(&self, ctx: &Ctx, now: [bool; 4]) {
        let before = self.layout.replace(Some(now));
        if before == Some(now) {
            return;
        }
        let [compact, narrow, tiny, short] = now;
        if before.map(|b| b[0]) != Some(compact) {
            self.set_compact(compact);
        }
        if before.map(|b| b[1]) != Some(narrow) {
            self.split.set_collapsed(narrow);
            // Narrow windows start with the sidebar closed; wide ones as you left it.
            self.split
                .set_show_sidebar(!narrow && !ctx.prefs.bool("sidebar-hidden"));
        }
        self.bar.set_tiny(tiny);
        self.nav.tiny.set(tiny);
        self.nav.update_header(ctx);
        self.np.set_short(short);
        self.np.cover.set_visible(!compact && !short);
    }

    pub fn set_compact(&self, narrow: bool) {
        self.bar.set_narrow(narrow);
        self.home.set_narrow(narrow);
        if narrow {
            self.window.add_css_class("narrow")
        } else {
            self.window.remove_css_class("narrow")
        }
        self.np.cover.set_visible(!narrow);
        self.np.body.set_orientation(if narrow {
            gtk::Orientation::Vertical
        } else {
            gtk::Orientation::Horizontal
        });
        self.np.body.set_spacing(if narrow { 12 } else { 56 });
        self.np.body.set_margin_start(if narrow { 16 } else { 48 });
        self.np.body.set_margin_end(if narrow { 16 } else { 48 });
        self.np
            .left
            .set_width_request(if narrow { -1 } else { 320 });
        self.np
            .tabs_widget
            .set_size_request(if narrow { 240 } else { 360 }, -1);
        self.np.controls.set_visible(!narrow);
        // Phones: lyrics on top, controls underneath.
        let first_is_left = self.np.body.first_child().as_ref() == Some(self.np.left.upcast_ref());
        if narrow && first_is_left {
            self.np
                .body
                .reorder_child_after(&self.np.left, self.np.body.last_child().as_ref());
        } else if !narrow && !first_is_left {
            self.np
                .body
                .reorder_child_after(&self.np.left, None::<&gtk::Widget>);
        }
    }
}

pub fn build(ctx: &Rc<Ctx>) -> Ui {
    let window = adw::ApplicationWindow::builder()
        .application(&ctx.app)
        .title(APP_NAME)
        .default_width(900)
        .default_height(640)
        .width_request(360)
        .height_request(294)
        .build();
    // Development builds get GNOME's striped header bar.
    if crate::config::DEVEL {
        window.add_css_class("devel");
    }
    // add, don't replace: libadwaita needs its own "background"/"csd" classes
    // (they're what round the corners).
    window.add_css_class("raag");
    if super::album_colours() {
        window.add_css_class("album-colours");
    }

    // Pages
    let home = Home::new();
    let albums = GridPage::new(ctx, GridKind::Albums);
    let artists = GridPage::new(ctx, GridKind::Artists);
    let songs = ListPage::songs(ctx);
    let favs = ListPage::favourites();
    let roots = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(220)
        .vexpand(true)
        .hhomogeneous(false)
        .vhomogeneous(false)
        .build();
    roots.add_named(&home.root, Some("home"));
    roots.add_named(&albums.root, Some("albums"));
    roots.add_named(&artists.root, Some("artists"));
    roots.add_named(&songs.root, Some("songs"));
    roots.add_named(&favs.root, Some("favs"));
    hide_offscreen_pages(&roots);
    let root_page = adw::NavigationPage::builder()
        .child(&with_aura(ctx, &roots))
        .title("Library")
        .tag("root")
        .build();
    let view = adw::NavigationView::new();
    view.add(&root_page);
    let outer = gtk::Stack::builder()
        .vexpand(true)
        .hhomogeneous(false)
        .vhomogeneous(false)
        .css_classes(["cad-main"])
        .build();
    outer.add_named(&view, Some("browse"));
    hide_offscreen_pages(&outer);

    // Main header
    let title = adw::WindowTitle::new("Home", "Made from your downloads");
    let header = adw::HeaderBar::builder().title_widget(&title).build();
    let back = icon_button("back", 16, "Back", &["flat", "fb"]);
    back.set_visible(false);
    // Taara's places: sidebar toggle (or Back) at the start; from the right
    // edge the primary menu, Search, then the page's own action.
    let toggle = gtk::Button::builder()
        .child(&icon("sidebar", 16))
        .tooltip_text("Hide Sidebar")
        .action_name("app.toggle-sidebar")
        .css_classes(["flat", "fb"])
        .build();
    header.pack_start(&toggle);
    header.pack_start(&back);
    let menu = gtk::MenuButton::builder()
        .child(&icon("menu", 16))
        .menu_model(&sidebar::main_menu())
        .tooltip_text("Main Menu")
        .primary(true)
        .css_classes(["flat", "fb"])
        .build();
    let search_btn = gtk::ToggleButton::builder()
        .child(&icon("search", 16))
        .tooltip_text("Search")
        .css_classes(["flat", "fb"])
        .build();
    let customize = gtk::MenuButton::builder()
        .child(&icon("customize", 16))
        .tooltip_text("Customize Home")
        .css_classes(["flat", "fb"])
        .build();
    customize.set_popover(Some(&customize_popover(ctx)));
    header.pack_end(&menu);
    header.pack_end(&search_btn);
    header.pack_end(&customize);

    let search_entry = gtk::SearchEntry::builder()
        .placeholder_text("Search songs, albums and artists")
        .hexpand(true)
        .build();
    // Search your files, or all of YouTube Music.
    let scope = adw::ToggleGroup::builder()
        .homogeneous(true)
        .valign(gtk::Align::Center)
        .visible(false)
        .css_classes(["capsule", "small"])
        .build();
    scope.add(
        adw::Toggle::builder()
            .name("library")
            .label("Your Library")
            .build(),
    );
    scope.add(
        adw::Toggle::builder()
            .name("youtube")
            .label("YouTube Music")
            .build(),
    );
    scope.set_active_name(Some(if ctx.prefs.string("search-scope") == "youtube" {
        "youtube"
    } else {
        "library"
    }));
    let search_row = gtk::Box::builder().spacing(10).build();
    search_row.append(&search_entry);
    search_row.append(&scope);
    let search_bar = gtk::SearchBar::builder()
        .child(
            &adw::Clamp::builder()
                .maximum_size(640)
                .child(&search_row)
                .build(),
        )
        .build();
    search_bar.connect_entry(&search_entry);
    search_bar.set_key_capture_widget(Some(&window));
    search_btn
        .bind_property("active", &search_bar, "search-mode-enabled")
        .bidirectional()
        .build();

    let content = adw::ToolbarView::builder()
        .content(&outer)
        .top_bar_style(adw::ToolbarStyle::Raised)
        .build();
    content.add_top_bar(&header);
    content.add_top_bar(&search_bar);
    let banner = adw::Banner::builder().button_label("Preferences").build();
    banner.set_action_name(Some("app.preferences"));
    content.add_top_bar(&banner);

    let sidebar = Sidebar::new(ctx);
    let split = adw::OverlaySplitView::builder()
        .sidebar(&sidebar.root)
        .content(&content)
        .min_sidebar_width(260.0)
        .max_sidebar_width(260.0)
        .build();
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&split));
    toasts.set_vexpand(true);

    let bar = PlayerBar::new(ctx);
    let shell = gtk::Box::new(gtk::Orientation::Vertical, 0);
    shell.append(&toasts);

    // Now Playing is a bottom sheet with the player bar in its bar slot:
    // click the bar (or swipe it up) to open the full player.
    let np = NowPlaying::new(ctx);
    let np_rev = adw::BottomSheet::builder()
        .content(&shell)
        .sheet(&super::widgets::Tall::new(&np.root))
        .bottom_bar(&bar.root)
        .show_drag_handle(false)
        .full_width(true)
        .build();
    // The bar is drawn over the bottom of the content; keep the content
    // above it so a page's last song isn't hidden underneath.
    let under = shell.clone();
    np_rev
        .connect_bottom_bar_height_notify(move |s| under.set_margin_bottom(s.bottom_bar_height()));
    // Closed, it's hidden for real so it costs nothing (see `show`).
    show(np.root.upcast_ref(), false);
    // Backdrops paint glows past their edges; keep them on the sheet.
    np.root.set_overflow(gtk::Overflow::Hidden);
    let (c, sheet_child) = (ctx.clone(), np.root.clone());
    np_rev.connect_open_notify(move |s| {
        let open = s.is_open();
        if open {
            show(sheet_child.upcast_ref(), true);
        } else {
            let (s, child) = (s.downgrade(), sheet_child.downgrade());
            glib::timeout_add_local_once(std::time::Duration::from_millis(600), move || {
                if let (Some(s), Some(child)) = (s.upgrade(), child.upgrade())
                    && !s.is_open()
                {
                    show(child.upcast_ref(), false);
                }
            });
        }
        if let Some(ui) = c.ui.get() {
            ui.np.set_open(&c, open);
        }
        c.update_spectrum();
    });
    // Our painted surfaces (tinted bar, backdrops) would square off the
    // window's rounded corners; clip everything to the window shape.
    let overlay = gtk::Overlay::builder()
        .css_classes(["cad-root"])
        .overflow(gtk::Overflow::Hidden)
        .build();
    overlay.set_child(Some(&np_rev));
    let c = ctx.clone();
    let watch = super::widgets::SizeWatch::new(&overlay, move |_, h| {
        if let Some(ui) = c.ui.get() {
            ui.set_height(&c, h);
        }
    });
    window.set_content(Some(&watch));
    // Widths go through breakpoints, so the window can shrink below the
    // wide layout's size. Only one applies at a time: the narrowest match.
    for (level, width) in [(1u8, 880), (2, 550), (3, 400)] {
        let bp = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            width as f64,
            adw::LengthUnit::Sp,
        ));
        let c = ctx.clone();
        bp.connect_apply(move |_| c.ui().set_width_level(&c, level));
        let c = ctx.clone();
        bp.connect_unapply(move |_| c.ui().leave_width_level(&c, level));
        window.add_breakpoint(bp);
    }

    // Touchpad: swipe up on the player bar to pull Now Playing up, down on
    // its cover and controls to push it away; sideways on either skips songs.
    let skip = |c: &Rc<Ctx>| -> Box<dyn Fn(bool)> {
        let c = c.clone();
        Box::new(move |next| {
            if next {
                c.player.next()
            } else {
                c.player.previous()
            }
        })
    };
    gestures::add_swipes(
        &overlay,
        vec![
            // Now Playing first: when it's showing, it's on top.
            gestures::Zone {
                widget: np.root.clone().upcast(),
                drag: Some(sheet_swipe(&np_rev, false)),
                skip: Some(skip(ctx)),
            },
            gestures::Zone {
                widget: bar.root.clone().upcast(),
                drag: Some(sheet_swipe(&np_rev, true)),
                skip: Some(skip(ctx)),
            },
        ],
    );

    let nav = Rc::new(Nav {
        outer: outer.clone(),
        view: view.clone(),
        root_page,
        roots: roots.clone(),
        title,
        back: back.clone(),
        toggle: toggle.clone(),
        tiny: Cell::new(false),
        customize: customize.clone(),
        root: RefCell::new("home".into()),
        history: RefCell::default(),
        counter: Cell::new(0),
        searching: Cell::new(false),
    });

    let ui = Ui {
        window: window.clone(),
        search_entry: search_entry.clone(),
        scope: scope.clone(),
        toasts,
        sidebar,
        home,
        albums,
        artists,
        songs,
        favs,
        bar,
        np,
        np_rev,
        nav: nav.clone(),
        search_btn: search_btn.clone(),
        banner,
        split: split.clone(),
        layout: Cell::new(None),
        search_again: RefCell::default(),
        dirty: RefCell::default(),
        playlist_tags: RefCell::default(),
        shown_root: Cell::new(None),
        unload_timers: RefCell::default(),
        saved_scroll: RefCell::default(),
    };
    ui.update_layout(ctx, [false; 4]);
    ui.sidebar.select_root("home");
    ui.apply_sidebar_prefs(ctx);
    if ctx.prefs.bool("sidebar-hidden") {
        ui.split.set_show_sidebar(false);
    }
    // The header shows the way back to a hidden sidebar (and its menu).
    for prop in ["collapsed", "show-sidebar"] {
        let c = ctx.clone();
        split.connect_notify_local(Some(prop), move |_, _| {
            if let Some(ui) = c.ui.get() {
                ui.update_sidebar_buttons(&c);
            }
        });
    }

    // A page that becomes visible catches up on library changes.
    for s in [&roots, &outer] {
        let c = ctx.clone();
        s.connect_visible_child_notify(move |_| {
            if let Some(ui) = c.ui.get() {
                ui.refresh_visible(&c);
            }
        });
    }
    // Back by button, swipe, Alt+← or the mouse's back button.
    let (c, n) = (ctx.clone(), nav.clone());
    view.connect_popped(move |_, page| {
        if let Some(tag) = page.tag() {
            n.history.borrow_mut().retain(|(name, _, _)| *name != tag);
        }
        n.update_header(&c);
        if let Some(ui) = c.ui.get() {
            ui.refresh_visible(&c);
        }
    });
    let c = ctx.clone();
    back.connect_clicked(move |_| c.ui().back());

    // Search shows its own page; clearing it returns where you were.
    let generation = Rc::new(Cell::new(0u32));
    let run_search: Rc<dyn Fn()> = {
        let (c, n, entry, scope, generation) = (
            ctx.clone(),
            nav.clone(),
            search_entry.clone(),
            scope.clone(),
            generation.clone(),
        );
        Rc::new(move || {
            let q = entry.text().to_string();
            generation.set(generation.get() + 1);
            let my_gen = generation.get();
            if q.trim().is_empty() {
                n.searching.set(false);
                show_page(&n.outer, "browse");
                if let Some(old) = n.outer.child_by_name("search") {
                    n.outer.remove(&old);
                }
                n.update_header(&c);
                return;
            }
            if let Some(old) = n.outer.child_by_name("search") {
                n.outer.remove(&old);
            }
            n.searching.set(true);
            n.back.set_visible(false);
            n.customize.set_visible(false);
            n.title.set_title("Search");
            if scope.active_name().as_deref() == Some("youtube") {
                let (sw, content) = pages::loading_page("Searching YouTube Music…");
                n.outer.add_named(&with_aura(&c, &sw), Some("search"));
                n.outer.set_visible_child_name("search");
                n.title.set_subtitle("YouTube Music");
                let (c, n, generation) = (c.clone(), n.clone(), generation.clone());
                glib::spawn_future_local(async move {
                    // Wait for typing to pause before asking YouTube.
                    glib::timeout_future(std::time::Duration::from_millis(600)).await;
                    if generation.get() != my_gen {
                        return;
                    }
                    let count = pages::fill_online_search(&c, &content, &q)
                        .await
                        .unwrap_or(0);
                    if generation.get() == my_gen {
                        n.title
                            .set_subtitle(&format!("{} on YouTube Music", plural(count, "result")));
                    }
                });
            } else {
                let (w, count) = pages::search_page(&c, &q);
                n.outer.add_named(&with_aura(&c, &w), Some("search"));
                n.outer.set_visible_child_name("search");
                n.title.set_subtitle(&plural(count, "result"));
            }
        })
    };
    let rs = run_search.clone();
    search_entry.connect_search_changed(move |_| rs());
    let (rs, c) = (run_search.clone(), ctx.clone());
    scope.connect_active_name_notify(move |g| {
        c.prefs.set_string(
            "search-scope",
            g.active_name().as_deref().unwrap_or("library"),
        );
        rs();
    });
    let se = search_entry.clone();
    search_btn.connect_toggled(move |b| {
        if !b.is_active() {
            se.set_text("");
        }
    });

    let c = ctx.clone();
    window.connect_close_request(move |_| c.on_close_request());
    // Escape closes Now Playing.
    let keys = gtk::EventControllerKey::new();
    let c = ctx.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::Escape && c.ui().np_open() {
            c.ui().close_np();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);

    install_actions(ctx, &search_btn);
    // Space plays and pauses, unless the focused widget (a text field, a
    // button) uses it first.
    let keys = gtk::EventControllerKey::new();
    let c = ctx.clone();
    keys.connect_key_pressed(move |_, key, _, mods| {
        if key == gtk::gdk::Key::space
            && !mods
                .intersects(gtk::gdk::ModifierType::CONTROL_MASK | gtk::gdk::ModifierType::ALT_MASK)
        {
            c.player.play_pause();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
    ui.search_again.replace(Some(run_search.clone()));
    ui
}

/// GTK restyles every widget in the window whenever hover or focus changes
/// on it, including stack pages that are merely off screen. With a big
/// library those were ~9,000 widgets, 30+ ms each time, which made
/// scrolling stutter. So once a switch has finished, pages that aren't
/// showing are hidden for real (they keep their content and scroll
/// position); `show_page` brings one back.
fn hide_offscreen_pages(stack: &gtk::Stack) {
    fn sync(s: &gtk::Stack) {
        if s.is_transition_running() {
            return;
        }
        let cur = s.visible_child();
        let mut c = s.first_child();
        while let Some(w) = c {
            c = w.next_sibling();
            w.set_visible(cur.as_ref() == Some(&w));
        }
    }
    sync(stack);
    stack.connect_transition_running_notify(sync);
    // Without animations there's no transition; catch up once it settled.
    stack.connect_visible_child_notify(|s| {
        let s = s.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(s) = s.upgrade() {
                sync(&s);
            }
        });
    });
}

/// Switch a stack set up with `hide_offscreen_pages` to page `name`.
fn show_page(stack: &gtk::Stack, name: &str) {
    if let Some(page) = stack.child_by_name(name) {
        page.set_visible(true);
    }
    stack.set_visible_child_name(name);
}

/// Run `refresh` (which rebuilds a scrolled page) without jumping to the top.
/// Refresh a page and keep its scroll position (or restore `saved`, for a
/// page that was unloaded).
fn keep_scroll(
    scroller: Option<&gtk::ScrolledWindow>,
    saved: Option<f64>,
    refresh: Box<dyn Fn() + '_>,
) {
    let Some(sw) = scroller else { return refresh() };
    let value = saved.unwrap_or_else(|| sw.vadjustment().value());
    refresh();
    if value <= 0.0 {
        return;
    }
    // The new content is measured on the next frame; restore once it fits.
    let adj = sw.vadjustment();
    let id: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
    let id2 = id.clone();
    let handler = adj.connect_changed(move |a| {
        if a.upper() - a.page_size() >= value {
            a.set_value(value);
            if let Some(h) = id2.borrow_mut().take() {
                a.disconnect(h);
            }
        }
    });
    id.replace(Some(handler));
    let adj2 = adj.clone();
    glib::timeout_add_local_once(std::time::Duration::from_millis(800), move || {
        if let Some(h) = id.borrow_mut().take() {
            adj2.disconnect(h);
        }
    });
}

fn customize_popover(ctx: &Rc<Ctx>) -> gtk::Popover {
    let col = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .width_request(300)
        .margin_top(8)
        .margin_bottom(8)
        .build();
    let head = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .margin_start(14)
        .margin_end(14)
        .margin_bottom(8)
        .build();
    head.append(
        &gtk::Label::builder()
            .label("Show on Home")
            .xalign(0.0)
            .css_classes(["heading"])
            .build(),
    );
    head.append(
        &gtk::Label::builder()
            .label("Pick what your Home page is made of")
            .xalign(0.0)
            .css_classes(["dim-label", "caption-12"])
            .build(),
    );
    col.append(&head);
    for (key, text) in HOME_SECTIONS {
        let row = gtk::Box::builder()
            .spacing(12)
            .margin_start(14)
            .margin_end(14)
            .height_request(46)
            .build();
        row.append(
            &gtk::Label::builder()
                .label(text)
                .xalign(0.0)
                .hexpand(true)
                .build(),
        );
        let sw = gtk::Switch::builder()
            .active(ctx.home_section(key))
            .valign(gtk::Align::Center)
            .build();
        sw.update_property(&[gtk::accessible::Property::Label(text)]);
        let c = ctx.clone();
        sw.connect_active_notify(move |s| {
            c.set_pref_bool(&format!("home.{key}"), s.is_active());
            c.ui().home.refresh(&c);
        });
        row.append(&sw);
        col.append(&row);
    }
    gtk::Popover::builder().child(&col).build()
}

/// Ask for a name (new playlist, rename): Enter confirms, empty can't.
fn name_dialog(
    ctx: &Rc<Ctx>,
    heading: &str,
    initial: &str,
    confirm: &str,
    done: impl Fn(String) + 'static,
) {
    let alert = adw::AlertDialog::builder().heading(heading).build();
    alert.add_responses(&[("cancel", "Cancel"), ("ok", confirm)]);
    alert.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    alert.set_default_response(Some("ok"));
    alert.set_close_response("cancel");
    let entry = gtk::Entry::builder()
        .text(initial)
        .activates_default(true)
        .build();
    let a = alert.clone();
    entry.connect_changed(move |e| a.set_response_enabled("ok", !e.text().trim().is_empty()));
    alert.set_extra_child(Some(&entry));
    let e = entry.clone();
    alert.connect_response(None, move |_, r| {
        if r == "ok" {
            let name = e.text().trim().to_string();
            if !name.is_empty() {
                done(name);
            }
        }
    });
    alert.present(Some(&ctx.ui().window));
    entry.grab_focus();
    entry.select_region(0, -1);
}

/// A row with a segmented choice, saved under `key`.
fn choice_row<const N: usize>(
    ctx: &Rc<Ctx>,
    title: &str,
    subtitle: &str,
    choice: super::lyrics::Choice<N>,
    changed: impl Fn(&Rc<Ctx>) + 'static,
) -> adw::ActionRow {
    let (key, options, default) = choice;
    let group = adw::ToggleGroup::builder()
        .homogeneous(true)
        .valign(gtk::Align::Center)
        .css_classes(["capsule", "small"])
        .build();
    for o in options {
        group.add(adw::Toggle::builder().name(o).label(o).build());
    }
    group.set_active_name(Some(ctx.choice(key, &options, default)));
    let c = ctx.clone();
    group.connect_active_name_notify(move |g| {
        if let Some(name) = g.active_name() {
            c.set_choice(key, &name);
            changed(&c);
        }
    });
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .build();
    row.add_suffix(&group);
    row
}

pub fn preferences(ctx: &Rc<Ctx>, page_name: &str) -> adw::PreferencesDialog {
    let dialog = adw::PreferencesDialog::builder()
        .title("Preferences")
        .search_enabled(false)
        .build();
    dialog.add(&general_page(ctx));
    dialog.add(&library_page(ctx, &dialog));
    dialog.add(&lyrics_page(ctx));
    dialog.add(&sidebar_page(ctx));
    dialog.add(&online_page(ctx));
    dialog.set_visible_page_name(page_name);
    dialog
}

fn general_page(ctx: &Rc<Ctx>) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("general")
        .title("General")
        .icon_name("emblem-system-symbolic")
        .build();
    let playback = adw::PreferencesGroup::builder().title("Playback").build();
    let gapless = adw::SwitchRow::builder()
        .title("Gapless Playback")
        .subtitle("No silence between tracks on live and classical albums")
        .active(ctx.pref_bool("gapless"))
        .build();
    let c = ctx.clone();
    gapless.connect_active_notify(move |r| {
        c.set_pref_bool("gapless", r.is_active());
        c.player.set_gapless(r.is_active());
    });
    playback.add(&gapless);
    let autoplay = adw::SwitchRow::builder()
        .title("Keep the Music Going")
        .subtitle("When the queue ends, play similar songs from your library")
        .active(ctx.player.autoplay())
        .build();
    let c = ctx.clone();
    autoplay.connect_active_notify(move |r| {
        c.set_autoplay(r.is_active());
        c.ui().np.refresh_queue(&c);
    });
    playback.add(&autoplay);
    page.add(&playback);

    let appearance = adw::PreferencesGroup::builder().title("Appearance").build();
    let matchc = adw::SwitchRow::builder()
        .title("Album Colours")
        .subtitle("Tint the app with the cover of the song that’s playing, on a dark background")
        .active(super::album_colours())
        .build();
    let c = ctx.clone();
    let style = choice_row(
        ctx,
        "Style",
        "Light or dark, or as the system is set",
        super::STYLE,
        |c| super::apply_style(c),
    );
    let dark_only = |row: &adw::ActionRow, album: bool| {
        row.set_sensitive(!album);
        row.set_subtitle(if album {
            "Album Colours is always dark"
        } else {
            "Light or dark, or as the system is set"
        });
    };
    dark_only(&style, super::album_colours());
    let s2 = style.clone();
    matchc.connect_active_notify(move |r| {
        c.set_album_colours(r.is_active());
        dark_only(&s2, r.is_active());
    });
    appearance.add(&matchc);
    appearance.add(&style);
    // Four options: each its own width, so none gets cut off.
    let styles = adw::ToggleGroup::builder()
        .homogeneous(false)
        .valign(gtk::Align::Center)
        .css_classes(["capsule", "small", "tight"])
        .build();
    for s in ProgressStyle::ALL {
        styles.add(
            adw::Toggle::builder()
                .name(s.name())
                .label(s.name())
                .build(),
        );
    }
    styles.set_active_name(Some(ctx.progress_style().name()));
    let c = ctx.clone();
    styles.connect_active_name_notify(move |g| {
        let name = g.active_name().map(|n| n.to_string()).unwrap_or_default();
        if let Some(s) = ProgressStyle::ALL.into_iter().find(|s| s.name() == name) {
            c.set_progress_style(s);
        }
    });
    let style_row = adw::ActionRow::builder()
        .title("Progress Bar")
        .subtitle("How the seek bar moves")
        .build();
    style_row.add_suffix(&styles);
    appearance.add(&style_row);
    page.add(&appearance);

    let behaviour = adw::PreferencesGroup::builder().title("Behaviour").build();
    let bg = adw::SwitchRow::builder()
        .title("Run in Background")
        .subtitle("Keep playing after the window is closed")
        .active(ctx.pref_bool("background"))
        .build();
    let c = ctx.clone();
    bg.connect_active_notify(move |r| c.set_pref_bool("background", r.is_active()));
    behaviour.add(&bg);
    let notify = adw::SwitchRow::builder()
        .title("Track Change Notifications")
        .subtitle("Show the new song when it starts")
        .active(ctx.pref_bool("notify"))
        .build();
    let c = ctx.clone();
    notify.connect_active_notify(move |r| c.set_pref_bool("notify", r.is_active()));
    behaviour.add(&notify);
    page.add(&behaviour);

    page
}

fn library_page(ctx: &Rc<Ctx>, dialog: &adw::PreferencesDialog) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("library")
        .title("Library")
        .icon_name("folder-music-symbolic")
        .build();
    let library = adw::PreferencesGroup::builder().title("Library").build();
    // Row titles and subtitles are markup: escape anything not ours.
    let folder = adw::ActionRow::builder()
        .title("Music Folder")
        .subtitle(glib::markup_escape_text(&ctx.music_root_label()))
        .build();
    let change = gtk::Button::builder()
        .label("Change…")
        .valign(gtk::Align::Center)
        .build();
    let (c, f) = (ctx.clone(), folder.clone());
    change.connect_clicked(move |b| {
        let fd = gtk::FileDialog::builder()
            .title("Choose your music folder")
            .modal(true)
            .build();
        let (c2, f2) = (c.clone(), f.clone());
        let win = b.root().and_downcast::<gtk::Window>();
        fd.select_folder(win.as_ref(), gio::Cancellable::NONE, move |res| {
            if let Some(path) = res.ok().and_then(|f| f.path()) {
                c2.set_root(path);
                f2.set_subtitle(&glib::markup_escape_text(&c2.music_root_label()));
            }
        });
    });
    folder.add_suffix(&change);
    library.add(&folder);
    // What used to sit at the bottom of the sidebar.
    let stats = {
        let lib = ctx.lib.borrow();
        let gb = ctx.db.library_bytes() as f64 / 1e9;
        let size = if gb >= 1.0 {
            format!("{gb:.1} GB")
        } else {
            format!("{:.0} MB", gb * 1000.0)
        };
        format!(
            "{} · {} · {} · {size}, all on this computer",
            plural(lib.visible().count(), "song"),
            plural(lib.albums.len(), "album"),
            plural(lib.artists.len(), "artist")
        )
    };
    library.add(
        &adw::ActionRow::builder()
            .title("Your Library")
            .subtitle(stats)
            .build(),
    );
    let watch = adw::SwitchRow::builder()
        .title("Watch for New Files")
        .subtitle("Add music as soon as it lands in the folder")
        .active(ctx.pref_bool("watch"))
        .build();
    let c = ctx.clone();
    watch.connect_active_notify(move |r| c.set_watch(r.is_active()));
    library.add(&watch);
    // Rescan Library lives here (LibrarySources), not in the primary menu.
    let rescan = adw::ActionRow::builder()
        .title("Rescan Library")
        .subtitle("Look for songs added, changed or removed in the folder")
        .build();
    let again = gtk::Button::builder()
        .label("Rescan")
        .valign(gtk::Align::Center)
        .action_name("app.rescan")
        .build();
    rescan.add_suffix(&again);
    rescan.set_activatable_widget(Some(&again));
    library.add(&rescan);
    page.add(&library);

    let tools = adw::PreferencesGroup::builder().title("Tidy Up").build();
    let organize = adw::ActionRow::builder()
        .title("Organize Library")
        .subtitle("Sort songs into Artist / Album / 01 Title folders using their tags. Lyrics files, covers, plays and favourites come along.")
        .build();
    let go = gtk::Button::builder()
        .label("Organize…")
        .valign(gtk::Align::Center)
        .build();
    let (c, d) = (ctx.clone(), dialog.downgrade());
    go.connect_clicked(move |_| {
        if let Some(d) = d.upgrade() {
            organize_dialog(&c, &d);
        }
    });
    organize.add_suffix(&go);
    tools.add(&organize);
    page.add(&tools);
    page
}

/// Shows what organizing would do, then does it.
fn organize_dialog(ctx: &Rc<Ctx>, parent: &adw::PreferencesDialog) -> adw::AlertDialog {
    const LAYOUTS: [&str; 2] = ["By Artist", "As Tagged"];
    let alert = adw::AlertDialog::builder()
        .heading("Organize Your Library?")
        .build();
    alert.add_responses(&[("cancel", "Cancel"), ("organize", "Organize")]);
    alert.set_response_appearance("organize", adw::ResponseAppearance::Suggested);
    alert.set_default_response(Some("organize"));
    alert.set_close_response("cancel");

    let extra = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let options = gtk::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk::SelectionMode::None)
        .build();
    let layout = choice_row(
        ctx,
        "Folders",
        "",
        ("organize.layout", LAYOUTS, LAYOUTS[0]),
        |_| {},
    );
    layout.set_tooltip_text(Some("By Artist files collaborations under the main artist; As Tagged uses the album artist exactly"));
    options.append(&layout);
    let fix = adw::SwitchRow::builder()
        .title("Fill In Missing Tags")
        .active(true)
        .build();
    options.append(&fix);
    let preview = gtk::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk::SelectionMode::None)
        .build();
    let sw = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(260)
        .child(&preview)
        .build();
    extra.append(&options);
    extra.append(&sw);
    alert.set_extra_child(Some(&extra));

    let plan: Rc<RefCell<Option<crate::library::organize::Plan>>> = Rc::default();
    let refill: Rc<dyn Fn()> = {
        let (c, alert, fix, preview, sw, plan) = (
            ctx.clone(),
            alert.clone(),
            fix.clone(),
            preview.clone(),
            sw.clone(),
            plan.clone(),
        );
        Rc::new(move || {
            let p =
                c.organize_plan(c.choice("organize.layout", &LAYOUTS, LAYOUTS[0]) == LAYOUTS[0]);
            let base = p.base.clone();
            let rel =
                |x: &std::path::Path| x.strip_prefix(&base).unwrap_or(x).display().to_string();
            let base_label = match base.strip_prefix(glib::home_dir()) {
                Ok(r) => format!("~/{}", r.display()),
                Err(_) => base.display().to_string(),
            };
            alert.set_body(&if p.moves.is_empty() {
                format!("All {} songs are already in the right folders.", p.in_place)
            } else {
                format!(
                    "{} will move into {base_label}; {} already in place.",
                    plural(p.moves.len(), "song"),
                    p.in_place
                )
            });
            preview.remove_all();
            for m in p.moves.iter().take(40) {
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&rel(&m.to)))
                    .subtitle(glib::markup_escape_text(&format!("from {}", rel(&m.from))))
                    .title_lines(2)
                    .subtitle_lines(2)
                    .build();
                preview.append(&row);
            }
            if p.moves.len() > 40 {
                preview.append(
                    &adw::ActionRow::builder()
                        .title(format!("…and {} more", p.moves.len() - 40))
                        .build(),
                );
            }
            sw.set_visible(!p.moves.is_empty());
            fix.set_visible(!p.fixes.is_empty());
            fix.set_subtitle(&format!(
                "{} missing a title, artist or album. Only empty tags are written.",
                plural(p.fixes.len(), "song")
            ));
            alert.set_response_enabled("organize", !p.moves.is_empty() || !p.fixes.is_empty());
            plan.replace(Some(p));
        })
    };
    refill();
    if let Some(group) = find_toggle_group(layout.upcast_ref()) {
        let r = refill.clone();
        group.connect_active_name_notify(move |_| r());
    }
    let c = ctx.clone();
    alert.connect_response(None, move |_, response| {
        if response == "organize"
            && let Some(p) = plan.take()
        {
            c.organize(p, fix.is_active());
        }
    });
    alert.present(Some(parent));
    alert
}

/// The segmented control inside a `choice_row`.
fn find_toggle_group(w: &gtk::Widget) -> Option<adw::ToggleGroup> {
    if let Some(g) = w.downcast_ref::<adw::ToggleGroup>() {
        return Some(g.clone());
    }
    let mut child = w.first_child();
    while let Some(c) = child {
        if let Some(g) = find_toggle_group(&c) {
            return Some(g);
        }
        child = c.next_sibling();
    }
    None
}

fn lyrics_page(ctx: &Rc<Ctx>) -> adw::PreferencesPage {
    use super::lyrics::{ALIGN, LOOK, MOTION, SCRIPT, SIZE};
    let page = adw::PreferencesPage::builder()
        .name("lyrics")
        .title("Lyrics")
        .icon_name("format-justify-left-symbolic")
        .build();
    let style = adw::PreferencesGroup::builder().title("Style").build();
    let restyle = |c: &Rc<Ctx>| c.ui().np.lyrics.restyle(c);
    style.add(&choice_row(
        ctx,
        "Look",
        "Story mixes sizes like a lyrics sticker",
        LOOK,
        restyle,
    ));
    style.add(&choice_row(
        ctx,
        "Motion",
        "How the sung line moves",
        MOTION,
        restyle,
    ));
    style.add(&choice_row(ctx, "Text Size", "", SIZE, restyle));
    style.add(&choice_row(ctx, "Alignment", "", ALIGN, restyle));
    style.add(&choice_row(
        ctx,
        "Script",
        "Punjabi and Hindi in Latin letters, for reading along",
        SCRIPT,
        |c| {
            c.ui().np.lyrics.restyle(c);
            let playing = c
                .player
                .current()
                .and_then(|id| c.lib.borrow().get(id).cloned());
            c.ui().bar.set_lyrics(c, playing.as_ref());
        },
    ));
    page.add(&style);

    let synced = adw::PreferencesGroup::builder()
        .title("Synced Lyrics")
        .description("Lyrics stored in a song’s tags usually have no timing, so Raag guesses. lrclib.net, and YouTube Music when it’s on, have real timings for many songs.")
        .build();
    let needing = ctx.songs_needing_lyrics().len();
    let fix = adw::ActionRow::builder()
        .title("Fix Lyrics for All Songs")
        .subtitle(if needing == 0 {
            "Every song has synced lyrics".to_string()
        } else {
            format!("{} without timed lyrics", plural(needing, "song"))
        })
        .build();
    let run = gtk::Button::builder()
        .label("Fix All")
        .valign(gtk::Align::Center)
        .sensitive(needing > 0 && !ctx.tool_running.get() && !ctx.offline())
        .build();
    if ctx.offline() {
        fix.set_subtitle("Working offline · turn it off on the Online page to download lyrics");
    }
    run.add_css_class("suggested-action");
    let save = adw::SwitchRow::builder()
        .title("Save Lyrics Next to Songs")
        .subtitle("When a song plays, its synced lyrics are saved beside it as a .lrc file, so other players get them too. Never replaces a lyrics file that’s already there.")
        .active(ctx.pref_bool("lyrics-save-files"))
        .build();
    let c = ctx.clone();
    save.connect_active_notify(move |r| c.set_pref_bool("lyrics-save-files", r.is_active()));
    let (c, row) = (ctx.clone(), fix.clone());
    run.connect_clicked(move |b| {
        b.set_sensitive(false);
        row.set_subtitle("Running · progress shows at the bottom of the sidebar");
        c.fix_all_lyrics(c.pref_bool("lyrics-save-files"));
    });
    fix.add_suffix(&run);
    synced.add(&save);
    synced.add(&fix);
    page.add(&synced);
    page
}

/// Everything that touches the internet, in one place.
fn online_page(ctx: &Rc<Ctx>) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("online")
        .title("Online")
        .icon_name("network-wireless-symbolic")
        .build();

    let mode = adw::PreferencesGroup::builder()
        .description("Raag plays your files without the internet. The settings below are the only things that connect.")
        .build();
    let offline = adw::SwitchRow::builder()
        .title("Work Offline")
        .subtitle("Nothing connects to the internet: no YouTube Music, no lyrics downloads")
        .active(ctx.offline())
        .build();
    mode.add(&offline);
    page.add(&mode);

    let yt = adw::PreferencesGroup::builder()
        .title("YouTube Music")
        .description("Search, stream and download from YouTube Music, without an account. Sign in only if you want your own likes and playlists.")
        .build();
    let use_yt = adw::SwitchRow::builder()
        .title("Use YouTube Music")
        .active(ctx.pref_bool("youtube"))
        .build();
    yt.add(&use_yt);
    let signin = adw::SwitchRow::builder()
        .title("Sign In With Your Account")
        .subtitle("Your likes, playlists and Premium-quality downloads. The login is read from your browser when needed and kept in memory only.")
        .active(ctx.youtube_account())
        .build();
    yt.add(&signin);
    let browsers = crate::online::browsers();
    let names: Vec<&str> = browsers.iter().map(|b| b.name.as_str()).collect();
    let browser = adw::ComboRow::builder()
        .title("Sign In With")
        .model(&gtk::StringList::new(&names))
        .build();
    if let Some(i) = ctx
        .youtube_browser()
        .and_then(|b| browsers.iter().position(|x| *x == b))
    {
        browser.set_selected(i as u32);
    }
    if browsers.is_empty() {
        browser.set_subtitle("No supported browser found. Firefox, Chrome, Brave, Edge, Vivaldi, Opera, LibreWolf, Zen and others work.");
        browser.set_sensitive(false);
    } else {
        browser.set_subtitle("Be signed in to music.youtube.com there");
    }
    yt.add(&browser);
    let account = adw::ActionRow::builder().title("Account").build();
    let check = gtk::Button::builder()
        .label("Check")
        .valign(gtk::Align::Center)
        .build();
    account.add_suffix(&check);
    yt.add(&account);
    // The browser and account rows only matter when signing in.
    let account_rows = {
        let (browser, account) = (browser.clone(), account.clone());
        move |on: bool| {
            browser.set_visible(on);
            account.set_visible(on);
        }
    };
    account_rows(ctx.youtube_account());
    if !crate::online::available() {
        use_yt.set_subtitle("Needs gytmdl: pipx install gytmdl");
        use_yt.set_sensitive(false);
        signin.set_visible(false);
        account_rows(false);
    }
    page.add(&yt);

    let lyrics = adw::PreferencesGroup::builder().title("Lyrics").build();
    let lrc = adw::SwitchRow::builder()
        .title("Download Synced Lyrics")
        .subtitle("Look up lyrics on lrclib.net, and on YouTube Music when it’s on, for songs that have none. Sends the song’s title, artist, album and length.")
        .active(ctx.pref_bool("lyrics-online"))
        .build();
    let c = ctx.clone();
    lrc.connect_active_notify(move |r| c.set_pref_bool("lyrics-online", r.is_active()));
    lyrics.add(&lrc);
    page.add(&lyrics);

    // Account status: asks YouTube Music only when "Check" is pressed or
    // something changes, never just for opening Preferences.
    let status: Rc<dyn Fn(bool)> = {
        let (c, account, check) = (ctx.clone(), account.clone(), check.clone());
        Rc::new(move |ask: bool| {
            let idle = if c.offline() {
                Some("Off while working offline")
            } else if !c.pref_bool("youtube") {
                Some("Off · Raag won’t connect to YouTube")
            } else if c.ytm().is_none() {
                Some("Couldn’t start YouTube Music")
            } else if c.youtube_login().is_none() {
                Some("No supported browser found")
            } else {
                None
            };
            check.set_sensitive(idle.is_none());
            if let Some(text) = idle {
                account.set_subtitle(text);
                return;
            }
            let who = c
                .youtube_browser()
                .map(|b| b.name)
                .unwrap_or_else(|| "your browser".into());
            if !ask {
                account.set_subtitle(&format!("Using your login from {who}"));
                return;
            }
            account.set_subtitle("Checking…");
            check.set_sensitive(false);
            let (c, account, check) = (c.clone(), account.clone(), check.clone());
            glib::spawn_future_local(async move {
                let Some(ytm) = c.ytm() else { return };
                let text = match ytm.playlists().await {
                    Ok(p) => format!("Signed in with {who} · {}", plural(p.len() + 1, "playlist")),
                    Err(e)
                        if e.contains("ookie")
                            || e.contains("sign")
                            || e.contains("Sign")
                            || e.contains("401")
                            || e.contains("403") =>
                    {
                        format!("Not signed in · open music.youtube.com in {who} and sign in")
                    }
                    Err(e) => format!(
                        "Couldn’t reach YouTube Music ({})",
                        e.chars().take(80).collect::<String>()
                    ),
                };
                account.set_subtitle(&glib::markup_escape_text(&text));
                check.set_sensitive(true);
            });
        })
    };
    status(false);
    let st = status.clone();
    check.connect_clicked(move |_| st(true));

    let sync = {
        let (c, yt, lyrics) = (ctx.clone(), yt.clone(), lyrics.clone());
        move || {
            yt.set_sensitive(!c.offline());
            lyrics.set_sensitive(!c.offline());
        }
    };
    sync();
    let (c, st, sy) = (ctx.clone(), status.clone(), sync.clone());
    offline.connect_active_notify(move |r| {
        c.set_pref_bool("offline", r.is_active());
        c.apply_online();
        sy();
        st(false);
    });
    let (c, st) = (ctx.clone(), status.clone());
    use_yt.connect_active_notify(move |r| {
        c.set_pref_bool("youtube", r.is_active());
        c.apply_online();
        st(r.is_active());
    });
    let (c, st) = (ctx.clone(), status.clone());
    signin.connect_active_notify(move |r| {
        c.set_pref_bool("youtube-account", r.is_active());
        account_rows(r.is_active());
        c.restart_youtube();
        st(r.is_active());
    });
    let (c, st) = (ctx.clone(), status.clone());
    browser.connect_selected_notify(move |r| {
        if let Some(b) = browsers.get(r.selected() as usize) {
            c.prefs.set_string("youtube-browser", &b.key);
            c.restart_youtube();
            st(true);
        }
    });
    page
}

fn sidebar_page(ctx: &Rc<Ctx>) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("sidebar")
        .title("Sidebar")
        .icon_name("sidebar-show-symbolic")
        .build();
    let layout = adw::PreferencesGroup::builder().title("Layout").build();
    let shown = adw::SwitchRow::builder()
        .title("Show Sidebar")
        .subtitle("Toggle anytime with F9")
        .build();
    ctx.ui()
        .split
        .bind_property("show-sidebar", &shown, "active")
        .bidirectional()
        .sync_create()
        .build();
    let c = ctx.clone();
    shown.connect_active_notify(move |r| {
        if !c.ui().split.is_collapsed() {
            c.prefs.set_bool("sidebar-hidden", !r.is_active());
        }
    });
    layout.add(&shown);
    layout.add(&choice_row(
        ctx,
        "Width",
        "Icons shrinks it to a slim rail",
        sidebar::Width::CHOICE,
        |c| c.ui().apply_sidebar_prefs(c),
    ));
    page.add(&layout);

    let parts = adw::PreferencesGroup::builder()
        .title("Show in Sidebar")
        .description("Pin albums and artists with the pin button on their page. Right-click a pin to remove it.")
        .build();
    for (key, title) in sidebar::PARTS {
        let row = adw::SwitchRow::builder()
            .title(title)
            .active(sidebar::shows(ctx, key))
            .build();
        let c = ctx.clone();
        row.connect_active_notify(move |r| {
            c.set_pref_bool(&format!("sidebar.{key}"), r.is_active());
            c.ui().apply_sidebar_prefs(&c);
        });
        parts.add(&row);
    }
    page.add(&parts);
    page
}

fn install_actions(ctx: &Rc<Ctx>, search_btn: &gtk::ToggleButton) {
    let app = &ctx.app;
    let simple = |name: &str, f: Box<dyn Fn()>| {
        let a = gio::SimpleAction::new(name, None);
        a.connect_activate(move |_, _| f());
        app.add_action(&a);
    };
    let c = ctx.clone();
    simple("play-pause", Box::new(move || c.player.play_pause()));
    let c = ctx.clone();
    simple("next", Box::new(move || c.player.next()));
    let c = ctx.clone();
    simple("previous", Box::new(move || c.player.previous()));
    let c = ctx.clone();
    simple("shuffle-all", Box::new(move || c.shuffle_all()));
    let c = ctx.clone();
    simple("rescan", Box::new(move || c.rescan()));
    let c = ctx.clone();
    simple("raise", Box::new(move || c.raise()));
    let a = app.clone();
    simple("quit", Box::new(move || a.quit()));
    let b = search_btn.clone();
    simple("search", Box::new(move || b.set_active(!b.is_active())));
    let c = ctx.clone();
    simple(
        "toggle-now-playing",
        Box::new(move || {
            let ui = c.ui();
            if ui.np_open() {
                ui.close_np()
            } else {
                ui.open_np(None)
            }
        }),
    );
    let c = ctx.clone();
    simple(
        "preferences",
        Box::new(move || preferences(&c, "general").present(Some(&c.ui().window))),
    );
    let c = ctx.clone();
    simple(
        "customize-sidebar",
        Box::new(move || preferences(&c, "sidebar").present(Some(&c.ui().window))),
    );
    let c = ctx.clone();
    simple(
        "toggle-sidebar",
        Box::new(move || c.ui().toggle_sidebar(&c)),
    );
    let c = ctx.clone();
    simple(
        "about",
        Box::new(move || {
            // Name, developer, version, website, issues, licence and the
            // release notes come from the AppStream metainfo, so About and
            // Flathub always say the same.
            let about = adw::AboutDialog::from_appdata(
                &format!("{}/metainfo.xml", crate::config::RESOURCES),
                Some(env!("CARGO_PKG_VERSION")),
            );
            // The installed icon carries this build's ID (…Raag.Devel too);
            // a development build run from Cargo only has the normal one.
            let theme =
                gtk::IconTheme::for_display(&gtk::prelude::WidgetExt::display(&c.ui().window));
            let icon = if theme.has_icon(APP_ID) {
                APP_ID
            } else {
                crate::config::SCHEMA_ID
            };
            about.set_application_icon(icon);
            about.set_developers(&["Naveen"]);
            about.present(Some(&c.ui().window));
        }),
    );
    let c = ctx.clone();
    simple(
        "shortcuts",
        Box::new(move || {
            // From data/ui/shortcuts-dialog.blp.
            let dialog: adw::ShortcutsDialog = gtk::Builder::from_resource(&format!(
                "{}/ui/shortcuts-dialog.ui",
                crate::config::RESOURCES
            ))
            .object("shortcuts_dialog")
            .expect("shortcuts_dialog in shortcuts-dialog.ui");
            dialog.present(Some(&c.ui().window));
        }),
    );

    let with_id = |name: &str, f: Box<dyn Fn(i64)>| {
        let a = gio::SimpleAction::new(name, Some(glib::VariantTy::INT64));
        a.connect_activate(move |_, p| {
            if let Some(id) = p.and_then(|v| v.get::<i64>()) {
                f(id);
            }
        });
        app.add_action(&a);
    };
    let c = ctx.clone();
    with_id(
        "play-next",
        Box::new(move |id| {
            c.player.enqueue_next(id);
            if let Some(t) = c.lib.borrow().get(id) {
                c.ui().toast(&format!("“{}” will play next", t.title));
            }
        }),
    );
    let c = ctx.clone();
    with_id("radio", Box::new(move |id| c.start_radio(id)));

    // Playlists
    let c = ctx.clone();
    with_id(
        "playlist-new",
        Box::new(move |song| {
            let n = c.playlists.borrow().len() + 1;
            let c2 = c.clone();
            name_dialog(
                &c,
                "New Playlist",
                &format!("Playlist {n}"),
                "Create",
                move |name| {
                    let ids: Vec<i64> = if song >= 0 { vec![song] } else { vec![] };
                    if let Some(id) = c2.create_playlist(&name, &ids)
                        && ids.is_empty()
                    {
                        c2.ui().show_playlist(&c2, id, true);
                    }
                },
            );
        }),
    );
    let c = ctx.clone();
    with_id(
        "playlist-rename",
        Box::new(move |id| {
            let Some(p) = c.playlist(id) else { return };
            let c2 = c.clone();
            name_dialog(&c, "Rename Playlist", &p.name, "Rename", move |name| {
                c2.rename_playlist(id, &name)
            });
        }),
    );
    let c = ctx.clone();
    with_id("playlist-delete", Box::new(move |id| c.delete_playlist(id)));
    let add = gio::SimpleAction::new(
        "playlist-add",
        Some(glib::VariantTy::new("(xx)").expect("valid type")),
    );
    let c = ctx.clone();
    add.connect_activate(move |_, p| {
        if let Some((list, song)) = p.and_then(|v| v.get::<(i64, i64)>()) {
            c.add_to_playlist(list, &[song]);
        }
    });
    app.add_action(&add);

    let artist = gio::SimpleAction::new("artist", Some(glib::VariantTy::STRING));
    let c = ctx.clone();
    artist.connect_activate(move |_, p| {
        if let Some(name) = p.and_then(|v| v.get::<String>()) {
            c.ui().show_artist(&c, &name);
        }
    });
    app.add_action(&artist);

    app.set_accels_for_action("app.play-pause", &["<Ctrl>space"]);
    app.set_accels_for_action("app.next", &["<Ctrl>Right"]);
    app.set_accels_for_action("app.previous", &["<Ctrl>Left"]);
    app.set_accels_for_action("app.search", &["<Ctrl>f"]);
    app.set_accels_for_action("app.rescan", &["<Ctrl>r"]);
    app.set_accels_for_action("app.toggle-now-playing", &["<Ctrl>p"]);
    app.set_accels_for_action("app.preferences", &["<Ctrl>comma"]);
    app.set_accels_for_action("app.quit", &["<Ctrl>q"]);
    app.set_accels_for_action("app.shortcuts", &["<Ctrl>question"]);
    app.set_accels_for_action("window.close", &["<Ctrl>w"]);
    app.set_accels_for_action("app.toggle-sidebar", &["F9"]);
}
