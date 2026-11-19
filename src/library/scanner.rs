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
const SKIP_DIRS: &[&str] = &["target", "node_modules", "__pycache__"];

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

/// yt-dlp and browsers write to temp names first.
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
                eprintln!("raag: skipping {}: {e}", path.display());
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
            .find_map(|it| it.value().text().and_then(names::youtube_id));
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
                    .or_else(|| cache_cover(&bytes, &key, cover_dir));
                palettes.insert(key.clone(), p.clone());
                p
            }
        };
        if palette.is_some() || cover_dir.join(format!("{key}-256.jpg")).exists() {
            row.cover_key = Some(key);
            row.palette = palette;
        }
    }
    Ok(row)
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
pub fn cache_cover(bytes: &[u8], key: &str, cover_dir: &Path) -> Option<String> {
    let img = image::load_from_memory(bytes).ok()?;
    for size in [256u32, 512] {
        let path = cover_dir.join(format!("{key}-{size}.jpg"));
        if !path.exists() {
            let thumb = img.thumbnail(size, size).to_rgb8();
            if let Err(e) = thumb.save_with_format(&path, image::ImageFormat::Jpeg) {
                eprintln!("raag: cannot cache cover: {e}");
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn system_folders_are_off_limits() {
        assert!(!allowed_dir(Path::new("/proc/1/cwd")));
        assert!(!allowed_dir(Path::new("/run/host/proc")));
        assert!(!allowed_dir(Path::new("/sys/class")));
        assert!(allowed_dir(Path::new("/run/media/nave/USB/Music")));
        assert!(allowed_dir(Path::new("/home/nave/Music")));
    }
}
