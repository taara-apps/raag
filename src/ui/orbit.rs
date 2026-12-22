//! The Orbit bar: on phones, the way around Raag is along the bottom of
//! the window. Home, Search, Library and Playlists.

use std::rc::Rc;

use adw::prelude::*;

use crate::app::Ctx;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    Home,
    Search,
    Library,
    Playlists,
}

pub struct Orbit {
    pub root: gtk::Box,
    buttons: Vec<(Place, gtk::Button)>,
}

impl Orbit {
    pub fn new(ctx: &Rc<Ctx>) -> Self {
        let root = gtk::Box::builder()
            .homogeneous(true)
            .accessible_role(gtk::AccessibleRole::Navigation)
            .css_classes(["orbit"])
            .visible(false)
            .build();
        let buttons = [
            (Place::Home, "Home", "go-home-symbolic"),
            (Place::Search, "Search", "system-search-symbolic"),
            (Place::Library, "Library", "view-grid-symbolic"),
            (Place::Playlists, "Playlists", "view-list-symbolic"),
        ]
        .map(|(place, name, icon)| {
            let image = gtk::Image::from_icon_name(icon);
            image.set_pixel_size(20);
            image.set_halign(gtk::Align::Center);
            let b = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(4)
                .valign(gtk::Align::Center)
                .build();
            b.append(&image);
            b.append(&gtk::Label::new(Some(name)));
            let button = gtk::Button::builder()
                .child(&b)
                .css_classes(["flat"])
                .build();
            let c = ctx.clone();
            button.connect_clicked(move |_| c.ui().orbit_to(&c, place));
            root.append(&button);
            (place, button)
        });
        Orbit {
            root,
            buttons: buttons.into(),
        }
    }

    /// Mark where you are.
    pub fn select(&self, place: Place) {
        for (p, b) in &self.buttons {
            let here = *p == place;
            if here {
                b.add_css_class("here");
            } else {
                b.remove_css_class("here");
            }
            b.update_state(&[gtk::accessible::State::Selected(Some(here))]);
        }
    }
}
