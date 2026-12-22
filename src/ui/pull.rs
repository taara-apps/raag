//! Phones: pull a page down from its top to look for new music. A small
//! circle comes down with the finger, and turns until Raag has looked.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;

use crate::app::Ctx;

/// The finger goes this far before it counts as a pull.
const DECIDE: f64 = 12.0;
/// How far the circle comes down at most, and how far is far enough.
const MOST: f64 = 96.0;
const ENOUGH: f64 = 60.0;
/// It hides behind the top edge, this far up.
const HIDDEN: f64 = -40.0;
/// Turning for less than this looks like a mistake.
const LEAST: Duration = Duration::from_millis(900);

/// How far the circle has come when the finger has gone `by`: along with it
/// at first, then slower and slower.
fn pulled(by: f64) -> f64 {
    let by = (by - DECIDE).max(0.0);
    MOST * (1.0 - (-by / 140.0).exp())
}

/// Whether a drag is a pull: down, and not sideways.
fn is_pull(dx: f64, dy: f64) -> bool {
    dy > DECIDE && dy > 1.5 * dx.abs()
}

/// What the finger is on scrolls, and is at its top.
fn at_top(from: Option<gtk::Widget>, page: &gtk::Widget) -> bool {
    let mut at = from;
    while let Some(w) = at {
        if &w == page {
            return false;
        }
        // Shelves only go sideways: the page around them counts.
        if let Some(s) = w.downcast_ref::<gtk::ScrolledWindow>()
            && s.vscrollbar_policy() != gtk::PolicyType::Never
        {
            let a = s.vadjustment();
            return a.value() <= a.lower() + 1.0;
        }
        at = w.parent();
    }
    false
}

/// What the finger on the page is up to.
#[derive(Clone, Copy, PartialEq)]
enum Finger {
    /// Something that's no business of ours.
    Elsewhere,
    /// Down at the top of a page: it could become a pull.
    Down,
    Pulling,
}

pub struct Pull {
    circle: gtk::Box,
    moving: RefCell<Option<adw::TimedAnimation>>,
    at: Cell<f64>,
    busy: Cell<bool>,
}

/// Pulling down on `page` rescans the music folders.
pub fn attach(ctx: &Rc<Ctx>, page: &gtk::Overlay) -> Rc<Pull> {
    let circle = gtk::Box::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Start)
        .can_target(false)
        .visible(false)
        .css_classes(["pull"])
        .build();
    let spinner = adw::Spinner::new();
    spinner.set_hexpand(true);
    spinner.update_property(&[gtk::accessible::Property::Label("Looking for new music")]);
    circle.append(&spinner);
    page.add_overlay(&circle);
    let pull = Rc::new(Pull {
        circle,
        moving: RefCell::default(),
        at: Cell::new(HIDDEN),
        busy: Cell::new(false),
    });

    let drag = gtk::GestureDrag::new();
    drag.set_touch_only(true);
    // Before the page itself, which would scroll.
    drag.set_propagation_phase(gtk::PropagationPhase::Capture);
    let now = Rc::new(Cell::new(Finger::Elsewhere));
    let (c, n, me) = (ctx.clone(), now.clone(), pull.clone());
    drag.connect_drag_begin(move |g, x, y| {
        let ok = g.widget().is_some_and(|page| {
            !super::widgets::is_wide()
                && !me.busy.get()
                && !c.ui().np_open()
                && at_top(page.pick(x, y, gtk::PickFlags::DEFAULT), &page)
        });
        n.set(if ok { Finger::Down } else { Finger::Elsewhere });
    });
    let (n, me) = (now.clone(), pull.clone());
    drag.connect_drag_update(move |g, dx, dy| {
        if n.get() == Finger::Down {
            if is_pull(dx, dy) {
                g.set_state(gtk::EventSequenceState::Claimed);
                n.set(Finger::Pulling);
            } else if dy < -DECIDE || dx.abs() > DECIDE {
                // Up or sideways first: that's a scroll, whatever follows.
                n.set(Finger::Elsewhere);
            }
        }
        if n.get() == Finger::Pulling {
            me.put(pulled(dy));
        }
    });
    let (n, me) = (now.clone(), pull.clone());
    drag.connect_cancel(move |_, _| {
        if n.replace(Finger::Elsewhere) == Finger::Pulling {
            me.glide(HIDDEN);
        }
    });
    let (c, me) = (ctx.clone(), pull.clone());
    drag.connect_drag_end(move |_, _, _| {
        if now.replace(Finger::Elsewhere) == Finger::Pulling {
            me.let_go(&c);
        }
    });
    page.add_controller(drag);
    pull
}

impl Pull {
    fn put(&self, at: f64) {
        self.moving.replace(None);
        self.show_at(at);
    }

    fn show_at(&self, at: f64) {
        self.at.set(at);
        self.circle.set_visible(at > HIDDEN);
        // A margin can't be negative; higher than the top is see-through.
        self.circle.set_margin_top(at.max(0.0) as i32);
        self.circle
            .set_opacity(((at - HIDDEN) / (ENOUGH - HIDDEN)).clamp(0.0, 1.0));
    }

    /// Move there by itself. (It jumps with animations turned off.)
    fn glide(self: &Rc<Self>, to: f64) {
        let me = Rc::downgrade(self);
        let target = adw::CallbackAnimationTarget::new(move |v| {
            if let Some(me) = me.upgrade() {
                me.show_at(v);
            }
        });
        let a = adw::TimedAnimation::new(&self.circle, self.at.get(), to, 350, target);
        a.set_easing(adw::Easing::EaseOutCubic);
        a.play();
        self.moving.replace(Some(a));
    }

    /// The finger left: look for music if it was pulled far enough.
    pub fn let_go(self: &Rc<Self>, ctx: &Rc<Ctx>) {
        if self.at.get() < ENOUGH {
            self.glide(HIDDEN);
            return;
        }
        self.busy.set(true);
        self.glide(ENOUGH);
        ctx.rescan();
        let (me, c) = (self.clone(), ctx.clone());
        glib::spawn_future_local(async move {
            glib::timeout_future(LEAST).await;
            while c.is_scanning() {
                glib::timeout_future(Duration::from_millis(200)).await;
            }
            me.busy.set(false);
            me.glide(HIDDEN);
        });
    }

    /// Test tour: as if a finger had pulled this far.
    #[cfg(feature = "devtools")]
    pub fn debug_pull(&self, by: f64) {
        self.put(pulled(by));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_pull_down_is_a_pull() {
        assert!(is_pull(0.0, 20.0));
        assert!(is_pull(-10.0, 20.0));
        // Shelves go sideways, pages go up.
        assert!(!is_pull(20.0, 20.0));
        assert!(!is_pull(0.0, -20.0));
        assert!(!is_pull(0.0, 5.0));
    }

    #[test]
    fn it_takes_a_real_pull_and_never_runs_off() {
        assert_eq!(pulled(DECIDE), 0.0);
        assert!(pulled(80.0) < ENOUGH);
        assert!(pulled(180.0) > ENOUGH);
        assert!(pulled(5_000.0) <= MOST);
    }
}
