//! Upgrading songs downloaded from YouTube Music to its best quality
//! (256 kbps AAC, what Premium offers), the one time Raag changes a song's
//! audio. It only ever happens from Preferences → Tidy Up, after showing
//! the songs, and with care:
//!
//! - which songs: `.m4a` files that came from YouTube Music (they say so
//!   in their `©url` tag) and sit under [`ENOUGH_KBPS`]; anything already
//!   good is never looked up, so costs no request;
//! - what replaces them is checked first (a song of the same length, at
//!   the better quality) and carries every tag of the old file;
//! - the old file is kept in Raag's data folder until the user removes it
//!   or puts it back, and the new one takes its place under the same name,
//!   so plays, favourites and playlists don't notice.

use std::collections::HashSet;
use std::fs::File;
use std::path::{Path, PathBuf};

use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::FileType;
use lofty::mp4::{AtomIdent, Ilst, Mp4File};
use lofty::prelude::*;

use super::Track;

/// A song at this bitrate or more is left alone, and never looked up.
pub const ENOUGH_KBPS: u32 = 200;
/// What YouTube Music's best audio comes to, for the estimate of data.
pub const BEST_KBPS: u64 = 256;
/// A run goes in batches of this many songs...
pub const BATCH: usize = 25;
/// ...with this long a rest (seconds) after each batch.
pub const REST_SECS: u64 = 120;
/// How far the length of the new file may differ from the old (ms).
pub const LENGTH_SLACK_MS: u64 = 2000;
/// How long a "nothing better" answer is believed (days).
pub const RECHECK_DAYS: i64 = 30;

/// A song that could be upgraded.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub id: i64,
    pub path: PathBuf,
    pub video_id: String,
    pub duration_ms: u64,
    pub title: String,
    pub artist: String,
}

impl Candidate {
    /// Roughly what the better file takes to download.
    pub fn bytes(&self) -> u64 {
        self.duration_ms * BEST_KBPS / 8
    }
}

/// The songs that could be upgraded, library order, one per video, minus
/// those `skip` names (checked lately with nothing better). Makes no
/// request.
pub fn candidates<'a>(
    tracks: impl IntoIterator<Item = &'a Track>,
    skip: &HashSet<String>,
) -> Vec<Candidate> {
    let mut seen: HashSet<&str> = HashSet::new();
    tracks
        .into_iter()
        .filter(|t| t.id > 0 && t.bitrate > 0 && t.bitrate < ENOUGH_KBPS)
        .filter(|t| {
            t.path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("m4a"))
        })
        .filter_map(|t| {
            let video_id = t.video_id()?;
            (!skip.contains(video_id) && seen.insert(video_id)).then(|| Candidate {
                id: t.id,
                path: t.path.clone(),
                video_id: video_id.to_string(),
                duration_ms: t.duration_ms,
                title: t.title.clone(),
                artist: t.artists.first().cloned().unwrap_or_default(),
            })
        })
        .collect()
}

/// After this many songs in a row with no better version, and none
/// upgraded, the account is taken not to have it (no Premium): stop.
pub const GIVE_UP_AFTER: usize = 5;

/// Whether to stop a run: it has found nothing better `misses` times in a
/// row, with `upgraded` songs done so far.
pub fn account_lacks_it(upgraded: usize, misses: usize) -> bool {
    upgraded == 0 && misses >= GIVE_UP_AFTER
}

/// A pause between two songs (ms), 5 to 10 seconds, from a number 0–1.
pub fn pause_ms(roll: f64) -> u64 {
    5000 + (roll.clamp(0.0, 1.0) * 5000.0) as u64
}

/// What stands in the way of a new file taking an old one's place.
#[derive(Debug, PartialEq)]
pub enum Refusal {
    Unreadable,
    NotBetter(u32),
    OtherLength(u64),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Unreadable => write!(f, "the new file can’t be read"),
            Refusal::NotBetter(k) => write!(f, "the new file is only {k} kbps"),
            Refusal::OtherLength(ms) => {
                write!(
                    f,
                    "the new file is {} s from the old one’s length",
                    ms / 1000
                )
            }
        }
    }
}

