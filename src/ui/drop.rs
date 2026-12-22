//! DropTarget: music dragged onto the window. While files that Raag can
//! use (songs, or folders) are over it, the window shows a dashed accent
//! outline saying "Drop to Add Music"; dropping copies what isn't in the
//! library yet into it (Ctx::add_dropped), with Undo. Anything else
//! dragged over shows nothing. See design/taara/components/DropTarget.md.

use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

use crate::app::Ctx;
use crate::library::scanner;

/// Whether a dropped file is something Raag can add.
fn usable(path: &std::path::Path) -> bool {
    path.is_dir() || (scanner::is_audio(path) && !scanner::is_partial(path))
}

fn paths(value: &glib::Value) -> Vec<PathBuf> {
    value
        .get::<gdk::FileList>()
        .map(|l| l.files().iter().filter_map(|f| f.path()).collect())
        .unwrap_or_default()
}

/// Put the drop overlay over `overlay`'s content and listen for drops.
pub fn install(ctx: &Rc<Ctx>, overlay: &gtk::Overlay) {
    let shown = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .valign(gtk::Align::Fill)
        .halign(gtk::Align::Fill)
        .spacing(12)
        .css_classes(["drop-overlay"])
        .can_target(false)
        .visible(false)
        .build();
    let inner = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .vexpand(true)
        .valign(gtk::Align::Center)
        .build();
    inner.append(
        &gtk::Image::builder()
            .icon_name("folder-music-symbolic")
            .pixel_size(48)
            .css_classes(["accent"])
            .build(),
    );
    inner.append(
        &gtk::Label::builder()
            .label("Drop to Add Music")
            .css_classes(["drop-title"])
            .build(),
    );
    shown.append(&inner);
    overlay.add_overlay(&shown);
    #[cfg(feature = "devtools")]
    SHOWN.with(|cell| cell.replace(Some(shown.clone())));

    let target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    target.set_preload(true);
    // Show the outline once the files are known to be usable; otherwise
    // turn the drag down, quietly.
    let s = shown.clone();
    target.connect_value_notify(move |t| {
        let ok = t
            .value()
            .map(|v| paths(&v).iter().any(|p| usable(p)))
            .unwrap_or(false);
        s.set_visible(ok);
        if t.value().is_some() && !ok {
            t.reject();
        }
    });
    let s = shown.clone();
    target.connect_leave(move |_| s.set_visible(false));
    let (s, c) = (shown.clone(), ctx.clone());
    target.connect_drop(move |_, value, _, _| {
        s.set_visible(false);
        let dropped: Vec<PathBuf> = paths(value).into_iter().filter(|p| usable(p)).collect();
        if dropped.is_empty() {
            return false;
        }
        c.add_dropped(dropped);
        true
    });
    overlay.add_controller(target);
}

#[cfg(feature = "devtools")]
thread_local! {
    static SHOWN: std::cell::RefCell<Option<gtk::Box>> = const { std::cell::RefCell::new(None) };
}

/// Test tour: show or hide the outline as a drag would.
#[cfg(feature = "devtools")]
pub fn debug_show(on: bool) {
    SHOWN.with(|cell| {
        if let Some(b) = cell.borrow().as_ref() {
            b.set_visible(on);
        }
    });
}
