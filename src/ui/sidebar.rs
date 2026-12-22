//! The sidebar (Sidebar guide): Library (Home, Mixes, Songs, Albums, Artists,
//! Favourites) and Playlists (yours, then an add-on's when one is on). It's
//! the way between sections; the header shows the section's name. Sections
//! and counts can be hidden in Preferences. The sidebar's header, with the
//! app name and New Playlist, is in data/ui/window.blp.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::gio;

use super::common::label;
use super::widgets::mosaic;
use crate::app::Ctx;

/// The Library rows: (section, title, icon). "all" is the Songs row.
pub const SECTIONS: [(&str, &str, &str); 6] = [
    ("home", "Home", "go-home-symbolic"),
    ("mixes", "Mixes", "media-playlist-shuffle-symbolic"),
    ("all", "Songs", "audio-x-generic-symbolic"),
    ("albums", "Albums", "view-grid-symbolic"),
    ("artists", "Artists", "avatar-default-symbolic"),
    ("favs", "Favourites", "starred-symbolic"),
];

/// Parts of the sidebar that can be switched off: (key, title). Each is
/// the setting `sidebar-<key>`.
pub const PARTS: [(&str, &str); 9] = [
    ("home", "Home"),
    ("mixes", "Mixes"),
    ("songs", "Songs"),
    ("albums", "Albums"),
    ("artists", "Artists"),
    ("favs", "Favourites"),
    ("own", "Your playlists"),
    ("addon", "Playlists from your add-on"),
    ("counts", "Song counts"),
];

pub fn shows(ctx: &Ctx, part: &str) -> bool {
    ctx.pref_bool(&format!("sidebar.{part}"))
}

/// The setting that hides a Library row ("all" is the Songs row).
pub fn part_of(section: &str) -> &str {
    match section {
        "all" => "songs",
        "home" => "home",
        _ => section,
    }
}

/// The primary menu, from data/ui/menus.blp.
pub fn main_menu() -> gio::MenuModel {
    gtk::Builder::from_resource(&format!("{}/ui/menus.ui", crate::config::RESOURCES))
        .object("primary_menu")
        .expect("primary_menu in menus.ui")
}

pub struct Sidebar {
    /// The sidebar's content (its header is in window.blp).
    pub root: gtk::ScrolledWindow,
    /// Phones: Preferences and About, under Library.
    more: gtk::ListBox,
    lib_head: gtk::Label,
    nav: gtk::ListBox,
    nav_rows: RefCell<HashMap<&'static str, gtk::ListBoxRow>>,
    counts: RefCell<HashMap<&'static str, gtk::Label>>,
    counts_on: Cell<bool>,
    pl_head: gtk::Label,
    /// Playlists you made.
    own: gtk::ListBox,
    own_ids: RefCell<Vec<i64>>,
    /// From the add-on: Liked Songs and the account's playlists.
    from_addon: gtk::ListBox,
    addon_ids: RefCell<Vec<String>>,
    has_addon: Cell<bool>,
    /// Phones: the one part showing (the bar at the bottom picks it).
    part: Cell<Option<Part>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Library,
    Playlists,
}

impl Sidebar {
    pub fn new(ctx: &Rc<Ctx>) -> Rc<Self> {
        let list = || {
            gtk::ListBox::builder()
                .css_classes(["navigation-sidebar"])
                .build()
        };
        let (nav, own, from_addon, more) = (list(), list(), list(), list());
        let lib_head = label("Library", &["sidebar-heading", "dim-label"]);
        let pl_head = label("Playlists", &["sidebar-heading", "dim-label"]);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
        col.add_css_class("above-bars");
        col.add_css_class("places");
        for w in [
            lib_head.upcast_ref::<gtk::Widget>(),
            nav.upcast_ref(),
            pl_head.upcast_ref(),
            own.upcast_ref(),
            from_addon.upcast_ref(),
            more.upcast_ref(),
        ] {
            col.append(w);
        }
        // What the main menu has, where there's no room for its button.
        for (name, icon_name, action) in [
            ("Preferences", "emblem-system-symbolic", "app.preferences"),
            (
                "Check for Updates",
                "media-playlist-repeat-symbolic",
                "app.check-updates",
            ),
            ("About Raag", "dialog-information-symbolic", "app.about"),
        ] {
            let row = row(icon(icon_name), name, None);
            row.set_action_name(Some(action));
            row.set_selectable(false);
            more.append(&row);
        }
        let root = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&col)
            .build();

