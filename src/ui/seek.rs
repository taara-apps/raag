//! The seek bar in its moods: Line (a plain line with a dot), Squiggle (a
//! wave that flows while playing and flattens on pause), Live bars (the
//! real spectrum), Comet, Song Shape (how loud the song is all along, with
//! a dot where each chorus begins).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

use super::common::fmt_time;
use super::vibe::{BARS, Vibe};
use crate::app::ProgressStyle;
use crate::library::shape::Shape;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Variant {
    /// Small, accent-colored, in the player bar.
    #[default]
    Bar,
    /// Large, white, in Now Playing.
    Hero,
}

/// Styles that only change as the song moves on.
fn still(s: ProgressStyle) -> bool {
    matches!(s, ProgressStyle::Line | ProgressStyle::Shape)
}

type SeekFn = Box<dyn Fn(f64)>;

mod imp {
    use super::*;

    pub struct Seek {
        pub vibe: RefCell<Option<Rc<Vibe>>>,
        pub variant: Cell<Variant>,
        pub style: Cell<ProgressStyle>,
        pub frac: Cell<f64>,
        /// Where the knob was last drawn.
        pub drawn: Cell<f64>,
        /// The song's length (ms), for the keyboard and screen readers.
        pub duration: Cell<u64>,
        pub drag: Cell<Option<f64>>,
        pub drag_start: Cell<f64>,
        /// 0 = flat line, 1 = full wave; eases with play state.
        pub amp: Cell<f32>,
        pub phase: Cell<f32>,
        pub last: Cell<i64>,
        /// The song's shape, the bars last made of it, and its choruses (ms).
        pub shape: RefCell<Option<Rc<Shape>>>,
        pub bars: RefCell<Vec<f32>>,
        pub marks: RefCell<Vec<u64>>,
        pub on_seek: RefCell<Option<SeekFn>>,
        pub tick: RefCell<Option<gtk::TickCallbackId>>,
    }

