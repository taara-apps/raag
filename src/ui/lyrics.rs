//! Big, karaoke-style lyrics: the sung line springs in with a random move
//! and grooves to the bass, the rest fade with distance, the view glides
//! along (never quite the same way twice), and tapping a line seeks to it.
//! Like a story lyrics sticker, lines come in mixed sizes with a word or two
//! blown up big.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

use super::common::label;
use super::icons::icon;
use super::steps::Steps;
use super::vibe::Vibe;
use crate::app::{Ctx, now};
use crate::library::Track;
use crate::library::lyrics::{self, Lyrics};

const LEVELS: [&str; 6] = ["cur", "past", "n1", "n2", "n3", "far"];

/// Lyrics style choices: (setting, options, default).
pub type Choice<const N: usize> = (&'static str, [&'static str; N], &'static str);
pub const LOOK: Choice<2> = ("lyrics.look", ["Story", "Classic"], "Story");
pub const MOTION: Choice<3> = ("lyrics.motion", ["Funky", "Smooth", "Still"], "Funky");
pub const SIZE: Choice<3> = ("lyrics.size", ["Small", "Medium", "Large"], "Medium");
pub const ALIGN: Choice<2> = ("lyrics.align", ["Left", "Centre"], "Left");
/// Punjabi and Hindi lyrics as written, in Latin letters, or both.
/// ReplayGain: evening out loudness between songs.
pub const REPLAYGAIN: Choice<3> = ("replaygain", ["By Album", "By Track", "Off"], "By Album");
pub const SCRIPT: Choice<3> = ("lyrics.script", ["Original", "Latin", "Both"], "Original");

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Motion {
    #[default]
    Funky,
    Smooth,
    Still,
}

#[derive(Clone, Copy)]
struct Style {
    story: bool,
    motion: Motion,
    size: &'static str,
    centre: bool,
    script: &'static str,
}

impl Style {
    fn get(ctx: &Ctx) -> Style {
        Style {
            story: ctx.choice(LOOK.0, &LOOK.1, LOOK.2) == "Story",
            motion: match ctx.choice(MOTION.0, &MOTION.1, MOTION.2) {
                "Smooth" => Motion::Smooth,
                "Still" => Motion::Still,
                _ => Motion::Funky,
            },
            size: match ctx.choice(SIZE.0, &SIZE.1, SIZE.2) {
                "Small" => "size-s",
                "Large" => "size-l",
                _ => "size-m",
            },
            centre: ctx.choice(ALIGN.0, &ALIGN.1, ALIGN.2) == "Centre",
            script: ctx.choice(SCRIPT.0, &SCRIPT.1, SCRIPT.2),
        }
    }
}

pub struct LyricsView {
    pub root: gtk::Stack,
    scroller: gtk::ScrolledWindow,
    lines_box: gtk::Box,
    lines: RefCell<Vec<(u64, gtk::Widget)>>,
    current: Cell<Option<usize>>,
    source: gtk::Label,
    /// Shown without lyrics: what to do about it.
    none: adw::Bin,
    anim: RefCell<Option<adw::Animation>>,
    touched: Rc<Cell<i64>>,
    vibe: Rc<Vibe>,
    groove: RefCell<Option<Groove>>,
    motion: Cell<Motion>,
}

