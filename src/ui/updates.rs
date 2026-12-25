//! Check for Updates: one dialog that asks, looks, and then says what it
//! found, with a page for each step of the way (see `update` for the work).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::accessible::Property;
use gtk::{gio, glib, pango};

use super::common::label;
use super::icons::{icon, set_icon};
use super::widgets::{icon_button, pill};
use crate::app::Ctx;
use crate::update::{self, Found, InstallFiles, Kind, Stage, Stop, Update};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What the dialog shows.
pub enum Page {
    /// Before anything connects.
    Ask,
    Looking,
    /// A newer Raag, with how much disk space this one takes.
    Newer(Kind, Update, Option<u64>),
    /// Version, bytes to download, how far along it is.
    #[cfg_attr(not(feature = "devtools"), allow(dead_code))]
    Updating(String, u64, Stage),
    Ready(String),
    /// Nothing newer: the newest release.
    Current(String),
    Failed(Failure),
}

pub struct Failure {
    pub title: &'static str,
    pub why: String,
    /// The release, to get by hand. Without one, checking can be tried again.
    pub page: Option<String>,
}

/// Main menu → Check for Updates.
pub fn check(ctx: &Rc<Ctx>) {
    if update::kind() == Kind::Development {
        let alert = adw::AlertDialog::builder()
            .heading("Development Build")
            .body("This is a development build of Raag, so it isn’t updated this way.")
            .build();
        alert.add_response("ok", "OK");
        alert.present(Some(&ctx.ui().window));
    } else if ctx.offline() {
        ctx.ui().toast("Turn off Work Offline to check for updates");
    } else if ctx.pref_bool("check-updates") {
        // Asked and answered before.
        let d = open(ctx, Page::Looking);
        look(&d);
    } else {
        open(ctx, Page::Ask);
    }
}

/// The dialog, open at `page`.
pub fn open(ctx: &Rc<Ctx>, page: Page) -> Updates {
    let dialog = adw::Dialog::builder()
        .title("Check for updates")
        .content_width(480)
        .build();
    let d = Updates {
        ctx: ctx.clone(),
        dialog: dialog.downgrade(),
    };
    d.show(page);
    dialog.present(Some(&ctx.ui().window));
    d
}

/// A handle on the open dialog. It doesn't keep the dialog alive, so the
/// buttons in it can hold one.
#[derive(Clone)]
pub struct Updates {
    ctx: Rc<Ctx>,
    dialog: glib::WeakRef<adw::Dialog>,
}

impl Updates {
    pub fn show(&self, page: Page) {
        match page {
            Page::Ask => self.ask(),
            Page::Looking => self.looking(),
            Page::Newer(_, u, now) if u.file.is_some() => self.available(&u, now),
            Page::Newer(kind, u, now) => self.how_to(kind, &u, now),
            Page::Updating(version, total, stage) => {
                let going = self.updating(&version, total, Rc::new(|| ()));
                going.set(stage);
            }
            Page::Ready(version) => self.ready(&version),
            Page::Current(newest) => self.current(&newest),
            Page::Failed(f) => self.failed(f),
        }
    }

    /// Put `body` in the dialog, with `buttons` at the bottom right (on
    /// phones they share the width). The last one is the main one.
    fn fill(&self, body: &gtk::Box, buttons: &[&gtk::Button], can_close: bool) {
        let Some(dialog) = self.dialog.upgrade() else {
            return;
        };
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(body)
            .build();
        let bar = adw::HeaderBar::builder()
            .show_end_title_buttons(can_close)
            .show_start_title_buttons(can_close)
            .build();
        let view = adw::ToolbarView::builder().content(&scroll).build();
        view.add_top_bar(&bar);
        let buttons_row = (!buttons.is_empty())
            .then(|| super::window::button_row(buttons).upcast::<gtk::Widget>());
        if let Some(row) = &buttons_row {
            view.add_bottom_bar(row);
        }
        dialog.set_can_close(can_close);
        // Text that wraps needs more height than the scroller asks for.
        // Measured as the page goes in: a height set while GTK is laying
        // the dialog out is lost, and the page before's stays.
        let (d, body) = (dialog.downgrade(), body.downgrade());
        view.connect_map(move |view| {
            let (Some(d), Some(body)) = (d.upgrade(), body.upgrade()) else {
                return;
            };
            let room = view.root().map_or(480, |r| r.width()).min(480);
            let tall = |w: &gtk::Widget| w.measure(gtk::Orientation::Vertical, room).1;
            let bars = [Some(bar.upcast_ref()), buttons_row.as_ref()];
            let bars: i32 = bars.into_iter().flatten().map(tall).sum();
            d.set_content_height(tall(body.upcast_ref()) + bars);
        });
        dialog.set_child(Some(&view));
        let main = buttons.last().copied();
        dialog.set_default_widget(main);
        if let Some(main) = main {
            dialog.set_focus(Some(main));
        }
    }

