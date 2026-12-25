use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS tracks (
    id INTEGER PRIMARY KEY,
    path TEXT UNIQUE NOT NULL,
    mtime INTEGER NOT NULL,
    size INTEGER NOT NULL,
    title TEXT,
    artist TEXT,
    album TEXT,
    album_artist TEXT,
    track_no INTEGER,
    track_total INTEGER,
    year INTEGER,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    bitrate INTEGER NOT NULL DEFAULT 0,
    lyrics TEXT,
    source_id TEXT,
    cover_key TEXT,
    palette TEXT,
    added_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS plays (
    id INTEGER PRIMARY KEY,
    track_id INTEGER NOT NULL,
    ts INTEGER NOT NULL,
    listened_ms INTEGER NOT NULL,
    completed INTEGER NOT NULL,
    skipped INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS plays_track ON plays(track_id);
CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
-- How each song sounds (library::sound), by file; NULL tempo when it
-- couldn't be heard. Heard again when the file changes (mtime).
CREATE TABLE IF NOT EXISTS sound (
    path TEXT PRIMARY KEY,
    mtime INTEGER NOT NULL,
    tempo REAL,
    energy REAL,
    brightness REAL
);
-- The detailed listen (library::tone), by file; NULL when it couldn't be
-- heard. Kept apart from `sound`, so changing your mind loses nothing.
CREATE TABLE IF NOT EXISTS tone (
    path TEXT PRIMARY KEY,
    mtime INTEGER NOT NULL,
    features BLOB
);
-- Each song's shape (library::shape), by file: kept for songs that were
-- played. Heard again when the file changes (mtime).
CREATE TABLE IF NOT EXISTS shape (
    path TEXT PRIMARY KEY,
    mtime INTEGER NOT NULL,
    shape BLOB NOT NULL
);
-- Songs an add-on had nothing better for (library::upgrade), so they aren't
-- asked about again for a while. Losing this only means asking again.
CREATE TABLE IF NOT EXISTS upgrade_checks (
    video_id TEXT PRIMARY KEY,
    checked_at INTEGER NOT NULL
);
-- Artists' pictures, by artist. `source`: found (by Raag), chosen (the
-- person's own, kept in `image`) or cover (show a song's cover).
CREATE TABLE IF NOT EXISTS artist_pictures (
    key TEXT PRIMARY KEY,
    source TEXT NOT NULL,
    cover_key TEXT,
    at INTEGER NOT NULL,
    image BLOB
);
-- Artists shown under another one (NULL: under the others on each song).
CREATE TABLE IF NOT EXISTS artist_merges (
    key TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    into_name TEXT
);
CREATE TABLE IF NOT EXISTS favs (path TEXT PRIMARY KEY, added_at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS playlists (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS playlist_tracks (
    playlist_id INTEGER NOT NULL,
    pos INTEGER NOT NULL,
    path TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS playlist_tracks_pl ON playlist_tracks(playlist_id, pos);
CREATE TABLE IF NOT EXISTS lyrics_cache (
    path TEXT PRIMARY KEY,
    lrc TEXT,
    stretched INTEGER NOT NULL DEFAULT 0,
    checked_at INTEGER NOT NULL
);
";

/// Columns that came after the first release: table, name and type. New ones
/// go at the end; nothing here is ever taken out.
const LATER: [(&str, &str, &str); 8] = [
    // Where downloaded lyrics came from ("LRCLIB", an add-on's name). Older
    // rows have none: they're all LRCLIB.
    ("lyrics_cache", "source", "TEXT"),
    ("tracks", "genre", "TEXT"),
    ("tracks", "mood", "TEXT"),
    ("tracks", "bpm", "INTEGER"),
    ("tracks", "language", "TEXT"),
    ("tracks", "disc_no", "INTEGER"),
    // How long the song's sound is and whose idea it was: older plays don't
    // say, and nobody guesses.
    ("plays", "length_ms", "INTEGER"),
    ("plays", "picked_by", "TEXT"),
];

/// The columns of `LATER` this database doesn't have yet.
fn missing(conn: &Connection) -> rusqlite::Result<Vec<(&'static str, &'static str, &'static str)>> {
    let mut has = conn.prepare("SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2")?;
    let mut out = Vec::new();
    for later in LATER {
        if !has.exists([later.0, later.1])? {
            out.push(later);
        }
    }
    Ok(out)
}

/// Bring an older database up to date, all of it or none of it: whatever
/// interrupts this, the next open finds the columns still missing and
/// starts again. It asks which columns are there instead of keeping a
/// version number, so databases left half-way by older Raags heal too.
fn upgrade(conn: &Connection) -> Result<()> {
    if missing(conn)?.is_empty() {
        return Ok(());
    }
    let all = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    // Asked again now that nobody else can write: another part of Raag may
    // have just done it.
    let missing = missing(&all)?;
    for (table, column, kind) in &missing {
        all.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {kind}"))?;
    }
    // Songs' new details are in their files: read them again, once.
    if missing.iter().any(|(table, ..)| *table == "tracks") {
        all.execute("UPDATE tracks SET mtime = 0", [])?;
    }
    all.commit()?;
    Ok(())
}

/// Lyrics looked up online for a song.
#[derive(Debug, Clone)]
pub struct CachedLyrics {
    /// Timed LRC, or plain text; `None` when the lookup found nothing.
    pub text: Option<String>,
    /// Timed for another version (slowed, sped up) and stretched to fit.
    pub stretched: bool,
    pub checked_at: i64,
    /// "LRCLIB", or an add-on's name.
    pub source: String,
}

impl CachedLyrics {
    /// What `Lyrics::load` takes: the text, stretched, and where it's from.
    pub fn online(&self) -> Option<super::lyrics::Online<'_>> {
        Some(super::lyrics::Online {
            text: self.text.as_deref()?,
            stretched: self.stretched,
            source: &self.source,
        })
    }
}

/// A track row as stored. Smart fields are derived at load time, so
/// improving the heuristics never needs a rescan.
#[derive(Debug, Clone, Default)]
pub struct TrackRow {
    pub id: i64,
    pub path: String,
    pub mtime: i64,
    pub size: i64,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track_no: Option<u32>,
    pub track_total: Option<u32>,
    pub disc_no: Option<u32>,
    pub year: Option<i32>,
    pub duration_ms: u64,
    pub bitrate: u32,
    pub lyrics: Option<String>,
    pub source_id: Option<String>,
    pub cover_key: Option<String>,
    pub palette: Option<String>,
    pub added_at: i64,
    /// Genres as tagged ("Punjabi; Hip Hop"), mood, beats per minute and
    /// language, when the file says.
    pub genre: Option<String>,
    pub mood: Option<String>,
    pub bpm: Option<u32>,
    pub language: Option<String>,
}

fn tone_from_blob(blob: &[u8]) -> Option<super::tone::Tone> {
    let mut features = [0.0; super::tone::FEATURES];
    if blob.len() != 4 * features.len() {
        return None;
    }
    for (f, b) in features.iter_mut().zip(blob.as_chunks::<4>().0) {
        *f = f32::from_le_bytes(*b);
    }
    Some(super::tone::Tone { features })
}

/// Whose idea a song was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickedBy {
    /// The person's: they pressed that very song, or queued it.
    You,
    /// It came along in an album or list they started.
    List,
    /// A shuffle's turn.
    Shuffle,
    /// Raag's: a radio, a mix, a shelf on Home, or playing on by itself.
    Raag,
}

impl PickedBy {
    fn name(self) -> &'static str {
        match self {
            PickedBy::You => "you",
            PickedBy::List => "list",
            PickedBy::Shuffle => "shuffle",
            PickedBy::Raag => "raag",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlayRow {
    pub track_id: i64,
    pub ts: i64,
    /// Part of the history, though nothing reads it back just now.
    #[allow(dead_code)]
    pub listened_ms: u64,
    pub completed: bool,
    pub skipped: bool,
}

pub struct Db {
    conn: Connection,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))?;
        // Don't wait for the disk after every little write: with WAL, a
        // power cut can lose the last moments, never the database.
        conn.execute_batch("PRAGMA synchronous=NORMAL")?;
        conn.execute_batch(SCHEMA)?;
        upgrade(&conn)?;
        // Lyrics looked up while an online lookup always failed
        // (signed in, before 2026-11-20): forget what came back empty or
        // untimed, once, so the next lookup asks again.
        let rechecked: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'lyrics.recheck'",
                [],
                |r| r.get(0),
            )
            .ok();
        if rechecked.as_deref() != Some("1") {
            conn.execute_batch(
                "BEGIN IMMEDIATE;
                 DELETE FROM lyrics_cache WHERE lrc IS NULL OR lrc NOT LIKE '[%';
                 INSERT OR REPLACE INTO settings (key, value) VALUES ('lyrics.recheck', '1');
                 COMMIT;",
            )?;
        }
        Ok(Db { conn })
    }

    pub fn begin(&self) -> Result<()> {
        self.conn.execute_batch("BEGIN")?;
        Ok(())
    }

    pub fn commit(&self) -> Result<()> {
        self.conn.execute_batch("COMMIT")?;
        Ok(())
    }

    pub fn load_tracks(&self) -> Result<Vec<TrackRow>> {
        let mut st = self.conn.prepare(
            "SELECT id, path, mtime, size, title, artist, album, album_artist, track_no, track_total,
                    year, duration_ms, bitrate, lyrics, source_id, cover_key, palette, added_at,
                    genre, mood, bpm, language, disc_no
             FROM tracks",
        )?;
        let rows = st.query_map([], |r| {
            Ok(TrackRow {
                id: r.get(0)?,
                path: r.get(1)?,
                mtime: r.get(2)?,
                size: r.get(3)?,
                title: r.get(4)?,
                artist: r.get(5)?,
                album: r.get(6)?,
                album_artist: r.get(7)?,
                track_no: r.get(8)?,
                track_total: r.get(9)?,
                year: r.get(10)?,
                duration_ms: r.get::<_, i64>(11)? as u64,
                bitrate: r.get::<_, i64>(12)? as u32,
                lyrics: r.get(13)?,
                source_id: r.get(14)?,
                cover_key: r.get(15)?,
                palette: r.get(16)?,
                added_at: r.get(17)?,
                genre: r.get(18)?,
                mood: r.get(19)?,
                bpm: r.get(20)?,
                language: r.get(21)?,
                disc_no: r.get(22)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// path → (id, mtime, size)
    pub fn file_index(&self) -> Result<HashMap<String, (i64, i64, i64)>> {
        let mut st = self
            .conn
            .prepare("SELECT path, id, mtime, size FROM tracks")?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?)))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Each cover the songs have, with the songs that have it.
    pub fn songs_by_cover(&self) -> Result<HashMap<String, Vec<String>>> {
        let mut st = self
            .conn
            .prepare("SELECT cover_key, path FROM tracks WHERE cover_key IS NOT NULL")?;
        let mut all: HashMap<String, Vec<String>> = HashMap::new();
        for row in st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (key, path) = row?;
            all.entry(key).or_default().push(path);
        }
        Ok(all)
    }

    pub fn upsert(&self, t: &TrackRow) -> Result<i64> {
        let id = self.conn.query_row(
            "INSERT INTO tracks (path, mtime, size, title, artist, album, album_artist, track_no,
                 track_total, year, duration_ms, bitrate, lyrics, source_id, cover_key, palette, added_at,
                 genre, mood, bpm, language, disc_no)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
                 ?18, ?19, ?20, ?21, ?22)
             ON CONFLICT(path) DO UPDATE SET
                 mtime = excluded.mtime, size = excluded.size, title = excluded.title,
                 artist = excluded.artist, album = excluded.album, album_artist = excluded.album_artist,
                 track_no = excluded.track_no, track_total = excluded.track_total, year = excluded.year,
                 duration_ms = excluded.duration_ms, bitrate = excluded.bitrate, lyrics = excluded.lyrics,
                 source_id = excluded.source_id, cover_key = excluded.cover_key, palette = excluded.palette,
                 genre = excluded.genre, mood = excluded.mood, bpm = excluded.bpm,
                 language = excluded.language, disc_no = excluded.disc_no
             RETURNING id",
            params![
                t.path,
                t.mtime,
                t.size,
                t.title,
                t.artist,
                t.album,
                t.album_artist,
                t.track_no,
                t.track_total,
                t.year,
                t.duration_ms as i64,
                t.bitrate as i64,
                t.lyrics,
                t.source_id,
                t.cover_key,
                t.palette,
                t.added_at,
                t.genre,
                t.mood,
                t.bpm,
                t.language,
                t.disc_no
            ],
            |r| r.get(0),
        )?;
        Ok(id)
    }

    /// A file was moved: keep its id (and so its plays), favourite and lyrics.
    pub fn move_track(&self, id: i64, old: &str, new: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE tracks SET path = ?2 WHERE id = ?1",
            params![id, new],
        )?;
        self.conn.execute(
            "UPDATE OR REPLACE favs SET path = ?2 WHERE path = ?1",
            params![old, new],
        )?;
        self.conn.execute(
            "UPDATE OR REPLACE lyrics_cache SET path = ?2 WHERE path = ?1",
            params![old, new],
        )?;
        self.conn.execute(
            "UPDATE playlist_tracks SET path = ?2 WHERE path = ?1",
            params![old, new],
        )?;
        Ok(())
    }

    /// Bytes of music on disk.
    pub fn library_bytes(&self) -> u64 {
        self.conn
            .query_row("SELECT COALESCE(SUM(size), 0) FROM tracks", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0)
            .max(0) as u64
    }

    /// Shrink the file when more than half of it is empty pages (many rows
    /// went away). Takes a moment on a big file; scans run off the main
    /// thread.
    pub fn compact_if_sparse(&self) {
        let pragma = |name: &str| -> i64 {
            self.conn
                .query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
                .unwrap_or(0)
        };
        let (pages, free) = (pragma("page_count"), pragma("freelist_count"));
        if pages > 1000
            && free * 2 > pages
            && let Err(e) = self.conn.execute_batch("VACUUM")
        {
            crate::log::warn(&format!("couldn’t compact the library: {e}"));
        }
    }

    /// Rebuild the index from the folders: the next scan reads every file
    /// again (ids, and so plays and favourites, stay).
    pub fn forget_index(&self) {
        let _ = self.conn.execute("UPDATE tracks SET mtime = 0", []);
    }

    pub fn delete_track(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM tracks WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn palette_for_cover(&self, key: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT palette FROM tracks WHERE cover_key = ?1 AND palette IS NOT NULL LIMIT 1",
                [key],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    /// Keep a play. `length_ms` (0: not known) and `by` are only kept, for
    /// learning from later: nothing weighs them yet.
    pub fn insert_play(&self, p: &PlayRow, length_ms: u64, by: Option<PickedBy>) {
        let r = self.conn.execute(
            "INSERT INTO plays (track_id, ts, listened_ms, completed, skipped, length_ms, picked_by)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                p.track_id,
                p.ts,
                p.listened_ms as i64,
                p.completed,
                p.skipped,
                (length_ms > 0).then_some(length_ms as i64),
                by.map(PickedBy::name)
            ],
        );
        if let Err(e) = r {
            crate::log::warn(&format!("could not record play: {e}"));
        }
    }

    pub fn load_plays(&self) -> Result<Vec<PlayRow>> {
        let mut st = self.conn.prepare(
            "SELECT track_id, ts, listened_ms, completed, skipped FROM plays ORDER BY ts",
        )?;
        let rows = st.query_map([], |r| {
            Ok(PlayRow {
                track_id: r.get(0)?,
                ts: r.get(1)?,
                listened_ms: r.get::<_, i64>(2)?.max(0) as u64,
                completed: r.get(3)?,
                skipped: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// When songs were played since `since`, without the skipped ones.
    pub fn heard_since(&self, since: i64) -> Vec<i64> {
        let st = self
            .conn
            .prepare("SELECT ts FROM plays WHERE ts >= ?1 AND skipped = 0");
        let Ok(mut st) = st else { return vec![] };
        st.query_map([since], |r| r.get(0))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    /// One song's plays, oldest first.
    pub fn plays_of(&self, track_id: i64) -> Vec<PlayRow> {
        let st = self.conn.prepare_cached(
            "SELECT ts, listened_ms, completed, skipped FROM plays WHERE track_id = ?1 ORDER BY ts",
        );
        let Ok(mut st) = st else { return vec![] };
        st.query_map([track_id], |r| {
            Ok(PlayRow {
                track_id,
                ts: r.get(0)?,
                listened_ms: r.get::<_, i64>(1)?.max(0) as u64,
                completed: r.get(2)?,
                skipped: r.get(3)?,
            })
        })
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
    }

    /// Favourites are keyed by path so they survive rescans.
    pub fn load_favs(&self) -> Vec<String> {
        let Ok(mut st) = self.conn.prepare("SELECT path FROM favs") else {
            return vec![];
        };
        st.query_map([], |r| r.get(0))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    pub fn set_fav(&self, path: &str, on: bool, now: i64) {
        let r = if on {
            self.conn.execute(
                "INSERT OR IGNORE INTO favs (path, added_at) VALUES (?1, ?2)",
                params![path, now],
            )
        } else {
            self.conn
                .execute("DELETE FROM favs WHERE path = ?1", [path])
        };
        if let Err(e) = r {
            crate::log::warn(&format!("could not save favourite: {e}"));
        }
    }

    /// Downloaded lyrics for a file, if it was ever looked up.
    pub fn cached_lyrics(&self, path: &str) -> Option<CachedLyrics> {
        self.conn
            .query_row(
                "SELECT lrc, stretched, checked_at, source FROM lyrics_cache WHERE path = ?1",
                [path],
                |r| {
                    Ok(CachedLyrics {
                        text: r.get(0)?,
                        stretched: r.get(1)?,
                        checked_at: r.get(2)?,
                        source: r
                            .get::<_, Option<String>>(3)?
                            .unwrap_or_else(|| "LRCLIB".into()),
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
    }

    /// Every downloaded lyrics text, by song path (for lyrics search).
    pub fn all_cached_lyrics(&self) -> std::collections::HashMap<String, String> {
        let Ok(mut st) = self
            .conn
            .prepare("SELECT path, lrc FROM lyrics_cache WHERE lrc IS NOT NULL")
        else {
            return Default::default();
        };
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    /// `found`: the lyrics (timed LRC or plain text), whether they were
    /// stretched to fit, and where they came from; `None` when the lookup
    /// found nothing.
    pub fn cache_lyrics(&self, path: &str, found: Option<(&str, bool, &str)>, now: i64) {
        let (lrc, stretched, source) = match found {
            Some((l, s, from)) => (Some(l), s, Some(from)),
            None => (None, false, None),
        };
        let _ = self.conn.execute(
            "INSERT INTO lyrics_cache (path, lrc, stretched, checked_at, source) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(path) DO UPDATE SET lrc = excluded.lrc, stretched = excluded.stretched,
                 checked_at = excluded.checked_at, source = excluded.source",
            params![path, lrc, stretched, now, source],
        );
    }

    /// Playlists in the order they were made: (id, name, song paths in order).
    /// Songs are kept by path, like favourites, so they survive rescans.
    pub fn load_playlists(&self) -> Vec<(i64, String, Vec<String>)> {
        let Ok(mut st) = self
            .conn
            .prepare("SELECT id, name FROM playlists ORDER BY created_at, id")
        else {
            return vec![];
        };
        let lists: Vec<(i64, String)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default();
        lists
            .into_iter()
            .map(|(id, name)| {
                let paths = self
                    .conn
                    .prepare("SELECT path FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY pos")
                    .and_then(|mut st| {
                        st.query_map([id], |r| r.get(0))
                            .map(|rows| rows.flatten().collect())
                    })
                    .unwrap_or_default();
                (id, name, paths)
            })
            .collect()
    }

    /// Every remembered artist picture, by the artist's key, without the
    /// person's own files (see `artist_image`): those can be large.
    pub fn artist_pictures(&self) -> Vec<(String, ArtistPicture)> {
        let Ok(mut st) = self
            .conn
            .prepare("SELECT key, source, cover_key, at FROM artist_pictures")
        else {
            return Vec::new();
        };
        st.query_map([], |r| {
            Ok((
                r.get(0)?,
                ArtistPicture {
                    source: r.get(1)?,
                    cover_key: r.get(2)?,
                    at: r.get(3)?,
                    image: None,
                },
            ))
        })
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
    }

    /// The file the person chose as an artist's picture.
    pub fn artist_image(&self, key: &str) -> Option<Vec<u8>> {
        self.conn
            .query_row(
                "SELECT image FROM artist_pictures WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .ok()
            .flatten()
    }

    /// Remember an artist's picture, or forget it.
    pub fn save_artist_picture(&self, key: &str, p: Option<&ArtistPicture>) {
        let _ = match p {
            Some(p) => self.conn.execute(
                "INSERT OR REPLACE INTO artist_pictures (key, source, cover_key, at, image)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![key, p.source, p.cover_key, p.at, p.image],
            ),
            None => self
                .conn
                .execute("DELETE FROM artist_pictures WHERE key = ?1", [key]),
        };
    }

    /// Artists shown under another: (name, under whom). Nobody in particular
    /// means under the others on each song.
    pub fn artist_merges(&self) -> Vec<(String, Option<String>)> {
        let Ok(mut st) = self
            .conn
            .prepare("SELECT name, into_name FROM artist_merges ORDER BY name COLLATE NOCASE")
        else {
            return Vec::new();
        };
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    pub fn merge_artist(&self, name: &str, into: Option<&str>) {
        let _ = self.conn.execute(
            "INSERT OR REPLACE INTO artist_merges (key, name, into_name) VALUES (?1, ?2, ?3)",
            params![crate::smart::names::key(name), name, into],
        );
    }

    pub fn separate_artist(&self, name: &str) {
        let _ = self.conn.execute(
            "DELETE FROM artist_merges WHERE key = ?1",
            [crate::smart::names::key(name)],
        );
    }

    pub fn create_playlist(&self, name: &str, now: i64) -> Option<i64> {
        self.conn
            .query_row(
                "INSERT INTO playlists (name, created_at) VALUES (?1, ?2) RETURNING id",
                params![name, now],
                |r| r.get(0),
            )
            .ok()
    }

    pub fn rename_playlist(&self, id: i64, name: &str) {
        let _ = self.conn.execute(
            "UPDATE playlists SET name = ?2 WHERE id = ?1",
            params![id, name],
        );
    }

    pub fn delete_playlist(&self, id: i64) {
        let _ = self
            .conn
            .execute("DELETE FROM playlist_tracks WHERE playlist_id = ?1", [id]);
        let _ = self
            .conn
            .execute("DELETE FROM playlists WHERE id = ?1", [id]);
    }

    /// Replace a playlist's songs (small lists: rewriting is simplest).
    pub fn set_playlist_tracks(&self, id: i64, paths: &[String]) {
        let r: rusqlite::Result<()> = (|| {
            let tx = self.conn.unchecked_transaction()?;
            tx.execute("DELETE FROM playlist_tracks WHERE playlist_id = ?1", [id])?;
            {
                let mut st = tx.prepare(
                    "INSERT INTO playlist_tracks (playlist_id, pos, path) VALUES (?1, ?2, ?3)",
                )?;
                for (i, p) in paths.iter().enumerate() {
                    st.execute(params![id, i as i64, p])?;
                }
            }
            tx.commit()
        })();
        if let Err(e) = r {
            crate::log::warn(&format!("could not save playlist: {e}"));
        }
    }

    /// Every song's sound that has been measured: (track id, sound).
    pub fn load_sounds(&self) -> Vec<(i64, super::Sound)> {
        let Ok(mut st) = self.conn.prepare(
            "SELECT t.id, s.tempo, s.energy, s.brightness FROM tracks t
             JOIN sound s ON s.path = t.path AND s.mtime = t.mtime
             WHERE s.tempo IS NOT NULL",
        ) else {
            return vec![];
        };
        st.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                super::Sound {
                    tempo: r.get::<_, f64>(1)? as f32,
                    energy: r.get::<_, f64>(2)? as f32,
                    brightness: r.get::<_, f64>(3)? as f32,
                },
            ))
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }

    /// Songs not heard yet (or changed since): (id, path, mtime, duration).
    pub fn unheard(&self) -> Vec<(i64, String, i64, u64)> {
        let Ok(mut st) = self.conn.prepare(
            "SELECT t.id, t.path, t.mtime, t.duration_ms FROM tracks t
             LEFT JOIN sound s ON s.path = t.path
             WHERE (s.path IS NULL OR s.mtime != t.mtime) AND t.mtime != 0
             ORDER BY t.added_at DESC",
        ) else {
            return vec![];
        };
        st.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get::<_, i64>(3)?.max(0) as u64,
            ))
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }

    /// Every song's detailed listen: (track id, tone).
    pub fn load_tones(&self) -> Vec<(i64, super::tone::Tone)> {
        let Ok(mut st) = self.conn.prepare(
            "SELECT t.id, s.features FROM tracks t
             JOIN tone s ON s.path = t.path AND s.mtime = t.mtime
             WHERE s.features IS NOT NULL",
        ) else {
            return vec![];
        };
        st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?)))
            .map(|rows| {
                rows.filter_map(Result::ok)
                    .filter_map(|(id, blob)| Some((id, tone_from_blob(&blob)?)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Songs without a detailed listen yet (or changed since):
    /// (id, path, mtime).
    pub fn unheard_tones(&self) -> Vec<(i64, String, i64)> {
        let Ok(mut st) = self.conn.prepare(
            "SELECT t.id, t.path, t.mtime FROM tracks t
             LEFT JOIN tone s ON s.path = t.path
             WHERE (s.path IS NULL OR s.mtime != t.mtime) AND t.mtime != 0
             ORDER BY t.added_at DESC",
        ) else {
            return vec![];
        };
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    pub fn save_tone(&self, path: &str, mtime: i64, tone: Option<super::tone::Tone>) {
        let blob = tone.map(|t| {
            t.features
                .iter()
                .flat_map(|f| f.to_le_bytes())
                .collect::<Vec<u8>>()
        });
        let _ = self.conn.execute(
            "INSERT OR REPLACE INTO tone (path, mtime, features) VALUES (?1, ?2, ?3)",
            rusqlite::params![path, mtime, blob],
        );
    }

    /// When the song at `path` last changed, and its shape if it was heard
    /// since.
    pub fn shape(&self, path: &str) -> (i64, Option<Vec<u8>>) {
        self.conn
            .query_row(
                "SELECT t.mtime, s.shape FROM tracks t
                 LEFT JOIN shape s ON s.path = t.path AND s.mtime = t.mtime
                 WHERE t.path = ?1",
                [path],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or((0, None))
    }

    pub fn save_shape(&self, path: &str, mtime: i64, shape: &[u8]) {
        let _ = self.conn.execute(
            "INSERT OR REPLACE INTO shape (path, mtime, shape) VALUES (?1, ?2, ?3)",
            rusqlite::params![path, mtime, shape],
        );
    }

    /// How many songs have a detailed listen, of how many.
    pub fn heard_tone_count(&self) -> (usize, usize) {
        self.conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM tracks t JOIN tone s
                           ON s.path = t.path AND s.mtime = t.mtime),
                        (SELECT COUNT(*) FROM tracks)",
                [],
                |r| Ok((r.get::<_, i64>(0)? as usize, r.get::<_, i64>(1)? as usize)),
            )
            .unwrap_or((0, 0))
    }

    /// How many songs have been heard, of how many.
    pub fn heard_count(&self) -> (usize, usize) {
        self.conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM tracks t JOIN sound s
                           ON s.path = t.path AND s.mtime = t.mtime),
                        (SELECT COUNT(*) FROM tracks)",
                [],
                |r| Ok((r.get::<_, i64>(0)? as usize, r.get::<_, i64>(1)? as usize)),
            )
            .unwrap_or((0, 0))
    }

    pub fn save_sound(&self, path: &str, mtime: i64, sound: Option<super::Sound>) {
        let _ = self.conn.execute(
            "INSERT OR REPLACE INTO sound (path, mtime, tempo, energy, brightness)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                path,
                mtime,
                sound.map(|s| s.tempo as f64),
                sound.map(|s| s.energy as f64),
                sound.map(|s| s.brightness as f64)
            ],
        );
    }

    /// Videos with nothing better, asked about since `since` (unix seconds).
    pub fn upgrade_checked(&self, since: i64) -> std::collections::HashSet<String> {
        let Ok(mut st) = self
            .conn
            .prepare("SELECT video_id FROM upgrade_checks WHERE checked_at >= ?1")
        else {
            return Default::default();
        };
        st.query_map([since], |r| r.get(0))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    pub fn note_upgrade_check(&self, video_id: &str, at: i64) {
        let _ = self.conn.execute(
            "INSERT INTO upgrade_checks (video_id, checked_at) VALUES (?1, ?2)
             ON CONFLICT(video_id) DO UPDATE SET checked_at = excluded.checked_at",
            params![video_id, at],
        );
    }

    pub fn setting(&self, key: &str) -> Option<String> {
        self.conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()
            .ok()
            .flatten()
    }

    /// Every stored (key, value), sorted by key.
    pub fn settings(&self) -> Vec<(String, String)> {
        let Ok(mut st) = self
            .conn
            .prepare("SELECT key, value FROM settings ORDER BY key")
        else {
            return Vec::new();
        };
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    pub fn delete_setting(&self, key: &str) {
        let _ = self
            .conn
            .execute("DELETE FROM settings WHERE key = ?1", [key]);
    }

    /// Several at once: all of them or none.
    pub fn set_settings(&self, all: &[(&str, &str)]) {
        let Ok(tx) = self.conn.unchecked_transaction() else {
            return;
        };
        for (key, value) in all {
            self.set_setting(key, value);
        }
        let _ = tx.commit();
    }

    pub fn set_setting(&self, key: &str, value: &str) {
        let _ = self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        );
    }
}

/// An artist's picture (see the `artist_pictures` table).
#[derive(Debug, Clone)]
pub struct ArtistPicture {
    pub source: String,
    /// In the cover cache; none when there's no picture to show.
    pub cover_key: Option<String>,
    pub at: i64,
    /// The person's own picture, to make the cached one from again.
    pub image: Option<Vec<u8>>,
}

impl ArtistPicture {
    /// The person decided this one.
    pub fn chosen(&self) -> bool {
        self.source != "found"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_file_chosen_for_an_artist() {
        let path = std::env::temp_dir().join(format!("raag-photo-test-{}.db", std::process::id()));
        let clean = || {
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
            }
        };
        clean();
        let db = Db::open(&path).unwrap();
        let p = ArtistPicture {
            source: "file".into(),
            cover_key: Some("abc".into()),
            at: 1,
            image: Some(vec![1, 2, 3]),
        };
        db.save_artist_picture("mira sol", Some(&p));
        // The list leaves the file out; it's read on its own.
        let all = db.artist_pictures();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].1.cover_key.as_deref(), Some("abc"));
        assert!(all[0].1.image.is_none());
        assert_eq!(db.artist_image("mira sol"), Some(vec![1, 2, 3]));
        assert_eq!(db.artist_image("nobody"), None);
        clean();
    }

    #[test]
    fn remembers_which_songs_had_nothing_better() {
        let path = std::env::temp_dir().join(format!("raag-checks-test-{}.db", std::process::id()));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
        let db = Db::open(&path).unwrap();
        db.note_upgrade_check("aaaaaaaaaaa", 100);
        db.note_upgrade_check("bbbbbbbbbbb", 500);
        db.note_upgrade_check("aaaaaaaaaaa", 200);
        assert_eq!(db.upgrade_checked(0).len(), 2);
        assert_eq!(db.upgrade_checked(300).len(), 1);
        assert!(db.upgrade_checked(300).contains("bbbbbbbbbbb"));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn old_plays_stay_and_new_ones_say_whose_idea_they_were() {
        let path = std::env::temp_dir().join(format!("raag-plays-test-{}.db", std::process::id()));
        let clean = || {
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
            }
        };
        clean();
        // As it was before those two columns.
        let old = Connection::open(&path).unwrap();
        old.execute_batch(SCHEMA).unwrap();
        old.execute_batch(
            "INSERT INTO plays (track_id, ts, listened_ms, completed, skipped)
             VALUES (1, 10, 900, 1, 0);",
        )
        .unwrap();
        drop(old);
        let play = PlayRow {
            track_id: 1,
            ts: 20,
            listened_ms: 5_000,
            completed: false,
            skipped: true,
        };
        Db::open(&path)
            .unwrap()
            .insert_play(&play, 60_000, Some(PickedBy::Raag));
        // Opened again: the columns are there already.
        let db = Db::open(&path).unwrap();
        assert_eq!(db.load_plays().unwrap().len(), 2);
        let mut st = db
            .conn
            .prepare("SELECT length_ms, picked_by FROM plays ORDER BY ts")
            .unwrap();
        let said: Vec<(Option<i64>, Option<String>)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(said, [(None, None), (Some(60_000), Some("raag".into()))]);
        drop(st);
        drop(db);
        clean();
    }

    #[test]
    fn playlists_keep_order_and_follow_moved_files() {
        let path =
            std::env::temp_dir().join(format!("raag-playlist-test-{}.db", std::process::id()));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
        let db = Db::open(&path).unwrap();
        let a = db.create_playlist("Road Trip", 1).unwrap();
        let b = db.create_playlist("Focus", 2).unwrap();
        db.set_playlist_tracks(
            a,
            &[
                "/m/one.m4a".into(),
                "/m/two.m4a".into(),
                "/m/three.m4a".into(),
            ],
        );
        db.set_playlist_tracks(
            a,
            &[
                "/m/three.m4a".into(),
                "/m/one.m4a".into(),
                "/m/two.m4a".into(),
            ],
        );
        db.rename_playlist(b, "Deep Focus");
        // Organize Library moved a file: the playlist follows it.
        db.conn.execute("INSERT INTO tracks (id, path, mtime, size, added_at) VALUES (7, '/m/one.m4a', 0, 0, 0)", []).unwrap();
        db.move_track(7, "/m/one.m4a", "/m/Artist/Album/01 One.m4a")
            .unwrap();

        let lists = db.load_playlists();
        assert_eq!(lists.len(), 2);
        assert_eq!(lists[0].1, "Road Trip");
        assert_eq!(
            lists[0].2,
            vec!["/m/three.m4a", "/m/Artist/Album/01 One.m4a", "/m/two.m4a"]
        );
        assert_eq!(lists[1].1, "Deep Focus");
        db.delete_playlist(a);
        assert_eq!(db.load_playlists().len(), 1);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    /// A database in a folder of its own, gone when dropped.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("raag-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }

        fn db(&self, name: &str) -> std::path::PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A first-release database with `songs` songs, a play, a favourite and
    /// a playlist, plus the later columns that `has` says it already got.
    fn old_database(path: &Path, songs: usize, has: impl Fn(usize) -> bool) {
        let conn = Connection::open(path).unwrap();
        conn.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))
            .unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        for (i, (table, column, _)) in LATER.iter().enumerate() {
            if has(i) {
                conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column}"))
                    .unwrap();
            }
        }
        conn.execute_batch(&format!(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {songs})
             INSERT INTO tracks (id, path, mtime, size, title, added_at)
             SELECT i, '/m/' || i || '.m4a', 5, 1, 'Song ' || i, 1 FROM n;
             INSERT INTO plays (track_id, ts, listened_ms, completed, skipped)
             VALUES (1, 10, 900, 1, 0);
             INSERT INTO favs VALUES ('/m/1.m4a', 1);
             INSERT INTO playlists VALUES (1, 'Road Trip', 1);
             INSERT INTO playlist_tracks VALUES (1, 0, '/m/1.m4a');"
        ))
        .unwrap();
    }

    /// Everything is still there, and every later column can be read.
    fn assert_whole(db: &Db, songs: usize, what: &str) {
        let tracks = db.load_tracks();
        assert!(tracks.is_ok(), "{what}: {:?}", tracks.err());
        assert_eq!(tracks.unwrap().len(), songs, "{what}");
        assert_eq!(db.load_plays().unwrap().len(), 1, "{what}");
        assert_eq!(db.load_playlists()[0].2, ["/m/1.m4a"], "{what}");
        for (table, column, _) in LATER {
            let read = db.conn.prepare(&format!("SELECT {column} FROM {table}"));
            assert!(read.is_ok(), "{what}: no {table}.{column}");
        }
    }

    #[test]
    fn an_upgrade_that_was_cut_short_is_finished() {
        let dir = Scratch::new("upgrade-cut-test");
        let path = dir.db("library.db");
        // Genre arrived, then the lights went out.
        old_database(&path, 3, |i| LATER[i].1 == "genre");
        let db = Db::open(&path).unwrap();
        assert_whole(&db, 3, "genre only");
        // Their tags are read again, once.
        assert!(db.load_tracks().unwrap().iter().all(|t| t.mtime == 0));
        db.conn.execute("UPDATE tracks SET mtime = 9", []).unwrap();
        drop(db);
        let db = Db::open(&path).unwrap();
        assert!(db.load_tracks().unwrap().iter().all(|t| t.mtime == 9));
    }

    #[test]
    fn every_half_way_database_opens() {
        let dir = Scratch::new("upgrade-every-test");
        for has in 0..1usize << LATER.len() {
            let path = dir.db(&format!("{has}.db"));
            old_database(&path, 2, |i| has & (1 << i) != 0);
            let db = Db::open(&path).unwrap();
            assert_whole(&db, 2, &format!("columns {has:08b}"));
        }
    }

    #[test]
    fn many_can_open_an_old_database_at_once() {
        let dir = Scratch::new("upgrade-crowd-test");
        for round in 0..10 {
            let path = dir.db(&format!("{round}.db"));
            old_database(&path, 500, |_| false);
            let start = std::sync::Barrier::new(16);
            std::thread::scope(|s| {
                for _ in 0..16 {
                    s.spawn(|| {
                        start.wait();
                        assert_whole(&Db::open(&path).unwrap(), 500, "in a crowd");
                    });
                }
            });
        }
    }

    /// Stress: Raag is killed at any moment of an upgrade, again and again,
    /// and the library is whole each time.
    #[test]
    #[ignore]
    fn being_killed_during_an_upgrade_loses_nothing() {
        const SONGS: usize = 20_000;
        const VICTIM: &str = "RAAG_TEST_UPGRADE_VICTIM";
        if let Some(path) = std::env::var_os(VICTIM) {
            let _ = Db::open(Path::new(&path));
            return;
        }
        let dir = Scratch::new("upgrade-kill-test");
        let fresh = dir.db("fresh.db");
        old_database(&fresh, SONGS, |_| false);
        let (mut before, mut after) = (0, 0);
        for round in 0..150u64 {
            let path = dir.db("library.db");
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
            }
            std::fs::copy(&fresh, &path).unwrap();
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["being_killed_during_an_upgrade", "--ignored"])
                .env(VICTIM, &path)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap();
            std::thread::sleep(Duration::from_micros(round * 400));
            let _ = child.kill();
            let _ = child.wait();
            let left = Connection::open(&path).unwrap();
            match left.prepare("SELECT language FROM tracks").is_ok() {
                true => after += 1,
                false => before += 1,
            }
            drop(left);
            assert_whole(&Db::open(&path).unwrap(), SONGS, &format!("round {round}"));
        }
        println!("killed before it was done: {before}, after: {after}");
    }
}
