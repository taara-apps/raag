//! A calendar of the days you listened: a week per column, a square per
//! day, darker the more songs there were. In ink only.

use std::cell::{Cell, RefCell};

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

use super::common::set_text;
use crate::smart::days::{Day, Days, weekday, written};

const CELL: f32 = 12.0;
const STEP: f32 = CELL + 4.0;
/// Room for "Mon" on the left and the months on top.
const SIDE: f32 = 32.0;
const TOP: f32 = 18.0;
const WEEKS: i32 = 53;
/// How much ink each shade has.
const INK: [f32; 5] = [0.07, 0.2, 0.38, 0.62, 1.0];

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Heatmap {
        pub days: RefCell<Option<Days>>,
        /// The square the keyboard is on.
        pub at: Cell<Option<Day>>,
        /// Says what that square is, and the summary otherwise.
        pub line: glib::WeakRef<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Heatmap {
        const NAME: &'static str = "RaagHeatmap";
        type Type = super::Heatmap;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("heatmap");
            klass.set_accessible_role(gtk::AccessibleRole::Img);
        }
    }

    impl ObjectImpl for Heatmap {
        fn constructed(&self) {
            self.parent_constructed();
            let w = self.obj();
            w.set_focusable(true);
            w.set_has_tooltip(true);
            w.connect_query_tooltip(|w, x, y, keyboard, tip| {
                let day = if keyboard {
                    w.imp().at.get()
                } else {
                    w.day_at(x as f32, y as f32)
                };
                let days = w.imp().days.borrow();
                match (day, days.as_ref()) {
                    (Some(day), Some(days)) => {
                        tip.set_text(Some(&days.describe(day)));
                        true
                    }
                    _ => false,
                }
            });
            let keys = gtk::EventControllerKey::new();
            let me = w.downgrade();
            keys.connect_key_pressed(move |_, key, _, _| {
                let by = match key {
                    gdk::Key::Up => -1,
                    gdk::Key::Down => 1,
                    gdk::Key::Left => -7,
                    gdk::Key::Right => 7,
                    _ => return glib::Propagation::Proceed,
                };
                match me.upgrade() {
                    Some(w) if w.go(by) => glib::Propagation::Stop,
                    _ => glib::Propagation::Proceed,
                }
            });
            w.add_controller(keys);
            let focus = gtk::EventControllerFocus::new();
            let me = w.downgrade();
            focus.connect_enter(move |_| {
                if let Some(w) = me.upgrade() {
                    let today = w.imp().days.borrow().as_ref().map(|d| d.today);
                    w.stand_on(w.imp().at.get().or(today));
                }
            });
            let me = w.downgrade();
            focus.connect_leave(move |_| {
                if let Some(w) = me.upgrade() {
                    w.stand_on(None);
                }
            });
            w.add_controller(focus);
        }
    }

    impl WidgetImpl for Heatmap {
        fn measure(&self, orientation: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            let (least, usual) = match orientation {
                gtk::Orientation::Horizontal => {
                    let wide = |weeks: i32| (SIDE + weeks as f32 * STEP) as i32;
                    (wide(8), wide(WEEKS))
                }
                _ => {
                    let tall = (TOP + 7.0 * STEP) as i32;
                    (tall, tall)
                }
            };
            (least, usual, -1, -1)
        }

        fn snapshot(&self, s: &gtk::Snapshot) {
            let days = self.days.borrow();
            let Some(days) = days.as_ref() else { return };
            let w = self.obj();
            let ink = w.color();
            let faded = |part: f32| ink.with_alpha(ink.alpha() * part);
            let small = |text: &str, x: f32, y: f32| {
                let l = w.create_pango_layout(Some(text));
                let mut font = l.context().font_description().unwrap_or_default();
                font.set_absolute_size(11.0 * f64::from(gtk::pango::SCALE));
                l.set_font_description(Some(&font));
                s.save();
                s.translate(&graphene::Point::new(x, y));
                s.append_layout(&l, &faded(0.7));
                s.restore();
                l.pixel_size().0 as f32
            };
            // Names of days are read from a Monday long ago.
            for (row, day) in [(0, 4), (2, 6), (4, 8)] {
                small(&written(day, "%a"), 0.0, TOP + row as f32 * STEP - 2.0);
            }
            let first = w.first();
            let mut free = 0.0;
            for day in first..=days.today {
                let (x, y) = w.place(day);
                // A month's name over the week it begins in, if it fits.
                if weekday(day) == 0 {
                    let new = (day..day + 7).any(|d| written(d, "%-d") == "1");
                    if (new || day == first) && x >= free && x + 28.0 < w.width() as f32 {
                        let month = written(day + 6, "%b");
                        free = x + small(&month, x, 0.0) + 8.0;
                    }
                }
                let square = graphene::Rect::new(x, y, CELL, CELL);
                let round = gsk::RoundedRect::from_rect(square, 4.0);
                s.push_rounded_clip(&round);
                s.append_color(&faded(INK[days.shade(day).min(4)]), &square);
                s.pop();
                if self.at.get() == Some(day) {
                    let around = graphene::Rect::new(x - 2.0, y - 2.0, CELL + 4.0, CELL + 4.0);
                    let ring = gsk::RoundedRect::from_rect(around, 6.0);
                    s.append_border(&ring, &[2.0; 4], &[ink; 4]);
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct Heatmap(ObjectSubclass<imp::Heatmap>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Heatmap {
    /// `line` shows the summary, and the day the keyboard is on.
    pub fn new(line: &gtk::Label) -> Self {
        let w: Self = glib::Object::new();
        w.imp().line.set(Some(line));
        w
    }

    pub fn show(&self, days: Days) {
        self.imp().days.replace(Some(days));
        self.stand_on(self.imp().at.get());
        self.queue_draw();
    }

    /// The Monday of the first week there's room for.
    fn first(&self) -> Day {
        let today = self.imp().days.borrow().as_ref().map_or(0, |d| d.today);
        let fit = ((self.width() as f32 - SIDE + 4.0) / STEP) as i64;
        today - weekday(today) as i64 - 7 * (fit.clamp(1, WEEKS as i64) - 1)
    }

    /// Where `day`'s square is.
    fn place(&self, day: Day) -> (f32, f32) {
        let week = (day - self.first()).div_euclid(7);
        (SIDE + week as f32 * STEP, TOP + weekday(day) as f32 * STEP)
    }

    /// The day whose square is at (x, y).
    fn day_at(&self, x: f32, y: f32) -> Option<Day> {
        let (col, row) = ((x - SIDE + 2.0) / STEP, (y - TOP + 2.0) / STEP);
        if col < 0.0 || !(0.0..7.0).contains(&row) {
            return None;
        }
        let day = self.first() + 7 * col as i64 + row as i64;
        let today = self.imp().days.borrow().as_ref()?.today;
        (day <= today).then_some(day)
    }

    /// The keyboard moves on by so many days; false when there's nothing
    /// there.
    fn go(&self, by: i64) -> bool {
        let Some(today) = self.imp().days.borrow().as_ref().map(|d| d.today) else {
            return false;
        };
        let to = self.imp().at.get().unwrap_or(today) + by;
        if !(self.first()..=today).contains(&to) {
            return false;
        }
        self.stand_on(Some(to));
        true
    }

    fn stand_on(&self, day: Option<Day>) {
        self.imp().at.set(day);
        let days = self.imp().days.borrow();
        let Some(days) = days.as_ref() else { return };
        let say = day.map_or_else(|| days.summary(), |d| days.describe(d));
        if let Some(line) = self.imp().line.upgrade() {
            set_text(&line, &say);
        }
        self.update_property(&[
            gtk::accessible::Property::Label("The days you listened"),
            gtk::accessible::Property::Description(&say),
        ]);
        self.queue_draw();
    }
}