    /// A button that closes the dialog.
    fn closing(&self, text: &str) -> gtk::Button {
        let b = pill(None, text, false);
        let d = self.dialog.clone();
        b.connect_clicked(move |_| close(&d));
        b
    }

    fn ask(&self) {
        let body = page(
            "wifi",
            "Check online for updates?",
            "Nothing is looked up until you say so",
        );
        let points = gtk::Box::new(gtk::Orientation::Vertical, 12);
        for (name, text) in [
            (
                "web",
                "Raag connects to <b>github.com</b> once, to see what the newest version is.",
            ),
            (
                "lock",
                "It sends nothing about you, your music or your library. Like any website, GitHub sees your IP address.",
            ),
            (
                "circle-down",
                "If there’s a new version, Raag tells you. Nothing downloads or installs until you say so.",
            ),
        ] {
            let row = gtk::Box::builder().spacing(12).build();
            let i = icon(name, 16);
            i.add_css_class("update-point");
            i.set_valign(gtk::Align::Start);
            let l = words("", &[]);
            l.set_markup(text);
            l.set_hexpand(true);
            l.set_valign(gtk::Align::Center);
            row.append(&i);
            row.append(&l);
            points.append(&row);
        }
        body.append(&points);
        let always = gtk::CheckButton::with_label("Check automatically from now on");
        always.add_css_class("update-always");
        always.set_active(self.ctx.pref_bool("check-updates"));
        body.append(&always);
        let go = pill(None, "Check Now", true);
        let me = self.clone();
        go.connect_clicked(move |_| {
            me.ctx.set_pref_bool("check-updates", always.is_active());
            me.show(Page::Looking);
            look(&me);
        });
        self.fill(&body, &[&self.closing("Cancel"), &go], true);
    }

    fn looking(&self) {
        let body = page("web", "Checking for updates…", "Asking github.com");
        let bar = gtk::ProgressBar::builder()
            .css_classes(["update-bar"])
            .build();
        bar.update_property(&[Property::Label("Checking for updates")]);
        bar.set_pulse_step(0.02);
        bar.add_tick_callback(|b, _| {
            b.pulse();
            glib::ControlFlow::Continue
        });
        body.append(&bar);
        self.fill(&body, &[&self.closing("Cancel")], true);
    }

    fn available(&self, u: &Update, now: Option<u64>) {
        let mut sub = vec![format!("You have {VERSION}")];
        if let Some(day) = u.date.as_deref().and_then(day) {
            sub.push(format!("Released {day}"));
        }
        if let Some(b) = u.download {
            sub.push(size(b));
        }
        let title = format!("Raag {} is ready", u.version);
        let body = page("circle-down", &title, &sub.join(" · "));
        body.append(&self.whats_new(u));
        body.append(&info(
            "shield",
            &format!(
                "Raag checks the download against the release’s checksums before installing. Your library, playlists and settings stay as they are. {}",
                disk(u, now)
            ),
        ));
        let go = pill(Some("fetch"), "Download and Install", true);
        let (me, version, page) = (self.clone(), u.version.clone(), u.page.clone());
        let files = u.file.clone();
        go.connect_clicked(move |_| {
            if let Some(files) = files.clone() {
                install(&me, files, &version, &page);
            }
        });
        self.fill(&body, &[&self.closing("Later"), &go], true);
    }

