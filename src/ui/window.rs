//! The window (RaagLayout guide): toasts over everything; a bottom sheet
//! with Raag's player bar in its bar slot and the full player as its sheet;
//! a navigation split view with the sidebar and the library, whose top page
//! has the All/Mixes/Albums/Artists switch. The widget tree is
//! data/ui/window.blp; this fills its slots and runs it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use super::backdrop::{Backdrop, Mode};
use super::bigtitle::BigTitle;
use super::gestures;
use super::home::HomePage;
use super::nowplaying::NowPlaying;
use super::pages::{self, GridKind, GridPage, ListPage};
use super::playerbar::PlayerBar;
use super::progress::Progress;
use super::sidebar::{self, Sidebar};
use super::widgets::plural;
use crate::app::{Ctx, ProgressStyle};
use crate::config::{APP_ID, APP_NAME};
use crate::library::Track;

/// The sections, as the sidebar lists them.
const SECTIONS: [&str; 6] = ["home", "mixes", "all", "albums", "artists", "favs"];

/// A section name, also from settings or older code ("songs", "home").
fn section(key: &str) -> &'static str {
    SECTIONS.into_iter().find(|s| *s == key).unwrap_or("home")
}

fn section_title(key: &str) -> &'static str {
    match key {
        "home" => "Home",
        "mixes" => "Mixes",
        "albums" => "Albums",
        "artists" => "Artists",
        "favs" => "Favourites",
        _ => "Songs",
    }
}

/// Preferences' Music Folders list, and how to refill it.
type FolderList = (glib::WeakRef<gtk::ListBox>, Option<Rc<dyn Fn()>>);

/// Where you are: the section on the top page, the pages pushed over it,
/// and search. Each pushed page has its own header with a back button.
struct Nav {
    /// The top page's content: "browse" (the sections) or "search".
    outer: gtk::Stack,
    view: adw::NavigationView,
    root_page: adw::NavigationPage,
    /// The sections.
    roots: gtk::Stack,
    /// The top header's title: the section, or Search.
    title: adw::WindowTitle,
    root: Cell<&'static str>,
    /// Pages pushed over the top page: (tag, its header's title).
    pages: RefCell<Vec<(String, adw::WindowTitle)>>,
    counter: Cell<u32>,
    searching: Cell<bool>,
    /// The search on screen has results.
    found: Cell<bool>,
}

impl Nav {
    fn update_header(&self, ctx: &Ctx) {
        let root = self.root.get();
        self.root_page.set_title(section_title(root));
        if self.searching.get() {
            return;
        }
        self.title.set_title(section_title(root));
        let subtitle = {
            let lib = ctx.lib.borrow();
            match root {
                "all" => plural(lib.visible().count(), "song"),
                "albums" => plural(lib.albums.len(), "album"),
                "artists" => plural(lib.artists.len(), "artist"),
                "mixes" => match ctx.mixes.borrow().len() {
                    1 => "1 mix".to_string(),
                    n => format!("{n} mixes"),
                },
                _ => String::new(),
            }
        };
        let subtitle = match root {
            "favs" => plural(ctx.fav_ids().len(), "song"),
            _ => subtitle,
        };
        self.title.set_subtitle(&subtitle);
    }

    fn clear_history(&self) {
        if !self.pages.borrow().is_empty() {
            self.pages.borrow_mut().clear();
            self.view.replace(std::slice::from_ref(&self.root_page));
        }
    }

    /// The section on screen, if one is (not a pushed page or search).
    fn visible_root(&self) -> Option<&'static str> {
        (!self.searching.get() && self.pages.borrow().is_empty()).then(|| self.root.get())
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

/// A click on the bar's open space opens the full player. Its buttons and
/// seek line claim their own presses, so they never get here.
fn open_on_click(ctx: &Rc<Ctx>, bar: &gtk::Box) {
    let click = gtk::GestureClick::new();
    let from = Rc::new(Cell::new((0.0, 0.0)));
    let start = from.clone();
    click.connect_pressed(move |_, _, x, y| start.set((x, y)));
    let c = ctx.clone();
    click.connect_released(move |g, _, x, y| {
        let (x0, y0): (f64, f64) = from.get();
        // A press that wandered off isn't a click, and neither is one in a
        // popover hanging off the bar (volume).
        let slid = (x - x0).hypot(y - y0) > 8.0;
        if !slid && g.widget().is_some_and(|w| w.contains(x, y)) {
            c.ui().open_np(None);
        }
    });
    bar.add_controller(click);
}

/// SelectionMode's actions work only while choosing (so Escape does its
/// usual job otherwise).
fn set_selection_actions(app: &adw::Application, on: bool) {
    for name in [
        "select-cancel",
        "selection-play",
        "selection-play-next",
        "selection-queue",
    ] {
        if let Some(a) = app.lookup_action(name).and_downcast::<gio::SimpleAction>() {
            a.set_enabled(on);
        }
    }
}

/// DetailHeader: a page with a big title (`.detail-title`) in a scrolled
/// window keeps the header bar's title empty until that title scrolls out
/// of view, then shows the name there.
fn title_when_scrolled(
    heading: &adw::WindowTitle,
    page: &gtk::Widget,
    title: &str,
    subtitle: &str,
) {
    fn find<T: IsA<gtk::Widget>>(w: &gtk::Widget, ok: &dyn Fn(&T) -> bool) -> Option<T> {
        if let Some(t) = w.downcast_ref::<T>()
            && ok(t)
        {
            return Some(t.clone());
        }
        let mut c = w.first_child();
        while let Some(child) = c {
            if let Some(found) = find(&child, ok) {
                return Some(found);
            }
            c = child.next_sibling();
        }
        None
    }
    let Some(sw) = find::<gtk::ScrolledWindow>(page, &|_| true) else {
        return;
    };
    let Some(big) = find::<gtk::Label>(page, &|l| l.has_css_class("detail-title")) else {
        // Song pages build their header only once they're on screen: look
        // again then.
        let (h, t, st) = (heading.downgrade(), title.to_string(), subtitle.to_string());
        let once: Rc<Cell<bool>> = Rc::default();
        page.connect_map(move |p| {
            if once.replace(true) {
                return;
            }
            let (h, p, t, st) = (h.clone(), p.clone(), t.clone(), st.clone());
            glib::idle_add_local_once(move || {
                if let Some(h) = h.upgrade()
                    && find::<gtk::Label>(&p, &|l| l.has_css_class("detail-title")).is_some()
                {
                    title_when_scrolled(&h, &p, &t, &st);
                }
            });
        });
        return;
    };
    heading.set_title("");
    heading.set_subtitle("");
    let (h, title, subtitle) = (heading.downgrade(), title.to_string(), subtitle.to_string());
    let adj = sw.vadjustment();
    let sw = sw.downgrade();
    let update = move |adj: &gtk::Adjustment| {
        let (Some(h), Some(content)) = (h.upgrade(), sw.upgrade().and_then(|s| s.child())) else {
            return;
        };
        // Not measurable: a long list dropped it, far above.
        let gone = big
            .compute_bounds(&content)
            .is_none_or(|b| ((b.y() + b.height()) as f64) < adj.value());
        let (t, s) = if gone {
            (title.as_str(), subtitle.as_str())
        } else {
            ("", "")
        };
        if h.title() != t {
            h.set_title(t);
            h.set_subtitle(s);
        }
    };
    adj.connect_value_changed(update);
}

/// Seconds out of sight before a section frees its cards and covers.
const UNLOAD_SECS: u32 = 30;

/// The row of a dialog called `title`.
fn find_row(w: &gtk::Widget, title: &str) -> Option<adw::PreferencesRow> {
    use adw::prelude::PreferencesRowExt;
    if let Some(r) = w.downcast_ref::<adw::PreferencesRow>()
        && r.title().replace('_', "") == title
    {
        return Some(r.clone());
    }
    let mut c = w.first_child();
    while let Some(x) = c {
        if let Some(found) = find_row(&x, title) {
            return Some(found);
        }
        c = x.next_sibling();
    }
    None
}

/// "Support Taara" on About's first page, under Report an Issue, looking
/// like its neighbours. AdwAboutDialog has no place for it there, so it
/// goes into the dialog's own list (call it once the dialog is shown: its
/// rows are built then); if a libadwaita version builds that differently,
/// it falls back to a link under Details.
fn support_row(about: &adw::AboutDialog) {
    use adw::prelude::PreferencesRowExt;
    let url = crate::config::DONATE_URL;
    let issue = find_row(about.upcast_ref(), "Report an Issue");
    let Some((issue, list)) =
        issue.and_then(|r| r.parent().and_downcast::<gtk::ListBox>().map(|l| (r, l)))
    else {
        about.add_link("Support Taara", url);
        return;
    };
    // The same kind of row as Report an Issue (AdwLinkRow, newer than
    // these bindings), or one that looks and works like it.
    let link_row = glib::Type::from_name("AdwLinkRow")
        .filter(|t| t.is_a(adw::PreferencesRow::static_type()))
        .and_then(|t| {
            let row = glib::Object::with_type(t);
            row.find_property("uri")?;
            row.set_property("uri", url);
            row.downcast::<adw::PreferencesRow>().ok()
        });
    let row: adw::PreferencesRow = match link_row {
        Some(r) => r,
        None => {
            let r = adw::ActionRow::builder().activatable(true).build();
            r.add_suffix(&gtk::Image::from_icon_name("adw-external-link-symbolic"));
            let a = about.downgrade();
            r.connect_activated(move |_| {
                let parent = a
                    .upgrade()
                    .and_then(|a| a.root())
                    .and_downcast::<gtk::Window>();
                gtk::UriLauncher::new(url).launch(
                    parent.as_ref(),
                    gtk::gio::Cancellable::NONE,
                    |_| {},
                );
            });
            r.upcast()
        }
    };
    row.set_title("_Support Taara");
    row.set_use_underline(true);
    row.set_tooltip_text(Some(url));
    list.insert(&row, issue.index() + 1);
}

/// Every widget under `w` (and `w`) that `f` says yes to.
fn find_all(w: &gtk::Widget, f: &dyn Fn(&gtk::Widget) -> bool) -> Vec<gtk::Widget> {
    let mut found = Vec::new();
    let mut todo = vec![w.clone()];
    while let Some(w) = todo.pop() {
        let mut c = w.first_child();
        while let Some(x) = c {
            c = x.next_sibling();
            todo.push(x);
        }
        if f(&w) {
            found.push(w);
        }
    }
    found
}

/// About's What's New, as a timeline of every release. About's own page of
/// plain text stays if this libadwaita has it elsewhere.
fn releases_page(about: &adw::AboutDialog) {
    let pages = find_all(about.upcast_ref(), &|w| w.is::<adw::NavigationView>());
    let page = pages
        .iter()
        .filter_map(|w| w.downcast_ref::<adw::NavigationView>())
        .find_map(|v| v.find_page("whatsnew"));
    let xml = gio::resources_lookup_data(
        &format!("{}/metainfo.xml", crate::config::RESOURCES),
        gio::ResourceLookupFlags::NONE,
    );
    if let (Some(page), Ok(xml)) = (page, xml) {
        let xml = String::from_utf8_lossy(&xml);
        page.set_child(Some(&super::whatsnew::page(&xml)));
    }
}

/// Make About as tall as its first page, so nothing in it has to scroll
/// (unless the window itself is shorter).
fn show_all_rows(about: &adw::AboutDialog) {
    for w in find_all(about.upcast_ref(), &|w| {
        w.has_css_class("icon-dropshadow") || w.is::<adw::HeaderBar>()
    }) {
        if let Some(icon) = w.downcast_ref::<gtk::Image>() {
            icon.set_pixel_size(88);
        } else if let Some(bar) = w.downcast_ref::<adw::HeaderBar>() {
            bar.set_show_title(true);
        }
    }
    let first = find_all(about.upcast_ref(), &|w| w.has_css_class("main-page"));
    let Some(child) = first
        .first()
        .and_then(|w| w.downcast_ref::<gtk::ScrolledWindow>())
        .and_then(|s| s.child())
    else {
        return;
    };
    let rows = child
        .measure(gtk::Orientation::Vertical, about.content_width())
        .1;
    // The header bar.
    about.set_content_height(rows + 60);
}

/// Line up the Shortcuts window: every key cap as tall as the next, and no
/// buttons that jump between its sections, as it's one short page.
fn tidy_shortcuts(dialog: &adw::ShortcutsDialog) {
    dialog.set_content_width(560);
    // Its name in the title bar, and the search under it.
    let bars = find_all(dialog.upcast_ref(), &|w| w.is::<adw::HeaderBar>());
    if let Some(bar) = bars
        .first()
        .and_then(|w| w.downcast_ref::<adw::HeaderBar>())
        && let Some(view) = bar.ancestor(adw::ToolbarView::static_type())
        && let Some(search) = bar.title_widget()
    {
        bar.set_title_widget(Some(&adw::WindowTitle::new("Keyboard shortcuts", "")));
        let line = gtk::Box::builder().css_classes(["dialog-search"]).build();
        search.set_hexpand(true);
        line.append(&search);
        if let Some(view) = view.downcast_ref::<adw::ToolbarView>() {
            view.add_top_bar(&line);
        }
    }
    let all = find_all(dialog.upcast_ref(), &|w| {
        w.has_css_class("keycap") || w.has_css_class("navigation-box")
    });
    for w in all {
        if w.has_css_class("keycap") {
            w.set_valign(gtk::Align::Center);
            continue;
        }
        // The group made for them, or it leaves a gap.
        match w.ancestor(adw::PreferencesGroup::static_type()) {
            Some(group) => group.set_visible(false),
            None => w.set_visible(false),
        }
    }
}

/// The sidebar's width range (window.blp's split view).
const SIDEBAR_MAX: f64 = 280.0;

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

/// One change Ctrl+Z can take back. `spent` once its toast's button did.
struct Undo {
    spent: Rc<Cell<bool>>,
    run: Box<dyn Fn()>,
}

pub struct Ui {
    pub window: adw::ApplicationWindow,
    /// Problems you need to act on (Banner).
    banner: super::notice::Notice,
    /// Where the open pages belong, by their tags.
    homes: RefCell<std::collections::HashMap<String, Home>>,
    menu_button: gtk::MenuButton,
    /// What Ctrl+Z takes back, newest last.
    undos: RefCell<Vec<Undo>>,
    #[cfg_attr(not(feature = "devtools"), allow(dead_code))]
    search_entry: gtk::SearchEntry,
    scope: adw::ToggleGroup,
    toasts: adw::ToastOverlay,
    pub sidebar: Rc<Sidebar>,
    pub home: Rc<HomePage>,
    /// Scan status for Preferences ("Up to date · checked at 9:11 AM").
    scan_status: RefCell<String>,
    scan_row: RefCell<glib::WeakRef<adw::ActionRow>>,
    /// Preferences' Music Folders list, and how to fill it, while open.
    folders_list: RefCell<FolderList>,
    pub(crate) mixes: Rc<GridPage>,
    pub(crate) albums: Rc<GridPage>,
    pub(crate) artists: Rc<GridPage>,
    songs: Rc<ListPage>,
    favs: Rc<ListPage>,
    pub bar: Rc<PlayerBar>,
    pub np: Rc<NowPlaying>,
    np_rev: adw::BottomSheet,
    nav: Rc<Nav>,
    search_btn: gtk::ToggleButton,
    /// SelectionMode: the Select button, the header that replaces the
    /// usual one while choosing, its title, the action bar, and what's
    /// being chosen in.
    select_button: gtk::Button,
    merge_button: gtk::Button,
    header: adw::HeaderBar,
    /// Phones: back to Library from a section, and Favourites' own ⋮.
    library_btn: gtk::Button,
    favs_more: gtk::MenuButton,
    select_header: adw::HeaderBar,
    select_title: adw::WindowTitle,
    select_bar: gtk::ActionBar,
    /// Between phone and desktop, the sidebar is this strip of icons.
    rail: super::rail::Rail,
    /// Phones: the big names of the top page, and of Library and Playlists.
    big: BigTitle,
    side_big: BigTitle,
    chips: super::search::Chips,
    /// How much of the page the floating bars cover, and the CSS that says so.
    under: Cell<i32>,
    under_css: gtk::CssProvider,
    selecting: RefCell<Option<Rc<dyn super::selection::Selectable>>>,
    /// Pushing a page from search results (Show All): keep the search.
    keep_search: Cell<bool>,
    pub split: adw::OverlaySplitView,
    sidebar_page: adw::NavigationPage,
    /// Phones: Home, Search, Library and Playlists at the bottom.
    orbit: super::orbit::Orbit,
    sidebar_toggle: gtk::Button,
    /// Scanning, downloads and library tools.
    progress: Progress,
    /// Runs the open search again (lyrics search finished building).
    search_again: RefCell<Option<Rc<dyn Fn()>>>,
    /// (compact, narrow, tiny, short) as last applied by `update_layout`.
    layout: Cell<Option<[bool; 4]>>,
    /// Pages whose content is out of date; rebuilt when next shown.
    dirty: RefCell<std::collections::HashSet<&'static str>>,
    /// Navigation tag → playlist id, for open playlist pages.
    playlist_tags: RefCell<std::collections::HashMap<String, i64>>,
    /// The section last on screen, timers that free the heavy ones after
    /// they've been out of sight a while, and where they were scrolled.
    shown_root: Cell<Option<&'static str>>,
    unload_timers: RefCell<std::collections::HashMap<&'static str, glib::SourceId>>,
    saved_scroll: RefCell<std::collections::HashMap<&'static str, f64>>,
}

/// Where in the sidebar a page belongs.
enum Home {
    Section(&'static str),
    Playlist(i64),
    Online(String),
}

impl Ui {
    /// Show a problem under the header bar until the next good scan.
    pub fn show_problem(&self, title: &str, body: &str) {
        crate::log::warn(&format!("{title}: {body}"));
        self.banner.show(title, body);
    }

    pub fn clear_problem(&self) {
        self.banner.hide();
    }

