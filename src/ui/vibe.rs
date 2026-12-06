//! Shared animation state that makes the UI feel alive: palette crossfades,
//! cover crossfades, audio-reactive bars, bass pulse and a springy "breath".
//! Ticked once per frame by whichever widget draws first. Widgets only tick
//! while something moves; `wake` brings them back when there's news (a new
//! song, play/pause, a cover, sound), so an idle window costs nothing.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use gtk::gdk;

use crate::color::Palette;

pub const BARS: usize = 28;
type Clock = Box<dyn Fn() -> Option<u64>>;
/// Restarts a widget's ticking; false once the widget is gone.
type Waker = Box<dyn Fn() -> bool>;
const PALETTE_MS: f32 = 1100.0;
const COVER_MS: f32 = 800.0;
/// The cover itself cross-fades faster than the glow behind it (Motion:
/// about 300 ms at most).
const COVER_SWAP_MS: f32 = 250.0;

pub struct Vibe {
    pal_from: Cell<Palette>,
    pal_to: Cell<Palette>,
    pal_start: Cell<Option<i64>>,
    pal_now: Cell<Palette>,

    pub cover: RefCell<Option<gdk::Texture>>,
    pub blur: RefCell<Option<gdk::Texture>>,
    pub prev_blur: RefCell<Option<gdk::Texture>>,
    cover_start: Cell<Option<i64>>,
    pub cover_fade: Cell<f32>,
    /// The cover a new one is fading in over, and how far it has come.
    pub prev_cover: RefCell<Option<gdk::Texture>>,
    pub cover_swap: Cell<f32>,

    frames: RefCell<VecDeque<(u64, Vec<f32>)>>,
    raw: RefCell<Vec<f32>>,
    pub bars: RefCell<[f32; BARS]>,
    pub bass: Cell<f32>,
    pub energy: Cell<f32>,

    pub playing: Cell<bool>,
    pub breath: Cell<f32>,
    breath_vel: Cell<f32>,
    /// Animated time in seconds; only advances while music plays.
    pub time: Cell<f64>,
    pub motion: Cell<bool>,
    /// "Match Colours to Music"
    pub match_colors: Cell<bool>,

    last_frame: Cell<i64>,
    animating: Cell<bool>,
    clock: RefCell<Option<Clock>>,
    wakers: RefCell<Vec<Waker>>,
    gate: Cell<i64>,
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Default for Vibe {
    fn default() -> Self {
        Vibe {
            pal_from: Cell::new(Palette::default()),
            pal_to: Cell::new(Palette::default()),
            pal_start: Cell::new(None),
            pal_now: Cell::new(Palette::default()),
            cover: RefCell::new(None),
            blur: RefCell::new(None),
            prev_blur: RefCell::new(None),
            cover_start: Cell::new(None),
            cover_fade: Cell::new(1.0),
            prev_cover: RefCell::new(None),
            cover_swap: Cell::new(1.0),
            frames: RefCell::default(),
            raw: RefCell::default(),
            bars: RefCell::new([0.0; BARS]),
            bass: Cell::new(0.0),
            energy: Cell::new(0.0),
            playing: Cell::new(false),
            breath: Cell::new(0.92),
            breath_vel: Cell::new(0.0),
            time: Cell::new(0.0),
            motion: Cell::new(true),
            match_colors: Cell::new(true),
            last_frame: Cell::new(0),
            animating: Cell::new(true),
            clock: RefCell::new(None),
            wakers: RefCell::default(),
            gate: Cell::new(0),
        }
    }
}

impl Vibe {
    /// Whether animated widgets should draw this frame: everyone together,
    /// at most 30 times a second. Slow drifts and pulses look the same at
    /// 30, and each frame repaints the whole window.
    pub fn frame_due(&self, frame_us: i64) -> bool {
        let last = self.gate.get();
        if frame_us == last {
            return true;
        }
        // A little under 33 ms, so every other 60 Hz frame qualifies.
        if frame_us - last >= 30_000 {
            self.gate.set(frame_us);
            return true;
        }
        false
    }

