//! When Raag can't start: a window that says why and what to do. Opened
//! from the dock there's no terminal to complain to, and an app that just
//! doesn't appear is the worst way to say "something is missing".

use adw::prelude::*;

use crate::config::{APP_NAME, Paths};
use crate::library::db::Db;

/// What stops Raag from starting on this computer, if anything does.
pub fn find() -> Option<String> {
    if let Some(name) = crate::player::missing_part() {
        return Some(missing_text(name));
    }
    let db = Paths::new().db;
    let e = Db::open(&db).err()?;
    Some(format!(
        "Raag can’t open its library ({e}).\n\nCheck that the disk isn’t full and that you may \
         write to {}. Your music files are fine.",
        db.display()
    ))
}

fn missing_text(name: &str) -> String {
    format!(
        "A part of GStreamer, which plays the music, isn’t installed (“{name}”).\n\n\
         Install GStreamer’s base and good plugins:\n\
         Fedora: gstreamer1-plugins-base gstreamer1-plugins-good\n\
         Ubuntu, Debian: gstreamer1.0-plugins-base gstreamer1.0-plugins-good\n\
         Arch: gst-plugins-base gst-plugins-good\n\
         openSUSE: gstreamer-plugins-base gstreamer-plugins-good\n\n\
         Then open Raag again."
    )
}

pub fn show(app: &adw::Application, why: &str) {
    eprintln!("raag: can't start: {why}");
    if let Some(open) = app.active_window() {
        open.present();
        return;
    }
    let text = gtk::Label::builder()
        .label(why)
        .wrap(true)
        .selectable(true)
        .xalign(0.0)
        .build();
    let page = adw::StatusPage::builder()
        .title("Raag Can’t Start")
        .child(&adw::Clamp::builder().maximum_size(460).child(&text).build())
        .build();
    let view = adw::ToolbarView::builder().content(&page).build();
    view.add_top_bar(&adw::HeaderBar::new());
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title(APP_NAME)
        .default_width(560)
        .default_height(460)
        .content(&view)
        .build();
    // The text is selectable, for pasting; it shouldn't open selected.
    gtk::prelude::GtkWindowExt::set_focus(&window, gtk::Widget::NONE);
    window.present();
}

#[cfg(test)]
mod tests {
    #[test]
    fn says_what_is_missing_and_how_to_get_it() {
        let text = super::missing_text("spectrum");
        assert!(text.contains("“spectrum”"));
        for name in ["gstreamer1-plugins-good", "gstreamer1.0-plugins-good"] {
            assert!(text.contains(name));
        }
    }

    #[test]
    fn everything_is_here() {
        gst::init().unwrap();
        assert_eq!(crate::player::missing_part(), None);
    }
}