/// What to do for a song without lyrics, step by step. `asked` is when they
/// were last looked for online, without finding any.
fn no_lyrics(ctx: &Rc<Ctx>, t: &Track, looking: bool, asked: bool) -> Steps {
    if looking {
        return Steps::new(
            None,
            "No lyrics yet",
            "Looking for this song’s lyrics…",
            &[],
        );
    }
    let name = format!("Name it “{}”", lyrics::lrc_name(t));
    let place = format!(
        "Save it next to the song in {}, and it shows up here",
        // Kept on one line: it's one name.
        ctx.music_root_label().replace('/', "/\u{2060}")
    );
    let about = if ctx.lyrics_failed.borrow().contains_key(&t.id) {
        "Couldn’t look online just now. Try again in a moment."
    } else if asked {
        "Raag looked online and found none for this song."
    } else {
        "The words, in time with the song."
    };
    let steps = Steps::new(
        None,
        "No lyrics yet",
        about,
        &[
            "Get a synced lyrics file (.lrc) for this song",
            &name,
            &place,
        ],
    );
    // Looks for this song only, right here; nothing to offer offline.
    if !ctx.offline() {
        let find = super::widgets::pill(None, "Let Raag Find Them", true);
        find.set_tooltip_text(Some(
            "Sends this song’s title, artist, album and length to lrclib.net",
        ));
        let (c, t) = (Rc::downgrade(ctx), t.clone());
        find.connect_clicked(move |_| {
            if let Some(c) = c.upgrade() {
                c.find_lyrics(&t);
                // After this click: the page it's on is about to go.
                glib::idle_add_local_once(move || c.ui().np.lyrics.restyle(&c));
            }
        });
        steps.add_button(&find);
    }
    steps
}

impl LyricsView {
    pub fn new(vibe: Rc<Vibe>) -> Rc<Self> {
        let me = Self::build(vibe.clone());
        let weak = Rc::downgrade(&me);
        vibe.on_wake(move || {
            let Some(me) = weak.upgrade() else {
                return false;
            };
            if let Some(g) = me.groove.borrow().as_ref() {
                g.ensure_tick();
            }
            true
        });
        me
    }

    fn build(vibe: Rc<Vibe>) -> Rc<Self> {
        let lines_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .margin_top(160)
            .margin_bottom(380)
            .build();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .vexpand(true)
            .child(&lines_box)
            .css_classes(["lyr"])
            .build();
        // The footer box is dimmed; dimming its label too made it unreadable.
        let source = label("", &["caption-12"]);
        let foot = gtk::Box::builder()
            .spacing(8)
            .margin_start(16)
            .margin_top(8)
            .margin_bottom(8)
            .css_classes(["dim-label"])
            .build();
        foot.append(&icon("file", 14));
        foot.append(&source);
        let with = gtk::Box::new(gtk::Orientation::Vertical, 0);
        with.append(&EdgeFade::new(&scroller));
        with.append(&foot);

        let none = adw::Bin::builder().vexpand(true).build();

        let root = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .vexpand(true)
            .build();
        root.add_named(&with, Some("lyrics"));
        root.add_named(&none, Some("none"));

        let touched = Rc::new(Cell::new(0));
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let t = touched.clone();
        wheel.connect_scroll(move |_, _, _| {
            t.set(now());
            glib::Propagation::Proceed
        });
        scroller.add_controller(wheel);

        Rc::new(LyricsView {
            root,
            scroller,
            lines_box,
            lines: RefCell::default(),
            current: Cell::new(None),
            source,
            none,
            anim: RefCell::new(None),
            touched,
            vibe,
            groove: RefCell::new(None),
            motion: Cell::default(),
        })
    }

    fn say_none(&self, steps: Steps) {
        self.none.set_child(Some(&steps.root));
    }

    /// Redraw the current song's lyrics after a style or their times
    /// changed, staying where the reader was.
    pub fn restyle(self: &Rc<Self>, ctx: &Rc<Ctx>) {
        let adj = self.scroller.vadjustment();
        let reading = (now() - self.touched.get() <= 4).then(|| adj.value());
        let t = ctx
            .player
            .current()
            .and_then(|id| ctx.lib.borrow().get(id).cloned());
        self.set_track(ctx, t.as_ref());
        if !self.scroller.is_mapped() {
            return;
        }
        // The new lines have no places until they've been laid out: a frame
        // from now.
        let (weak, frames) = (Rc::downgrade(self), Cell::new(0));
        self.scroller.add_tick_callback(move |_, _| {
            frames.set(frames.get() + 1);
            if frames.get() < 3 {
                return glib::ControlFlow::Continue;
            }
            if let Some(me) = weak.upgrade() {
                let line = me
                    .current
                    .get()
                    .and_then(|i| me.lines.borrow().get(i).map(|l| l.1.clone()));
                match (reading, line) {
                    (Some(at), _) => {
                        if let Some(a) = me.anim.take() {
                            a.pause();
                        }
                        me.scroller.vadjustment().set_value(at);
                    }
                    (None, Some(line)) => me.glide_to(&line),
                    _ => {}
                }
            }
            glib::ControlFlow::Break
        });
    }

