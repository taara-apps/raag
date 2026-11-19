//! Recommendation brain: affinity scoring, smart shuffle, artist radio and
//! the "For You" shelves.

use std::collections::{HashMap, HashSet, VecDeque};

use super::stats::{Stats, hour_slot};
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

    /// Songs that sound like they belong after `seed`: same artists, then
    /// their collaborators, weighted by affinity.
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
                (
                    t.id,
                    self.affinity(t)
                        * (1.0 + 3.0 * shared + 1.5 * near)
                        * mood
                        * (0.75 + rng.f32() * 0.5),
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
        match self.slot {
            0 | 1 => "Late night mix",
            2 | 3 => "Morning mix",
            4 => "Afternoon mix",
            5 | 6 => "Evening mix",
            _ => "Night mix",
        }
    }

    pub fn greeting(&self) -> &'static str {
        let hour = gtk::glib::DateTime::now_local()
            .map(|d| d.hour())
            .unwrap_or(12);
        match hour {
            0..=4 => "Up late",
            5..=11 => "Good morning",
            12..=16 => "Good afternoon",
            17..=21 => "Good evening",
            _ => "Up late",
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
        let now_label = match self.slot {
            0 | 1 | 7 => "For tonight",
            5 | 6 => "For this evening",
            _ => "For right now",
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
