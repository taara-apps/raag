//! The alphabet index: letters down the right edge of a long list that's in
//! order of name. Press one to go there, or drag along them; the letter
//! under the finger shows in a bubble. Up and Down work too.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;

use super::widgets::SizeWatch;

/// Each letter's room, so a finger can hit it.
const LETTER: i32 = 24;
/// Shorter lists are quicker to scroll.
const LONG: usize = 40;

/// "B" for "bina", "#" for a name that starts with a digit or a sign.
fn first_letter(name: &str) -> String {
    match name.trim_start().chars().next() {
        Some(c) if c.is_alphabetic() => c.to_uppercase().to_string(),
        _ => "#".into(),
    }
}

/// The letters of `names`, each with the place of its first name.
fn starts(names: impl Iterator<Item = String>) -> (Vec<(String, u32)>, u32) {
    let mut out: Vec<(String, u32)> = Vec::new();
    let mut n = 0;
    for name in names {
        let l = first_letter(&name);
        if out.last().is_none_or(|(x, _)| *x != l) && !out.iter().any(|(x, _)| *x == l) {
            out.push((l, n));
        }
        n += 1;
    }
    (out, n)
}

/// Which `room` of `n` letters to show: all, or evenly spread ones.
fn spread(n: usize, room: usize) -> Vec<usize> {
    if n <= room {
        return (0..n).collect();
    }
    if room < 2 {
        return Vec::new();
    }
    (0..room)
        .map(|k| (k * (n - 1) + (room - 1) / 2) / (room - 1))
        .collect()
}

pub struct Letters {
    /// The list with the letters over its right edge.
    pub root: gtk::Widget,
    strip: gtk::Box,
    bubble: gtk::Label,
    scroller: gtk::ScrolledWindow,
    starts: RefCell<Vec<(String, u32)>>,
    total: Cell<u32>,
    height: Cell<i32>,
    /// The letters on show, as places in `starts`.
    shown: RefCell<Vec<usize>>,
    now: Cell<usize>,
    /// Just jumped: the list is still moving there.
    quiet: Cell<Option<Instant>>,
    jump: Box<dyn Fn(u32)>,
}

impl Letters {
    /// Letters for `scroller`; `jump` brings an item to the top.
    pub fn new(scroller: &gtk::ScrolledWindow, jump: impl Fn(u32) + 'static) -> Rc<Self> {
        let strip = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .halign(gtk::Align::End)
            .valign(gtk::Align::Center)
            .margin_end(12)
            .focusable(true)
            .accessible_role(gtk::AccessibleRole::Slider)
            .tooltip_text("Go to a Letter")
            .css_classes(["letters"])
            .visible(false)
            .build();
        strip.update_property(&[gtk::accessible::Property::Label("Go to a Letter")]);
        let bubble = gtk::Label::builder()
            .css_classes(["letter-bubble"])
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .margin_end(48)
            .can_target(false)
            .visible(false)
            .build();
        let over = gtk::Overlay::builder().child(scroller).build();
        over.add_overlay(&strip);
        over.add_overlay(&bubble);
        let me = Rc::new_cyclic(|weak: &std::rc::Weak<Letters>| {
            let w = weak.clone();
            let watch = SizeWatch::new(&over, move |_, h| {
                if let Some(me) = w.upgrade() {
                    me.height.set(h);
                    me.lay_out();
                }
            });
            watch.set_hexpand(true);
            watch.set_vexpand(true);
            Letters {
                root: watch.upcast(),
                strip,
                bubble,
                scroller: scroller.clone(),
                starts: RefCell::default(),
                total: Cell::new(0),
                height: Cell::new(0),
                shown: RefCell::default(),
                now: Cell::new(0),
                quiet: Cell::new(None),
                jump: Box::new(jump),
            }
        });
        me.listen();
        me
    }

