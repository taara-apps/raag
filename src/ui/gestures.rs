//! Two-finger touchpad gestures. Mouse wheels are left alone: only scrolls
//! measured in surface pixels (touchpads) with begin/end phases count.
//!
//! One controller watches the whole window (capture phase), decides at the
//! start of a swipe which zone it began in, then follows the entire gesture
//! even as things move under the pointer (Now Playing sliding over it).
//!
//! Deltas follow GNOME's natural scrolling: the content moves with the
//! fingers, so fingers moving up give a positive vertical delta and fingers
//! moving left a positive horizontal one.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib};

/// A vertical drag that follows the fingers.
pub struct Drag {
    /// Called when a vertical swipe starts; false ignores it.
    pub begin: Box<dyn Fn() -> bool>,
    /// Pixels moved, up is positive.
    pub update: Box<dyn Fn(f64)>,
    /// Release velocity in pixels per second, up is positive.
    pub end: Box<dyn Fn(f64)>,
}

/// Where a swipe can start, and what it does there.
pub struct Zone {
    pub widget: gtk::Widget,
    pub drag: Option<Drag>,
    /// `skip(true)` for a swipe to the left (next), `skip(false)` to the right.
    pub skip: Option<Box<dyn Fn(bool)>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Axis {
    Undecided,
    Vertical,
    Horizontal,
    Ignored,
}

/// How far the fingers travel before we decide what the swipe is.
const DECIDE_PX: f64 = 10.0;
/// A horizontal swipe this long skips a song.
const SKIP_PX: f64 = 110.0;

struct State {
    zone: Option<usize>,
    axis: Axis,
    acc: (f64, f64),
    velocity: f64,
    skipped: bool,
}

pub fn add_swipes(area: &impl IsA<gtk::Widget>, zones: Vec<Zone>) {
    let area = area.upcast_ref::<gtk::Widget>().clone();
    let c = gtk::EventControllerScroll::new(
        gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::KINETIC,
    );
    c.set_propagation_phase(gtk::PropagationPhase::Capture);
    let zones = Rc::new(zones);
    let st = Rc::new(RefCell::new(State {
        zone: None,
        axis: Axis::Ignored,
        acc: (0.0, 0.0),
        velocity: 0.0,
        skipped: false,
    }));

    // Scroll events carry no position, so follow the pointer separately.
    let pointer = Rc::new(std::cell::Cell::new(None::<(f64, f64)>));
    let motion = gtk::EventControllerMotion::new();
    motion.set_propagation_phase(gtk::PropagationPhase::Capture);
    let p = pointer.clone();
    motion.connect_motion(move |_, x, y| p.set(Some((x, y))));
    let p = pointer.clone();
    motion.connect_enter(move |_, x, y| p.set(Some((x, y))));
    area.add_controller(motion);

    let (s, z, a, p) = (st.clone(), zones.clone(), area.clone(), pointer.clone());
    c.connect_scroll_begin(move |_| {
        let mut s = s.borrow_mut();
        *s = State {
            zone: None,
            axis: Axis::Ignored,
            acc: (0.0, 0.0),
            velocity: 0.0,
            skipped: false,
        };
        let Some((x, y)) = p.get() else { return };
        let Some(target) = a.pick(x, y, gtk::PickFlags::DEFAULT) else {
            return;
        };
        s.zone = z
            .iter()
            .position(|zone| zone.widget.is_mapped() && is_inside(&target, &zone.widget));
        if s.zone.is_some() {
            s.axis = Axis::Undecided;
        }
    });

    let (s, z) = (st.clone(), zones.clone());
    c.connect_scroll(move |c, dx, dy| {
        let mut s = s.borrow_mut();
        let Some(zone) = s.zone.map(|i| &z[i]) else {
            return glib::Propagation::Proceed;
        };
        match s.axis {
            Axis::Ignored => glib::Propagation::Proceed,
            Axis::Undecided => {
                // Only touchpads (pixel deltas); the unit is reliable from
                // the first real step, not at "scroll-begin".
                if c.unit() != gdk::ScrollUnit::Surface {
                    s.axis = Axis::Ignored;
                    return glib::Propagation::Proceed;
                }
                // A button held down (the touchpad pressed to drag the seek
                // bar's knob, a second finger moving): that's the drag, not
                // a swipe to open Now Playing or skip a song.
                if c.current_event_state().intersects(
                    gdk::ModifierType::BUTTON1_MASK
                        | gdk::ModifierType::BUTTON2_MASK
                        | gdk::ModifierType::BUTTON3_MASK,
                ) {
                    s.axis = Axis::Ignored;
                    return glib::Propagation::Proceed;
                }
                s.acc = (s.acc.0 + dx, s.acc.1 + dy);
                let (x, y) = s.acc;
                if x.abs().max(y.abs()) < DECIDE_PX {
                    return glib::Propagation::Stop;
                }
                s.axis = if y.abs() > x.abs() {
                    match &zone.drag {
                        Some(drag) if (drag.begin)() => {
                            (drag.update)(y);
                            Axis::Vertical
                        }
                        _ => Axis::Ignored,
                    }
                } else if zone.skip.is_some() {
                    Axis::Horizontal
                } else {
                    Axis::Ignored
                };
                glib::Propagation::Stop
            }
            Axis::Vertical => {
                if let Some(drag) = &zone.drag {
                    (drag.update)(dy);
                }
                glib::Propagation::Stop
            }
            Axis::Horizontal => {
                s.acc.0 += dx;
                let x = s.acc.0;
                if !s.skipped && x.abs() > SKIP_PX {
                    s.skipped = true;
                    if let Some(skip) = &zone.skip {
                        skip(x > 0.0);
                    }
                }
                glib::Propagation::Stop
            }
        }
    });

    let s = st.clone();
    c.connect_decelerate(move |_, _, vy| s.borrow_mut().velocity = vy);

    let (s, z) = (st.clone(), zones.clone());
    c.connect_scroll_end(move |_| {
        let (axis, zone) = {
            let mut s = s.borrow_mut();
            (std::mem::replace(&mut s.axis, Axis::Ignored), s.zone)
        };
        if axis != Axis::Vertical {
            return;
        }
        // The flick speed arrives with "decelerate" just before or after
        // this; give it a moment.
        let (s, z) = (s.clone(), z.clone());
        glib::idle_add_local_once(move || {
            let v = s.borrow().velocity;
            if let Some(drag) = zone.and_then(|i| z[i].drag.as_ref()) {
                (drag.end)(v);
            }
        });
    });
    area.add_controller(c);
}

/// Whether `w` is `zone` or inside it, but not inside something within the
/// zone that scrolls by itself (lyrics, the queue, a slider; a scroller
/// whose content fits doesn't count).
fn is_inside(w: &gtk::Widget, zone: &gtk::Widget) -> bool {
    let mut cur = Some(w.clone());
    while let Some(c) = cur {
        if &c == zone {
            return true;
        }
        if c.is::<gtk::Range>() {
            return false;
        }
        // Only a scroller with something to scroll keeps the swipe for itself.
        if let Some(sw) = c.downcast_ref::<gtk::ScrolledWindow>() {
            let fits = |a: gtk::Adjustment| a.upper() - a.page_size() <= 1.0;
            if !fits(sw.vadjustment()) || !fits(sw.hadjustment()) {
                return false;
            }
        }
        cur = c.parent();
    }
    false
}
