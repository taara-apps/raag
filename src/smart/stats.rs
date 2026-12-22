//! Listening history condensed into decaying "heat" scores.

use std::collections::HashMap;

use crate::library::db::PlayRow;

/// Plays lose half their weight every two weeks.
const HALF_LIFE_DAYS: f32 = 14.0;

#[derive(Debug, Default, Clone)]
pub struct TrackStats {
    pub plays: u32,
    pub completes: u32,
    pub skips: u32,
    pub last_played: i64,
    /// Recency-weighted completed listens.
    pub heat: f32,
    /// Recency-weighted skips.
    pub cold: f32,
    /// Completed listens per 3-hour slot of the day.
    pub hours: [f32; 8],
}

/// Plays kept as they happened, for "this week" facts on Home.
const RECENT_DAYS: i64 = 35;
/// Two plays this close (end to end, in seconds) are one sitting.
const SITTING: i64 = 15 * 60;
/// Links are half as strong after this long, like heat but slower: what
/// goes together lasts longer than what's hot.
const LINK_HALF_LIFE_DAYS: f32 = 60.0;

#[derive(Default)]
pub struct Stats {
    tracks: HashMap<i64, TrackStats>,
    now: i64,
    /// The last five weeks of plays, oldest first.
    recent: Vec<PlayRow>,
    /// Plays from about a year ago (51 to 54 weeks back).
    year_ago: Vec<PlayRow>,
    /// How much two songs go together, from playing them in the same
    /// sitting (keyed smaller id first). Negative: one was skipped right
    /// after the other.
    links: HashMap<(i64, i64), f32>,
    /// The last few plays, for linking the next one to them.
    sitting: Vec<PlayRow>,
}

/// The part of the day a 3-hour slot (from `hour_slot`) belongs to, the
/// same everywhere: Home's reasons, and the mixes' names.
pub fn part_of_day(slot: usize) -> &'static str {
    match slot {
        0 => "late night",
        1 | 2 => "early morning",
        3 => "morning",
        4 | 5 => "afternoon",
        6 => "evening",
        _ => "night",
    }
}

pub fn hour_slot(ts: i64) -> usize {
    gtk::glib::DateTime::from_unix_local(ts)
        .map(|d| d.hour() as usize / 3)
        .unwrap_or(0)
        .min(7)
}

impl Stats {
    pub fn from_plays(plays: &[PlayRow], now: i64) -> Self {
        let mut s = Stats {
            tracks: HashMap::new(),
            now,
            recent: Vec::new(),
            year_ago: Vec::new(),
            links: HashMap::new(),
            sitting: Vec::new(),
        };
        for p in plays {
            s.add(p);
        }
        s
    }

    /// Move on to `now`: what was heard weighs less by now. (Without this
    /// a window left open all week thinks it's still the day it opened.)
    pub fn age_to(&mut self, now: i64) {
        if now <= self.now {
            return;
        }
        let days = (now - self.now) as f32 / 86_400.0;
        let fade = 0.5f32.powf(days / HALF_LIFE_DAYS);
        for t in self.tracks.values_mut() {
            t.heat *= fade;
            t.cold *= fade;
            for h in &mut t.hours {
                *h *= fade;
            }
        }
        let fade = 0.5f32.powf(days / LINK_HALF_LIFE_DAYS);
        for l in self.links.values_mut() {
            *l *= fade;
        }
        self.recent.retain(|p| now - p.ts < RECENT_DAYS * 86_400);
        self.now = now;
    }

    pub fn add(&mut self, p: &PlayRow) {
        self.age_to(p.ts);
        let age_days = (self.now - p.ts).max(0) as f32 / 86_400.0;
        let w = 0.5f32.powf(age_days / HALF_LIFE_DAYS);
        let e = self.tracks.entry(p.track_id).or_default();
        e.plays += 1;
        e.last_played = e.last_played.max(p.ts);
        if p.completed {
            e.completes += 1;
            e.heat += w;
            e.hours[hour_slot(p.ts)] += w;
        }
        if p.skipped {
            e.skips += 1;
            e.cold += w;
        }
        self.link(p);
        let age = self.now - p.ts;
        if age < RECENT_DAYS * 86_400 {
            self.recent.push(p.clone());
        } else if (357 * 86_400..378 * 86_400).contains(&age) {
            self.year_ago.push(p.clone());
        }
    }

    /// Plays since `ts` (within the last five weeks).
    pub fn plays_since(&self, ts: i64) -> impl Iterator<Item = &PlayRow> {
        self.recent.iter().filter(move |p| p.ts >= ts)
    }

