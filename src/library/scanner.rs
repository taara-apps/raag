//! Background library scan: incremental (only changed files are re-read),
//! tolerant of half-written downloads, and caches cover thumbnails + palettes.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use lofty::picture::PictureType;
use lofty::prelude::*;

use super::db::{Db, TrackRow};
use crate::color;
use crate::smart::names;

const AUDIO_EXT: &[&str] = &[
    "mp3", "m4a", "aac", "flac", "ogg", "oga", "opus", "wav", "webm", "mka", "wma", "alac",
];
pub(crate) const SKIP_DIRS: &[&str] = &["target", "node_modules", "__pycache__"];

pub enum ScanEvent {
    Progress {
        done: usize,
        total: usize,
    },
    /// A batch of changes was committed; the UI can show them already.
    Batch,
    Done(ScanSummary),
    Failed(String),
}

#[derive(Default, Debug)]
pub struct ScanSummary {
    pub added: Vec<i64>,
    pub updated: usize,
    pub removed: usize,
    /// Files skipped because they still look like in-progress downloads.
    pub pending: usize,
}

pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXT.contains(&e.to_ascii_lowercase().as_str()))
}

/// Downloaders and browsers write to temp names first.
pub fn is_partial(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".part")
        || lower.ends_with(".ytdl")
        || lower.ends_with(".tmp")
        || lower.ends_with(".crdownload")
        || lower.contains(".temp.")
        || lower.contains(".part-frag")
        || lower.starts_with('.')
}

pub fn spawn(
    db_path: PathBuf,
    roots: Vec<PathBuf>,
    cover_dir: PathBuf,
) -> async_channel::Receiver<ScanEvent> {
    let (tx, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        let ev = match run(&db_path, &roots, &cover_dir, &tx) {
            Ok(summary) => ScanEvent::Done(summary),
            Err(e) => ScanEvent::Failed(e.to_string()),
        };
        let _ = tx.send_blocking(ev);
    });
    rx
}

fn unix(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Whether a folder (by its real path) may be scanned: never the system's
/// own (/proc, /sys, /dev, or /run apart from /run/media, where drives
/// mount), which links can lead into from inside a music folder.
fn allowed_dir(real: &Path) -> bool {
    let system = ["/proc", "/sys", "/dev"]
        .iter()
        .any(|d| real.starts_with(d))
        || (real.starts_with("/run") && !real.starts_with("/run/media"));
    !system
}

fn collect_files(roots: &[PathBuf]) -> Vec<(PathBuf, PathBuf)> {
    let mut out = Vec::new();
    // Links are followed (a music folder can link to another drive), but
    // each real folder is scanned once: links that loop back, or reach the
    // same music another way, would otherwise add it again and again.
    let mut seen_dirs: HashSet<PathBuf> = HashSet::new();
    for root in roots {
        let walker = walkdir::WalkDir::new(root)
            .follow_links(true)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_str().unwrap_or("");
                if e.depth() > 0
                    && (name.starts_with('.')
                        || (e.file_type().is_dir() && SKIP_DIRS.contains(&name)))
                {
                    return false;
                }
                if !e.file_type().is_dir() {
                    return true;
                }
                match e.path().canonicalize() {
                    Ok(real) => allowed_dir(&real) && seen_dirs.insert(real),
                    Err(_) => false,
                }
            });
        for entry in walker.flatten() {
            let p = entry.path();
            if entry.file_type().is_file() && is_audio(p) && !is_partial(p) {
                out.push((p.to_path_buf(), root.clone()));
            }
        }
    }
    out
}

