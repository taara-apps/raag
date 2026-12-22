//! The little equalizer next to whatever is playing: three bars that show
//! its low, middle and high sounds (each on its own rhythm when the sound
//! isn't being followed). Drawn by hand and stepped by the player's position
//! updates (ten a second), so it shares their frames instead of adding its
//! own; it only moves while playing and on screen. (A CSS animation kept
//! GTK repainting the whole window 60 times a second: a third of a core.)

use std::cell::{Cell, RefCell};

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, graphene, gsk};

const BAR: f32 = 3.0;
const GAP: f32 = 2.0;

thread_local! {
    /// Equalizers that are playing and on screen.
    static MOVING: RefCell<Vec<glib::WeakRef<Eq>>> = const { RefCell::new(Vec::new()) };
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Eq {
        pub running: Cell<bool>,
        pub listed: Cell<bool>,
        /// Seconds of animation so far; frozen while paused.
        pub t: Cell<f64>,
        pub last: Cell<i64>,
        /// The real sound, low to high (0–1), when it's being followed.
        pub heard: Cell<Option<[f32; 3]>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Eq {
        const NAME: &'static str = "RaagEq";
        type Type = super::Eq;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Eq {}

    impl WidgetImpl for Eq {
        fn measure(&self, o: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            let s = match o {
                gtk::Orientation::Horizontal => (BAR * 3.0 + GAP * 2.0) as i32,
                _ => super::height(&self.obj()),
            };
            (s, s, -1, -1)
        }

        fn snapshot(&self, s: &gtk::Snapshot) {
            let obj = self.obj();
            let h = obj.height() as f32;
            let c = obj.color();
            let t = self.t.get();
            // Each bar its own speed and phase, like the old 620/800/950 ms.
            for (i, (speed, phase)) in [(1.0 / 0.8, 0.0), (1.0 / 0.62, 0.4), (1.0 / 0.95, 0.53)]
                .into_iter()
                .enumerate()
            {
                let wave = 0.5 - 0.5 * ((t * speed + phase) * std::f64::consts::TAU).cos();
                let level = match self.heard.get() {
                    Some(v) => 0.4 + 0.6 * v[i],
                    None => 0.4 + 0.6 * wave as f32,
                };
                let bh = (h * level).max(2.0);
                let r = graphene::Rect::new(i as f32 * (BAR + GAP), h - bh, BAR, bh);
                s.push_rounded_clip(&gsk::RoundedRect::from_rect(r, 1.5));
                s.append_color(&c, &r);
                s.pop();
            }
        }

        fn map(&self) {
            self.parent_map();
            self.obj().sync();
        }

        fn unmap(&self) {
            self.parent_unmap();
            self.obj().sync();
        }
    }
}

glib::wrapper! {
    pub struct Eq(ObjectSubclass<imp::Eq>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

fn height(w: &Eq) -> i32 {
    if w.has_css_class("small") { 11 } else { 14 }
}

impl Eq {
    /// Join or leave the list `step` moves.
    fn sync(&self) {
        let imp = self.imp();
        let want = imp.running.get() && self.is_mapped();
        if want == imp.listed.replace(want) {
            return;
        }
        if want {
            imp.last.set(glib::monotonic_time());
            MOVING.with(|m| m.borrow_mut().push(self.downgrade()));
        } else {
            MOVING.with(|m| {
                m.borrow_mut()
                    .retain(|w| w.upgrade().is_some_and(|w| &w != self))
            });
        }
    }
}

/// Whether any equalizer is playing and on screen.
pub fn showing() -> bool {
    MOVING.with(|m| m.borrow().iter().any(|w| w.upgrade().is_some()))
}

/// Move every playing equalizer one step (called with each position update,
/// so they draw in the same frame), to the sound `heard` if it's known.
pub fn step(heard: Option<[f32; 3]>) {
    let now = glib::monotonic_time();
    // Motion reduced: the bars still say what's playing, standing still.
    let moves = gtk::Settings::default().is_none_or(|s| s.is_gtk_enable_animations());
    MOVING.with(|m| {
        m.borrow_mut().retain(|w| {
            let Some(e) = w.upgrade() else { return false };
            let imp = e.imp();
            let passed = now - imp.last.replace(now);
            if moves {
                imp.t.set(imp.t.get() + passed as f64 / 1e6);
                imp.heard.set(heard);
                e.queue_draw();
            }
            true
        })
    });
}

/// Three bars shown next to whatever is playing.
pub fn eq() -> Eq {
    let e: Eq = glib::Object::builder()
        .property("accessible-role", gtk::AccessibleRole::Img)
        .build();
    e.update_property(&[gtk::accessible::Property::Label("Paused")]);
    e.add_css_class("eq");
    e.set_valign(gtk::Align::Center);
    e.set_halign(gtk::Align::Center);
    e
}

/// Bars move only while the song plays (and the widget is on screen).
pub fn set_eq_running(eq: &Eq, running: bool) {
    if eq.imp().running.replace(running) != running {
        let name = if running { "Playing" } else { "Paused" };
        eq.update_property(&[gtk::accessible::Property::Label(name)]);
    }
    eq.sync();
}
