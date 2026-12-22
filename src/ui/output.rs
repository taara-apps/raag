//! "Audio Output": choose where Raag plays, plus its channels (stereo or
//! mono, balance, live L/R meters) and volume. Opens from the sidebar's
//! "Playing on" button and the bar's speaker button.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use super::common::label;
use super::icons::icon;
use super::widgets::{eq, set_eq_running};
use crate::app::Ctx;
use crate::audio::{self, Output};

/// The open panel, so live levels and volume changes can reach it.
pub struct Panel {
    left: gtk::LevelBar,
    right: gtk::LevelBar,
    volume: gtk::Scale,
    percent: gtk::Label,
}

impl Panel {
    pub fn set_levels(&self, l: f32, r: f32) {
        self.left.set_value(l as f64);
        self.right.set_value(r as f64);
    }

    pub fn show_volume(&self, v: f64) {
        if (self.volume.value() - v).abs() > 0.005 {
            self.volume.set_value(v);
        }
        self.percent.set_label(&format!("{:.0}%", v * 100.0));
    }
}

/// Open the panel under `anchor`; it's built fresh each time (the device
/// list changes) and torn down on close.
pub fn show(ctx: &Rc<Ctx>, anchor: &impl IsA<gtk::Widget>) -> gtk::Popover {
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(16)
        .width_request(500)
        .css_classes(["output-panel"])
        .build();

    let head = gtk::Box::builder().spacing(12).build();
    let titles = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(0)
        .hexpand(true)
        .build();
    titles.append(&label("Audio Output", &["output-title"]));
    titles.append(&label("Choose where Raag plays", &["dim-label"]));
    head.append(&titles);
    if settings_available() {
        let settings = gtk::Button::builder()
            .label("Sound Settings")
            .valign(gtk::Align::Start)
            .css_classes(["text-button", "output-settings"])
            .build();
        let c = ctx.clone();
        settings.connect_clicked(move |_| open_sound_settings(&c));
        head.append(&settings);
    }
    root.append(&head);

    let cards = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(2)
        .max_children_per_line(3)
        .column_spacing(8)
        .row_spacing(8)
        .css_classes(["output-cards"])
        .build();
    let looking = gtk::Box::builder()
        .spacing(8)
        .halign(gtk::Align::Center)
        .margin_top(24)
        .margin_bottom(24)
        .build();
    looking.append(&adw::Spinner::new());
    looking.append(&label("Looking for outputs…", &["dim-label"]));
    cards.append(&looking);
    root.append(&cards);

    // Channels: stereo/mono, meters, balance, volume.
    let channels = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .css_classes(["channels-card"])
        .build();
    let chead = gtk::Box::builder().spacing(8).build();
    let ctitle = label("Channels", &["channels-title"]);
    ctitle.set_hexpand(true);
    chead.append(&ctitle);
    let modes = adw::ToggleGroup::builder()
        .css_classes(["round"])
        .valign(gtk::Align::Center)
        .build();
    for (name, text) in [("stereo", "Stereo"), ("mono", "Mono")] {
        modes.add(adw::Toggle::builder().name(name).label(text).build());
    }
    let mono = ctx.pref_bool("audio.mono");
    modes.set_active_name(Some(if mono { "mono" } else { "stereo" }));
    let c = ctx.clone();
    modes.connect_active_name_notify(move |m| {
        c.set_mono(m.active_name().as_deref() == Some("mono"));
    });
    chead.append(&modes);
    channels.append(&chead);

    let meters = gtk::Box::builder()
        .spacing(24)
        .halign(gtk::Align::Center)
        .build();
    let meter = |name: &str| {
        let col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .build();
        let bar = gtk::LevelBar::builder()
            .orientation(gtk::Orientation::Vertical)
            .inverted(true)
            .min_value(0.0)
            .max_value(1.0)
            .height_request(96)
            .width_request(22)
            .css_classes(["meter"])
            .build();
        // No colour zones: one calm fill.
        for name in ["low", "high", "full"] {
            bar.remove_offset_value(Some(name));
        }
        col.append(&bar);
        col.append(&label(name, &["dim-label", "caption-12", "meter-label"]));
        (col, bar)
    };
    let (lcol, left) = meter("L");
    let (rcol, right) = meter("R");
    meters.append(&lcol);
    meters.append(&rcol);
    channels.append(&meters);

    let row = |title: &str| {
        let b = gtk::Box::builder().spacing(12).build();
        let l = label(title, &["channels-row"]);
        l.set_width_chars(8);
        b.append(&l);
        b
    };
    let bal_row = row("Balance");
    bal_row.append(&label("L", &["dim-label", "caption-12"]));
    let balance = gtk::Scale::with_range(gtk::Orientation::Horizontal, -1.0, 1.0, 0.05);
    balance.set_hexpand(true);
    balance.set_value(ctx.prefs.double("audio-balance"));
    balance.add_css_class("balance");
    balance.update_property(&[gtk::accessible::Property::Label("Balance")]);
    let c = ctx.clone();
    balance.connect_value_changed(move |s| {
        // Snap to the middle so "centred" is easy to hit.
        let v = if s.value().abs() < 0.06 {
            0.0
        } else {
            s.value()
        };
        c.set_balance(v);
    });
    bal_row.append(&balance);
    bal_row.append(&label("R", &["dim-label", "caption-12"]));
    channels.append(&bal_row);

    let vol_row = row("Volume");
    let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.01);
    volume.set_hexpand(true);
    volume.set_value(ctx.player.volume());
    volume.update_property(&[gtk::accessible::Property::Label("Volume")]);
    let percent = label(
        &format!("{:.0}%", ctx.player.volume() * 100.0),
        &["dim-label", "numeric"],
    );
    percent.set_width_chars(4);
    percent.set_xalign(1.0);
    let (c, p) = (ctx.clone(), percent.clone());
    volume.connect_value_changed(move |s| {
        c.set_volume(s.value());
        p.set_label(&format!("{:.0}%", s.value() * 100.0));
    });
    vol_row.append(&volume);
    vol_row.append(&percent);
    channels.append(&vol_row);
    root.append(&channels);

    let pop = gtk::Popover::builder()
        .child(&root)
        .position(gtk::PositionType::Top)
        .has_arrow(false)
        .css_classes(["output-popover"])
        .build();
    pop.set_parent(anchor);
    let panel = Rc::new(Panel {
        left,
        right,
        volume,
        percent,
    });
    ctx.output_panel.replace(Some(panel));
    ctx.player.set_meter(true);
    let c = ctx.clone();
    pop.connect_closed(move |p| {
        c.player.set_meter(false);
        c.output_panel.replace(None);
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    pop.popup();
    fill(ctx, &cards);
    pop
}

/// List the outputs off the main thread (PipeWire and BlueZ), then show them.
/// GNOME Settings, by its D-Bus name (it starts on demand): works from
/// inside the Flatpak with permission to talk to it alone.
const SETTINGS: &str = "org.gnome.Settings";

/// Whether GNOME Settings is there to open.
fn settings_available() -> bool {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return false;
    };
    bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "ListActivatableNames",
        None,
        Some(glib::VariantTy::new("(as)").expect("valid type")),
        gio::DBusCallFlags::NONE,
        1000,
        gio::Cancellable::NONE,
    )
    .ok()
    .and_then(|r| r.get::<(Vec<String>,)>())
    .is_some_and(|(names,)| names.iter().any(|n| n == SETTINGS))
}