fn run(
    db_path: &Path,
    roots: &[PathBuf],
    cover_dir: &Path,
    tx: &async_channel::Sender<ScanEvent>,
) -> Result<ScanSummary> {
    let db = Db::open(db_path)?;
    let known = db.file_index()?;
    // Covers are kept in the cache folder, which people and cleaning tools
    // empty: songs whose cover has gone are read again for it.
    let coverless: HashSet<String> = db
        .songs_by_cover()?
        .into_iter()
        .filter(|(key, _)| !has_cover(cover_dir, key))
        .flat_map(|(_, paths)| paths)
        .collect();
    let files = collect_files(roots);
    let now = unix(SystemTime::now());
    let total = files.len();
    let mut summary = ScanSummary::default();
    let mut seen: HashSet<String> = HashSet::new();
    let mut palettes: HashMap<String, Option<String>> = HashMap::new();

    // Slow work (tag parsing, image decoding) happens outside transactions;
    // rows are written in short bursts so the app can always record plays.
    let mut batch: Vec<TrackRow> = Vec::new();
    let flush = |batch: &mut Vec<TrackRow>, summary: &mut ScanSummary| -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        db.begin()?;
        for row in batch.drain(..) {
            let id = db.upsert(&row)?;
            if known.contains_key(&row.path) {
                summary.updated += 1;
            } else {
                summary.added.push(id);
            }
        }
        db.commit()?;
        let _ = tx.send_blocking(ScanEvent::Batch);
        Ok(())
    };

    for (i, (path, root)) in files.iter().enumerate() {
        if i % 25 == 0 {
            let _ = tx.send_blocking(ScanEvent::Progress { done: i, total });
        }
        if batch.len() >= 40 {
            flush(&mut batch, &mut summary)?;
        }
        let Some(path_str) = path.to_str().map(str::to_string) else {
            continue;
        };
        let Ok(meta) = std::fs::metadata(path) else {
            continue;
        };
        let mtime = meta.modified().map(unix).unwrap_or(0);
        let size = meta.len() as i64;

        if let Some(&(_, k_mtime, k_size)) = known.get(&path_str)
            && k_mtime == mtime
            && k_size == size
            && !coverless.contains(&path_str)
        {
            seen.insert(path_str);
            continue;
        }
        // Still being written? The folder watcher will bring us back.
        if now - mtime < 3 {
            summary.pending += 1;
            if known.contains_key(&path_str) {
                seen.insert(path_str);
            }
            continue;
        }

        let created = meta.created().map(unix).unwrap_or(mtime).min(now);
        match read_track(path, root, cover_dir, &db, &mut palettes) {
            Ok(mut row) => {
                row.path = path_str.clone();
                row.mtime = mtime;
                row.size = size;
                row.added_at = created;
                batch.push(row);
                seen.insert(path_str);
            }
            Err(e) => {
                // Unreadable right now (often mid-download); try again next scan.
                crate::log::warn(&format!("skipping {}: {e}", path.display()));
                if known.contains_key(&path_str) {
                    seen.insert(path_str);
                }
            }
        }
    }
    flush(&mut batch, &mut summary)?;

    // Forget files this scan didn't find: deleted ones, and ones it no
    // longer reaches (a loop of links scanned before). Never those of a
    // root that is just unmounted.
    let gone: Vec<i64> = known
        .iter()
        .filter(|(path, _)| !seen.contains(*path))
        .filter(|(path, _)| {
            let p = Path::new(path);
            roots.iter().any(|r| p.starts_with(r) && r.exists())
        })
        .map(|(_, (id, _, _))| *id)
        .collect();
    if !gone.is_empty() {
        db.begin()?;
        for id in &gone {
            db.delete_track(*id)?;
        }
        db.commit()?;
        summary.removed = gone.len();
    }
    // Mostly empty space (after many songs went away, maybe in an earlier
    // version's scan): give it back.
    db.compact_if_sparse();
    Ok(summary)
}

/// Genre, mood, beats per minute and language from a file's tag, when
/// they say something.
fn traits(tag: &lofty::tag::Tag) -> (Option<String>, Option<String>, Option<u32>, Option<String>) {
    let text = |k: ItemKey| {
        tag.get_string(k).map(|v| v.trim().to_string()).filter(|v| {
            !v.is_empty() && !matches!(v.to_lowercase().as_str(), "other" | "unknown" | "none")
        })
    };
    let bpm = text(ItemKey::IntegerBpm)
        .or_else(|| text(ItemKey::Bpm))
        .and_then(|b| b.split(['.', ',']).next()?.trim().parse::<u32>().ok())
        .filter(|b| (40..=250).contains(b));
    (
        text(ItemKey::Genre),
        text(ItemKey::Mood),
        bpm,
        text(ItemKey::Language),
    )
}

