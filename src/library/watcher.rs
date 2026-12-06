//! Watches music folders so new downloads show up on their own.
//!
//! The same folders the scanner reads are watched, one by one: not hidden
//! folders, nor build folders (a music folder can hold someone's code), and
//! a folder that can't be watched is left out rather than stopping the rest.
//! Folders made later are watched once the rescan they cause is done (the
//! app starts watching again then).

use std::path::{Path, PathBuf};

use notify::{Config, EventKind, RecursiveMode, Watcher};

use super::scanner::{SKIP_DIRS, is_audio, is_partial};

pub fn watch(
    roots: &[PathBuf],
) -> notify::Result<(notify::RecommendedWatcher, async_channel::Receiver<()>)> {
    let (tx, rx) = async_channel::unbounded();
    let roots_for_events = roots.to_vec();
    let handler = move |res: notify::Result<notify::Event>| {
        let Ok(ev) = res else { return };
        if matches!(ev.kind, EventKind::Access(_)) {
            return;
        }
        if ev.paths.iter().any(|p| relevant(p, &roots_for_events)) {
            let _ = tx.send_blocking(());
        }
    };
    // Links aren't followed: one looping back into the music folder (or
    // into /proc) would add watches without end. The scan follows them,
    // carefully; new files behind a link turn up on the next scan.
    let mut watcher =
        notify::RecommendedWatcher::new(handler, Config::default().with_follow_symlinks(false))?;
    for dir in folders(roots) {
        if let Err(e) = watcher.watch(&dir, RecursiveMode::NonRecursive) {
            crate::log::warn(&format!("can’t watch {}: {e}", dir.display()));
        }
    }
    Ok((watcher, rx))
}

/// Every folder to watch: the music folders and the folders in them, as the
/// scanner reads them.
fn folders(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in roots {
        let walker = walkdir::WalkDir::new(root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| e.depth() == 0 || !skipped(e.file_name().to_str().unwrap_or("")));
        for entry in walker.flatten() {
            if entry.file_type().is_dir() {
                out.push(entry.into_path());
            }
        }
    }
    out
}

/// A folder or file name the scanner never reads into.
fn skipped(name: &str) -> bool {
    name.starts_with('.') || SKIP_DIRS.contains(&name)
}

/// Whether a change at `path` can mean new or gone music: a finished audio
/// file, or a folder appearing, going or being renamed (a whole album moved
/// in). Not anything under a hidden or build folder, and not other files
/// without an extension (a program's build files, Git's objects).
fn relevant(path: &Path, roots: &[PathBuf]) -> bool {
    let inside = roots
        .iter()
        .find_map(|r| path.strip_prefix(r).ok())
        .unwrap_or(path);
    if inside
        .components()
        .any(|c| skipped(c.as_os_str().to_str().unwrap_or("")))
    {
        return false;
    }
    if is_audio(path) {
        return !is_partial(path);
    }
    // Gone or renamed away: it can't be looked at, so count it if it looked
    // like a folder.
    path.extension().is_none() && (path.is_dir() || !path.exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_music_and_folders_count() {
        let root = std::env::temp_dir().join(format!("raag-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in ["Album", ".git/objects", "App/target/debug", "Album/.hidden"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("App/LICENSE"), b"").unwrap();
        let roots = [root.clone()];
        let at = |p: &str| relevant(&root.join(p), &roots);

        assert!(at("Album/01 Song.flac"));
        assert!(!at("Album/01 Song.m4a.part"));
        assert!(at("Album"), "a folder");
        assert!(at("Gone Album"), "a folder that's no longer there");
        assert!(!at("App/LICENSE"), "a file without an extension");
        assert!(!at(".git/objects/ab"));
        assert!(!at("App/target/debug/raag"));
        assert!(!at("Album/.hidden/x.mp3"));

        let watched = folders(&roots);
        std::fs::remove_dir_all(&root).unwrap();
        let names: Vec<String> = watched
            .iter()
            .map(|p| p.strip_prefix(&root).unwrap().display().to_string())
            .collect();
        assert_eq!(names.len(), 3, "{names:?}");
        for want in ["", "Album", "App"] {
            assert!(names.iter().any(|n| n == want), "{names:?}");
        }
    }
}
