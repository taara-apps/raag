//! Reordering a list by dragging (QueuePanel; playlists use it too): the row you hold lifts off
//! as a tilted card that follows the pointer, an ink line shows where it
//! will land, and letting go glides it there. Holding it near the top or bottom scrolls the list. Alt+Up
//! and Alt+Down move the focused row for keyboard users.
//!
//! The card is a picture of the row in a `GtkFixed` over the list, moved
//! with a transform each frame, and so is the line. Nothing is rebuilt
//! until you let go.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib, graphene};

/// How far (px) the pointer moves before a press becomes a drag.
const THRESHOLD: f64 = 6.0;
/// Edge zone (px) where holding a row scrolls the list.
const EDGE: f64 = 56.0;
/// The card's resting tilt while held (degrees), and how big it gets.
const TILT: f64 = 2.0;
const LIFT: f64 = 1.03;

struct Drag {
    /// Position (in the list) of the row being moved, and where it would go.
    from: usize,
    to: Cell<usize>,
    /// Row height, and each row's top in the scrolled content (they don't
    /// follow on evenly: the queue has headings in between).
    h: f64,
    tops: Vec<f64>,
    /// How far down the scrolled content the list starts (below a header).
    offset: f64,
    /// Where the pointer was, relative to the visible part of the list.
    view_y: Cell<f64>,
    /// Where in the row it was grabbed.
    grab: f64,
    lifted: Cell<bool>,
    /// The frame clock: card motion, tilt, edge scrolling.
    tick: RefCell<Option<gtk::TickCallbackId>>,
    /// The card, and how it sits: x, tilt, size, recent vertical speed.
    card: RefCell<Option<gtk::Picture>>,
    /// Where it would land.
    line: gtk::Box,
    x: Cell<f64>,
    w: Cell<f64>,
    angle: Cell<f64>,
    scale: Cell<f64>,
    speed: Cell<f64>,
}

pub struct Reorder {
    /// The list's scroller with the floating card over it: put this in the
    /// page instead of the scroller.
    pub root: gtk::Overlay,
    layer: gtk::Fixed,
    list: gtk::ListBox,
    scroller: gtk::ScrolledWindow,
    rows: RefCell<Vec<gtk::ListBoxRow>>,
    /// Each row's place in the underlying list (the queue).
    keys: RefCell<Vec<usize>>,
    on_move: Rc<dyn Fn(usize, usize)>,
    drag: RefCell<Option<Drag>>,
    css: gtk::CssProvider,
    /// Rows added while this is set replace rows that were showing: they
    /// appear in place, without the list's slide-in.
    rebuilt_rows_settled: Rc<Cell<bool>>,
}

impl Reorder {
    pub fn new(
        list: &gtk::ListBox,
        scroller: &gtk::ScrolledWindow,
        on_move: Rc<dyn Fn(usize, usize)>,
    ) -> Rc<Self> {
        let css = moves_css();
        let layer = gtk::Fixed::builder().can_target(false).build();
        let root = gtk::Overlay::builder().child(scroller).build();
        root.add_overlay(&layer);
        root.set_clip_overlay(&layer, true);
        Rc::new(Reorder {
            root,
            layer,
            list: list.clone(),
            scroller: scroller.clone(),
            rows: RefCell::default(),
            keys: RefCell::default(),
            on_move,
            drag: RefCell::default(),
            css,
            rebuilt_rows_settled: Rc::default(),
        })
    }

    /// A row is being held right now.
    pub fn is_dragging(&self) -> bool {
        self.drag.borrow().is_some()
    }

    /// The list was rebuilt: forget the old rows.
    pub fn clear(self: &Rc<Self>) {
        // Rebuilt while showing (after a move, a song ending, a removal):
        // the new rows appear in place. Only a list appearing slides in.
        let showing = self.list.is_mapped();
        self.rebuilt_rows_settled.set(showing);
        self.end_drag(false);
        self.rows.borrow_mut().clear();
        self.keys.borrow_mut().clear();
    }

    /// A row rebuilt in place shouldn't slide in again.
    pub fn settle_row(&self, row: &gtk::ListBoxRow) {
        if self.rebuilt_rows_settled.get() {
            row.add_css_class("settled");
        }
    }

