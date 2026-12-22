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
    /// What in its folder is the person's (a sign-in, settings) and stays
    /// when a newer one is put in its place.
    keep: Vec<String>,
    features: Vec<String>,
    /// The program to run, inside the add-on's own folder.
    pub program: PathBuf,
}

impl Addon {
    /// Whether it offers one of the extras: "account", "photos", "lyrics",
    /// "upgrade", "update" or "login-file".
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
        // Where an add-on that's updating unpacks the new one.
        .filter(|e| !e.file_name().as_encoded_bytes().starts_with(b"."))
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
        keep: super::list(&v, "keep", |k| {
            let k = k.as_str()?;
            (!k.is_empty() && !k.starts_with('.') && !k.contains('/')).then(|| k.to_string())
        }),
        features: super::list(&v, "features", |f| f.as_str().map(str::to_string)),
        program,
    })
}

/// The folders an install or a removal is busy with start with a dot, so
/// they're never taken for an add-on.
const ARRIVING: &str = ".arriving-";
const REMOVED: &str = ".removed-";
/// Far more than any add-on needs.
const LARGEST: u64 = 200 * 1024 * 1024;

/// An add-on unpacked from a file, waiting for the person's yes. Nothing of
/// it has run. Dropped without `install`, it's gone again.
pub struct Arrived {
    pub addon: Addon,
    folder: PathBuf,
    work: PathBuf,
}

impl Drop for Arrived {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.work);
    }
}

/// Unpack the file somebody downloaded, and see what's in it. Blocking.
pub fn unpack(file: &Path) -> Result<Arrived, String> {
    unpack_in(&dir(), file)
}

fn unpack_in(dir: &Path, file: &Path) -> Result<Arrived, String> {
    const NOT_ONE: &str = "that file isn’t an add-on for Raag";
    let size = std::fs::metadata(file).map_err(|e| e.to_string())?.len();
    if size > LARGEST {
        return Err(NOT_ONE.into());
    }
    let work = dir.join(format!("{ARRIVING}{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let found = (|| {
        // tar knows by itself how it's packed (gz, xz…), and keeps what it
        // unpacks inside the folder.
        let tar = std::process::Command::new("tar")
            .arg("-xf")
            .arg(file)
            .args(["--no-same-owner", "-C"])
            .arg(&work)
            .output()
            .map_err(|e| format!("couldn’t run tar to unpack it ({e})"))?;
        if !tar.status.success() {
            return Err(NOT_ONE.to_string());
        }
        // Files and folders only: a link could lead anywhere.
        let odd = walkdir::WalkDir::new(&work).into_iter().any(|e| {
            e.map_or(true, |e| {
                !e.file_type().is_file() && !e.file_type().is_dir()
            })
        });
        if odd {
            return Err("there’s something in it that doesn’t belong there".into());
        }
        // The add-on's own folder, or that inside one more.
        walkdir::WalkDir::new(&work)
            .min_depth(2)
            .max_depth(3)
            .into_iter()
            .flatten()
            .filter(|e| e.file_name() == "addon.json")
            .min_by_key(|e| e.depth())
            .and_then(|e| e.path().parent().map(Path::to_path_buf))
            .ok_or_else(|| NOT_ONE.to_string())
            .and_then(|folder| Ok((read(&folder)?, folder)))
    })();
    match found {
        Ok((addon, folder)) => Ok(Arrived {
            addon,
            folder,
            work,
        }),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&work);
            Err(e)
        }
    }
}

impl Arrived {
    /// Put it with the others, in place of an older one. What that one says
    /// is the person's (`keep`) stays. Blocking.
    pub fn install(self) -> Result<Addon, String> {
        let dir = self.work.parent().ok_or("it has nowhere to go")?;
        let target = dir.join(&self.addon.id);
        let old = self.work.join(".old");
        let had = target.exists();
        if had {
            std::fs::rename(&target, &old).map_err(|e| e.to_string())?;
        }
        if let Err(e) = std::fs::rename(&self.folder, &target) {
            if had {
                let _ = std::fs::rename(&old, &target);
            }
            return Err(e.to_string());
        }
        for name in &self.addon.keep {
            if old.join(name).exists() && !target.join(name).exists() {
                std::fs::rename(old.join(name), target.join(name)).map_err(|e| e.to_string())?;
            }
        }
        read(&target)
    }
}

/// Take an add-on out. It's put aside, for Undo, until Raag next starts.
pub fn remove(id: &str) -> Result<(), String> {
    remove_in(&dir(), id)
}

