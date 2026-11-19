//! Settings live in GSettings, as Taara asks, so `gsettings` and backups
//! see them. The schema is data/io.github.taara_apps.Raag.gschema.xml.
//! The play queue stays in the library database: it's state, not settings.

use gtk::gio;
use gtk::glib::{self, prelude::ToVariant};
use gtk::prelude::*;

use crate::config::SCHEMA_ID;
use crate::library::db::Db;

pub struct Prefs {
    s: gio::Settings,
    schema: gio::SettingsSchema,
}

impl Prefs {
    pub fn open() -> Self {
        let schema = schema();
        // dconf isn't tied to the session bus, so test runs (which use a
        // private one) would change the real settings: keep theirs in memory.
        let backend = crate::debug::active().then(gio::memory_settings_backend_new);
        let s = gio::Settings::new_full(&schema, backend.as_ref(), None);
        Prefs { s, schema }
    }

    pub fn bool(&self, key: &str) -> bool {
        self.s.boolean(key)
    }

    pub fn set_bool(&self, key: &str, on: bool) {
        let _ = self.s.set_boolean(key, on);
    }

    pub fn string(&self, key: &str) -> String {
        self.s.string(key).into()
    }

    pub fn set_string(&self, key: &str, value: &str) {
        if let Err(e) = self.s.set_string(key, value) {
            eprintln!("raag: can't set {key} to {value:?}: {e}");
        }
    }

    pub fn double(&self, key: &str) -> f64 {
        self.s.double(key)
    }

    pub fn set_double(&self, key: &str, value: f64) {
        let _ = self.s.set_double(key, value);
    }

    /// Whether `key` was ever changed from its default.
    pub fn is_set(&self, key: &str) -> bool {
        self.s.user_value(key).is_some()
    }

    pub fn strv(&self, key: &str) -> Vec<String> {
        self.s.strv(key).iter().map(|s| s.to_string()).collect()
    }

    pub fn set_strv(&self, key: &str, values: &[&str]) {
        let _ = self.s.set_strv(key, values);
    }

    /// Sidebar pins as (kind, key, title).
    pub fn pins(&self) -> Vec<(String, String, String)> {
        self.s.value("sidebar-pins").get().unwrap_or_default()
    }

    pub fn set_pins(&self, pins: &[(String, String, String)]) {
        let _ = self.s.set_value("sidebar-pins", &pins.to_variant());
    }

    /// Write anything still pending before the app quits.
    pub fn flush() {
        gio::Settings::sync();
    }

    /// Settings used to be kept in the library database. Move them here
    /// (once: moved rows are deleted), leaving the play queue behind.
    pub fn migrate_from(&self, db: &Db) {
        for (k, v) in db.settings() {
            let bool_of = |v: &str| (v == "1").to_variant();
            let moved = match k.as_str() {
                // Replaced by album-colours.
                "pref.match-colors" => true,
                "pref.progress" => self.adopt("progress-style", v.to_variant()),
                p if p.starts_with("pref.") => self.adopt(&key(&p[5..]), bool_of(&v)),
                "volume" | "audio.balance" => match v.parse::<f64>() {
                    Ok(d) => self.adopt(&key(&k), d.to_variant()),
                    Err(_) => true,
                },
                "shuffle" | "sidebar.hidden" => self.adopt(&key(&k), bool_of(&v)),
                "roots" => self.adopt(
                    "library-folders",
                    v.lines()
                        .filter(|l| !l.is_empty())
                        .collect::<Vec<_>>()
                        .to_variant(),
                ),
                "sidebar.pins" => {
                    let json: serde_json::Value = serde_json::from_str(&v).unwrap_or_default();
                    let pins: Vec<(String, String, String)> = json
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|p| {
                            Some((
                                p.get("kind")?.as_str()?.into(),
                                p.get("key")?.as_str()?.into(),
                                p.get("title")?.as_str()?.into(),
                            ))
                        })
                        .collect();
                    self.adopt("sidebar-pins", pins.to_variant())
                }
                "repeat" | "search.scope" | "youtube.browser" | "audio.device" | "lyrics.look"
                | "lyrics.motion" | "lyrics.size" | "lyrics.align" | "sidebar.width"
                | "organize.layout" => self.adopt(&key(&k), v.to_variant()),
                _ => false,
            };
            if moved {
                db.delete_setting(&k);
            }
        }
    }

    /// Take an old value if the schema has that key and the value fits it.
    /// True when the old row is done with (taken, or not worth keeping).
    fn adopt(&self, key: &str, value: glib::Variant) -> bool {
        if !self.schema.has_key(key) {
            return false;
        }
        if self.schema.key(key).range_check(&value) {
            let _ = self.s.set_value(key, &value);
        }
        true
    }
}

