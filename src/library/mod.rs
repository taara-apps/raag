//! The in-memory library: raw rows turned into clean, de-duplicated tracks
//! with canonical artists and grouped versions.

pub mod checkup;
pub mod db;
pub mod import;
pub mod lrclib;
pub mod lyrics;
pub mod lyrics_index;
pub mod m3u;
pub mod organize;
pub mod scanner;
pub mod shape;
pub mod sound;
pub mod tags;
pub mod tone;
pub mod upgrade;
pub mod watcher;

use std::collections::HashMap;
use std::path::PathBuf;

use crate::color::Palette;
use crate::smart::search::{Query, Text};
use crate::smart::{names, translit};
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
    /// 1 unless the file says otherwise.
    pub disc_no: u32,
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
    /// What it's like beyond who made it (tags, and its sound once heard).
    pub traits: Traits,
    /// Its words, ready to search; taken apart the first time.
    words: std::sync::OnceLock<Words>,
}

/// What a song is searched by.
#[derive(Debug, Clone)]
struct Words {
    title: Text,
    artists: Text,
    album: Text,
    /// Versions and notes.
    extra: Text,
    /// Title, artists and album in Latin letters, when they're in Gurmukhi
    /// or Devanagari.
    latin: Option<[Text; 3]>,
}

impl Words {
    fn of(t: &Track) -> Words {
        let artists = t.artists.join(" ");
        let extra = format!(
            "{} {}",
            t.versions.join(" "),
            t.note.as_deref().unwrap_or("")
        );
        let names = [&t.title, &artists, &t.album];
        let indic = names.iter().any(|n| translit::has_indic(n));
        Words {
            title: Text::new(&t.title),
            artists: Text::new(&artists),
            album: Text::new(&t.album),
            extra: Text::new(&extra),
            latin: indic.then(|| names.map(|n| Text::new(&translit::to_latin(n)))),
        }
    }
}

/// What a song is like beyond who made it: from its tags, and once Raag
/// has listened to it, its sound.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Traits {
    /// Genres in lower case ("punjabi", "hip hop").
    pub genres: Vec<String>,
    pub mood: Option<String>,
    pub bpm: Option<u32>,
    pub language: Option<String>,
    pub sound: Option<Sound>,
    /// The detailed listen, when that's the one chosen.
    pub tone: Option<tone::Tone>,
}

/// How a song sounds, measured from the audio (see `library::sound`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sound {
    /// Beats per minute.
    pub tempo: f32,
    /// 0 (quiet, sparse) to 1 (loud, dense).
    pub energy: f32,
    /// 0 (dark, bassy) to 1 (bright, airy).
    pub brightness: f32,
}

impl Traits {
    pub fn from_tags(
        genre: Option<&str>,
        mood: Option<&str>,
        bpm: Option<u32>,
        language: Option<&str>,
    ) -> Self {
        let mut genres: Vec<String> = Vec::new();
        for g in genre
            .unwrap_or("")
            .split([';', ',', '/', '\0', '|'])
            .map(|g| g.trim().to_lowercase())
            .filter(|g| !g.is_empty())
        {
            if !genres.contains(&g) {
                genres.push(g);
            }
        }
        let low = |v: Option<&str>| v.map(|v| v.trim().to_lowercase()).filter(|v| !v.is_empty());
        Traits {
            genres,
            mood: low(mood),
            bpm,
            language: low(language),
            sound: None,
            tone: None,
        }
    }

    /// Beats per minute: measured, else as tagged.
    pub fn tempo(&self) -> Option<f32> {
        self.sound
            .map(|s| s.tempo)
            .or(self.bpm.map(|b| b as f32))
            .filter(|t| *t > 0.0)
    }

