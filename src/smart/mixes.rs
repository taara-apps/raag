//! Recommendation brain: affinity scoring, smart shuffle, artist radio and
//! the "For You" shelves.

use std::collections::{HashMap, HashSet, VecDeque};

use super::stats::{Stats, hour_slot, part_of_day};
use crate::library::{Library, Track, tempo_closeness};
use crate::smart::names;

struct Shelf {
    title: String,
    tracks: Vec<i64>,
}

/// A generated playlist shown as a card on Home and in the sidebar.
#[derive(Clone)]
pub struct Mix {
    pub id: String,
    pub name: String,
    /// e.g. "Karan Aujla, Ikky and more"
    pub artists: String,
    pub tracks: Vec<i64>,
    /// "For tonight" on the mix that suits the time of day.
    pub now_label: Option<&'static str>,
}

pub struct Brain<'a> {
    pub(super) lib: &'a Library,
    pub(super) stats: &'a Stats,
    now: i64,
    slot: usize,
    /// 0..1 per artist: how much you finish their songs lately. By their name
    /// as songs spell it, and by its key for any other spelling.
    artist_love: HashMap<&'a str, f32>,
    love_by_key: HashMap<String, f32>,
    /// Paths of the songs in Favourites.
    favs: Option<&'a HashSet<String>>,
}

const DAY: i64 = 86_400;

/// A song just played counts for less, and is itself again after this long.
const REST: i64 = 3 * DAY;

impl<'a> Brain<'a> {
    pub fn new(lib: &'a Library, stats: &'a Stats, now: i64) -> Self {
        // By name first: songs share artists, and a name's key costs more
        // than looking the name up.
        let mut by_name: HashMap<&str, f32> = HashMap::new();
        for t in lib.visible() {
            let v = stats.get(t.id).map_or(0.0, |s| s.heat - 0.6 * s.cold);
            for a in &t.artists {
                *by_name.entry(a).or_default() += v;
            }
        }
        let mut love: HashMap<String, f32> = HashMap::new();
        for (name, v) in &by_name {
            *love.entry(names::key(name)).or_default() += v;
        }
        let max = love.values().cloned().fold(0.0f32, f32::max).max(1e-3);
        for v in love.values_mut() {
            *v = (*v / max).clamp(0.0, 1.0);
        }
        for (name, v) in &mut by_name {
            *v = love.get(&names::key(name)).copied().unwrap_or(0.0);
        }
        Brain {
            lib,
            stats,
            now,
            slot: hour_slot(now),
            artist_love: by_name,
            love_by_key: love,
            favs: None,
        }
    }

    /// For comparing songs only: knows nobody's favourite artists, so it
    /// needn't go through the whole library first.
    pub fn quick(lib: &'a Library, stats: &'a Stats, now: i64) -> Self {
        Brain {
            lib,
            stats,
            now,
            slot: 0,
            artist_love: HashMap::new(),
            love_by_key: HashMap::new(),
            favs: None,
        }
    }

    /// Count the songs in Favourites as better liked.
    pub fn with_favs(mut self, favs: &'a HashSet<String>) -> Self {
        self.favs = Some(favs);
        self
    }

    pub fn is_fresh(&self, t: &Track) -> bool {
        self.now - t.added_at < 7 * DAY && self.stats.get(t.id).is_none_or(|s| s.plays == 0)
    }

    fn love_for(&self, artist: &str) -> f32 {
        self.artist_love
            .get(artist)
            .or_else(|| self.love_by_key.get(&names::key(artist)))
            .copied()
            .unwrap_or(0.0)
    }

    fn artist_score(&self, t: &Track) -> f32 {
        t.artists
            .iter()
            .map(|a| self.love_for(a))
            .fold(0.0, f32::max)
    }

    /// How likely you are to enjoy this right now.
    pub fn affinity(&self, t: &Track) -> f32 {
        let mut a = 1.0;
        let mut rested = 1.0;
        match self.stats.get(t.id) {
            Some(s) => {
                a += 1.4 * s.heat.min(6.0) - 1.3 * s.cold.min(5.0)
                    + 0.3 * (1.0 + s.completes as f32).ln()
                    + 0.8 * s.hours[self.slot].min(3.0);
                // Give what was just played a breather.
                let since = (self.now - s.last_played).max(0) as f32 / REST as f32;
                rested = 0.4 + 0.6 * since.min(1.0);
            }
            None if self.is_fresh(t) => a += 1.0,
            None => {}
        }
        a += 1.2 * self.artist_score(t);
        let fav = self
            .favs
            .is_some_and(|f| t.path.to_str().is_some_and(|p| f.contains(p)));
        if fav {
            a += 1.5;
        }
        (a * rested).clamp(0.1, 12.0)
    }

