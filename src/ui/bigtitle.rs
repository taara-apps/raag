//! Phones: a page starts with its name in big letters, which makes way for
//! the small one in the header bar once the page scrolls.

use std::cell::Cell;

use gtk::prelude::*;

use super::common::{label, set_text};

/// About how tall it is: what the page gains when it goes.
const HEIGHT: f64 = 72.0;

pub struct BigTitle {
    pub root: gtk::Revealer,
    header: adw::HeaderBar,
    title: gtk::Label,
    sub: gtk::Label,
    on: Cell<bool>,
}

impl BigTitle {
    pub fn new(header: &adw::HeaderBar) -> Self {
        let title = label("", &["big-title"]);
        title.set_accessible_role(gtk::AccessibleRole::Heading);
        let sub = label("", &["dim-label", "caption"]);
        let words = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .margin_start(16)
            .margin_end(16)
            .margin_bottom(8)
            .build();
        words.append(&title);
        words.append(&sub);
        let root = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideUp)
            .child(&words)
            .visible(false)
            .build();
        BigTitle {
            root,
            header: header.clone(),
            title,
            sub,
            on: Cell::new(false),
        }
    }

    pub fn say(&self, title: &str, sub: &str) {
        set_text(&self.title, title);
        set_text(&self.sub, sub);
        self.sub.set_visible(!sub.is_empty());
    }

    /// Use it here or not (only phones, and pages without their own).
    pub fn turn(&self, on: bool) {
        if self.on.replace(on) != on {
            self.root.set_visible(on);
            self.show(on);
        }
    }

    fn show(&self, big: bool) {
        self.root.set_reveal_child(big);
        self.header.set_show_title(!big);
    }

    /// The page under it scrolled, or another one is showing.
    pub fn follow(&self, a: &gtk::Adjustment) {
        if !self.on.get() {
            return;
        }
        let big = self.root.reveals_child();
        if big {
            // Only where there's still something to scroll without it.
            if a.value() > 8.0 && a.upper() - a.page_size() > HEIGHT + 24.0 {
                self.show(false);
            }
        } else if a.value() <= 0.0 {
            self.show(true);
        }
    }
}