    pub fn on_wake(&self, f: impl Fn() -> bool + 'static) {
        self.wakers.borrow_mut().push(Box::new(f));
    }

    /// Something about how things move changed: let stopped animations look
    /// again.
    pub fn poke(&self) {
        self.animating.set(true);
        self.wake();
    }

    fn wake(&self) {
        let wakers = std::mem::take(&mut *self.wakers.borrow_mut());
        let mut alive: Vec<Waker> = wakers.into_iter().filter(|f| f()).collect();
        // Keep any registered while waking.
        alive.append(&mut self.wakers.borrow_mut());
        *self.wakers.borrow_mut() = alive;
    }

    pub fn set_clock(&self, f: impl Fn() -> Option<u64> + 'static) {
        self.clock.replace(Some(Box::new(f)));
    }

    /// The animated palette, or a neutral one when colours don't follow the music.
    pub fn palette(&self) -> Palette {
        if self.match_colors.get() {
            self.pal_now.get()
        } else {
            Palette::neutral()
        }
    }

    /// True while a palette crossfade is in progress.
    pub fn palette_changing(&self) -> bool {
        self.pal_start.get().is_some()
    }

    /// Repaint the tint (e.g. when "Match Colours" is toggled).
    pub fn refresh_palette(&self) {
        self.set_palette(self.pal_to.get());
    }

    pub fn raw_palette(&self) -> Palette {
        self.pal_now.get()
    }

    pub fn set_palette(&self, p: Palette) {
        self.pal_from.set(self.pal_now.get());
        self.pal_to.set(p);
        self.pal_start.set(Some(-1));
        self.animating.set(true);
        self.wake();
    }

    pub fn set_cover(&self, cover: Option<gdk::Texture>, blur: Option<gdk::Texture>) {
        let old = self.blur.replace(blur);
        self.prev_blur.replace(old);
        let old_cover = self.cover.replace(cover);
        // Fade only from one cover to another (not in from nothing, and
        // not when the same cover comes again).
        let changed = match (&old_cover, self.cover.borrow().as_ref()) {
            (Some(a), Some(b)) => a != b,
            _ => false,
        };
        self.prev_cover.replace(old_cover.filter(|_| changed));
        self.cover_swap.set(if changed { 0.0 } else { 1.0 });
        self.cover_fade.set(0.0);
        self.cover_start.set(Some(-1));
        self.animating.set(true);
        self.wake();
    }

    pub fn set_playing(&self, playing: bool) {
        self.playing.set(playing);
        self.animating.set(true);
        if !playing {
            self.frames.borrow_mut().clear();
        }
        self.wake();
    }

    pub fn push_spectrum(&self, running_time: u64, magnitudes: Vec<f32>) {
        let mut f = self.frames.borrow_mut();
        f.push_back((running_time, magnitudes));
        while f.len() > 30 {
            f.pop_front();
        }
        drop(f);
        self.animating.set(true);
        self.wake();
    }

    /// The spectrum was switched off: let the bars fall.
    pub fn clear_spectrum(&self) {
        self.frames.borrow_mut().clear();
        self.raw.borrow_mut().clear();
        self.wake();
    }