    /// Link a play to the ones just before it in the same sitting:
    /// finished one after the other, they go together (the nearest most);
    /// skipped right after, they don't.
    fn link(&mut self, p: &PlayRow) {
        if self
            .sitting
            .last()
            .is_some_and(|last| p.ts - last.ts > SITTING || p.ts < last.ts)
        {
            self.sitting.clear();
        }
        let age_days = (self.now - p.ts).max(0) as f32 / 86_400.0;
        let w = 0.5f32.powf(age_days / LINK_HALF_LIFE_DAYS);
        for (k, before) in self.sitting.iter().rev().take(3).enumerate() {
            if before.track_id == p.track_id {
                continue;
            }
            let near = [1.0, 0.5, 0.25][k];
            let v = match (before.completed, p.completed, p.skipped) {
                (true, true, _) => 1.0,
                (_, _, true) if k == 0 => -0.5,
                (_, true, _) => 0.4,
                _ => 0.0,
            };
            if v != 0.0 {
                let key = (
                    before.track_id.min(p.track_id),
                    before.track_id.max(p.track_id),
                );
                *self.links.entry(key).or_default() += v * near * w;
            }
        }
        self.sitting.push(p.clone());
        if self.sitting.len() > 4 {
            self.sitting.remove(0);
        }
    }

    /// How much songs `a` and `b` go together, from listening (0 when
    /// never played together; can be negative).
    pub fn link_between(&self, a: i64, b: i64) -> f32 {
        self.links
            .get(&(a.min(b), a.max(b)))
            .copied()
            .unwrap_or(0.0)
    }

    /// The songs played together with `id`, strongest first.
    pub fn linked(&self, id: i64) -> Vec<(i64, f32)> {
        let mut out: Vec<(i64, f32)> = self
            .links
            .iter()
            .filter_map(|((a, b), v)| match (*a == id, *b == id) {
                (true, _) => Some((*b, *v)),
                (_, true) => Some((*a, *v)),
                _ => None,
            })
            .filter(|(_, v)| *v > 0.0)
            .collect();
        out.sort_by(|x, y| y.1.total_cmp(&x.1));
        out
    }

    /// Plays from about a year ago (51 to 54 weeks back).
    pub fn year_ago(&self) -> &[PlayRow] {
        &self.year_ago
    }

    /// Every song with stats.
    pub fn all(&self) -> impl Iterator<Item = (&i64, &TrackStats)> {
        self.tracks.iter()
    }

    pub fn get(&self, id: i64) -> Option<&TrackStats> {
        self.tracks.get(&id)
    }

    /// How many plays there are altogether.
    pub fn total(&self) -> u32 {
        self.tracks.values().map(|t| t.plays).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One naming of the day for Home and the mixes: 3 to 6 pm is the
    /// afternoon (an "Evening Mix" made for this afternoon read wrong).
    #[test]
    fn parts_of_the_day() {
        let by_hour: Vec<&str> = (0..24).map(|h| part_of_day(h / 3)).collect();
        assert_eq!(by_hour[2], "late night");
        assert_eq!(by_hour[4], "early morning");
        assert_eq!(by_hour[10], "morning");
        assert_eq!(by_hour[15], "afternoon");
        assert_eq!(by_hour[17], "afternoon");
        assert_eq!(by_hour[18], "evening");
        assert_eq!(by_hour[22], "night");
    }

    const NOW: i64 = 1_800_000_000;

    fn play(id: i64, ts: i64, completed: bool) -> PlayRow {
        PlayRow {
            track_id: id,
            ts,
            listened_ms: 0,
            completed,
            skipped: !completed,
        }
    }

    #[test]
    fn ageing_matches_starting_later() {
        let t = NOW - 86_400;
        let plays = [play(1, t, true), play(2, t + 200, true)];
        let later = NOW + 20 * 86_400;
        let mut aged = Stats::from_plays(&plays, NOW);
        aged.age_to(later);
        let fresh = Stats::from_plays(&plays, later);
        let heat = |s: &Stats| s.get(1).unwrap().heat;
        assert!((heat(&aged) - heat(&fresh)).abs() < 1e-5);
        assert!((aged.link_between(1, 2) - fresh.link_between(1, 2)).abs() < 1e-5);
    }

    #[test]
    fn songs_played_together_are_linked() {
        let t = NOW - 86_400;
        let plays = [
            play(1, t, true),
            play(2, t + 200, true),
            play(3, t + 400, true),
            // Skipped right after 3: doesn't go with it.
            play(4, t + 420, false),
            // Next day: a new sitting, not linked to 4.
            play(5, t + 86_000, true),
        ];
        let s = Stats::from_plays(&plays, NOW);
        assert!(s.link_between(1, 2) > s.link_between(1, 3));
        assert!(s.link_between(1, 3) > 0.0);
        assert!(s.link_between(3, 4) < 0.0);
        assert_eq!(s.link_between(4, 5), 0.0);
        let mut with_2: Vec<i64> = s.linked(2).iter().map(|l| l.0).collect();
        with_2.sort();
        assert_eq!(with_2, [1, 3]);
    }
}
