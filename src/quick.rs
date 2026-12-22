//! Quick actions: the shortcuts on Raag's icon in the dock ("Next Song",
//! "Search"…). Each starts `raag --do <name>` (see the .desktop file); a
//! Raag that's already open is asked to do it, else this one opens and does.

use std::cell::Cell;
use std::ops::ControlFlow;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::app::Ctx;

const OPTION: &str = "do";
const ACTION: &str = "quick";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Quick {
    PlayPause,
    Next,
    Search,
    Shuffle,
}

impl Quick {
    const ALL: [Quick; 4] = [Quick::PlayPause, Quick::Next, Quick::Search, Quick::Shuffle];

    /// As in the .desktop file.
    fn name(self) -> &'static str {
        match self {
            Quick::PlayPause => "play-pause",
            Quick::Next => "next",
            Quick::Search => "search",
            Quick::Shuffle => "shuffle",
        }
    }

    fn parse(name: &str) -> Option<Quick> {
        Self::ALL.into_iter().find(|q| q.name() == name)
    }

    fn run(self, ctx: &Rc<Ctx>) {
        let empty = ctx.player.queue().0.is_empty();
        match self {
            // Nothing to go on with: anything is better than silence.
            Quick::PlayPause | Quick::Next if empty => ctx.shuffle_all(),
            Quick::PlayPause => ctx.player.play_pause(),
            Quick::Next => ctx.player.next(),
            Quick::Shuffle => ctx.shuffle_all(),
            Quick::Search => {
                ctx.raise();
                ctx.ui().open_search();
            }
        }
    }
}

/// Take `--do`, here or from another Raag. `start` gives the running app,
/// starting it when needed.
pub fn register(app: &adw::Application, start: Rc<dyn Fn() -> Option<Rc<Ctx>>>) {
    app.add_main_option(
        OPTION,
        glib::Char::from(0),
        glib::OptionFlags::NONE,
        glib::OptionArg::String,
        "Do one thing: play-pause, next, search or shuffle",
        Some("ACTION"),
    );
    let action = gio::SimpleAction::new(ACTION, Some(glib::VariantTy::STRING));
    action.connect_activate(move |_, name| {
        let quick = name.and_then(|v| v.str()).and_then(Quick::parse);
        if let (Some(q), Some(ctx)) = (quick, start()) {
            q.run(&ctx);
        }
    });
    app.add_action(&action);

    let wanted: Rc<Cell<Option<Quick>>> = Rc::default();
    let w = wanted.clone();
    app.connect_handle_local_options(move |app, options| {
        let Ok(Some(name)) = options.lookup::<String>(OPTION) else {
            return ControlFlow::Continue(());
        };
        let Some(quick) = Quick::parse(&name) else {
            eprintln!("raag: can't do “{name}”: try play-pause, next, search or shuffle");
            return ControlFlow::Break(glib::ExitCode::FAILURE);
        };
        if app.register(gio::Cancellable::NONE).is_ok() && app.is_remote() {
            app.activate_action(ACTION, Some(&quick.name().to_variant()));
            // Sent before this one goes.
            if let Some(bus) = app.dbus_connection() {
                let _ = bus.flush_sync(gio::Cancellable::NONE);
            }
            return ControlFlow::Break(glib::ExitCode::SUCCESS);
        }
        w.set(Some(quick));
        ControlFlow::Continue(())
    });
    // After Raag itself has opened, with the last queue back in place.
    app.connect_local("activate", true, move |args| {
        if let Some(quick) = wanted.take()
            && let Ok(app) = args[0].get::<adw::Application>()
        {
            app.activate_action(ACTION, Some(&quick.name().to_variant()));
        }
        None
    });
}

#[cfg(test)]
mod tests {
    use super::Quick;

    #[test]
    fn the_icons_menu_names_things_raag_can_do() {
        let file = include_str!("../data/io.github.taara_apps.Raag.desktop.in");
        let listed: Vec<&str> = file
            .lines()
            .find_map(|l| l.strip_prefix("Actions="))
            .unwrap()
            .split_terminator(';')
            .collect();
        assert_eq!(listed, Quick::ALL.map(Quick::name));
        for name in listed {
            assert!(Quick::parse(name).is_some());
            assert!(file.contains(&format!("[Desktop Action {name}]")));
            assert!(file.contains(&format!("Exec=raag --do {name}\n")));
        }
        assert_eq!(Quick::parse("dance"), None);
    }
}
