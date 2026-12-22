//! The navigation rail: between phone and desktop (600 to 900 px) the
//! sidebar is a strip of icons with short names down the left edge.
//! Playlists, the last one, opens them over the page.

use std::rc::Rc;

use adw::prelude::*;

use super::sidebar::{SECTIONS, part_of, shows};
use crate::app::Ctx;

/// The rail's name for the playlists.
pub const PLAYLISTS: &str = "playlists";

pub struct Rail {
    pub root: gtk::ScrolledWindow,
    buttons: Vec<(&'static str, gtk::Button)>,
}

impl Rail {
    pub fn new(ctx: &Rc<Ctx>) -> Self {
        let col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(16)
            .accessible_role(gtk::AccessibleRole::Navigation)
            .build();
        let places = SECTIONS
            .into_iter()
            .chain([(PLAYLISTS, "Playlists", "view-list-symbolic")]);
        // The whole sidebar, over the page.
        let whole = gtk::Button::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text("Show Sidebar")
            .action_name("app.toggle-sidebar")
            .halign(gtk::Align::Center)
            .css_classes(["flat", "circular", "whole"])
            .build();
        whole.update_property(&[gtk::accessible::Property::Label("Show Sidebar")]);
        col.append(&whole);
        let buttons = places
            .map(|(key, name, icon)| {
                let image = super::sidebar::symbol(icon);
                image.set_halign(gtk::Align::Center);
                image.add_css_class("rail-icon");
                let b = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .spacing(4)
                    .build();
                b.append(&image);
                b.append(&gtk::Label::new(Some(name)));
                let button = gtk::Button::builder()
                    .child(&b)
                    .css_classes(["flat"])
                    .build();
                let c = ctx.clone();
                button.connect_clicked(move |_| {
                    if key == PLAYLISTS {
                        c.ui().show_playlists(&c);
                    } else {
                        c.ui().go_root(&c, key);
                    }
                });
                col.append(&button);
                (key, button)
            })
            .collect();
        let root = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .css_classes(["rail"])
            .child(&col)
            .visible(false)
            .build();
        let rail = Rail { root, buttons };
        rail.apply_prefs(ctx);
        rail
    }

    /// Sections hidden in Preferences aren't here either.
    pub fn apply_prefs(&self, ctx: &Ctx) {
        for (key, b) in &self.buttons {
            b.set_visible(*key == PLAYLISTS || shows(ctx, part_of(key)));
        }
    }

    /// Mark where you are.
    pub fn select(&self, place: Option<&str>) {
        for (key, b) in &self.buttons {
            let here = place == Some(*key);
            if here {
                b.add_css_class("here");
            } else {
                b.remove_css_class("here");
            }
            b.update_state(&[gtk::accessible::State::Selected(Some(here))]);
        }
    }
}