    fn listen(self: &Rc<Self>) {
        let drag = gtk::GestureDrag::new();
        let w = Rc::downgrade(self);
        drag.connect_drag_begin(move |g, _, y| {
            g.set_state(gtk::EventSequenceState::Claimed);
            if let Some(me) = w.upgrade() {
                me.point(y);
            }
        });
        let w = Rc::downgrade(self);
        drag.connect_drag_update(move |g, _, dy| {
            if let (Some(me), Some((_, y))) = (w.upgrade(), g.start_point()) {
                me.point(y + dy);
            }
        });
        let w = Rc::downgrade(self);
        drag.connect_end(move |_, _| {
            if let Some(me) = w.upgrade() {
                me.bubble.set_visible(false);
            }
        });
        self.strip.add_controller(drag);
        let keys = gtk::EventControllerKey::new();
        let w = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            use gtk::gdk::Key;
            let Some(me) = w.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let last = me.starts.borrow().len().saturating_sub(1);
            let to = match key {
                Key::Up => me.now.get().saturating_sub(1),
                Key::Down => (me.now.get() + 1).min(last),
                Key::Home => 0,
                Key::End => last,
                _ => return glib::Propagation::Proceed,
            };
            me.go(to);
            glib::Propagation::Stop
        });
        self.strip.add_controller(keys);
        let w = Rc::downgrade(self);
        self.scroller.vadjustment().connect_value_changed(move |a| {
            if let Some(me) = w.upgrade() {
                me.follow(a);
            }
        });
    }

    /// The names in the order shown; none when they aren't in order of name.
    pub fn set(&self, names: impl Iterator<Item = String>) {
        let (starts, total) = starts(names);
        self.starts.replace(starts);
        self.total.set(total);
        self.now.set(0);
        self.lay_out();
        self.follow(&self.scroller.vadjustment());
    }

    fn lay_out(&self) {
        let starts = self.starts.borrow();
        let room = ((self.height.get() - 32) / LETTER).max(0) as usize;
        let shown = if (self.total.get() as usize) < LONG || starts.len() < 4 || room < 6 {
            Vec::new()
        } else {
            spread(starts.len(), room)
        };
        while let Some(c) = self.strip.first_child() {
            self.strip.remove(&c);
        }
        for i in &shown {
            let l = gtk::Label::new(Some(&starts[*i].0));
            l.set_size_request(LETTER, LETTER);
            self.strip.append(&l);
        }
        let any = !shown.is_empty();
        self.strip.set_visible(any);
        // Room beside the list, so nothing lies under the letters.
        if any {
            self.scroller.add_css_class("with-letters");
        } else {
            self.scroller.remove_css_class("with-letters");
        }
        self.shown.replace(shown);
        self.strip.update_property(&[
            gtk::accessible::Property::ValueMin(0.0),
            gtk::accessible::Property::ValueMax(starts.len().saturating_sub(1) as f64),
        ]);
        drop(starts);
        self.mark(self.now.get());
    }

    /// A press or drag at `y` on the strip.
    fn point(&self, y: f64) {
        let (n, m) = (self.starts.borrow().len(), self.shown.borrow().len());
        if m < 2 {
            return;
        }
        let slot = (y / LETTER as f64 - 0.5) / (m - 1) as f64;
        let i = (slot.clamp(0.0, 1.0) * (n - 1) as f64).round() as usize;
        let top = (self.height.get() - self.strip.height()) / 2;
        let y = y.clamp(0.0, self.strip.height() as f64) as i32;
        self.bubble.set_margin_top((top + y - 16).max(0));
        self.bubble.set_visible(true);
        if let Some((l, _)) = self.starts.borrow().get(i) {
            self.bubble.set_label(l);
        }
        if i != self.now.get() {
            self.go(i);
        }
    }

    fn go(&self, i: usize) {
        let Some(at) = self.starts.borrow().get(i).map(|(_, at)| *at) else {
            return;
        };
        self.quiet.set(Some(Instant::now()));
        (self.jump)(at);
        self.mark(i);
    }

    /// Mark the letter of what's at the top of the list.
    fn follow(&self, a: &gtk::Adjustment) {
        if self.shown.borrow().is_empty()
            || self
                .quiet
                .get()
                .is_some_and(|t| t.elapsed() < Duration::from_millis(400))
        {
            return;
        }
        let at = (a.value() / a.upper().max(1.0) * self.total.get() as f64) as u32;
        let i = self
            .starts
            .borrow()
            .iter()
            .rposition(|(_, s)| *s <= at)
            .unwrap_or(0);
        if i != self.now.get() {
            self.mark(i);
        }
    }

    fn mark(&self, i: usize) {
        self.now.set(i);
        // With letters left out, the nearest one before it.
        let slot = self.shown.borrow().iter().rposition(|s| *s <= i);
        let (mut c, mut k) = (self.strip.first_child(), 0);
        while let Some(w) = c {
            if Some(k) == slot {
                w.add_css_class("here");
            } else {
                w.remove_css_class("here");
            }
            c = w.next_sibling();
            k += 1;
        }
        if let Some((l, _)) = self.starts.borrow().get(i) {
            self.strip.update_property(&[
                gtk::accessible::Property::ValueNow(i as f64),
                gtk::accessible::Property::ValueText(l),
            ]);
        }
    }

    /// Test tour: press the letter in the middle.
    #[cfg(feature = "devtools")]
    pub fn debug_press(&self) {
        self.point(self.strip.height() as f64 * 0.6);
    }
}

#[cfg(test)]
mod tests {
    use super::{spread, starts};

    #[test]
    fn letters_start_where_their_first_name_is() {
        let names = ["1999", "Aarav", "aditi", "Bina", "Écho", "ਸੁਰ"];
        let (s, n) = starts(names.iter().map(|s| s.to_string()));
        let s: Vec<_> = s.iter().map(|(l, at)| (l.as_str(), *at)).collect();
        assert_eq!(s, [("#", 0), ("A", 1), ("B", 3), ("É", 4), ("ਸ", 5)]);
        assert_eq!(n, 6);
    }

    #[test]
    fn short_windows_leave_letters_out_evenly() {
        assert_eq!(spread(5, 10), [0, 1, 2, 3, 4]);
        let s = spread(27, 9);
        assert_eq!((s.len(), s[0], s[8]), (9, 0, 26));
        assert!(s.windows(2).all(|w| w[0] < w[1]));
        assert!(spread(27, 1).is_empty());
    }
}
