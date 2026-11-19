//! The in-memory library: raw rows turned into clean, de-duplicated tracks
//! with canonical artists and grouped versions.

pub mod db;
pub mod import;
pub mod lrclib;
pub mod lyrics;
pub mod lyrics_index;
pub mod organize;
pub mod scanner;
pub mod watcher;

use std::collections::HashMap;
use std::path::PathBuf;

use crate::color::Palette;
use crate::smart::names;
use db::TrackRow;

#[derive(Debug, Clone)]
pub struct Track {
    pub id: i64,
    pub path: PathBuf,
    /// Clean display title (no "(Lofi)", no "feat.").
    pub title: String,
    pub versions: Vec<String>,
    pub note: Option<String>,
    /// Canonical individual artists, main credit first, then featured.
    pub artists: Vec<String>,
    pub album: String,
    pub album_artist: Option<String>,
    pub track_no: u32,
    pub year: Option<i32>,
    pub duration_ms: u64,
    pub bitrate: u32,
    pub lyrics: Option<String>,
    pub cover_key: Option<String>,
    pub palette: Palette,
    pub added_at: i64,
    pub is_single: bool,
    /// Same song across versions (original, lofi, remix...).
    pub group: usize,
    /// Set when this file is a copy of another track.
    pub duplicate_of: Option<i64>,
    pub song_key: String,
    source_id: Option<String>,
    alt_key: Option<String>,
    quality: (u32, i64),
}

impl Track {
    pub fn artist_line(&self) -> String {
        names::join_artists(&self.artists)
    }

    pub fn primary_artist(&self) -> &str {
        self.artists.first().map(String::as_str).unwrap_or("")
    }

    /// Streamed from YouTube Music, not a file on disk.
    pub fn is_online(&self) -> bool {
        self.id < 0
    }

    /// The YouTube video this came from (tags of downloads, or the stream).
    pub fn video_id(&self) -> Option<&str> {
        self.source_id.as_deref()
    }

    /// A song from YouTube Music, playable by streaming.
    pub fn online(
        video_id: &str,
        title: &str,
        artists: Vec<String>,
        album: Option<String>,
        duration_ms: u64,
    ) -> Track {
        let p = names::parse_title(title);
        let mut artists = artists;
        for f in &p.featured {
            if !artists.iter().any(|a| names::key(a) == names::key(f)) {
                artists.push(f.clone());
            }
        }
        let album = album.unwrap_or_default();
        let song_key = names::key(&p.base);
        Track {
            id: online_id(video_id),
            path: PathBuf::from(format!("ytm:{video_id}")),
            is_single: album.is_empty() || names::key(&album) == song_key,
            title: p.base,
            versions: p.versions,
            note: p.note,
            artists,
            album,
            album_artist: None,
            track_no: 1,
            year: None,
            duration_ms,
            bitrate: 0,
            lyrics: None,
            cover_key: None,
            palette: Palette::default(),
            added_at: 0,
            group: usize::MAX,
            duplicate_of: None,
            song_key,
            source_id: Some(video_id.to_string()),
            alt_key: None,
            quality: (0, 0),
        }
    }

    pub fn uri(&self) -> Option<String> {
        if self.is_online() {
            return None;
        }
        gtk::glib::filename_to_uri(&self.path, None)
            .ok()
            .map(|u| u.to_string())
    }

    /// "M4A · 274 kbps"
    pub fn format(&self) -> String {
        if self.is_online() {
            return "Streaming from YouTube Music".into();
        }
        let ext = self
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_uppercase();
        if self.bitrate > 0 {
            format!("{ext} · {} kbps", self.bitrate)
        } else {
            ext
        }
    }

    pub fn is_chill(&self) -> bool {
        self.versions.iter().any(|v| {
            matches!(
                v.as_str(),
                "Lofi" | "Slowed" | "Reverb" | "Acoustic" | "Unplugged"
            )
        })
    }

    pub fn is_remix(&self) -> bool {
        self.versions
            .iter()
            .any(|v| matches!(v.as_str(), "Mashup" | "Remix" | "Sped Up" | "Nightcore"))
    }