    /// Make `row` (just appended to the list) movable; `key` is its place
    /// in the underlying list, passed to `on_move`.
    pub fn add(self: &Rc<Self>, row: &gtk::ListBoxRow, key: usize) {
        let pos = self.rows.borrow().len();
        self.settle_row(row);
        self.rows.borrow_mut().push(row.clone());
        self.keys.borrow_mut().push(key);

        let g = gtk::GestureDrag::new();
        let me = Rc::downgrade(self);
        g.connect_drag_begin(move |g, x, y| {
            // Touch: only the grip drags, so a finger still scrolls the list.
            let touch = g
                .device()
                .is_some_and(|d| d.source() == gdk::InputSource::Touchscreen);
            // It sits at the row's right end.
            let width = g.widget().map_or(0.0, |w| w.width() as f64);
            if touch && x < width - 44.0 {
                g.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            if let Some(me) = me.upgrade() {
                me.begin(pos, y);
            }
        });
        let me = Rc::downgrade(self);
        g.connect_drag_update(move |g, _, dy| {
            let Some(me) = me.upgrade() else { return };
            me.update(g, dy);
        });
        let me = Rc::downgrade(self);
        g.connect_drag_end(move |_, _, _| {
            if let Some(me) = me.upgrade() {
                me.end_drag(true);
            }
        });
        let me = Rc::downgrade(self);
        g.connect_cancel(move |_, _| {
            if let Some(me) = me.upgrade() {
                me.end_drag(false);
            }
        });
        row.add_controller(g);

        // Alt+Up / Alt+Down.
        let keys = gtk::EventControllerKey::new();
        let me = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(me) = me.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if !state.contains(gdk::ModifierType::ALT_MASK) {
                return glib::Propagation::Proceed;
            }
            let to = match key {
                gdk::Key::Up | gdk::Key::KP_Up => pos.checked_sub(1),
                gdk::Key::Down | gdk::Key::KP_Down => {
                    Some(pos + 1).filter(|p| *p < me.rows.borrow().len())
                }
                _ => return glib::Propagation::Proceed,
            };
            if let Some(to) = to {
                me.slide_then_commit(pos, to);
            }
            glib::Propagation::Stop
        });
        row.add_controller(keys);
    }

    fn begin(&self, pos: usize, y: f64) {
        let rows = self.rows.borrow();
        let Some(row) = rows.get(pos) else { return };
        let top_of = |r: &gtk::ListBoxRow| {
            r.compute_point(&self.list, &graphene::Point::new(0.0, 0.0))
                .map_or(0.0, |p| p.y() as f64)
        };
        let h = row.height().max(1) as f64;
        let row_top = top_of(row);
        let scrolled = self.scroller.vadjustment().value();
        let offset = self
            .list
            .compute_point(&self.scroller, &graphene::Point::new(0.0, 0.0))
            .map_or(0.0, |p| p.y() as f64 + scrolled);
        let view_y = offset + row_top + y - scrolled;
        self.drag.replace(Some(Drag {
            from: pos,
            to: Cell::new(pos),
            h,
            tops: rows.iter().map(|r| offset + top_of(r)).collect(),
            offset,
            view_y: Cell::new(view_y),
            grab: y,
            lifted: Cell::new(false),
            tick: RefCell::default(),
            card: RefCell::default(),
            line: drop_line(),
            x: Cell::new(0.0),
            w: Cell::new(row.width() as f64),
            angle: Cell::new(0.0),
            scale: Cell::new(1.0),
            speed: Cell::new(0.0),
        }));
    }

    fn update(self: &Rc<Self>, g: &gtk::GestureDrag, dy: f64) {
        let lift = {
            let drag = self.drag.borrow();
            let Some(d) = drag.as_ref() else { return };
            if !d.lifted.get() && dy.abs() < THRESHOLD {
                return;
            }
            !d.lifted.replace(true)
        };
        if lift {
            // Ours now: no click, no scrolling the page, no bottom-sheet swipe.
            g.set_state(gtk::EventSequenceState::Claimed);
            self.lift();
        }
        {
            let drag = self.drag.borrow();
            let Some(d) = drag.as_ref() else { return };
            let start = g.start_point().map_or(0.0, |(_, y)| y);
            let row_top = self.rows.borrow()[d.from]
                .compute_point(&self.list, &graphene::Point::new(0.0, 0.0))
                .map_or(0.0, |p| p.y() as f64);
            let y = d.offset + row_top + start + dy - self.scroller.vadjustment().value();
            let old = d.view_y.replace(y);
            // Moving fast leans the card into the move a little more.
            d.speed.set(d.speed.get() * 0.5 + (y - old));
        }
        self.place();
        self.run();
    }

    /// Lift the held row: its place stays, faded, and the card floats.
    fn lift(&self) {
        let drag = self.drag.borrow();
        let Some(d) = drag.as_ref() else { return };
        self.list.add_css_class("reordering");
        let rows = self.rows.borrow();
        let Some(r) = rows.get(d.from) else { return };
        // The card: a picture of the row as it was.
        let image = gtk::WidgetPaintable::new(Some(r)).current_image();
        let card = gtk::Picture::builder()
            .paintable(&image)
            .can_shrink(false)
            .content_fit(gtk::ContentFit::Fill)
            .css_classes(["reorder-card"])
            .build();
        card.set_size_request(r.width(), r.height());
        let x = r
            .compute_point(&self.root, &graphene::Point::new(0.0, 0.0))
            .map_or(0.0, |p| p.x() as f64);
        d.x.set(x);
        d.w.set(r.width() as f64);
        d.line
            .set_size_request((r.width() - 16).max(8), LINE as i32);
        d.line.set_visible(false);
        self.layer.put(&card, 0.0, 0.0);
        // Over the card, or it would hide the line it's about to land on.
        self.layer.put(&d.line, 0.0, 0.0);
        d.card.replace(Some(card));
        r.add_css_class("lifted");
        drop(rows);
        drop(drag);
        self.draw_card();
    }

    /// Put the card under the pointer, tilted and lifted.
    fn draw_card(&self) {
        let drag = self.drag.borrow();
        let Some(d) = drag.as_ref() else { return };
        let card = d.card.borrow();
        let Some(card) = card.as_ref() else { return };
        let y = d.view_y.get() - d.grab;
        place_card(
            &self.layer,
            card,
            d.x.get(),
            y,
            d.w.get(),
            d.h,
            d.angle.get(),
            d.scale.get(),
        );
        // The line sits on the edge the row would land at.
        let (from, to) = (d.from, d.to.get());
        d.line.set_visible(to != from);
        let edge = d.tops[to] + if to > from { d.h } else { 0.0 };
        let y = edge - self.scroller.vadjustment().value();
        self.layer.move_(&d.line, d.x.get() + 8.0, y - LINE / 2.0);
    }

    /// Each frame while held: ease the tilt and size, scroll at the edges.
    fn run(self: &Rc<Self>) {
        let drag = self.drag.borrow();
        let Some(d) = drag.as_ref() else { return };
        if d.tick.borrow().is_some() || d.card.borrow().is_none() {
            return;
        }
        let me = Rc::downgrade(self);
        let id = self.scroller.add_tick_callback(move |sw, _| {
            let Some(me) = me.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let scroll = {
                let drag = me.drag.borrow();
                let Some(d) = drag.as_ref() else {
                    return glib::ControlFlow::Break;
                };
                let speed = d.speed.get() * 0.8;
                d.speed.set(speed);
                let target = TILT + (speed * 0.25).clamp(-2.5, 2.5);
                d.angle.set(d.angle.get() + (target - d.angle.get()) * 0.25);
                d.scale.set(d.scale.get() + (LIFT - d.scale.get()) * 0.3);
                let (y, h) = (d.view_y.get(), sw.height() as f64);
                if y < EDGE {
                    -(EDGE - y).min(EDGE) / EDGE * 14.0
                } else if y > h - EDGE {
                    (y - (h - EDGE)).min(EDGE) / EDGE * 14.0
                } else {
                    0.0
                }
            };
            if scroll != 0.0 {
                let adj = sw.vadjustment();
                adj.set_value(adj.value() + scroll);
                me.place();
            }
            me.draw_card();
            glib::ControlFlow::Continue
        });
        d.tick.replace(Some(id));
    }

    /// Pick the slot under the card.
    fn place(&self) {
        let drag = self.drag.borrow();
        let Some(d) = drag.as_ref() else { return };
        let y = d.view_y.get() - d.grab + self.scroller.vadjustment().value();
        d.to.set(nearest(&d.tops, y));
    }

    fn end_drag(self: &Rc<Self>, drop: bool) {
        let Some(d) = self.drag.take() else { return };
        if let Some(id) = d.tick.take() {
            id.remove();
        }
        if !d.lifted.get() {
            return;
        }
        let to = if drop { d.to.get() } else { d.from };
        if d.line.parent().is_some() {
            self.layer.remove(&d.line);
        }
        let Some(card) = d.card.take() else {
            self.settle(d.from, to, None);
            return;
        };
        // Glide into the slot and straighten, then settle.
        let from_y = d.view_y.get() - d.grab;
        let slot_y = d.tops[to] - self.scroller.vadjustment().value();
        let (x, w, h, angle, scale) = (d.x.get(), d.w.get(), d.h, d.angle.get(), d.scale.get());
        let layer = self.layer.clone();
        let c2 = card.clone();
        let target = adw::CallbackAnimationTarget::new(move |t| {
            place_card(
                &layer,
                &c2,
                x,
                from_y + (slot_y - from_y) * t,
                w,
                h,
                angle * (1.0 - t),
                scale + (1.0 - scale) * t,
            );
        });
        let anim = adw::TimedAnimation::new(&self.root, 0.0, 1.0, 180, target);
        anim.set_easing(adw::Easing::EaseOutCubic);
        let (me, from) = (Rc::downgrade(self), d.from);
        anim.connect_done(move |_| {
            if let Some(me) = me.upgrade() {
                me.settle(from, to, Some(card.clone()));
            }
        });
        anim.play();
    }

    /// Back to rest. On a move, the card stays in its slot until the list is
    /// rebuilt in the new order, so nothing jumps back for a frame.
    fn settle(&self, from: usize, to: usize, card: Option<gtk::Picture>) {
        let keys = self.keys.borrow().clone();
        let moved = (to != from)
            .then(|| Some((*keys.get(from)?, *keys.get(to)?)))
            .flatten();
        let Some((f, t)) = moved else {
            self.rest(card);
            return;
        };
        let on_move = self.on_move.clone();
        let (list, layer) = (self.list.clone(), self.layer.clone());
        let rows: Vec<gtk::ListBoxRow> = self.rows.borrow().clone();
        // After this drag's handlers return: the move rebuilds the list.
        glib::idle_add_local_once(move || {
            on_move(f, t);
            list.remove_css_class("reordering");
            if let Some(c) = card {
                layer.remove(&c);
            }
            // If the list wasn't rebuilt (Up Next out of sight), the old
            // rows come back to rest.
            for r in rows.iter().filter(|r| r.parent().is_some()) {
                r.remove_css_class("lifted");
            }
        });
    }

    /// No move: the rows and card go back to rest.
    fn rest(&self, card: Option<gtk::Picture>) {
        self.list.remove_css_class("reordering");
        for r in self.rows.borrow().iter() {
            r.remove_css_class("lifted");
        }
        if let Some(c) = card {
            self.layer.remove(&c);
        }
    }

    /// Alt+Up / Alt+Down: the row and its neighbour trade places (an
    /// AdwTimedAnimation, so with reduced motion it's at once), then the
    /// queue takes the new order.
    fn slide_then_commit(self: &Rc<Self>, from: usize, to: usize) {
        use adw::prelude::*;
        if self.list.has_css_class("key-sliding") {
            return;
        }
        let pair = {
            let rows = self.rows.borrow();
            rows.get(from).cloned().zip(rows.get(to).cloned())
        };
        let Some((moving, other)) = pair else {
            return self.commit(from, to);
        };
        let dir = if to > from { 1.0 } else { -1.0 };
        let (by, back) = (dir * other.height() as f64, -dir * moving.height() as f64);
        self.list.add_css_class("key-sliding");
        moving.add_css_class("key-moving");
        other.add_css_class("key-making-room");
        let css = self.css.clone();
        let target = adw::CallbackAnimationTarget::new(move |t| {
            css.load_from_string(&format!(
                ".key-sliding > row {{ animation: none; }}\n\
                 .key-sliding > row.key-moving {{ transform: translateY({}px); }}\n\
                 .key-sliding > row.key-making-room {{ transform: translateY({}px); }}\n",
                by * t,
                back * t
            ));
        });
        let anim = adw::TimedAnimation::new(&self.root, 0.0, 1.0, 160, target);
        anim.set_easing(adw::Easing::EaseOutCubic);
        let me = Rc::downgrade(self);
        anim.connect_done(move |_| {
            let Some(me) = me.upgrade() else { return };
            me.commit(from, to);
            let (list, css) = (me.list.clone(), me.css.clone());
            // Once the list is rebuilt in the new order.
            glib::idle_add_local_once(move || {
                list.remove_css_class("key-sliding");
                let mut row = list.first_child();
                while let Some(r) = row {
                    r.remove_css_class("key-moving");
                    r.remove_css_class("key-making-room");
                    row = r.next_sibling();
                }
                css.load_from_string("");
            });
        });
        anim.play();
    }

    /// Move right away.
    fn commit(&self, from: usize, to: usize) {
        let keys = self.keys.borrow().clone();
        if let (Some(f), Some(t)) = (keys.get(from), keys.get(to)) {
            let (f, t) = (*f, *t);
            // Nothing moves under the focus, so say it.
            self.list.announce(
                &format!("Moved to {} of {}", to + 1, keys.len()),
                gtk::AccessibleAnnouncementPriority::Medium,
            );
            let on_move = self.on_move.clone();
            glib::idle_add_local_once(move || on_move(f, t));
        }
    }
}

