use std::path::{Path, PathBuf};

use gtk::prelude::*;
use gtk::{gio, glib};

/// The app ID: `io.github.taara_apps.Raag`, or `…Raag.Devel` in development
/// builds (Meson's `-Dprofile=development`), so both can be installed.
pub const APP_ID: &str = match option_env!("RAAG_APP_ID") {
    Some(id) => id,
    None => "io.github.taara_apps.Raag",
};
/// A development build: the window gets GNOME's striped "devel" header.
pub const DEVEL: bool = cfg!(raag_devel);
/// The settings schema, the same in every build.
pub const SCHEMA_ID: &str = "io.github.taara_apps.Raag";
pub const APP_NAME: &str = "Raag";
/// Where build.rs puts the interface files and other resources.
pub const RESOURCES: &str = "/io/github/taara_apps/Raag";

/// Where people can support Taara's work (also the metainfo's donation link).
pub const DONATE_URL: &str = "https://ko-fi.com/taaraapps";

pub struct Paths {
    pub db: PathBuf,
    pub covers: PathBuf,
}

impl Paths {
    pub fn new() -> Self {
        let mut may_move = None;
        let data = renamed(&glib::user_data_dir(), &mut may_move);
        let cache = renamed(&glib::user_cache_dir(), &mut may_move);
        let covers = cache.join("covers");
        let _ = std::fs::create_dir_all(&data);
        let _ = std::fs::create_dir_all(&covers);
        Paths {
            db: data.join("library.db"),
            covers,
        }
    }
}

/// This app used to be called Cadence and kept its library in
/// `~/.local/share/cadence` (covers in `~/.cache/cadence`). Move each to the
/// new name once; until that's possible (a Cadence still running from
/// them), keep using the old folder.
fn renamed(base: &Path, may_move: &mut Option<bool>) -> PathBuf {
    let (old, new) = (base.join("cadence"), base.join("raag"));
    if new.exists() || !old.exists() {
        return new;
    }
    // Test runs use a private session bus, so they can't tell whether
    // Cadence is running: they never move anything.
    if !*may_move.get_or_insert_with(|| !crate::debug::active() && !cadence_running()) {
        return old;
    }
    match std::fs::rename(&old, &new) {
        Ok(()) => new,
        Err(e) => {
            crate::log::warn(&format!(
                "couldn’t move {} to {}: {e}",
                old.display(),
                new.display()
            ));
            old
        }
    }
}

fn cadence_running() -> bool {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return false;
    };
    bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        Some(&("io.github.nave.Cadence",).to_variant()),
        Some(glib::VariantTy::new("(b)").unwrap()),
        gio::DBusCallFlags::NONE,
        1000,
        gio::Cancellable::NONE,
    )
    .ok()
    .and_then(|v| v.child_value(0).get::<bool>())
    .unwrap_or(false)
}

pub fn default_roots() -> Vec<PathBuf> {
    let music = glib::user_special_dir(glib::UserDirectory::Music)
        .unwrap_or_else(|| glib::home_dir().join("Music"));
    vec![music]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_the_old_folder_once() {
        let base = std::env::temp_dir().join(format!("raag-rename-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("cadence")).unwrap();
        std::fs::write(base.join("cadence/library.db"), "songs").unwrap();

        // Cadence still running: keep using its folder.
        assert_eq!(renamed(&base, &mut Some(false)), base.join("cadence"));
        assert!(base.join("cadence/library.db").exists());

        // Free to move: everything ends up under the new name.
        assert_eq!(renamed(&base, &mut Some(true)), base.join("raag"));
        assert_eq!(
            std::fs::read_to_string(base.join("raag/library.db")).unwrap(),
            "songs"
        );
        assert!(!base.join("cadence").exists());

        // Afterwards (or on a fresh install) it's always the new folder.
        assert_eq!(renamed(&base, &mut Some(false)), base.join("raag"));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
