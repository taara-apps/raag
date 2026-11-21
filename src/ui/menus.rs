//! The song and album menus (ContextMenu guide), the same in every place
//! they open: right-click, long press and the ⋮ buttons. Sections, in
//! order: do it now; put it somewhere; go somewhere; inspect; remove.
//! With several songs, each item says how many it acts on.

use gtk::glib::prelude::*;
use gtk::{gio, glib};

use crate::library::Track;

thread_local! {
    /// (id, name) of your playlists, for "Add to Playlist".
    static PLAYLISTS: std::cell::RefCell<Vec<(i64, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

pub fn set_playlists(names: Vec<(i64, String)>) {
    PLAYLISTS.with(|m| m.replace(names));
}

/// Builds the PlaylistPicker for some songs (set once by the window).
type PickerFactory = std::rc::Rc<dyn Fn(&[i64]) -> gtk::Widget>;

thread_local! {
    static PICKER: std::cell::RefCell<Option<PickerFactory>> = const { std::cell::RefCell::new(None) };
    /// The songs of the menu built last, for its picker.
    static PICKER_SONGS: std::cell::RefCell<Vec<i64>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn set_picker(f: PickerFactory) {
    PICKER.with(|p| p.replace(Some(f)));
}

/// The picker for some songs, if the window has set one up.
pub fn picker_for(ids: &[i64]) -> Option<gtk::Widget> {
    PICKER.with(|p| p.borrow().as_ref().map(|f| f(ids)))
}

/// Put the PlaylistPicker into a menu's popover ("Add to Playlist").
fn install_picker(pop: &gtk::PopoverMenu) {
    let ids = PICKER_SONGS.with(|s| s.borrow().clone());
    if let Some(w) = picker_for(&ids) {
        pop.add_child(&w, "playlist-picker");
    }
}

/// Where a menu opens, which adds what only makes sense there.
#[derive(Clone, Copy, Default)]
pub struct Place {
    /// On this playlist's page: Remove from Playlist.
    pub playlist: Option<i64>,
}

fn item(label: &str, action: &str, target: glib::Variant) -> gio::MenuItem {
    let i = gio::MenuItem::new(Some(label), None);
    i.set_action_and_target_value(Some(action), Some(&target));
    i
}

/// "Play" for one song, "Play 3 Songs" for several.
fn counted(verb: &str, n: usize, after: &str) -> String {
    let what = match n {
        1 => String::new(),
        n => format!(" {n} Songs"),
    };
    format!("{verb}{what}{after}")
}

/// "Add to Playlist": the PlaylistPicker (checks, search, New Playlist…),
/// placed into the popover when it opens.
pub fn playlists_submenu(ids: &[i64]) -> gio::Menu {
    PICKER_SONGS.with(|s| s.replace(ids.to_vec()));
    let lists = gio::Menu::new();
    let picker = gio::MenuItem::new(None, None);
    picker.set_attribute_value("custom", Some(&"playlist-picker".to_variant()));
    lists.append_item(&picker);
    lists
}

/// "Go to Artist" for one artist; a submenu of them for several.
fn artists_items(menu: &gio::Menu, artists: &[String]) {
    match artists {
        [] => {}
        [one] => menu.append_item(&item("Go to Artist", "app.artist", one.to_variant())),
        many => {
            let sub = gio::Menu::new();
            for a in many {
                sub.append_item(&item(a, "app.artist", a.to_variant()));
            }
            menu.append_submenu(Some("Go to Artist"), &sub);
        }
    }
}

/// The menu for one or more songs.
pub fn songs(tracks: &[Track], place: Place) -> gio::Menu {
    let ids: Vec<i64> = tracks.iter().map(|t| t.id).collect();
    let n = ids.len();
    let local: Vec<i64> = tracks
        .iter()
        .filter(|t| !t.is_online())
        .map(|t| t.id)
        .collect();
    let menu = gio::Menu::new();

    let now = gio::Menu::new();
    now.append_item(&item(
        &counted("Play", n, ""),
        "app.play-songs",
        ids.to_variant(),
    ));
    now.append_item(&item(
        &counted("Play", n, " Next"),
        "app.play-next-songs",
        ids.to_variant(),
    ));
    now.append_item(&item(
        &counted("Add", n, " to Queue"),
        "app.queue-songs",
        ids.to_variant(),
    ));
    if let [one] = ids.as_slice() {
        now.append_item(&item("Start Radio", "app.radio", one.to_variant()));
    }
    menu.append_section(None, &now);

    if !local.is_empty() {
        let put = gio::Menu::new();
        put.append_submenu(Some("Add to Playlist"), &playlists_submenu(&local));
        menu.append_section(None, &put);
    }

    if let [t] = tracks {
        let go = gio::Menu::new();
        if !t.is_online() && !t.album.is_empty() {
            go.append_item(&item(
                "Go to Album",
                "app.album",
                crate::library::album_key(t).to_variant(),
            ));
        }
        artists_items(&go, &t.artists);
        menu.append_section(None, &go);
    }

    if !local.is_empty() {
        let inspect = gio::Menu::new();
        inspect.append_item(&item(
            "Edit Details…",
            "app.edit-details",
            local.to_variant(),
        ));
        if let [t] = tracks {
            inspect.append_item(&item(
                "Open Containing Folder",
                "app.open-folder",
                t.path.to_string_lossy().to_variant(),
            ));
        }
        menu.append_section(None, &inspect);
    }

    if let Some(pid) = place.playlist {
        let remove = gio::Menu::new();
        remove.append_item(&item(
            &counted("Remove", n, " from Playlist"),
            "app.playlist-remove-songs",
            (pid, ids.clone()).to_variant(),
        ));
        menu.append_section(None, &remove);
    }
    menu
}

/// The menu for an album: its songs `ids`, made by `artists`, with a
/// file `first` to open the folder of.
pub fn album(ids: &[i64], artists: &[String], first: Option<&Track>) -> gio::Menu {
    let menu = gio::Menu::new();
    let now = gio::Menu::new();
    now.append_item(&item("Play", "app.play-songs", ids.to_variant()));
    now.append_item(&item("Shuffle", "app.shuffle-songs", ids.to_variant()));
    now.append_item(&item("Play Next", "app.play-next-songs", ids.to_variant()));
    now.append_item(&item("Add to Queue", "app.queue-songs", ids.to_variant()));
    menu.append_section(None, &now);
    let put = gio::Menu::new();
    put.append_submenu(Some("Add to Playlist"), &playlists_submenu(ids));
    menu.append_section(None, &put);
    let go = gio::Menu::new();
    artists_items(&go, artists);
    menu.append_section(None, &go);
    if let Some(t) = first.filter(|t| !t.is_online()) {
        let inspect = gio::Menu::new();
        inspect.append_item(&item("Edit Details…", "app.edit-details", ids.to_variant()));
        inspect.append_item(&item(
            "Open Containing Folder",
            "app.open-folder",
            t.path.to_string_lossy().to_variant(),
        ));
        menu.append_section(None, &inspect);
    }
    menu
}

/// Open `menu` from `widget` at (x, y).
pub fn pop_up(widget: &gtk::Widget, menu: &gio::Menu, x: f64, y: f64) {
    use gtk::prelude::*;
    let pop = gtk::PopoverMenu::from_model(Some(menu));
    install_picker(&pop);
    pop.set_parent(widget);
    pop.set_has_arrow(false);
    pop.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    pop.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    pop.popup();
}

/// Right-click and long press on `widget` open the menu `make` builds
/// then (so rows stay cheap while scrolling).
pub fn attach(
    widget: &impl gtk::prelude::IsA<gtk::Widget>,
    make: std::rc::Rc<dyn Fn() -> Option<gio::Menu>>,
) {
    use gtk::prelude::*;
    // Kept on the widget itself (freed with it), so the keyboard can
    // open the same menu.
    // SAFETY: MENU_KEY only ever holds a `MakeMenu`; `menu_of` reads it
    // back as that type.
    unsafe {
        widget.as_ref().set_data::<MakeMenu>(MENU_KEY, make.clone());
    }
    let show = {
        let widget = widget.as_ref().downgrade();
        move |x: f64, y: f64| {
            if let (Some(w), Some(menu)) = (widget.upgrade(), make()) {
                pop_up(&w, &menu, x, y);
            }
        }
    };
    let click = gtk::GestureClick::builder().button(3).build();
    let s = show.clone();
    click.connect_pressed(move |g, _, x, y| {
        g.set_state(gtk::EventSequenceState::Claimed);
        s(x, y);
    });
    widget.add_controller(click);
    let press = gtk::GestureLongPress::new();
    press.connect_pressed(move |_, x, y| show(x, y));
    widget.add_controller(press);
}

type MakeMenu = std::rc::Rc<dyn Fn() -> Option<gio::Menu>>;

const MENU_KEY: &str = "raag-menu";

/// Shift+F10 or the Menu key: open the menu of what has the keyboard
/// focus (the focused row's song, say), as right-click would.
pub fn open_for_focus(window: &gtk::Window) -> bool {
    use gtk::prelude::*;
    let Some(focus) = gtk::prelude::GtkWindowExt::focus(window) else {
        return false;
    };
    let menu_of = |w: &gtk::Widget| -> Option<MakeMenu> {
        // SAFETY: set only by `attach`, always as a `MakeMenu`.
        unsafe { w.data::<MakeMenu>(MENU_KEY).map(|m| m.as_ref().clone()) }
    };
    // The focused widget, what's inside it (a row's cells), then what
    // holds it.
    let mut found: Option<(gtk::Widget, MakeMenu)> = None;
    let mut todo = vec![focus.clone()];
    while let Some(w) = todo.pop() {
        if let Some(m) = menu_of(&w) {
            found = Some((w, m));
            break;
        }
        let mut c = w.first_child();
        while let Some(x) = c {
            c = x.next_sibling();
            todo.insert(0, x);
        }
    }
    if found.is_none() {
        let mut up = focus.parent();
        while let Some(w) = up {
            if let Some(m) = menu_of(&w) {
                found = Some((w, m));
                break;
            }
            up = w.parent();
        }
    }
    let Some((w, make)) = found else {
        return false;
    };
    let Some(menu) = make() else { return false };
    pop_up(&w, &menu, w.width() as f64 / 2.0, w.height() as f64 / 2.0);
    true
}

/// A flat ⋮ button that opens the same menu as right-click.
pub fn button(tip: &str, make: std::rc::Rc<dyn Fn() -> Option<gio::Menu>>) -> gtk::MenuButton {
    use gtk::prelude::*;
    let b = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .tooltip_text(tip)
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    b.update_property(&[gtk::accessible::Property::Label(tip)]);
    let w = b.downgrade();
    b.set_create_popup_func(move |_| {
        if let (Some(b), Some(menu)) = (w.upgrade(), make()) {
            b.set_menu_model(Some(&menu));
            if let Some(pop) = b.popover().and_downcast::<gtk::PopoverMenu>() {
                install_picker(&pop);
            }
        }
    });
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::prelude::*;

    fn labels(m: &gio::Menu) -> Vec<String> {
        let mut out = Vec::new();
        for i in 0..m.n_items() {
            if let Some(l) = m
                .item_attribute_value(i, "label", None)
                .and_then(|v| v.get::<String>())
            {
                out.push(l);
            }
            for link in ["section", "submenu"] {
                if let Some(sub) = m.item_link(i, link).and_downcast::<gio::Menu>() {
                    out.extend(labels(&sub));
                }
            }
        }
        out
    }

    fn track(id: i64) -> Track {
        crate::library::Library::build(vec![crate::library::db::TrackRow {
            id,
            path: format!("/m/{id}.flac"),
            title: Some("A Song".into()),
            artist: Some("Karan Aujla & Ikky".into()),
            album: Some("Album".into()),
            ..Default::default()
        }])
        .get(id)
        .cloned()
        .unwrap()
    }

    #[test]
    fn menus_follow_the_guide_order_and_count() {
        let one = labels(&songs(&[track(1)], Place::default()));
        assert_eq!(
            one,
            [
                "Play",
                "Play Next",
                "Add to Queue",
                "Start Radio",
                // The PlaylistPicker (with New Playlist…) goes in here
                // when the menu opens.
                "Add to Playlist",
                "Go to Album",
                "Go to Artist",
                "Karan Aujla",
                "Ikky",
                "Edit Details…",
                "Open Containing Folder"
            ]
        );
        let three = labels(&songs(
            &[track(1), track(2), track(3)],
            Place { playlist: Some(7) },
        ));
        assert_eq!(three[0], "Play 3 Songs");
        assert_eq!(three[1], "Play 3 Songs Next");
        assert_eq!(three[2], "Add 3 Songs to Queue");
        assert_eq!(three.last().unwrap(), "Remove 3 Songs from Playlist");
        assert!(!three.contains(&"Go to Album".to_string()));
        assert!(three.contains(&"Edit Details…".to_string()));
        assert!(!three.contains(&"Open Containing Folder".to_string()));
    }
}
