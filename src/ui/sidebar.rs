//! The sidebar (Sidebar guide): Library (Home, Mixes, Songs, Albums, Artists,
//! Favourites) and Playlists (yours, then YouTube Music's when it's on). It's
//! the way between sections; the header shows the section's name. Sections
//! and counts can be hidden in Preferences. The sidebar's header, with the
//! app name and New Playlist, is in data/ui/window.blp.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use super::common::label;
use super::widgets::mosaic;
use crate::app::Ctx;

/// The Library rows: (section, title, icon). "all" is the Songs row.
pub const SECTIONS: [(&str, &str, &str); 6] = [
    ("home", "Home", "go-home-symbolic"),
    ("mixes", "Mixes", "media-playlist-shuffle-symbolic"),
    ("all", "Songs", "audio-x-generic-symbolic"),
    ("albums", "Albums", "media-optical-symbolic"),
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
    ("own", "Your Playlists"),
    ("youtube", "YouTube Music Playlists"),
    ("counts", "Song Counts"),
];

pub fn shows(ctx: &Ctx, part: &str) -> bool {
    ctx.pref_bool(&format!("sidebar.{part}"))
}

/// The setting that hides a Library row ("all" is the Songs row).
fn part_of(section: &str) -> &str {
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
    lib_head: gtk::Label,
    nav: gtk::ListBox,
    nav_rows: RefCell<HashMap<&'static str, gtk::ListBoxRow>>,
    counts: RefCell<HashMap<&'static str, gtk::Label>>,
    counts_on: Cell<bool>,
    pl_head: gtk::Label,
    /// Playlists you made.
    own: gtk::ListBox,
    own_ids: RefCell<Vec<i64>>,
    /// YouTube Music: Liked Songs and the account's playlists.
    youtube: gtk::ListBox,
    yt_ids: RefCell<Vec<String>>,
    has_youtube: Cell<bool>,
}

impl Sidebar {
    pub fn new(ctx: &Rc<Ctx>) -> Rc<Self> {
        let list = || {
            gtk::ListBox::builder()
                .css_classes(["navigation-sidebar"])
                .build()
        };
        let (nav, own, youtube) = (list(), list(), list());
        let lib_head = label("Library", &["sidebar-heading", "dim-label"]);
        let pl_head = label("Playlists", &["sidebar-heading", "dim-label"]);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
        for w in [
            lib_head.upcast_ref::<gtk::Widget>(),
            nav.upcast_ref(),
            pl_head.upcast_ref(),
            own.upcast_ref(),
            youtube.upcast_ref(),
        ] {
            col.append(w);
        }
        let root = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&col)
            .build();

        let sb = Rc::new(Sidebar {
            root,
            lib_head,
            nav,
            nav_rows: RefCell::default(),
            counts: RefCell::default(),
            counts_on: Cell::new(true),
            pl_head,
            own,
            own_ids: RefCell::default(),
            youtube,
            yt_ids: RefCell::default(),
            has_youtube: Cell::new(false),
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
        sb.youtube.connect_row_activated(move |_, row| {
            let Some(s) = s.upgrade() else { return };
            s.unselect_except(&s.youtube);
            let id = s.yt_ids.borrow().get(row.index().max(0) as usize).cloned();
            if let Some(id) = id {
                c.ui().show_online_playlist(&c, &id, true);
            }
        });
        sb.apply_prefs(ctx);
        sb
    }

    fn unselect_except(&self, keep: &gtk::ListBox) {
        for l in [&self.nav, &self.own, &self.youtube] {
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

    fn update_sections(&self, ctx: &Ctx) {
        let any_lib = SECTIONS.iter().any(|(k, _, _)| shows(ctx, part_of(k)));
        self.lib_head.set_visible(any_lib);
        self.nav.set_visible(any_lib);
        let own = shows(ctx, "own") && !self.own_ids.borrow().is_empty();
        self.own.set_visible(own);
        let yt = shows(ctx, "youtube") && self.has_youtube.get();
        self.youtube.set_visible(yt);
        self.pl_head.set_visible(own || yt);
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
                crate::ui::widgets::record_art(24)
            } else {
                mosaic(ctx, &ids, 24, &["tiny"]).upcast()
            };
            let row = row(art, &p.name, None);
            let menu = gio::Menu::new();
            let item = |label: &str, action: &str| {
                let i = gio::MenuItem::new(Some(label), None);
                i.set_action_and_target_value(Some(action), Some(&p.id.to_variant()));
                i
            };
            menu.append_item(&item("Rename…", "app.playlist-rename"));
            menu.append_item(&item("Export…", "app.playlist-export"));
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

    /// Highlight the Library row for a section.
    pub fn select_root(&self, key: &str) {
        self.unselect_except(&self.nav);
        match self.nav_rows.borrow().get(key) {
            Some(row) => self.nav.select_row(Some(row)),
            None => self.nav.unselect_all(),
        }
    }

    /// Liked Songs plus the account's playlists.
    pub fn set_youtube(&self, ctx: &Rc<Ctx>, playlists: &[crate::online::PlaylistRef]) {
        self.youtube.remove_all();
        let mut ids = vec!["LM".to_string()];
        self.youtube
            .append(&row(icon("starred-symbolic"), "Liked Songs", None));
        for p in playlists {
            ids.push(p.id.clone());
            self.youtube
                .append(&row(icon("view-list-symbolic"), &p.title, None));
        }
        *self.yt_ids.borrow_mut() = ids;
        self.has_youtube.set(true);
        self.update_sections(ctx);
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

fn icon(name: &str) -> gtk::Widget {
    gtk::Image::from_icon_name(name).upcast()
}

/// A sidebar row: an icon or covers, a name, maybe a count.
fn row(art: gtk::Widget, text: &str, count: Option<&gtk::Label>) -> gtk::ListBoxRow {
    let b = gtk::Box::builder().spacing(12).build();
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
    gtk::ListBoxRow::builder().child(&b).build()
}
