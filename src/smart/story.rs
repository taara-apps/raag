//! You and this song: what your listening says about the two of you, in
//! plain words. Only what's true, only from your own history, and only on
//! this computer.

use super::stats::{hour_slot, part_of_day};
use crate::library::db::PlayRow;

const DAY: i64 = 24 * 3600;

/// Before this many plays in all, everything is new, so nothing being new
/// is worth a word.
const KNOWS_YOU: u32 = 60;

/// Your history with one song.
#[derive(Debug, Default, PartialEq)]
pub struct Story {
    pub first: Option<i64>,
    pub last: Option<i64>,
    pub completes: u32,
    pub skips: u32,
    /// "evening", when that's when you mostly hear it.
    pub mostly: Option<&'static str>,
    /// The month you played it most: any moment in it, and how many times.
    pub best_month: Option<(i64, u32)>,
    /// Times this last week, and this same week a year ago.
    pub this_week: u32,
    pub year_ago: u32,
}

impl Story {
    /// `plays` are the song's own, oldest first.
    pub fn new(plays: &[PlayRow], now: i64) -> Story {
        let heard: Vec<i64> = plays.iter().filter(|p| p.completed).map(|p| p.ts).collect();
        let within = |from: i64, to: i64| {
            let n = heard.iter().filter(|t| **t >= from && **t <= to).count();
            n as u32
        };
        Story {
            first: plays.first().map(|p| p.ts),
            last: plays.last().map(|p| p.ts),
            completes: heard.len() as u32,
            skips: plays.iter().filter(|p| p.skipped).count() as u32,
            mostly: mostly(&heard),
            best_month: best_month(&heard),
            this_week: within(now - 7 * DAY, now),
            year_ago: within(now - 369 * DAY, now - 361 * DAY),
        }
    }

    /// Something worth saying as the song starts, short enough for one
    /// line. Usually there's nothing, and nothing is said. `all` is how
    /// many plays Raag knows of altogether.
    pub fn moment(&self, now: i64, all: u32) -> Option<String> {
        let this = self.completes + 1;
        if matches!(this, 10 | 25 | 50) || this.is_multiple_of(100) {
            return Some(format!("Your {this}th time with this song"));
        }
        let away = self.last.map_or(0, |l| now - l);
        if self.completes >= 3 && away >= 90 * DAY {
            return Some(format!("Welcome back, it’s been {}", long(away)));
        }
        if self.year_ago >= 3 {
            return Some(format!(
                "A year ago you played this {}",
                times(self.year_ago)
            ));
        }
        if self.this_week >= 5 {
            return Some(format!("On repeat: {} this week", times(self.this_week)));
        }
        (self.first.is_none() && all >= KNOWS_YOU).then(|| "First time in Raag".to_string())
    }
}

/// The part of the day you hear it in, when most of the times were then.
fn mostly(heard: &[i64]) -> Option<&'static str> {
    if heard.len() < 5 {
        return None;
    }
    let mut parts: Vec<(&'static str, usize)> = Vec::new();
    for t in heard {
        let part = part_of_day(hour_slot(*t));
        match parts.iter_mut().find(|(p, _)| *p == part) {
            Some((_, n)) => *n += 1,
            None => parts.push((part, 1)),
        }
    }
    let (part, n) = parts.into_iter().max_by_key(|(_, n)| *n)?;
    (n * 2 > heard.len()).then_some(part)
}

/// Worth telling once there have been a few months to choose from.
fn best_month(heard: &[i64]) -> Option<(i64, u32)> {
    let mut months: Vec<((i32, i32), i64, u32)> = Vec::new();
    for t in heard {
        let d = gtk::glib::DateTime::from_unix_local(*t).ok()?;
        let month = (d.year(), d.month());
        match months.iter_mut().find(|(m, ..)| *m == month) {
            Some((.., n)) => *n += 1,
            None => months.push((month, *t, 1)),
        }
    }
    let few = months.len() < 2;
    let (_, at, n) = months.into_iter().max_by_key(|(.., n)| *n)?;
    (!few && n >= 3).then_some((at, n))
}

pub fn times(n: u32) -> String {
    match n {
        1 => "once".into(),
        2 => "twice".into(),
        n => format!("{n} times"),
    }
}

/// "4 months", "2 years".
fn long(secs: i64) -> String {
    let months = secs / (30 * DAY);
    match months {
        ..=1 => "a month".into(),
        2..12 => format!("{months} months"),
        12..24 => "a year".into(),
        _ => format!("{} years", months / 12),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn play(ago: i64, completed: bool) -> PlayRow {
        PlayRow {
            track_id: 1,
            ts: NOW - ago,
            listened_ms: 0,
            completed,
            skipped: !completed,
        }
    }

    fn heard(ago: &[i64]) -> Vec<PlayRow> {
        let mut v: Vec<PlayRow> = ago.iter().map(|a| play(a * DAY, true)).collect();
        v.sort_by_key(|p| p.ts);
        v
    }

    #[test]
    fn counts_what_happened() {
        let plays = [play(30 * DAY, true), play(20 * DAY, false), play(DAY, true)];
        let s = Story::new(&plays, NOW);
        assert_eq!((s.completes, s.skips, s.this_week), (2, 1, 1));
        assert_eq!(s.first, Some(NOW - 30 * DAY));
        assert_eq!(s.last, Some(NOW - DAY));
        assert_eq!(s.mostly, None, "too few to say");
    }

    #[test]
    fn says_nothing_most_of_the_time() {
        let s = Story::new(&heard(&[40, 20, 10]), NOW);
        assert_eq!(s.moment(NOW, 500), None);
    }

    #[test]
    fn marks_the_moments() {
        let say = |ago: &[i64]| Story::new(&heard(ago), NOW).moment(NOW, 500);
        let nine: Vec<i64> = (0..9).map(|i| 20 + i).collect();
        assert_eq!(say(&nine).unwrap(), "Your 10th time with this song");
        assert_eq!(
            say(&[200, 150, 130]).unwrap(),
            "Welcome back, it’s been 4 months"
        );
        assert_eq!(
            say(&[364, 365, 366, 9]).unwrap(),
            "A year ago you played this 3 times"
        );
        assert_eq!(
            say(&[1, 2, 3, 4, 5]).unwrap(),
            "On repeat: 5 times this week"
        );
        assert_eq!(say(&[]).unwrap(), "First time in Raag");
        // Nothing is old yet: no fuss about everything being new.
        assert_eq!(Story::new(&[], NOW).moment(NOW, 3), None);
    }

    #[test]
    fn finds_when_it_was_yours() {
        // Every day at the same hour, so one part of the day has them all.
        let s = Story::new(&heard(&[100, 99, 98, 97, 96, 95, 10]), NOW);
        assert_eq!(s.mostly, Some(part_of_day(hour_slot(NOW))));
        let (_, n) = s.best_month.unwrap();
        assert!((3..=6).contains(&n), "{n}");
        // One month is no choice.
        assert_eq!(Story::new(&heard(&[3, 2, 1]), NOW).best_month, None);
    }
}