/// The styles that swap two rows. One for every list (only one move runs at
/// a time), emptied after each so nothing carries over to the next list.
fn moves_css() -> gtk::CssProvider {
    thread_local! {
        static CSS: gtk::CssProvider = {
            let css = gtk::CssProvider::new();
            if let Some(d) = gdk::Display::default() {
                gtk::style_context_add_provider_for_display(
                    &d,
                    &css,
                    gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
                );
            }
            css
        };
    }
    CSS.with(Clone::clone)
}

/// The place in `tops` (in order, top to bottom) nearest to `y`.
fn nearest(tops: &[f64], y: f64) -> usize {
    let after = tops.partition_point(|t| *t < y);
    match after {
        0 => 0,
        n if n == tops.len() => n - 1,
        n if y - tops[n - 1] <= tops[n] - y => n - 1,
        n => n,
    }
}

/// How tall the drop line's box is (its dot; the line itself is 2 px).
const LINE: f64 = 8.0;

/// Where the row will land: a 2 px ink line with a dot at its start.
fn drop_line() -> gtk::Box {
    let line = gtk::Box::builder().css_classes(["drop-line"]).build();
    line.append(
        &gtk::Box::builder()
            .css_classes(["start"])
            .valign(gtk::Align::Center)
            .build(),
    );
    line.append(
        &gtk::Box::builder()
            .css_classes(["line"])
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build(),
    );
    line
}