    /// How alike two songs are, from 0 (nothing in common, or nothing
    /// known) to about 5. `typical` is how far apart two songs of this
    /// library usually are in tone (`Library::typical_distance`).
    pub fn likeness(&self, other: &Traits, typical: f32) -> f32 {
        let mut like = 0.0;
        if !self.genres.is_empty() && !other.genres.is_empty() {
            let shared = self
                .genres
                .iter()
                .filter(|g| other.genres.contains(g))
                .count() as f32;
            let all = (self.genres.len() + other.genres.len()) as f32 - shared;
            like += 1.5 * shared / all;
        }
        if self.mood.is_some() && self.mood == other.mood {
            like += 1.0;
        }
        if self.language.is_some() && self.language == other.language {
            like += 0.4;
        }
        // Both heard in detail: closer than usual counts, the closer the
        // more. Otherwise the quick measures and tagged tempo.
        if let (Some(a), Some(b)) = (self.tone, other.tone) {
            like += 2.5 * (1.0 - a.distance(&b) / typical.max(1e-3)).clamp(0.0, 1.0);
            return like;
        }
        if let (Some(a), Some(b)) = (self.tempo(), other.tempo()) {
            like += 0.8 * tempo_closeness(a, b);
        }
        if let (Some(a), Some(b)) = (self.sound, other.sound) {
            like += 0.8 * (1.0 - (a.energy - b.energy).abs() / 0.35).clamp(0.0, 1.0);
            like += 0.4 * (1.0 - (a.brightness - b.brightness).abs() / 0.3).clamp(0.0, 1.0);
        }
        like
    }
}

/// 1 for the same tempo, falling to 0 at 15% apart. Half or double time
/// counts as the same (a 70 and a 140 BPM song share a pulse).
pub fn tempo_closeness(a: f32, b: f32) -> f32 {
    let (lo, hi) = (a.min(b), a.max(b));
    let ratio = [hi / lo, hi / (lo * 2.0), (hi * 2.0) / lo]
        .into_iter()
        .map(|r| if r < 1.0 { 1.0 / r } else { r })
        .fold(f32::MAX, f32::min);
    (1.0 - (ratio - 1.0) / 0.15).clamp(0.0, 1.0)
}

impl Track {
    pub fn artist_line(&self) -> String {
        names::join_artists(&self.artists)
    }

    pub fn primary_artist(&self) -> &str {
        self.artists.first().map(String::as_str).unwrap_or("")
    }

    /// Streamed from an add-on, not a file on disk.
    pub fn is_online(&self) -> bool {
        self.id < 0
    }

    /// Its ID in the add-on it came from (tags of downloads, or the stream).
    pub fn video_id(&self) -> Option<&str> {
        self.source_id.as_deref()
    }