    pub fn toast(&self, text: &str) {
        self.add_toast(adw::Toast::new(&glib::markup_escape_text(text)));
    }

    /// Toasts sit over everything, the full player included.
    pub fn add_toast(&self, toast: adw::Toast) {
        // Toast titles are markup; the log wants plain text.
        let title = toast.title().unwrap_or_default();
        let plain = gtk::pango::parse_markup(&title, '\0')
            .map(|(_, text, _)| text.to_string())
            .unwrap_or_else(|_| title.to_string());
        crate::log::info(&format!("toast: {plain}"));
        self.remember_undo(&toast);
        self.toasts.add_toast(toast)
    }

    /// A toast's Undo is also on Ctrl+Z, after the toast has gone too.
    pub fn remember_undo(&self, toast: &adw::Toast) {
        if toast.button_label().as_deref() != Some("Undo") {
            return;
        }
        let spent: Rc<Cell<bool>> = Rc::default();
        let s = spent.clone();
        toast.connect_button_clicked(move |_| s.set(true));
        let t = toast.clone();
        self.push_undo(Undo {
            spent,
            run: Box::new(move || {
                t.emit_by_name::<()>("button-clicked", &[]);
                t.dismiss();
            }),
        });
    }

    /// Ctrl+Z can take back something that shows no toast (a drag).
    pub fn can_undo(&self, run: impl Fn() + 'static) {
        self.push_undo(Undo {
            spent: Rc::default(),
            run: Box::new(run),
        });
    }

    fn push_undo(&self, undo: Undo) {
        const KEPT: usize = 30;
        let mut list = self.undos.borrow_mut();
        list.push(undo);
        if list.len() > KEPT {
            list.remove(0);
        }
    }

    /// Ctrl+Z: the newest change that hasn't been taken back already.
    pub fn undo(&self) {
        loop {
            // Let go of the list first: undoing may add to it.
            let last = self.undos.borrow_mut().pop();
            match last {
                Some(u) if u.spent.get() => {}
                Some(u) => return (u.run)(),
                None => return,
            }
        }
    }

    /// The library scan: how far along, or `None` when it's done.
    ///
    /// Scanning is quiet: only the very first scan (nothing to show yet)
    /// gets a row at the top. Otherwise it shows in Preferences → Library
    /// (Rescan Library), and you hear about it only when songs arrive.
    pub fn set_scanning(&self, ctx: &Ctx, progress: Option<f64>) {
        let first = ctx.lib.borrow().tracks.is_empty();
        self.progress.set(
            "scan",
            progress
                .filter(|_| first)
                .map(|f| (format!("Scanning {}…", ctx.music_root_label()), Some(f))),
        );
        let status = match progress {
            Some(f) => format!("Looking for new songs… {}%", (f * 100.0).round() as u32),
            None => {
                let now = crate::app::now();
                ctx.db.set_setting("scan.last", &now.to_string());
                format!("Up to date · last scanned {}", when(now))
            }
        };
        self.scan_status.replace(status.clone());
        if let Some(row) = self.scan_row.borrow().upgrade() {
            row.set_subtitle(&status);
        }
    }

    /// What the last scan said, for Preferences.
    pub fn scan_status(&self) -> String {
        self.scan_status.borrow().clone()
    }

    /// The first-run page (LibrarySources) while there are no music
    /// folders; the sections once there are.
    pub fn show_welcome(&self, ctx: &Rc<Ctx>) {
        let none = ctx.music_folders().is_empty();
        let showing = self.nav.outer.child_by_name("welcome");
        match (none, showing) {
            (true, None) => {
                let page = welcome_page(ctx);
                self.nav.outer.add_named(&page, Some("welcome"));
                show_page(&self.nav.outer, "welcome");
            }
            (true, Some(_)) => show_page(&self.nav.outer, "welcome"),
            (false, Some(page)) => {
                show_page(&self.nav.outer, "browse");
                self.nav.outer.remove(&page);
            }
            (false, None) => {}
        }
    }

    /// Preferences' Music Folders, kept up to date while it's open.
    pub fn watch_folders(&self, list: &gtk::ListBox, fill: Rc<dyn Fn()>) {
        self.folders_list.replace((list.downgrade(), Some(fill)));
    }

    /// Folders added or removed (or their songs changed).
    pub fn folders_changed(&self, _ctx: &Ctx) {
        let fill = {
            let f = self.folders_list.borrow();
            f.0.upgrade().and(f.1.clone())
        };
        if let Some(fill) = fill {
            fill();
        }
    }

    /// Preferences' Rescan Library row, kept up to date while it's open.
    pub fn watch_scan(&self, row: &adw::ActionRow) {
        self.scan_row.replace(row.downgrade());
    }

    /// Download status: ("Downloading 3 of 12 · Title", fraction).
    pub fn set_download(&self, status: Option<(String, f64)>) {
        self.progress
            .set("download", status.map(|(t, f)| (t, Some(f))));
    }

    /// Songs being upgraded: ("Upgrading 3 of 25 · Title", fraction), with
    /// what the Stop button does. `None` removes the row.
    pub fn set_upgrade(&self, status: Option<(String, f64)>, stop: Option<Rc<dyn Fn()>>) {
        self.progress
            .set("upgrade", status.map(|(t, f)| (t, Some(f))));
        self.progress.stoppable("upgrade", stop);
    }

    /// A library tool's progress: ("Organizing 12 of 80", fraction).
    pub fn set_task(&self, status: Option<(String, f64)>) {
        self.progress.set("task", status.map(|(t, f)| (t, Some(f))));
    }

    /// Work whose end isn't known ("Adding 12 songs to your library…"),
    /// with a pulsing bar.
    pub fn set_busy(&self, status: Option<String>) {
        self.progress.set("busy", status.map(|t| (t, None)));
    }

    /// The half-hourly tidy-up: mixes and ages move on. Home keeps the page
    /// it planned.
    pub fn refresh_on_timer(&self, ctx: &Rc<Ctx>) {
        self.dirty
            .borrow_mut()
            .extend(SECTIONS.into_iter().filter(|s| *s != "home"));
        self.refresh_visible(ctx);
        self.sidebar.refresh(ctx);
        self.np.refresh_queue(ctx);
        self.nav.update_header(ctx);
    }

    /// Home forgot what it learned (or Undo): plan it again.
    pub fn replan_home(&self, ctx: &Rc<Ctx>) {
        self.home.visit();
        self.dirty.borrow_mut().insert("home");
        self.refresh_visible(ctx);
    }

    /// The library changed: rebuild the section on screen (keeping its
    /// scroll position) and the others only when they're next opened.
    pub fn refresh_library(&self, ctx: &Rc<Ctx>) {
        self.dirty.borrow_mut().extend(SECTIONS);
        self.refresh_visible(ctx);
        crate::debug::timed("refresh: sidebar", || self.sidebar.refresh(ctx));
        self.np.refresh_queue(ctx);
        self.nav.update_header(ctx);
    }

    fn refresh_visible(&self, ctx: &Rc<Ctx>) {
        let page = self.nav.visible_root();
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
            "mixes" => (
                Some(self.mixes.root.clone()),
                Box::new(|| self.mixes.refresh(ctx)),
            ),
            "albums" => (
                Some(self.albums.root.clone()),
                Box::new(|| self.albums.refresh(ctx)),
            ),
            "artists" => (
                Some(self.artists.root.clone()),
                Box::new(|| self.artists.refresh(ctx)),
            ),
            "all" => (self.songs.scroller(), Box::new(|| self.songs.refresh(ctx))),
            _ => (self.favs.scroller(), Box::new(|| self.favs.refresh(ctx))),
        };
        let mut saved = self.saved_scroll.borrow_mut().remove(page);
        // A fresh Home starts at the top, wherever the old one was left.
        if page == "home" && self.home.is_new_visit() {
            self.home.root.vadjustment().set_value(0.0);
            saved = Some(0.0);
        }
        crate::debug::timed(&format!("refresh: {page}"), || {
            keep_scroll(scroller.as_ref(), saved, refresh)
        });
    }

    /// A section left out of sight for half a minute frees its cards and
    /// covers (~100 MB with a big library); coming back rebuilds it
    /// (60–90 ms), scrolled where it was.
    fn note_shown(&self, ctx: &Rc<Ctx>, now: Option<&'static str>) {
        let before = self.shown_root.replace(now);
        if before == now {
            return;
        }
        if before == Some("home") {
            self.home.left();
        }
        if let Some(page) = now
            && let Some(t) = self.unload_timers.borrow_mut().remove(page)
        {
            t.remove();
        }
        if let Some(page) = before {
            let c = ctx.clone();
            let id =
                glib::timeout_add_seconds_local_once(UNLOAD_SECS, move || c.ui().unload_page(page));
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
            "home" => Some(self.home.root.clone()),
            "mixes" => Some(self.mixes.root.clone()),
            "albums" => Some(self.albums.root.clone()),
            "artists" => Some(self.artists.root.clone()),
            "all" => self.songs.scroller(),
            _ => self.favs.scroller(),
        };
        if let Some(sw) = scroller {
            self.saved_scroll
                .borrow_mut()
                .insert(page, sw.vadjustment().value());
        }
        match page {
            "home" => self.home.unload(),
            "mixes" => self.mixes.unload(),
            "albums" => self.albums.unload(),
            "artists" => self.artists.unload(),
            "all" => self.songs.unload(),
            _ => self.favs.unload(),
        }
        super::common::give_back_memory();
        self.dirty.borrow_mut().insert(page);
        // Freed rows and covers sit in malloc's pools; hand them back.
        glib::idle_add_local_once(crate::app::release_memory);
    }

    pub fn on_favs_changed(&self, ctx: &Rc<Ctx>) {
        self.sidebar.refresh(ctx);
        let showing = self.nav.visible_root() == Some("favs");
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

    fn run_search(&self) {
        let run = self.search_again.borrow().clone();
        if let Some(f) = run {
            f();
        }
    }

    /// The search on screen found something: keep it for next time.
    fn remember_search(&self, ctx: &Ctx) {
        if self.nav.found.get() {
            super::search::remember(ctx, &self.search_entry.text());
        }
    }

    /// Ctrl+F: search covers the whole library, so it opens on the top page.
    pub fn toggle_search(&self) {
        if self.search_btn.is_active() {
            self.search_btn.set_active(false);
        } else {
            self.close_np();
            self.nav.clear_history();
            self.search_btn.set_active(true);
        }
    }

    pub fn set_modes(&self, ctx: &Ctx) {
        self.bar.set_modes(ctx);
        self.np.set_modes(ctx);
        set_mode_actions(ctx);
    }

    pub fn set_progress_style(&self, s: ProgressStyle) {
        self.bar.set_style(s);
        self.np.set_style(s);
    }

    pub fn set_track(&self, ctx: &Rc<Ctx>, t: Option<&Track>) {
        // Taara: never show an empty player.
        self.show_bar(t.is_some());
        crate::debug::timed("track: bar", || self.bar.set_track(ctx, t));
        crate::debug::timed("track: now playing", || self.np.set_track(ctx, t));
    }

    pub fn set_playing(&self, playing: bool) {
        self.bar.set_playing(playing);
        self.np.set_playing(playing);
    }

    pub fn set_position(&self, pos: u64, dur: u64) {
        self.bar.set_position(pos, dur);
        self.np.set_position(pos, dur);
    }

    /// Test runs: (full player open, bar showing).
    #[cfg(feature = "devtools")]
    pub fn debug_sheet(&self) -> (bool, bool) {
        (self.np_rev.is_open(), self.np_rev.reveals_bottom_bar())
    }

    pub fn open_np(&self, tab: Option<&str>) {
        self.np.open_at(tab);
        self.np_rev.set_open(true);
    }

    /// Escape: from a phone's lyrics or queue to the player, then out.
    pub fn np_back(&self) {
        if !self.np.back() {
            self.close_np();
        }
    }

    pub fn close_np(&self) {
        self.np_rev.set_open(false);
    }

    /// Test tour: sort the Songs table.
    #[cfg(feature = "devtools")]
    pub fn sort_songs(&self, column: &str, descending: bool) {
        self.songs.sort_by(column, descending);
    }

    /// Bench runs: the Songs list's scroller.
    #[cfg(feature = "devtools")]
    pub fn songs_scroller(&self) -> Option<gtk::ScrolledWindow> {
        self.songs.scroller()
    }

    /// Bench runs: the Albums page's scroller.
    #[cfg(feature = "devtools")]
    pub fn albums_scroller(&self) -> Option<gtk::ScrolledWindow> {
        Some(self.albums.root.clone())
    }

    #[cfg(feature = "devtools")]
    pub fn chips(&self) -> &super::search::Chips {
        &self.chips
    }

    /// Snapshot runs: type a query into search (optionally on YouTube Music).
    #[cfg(feature = "devtools")]
    pub fn debug_search(&self, q: &str, youtube: bool) {
        self.search_btn.set_active(!q.is_empty());
        self.scope
            .set_active_name(Some(if youtube { "youtube" } else { "library" }));
        self.search_entry.set_text(q);
    }

    /// Search the library for `q` (from GNOME Shell's search).
    pub fn search_for(&self, q: &str) {
        self.close_np();
        self.search_btn.set_active(true);
        self.scope.set_active_name(Some("library"));
        self.search_entry.set_text(q);
        self.search_entry.set_position(-1);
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
            self.nav.pages.borrow().len(),
            self.nav.view.visible_page().map(|p| p.title().to_string())
        )
    }

    pub fn np_open(&self) -> bool {
        self.np_rev.is_open()
    }

    // ---- navigation ----

    /// Show a section: "all", "mixes", "albums", "artists" or "favs".
    pub fn go_root(&self, ctx: &Rc<Ctx>, key: &str) {
        let key = section(key);
        self.exit_selection(&ctx.app);
        // Coming to Home from elsewhere is a new visit (plan it fresh),
        // unless you were only gone a moment.
        if key == "home" && self.nav.visible_root() != Some("home") && self.home.arrive() {
            self.dirty.borrow_mut().insert("home");
        }
        self.close_np();
        self.search_btn.set_active(false);
        self.nav.clear_history();
        self.nav.root.set(key);
        show_page(&self.nav.roots, key);
        self.sidebar.select_root(key);
        ctx.prefs.set_string("section", key);
        self.nav.update_header(ctx);
        self.update_select_button();
        self.show_content();
    }

    /// The window gained or lost focus. Back after a while on Home: a new
    /// visit.
    pub fn window_active(&self, ctx: &Rc<Ctx>, active: bool) {
        let on_home = self.nav.visible_root() == Some("home");
        if !active {
            if on_home {
                self.home.left();
            }
        } else if on_home && self.home.returned() {
            self.dirty.borrow_mut().insert("home");
            self.refresh_visible(ctx);
        }
    }

    // ---- selection (SelectionMode) ----

    /// What can be chosen in on screen now: the Songs table (wide) or the
    /// Albums grid.
    fn selectable(&self) -> Option<Rc<dyn super::selection::Selectable>> {
        match self.nav.visible_root()? {
            "albums" => Some(self.albums.clone() as Rc<dyn super::selection::Selectable>),
            "all" => self.songs.selectable(),
            _ => None,
        }
    }

    /// Show Select only where there's something to choose.
    pub fn update_select_button(&self) {
        let can = self.selectable().is_some() && self.selecting.borrow().is_none();
        self.select_button.set_visible(can);
        self.merge_button
            .set_visible(self.nav.visible_root() == Some("artists"));
    }

    pub fn is_selecting(&self) -> bool {
        self.selecting.borrow().is_some()
    }

    /// Start choosing: the selection header and the action bar.
    pub fn enter_selection(&self, app: &adw::Application) {
        if self.is_selecting() {
            return;
        }
        let Some(sel) = self.selectable() else { return };
        sel.set_selecting(true);
        self.select_title
            .set_title(&super::selection::title(sel.n_selected()));
        // Of how many.
        self.select_title.set_subtitle(&self.nav.title.subtitle());
        self.songs.choosing(true);
        self.selecting.replace(Some(sel));
        self.header.set_visible(false);
        self.select_header.set_visible(true);
        self.select_bar.set_visible(true);
        self.select_bar.set_revealed(true);
        self.window.add_css_class("selecting");
        // On phones the actions take the place of the way around.
        self.orbit.root.set_visible(false);
        self.update_select_button();
        set_selection_actions(app, true);
    }

    /// Stop choosing (Cancel, Escape, an action done, or leaving).
    pub fn exit_selection(&self, app: &adw::Application) {
        let Some(sel) = self.selecting.take() else {
            return;
        };
        sel.set_selecting(false);
        self.songs.choosing(false);
        self.select_header.set_visible(false);
        self.header.set_visible(true);
        self.select_bar.set_revealed(false);
        self.select_bar.set_visible(false);
        self.window.remove_css_class("selecting");
        self.orbit
            .root
            .set_visible(self.layout.get().is_some_and(|l| l[1]));
        self.update_select_button();
        set_selection_actions(app, false);
    }

    /// The selection changed: the count in the title; a second item chosen
    /// with Ctrl or Shift starts selection mode.
    fn selection_changed(&self, app: &adw::Application, n: u32) {
        if self.is_selecting() {
            self.select_title.set_title(&super::selection::title(n));
        } else if n >= 2 {
            self.enter_selection(app);
        }
    }

    /// Test tour: choose these places in what's on screen.
    #[cfg(feature = "devtools")]
    pub fn debug_choose(&self, app: &adw::Application, positions: &[u32]) {
        self.enter_selection(app);
        if let Some(sel) = self.selecting.borrow().as_ref() {
            sel.choose(positions);
        }
    }

    /// The songs of everything chosen.
    pub fn chosen_songs(&self) -> Vec<i64> {
        self.selecting
            .borrow()
            .as_ref()
            .map(|s| s.selected_songs())
            .unwrap_or_default()
    }

