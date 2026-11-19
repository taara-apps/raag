//! Watches music folders so new downloads show up on their own.

use std::path::PathBuf;

use notify::{EventKind, RecursiveMode, Watcher};

use super::scanner::{is_audio, is_partial};

pub fn watch(
    roots: &[PathBuf],
) -> notify::Result<(notify::RecommendedWatcher, async_channel::Receiver<()>)> {
    let (tx, rx) = async_channel::unbounded();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(ev) = res else { return };
        if matches!(ev.kind, EventKind::Access(_)) {
            return;
        }
        // Renames from "x.temp.m4a" to "x.m4a" are the moment a download is done.
        let relevant = ev
            .paths
            .iter()
            .any(|p| (is_audio(p) && !is_partial(p)) || p.extension().is_none());
        if relevant {
            let _ = tx.send_blocking(());
        }
    })?;
    for root in roots {
        if root.exists() {
            watcher.watch(root, RecursiveMode::Recursive)?;
        }
    }
    Ok((watcher, rx))
}
