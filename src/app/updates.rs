//! Looking for a newer Raag: when asked, once a day if that was turned on,
//! and starting again after an update.

use super::*;
use crate::update::{self, Found, Kind};

/// Set by Restart Raag, read when the app has closed (see `main`).
static AGAIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether Raag closed only to open again.
pub fn restarting() -> bool {
    AGAIN.load(std::sync::atomic::Ordering::Relaxed)
}

/// When GitHub last answered, and the newest version already mentioned.
const CHECKED: &str = "update.checked";
const TOLD: &str = "update.told";
/// Asked about a second copy of Raag, and told to keep both.
const KEEP_BOTH: &str = "second-copy.keep";
/// The song was playing when Raag closed to open again.
const PLAYING: &str = "session.playing";

impl Ctx {
    /// Ask GitHub for the newest release, off the main loop.
    pub async fn look_for_update(&self) -> Result<Found, String> {
        let answer = gio::spawn_blocking(|| update::check(update::kind())).await;
        let answer = answer.unwrap_or_else(|_| Err("something went wrong".into()));
        match &answer {
            Ok(found) => {
                self.db.set_setting(CHECKED, &now().to_string());
                if let Found::Newer(u) = found {
                    crate::log::info(&format!("Raag {} is out", u.version));
                }
            }
            Err(e) => crate::log::warn(&format!("update check failed: {e}")),
        }
        answer
    }

    /// The daily check, if it was turned on and a day has gone by. Never
    /// while working offline. Only ever says that there's a new version,
    /// once for each.
    pub(crate) fn check_daily(self: &Rc<Self>) {
        let wanted = |c: &Ctx| c.pref_bool("check-updates") && !c.offline();
        if crate::debug::active() || !wanted(self) || update::kind() == Kind::Development {
            return;
        }
        let last = self.db.setting(CHECKED).and_then(|s| s.parse().ok());
        if !update::due(now(), last.unwrap_or(0)) {
            return;
        }
        let c = self.clone();
        glib::spawn_future_local(async move {
            let Ok(Found::Newer(u)) = c.look_for_update().await else {
                return;
            };
            // Turned off in the meantime, or old news.
            if !wanted(&c) || c.db.setting(TOLD).as_ref() == Some(&u.version) {
                return;
            }
            c.db.set_setting(TOLD, &u.version);
            let title = format!("Raag {} is ready", u.version);
            if !c.ui().window.is_active() {
                let n = gio::Notification::new(&title);
                n.set_body(Some("See what’s new and how to get it"));
                n.set_default_action("app.check-updates");
                c.app.send_notification(Some("update"), &n);
            }
            let toast = adw::Toast::builder()
                .title(glib::markup_escape_text(&title))
                .button_label("Show")
                .timeout(10)
                .build();
            let c2 = c.clone();
            toast.connect_button_clicked(move |_| crate::ui::updates::check(&c2));
            c.ui().add_toast(toast);
        });
    }

    /// Raag is here twice, in the home folder and from a package: offer to
    /// remove the one in the home folder, which hides the other. Asks until
    /// it gets an answer, then never again.
    pub(crate) fn offer_one_copy(self: &Rc<Self>) {
        use crate::second_copy;
        if crate::debug::active()
            || crate::host::in_flatpak()
            || update::kind() == Kind::Development
            || self.db.setting(KEEP_BOTH).is_some()
        {
            return;
        }
        let home = glib::home_dir();
        let Some(version) = second_copy::spare(&home, std::path::Path::new("/usr")) else {
            return;
        };
        let alert = adw::AlertDialog::builder()
            .heading("Raag Is Installed Twice")
            .body(format!(
                "Raag {version} in your home folder hides the Raag that was installed for the whole computer, so that one’s updates don’t show. Remove the one in your home folder? Your library, settings and music stay."
            ))
            .build();
        alert.add_responses(&[("keep", "Keep Both"), ("remove", "Remove and Restart")]);
        alert.set_response_appearance("remove", adw::ResponseAppearance::Suggested);
        alert.set_default_response(Some("remove"));
        // Escape isn't an answer: ask again next time.
        alert.set_close_response("later");
        let c = self.clone();
        alert.connect_response(None, move |_, response| match response {
            "keep" => c.db.set_setting(KEEP_BOTH, "1"),
            "remove" => {
                let (c, home) = (c.clone(), home.clone());
                glib::spawn_future_local(async move {
                    let done = gio::spawn_blocking(move || second_copy::remove(&home)).await;
                    match done {
                        Ok(Ok(())) => c.restart(),
                        Ok(Err(e)) => c.ui().toast(&format!("Couldn’t remove it: {e}")),
                        Err(_) => c.ui().toast("Couldn’t remove it"),
                    }
                });
            }
            _ => {}
        });
        alert.present(Some(&self.ui().window));
    }

    /// Close Raag and open it again, with the same song at the same place.
    pub fn restart(&self) {
        if self.player.state() == PlayState::Playing {
            self.db.set_setting(PLAYING, "1");
        }
        AGAIN.store(true, std::sync::atomic::Ordering::Relaxed);
        self.app.quit();
    }

    /// After `restore_session`: go on playing, if Raag only closed to open
    /// again.
    pub(crate) fn resume_after_restart(&self) {
        if self.db.setting(PLAYING).is_some() {
            self.db.delete_setting(PLAYING);
            if self.player.current().is_some() {
                self.player.play();
            }
        }
    }
}