    /// The first few new things, and a way to all of them.
    fn whats_new(&self, u: &Update) -> gtk::Box {
        let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let new = update::highlights(&u.notes);
        if !new.is_empty() {
            col.append(&heading("What’s new"));
        }
        for text in new {
            let row = gtk::Box::builder().spacing(8).build();
            let i = icon("check", 16);
            i.set_valign(gtk::Align::Start);
            i.add_css_class("update-new");
            row.append(&i);
            row.append(&words(&text, &[]));
            col.append(&row);
        }
        col.append(&notes_link(&u.page));
        col
    }

    fn how_to(&self, kind: Kind, u: &Update, now: Option<u64>) {
        let how = update::how_to(kind, u);
        let title = format!("Raag {} is ready", u.version);
        let sub = format!("You have {VERSION} · {}", how.from);
        let body = page("circle-down", &title, &sub);
        body.append(&words(&how.about, &[]));
        let has_steps = !how.steps.is_empty();
        if has_steps {
            let steps = gtk::Box::new(gtk::Orientation::Vertical, 12);
            for (i, text) in how.steps.iter().enumerate() {
                let row = gtk::Box::builder().spacing(12).build();
                let n = gtk::Label::builder()
                    .label((i + 1).to_string())
                    .valign(gtk::Align::Start)
                    .css_classes(["step-number"])
                    .build();
                if i == 0 {
                    n.add_css_class("now");
                }
                row.append(&n);
                row.append(&words(text, &[]));
                steps.append(&row);
            }
            body.append(&steps);
        }
        if let Some(command) = how.command {
            let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
            let or = if has_steps && kind == Kind::Flatpak {
                "Or in a terminal"
            } else {
                "In a terminal"
            };
            col.append(&label(or, &["update-or"]));
            let line = gtk::Box::builder()
                .spacing(8)
                .css_classes(["update-command"])
                .build();
            let text = words(&command, &["monospace"]);
            text.set_selectable(true);
            // Selectable text would take the focus, and select itself.
            text.set_can_focus(false);
            text.set_hexpand(true);
            text.set_wrap_mode(pango::WrapMode::WordChar);
            let copy = icon_button("copy", 16, "Copy Command", &["flat", "circular"]);
            let c = self.ctx.clone();
            copy.connect_clicked(move |b| {
                b.clipboard().set_text(&command);
                c.ui().toast("Command copied");
            });
            line.append(&text);
            line.append(&copy);
            col.append(&line);
            // A phone has no terminal to speak of. For Flatpak, that is:
            // the other kinds have no other way.
            if kind == Kind::Flatpak {
                super::widgets::wide_only(&col);
            }
            body.append(&col);
        }
        let mut facts = Vec::new();
        if let Some(b) = u.download {
            facts.push(format!("Download: {}.", size(b)));
        }
        facts.push(disk(u, now));
        body.append(&words(&facts.join(" "), &["caption", "dimmed"]));
        let later = self.closing("Later");
        let (page, d) = (u.page.clone(), self.dialog.clone());
        if kind == Kind::System {
            body.append(&notes_link(&page));
            let go = pill(Some("external"), "Open Software", true);
            let c = self.ctx.clone();
            go.connect_clicked(move |_| {
                open_software(&c);
                close(&d);
            });
            self.fill(&body, &[&later, &go], true);
        } else {
            let go = pill(Some("external"), "Open Release Page", true);
            go.connect_clicked(move |_| {
                browse(&page);
                close(&d);
            });
            self.fill(&body, &[&later, &go], true);
        }
    }

    fn updating(&self, version: &str, total: u64, stop: Rc<dyn Fn()>) -> Going {
        let body = page(
            "fetch",
            &format!("Updating to {version}"),
            "You can keep listening while it downloads",
        );
        let bar = gtk::ProgressBar::builder()
            .css_classes(["update-bar"])
            .build();
        bar.update_property(&[Property::Label(&format!("Downloading Raag {version}"))]);
        let far = label("", &["caption", "dimmed", "numeric"]);
        far.set_hexpand(true);
        let left = label("", &["caption", "dimmed", "numeric"]);
        let line = gtk::Box::builder().spacing(8).build();
        line.append(&far);
        line.append(&left);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
        col.append(&bar);
        col.append(&line);
        body.append(&col);
        let list = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .accessible_role(gtk::AccessibleRole::List)
            .build();
        list.update_property(&[Property::Label("Steps")]);
        let steps = [
            (format!("Found Raag {version}"), Some("Checked just now")),
            (
                "Downloading".into(),
                Some("From github.com/taara-apps/raag"),
            ),
            (
                "Checking the download".into(),
                Some("Against the release’s checksums"),
            ),
            ("Installing".into(), None),
            ("Restarting Raag".into(), None),
        ];
        let last = steps.len() - 1;
        let steps = steps
            .iter()
            .enumerate()
            .map(|(i, (title, about))| {
                let s = Step::new(title, *about, i == last);
                list.append(&s.row);
                s
            })
            .collect();
        body.append(&list);
        let cancel = pill(None, "Cancel", false);
        cancel.connect_clicked(move |_| stop());
        self.fill(&body, &[&cancel], false);
        Going {
            bar,
            far,
            left,
            steps,
            cancel,
            total,
            since: Instant::now(),
            at: Cell::new(usize::MAX),
        }
    }

