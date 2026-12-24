mod app;
mod audio;
mod color;
mod config;
mod debug;
#[cfg(feature = "devtools")]
mod demo;
#[cfg(feature = "devtools")]
mod devtools;
mod host;
mod library;
mod log;
mod mpris;
mod online;
mod player;
mod prefs;
mod quick;
mod second_copy;
mod shell_search;
mod smart;
mod ui;
mod update;

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

fn main() -> glib::ExitCode {
    debug::mark_start();
    // Asked now: an update puts another file here while Raag runs.
    let exe = std::env::current_exe();
    quick::keep_token();
    #[cfg(feature = "devtools")]
    devtools::maybe_make_library();
    #[cfg(feature = "devtools")]
    demo::maybe_make_demo();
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
    log::catch_glib_warnings();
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
        ui::font::load();
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("../data/style.css"));
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            // I and O on every switch, so colour isn't the only sign.
            let settings = gtk::Settings::for_display(&display);
            if settings.find_property("gtk-show-status-shapes").is_some() {
                settings.set_property("gtk-show-status-shapes", true);
            }
            // The dark colours, over the light ones while the style is dark.
            let dark = gtk::CssProvider::new();
            gtk::style_context_add_provider_for_display(
                &display,
                &dark,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            let apply = move |m: &adw::StyleManager| {
                dark.load_from_string(if m.is_dark() {
                    include_str!("../data/style-dark.css")
                } else {
                    ""
                });
            };
            let manager = adw::StyleManager::default();
            apply(&manager);
            manager.connect_dark_notify(apply);
            // The app icon (About, notifications) even before it's installed:
            // also look in this build's own icon folder.
            let icons = concat!(env!("CARGO_MANIFEST_DIR"), "/data/icons");
            if std::path::Path::new(icons).exists() {
                gtk::IconTheme::for_display(&display).add_search_path(icons);
            }
        }
        keep_taara_icons();
        debug::mark("styles loaded");
    });

    // GNOME Shell search. Started only for it (no window), Raag stays a
    // little while after the last search, then quits. Once it has opened
    // properly, closing it means closing it: a Raag without a window that
    // still took calls would swallow the next click on its icon.
    app.set_inactivity_timeout(SEARCH_LINGER_MS);
    let (c, a) = (ctx.clone(), app.downgrade());
    let start: Rc<dyn Fn() -> Option<Rc<app::Ctx>>> = Rc::new(move || {
        let app = a.upgrade()?;
        if c.borrow().is_none() {
            c.replace(open(&app));
        }
        c.borrow().clone()
    });
    quick::register(&app, start.clone());
    let bus = shell_search::register(&app, ctx.clone(), start);

    let c = ctx.clone();
    app.connect_activate(move |app| {
        if let Some(existing) = c.borrow().as_ref() {
            existing.raise();
            return;
        }
        c.replace(open(app));
    });

    let c = ctx.clone();
    app.connect_open(move |app, files, _| {
        if c.borrow().is_none() {
            c.replace(open(app));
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

    let code = app.run();
    drop(bus);
    if app::updates::restarting()
        && let Ok(mut exe) = exe
    {
        // The copy in the home folder was removed: go on with the packaged one.
        if !exe.exists() {
            exe = second_copy::PACKAGED.into();
        }
        // Becomes the new Raag; only returns if that didn't work.
        use std::os::unix::process::CommandExt;
        let e = std::process::Command::new(&exe).exec();
        eprintln!("raag: can't open again: {e}");
    }
    code
}

/// How long a Raag started only to answer GNOME Shell search waits for more.
const SEARCH_LINGER_MS: u32 = 10_000;

/// Open Raag properly, with its window, or say what's in the way.
fn open(app: &adw::Application) -> Option<Rc<app::Ctx>> {
    app.set_inactivity_timeout(0);
    if let Some(why) = ui::trouble::find() {
        ui::trouble::show(app, &why);
        return None;
    }
    Some(app::Ctx::start(app))
}

/// Raag's icons are Taara's, with GNOME's own (Adwaita) for the rest.
/// Third-party icon themes often
/// miss some of them, or draw them differently, and a Flatpak can't reach
/// the sets such themes lean on: gaps and half-drawn icons. So the icon
/// theme stays Taara's, even if the system one changes while Raag runs,
/// unless "Use System Icons" is turned on in Preferences.
fn keep_taara_icons() {
    let Some(settings) = gtk::Settings::default() else {
        return;
    };
    if let Some(display) = gtk::gdk::Display::default() {
        // Read before Raag puts its own theme in place.
        let system = settings.gtk_icon_theme_name();
        if ui::icon_theme::install(&display, system.as_deref()) {
            OWN_ICONS.with(|n| n.set(ui::icon_theme::NAME));
        }
    }
    apply_icon_theme(&settings, prefs::Prefs::open().bool("system-icons"));
    settings.connect_gtk_icon_theme_name_notify(|s| {
        let own = OWN_ICONS.with(|n| n.get());
        if !SYSTEM_ICONS.with(|f| f.get()) && s.gtk_icon_theme_name().as_deref() != Some(own) {
            s.set_gtk_icon_theme_name(Some(own));
        }
    });
}

thread_local! {
    static SYSTEM_ICONS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The theme Raag uses when it isn't the system's.
    static OWN_ICONS: std::cell::Cell<&'static str> = const { std::cell::Cell::new("Adwaita") };
}

/// Taara's icons, or the system's own icon theme.
pub fn apply_icon_theme(settings: &gtk::Settings, system: bool) {
    SYSTEM_ICONS.with(|f| f.set(system));
    let own = OWN_ICONS.with(|n| n.get());
    if system {
        settings.reset_property("gtk-icon-theme-name");
    } else if settings.gtk_icon_theme_name().as_deref() != Some(own) {
        settings.set_gtk_icon_theme_name(Some(own));
    }
}