    /// Which title the top page has: on phones its name in big letters
    /// until it scrolls, else the header bar's. Favourites has its own.
    fn sync_title(&self, ctx: &Ctx) {
        let phone = self.layout.get().is_some_and(|l| l[1]);
        let root = self.nav.visible_root();
        let own = root == Some("favs") && !ctx.fav_ids().is_empty();
        self.big
            .turn(phone && root.is_some() && !own && !self.search_btn.is_active());
        self.library_btn.set_visible(
            phone && root.is_some_and(|r| r != "home") && !self.search_btn.is_active(),
        );
        self.favs_more
            .set_visible(phone && own && !self.search_btn.is_active());
        let a = match root {
            Some("home") => Some(self.home.root.vadjustment()),
            Some("mixes") => Some(self.mixes.root.vadjustment()),
            Some("albums") => Some(self.albums.root.vadjustment()),
            Some("artists") => Some(self.artists.root.vadjustment()),
            Some("all") => self.songs.scroller().map(|s| s.vadjustment()),
            Some(_) => self.favs.scroller().map(|s| s.vadjustment()),
            None => None,
        };
        if let Some(a) = a {
            self.big.follow(&a);
            if own {
                // Wider: once the page's own title has gone by.
                self.header.set_show_title(phone || a.value() > 240.0);
            } else if !phone {
                self.header.set_show_title(true);
            }
        } else {
            self.header.set_show_title(true);
        }
        self.side_big
            .turn(phone && self.sidebar.part().is_some() && self.split.is_collapsed());
        self.side_big.follow(&self.sidebar.root.vadjustment());
    }

    /// Phones: pages run on under the bars at the bottom, and leave this
    /// much room at their end.
    fn room_for_bars(&self) {
        let phone = self.layout.get().is_some_and(|l| l[1]);
        let h = self.np_rev.bottom_bar_height();
        self.split.set_margin_bottom(if phone { 0 } else { h });
        let under = if phone { h } else { 0 };
        if self.under.replace(under) != under {
            self.under_css
                .load_from_string(&format!("window {{ --bars: {under}px; }}"));
        }
    }

    /// Below 900 px the sidebar lies over the page: put it away.
    fn show_content(&self) {
        if self.split.is_collapsed() {
            self.split.set_show_sidebar(false);
        }
    }

    /// Push a page with its own header (title, subtitle and a back button).
    fn push(&self, ctx: &Ctx, widget: gtk::Widget, title: String, subtitle: String) -> String {
        self.exit_selection(&ctx.app);
        self.close_np();
        if !self.keep_search.get() {
            self.search_btn.set_active(false);
        }
        let n = self.nav.counter.get() + 1;
        self.nav.counter.set(n);
        let name = format!("d{n}");
        let heading = adw::WindowTitle::new(&title, &subtitle);
        title_when_scrolled(&heading, &widget, &title, &subtitle);
        let header = adw::HeaderBar::builder().title_widget(&heading).build();
        // The same two controls as the top page: the main menu, and search
        // (which covers the whole library, so it returns to the top page).
        let menu = gtk::MenuButton::builder()
            .tooltip_text("Main Menu")
            .menu_model(&sidebar::main_menu())
            .build();
        super::menus::hamburger(&menu);
        menu.update_property(&[gtk::accessible::Property::Label("Main Menu")]);
        let search = gtk::Button::builder()
            .icon_name("system-search-symbolic")
            .tooltip_text("Search")
            .action_name("app.search")
            .build();
        search.update_property(&[gtk::accessible::Property::Label("Search")]);
        // Phones have both at the bottom; there, what the page offers goes
        // in its header instead.
        for b in [menu.upcast_ref::<gtk::Widget>(), search.upcast_ref()] {
            super::widgets::on_width(b, |b, wide| b.set_visible(wide));
        }
        header.pack_end(&menu);
        header.pack_end(&search);
        pages::move_to_bar(&header);
        let tv = adw::ToolbarView::builder()
            .content(&with_aura(ctx, &widget))
            .top_bar_style(adw::ToolbarStyle::Raised)
            .build();
        tv.add_top_bar(&header);
        let page = adw::NavigationPage::builder()
            .child(&tv)
            .title(&title)
            .tag(&name)
            .build();
        self.nav.pages.borrow_mut().push((name.clone(), heading));
        self.nav.view.push(&page);
        name
    }

    /// Update a pushed page's header once its content has loaded.
    fn retitle(&self, name: &str, title: String, subtitle: String) {
        if let Some((_, heading)) = self.nav.pages.borrow().iter().find(|(n, _)| n == name) {
            heading.set_title(&title);
            heading.set_subtitle(&subtitle);
        }
        if let Some(page) = self.nav.view.find_page(name) {
            page.set_title(&title);
        }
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
                c.ui().retitle(&name, n, "Artist · YouTube Music".into());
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
        self.belongs(name.clone(), Home::Online(id.to_string()));
        if from_sidebar {
            self.show_content();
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
                c.ui().retitle(&name, t, "YouTube Music".into());
            }
        });
    }

    /// Back, as the header's back button, swipes, Alt+← and the mouse's
    /// back button do (the navigation view handles those itself).
    pub fn back(&self) {
        self.nav.view.pop();
    }

    pub fn show_album(&self, ctx: &Rc<Ctx>, key: &str) {
        if let Some((w, t, s)) = pages::album_page(ctx, key) {
            let tag = self.push(ctx, w, t, s);
            self.belongs(tag, Home::Section("albums"));
        }
    }

    /// Artist `name` was merged: their page, if it's open, makes way for the
    /// one their songs are on now.
    pub fn artist_merged(&self, ctx: &Rc<Ctx>, name: &str, into: Option<&str>) {
        let open = self
            .nav
            .view
            .visible_page()
            .is_some_and(|p| p != self.nav.root_page && p.title() == name);
        if open {
            self.nav.view.pop();
            if let Some(into) = into {
                self.show_artist(ctx, into);
            }
        }
    }

    pub fn show_artist(&self, ctx: &Rc<Ctx>, name: &str) {
        if let Some((w, t, s)) = pages::artist_page(ctx, name) {
            let tag = self.push(ctx, w, t, s);
            self.belongs(tag, Home::Section("artists"));
        }
    }

    /// "Show All" from search results: a page over them, with search kept
    /// so going back returns to the results.
    pub fn show_from_search(
        &self,
        ctx: &Ctx,
        widget: gtk::Widget,
        title: String,
        subtitle: String,
    ) {
        self.keep_search.set(true);
        self.push(ctx, widget, title, subtitle);
        self.keep_search.set(false);
    }

    /// A set of songs on a page of its own ("Songs by …").
    pub fn show_songs(&self, ctx: &Rc<Ctx>, title: &str, subtitle: &str, ids: Rc<Vec<i64>>) {
        let w = pages::songs_page(ctx, title, ids);
        self.push(ctx, w, title.to_string(), subtitle.to_string());
    }

    pub fn show_playlist(&self, ctx: &Rc<Ctx>, id: i64, from_sidebar: bool) {
        if from_sidebar {
            self.nav.clear_history();
        }
        if let Some((w, t, s)) = pages::playlist_page(ctx, id) {
            let tag = self.push(ctx, w, t, s);
            self.playlist_tags.borrow_mut().insert(tag.clone(), id);
            self.belongs(tag, Home::Playlist(id));
        }
        if from_sidebar {
            self.show_content();
        }
    }

    pub fn playlist_renamed(&self, id: i64, name: &str) {
        let tags: Vec<String> = self
            .playlist_tags
            .borrow()
            .iter()
            .filter(|(_, p)| **p == id)
            .map(|(t, _)| t.clone())
            .collect();
        for tag in tags {
            self.retitle(&tag, name.to_string(), "Playlist".into());
        }
    }

    /// A deleted playlist's page can't stay on screen.
    pub fn playlist_deleted(&self, id: i64) {
        let top = self.nav.pages.borrow().last().map(|(tag, _)| tag.clone());
        if top.is_some_and(|t| self.playlist_tags.borrow().get(&t) == Some(&id)) {
            self.back();
        }
        self.playlist_tags.borrow_mut().retain(|_, p| *p != id);
    }

    pub fn show_mix(&self, ctx: &Rc<Ctx>, id: &str) {
        if let Some((w, t, s)) = pages::mix_page(ctx, id) {
            let tag = self.push(ctx, w, t, s);
            self.belongs(tag, Home::Section("mixes"));
        }
    }

    /// The sections and counts chosen in "Customize Sidebar".
    pub fn apply_sidebar_prefs(&self, ctx: &Rc<Ctx>) {
        self.sidebar.apply_prefs(ctx);
        self.rail.apply_prefs(ctx);
        ctx.load_youtube_sidebar();
    }

    /// 900 px and wider: the sidebar beside the page, unless you've hidden
    /// it (F9). 600 to 899: a strip of icons, and F9 or Playlists slides the
    /// rest over the page. Under 600 it fills the window, opened by the bar
    /// at the bottom.
    fn apply_collapse(&self, ctx: &Ctx) {
        let [medium, phone, ..] = self.layout.get().unwrap_or_default();
        self.split.set_collapsed(medium);
        self.split.set_enable_show_gesture(medium && !phone);
        self.split.set_enable_hide_gesture(medium && !phone);
        let (fraction, max) = if phone {
            (1.0, 10_000.0)
        } else {
            (0.25, SIDEBAR_MAX)
        };
        self.split.set_max_sidebar_width(max);
        self.split.set_sidebar_width_fraction(fraction);
        self.split
            .set_show_sidebar(!medium && !ctx.prefs.bool("sidebar-hidden"));
        self.sidebar_toggle.set_visible(!medium);
        self.rail.root.set_visible(medium && !phone);
        if !phone {
            self.sidebar.show_part(ctx, None);
            self.sidebar_page.set_title("Raag");
        }
        self.orbit.root.set_visible(phone);
        self.show_bar(ctx.player.current().is_some());
        self.room_for_bars();
        self.update_sidebar_buttons();
    }

    /// The bar at the bottom: the player (once something plays), and on
    /// phones the way around.
    fn show_bar(&self, playing: bool) {
        let phone = self.layout.get().is_some_and(|l| l[1]);
        self.bar.root.set_visible(playing);
        self.np_rev.set_reveal_bottom_bar(playing || phone);
        // Toasts sit above it.
        if playing {
            self.window.add_css_class("has-player");
        } else {
            self.window.remove_css_class("has-player");
        }
    }

    /// Phones: a place in the bar at the bottom was picked.
    pub fn orbit_to(&self, ctx: &Rc<Ctx>, place: super::orbit::Place) {
        use super::orbit::Place;
        let part = match place {
            Place::Home => return self.go_root(ctx, "home"),
            Place::Search => {
                self.show_content();
                if !self.search_btn.is_active() {
                    self.toggle_search();
                }
                return;
            }
            Place::Library => sidebar::Part::Library,
            Place::Playlists => sidebar::Part::Playlists,
        };
        self.open_part(ctx, part);
    }

    /// The rail's Playlists.
    pub fn show_playlists(&self, ctx: &Rc<Ctx>) {
        self.open_part(ctx, sidebar::Part::Playlists);
    }

    fn open_part(&self, ctx: &Rc<Ctx>, part: sidebar::Part) {
        self.sidebar.show_part(ctx, Some(part));
        let name = match part {
            sidebar::Part::Library => "Library",
            sidebar::Part::Playlists => "Playlists",
        };
        self.sidebar_page.set_title(name);
        self.side_big.say(name, "");
        self.split.set_show_sidebar(true);
        self.update_sidebar_buttons();
        self.sync_title(ctx);
    }

    /// The page just opened belongs to this place in the sidebar.
    fn belongs(&self, tag: String, to: Home) {
        self.homes.borrow_mut().insert(tag, to);
        self.update_sidebar_buttons();
    }

    /// Highlight where you are in the sidebar: the section, or the playlist,
    /// that the page showing belongs to. The section is handed back.
    fn mark_place(&self) -> Option<&'static str> {
        if self.search_btn.is_active() {
            self.sidebar.unselect();
            return None;
        }
        let page = self.nav.view.visible_page();
        if page.as_ref().is_none_or(|p| *p == self.nav.root_page) {
            let root = self.nav.root.get();
            self.sidebar.select_root(root);
            return Some(root);
        }
        let homes = self.homes.borrow();
        match page
            .and_then(|p| p.tag())
            .and_then(|t| homes.get(t.as_str()))
        {
            Some(Home::Section(key)) => {
                self.sidebar.select_root(key);
                Some(key)
            }
            Some(Home::Playlist(id)) => {
                self.sidebar.select_playlist(*id);
                None
            }
            Some(Home::Online(id)) => {
                self.sidebar.select_youtube(id);
                None
            }
            // Songs by …: where you came from.
            None => Some(self.nav.root.get()),
        }
    }

    fn update_sidebar_buttons(&self) {
        use super::orbit::Place;
        let section = self.mark_place();
        let shown = self.split.shows_sidebar();
        let say = if shown {
            "Hide Sidebar"
        } else {
            "Show Sidebar"
        };
        self.sidebar_toggle.set_tooltip_text(Some(say));
        self.sidebar_toggle
            .update_property(&[gtk::accessible::Property::Label(say)]);
        self.rail.select(if self.search_btn.is_active() {
            None
        } else if self.sidebar.on_playlist() {
            Some(super::rail::PLAYLISTS)
        } else {
            section
        });
        self.orbit.select(match self.sidebar.part() {
            Some(sidebar::Part::Library) if shown => Place::Library,
            Some(sidebar::Part::Playlists) if shown => Place::Playlists,
            _ if self.search_btn.is_active() => Place::Search,
            _ if self.nav.visible_root() == Some("home") => Place::Home,
            _ if self.sidebar.on_playlist() => Place::Playlists,
            _ => Place::Library,
        });
    }

    /// F9 and the header's sidebar button.
    pub fn toggle_sidebar(&self, ctx: &Ctx) {
        let show = !self.split.shows_sidebar();
        if !self.split.is_collapsed() {
            ctx.prefs.set_bool("sidebar-hidden", !show);
        } else if show && !self.layout.get().is_some_and(|l| l[1]) {
            self.sidebar.show_part(ctx, None);
            self.sidebar_page.set_title("Raag");
        }
        self.split.set_show_sidebar(show);
        self.update_sidebar_buttons();
    }

    /// Fit the window (Taara's breakpoints): below 900 the sidebar lies over
    /// the page, the Album column hides and Now Playing shows one thing at a
    /// time; below 600 it's a phone, with a mini player and the bar at the
    /// bottom. `level` counts how many apply.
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
        let [compact, narrow, _, short] = now;
        if before.map(|b| b[0]) != Some(compact) {
            self.set_compact(compact);
            self.apply_collapse(ctx);
        }
        if before.map(|b| b[1]) != Some(narrow) {
            // Songs switches between its table and its list.
            self.exit_selection(&ctx.app);
            self.apply_collapse(ctx);
            super::widgets::set_wide(!narrow);
            self.update_select_button();
            // The Orbit bar has Search already.
            self.search_btn
                .set_visible(!narrow && !self.search_btn.is_active());
            self.menu_button.set_visible(!narrow);
            // Room for Cancel, the count and Select All.
            self.select_header.set_show_end_title_buttons(!narrow);
            if narrow {
                self.window.add_css_class("small-window")
            } else {
                self.window.remove_css_class("small-window")
            }
        }
        self.bar.set_narrow(narrow);
        self.np.set_phone(narrow);
        self.np.set_short(short);
        self.sync_title(ctx);
    }

    pub fn set_compact(&self, narrow: bool) {
        self.songs.set_roomy(!narrow);
        if narrow {
            self.window.add_css_class("narrow")
        } else {
            self.window.remove_css_class("narrow")
        }
    }

    /// Remember the window's size for next time.
    pub fn save_window_state(&self, ctx: &Ctx) {
        let maximized = self.window.is_maximized();
        ctx.prefs.set_bool("window-maximized", maximized);
        if !maximized {
            let (w, h) = self.window.default_size();
            ctx.prefs.set_int("window-width", w);
            ctx.prefs.set_int("window-height", h);
        }
    }
}

/// The checks in the player's menu follow the player.
fn set_mode_actions(ctx: &Ctx) {
    use crate::player::Repeat;
    let repeat = match ctx.player.repeat() {
        Repeat::Off => "off",
        Repeat::All => "all",
        Repeat::One => "one",
    };
    for (name, state) in [
        ("shuffle", ctx.player.shuffle().to_variant()),
        ("repeat", repeat.to_variant()),
    ] {
        if let Some(a) = ctx
            .app
            .lookup_action(name)
            .and_downcast::<gio::SimpleAction>()
        {
            a.set_state(&state);
        }
    }
}

/// An object from the window's Blueprint file.
fn object<T: IsA<glib::Object>>(b: &gtk::Builder, id: &str) -> T {
    b.object(id).unwrap_or_else(|| panic!("{id} in window.ui"))
}