    fn ready(&self, version: &str) {
        let body = page(
            "circle-check",
            &format!("Raag {version} is installed"),
            "Checksums matched · Your library and settings are kept",
        );
        body.append(&words(
            if self.ctx.player.current().is_some() {
                "Restart Raag to start using it. The song that’s playing picks up where it left off."
            } else {
                "Restart Raag to start using it."
            },
            &[],
        ));
        body.append(&info(
            "info",
            "Installed with Flatpak or from your distribution? Those copies update through Software or your package manager instead, and this window shows the steps.",
        ));
        let go = pill(Some("refresh"), "Restart Raag", true);
        let c = self.ctx.clone();
        go.connect_clicked(move |_| c.restart());
        self.fill(&body, &[&self.closing("Restart Later"), &go], true);
    }

    fn current(&self, newest: &str) {
        let body = page(
            "circle-check",
            "Raag is up to date",
            &if newest == VERSION {
                format!("You have {VERSION}, the newest version · Checked just now")
            } else {
                format!("You have {VERSION}, newer than the last release ({newest})")
            },
        );
        let about = words("", &[]);
        let say = |l: &gtk::Label, on: bool| {
            l.set_label(if on {
                "Raag checks once a day while it’s open and tells you when there’s something new."
            } else {
                "Raag only checks when you ask. It can also do it once a day and tell you when there’s something new."
            });
        };
        say(&about, self.ctx.pref_bool("check-updates"));
        body.append(&about);
        let row = automatic_row(&self.ctx);
        row.connect_active_notify(move |r| say(&about, r.is_active()));
        let list = super::common::boxed_list();
        list.append(&row);
        body.append(&list);
        let news = pill(None, "What’s New", false);
        let me = self.clone();
        news.connect_clicked(move |_| {
            close(&me.dialog);
            me.ctx.app.activate_action("whats-new", None);
        });
        let done = pill(None, "Done", true);
        let d = self.dialog.clone();
        done.connect_clicked(move |_| close(&d));
        self.fill(&body, &[&news, &done], true);
    }

    fn failed(&self, f: Failure) {
        let body = page("info", f.title, &format!("You still have {VERSION}"));
        body.append(&words(&f.why, &[]));
        let go = match f.page {
            Some(page) => {
                let go = pill(Some("external"), "Open Release Page", true);
                go.connect_clicked(move |_| browse(&page));
                go
            }
            None => {
                let go = pill(None, "Try Again", true);
                let me = self.clone();
                go.connect_clicked(move |_| {
                    me.show(Page::Looking);
                    look(&me);
                });
                go
            }
        };
        self.fill(&body, &[&self.closing("Close"), &go], true);
    }
}

/// The switch for the daily check, here and in Preferences → Online.
pub fn automatic_row(ctx: &Rc<Ctx>) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder()
        .title("Check for updates automatically")
        .subtitle(
            "Asks github.com for the newest version number. Sends nothing about you or your music",
        )
        .active(ctx.pref_bool("check-updates"))
        .build();
    let c = ctx.clone();
    row.connect_active_notify(move |r| c.set_pref_bool("check-updates", r.is_active()));
    row
}

