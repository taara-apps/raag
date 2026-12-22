//! An empty page that helps: what it is for, then two or three first steps,
//! the first with its button.

use adw::prelude::*;

use super::common::label;

pub struct Steps {
    pub root: gtk::Widget,
    title: gtk::Label,
    about: gtk::Label,
    /// The first step's words, and where its buttons go.
    first: gtk::Label,
    buttons: gtk::Box,
}

impl Steps {
    pub fn new(title: &str, about: &str, steps: &[&str]) -> Self {
        let col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .valign(gtk::Align::Center)
            .margin_top(24)
            .margin_bottom(24)
            .margin_start(24)
            .margin_end(24)
            .build();
        let wrapping = |l: &gtk::Label| {
            l.set_wrap(true);
            l.set_ellipsize(gtk::pango::EllipsizeMode::None);
        };
        let t = label(title, &["title-2"]);
        t.set_accessible_role(gtk::AccessibleRole::Heading);
        let a = label(about, &["dim-label"]);
        wrapping(&t);
        wrapping(&a);
        col.append(&t);
        col.append(&a);
        let buttons = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .halign(gtk::Align::Start)
            .margin_start(36)
            .build();
        let mut first = None;
        for (i, text) in steps.iter().enumerate() {
            let row = gtk::Box::builder().spacing(12).build();
            let n = gtk::Label::builder()
                .label((i + 1).to_string())
                .valign(gtk::Align::Start)
                .css_classes(["step-number"])
                .build();
            if i == 0 {
                n.add_css_class("now");
            }
            let l = label(text, &[]);
            wrapping(&l);
            row.append(&n);
            row.append(&l);
            col.append(&row);
            if i == 0 {
                // No gap for buttons that aren’t there (see `add_button`).
                buttons.set_visible(false);
                col.append(&buttons);
                first = Some(l);
            }
        }
        let root = adw::Clamp::builder()
            .maximum_size(360)
            .vexpand(true)
            .child(&col)
            .build();
        Steps {
            root: root.upcast(),
            title: t,
            about: a,
            first: first.unwrap_or_default(),
            buttons,
        }
    }

    /// A button under the first step.
    pub fn add_button(&self, b: &gtk::Button) {
        self.buttons.append(b);
        self.buttons.set_visible(true);
    }

    pub fn say(&self, title: &str, about: &str, first: &str) {
        self.title.set_label(title);
        self.about.set_label(about);
        self.first.set_label(first);
    }
}