    /// A song from an add-on, playable by streaming.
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
            path: PathBuf::from(format!("source:{video_id}")),
            is_single: album.is_empty() || names::key(&album) == song_key,
            title: p.base,
            versions: p.versions,
            note: p.note,
            artists,
            album,
            album_artist: None,
            track_no: 1,
            disc_no: 1,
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
            traits: Traits::default(),
            words: Default::default(),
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
            return "Streaming from an add-on".into();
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
        let said = self.versions.iter().any(|v| {
            matches!(
                v.as_str(),
                "Lofi" | "Slowed" | "Reverb" | "Acoustic" | "Unplugged"
            )
        });
        said || self.traits.tone.is_some_and(|t| t.is_calm())
    }

    pub fn is_remix(&self) -> bool {
        self.versions
            .iter()
            .any(|v| matches!(v.as_str(), "Mashup" | "Remix" | "Sped Up" | "Nightcore"))
    }

    /// How well this song matches a search (fuzzy; see `smart::search`):
    /// None if it doesn't, higher is closer. The title counts most, then
    /// the artists, the album, and versions ("Remix") or notes.
    pub fn search_score(&self, q: &Query) -> Option<f32> {
        if q.is_empty() {
            return Some(0.0);
        }
        let w = self.words();
        let score = q.score_texts(
            [
                (&w.title, 3.0),
                (&w.artists, 2.0),
                (&w.album, 1.5),
                (&w.extra, 1.0),
            ]
            .into_iter(),
        );
        // Punjabi and Hindi names can be typed in English too.
        score.or_else(|| {
            let latin = w.latin.as_ref()?;
            q.score_texts(latin.iter().zip([2.8, 1.8, 1.4]))
        })
    }

    fn words(&self) -> &Words {
        self.words.get_or_init(|| Words::of(self))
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

/// Artists shown under another, as the person chose: (name, under whom).
/// Nobody in particular means under the others on each song.
pub type Merges = [(String, Option<String>)];

/// Where an artist's songs show: under a name, or under nobody's of their
/// own. Follows merges of merges.
fn shown_as(merges: &HashMap<String, Option<String>>, name: &str) -> Option<String> {
    let mut name = name.to_string();
    // Two merged into each other would go round forever.
    for _ in 0..=merges.len() {
        match merges.get(&names::key(&name)) {
            None => break,
            Some(None) => return None,
            Some(Some(into)) => name = into.clone(),
        }
    }
    Some(name)
}

/// Show merged artists' songs under the ones they were merged into. A song
/// always keeps somebody.
fn merge_artists(tracks: &mut [Track], merges: &HashMap<String, Option<String>>) {
    if merges.is_empty() {
        return;
    }
    for t in tracks {
        let mut artists: Vec<String> = Vec::with_capacity(t.artists.len());
        for a in &t.artists {
            if let Some(name) = shown_as(merges, a)
                && !artists.contains(&name)
            {
                artists.push(name);
            }
        }
        if !artists.is_empty() {
            t.artists = artists;
        }
        if let Some(name) = t.album_artist.as_deref().and_then(|a| shown_as(merges, a)) {
            t.album_artist = Some(name);
        }
    }
}

#[derive(Default)]
pub struct Library {
    pub tracks: Vec<Track>,
    index: HashMap<i64, usize>,
    pub artists: Vec<Artist>,
    artist_index: HashMap<String, usize>,
    pub albums: Vec<Album>,
    album_index: HashMap<String, usize>,
    /// Add-on's song ID → local track, to spot songs already downloaded.
    by_video: HashMap<String, i64>,
    by_path: HashMap<std::path::PathBuf, i64>,
    /// Songs being streamed from an add-on (negative ids).
    pub online: HashMap<i64, Track>,
    typical: std::cell::OnceCell<f32>,
}

impl Library {
    /// Take every song's words apart now, so the first search is as quick as
    /// the next. For worker threads.
    pub fn prepare_search(&self) {
        for t in &self.tracks {
            t.words();
        }
    }

    /// The detailed listens (from the database) onto their songs.
    pub fn apply_tones(&mut self, tones: &[(i64, tone::Tone)]) {
        self.typical.take();
        for (id, t) in tones {
            if let Some(i) = self.index.get(id) {
                self.tracks[*i].traits.tone = Some(*t);
            }
        }
    }

    /// The middle distance between the tones of two songs here, from a few
    /// thousand pairs. Worked out when first asked.
    pub fn typical_distance(&self) -> f32 {
        *self.typical.get_or_init(|| {
            let heard: Vec<tone::Tone> = self.tracks.iter().filter_map(|t| t.traits.tone).collect();
            if heard.len() < 2 {
                return 1.0;
            }
            let mut rng = fastrand::Rng::with_seed(1);
            let mut apart: Vec<f32> = (0..2000)
                .map(|_| {
                    let a = heard[rng.usize(..heard.len())];
                    a.distance(&heard[rng.usize(..heard.len())])
                })
                .filter(|d| *d > 0.0)
                .collect();
            apart.sort_by(f32::total_cmp);
            apart.get(apart.len() / 2).copied().unwrap_or(1.0)
        })
    }

    /// Measured sounds (from the database) onto their songs.
    pub fn apply_sounds(&mut self, sounds: &[(i64, Sound)]) {
        for (id, s) in sounds {
            if let Some(i) = self.index.get(id) {
                self.tracks[*i].traits.sound = Some(*s);
            }
        }
    }

    pub fn get(&self, id: i64) -> Option<&Track> {
        match self.index.get(&id) {
            Some(&i) => Some(&self.tracks[i]),
            None => self.online.get(&id),
        }
    }

    /// The downloaded copy of an add-on's song, if there is one.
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

    /// Artists who look like composers, producers or other musicians rather
    /// than singers, most songs first: never alone on a song, never an
    /// album's artist, and never named first (or named like a music maker:
    /// "… Beats"). With each, who sings their songs. A guess, to be checked
    /// by the person.
    pub fn likely_musicians(&self) -> Vec<(String, usize, Vec<String>)> {
        let leads: std::collections::HashSet<String> = self
            .albums
            .iter()
            .filter(|a| !a.is_single)
            .map(|a| names::key(&a.artist))
            .collect();
        let maker = |name: &str| {
            name.split_whitespace().skip(1).any(|w| {
                matches!(
                    w.to_lowercase().as_str(),
                    "music"
                        | "beats"
                        | "beatz"
                        | "productions"
                        | "production"
                        | "studio"
                        | "studios"
                )
            })
        };
        self.artists
            .iter()
            .filter(|a| !a.collaborators.is_empty() && !leads.contains(&names::key(&a.name)))
            .filter(|a| {
                let named = maker(&a.name);
                a.tracks
                    .iter()
                    .filter_map(|id| self.get(*id))
                    .all(|t| t.artists.len() > 1 && (named || t.artists.first() != Some(&a.name)))
            })
            .map(|a| {
                let with = a.collaborators.iter().map(|c| c.0.clone()).collect();
                (a.name.clone(), a.tracks.len(), with)
            })
            .collect()
    }

    pub fn album(&self, key: &str) -> Option<&Album> {
        self.album_index.get(key).map(|&i| &self.albums[i])
    }

    pub fn album_of(&self, t: &Track) -> Option<&Album> {
        self.album(&album_key(t))
    }

    #[cfg(test)]
    pub fn build(rows: Vec<TrackRow>) -> Library {
        Library::build_merged(rows, &[])
    }

    pub fn build_merged(rows: Vec<TrackRow>, merges: &Merges) -> Library {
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
        // Each canonical name is indexed by itself and by every way of
        // leaving out one letter: two names one edit apart always share one
        // of those, so a name is checked against a few candidates instead of
        // every name before it (quadratic in big libraries).
        let mut canon_key: HashMap<String, String> = HashMap::new();
        let mut near: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, (k, _)) in keys.iter().enumerate() {
            let variants = one_letter_less(k);
            let target = if k.chars().count() >= 10 {
                variants
                    .iter()
                    .filter_map(|v| near.get(v))
                    .flatten()
                    .copied()
                    .filter(|j| names::levenshtein(k, &keys[*j].0) <= 1)
                    .min()
                    .map(|j| keys[j].0.clone())
            } else {
                None
            };
            match target {
                Some(t) => {
                    canon_key.insert(k.clone(), t);
                }
                None => {
                    canon_key.insert(k.clone(), k.clone());
                    for v in variants {
                        near.entry(v).or_default().push(i);
                    }
                }
            }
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
                disc_no: row.disc_no.filter(|d| *d > 0).unwrap_or(1),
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
                traits: Traits::from_tags(
                    row.genre.as_deref(),
                    row.mood.as_deref(),
                    row.bpm,
                    row.language.as_deref(),
                ),
                words: Default::default(),
            });
        }

        mark_duplicates(&mut tracks);
        assign_groups(&mut tracks);
        let merges: HashMap<String, Option<String>> = merges
            .iter()
            .map(|(name, into)| (names::key(name), into.clone()))
            .collect();
        merge_artists(&mut tracks, &merges);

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
        // A merged artist's old name still finds where their songs went.
        for k in merges.keys() {
            if !lib.artist_index.contains_key(k)
                && let Some(i) = shown_as(&merges, k)
                    .and_then(|name| lib.artist_index.get(&names::key(&name)).copied())
            {
                lib.artist_index.insert(k.clone(), i);
            }
        }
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
                a.tracks.sort_by_key(|id| {
                    self.get(*id)
                        .map(|t| (t.disc_no, t.track_no))
                        .unwrap_or_default()
                });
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