/// Ask GitHub, then show the answer (unless the dialog was closed).
fn look(d: &Updates) {
    let d = d.clone();
    glib::spawn_future_local(async move {
        let answer = d.ctx.look_for_update().await;
        let now = match &answer {
            Ok(Found::Newer(_)) => {
                let now = gio::spawn_blocking(|| update::installed_now(update::kind())).await;
                now.ok().flatten()
            }
            _ => None,
        };
        d.show(match answer {
            Ok(Found::Newer(u)) => Page::Newer(update::kind(), u, now),
            Ok(Found::Current(newest)) => Page::Current(newest),
            Err(e) => Page::Failed(Failure {
                title: "Couldn’t check for updates",
                why: format!("{}. Check your connection and try again.", sentence(&e)),
                page: None,
            }),
        });
    });
}

/// Fetch, check and install the new Raag off the main loop, showing how
/// it's going.
fn install(d: &Updates, files: InstallFiles, version: &str, page: &str) {
    let stop = Arc::new(Stop::default());
    // Told many times a second; looked at a few.
    let stage = Arc::new(Mutex::new(Stage::Downloading(0)));
    let (s, me) = (stop.clone(), d.clone());
    let cancel = move || {
        // Too late once the installer runs. What was fetched is thrown away
        // as soon as the network lets go of it.
        if s.stop() {
            if let Some(d) = me.dialog.upgrade() {
                d.force_close();
            }
            me.ctx.ui().toast("Update stopped, nothing was changed");
        }
    };
    let going = d.updating(version, files.size, Rc::new(cancel));
    let st = stage.clone();
    let timer = glib::timeout_add_local(Duration::from_millis(200), move || {
        going.set(*st.lock().unwrap());
        glib::ControlFlow::Continue
    });
    let work = glib::user_cache_dir().join("raag").join("update");
    let (v, st, sp) = (version.to_string(), stage.clone(), stop.clone());
    let done = gio::spawn_blocking(move || {
        update::install(&files, &v, &work, &sp, &|s| *st.lock().unwrap() = s)
    });
    let (d, version, page) = (d.clone(), version.to_string(), page.to_string());
    glib::spawn_future_local(async move {
        let done = done.await;
        timer.remove();
        if stop.stopped() {
            return;
        }
        let why = match done {
            Ok(Ok(())) => {
                crate::log::info(&format!("updated to Raag {version}"));
                return d.show(Page::Ready(version));
            }
            Ok(Err(e)) => e,
            Err(_) => "something went wrong".to_string(),
        };
        crate::log::warn(&format!("update to {version} failed: {why}"));
        // The installer was already at work: it may have got part of the way.
        let begun = *stage.lock().unwrap() == Stage::Installing;
        d.show(Page::Failed(Failure {
            title: "Couldn’t update Raag",
            why: if begun {
                format!(
                    "{}. Your library and settings are fine. Try again, or install it yourself from the release page before you close Raag.",
                    sentence(&why)
                )
            } else {
                format!(
                    "{}. Nothing was changed. You can try again, or get it yourself from the release page.",
                    sentence(&why)
                )
            },
            page: Some(page),
        }));
    });
}

/// The Installing page while it lasts.
struct Going {
    bar: gtk::ProgressBar,
    far: gtk::Label,
    left: gtk::Label,
    steps: Vec<Step>,
    cancel: gtk::Button,
    total: u64,
    since: Instant,
    /// The step last shown.
    at: Cell<usize>,
}

impl Going {
    fn set(&self, stage: Stage) {
        let (now, words) = match stage {
            Stage::Downloading(got) => {
                self.bar
                    .set_fraction((got as f64 / self.total.max(1) as f64).min(1.0));
                let left = seconds_left(got, self.total, self.since.elapsed());
                self.left
                    .set_label(&left.map(time_left).unwrap_or_default());
                (1, size_of(got, self.total))
            }
            Stage::Checking => (2, size(self.total)),
            Stage::Installing => (3, size(self.total)),
        };
        self.far.set_label(&words);
        if self.at.replace(now) == now {
            return;
        }
        if now > 1 {
            self.bar.set_fraction(1.0);
            self.left.set_label("");
        }
        self.cancel.set_sensitive(now < 3);
        for (i, s) in self.steps.iter().enumerate() {
            s.set(i.cmp(&now));
        }
        self.bar.announce(
            &self.steps[now].title.label(),
            gtk::AccessibleAnnouncementPriority::Medium,
        );
    }
}

