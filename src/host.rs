//! The computer Raag runs on: whether it's inside a Flatpak, and a few
//! plain lookups (programs on PATH, browser folders, files dropped on the
//! window). Raag never starts anything outside its sandbox: inside the
//! Flatpak, everything it runs is part of the Flatpak.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Whether Raag is running inside a Flatpak.
pub fn in_flatpak() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| Path::new("/.flatpak-info").exists())
}

/// The folder a package keeps Raag's own things in, for the program at
/// `exe`: `/usr/bin/raag` has `/usr/lib/raag`.
pub fn own_folder(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?.parent()?.join("lib/raag");
    dir.is_dir().then_some(dir)
}

/// The first line of a (small) file.
pub fn first_line(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines().next().map(str::to_string)
}

/// For each (folder, file name): whether a file of that name is at most
/// `depth` levels inside the folder.
pub fn have_files(cases: &[(PathBuf, &str)], depth: usize) -> Vec<bool> {
    cases
        .iter()
        .map(|(root, name)| {
            walkdir::WalkDir::new(root)
                .max_depth(depth)
                .into_iter()
                .flatten()
                .any(|e| e.file_name() == *name)
        })
        .collect()
}

/// Where a program is on PATH, or in ~/.local/bin.
pub fn find_program(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_str()?
        .split(':')
        // A relative entry (".", "") would mean the current folder.
        .filter(|d| Path::new(d).is_absolute())
        .map(|d| Path::new(d).join(name))
        .chain([gtk::glib::home_dir().join(".local/bin").join(name)])
        .find(|p| p.exists())
}

/// Where a file the document portal handed Raag really is. Inside a
/// Flatpak, dropped files arrive as `/run/flatpak/doc/<id>/<name>/…` (or
/// `/run/user/<uid>/doc/…`); the portal knows their place on the computer.
/// Other paths, or when the portal can't say, come back as they are.
/// Blocks on D-Bus: call it off the main loop.
pub fn real_path(path: &Path) -> PathBuf {
    doc_parts(path)
        .and_then(|(id, rest)| {
            let host = document_host_path(&id)?;
            Some(if rest.as_os_str().is_empty() {
                host
            } else {
                host.join(rest)
            })
        })
        .unwrap_or_else(|| path.to_path_buf())
}

/// A portal document's id, and the path below its `<name>`.
fn doc_parts(path: &Path) -> Option<(String, PathBuf)> {
    let parts: Vec<_> = path.components().collect();
    let at = parts.iter().position(|c| c.as_os_str() == "doc")?;
    let under_run = parts[..at].iter().any(|c| c.as_os_str() == "run");
    if !under_run || parts.len() < at + 3 {
        return None;
    }
    let id = parts[at + 1].as_os_str().to_str()?.to_string();
    let rest: PathBuf = parts[at + 3..].iter().collect();
    Some((id, rest))
}

fn document_host_path(id: &str) -> Option<PathBuf> {
    use gtk::gio;
    use gtk::glib;
    use std::os::unix::ffi::OsStringExt;
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    let reply = bus
        .call_sync(
            Some("org.freedesktop.portal.Documents"),
            "/org/freedesktop/portal/documents",
            "org.freedesktop.portal.Documents",
            "GetHostPaths",
            Some(&(vec![id.to_string()],).into()),
            Some(glib::VariantTy::new("(a{say})").ok()?),
            gio::DBusCallFlags::NONE,
            2000,
            gio::Cancellable::NONE,
        )
        .ok()?;
    let (paths,): (std::collections::HashMap<String, Vec<u8>>,) = reply.get()?;
    let mut bytes = paths.get(id)?.clone();
    if bytes.last() == Some(&0) {
        bytes.pop();
    }
    (!bytes.is_empty()).then(|| PathBuf::from(OsString::from_vec(bytes)))
}

#[cfg(test)]
mod doc_tests {
    use super::*;

    #[test]
    fn portal_document_paths() {
        assert_eq!(
            doc_parts(Path::new("/run/flatpak/doc/a1b2/Album/01 Song.m4a")),
            Some(("a1b2".into(), PathBuf::from("01 Song.m4a")))
        );
        assert_eq!(
            doc_parts(Path::new("/run/user/1000/doc/a1b2/song.m4a")),
            Some(("a1b2".into(), PathBuf::new()))
        );
        assert_eq!(doc_parts(Path::new("/home/me/doc/x/y.m4a")), None);
        assert_eq!(
            real_path(Path::new("/home/me/a.m4a")),
            PathBuf::from("/home/me/a.m4a")
        );
    }
}
