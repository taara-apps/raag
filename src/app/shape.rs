//! Hearing the playing song's shape (`library::shape`): it places lyrics
//! without times, draws the Song Shape seek bar, finds the chorus and
//! skips silence at a song's ends. Only the playing song and the next one
//! are heard, in the background, and each is kept in the library database.

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use gtk::{gio, glib};

use super::Ctx;
use crate::library::Track;
use crate::library::lyrics::{self, Line};
use crate::library::shape::{self, Shape};
use crate::player::Trim;

/// Silence shorter than this at a song's ends is left alone (ms).
const LONG_SILENCE: u64 = 3_000;

/// Longer than this is a talk or a set, not a song: not worth the work (ms).
const LONGEST: u64 = 30 * 60_000;

/// Lyrics without times, as placed by listening.
pub(crate) struct Placed {
    id: i64,
    words: String,
    /// `None` while being worked out, or when it can't be told.
    lines: Option<Vec<Line>>,
}

/// What to skip of a song lasting `dur` whose sound is at `sounding`;
/// `after` and `before`: the song before or after it belongs with it.
fn trim(sounding: shape::Span, dur: u64, after: bool, before: bool) -> Trim {
    Trim {
        // A breath before the first sound, and room for the last to fade.
        start: if !after && sounding.start >= LONG_SILENCE {
            sounding.start - 300
        } else {
            0
        },
        end: (!before && sounding.end + LONG_SILENCE <= dur).then_some(sounding.end + 700),
    }
}

/// Whether `b` follows `a` on their album: the silence is part of it.
fn follows(a: &Track, b: &Track) -> bool {
    !a.is_online()
        && !a.album.is_empty()
        && crate::library::album_key(a) == crate::library::album_key(b)
        && a.disc_no == b.disc_no
        && a.track_no > 0
        && a.track_no + 1 == b.track_no
}

impl Ctx {
    pub fn shape(&self, id: i64) -> Option<Rc<Shape>> {
        self.shapes.borrow().get(&id).cloned().flatten()
    }

    /// The song playing, with the ones before and after it.
    fn around(&self) -> [Option<i64>; 3] {
        let at = |d| self.player.queued(d);
        [at(-1), at(0), at(1)]
    }

    /// The playing song, the queue or a setting changed: hear what's
    /// playing and what's next, if not heard yet.
    pub(crate) fn hear_shapes(self: &Rc<Self>) {
        if self.hear() {
            // Lyrics without times can be placed now.
            let t = self
                .player
                .current()
                .and_then(|id| self.lib.borrow().get(id).cloned());
            self.ui().bar.set_lyrics(self, t.as_ref());
        }
    }

    /// `hear_shapes` for a song that just started, whose lyrics are about to
    /// be loaded anyway. True when the playing song's shape is news.
    pub(crate) fn hear(self: &Rc<Self>) -> bool {
        let wanted: Vec<i64> = self
            .around()
            .into_iter()
            .skip(1)
            .flatten()
            .filter(|id| *id >= 0)
            .collect();
        self.shapes.borrow_mut().retain(|id, _| wanted.contains(id));
        for id in wanted {
            if self.shapes.borrow().contains_key(&id) {
                continue;
            }
            let song = self.lib.borrow().get(id).and_then(|t| {
                let path = t.path.to_str()?.to_string();
                Some((path, t.duration_ms <= LONGEST))
            });
            let Some((path, short)) = song else { continue };
            let (mtime, known) = self.db.shape(&path);
            if let Some(bytes) = known {
                // Empty when it was tried and couldn't be heard.
                let shape = Shape::from_bytes(&bytes).map(Rc::new);
                self.shapes.borrow_mut().insert(id, shape);
            } else if !short || !self.pref_bool("learn-sound") {
                continue;
            } else if !self.hearing_shape.replace(true) {
                let c = self.clone();
                glib::spawn_future_local(async move {
                    let file = path.clone();
                    let shape = gio::spawn_blocking(move || shape::analyze(Path::new(&file)))
                        .await
                        .ok()
                        .flatten();
                    c.hearing_shape.set(false);
                    let bytes = shape.as_ref().map(Shape::to_bytes).unwrap_or_default();
                    c.db.save_shape(&path, mtime, &bytes);
                    let shape = shape.map(Rc::new);
                    c.shapes.borrow_mut().insert(id, shape);
                    c.hear_shapes();
                });
            }
        }
        self.show_shape()
    }