/// Stable negative id for a streamed song.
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

/// Same song of an add-on, or same song+version+artists with matching length.
/// `s` itself, and `s` with each one of its letters left out.
fn one_letter_less(s: &str) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::with_capacity(chars.len() + 1);
    out.push(s.to_string());
    for i in 0..chars.len() {
        out.push(chars[..i].iter().chain(&chars[i + 1..]).collect());
    }
    out
}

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

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i64, artist: &str) -> TrackRow {
        TrackRow {
            id,
            path: format!("/m/{id}.flac"),
            title: Some(format!("Song {id}")),
            artist: Some(artist.into()),
            ..Default::default()
        }
    }

    #[test]
    fn albums_play_disc_by_disc() {
        let song = |id: i64, disc: Option<u32>, track: u32| TrackRow {
            album: Some("Two Discs".into()),
            disc_no: disc,
            track_no: Some(track),
            ..row(id, "Band")
        };
        let lib = Library::build(vec![
            song(1, Some(2), 1),
            song(2, None, 2),
            song(3, Some(1), 1),
        ]);
        assert_eq!(lib.albums[0].tracks, [3, 2, 1]);
    }

    #[test]
    fn merged_artists_show_under_the_other() {
        let rows = || {
            vec![
                row(1, "Singer, Producer"),
                row(2, "Other Singer, Producer"),
                row(3, "Producer"),
                row(4, "Old Name"),
            ]
        };
        let of = |lib: &Library, id: i64| lib.get(id).unwrap().artists.clone();
        // Into one artist, also by way of another.
        let lib = Library::build_merged(
            rows(),
            &[
                ("Old Name".into(), Some("Producer".into())),
                ("Producer".into(), Some("Singer".into())),
            ],
        );
        assert_eq!(of(&lib, 1), ["Singer"]);
        assert_eq!(of(&lib, 2), ["Other Singer", "Singer"]);
        assert_eq!(of(&lib, 4), ["Singer"]);
        assert_eq!(lib.artists.len(), 2);
        assert_eq!(lib.artist("Old Name").unwrap().name, "Singer");
        // Not a singer: each song goes to the others on it, if there are any.
        let lib = Library::build_merged(rows(), &[("Producer".into(), None)]);
        assert_eq!(of(&lib, 1), ["Singer"]);
        assert_eq!(of(&lib, 2), ["Other Singer"]);
        assert_eq!(of(&lib, 3), ["Producer"]);
        // Into each other: nothing hangs, nothing is lost.
        let lib = Library::build_merged(
            rows(),
            &[
                ("Singer".into(), Some("Producer".into())),
                ("Producer".into(), Some("Singer".into())),
            ],
        );
        assert!(lib.tracks.iter().all(|t| !t.artists.is_empty()));
    }

    #[test]
    fn musicians_are_told_from_singers() {
        let lib = Library::build(vec![
            row(1, "Asha, Composer"),
            row(2, "Bina, Composer"),
            row(3, "Asha"),
            row(4, "Loud Beats, Bina"),
            // A duet, where both also sing alone or first.
            row(5, "Bina, Asha"),
        ]);
        let found = lib.likely_musicians();
        let names: Vec<&str> = found.iter().map(|f| f.0.as_str()).collect();
        assert_eq!(names, ["Composer", "Loud Beats"]);
        assert_eq!(found[0].1, 2);
        assert_eq!(found[0].2, ["Asha", "Bina"]);
    }

    #[test]
    fn misspelt_artists_merge_and_others_dont() {
        let lib = Library::build(vec![
            row(1, "Gurlez Akhtar"),
            row(2, "Gurlez Akhtar"),
            row(3, "Gurlej Akhtar"),
            // One letter apart but short: could be two people.
            row(4, "Jxggi"),
            row(5, "Jaggi"),
            row(6, "Karan Aujla"),
        ]);
        let artist_of = |id: i64| lib.get(id).unwrap().artists[0].clone();
        assert_eq!(artist_of(3), "Gurlez Akhtar");
        assert_eq!(artist_of(4), "Jxggi");
        assert_eq!(artist_of(5), "Jaggi");
        assert_eq!(lib.artists.len(), 4);
    }

    /// 50,000 songs by 5,000 artists build in well under a second (the
    /// misspelling check used to compare every artist with every other).
    #[test]
    fn a_big_library_builds_quickly() {
        let name = |a: usize| {
            let w: String = (0..5)
                .map(|k| (b'a' + ((a / 26usize.pow(k)) % 26) as u8) as char)
                .collect();
            format!("{w} {w}")
        };
        let rows: Vec<TrackRow> = (0..50_000).map(|i| row(i as i64, &name(i / 10))).collect();
        let t = std::time::Instant::now();
        let lib = Library::build(rows);
        let took = t.elapsed();
        assert_eq!(lib.artists.len(), 5_000);
        // Generous for unoptimised test builds; the quadratic check took
        // far longer.
        assert!(took.as_secs_f64() < 5.0, "took {took:?}");
    }

    #[test]
    fn alike_by_genre_mood_and_tempo() {
        let rap = Traits::from_tags(Some("Punjabi; Hip Hop"), Some("Energetic"), Some(95), None);
        let rap2 = Traits::from_tags(Some("hip hop"), Some("energetic"), Some(190), None);
        let ballad = Traits::from_tags(Some("Romantic"), Some("Calm"), Some(70), None);
        assert_eq!(rap.genres, ["punjabi", "hip hop"]);
        // Same genre, same mood, double time.
        assert!(
            rap.likeness(&rap2, 1.0) > 2.5,
            "{}",
            rap.likeness(&rap2, 1.0)
        );
        assert_eq!(rap.likeness(&ballad, 1.0), 0.0);
        // Nothing known, nothing in common.
        assert_eq!(Traits::default().likeness(&rap, 1.0), 0.0);
        // The measured sound counts too, and its tempo wins over the tag.
        let loud = |e| Traits {
            sound: Some(Sound {
                tempo: 128.0,
                energy: e,
                brightness: 0.5,
            }),
            bpm: Some(60),
            ..Default::default()
        };
        assert_eq!(loud(0.8).tempo(), Some(128.0));
        assert!(loud(0.8).likeness(&loud(0.75), 1.0) > loud(0.8).likeness(&loud(0.2), 1.0));
    }

    #[test]
    fn a_detailed_listen_takes_over_when_both_have_one() {
        let heard = |v: f32| Traits {
            bpm: Some(120),
            tone: Some(tone::Tone {
                features: [v; tone::FEATURES],
            }),
            ..Default::default()
        };
        let near = heard(0.0).likeness(&heard(0.05), 2.0);
        let far = heard(0.0).likeness(&heard(0.6), 2.0);
        assert!(near > far + 1.0, "{near} {far}");
        // Only one heard in detail: the tagged tempo still counts.
        let tagged = Traits {
            bpm: Some(120),
            ..Default::default()
        };
        assert!((heard(0.0).likeness(&tagged, 2.0) - 0.8).abs() < 1e-6);
    }

    #[test]
    fn songs_are_found_by_everything_they_are_called() {
        let lib = Library::build(vec![
            TrackRow {
                title: Some("ਸਾਡੇ ਤਾਂ ਦੋ (Lofi)".into()),
                album: Some("Night Drive".into()),
                ..row(1, "Karan Aujla")
            },
            row(2, "Antonín Dvořák"),
        ]);
        let found = |q: &str| -> Vec<i64> {
            let q = Query::new(q);
            let hits = lib.visible().filter(|t| t.search_score(&q).is_some());
            hits.map(|t| t.id).collect()
        };
        // Twice: the words are taken apart by the first search and kept.
        for _ in 0..2 {
            assert_eq!(found("saade"), [1], "typed in Latin letters");
            assert_eq!(found("ਸਾਡੇ"), [1]);
            assert_eq!(found("karan aujal"), [1], "a typo");
            assert_eq!(found("night lofi"), [1], "album and version");
            assert_eq!(found("dvorak"), [2]);
            assert_eq!(found("nobody"), [] as [i64; 0]);
            assert_eq!(found("").len(), 2, "nothing typed finds all");
        }
    }

    /// Stress: 100,000 songs, searched the way someone types.
    #[test]
    #[ignore]
    fn searching_a_huge_library() {
        let names = ["Karan Aujla", "Dvořák", "ਗੁਰਦਾਸ ਮਾਨ", "Beyoncé", "Mira Sol"];
        let rows = (0..100_000)
            .map(|i| TrackRow {
                title: Some(format!("Softly Number {i}")),
                album: Some(format!("Album {}", i / 12)),
                ..row(i, names[i as usize % names.len()])
            })
            .collect();
        let lib = Library::build(rows);
        let time = |what: &str, f: &dyn Fn() -> usize| {
            let t = std::time::Instant::now();
            let n = f();
            println!("{what}: {n} in {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
        };
        time("taking the words apart", &|| {
            lib.prepare_search();
            lib.tracks.len()
        });
        for q in [
            "k",
            "karan",
            "karan aujal",
            "dvorak",
            "gurdas",
            "softyl 99999",
            "zzzzzz",
        ] {
            let q2 = Query::new(q);
            time(q, &|| {
                let hits = lib.visible().filter(|t| t.search_score(&q2).is_some());
                hits.count()
            });
        }
    }
}
