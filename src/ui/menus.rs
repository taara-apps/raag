//! The song and album menus (ContextMenu guide), the same in every place
//! they open: right-click, long press and the ⋮ buttons. Sections, in
//! order: do it now; put it somewhere; go somewhere; inspect; remove.
//! With several songs, each item says how many it acts on.

use gtk::glib::prelude::*;
use gtk::prelude::WidgetExt;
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

/// Whether a song is one of your favourites.
type IsFav = std::rc::Rc<dyn Fn(i64) -> bool>;

thread_local! {
    static IS_FAV: std::cell::RefCell<Option<IsFav>> = const { std::cell::RefCell::new(None) };
}

/// How menus know what's a favourite (set once by the window).
pub fn set_favourites(f: IsFav) {
    IS_FAV.with(|x| x.replace(Some(f)));
}

/// Put the PlaylistPicker into a menu's popover ("Add to Playlist").
fn install_picker(pop: &gtk::PopoverMenu) {
    let ids = PICKER_SONGS.with(|s| s.borrow().clone());
    if let Some(w) = picker_for(&ids) {
        pop.add_child(&w, "playlist-picker");
    }
}

/// The icon beside a menu item, by what it says. The main menu has none.
fn icon_for(text: &str) -> Option<&'static str> {
    Some(match text {
        t if t.ends_with(" Next") => "raag-play-next-symbolic",
        t if t.ends_with(" to Queue") => "view-list-symbolic",
        t if t.starts_with("Play") => "media-playback-start-symbolic",
        "Shuffle" => "media-playlist-shuffle-symbolic",
        "Repeat" => "media-playlist-repeat-symbolic",
        "Start Radio" => "raag-radio-symbolic",
        "Jump to Chorus" => "format-justify-left-symbolic",
        "Add to Playlist" => "list-add-symbolic",
        t if t.ends_with(" Favourites") => "emote-love-symbolic",
        "Go to Album" => "media-optical-symbolic",
        "Go to Artist" => "avatar-default-symbolic",
        "Change Photo…" => "avatar-default-symbolic",
        "Merge With Another Artist…" => "raag-merge-symbolic",
        "Edit Details…" | "Rename…" => "document-edit-symbolic",
        "Open Containing Folder" => "folder-symbolic",
        "Export…" => "adw-external-link-symbolic",
        t if takes_away(t) => "user-trash-symbolic",
        _ => return None,
    })
}

/// Items that take something away are red.
fn takes_away(text: &str) -> bool {
    // A favourite is one press away from being one again.
    text != "Remove from Favourites" && text.starts_with("Remove") || text.starts_with("Delete")
}

/// Taara's menus have an icon beside each item. GTK's menu rows know about
/// icons but keep them hidden in menus like these, so they're shown here.
pub fn dress(pop: &gtk::PopoverMenu) {
    use gtk::prelude::*;
    add_icons(pop);
    if pop.has_css_class("with-icons") {
        return;
    }
    pop.add_css_class("with-icons");
    // Once it's in a window its actions are found, which hides them again.
    pop.connect_map(|p| {
        add_icons(p);
        let p = p.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(p) = p.upgrade() {
                add_icons(&p);
            }
        });
    });
}

fn add_icons(pop: &gtk::PopoverMenu) {
    use gtk::prelude::*;
    let mut todo = vec![pop.clone().upcast::<gtk::Widget>()];
    while let Some(w) = todo.pop() {
        let mut child = w.first_child();
        if w.type_().name() == "GtkModelButton" {
            let text: Option<String> = w.property("text");
            let text = text.unwrap_or_default();
            if takes_away(&text) {
                w.add_css_class("danger");
            }
            let Some(name) = icon_for(&text) else {
                continue;
            };
            w.set_property("icon", gio::ThemedIcon::new(name));
            while let Some(c) = child {
                if c.is::<gtk::Image>() {
                    c.set_visible(true);
                }
                // Pushes a submenu's arrow to the far edge.
                if c.is::<gtk::Label>() && c.css_name() == "label" {
                    c.set_hexpand(true);
                }
                child = c.next_sibling();
            }
            continue;
        }
        while let Some(c) = child {
            child = c.next_sibling();
            todo.push(c);
        }
    }
}

/// Where a menu opens, which adds what only makes sense there.
#[derive(Clone, Copy, Default)]
pub struct Place {
    /// On this playlist's page: Remove from Playlist.
    pub playlist: Option<i64>,
    /// In the queue, at this place: Remove from Queue.
    pub queue: Option<usize>,
    /// In the player, for the song playing now: no Play or Play Next.
    pub playing: bool,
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
    if !place.playing {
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
    }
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
        if let [one] = local.as_slice() {
            let on = IS_FAV.with(|f| f.borrow().as_ref().is_some_and(|f| f(*one)));
            put.append_item(&item(
                if on {
                    "Remove from Favourites"
                } else {
                    "Add to Favourites"
                },
                "app.favourite",
                one.to_variant(),
            ));
        }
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
    if let (Some(at), [one]) = (place.queue, ids.as_slice()) {
        let remove = gio::Menu::new();
        remove.append_item(&item(
            "Remove from Queue",
            "app.queue-remove",
            (at as i64, *one).to_variant(),
        ));
        menu.append_section(None, &remove);
    }
    menu
}