pub fn build(ctx: &Rc<Ctx>) -> Ui {
    let window = adw::ApplicationWindow::builder()
        .application(&ctx.app)
        .title(APP_NAME)
        .default_width(ctx.prefs.int("window-width").max(360))
        .default_height(ctx.prefs.int("window-height").max(294))
        .width_request(360)
        .height_request(294)
        .build();
    if ctx.prefs.bool("window-maximized") {
        window.maximize();
    }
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

    let b = gtk::Builder::from_resource(&format!("{}/ui/window.ui", crate::config::RESOURCES));
    let toasts: adw::ToastOverlay = object(&b, "toasts");
    let np_rev: adw::BottomSheet = object(&b, "sheet");
    let split: adw::OverlaySplitView = object(&b, "split");
    let sidebar_page: adw::NavigationPage = object(&b, "sidebar_page");
    let sidebar_view: adw::ToolbarView = object(&b, "sidebar_view");
    let view: adw::NavigationView = object(&b, "nav");
    let root_page: adw::NavigationPage = object(&b, "root_page");
    let root_view: adw::ToolbarView = object(&b, "root_view");
    let sidebar_toggle: gtk::Button = object(&b, "sidebar_toggle");
    let title: adw::WindowTitle = object(&b, "title");
    let menu_button: gtk::MenuButton = object(&b, "menu_button");
    let search_btn: gtk::ToggleButton = object(&b, "search_button");
    let select_button: gtk::Button = object(&b, "select_button");
    let header: adw::HeaderBar = object(&b, "header");
    let select_header: adw::HeaderBar = object(&b, "select_header");
    let select_title: adw::WindowTitle = object(&b, "select_title");
    let select_bar: gtk::ActionBar = object(&b, "select_bar");
    // Small windows: Add to Queue moves into More, so the bar fits 360 px.
    let select_queue: gtk::Button = object(&b, "select_queue");
    {
        let queue = select_queue.clone();
        super::widgets::on_width(&select_bar, move |_, wide| queue.set_visible(wide));
    }
    let c = ctx.clone();
    let more = super::menus::button(
        "More Actions",
        Rc::new(move || {
            let ids = c.ui().chosen_songs();
            Some(super::menus::chosen(&ids, !select_queue.is_visible()))
        }),
    );
    more.set_direction(gtk::ArrowType::Up);
    more.set_icon_name("view-more-symbolic");
    // Into a playlist, with the same list as everywhere.
    let add = gtk::MenuButton::builder()
        .child(
            &adw::ButtonContent::builder()
                .icon_name("list-add-symbolic")
                .label("Add to Playlist…")
                .build(),
        )
        .direction(gtk::ArrowType::Up)
        .build();
    let c = ctx.clone();
    add.set_create_popup_func(move |b| {
        let ids = c.ui().chosen_songs();
        let list = super::picker::picker(&c, &ids);
        b.set_popover(Some(&gtk::Popover::builder().child(&list).build()));
    });
    super::widgets::on_width(&add, |a, wide| a.set_visible(wide));
    let actions: gtk::Box = object(&b, "select_actions");
    actions.append(&add);
    actions.append(&more);
    // As wide as what's in it, in the middle of the page.
    super::widgets::on_width(&select_bar, |b, wide| {
        b.set_halign(if wide {
            gtk::Align::Center
        } else {
            gtk::Align::Fill
        });
    });
    // Song and album menus' "Add to Playlist" (PlaylistPicker).
    let c = ctx.clone();
    super::menus::set_picker(Rc::new(move |ids| super::picker::picker(&c, ids)));
    let c = ctx.clone();
    super::menus::set_favourites(Rc::new(move |id| c.is_fav(id)));
    let search_bar: gtk::SearchBar = object(&b, "search_bar");
    let search_entry: gtk::SearchEntry = object(&b, "search_entry");
    let scope: adw::ToggleGroup = object(&b, "scope");
    // Problems you need to act on are said at the top of the page (Banner).
    let banner = super::notice::Notice::new(Some(("Open Preferences", "app.preferences")));
    let progress = Progress::new(object(&b, "progress"));
    super::menus::hamburger(&menu_button);
    menu_button.set_menu_model(Some(&sidebar::main_menu()));
    if let Some(pop) = menu_button.popover().and_downcast::<gtk::PopoverMenu>() {
        super::menus::dress(&pop);
    }

    // The sections, in the top page.
    let home = HomePage::new();
    let mixes = GridPage::new(ctx, GridKind::Mixes);
    let albums = GridPage::new(ctx, GridKind::Albums);
    let artists = GridPage::new(ctx, GridKind::Artists);
    let songs = ListPage::songs(ctx);
    // A second song or album chosen (Ctrl/Shift), or the count changing
    // while choosing.
    {
        use super::selection::Selectable;
        let c = ctx.clone();
        let changed = move |n: u32| {
            if let Some(ui) = c.ui.get() {
                ui.selection_changed(&c.app, n);
            }
        };
        let ch = changed.clone();
        albums.on_changed(Box::new(ch));
        songs.on_selection_changed(Rc::new(changed));
    }
    let favs = ListPage::favourites();
    let roots = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(220)
        .vexpand(true)
        .hhomogeneous(false)
        .vhomogeneous(false)
        .build();
    roots.add_named(&home.root, Some("home"));
    roots.add_named(&songs.root, Some("all"));
    roots.add_named(&mixes.root, Some("mixes"));
    roots.add_named(&albums.with_letters(), Some("albums"));
    roots.add_named(&artists.root, Some("artists"));
    roots.add_named(&favs.root, Some("favs"));
    hide_offscreen_pages(&roots);
    // Search results take the sections' place while you search.
    let outer = gtk::Stack::builder()
        .vexpand(true)
        .hhomogeneous(false)
        .vhomogeneous(false)
        .css_classes(["cad-main"])
        .build();
    outer.add_named(&with_aura(ctx, &roots), Some("browse"));
    hide_offscreen_pages(&outer);
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.append(&banner.root);
    page.append(&outer);
    root_view.set_content(Some(&page));
    // On phones Favourites has its ⋮ up here, like the other pages.
    let c = ctx.clone();
    let favs_more = super::menus::button(
        "More Options for Favourites",
        Rc::new(move || pages::favourites_menu(&c)),
    );
    favs_more.set_visible(false);
    header.pack_end(&favs_more);
    // The page's big title on phones follows whichever page is showing.
    let big = BigTitle::new(&header);
    object::<gtk::Box>(&b, "big_slot").append(&big.root);
    let side_big = BigTitle::new(&object(&b, "sidebar_header"));
    sidebar_view.add_top_bar(&side_big.root);
    // Phones: the big title says it.
    let side_name: gtk::Label = object(&b, "sidebar_name");
    super::widgets::on_width(&side_name, |l, wide| l.set_visible(wide));
    let side_title: gtk::Label = object(&b, "sidebar_title");
    super::widgets::on_width(&side_title, |l, wide| l.set_visible(!wide));
    {
        let mut scrolled = vec![
            home.root.clone(),
            mixes.root.clone(),
            albums.root.clone(),
            artists.root.clone(),
        ];
        scrolled.extend(songs.scrollers());
        scrolled.extend(favs.scroller());
        for s in scrolled {
            let c = ctx.clone();
            s.vadjustment().connect_value_changed(move |_| {
                if let Some(ui) = c.ui.get() {
                    ui.sync_title(&c);
                }
            });
        }
    }
    for p in ["title", "subtitle"] {
        let c = ctx.clone();
        title.connect_notify_local(Some(p), move |t, _| {
            if let Some(ui) = c.ui.get() {
                ui.big.say(&t.title(), &t.subtitle());
            }
        });
    }

    scope.set_active_name(Some(if ctx.prefs.string("search-scope") == "youtube" {
        "youtube"
    } else {
        "library"
    }));
    search_bar.connect_entry(&search_entry);
    search_bar.set_key_capture_widget(Some(&window));

    let sidebar = Sidebar::new(ctx);
    sidebar_view.set_content(Some(&sidebar.root));
    let c = ctx.clone();
    sidebar.root.vadjustment().connect_value_changed(move |a| {
        if let Some(ui) = c.ui.get() {
            ui.side_big.follow(a);
        }
    });
    let rail = super::rail::Rail::new(ctx);
    object::<gtk::Box>(&b, "nav_box").prepend(&rail.root);
    // The player bar in the bottom sheet's bar slot: click it (or swipe up
    // on it with two fingers) to open the full player. The sheet's own
    // drag-to-open stays off (`can-open` in window.blp): a press that slid
    // made the bar fade away under the pointer.
    let bar = PlayerBar::new(ctx);
    let np = NowPlaying::new(ctx);
    let orbit = super::orbit::Orbit::new(ctx);
    let bottom = gtk::Box::new(gtk::Orientation::Vertical, 0);
    bottom.append(&bar.root);
    bottom.append(&orbit.root);
    np_rev.set_bottom_bar(Some(&bottom));
    open_on_click(ctx, &bar.root);
    np_rev.set_sheet(Some(&super::widgets::Tall::new(&np.root)));
    super::fullsheet::fill_window(&toasts, &np_rev, &np.root);
    // The bar is drawn over the bottom of the content; keep the content
    // above it so a page's last song isn't hidden underneath.
    // (Phones are different: see `room_for_bars`.)
    let c = ctx.clone();
    np_rev.connect_bottom_bar_height_notify(move |_| {
        if let Some(ui) = c.ui.get() {
            ui.room_for_bars();
        }
    });
    let under_css = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(
        &gtk::prelude::WidgetExt::display(&window),
        &under_css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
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
    overlay.set_child(Some(&toasts));
    super::drop::install(ctx, &overlay);
    let c = ctx.clone();
    let watch = super::widgets::SizeWatch::new(&overlay, move |w, h| {
        if let Some(ui) = c.ui.get() {
            ui.bar.set_roomy(w >= 900);
            ui.set_height(&c, h);
            ui.np.fit(w, h);
        }
    });
    window.set_content(Some(&watch));
    // RaagLayout's breakpoints. Only one applies at a time: the narrowest.
    for (level, width) in [(1u8, 899), (2, 599), (3, 400)] {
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

    let c = ctx.clone();
    let chips = super::search::Chips::new(move || {
        if let Some(ui) = c.ui.get() {
            ui.run_search();
        }
    });
    object::<gtk::Box>(&b, "search_box").append(&chips.root);

    let start = "home";
    let nav = Rc::new(Nav {
        outer: outer.clone(),
        view: view.clone(),
        root_page,
        roots: roots.clone(),
        title,
        root: Cell::new(start),
        pages: RefCell::default(),
        counter: Cell::new(0),
        searching: Cell::new(false),
        found: Cell::new(false),
    });

    let ui = Ui {
        window: window.clone(),
        search_entry: search_entry.clone(),
        scope: scope.clone(),
        toasts,
        sidebar,
        home,
        scan_status: RefCell::new(
            match ctx
                .db
                .setting("scan.last")
                .and_then(|v| v.parse::<i64>().ok())
            {
                Some(ts) => format!("Last scanned {}", when(ts)),
                None => "Look for songs added, changed or removed in your music folders".into(),
            },
        ),
        scan_row: RefCell::default(),
        folders_list: RefCell::default(),
        mixes,
        albums,
        artists,
        songs,
        favs,
        bar,
        np,
        np_rev,
        nav: nav.clone(),
        search_btn: search_btn.clone(),
        select_button,
        merge_button: object(&b, "merge_button"),
        header,
        select_header,
        select_title,
        select_bar,
        rail,
        big,
        side_big,
        chips,
        under: Cell::new(0),
        under_css,
        selecting: RefCell::default(),
        keep_search: Cell::new(false),
        banner,
        homes: RefCell::default(),
        menu_button: menu_button.clone(),
        undos: RefCell::default(),
        split: split.clone(),
        sidebar_toggle,
        library_btn: object(&b, "library_button"),
        favs_more,
        sidebar_page,
        orbit,
        progress,
        layout: Cell::new(None),
        search_again: RefCell::default(),
        dirty: RefCell::default(),
        playlist_tags: RefCell::default(),
        shown_root: Cell::new(None),
        unload_timers: RefCell::default(),
        saved_scroll: RefCell::default(),
    };
    ui.update_layout(ctx, [false; 4]);
    show_page(&roots, start);
    ui.sidebar.select_root(start);
    ui.nav.update_header(ctx);
    ui.big.say(&ui.nav.title.title(), &ui.nav.title.subtitle());
    ui.apply_sidebar_prefs(ctx);
    ui.apply_collapse(ctx);
    for prop in ["collapsed", "show-sidebar"] {
        let c = ctx.clone();
        split.connect_notify_local(Some(prop), move |_, _| {
            if let Some(ui) = c.ui.get() {
                ui.update_sidebar_buttons();
            }
        });
    }

    // The bar at the bottom follows where you are.
    let c = ctx.clone();
    view.connect_visible_page_notify(move |_| {
        if let Some(ui) = c.ui.get() {
            ui.update_sidebar_buttons();
        }
    });
    let c = ctx.clone();
    search_btn.connect_active_notify(move |b| {
        if let Some(ui) = c.ui.get() {
            // The field says it already.
            let phone = ui.layout.get().is_some_and(|l| l[1]);
            b.set_visible(!b.is_active() && !phone);
            ui.update_sidebar_buttons();
        }
    });

    // A page that becomes visible catches up on library changes.
    for s in [&roots, &outer] {
        let c = ctx.clone();
        s.connect_visible_child_notify(move |_| {
            if let Some(ui) = c.ui.get() {
                ui.refresh_visible(&c);
                ui.update_sidebar_buttons();
                ui.sync_title(&c);
            }
        });
    }
    // Back by button, swipe, Alt+← or the mouse's back button.
    let (c, n) = (ctx.clone(), nav.clone());
    view.connect_popped(move |_, page| {
        if let Some(tag) = page.tag() {
            n.pages.borrow_mut().retain(|(name, _)| *name != tag);
        }
        n.update_header(&c);
        if let Some(ui) = c.ui.get() {
            ui.refresh_visible(&c);
        }
    });

    // Search shows its own page on the top page; clearing it returns to
    // the section you were on.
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
            c.ui().exit_selection(&c.app);
            let c3 = c.clone();
            glib::idle_add_local_once(move || c3.ui().update_select_button());
            generation.set(generation.get() + 1);
            let my_gen = generation.get();
            n.found.set(false);
            let online = scope.active_name().as_deref() == Some("youtube");
            let empty = q.trim().is_empty();
            let chips = &c.ui().chips;
            chips.root.set_visible(!empty && !online);
            // Not typed yet: what you looked for lately.
            if empty && c.ui().search_btn.is_active() && !super::search::recent(&c).is_empty() {
                let e = entry.clone();
                let pick = Rc::new(move |q: &str| {
                    e.set_text(q);
                    e.set_position(-1);
                });
                let c2 = c.clone();
                let again = Rc::new(move || c2.ui().run_search());
                let w = super::search::recent_page(&c, pick, again);
                if let Some(old) = n.outer.child_by_name("search") {
                    n.outer.remove(&old);
                }
                n.searching.set(true);
                n.title.set_title("Search");
                n.title.set_subtitle("");
                n.outer.add_named(&with_aura(&c, &w), Some("search"));
                n.outer.set_visible_child_name("search");
                return;
            }
            if empty {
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
            n.title.set_title("Search");
            n.update_header(&c);
            // A search left standing a moment, with results, is remembered.
            let keep = {
                let (c, generation, q) = (c.clone(), generation.clone(), q.clone());
                move || {
                    let wait = std::time::Duration::from_millis(1500);
                    glib::timeout_add_local_once(wait, move || {
                        if generation.get() == my_gen {
                            super::search::remember(&c, &q);
                        }
                    });
                }
            };
            if online {
                let (sw, content) = pages::loading_page("Searching YouTube Music…");
                n.outer.add_named(&with_aura(&c, &sw), Some("search"));
                n.outer.set_visible_child_name("search");
                n.title.set_subtitle("YouTube Music");
                let (c, n, generation) = (c.clone(), n.clone(), generation.clone());
                glib::spawn_future_local(async move {
                    // Wait for typing to pause before asking YouTube.
                    glib::timeout_future(std::time::Duration::from_millis(300)).await;
                    if generation.get() != my_gen {
                        return;
                    }
                    let count = pages::fill_online_search(&c, &content, &q)
                        .await
                        .unwrap_or(0);
                    if generation.get() == my_gen {
                        n.title
                            .set_subtitle(&format!("{} on YouTube Music", plural(count, "result")));
                        if count > 0 {
                            n.found.set(true);
                            keep();
                        }
                    }
                });
            } else {
                let (w, count) = pages::search_page(&c, &q, chips.filter());
                if count > 0 {
                    n.found.set(true);
                    keep();
                }
                n.outer.add_named(&with_aura(&c, &w), Some("search"));
                n.outer.set_visible_child_name("search");
                n.title.set_subtitle(&plural(count, "result"));
            }
        })
    };
    let rs = run_search.clone();
    search_entry.connect_search_changed(move |_| rs());
    let c = ctx.clone();
    search_entry.connect_activate(move |_| c.ui().remember_search(&c));
    let (rs, c) = (run_search.clone(), ctx.clone());
    scope.connect_active_name_notify(move |g| {
        c.prefs.set_string(
            "search-scope",
            g.active_name().as_deref().unwrap_or("library"),
        );
        rs();
    });
    // Escape clears the text first; a second Escape closes the bar.
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let se = search_entry.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::Escape && !se.text().is_empty() {
            se.set_text("");
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    search_entry.add_controller(keys);
    let (se, c) = (search_entry.clone(), ctx.clone());
    let rs = run_search.clone();
    search_btn.connect_toggled(move |b| {
        if !b.is_active() {
            if let Some(ui) = c.ui.get() {
                ui.remember_search(&c);
                ui.chips.reset();
            }
            se.set_text("");
            rs();
        } else if let Some(ui) = c.ui.get()
            && !ui.keep_search.get()
        {
            // However it starts (the button, Ctrl+F, typing anywhere),
            // results take the top page: leave pages opened over it.
            ui.close_np();
            ui.nav.clear_history();
            if se.text().is_empty() {
                rs();
            }
        }
    });

    let c = ctx.clone();
    window.connect_close_request(move |_| {
        c.ui().save_window_state(&c);
        c.on_close_request()
    });
    // Escape closes Now Playing, or goes back a page.
    let keys = gtk::EventControllerKey::new();
    let c = ctx.clone();
    keys.connect_key_pressed(move |_, key, _, mods| {
        use gtk::gdk::{Key, ModifierType};
        if !c.ui().np_open() {
            // Escape also leaves an album, artist or playlist page, unless
            // you're typing in one.
            let typing = gtk::prelude::GtkWindowExt::focus(&c.ui().window)
                .is_some_and(|f| f.is::<gtk::Editable>());
            if key == Key::Escape && !typing && c.ui().nav.view.pop() {
                return glib::Propagation::Stop;
            }
            return glib::Propagation::Proceed;
        }
        if key == Key::Escape {
            c.ui().np_back();
            return glib::Propagation::Stop;
        }
        // Left and Right seek 10 seconds in the full player (unless a
        // text field or slider has them).
        let typing = gtk::prelude::GtkWindowExt::focus(&c.ui().window)
            .is_some_and(|f| f.is::<gtk::Editable>() || f.is::<gtk::Range>());
        let plain = !mods.intersects(
            ModifierType::CONTROL_MASK | ModifierType::ALT_MASK | ModifierType::SHIFT_MASK,
        );
        if plain && !typing && matches!(key, Key::Left | Key::Right) {
            let pos = c.player.position_ms() as i64;
            let to = if key == Key::Left {
                pos - 10_000
            } else {
                pos + 10_000
            };
            c.player.seek_ms(to.max(0) as u64);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);

    install_actions(ctx);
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
        // Shift+F10 or Menu: the focused item's menu, as right-click
        // opens it (unless the focused widget has its own, like a field).
        let menu_key = key == gtk::gdk::Key::Menu
            || (key == gtk::gdk::Key::F10 && mods.contains(gtk::gdk::ModifierType::SHIFT_MASK));
        if menu_key && super::menus::open_for_focus(c.ui().window.upcast_ref()) {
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

/// Cancel, then the main button, at the bottom right of a dialog. On phones
/// the two share its width.
pub fn dialog_buttons(cancel: &gtk::Button, main: &gtk::Button) -> gtk::Box {
    let row = gtk::Box::builder()
        .spacing(8)
        .css_classes(["dialog-foot"])
        .build();
    row.append(cancel);
    row.append(main);
    cancel.set_hexpand(true);
    let main = main.downgrade();
    super::widgets::on_width(cancel, move |b, wide| {
        b.set_halign(if wide {
            gtk::Align::End
        } else {
            gtk::Align::Fill
        });
        if let Some(main) = main.upgrade() {
            main.set_hexpand(!wide);
        }
        if let Some(row) = b.parent().and_downcast::<gtk::Box>() {
            row.set_homogeneous(!wide);
        }
    });
    row
}

/// A dialog for a playlist's name, with the field focused; `confirm` is
/// disabled while the name is empty.
fn name_dialog(
    ctx: &Rc<Ctx>,
    heading: &str,
    initial: &str,
    confirm: &str,
    done: impl Fn(String) + 'static,
) {
    let dialog = adw::Dialog::builder()
        .title(heading)
        .content_width(400)
        .build();
    let cancel = gtk::Button::with_label("Cancel");
    let commit = gtk::Button::builder()
        .label(confirm)
        .css_classes(["text-button", "suggested-action"])
        .sensitive(!initial.trim().is_empty())
        .build();
    let entry = gtk::Entry::builder()
        .text(initial)
        .placeholder_text("Road Trip, Workout…")
        .activates_default(false)
        .build();
    entry.update_property(&[gtk::accessible::Property::Label("Name")]);
    let name = super::common::label("Name", &["field-label"]);
    name.set_mnemonic_widget(Some(&entry));
    let form = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_top(8)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .build();
    form.append(&name);
    form.append(&entry);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&form));
    view.add_bottom_bar(&dialog_buttons(&cancel, &commit));
    dialog.set_child(Some(&view));

    let b = commit.clone();
    entry.connect_changed(move |e| b.set_sensitive(!e.text().trim().is_empty()));
    let d = dialog.clone();
    cancel.connect_clicked(move |_| {
        d.close();
    });
    let (d, e) = (dialog.clone(), entry.clone());
    commit.connect_clicked(move |_| {
        let name = e.text().trim().to_string();
        if !name.is_empty() {
            d.close();
            done(name);
        }
    });
    let b = commit.clone();
    entry.connect_activate(move |_| {
        if b.is_sensitive() {
            b.emit_clicked();
        }
    });
    dialog.present(Some(&ctx.ui().window));
    entry.grab_focus();
    entry.select_region(0, -1);
}

/// A row with a segmented choice, saved under `key`.
/// Learn How Songs Sound's description, with how far it has got.
fn learned_so_far(ctx: &Ctx) -> String {
    let (heard, total) =
        if ctx.choice("sound-detail", &["Quick", "Detailed"], "Quick") == "Detailed" {
            ctx.db.heard_tone_count()
        } else {
            ctx.db.heard_count()
        };
    format!(
        "Listen in the background to find songs that sound alike, place lyrics without times and know where silence is · {heard} of {total} heard"
    )
}

fn choice_row<const N: usize>(
    ctx: &Rc<Ctx>,
    title: &str,
    subtitle: &str,
    choice: super::lyrics::Choice<N>,
    changed: impl Fn(&Rc<Ctx>) + 'static,
) -> adw::ActionRow {
    let (key, options, default) = choice;
    let group = adw::ToggleGroup::builder()
        .homogeneous(false)
        // The row's description wraps instead of these labels being cut off.
        .can_shrink(false)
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
    // Phones: under the words, as wide as the row.
    let below = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .build();
    if let Some(words) = row.child() {
        row.set_child(None::<&gtk::Widget>);
        row.add_css_class("choice");
        below.append(&words);
        row.set_child(Some(&below));
    }
    let (at, under) = (row.downgrade(), below.downgrade());
    super::widgets::on_width(&group, move |g, wide| {
        let (Some(row), Some(below)) = (at.upgrade(), under.upgrade()) else {
            return;
        };
        let is_below = g.parent().as_ref() == Some(below.upcast_ref());
        if wide != is_below {
            return;
        }
        if wide {
            below.remove(g);
            row.add_suffix(g);
        } else {
            row.remove(g);
            below.append(g);
        }
        g.set_hexpand(!wide);
        if let Some(g) = g.downcast_ref::<adw::ToggleGroup>() {
            g.set_homogeneous(!wide);
        }
        if wide {
            g.remove_css_class("below");
        } else {
            g.add_css_class("below");
        }
    });
    row
}

/// Preferences: the sections in a sidebar, the chosen one beside it (on its
/// own in a small window).
pub fn preferences(ctx: &Rc<Ctx>, page_name: &str) -> adw::Dialog {
    let dialog = adw::Dialog::builder()
        .title("Preferences")
        .content_width(860)
        .content_height(720)
        .css_classes(["prefs"])
        .width_request(340)
        .height_request(290)
        .build();
    let stack = gtk::Stack::builder()
        .vhomogeneous(false)
        .hhomogeneous(false)
        .build();
    let list = gtk::ListBox::builder()
        .css_classes(["navigation-sidebar"])
        .build();
    let mut names = Vec::new();
    for page in [
        general_page(ctx),
        library_page(ctx, &dialog),
        lyrics_page(ctx),
        sidebar_page(ctx),
        online_page(ctx),
        log_page(ctx, &dialog),
    ] {
        let (name, title) = (page.name().unwrap_or_default(), page.title());
        let label = gtk::Label::builder()
            .label(title.as_str())
            .xalign(0.0)
            .build();
        list.append(&gtk::ListBoxRow::builder().child(&label).build());
        // Rows as wide as the page.
        for c in find_all(page.upcast_ref(), &|w| w.is::<adw::Clamp>()) {
            c.set_property("maximum-size", 720);
            c.set_property("tightening-threshold", 720);
        }
        stack.add_named(&page, Some(&name));
        names.push((name, title));
    }
    let bar = |child: &gtk::Widget| {
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(child));
        view
    };
    let sections = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&list)
        .build();
    let side = bar(sections.upcast_ref());
    // The name at the start, over the rows, as in the main window.
    if let Some(head) = find_all(side.upcast_ref(), &|w| w.is::<adw::HeaderBar>())
        .into_iter()
        .find_map(|w| w.downcast::<adw::HeaderBar>().ok())
    {
        head.set_show_title(false);
        head.pack_start(&super::common::label("Preferences", &["sidebar-name"]));
    }
    let side = adw::NavigationPage::new(&side, "Preferences");
    let content = adw::NavigationPage::new(&bar(stack.upcast_ref()), "General");
    content.add_css_class("prefs-page");
    let split = adw::NavigationSplitView::builder()
        .sidebar(&side)
        .content(&content)
        .min_sidebar_width(200.0)
        .max_sidebar_width(200.0)
        .show_content(true)
        .build();
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&split));
    dialog.set_child(Some(&toasts));
    let small = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        600.0,
        adw::LengthUnit::Sp,
    ));
    small.add_setter(&split, "collapsed", Some(&true.to_value()));
    dialog.add_breakpoint(small);

    let at = names
        .iter()
        .position(|(n, _)| n == page_name)
        .unwrap_or_default();
    let show = {
        let (stack, content) = (stack.clone(), content.clone());
        move |i: usize| {
            if let Some((name, title)) = names.get(i) {
                stack.set_visible_child_name(name);
                content.set_title(title);
            }
        }
    };
    show(at);
    list.select_row(list.row_at_index(at as i32).as_ref());
    let sh = show.clone();
    list.connect_row_selected(move |_, row| {
        if let Some(row) = row {
            sh(row.index().max(0) as usize);
        }
    });
    // A click (or Enter) also goes there in a small window.
    list.connect_row_activated(move |_, _| split.set_show_content(true));
    dialog
}