/// The ID in the web link in an MP4's `©url` atom, as downloads write it. lofty's
/// generic tag leaves that atom out, so it's read from the file's own list.
pub(crate) fn mp4_source(path: &Path, tagged: &lofty::file::TaggedFile) -> Option<String> {
    use lofty::config::ParseOptions;
    use lofty::mp4::{AtomData, AtomIdent, Mp4File};
    if tagged.file_type() != lofty::file::FileType::Mp4 {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let opts = ParseOptions::new().read_cover_art(false);
    let mp4 = Mp4File::read_from(&mut file, opts).ok()?;
    let atom = mp4.ilst()?.get(&AtomIdent::Fourcc(*b"\xa9url"))?;
    atom.data().find_map(|d| match d {
        AtomData::UTF8(text) | AtomData::UTF16(text) => names::link_id(text),
        _ => None,
    })
}

fn read_track(
    path: &Path,
    root: &Path,
    cover_dir: &Path,
    db: &Db,
    palettes: &mut HashMap<String, Option<String>>,
) -> Result<TrackRow> {
    let tagged = lofty::read_from_path(path)?;
    let props = tagged.properties();
    let mut row = TrackRow {
        duration_ms: props.duration().as_millis() as u64,
        bitrate: props
            .audio_bitrate()
            .or(props.overall_bitrate())
            .unwrap_or(0),
        ..Default::default()
    };

    let mut picture: Option<Vec<u8>> = None;
    if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
        let text = |s: Option<std::borrow::Cow<'_, str>>| {
            s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
        };
        row.title = text(tag.title());
        row.artist = text(tag.artist());
        row.album = text(tag.album());
        row.album_artist = tag.get_string(ItemKey::AlbumArtist).map(str::to_string);
        row.track_no = tag.track();
        row.track_total = tag.track_total();
        row.disc_no = tag.disk();
        row.year = tag
            .get_string(ItemKey::RecordingDate)
            .or_else(|| tag.get_string(ItemKey::Year))
            .and_then(|d| d.get(..4)?.parse().ok());
        row.lyrics = tag
            .get_string(ItemKey::Lyrics)
            .or_else(|| tag.get_string(ItemKey::UnsyncLyrics))
            .map(str::to_string)
            .filter(|l| !l.trim().is_empty());
        row.source_id = tag
            .items()
            .find_map(|it| it.value().text().and_then(names::link_id))
            .or_else(|| mp4_source(path, &tagged));
        (row.genre, row.mood, row.bpm, row.language) = traits(tag);
        picture = tag
            .pictures()
            .iter()
            .find(|p| p.pic_type() == PictureType::CoverFront)
            .or_else(|| tag.pictures().first())
            .map(|p| p.data().to_vec());
    }

    if row.title.is_none() || row.artist.is_none() {
        let guess = names::guess_from_path(path, root);
        row.title.get_or_insert(guess.title);
        if row.artist.is_none() {
            row.artist = guess.artist;
        }
        if row.album.is_none() {
            row.album = guess.album;
        }
    }

    if picture.is_none() {
        picture = sidecar_cover(path);
    }
    if let Some(bytes) = picture {
        let key = format!("{:016x}", fnv1a(&bytes));
        let palette = match palettes.get(&key) {
            Some(p) => p.clone(),
            None => {
                let p = db
                    .palette_for_cover(&key)
                    .filter(|_| has_cover(cover_dir, &key))
                    .or_else(|| cache_cover(&bytes, &key, cover_dir));
                palettes.insert(key.clone(), p.clone());
                p
            }
        };
        if palette.is_some() || has_cover(cover_dir, &key) {
            row.cover_key = Some(key);
            row.palette = palette;
        }
    }
    Ok(row)
}

/// Read `paths` again now, though they were only just changed (Raag wrote
/// their details): the index takes their new tags at once.
pub fn reread(
    db_path: &Path,
    roots: &[PathBuf],
    cover_dir: &Path,
    paths: &[PathBuf],
) -> Result<()> {
    let db = Db::open(db_path)?;
    let mut palettes = HashMap::new();
    db.begin()?;
    for path in paths {
        let (Some(path_str), Ok(meta)) = (path.to_str(), std::fs::metadata(path)) else {
            continue;
        };
        let root = roots
            .iter()
            .find(|r| path.starts_with(r))
            .cloned()
            .unwrap_or_else(|| path.parent().unwrap_or(path).to_path_buf());
        match read_track(path, &root, cover_dir, &db, &mut palettes) {
            Ok(mut row) => {
                row.path = path_str.to_string();
                row.mtime = meta.modified().map(unix).unwrap_or(0);
                row.size = meta.len() as i64;
                db.upsert(&row)?;
            }
            Err(e) => crate::log::warn(&format!("cannot read {}: {e}", path.display())),
        }
    }
    db.commit()?;
    Ok(())
}

