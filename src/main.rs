mod app;
mod audio;
mod color;
mod config;
mod debug;
#[cfg(feature = "devtools")]
mod devtools;
mod host;
mod library;
mod mpris;
mod online;
mod player;
mod prefs;
mod smart;
mod ui;

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

fn main() -> glib::ExitCode {
    debug::mark_start();
    // GTK asks Vulkan for every GPU, and the loader then opens every driver,
    // including lavapipe (software rendering on the CPU), which drags in all
    // of LLVM: ~27 MB resident and startup time for a driver a real GPU never
    // uses. Without a hardware driver GTK simply falls back to OpenGL.
    // Left alone if the user chose drivers themselves.
    if std::env::var_os("VK_LOADER_DRIVERS_DISABLE").is_none()
        && std::env::var_os("VK_DRIVER_FILES").is_none()
        && std::env::var_os("VK_ICD_FILENAMES").is_none()
    {
        // SAFETY: first thing in main, before any other thread exists.
        unsafe { std::env::set_var("VK_LOADER_DRIVERS_DISABLE", "*lvp*") };
    }
    gst::init().expect("GStreamer failed to initialize");
    // The interface files (compiled from data/ui/*.blp) and other resources.
    gio::resources_register_include!("raag.gresource").expect("Raag's resources are missing");
    debug::mark("GStreamer ready");
    glib::set_application_name(config::APP_NAME);

    // Snapshot runs get their own ID so they never hand off to (or disturb)
    // a Raag window that is already open.
    let id = if debug::active() {
        format!("{}.Snapshot", config::APP_ID)
    } else {
        config::APP_ID.to_string()
    };
    let app = adw::Application::builder()
        .application_id(id)
        // Songs opened from Files ("Open With Raag") arrive in "open".
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    debug::mark("application created");
    let ctx: Rc<RefCell<Option<Rc<app::Ctx>>>> = Rc::default();

    app.connect_startup(|_| {
        debug::mark("startup signal");
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("../data/style.css"));
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            // The app icon (About, notifications) even before it's installed:
            // also look in this build's own icon folder.
            let icons = concat!(env!("CARGO_MANIFEST_DIR"), "/data/icons");
            if std::path::Path::new(icons).exists() {
                gtk::IconTheme::for_display(&display).add_search_path(icons);
            }
        }
        debug::mark("styles loaded");
    });

    let c = ctx.clone();
    app.connect_activate(move |app| {
        if let Some(existing) = c.borrow().as_ref() {
            existing.raise();
            return;
        }
        c.replace(Some(app::Ctx::start(app)));
    });

    let c = ctx.clone();
    app.connect_open(move |app, files, _| {
        if c.borrow().is_none() {
            c.replace(Some(app::Ctx::start(app)));
        }
        if let Some(ctx) = c.borrow().as_ref() {
            ctx.raise();
            ctx.open_files(files);
        }
    });

    let c = ctx.clone();
    app.connect_shutdown(move |_| {
        if let Some(ctx) = c.borrow().as_ref() {
            ctx.shutdown();
        }
        prefs::Prefs::flush();
    });

    app.run()
}