/// A toast inside Preferences (the window's own are behind it).
fn toast_in(ctx: &Ctx, dialog: &adw::Dialog, toast: adw::Toast) {
    match dialog.child().and_downcast::<adw::ToastOverlay>() {
        Some(o) => {
            ctx.ui().remember_undo(&toast);
            o.add_toast(toast);
        }
        None => ctx.ui().add_toast(toast),
    }
}

/// Preferences → Log: what Raag noted lately, for finding out what went
/// wrong. Kept in memory only (see `crate::log`).
fn log_page(ctx: &Rc<Ctx>, dialog: &adw::Dialog) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("log")
        .title("Log")
        .build();
    let group = adw::PreferencesGroup::builder()
        .title("Recent activity")
        .description("Stays on this computer, until Raag closes")
        .build();
    let buttons = gtk::Box::builder().spacing(8).build();
    let button = |label: &str, tip: &str| {
        gtk::Button::builder()
            .label(label)
            .tooltip_text(tip)
            .css_classes(["text-button", "flat"])
            .valign(gtk::Align::Center)
            .build()
    };
    let copy = button("Copy", "Copy the whole log");
    let clear = button("Clear", "Empty the log");
    buttons.append(&copy);
    buttons.append(&clear);
    group.set_header_suffix(Some(&buttons));
    let view = super::logview::LogView::new();
    group.add(&view.root);
    page.add(&group);

    let (c, d) = (ctx.clone(), dialog.downgrade());
    copy.connect_clicked(move |b| {
        b.clipboard().set_text(&crate::log::text());
        if let Some(d) = d.upgrade() {
            toast_in(&c, &d, adw::Toast::new("Log copied"));
        }
    });
    // The button also keeps the view alive, for as long as the page is.
    clear.connect_clicked(move |_| {
        crate::log::clear();
        view.fill();
    });
    page
}

fn general_page(ctx: &Rc<Ctx>) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("general")
        .title("General")
        .build();
    let playback = adw::PreferencesGroup::builder().title("Playback").build();
    let gapless = adw::SwitchRow::builder()
        .title("Gapless playback")
        .subtitle("No silence between tracks on live and classical albums")
        .active(ctx.pref_bool("gapless"))
        .build();
    let c = ctx.clone();
    gapless.connect_active_notify(move |r| {
        c.set_pref_bool("gapless", r.is_active());
        c.player.set_gapless(r.is_active());
    });
    playback.add(&gapless);
    let silence = adw::SwitchRow::builder()
        .title("Skip silence")
        .subtitle("Pass over long silence where songs begin and end, but not within an album")
        .active(ctx.pref_bool("skip-silence"))
        .build();
    let c = ctx.clone();
    silence.connect_active_notify(move |r| {
        c.set_pref_bool("skip-silence", r.is_active());
        c.set_trims();
    });
    playback.add(&silence);
    playback.add(&choice_row(
        ctx,
        "ReplayGain",
        "Play songs equally loud",
        super::lyrics::REPLAYGAIN,
        |c| c.apply_replaygain(),
    ));
    let autoplay = adw::SwitchRow::builder()
        .title("Keep the music going")
        .subtitle("When the queue ends, play similar songs from your library")
        .active(ctx.player.autoplay())
        .build();
    let c = ctx.clone();
    autoplay.connect_active_notify(move |r| {
        c.set_autoplay(r.is_active());
        c.ui().np.refresh_queue(&c);
    });
    playback.add(&autoplay);
    let plain = adw::SwitchRow::builder()
        .title("Plain random shuffle")
        .subtitle("Shuffle without favouring songs you like")
        .active(ctx.pref_bool("plain-shuffle"))
        .build();
    let c = ctx.clone();
    // Takes hold the next time something is shuffled.
    plain.connect_active_notify(move |r| c.set_pref_bool("plain-shuffle", r.is_active()));
    playback.add(&plain);
    page.add(&playback);

    let appearance = adw::PreferencesGroup::builder().title("Appearance").build();
    let matchc = adw::SwitchRow::builder()
        .title("Album colours")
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
    let icons = adw::SwitchRow::builder()
        .title("Use system icons")
        .subtitle("Draw icons with your icon theme. Some themes miss icons, so Raag brings its own")
        .active(ctx.pref_bool("system-icons"))
        .build();
    let c = ctx.clone();
    icons.connect_active_notify(move |r| {
        c.set_pref_bool("system-icons", r.is_active());
        if let Some(s) = gtk::Settings::default() {
            crate::apply_icon_theme(&s, r.is_active());
        }
    });
    appearance.add(&icons);
    // Four options: a drop-down, which fits a phone too.
    let names: Vec<&str> = ProgressStyle::ALL.iter().map(|s| s.name()).collect();
    let style_row = adw::ComboRow::builder()
        .title("Progress bar")
        .subtitle("How the seek bar moves")
        .model(&gtk::StringList::new(&names))
        .build();
    let now = ctx.progress_style().name();
    let at = names.iter().position(|n| *n == now).unwrap_or_default();
    style_row.set_selected(at as u32);
    let c = ctx.clone();
    style_row.connect_selected_notify(move |r| {
        if let Some(s) = ProgressStyle::ALL.into_iter().nth(r.selected() as usize) {
            c.set_progress_style(s);
        }
    });
    appearance.add(&style_row);
    page.add(&appearance);

    let behaviour = adw::PreferencesGroup::builder().title("Behaviour").build();
    let bg = adw::SwitchRow::builder()
        .title("Run in background")
        .subtitle("Keep playing after the window is closed")
        .active(ctx.pref_bool("background"))
        .build();
    let c = ctx.clone();
    bg.connect_active_notify(move |r| c.set_pref_bool("background", r.is_active()));
    behaviour.add(&bg);
    let notify = adw::SwitchRow::builder()
        .title("Track change notifications")
        .subtitle("Show the new song when it starts")
        .active(ctx.pref_bool("notify"))
        .build();
    let c = ctx.clone();
    notify.connect_active_notify(move |r| c.set_pref_bool("notify", r.is_active()));
    behaviour.add(&notify);
    page.add(&behaviour);

    page
}

/// First run: "No Music Found" with Add Folder…, or, when ~/Music has
/// music, an offer to use it (LibrarySources).
pub fn welcome_page(ctx: &Rc<Ctx>) -> gtk::Widget {
    let steps = Rc::new(super::steps::Steps::new(
        Some("audio-x-generic-symbolic"),
        "No music yet",
        "Looking for music…",
        &[
            "Add your music folder",
            "Pick a song to play",
            "Like songs to make mixes",
        ],
    ));
    let page = steps.root.clone();
    let music = crate::config::default_roots().remove(0);
    let (tx, rx) = async_channel::bounded(1);
    let dir = music.clone();
    std::thread::spawn(move || {
        let found = walkdir::WalkDir::new(&dir)
            .max_depth(5)
            .into_iter()
            .filter_map(Result::ok)
            .take(20_000)
            .any(|e| e.file_type().is_file() && crate::library::scanner::is_audio(e.path()));
        let _ = tx.send_blocking(found);
    });
    let c = ctx.clone();
    glib::spawn_future_local(async move {
        let found = rx.recv().await.unwrap_or(false);
        let label = crate::app::folder_label(&music);
        let pill = |text: &str, suggested: bool| {
            let b = gtk::Button::builder()
                .label(text)
                .halign(gtk::Align::Start)
                .build();
            if suggested {
                b.add_css_class("suggested-action");
            }
            b
        };
        if found {
            steps.say(
                "Welcome to Raag",
                &format!("There’s music in {label}. Raag can play it from there, or from another folder you choose."),
                "Choose where your music is",
            );
            let use_it = pill(&format!("Use {label}"), true);
            let c2 = c.clone();
            use_it.connect_clicked(move |_| c2.add_folder(music.clone()));
            steps.add_button(&use_it);
            let other = pill("Choose Another Folder…", false);
            let c2 = c.clone();
            other.connect_clicked(move |b| choose_folder(&c2, b.upcast_ref()));
            steps.add_button(&other);
        } else {
            steps.say(
                "No music yet",
                "Raag plays the music files on this computer. It only reads them; they stay as they are.",
                "Add your music folder",
            );
            let add = pill("Add Folder…", true);
            let c2 = c.clone();
            add.connect_clicked(move |b| choose_folder(&c2, b.upcast_ref()));
            steps.add_button(&add);
        }
    });
    page
}

/// "today at 9:11 AM", "yesterday at 6:02 PM", "on 18 November".
pub(crate) fn when(ts: i64) -> String {
    let (Ok(then), Ok(now)) = (
        glib::DateTime::from_unix_local(ts),
        glib::DateTime::now_local(),
    ) else {
        return String::new();
    };
    let time = then
        .format("%-l:%M %p")
        .map(|t| t.trim().to_string())
        .unwrap_or_default();
    let days = |d: &glib::DateTime| d.ymd();
    let (y, m, d) = days(&then);
    let yesterday = now.add_days(-1).map(|d| days(&d)).ok();
    if (y, m, d) == days(&now) {
        format!("today at {time}")
    } else if Some((y, m, d)) == yesterday {
        format!("yesterday at {time}")
    } else {
        then.format("on %-d %B")
            .map(|t| t.to_string())
            .unwrap_or_default()
    }
}

