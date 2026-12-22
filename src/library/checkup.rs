//! Library Check-Up: what the library could use, found without changing a
//! thing. Runs on a worker thread; it looks at every file.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use super::Track;
use super::db::TrackRow;

/// A song you have more than once: the copy Raag shows, then the others.
#[derive(Debug, Clone, PartialEq)]
pub struct Copy {
    pub id: i64,
    pub path: PathBuf,
    pub size: u64,
    pub bitrate: u32,
}

#[derive(Debug, Default, PartialEq)]
pub struct Checkup {
    pub songs: usize,
    pub copies: Vec<Vec<Copy>>,
    /// Missing a title, artist or album in the file itself.
    pub untagged: Vec<i64>,
    pub no_cover: Vec<i64>,
    pub no_lyrics: Vec<i64>,
    /// Gone, empty, or not allowed to be read.
    pub unreadable: Vec<i64>,
}

impl Checkup {
    pub fn all_well(&self) -> bool {
        self.copies.is_empty()
            && self.untagged.is_empty()
            && self.no_cover.is_empty()
            && self.no_lyrics.is_empty()
            && self.unreadable.is_empty()
    }
}

/// `tracks` as Raag shows them, `rows` as their files say, and the paths
/// whose lyrics were found online.
pub fn check(tracks: &[Track], rows: &[TrackRow], found_lyrics: &HashSet<String>) -> Checkup {
    let rows: HashMap<i64, &TrackRow> = rows.iter().map(|r| (r.id, r)).collect();
    let copy = |t: &Track| Copy {
        id: t.id,
        path: t.path.clone(),
        size: rows.get(&t.id).map_or(0, |r| r.size.max(0) as u64),
        bitrate: t.bitrate,
    };
    let mut out = Checkup::default();
    let mut others: HashMap<i64, Vec<Copy>> = HashMap::new();
    for t in tracks.iter().filter(|t| !t.is_online()) {
        if let Some(shown) = t.duplicate_of {
            others.entry(shown).or_default().push(copy(t));
        }
    }
    let filled = |v: &Option<String>| v.as_deref().is_some_and(|v| !v.trim().is_empty());
    for t in tracks {
        if t.is_online() || t.duplicate_of.is_some() {
            continue;
        }
        out.songs += 1;
        if let Some(mut more) = others.remove(&t.id) {
            more.insert(0, copy(t));
            out.copies.push(more);
        }
        let readable = std::fs::File::open(&t.path)
            .and_then(|f| f.metadata())
            .is_ok_and(|m| m.len() > 0);
        if !readable {
            out.unreadable.push(t.id);
            // Nothing else can be put right while the file isn't there.
            continue;
        }
        if rows
            .get(&t.id)
            .is_some_and(|r| !filled(&r.title) || !filled(&r.artist) || !filled(&r.album))
        {
            out.untagged.push(t.id);
        }
        if t.cover_key.is_none() {
            out.no_cover.push(t.id);
        }
        if !filled(&t.lyrics)
            && !t.path.to_str().is_some_and(|p| found_lyrics.contains(p))
            && !t.path.with_extension("lrc").exists()
        {
            out.no_lyrics.push(t.id);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;

    #[test]
    fn finds_what_is_missing_and_what_is_there_twice() {
        let dir = std::env::temp_dir().join(format!("raag-checkup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let row = |id: i64, name: &str, title: &str, bitrate: u32| {
            let path = dir.join(name);
            std::fs::write(&path, "sound").unwrap();
            TrackRow {
                id,
                path: path.to_string_lossy().into_owned(),
                size: 5,
                title: Some(title.into()),
                artist: Some("Noor".into()),
                album: Some("Songs".into()),
                duration_ms: 200_000,
                bitrate,
                cover_key: Some("c".into()),
                lyrics: Some("la la".into()),
                ..Default::default()
            }
        };
        let mut rows = vec![
            row(1, "a.m4a", "Raat", 128),
            row(2, "a better.m4a", "Raat", 256),
            row(3, "b.m4a", "Din", 128),
            row(4, "c.m4a", "Shaam", 128),
            row(5, "d.m4a", "Subah", 128),
        ];
        rows[2].album = Some("  ".into());
        rows[2].cover_key = None;
        rows[3].lyrics = None;
        rows[4].lyrics = None;
        std::fs::write(dir.join("d.lrc"), "[00:01.00]la").unwrap();
        let lib = Library::build(rows.clone());
        let c = check(&lib.tracks, &rows, &HashSet::new());
        assert_eq!(c.songs, 4);
        assert_eq!(c.copies.len(), 1);
        let ids: Vec<i64> = c.copies[0].iter().map(|c| c.id).collect();
        assert_eq!(ids, [2, 1], "the better one first");
        assert_eq!((c.untagged, c.no_cover), (vec![3], vec![3]));
        assert_eq!(c.no_lyrics, [4]);
        assert!(c.unreadable.is_empty());

        // Lyrics found online count; a file that's gone is only that.
        let found = HashSet::from([rows[3].path.clone()]);
        std::fs::remove_file(dir.join("b.m4a")).unwrap();
        let c = check(&lib.tracks, &rows, &found);
        assert_eq!(c.unreadable, [3]);
        assert!(c.untagged.is_empty() && c.no_cover.is_empty() && c.no_lyrics.is_empty());
        assert!(!c.all_well());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