    /// Advance all animations to `frame_us`. Returns whether anything moved.
    pub fn tick(&self, frame_us: i64) -> bool {
        if frame_us == self.last_frame.get() {
            return self.animating.get();
        }
        let last = self.last_frame.replace(frame_us);
        let dt = if last == 0 {
            0.016
        } else {
            ((frame_us - last) as f32 / 1e6).clamp(0.0, 0.1)
        };
        let motion = self.motion.get();
        let mut moving = false;

        // Palette crossfade
        if let Some(start) = self.pal_start.get() {
            let start = if start < 0 {
                self.pal_start.set(Some(frame_us));
                frame_us
            } else {
                start
            };
            let t = if motion {
                (frame_us - start) as f32 / 1000.0 / PALETTE_MS
            } else {
                1.0
            };
            self.pal_now
                .set(self.pal_from.get().lerp(&self.pal_to.get(), smoothstep(t)));
            if t >= 1.0 {
                self.pal_start.set(None);
            }
            moving = true;
        }

        // Cover crossfade
        if let Some(start) = self.cover_start.get() {
            let start = if start < 0 {
                self.cover_start.set(Some(frame_us));
                frame_us
            } else {
                start
            };
            let t = if motion {
                (frame_us - start) as f32 / 1000.0 / COVER_MS
            } else {
                1.0
            };
            self.cover_fade.set(smoothstep(t));
            let swap = if motion {
                (frame_us - start) as f32 / 1000.0 / COVER_SWAP_MS
            } else {
                1.0
            };
            self.cover_swap.set(smoothstep(swap.min(1.0)));
            if swap >= 1.0 {
                self.prev_cover.replace(None);
            }
            if t >= 1.0 {
                self.cover_start.set(None);
                self.prev_blur.replace(None);
            }
            moving = true;
        }

        // Spectrum: apply the newest frame we should be hearing by now.
        let now_rt = self.clock.borrow().as_ref().and_then(|c| c());
        {
            let mut frames = self.frames.borrow_mut();
            let mut latest = None;
            while let Some((rt, _)) = frames.front() {
                if now_rt.is_none_or(|now| *rt <= now) {
                    latest = frames.pop_front().map(|(_, m)| m);
                } else {
                    break;
                }
            }
            if let Some(m) = latest {
                self.raw.replace(m);
            }
        }
        let playing = self.playing.get();
        let raw = self.raw.borrow();
        let norm = |db: f32| ((db + 80.0) / 80.0).clamp(0.0, 1.0);
        let mut bars = self.bars.borrow_mut();
        let n = raw.len();
        let mut energy = 0.0;
        for (i, bar) in bars.iter_mut().enumerate() {
            // Log-spaced bands from ~60 Hz to ~14 kHz (93.75 Hz per raw band).
            let target = if playing && n > 0 {
                let lo = (0.64 * (220.0f32).powf(i as f32 / BARS as f32)) as usize;
                let hi =
                    ((0.64 * (220.0f32).powf((i + 1) as f32 / BARS as f32)) as usize).max(lo + 1);
                let v = raw[lo.min(n - 1)..hi.min(n)]
                    .iter()
                    .cloned()
                    .fold(-80.0f32, f32::max);
                let v = ((norm(v) - 0.18) / 0.82).max(0.0);
                // Gentle treble lift so the right side isn't flat.
                (v.powf(1.3) * (1.0 + i as f32 / BARS as f32 * 0.6)).min(1.0)
            } else {
                0.0
            };
            if target > *bar {
                *bar += (target - *bar) * (dt * 28.0).min(1.0);
            } else {
                *bar = (*bar - dt * 1.6).max(target);
            }
            energy += *bar;
            if *bar > 0.002 {
                moving = true;
            }
        }
        self.energy.set(energy / BARS as f32);
        let bass_target = if playing && motion && n > 2 {
            ((norm(raw[0].max(raw[1])) - 0.35) / 0.65).max(0.0)
        } else {
            0.0
        };
        let bass = self.bass.get();
        let bass = if !motion {
            0.0
        } else if bass_target > bass {
            bass + (bass_target - bass) * (dt * 30.0).min(1.0)
        } else {
            (bass - dt * 2.2).max(bass_target)
        };
        self.bass.set(bass);
        drop(raw);
        drop(bars);

        // Springy breath: the cover leans in when music plays.
        let target = if playing { 1.0 } else { 0.92 };
        if motion {
            let (k, c) = (140.0, 14.0);
            let x = self.breath.get();
            let v = self.breath_vel.get() + (k * (target - x) - c * self.breath_vel.get()) * dt;
            self.breath_vel.set(v);
            self.breath.set(x + v * dt);
            if (target - x).abs() > 0.0005 || v.abs() > 0.0005 {
                moving = true;
            }
        } else {
            self.breath.set(target);
        }

        if playing && motion {
            self.time.set(self.time.get() + dt as f64);
            moving = true;
        }
        self.animating.set(moving);
        moving
    }
}