    pub fn set_track(&self, ctx: &Rc<Ctx>, t: Option<&Track>) {
        while let Some(c) = self.lines_box.first_child() {
            self.lines_box.remove(&c);
        }
        self.lines.borrow_mut().clear();
        self.current.set(None);
        self.groove.replace(None);
        let Some(t) = t else {
            self.root.set_visible_child_name("none");
            self.say_none(Steps::new(
                None,
                "No lyrics yet",
                "Play something to see its lyrics here.",
                &[],
            ));
            return;
        };
        let cached = t.path.to_str().and_then(|p| ctx.db.cached_lyrics(p));
        let lyr = Lyrics::load(t, cached.as_ref().and_then(|c| c.online()));
        // Nothing timed yet: look online (once a week at most once asked).
        let looking = ctx.lyrics_pending.borrow().contains(&t.id);
        let looking = looking
            || lyr.as_ref().is_none_or(|l| !l.is_synced())
                && ctx.lyrics_online()
                && cached
                    .as_ref()
                    .is_none_or(|c| now() - c.checked_at > 7 * 86_400)
                && ctx.lookup_lyrics(t);
        let Some(mut lyr) = lyr else {
            self.root.set_visible_child_name("none");
            self.say_none(no_lyrics(ctx, t, looking, cached.is_some()));
            return;
        };
        let mut source = lyr.source_label(t);
        if !lyr.is_synced()
            && let Some(lines) = ctx.placed_lyrics(t.id, &lyr.lines)
        {
            lyr.lines = lines;
            source.push_str(" by listening to the song");
        }
        if looking {
            source.push_str(" · looking up synced lyrics…");
        }
        self.source.set_label(&source);
        let style = Style::get(ctx);
        self.motion.set(style.motion);
        for c in ["size-s", "size-m", "size-l"] {
            self.lines_box.remove_css_class(c);
        }
        self.lines_box.add_css_class(style.size);
        let (halign, xalign, justify) = if style.centre {
            (gtk::Align::Center, 0.5, gtk::Justification::Center)
        } else {
            (gtk::Align::Start, 0.0, gtk::Justification::Left)
        };
        let mut lines = Vec::new();
        for (i, line) in lyr.lines.iter().enumerate() {
            let widget: gtk::Widget = if line.text.is_empty() {
                let dots = gtk::Box::builder()
                    .spacing(12)
                    .css_classes(["dots"])
                    .halign(halign)
                    .margin_start(16)
                    .margin_end(16)
                    .margin_top(12)
                    .margin_bottom(12)
                    .build();
                for i in 0..3 {
                    dots.append(
                        &gtk::Box::builder()
                            .css_classes(["dot", &format!("d{i}")])
                            .build(),
                    );
                }
                gtk::Revealer::builder()
                    .child(&dots)
                    .transition_type(gtk::RevealerTransitionType::SlideDown)
                    .transition_duration(500)
                    .build()
                    .upcast()
            } else {
                // Punjabi and Hindi in Latin letters, instead or underneath.
                let indic = crate::smart::translit::has_indic(&line.text);
                let latin = indic.then(|| crate::smart::translit::line_to_latin(&line.text));
                let main = match (&latin, style.script) {
                    (Some(l), "Latin") => l.as_str(),
                    _ => line.text.as_str(),
                };
                let markup = if style.story {
                    story_markup(
                        main,
                        crate::library::scanner::fnv1a(line.text.as_bytes()) ^ i as u64,
                    )
                } else {
                    glib::markup_escape_text(main).to_string()
                };
                let l = gtk::Label::builder()
                    .label(markup)
                    .use_markup(true)
                    .wrap(true)
                    .xalign(xalign)
                    .justify(justify)
                    .css_classes(["ly-text"])
                    .build();
                let child: gtk::Widget = match (&latin, style.script) {
                    (Some(lat), "Both") => {
                        let col = gtk::Box::builder()
                            .orientation(gtk::Orientation::Vertical)
                            .spacing(4)
                            .build();
                        col.append(&l);
                        col.append(
                            &gtk::Label::builder()
                                .label(lat)
                                .wrap(true)
                                .xalign(xalign)
                                .justify(justify)
                                .css_classes(["ly-latin"])
                                .build(),
                        );
                        col.upcast()
                    }
                    _ => l.upcast(),
                };
                let b = gtk::Button::builder()
                    .child(&child)
                    .css_classes(["ly", "flat", "far"])
                    .halign(halign)
                    .build();
                let (c, ms) = (ctx.clone(), line.ms);
                b.connect_clicked(move |_| {
                    c.player.seek_ms(ms);
                    c.player.play();
                });
                Groove::new(&self.vibe, &b, style.motion, style.centre).upcast()
            };
            self.lines_box.append(&widget);
            lines.push((line.ms, widget));
        }
        *self.lines.borrow_mut() = lines;
        self.root.set_visible_child_name("lyrics");
        self.scroller.vadjustment().set_value(0.0);
        self.set_position(ctx.player.position_ms());
    }