/// cover.jpg / folder.jpg / "<same name>.jpg|webp" next to the file.
fn sidecar_cover(path: &Path) -> Option<Vec<u8>> {
    let dir = path.parent()?;
    let stem = path.file_stem()?.to_str()?;
    let mut candidates: Vec<PathBuf> = ["jpg", "jpeg", "png", "webp"]
        .iter()
        .map(|e| dir.join(format!("{stem}.{e}")))
        .collect();
    for name in ["cover", "folder", "front", "Cover", "Folder", "album"] {
        for e in ["jpg", "jpeg", "png", "webp"] {
            candidates.push(dir.join(format!("{name}.{e}")));
        }
    }
    candidates.iter().find_map(|p| std::fs::read(p).ok())
}

/// Writes 256px and 512px thumbnails, returns the encoded palette.
fn has_cover(cover_dir: &Path, key: &str) -> bool {
    cover_dir.join(format!("{key}-256.jpg")).exists()
}

pub fn cache_cover(bytes: &[u8], key: &str, cover_dir: &Path) -> Option<String> {
    let img = image::load_from_memory(bytes).ok()?;
    let _ = std::fs::create_dir_all(cover_dir);
    for size in [256u32, 512] {
        let path = cover_dir.join(format!("{key}-{size}.jpg"));
        if !path.exists() {
            let thumb = img.thumbnail(size, size).to_rgb8();
            if let Err(e) = thumb.save_with_format(&path, image::ImageFormat::Jpeg) {
                crate::log::warn(&format!("cannot cache cover: {e}"));
            }
        }
    }
    let small = img
        .resize_exact(40, 40, image::imageops::FilterType::Triangle)
        .to_rgb8();
    Some(color::extract(small.as_raw()).encode())
}

pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// A small but real song for tests: a fifth of a second of quiet 8 kHz
/// WAV, tagged with title, artist, album and track number, dated an hour
/// ago (so scans don't take it for a download in progress).
#[cfg(any(test, feature = "devtools"))]
pub fn make_song(path: &Path, title: &str, artist: &str, album: &str, track: u32) -> Result<()> {
    use lofty::config::WriteOptions;
    use lofty::tag::{Tag, TagType};
    let rate: u32 = 8000;
    let samples = rate / 5;
    let data = samples * 2;
    let mut wav = Vec::with_capacity(44 + data as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    wav.resize(44 + data as usize, 0);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, &wav)?;
    let mut tag = Tag::new(TagType::RiffInfo);
    tag.set_title(title.to_string());
    tag.set_artist(artist.to_string());
    tag.set_album(album.to_string());
    tag.set_track(track);
    tag.save_to_path(path, WriteOptions::default())?;
    let hour_ago = SystemTime::now() - std::time::Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(path)?
        .set_modified(hour_ago)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scan `roots` into the database at `db` (as the app does, in full).
    fn scan(db: &Path, roots: &[PathBuf], covers: &Path) -> ScanSummary {
        let (tx, _rx) = async_channel::unbounded();
        run(db, roots, covers, &tx).unwrap()
    }

    /// The library index is a cache: rebuilt from the folders it keeps
    /// every song's id (and so its plays); deleted, it comes back from the
    /// folders; a file gone, its song goes.
    #[test]
    fn the_index_rebuilds_from_the_folders() {
        let base = std::env::temp_dir().join(format!("raag-index-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let music = base.join("Music");
        let covers = base.join("covers");
        let db_path = base.join("library.db");
        for (i, title) in ["One", "Two", "Three"].iter().enumerate() {
            let path = music.join(format!("Artist/Album/{:02} {title}.wav", i + 1));
            make_song(&path, title, "Artist", "Album", i as u32 + 1).unwrap();
        }
        let roots = [music.clone()];

        let first = scan(&db_path, &roots, &covers);
        assert_eq!(first.added.len(), 3);
        let db = Db::open(&db_path).unwrap();
        let rows = db.load_tracks().unwrap();
        let mut titles: Vec<_> = rows.iter().filter_map(|r| r.title.clone()).collect();
        titles.sort();
        assert_eq!(titles, ["One", "Three", "Two"]);
        let ids = |db: &Db| {
            let mut v: Vec<(String, i64)> = db
                .load_tracks()
                .unwrap()
                .into_iter()
                .map(|r| (r.path, r.id))
                .collect();
            v.sort();
            v
        };
        let before = ids(&db);
        let play = crate::library::db::PlayRow {
            track_id: before[0].1,
            ts: 1_700_000_000,
            listened_ms: 1000,
            completed: true,
            skipped: false,
        };
        db.insert_play(&play, 1000, None);

        // Rebuilt from the folders: every file read again, same ids.
        db.forget_index();
        let again = scan(&db_path, &roots, &covers);
        assert_eq!(again.updated, 3);
        assert_eq!(ids(&db), before);
        assert_eq!(db.load_plays().unwrap().len(), 1);

        // Deleted altogether: back from the folders.
        drop(db);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db_path.display()));
        }
        assert_eq!(scan(&db_path, &roots, &covers).added.len(), 3);

        // A file gone: its song goes.
        std::fs::remove_file(&before[0].0).unwrap();
        assert_eq!(scan(&db_path, &roots, &covers).removed, 1);
        assert_eq!(Db::open(&db_path).unwrap().load_tracks().unwrap().len(), 2);
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// Details written by the TagEditor reach the index at once (though
    /// the file was only just changed), keeping the song's id; Undo too.
    #[test]
    fn covers_come_back_after_the_cache_is_emptied() {
        let base = std::env::temp_dir().join(format!("raag-cover-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (music, covers) = (base.join("Music"), base.join("covers"));
        let db_path = base.join("library.db");
        let album = music.join("Artist/Album");
        for n in 1..3 {
            make_song(
                &album.join(format!("0{n} Song.wav")),
                "Song",
                "Artist",
                "Album",
                n,
            )
            .unwrap();
        }
        image::RgbImage::from_pixel(300, 300, image::Rgb([200, 80, 40]))
            .save(album.join("cover.jpg"))
            .unwrap();
        let roots = [music];
        scan(&db_path, &roots, &covers);
        let key = Db::open(&db_path).unwrap().load_tracks().unwrap()[0]
            .cover_key
            .clone()
            .unwrap();
        assert!(has_cover(&covers, &key));
        assert_eq!(scan(&db_path, &roots, &covers).updated, 0);

        std::fs::remove_dir_all(&covers).unwrap();
        assert_eq!(scan(&db_path, &roots, &covers).updated, 2);
        assert!(has_cover(&covers, &key));
        assert_eq!(scan(&db_path, &roots, &covers).updated, 0);
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn edited_songs_are_read_again_at_once() {
        use crate::library::tags::{self, Changes, Field};
        let base = std::env::temp_dir().join(format!("raag-reread-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let music = base.join("Music");
        let covers = base.join("covers");
        let db_path = base.join("library.db");
        let song = music.join("Artist/Album/01 One.wav");
        make_song(&song, "One", "Artist", "Album", 1).unwrap();
        let roots = [music.clone()];
        scan(&db_path, &roots, &covers);
        let db = Db::open(&db_path).unwrap();
        let row = |db: &Db| db.load_tracks().unwrap().remove(0);
        let id = row(&db).id;

        let undo = tags::apply(
            &song,
            &Changes {
                fields: vec![(Field::Title, "Uno".into()), (Field::Track, "7".into())],
                cover: None,
            },
        )
        .unwrap();
        // A scan would leave a file this fresh for later…
        assert_eq!(scan(&db_path, &roots, &covers).pending, 1);
        assert_eq!(row(&db).title.as_deref(), Some("One"));
        // …a re-read takes it now.
        reread(&db_path, &roots, &covers, std::slice::from_ref(&song)).unwrap();
        let now = row(&db);
        assert_eq!(
            (now.id, now.title.as_deref(), now.track_no),
            (id, Some("Uno"), Some(7))
        );

        tags::restore(&song, &undo).unwrap();
        reread(&db_path, &roots, &covers, std::slice::from_ref(&song)).unwrap();
        let back = row(&db);
        assert_eq!(
            (back.title.as_deref(), back.track_no),
            (Some("One"), Some(1))
        );
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn the_disc_number_is_read() {
        use lofty::config::WriteOptions;
        use lofty::tag::{Accessor, Tag, TagExt, TagType};
        let base = std::env::temp_dir().join(format!("raag-disc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let music = base.join("Music");
        let covers = base.join("covers");
        let db_path = base.join("library.db");
        let song = music.join("Artist/Album/01 One.wav");
        make_song(&song, "One", "Artist", "Album", 1).unwrap();
        // A WAV's plain INFO chunk has no disc number; ID3v2 does.
        let mut tag = Tag::new(TagType::Id3v2);
        tag.set_title("One".into());
        tag.set_disk(2);
        tag.save_to_path(&song, WriteOptions::default()).unwrap();
        let roots = [music.clone()];
        reread(&db_path, &roots, &covers, std::slice::from_ref(&song)).unwrap();
        let row = Db::open(&db_path).unwrap().load_tracks().unwrap().remove(0);
        assert_eq!(row.disc_no, Some(2));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn genre_mood_bpm_and_language_are_read() {
        use lofty::tag::{Tag, TagType};
        let mut tag = Tag::new(TagType::Id3v2);
        tag.insert_text(ItemKey::Genre, "Punjabi; Hip Hop".into());
        tag.insert_text(ItemKey::Mood, "Energetic".into());
        tag.insert_text(ItemKey::IntegerBpm, "96".into());
        tag.insert_text(ItemKey::Language, "pan".into());
        assert_eq!(
            traits(&tag),
            (
                Some("Punjabi; Hip Hop".into()),
                Some("Energetic".into()),
                Some(96),
                Some("pan".into())
            )
        );
        // Placeholders and nonsense say nothing.
        let mut tag = Tag::new(TagType::Id3v2);
        tag.insert_text(ItemKey::Genre, "Other".into());
        tag.insert_text(ItemKey::IntegerBpm, "0".into());
        assert_eq!(traits(&tag), (None, None, None, None));
    }

    /// A music folder with links that loop back into it and into /proc (as
    /// a Flatpak build folder inside ~/Music has): each song is found once,
    /// and the scan never wanders into the system's folders.
    #[test]
    fn links_never_add_a_song_twice() {
        let base = std::env::temp_dir().join(format!("raag-scan-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let music = base.join("Music");
        std::fs::create_dir_all(music.join("Artist/Album")).unwrap();
        std::fs::write(music.join("Artist/Album/01 Song.mp3"), b"").unwrap();
        // A link back to the music folder, one level down.
        std::os::unix::fs::symlink(&music, music.join("Artist/again")).unwrap();
        // Like build-dir/var/run: into the system's own folders.
        std::fs::create_dir_all(music.join("App/build-dir/var")).unwrap();
        std::os::unix::fs::symlink("/proc/self", music.join("App/build-dir/var/proc")).unwrap();
        std::os::unix::fs::symlink("/run", music.join("App/build-dir/var/run")).unwrap();
        // Another drive linked in is still scanned.
        let other = base.join("Drive");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("Other.flac"), b"").unwrap();
        std::os::unix::fs::symlink(&other, music.join("Drive")).unwrap();

        let found = collect_files(std::slice::from_ref(&music));
        std::fs::remove_dir_all(&base).unwrap();
        let mut names: Vec<String> = found
            .iter()
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["01 Song.mp3", "Other.flac"]);
    }

    #[test]
    fn reads_the_link_of_a_download() {
        use lofty::mp4::{Atom, AtomData, AtomIdent, Ilst};
        let dir = std::env::temp_dir().join(format!("raag-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let song = dir.join("song.m4a");
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/src/library/fixtures/tiny128.m4a"
            ),
            &song,
        )
        .unwrap();
        let read = |p: &Path| mp4_source(p, &lofty::read_from_path(p).unwrap());
        assert_eq!(read(&song), None);

        let mut ilst = Ilst::new();
        ilst.insert(Atom::new(
            AtomIdent::Fourcc(*b"\xa9url"),
            AtomData::UTF8("https://music.example.com/watch?v=ufCaQrNCUC4".into()),
        ));
        ilst.save_to_path(&song, lofty::config::WriteOptions::default())
            .unwrap();
        assert_eq!(read(&song).as_deref(), Some("ufCaQrNCUC4"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn system_folders_are_off_limits() {
        assert!(!allowed_dir(Path::new("/proc/1/cwd")));
        assert!(!allowed_dir(Path::new("/run/host/proc")));
        assert!(!allowed_dir(Path::new("/sys/class")));
        assert!(allowed_dir(Path::new("/run/media/me/USB/Music")));
        assert!(allowed_dir(Path::new("/home/someone/Music")));
    }
}