/// One step on the way: a circle on the line, and its name.
struct Step {
    row: gtk::Box,
    dot: gtk::Image,
    line: gtk::Box,
    title: gtk::Label,
}

impl Step {
    fn new(title: &str, about: Option<&str>, last: bool) -> Step {
        let row = gtk::Box::builder()
            .spacing(16)
            .accessible_role(gtk::AccessibleRole::ListItem)
            .css_classes(["update-step"])
            .build();
        let dot = icon("check", 16);
        dot.set_accessible_role(gtk::AccessibleRole::Presentation);
        dot.set_valign(gtk::Align::Start);
        let line = gtk::Box::builder()
            .vexpand(true)
            .halign(gtk::Align::Center)
            .visible(!last)
            .build();
        let track = gtk::Box::new(gtk::Orientation::Vertical, 4);
        track.append(&dot);
        track.append(&line);
        let title = label(title, &["update-step-title"]);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
        col.set_margin_top(2);
        col.append(&title);
        if let Some(about) = about {
            col.append(&label(about, &["caption", "dimmed"]));
        }
        row.append(&track);
        row.append(&col);
        Step {
            row,
            dot,
            line,
            title,
        }
    }

    /// Before, at or after the step being worked on.
    fn set(&self, order: std::cmp::Ordering) {
        let (class, said) = match order {
            std::cmp::Ordering::Less => ("done", "done"),
            std::cmp::Ordering::Equal => ("now", "in progress"),
            std::cmp::Ordering::Greater => ("later", "not started"),
        };
        self.dot.set_css_classes(&["update-dot", class]);
        self.line.set_css_classes(&["update-line", class]);
        self.title.set_css_classes(&["update-step-title", class]);
        if class == "done" {
            set_icon(&self.dot, "check");
        } else {
            self.dot.clear();
        }
        self.row
            .update_property(&[Property::Label(&format!("{}, {said}", self.title.label()))]);
    }
}

/// A page's body: its icon, title and the line under it.
fn page(icon_name: &str, title: &str, sub: &str) -> gtk::Box {
    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(20)
        .css_classes(["update-page"])
        .build();
    let head = gtk::Box::builder().spacing(16).build();
    let tile = icon(icon_name, 24);
    tile.add_css_class("update-tile");
    tile.set_valign(gtk::Align::Center);
    let col = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .valign(gtk::Align::Center)
        .build();
    let t = words(title, &["update-title"]);
    t.set_accessible_role(gtk::AccessibleRole::Heading);
    col.append(&t);
    col.append(&words(sub, &["caption", "dimmed"]));
    head.append(&tile);
    head.append(&col);
    body.append(&head);
    body
}

/// Text that wraps.
fn words(text: &str, classes: &[&str]) -> gtk::Label {
    let l = label(text, classes);
    l.set_ellipsize(pango::EllipsizeMode::None);
    l.set_wrap(true);
    l
}

fn heading(text: &str) -> gtk::Label {
    let l = label(text, &["update-heading"]);
    l.set_accessible_role(gtk::AccessibleRole::Heading);
    l
}

/// A quiet card with something good to know.
fn info(icon_name: &str, text: &str) -> gtk::Box {
    let card = gtk::Box::builder()
        .spacing(12)
        .css_classes(["update-info"])
        .build();
    let i = icon(icon_name, 16);
    i.set_valign(gtk::Align::Start);
    card.append(&i);
    let l = words(text, &["caption"]);
    l.set_hexpand(true);
    card.append(&l);
    card
}

/// To everything new, on the web.
fn notes_link(page: &str) -> gtk::Button {
    let b = gtk::Button::builder()
        .label("Full release notes")
        .halign(gtk::Align::Start)
        .css_classes(["link-btn", "update-link"])
        .tooltip_text("Opens in your browser")
        .build();
    let page = page.to_string();
    b.connect_clicked(move |_| browse(&page));
    b
}

fn close(d: &glib::WeakRef<adw::Dialog>) {
    if let Some(d) = d.upgrade() {
        d.close();
    }
}

fn browse(page: &str) {
    gtk::UriLauncher::new(page).launch(gtk::Window::NONE, gio::Cancellable::NONE, |_| {});
}