/// Add Folder…: pick a folder through the file portal and add it.
pub fn choose_folder(ctx: &Rc<Ctx>, from: &gtk::Widget) {
    let fd = gtk::FileDialog::builder()
        .title("Add a Music Folder")
        .modal(true)
        .build();
    let c = ctx.clone();
    let win = from.root().and_downcast::<gtk::Window>();
    fd.select_folder(win.as_ref(), gio::Cancellable::NONE, move |res| {
        if let Some(path) = res.ok().and_then(|f| f.path()) {
            c.add_folder(path);
            c.ui().folders_changed(&c);
        }
    });
}

/// Start Home over: what it learned, what you hid and today's line.
fn reset_home_row(ctx: &Rc<Ctx>, dialog: &adw::Dialog) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title("Reset what Home has learned")
        .subtitle("Home forgets which shelves you use and what you hid. Plays, favourites and playlists stay.")
        .build();
    let button = gtk::Button::builder()
        .label("Reset")
        .valign(gtk::Align::Center)
        .build();
    button.update_property(&[gtk::accessible::Property::Label(
        "Reset What Home Has Learned",
    )]);
    let (c, d) = (ctx.clone(), dialog.downgrade());
    button.connect_clicked(move |_| {
        let was = c.home_reset();
        c.ui().replan_home(&c);
        let Some(d) = d.upgrade() else { return };
        let toast = adw::Toast::builder()
            .title("Home starts over")
            .button_label("Undo")
            .timeout(5)
            .build();
        let c2 = c.clone();
        toast.connect_button_clicked(move |_| {
            c2.home_restore(&was);
            c2.ui().replan_home(&c2);
        });
        toast_in(&c, &d, toast);
    });
    row.add_suffix(&button);
    row.set_activatable_widget(Some(&button));
    row
}

fn library_page(ctx: &Rc<Ctx>, dialog: &adw::Dialog) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("library")
        .title("Library")
        .build();
    // Music Folders (LibrarySources): each with its song count and Remove,
    // then Add Folder… (the file portal, so the Flatpak reads only folders
    // you chose).
    let folders = adw::PreferencesGroup::builder()
        .title("Music folders")
        .description("Where Raag finds your music. Removing a folder only takes its songs out of Raag; the files stay where they are.")
        .build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    folders.add(&list);
    let fill: Rc<dyn Fn()> = {
        let (c, list) = (ctx.clone(), list.downgrade());
        Rc::new(move || {
            let Some(list) = list.upgrade() else { return };
            list.remove_all();
            for dir in c.music_folders() {
                let name = crate::app::folder_label(&dir);
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&name))
                    .subtitle(plural(c.songs_in(&dir), "song"))
                    .build();
                row.add_prefix(&gtk::Image::from_icon_name("folder-symbolic"));
                let tip = format!("Remove {name}");
                let remove = gtk::Button::builder()
                    .icon_name("list-remove-symbolic")
                    .tooltip_text(&tip)
                    .valign(gtk::Align::Center)
                    .css_classes(["flat", "circular"])
                    .build();
                remove.update_property(&[gtk::accessible::Property::Label(&tip)]);
                let c2 = c.clone();
                remove.connect_clicked(move |_| c2.remove_folder(dir.clone()));
                row.add_suffix(&remove);
                list.append(&row);
            }
            let add = adw::ButtonRow::builder()
                .title("Add Folder…")
                .start_icon_name("list-add-symbolic")
                .build();
            let c2 = c.clone();
            add.connect_activated(move |r| choose_folder(&c2, r.upcast_ref()));
            list.append(&add);
        })
    };
    fill();
    ctx.ui().watch_folders(&list, fill);
    page.add(&folders);

    let library = adw::PreferencesGroup::builder().title("Library").build();
    // How big the library is (once at the bottom of the sidebar).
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
            .title("Your library")
            .subtitle(stats)
            .build(),
    );
    let watch = adw::SwitchRow::builder()
        .title("Watch for new files")
        .subtitle("Add music as soon as it lands in the folder")
        .active(ctx.pref_bool("watch"))
        .build();
    let c = ctx.clone();
    watch.connect_active_notify(move |r| c.set_watch(r.is_active()));
    library.add(&watch);
    let learn = adw::SwitchRow::builder()
        .title("Learn how songs sound")
        .subtitle(learned_so_far(ctx))
        .active(ctx.pref_bool("learn-sound"))
        .build();
    let c = ctx.clone();
    learn.connect_active_notify(move |r| {
        c.set_pref_bool("learn-sound", r.is_active());
        if r.is_active() {
            c.listen_to_songs();
        } else {
            c.stop_listening();
        }
        c.hear_shapes();
    });
    library.add(&learn);
    let row = learn.clone();
    library.add(&choice_row(
        ctx,
        "Listening detail",
        "Quick hears a minute of each song. Detailed hears all of it for a closer match, with about three times the work.",
        ("sound-detail", ["Quick", "Detailed"], "Quick"),
        move |c| {
            row.set_subtitle(&learned_so_far(c));
            c.change_listening();
        },
    ));
    // Rescan Library lives here (LibrarySources), not in the primary menu.
    let rescan = adw::ActionRow::builder()
        .title("Rescan library")
        .subtitle(ctx.ui().scan_status())
        .build();
    ctx.ui().watch_scan(&rescan);
    let again = gtk::Button::builder()
        .label("Rescan")
        .valign(gtk::Align::Center)
        .action_name("app.rescan")
        .build();
    rescan.add_suffix(&again);
    rescan.set_activatable_widget(Some(&again));
    library.add(&rescan);
    library.add(&reset_home_row(ctx, dialog));
    let rebuild = adw::ActionRow::builder()
        .title("Rebuild library index")
        .subtitle("Read every file in your music folders again, if something looks wrong. Plays, favourites and playlists stay.")
        .build();
    let again_all = gtk::Button::builder()
        .label("Rebuild")
        .valign(gtk::Align::Center)
        .build();
    let c = ctx.clone();
    again_all.connect_clicked(move |b| {
        b.set_sensitive(false);
        c.rebuild_index();
    });
    rebuild.add_suffix(&again_all);
    rebuild.set_activatable_widget(Some(&again_all));
    library.add(&rebuild);
    page.add(&library);

    let tools = adw::PreferencesGroup::builder().title("Tidy up").build();
    let organize = adw::ActionRow::builder()
        .title("Organize library")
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
    // Music sitting in ~/Downloads, moved into the library when asked.
    let downloads = adw::ActionRow::builder()
        .title("Music in downloads")
        .build();
    let found = ctx
        .downloads
        .borrow()
        .as_ref()
        .map(|f| (f.files.len(), f.summary.clone()));
    match found {
        Some((n, summary)) if !ctx.importing.get() => {
            downloads.set_subtitle(&glib::markup_escape_text(&format!(
                "{} in ~/Downloads: {summary}",
                plural(n, "song")
            )));
            let add = gtk::Button::builder()
                .label("Add to Library")
                .valign(gtk::Align::Center)
                .build();
            let (c, row) = (ctx.clone(), downloads.clone());
            add.connect_clicked(move |b| {
                b.set_sensitive(false);
                row.set_subtitle(&glib::markup_escape_text(&format!(
                    "Moving them into {}",
                    c.music_root_label()
                )));
                c.import_downloads();
            });
            downloads.add_suffix(&add);
        }
        Some(_) => downloads.set_subtitle("Adding them to your library…"),
        None => downloads.set_subtitle("No music waiting in ~/Downloads"),
    }
    tools.add(&downloads);
    let merged = ctx.db.artist_merges().len();
    if merged > 0 {
        let row = adw::ActionRow::builder()
            .title("Merged artists")
            .subtitle(format!("{} shown under others", plural(merged, "artist")))
            .build();
        let show = gtk::Button::builder()
            .label("Show…")
            .valign(gtk::Align::Center)
            .build();
        let (c, d) = (ctx.clone(), dialog.downgrade());
        show.connect_clicked(move |_| {
            if let Some(d) = d.upgrade() {
                super::merge::manage(&c, &d);
            }
        });
        row.add_suffix(&show);
        tools.add(&row);
    }
    upgrade_rows(ctx, dialog, &tools);
    page.add(&tools);
    page
}

/// Shows what organizing would do, then does it.
fn organize_dialog(ctx: &Rc<Ctx>, parent: &adw::Dialog) -> adw::AlertDialog {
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
        .title("Fill in missing tags")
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

/// Upgrade Audio Quality, and the old files it keeps.
fn upgrade_rows(ctx: &Rc<Ctx>, dialog: &adw::Dialog, group: &adw::PreferencesGroup) {
    if !ctx.pref_bool("youtube") {
        return;
    }
    let row = adw::ActionRow::builder()
        .title("Upgrade audio quality")
        .build();
    let go = gtk::Button::builder()
        .label("Upgrade…")
        .valign(gtk::Align::Center)
        .build();
    let found = ctx.upgradable();
    if ctx.upgrading.get() {
        row.set_subtitle("Upgrading songs now. Stop is in the bar at the top, too.");
        go.set_label("Stop");
        let c = ctx.clone();
        go.connect_clicked(move |b| {
            b.set_sensitive(false);
            c.stop_upgrade();
        });
    } else if let Err(why) = ctx.upgrade_gate() {
        row.set_subtitle(&format!("{why}."));
        go.set_sensitive(false);
    } else if found.is_empty() {
        row.set_subtitle("No songs to upgrade. Songs already at good quality are never touched.");
        go.set_sensitive(false);
    } else {
        row.set_subtitle(&glib::markup_escape_text(&format!(
            "{} from YouTube Music could be 256 kbps (YouTube’s best)",
            plural(found.len(), "song")
        )));
        let (c, d) = (ctx.clone(), dialog.downgrade());
        go.connect_clicked(move |_| {
            if let Some(d) = d.upgrade() {
                upgrade_dialog(&c, &d, c.upgradable());
            }
        });
    }
    row.add_suffix(&go);
    group.add(&row);

    let (n, bytes) = ctx.kept_originals();
    if n == 0 {
        return;
    }
    let kept = adw::ActionRow::builder()
        .title("Originals of upgraded songs")
        .subtitle(format!(
            "{} kept, {}",
            plural(n, "old file"),
            glib::format_size(bytes)
        ))
        .build();
    let put_back = gtk::Button::builder()
        .label("Put Back…")
        .tooltip_text("Put the old files back in place of the upgraded songs")
        .valign(gtk::Align::Center)
        .build();
    let remove = gtk::Button::builder()
        .label("Remove…")
        .tooltip_text("Delete the old files for good")
        .valign(gtk::Align::Center)
        .css_classes(["text-button", "destructive-action"])
        .build();
    for (button, put) in [(&put_back, true), (&remove, false)] {
        let (c, d, row) = (ctx.clone(), dialog.downgrade(), kept.downgrade());
        button.connect_clicked(move |_| {
            let Some(d) = d.upgrade() else { return };
            let (n, bytes) = c.kept_originals();
            let alert = adw::AlertDialog::builder()
                .heading(if put {
                    "Put Originals Back?"
                } else {
                    "Remove Originals?"
                })
                .body(if put {
                    format!(
                        "{} will go back in place of the upgraded ones, at their old quality. Their tags stay as they are now.",
                        plural(n, "song")
                    )
                } else {
                    format!(
                        "{} ({}) will be deleted for good. The upgraded songs stay.",
                        plural(n, "old file"),
                        glib::format_size(bytes)
                    )
                })
                .build();
            let go = if put { "put" } else { "remove" };
            alert.add_responses(&[
                ("cancel", "Cancel"),
                (go, if put { "Put Back" } else { "Remove" }),
            ]);
            alert.set_response_appearance(
                go,
                if put {
                    adw::ResponseAppearance::Suggested
                } else {
                    adw::ResponseAppearance::Destructive
                },
            );
            // Enter mustn't delete anything by accident.
            alert.set_default_response(Some(if put { "put" } else { "cancel" }));
            alert.set_close_response("cancel");
            let c = c.clone();
            let row = row.clone();
            // Once done, the row says what is left, or goes away.
            let refresh = {
                let c = c.clone();
                move || {
                    let Some(row) = row.upgrade() else { return };
                    match c.kept_originals() {
                        (0, _) => row.set_visible(false),
                        (n, bytes) => row.set_subtitle(&format!(
                            "{} kept, {}",
                            plural(n, "old file"),
                            glib::format_size(bytes)
                        )),
                    }
                }
            };
            alert.connect_response(None, move |_, response| match response {
                "put" => c.restore_originals(refresh.clone()),
                "remove" => c.remove_originals(refresh.clone()),
                _ => {}
            });
            alert.present(Some(&d));
        });
    }
    kept.add_suffix(&put_back);
    kept.add_suffix(&remove);
    group.add(&kept);
}

/// Shows the songs that could be upgraded, to choose from, and what that
/// will cost; then upgrades the chosen ones, in batches.
fn upgrade_dialog(
    ctx: &Rc<Ctx>,
    parent: &adw::Dialog,
    all: Vec<crate::library::upgrade::Candidate>,
) {
    use crate::library::upgrade;
    if all.is_empty() {
        return;
    }
    let alert = adw::AlertDialog::builder()
        .heading("Upgrade Songs?")
        .build();
    alert.add_responses(&[("cancel", "Cancel"), ("upgrade", "Upgrade")]);
    alert.set_response_appearance("upgrade", adw::ResponseAppearance::Suggested);
    alert.set_default_response(Some("upgrade"));
    alert.set_close_response("cancel");

    let list = gtk::ListBox::builder()
        .css_classes(["boxed-list"])
        .selection_mode(gtk::SelectionMode::None)
        .build();
    let everyone = gtk::CheckButton::builder().active(true).build();
    everyone.update_property(&[gtk::accessible::Property::Label("Select all songs")]);
    let head = adw::ActionRow::builder()
        .title("Select All")
        .activatable_widget(&everyone)
        .build();
    head.add_prefix(&everyone);
    list.append(&head);
    let checks: Rc<Vec<(gtk::CheckButton, upgrade::Candidate)>> = Rc::new(
        all.into_iter()
            .map(|c| {
                let check = gtk::CheckButton::builder().active(true).build();
                check.update_property(&[gtk::accessible::Property::Label(&format!(
                    "{}, {}",
                    c.title, c.artist
                ))]);
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&c.title))
                    .subtitle(glib::markup_escape_text(&c.artist))
                    .activatable_widget(&check)
                    .build();
                row.add_prefix(&check);
                list.append(&row);
                (check, c)
            })
            .collect(),
    );
    let sw = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(300)
        .child(&list)
        .build();
    alert.set_extra_child(Some(&sw));

    // What's chosen, and what it costs, kept up to date.
    let metered = gio::NetworkMonitor::default().is_network_metered();
    let summary: Rc<dyn Fn()> = {
        let (alert, checks) = (alert.clone(), checks.clone());
        Rc::new(move || {
            let chosen: Vec<&upgrade::Candidate> = checks
                .iter()
                .filter(|(b, _)| b.is_active())
                .map(|(_, c)| c)
                .collect();
            let bytes: u64 = chosen.iter().map(|c| c.bytes()).sum();
            let mut body = if chosen.is_empty() {
                "Choose the songs to upgrade.".to_string()
            } else {
                format!(
                    "{} chosen, about {} to download. Each is replaced with YouTube Music’s 256 kbps version, when there is one of the same length.\n\nThey go {} at a time, a few seconds apart, with a {}-minute rest after each batch. Stop any time; songs already done stay done. Tags, lyrics and playlists stay, and the old files are kept until you remove them.",
                    plural(chosen.len(), "song"),
                    glib::format_size(bytes),
                    upgrade::BATCH,
                    upgrade::REST_SECS / 60,
                )
            };
            if metered {
                body.push_str("\n\nYour connection is metered, so this may use your data plan.");
            }
            alert.set_body(&body);
            alert.set_response_enabled("upgrade", !chosen.is_empty());
        })
    };
    summary();
    let busy = Rc::new(std::cell::Cell::new(false));
    for (check, _) in checks.iter() {
        let (summary, busy, everyone, checks) = (
            summary.clone(),
            busy.clone(),
            everyone.clone(),
            checks.clone(),
        );
        check.connect_toggled(move |_| {
            if !busy.get() {
                // "Select All" shows whether every song is chosen.
                busy.set(true);
                everyone.set_active(checks.iter().all(|(b, _)| b.is_active()));
                busy.set(false);
            }
            summary();
        });
    }
    {
        let (summary, busy, checks) = (summary.clone(), busy.clone(), checks.clone());
        everyone.connect_toggled(move |all| {
            if busy.get() {
                return;
            }
            busy.set(true);
            for (b, _) in checks.iter() {
                b.set_active(all.is_active());
            }
            busy.set(false);
            summary();
        });
    }
    let c = ctx.clone();
    alert.connect_response(None, move |_, response| {
        if response == "upgrade" {
            let chosen = checks
                .iter()
                .filter(|(b, _)| b.is_active())
                .map(|(_, c)| c.clone())
                .collect();
            c.upgrade_songs(chosen);
        }
    });
    alert.present(Some(parent));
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
    style.add(&choice_row(ctx, "Text size", "", SIZE, restyle));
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
        .title("Synced lyrics")
        .description("Lyrics stored in a song’s tags usually have no timing, so Raag guesses. lrclib.net, and YouTube Music when it’s on, have real timings for many songs.")
        .build();
    let needing = ctx.songs_needing_lyrics().len();
    let fix = adw::ActionRow::builder()
        .title("Fix lyrics for all songs")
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
        .title("Save lyrics next to songs")
        .subtitle("When a song plays, its synced lyrics are saved beside it as a .lrc file, so other players get them too. Never replaces a lyrics file that’s already there.")
        .active(ctx.pref_bool("lyrics-save-files"))
        .build();
    let c = ctx.clone();
    save.connect_active_notify(move |r| c.set_pref_bool("lyrics-save-files", r.is_active()));
    let (c, row) = (ctx.clone(), fix.clone());
    run.connect_clicked(move |b| {
        b.set_sensitive(false);
        row.set_subtitle("Running · progress shows at the top of the window");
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
        .build();

    let mode = adw::PreferencesGroup::builder()
        .description("Raag plays your files without the internet. Turn off Work Offline to use anything here that connects.")
        .build();
    let offline = adw::SwitchRow::builder()
        .title("Work offline")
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
    let fast = adw::SwitchRow::builder()
        .title("Faster song loading")
        .subtitle("Load songs by a quicker route first. Turn this off if songs stop loading.")
        .active(ctx.pref_bool("youtube-fast"))
        .build();
    let c = ctx.clone();
    fast.connect_active_notify(move |r| c.set_pref_bool("youtube-fast", r.is_active()));
    yt.add(&fast);
    let photos = adw::SwitchRow::builder()
        .title("Artist photos")
        .subtitle("Look up photos of the artists in your library. Sends their names, without your account.")
        .active(ctx.pref_bool("artist-photos"))
        .build();
    let c = ctx.clone();
    photos.connect_active_notify(move |r| {
        c.set_pref_bool("artist-photos", r.is_active());
        c.retry_artist_pictures();
    });
    yt.add(&photos);
    let signin = adw::SwitchRow::builder()
        .title("Sign in with your account")
        .subtitle("Your likes, playlists and Premium-quality downloads. The login is read from your browser when needed and kept in memory only, or from a cookies file you choose.")
        .active(ctx.youtube_account())
        .build();
    yt.add(&signin);
    let browsers: Rc<RefCell<Vec<crate::online::Browser>>> = Rc::default();
    let browser = adw::ComboRow::builder().title("Sign in with").build();
    // Filling the list moves its selection; that isn't the user choosing.
    let filling = Rc::new(Cell::new(false));
    let fill = {
        let (c, browsers, browser, filling) = (
            ctx.clone(),
            browsers.clone(),
            browser.clone(),
            filling.clone(),
        );
        move || {
            let all = crate::online::browsers();
            let names: Vec<&str> = all.iter().map(|b| b.name.as_str()).collect();
            filling.set(true);
            browser.set_model(Some(&gtk::StringList::new(&names)));
            if let Some(i) = c
                .youtube_browser()
                .and_then(|b| all.iter().position(|x| *x == b))
            {
                browser.set_selected(i as u32);
            }
            filling.set(false);
            if all.is_empty() {
                browser.set_subtitle("No browser Raag can read. Choose a cookies file below, or use Firefox, Chrome, Brave, Edge, Vivaldi, Opera, LibreWolf, Zen and others.");
                browser.set_sensitive(false);
            } else {
                browser.set_subtitle("Be signed in to music.youtube.com there");
                browser.set_sensitive(true);
            }
            *browsers.borrow_mut() = all;
        }
    };
    fill();
    yt.add(&browser);
    // A cookies file: for a browser Raag can't read (one in a Flatpak, or
    // any browser when Raag is a Flatpak).
    let cookies = adw::ActionRow::builder().title("Cookies file").build();
    let choose = gtk::Button::builder()
        .label("Choose…")
        .valign(gtk::Align::Center)
        .build();
    let forget = gtk::Button::builder()
        .label("Remove")
        .valign(gtk::Align::Center)
        .build();
    cookies.add_suffix(&forget);
    cookies.add_suffix(&choose);
    let cookies_shown = {
        let (cookies, forget) = (cookies.clone(), forget.clone());
        move || {
            let saved = crate::online::cookies_file().is_file();
            forget.set_visible(saved);
            cookies.set_subtitle(if saved {
                "Saved · Raag keeps a private copy. When YouTube signs it out, export a new one."
            } else {
                "Export one from music.youtube.com with a cookies.txt browser extension while signed in"
            });
        }
    };
    cookies_shown();
    yt.add(&cookies);
    let account = adw::ActionRow::builder().title("Account").build();
    let check = gtk::Button::builder()
        .label("Check")
        .valign(gtk::Align::Center)
        .build();
    account.add_suffix(&check);
    yt.add(&account);
    // The browser, cookies and account rows only matter when signing in.
    let account_rows = {
        let (browser, cookies, account) = (browser.clone(), cookies.clone(), account.clone());
        move |on: bool| {
            browser.set_visible(on);
            cookies.set_visible(on);
            account.set_visible(on);
        }
    };
    account_rows(ctx.youtube_account());
    if !crate::online::available() {
        use_yt.set_subtitle("Not set up yet. Run Raag’s install script again to add it");
        use_yt.set_sensitive(false);
        signin.set_visible(false);
        account_rows(false);
        fast.set_visible(false);
        photos.set_visible(false);
    }
    if crate::online::available() {
        yt.add(&tools_row(ctx));
    }
    page.add(&yt);

    let lyrics = adw::PreferencesGroup::builder().title("Lyrics").build();
    let lrc = adw::SwitchRow::builder()
        .title("Download synced lyrics")
        .subtitle("Look up lyrics on lrclib.net, and on YouTube Music when it’s on, for songs that have none. Sends the song’s title, artist, album and length.")
        .active(ctx.pref_bool("lyrics-online"))
        .build();
    let c = ctx.clone();
    lrc.connect_active_notify(move |r| {
        c.set_pref_bool("lyrics-online", r.is_active());
        // The song playing may be waiting for just this.
        c.ui().np.lyrics.restyle(&c);
    });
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
                Some("Choose a browser or a cookies file")
            } else {
                None
            };
            check.set_sensitive(idle.is_none());
            if let Some(text) = idle {
                account.set_subtitle(text);
                return;
            }
            let login = c.youtube_browser();
            let from_file = login
                .as_ref()
                .is_some_and(|b| b.key == crate::online::COOKIES_FILE);
            let who = match login {
                Some(_) if from_file => "your cookies file".to_string(),
                Some(b) => b.name,
                None => "your browser".into(),
            };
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
                        if from_file {
                            "Not signed in · the cookies file’s login has run out: export a new one"
                                .to_string()
                        } else {
                            format!("Not signed in · open music.youtube.com in {who} and sign in")
                        }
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
        // "Let Raag Find Them" is there only when it can connect.
        c.ui().np.lyrics.restyle(&c);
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
        if filling.get() {
            return;
        }
        if let Some(b) = browsers.borrow().get(r.selected() as usize) {
            c.prefs.set_string("youtube-browser", &b.key);
            c.restart_youtube();
            st(true);
        }
    });
    let fill = Rc::new(fill);
    let cookies_shown = Rc::new(cookies_shown);
    let (c, st, fl, cs, row) = (
        ctx.clone(),
        status.clone(),
        fill.clone(),
        cookies_shown.clone(),
        cookies.clone(),
    );
    choose.connect_clicked(move |b| {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Cookies Files"));
        filter.add_pattern("*.txt");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let fd = gtk::FileDialog::builder()
            .title("Choose a Cookies File")
            .filters(&filters)
            .modal(true)
            .build();
        let win = b.root().and_downcast::<gtk::Window>();
        let (c, st, fl, cs, row) = (c.clone(), st.clone(), fl.clone(), cs.clone(), row.clone());
        fd.open(win.as_ref(), gio::Cancellable::NONE, move |res| {
            let Some(path) = res.ok().and_then(|f| f.path()) else {
                return;
            };
            glib::spawn_future_local(async move {
                let saved =
                    gio::spawn_blocking(move || crate::online::save_cookies_file(&path)).await;
                match saved {
                    Ok(Ok(_)) => {
                        c.prefs
                            .set_string("youtube-browser", crate::online::COOKIES_FILE);
                        fl();
                        cs();
                        c.restart_youtube();
                        st(true);
                    }
                    Ok(Err(e)) => row.set_subtitle(&glib::markup_escape_text(&e)),
                    Err(_) => {}
                }
            });
        });
    });
    let (c, st) = (ctx.clone(), status.clone());
    forget.connect_clicked(move |_| {
        crate::online::remove_cookies_file();
        if c.prefs.string("youtube-browser") == crate::online::COOKIES_FILE {
            c.prefs.set_string("youtube-browser", "");
        }
        fill();
        cookies_shown();
        c.restart_youtube();
        st(false);
    });
    page
}