    /// Weighted shuffle that avoids back-to-back artists and versions of
    /// the same song, and favors what you like. `after` is the song these
    /// follow (spacing starts from it); it isn't part of the result.
    pub fn smart_shuffle(
        &self,
        ids: &[i64],
        after: Option<i64>,
        rng: &mut fastrand::Rng,
    ) -> Vec<i64> {
        let mut unknown = Vec::new();
        let mut keyed: Vec<(&Track, f64)> = Vec::with_capacity(ids.len());
        for &id in ids {
            if Some(id) == after {
                continue;
            }
            match self.lib.get(id) {
                Some(t) => keyed.push((t, shuffle_key(self.affinity(t), rng))),
                None => unknown.push(id),
            }
        }
        keyed.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut out = spread(
            keyed.into_iter().map(|(t, _)| t),
            after.and_then(|a| self.lib.get(a)),
            rng,
        );
        // Nothing known about these: keep them rather than lose them.
        out.extend(unknown);
        out
    }

    /// Songs that belong after `seed`: ones you've played with it, the
    /// same artists and their collaborators, and ones alike in genre, mood
    /// and sound. How much you like a song counts, but less than how well
    /// it fits (its square root).
    /// Nothing in `exclude`, nor another version of it or of the seed.
    pub fn radio(
        &self,
        seed: i64,
        n: usize,
        exclude: &HashSet<i64>,
        rng: &mut fastrand::Rng,
    ) -> Vec<i64> {
        let Some(seed_t) = self.lib.get(seed) else {
            return vec![];
        };
        let seed_artists: HashSet<&str> = seed_t.artists.iter().map(String::as_str).collect();
        let mut collaborators: HashSet<String> = HashSet::new();
        for a in &seed_t.artists {
            if let Some(artist) = self.lib.artist(a) {
                collaborators.extend(artist.collaborators.iter().take(8).map(|(c, _)| c.clone()));
            }
        }
        let heard: HashSet<usize> = exclude
            .iter()
            .chain(std::iter::once(&seed))
            .filter_map(|id| self.lib.get(*id))
            .map(|t| t.group)
            .filter(|g| *g != usize::MAX)
            .collect();
        let typical = self.lib.typical_distance();
        // (song, score, how well it fits whatever you think of it)
        let mut scored: Vec<(&Track, f32, f32)> = self
            .lib
            .visible()
            .filter(|t| t.id != seed && !exclude.contains(&t.id) && !heard.contains(&t.group))
            .map(|t| {
                let shared = t
                    .artists
                    .iter()
                    .filter(|a| seed_artists.contains(a.as_str()))
                    .count() as f32;
                let near = t
                    .artists
                    .iter()
                    .filter(|a| collaborators.contains(*a))
                    .count() as f32;
                let mood = if seed_t.is_chill() == t.is_chill() {
                    1.3
                } else {
                    0.8
                };
                // Played together with the seed (and finished): the
                // strongest sign two songs belong side by side.
                let together = self.stats.link_between(seed, t.id).clamp(-1.0, 4.0);
                // Alike by genre, mood, language and sound.
                let alike = seed_t.traits.likeness(&t.traits, typical);
                let like = (1.0 + 3.0 * shared + 1.5 * near + 1.5 * together + alike).max(0.2);
                let noise = 0.75 + rng.f32() * 0.5;
                (
                    t,
                    self.affinity(t).sqrt() * like * mood * noise,
                    like * mood * noise,
                )
            })
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        // A shortlist of twice what's wanted. No artist fills more than a
        // third of it while there are others to hear, so there is always
        // someone to put between two songs of theirs.
        let mut by_artist: HashMap<&str, usize> = HashMap::new();
        let (mut shortlist, over): (Vec<_>, Vec<_>) = scored.iter().partition(|(t, ..)| {
            let had = by_artist.entry(t.primary_artist()).or_default();
            *had += 1;
            *had <= (n * 2).div_ceil(3)
        });
        shortlist.truncate(n * 2);
        let short = (n * 2).saturating_sub(shortlist.len());
        shortlist.extend(over.into_iter().take(short));
        // The better the score, the likelier and the earlier.
        let mut keyed: Vec<(&Track, f64)> = shortlist
            .into_iter()
            .map(|(t, score, _)| (t, shuffle_key(score * score, rng)))
            .collect();
        keyed.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut mix = spread(keyed.into_iter().map(|(t, _)| t), Some(seed_t), rng);
        mix.truncate(n);
        self.make_room_for_rare(&mut mix, scored);
        mix
    }

