//! Add-ons: a folder of somebody else's program that brings music from
//! somewhere Raag doesn't know about. Raag comes with none, and starts none
//! until the person turns it on. What an add-on is and how Raag talks to it
//! is in `docs/addons.md`.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// The version of the conversation in `docs/addons.md` that Raag speaks.
const PROTOCOL: u64 = 1;

/// An installed add-on, as its `addon.json` describes it. Reading that file
/// runs nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct Addon {
    /// Its folder's name, and what the setting saves.
    pub id: String,
    /// "Community Radio": shown wherever its music is.
    pub name: String,
    pub about: String,
    /// What it says about signing in, and about updating itself.
    pub account_note: String,
    pub update_note: String,
    features: Vec<String>,
    /// The program to run, inside the add-on's own folder.
    pub program: PathBuf,
}

impl Addon {
    /// Whether it offers one of the extras: "account", "photos", "lyrics",
    /// "upgrade" or "update".
    pub fn can(&self, feature: &str) -> bool {
        self.features.iter().any(|f| f == feature)
    }
}

pub fn dir() -> PathBuf {
    gtk::glib::user_data_dir().join("raag").join("addons")
}

/// The add-ons in Raag's data folder, by name.
pub fn installed() -> Vec<Addon> {
    installed_in(&dir())
}

pub fn find(id: &str) -> Option<Addon> {
    (!id.is_empty())
        .then(|| installed().into_iter().find(|a| a.id == id))
        .flatten()
}

pub(super) fn installed_in(dir: &Path) -> Vec<Addon> {
    let mut all: Vec<Addon> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| match read(&e.path()) {
            Ok(a) => Some(a),
            Err(why) => {
                crate::log::warn(&format!("add-on {}: {why}", e.path().display()));
                None
            }
        })
        .collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

fn read(folder: &Path) -> Result<Addon, String> {
    let id = folder
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| super::valid_id(n))
        .ok_or("its folder can only have letters, digits, - and _ in its name")?;
    let text = std::fs::read_to_string(folder.join("addon.json")).map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if v.get("protocol").and_then(Value::as_u64) != Some(PROTOCOL) {
        return Err(format!(
            "made for another Raag (this one speaks {PROTOCOL})"
        ));
    }
    // The name becomes a folder for downloads, too.
    let name = super::s(&v, "name").trim().to_string();
    if name.is_empty()
        || name.chars().count() > 40
        || name.starts_with('.')
        || name.contains(|c: char| c == '/' || c.is_control())
    {
        return Err("it has no name Raag can use".into());
    }
    // Only ever something in its own folder.
    let run = super::s(&v, "run");
    let program = folder.join(&run);
    if run.is_empty() || run.contains('/') || run == ".." || !program.is_file() {
        return Err("the program it wants to run isn’t in its folder".into());
    }
    Ok(Addon {
        id: id.to_string(),
        name,
        about: super::s(&v, "about"),
        account_note: super::s(&v, "account_note"),
        update_note: super::s(&v, "update_note"),
        features: super::list(&v, "features", |f| f.as_str().map(str::to_string)),
        program,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_add_ons_are_listed() {
        let dir = std::env::temp_dir().join(format!("raag-addons-{}", std::process::id()));
        let put = |id: &str, json: &str, program: Option<&str>| {
            let d = dir.join(id);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("addon.json"), json).unwrap();
            if let Some(p) = program {
                std::fs::write(d.join(p), "").unwrap();
            }
        };
        let good = r#"{"protocol":1,"name":"Radio","run":"run","features":["lyrics"]}"#;
        put("radio", good, Some("run"));
        put("no-program", good, None);
        put("bad name", good, Some("run"));
        put("newer", &good.replace(":1,", ":2,"), Some("run"));
        put(
            "escapes",
            &good.replace("\"run\":\"run\"", "\"run\":\"../radio/run\""),
            Some("run"),
        );
        put("path", &good.replace("Radio", "../Radio"), Some("run"));
        put("broken", "{", Some("run"));
        let found = installed_in(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "radio");
        assert!(found[0].can("lyrics") && !found[0].can("account"));
    }
}