    impl Default for Seek {
        fn default() -> Self {
            Seek {
                vibe: RefCell::new(None),
                variant: Cell::new(Variant::Bar),
                style: Cell::new(ProgressStyle::Squiggle),
                frac: Cell::new(0.0),
                drawn: Cell::new(0.0),
                duration: Cell::new(0),
                drag: Cell::new(None),
                drag_start: Cell::new(0.0),
                amp: Cell::new(0.0),
                phase: Cell::new(0.0),
                last: Cell::new(0),
                shape: RefCell::default(),
                bars: RefCell::default(),
                marks: RefCell::default(),
                on_seek: RefCell::new(None),
                tick: RefCell::new(None),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Seek {
        const NAME: &'static str = "RaagSeek";
        type Type = super::Seek;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Seek {}

    impl WidgetImpl for Seek {
        fn measure(&self, o: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            let h = if self.variant.get() == Variant::Hero {
                52
            } else {
                20
            };
            match o {
                // No wider than the smallest cover, which it sits under.
                gtk::Orientation::Horizontal => (60, 200, -1, -1),
                _ => (h, h, -1, -1),
            }
        }

        fn snapshot(&self, s: &gtk::Snapshot) {
            let Some(vibe) = self.vibe.borrow().clone() else {
                return;
            };
            let obj = self.obj();
            let (w, h) = (obj.width() as f32, obj.height() as f32);
            let hero = self.variant.get() == Variant::Hero;
            let frac = self.drag.get().unwrap_or(self.frac.get()).clamp(0.0, 1.0) as f32;
            self.drawn.set(self.frac.get());
            let x = w * frac;
            let cy = h / 2.0;
            let fg = obj.color();
            // Ink, like every control. With Album Colours it glows, and in
            // Now Playing it's white over the album's backdrop.
            let album = crate::ui::album_colours();
            let played = if hero && album { fg } else { accent(&vibe) };
            let trough = gdk::RGBA::new(
                fg.red(),
                fg.green(),
                fg.blue(),
                if hero && album { 0.24 } else { 0.18 },
            );
            let pill = |s: &gtk::Snapshot, r: graphene::Rect, c: &gdk::RGBA| {
                s.push_rounded_clip(&gsk::RoundedRect::from_rect(r, r.height() / 2.0));
                s.append_color(c, &r);
                s.pop();
            };

            // Live bars are all movement: reduced motion gets the line.
            let style = match self.style.get() {
                ProgressStyle::Live if !vibe.motion.get() => ProgressStyle::Line,
                // Not heard yet, or a stream.
                ProgressStyle::Shape if self.shape.borrow().is_none() => ProgressStyle::Line,
                style => style,
            };
            match style {
                ProgressStyle::Line => {
                    let th = if hero { 5.0 } else { 4.0 };
                    pill(s, graphene::Rect::new(0.0, cy - th / 2.0, w, th), &trough);
                    if x > 0.0 {
                        pill(
                            s,
                            graphene::Rect::new(0.0, cy - th / 2.0, x.max(th), th),
                            &played,
                        );
                    }
                    let rad = if hero { 8.0 } else { 6.5 };
                    let knob = graphene::Rect::new(x - rad, cy - rad, rad * 2.0, rad * 2.0);
                    let rr = gsk::RoundedRect::from_rect(knob, rad);
                    s.append_outset_shadow(
                        &rr,
                        &gdk::RGBA::new(0.0, 0.0, 0.0, 0.35),
                        0.0,
                        1.0,
                        0.0,
                        4.0,
                    );
                    s.push_rounded_clip(&rr);
                    s.append_color(&played, &knob);
                    s.pop();
                }
                ProgressStyle::Squiggle => {
                    let th = 4.0;
                    if x < w {
                        pill(s, graphene::Rect::new(x, cy - th / 2.0, w - x, th), &trough);
                    }
                    let amp = self.amp.get() * if hero { 7.0 } else { 3.0 };
                    let wl = if hero { 32.0 } else { 16.0 };
                    if x > 1.0 {
                        let b = gsk::PathBuilder::new();
                        let step = 2.0;
                        let mut px = 0.0;
                        b.move_to(0.0, cy);
                        while px <= x {
                            let y = cy
                                + amp
                                    * ((px / wl) * std::f32::consts::TAU - self.phase.get()).sin();
                            b.line_to(px, y);
                            px += step;
                        }
                        let stroke = gsk::Stroke::new(if hero { 4.0 } else { 3.0 });
                        stroke.set_line_cap(gsk::LineCap::Round);
                        stroke.set_line_join(gsk::LineJoin::Round);
                        s.append_stroke(&b.to_path(), &stroke, &played);
                    }
                    if hero {
                        let knob = graphene::Rect::new(x - 3.0, cy - 13.0, 6.0, 26.0);
                        let rr = gsk::RoundedRect::from_rect(knob, 3.0);
                        if album {
                            s.append_outset_shadow(
                                &rr,
                                &gdk::RGBA::new(1.0, 1.0, 1.0, 0.65),
                                0.0,
                                0.0,
                                0.0,
                                14.0,
                            );
                        }
                        pill(s, knob, &played);
                    }
                }
                ProgressStyle::Live => {
                    let n = if hero { 40 } else { 56 };
                    let gap = if hero { 4.0 } else { 2.0 };
                    let bw = ((w - gap * (n as f32 - 1.0)) / n as f32).max(1.0);
                    let bars = vibe.bars.borrow();
                    let playing = vibe.playing.get();
                    for i in 0..n {
                        // Fold the spectrum across the width so it reads as one shape.
                        let band = ((i as f32 / n as f32) * BARS as f32 * 1.6) as usize % BARS;
                        let v = bars[band];
                        let base = if playing { 0.28 } else { 0.18 };
                        let bh = (h * (base + (1.0 - base) * v)).max(3.0);
                        let bx = i as f32 * (bw + gap);
                        let c = if bx + bw / 2.0 <= x { &played } else { &trough };
                        pill(s, graphene::Rect::new(bx, cy - bh / 2.0, bw, bh), c);
                    }
                }
                ProgressStyle::Shape => {
                    let (bw, gap) = if hero { (3.0, 2.0) } else { (2.0, 2.0) };
                    let n = ((w + gap) / (bw + gap)).floor().max(1.0) as usize;
                    let mut bars = self.bars.borrow_mut();
                    if bars.len() != n
                        && let Some(shape) = self.shape.borrow().as_ref()
                    {
                        *bars = shape.bars(n);
                    }
                    // Room above for the dots.
                    let dot = if hero { 5.0 } else { 3.0 };
                    let tall = h - 2.0 * (dot + 1.0);
                    for (i, v) in bars.iter().enumerate() {
                        let bh = (tall * (0.12 + 0.88 * v)).max(bw);
                        let bx = i as f32 * (bw + gap);
                        let c = if bx + bw / 2.0 <= x { &played } else { &trough };
                        pill(s, graphene::Rect::new(bx, cy - bh / 2.0, bw, bh), c);
                    }
                    let duration = self.duration.get() as f32;
                    for at in self.marks.borrow().iter().filter(|_| duration > 0.0) {
                        let mx = (w * *at as f32 / duration).clamp(dot / 2.0, w - dot / 2.0);
                        let r = graphene::Rect::new(mx - dot / 2.0, 0.0, dot, dot);
                        pill(s, r, &played);
                    }
                }
                ProgressStyle::Comet => {
                    let th = if hero { 6.0 } else { 4.0 };
                    pill(s, graphene::Rect::new(0.0, cy - th / 2.0, w, th), &trough);
                    if x > 0.0 && !album {
                        pill(s, graphene::Rect::new(0.0, cy - th / 2.0, x, th), &played);
                    } else if x > 0.0 {
                        let r = graphene::Rect::new(0.0, cy - th / 2.0, x, th);
                        let bright = if hero { tint_bright(&vibe) } else { played };
                        s.append_outset_shadow(
                            &gsk::RoundedRect::from_rect(r, th / 2.0),
                            &bright,
                            0.0,
                            0.0,
                            0.0,
                            16.0,
                        );
                        s.push_rounded_clip(&gsk::RoundedRect::from_rect(r, th / 2.0));
                        s.append_linear_gradient(
                            &r,
                            &graphene::Point::new(0.0, cy),
                            &graphene::Point::new(x, cy),
                            &[
                                gsk::ColorStop::new(0.0, gdk::RGBA::new(1.0, 1.0, 1.0, 0.12)),
                                gsk::ColorStop::new(0.65, bright),
                                gsk::ColorStop::new(1.0, gdk::RGBA::WHITE),
                            ],
                        );
                        s.pop();
                    }
                    let pulse = if vibe.playing.get() && vibe.motion.get() {
                        1.0 + 0.14 * (vibe.time.get() as f32 * 4.5).sin().abs()
                            + vibe.bass.get() * 0.2
                    } else {
                        1.0
                    };
                    let rad = if hero { 9.0 } else { 6.0 } * pulse;
                    let head = graphene::Rect::new(x - rad, cy - rad, rad * 2.0, rad * 2.0);
                    let rr = gsk::RoundedRect::from_rect(head, rad);
                    if album {
                        s.append_outset_shadow(&rr, &tint_bright(&vibe), 0.0, 0.0, 6.0, 22.0);
                        s.append_outset_shadow(
                            &rr,
                            &gdk::RGBA::new(1.0, 1.0, 1.0, 0.22),
                            0.0,
                            0.0,
                            4.0,
                            0.0,
                        );
                    }
                    s.push_rounded_clip(&rr);
                    s.append_color(if album { &gdk::RGBA::WHITE } else { &played }, &head);
                    s.pop();
                }
            }
        }
    }

    /// Same formula as the CSS accent (`oklch(from tint .68 .17 h)`), or
    /// ink when colours don't follow the music.
    pub fn accent(v: &Vibe) -> gdk::RGBA {
        if !v.match_colors.get() {
            return crate::ui::ink();
        }
        let c = crate::color::tint(v.palette().accent, 0.68, 0.17);
        gdk::RGBA::new(c[0], c[1], c[2], 1.0)
    }

    fn tint_bright(v: &Vibe) -> gdk::RGBA {
        let p = v.palette();
        let c = crate::color::tint(p.accent, 0.78, 0.15);
        gdk::RGBA::new(c[0], c[1], c[2], 0.9)
    }
}

pub use imp::accent;

glib::wrapper! {
    pub struct Seek(ObjectSubclass<imp::Seek>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Seek {
    pub fn new(vibe: Rc<Vibe>, variant: Variant) -> Self {
        let obj: Self = glib::Object::builder()
            .property("accessible-role", gtk::AccessibleRole::Slider)
            .build();
        obj.set_hexpand(true);
        obj.set_valign(gtk::Align::Center);
        obj.set_cursor_from_name(Some("pointer"));
        obj.set_tooltip_text(Some("Seek"));
        obj.set_focusable(true);
        obj.add_css_class("seek-bar");
        obj.update_property(&[
            gtk::accessible::Property::Label("Seek"),
            gtk::accessible::Property::ValueMin(0.0),
            gtk::accessible::Property::ValueMax(100.0),
        ]);
        let imp = obj.imp();
        imp.vibe.replace(Some(vibe));
        imp.variant.set(variant);

        let drag = gtk::GestureDrag::new();
        drag.connect_drag_begin(|g, x, _| {
            let Some(w) = g.widget().and_downcast::<Seek>() else {
                return;
            };
            // Ours: the bottom sheet would otherwise take the drag as a
            // swipe (sliding the bar away and leaving the knob stuck).
            g.set_state(gtk::EventSequenceState::Claimed);
            let f = (x / w.width().max(1) as f64).clamp(0.0, 1.0);
            w.imp().drag_start.set(f);
            w.imp().drag.set(Some(f));
            w.queue_draw();
        });
        drag.connect_drag_update(|g, dx, _| {
            let Some(w) = g.widget().and_downcast::<Seek>() else {
                return;
            };
            let f = (w.imp().drag_start.get() + dx / w.width().max(1) as f64).clamp(0.0, 1.0);
            w.imp().drag.set(Some(f));
            w.queue_draw();
        });
        drag.connect_drag_end(|g, _, _| {
            let Some(w) = g.widget().and_downcast::<Seek>() else {
                return;
            };
            if let Some(f) = w.imp().drag.take() {
                w.imp().frac.set(f);
                if let Some(cb) = w.imp().on_seek.borrow().as_ref() {
                    cb(f);
                }
            }
        });
        // Taken away mid-drag anyway: let go, so the knob follows the song.
        drag.connect_cancel(|g, _| {
            if let Some(w) = g.widget().and_downcast::<Seek>() {
                w.imp().drag.take();
                w.queue_draw();
            }
        });
        obj.add_controller(drag);

        // Left and Right move 10 seconds (as in the full player), Home and
        // End jump to the ends. With Ctrl they're still Previous and Next.
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(|keys, key, _, mods| {
            use gdk::{Key, ModifierType};
            let Some(w) = keys.widget().and_downcast::<Seek>() else {
                return glib::Propagation::Proceed;
            };
            let duration = w.imp().duration.get() as f64;
            let held =
                ModifierType::CONTROL_MASK | ModifierType::ALT_MASK | ModifierType::SHIFT_MASK;
            if duration <= 0.0 || mods.intersects(held) {
                return glib::Propagation::Proceed;
            }
            let at = w.imp().frac.get();
            let step = 10_000.0 / duration;
            let to = match key {
                Key::Left => at - step,
                Key::Right => at + step,
                Key::Home => 0.0,
                // A second short of the end, not straight to the next song.
                Key::End => 1.0 - 1_000.0 / duration,
                _ => return glib::Propagation::Proceed,
            }
            .clamp(0.0, 1.0);
            w.set_fraction(to);
            if let Some(cb) = w.imp().on_seek.borrow().as_ref() {
                cb(to);
            }
            glib::Propagation::Stop
        });
        obj.add_controller(keys);

        let weak = obj.downgrade();
        obj.imp()
            .vibe
            .borrow()
            .as_ref()
            .expect("vibe")
            .on_wake(move || {
                let Some(w) = weak.upgrade() else {
                    return false;
                };
                w.ensure_tick();
                true
            });
        obj.connect_map(|w| w.ensure_tick());
        // Hidden mid-drag (Now Playing opened over it): let go, so the knob
        // follows the song again instead of staying where the drag left it.
        obj.connect_unmap(|w| {
            if w.imp().drag.take().is_some() {
                w.queue_draw();
            }
        });
        obj
    }

    /// Test runs: (where the song is, where a drag holds the knob).
    #[cfg(feature = "devtools")]
    pub fn debug_state(&self) -> (f64, Option<f64>) {
        (self.imp().frac.get(), self.imp().drag.get())
    }

    pub fn connect_seek(&self, f: impl Fn(f64) + 'static) {
        self.imp().on_seek.replace(Some(Box::new(f)));
    }

    pub fn set_duration(&self, ms: u64) {
        if self.imp().duration.replace(ms) != ms {
            self.say_position();
        }
    }

    /// Tell screen readers where the song is: "1:23 of 3:45".
    fn say_position(&self) {
        let imp = self.imp();
        let (f, duration) = (imp.frac.get(), imp.duration.get());
        let text = format!(
            "{} of {}",
            fmt_time((f * duration as f64) as u64),
            fmt_time(duration)
        );
        self.update_property(&[
            gtk::accessible::Property::ValueNow((f * 100.0).floor()),
            gtk::accessible::Property::ValueText(&text),
        ]);
    }

    /// Redraws once the knob is half a pixel from where it was last drawn
    /// (one position update moves it less than that) and tells screen readers
    /// each percent.
    pub fn set_fraction(&self, f: f64) {
        let imp = self.imp();
        let old = imp.frac.replace(f);
        let w = self.width().max(1) as f64;
        if ((f - imp.drawn.get()) * w).abs() >= 0.5 {
            self.queue_draw();
        }
        if (f * 100.0).floor() != (old * 100.0).floor() {
            self.say_position();
        }
    }

    pub fn set_shape(&self, shape: Option<Rc<Shape>>) {
        let imp = self.imp();
        imp.shape.replace(shape);
        imp.bars.borrow_mut().clear();
        self.queue_draw();
    }

    /// Where the chorus begins, each time (ms).
    pub fn set_marks(&self, at: &[u64]) {
        self.imp().marks.replace(at.to_vec());
        self.queue_draw();
    }

    pub fn set_style(&self, s: ProgressStyle) {
        self.imp().style.set(s);
        self.queue_draw();
        self.ensure_tick();
    }

    /// Animated styles tick while music plays (and while the wave settles
    /// after a pause); the still ones only redraw when the position moves.
    fn ensure_tick(&self) {
        let imp = self.imp();
        if imp.tick.borrow().is_some() || !self.is_mapped() || still(imp.style.get()) {
            return;
        }
        imp.last.set(0);
        let id = self.add_tick_callback(|w, clock| {
            let imp = w.imp();
            let now = clock.frame_time();
            let last = imp.last.replace(now);
            let dt = if last == 0 {
                0.016
            } else {
                ((now - last) as f32 / 1e6).clamp(0.0, 0.1)
            };
            let (playing, motion) = imp
                .vibe
                .borrow()
                .as_ref()
                .map(|v| (v.playing.get(), v.motion.get()))
                .unwrap_or((false, false));
            if let Some(v) = imp.vibe.borrow().as_ref() {
                v.tick(now);
            }
            let target = if playing && motion { 1.0 } else { 0.0 };
            let amp = imp.amp.get();
            let new_amp = amp + (target - amp) * (dt * 5.0).min(1.0);
            imp.amp.set(new_amp);
            if playing && motion {
                let speed = if imp.variant.get() == Variant::Hero {
                    3.4
                } else {
                    6.0
                };
                imp.phase
                    .set((imp.phase.get() + dt * speed) % std::f32::consts::TAU);
            }
            let live_decay = imp.style.get() == ProgressStyle::Live
                && imp
                    .vibe
                    .borrow()
                    .as_ref()
                    .is_some_and(|v| v.energy.get() > 0.002);
            let keep = !still(imp.style.get())
                && ((playing && motion) || (amp - new_amp).abs() > 0.001 || (live_decay && motion));
            // In step with the other animations, 30 times a second.
            let due = imp.vibe.borrow().as_ref().is_none_or(|v| v.frame_due(now));
            if due || !keep {
                w.queue_draw();
            }
            if keep && w.is_mapped() {
                glib::ControlFlow::Continue
            } else {
                imp.tick.take();
                glib::ControlFlow::Break
            }
        });
        imp.tick.replace(Some(id));
    }
}