    fn is_rare(&self, id: i64) -> bool {
        self.stats.get(id).is_none_or(|s| s.plays <= 1)
    }

    /// One in five of a radio is a song you've played once or never: the
    /// best-fitting ones, swapped in for songs you know.
    fn make_room_for_rare(&self, mix: &mut [i64], mut scored: Vec<(&Track, f32, f32)>) {
        let have = mix.iter().filter(|id| self.is_rare(**id)).count();
        let want = (mix.len() / 5).saturating_sub(have);
        if want == 0 {
            return;
        }
        scored.retain(|(t, ..)| self.is_rare(t.id) && !mix.contains(&t.id));
        scored.sort_by(|a, b| b.2.total_cmp(&a.2));
        // From the end, spread out: every fifth place, then wherever's left.
        let places: Vec<usize> = (0..mix.len())
            .rev()
            .step_by(5)
            .chain((0..mix.len()).rev())
            .collect();
        let mut rare = scored.into_iter().map(|(t, ..)| t.id).take(want);
        for i in places {
            if !self.is_rare(mix[i]) {
                match rare.next() {
                    Some(id) => mix[i] = id,
                    None => return,
                }
            }
        }
    }

    fn slot_mix_title(&self) -> &'static str {
        match part_of_day(self.slot) {
            "late night" => "Late night mix",
            "early morning" | "morning" => "Morning mix",
            "afternoon" => "Afternoon mix",
            "evening" => "Evening mix",
            _ => "Night mix",
        }
    }

    fn artists_of(&self, ids: &[i64]) -> String {
        let mut names: Vec<&str> = Vec::new();
        for id in ids {
            if let Some(t) = self.lib.get(*id)
                && !names.contains(&t.primary_artist())
            {
                names.push(t.primary_artist());
            }
        }
        match names.len() {
            0 => String::new(),
            1 | 2 => names.join(", "),
            _ => format!("{}, {} and more", names[0], names[1]),
        }
    }

    /// The generated mixes: the one for this time of day first.
    pub fn mixes(&self) -> Vec<Mix> {
        let now_label = match part_of_day(self.slot) {
            "late night" | "night" => "For tonight",
            "early morning" | "morning" => "For this morning",
            "afternoon" => "For this afternoon",
            _ => "For this evening",
        };
        let mut out = Vec::new();
        for shelf in self.shelves() {
            let id = shelf.title.to_lowercase().replace(' ', "-");
            let (name, now) = match shelf.title.as_str() {
                t if t.ends_with(" mix") => (title_case(t), Some(now_label)),
                t => (title_case(t), None),
            };
            if shelf.tracks.len() < 3 {
                continue;
            }
            out.push(Mix {
                id,
                name,
                artists: self.artists_of(&shelf.tracks),
                tracks: shelf.tracks,
                now_label: now,
            });
        }
        out
    }

    fn shelves(&self) -> Vec<Shelf> {
        let day = self.now / DAY;
        let mut rng = fastrand::Rng::with_seed((day as u64) << 3 | self.slot as u64);
        let mut shelves = Vec::new();
        let visible: Vec<&Track> = self.lib.visible().collect();
        if visible.is_empty() {
            return shelves;
        }

        // Time-of-day mix
        let night = matches!(self.slot, 0 | 7);
        let morning = matches!(self.slot, 1..=3);
        let mut scored: Vec<(i64, f32)> = visible
            .iter()
            .map(|t| {
                let mut w = self.affinity(t);
                if night && t.is_chill() {
                    w *= 2.5;
                }
                if night && t.is_remix() {
                    w *= 0.7;
                }
                if morning && self.is_fresh(t) {
                    w *= 1.5;
                }
                (t.id, w * (0.6 + rng.f32() * 0.8))
            })
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        let pick: Vec<i64> = scored.iter().take(40).map(|(id, _)| *id).collect();
        let mut mix = self.smart_shuffle(&pick, None, &mut rng);
        mix.truncate(25);
        shelves.push(Shelf {
            title: self.slot_mix_title().into(),
            tracks: mix,
        });

        // The library's own mixes (Mixes guide): what you played last,
        // what you play most, and what arrived last. Songs you have, one
        // copy of each.
        let local: Vec<&&Track> = visible
            .iter()
            .filter(|t| !t.is_online() && t.duplicate_of.is_none())
            .collect();
        let mut recent: Vec<(i64, i64)> = local
            .iter()
            .filter_map(|t| {
                let s = self.stats.get(t.id)?;
                (s.plays > 0).then_some((t.id, s.last_played))
            })
            .collect();
        recent.sort_by_key(|r| std::cmp::Reverse(r.1));
        shelves.push(Shelf {
            title: "Recently played".into(),
            tracks: recent.into_iter().take(50).map(|r| r.0).collect(),
        });
        let mut most: Vec<(i64, u32, u32)> = local
            .iter()
            .filter_map(|t| {
                let s = self.stats.get(t.id)?;
                (s.completes > 0).then_some((t.id, s.completes, s.plays))
            })
            .collect();
        most.sort_by_key(|m| std::cmp::Reverse((m.1, m.2)));
        shelves.push(Shelf {
            title: "Most played".into(),
            tracks: most.into_iter().take(50).map(|m| m.0).collect(),
        });
        let mut added: Vec<(i64, i64)> = local.iter().map(|t| (t.id, t.added_at)).collect();
        added.sort_by_key(|a| std::cmp::Reverse(a.1));
        shelves.push(Shelf {
            title: "Recently added".into(),
            tracks: added.into_iter().take(50).map(|a| a.0).collect(),
        });

        // Artist & friends for the artists you love (or have most of)
        let mut top: Vec<(&str, f32)> = self
            .lib
            .artists
            .iter()
            .filter(|a| a.tracks.len() >= 3)
            .map(|a| {
                let love = self.love_for(&a.name);
                (a.name.as_str(), love * 10.0 + a.tracks.len() as f32 * 0.1)
            })
            .collect();
        top.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (name, _) in top.into_iter().take(2) {
            let Some(artist) = self.lib.artist(name) else {
                continue;
            };
            let seed = artist.tracks[rng.usize(..artist.tracks.len())];
            let mut ids = vec![seed];
            ids.extend(self.radio(seed, 24, &HashSet::new(), &mut rng));
            shelves.push(Shelf {
                title: format!("{name} & friends"),
                tracks: ids,
            });
        }

        let chill: Vec<i64> = visible
            .iter()
            .filter(|t| t.is_chill())
            .map(|t| t.id)
            .collect();
        if chill.len() >= 3 {
            shelves.push(Shelf {
                title: "Lofi & chill".into(),
                tracks: self.smart_shuffle(&chill, None, &mut rng),
            });
        }

        let remixes: Vec<i64> = visible
            .iter()
            .filter(|t| t.is_remix())
            .map(|t| t.id)
            .collect();
        if remixes.len() >= 3 {
            shelves.push(Shelf {
                title: "Mashups & remixes".into(),
                tracks: self.smart_shuffle(&remixes, None, &mut rng),
            });
        }

        if !self.stats.is_empty() {
            let unplayed: Vec<i64> = visible
                .iter()
                .filter(|t| self.stats.get(t.id).is_none())
                .map(|t| t.id)
                .collect();
            if unplayed.len() >= 5 {
                shelves.push(Shelf {
                    title: "Not played yet".into(),
                    tracks: self.smart_shuffle(&unplayed, None, &mut rng),
                });
            }
        }
        shelves
    }
}

