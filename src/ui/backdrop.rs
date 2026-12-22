//! Living backgrounds, all driven by the shared `Vibe`:
//! - `Immersive`: Now Playing. Blurred, drifting cover plus three colour
//!   blobs that wander and swell with the bass.
//! - `Aura`: the library view. A tinted surface with two soft glows at the top.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

use super::vibe::Vibe;
use crate::color;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Immersive,
    Aura,
}

pub fn rgba(c: [f32; 3], a: f32) -> gdk::RGBA {
    gdk::RGBA::new(c[0], c[1], c[2], a)
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Backdrop {
        pub vibe: RefCell<Option<Rc<Vibe>>>,
        pub mode: Cell<Mode>,
        pub tick: RefCell<Option<gtk::TickCallbackId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Backdrop {
        const NAME: &'static str = "RaagBackdrop";
        type Type = super::Backdrop;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Backdrop {}

    impl WidgetImpl for Backdrop {
        fn snapshot(&self, s: &gtk::Snapshot) {
            let Some(vibe) = self.vibe.borrow().clone() else {
                return;
            };
            let obj = self.obj();
            let (w, h) = (obj.width() as f32, obj.height() as f32);
            // Plain look: the window's own background shows through.
            if w <= 0.0 || h <= 0.0 || !crate::ui::album_colours() {
                return;
            }
            match self.mode.get() {
                Mode::Aura => aura(s, &vibe, w, h),
                Mode::Immersive => immersive(s, &vibe, w, h),
            }
        }
    }

    fn glow(
        s: &gtk::Snapshot,
        full: &graphene::Rect,
        x: f32,
        y: f32,
        rx: f32,
        ry: f32,
        c: gdk::RGBA,
    ) {
        let clear = gdk::RGBA::new(c.red(), c.green(), c.blue(), 0.0);
        s.append_radial_gradient(
            full,
            &graphene::Point::new(x, y),
            rx,
            ry,
            0.0,
            1.0,
            &[gsk::ColorStop::new(0.0, c), gsk::ColorStop::new(1.0, clear)],
        );
    }

    /// Blurred cover, drifting and slowly turning, crossfading on track change.
    fn drifting_cover(s: &gtk::Snapshot, vibe: &Vibe, w: f32, h: f32, alpha: f32, zoom_base: f32) {
        let t = vibe.time.get() as f32;
        let motion = vibe.motion.get();
        let zoom = zoom_base
            + if motion {
                0.1 * (t * 0.157).sin().abs() + vibe.bass.get() * 0.05
            } else {
                0.0
            };
        let side = w.max(h) * zoom;
        let (cx, cy) = if motion {
            (
                w / 2.0 - (t * 0.157).sin() * w * 0.04,
                h / 2.0 + (t * 0.121).cos() * h * 0.03,
            )
        } else {
            (w / 2.0, h / 2.0)
        };
        let angle = if motion { (t * 0.031).sin() * 6.0 } else { 0.0 };
        let rect = graphene::Rect::new(-side / 2.0, -side / 2.0, side, side);
        let fade = vibe.cover_fade.get();
        let draw = |tex: &gdk::Texture, a: f32| {
            if a <= 0.01 {
                return;
            }
            s.save();
            s.translate(&graphene::Point::new(cx, cy));
            s.rotate(angle);
            s.push_opacity(a as f64);
            s.append_scaled_texture(tex, gsk::ScalingFilter::Linear, &rect);
            s.pop();
            s.restore();
        };
        if let Some(prev) = vibe.prev_blur.borrow().as_ref() {
            draw(prev, alpha * (1.0 - fade));
        }
        if let Some(cur) = vibe.blur.borrow().as_ref() {
            draw(cur, alpha * fade);
        }
    }

    fn immersive(s: &gtk::Snapshot, vibe: &Vibe, w: f32, h: f32) {
        let full = graphene::Rect::new(0.0, 0.0, w, h);
        let p = vibe.palette();
        let t = vibe.time.get() as f32;
        let bass = vibe.bass.get();
        let motion = vibe.motion.get();
        s.append_color(&gdk::RGBA::new(0.078, 0.078, 0.094, 1.0), &full);
        drifting_cover(s, vibe, w, h, 0.85, 1.4);

        // Three wandering blobs (the design's d1/d2/d3 drifts).
        let m = |a: f32, b: f32| if motion { (t * a).sin() * b } else { 0.0 };
        let c3 = [
            (p.accent[0] + p.second[0]) / 2.0,
            (p.accent[1] + p.second[1]) / 2.0,
            (p.accent[2] + p.second[2]) / 2.0,
        ];
        let blob = 0.5 + bass * 0.25;
        glow(
            s,
            &full,
            140.0 + m(0.29, 140.0),
            100.0 + m(0.21, 90.0),
            520.0,
            520.0,
            rgba(p.accent, blob),
        );
        glow(
            s,
            &full,
            w - 130.0 + m(0.24, -180.0),
            h - 70.0 + m(0.19, -90.0),
            480.0,
            480.0,
            rgba(p.second, blob),
        );
        glow(
            s,
            &full,
            w * 0.36 + 190.0 + m(0.35, 110.0),
            h * 0.28 + 190.0 + m(0.33, -130.0),
            330.0,
            330.0,
            rgba(c3, blob * 0.9),
        );

        // radial-gradient(ellipse at 70% 45%, rgba(10,10,14,.25), rgba(10,10,14,.62))
        s.append_radial_gradient(
            &full,
            &graphene::Point::new(w * 0.7, h * 0.45),
            w * 0.8,
            h * 0.8,
            0.0,
            1.0,
            &[
                gsk::ColorStop::new(0.0, gdk::RGBA::new(0.04, 0.04, 0.055, 0.25)),
                gsk::ColorStop::new(1.0, gdk::RGBA::new(0.04, 0.04, 0.055, 0.62)),
            ],
        );
    }

    fn aura(s: &gtk::Snapshot, vibe: &Vibe, w: f32, h: f32) {
        let full = graphene::Rect::new(0.0, 0.0, w, h);
        if !vibe.match_colors.get() {
            s.append_color(&gdk::RGBA::new(0.114, 0.114, 0.125, 1.0), &full);
            return;
        }
        let p = vibe.raw_palette();
        s.append_color(&rgba(color::tint(p.accent, 0.18, 0.03), 1.0), &full);
        let band = 460.0f32.min(h);
        let top = graphene::Rect::new(0.0, 0.0, w, band);
        glow(
            s,
            &top,
            w * 0.88,
            0.0,
            w * 0.55 * 0.7,
            band * 0.75 * 0.7,
            rgba(color::tint(p.accent, 0.62, 0.18), 0.30),
        );
        glow(
            s,
            &top,
            w * 0.08,
            0.0,
            w * 0.45 * 0.7,
            band * 0.6 * 0.7,
            rgba(color::tint(p.second, 0.6, 0.16), 0.22),
        );
    }
}

glib::wrapper! {
    pub struct Backdrop(ObjectSubclass<imp::Backdrop>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Backdrop {
    pub fn new(vibe: Rc<Vibe>, mode: Mode) -> Self {
        let obj: Self = glib::Object::new();
        obj.set_hexpand(true);
        obj.set_vexpand(true);
        obj.set_can_target(false);
        obj.imp().vibe.replace(Some(vibe));
        obj.imp().mode.set(mode);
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
        obj
    }

    /// Tick only while something moves: the library aura during a colour
    /// fade, Now Playing's backdrop while music plays or settles.
    fn ensure_tick(&self) {
        let imp = self.imp();
        // The plain look draws nothing here, so there's nothing to animate.
        if imp.tick.borrow().is_some() || !self.is_mapped() || !crate::ui::album_colours() {
            return;
        }
        // Sound and play/pause don't move the aura; only a colour fade does.
        if imp.mode.get() == Mode::Aura
            && !imp
                .vibe
                .borrow()
                .as_ref()
                .is_some_and(|v| v.palette_changing())
        {
            return;
        }
        let id = self.add_tick_callback(|w, clock| {
            let imp = w.imp();
            let Some(vibe) = imp.vibe.borrow().clone() else {
                return glib::ControlFlow::Break;
            };
            let moved = vibe.tick(clock.frame_time());
            // The library aura sits behind everything: repainting it each frame
            // would repaint the whole window, so it only moves on track change.
            let active = match imp.mode.get() {
                Mode::Aura => vibe.palette_changing(),
                _ => moved && vibe.motion.get(),
            } && crate::ui::album_colours();
            if active && vibe.frame_due(clock.frame_time()) {
                w.queue_draw();
            }
            if active && w.is_mapped() {
                glib::ControlFlow::Continue
            } else {
                // One last frame shows the settled state.
                w.queue_draw();
                imp.tick.take();
                glib::ControlFlow::Break
            }
        });
        imp.tick.replace(Some(id));
    }
}

mod cover_imp {
    use super::*;

    #[derive(Default)]
    pub struct FloatingCover {
        pub vibe: RefCell<Option<Rc<Vibe>>>,
        pub size: Cell<i32>,
        /// Against the left edge, in line with the title under it.
        pub at_start: Cell<bool>,
        pub tick: RefCell<Option<gtk::TickCallbackId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FloatingCover {
        const NAME: &'static str = "RaagFloatingCover";
        type Type = super::FloatingCover;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for FloatingCover {}

    impl WidgetImpl for FloatingCover {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            // It shrinks (down to 160 px) when the window is short, so the
            // controls still fit.
            let s = self.size.get();
            (s.min(160), s, -1, -1)
        }

        fn snapshot(&self, s: &gtk::Snapshot) {
            let Some(vibe) = self.vibe.borrow().clone() else {
                return;
            };
            let obj = self.obj();
            let (w, h) = (obj.width() as f32, obj.height() as f32);
            // It stays still: no floating, no pulsing to the beat.
            let side = (self.size.get() as f32).min(w.min(h)).max(1.0);
            let x = if self.at_start.get() {
                0.0
            } else {
                (w - side) / 2.0
            };
            let rect = graphene::Rect::new(x, (h - side) / 2.0, side, side);
            let rr = gsk::RoundedRect::from_rect(rect, 16.0);
            let p = vibe.palette();
            let playing = vibe.playing.get();
            let glow_c = color::tint(
                [
                    (p.accent[0] + p.second[0]) / 2.0,
                    (p.accent[1] + p.second[1]) / 2.0,
                    (p.accent[2] + p.second[2]) / 2.0,
                ],
                0.6,
                0.15,
            );
            let album = crate::ui::album_colours();
            if playing && album {
                s.append_outset_shadow(&rr, &rgba(glow_c, 0.8), 0.0, 34.0, -22.0, 70.0);
                s.append_outset_shadow(
                    &rr,
                    &gdk::RGBA::new(0.0, 0.0, 0.0, 0.28),
                    0.0,
                    8.0,
                    0.0,
                    22.0,
                );
            } else if playing {
                s.append_outset_shadow(
                    &rr,
                    &gdk::RGBA::new(0.0, 0.0, 0.0, 0.3),
                    0.0,
                    10.0,
                    -8.0,
                    30.0,
                );
            } else {
                s.append_outset_shadow(
                    &rr,
                    &gdk::RGBA::new(0.0, 0.0, 0.0, 0.45),
                    0.0,
                    10.0,
                    -14.0,
                    30.0,
                );
            }
            s.push_rounded_clip(&rr);
            let swap = vibe.cover_swap.get();
            let prev = vibe.prev_cover.borrow().clone().filter(|_| swap < 1.0);
            match vibe.cover.borrow().as_ref() {
                // Cross-fading from the last song's cover.
                Some(tex) if prev.is_some() => {
                    if let Some(old) = &prev {
                        s.append_scaled_texture(old, gsk::ScalingFilter::Trilinear, &rect);
                    }
                    s.push_opacity(swap as f64);
                    s.append_scaled_texture(tex, gsk::ScalingFilter::Trilinear, &rect);
                    s.pop();
                }
                Some(tex) => s.append_scaled_texture(tex, gsk::ScalingFilter::Trilinear, &rect),
                None if !album => {
                    let fg = obj.color();
                    s.append_color(&gdk::RGBA::new(fg.red(), fg.green(), fg.blue(), 0.1), &rect);
                }
                None => s.append_linear_gradient(
                    &rect,
                    &graphene::Point::new(rect.x(), rect.y()),
                    &graphene::Point::new(rect.x() + side, rect.y() + side),
                    &[
                        gsk::ColorStop::new(0.0, rgba(p.accent, 1.0)),
                        gsk::ColorStop::new(1.0, rgba(p.second, 1.0)),
                    ],
                ),
            }
            s.pop();
        }
    }
}

glib::wrapper! {
    pub struct FloatingCover(ObjectSubclass<cover_imp::FloatingCover>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl FloatingCover {
    pub fn new(vibe: Rc<Vibe>, size: i32) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().vibe.replace(Some(vibe));
        obj.imp().size.set(size);
        obj.set_halign(gtk::Align::Center);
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
        obj
    }

    pub fn size(&self) -> i32 {
        self.imp().size.get()
    }

    pub fn set_size(&self, size: i32) {
        self.imp().size.set(size);
        self.queue_resize();
    }

    /// Against the left edge (wide windows), or in the middle (phones).
    pub fn set_at_start(&self, on: bool) {
        self.imp().at_start.set(on);
        self.set_halign(if on {
            gtk::Align::Start
        } else {
            gtk::Align::Center
        });
        self.queue_draw();
    }

    /// Redrawn while the shared beat runs (covers cross-fade on it).
    fn ensure_tick(&self) {
        let imp = self.imp();
        if imp.tick.borrow().is_some() || !self.is_mapped() {
            return;
        }
        let id = self.add_tick_callback(|w, clock| {
            let imp = w.imp();
            let (moved, due) = imp
                .vibe
                .borrow()
                .as_ref()
                .map(|v| (v.tick(clock.frame_time()), v.frame_due(clock.frame_time())))
                .unwrap_or((false, true));
            if due || !moved {
                w.queue_draw();
            }
            if moved && w.is_mapped() {
                glib::ControlFlow::Continue
            } else {
                imp.tick.take();
                glib::ControlFlow::Break
            }
        });
        imp.tick.replace(Some(id));
    }
}

mod ring_imp {
    use super::*;

    #[derive(Default)]
    pub struct PulseRing {
        pub vibe: RefCell<Option<Rc<Vibe>>>,
        pub tick: RefCell<Option<gtk::TickCallbackId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PulseRing {
        const NAME: &'static str = "RaagPulseRing";
        type Type = super::PulseRing;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for PulseRing {}

    impl WidgetImpl for PulseRing {
        fn snapshot(&self, s: &gtk::Snapshot) {
            let Some(vibe) = self.vibe.borrow().clone() else {
                return;
            };
            if !vibe.playing.get() || !vibe.motion.get() || !crate::ui::album_colours() {
                return;
            }
            let obj = self.obj();
            let (w, h) = (obj.width() as f32, obj.height() as f32);
            // Grows and fades every 1.8 s, like a ripple.
            let t = (vibe.time.get() % 1.8 / 1.8) as f32;
            let r = w.min(h) / 2.0 * (1.0 + 0.65 * t) - 1.0;
            let c = obj.color();
            let rect = graphene::Rect::new(w / 2.0 - r, h / 2.0 - r, r * 2.0, r * 2.0);
            let b = gsk::PathBuilder::new();
            b.add_rounded_rect(&gsk::RoundedRect::from_rect(rect, r));
            s.append_stroke(
                &b.to_path(),
                &gsk::Stroke::new(2.0),
                &gdk::RGBA::new(c.red(), c.green(), c.blue(), 0.6 * (1.0 - t)),
            );
        }
    }
}

glib::wrapper! {
    /// The ripple around Now Playing's play button. Drawn by hand on the
    /// shared 30 fps beat (a CSS animation forced 60 fps, even unseen).
    pub struct PulseRing(ObjectSubclass<ring_imp::PulseRing>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl PulseRing {
    pub fn new(vibe: Rc<Vibe>) -> Self {
        let obj: Self = glib::Object::new();
        obj.set_can_target(false);
        obj.add_css_class("pulse-ring");
        obj.imp().vibe.replace(Some(vibe));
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
        obj
    }

    fn ensure_tick(&self) {
        let imp = self.imp();
        let moves = imp.vibe.borrow().as_ref().is_some_and(|v| v.motion.get());
        if imp.tick.borrow().is_some() || !self.is_mapped() || !moves || !crate::ui::album_colours()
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
                    let ripples = v.playing.get() && v.motion.get() && crate::ui::album_colours();
                    (ripples, v.frame_due(clock.frame_time()))
                })
                .unwrap_or((false, true));
            if due || !playing {
                w.queue_draw();
            }
            if playing && w.is_mapped() {
                glib::ControlFlow::Continue
            } else {
                imp.tick.take();
                glib::ControlFlow::Break
            }
        });
        imp.tick.replace(Some(id));
    }
}
