//! Recommendation brain: affinity scoring, smart shuffle, artist radio and
//! the "For You" shelves.

use std::collections::{HashMap, HashSet, VecDeque};

use super::stats::{Stats, hour_slot, part_of_day};
use crate::library::{Library, Track};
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
    lib: &'a Library,
    stats: &'a Stats,
    now: i64,
    slot: usize,
    /// 0..1 per artist key: how much you finish their songs lately.
    artist_love: HashMap<String, f32>,
}

const DAY: i64 = 86_400;

impl<'a> Brain<'a> {
    pub fn new(lib: &'a Library, stats: &'a Stats, now: i64) -> Self {
        let mut love: HashMap<String, f32> = HashMap::new();
        for t in lib.visible() {
            if let Some(s) = stats.get(t.id) {
                let v = s.heat - 0.6 * s.cold;
                for a in &t.artists {
                    *love.entry(names::key(a)).or_default() += v;
                }
            }
        }
        let max = love.values().cloned().fold(0.0f32, f32::max).max(1e-3);
        for v in love.values_mut() {
            *v = (*v / max).clamp(0.0, 1.0);
        }
        Brain {
            lib,
            stats,
            now,
            slot: hour_slot(now),
            artist_love: love,
        }
    }

    pub fn is_fresh(&self, t: &Track) -> bool {
        self.now - t.added_at < 7 * DAY && self.stats.get(t.id).is_none_or(|s| s.plays == 0)
    }

    fn artist_score(&self, t: &Track) -> f32 {
        t.artists
            .iter()
            .map(|a| self.artist_love.get(&names::key(a)).copied().unwrap_or(0.0))
            .fold(0.0, f32::max)
    }

    /// How likely you are to enjoy this right now.
    pub fn affinity(&self, t: &Track) -> f32 {
        let mut a = 1.0;
        match self.stats.get(t.id) {
            Some(s) => {
                a += 1.4 * s.heat.min(6.0) - 1.3 * s.cold.min(5.0)
                    + 0.3 * (1.0 + s.completes as f32).ln()
                    + 0.8 * s.hours[self.slot].min(3.0);
                // Give heavy rotation a breather.
                if self.now - s.last_played < 3600 {
                    a *= 0.4;
                }
            }
            None if self.is_fresh(t) => a += 1.0,
            None => {}
        }
        a += 1.2 * self.artist_score(t);
        a.clamp(0.1, 12.0)
    }

    /// Weighted shuffle that avoids back-to-back artists and versions of
    /// the same song, and favors what you like.
    pub fn smart_shuffle(
        &self,
        ids: &[i64],
        first: Option<i64>,
        rng: &mut fastrand::Rng,
    ) -> Vec<i64> {
        let mut pool: Vec<(&Track, f32)> = ids
            .iter()
            .filter(|id| Some(**id) != first)
            .filter_map(|id| self.lib.get(*id))
            .map(|t| (t, self.affinity(t)))
            .collect();
        let mut out: Vec<i64> = Vec::with_capacity(ids.len());
        let mut recent_artists: VecDeque<String> = VecDeque::new();
        let mut recent_groups: VecDeque<usize> = VecDeque::new();
        let remember = |t: &Track, ra: &mut VecDeque<String>, rg: &mut VecDeque<usize>| {
            ra.push_back(t.primary_artist().to_string());
            if ra.len() > 2 {
                ra.pop_front();
            }
            rg.push_back(t.group);
            if rg.len() > 8 {
                rg.pop_front();
            }
        };
        if let Some(t) = first.and_then(|f| self.lib.get(f)) {
            out.push(t.id);
            remember(t, &mut recent_artists, &mut recent_groups);
        }
        while !pool.is_empty() {
            let weights: Vec<f32> = pool
                .iter()
                .map(|(t, w)| {
                    let mut w = *w;
                    if recent_artists
                        .back()
                        .is_some_and(|a| a == t.primary_artist())
                    {
                        w *= 0.15;
                    } else if recent_artists.contains(&t.primary_artist().to_string()) {
                        w *= 0.5;
                    }
                    if recent_groups.contains(&t.group) {
                        w *= 0.03;
                    }
                    w
                })
                .collect();
            let total: f32 = weights.iter().sum();
            let mut r = rng.f32() * total;
            let mut pick = pool.len() - 1;
            for (i, w) in weights.iter().enumerate() {
                if r < *w {
                    pick = i;
                    break;
                }
                r -= w;
            }
            let (t, _) = pool.swap_remove(pick);
            out.push(t.id);
            remember(t, &mut recent_artists, &mut recent_groups);
        }
        out
    }

    /// Songs that belong after `seed`: ones you've played with it, the
    /// same artists and their collaborators, and ones alike in genre, mood
    /// and sound, weighted by affinity.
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
        let mut scored: Vec<(i64, f32)> = self
            .lib
            .visible()
            .filter(|t| t.id != seed && !exclude.contains(&t.id) && t.group != seed_t.group)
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
                let alike = seed_t.traits.likeness(&t.traits);
                let like = (1.0 + 3.0 * shared + 1.5 * near + 1.5 * together + alike).max(0.2);
                (
                    t.id,
                    self.affinity(t) * like * mood * (0.75 + rng.f32() * 0.5),
                )
            })
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        let top: Vec<i64> = scored.into_iter().take(n * 2).map(|(id, _)| id).collect();
        let mut mix = self.smart_shuffle(&top, None, rng);
        mix.truncate(n);
        mix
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
        let night = matches!(self.slot, 0 | 1 | 7);
        let morning = matches!(self.slot, 2 | 3);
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
                let love = self
                    .artist_love
                    .get(&names::key(&a.name))
                    .copied()
                    .unwrap_or(0.0);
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
