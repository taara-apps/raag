//! Two Raags on one computer: one in the home folder (from the tarball or
//! `install-local.sh`) and one from the RPM or the deb. The desktop always
//! picks the one in the home folder, so a package installed over an old
//! copy seems to do nothing. Raag notices, and offers to remove the copy in
//! the home folder (see `Ctx::offer_one_copy`). The library, the settings
//! and the music are the same for both and stay.

use std::path::{Path, PathBuf};

const ID: &str = "io.github.taara_apps.Raag";
/// The program an RPM or a deb installs.
pub const PACKAGED: &str = "/usr/bin/raag";

/// The version of the copy in the home folder that can go: there is a
/// packaged Raag too, and it is at least as new.
pub fn spare(home: &Path, usr: &Path) -> Option<String> {
    let local = home.join(".local");
    // Only our own packages: they leave a note in /usr/lib/raag.
    let both = local.join("bin/raag").is_file()
        && usr.join("bin/raag").is_file()
        && usr.join("lib/raag/package").is_file();
    if !both {
        return None;
    }
    let mine = version_in(&local.join("share"))?;
    let packaged = version_in(&usr.join("share"))?;
    // An older Raag may not understand a newer one's library.
    (!crate::update::newer(&mine, &packaged)).then_some(mine)
}

/// The newest release the metainfo installed under `share` lists.
fn version_in(share: &Path) -> Option<String> {
    let xml = std::fs::read_to_string(share.join(format!("metainfo/{ID}.metainfo.xml"))).ok()?;
    let (_, rest) = xml.split_once("<release version=\"")?;
    let (version, _) = rest.split_once('"')?;
    Some(version.to_string())
}

/// What the install scripts put in `~/.local`, as `uninstall-local.sh`
/// removes it. The program goes last: while it's there, Raag can ask again.
fn files(home: &Path) -> Vec<PathBuf> {
    let share = home.join(".local/share");
    vec![
        share.join(format!("applications/{ID}.desktop")),
        share.join(format!("dbus-1/services/{ID}.service")),
        share.join(format!(
            "gnome-shell/search-providers/{ID}.search-provider.ini"
        )),
        share.join(format!("metainfo/{ID}.metainfo.xml")),
        share.join(format!("icons/hicolor/scalable/apps/{ID}.svg")),
        share.join(format!("icons/hicolor/symbolic/apps/{ID}-symbolic.svg")),
        share.join(format!("glib-2.0/schemas/{ID}.gschema.xml")),
        home.join(".local/bin/raag"),
    ]
}

/// Remove the copy in the home folder. Blocking: run it off the main loop.
pub fn remove(home: &Path) -> std::io::Result<()> {
    for file in files(home) {
        match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    let share = home.join(".local/share");
    let run = |tool: &str, args: &[&str], dir: PathBuf| {
        // Only tidying: the desktop copes without.
        let _ = std::process::Command::new(tool)
            .args(args)
            .arg(dir)
            .output();
    };
    // Other apps' settings in the same folder are compiled again. With none
    // left the tool does nothing, and Raag's would stay in the old file.
    let schemas = share.join("glib-2.0/schemas");
    let others = std::fs::read_dir(&schemas).is_ok_and(|d| {
        d.flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(".gschema.xml"))
    });
    if others {
        run("glib-compile-schemas", &[], schemas);
    } else {
        let _ = std::fs::remove_file(schemas.join("gschemas.compiled"));
    }
    run(
        "gtk-update-icon-cache",
        &["-q", "-t"],
        share.join("icons/hicolor"),
    );
    run(
        "update-desktop-database",
        &["-q"],
        share.join("applications"),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn metainfo(share: &Path, version: &str) {
        put(
            share.join(format!("metainfo/{ID}.metainfo.xml")),
            &format!(
                "<releases>\n<release version=\"{version}\" date=\"2026-12-22\">\n<release version=\"0.1.0\">"
            ),
        );
    }

    #[test]
    fn offers_only_a_copy_that_is_not_newer_and_leaves_the_rest() {
        let base = std::env::temp_dir().join(format!("raag-second-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (home, usr) = (base.join("home"), base.join("usr"));
        let share = home.join(".local/share");

        for f in files(&home) {
            put(f, "x");
        }
        metainfo(&share, "0.3.2");
        put(share.join("raag/library.db"), "songs");
        put(share.join("glib-2.0/schemas/gschemas.compiled"), "x");
        assert_eq!(spare(&home, &usr), None, "no package");

        put(usr.join("bin/raag"), "x");
        metainfo(&usr.join("share"), "0.4.0");
        assert_eq!(spare(&home, &usr), None, "not our package");

        put(usr.join("lib/raag/package"), "deb\n");
        assert_eq!(spare(&home, &usr), Some("0.3.2".into()));
        metainfo(&share, "0.4.0");
        assert_eq!(spare(&home, &usr), Some("0.4.0".into()));
        metainfo(&share, "0.10.0");
        assert_eq!(spare(&home, &usr), None, "the one at home is newer");

        remove(&home).unwrap();
        assert!(files(&home).iter().all(|f| !f.exists()));
        assert!(!share.join("glib-2.0/schemas/gschemas.compiled").exists());
        assert!(share.join("raag/library.db").exists());
        assert!(usr.join("bin/raag").exists());
        // Doing it twice is fine.
        remove(&home).unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }
}
