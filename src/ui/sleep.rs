//! The sleep timer's button in the player, and what it opens: how long until
//! the music stops, and a ring that empties meanwhile.

use std::cell::Cell;
use std::f64::consts::PI;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;

use super::common::{label, set_text};
use super::fresh;
use super::widgets::{icon_button, pill};
use crate::app::Ctx;
use crate::app::sleep::{CHOICES, MOST, minutes};

const RING: i32 = 56;

/// The clock in the player's row of buttons; filled while a timer is on.
pub fn button(ctx: &Rc<Ctx>, position: gtk::PositionType, classes: &[&str]) -> gtk::Widget {
    let b = icon_button("sleep", 16, "Sleep Timer", classes);
    ctx.sleep.buttons.borrow_mut().push(b.downgrade());
    show_state(ctx, &b, None);
    let c = ctx.clone();
    b.connect_clicked(move |b| {
        show(&c, b, position);
        fresh::used_now(&c, fresh::SLEEP);
        show_state(&c, b, c.sleep_line().as_deref());
    });
    fresh::mark(ctx, &b, fresh::SLEEP)
}

/// `line`: what the timer is about to do, when it's on.
pub fn show_state(ctx: &Ctx, b: &gtk::Button, line: Option<&str>) {
    if line.is_some() {
        b.add_css_class("on");
    } else {
        b.remove_css_class("on");
    }
    let say = match line {
        Some(line) => format!("Sleep Timer, {}", line.replacen('M', "m", 1)),
        None => "Sleep Timer".to_string(),
    };
    b.set_tooltip_text(Some(&say));
    let say = fresh::spoken(ctx, &say, fresh::SLEEP);
    b.update_property(&[gtk::accessible::Property::Label(&say)]);
}

/// Time left as the ring says it: minutes, then the last seconds.
fn short(left: Duration) -> String {
    match left.as_secs() {
        s @ 0..60 => format!("{s}″"),
        s => format!("{}′", s.div_ceil(60)),
    }
}

/// A ring with the time left in it.
fn ring() -> (gtk::Overlay, gtk::Label, Rc<Cell<f64>>) {
    let part = Rc::new(Cell::new(1.0));
    let area = gtk::DrawingArea::builder()
        .content_width(RING)
        .content_height(RING)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    let p = part.clone();
    area.set_draw_func(move |area, cr, w, h| {
        const LINE: f64 = 6.0;
        let (x, y) = (w as f64 / 2.0, h as f64 / 2.0);
        let r = x.min(y) - LINE / 2.0;
        cr.set_line_width(LINE);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        let c = area.color();
        let (red, green, blue) = (c.red() as f64, c.green() as f64, c.blue() as f64);
        cr.set_source_rgba(red, green, blue, 0.12);
        cr.arc(x, y, r, 0.0, 2.0 * PI);
        let _ = cr.stroke();
        if p.get() > 0.0 {
            cr.set_source_rgba(red, green, blue, 1.0);
            cr.arc(x, y, r, -PI / 2.0, (2.0 * p.get() - 0.5) * PI);
            let _ = cr.stroke();
        }
    });
    let text = label("", &["sleep-left", "numeric"]);
    text.set_halign(gtk::Align::Center);
    let over = gtk::Overlay::builder().child(&area).build();
    over.add_overlay(&text);
    (over, text, part)
}

