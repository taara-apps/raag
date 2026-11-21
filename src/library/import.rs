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
    let placed = place(files, root, false);
    (placed.songs.len(), placed.errors)
}

/// What `place` made in the library.
#[derive(Debug, Default)]
pub struct Placed {
    /// The songs at their new places.
    pub songs: Vec<PathBuf>,
    /// Lyrics files brought along with them.
    pub extras: Vec<PathBuf>,
    pub errors: Vec<String>,
}

/// Put each file at `<root>/<Artist>/<Album>/<name>`, copying it (the
/// original stays where it is) or moving it. Never overwrites.
pub fn place(files: &[PathBuf], root: &Path, copy: bool) -> Placed {
    let mut out = Placed::default();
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
            out.errors.push(format!(
                "{} is already in your library",
                name.to_string_lossy()
            ));
            continue;
        }
        let carry = |from: &Path, to: &Path| -> std::io::Result<()> {
            if copy {
                std::fs::copy(from, to).map(|_| ())
            } else {
                std::fs::rename(from, to)
                    .or_else(|_| std::fs::copy(from, to).and_then(|_| std::fs::remove_file(from)))
            }
        };
        match std::fs::create_dir_all(&dir).and_then(|_| carry(f, &target)) {
            Ok(()) => {
                // Bring a synced lyrics file along.
                let lrc = f.with_extension("lrc");
                let lrc_to = target.with_extension("lrc");
                if lrc.exists() && !lrc_to.exists() && carry(&lrc, &lrc_to).is_ok() {
                    out.extras.push(lrc_to);
                }
                out.songs.push(target);
            }
            Err(e) => {
                // A half-written copy is no song.
                if copy {
                    let _ = std::fs::remove_file(&target);
                }
                out.errors.push(format!("{}: {e}", name.to_string_lossy()));
            }
        }
    }
    out
}

/// Undo a copying `place`: remove the copies it made, and the folders it
/// made for them once they're empty (never `root` itself).
pub fn take_back(placed: &Placed, root: &Path) {
    for f in placed.songs.iter().chain(&placed.extras) {
        let _ = std::fs::remove_file(f);
        let mut dir = f.parent();
        while let Some(d) = dir {
            if d == root || !d.starts_with(root) || std::fs::remove_dir(d).is_err() {
                break;
            }
            dir = d.parent();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::scanner::make_song;

    #[test]
    fn dropped_songs_are_copied_and_undo_takes_only_the_copies() {
        let base = std::env::temp_dir().join(format!("raag-place-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let from = base.join("Desktop");
        let root = base.join("Music");
        let kept = root.join("Artist/Other.wav");
        make_song(&kept, "Other", "Artist", "", 1).unwrap();
        let song = from.join("song.wav");
        make_song(&song, "Song", "Artist", "Album", 1).unwrap();
        std::fs::write(from.join("song.lrc"), "[00:01.00]la").unwrap();

        let placed = place(std::slice::from_ref(&song), &root, true);
        let target = root.join("Artist/Album/song.wav");
        assert_eq!(placed.songs, [target.clone()]);
        assert_eq!(placed.extras, [root.join("Artist/Album/song.lrc")]);
        assert!(song.exists() && from.join("song.lrc").exists());
        assert_eq!(
            std::fs::read(&song).unwrap(),
            std::fs::read(&target).unwrap()
        );

        // Dropped again: already there, nothing overwritten.
        let again = place(std::slice::from_ref(&song), &root, true);
        assert!(again.songs.is_empty() && again.errors.len() == 1);

        take_back(&placed, &root);
        assert!(!root.join("Artist/Album").exists());
        assert!(kept.exists() && song.exists());
        std::fs::remove_dir_all(&base).unwrap();
    }
}