/// Preferences → Online → YouTube Tools: let the user fetch a newer yt-dlp
/// when YouTube changes and no Raag update has arrived, and go back again.
fn tools_row(ctx: &Rc<Ctx>) -> adw::ActionRow {
    const WHAT: &str = "Update downloads yt-dlp from pypi.org and runs it";
    let row = adw::ActionRow::builder()
        .title("YouTube tools")
        .subtitle(WHAT)
        .build();
    let bundled = gtk::Button::builder()
        .label("Use Bundled")
        .tooltip_text("Go back to the version that came with Raag")
        .valign(gtk::Align::Center)
        .visible(false)
        .build();
    let update = gtk::Button::builder()
        .label("Update")
        .valign(gtk::Align::Center)
        .build();
    row.add_suffix(&bundled);
    row.add_suffix(&update);
    let cache = ctx
        .paths
        .covers
        .parent()
        .unwrap_or(&ctx.paths.covers)
        .to_path_buf();
    // Asking the helper which version it has doesn't connect to anything.
    let show: Rc<dyn Fn()> = {
        let (row, bundled, cache) = (row.clone(), bundled.clone(), cache.clone());
        Rc::new(move || {
            let (row, bundled, cache) = (row.clone(), bundled.clone(), cache.clone());
            glib::spawn_future_local(async move {
                let found = gio::spawn_blocking(move || crate::online::tools_version(&cache)).await;
                let Ok(Ok(tools)) = found else { return };
                let from = if tools.downloaded {
                    "downloaded"
                } else {
                    "came with Raag"
                };
                row.set_subtitle(&glib::markup_escape_text(&format!(
                    "Version {}, {from}. {WHAT}.",
                    tools.version
                )));
                bundled.set_visible(tools.downloaded);
            });
        })
    };
    show();
    let (c, sh) = (ctx.clone(), show.clone());
    update.connect_clicked(move |b| {
        // Said in Preferences while it's open (the window's toasts are
        // behind it).
        let dialog = b
            .ancestor(adw::Dialog::static_type())
            .and_downcast::<adw::Dialog>();
        let say = {
            let c = c.clone();
            move |text: &str| match dialog.as_ref().filter(|d| d.is_mapped()) {
                Some(d) => toast_in(&c, d, adw::Toast::new(&glib::markup_escape_text(text))),
                None => c.ui().toast(text),
            }
        };
        // Only while YouTube Music may connect.
        if c.ytm().is_none() {
            return say("Turn on YouTube Music and turn off Work Offline first");
        }
        b.set_sensitive(false);
        b.set_label("Updating…");
        let (c, sh, b, cache) = (c.clone(), sh.clone(), b.clone(), cache.clone());
        glib::spawn_future_local(async move {
            let done = gio::spawn_blocking(move || crate::online::update_tools(&cache)).await;
            b.set_sensitive(true);
            b.set_label("Update");
            let text = match done {
                Ok(Ok((version, true))) => {
                    // The helpers start again with the new one.
                    c.restart_youtube();
                    sh();
                    format!("Updated YouTube tools to {version}")
                }
                Ok(Ok((version, false))) => format!("YouTube tools {version} are up to date"),
                Ok(Err(e)) => {
                    crate::log::warn(&format!("cannot update yt-dlp: {e}"));
                    // Why, without the Python error's class name.
                    let why = e.split_once("Error: ").map_or(e.as_str(), |(_, why)| why);
                    let why: String = why.chars().take(100).collect();
                    format!("Couldn’t update the YouTube tools: {why}")
                }
                Err(_) => "Couldn’t update the YouTube tools".into(),
            };
            say(&text);
        });
    });
    let (c, sh) = (ctx.clone(), show);
    bundled.connect_clicked(move |_| {
        match crate::online::use_bundled_tools(&crate::online::tools_dir()) {
            Ok(()) => {
                c.restart_youtube();
                sh();
            }
            Err(e) => crate::log::warn(&format!("cannot go back to the bundled yt-dlp: {e}")),
        }
    });
    row
}

fn sidebar_page(ctx: &Rc<Ctx>) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .name("sidebar")
        .title("Sidebar")
        .build();
    let parts = adw::PreferencesGroup::builder()
        .title("Show in sidebar")
        .description("Hide or show the sidebar itself with F9.")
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

/// Main menu → Check for Updates: say that Raag is about to connect, and
/// only then ask GitHub (see `update`).
fn check_updates(ctx: &Rc<Ctx>) {
    use crate::update;
    let window = ctx.ui().window.clone();
    let kind = update::kind();
    if kind == update::Kind::Development {
        let alert = adw::AlertDialog::builder()
            .heading("Development Build")
            .body("This is a development build of Raag, so it isn’t updated this way.")
            .build();
        alert.add_response("ok", "OK");
        alert.present(Some(&window));
        return;
    }
    if ctx.offline() {
        ctx.ui().toast("Turn off Work Offline to check for updates");
        return;
    }
    let ask = adw::AlertDialog::builder()
        .heading("Check for Updates?")
        .body("Raag will connect to GitHub for a moment to look for a newer version. GitHub sees your internet address and that you asked; nothing about you or your music is sent. Nothing is downloaded or installed unless you then choose to.")
        .build();
    ask.add_responses(&[("cancel", "Cancel"), ("check", "Check")]);
    ask.set_response_appearance("check", adw::ResponseAppearance::Suggested);
    ask.set_default_response(Some("check"));
    ask.set_close_response("cancel");
    let c = ctx.clone();
    ask.connect_response(None, move |_, response| {
        if response != "check" {
            return;
        }
        let c = c.clone();
        glib::spawn_future_local(async move {
            c.ui().set_busy(Some("Checking for updates…".into()));
            let answer = gio::spawn_blocking(move || {
                let found = update::check(kind);
                let now = update::installed_now(kind);
                (found, now)
            })
            .await;
            c.ui().set_busy(None);
            let window = c.ui().window.clone();
            match answer {
                Ok((Ok(update::Found::Current(v)), _)) => {
                    let alert = adw::AlertDialog::builder()
                        .heading("Raag Is Up to Date")
                        .body(format!(
                            "You have Raag {}, which is the newest ({v}).",
                            env!("CARGO_PKG_VERSION")
                        ))
                        .build();
                    alert.add_response("ok", "OK");
                    alert.present(Some(&window));
                }
                Ok((Ok(update::Found::Newer(u)), now)) => update_dialog(&c, kind, &u, now),
                Ok((Err(e), _)) => {
                    crate::log::warn(&format!("update check failed: {e}"));
                    let alert = adw::AlertDialog::builder()
                        .heading("Couldn’t Check for Updates")
                        .body(format!("{e}. Check your connection and try again."))
                        .build();
                    alert.add_response("ok", "OK");
                    alert.present(Some(&window));
                }
                Err(_) => c.ui().toast("Couldn’t check for updates"),
            }
        });
    });
    ask.present(Some(&window));
}

/// A newer Raag: what's new, what it costs, how to get it.
fn update_dialog(
    ctx: &Rc<Ctx>,
    kind: crate::update::Kind,
    u: &crate::update::Update,
    now: Option<u64>,
) {
    use crate::update;
    let size = |b: u64| glib::format_size(b).to_string();
    let download = match u.download {
        Some(b) => format!("Download: {}", size(b)),
        None if kind == update::Kind::System => {
            "Download: your distribution provides it".to_string()
        }
        None => "Download: this release has no file for your kind of install".to_string(),
    };
    let disk = update::disk_change(now, u.installed, size);
    let can_install = u.file.is_some();
    let how = if can_install {
        "Download and Install fetches it from this project’s GitHub release, checks it against the release’s checksums, and updates this copy. Your library and settings are kept. Then reopen Raag to use it.".to_string()
    } else {
        update::how_to(kind, u)
    };
    let mut body = format!(
        "You have {}; {} is out.\n\n{download}\n{disk}\n\n{how}",
        env!("CARGO_PKG_VERSION"),
        u.version,
    );
    if kind == update::Kind::Source {
        body.push_str("\n\nBuilding needs a few GB of free space while it works.");
    }
    let alert = adw::AlertDialog::builder()
        .heading(format!("Raag {} Is Available", u.version))
        .body(body)
        .build();
    alert.add_response("close", "Close");
    alert.add_response("page", "Open Release Page");
    if can_install {
        alert.add_response("install", "Download and Install");
        alert.set_response_appearance("install", adw::ResponseAppearance::Suggested);
        alert.set_default_response(Some("install"));
    } else {
        alert.set_response_appearance("page", adw::ResponseAppearance::Suggested);
    }
    alert.set_close_response("close");
    let notes = gtk::Label::builder()
        .label(&u.notes)
        .wrap(true)
        .xalign(0.0)
        .selectable(true)
        .build();
    let sw = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(260)
        .child(&notes)
        .build();
    sw.update_property(&[gtk::accessible::Property::Label("What’s new")]);
    if !u.notes.is_empty() {
        alert.set_extra_child(Some(&sw));
    }
    let page = u.page.clone();
    let files = u.file.clone();
    let version = u.version.clone();
    let c = ctx.clone();
    alert.connect_response(None, move |_, response| match response {
        "page" => {
            gtk::UriLauncher::new(&page).launch(gtk::Window::NONE, gio::Cancellable::NONE, |_| {});
        }
        "install" => {
            if let Some(files) = files.clone() {
                install_update(&c, files, version.clone(), page.clone());
            }
        }
        _ => {}
    });
    alert.present(Some(&ctx.ui().window));
}