#[cfg(feature = "devtools")]
impl Reorder {
    /// Test tour: hold row `pos` and move it `slots` down (or up), without
    /// letting go.
    pub fn hold(self: &Rc<Self>, pos: usize, slots: i64) {
        self.begin(pos, 10.0);
        {
            let drag = self.drag.borrow();
            let Some(d) = drag.as_ref() else { return };
            d.lifted.set(true);
            d.view_y.set(d.view_y.get() + slots as f64 * d.h);
        }
        self.lift();
        self.place();
        self.run();
    }

    /// Test tour: let go.
    pub fn release(self: &Rc<Self>) {
        self.end_drag(true);
    }
}

/// The card at (x, y), turned `angle` degrees about its middle, scaled.
#[allow(clippy::too_many_arguments)]
fn place_card(
    layer: &gtk::Fixed,
    card: &gtk::Picture,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    angle: f64,
    scale: f64,
) {
    let (cx, cy) = ((w / 2.0) as f32, (h / 2.0) as f32);
    let t = gtk::gsk::Transform::new()
        .translate(&graphene::Point::new(x as f32 + cx, y as f32 + cy))
        .rotate(angle as f32)
        .scale(scale as f32, scale as f32)
        .translate(&graphene::Point::new(-cx, -cy));
    layer.set_child_transform(card, Some(&t));
}

#[cfg(test)]
mod tests {
    use super::nearest;

    #[test]
    fn a_heading_between_rows_is_jumped_over() {
        // Two rows, a heading, two more.
        let tops = [0.0, 56.0, 140.0, 196.0];
        assert_eq!(nearest(&tops, -50.0), 0);
        assert_eq!(nearest(&tops, 20.0), 0);
        assert_eq!(nearest(&tops, 40.0), 1);
        assert_eq!(nearest(&tops, 97.0), 1);
        assert_eq!(nearest(&tops, 99.0), 2);
        assert_eq!(nearest(&tops, 900.0), 3);
    }
}