/// The schema key for one of the app's setting names ("audio.mono" is
/// "audio-mono").
pub fn key(name: &str) -> String {
    match name {
        // "sidebar-pins" holds the pins themselves.
        "sidebar.pins" => "sidebar-pins-shown".into(),
        _ => name.replace('.', "-"),
    }
}

/// The schema from this build if there is one (it may be newer than an
/// installed copy), else the installed one.
fn schema() -> gio::SettingsSchema {
    let installed = gio::SettingsSchemaSource::default();
    let built = std::path::Path::new(env!("RAAG_SCHEMA_DIR"))
        .exists()
        .then(|| {
            gio::SettingsSchemaSource::from_directory(
                env!("RAAG_SCHEMA_DIR"),
                installed.as_ref(),
                false,
            )
            .ok()
        })
        .flatten();
    [built, installed]
        .iter()
        .flatten()
        .find_map(|s| s.lookup(SCHEMA_ID, true))
        .unwrap_or_else(|| {
            panic!("the {SCHEMA_ID} settings schema isn't installed: run scripts/install-local.sh")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_map_to_schema_keys() {
        assert_eq!(key("audio.mono"), "audio-mono");
        assert_eq!(key("sidebar.pins"), "sidebar-pins-shown");
        assert_eq!(key("home.quick"), "home-quick");
        assert_eq!(key("lyrics-online"), "lyrics-online");
    }

    /// Every name the app uses has a key in the schema.
    #[test]
    fn schema_has_every_key() {
        let schema = schema();
        let mut names: Vec<String> = [
            "youtube-account",
            "album-colours",
            "audio.mono",
            "autoplay",
            "background",
            "gapless",
            "lyrics-online",
            "lyrics-save-files",
            "notify",
            "offline",
            "watch",
            "youtube",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        names.extend(
            crate::app::HOME_SECTIONS
                .iter()
                .map(|(k, _)| format!("home.{k}")),
        );
        names.extend(
            crate::ui::sidebar::PARTS
                .iter()
                .map(|(k, _)| format!("sidebar.{k}")),
        );
        for n in [
            "style",
            "lyrics.script",
            "lyrics.look",
            "lyrics.motion",
            "lyrics.size",
            "lyrics.align",
            "sidebar.width",
            "organize.layout",
            "volume",
            "audio.balance",
            "audio.device",
            "shuffle",
            "repeat",
            "sidebar.hidden",
            "search.scope",
            "youtube.browser",
        ] {
            names.push(n.into());
        }
        for n in names {
            assert!(schema.has_key(&key(&n)), "no key for {n}");
        }
    }

    #[test]
    fn moves_old_settings_once() {
        let path = std::env::temp_dir().join(format!("raag-prefs-test-{}.db", std::process::id()));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
        let db = Db::open(&path).unwrap();
        for (k, v) in [
            ("pref.audio.mono", "1"),
            ("pref.sidebar.pins", "0"),
            ("pref.progress", "squiggle"),
            ("lyrics.size", "Large"),
            ("volume", "0.486"),
            ("roots", "/music/a\n/music/b"),
            (
                "sidebar.pins",
                r#"[{"kind":"artist","key":"Jxggi","title":"Jxggi"}]"#,
            ),
            ("repeat", "sideways"),
            ("session.queue", "1,2,3"),
        ] {
            db.set_setting(k, v);
        }
        let schema = schema();
        let p = Prefs {
            s: gio::Settings::new_full(&schema, Some(&gio::memory_settings_backend_new()), None),
            schema,
        };
        p.migrate_from(&db);
        assert!(p.bool("audio-mono"));
        assert!(!p.bool("sidebar-pins-shown"));
        assert_eq!(p.string("progress-style"), "squiggle");
        assert_eq!(p.string("lyrics-size"), "Large");
        assert!((p.double("volume") - 0.486).abs() < 1e-9);
        assert_eq!(p.strv("library-folders"), ["/music/a", "/music/b"]);
        assert_eq!(
            p.pins(),
            [(
                "artist".to_string(),
                "Jxggi".to_string(),
                "Jxggi".to_string()
            )]
        );
        // Nothing connects until it's turned off.
        assert!(p.bool("offline"));
        // Not a valid choice: dropped, the default stays.
        assert_eq!(p.string("repeat"), "off");
        // The queue stays in the library; everything else moved.
        assert_eq!(
            db.settings(),
            [("session.queue".to_string(), "1,2,3".to_string())]
        );
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }
}