/// Settings → Sound.
fn open_sound_settings(ctx: &Rc<Ctx>) {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return;
    };
    // launch-panel takes the panel's name and its arguments: ("sound", []).
    let panel = ("sound", Vec::<glib::Variant>::new()).to_variant();
    let args = (
        "launch-panel",
        vec![panel],
        glib::VariantDict::new(None).end(),
    )
        .to_variant();
    let c = ctx.clone();
    bus.call(
        Some(SETTINGS),
        "/org/gnome/Settings",
        "org.freedesktop.Application",
        "ActivateAction",
        Some(&args),
        None,
        gio::DBusCallFlags::NONE,
        5000,
        gio::Cancellable::NONE,
        move |r| {
            if let Err(e) = r {
                crate::log::warn(&format!("cannot open Sound settings: {e}"));
                c.ui().toast("Couldn’t open Sound settings");
            }
        },
    );
}

fn fill(ctx: &Rc<Ctx>, cards: &gtk::FlowBox) {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = tx.send_blocking(audio::outputs());
    });
    let (c, cards) = (ctx.clone(), cards.downgrade());
    glib::spawn_future_local(async move {
        let Ok(outputs) = rx.recv().await else { return };
        let Some(cards) = cards.upgrade() else { return };
        c.note_outputs(&outputs);
        show_cards(&c, &cards, outputs);
    });
}