/// A random key that is larger more often for a larger `weight`: sorting
/// by these is a weighted shuffle (Efraimidis and Spirakis), in one pass
/// and one sort however long the list.
fn shuffle_key(weight: f32, rng: &mut fastrand::Rng) -> f64 {
    (1.0 - rng.f64()).ln() / f64::from(weight.max(1e-3))
}

/// How far ahead `spread` looks for a song that doesn't clash.
const REACH: usize = 32;

/// How well `b` follows `a` by ear, up to 1: near the same speed (or half
/// or double it) and about as lively. Songs not heard yet get middling
/// odds.
fn flow(a: &Track, b: &Track) -> f32 {
    let Some(x) = a.traits.sound else { return 1.0 };
    let Some(y) = b.traits.sound else { return 0.35 };
    let lively = (1.0 - 2.0 * (x.energy - y.energy).abs()).max(0.0);
    (0.1 + 0.45 * tempo_closeness(x.tempo, y.tempo) + 0.45 * lively).powi(2)
}

/// Keep the order given, except that songs whose speed and energy carry on
/// from the one before tend to come first, and that a song by one of the
/// last two artists, or another version of a recent song, usually waits for
/// a later turn.
fn spread<'a>(
    songs: impl Iterator<Item = &'a Track>,
    after: Option<&'a Track>,
    rng: &mut fastrand::Rng,
) -> Vec<i64> {
    // Online songs share one "no group" mark; it doesn't make them versions
    // of each other.
    let group = |t: &Track| (t.group != usize::MAX).then_some(t.group);
    let mut artists: VecDeque<&str> = after.iter().map(|t| t.primary_artist()).collect();
    let mut groups: VecDeque<usize> = after.iter().filter_map(|t| group(t)).collect();
    let mut before = after;
    let mut songs = songs.fuse();
    let mut ahead: Vec<&Track> = Vec::with_capacity(REACH);
    let mut out = Vec::new();
    loop {
        ahead.extend(songs.by_ref().take(REACH - ahead.len()));
        if ahead.is_empty() {
            return out;
        }
        let odds = |t: &Track| {
            let artist = t.primary_artist();
            let mut odds = if artists.back() == Some(&artist) {
                0.15
            } else if artists.contains(&artist) {
                0.5
            } else {
                1.0
            };
            if group(t).is_some_and(|g| groups.contains(&g)) {
                odds *= 0.03;
            }
            odds * before.map_or(1.0, |b| flow(b, t))
        };
        let odds: Vec<f32> = ahead.iter().map(|t| odds(t)).collect();
        let pick = odds.iter().position(|o| rng.f32() < *o).unwrap_or_else(|| {
            // None came up: the likeliest, the first of equals.
            (1..odds.len()).fold(0, |best, i| if odds[i] > odds[best] { i } else { best })
        });
        let t = ahead.remove(pick);
        before = Some(t);
        out.push(t.id);
        artists.push_back(t.primary_artist());
        if artists.len() > 2 {
            artists.pop_front();
        }
        if let Some(g) = group(t) {
            groups.push_back(g);
            if groups.len() > 8 {
                groups.pop_front();
            }
        }
    }
}

