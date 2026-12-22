//! Taara's banner: a card at the top of the page for a problem that lasts. It says
//! what is wrong, offers one action, and can be put away.

use adw::prelude::*;

use super::common::label;

#[derive(Clone)]
pub struct Notice {
    pub root: gtk::Revealer,
    title: gtk::Label,
    body: gtk::Label,
}

impl Notice {
    /// `action` is the one button: its label and the action it runs.
    pub fn new(action: Option<(&str, &str)>) -> Self {
        let icon = gtk::Image::from_icon_name("dialog-warning-symbolic");
        icon.set_pixel_size(16);
        icon.add_css_class("warning");
        let title = label("", &["heading"]);
        let body = label("", &["dim-label", "caption"]);
        for l in [&title, &body] {
            l.set_wrap(true);
            l.set_ellipsize(gtk::pango::EllipsizeMode::None);
        }
        let words = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        words.append(&title);
        words.append(&body);
        let close = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text("Dismiss")
            .css_classes(["flat", "circular"])
            .valign(gtk::Align::Center)
            .build();
        close.update_property(&[gtk::accessible::Property::Label("Dismiss")]);
        let line = gtk::Box::builder().spacing(12).build();
        line.append(&icon);
        line.append(&words);
        line.append(&close);
        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .accessible_role(gtk::AccessibleRole::Alert)
            .css_classes(["notice", "page-edge"])
            .build();
        card.append(&line);
        if let Some((text, name)) = action {
            let b = gtk::Button::builder()
                .label(text)
                .action_name(name)
                .halign(gtk::Align::End)
                .valign(gtk::Align::Center)
                .build();
            // Beside the words, or under them on phones.
            let card = card.downgrade();
            super::widgets::on_width(&b.clone(), move |_, wide| {
                let Some(card) = card.upgrade() else { return };
                if let Some(p) = b.parent().and_downcast::<gtk::Box>() {
                    p.remove(&b);
                }
                if wide {
                    line.insert_child_after(&b, Some(&words));
                } else {
                    card.append(&b);
                }
            });
        }
        let root = gtk::Revealer::builder()
            .child(&card)
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .visible(false)
            .build();
        // Out of the way for good once closed, not just slid up.
        root.connect_child_revealed_notify(|r| r.set_visible(r.reveals_child()));
        let r = root.downgrade();
        close.connect_clicked(move |_| {
            if let Some(r) = r.upgrade() {
                r.set_reveal_child(false);
            }
        });
        Notice { root, title, body }
    }

    pub fn show(&self, title: &str, body: &str) {
        self.title.set_label(title);
        self.body.set_label(body);
        self.body.set_visible(!body.is_empty());
        self.root.set_visible(true);
        self.root.set_reveal_child(true);
    }

    pub fn hide(&self) {
        self.root.set_reveal_child(false);
    }
}