fn show_cards(ctx: &Rc<Ctx>, cards: &gtk::FlowBox, outputs: Vec<Output>) {
    cards.remove_all();
    if outputs.is_empty() {
        cards.append(&label("No outputs found", &["dim-label"]));
        return;
    }
    let current = ctx.current_output(&outputs);
    let playing = ctx.player.state() == crate::player::PlayState::Playing;
    let shared = Rc::new(RefCell::new(outputs.clone()));
    for (i, o) in outputs.iter().enumerate() {
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .margin_start(16)
            .margin_end(12)
            .margin_top(16)
            .margin_bottom(16)
            .build();
        let disc = gtk::Box::builder()
            .css_classes(["output-icon"])
            .halign(gtk::Align::Start)
            .hexpand(false)
            .width_request(52)
            .height_request(52)
            .margin_bottom(8)
            .build();
        let i_ = icon(o.kind.icon(), 20);
        i_.set_hexpand(true);
        i_.set_halign(gtk::Align::Center);
        disc.append(&i_);
        body.append(&disc);
        let name = label(&o.name, &["output-name"]);
        name.set_max_width_chars(1);
        body.append(&name);
        let detail = label(&o.detail, &["dim-label", "caption-13"]);
        detail.set_max_width_chars(1);
        body.append(&detail);
        let over = gtk::Overlay::new();
        over.set_child(Some(&body));
        let is_current = Some(i) == current;
        if is_current {
            let bars = eq();
            bars.add_css_class("accent-eq");
            bars.set_halign(gtk::Align::End);
            bars.set_valign(gtk::Align::Start);
            bars.set_margin_top(16);
            bars.set_margin_end(16);
            set_eq_running(&bars, playing);
            over.add_overlay(&bars);
        }
        let card = gtk::Button::builder()
            .child(&over)
            .css_classes(["output-card", "flat"])
            .tooltip_text(&o.name)
            .build();
        if is_current {
            card.add_css_class("current");
        }
        if o.connect.is_some() {
            card.add_css_class("offline");
        }
        let (c, list, cards_w) = (ctx.clone(), shared.clone(), cards.downgrade());
        card.connect_clicked(move |_| {
            let Some(o) = list.borrow().get(i).cloned() else {
                return;
            };
            let Some(cards) = cards_w.upgrade() else {
                return;
            };
            match o.connect {
                Some(path) => connect_then_play(&c, &cards, path, o.name),
                None => {
                    c.set_output(&o);
                    let outs = list.borrow().clone();
                    show_cards(&c, &cards, outs);
                }
            }
        });
        cards.append(&card);
    }
}

/// Wake a paired Bluetooth device, then play there once it shows up.
fn connect_then_play(ctx: &Rc<Ctx>, cards: &gtk::FlowBox, path: String, name: String) {
    cards.remove_all();
    let waiting = gtk::Box::builder()
        .spacing(8)
        .halign(gtk::Align::Center)
        .margin_top(24)
        .margin_bottom(24)
        .build();
    waiting.append(&adw::Spinner::new());
    waiting.append(&label(&format!("Connecting to {name}…"), &["dim-label"]));
    cards.append(&waiting);
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let result = audio::connect(&path);
        // The new output takes a moment to appear in PipeWire.
        let mut found = audio::outputs();
        for _ in 0..8 {
            if found.iter().any(|o| o.name == name && o.connect.is_none()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(600));
            found = audio::outputs();
        }
        let _ = tx.send_blocking((result, found, name));
    });
    let (c, cards) = (ctx.clone(), cards.downgrade());
    glib::spawn_future_local(async move {
        let Ok((result, outputs, name)) = rx.recv().await else {
            return;
        };
        let Some(cards) = cards.upgrade() else { return };
        match (
            result,
            outputs
                .iter()
                .find(|o| o.name == name && o.connect.is_none()),
        ) {
            (Ok(()), Some(o)) => c.set_output(o),
            (Err(e), _) => c.ui().toast(&format!("Couldn’t connect to {name}: {e}")),
            _ => c
                .ui()
                .toast(&format!("{name} connected, but isn’t ready to play yet")),
        }
        c.note_outputs(&outputs);
        show_cards(&c, &cards, outputs);
    });
}