/// Whether `new` is a good stand-in for a song of `duration_ms`: an MP4 at
/// the better quality, of the same length.
pub fn check(new: &Path, duration_ms: u64) -> Result<(), Refusal> {
    let tagged = lofty::read_from_path(new).map_err(|_| Refusal::Unreadable)?;
    if tagged.file_type() != FileType::Mp4 {
        return Err(Refusal::Unreadable);
    }
    let props = tagged.properties();
    let kbps = props
        .audio_bitrate()
        .or(props.overall_bitrate())
        .unwrap_or(0);
    if kbps < ENOUGH_KBPS {
        return Err(Refusal::NotBetter(kbps));
    }
    let length = props.duration().as_millis() as u64;
    if length.abs_diff(duration_ms) > LENGTH_SLACK_MS {
        return Err(Refusal::OtherLength(length.abs_diff(duration_ms)));
    }
    Ok(())
}

fn read_ilst(path: &Path) -> Result<Ilst, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let mut mp4 = Mp4File::read_from(&mut file, ParseOptions::new()).map_err(|e| e.to_string())?;
    Ok(mp4.ilst_mut().map(std::mem::take).unwrap_or_default())
}

/// Give `to` all the tags of `from` (apart from the name of the encoder).
fn copy_tags(from: &Path, to: &Path) -> Result<(), String> {
    let mut ilst = read_ilst(from)?;
    ilst.retain(|a| *a.ident() != AtomIdent::Fourcc(*b"\xa9too"));
    super::tags::narrow_ints(&mut ilst);
    ilst.save_to_path(to, WriteOptions::default())
        .map_err(|e| e.to_string())
}

/// A name for a file kept in `dir` for video `id`: `id.m4a`, or `id-2.m4a`
/// and so on when there are several of the same video.
fn backup_name(dir: &Path, id: &str) -> PathBuf {
    let mut n = 1;
    loop {
        let name = if n == 1 {
            format!("{id}.m4a")
        } else {
            format!("{id}-{n}.m4a")
        };
        let p = dir.join(name);
        if !p.exists() {
            return p;
        }
        n += 1;
    }
}

/// Where a file's replacement is written, next to it (so the last step is
/// a rename on one disk).
fn beside(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".raag-upgrade-{name}"))
}