    pub fn set_position(&self, ms: u64) {
        let lines = self.lines.borrow();
        if lines.is_empty() {
            return;
        }
        let idx = lines.iter().rposition(|(t, _)| *t <= ms).unwrap_or(0);
        if self.current.replace(Some(idx)) == Some(idx) {
            return;
        }
        for (i, (_, w)) in lines.iter().enumerate() {
            if let Some(r) = w.downcast_ref::<gtk::Revealer>() {
                r.set_reveal_child(i == idx);
                continue;
            }
            // Styles live on the button inside the groove.
            let Some(w) = w.first_child() else { continue };
            let level = match i as isize - idx as isize {
                0 => "cur",
                d if d < 0 => "past",
                1 => "n1",
                2 => "n2",
                3 => "n3",
                _ => "far",
            };
            for l in LEVELS {
                if l != level {
                    w.remove_css_class(l);
                }
            }
            w.add_css_class(level);
        }
        let target = lines[idx].1.clone();
        drop(lines);
        let next = target.downcast_ref::<Groove>().cloned();
        if let Some(old) = self.groove.replace(next.clone()) {
            old.set_active(false);
        }
        if let Some(g) = next {
            g.set_active(true);
        }
        // Don't fight someone reading ahead.
        if now() - self.touched.get() > 4 {
            self.glide_to(&target);
        }
    }

    fn glide_to(&self, w: &gtk::Widget) {
        let Some(p) = w.compute_point(&self.lines_box, &graphene::Point::new(0.0, 0.0)) else {
            return;
        };
        let adj = self.scroller.vadjustment();
        let target = (p.y() as f64 + self.lines_box.margin_top() as f64
            - self.scroller.height() as f64 * 0.32)
            .clamp(0.0, (adj.upper() - adj.page_size()).max(0.0));
        if let Some(a) = self.anim.take() {
            a.pause();
        }
        let a2 = adj.clone();
        let target_cb = adw::CallbackAnimationTarget::new(move |v| a2.set_value(v));
        // Mix it up: sometimes smooth, sometimes a little overshoot, sometimes a spring.
        let pick = if self.motion.get() == Motion::Funky {
            fastrand::u8(0..4)
        } else {
            3
        };
        let anim: adw::Animation = match pick {
            0 => {
                let damping = 0.55 + fastrand::f64() * 0.3;
                let spring = adw::SpringParams::new(damping, 1.0, 120.0 + fastrand::f64() * 80.0);
                let a = adw::SpringAnimation::new(
                    &self.scroller,
                    adj.value(),
                    target,
                    spring,
                    target_cb,
                );
                a.upcast()
            }
            pick => {
                let (easing, ms) = match pick {
                    1 => (adw::Easing::EaseOutBack, 650),
                    2 => (adw::Easing::EaseOutQuint, 900),
                    _ => (adw::Easing::EaseOutCubic, 700),
                };
                let a = adw::TimedAnimation::new(
                    &self.scroller,
                    adj.value(),
                    target,
                    ms + fastrand::u32(0..200),
                    target_cb,
                );
                a.set_easing(easing);
                a.upcast()
            }
        };
        anim.play();
        self.anim.replace(Some(anim));
    }
}