    /// Give everyone the playing song's shape, as far as it's known. True
    /// when it's another one than before.
    fn show_shape(&self) -> bool {
        let current = self.player.current();
        let shape = current.and_then(|id| self.shape(id));
        self.set_trims();
        let now = current.zip(shape.as_ref().map(Rc::as_ptr));
        if self.shape_shown.replace(now) == now {
            return false;
        }
        self.vibe.set_shape(shape.clone());
        self.ui().bar.set_shape(shape.clone());
        self.ui().np.set_shape(shape);
        true
    }

    /// Tell the player what silence to skip.
    pub(crate) fn set_trims(&self) {
        let [before, now, next] = self.around();
        let after_next = self.player.queued(2);
        let lib = self.lib.borrow();
        let song = |id: Option<i64>| id.and_then(|id| lib.get(id));
        let together = |a, b| matches!((song(a), song(b)), (Some(a), Some(b)) if follows(a, b));
        let mut trims = HashMap::new();
        if self.pref_bool("skip-silence") {
            for [a, id, b] in [[before, now, next], [now, next, after_next]] {
                if let Some(id) = id
                    && let Some(s) = self.shape(id)
                {
                    let trim = trim(
                        s.sounding(),
                        s.duration_ms(),
                        together(a, Some(id)),
                        together(Some(id), b),
                    );
                    trims.insert(id, trim);
                }
            }
        }
        drop(lib);
        self.player.set_trims(trims);
    }

    /// `lines` without times of the song `id`, placed where they're sung.
    /// `None` when that isn't known (yet: once it is, the lyrics are shown
    /// again).
    pub fn placed_lyrics(self: &Rc<Self>, id: i64, lines: &[Line]) -> Option<Vec<Line>> {
        let shape = self.shape(id)?;
        let words: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        let words = words.join("\n");
        if let Some(p) = self.placed.borrow().as_ref()
            && p.id == id
            && p.words == words
        {
            return p.lines.clone();
        }
        self.placed.replace(Some(Placed {
            id,
            words: words.clone(),
            lines: None,
        }));
        let (c, lines) = (self.clone(), lines.to_vec());
        glib::spawn_future_local(async move {
            let shape = Shape::clone(&shape);
            let placed = gio::spawn_blocking(move || lyrics::place(&lines, &shape))
                .await
                .ok()
                .flatten();
            if placed.is_none() {
                return;
            }
            match c.placed.borrow_mut().as_mut() {
                Some(p) if p.id == id && p.words == words => p.lines = placed,
                // Another song since.
                _ => return,
            }
            if c.player.current() == Some(id) {
                let t = c.lib.borrow().get(id).cloned();
                c.ui().bar.set_lyrics(&c, t.as_ref());
                c.ui().np.lyrics.restyle(&c);
            }
        });
        None
    }

    /// Where the chorus of the playing song begins, each time.
    pub fn set_chorus(&self, at: Vec<u64>) {
        if let Some(ui) = self.ui.get() {
            ui.bar.set_chorus(&at);
            ui.np.set_chorus(&at);
        }
        self.chorus.replace(at);
    }

    /// Ctrl+J: to the next chorus, or back to the first after the last.
    pub fn jump_to_chorus(&self) {
        if self.player.current().is_none() {
            return;
        }
        let next = next_chorus(&self.chorus.borrow(), self.player.position_ms());
        match next {
            Some(ms) => self.player.seek_ms(ms),
            None => self
                .ui()
                .toast("No chorus found: Raag looks for lyrics that repeat"),
        }
    }
}

fn next_chorus(at: &[u64], now: u64) -> Option<u64> {
    at.iter()
        .find(|ms| **ms > now + 1_000)
        .or(at.first())
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::shape::Span;

    #[test]
    fn only_long_silence_is_skipped() {
        let sounding = |start, end| Span { start, end };
        let t = trim(sounding(5_000, 100_000), 110_000, false, false);
        assert_eq!((t.start, t.end), (4_700, Some(100_700)));
        let t = trim(sounding(2_000, 108_500), 110_000, false, false);
        assert_eq!((t.start, t.end), (0, None));
        // Between two songs that belong together, it stays.
        let t = trim(sounding(5_000, 100_000), 110_000, true, true);
        assert_eq!((t.start, t.end), (0, None));
    }

    #[test]
    fn the_next_chorus_then_the_first_again() {
        let at = [40_000, 90_000];
        assert_eq!(next_chorus(&at, 0), Some(40_000));
        assert_eq!(next_chorus(&at, 40_000), Some(90_000));
        assert_eq!(next_chorus(&at, 95_000), Some(40_000));
        assert_eq!(next_chorus(&[], 0), None);
    }
}
