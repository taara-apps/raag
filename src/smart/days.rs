//! Which days you listened, for the calendar at the end of Home.

use gtk::glib;

/// Days since 1970 where you are, whatever the clocks did in between.
pub type Day = i64;

pub fn day_of(ts: i64) -> Day {
    let ahead = glib::DateTime::from_unix_local(ts).map_or(0, |d| d.utc_offset().as_seconds());
    (ts + ahead).div_euclid(86_400)
}

/// 0 for Monday to 6 for Sunday.
pub fn weekday(day: Day) -> usize {
    (day + 3).rem_euclid(7) as usize
}

/// `day` as in "14 December", or whatever `format` asks for.
pub fn written(day: Day, format: &str) -> String {
    glib::DateTime::from_unix_utc(day * 86_400)
        .and_then(|d| d.format(format))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Songs heard on each day, up to today.
#[derive(Clone, Debug, PartialEq)]
pub struct Days {
    pub today: Day,
    /// By how many days ago: `[0]` is today.
    songs: Vec<u32>,
}

/// The calendar never goes further back than this.
const YEAR: usize = 53 * 7;

impl Days {
    /// From when songs were played.
    pub fn new(plays: impl IntoIterator<Item = i64>, now: i64) -> Days {
        let today = day_of(now);
        let mut songs = vec![0; YEAR];
        for ts in plays {
            if let Ok(ago) = usize::try_from(today - day_of(ts))
                && ago < YEAR
            {
                songs[ago] += 1;
            }
        }
        Days { today, songs }
    }

    pub fn on(&self, day: Day) -> u32 {
        usize::try_from(self.today - day)
            .ok()
            .and_then(|ago| self.songs.get(ago))
            .copied()
            .unwrap_or(0)
    }

    /// How many days had music.
    pub fn listened(&self) -> usize {
        self.songs.iter().filter(|n| **n > 0).count()
    }

    /// How dark a day's square is, 0 (nothing) to 4. By square root, so
    /// that one all-day party doesn't turn every other day pale.
    pub fn shade(&self, day: Day) -> usize {
        let most = self.songs.iter().copied().max().unwrap_or(0).max(1);
        ((self.on(day) as f32 / most as f32).sqrt() * 4.0).ceil() as usize
    }

    /// "212 songs on 8 days. The busiest was 12 December, with 41."
    pub fn summary(&self) -> String {
        let all: u32 = self.songs.iter().sum();
        let line = format!(
            "{} on {}.",
            count(all, "song"),
            count(self.listened() as u32, "day")
        );
        // The latest of equals.
        let Some((ago, most)) = (0..self.songs.len())
            .map(|ago| (ago, self.songs[ago]))
            .rev()
            .max_by_key(|(_, n)| *n)
            .filter(|(_, n)| *n > 0)
        else {
            return line;
        };
        let day = match ago {
            0 => "today".to_string(),
            1 => "yesterday".to_string(),
            _ => written(self.today - ago as i64, "%-e %B"),
        };
        format!("{line} The busiest was {day}, with {most}.")
    }

    /// "14 December: 31 songs".
    pub fn describe(&self, day: Day) -> String {
        let songs = match self.on(day) {
            0 => "no songs".to_string(),
            n => count(n, "song"),
        };
        format!("{}: {songs}", written(day, "%A, %-e %B"))
    }
}

/// "1 song", "1,204 songs".
fn count(n: u32, word: &str) -> String {
    let s = if n == 1 { "" } else { "s" };
    match (n / 1000, n % 1000) {
        (0, n) => format!("{n} {word}{s}"),
        (thousands, rest) => format!("{thousands},{rest:03} {word}{s}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;

    #[test]
    fn weeks_begin_on_monday() {
        // 1 January 1970 was a Thursday, 5 January a Monday.
        assert_eq!(weekday(0), 3);
        assert_eq!(weekday(4), 0);
        assert_eq!(weekday(-1), 2);
        assert_eq!(written(4, "%-e %B"), "5 January");
    }

    #[test]
    fn counts_each_day_by_itself() {
        let now = 20_000 * DAY + DAY / 2;
        let today = day_of(now);
        let mut plays = vec![now, now - 10, now - 3 * DAY, now - 900 * DAY];
        plays.extend(vec![now - 40 * DAY; 16]);
        // A clock set wrong once: not a day anyone can show.
        plays.push(now + 5 * DAY);
        let d = Days::new(plays, now);
        assert_eq!((d.on(today), d.on(today - 1), d.on(today - 3)), (2, 0, 1));
        assert_eq!(d.on(today + 5), 0);
        assert_eq!(d.listened(), 3);
        assert_eq!(d.shade(today - 1), 0);
        assert_eq!(d.shade(today - 3), 1);
        assert_eq!(d.shade(today - 40), 4);
        assert!(
            d.summary()
                .starts_with("19 songs on 3 days. The busiest was ")
        );
        assert!(d.summary().ends_with(", with 16."));
        assert!(d.describe(today - 1).ends_with(": no songs"));
        assert!(d.describe(today - 3).ends_with(": 1 song"));
    }

    #[test]
    fn big_numbers_can_be_read() {
        assert_eq!(count(999, "song"), "999 songs");
        assert_eq!(count(1_004, "song"), "1,004 songs");
        assert_eq!(count(21_500, "song"), "21,500 songs");
    }

    #[test]
    fn says_so_when_the_busiest_day_is_now() {
        let now = 20_000 * DAY + DAY / 2;
        let d = Days::new([now], now);
        assert_eq!(
            d.summary(),
            "1 song on 1 day. The busiest was today, with 1."
        );
        assert_eq!(Days::new([], now).summary(), "0 songs on 0 days.");
    }
}
