//! Changing direction: when you skip two songs in a row, what comes next
//! becomes less like them and more like what you stayed with.

use super::Brain;
use crate::library::Track;

/// Skips in a row that mean "not this".
const ENOUGH: usize = 2;
/// How many songs back still say what you're in the mood for.
const REMEMBER: usize = 5;

/// What you stayed with and skipped in the queue that's playing.
#[derive(Default)]
pub struct Mood {
    stayed: Vec<i64>,
    skipped: Vec<i64>,
}

/// Time to change: away from `skipped`, towards `stayed` (newest last).
#[derive(Debug, PartialEq)]
pub struct Turn {
    pub stayed: Vec<i64>,
    pub skipped: Vec<i64>,
}

impl Mood {
    pub fn clear(&mut self) {
        *self = Mood::default();
    }

    /// A song ended. `Some` when that was one skip too many; counting then
    /// starts again, so the new direction gets its chance.
    pub fn heard(&mut self, id: i64, completed: bool, skipped: bool) -> Option<Turn> {
        if completed {
            self.skipped.clear();
            self.stayed.push(id);
            if self.stayed.len() > REMEMBER {
                self.stayed.remove(0);
            }
        } else if skipped {
            self.skipped.push(id);
        }
        (self.skipped.len() >= ENOUGH).then(|| Turn {
            stayed: self.stayed.clone(),
            skipped: std::mem::take(&mut self.skipped),
        })
    }
}

impl Brain<'_> {
    /// How close two songs are, for changing direction.
    fn closeness(&self, a: &Track, b: &Track) -> f32 {
        let shared = a.artists.iter().any(|x| b.artists.contains(x));
        a.traits.likeness(&b.traits, self.lib.typical_distance()) + if shared { 2.5 } else { 0.0 }
    }

    /// `rest` with the half that's most like what you skipped (and least
    /// like what you stayed with) moved behind the other half. Each half
    /// keeps its order, so artists stay spread out.
    pub fn steer(&self, rest: &[i64], turn: &Turn) -> Vec<i64> {
        let songs = |ids: &[i64]| -> Vec<&Track> {
            ids.iter().filter_map(|id| self.lib.get(*id)).collect()
        };
        let (stayed, skipped) = (songs(&turn.stayed), songs(&turn.skipped));
        let nearest = |t: &Track, to: &[&Track]| {
            to.iter()
                .map(|o| self.closeness(t, o))
                .fold(0.0f32, f32::max)
        };
        let against: Vec<f32> = rest
            .iter()
            .map(|id| match self.lib.get(*id) {
                Some(t) => nearest(t, &skipped) - nearest(t, &stayed),
                None => 0.0,
            })
            .collect();
        let mut sorted = against.clone();
        sorted.sort_by(f32::total_cmp);
        let Some(middle) = sorted.get(sorted.len().saturating_sub(1) / 2).copied() else {
            return vec![];
        };
        let (first, later): (Vec<_>, Vec<_>) =
            rest.iter().zip(&against).partition(|(_, a)| **a <= middle);
        first.into_iter().chain(later).map(|(id, _)| *id).collect()
    }

    /// Where the music is going now, in a few words: only what was heard.
    pub fn direction(&self, next: &[i64], skipped: &[i64]) -> &'static str {
        let energy = |ids: &[i64]| {
            let known: Vec<f32> = ids
                .iter()
                .filter_map(|id| self.lib.get(*id)?.traits.sound.map(|s| s.energy))
                .collect();
            (!known.is_empty()).then(|| known.iter().sum::<f32>() / known.len() as f32)
        };
        match (energy(&next[..next.len().min(4)]), energy(skipped)) {
            (Some(to), Some(from)) if to < from - 0.12 => "Calmer songs next",
            (Some(to), Some(from)) if to > from + 0.12 => "Livelier songs next",
            _ => "Trying something different",
        }
    }

    /// Why `id` follows `seed`, if there's a reason worth telling.
    pub fn why(&self, seed: i64, id: i64) -> Option<String> {
        let (s, t) = (self.lib.get(seed)?, self.lib.get(id)?);
        if self.stats.link_between(seed, id) >= 1.0 {
            Some(format!("You play it with “{}”", s.title))
        } else if self.stats.get(id).is_none_or(|x| x.plays <= 1) {
            Some("Picked because you’ve hardly heard it".into())
        } else if t.artists.iter().any(|a| s.artists.contains(a)) {
            Some(format!("More from {}", t.primary_artist()))
        } else if s.traits.likeness(&t.traits, self.lib.typical_distance()) >= 1.5 {
            Some(format!("Because it’s like “{}”", s.title))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;
    use crate::library::db::TrackRow;
    use crate::smart::Stats;

    /// Songs 1–3 by Loud, 4–6 by Calm, 7–8 by nobody else.
    fn lib() -> Library {
        let artist = |i| match i {
            1..=3 => "Loud".to_string(),
            4..=6 => "Calm".to_string(),
            i => format!("Other {i}"),
        };
        Library::build(
            (1..=8)
                .map(|i| TrackRow {
                    id: i,
                    path: format!("/m/{i}.flac"),
                    title: Some(format!("Song {i}")),
                    artist: Some(artist(i)),
                    ..Default::default()
                })
                .collect(),
        )
    }

    #[test]
    fn two_skips_in_a_row_are_a_sign() {
        let mut m = Mood::default();
        assert_eq!(m.heard(1, false, true), None);
        assert_eq!(m.heard(2, true, false), None, "liked that one");
        assert_eq!(m.heard(3, false, true), None);
        let turn = m.heard(4, false, true).unwrap();
        assert_eq!((turn.stayed, turn.skipped), (vec![2], vec![3, 4]));
        // The new direction gets its chance.
        assert_eq!(m.heard(5, false, true), None);
        // Neither heard out nor skipped (picked another by hand): no sign.
        assert_eq!(m.heard(6, false, false), None);
    }

    #[test]
    fn turns_away_from_what_you_skip() {
        let (lib, stats) = (lib(), Stats::default());
        let b = Brain::new(&lib, &stats, 1_800_000_000);
        let turn = Turn {
            stayed: vec![4],
            skipped: vec![1],
        };
        let out = b.steer(&[2, 5, 3, 6, 7, 8], &turn);
        let at = |id| out.iter().position(|x| *x == id).unwrap();
        assert_eq!(out.len(), 6, "nothing is lost");
        assert!(at(5) < at(2) && at(6) < at(2) && at(5) < at(3), "{out:?}");
        assert!(b.steer(&[], &turn).is_empty());
        assert_eq!(b.steer(&[2], &turn), [2]);
    }

    #[test]
    fn says_why() {
        let (lib, stats) = (lib(), Stats::default());
        let b = Brain::new(&lib, &stats, 1_800_000_000);
        assert_eq!(
            b.why(1, 7).unwrap(),
            "Picked because you’ve hardly heard it"
        );
        assert_eq!(b.why(1, 99), None);
    }
}
