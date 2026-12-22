//! The Taara icon theme, inside Raag: outline icons under the names GTK and
//! libadwaita look for, so search fields, dialogs and dropdowns match Raag's
//! own buttons. A name it doesn't have comes from Adwaita.

use gtk::prelude::*;
use gtk::{gdk, gio, glib};

pub const NAME: &str = "RaagTaara";

const INDEX: &str = "[Icon Theme]\nName=RaagTaara\nInherits=Adwaita,hicolor\n\
    Directories=symbolic/actions\n\n[symbolic/actions]\nContext=Actions\n\
    Size=16\nMinSize=8\nMaxSize=512\nType=Scalable\n";

macro_rules! icons {
    ($($name:literal)*) => {
        &[$((
            concat!($name, "-symbolic.svg"),
            include_str!(concat!("../../data/icons/taara/", $name, "-symbolic.svg")),
        )),*]
    };
}

const ICONS: &[(&str, &str)] = icons![
    "adw-expander-arrow"
    "adw-external-link"
    "audio-volume-high"
    "audio-volume-low"
    "audio-volume-medium"
    "audio-volume-muted"
    "audio-x-generic"
    "avatar-default"
    "dialog-information"
    "dialog-warning"
    "document-edit"
    "edit-clear"
    "edit-copy"
    "edit-find"
    "emblem-ok"
    "emblem-system"
    "emote-love"
    "folder-music"
    "input-keyboard"
    "starred"
    "folder"
    "format-justify-left"
    "go-home"
    "go-next"
    "go-previous"
    "list-add"
    "list-remove"
    "media-optical"
    "media-playback-pause"
    "media-playback-start"
    "media-playlist-repeat"
    "media-playlist-shuffle"
    "network-wireless"
    "object-select"
    "open-menu"
    "pan-down"
    "pan-up"
    "preferences-system-time"
    "raag-merge"
    "raag-play-next"
    "raag-radio"
    "selection-mode"
    "sidebar-show"
    "system-search"
    "user-trash"
    "utilities-terminal"
    "value-decrease"
    "value-increase"
    "view-grid"
    "view-list"
    "view-more-horizontal"
    "view-more"
    "window-close"
    "x-office-calendar"
];

/// Write the theme to Raag's cache (icon themes are read from folders) and
/// show GTK where it is. False if that failed: then it's Adwaita all round.
/// `system` is the desktop's icon theme, for the window buttons.
pub fn install(display: &gdk::Display, system: Option<&str>) -> bool {
    let root = glib::user_cache_dir().join("raag/icons");
    let dir = root.join(NAME);
    let files = dir.join("symbolic/actions");
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(&files)?;
        let put = |path: std::path::PathBuf, text: &str| {
            if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
                return Ok(());
            }
            std::fs::write(path, text)
        };
        let buttons = system.map(window_buttons).unwrap_or_default();
        for (name, svg) in ICONS {
            // Not written twice: GTK may look while it changes.
            if !buttons
                .iter()
                .any(|(b, _)| name.strip_suffix(".svg") == Some(b))
            {
                put(files.join(name), svg)?;
            }
        }
        for name in WINDOW_BUTTONS {
            let file = files.join(format!("{name}.svg"));
            match buttons.iter().find(|(b, _)| *b == name) {
                Some((_, svg)) => put(file, svg)?,
                // Left from another theme; Raag's own close stays.
                None if name != "window-close-symbolic" => {
                    let _ = std::fs::remove_file(file);
                }
                None => {}
            }
        }
        put(dir.join("index.theme"), INDEX)
    };
    if let Err(e) = write() {
        crate::log::warn(&format!("icons: couldn't write the Taara theme: {e}"));
        return false;
    }
    gtk::IconTheme::for_display(display).add_search_path(&root);
    true
}

/// The window buttons' icons.
const WINDOW_BUTTONS: [&str; 4] = [
    "window-minimize-symbolic",
    "window-maximize-symbolic",
    "window-restore-symbolic",
    "window-close-symbolic",
];

/// Minimise, maximise and close are the desktop's, as in every other window,
/// whatever the rest of Raag uses: the system icon theme's own drawings.
/// One it doesn't have is Raag's, or else Adwaita's.
fn window_buttons(theme: &str) -> Vec<(&'static str, String)> {
    let icons = gtk::IconTheme::new();
    icons.set_theme_name(Some(theme));
    WINDOW_BUTTONS
        .into_iter()
        .filter_map(|name| {
            let found = icons.lookup_icon(
                name,
                &[],
                16,
                1,
                gtk::TextDirection::None,
                gtk::IconLookupFlags::empty(),
            );
            let (bytes, _) = found.file()?.load_contents(gio::Cancellable::NONE).ok()?;
            let svg = String::from_utf8(bytes.to_vec()).ok()?;
            svg.contains("<svg").then_some((name, svg))
        })
        .collect()
}