fn title_case(s: &str) -> String {
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) if w != "&" => f.to_uppercase().collect::<String>() + c.as_str(),
                _ => w.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::db::{PlayRow, TrackRow};

    const NOW: i64 = 1_800_000_000;

    /// `n` songs, `per_artist` to an artist, added long ago.
    fn songs(n: i64, per_artist: i64) -> Library {
        Library::build(
            (1..=n)
                .map(|i| TrackRow {
                    id: i,
                    path: format!("/m/{i}.flac"),
                    title: Some(format!("Song {i}")),
                    artist: Some(format!("Artist {}", (i - 1) / per_artist)),
                    album: Some(format!("Album {}", (i - 1) / per_artist)),
                    duration_ms: 180_000,
                    added_at: NOW - 100 * DAY,
                    ..Default::default()
                })
                .collect(),
        )
    }

    fn shuffled(lib: &Library, ids: &[i64], after: Option<i64>, seed: u64) -> Vec<i64> {
        let stats = Stats::from_plays(&[], NOW);
        let mut rng = fastrand::Rng::with_seed(seed);
        Brain::new(lib, &stats, NOW).smart_shuffle(ids, after, &mut rng)
    }

    #[test]
    fn shuffle_keeps_every_song_and_spreads_artists() {
        let lib = songs(60, 6);
        let ids: Vec<i64> = (1..=60).collect();
        let mut together = 0;
        for seed in 0..50 {
            let out = shuffled(&lib, &ids, None, seed);
            assert_eq!(out, shuffled(&lib, &ids, None, seed), "same seed");
            let mut all = out.clone();
            all.sort();
            assert_eq!(all, ids);
            together += out
                .windows(2)
                .filter(|w| (w[0] - 1) / 6 == (w[1] - 1) / 6)
                .count();
        }
        // Chance alone would put an artist back to back about 5 times a go.
        assert!(together < 50 * 2, "{together}");
    }

    #[test]
    fn shuffle_flows_from_song_to_song() {
        let mut lib = songs(120, 2);
        let ids: Vec<i64> = (1..=120).collect();
        let jumps = |lib: &Library| -> f32 {
            let heard = |id: i64| {
                // Speeds and energies all mixed up.
                let k = (id * 37 % 120) as f32 / 120.0;
                (70.0 + 60.0 * k, (id * 53 % 120) as f32 / 120.0)
            };
            let mut sum = 0.0;
            for seed in 0..20 {
                let out = shuffled(lib, &ids, None, seed);
                let mut all = out.clone();
                all.sort();
                assert_eq!(all, ids);
                for w in out.windows(2) {
                    let (a, b) = (heard(w[0]), heard(w[1]));
                    sum += 1.0 - tempo_closeness(a.0, b.0) + (a.1 - b.1).abs();
                }
            }
            sum
        };
        let before = jumps(&lib);
        let sounds: Vec<(i64, crate::library::Sound)> = ids
            .iter()
            .map(|id| {
                let sound = crate::library::Sound {
                    tempo: 70.0 + 60.0 * ((id * 37 % 120) as f32 / 120.0),
                    energy: (id * 53 % 120) as f32 / 120.0,
                    brightness: 0.5,
                };
                (*id, sound)
            })
            .collect();
        lib.apply_sounds(&sounds);
        let after = jumps(&lib);
        assert!(after < before * 0.75, "{after} of {before}");
    }

    #[test]
    fn shuffle_copes_with_one_artist_unknown_ids_and_the_song_before() {
        let lib = songs(5, 5);
        let mut out = shuffled(&lib, &[1, 2, 3, 4, 5, 99], Some(3), 1);
        assert_eq!(out.pop(), Some(99));
        out.sort();
        assert_eq!(out, [1, 2, 4, 5]);
    }

    /// Songs 1–12 share an artist and a genre; the rest are something else.
    fn folk_among_metal() -> Library {
        Library::build(
            (1..=200)
                .map(|i| TrackRow {
                    id: i,
                    path: format!("/m/{i}.flac"),
                    title: Some(format!("Song {i}")),
                    artist: Some(if i <= 12 {
                        "Seed Artist".into()
                    } else {
                        format!("Other {}", i % 30)
                    }),
                    album: Some(format!("Album {}", i / 10)),
                    genre: Some(if i <= 12 { "Folk" } else { "Metal" }.into()),
                    duration_ms: 180_000,
                    added_at: NOW - 100 * DAY,
                    ..Default::default()
                })
                .collect(),
        )
    }

    /// Radio from song 1, fifty times: how many of its fifteen are folk.
    fn folk_picks(lib: &Library, plays: &[PlayRow]) -> f32 {
        let stats = Stats::from_plays(plays, NOW);
        let brain = Brain::new(lib, &stats, NOW);
        let mut folk = 0;
        for seed in 0..50 {
            let mut rng = fastrand::Rng::with_seed(seed);
            let mix = brain.radio(1, 15, &HashSet::new(), &mut rng);
            assert_eq!(mix.len(), 15);
            folk += mix.iter().filter(|id| **id <= 12).count();
        }
        folk as f32 / 50.0
    }

    #[test]
    fn radio_stays_with_what_is_similar() {
        let lib = folk_among_metal();
        let fresh = folk_picks(&lib, &[]);
        assert!(fresh >= 6.0, "{fresh}");
        // Twenty unrelated songs played often don't take it over.
        let mut plays: Vec<PlayRow> = (100..120)
            .flat_map(|id| {
                (1..=6).map(move |k| PlayRow {
                    track_id: id,
                    ts: NOW - k * DAY - id * 2000,
                    listened_ms: 180_000,
                    completed: true,
                    skipped: false,
                })
            })
            .collect();
        plays.sort_by_key(|p| p.ts);
        let loved = folk_picks(&lib, &plays);
        assert!(loved >= 4.0, "{loved}");
    }

    #[test]
    fn a_prolific_artist_leaves_room_for_others() {
        // Forty songs by one artist, forty by others.
        let lib = Library::build(
            (1..=80)
                .map(|i| TrackRow {
                    id: i,
                    path: format!("/m/{i}.flac"),
                    title: Some(format!("Song {i}")),
                    artist: Some(if i <= 40 {
                        "Busy".into()
                    } else {
                        format!("Other {}", i % 10)
                    }),
                    album: Some(format!("Album {}", i / 10)),
                    duration_ms: 180_000,
                    added_at: NOW - 100 * DAY,
                    ..Default::default()
                })
                .collect(),
        );
        let stats = Stats::from_plays(&[], NOW);
        let brain = Brain::new(&lib, &stats, NOW);
        for seed in 0..20 {
            let mut rng = fastrand::Rng::with_seed(seed);
            let mix = brain.radio(1, 15, &HashSet::new(), &mut rng);
            let busy = mix.iter().filter(|id| **id <= 40).count();
            assert!((5..=10).contains(&busy), "{busy} of {mix:?}");
        }
    }

    fn heard(id: i64, ago: i64) -> PlayRow {
        PlayRow {
            track_id: id,
            ts: NOW - ago,
            listened_ms: 180_000,
            completed: true,
            skipped: false,
        }
    }

    #[test]
    fn just_played_rests_and_favourites_count() {
        let lib = songs(3, 1);
        let plays = [heard(2, 10 * DAY), heard(1, 60)];
        let stats = Stats::from_plays(&plays, NOW);
        let favs: HashSet<String> = ["/m/3.flac".to_string()].into();
        let brain = Brain::new(&lib, &stats, NOW).with_favs(&favs);
        let a = |id| brain.affinity(lib.get(id).unwrap());
        assert!(a(1) < a(2), "{} {}", a(1), a(2));
        let plain = Brain::new(&lib, &stats, NOW);
        assert!(a(3) > plain.affinity(lib.get(3).unwrap()) + 1.0);
    }

    #[test]
    fn radio_keeps_room_for_rare_songs() {
        let lib = folk_among_metal();
        // Everything played often, but for twenty songs.
        let mut plays: Vec<PlayRow> = (1..=180)
            .flat_map(|id| (1..=3).map(move |k| heard(id, k * 5 * DAY + id)))
            .collect();
        plays.sort_by_key(|p| p.ts);
        let stats = Stats::from_plays(&plays, NOW);
        let brain = Brain::new(&lib, &stats, NOW);
        for seed in 0..20 {
            let mut rng = fastrand::Rng::with_seed(seed);
            let mix = brain.radio(1, 15, &HashSet::new(), &mut rng);
            let rare = mix.iter().filter(|id| **id > 180).count();
            assert!(rare >= 3, "{rare} of {mix:?}");
            let mut once = mix.clone();
            once.sort();
            once.dedup();
            assert_eq!(once.len(), 15);
        }
    }

    #[test]
    fn shuffle_is_quick_for_a_big_library() {
        let lib = songs(50_000, 10);
        let ids: Vec<i64> = (1..=50_000).collect();
        let t = std::time::Instant::now();
        assert_eq!(shuffled(&lib, &ids, None, 1).len(), 50_000);
        // Generous: the old way took over a minute even optimised.
        assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
    }

    #[test]
    fn recently_played_most_played_and_recently_added() {
        let rows: Vec<TrackRow> = (1..=6)
            .map(|i| TrackRow {
                id: i,
                path: format!("/m/{i}.flac"),
                title: Some(format!("Song {i}")),
                artist: Some(format!("Artist {}", i % 2)),
                album: Some(format!("Album {i}")),
                duration_ms: 180_000,
                added_at: NOW - (10 - i) * DAY,
                ..Default::default()
            })
            .collect();
        let lib = Library::build(rows);
        let play = |id: i64, ago: i64| PlayRow {
            track_id: id,
            ts: NOW - ago,
            listened_ms: 180_000,
            completed: true,
            skipped: false,
        };
        // 2 played most; 4 played last; 1 longest ago.
        let plays = [
            play(1, 9 * DAY),
            play(2, 5 * DAY),
            play(2, 4 * DAY),
            play(2, 3 * DAY),
            play(4, DAY),
        ];
        let stats = Stats::from_plays(&plays, NOW);
        let mixes = Brain::new(&lib, &stats, NOW).mixes();
        let mix = |name: &str| {
            mixes
                .iter()
                .find(|m| m.name == name)
                .unwrap_or_else(|| panic!("no {name}"))
                .tracks
                .clone()
        };
        assert_eq!(mix("Recently Played"), [4, 2, 1]);
        assert_eq!(mix("Most Played")[0], 2);
        assert_eq!(mix("Recently Added"), [6, 5, 4, 3, 2, 1]);
    }
}