    /// How well this song matches a search (fuzzy; see `smart::search`):
    /// None if it doesn't, higher is closer. The title counts most, then
    /// the artists, the album, and versions ("Remix") or notes.
    pub fn search_score(&self, q: &crate::smart::search::Query) -> Option<f32> {
        let extra = format!(
            "{} {}",
            self.versions.join(" "),
            self.note.as_deref().unwrap_or("")
        );
        let artists = self.artists.join(" ");
        let score = q.score(&[
            (&self.title, 3.0),
            (&artists, 2.0),
            (&self.album, 1.5),
            (&extra, 1.0),
        ]);
        // Punjabi and Hindi names can be typed in English too.
        let indic = format!("{} {} {}", self.title, artists, self.album);
        if score.is_none() && crate::smart::translit::has_indic(&indic) {
            let latin = |s: &str| crate::smart::translit::to_latin(s);
            return q.score(&[
                (&latin(&self.title), 2.8),
                (&latin(&artists), 1.8),
                (&latin(&self.album), 1.4),
            ]);
        }
        score
    }
}

#[derive(Debug, Clone)]
pub struct Artist {
    pub name: String,
    pub tracks: Vec<i64>,
    /// Artists they share credits with, most frequent first.
    pub collaborators: Vec<(String, usize)>,
}

#[derive(Debug, Clone)]
pub struct Album {
    pub key: String,
    pub title: String,
    pub artist: String,
    /// In track order.
    pub tracks: Vec<i64>,
    pub year: Option<i32>,
    pub is_single: bool,
    /// Newest file in the album.
    pub added_at: i64,
}

#[derive(Default)]
pub struct Library {
    pub tracks: Vec<Track>,
    index: HashMap<i64, usize>,
    pub artists: Vec<Artist>,
    artist_index: HashMap<String, usize>,
    pub albums: Vec<Album>,
    album_index: HashMap<String, usize>,
    /// YouTube video id → local track, to spot songs already downloaded.
    by_video: HashMap<String, i64>,
    by_path: HashMap<std::path::PathBuf, i64>,
    /// Songs being streamed from YouTube Music (negative ids).
    pub online: HashMap<i64, Track>,
}

impl Library {
    pub fn get(&self, id: i64) -> Option<&Track> {
        match self.index.get(&id) {
            Some(&i) => Some(&self.tracks[i]),
            None => self.online.get(&id),
        }
    }

    /// The downloaded copy of a YouTube video, if there is one.
    pub fn local_for_video(&self, video_id: &str) -> Option<i64> {
        self.by_video.get(video_id).copied()
    }

    pub fn id_for_path(&self, path: &std::path::Path) -> Option<i64> {
        self.by_path.get(path).copied()
    }