/// Open it at `anchor`. Built fresh each time, gone when closed.
pub fn show(
    ctx: &Rc<Ctx>,
    anchor: &impl IsA<gtk::Widget>,
    position: gtk::PositionType,
) -> gtk::Popover {
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .build();
    root.append(&label("Stop playback after", &["dim-label"]));

    let times = adw::ToggleGroup::builder()
        .css_classes(["round"])
        .margin_top(8)
        .margin_bottom(8)
        .build();
    for m in CHOICES {
        let text = match m {
            60 => "1h".to_string(),
            m => format!("{m}m"),
        };
        times.add(
            adw::Toggle::builder()
                .name(m.to_string())
                .label(text)
                .tooltip(minutes(m))
                .build(),
        );
    }
    times.add(
        adw::Toggle::builder()
            .name("song")
            .label("This song")
            .tooltip("When this song ends")
            .build(),
    );
    root.append(&times);

    // Any other time.
    let own = gtk::Box::builder().spacing(8).build();
    let title = label("Your own time", &[]);
    title.set_hexpand(true);
    own.append(&title);
    let spin = gtk::SpinButton::with_range(1.0, MOST as f64, 5.0);
    spin.set_value(ctx.own_sleep() as f64);
    spin.set_width_chars(3);
    EditableExt::set_alignment(&spin, 0.5);
    spin.set_valign(gtk::Align::Center);
    spin.add_css_class("stepper");
    // Taara's stepper has the number between − and +.
    if let (Some(number), Some(less)) = (
        spin.first_child(),
        spin.first_child().and_then(|n| n.next_sibling()),
    ) {
        less.insert_before(&spin, Some(&number));
    }
    spin.set_tooltip_text(Some("Minutes"));
    spin.update_property(&[gtk::accessible::Property::Label("Minutes")]);
    own.append(&spin);
    own.append(&label("min", &["dim-label"]));
    let start = pill(None, "Start", true);
    own.append(&start);
    root.append(&own);

    // While it's on: how long is left, and a way out.
    let on = gtk::Box::builder().spacing(12).margin_top(16).build();
    let (ring, left, part) = ring();
    on.append(&ring);
    let line = label("", &[]);
    line.set_hexpand(true);
    line.set_wrap(true);
    line.set_max_width_chars(18);
    line.set_ellipsize(gtk::pango::EllipsizeMode::None);
    on.append(&line);
    let off = pill(None, "Turn Off", false);
    off.set_valign(gtk::Align::Center);
    on.append(&off);
    let more = gtk::Revealer::builder()
        .child(&on)
        .transition_type(gtk::RevealerTransitionType::SlideDown)
        .reveal_child(ctx.sleep_left().is_some())
        .build();
    root.append(&more);

    let filling = Rc::new(Cell::new(false));
    let fill = {
        let (c, times, filling) = (ctx.clone(), times.downgrade(), filling.clone());
        let (more, line, ring) = (more.downgrade(), line.downgrade(), ring.downgrade());
        Rc::new(move || {
            let (Some(times), Some(more), Some(line), Some(ring)) = (
                times.upgrade(),
                more.upgrade(),
                line.upgrade(),
                ring.upgrade(),
            ) else {
                return;
            };
            let name = if c.sleeps_after_song() {
                Some("song".to_string())
            } else {
                c.sleep_minutes()
                    .filter(|m| CHOICES.contains(m))
                    .map(|m| m.to_string())
            };
            filling.set(true);
            if times.active_name().as_deref() != name.as_deref() {
                times.set_active_name(name.as_deref());
            }
            filling.set(false);
            let time = c.sleep_left();
            more.set_reveal_child(time.is_some());
            // (Turned off, it keeps its last words while it folds away.)
            if let (Some((time, how_much)), Some(words)) = (time, c.sleep_line()) {
                set_text(&left, &short(time));
                set_text(&line, &words);
                part.set(how_much);
                if let Some(area) = ring.child() {
                    area.queue_draw();
                }
            }
        })
    };
    fill();

    let (c, f, busy) = (ctx.clone(), fill.clone(), filling);
    times.connect_active_name_notify(move |t| {
        if busy.get() {
            return;
        }
        match t.active_name().as_deref() {
            Some("song") => c.sleep_after_song(),
            Some(m) => c.sleep_in(m.parse().unwrap_or(30)),
            None => return,
        }
        f();
    });
    let set_own = {
        let (c, f, spin) = (ctx.clone(), fill.clone(), spin.downgrade());
        Rc::new(move || {
            if let Some(spin) = spin.upgrade() {
                // What's typed counts before Enter too.
                spin.update();
                c.sleep_own(spin.value_as_int().max(1) as u32);
                f();
            }
        })
    };
    let s = set_own.clone();
    start.connect_clicked(move |_| s());
    spin.connect_activate(move |_| set_own());
    let (c, f) = (ctx.clone(), fill.clone());
    off.connect_clicked(move |_| {
        c.sleep_off();
        f();
    });

    let pop = gtk::Popover::builder()
        .child(&root)
        .position(position)
        .has_arrow(false)
        .css_classes(["sleep-popover"])
        .build();
    pop.set_parent(anchor);
    let ticking = Rc::new(Cell::new(Some(glib::timeout_add_seconds_local(
        1,
        move || {
            fill();
            glib::ControlFlow::Continue
        },
    ))));
    pop.connect_closed(move |p| {
        if let Some(id) = ticking.take() {
            id.remove();
        }
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    pop.popup();
    pop
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_counts_minutes_then_seconds() {
        assert_eq!(short(Duration::from_secs(12 * 60)), "12′");
        assert_eq!(short(Duration::from_secs(61)), "2′");
        assert_eq!(short(Duration::from_secs(60)), "1′");
        assert_eq!(short(Duration::from_secs(45)), "45″");
    }
}
