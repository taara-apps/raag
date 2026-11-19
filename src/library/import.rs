//! Finds music sitting in ~/Downloads and moves it into the library as
//! Artist/Album/file, so the Home banner can offer "Add to Library".

use std::path::{Path, PathBuf};

use lofty::prelude::*;

use super::scanner::{is_audio, is_partial};
use crate::smart::names;

pub struct Found {
    pub files: Vec<PathBuf>,
    /// e.g. "Paper Cities by Ninefold and 3 more"
    pub summary: String,
}

pub fn downloads_dir() -> Option<PathBuf> {
    gtk::glib::user_special_dir(gtk::glib::UserDirectory::Downloads)
}

/// Audio files up to two folders deep in ~/Downloads.
pub fn find(dir: &Path) -> Found {
    let files: Vec<PathBuf> = walkdir::WalkDir::new(dir)
        .max_depth(3)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .filter(|p| is_audio(p) && !is_partial(p))
        .collect();
    let mut titles: Vec<String> = Vec::new();
    for f in files.iter().take(12) {
        let (title, artist) = tags(f);
        let label = match artist {
            Some(a) => format!("{title} by {a}"),
            None => title,
        };
        if !titles.contains(&label) {
            titles.push(label);
        }
    }
    let summary = match titles.len() {
        0 => String::new(),
        1 => titles[0].clone(),
        2 => format!("{} and {}", titles[0], titles[1]),
        _ => format!(
            "{}, {} and {} more",
            titles[0],
            titles[1],
            files.len().saturating_sub(2)
        ),
    };
    Found { files, summary }
}

fn tags(p: &Path) -> (String, Option<String>) {
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown")
        .to_string();
    let Ok(f) = lofty::read_from_path(p) else {
        return (stem, None);
    };
    let Some(tag) = f.primary_tag().or_else(|| f.first_tag()) else {
        return (stem, None);
    };
    let title = tag.title().map(|t| t.to_string()).unwrap_or(stem);
    let artist = tag.artist().map(|a| {
        names::split_artists(&a)
            .into_iter()
            .next()
            .unwrap_or_default()
    });
    (title, artist)
}

fn safe(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c == '/' || c == '\0' { '_' } else { c })
        .collect();
    let t = cleaned.trim().trim_start_matches('.').to_string();
    if t.is_empty() { "Unknown".into() } else { t }
}

/// Moves each file to `<root>/<Artist>/<Album>/<name>`. Never overwrites.
pub fn import(files: &[PathBuf], root: &Path) -> (usize, Vec<String>) {
    let mut moved = 0;
    let mut errors = Vec::new();
    for f in files {
        let (album, artist) = lofty::read_from_path(f)
            .ok()
            .and_then(|tf| {
                let tag = tf.primary_tag().or_else(|| tf.first_tag())?.clone();
                let artist = tag
                    .get_string(ItemKey::AlbumArtist)
                    .map(str::to_string)
                    .or_else(|| tag.artist().map(|a| a.to_string()))?;
                Some((tag.album().map(|a| a.to_string()), artist))
            })
            .unwrap_or((None, "Unknown Artist".into()));
        let mut dir = root.join(safe(&artist));
        if let Some(a) = album {
            dir = dir.join(safe(&a));
        }
        let Some(name) = f.file_name() else { continue };
        let target = dir.join(name);
        if target.exists() {
            errors.push(format!(
                "{} is already in your library",
                name.to_string_lossy()
            ));
            continue;
        }
        let result = std::fs::create_dir_all(&dir).and_then(|_| {
            std::fs::rename(f, &target)
                .or_else(|_| std::fs::copy(f, &target).and_then(|_| std::fs::remove_file(f)))
        });
        match result {
            Ok(()) => {
                moved += 1;
                // Bring a synced lyrics file along.
                let lrc = f.with_extension("lrc");
                if lrc.exists() {
                    let _ = std::fs::rename(&lrc, target.with_extension("lrc"));
                }
            }
            Err(e) => errors.push(format!("{}: {e}", name.to_string_lossy())),
        }
    }
    (moved, errors)
}