/// Download and Install: fetch, check and install the new ready-built Raag
/// off the main loop, then say how it went.
fn install_update(
    ctx: &Rc<Ctx>,
    files: crate::update::InstallFiles,
    version: String,
    page: String,
) {
    let c = ctx.clone();
    glib::spawn_future_local(async move {
        c.ui()
            .set_busy(Some(format!("Updating to Raag {version}…")));
        let work = glib::user_cache_dir().join("raag").join("update");
        let (f, v) = (files.clone(), version.clone());
        let done = gio::spawn_blocking(move || crate::update::install(&f, &v, &work)).await;
        c.ui().set_busy(None);
        let window = c.ui().window.clone();
        match done {
            Ok(Ok(())) => {
                let alert = adw::AlertDialog::builder()
                    .heading("Raag Is Updated")
                    .body(format!(
                        "Raag {version} is installed. Quit and open Raag again to use it; your library and settings are as you left them."
                    ))
                    .build();
                alert.add_responses(&[("later", "Later"), ("quit", "Quit Raag")]);
                alert.set_response_appearance("quit", adw::ResponseAppearance::Suggested);
                alert.set_close_response("later");
                let c2 = c.clone();
                alert.connect_response(None, move |_, r| {
                    if r == "quit" {
                        c2.app.quit();
                    }
                });
                alert.present(Some(&window));
            }
            other => {
                let why = match other {
                    Ok(Err(e)) => e,
                    _ => "something went wrong".to_string(),
                };
                crate::log::warn(&format!("update to {version} failed: {why}"));
                let alert = adw::AlertDialog::builder()
                    .heading("Couldn’t Update Raag")
                    .body(format!(
                        "Nothing was changed: {why}. You can try again, or download it yourself from the release page."
                    ))
                    .build();
                alert.add_responses(&[("close", "Close"), ("page", "Open Release Page")]);
                alert.set_close_response("close");
                alert.connect_response(None, move |_, r| {
                    if r == "page" {
                        gtk::UriLauncher::new(&page).launch(
                            gtk::Window::NONE,
                            gio::Cancellable::NONE,
                            |_| {},
                        );
                    }
                });
                alert.present(Some(&window));
            }
        }
    });
}

fn show_about(ctx: &Rc<Ctx>) -> adw::AboutDialog {
    // Name, developer, version, website, issues, licence and the
    // release notes come from the AppStream metainfo, so About and
    // Flathub always say the same.
    let about = adw::AboutDialog::from_appdata(
        &format!("{}/metainfo.xml", crate::config::RESOURCES),
        Some(env!("CARGO_PKG_VERSION")),
    );
    // The installed icon carries this build's ID (…Raag.Devel too);
    // a development build run from Cargo only has the normal one.
    let theme = gtk::IconTheme::for_display(&gtk::prelude::WidgetExt::display(&ctx.ui().window));
    let icon = if theme.has_icon(APP_ID) {
        APP_ID
    } else {
        crate::config::SCHEMA_ID
    };
    about.set_application_icon(icon);
    about.set_content_width(400);
    about.set_title("About Raag");
    about.set_developer_name("A Taara app");
    about.set_developers(&["Naveen"]);
    about.add_legal_section(
        "Lexend",
        Some("© 2019 The Lexend Project Authors"),
        gtk::License::Custom,
        Some(&glib::markup_escape_text(include_str!(
            "../../data/fonts/LICENSE-Lexend.txt"
        ))),
    );
    about.present(Some(&ctx.ui().window));
    // Its rows only exist once it's shown.
    support_row(&about);
    releases_page(&about);
    show_all_rows(&about);
    about
}

fn install_actions(ctx: &Rc<Ctx>) {
    let app = &ctx.app;
    let simple = |name: &str, f: Box<dyn Fn()>| {
        let a = gio::SimpleAction::new(name, None);
        a.connect_activate(move |_, _| f());
        app.add_action(&a);
    };
    // SelectionMode.
    let c = ctx.clone();
    simple("select", Box::new(move || c.ui().enter_selection(&c.app)));
    let c = ctx.clone();
    simple(
        "select-cancel",
        Box::new(move || c.ui().exit_selection(&c.app)),
    );
    let c = ctx.clone();
    simple(
        "select-all",
        Box::new(move || {
            // Typing: Ctrl+A selects the text, as always.
            if let Some(e) = gtk::prelude::GtkWindowExt::focus(&c.ui().window)
                .and_then(|f| f.dynamic_cast::<gtk::Editable>().ok())
            {
                e.select_region(0, -1);
                return;
            }
            let ui = c.ui();
            ui.enter_selection(&c.app);
            if let Some(sel) = ui.selecting.borrow().as_ref() {
                sel.select_all();
            }
        }),
    );
    let chosen_then = |name: &str, act: &'static str| {
        let c = ctx.clone();
        let a = gio::SimpleAction::new(name, None);
        a.connect_activate(move |_, _| {
            let ids = c.ui().chosen_songs();
            if ids.is_empty() {
                return;
            }
            c.ui().exit_selection(&c.app);
            c.app.activate_action(act, Some(&ids.to_variant()));
        });
        a.set_enabled(false);
        app.add_action(&a);
    };
    chosen_then("selection-play", "play-songs");
    chosen_then("selection-play-next", "play-next-songs");
    chosen_then("selection-queue", "queue-songs");
    if let Some(a) = app
        .lookup_action("select-cancel")
        .and_downcast::<gio::SimpleAction>()
    {
        a.set_enabled(false);
    }
    app.set_accels_for_action("app.select-cancel", &["Escape"]);
    app.set_accels_for_action("app.select-all", &["<Ctrl>a"]);

    // Playback shortcuts (design/raag/README.md).
    let c = ctx.clone();
    simple(
        "volume-up",
        Box::new(move || c.set_volume((c.player.volume() + 0.05).min(1.0))),
    );
    let c = ctx.clone();
    simple(
        "volume-down",
        Box::new(move || c.set_volume((c.player.volume() - 0.05).max(0.0))),
    );
    let c = ctx.clone();
    simple("jump-to-chorus", Box::new(move || c.jump_to_chorus()));
    let c = ctx.clone();
    simple("toggle-shuffle", Box::new(move || c.toggle_shuffle()));
    let c = ctx.clone();
    simple("cycle-repeat", Box::new(move || c.cycle_repeat()));
    let c = ctx.clone();
    simple(
        "toggle-queue",
        Box::new(move || {
            let ui = c.ui();
            if ui.np_open() && ui.np.tab().as_deref() == Some("queue") {
                ui.close_np();
            } else {
                ui.open_np(Some("queue"));
            }
        }),
    );
    // Ctrl+1… : the sidebar's sections, in order.
    let section = gio::SimpleAction::new("section", Some(glib::VariantTy::STRING));
    let c = ctx.clone();
    section.connect_activate(move |_, p| {
        if let Some(key) = p.and_then(|v| v.get::<String>()) {
            c.ui().go_root(&c, &key);
        }
    });
    app.add_action(&section);
    for (i, key) in ["home", "mixes", "all", "albums", "artists", "favs"]
        .iter()
        .enumerate()
    {
        app.set_accels_for_action(
            &format!("app.section::{key}"),
            &[&format!("<Ctrl>{}", i + 1)],
        );
    }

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
    let c = ctx.clone();
    simple("search", Box::new(move || c.ui().toggle_search()));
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
        "preferences-online",
        Box::new(move || preferences(&c, "online").present(Some(&c.ui().window))),
    );
    let c = ctx.clone();
    simple(
        "customize-sidebar",
        Box::new(move || preferences(&c, "sidebar").present(Some(&c.ui().window))),
    );
    let c = ctx.clone();
    simple(
        "library",
        Box::new(move || c.ui().orbit_to(&c, super::orbit::Place::Library)),
    );
    let c = ctx.clone();
    simple(
        "toggle-sidebar",
        Box::new(move || c.ui().toggle_sidebar(&c)),
    );
    let c = ctx.clone();
    simple("check-updates", Box::new(move || check_updates(&c)));
    let c = ctx.clone();
    simple(
        "about",
        Box::new(move || {
            show_about(&c);
        }),
    );
    // The release notes, as About has them.
    let c = ctx.clone();
    simple(
        "whats-new",
        Box::new(move || {
            let about = show_about(&c);
            glib::idle_add_local_once(move || {
                // As a click would: the list runs the row's action.
                if let Some(row) = find_row(about.upcast_ref(), "What’s New") {
                    gtk::prelude::WidgetExt::activate(&row);
                }
            });
        }),
    );
    let c = ctx.clone();
    simple(
        "donate",
        Box::new(move || {
            gtk::UriLauncher::new(crate::config::DONATE_URL).launch(
                Some(&c.ui().window),
                gio::Cancellable::NONE,
                |_| {},
            );
        }),
    );
    let c = ctx.clone();
    simple(
        "undo",
        Box::new(move || {
            // While typing, it's the text's own undo.
            let typing = gtk::prelude::GtkWindowExt::focus(&c.ui().window)
                .filter(|f| f.is::<gtk::Editable>());
            match typing {
                Some(field) => {
                    let _ = field.activate_action("text.undo", None);
                }
                None => c.ui().undo(),
            }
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
            tidy_shortcuts(&dialog);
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
            let title = c.lib.borrow().get(id).map(|t| t.title.clone());
            if let Some(title) = title {
                c.play_next(&[id], &format!("“{title}”"));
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
                "New playlist",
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
            name_dialog(&c, "Rename Playlist", &p.name, "Done", move |name| {
                c2.rename_playlist(id, &name)
            });
        }),
    );
    let c = ctx.clone();
    with_id("playlist-delete", Box::new(move |id| c.delete_playlist(id)));
    let c = ctx.clone();
    with_id("playlist-export", Box::new(move |id| c.export_playlist(id)));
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

    // Song and album menus (ui::menus): lists of song ids.
    let with_ids = |name: &str, f: Box<dyn Fn(Vec<i64>)>| {
        let a = gio::SimpleAction::new(name, Some(glib::VariantTy::new("ax").expect("valid type")));
        a.connect_activate(move |_, p| {
            if let Some(ids) = p.and_then(|v| v.get::<Vec<i64>>())
                && !ids.is_empty()
            {
                f(ids);
            }
        });
        app.add_action(&a);
    };
    let fav = gio::SimpleAction::new("favourite", Some(glib::VariantTy::INT64));
    let c = ctx.clone();
    fav.connect_activate(move |_, p| {
        if let Some(id) = p.and_then(|v| v.get::<i64>()) {
            c.toggle_fav(id);
        }
    });
    app.add_action(&fav);
    let c = ctx.clone();
    with_ids("play-songs", Box::new(move |ids| c.play_ids(ids, 0, "")));
    // Edit Details…: the TagEditor for these songs.
    let c = ctx.clone();
    with_ids(
        "edit-details",
        Box::new(move |ids| super::tageditor::open(&c, &ids)),
    );
    let c = ctx.clone();
    with_ids(
        "shuffle-songs",
        Box::new(move |ids| c.shuffle_ids(&ids, "")),
    );
    let c = ctx.clone();
    with_ids(
        "play-next-songs",
        Box::new(move |ids| {
            let what = match ids.as_slice() {
                [one] => c
                    .lib
                    .borrow()
                    .get(*one)
                    .map(|t| format!("“{}”", t.title))
                    .unwrap_or_default(),
                many => plural(many.len(), "song"),
            };
            c.play_next(&ids, &what);
        }),
    );
    let c = ctx.clone();
    with_ids(
        "queue-songs",
        Box::new(move |ids| {
            let what = match ids.as_slice() {
                [one] => c
                    .lib
                    .borrow()
                    .get(*one)
                    .map(|t| format!("“{}”", t.title))
                    .unwrap_or_default(),
                many => plural(many.len(), "song"),
            };
            c.add_to_queue(&ids, &what);
        }),
    );
    let c = ctx.clone();
    with_ids(
        "playlist-new-songs",
        Box::new(move |ids| {
            c.ui().exit_selection(&c.app);
            let n = c.playlists.borrow().len() + 1;
            let c2 = c.clone();
            name_dialog(
                &c,
                "New playlist",
                &format!("Playlist {n}"),
                "Create",
                move |name| {
                    c2.create_playlist(&name, &ids);
                },
            );
        }),
    );
    let list_and_ids = |name: &str, f: Box<dyn Fn(i64, Vec<i64>)>| {
        let a = gio::SimpleAction::new(
            name,
            Some(glib::VariantTy::new("(xax)").expect("valid type")),
        );
        a.connect_activate(move |_, p| {
            if let Some((list, ids)) = p.and_then(|v| v.get::<(i64, Vec<i64>)>()) {
                f(list, ids);
            }
        });
        app.add_action(&a);
    };
    let c = ctx.clone();
    list_and_ids(
        "playlist-add-songs",
        Box::new(move |list, ids| {
            c.ui().exit_selection(&c.app);
            c.add_to_playlist(list, &ids);
        }),
    );
    let c = ctx.clone();
    list_and_ids(
        "playlist-remove-songs",
        Box::new(move |list, ids| c.remove_songs_from_playlist(list, &ids)),
    );
    // Remove from Queue: (its place, the song).
    let pair = glib::VariantTy::new("(xx)").expect("type");
    let remove = gio::SimpleAction::new("queue-remove", Some(pair));
    let c = ctx.clone();
    remove.connect_activate(move |_, p| {
        if let Some((at, id)) = p.and_then(|v| v.get::<(i64, i64)>()) {
            c.remove_from_queue(at.max(0) as usize, id);
        }
    });
    app.add_action(&remove);
    // Shuffle and Repeat, checkable in the player's menu on phones.
    let shuffle = gio::SimpleAction::new_stateful("shuffle", None, &false.to_variant());
    let c = ctx.clone();
    shuffle.connect_activate(move |_, _| c.toggle_shuffle());
    app.add_action(&shuffle);
    let repeat = gio::SimpleAction::new_stateful(
        "repeat",
        Some(glib::VariantTy::STRING),
        &"off".to_variant(),
    );
    let c = ctx.clone();
    repeat.connect_activate(move |_, p| {
        c.set_repeat(match p.and_then(|v| v.str()) {
            Some("all") => crate::player::Repeat::All,
            Some("one") => crate::player::Repeat::One,
            _ => crate::player::Repeat::Off,
        })
    });
    app.add_action(&repeat);
    set_mode_actions(ctx);
    let album = gio::SimpleAction::new("album", Some(glib::VariantTy::STRING));
    let c = ctx.clone();
    album.connect_activate(move |_, p| {
        if let Some(key) = p.and_then(|v| v.get::<String>()) {
            c.ui().show_album(&c, &key);
        }
    });
    app.add_action(&album);
    // Open Containing Folder: the file manager, through the portal, with
    // the song selected.
    let folder = gio::SimpleAction::new("open-folder", Some(glib::VariantTy::STRING));
    let c = ctx.clone();
    folder.connect_activate(move |_, p| {
        let Some(path) = p.and_then(|v| v.get::<String>()) else {
            return;
        };
        let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(&path)));
        let c2 = c.clone();
        launcher.open_containing_folder(Some(&c.ui().window), gio::Cancellable::NONE, move |r| {
            if let Err(e) = r {
                c2.ui()
                    .toast(&format!("Couldn’t open the folder: {}", e.message()));
            }
        });
    });
    app.add_action(&folder);

    let artist = gio::SimpleAction::new("artist", Some(glib::VariantTy::STRING));
    let c = ctx.clone();
    artist.connect_activate(move |_, p| {
        if let Some(name) = p.and_then(|v| v.get::<String>()) {
            c.ui().show_artist(&c, &name);
        }
    });
    app.add_action(&artist);

    let merge = gio::SimpleAction::new("merge-artist", Some(glib::VariantTy::STRING));
    let c = ctx.clone();
    merge.connect_activate(move |_, p| {
        if let Some(name) = p.and_then(|v| v.get::<String>()) {
            super::merge::open(&c, &name);
        }
    });
    app.add_action(&merge);

    let photo = gio::SimpleAction::new("artist-photo", Some(glib::VariantTy::STRING));
    let c = ctx.clone();
    photo.connect_activate(move |_, p| {
        if let Some(name) = p.and_then(|v| v.get::<String>()) {
            super::covers::choose(&c, &name);
        }
    });
    app.add_action(&photo);

    let smart = gio::SimpleAction::new("smart-merge", None);
    let c = ctx.clone();
    smart.connect_activate(move |_, _| {
        super::merge::smart(&c);
    });
    app.add_action(&smart);

    app.set_accels_for_action("app.play-pause", &["<Ctrl>space"]);
    app.set_accels_for_action("app.next", &["<Ctrl>Right"]);
    app.set_accels_for_action("app.previous", &["<Ctrl>Left"]);
    app.set_accels_for_action("app.search", &["<Ctrl>f"]);
    app.set_accels_for_action("app.rescan", &["F5"]);
    app.set_accels_for_action("app.cycle-repeat", &["<Ctrl>r"]);
    app.set_accels_for_action("app.jump-to-chorus", &["<Ctrl>j"]);
    app.set_accels_for_action("app.toggle-shuffle", &["<Ctrl>s"]);
    app.set_accels_for_action("app.volume-up", &["<Ctrl>Up"]);
    app.set_accels_for_action("app.volume-down", &["<Ctrl>Down"]);
    app.set_accels_for_action("app.toggle-queue", &["<Ctrl>l"]);
    app.set_accels_for_action("app.playlist-new(int64 -1)", &["<Ctrl><Shift>n"]);
    app.set_accels_for_action("app.toggle-now-playing", &["<Ctrl>p"]);
    app.set_accels_for_action("app.preferences", &["<Ctrl>comma"]);
    app.set_accels_for_action("app.undo", &["<Ctrl>z"]);
    app.set_accels_for_action("app.quit", &["<Ctrl>q"]);
    app.set_accels_for_action("app.shortcuts", &["<Ctrl>question"]);
    app.set_accels_for_action("window.close", &["<Ctrl>w"]);
    app.set_accels_for_action("app.toggle-sidebar", &["F9"]);
}