fn remove_in(dir: &Path, id: &str) -> Result<(), String> {
    let aside = dir.join(format!("{REMOVED}{id}"));
    let _ = std::fs::remove_dir_all(&aside);
    std::fs::rename(dir.join(id), aside).map_err(|e| e.to_string())
}

pub fn put_back(id: &str) -> Result<(), String> {
    put_back_in(&dir(), id)
}

fn put_back_in(dir: &Path, id: &str) -> Result<(), String> {
    if dir.join(id).exists() {
        return Err("it’s already there".into());
    }
    std::fs::rename(dir.join(format!("{REMOVED}{id}")), dir.join(id)).map_err(|e| e.to_string())
}

/// Clear away what was removed (its sign-in too) or never got installed.
/// Blocking.
pub fn tidy() {
    tidy_in(&dir());
}

fn tidy_in(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(ARRIVING) || name.starts_with(REMOVED) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file somebody could have downloaded, with `files` in it.
    fn packed(base: &Path, files: &[(&str, &str)], link: bool) -> PathBuf {
        let from = base.join("pack");
        let _ = std::fs::remove_dir_all(&from);
        for (name, text) in files {
            let path = from.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        if link {
            std::os::unix::fs::symlink("/etc", from.join("radio/link")).unwrap();
        }
        let file = base.join("downloaded.tar.gz");
        let tar = std::process::Command::new("tar")
            .arg("-czf")
            .arg(&file)
            .arg("-C")
            .arg(&from)
            .arg(".")
            .status()
            .unwrap();
        assert!(tar.success());
        file
    }

    #[test]
    fn an_add_on_comes_as_one_file() {
        let base = std::env::temp_dir().join(format!("raag-addon-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.join("addons");
        let about = |name: &str| {
            format!(r#"{{"protocol":1,"name":"{name}","run":"run","keep":["login","../up"]}}"#)
        };
        let names = || {
            let mut all: Vec<String> = std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            all.sort();
            all
        };
        let file = packed(
            &base,
            &[("radio/addon.json", &about("Radio")), ("radio/run", "1")],
            false,
        );
        // Looked at, and turned down: nothing is left.
        let arrived = unpack_in(&dir, &file).unwrap();
        assert_eq!(arrived.addon.name, "Radio");
        assert!(installed_in(&dir).is_empty());
        drop(arrived);
        assert!(names().is_empty());
        // Installed.
        unpack_in(&dir, &file).unwrap().install().unwrap();
        assert_eq!(names(), ["radio"]);
        std::fs::write(dir.join("radio/login"), "mine").unwrap();
        // A newer one, a folder deeper: the sign-in stays, the rest is new.
        let file = packed(
            &base,
            &[
                ("v2/radio/addon.json", &about("Radio 2")),
                ("v2/radio/run", "2"),
            ],
            false,
        );
        let newer = unpack_in(&dir, &file).unwrap().install().unwrap();
        assert_eq!(newer.name, "Radio 2");
        let read = |f: &str| std::fs::read_to_string(dir.join("radio").join(f)).unwrap();
        assert_eq!((read("run"), read("login")), ("2".into(), "mine".into()));
        assert_eq!(names(), ["radio"]);
        // Removed, put back, and removed for good.
        remove_in(&dir, "radio").unwrap();
        assert!(installed_in(&dir).is_empty());
        put_back_in(&dir, "radio").unwrap();
        assert_eq!(installed_in(&dir).len(), 1);
        remove_in(&dir, "radio").unwrap();
        tidy_in(&dir);
        assert!(names().is_empty());
        // Things that aren't add-ons.
        for (files, link) in [
            (vec![("notes/readme.txt", "hello")], false),
            (
                vec![
                    ("radio/addon.json", about("Radio")),
                    ("radio/run", "1".into()),
                ]
                .iter()
                .map(|(a, b)| (*a, Box::leak(b.clone().into_boxed_str()) as &str))
                .collect(),
                true,
            ),
        ] {
            assert!(unpack_in(&dir, &packed(&base, &files, link)).is_err());
        }
        let text = base.join("song.tar.gz");
        std::fs::write(&text, "not a tar at all").unwrap();
        assert!(unpack_in(&dir, &text).is_err());
        assert!(names().is_empty());
        std::fs::remove_dir_all(&base).unwrap();
    }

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
        put(".arriving", good, Some("run"));
        let found = installed_in(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "radio");
        assert!(found[0].can("lyrics") && !found[0].can("account"));
    }
}
