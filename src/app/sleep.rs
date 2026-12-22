//! The sleep timer: after some minutes, or when the song ends, the music
//! fades out and pauses. The volume itself is never touched.

use super::*;
use std::time::Instant;

/// The last bit before it stops, getting quieter all the way.
const FADE: Duration = Duration::from_secs(30);

/// The choices, as the `app.sleep` action and the menus know them.
pub const CHOICES: [(&str, &str); 6] = [
    ("Off", "off"),
    ("15 Minutes", "15"),
    ("30 Minutes", "30"),
    ("45 Minutes", "45"),
    ("1 Hour", "60"),
    ("End of This Song", "song"),
];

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
    /// The choice that's on ("off" when it's empty).
    choice: Cell<&'static str>,
    ticking: RefCell<Option<glib::SourceId>>,
}

/// How loud with `left` to go.
fn fade(left: Duration) -> f64 {
    // Ears hear halves, not differences: a straight line would seem to
    // stay loud and then fall off a cliff.
    (left.as_secs_f64() / FADE.as_secs_f64())
        .clamp(0.0, 1.0)
        .powi(2)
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
                _ => format!("Music stops in {} min", left.div_ceil(60)),
            })
        }
    }
}

impl Ctx {
    /// What the timer is about to do, when it's on.
    pub fn sleep_line(&self) -> Option<String> {
        say(self.sleep.when.get(), Instant::now())
    }

    /// One of `CHOICES`, with Undo.
    pub fn choose_sleep(self: &Rc<Self>, choice: &str) {
        let Some((_, choice)) = CHOICES.iter().find(|(_, c)| *c == choice) else {
            return;
        };
        let (before, was) = (self.sleep.when.get(), self.sleep.choice.get());
        let when = match *choice {
            "off" => When::Never,
            "song" => When::SongEnds,
            minutes => {
                let minutes: u64 = minutes.parse().unwrap_or(30);
                When::At(Instant::now() + Duration::from_secs(minutes * 60))
            }
        };
        self.set_sleep(when, choice);
        if when == When::Never && before == When::Never {
            return;
        }
        let toast = crate::ui::common::undo_toast(
            &say(when, Instant::now()).unwrap_or_else(|| "Sleep timer off".into()),
        );
        let ctx = self.clone();
        toast.connect_button_clicked(move |_| ctx.set_sleep(before, was));
        self.ui().add_toast(toast);
    }

    fn set_sleep(self: &Rc<Self>, when: When, choice: &'static str) {
        self.sleep.when.set(when);
        self.sleep.choice.set(choice);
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
        self.set_sleep(When::Never, "off");
    }

    fn sleep_changed(&self) {
        let choice = match self.sleep.choice.get() {
            "" => "off",
            c => c,
        };
        if let Some(a) = self
            .app
            .lookup_action("sleep")
            .and_downcast::<gio::SimpleAction>()
        {
            a.set_state(&choice.to_variant());
        }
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
            self.ui().np.show_from(self);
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
        assert_eq!(after(20), "Music stops in under a minute");
        assert_eq!(say(When::Never, now), None);
        assert!(say(When::SongEnds, now).unwrap().contains("this song"));
    }
}