/// Raag's page in Software, which has its Update button.
fn open_software(ctx: &Rc<Ctx>) {
    let c = ctx.clone();
    gtk::UriLauncher::new(&format!("appstream:{}", crate::config::APP_ID)).launch(
        Some(&ctx.ui().window),
        gio::Cancellable::NONE,
        move |done| {
            if let Err(e) = done
                && !e.matches(gtk::DialogError::Dismissed)
            {
                crate::log::warn(&format!("can't open Software: {e}"));
                c.ui().toast("Couldn’t open Software");
            }
        },
    );
}

/// What it does to the disk, as a sentence.
fn disk(u: &Update, now: Option<u64>) -> String {
    let line = update::disk_change(now, u.installed, size);
    if line.ends_with('.') {
        line
    } else {
        line + "."
    }
}

/// "18 MB".
fn size(bytes: u64) -> String {
    let text = glib::format_size(bytes).to_string();
    // "18.0 MB" says no more than "18 MB".
    match text.split_once(['.', ',']) {
        Some((whole, rest)) if rest.starts_with('0') => format!("{whole}{}", &rest[1..]),
        _ => text,
    }
}

/// "11.2 of 18 MB", or with both units where they differ.
fn size_of(got: u64, total: u64) -> String {
    let (got, total) = (size(got), size(total));
    let unit = |s: &str| s.rsplit(char::is_whitespace).next().map(str::to_string);
    if unit(&got) == unit(&total)
        && let Some((n, _)) = got.rsplit_once(char::is_whitespace)
    {
        return format!("{n} of {total}");
    }
    format!("{got} of {total}")
}

/// Seconds to go at the speed so far, once that means anything.
fn seconds_left(got: u64, total: u64, spent: Duration) -> Option<u64> {
    let spent = spent.as_secs_f64();
    (spent >= 1.0 && got > 0 && got <= total)
        .then(|| ((total - got) as f64 * spent / got as f64).ceil() as u64)
}

fn time_left(secs: u64) -> String {
    match secs {
        0..=4 => "A few seconds left".into(),
        // In fives: it isn't known any better than that.
        5..=55 => format!("About {} seconds left", secs.div_ceil(5) * 5),
        56..=89 => "About a minute left".into(),
        _ => format!("About {} minutes left", (secs + 30) / 60),
    }
}

/// "20 December 2026" for "2026-12-20", in the system's language.
fn day(iso: &str) -> Option<String> {
    let mut parts = iso.split('-').map(|p| p.parse::<i32>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    let date = glib::DateTime::from_local(y, m, d, 12, 0, 0.0).ok()?;
    date.format("%-e %B %Y").ok().map(|s| s.trim().to_string())
}

/// With a capital, to start a sentence.
fn sentence(text: &str) -> String {
    let text = text.trim_end_matches('.');
    let mut c = text.chars();
    match c.next() {
        Some(first) => first.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_how_far_it_is() {
        let plain = |s: String| s.replace('\u{a0}', " ");
        assert_eq!(plain(size_of(11_200_000, 18_000_000)), "11.2 of 18 MB");
        assert_eq!(plain(size_of(900_000, 18_000_000)), "900 kB of 18 MB");
        assert_eq!(plain(size(10_500_000)), "10.5 MB");
    }

    #[test]
    fn guesses_the_time_left() {
        let s = Duration::from_secs;
        assert_eq!(seconds_left(500, 1000, Duration::from_millis(300)), None);
        assert_eq!(seconds_left(0, 1000, s(5)), None);
        assert_eq!(seconds_left(500, 1000, s(10)), Some(10));
        // More than was promised: no idea.
        assert_eq!(seconds_left(2000, 1000, s(10)), None);
        assert_eq!(time_left(2), "A few seconds left");
        assert_eq!(time_left(8), "About 10 seconds left");
        assert_eq!(time_left(55), "About 55 seconds left");
        assert_eq!(time_left(60), "About a minute left");
        assert_eq!(time_left(150), "About 3 minutes left");
    }

    #[test]
    fn reads_the_release_day() {
        assert_eq!(day("2026-12-20").unwrap(), "20 December 2026");
        assert_eq!(day("soon"), None);
        assert_eq!(day("2026-13-40"), None);
    }

    #[test]
    fn starts_a_sentence() {
        assert_eq!(sentence("no connection."), "No connection");
        assert_eq!(sentence(""), "");
    }
}
