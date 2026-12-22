//! A small "New" chip on something that came with an update, right where it
//! lives. Using the thing once takes the chip away for good.

use std::cell::RefCell;

use gtk::glib;
use gtk::prelude::*;

use super::common::label;
use crate::app::Ctx;

/// What wears a chip now. Take a name out when it's no longer news.
const NEW: [&str; 1] = [SLEEP];
pub const SLEEP: &str = "sleep-timer";

/// Where it's kept what has been used (names with spaces between).
const USED: &str = "fresh.used";

#[derive(Default)]
pub struct Fresh {
    used: RefCell<Vec<String>>,
    chips: RefCell<Vec<(&'static str, glib::WeakRef<gtk::Widget>)>>,
}

/// What has been used, from what was kept. To someone who has only just met
/// Raag everything is new, so nothing says so.
fn used(kept: Option<&str>, newcomer: bool) -> Vec<String> {
    match kept {
        Some(names) => names.split_whitespace().map(String::from).collect(),
        None if newcomer => NEW.map(String::from).to_vec(),
        None => vec![],
    }
}

impl Fresh {
    pub fn load(db: &crate::library::db::Db, newcomer: bool) -> Fresh {
        let kept = db.setting(USED);
        let used = used(kept.as_deref(), newcomer);
        if kept.is_none() && !crate::debug::active() {
            db.set_settings(&[(USED, &used.join(" "))]);
        }
        Fresh {
            used: RefCell::new(used),
            chips: RefCell::default(),
        }
    }

    pub fn is_new(&self, what: &str) -> bool {
        NEW.contains(&what) && !self.used.borrow().iter().any(|u| u == what)
    }
}

/// `button` with the chip over its top edge, while `what` is new. The
/// button itself says "new" to screen readers (see `spoken`).
pub fn mark(ctx: &Ctx, button: &impl IsA<gtk::Widget>, what: &'static str) -> gtk::Widget {
    if !ctx.fresh.is_new(what) {
        return button.clone().upcast();
    }
    let chip = label("New", &["new-chip"]);
    chip.set_ellipsize(gtk::pango::EllipsizeMode::None);
    chip.set_halign(gtk::Align::Center);
    chip.set_valign(gtk::Align::Start);
    chip.set_can_target(false);
    chip.set_accessible_role(gtk::AccessibleRole::Presentation);
    let over = gtk::Overlay::builder()
        .child(button)
        .valign(gtk::Align::Center)
        .build();
    over.add_overlay(&chip);
    ctx.fresh
        .chips
        .borrow_mut()
        .push((what, chip.upcast::<gtk::Widget>().downgrade()));
    over.upcast()
}

/// `name` as a screen reader should say it.
pub fn spoken(ctx: &Ctx, name: &str, what: &str) -> String {
    if ctx.fresh.is_new(what) {
        format!("{name}, new")
    } else {
        name.to_string()
    }
}

/// `what` was used: no chip for it from now on, anywhere.
pub fn used_now(ctx: &Ctx, what: &str) {
    if !ctx.fresh.is_new(what) {
        return;
    }
    ctx.fresh.used.borrow_mut().push(what.to_string());
    if !crate::debug::active() {
        let names = ctx.fresh.used.borrow().join(" ");
        ctx.db.set_settings(&[(USED, &names)]);
    }
    ctx.fresh.chips.borrow_mut().retain(|(name, chip)| {
        let gone = *name == what;
        if gone && let Some(chip) = chip.upgrade() {
            chip.set_visible(false);
        }
        !gone
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn news_is_for_people_who_were_here_before() {
        assert_eq!(used(None, true), NEW);
        assert!(used(None, false).is_empty());
        // Once kept, that counts, however little has been played.
        assert!(used(Some(""), true).is_empty());
        assert_eq!(used(Some("a sleep-timer"), false), ["a", "sleep-timer"]);
    }
}