/// Pango markup giving a line its own look: a size for the whole line, and
/// sometimes a word or two blown up with the rest shrunk around them. Seeded
/// by the line, so a song always looks the same.
fn story_markup(text: &str, seed: u64) -> String {
    let mut rng = fastrand::Rng::with_seed(seed);
    let words: Vec<&str> = text.split_whitespace().collect();
    let short = words.len() <= 4;
    let (size, weight, spacing) = match rng.u8(0..10) {
        0..=3 => (100, 800, 0),
        4 | 5 => (78, 650, 0),
        6 | 7 => (122, 850, -1536),
        _ if short => (150, 900, -2560),
        _ => (112, 800, -1024),
    };
    // Pop a word or two out of longer lines: the longest-looking ones win more often.
    let mut big = vec![false; words.len()];
    if words.len() >= 3 && rng.u8(0..10) < 6 {
        for _ in 0..rng.usize(1..=2) {
            let pick = (0..words.len()).max_by_key(|&w| words[w].chars().count() + rng.usize(0..6));
            if let Some(w) = pick {
                big[w] = true;
            }
        }
    }
    let any_big = big.contains(&true);
    let body = words
        .iter()
        .zip(&big)
        .map(|(w, &b)| {
            let w = glib::markup_escape_text(w);
            match (b, any_big) {
                (true, _) => format!(
                    "<span size=\"150%\" weight=\"900\" letter_spacing=\"-2048\">{w}</span>"
                ),
                (false, true) => format!("<span size=\"88%\">{w}</span>"),
                _ => w.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    format!("<span size=\"{size}%\" weight=\"{weight}\" letter_spacing=\"{spacing}\">{body}</span>")
}

/// How a line moves: a damped wobble when it becomes the sung line, then a
/// groove that follows the voice while it stays sung, and rests when the
/// singing does. Rolled fresh every time.
#[derive(Clone, Copy, Default)]
pub struct Moves {
    // Entrance amplitudes, decaying with a damped spring.
    pop: f32,
    tilt: f32,
    dx: f32,
    dy: f32,
    stretch: f32,
    freq: f32,
    damp: f32,
    // Groove while sung.
    throb: f32,
    bob: f32,
    lean: f32,
    sway: f32,
    phase: f32,
}

thread_local! {
    static LAST_ENTRANCE: Cell<u8> = const { Cell::new(u8::MAX) };
}

impl Moves {
    fn roll(motion: Motion) -> Self {
        match motion {
            Motion::Funky => Self::funky(),
            // A small, steady pop and a gentle pulse.
            Motion::Smooth => Moves {
                pop: -0.06,
                freq: 1.2,
                damp: 6.0,
                throb: 0.015,
                ..Default::default()
            },
            Motion::Still => Moves::default(),
        }
    }

    fn funky() -> Self {
        let sign = || if fastrand::bool() { 1.0 } else { -1.0 };
        let mut m = Moves {
            freq: 1.4 + fastrand::f32() * 1.8,
            damp: 3.5 + fastrand::f32() * 3.5,
            sway: 0.8 + fastrand::f32() * 1.6,
            phase: fastrand::f32() * std::f32::consts::TAU,
            ..Default::default()
        };
        // One main entrance, never the same twice in a row, sometimes a second on top.
        let main = LAST_ENTRANCE.with(|last| {
            let mut k = fastrand::u8(0..5);
            if k == last.get() {
                k = (k + 1 + fastrand::u8(0..4)) % 5;
            }
            last.set(k);
            k
        });
        let extra = fastrand::bool()
            .then(|| fastrand::u8(0..5))
            .filter(|&k| k != main);
        for (k, strength) in [(Some(main), 1.0), (extra, 0.45)] {
            let Some(k) = k else { continue };
            let amp = strength * (0.7 + fastrand::f32() * 0.6);
            match k {
                0 => m.pop = -0.14 * amp,
                1 => m.tilt = 3.5 * amp * sign(),
                2 => m.dx = -46.0 * amp,
                3 => m.dy = 26.0 * amp * sign(),
                _ => m.stretch = 0.12 * amp * sign(),
            }
        }
        // Groove: a mix of throb, bob and lean in random proportions.
        m.throb = fastrand::f32() * 0.05;
        m.bob = fastrand::f32() * 6.0;
        m.lean = fastrand::f32() * 1.6 * sign();
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn story_markup_is_stable_and_escaped() {
        let a = story_markup("Rock & <roll> all night long", 7);
        assert_eq!(a, story_markup("Rock & <roll> all night long", 7));
        assert!(a.contains("&amp;") && a.contains("&lt;roll&gt;"));
        assert!(gtk::pango::parse_markup(&a, '\0').is_ok());
        for seed in 0..50 {
            assert!(
                gtk::pango::parse_markup(&story_markup("one two three four five", seed), '\0')
                    .is_ok()
            );
        }
    }
}

mod groove_imp {
    use super::*;

    #[derive(Default)]
    pub struct Groove {
        pub vibe: RefCell<Option<Rc<Vibe>>>,
        pub moves: Cell<Moves>,
        pub start: Cell<i64>,
        pub active: Cell<bool>,
        pub motion: Cell<Motion>,
        pub centre: Cell<bool>,
        pub tick: RefCell<Option<gtk::TickCallbackId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Groove {
        const NAME: &'static str = "RaagGroove";
        type Type = super::Groove;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for Groove {
        fn dispose(&self) {
            if let Some(t) = self.tick.take() {
                t.remove();
            }
            while let Some(c) = self.obj().first_child() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for Groove {
        fn snapshot(&self, s: &gtk::Snapshot) {
            let obj = self.obj();
            let Some(child) = obj.first_child() else {
                return;
            };
            let vibe = self.vibe.borrow().clone();
            let Some((kick, voice, singing, time)) =
                vibe.filter(|v| v.motion.get()).and_then(|v| {
                    let t = self.elapsed()?;
                    let on = if self.active.get() { 1.0 } else { 0.0 };
                    Some((
                        self.kick(t),
                        v.voice.get() * on,
                        v.singing.get() * on,
                        v.time.get() as f32,
                    ))
                })
            else {
                obj.snapshot_child(&child, s);
                return;
            };
            let m = self.moves.get();
            let sway = (time * m.sway + m.phase).sin() * singing;
            let scale = 1.0 + m.pop * kick + m.throb * voice;
            let rot = m.tilt * kick + m.lean * (voice + sway * 0.3);
            let (dx, dy) = (m.dx * kick, m.dy * kick - m.bob * voice);
            let h = child.height() as f32 / 2.0;
            // Pivot where the text starts: the left edge, or the middle when centred.
            let px = if self.centre.get() {
                child.width() as f32 / 2.0
            } else {
                16.0
            };
            s.save();
            s.translate(&graphene::Point::new(px + dx, h + dy));
            s.rotate(rot);
            s.scale(
                scale * (1.0 + m.stretch * kick),
                scale * (1.0 - m.stretch * kick),
            );
            s.translate(&graphene::Point::new(-px, -h));
            obj.snapshot_child(&child, s);
            s.restore();
        }
    }

    impl Groove {
        /// Seconds since the entrance started, or None once fully at rest.
        pub fn elapsed(&self) -> Option<f32> {
            let now = self.obj().frame_clock()?.frame_time();
            let t = (now - self.start.get()) as f32 / 1e6;
            (self.active.get() || self.kick_alive(t)).then_some(t.max(0.0))
        }

        pub fn kick(&self, t: f32) -> f32 {
            let m = self.moves.get();
            (-m.damp * t).exp() * (std::f32::consts::TAU * m.freq * t).cos()
        }

        pub fn kick_alive(&self, t: f32) -> bool {
            (-self.moves.get().damp * t).exp() > 0.004
        }
    }
}

glib::wrapper! {
    pub struct Groove(ObjectSubclass<groove_imp::Groove>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Groove {
    fn new(vibe: &Rc<Vibe>, child: &impl IsA<gtk::Widget>, motion: Motion, centre: bool) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().vibe.replace(Some(vibe.clone()));
        obj.imp().motion.set(motion);
        obj.imp().centre.set(centre);
        obj.set_halign(if centre {
            gtk::Align::Center
        } else {
            gtk::Align::Start
        });
        child.set_parent(&obj);
        obj.connect_map(|g| g.ensure_tick());
        obj
    }

    fn set_active(&self, on: bool) {
        let imp = self.imp();
        imp.active.set(on);
        if on {
            imp.moves.set(Moves::roll(imp.motion.get()));
            imp.start
                .set(self.frame_clock().map_or(0, |c| c.frame_time()));
        }
        self.ensure_tick();
        self.queue_draw();
    }

    /// Tick only while on screen and moving: the sung line grooves while
    /// music plays; an outgoing line finishes its wobble, then stops.
    fn ensure_tick(&self) {
        let imp = self.imp();
        let reduced = imp.vibe.borrow().as_ref().is_some_and(|v| !v.motion.get());
        if reduced
            || imp.motion.get() == Motion::Still
            || imp.tick.borrow().is_some()
            || !self.is_mapped()
        {
            return;
        }
        let id = self.add_tick_callback(|w, clock| {
            let imp = w.imp();
            let (playing, due) = imp
                .vibe
                .borrow()
                .as_ref()
                .map(|v| {
                    v.tick(clock.frame_time());
                    (
                        v.playing.get() && v.motion.get(),
                        v.frame_due(clock.frame_time()),
                    )
                })
                .unwrap_or((false, true));
            if due {
                w.queue_draw();
            }
            let t = (clock.frame_time() - imp.start.get()) as f32 / 1e6;
            if w.is_mapped() && ((imp.active.get() && playing) || imp.kick_alive(t)) {
                glib::ControlFlow::Continue
            } else {
                w.queue_draw();
                imp.tick.take();
                glib::ControlFlow::Break
            }
        });
        imp.tick.replace(Some(id));
    }
}

/// How tall the fade at the top and bottom of the lyrics is (px).
const FADE: f32 = 40.0;

mod fade_imp {
    use super::*;

    #[derive(Default)]
    pub struct EdgeFade {}

    #[glib::object_subclass]
    impl ObjectSubclass for EdgeFade {
        const NAME: &'static str = "RaagEdgeFade";
        type Type = super::EdgeFade;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for EdgeFade {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for EdgeFade {
        fn snapshot(&self, s: &gtk::Snapshot) {
            let obj = self.obj();
            let (w, h) = (obj.width() as f32, obj.height() as f32);
            if w <= 0.0 || h <= 0.0 {
                return;
            }
            let edge = (FADE / h).min(0.25);
            // Only the alpha counts: this is the mask, not a colour on screen.
            let clear = gdk::RGBA::new(0.0, 0.0, 0.0, 0.0);
            let solid = gdk::RGBA::new(0.0, 0.0, 0.0, 1.0);
            s.push_mask(gsk::MaskMode::Alpha);
            s.append_linear_gradient(
                &graphene::Rect::new(0.0, 0.0, w, h),
                &graphene::Point::new(0.0, 0.0),
                &graphene::Point::new(0.0, h),
                &[
                    gsk::ColorStop::new(0.0, clear),
                    gsk::ColorStop::new(edge, solid),
                    gsk::ColorStop::new(1.0 - edge, solid),
                    gsk::ColorStop::new(1.0, clear),
                ],
            );
            s.pop();
            self.parent_snapshot(s);
            s.pop();
        }
    }
}

glib::wrapper! {
    /// Lyrics fade out at the top and bottom instead of being sliced off.
    pub struct EdgeFade(ObjectSubclass<fade_imp::EdgeFade>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl EdgeFade {
    fn new(child: &impl IsA<gtk::Widget>) -> Self {
        let obj: Self = glib::Object::new();
        obj.set_vexpand(true);
        child.set_parent(&obj);
        obj
    }
}