        let sb = Rc::new(Sidebar {
            root,
            more,
            lib_head,
            nav,
            nav_rows: RefCell::default(),
            counts: RefCell::default(),
            counts_on: Cell::new(true),
            pl_head,
            own,
            own_ids: RefCell::default(),
            from_addon,
            addon_ids: RefCell::default(),
            has_addon: Cell::new(false),
            part: Cell::new(None),
        });
        for (key, name, icon_name) in SECTIONS {
            let count = label("", &["dim-label", "numeric", "caption"]);
            let row = row(icon(icon_name), name, Some(&count));
            row.set_widget_name(key);
            sb.nav.append(&row);
            sb.nav_rows.borrow_mut().insert(key, row);
            sb.counts.borrow_mut().insert(key, count);
        }

        let (c, s) = (ctx.clone(), Rc::downgrade(&sb));
        sb.nav.connect_row_activated(move |_, row| {
            if let Some(s) = s.upgrade() {
                s.unselect_except(&s.nav);
            }
            c.ui().go_root(&c, row.widget_name().as_str());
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
        let (c, s) = (ctx.clone(), Rc::downgrade(&sb));
        sb.from_addon.connect_row_activated(move |_, row| {
            let Some(s) = s.upgrade() else { return };
            s.unselect_except(&s.from_addon);
            let id = s
                .addon_ids
                .borrow()
                .get(row.index().max(0) as usize)
                .cloned();
            if let Some(id) = id {
                c.ui().show_online_playlist(&c, &id, true);
            }
        });
        sb.apply_prefs(ctx);
        sb
    }

    /// Nothing here is where you are (searching).
    pub fn unselect(&self) {
        for l in [&self.nav, &self.own, &self.from_addon] {
            l.unselect_all();
        }
    }

    fn unselect_except(&self, keep: &gtk::ListBox) {
        for l in [&self.nav, &self.own, &self.from_addon] {
            if l != keep {
                l.unselect_all();
            }
        }
    }

    /// Apply the "Customize Sidebar" choices.
    pub fn apply_prefs(&self, ctx: &Ctx) {
        for (key, row) in self.nav_rows.borrow().iter() {
            row.set_visible(shows(ctx, part_of(key)));
        }
        self.counts_on.set(shows(ctx, "counts"));
        for l in self.counts.borrow().values() {
            l.set_visible(self.counts_on.get());
        }
        self.update_sections(ctx);
    }

    /// Show one part only (phones), or both.
    pub fn show_part(&self, ctx: &Ctx, part: Option<Part>) {
        self.part.set(part);
        self.update_sections(ctx);
    }

    /// The page showing is one of the playlists.
    pub fn on_playlist(&self) -> bool {
        self.own.selected_row().is_some() || self.from_addon.selected_row().is_some()
    }

    pub fn part(&self) -> Option<Part> {
        self.part.get()
    }

    fn update_sections(&self, ctx: &Ctx) {
        let part = self.part.get();
        let lists = part != Some(Part::Library);
        let any_lib = part != Some(Part::Playlists)
            && SECTIONS.iter().any(|(k, _, _)| shows(ctx, part_of(k)));
        // On phones the page's title says it.
        self.lib_head.set_visible(any_lib && part.is_none());
        self.nav.set_visible(any_lib);
        // The bar at the bottom of a phone has Home already.
        if let Some(home) = self.nav_rows.borrow().get("home") {
            home.set_visible(part.is_none() && shows(ctx, "home"));
        }
        self.more.set_visible(part == Some(Part::Library));
        let own = lists && shows(ctx, "own") && !self.own_ids.borrow().is_empty();
        self.own.set_visible(own);
        let addon = lists && shows(ctx, "addon") && self.has_addon.get();
        self.from_addon.set_visible(addon);
        self.pl_head.set_visible((own || addon) && part.is_none());
    }

    /// Counts next to Songs, Albums, Artists and Favourites.
    pub fn refresh(&self, ctx: &Rc<Ctx>) {
        let lib = ctx.lib.borrow();
        let n_songs = lib.visible().count();
        let set = |k: &str, n: usize| {
            if let Some(l) = self.counts.borrow().get(k) {
                l.set_label(&n.to_string());
            }
        };
        set("albums", lib.albums.len());
        set("mixes", ctx.mixes.borrow().len());
        set("artists", lib.artists.len());
        set("all", n_songs);
        drop(lib);
        set("favs", ctx.fav_ids().len());
    }

    /// Your playlists, each with its covers; right-click to rename or delete.
    pub fn refresh_playlists(&self, ctx: &Rc<Ctx>) {
        self.own.remove_all();
        let lists = ctx.playlists.borrow().clone();
        *self.own_ids.borrow_mut() = lists.iter().map(|p| p.id).collect();
        for p in &lists {
            let ids = ctx.playlist_ids(p);
            let art: gtk::Widget = if ids.is_empty() {
                crate::ui::widgets::record_art(20)
            } else {
                mosaic(ctx, &ids, 20, &["tiny"]).upcast()
            };
            let row = row(art, &p.name, None);
            let id = p.id;
            super::menus::attach(
                &row,
                Rc::new(move || {
                    let menu = gio::Menu::new();
                    for (label, action) in [
                        ("Rename…", "app.playlist-rename"),
                        ("Export…", "app.playlist-export"),
                        ("Delete Playlist", "app.playlist-delete"),
                    ] {
                        let i = gio::MenuItem::new(Some(label), None);
                        i.set_action_and_target_value(Some(action), Some(&id.to_variant()));
                        if action.ends_with("-delete") {
                            let last = gio::Menu::new();
                            last.append_item(&i);
                            menu.append_section(None, &last);
                        } else {
                            menu.append_item(&i);
                        }
                    }
                    Some(menu)
                }),
            );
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

    /// Highlight the Library row for a section.
    pub fn select_root(&self, key: &str) {
        self.unselect_except(&self.nav);
        match self.nav_rows.borrow().get(key) {
            Some(row) => self.nav.select_row(Some(row)),
            None => self.nav.unselect_all(),
        }
    }

    /// Liked Songs plus the account's playlists.
    pub fn set_addon(&self, ctx: &Rc<Ctx>, playlists: &[crate::online::PlaylistRef]) {
        self.from_addon.remove_all();
        let mut ids = vec!["LM".to_string()];
        self.from_addon
            .append(&row(icon("starred-symbolic"), "Liked Songs", None));
        for p in playlists {
            ids.push(p.id.clone());
            self.from_addon
                .append(&row(icon("view-list-symbolic"), &p.title, None));
        }
        *self.addon_ids.borrow_mut() = ids;
        self.has_addon.set(true);
        self.update_sections(ctx);
    }

    pub fn has_addon(&self) -> bool {
        self.has_addon.get()
    }

    pub fn clear_addon(&self, ctx: &Ctx) {
        self.from_addon.remove_all();
        self.addon_ids.borrow_mut().clear();
        self.has_addon.set(false);
        self.update_sections(ctx);
    }

    pub fn select_addon(&self, id: &str) {
        self.unselect_except(&self.from_addon);
        let idx = self.addon_ids.borrow().iter().position(|m| m == id);
        match idx.and_then(|i| self.from_addon.row_at_index(i as i32)) {
            Some(row) => self.from_addon.select_row(Some(&row)),
            None => self.from_addon.unselect_all(),
        }
    }
}

/// Favourites are hearts everywhere in Raag.
pub fn symbol(name: &str) -> gtk::Image {
    if name == "starred-symbolic" {
        super::icons::icon("heart", 16)
    } else {
        gtk::Image::from_icon_name(name)
    }
}

fn icon(name: &str) -> gtk::Widget {
    let icon = symbol(name);
    // As wide as a playlist's cover, so every name starts at the same place.
    icon.set_margin_end(4);
    icon.upcast()
}

/// A sidebar row: an icon or covers, a name, maybe a count.
fn row(art: gtk::Widget, text: &str, count: Option<&gtk::Label>) -> gtk::ListBoxRow {
    let b = gtk::Box::builder().spacing(8).build();
    // Icons and covers sit in the middle of the row, beside the name.
    art.set_valign(gtk::Align::Center);
    art.set_halign(gtk::Align::Center);
    b.append(&art);
    let l = label(text, &[]);
    l.set_hexpand(true);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    b.append(&l);
    if let Some(n) = count {
        b.append(n);
    }
    // Phones: a list of places to go.
    let go = gtk::Image::from_icon_name("go-next-symbolic");
    super::widgets::phone_only(&go);
    b.append(&go);
    gtk::ListBoxRow::builder().child(&b).build()
}
