//! Rows at the top of the content for work that takes a while (Progress
//! guide): the library scan, downloads and the library tools. Each says
//! what's happening, with a bar; the row goes away when the work is done.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;

/// What a Stop button does, set after the row exists.
type StopHandler = Rc<RefCell<Option<Rc<dyn Fn()>>>>;

/// One row: its box, text and bar.
struct Row {
    root: gtk::Box,
    text: gtk::Label,
    bar: gtk::ProgressBar,
    /// Shown for work the person can stop.
    stop: gtk::Button,
    on_stop: StopHandler,
}

pub struct Progress {
    root: gtk::Box,
    rows: RefCell<HashMap<&'static str, Row>>,
}

impl Progress {
    /// `root` is the (vertical) box in the window's header area.
    pub fn new(root: gtk::Box) -> Self {
        root.set_visible(false);
        Progress {
            root,
            rows: RefCell::default(),
        }
    }

    /// Show or hide `kind`'s Stop button, and what it does. Call after `set`.
    pub fn stoppable(&self, kind: &'static str, on_stop: Option<Rc<dyn Fn()>>) {
        if let Some(row) = self.rows.borrow().get(kind) {
            row.stop.set_visible(on_stop.is_some());
            *row.on_stop.borrow_mut() = on_stop;
        }
    }

    /// Show `kind`'s row ("scan", "download", "task"): its text, and how far
    /// along (0–1), or `None` for a pulsing bar when the end isn't known.
    /// `None` for the status removes the row.
    pub fn set(&self, kind: &'static str, status: Option<(String, Option<f64>)>) {
        let mut rows = self.rows.borrow_mut();
        match status {
            None => {
                if let Some(row) = rows.remove(kind) {
                    self.root.remove(&row.root);
                }
            }
            Some((text, fraction)) => {
                let row = rows.entry(kind).or_insert_with(|| {
                    let row = new_row();
                    self.root.append(&row.root);
                    row
                });
                if row.text.label() != text {
                    row.text.set_label(&text);
                    row.root
                        .update_property(&[gtk::accessible::Property::Label(&text)]);
                }
                match fraction {
                    Some(f) => {
                        row.bar.remove_css_class("pulsing");
                        row.bar.set_fraction(f.clamp(0.0, 1.0));
                    }
                    None => start_pulsing(&row.bar),
                }
            }
        }
        self.root.set_visible(!rows.is_empty());
    }
}

fn new_row() -> Row {
    let text = gtk::Label::builder()
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["caption-heading"])
        .build();
    let bar = gtk::ProgressBar::builder()
        .valign(gtk::Align::Center)
        .width_request(120)
        .build();
    let root = gtk::Box::builder()
        .spacing(12)
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .accessible_role(gtk::AccessibleRole::Status)
        .build();
    let stop = gtk::Button::builder()
        .label("Stop")
        .valign(gtk::Align::Center)
        .visible(false)
        .build();
    let on_stop = StopHandler::default();
    let handler = on_stop.clone();
    stop.connect_clicked(move |b| {
        b.set_sensitive(false);
        let f = handler.borrow().clone();
        if let Some(f) = f {
            f();
        }
    });
    root.append(&text);
    root.append(&bar);
    root.append(&stop);
    Row {
        root,
        text,
        bar,
        stop,
        on_stop,
    }
}

/// Pulse until a fraction arrives (which drops the "pulsing" mark) or
/// the row goes away.
fn start_pulsing(bar: &gtk::ProgressBar) {
    if bar.has_css_class("pulsing") {
        return;
    }
    bar.add_css_class("pulsing");
    let bar = bar.downgrade();
    glib::timeout_add_local(std::time::Duration::from_millis(120), move || {
        match bar.upgrade() {
            Some(b) if b.has_css_class("pulsing") => {
                if b.is_mapped() {
                    b.pulse();
                }
                glib::ControlFlow::Continue
            }
            _ => glib::ControlFlow::Break,
        }
    });
}