    /// Tracks worth showing: everything except duplicate copies.
    pub fn visible(&self) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(|t| t.duplicate_of.is_none())
    }

    pub fn artist(&self, name: &str) -> Option<&Artist> {
        self.artist_index
            .get(&names::key(name))
            .map(|&i| &self.artists[i])
    }

    pub fn album(&self, key: &str) -> Option<&Album> {
        self.album_index.get(key).map(|&i| &self.albums[i])
    }

    pub fn album_of(&self, t: &Track) -> Option<&Album> {
        self.album(&album_key(t))
    }

    pub fn build(rows: Vec<TrackRow>) -> Library {
        // 1. Parse titles and credits.
        let mut parsed = Vec::with_capacity(rows.len());
        let mut spellings: HashMap<String, HashMap<String, usize>> = HashMap::new();
        for row in &rows {
            let raw_title = row.title.clone().unwrap_or_else(|| "Unknown".into());
            let p = names::parse_title(&raw_title);
            let mut credits = row
                .artist
                .as_deref()
                .or(row.album_artist.as_deref())
                .map(names::split_artists)
                .unwrap_or_default();
            for f in &p.featured {
                if !credits.iter().any(|c| names::key(c) == names::key(f)) {
                    credits.push(f.clone());
                }
            }
            for c in &credits {
                *spellings
                    .entry(names::key(c))
                    .or_default()
                    .entry(c.clone())
                    .or_default() += 1;
            }
            parsed.push((p, credits, raw_title));
        }

        // 2. Canonical artist names, merging near-identical spellings
        //    ("Gurlez Akhtar" / "Gurlej Akhtar") when the names are long
        //    enough that a one-letter difference is surely a typo.
        let mut keys: Vec<(String, usize)> = spellings
            .iter()
            .map(|(k, m)| (k.clone(), m.values().sum()))
            .collect();
        keys.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let mut canon_key: HashMap<String, String> = HashMap::new();
        for (i, (k, _)) in keys.iter().enumerate() {
            let target = keys[..i]
                .iter()
                .find(|(other, _)| {
                    k.chars().count() >= 10
                        && canon_key.get(other) == Some(other)
                        && names::levenshtein(k, other) <= 1
                })
                .map(|(o, _)| o.clone())
                .unwrap_or_else(|| k.clone());
            canon_key.insert(k.clone(), target);
        }
        let display = |k: &str| -> String {
            let ck = canon_key.get(k).map(String::as_str).unwrap_or(k);
            spellings
                .get(ck)
                .and_then(|m| {
                    m.iter()
                        .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
                        .map(|(s, _)| s.clone())
                })
                .unwrap_or_else(|| k.to_string())
        };

        // 3. Build tracks.
        let mut tracks: Vec<Track> = Vec::with_capacity(rows.len());
        for (row, (p, credits, raw_title)) in rows.into_iter().zip(parsed) {
            let mut artists: Vec<String> = Vec::new();
            for c in credits {
                let name = display(&names::key(&c));
                if !artists.contains(&name) {
                    artists.push(name);
                }
            }
            let song_key = names::key(&p.base);
            let album = row.album.clone().unwrap_or_default();
            let album_key = names::key(&album);
            let is_single = row.track_total == Some(1)
                || album.is_empty()
                || album_key == song_key
                || album_key == names::key(&raw_title);
            tracks.push(Track {
                id: row.id,
                path: PathBuf::from(&row.path),
                title: p.base.clone(),
                versions: p.versions,
                note: p.note,
                artists,
                album,
                album_artist: row.album_artist.clone(),
                track_no: row.track_no.unwrap_or(1),
                year: row.year,
                duration_ms: row.duration_ms,
                bitrate: row.bitrate,
                lyrics: row.lyrics,
                cover_key: row.cover_key,
                palette: row
                    .palette
                    .as_deref()
                    .and_then(Palette::decode)
                    .unwrap_or_default(),
                added_at: row.added_at,
                is_single,
                group: 0,
                duplicate_of: None,
                song_key,
                source_id: row.source_id,
                alt_key: p.alt.map(|a| names::key(&a)),
                quality: (row.bitrate, row.size),
            });
        }

        mark_duplicates(&mut tracks);
        assign_groups(&mut tracks);

        let mut lib = Library {
            tracks,
            ..Default::default()
        };
        lib.tracks.sort_by_key(|a| a.title.to_lowercase());
        lib.index = lib
            .tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id, i))
            .collect();
        lib.by_video = lib
            .tracks
            .iter()
            .filter(|t| t.duplicate_of.is_none())
            .filter_map(|t| Some((t.source_id.clone()?, t.id)))
            .collect();
        lib.by_path = lib.tracks.iter().map(|t| (t.path.clone(), t.id)).collect();
        lib.build_artists();
        lib.build_albums();
        lib
    }

    fn build_albums(&mut self) {
        let mut map: HashMap<String, Album> = HashMap::new();
        for t in self.tracks.iter().filter(|t| t.duplicate_of.is_none()) {
            let key = album_key(t);
            let a = map.entry(key.clone()).or_insert_with(|| Album {
                key,
                title: if t.album.is_empty() {
                    t.title.clone()
                } else {
                    t.album.clone()
                },
                artist: t
                    .album_artist
                    .clone()
                    .unwrap_or_else(|| t.primary_artist().to_string()),
                tracks: vec![],
                year: t.year,
                is_single: true,
                added_at: 0,
            });
            a.tracks.push(t.id);
            a.added_at = a.added_at.max(t.added_at);
            a.year = a.year.or(t.year);
        }
        let mut albums: Vec<Album> = map
            .into_values()
            .map(|mut a| {
                a.tracks
                    .sort_by_key(|id| self.get(*id).map(|t| t.track_no).unwrap_or(0));
                a.is_single = a.tracks.len() == 1;
                a
            })
            .collect();
        albums.sort_by_key(|a| a.title.to_lowercase());
        self.album_index = albums
            .iter()
            .enumerate()
            .map(|(i, a)| (a.key.clone(), i))
            .collect();
        self.albums = albums;
    }

    fn build_artists(&mut self) {
        let mut map: HashMap<String, Artist> = HashMap::new();
        let mut collab: HashMap<String, HashMap<String, usize>> = HashMap::new();
        for t in self.tracks.iter().filter(|t| t.duplicate_of.is_none()) {
            for a in &t.artists {
                map.entry(names::key(a))
                    .or_insert_with(|| Artist {
                        name: a.clone(),
                        tracks: vec![],
                        collaborators: vec![],
                    })
                    .tracks
                    .push(t.id);
                for b in &t.artists {
                    if a != b {
                        *collab
                            .entry(names::key(a))
                            .or_default()
                            .entry(b.clone())
                            .or_default() += 1;
                    }
                }
            }
        }
        let mut artists: Vec<Artist> = map
            .into_iter()
            .map(|(k, mut a)| {
                let mut c: Vec<(String, usize)> =
                    collab.remove(&k).unwrap_or_default().into_iter().collect();
                c.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
                a.collaborators = c;
                a
            })
            .collect();
        artists.sort_by(|a, b| {
            b.tracks
                .len()
                .cmp(&a.tracks.len())
                .then(a.name.cmp(&b.name))
        });
        self.artist_index = artists
            .iter()
            .enumerate()
            .map(|(i, a)| (names::key(&a.name), i))
            .collect();
        self.artists = artists;
    }
}

