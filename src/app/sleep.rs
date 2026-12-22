//! The sleep timer: after some minutes, or when the song ends, the music
//! fades out and pauses. The volume itself is never touched.

use super::*;
use std::time::Instant;

/// The last bit before it stops, getting quieter all the way.
const FADE: Duration = Duration::from_secs(30);

/// The times to pick from; any other can be set by hand.
pub const CHOICES: [u32; 4] = [15, 30, 45, 60];
/// The longest a timer can be: half a day.
pub const MOST: u32 = 12 * 60;
/// Where the last time set by hand is kept.
const OWN: &str = "sleep.minutes";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum When {
    #[default]
    Never,
    At(Instant),
    SongEnds,
}

#[derive(Default)]
pub(crate) struct Sleep {
    when: Cell<When>,
    /// What was asked for, in minutes.
    minutes: Cell<u32>,
    ticking: RefCell<Option<glib::SourceId>>,
    /// The player's timer buttons, which show that it's on.
    pub(crate) buttons: RefCell<Vec<glib::WeakRef<gtk::Button>>>,
}

/// How loud with `left` to go.
fn fade(left: Duration) -> f64 {
    // Ears hear halves, not differences: a straight line would seem to
    // stay loud and then fall off a cliff.
    (left.as_secs_f64() / FADE.as_secs_f64())
        .clamp(0.0, 1.0)
        .powi(2)
}

/// "45 min", "1 h 30 min".
pub fn minutes(n: u32) -> String {
    match (n / 60, n % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// "Music stops in 12 min".
fn say(when: When, now: Instant) -> Option<String> {
    match when {
        When::Never => None,
        When::SongEnds => Some("Music stops after this song".into()),
        When::At(at) => {
            let left = at.saturating_duration_since(now).as_secs();
            Some(match left {
                0..60 => "Music stops in under a minute".into(),
                _ => format!("Music stops in {}", minutes(left.div_ceil(60) as u32)),
            })
        }
    }
}

impl Ctx {
    /// What the timer is about to do, when it's on.
    pub fn sleep_line(&self) -> Option<String> {
        say(self.sleep.when.get(), Instant::now())
    }

    /// The minutes asked for, while a timer of minutes is on.
    pub fn sleep_minutes(&self) -> Option<u32> {
        matches!(self.sleep.when.get(), When::At(_)).then(|| self.sleep.minutes.get())
    }

    /// Whether the music stops after this song.
    pub fn sleeps_after_song(&self) -> bool {
        self.sleep.when.get() == When::SongEnds
    }

    /// How long until the music stops, and how much of the wait that is
    /// (1 is all of it).
    pub fn sleep_left(&self) -> Option<(Duration, f64)> {
        let (left, all) = match self.sleep.when.get() {
            When::Never => return None,
            When::At(at) => (
                at.saturating_duration_since(Instant::now()),
                Duration::from_secs(self.sleep.minutes.get() as u64 * 60),
            ),
            When::SongEnds => {
                let all = self.player.duration_ms();
                let left = all.saturating_sub(self.player.position_ms());
                // Until it stops, not how much song that is.
                let real = |ms| Duration::from_millis(ms).div_f64(self.player.speed());
                (real(left), real(all))
            }
        };
        let part = left.as_secs_f64() / all.as_secs_f64().max(1.0);
        Some((left, part.clamp(0.0, 1.0)))
    }

    /// Stop the music in so many minutes.
    pub fn sleep_in(self: &Rc<Self>, minutes: u32) {
        let minutes = minutes.clamp(1, MOST);
        self.sleep.minutes.set(minutes);
        self.set_sleep(When::At(
            Instant::now() + Duration::from_secs(minutes as u64 * 60),
        ));
    }

    pub fn sleep_after_song(self: &Rc<Self>) {
        self.set_sleep(When::SongEnds);
    }

    pub fn sleep_off(self: &Rc<Self>) {
        self.set_sleep(When::Never);
    }

    /// The time last set by hand.
    pub fn own_sleep(&self) -> u32 {
        self.db
            .setting(OWN)
            .and_then(|m| m.parse().ok())
            .unwrap_or(20)
            .clamp(1, MOST)
    }

    /// A time set by hand: also there the next time.
    pub fn sleep_own(self: &Rc<Self>, minutes: u32) {
        self.db.set_setting(OWN, &minutes.to_string());
        self.sleep_in(minutes);
    }

    fn set_sleep(self: &Rc<Self>, when: When) {
        self.sleep.when.set(when);
        self.player.set_last_song(when == When::SongEnds);
        self.player.set_fade(1.0);
        if let Some(id) = self.sleep.ticking.take() {
            id.remove();
        }
        if matches!(when, When::At(_)) {
            self.sleep_tick();
        }
        self.sleep_changed();
    }

    /// The music has stopped, or the timer was turned off.
    pub(crate) fn slept(self: &Rc<Self>) {
        crate::log::info("sleep timer: stopped the music");
        self.sleep_off();
    }

    /// The player's buttons and its line over the title say so.
    fn sleep_changed(&self) {
        let line = self.sleep_line();
        self.sleep.buttons.borrow_mut().retain(|b| {
            let Some(b) = b.upgrade() else { return false };
            crate::ui::sleep::show_state(self, &b, line.as_deref());
            true
        });
        self.ui().np.show_from(self);
    }

    /// Wait for the next minute to say, or the next step down in the fade.
    fn sleep_tick(self: &Rc<Self>) {
        self.sleep.ticking.replace(None);
        let When::At(at) = self.sleep.when.get() else {
            return;
        };
        let left = at.saturating_duration_since(Instant::now());
        if left.is_zero() {
            if self.player.state() == PlayState::Playing {
                self.player.pause();
                // Back to where you could still hear it.
                let heard = self.player.position_ms();
                self.player
                    .seek_ms(heard.saturating_sub(FADE.as_millis() as u64));
            }
            self.slept();
            return;
        }
        let wait = if left <= FADE {
            self.player.set_fade(fade(left));
            Duration::from_millis(200)
        } else {
            self.sleep_changed();
            let minute = left.as_secs() % 60;
            Duration::from_secs(minute.max(1)).min(left - FADE)
        };
        let ctx = self.clone();
        let id = glib::timeout_add_local_once(wait.max(Duration::from_millis(50)), move || {
            ctx.sleep_tick()
        });
        self.sleep.ticking.replace(Some(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_gets_quieter_until_silent() {
        assert_eq!(fade(Duration::from_secs(600)), 1.0);
        assert_eq!(fade(FADE), 1.0);
        assert_eq!(fade(Duration::ZERO), 0.0);
        let steps: Vec<f64> = (0..=30)
            .rev()
            .map(|s| fade(Duration::from_secs(s)))
            .collect();
        assert!(steps.windows(2).all(|w| w[1] < w[0]));
    }

    #[test]
    fn it_says_when() {
        let now = Instant::now();
        let after = |s| say(When::At(now + Duration::from_secs(s)), now).unwrap();
        assert_eq!(after(900), "Music stops in 15 min");
        assert_eq!(after(841), "Music stops in 15 min");
        assert_eq!(after(60), "Music stops in 1 min");
        assert_eq!(after(3600), "Music stops in 1 h");
        assert_eq!(after(5400), "Music stops in 1 h 30 min");
        assert_eq!(after(20), "Music stops in under a minute");
        assert_eq!(say(When::Never, now), None);
        assert!(say(When::SongEnds, now).unwrap().contains("this song"));
    }
}