/// Put `new` in place of `old`, keeping `old`'s tags and a copy of `old` in
/// `originals`. Nothing is changed unless every step before the last
/// (a rename) worked; returns where the old file is kept.
pub fn swap(c: &Candidate, new: &Path, originals: &Path) -> Result<PathBuf, String> {
    check(new, c.duration_ms).map_err(|r| r.to_string())?;
    let temp = beside(&c.path);
    let result = (|| {
        std::fs::copy(new, &temp).map_err(|e| e.to_string())?;
        copy_tags(&c.path, &temp)?;
        // Once more, as it will be left.
        check(&temp, c.duration_ms).map_err(|r| r.to_string())?;
        std::fs::create_dir_all(originals).map_err(|e| e.to_string())?;
        let kept = backup_name(originals, &c.video_id);
        std::fs::copy(&c.path, &kept).map_err(|e| e.to_string())?;
        File::open(&kept)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        // Dated as the old file was, so a scan doesn't think it's still
        // being written.
        if let Ok(modified) = std::fs::metadata(&c.path).and_then(|m| m.modified()) {
            let _ = File::options()
                .write(true)
                .open(&temp)
                .and_then(|f| f.set_modified(modified));
        }
        if let Err(e) = std::fs::rename(&temp, &c.path) {
            let _ = std::fs::remove_file(&kept);
            return Err(e.to_string());
        }
        Ok(kept)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// Leftovers of a run that was cut short.
pub fn clear_leftovers(paths: impl IntoIterator<Item = PathBuf>) {
    for p in paths {
        let _ = std::fs::remove_file(beside(&p));
    }
}

/// An old file kept in the originals folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    pub path: PathBuf,
    pub video_id: String,
    pub bytes: u64,
}

/// What's kept in `originals`, by video.
pub fn kept(originals: &Path) -> Vec<Kept> {
    let mut out: Vec<Kept> = std::fs::read_dir(originals)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let stem = path.file_stem()?.to_str()?.to_string();
            (path.extension()? == "m4a").then_some(())?;
            // "id-2" is the second of the same video; an id is 11 characters.
            let video_id: String = stem.chars().take(11).collect();
            Some(Kept {
                bytes: e.metadata().ok()?.len(),
                path,
                video_id,
            })
        })
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Remove every kept original; how many bytes that freed.
pub fn remove_kept(originals: &Path) -> u64 {
    kept(originals)
        .into_iter()
        .filter(|k| std::fs::remove_file(&k.path).is_ok())
        .map(|k| k.bytes)
        .sum()
}

/// Put kept originals back in place of the upgraded songs, which keep their
/// present tags. `songs` is the library's (path, video id, length). Returns
/// how many were put back.
pub fn restore(originals: &Path, songs: &[(PathBuf, String, u64)]) -> usize {
    let mut taken: HashSet<&Path> = HashSet::new();
    let mut done = 0;
    for k in kept(originals) {
        let Ok(length) =
            lofty::read_from_path(&k.path).map(|t| t.properties().duration().as_millis() as u64)
        else {
            continue;
        };
        let Some((path, _, _)) = songs.iter().find(|(p, id, ms)| {
            *id == k.video_id
                && !taken.contains(p.as_path())
                && ms.abs_diff(length) <= LENGTH_SLACK_MS
        }) else {
            continue;
        };
        let temp = beside(path);
        let put = (|| {
            std::fs::copy(&k.path, &temp).map_err(|e| e.to_string())?;
            copy_tags(path, &temp)?;
            if let Ok(modified) = std::fs::metadata(path).and_then(|m| m.modified()) {
                let _ = File::options()
                    .write(true)
                    .open(&temp)
                    .and_then(|f| f.set_modified(modified));
            }
            std::fs::rename(&temp, path).map_err(|e| e.to_string())
        })();
        if put.is_ok() {
            taken.insert(path.as_path());
            let _ = std::fs::remove_file(&k.path);
            done += 1;
        } else {
            let _ = std::fs::remove_file(&temp);
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use lofty::mp4::{Atom, AtomData};

    const OLD: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/library/fixtures/tiny128.m4a"
    );
    const NEW: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/library/fixtures/tiny256.m4a"
    );

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("raag-upgrade-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn text(code: &[u8; 4], value: &str) -> Atom<'static> {
        Atom::new(AtomIdent::Fourcc(*code), AtomData::UTF8(value.into()))
    }

    /// An old song, tagged as a download that the user then edited.
    fn old_song(dir: &Path) -> Candidate {
        let path = dir.join("Artist/Album/01 Song.m4a");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::copy(OLD, &path).unwrap();
        let mut ilst = Ilst::new();
        ilst.insert(text(b"\xa9nam", "My Own Title"));
        ilst.insert(text(b"\xa9ART", "Artist"));
        ilst.insert(text(b"\xa9alb", "Album"));
        ilst.insert(text(b"\xa9lyr", "la la la"));
        ilst.insert(text(b"\xa9too", "an encoder"));
        ilst.insert(text(
            b"\xa9url",
            "https://music.youtube.com/watch?v=ufCaQrNCUC4",
        ));
        ilst.save_to_path(&path, WriteOptions::default()).unwrap();
        let length = lofty::read_from_path(&path)
            .unwrap()
            .properties()
            .duration()
            .as_millis() as u64;
        Candidate {
            id: 1,
            path,
            video_id: "ufCaQrNCUC4".into(),
            duration_ms: length,
            title: "Song".into(),
            artist: "Artist".into(),
        }
    }

    fn atoms(path: &Path) -> Vec<(String, String)> {
        let ilst = read_ilst(path).unwrap();
        let mut v: Vec<(String, String)> = ilst
            .into_iter()
            .map(|a| {
                let name = match a.ident() {
                    AtomIdent::Fourcc(c) => c.iter().map(|b| *b as char).collect(),
                    AtomIdent::Freeform { name, .. } => name.to_string(),
                };
                let value = a
                    .data()
                    .map(|d| match d {
                        AtomData::UTF8(s) => s.clone(),
                        other => format!("{other:?}"),
                    })
                    .collect::<Vec<_>>()
                    .join("|");
                (name, value)
            })
            .collect();
        v.sort();
        v
    }

    #[test]
    fn swaps_in_better_audio_with_every_tag_and_keeps_the_old_file() {
        let dir = folder("swap");
        let song = old_song(&dir);
        let before = atoms(&song.path);
        let kept_dir = dir.join("originals");
        let old_bytes = std::fs::read(&song.path).unwrap();

        let kept_at = swap(&song, Path::new(NEW), &kept_dir).unwrap();

        // The new audio, under the same name; the tags as they were
        // (minus the encoder's name).
        let now = lofty::read_from_path(&song.path).unwrap();
        assert!(now.properties().audio_bitrate().unwrap() >= ENOUGH_KBPS);
        let mut want = before.clone();
        want.retain(|(n, _)| n != "©too");
        assert_eq!(atoms(&song.path), want);
        assert!(atoms(&song.path).iter().any(|(_, v)| v == "My Own Title"));
        // The old one is kept, untouched, and nothing is left lying about.
        assert_eq!(std::fs::read(&kept_at).unwrap(), old_bytes);
        assert_eq!(kept_at.file_name().unwrap(), "ufCaQrNCUC4.m4a");
        assert!(!beside(&song.path).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_what_is_no_better_or_another_song() {
        let dir = folder("refuse");
        let song = old_song(&dir);
        let kept_dir = dir.join("originals");
        let before = std::fs::read(&song.path).unwrap();

        // The same low quality again.
        assert!(swap(&song, Path::new(OLD), &kept_dir).is_err());
        // Right quality, wrong length.
        let longer = Candidate {
            duration_ms: song.duration_ms + 30_000,
            ..song.clone()
        };
        assert!(matches!(
            check(Path::new(NEW), longer.duration_ms),
            Err(Refusal::OtherLength(_))
        ));
        assert!(swap(&longer, Path::new(NEW), &kept_dir).is_err());
        // Not audio at all.
        let junk = dir.join("junk.m4a");
        std::fs::write(&junk, b"not a song").unwrap();
        assert_eq!(check(&junk, song.duration_ms), Err(Refusal::Unreadable));

        // Through all of it, the song is as it was.
        assert_eq!(std::fs::read(&song.path).unwrap(), before);
        assert!(kept(&kept_dir).is_empty());
        assert!(!beside(&song.path).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn restores_the_old_audio_and_keeps_new_tags() {
        let dir = folder("restore");
        let song = old_song(&dir);
        let kept_dir = dir.join("originals");
        swap(&song, Path::new(NEW), &kept_dir).unwrap();

        // The user renames the title afterwards; the song also moves.
        let moved = dir.join("Elsewhere/Song.m4a");
        std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
        std::fs::rename(&song.path, &moved).unwrap();
        let mut ilst = read_ilst(&moved).unwrap();
        ilst.replace_atom(text(b"\xa9nam", "Edited After"));
        ilst.save_to_path(&moved, WriteOptions::default()).unwrap();

        let n = restore(
            &kept_dir,
            &[(moved.clone(), song.video_id.clone(), song.duration_ms)],
        );
        assert_eq!(n, 1);
        let back = lofty::read_from_path(&moved).unwrap();
        assert!(back.properties().audio_bitrate().unwrap() < ENOUGH_KBPS);
        assert!(atoms(&moved).iter().any(|(_, v)| v == "Edited After"));
        assert!(kept(&kept_dir).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn row(id: i64, path: &str, kbps: u32, video: Option<&str>) -> super::super::db::TrackRow {
        super::super::db::TrackRow {
            id,
            path: path.into(),
            title: Some(format!("Song {id}")),
            artist: Some("Artist".into()),
            album: Some("Album".into()),
            duration_ms: 200_000,
            bitrate: kbps,
            source_id: video.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn picks_only_low_quality_songs_from_youtube_not_looked_up_lately() {
        let lib = super::super::Library::build(vec![
            row(1, "/m/a.m4a", 128, Some("aaaaaaaaaaa")),
            row(2, "/m/b.m4a", 256, Some("bbbbbbbbbbb")),
            row(3, "/m/c.m4a", 128, None),
            row(4, "/m/d.mp3", 128, Some("ddddddddddd")),
            row(5, "/m/e.m4a", 128, Some("eeeeeeeeeee")),
            row(6, "/m/f.m4a", 199, Some("fffffffffff")),
            row(7, "/m/g.m4a", 0, Some("ggggggggggg")),
        ]);
        let skip: HashSet<String> = ["eeeeeeeeeee".to_string()].into();
        let ids: Vec<i64> = candidates(lib.tracks.iter(), &skip)
            .iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(ids, [1, 6]);
        assert_eq!(candidates(lib.tracks.iter(), &skip)[0].bytes(), 6_400_000);
    }

    #[test]
    fn gives_up_only_when_nothing_has_worked() {
        assert!(!account_lacks_it(0, 4));
        assert!(account_lacks_it(0, 5));
        assert!(!account_lacks_it(1, 20));
        assert!((5000..=10_000).contains(&pause_ms(0.0)));
        assert_eq!(pause_ms(2.0), 10_000);
    }

    #[test]
    fn removes_kept_originals_and_says_how_much() {
        let dir = folder("remove");
        let song = old_song(&dir);
        let kept_dir = dir.join("originals");
        let size = std::fs::metadata(&song.path).unwrap().len();
        swap(&song, Path::new(NEW), &kept_dir).unwrap();
        assert_eq!(kept(&kept_dir).len(), 1);
        assert_eq!(remove_kept(&kept_dir), size);
        assert!(kept(&kept_dir).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
