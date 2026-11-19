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

#[derive(Default)]
pub struct Stats {
    tracks: HashMap<i64, TrackStats>,
    now: i64,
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
        };
        for p in plays {
            s.add(p);
        }
        s
    }

    pub fn add(&mut self, p: &PlayRow) {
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
    }

    pub fn get(&self, id: i64) -> Option<&TrackStats> {
        self.tracks.get(&id)
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }
}
