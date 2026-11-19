//! Sidebar: app name and menu, library sections with counts, pinned albums
//! and artists, mixes as playlists, and where it's playing / scan status at
//! the bottom. Sections can be hidden, it can shrink to an icon rail, and it
//! collapses away entirely.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use super::common::{CoverThumb, label};
use super::icons::icon;
use super::widgets::{eq, mosaic, set_eq_running};
use crate::app::Ctx;

pub const SECTIONS: [(&str, &str, &str); 5] = [
    ("home", "Home", "home"),
    ("albums", "Albums", "album"),
    ("artists", "Artists", "artist"),
    ("songs", "Songs", "song"),
    ("favs", "Favourites", "heart"),
];

/// Parts of the sidebar that can be switched off: (key, title).
pub const PARTS: [(&str, &str); 9] = [
    ("albums", "Albums"),
    ("artists", "Artists"),
    ("songs", "Songs"),
    ("favs", "Favourites"),
    ("pins", "Pinned"),
    ("own", "Your Playlists"),
    ("playlists", "Made for You"),
    ("youtube", "YouTube Music"),
    ("counts", "Song Counts"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Width {
    Rail,
    Regular,
    Wide,
}

impl Width {
    pub const ALL: [Width; 3] = [Width::Rail, Width::Regular, Width::Wide];
    pub const CHOICE: super::lyrics::Choice<3> =
        ("sidebar.width", ["Icons", "Regular", "Wide"], "Regular");

    pub fn name(self) -> &'static str {
        match self {
            Width::Rail => "Icons",
            Width::Regular => "Regular",
            Width::Wide => "Wide",
        }
    }

    pub fn px(self) -> f64 {
        match self {
            Width::Rail => 76.0,
            Width::Regular => 260.0,
            Width::Wide => 320.0,
        }
    }

    pub fn get(ctx: &Ctx) -> Width {
        let (key, options, default) = Self::CHOICE;
        let v = ctx.choice(key, &options, default);
        Width::ALL
            .into_iter()
            .find(|w| w.name() == v)
            .unwrap_or(Width::Regular)
    }
}

pub fn shows(ctx: &Ctx, part: &str) -> bool {
    ctx.pref_bool(&format!("sidebar.{part}"))
}

/// An album or artist pinned to the sidebar.
#[derive(Clone, PartialEq, Eq)]
pub struct Pin {
    pub kind: String,
    pub key: String,
    pub title: String,
}

pub fn pins(ctx: &Ctx) -> Vec<Pin> {
    ctx.prefs
        .pins()
        .into_iter()
        .map(|(kind, key, title)| Pin { kind, key, title })
        .collect()
}

pub fn is_pinned(ctx: &Ctx, kind: &str, key: &str) -> bool {
    pins(ctx).iter().any(|p| p.kind == kind && p.key == key)
}

/// Pin or unpin; returns whether it's pinned now.
pub fn toggle_pin(ctx: &Rc<Ctx>, pin: Pin) -> bool {
    let mut all = pins(ctx);
    let was = all
        .iter()
        .position(|p| p.kind == pin.kind && p.key == pin.key);
    match was {
        Some(i) => {
            all.remove(i);
        }
        None => all.push(pin),
    }
    let list: Vec<_> = all
        .iter()
        .map(|p| (p.kind.clone(), p.key.clone(), p.title.clone()))
        .collect();
    ctx.prefs.set_pins(&list);
    ctx.ui().sidebar.refresh_pins(ctx);
    was.is_none()
}

pub fn app_icon(size: i32) -> gtk::Image {
    // A pre-rendered PNG: GTK loads SVG through a sandboxed helper process,
    // which cost 76 ms of startup for a 22 px icon.
    let bytes = glib::Bytes::from_static(include_bytes!("../../data/raag-icon-128.png"));
    let img = gtk::Image::builder().pixel_size(size).build();
    if let Ok(tex) = gdk::Texture::from_bytes(&bytes) {
        img.set_paintable(Some(&tex));
    }
    img
}

/// The primary menu, from data/ui/menus.blp.
pub fn main_menu() -> gio::MenuModel {
    gtk::Builder::from_resource(&format!("{}/ui/menus.ui", crate::config::RESOURCES))
        .object("primary_menu")
        .expect("primary_menu in menus.ui")
}

pub struct Sidebar {
    pub root: adw::ToolbarView,
    /// New Playlist, in the sidebar's header.
    menu: gtk::Button,
    brand: gtk::Box,
    nav: gtk::ListBox,
    nav_rows: RefCell<HashMap<&'static str, gtk::ListBoxRow>>,
    pins: gtk::ListBox,
    pin_head: gtk::Label,
    pin_list: RefCell<Vec<Pin>>,
    /// Playlists you made.
    own: gtk::ListBox,
    own_head: gtk::Box,
    own_ids: RefCell<Vec<i64>>,
    /// Mixes made for you.
    playlists: gtk::ListBox,
    pl_head: gtk::Label,
    youtube: gtk::ListBox,
    yt_head: gtk::Label,
    yt_ids: RefCell<Vec<String>>,
    has_youtube: Cell<bool>,
    dl_label: gtk::Label,
    dl_bar: gtk::ProgressBar,
    task_label: gtk::Label,
    task_bar: gtk::ProgressBar,
    scanning: Cell<bool>,
    downloading: Cell<bool>,
    tasking: Cell<bool>,
    counts: RefCell<HashMap<&'static str, gtk::Label>>,
    counts_on: Cell<bool>,
    footer: gtk::Stack,
    scan_bar: gtk::ProgressBar,
    out_icon: gtk::Image,
    out_name: gtk::Label,
    mix_ids: RefCell<Vec<String>>,
    /// Rows, so the icon rail can drop their text.
    rows: RefCell<Vec<glib::WeakRef<gtk::Box>>>,
    rail: Cell<bool>,
}

impl Sidebar {
    pub fn new(ctx: &Rc<Ctx>) -> Rc<Self> {
        let header = adw::HeaderBar::builder()
            .show_end_title_buttons(false)
            .show_start_title_buttons(false)
            .build();
        let brand = gtk::Box::builder().spacing(10).margin_start(10).build();
        brand.append(&app_icon(22));
        brand.append(&label("Raag", &["brand"]));
        header.pack_start(&brand);
        header.set_title_widget(Some(&gtk::Box::new(gtk::Orientation::Horizontal, 0)));
        // The sidebar's header holds only the app's name and "New Playlist";
        // the menu and search live in the content header (Taara layout).
        let menu = gtk::Button::builder()
            .child(&icon("plus", 16))
            .css_classes(["flat"])
            .tooltip_text("New Playlist")
            .action_name("app.playlist-new")
            .action_target(&(-1i64).to_variant())
            .build();
        header.pack_end(&menu);

        let nav = gtk::ListBox::builder()
            .css_classes(["navigation-sidebar"])
            .build();
        let pins = gtk::ListBox::builder()
            .css_classes(["navigation-sidebar"])
            .build();
        let pin_head = label("Pinned", &["sidebar-heading", "dim-label"]);
        let playlists = gtk::ListBox::builder()
            .css_classes(["navigation-sidebar"])
            .build();
        let pl_head = label("Made for You", &["sidebar-heading", "dim-label"]);
        let own = gtk::ListBox::builder()
            .css_classes(["navigation-sidebar"])
            .build();
        let own_head = gtk::Box::builder()
            .css_classes(["sidebar-heading-row"])
            .build();
        let own_label = label("Your Playlists", &["sidebar-heading", "dim-label"]);
        own_label.set_hexpand(true);
        own_head.append(&own_label);
        let youtube = gtk::ListBox::builder()
            .css_classes(["navigation-sidebar"])
            .visible(false)
            .build();
        let yt_head = label("YouTube Music", &["sidebar-heading", "dim-label"]);
        yt_head.set_visible(false);

        let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
        for w in [
            nav.upcast_ref::<gtk::Widget>(),
            pin_head.upcast_ref(),
            pins.upcast_ref(),
            own_head.upcast_ref(),
            own.upcast_ref(),
            pl_head.upcast_ref(),
            playlists.upcast_ref(),
            yt_head.upcast_ref(),
            youtube.upcast_ref(),
        ] {
            col.append(w);
        }
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&col)
            .build();

        // Footer: scanning / download progress, or where Raag is playing
        // (click for the Audio Output panel).
        let scan_bar = gtk::ProgressBar::builder()
            .css_classes(["thin-progress"])
            .build();
        let scanning = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(9)
            .build();
        let srow = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        srow.append(&adw::Spinner::new());
        let scan_label = label("", &["caption-13", "heading"]);
        srow.append(&scan_label);
        scanning.append(&srow);
        scanning.append(&scan_bar);
        let out_box = gtk::Box::builder().spacing(12).build();
        // Not hexpand: the centred icon inside would otherwise stretch it.
        let disc = gtk::Box::builder()
            .css_classes(["output-icon", "small"])
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Start)
            .hexpand(false)
            .width_request(36)
            .height_request(36)
            .build();
        let out_icon = icon("speaker", 16);
        out_icon.set_hexpand(true);
        out_icon.set_halign(gtk::Align::Center);
        disc.append(&out_icon);
        out_box.append(&disc);
        let otext = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .hexpand(true)
            .build();
        otext.append(&label("PLAYING ON", &["playing-on"]));
        let out_name = label("This computer", &["heading", "caption-13"]);
        out_name.set_max_width_chars(1);
        otext.append(&out_name);
        out_box.append(&otext);
        let info = gtk::Button::builder()
            .child(&out_box)
            .css_classes(["flat", "playing-on-btn"])
            .tooltip_text("Audio output")
            .build();
        let c = ctx.clone();
        info.connect_clicked(move |b| {
            super::output::show(&c, b);
        });
        let footer = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .css_classes(["sidebar-footer"])
            .build();
        footer.add_named(&info, Some("info"));
        footer.add_named(&scanning, Some("scan"));
        let progress_page = |ic: &str| {
            let text = label("", &["caption-13", "heading"]);
            let bar = gtk::ProgressBar::builder()
                .css_classes(["thin-progress"])
                .build();
            let page = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(9)
                .build();
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            row.append(&icon(ic, 16));
            row.append(&text);
            page.append(&row);
            page.append(&bar);
            (page, text, bar)
        };
        let (dl, dl_label, dl_bar) = progress_page("download");
        footer.add_named(&dl, Some("dl"));
        let (task, task_label, task_bar) = progress_page("cycle");
        footer.add_named(&task, Some("task"));
        scan_label.set_label(&format!("Scanning {}…", ctx.music_root_label()));

        let tv = adw::ToolbarView::builder().content(&scroller).build();
        tv.add_css_class("cad-sidebar");
        tv.add_top_bar(&header);
        tv.add_bottom_bar(&footer);

        let sb = Rc::new(Sidebar {
            root: tv,
            menu,
            brand,
            nav,
            nav_rows: RefCell::default(),
            pins,
            pin_head,
            pin_list: RefCell::default(),
            own,
            own_head,
            own_ids: RefCell::default(),
            playlists,
            pl_head,
            counts: RefCell::default(),
            counts_on: Cell::new(true),
            footer,
            scan_bar,
            out_icon,
            out_name,
            mix_ids: RefCell::default(),
            youtube,
            yt_head,
            yt_ids: RefCell::default(),
            has_youtube: Cell::new(false),
            dl_label,
            dl_bar,
            task_label,
            task_bar,
            scanning: Cell::new(false),
            downloading: Cell::new(false),
            tasking: Cell::new(false),
            rows: RefCell::default(),
            rail: Cell::new(false),
        });
        // Fixed rows, built once the struct exists so they follow the rail.
        for (key, name, ic) in SECTIONS {
            let count = (key != "home").then(|| label("", &["dim-label", "numeric", "caption-13"]));
            let row = sb.row(icon(ic, 16).upcast(), name, count.as_ref());
            row.set_widget_name(key);
            sb.nav.append(&row);
            sb.nav_rows.borrow_mut().insert(key, row);
            if let Some(n) = count {
                sb.counts.borrow_mut().insert(key, n);
            }
        }

        let (c, s) = (ctx.clone(), Rc::downgrade(&sb));
        sb.youtube.connect_row_activated(move |_, row| {
            let Some(s) = s.upgrade() else { return };
            s.unselect_except(&s.youtube);
            let id = s.yt_ids.borrow().get(row.index().max(0) as usize).cloned();
            if let Some(id) = id {
                c.ui().show_online_playlist(&c, &id, true);
            }
        });
        let (c, s) = (ctx.clone(), Rc::downgrade(&sb));
        sb.nav.connect_row_activated(move |_, row| {
            if let Some(s) = s.upgrade() {
                s.unselect_except(&s.nav);
            }
            c.ui().go_root(&c, row.widget_name().as_str());
        });
        let (c, s) = (ctx.clone(), Rc::downgrade(&sb));
        sb.playlists.connect_row_activated(move |_, row| {
            let Some(s) = s.upgrade() else { return };
            s.unselect_except(&s.playlists);
            let id = s.mix_ids.borrow().get(row.index().max(0) as usize).cloned();
            if let Some(id) = id {
                c.ui().show_mix_root(&c, &id);
            }
        });
        let (c, s) = (ctx.clone(), Rc::downgrade(&sb));
        sb.pins.connect_row_activated(move |_, row| {
            let Some(s) = s.upgrade() else { return };
            s.unselect_except(&s.pins);
            let pin = s
                .pin_list
                .borrow()
                .get(row.index().max(0) as usize)
                .cloned();
            if let Some(pin) = pin {
                c.ui().show_pin(&c, &pin);
            }
        });
        let (c, s) = (ctx.clone(), Rc::downgrade(&sb));
        sb.own.connect_row_activated(move |_, row| {
            let Some(s) = s.upgrade() else { return };
            s.unselect_except(&s.own);
            let id = s.own_ids.borrow().get(row.index().max(0) as usize).copied();
            if let Some(id) = id {
                c.ui().show_playlist(&c, id, true);
            }
        });
        sb.refresh_pins(ctx);
        sb
    }

    /// A sidebar row: icon or art, a name, maybe a count.
    fn row(&self, art: gtk::Widget, text: &str, count: Option<&gtk::Label>) -> gtk::ListBoxRow {
        let b = gtk::Box::builder().spacing(12).build();
        b.append(&art);
        let l = label(text, &[]);
        l.set_hexpand(true);
        l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        b.append(&l);
        if let Some(n) = count {
            b.append(n);
        }
        self.rows.borrow_mut().push(b.downgrade());
        let row = gtk::ListBoxRow::builder()
            .child(&b)
            .tooltip_text(text)
            .build();
        self.apply_rail_to(&b);
        row
    }

    /// In the rail only the icon or art shows, centred.
    fn apply_rail_to(&self, b: &gtk::Box) {
        let rail = self.rail.get();
        b.set_halign(if rail {
            gtk::Align::Center
        } else {
            gtk::Align::Fill
        });
        let mut child = b.first_child().and_then(|c| c.next_sibling());
        while let Some(c) = child {
            if c.is::<gtk::Label>() {
                c.set_visible(!rail && (self.counts_on.get() || !c.has_css_class("numeric")));
            }
            child = c.next_sibling();
        }
    }

    fn unselect_except(&self, keep: &gtk::ListBox) {
        for l in [
            &self.nav,
            &self.pins,
            &self.own,
            &self.playlists,
            &self.youtube,
        ] {
            if l != keep {
                l.unselect_all();
            }
        }
    }

    /// Apply the "Customize Sidebar" choices. Returns the width to use.
    pub fn apply_prefs(&self, ctx: &Ctx) -> Width {
        let width = Width::get(ctx);
        let rail = width == Width::Rail;
        self.rail.set(rail);
        for (key, row) in self.nav_rows.borrow().iter() {
            row.set_visible(*key == "home" || shows(ctx, key));
        }
        self.counts_on.set(shows(ctx, "counts"));
        self.rows.borrow_mut().retain(|w| w.upgrade().is_some());
        for b in self.rows.borrow().iter().filter_map(|w| w.upgrade()) {
            self.apply_rail_to(&b);
        }
        self.brand.set_visible(!rail);
        self.menu.set_visible(!rail);
        self.root.set_reveal_bottom_bars(!rail);
        self.update_sections(ctx);
        width
    }

    fn update_sections(&self, ctx: &Ctx) {
        let rail = self.rail.get();
        let pins = shows(ctx, "pins") && !self.pin_list.borrow().is_empty();
        self.pins.set_visible(pins);
        self.pin_head.set_visible(pins && !rail);
        let own = shows(ctx, "own");
        self.own_head.set_visible(own && !rail);
        self.own
            .set_visible(own && !self.own_ids.borrow().is_empty());
        let pl = shows(ctx, "playlists");
        self.playlists.set_visible(pl);
        self.pl_head.set_visible(pl && !rail);
        let yt = shows(ctx, "youtube") && self.has_youtube.get();
        self.youtube.set_visible(yt);
        self.yt_head.set_visible(yt && !rail);
    }

    pub fn refresh(&self, ctx: &Rc<Ctx>) {
        let lib = ctx.lib.borrow();
        let n_songs = lib.visible().count();
        let set = |k: &str, n: usize| {
            if let Some(l) = self.counts.borrow().get(k) {
                l.set_label(&n.to_string());
            }
        };
        set("albums", lib.albums.len());
        set("artists", lib.artists.len());
        set("songs", n_songs);
        drop(lib);
        set("favs", ctx.fav_ids().len());

        self.playlists.remove_all();
        let mixes = ctx.mixes.borrow().clone();
        *self.mix_ids.borrow_mut() = mixes.iter().map(|m| m.id.clone()).collect();
        for m in &mixes {
            let row = self.row(
                mosaic(ctx, &m.tracks, 28, &["tiny"]).upcast(),
                &m.name,
                None,
            );
            let b = row.child().and_downcast::<gtk::Box>().expect("row box");
            let e = eq();
            e.add_css_class("accent-eq");
            e.add_css_class("small");
            b.append(&e);
            let (c, name) = (ctx.clone(), m.name.clone());
            ctx.watch_now(&row, move |_, cur, playing| {
                let live = cur.is_some() && *c.source.borrow() == name;
                e.set_visible(live);
                set_eq_running(&e, playing && live);
            });
            self.playlists.append(&row);
        }
        self.refresh_pins(ctx);
    }

    pub fn refresh_pins(&self, ctx: &Rc<Ctx>) {
        self.pins.remove_all();
        let all = pins(ctx);
        let lib = ctx.lib.borrow();
        let mut shown = Vec::new();
        for p in all {
            let (first, round) = match p.kind.as_str() {
                "album" => (
                    lib.album(&p.key).and_then(|a| a.tracks.first().copied()),
                    false,
                ),
                "artist" => (
                    lib.artist(&p.key).and_then(|a| a.tracks.first().copied()),
                    true,
                ),
                _ => continue,
            };
            // Gone from the library (deleted or renamed): leave it out quietly.
            let Some(t) = first.and_then(|id| lib.get(id)) else {
                continue;
            };
            let art = CoverThumb::new(28);
            art.frame
                .add_css_class(if round { "round" } else { "tiny" });
            art.load(ctx, t);
            let row = self.row(art.frame.upcast(), &p.title, None);
            // Right-click to unpin.
            let click = gtk::GestureClick::builder().button(3).build();
            let (c, pin) = (ctx.clone(), p.clone());
            click.connect_pressed(move |g, _, x, y| {
                let Some(w) = g.widget() else { return };
                let menu = gio::Menu::new();
                menu.append(Some("Unpin from Sidebar"), Some("pin.unpin"));
                let pop = gtk::PopoverMenu::from_model(Some(&menu));
                pop.set_parent(&w);
                pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                let group = gio::SimpleActionGroup::new();
                let a = gio::SimpleAction::new("unpin", None);
                let (c, pin) = (c.clone(), pin.clone());
                a.connect_activate(move |_, _| {
                    toggle_pin(&c, pin.clone());
                });
                group.add_action(&a);
                w.insert_action_group("pin", Some(&group));
                pop.connect_closed(|p| {
                    let p = p.clone();
                    glib::idle_add_local_once(move || p.unparent());
                });
                pop.popup();
            });
            row.add_controller(click);
            self.pins.append(&row);
            shown.push(p);
        }
        *self.pin_list.borrow_mut() = shown;
        drop(lib);
        self.update_sections(ctx);
    }

    /// "Your Playlists": each with its covers; right-click to rename or delete.
    pub fn refresh_playlists(&self, ctx: &Rc<Ctx>) {
        self.own.remove_all();
        let lists = ctx.playlists.borrow().clone();
        *self.own_ids.borrow_mut() = lists.iter().map(|p| p.id).collect();
        for p in &lists {
            let ids = ctx.playlist_ids(p);
            let art: gtk::Widget = if ids.is_empty() {
                crate::ui::widgets::record_art(28)
            } else {
                mosaic(ctx, &ids, 28, &["tiny"]).upcast()
            };
            let row = self.row(art, &p.name, None);
            let menu = gio::Menu::new();
            let item = |label: &str, action: &str| {
                let i = gio::MenuItem::new(Some(label), None);
                i.set_action_and_target_value(Some(action), Some(&p.id.to_variant()));
                i
            };
            menu.append_item(&item("Rename…", "app.playlist-rename"));
            menu.append_item(&item("Delete", "app.playlist-delete"));
            let click = gtk::GestureClick::builder().button(3).build();
            click.connect_pressed(move |g, _, x, y| {
                let Some(w) = g.widget() else { return };
                let pop = gtk::PopoverMenu::from_model(Some(&menu));
                pop.set_parent(&w);
                pop.set_has_arrow(false);
                pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                pop.connect_closed(|p| {
                    let p = p.clone();
                    glib::idle_add_local_once(move || p.unparent());
                });
                pop.popup();
            });
            row.add_controller(click);
            self.own.append(&row);
        }
        self.update_sections(ctx);
    }

    pub fn select_playlist(&self, id: i64) {
        self.unselect_except(&self.own);
        let idx = self.own_ids.borrow().iter().position(|p| *p == id);
        match idx.and_then(|i| self.own.row_at_index(i as i32)) {
            Some(row) => self.own.select_row(Some(&row)),
            None => self.own.unselect_all(),
        }
    }

    pub fn select_root(&self, key: &str) {
        self.unselect_except(&self.nav);
        match self.nav_rows.borrow().get(key) {
            Some(row) => self.nav.select_row(Some(row)),
            None => self.nav.unselect_all(),
        }
    }

    pub fn select_mix(&self, id: &str) {
        self.unselect_except(&self.playlists);
        let idx = self.mix_ids.borrow().iter().position(|m| m == id);
        match idx.and_then(|i| self.playlists.row_at_index(i as i32)) {
            Some(row) => self.playlists.select_row(Some(&row)),
            None => self.playlists.unselect_all(),
        }
    }

    pub fn select_pin(&self, pin: &Pin) {
        self.unselect_except(&self.pins);
        let idx = self.pin_list.borrow().iter().position(|p| p == pin);
        match idx.and_then(|i| self.pins.row_at_index(i as i32)) {
            Some(row) => self.pins.select_row(Some(&row)),
            None => self.pins.unselect_all(),
        }
    }

    pub fn set_scanning(&self, progress: Option<f64>) {
        self.scanning.set(progress.is_some());
        if let Some(f) = progress {
            self.scan_bar.set_fraction(f);
        }
        self.update_footer();
    }

    /// Download status: ("Downloading 3 of 12 · Title", fraction).
    pub fn set_download(&self, status: Option<(String, f64)>) {
        self.downloading.set(status.is_some());
        if let Some((text, f)) = status {
            self.dl_label.set_label(&text);
            self.dl_bar.set_fraction(f);
        }
        self.update_footer();
    }

    /// A library tool's progress: ("Organizing 12 of 80", fraction).
    pub fn set_task(&self, status: Option<(String, f64)>) {
        self.tasking.set(status.is_some());
        if let Some((text, f)) = status {
            self.task_label.set_label(&text);
            self.task_bar.set_fraction(f);
        }
        self.update_footer();
    }

    fn update_footer(&self) {
        let page = if self.downloading.get() {
            "dl"
        } else if self.tasking.get() {
            "task"
        } else if self.scanning.get() {
            "scan"
        } else {
            "info"
        };
        self.footer.set_visible_child_name(page);
    }

    /// "YouTube Music": Liked Songs plus the account's playlists.
    pub fn set_youtube(&self, ctx: &Rc<Ctx>, playlists: &[crate::online::PlaylistRef]) {
        self.youtube.remove_all();
        let mut ids = vec!["LM".to_string()];
        self.youtube
            .append(&self.row(icon("heart", 16).upcast(), "Liked Songs", None));
        for p in playlists {
            ids.push(p.id.clone());
            self.youtube
                .append(&self.row(icon("queue", 16).upcast(), &p.title, None));
        }
        *self.yt_ids.borrow_mut() = ids;
        self.has_youtube.set(true);
        self.update_sections(ctx);
    }

    /// "Playing on …" in the footer.
    pub fn set_output(&self, name: &str, icon_name: &str) {
        self.out_name.set_label(name);
        self.out_icon.set_tooltip_text(Some(name));
        super::icons::set_icon(&self.out_icon, icon_name);
    }

    pub fn has_youtube(&self) -> bool {
        self.has_youtube.get()
    }

    pub fn clear_youtube(&self, ctx: &Ctx) {
        self.youtube.remove_all();
        self.yt_ids.borrow_mut().clear();
        self.has_youtube.set(false);
        self.update_sections(ctx);
    }

    pub fn select_youtube(&self, id: &str) {
        self.unselect_except(&self.youtube);
        let idx = self.yt_ids.borrow().iter().position(|m| m == id);
        match idx.and_then(|i| self.youtube.row_at_index(i as i32)) {
            Some(row) => self.youtube.select_row(Some(&row)),
            None => self.youtube.unselect_all(),
        }
    }
}