/// The player's menu: its modes, then the song's own menu.
pub fn player(song: &Track) -> gio::Menu {
    let menu = gio::Menu::new();
    let modes = gio::Menu::new();
    modes.append(Some("Shuffle"), Some("app.shuffle"));
    let repeat = gio::Menu::new();
    for (label, value) in [("Off", "off"), ("All Songs", "all"), ("This Song", "one")] {
        repeat.append_item(&item(label, "app.repeat", value.to_variant()));
    }
    modes.append_submenu(Some("Repeat"), &repeat);
    let speed = gio::Menu::new();
    for s in crate::player::SPEEDS {
        speed.append_item(&item(&speed_name(s), "app.speed", s.to_variant()));
    }
    modes.append_submenu(Some("Speed"), &speed);
    modes.append(Some("Jump to Chorus"), Some("app.jump-to-chorus"));
    menu.append_section(None, &modes);
    menu.append_section(
        None,
        &songs(
            std::slice::from_ref(song),
            Place {
                playing: true,
                ..Place::default()
            },
        ),
    );
    menu
}

/// "0.75×", "Normal".
fn speed_name(speed: f64) -> String {
    if speed == 1.0 {
        "Normal".into()
    } else {
        format!("{speed}×")
    }
}

/// More, while choosing songs: what has no button of its own in the bar.
pub fn chosen(ids: &[i64], queue_too: bool) -> gio::Menu {
    let menu = gio::Menu::new();
    if queue_too {
        menu.append(Some("Add to Queue"), Some("app.selection-queue"));
    }
    menu.append_submenu(Some("Add to Playlist"), &playlists_submenu(ids));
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

/// The menu for an artist, with their songs `ids`.
pub fn artist(name: &str, ids: &[i64], first: Option<&Track>) -> gio::Menu {
    let menu = album(ids, &[], first);
    let who = gio::Menu::new();
    if let Some(id) = ids.first() {
        who.append_item(&item("Start Radio", "app.radio", id.to_variant()));
    }
    who.append_item(&item(
        "Change Photo…",
        "app.artist-photo",
        name.to_variant(),
    ));
    who.append_item(&item(
        "Merge With Another Artist…",
        "app.merge-artist",
        name.to_variant(),
    ));
    menu.append_section(None, &who);
    menu
}

/// Icons for its items, and what its playlist list needs.
pub fn ready(pop: &gtk::PopoverMenu) {
    install_picker(pop);
    dress(pop);
}

/// Open `menu` from `widget` at (x, y).
pub fn pop_up(widget: &gtk::Widget, menu: &gio::Menu, x: f64, y: f64) {
    use gtk::prelude::*;
    let pop = gtk::PopoverMenu::from_model(Some(menu));
    ready(&pop);
    pop.set_parent(widget);
    pop.set_has_arrow(false);
    pop.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    show_whole(&pop);
    pop.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    pop.popup();
}

/// GTK may open a menu shorter than its items, with a scroll bar. One that
/// fits on the screen is shown whole.
pub fn show_whole(pop: &gtk::PopoverMenu) {
    use gtk::prelude::*;
    let screen = pop
        .parent()
        .and_then(|w| w.native())
        .and_then(|n| n.surface())
        .and_then(|s| s.display().monitor_at_surface(&s))
        .map_or(720, |m| m.geometry().height());
    let mut todo = vec![pop.clone().upcast::<gtk::Widget>()];
    while let Some(w) = todo.pop() {
        if let Some(sw) = w.downcast_ref::<gtk::ScrolledWindow>() {
            let tall = sw
                .child()
                .map_or(0, |c| c.measure(gtk::Orientation::Vertical, -1).1);
            if tall < screen - 120 {
                sw.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Never);
            }
            return;
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            todo.push(c);
        }
    }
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
        move |x: f64, y: f64, held: bool| {
            if let (Some(w), Some(menu)) = (widget.upgrade(), make()) {
                // Phones: held down, it lifts off the page.
                let lifts = held && !super::widgets::is_wide();
                if !(lifts && super::lift::lift(&w, &menu)) {
                    pop_up(&w, &menu, x, y);
                }
            }
        }
    };
    let click = gtk::GestureClick::builder().button(3).build();
    let s = show.clone();
    click.connect_pressed(move |g, _, x, y| {
        g.set_state(gtk::EventSequenceState::Claimed);
        s(x, y, false);
    });
    widget.add_controller(click);
    let press = gtk::GestureLongPress::new();
    press.connect_pressed(move |g, x, y| {
        // Letting go isn't a click on it.
        g.set_state(gtk::EventSequenceState::Claimed);
        show(x, y, true);
    });
    widget.add_controller(press);
}

pub type MakeMenu = std::rc::Rc<dyn Fn() -> Option<gio::Menu>>;

const MENU_KEY: &str = "raag-menu";

/// What makes `w`'s own menu, if it has one.
pub fn menu_of(w: &gtk::Widget) -> Option<MakeMenu> {
    use gtk::prelude::*;
    // SAFETY: set only by `attach`, always as a `MakeMenu`.
    unsafe { w.data::<MakeMenu>(MENU_KEY).map(|m| m.as_ref().clone()) }
}

/// Shift+F10 or the Menu key: open the menu of what has the keyboard
/// focus (the focused row's song, say), as right-click would.
pub fn open_for_focus(window: &gtk::Window) -> bool {
    use gtk::prelude::*;
    let Some(focus) = gtk::prelude::GtkWindowExt::focus(window) else {
        return false;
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

/// The main menu's icon: always Raag's own hamburger. Some icon themes draw
/// `open-menu` as three dots, which here means "more about this".
pub fn hamburger(button: &gtk::MenuButton) {
    button.set_child(Some(&super::icons::icon("menu", 20)));
    if let Some(inner) = button.first_child() {
        inner.add_css_class("image-button");
    }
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
                pop.set_has_arrow(false);
                install_picker(&pop);
                dress(&pop);
                show_whole(&pop);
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
                "Add to Favourites",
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
            Place {
                playlist: Some(7),
                ..Default::default()
            },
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