/// Stable negative id for a streamed YouTube video.
pub fn online_id(video_id: &str) -> i64 {
    -((scanner::fnv1a(video_id.as_bytes()) >> 2) as i64) - 1
}

/// Tracks share an album when title and album artist match.
pub fn album_key(t: &Track) -> String {
    let artist = t
        .album_artist
        .as_deref()
        .unwrap_or_else(|| t.primary_artist());
    let title = if t.album.is_empty() {
        &t.title
    } else {
        &t.album
    };
    format!("{}|{}", names::key(title), names::key(artist))
}

/// Same YouTube video, or same song+version+artists with matching length.
fn mark_duplicates(tracks: &mut [Track]) {
    let mut buckets: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        let k = match &t.source_id {
            Some(id) => format!("yt:{id}"),
            None => {
                let mut a: Vec<String> = t.artists.iter().map(|a| names::key(a)).collect();
                a.sort();
                format!("{}|{}|{}", t.song_key, t.versions.join(","), a.join(","))
            }
        };
        buckets.entry(k).or_default().push(i);
    }
    for idxs in buckets.values().filter(|v| v.len() > 1) {
        let mut idxs = idxs.clone();
        // Best copy first: higher bitrate, then bigger file.
        idxs.sort_by(|&a, &b| tracks[b].quality.cmp(&tracks[a].quality));
        let keeper = idxs[0];
        for &i in &idxs[1..] {
            let close = tracks[i].duration_ms.abs_diff(tracks[keeper].duration_ms) <= 3000;
            if close || tracks[i].source_id.is_some() {
                tracks[i].duplicate_of = Some(tracks[keeper].id);
            }
        }
    }
}

/// Union-find over "same song": shared title key (or alt title) plus at
/// least one shared artist.
fn assign_groups(tracks: &mut [Track]) {
    let n = tracks.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let mut by_key: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        by_key.entry(t.song_key.as_str()).or_default().push(i);
    }
    let shares_artist = |a: &Track, b: &Track| a.artists.iter().any(|x| b.artists.contains(x));
    let mut unions = Vec::new();
    for (i, t) in tracks.iter().enumerate() {
        let mut cands: Vec<usize> = by_key.get(t.song_key.as_str()).cloned().unwrap_or_default();
        if let Some(alt) = &t.alt_key {
            cands.extend(by_key.get(alt.as_str()).cloned().unwrap_or_default());
        }
        for j in cands {
            if j != i && shares_artist(t, &tracks[j]) {
                unions.push((i, j));
            }
        }
    }
    for (a, b) in unions {
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        if ra != rb {
            parent[ra] = rb;
        }
    }
    for (i, t) in tracks.iter_mut().enumerate() {
        t.group = find(&mut parent, i);
    }
}
