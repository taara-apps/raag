//! Upgrade Audio Quality (Preferences → Tidy Up): songs downloaded from
//! YouTube Music at 128 kbps are replaced with its 256 kbps version, for
//! Premium accounts. See `library::upgrade` for the rules; this is the
//! run: one song at a time, a pause between them, and the Stop button.

use super::*;
use crate::library::upgrade::{self, Candidate};
use crate::online::Upgrade;
use std::time::Duration;

/// How many swaps may fail before the run gives up.
const MAX_FAILED: usize = 3;

impl Ctx {
    /// Where the old files are kept until the user removes them.
    pub fn originals_dir(&self) -> PathBuf {
        glib::user_data_dir().join("raag").join("originals")
    }

    /// Why upgrading can't be done now, if it can't.
    pub fn upgrade_gate(&self) -> Result<(), &'static str> {
        if !self.pref_bool("youtube") {
            Err("Turn on YouTube Music first")
        } else if self.offline() {
            Err("Turn off Work Offline first")
        } else if self.youtube_login().is_none() {
            Err("Sign in to YouTube Music with your Premium account first")
        } else {
            Ok(())
        }
    }

    /// Songs that could be upgraded. Asks nobody: only the library.
    pub fn upgradable(&self) -> Vec<Candidate> {
        let skip = self
            .db
            .upgrade_checked(now() - upgrade::RECHECK_DAYS * 86_400);
        let lib = self.lib.borrow();
        upgrade::candidates(lib.visible(), &skip)
    }

    fn upgrade_cache(&self) -> PathBuf {
        self.paths
            .covers
            .parent()
            .unwrap_or(&self.paths.covers)
            .to_path_buf()
    }

    /// Stop pressed: no more songs, and the one being fetched is dropped.
    pub fn stop_upgrade(&self) {
        self.upgrade_stop.set(true);
        let _ = std::fs::write(self.upgrade_cache().join("upgrade.cancel"), b"");
    }

    /// Upgrade `batch` (the songs the user was shown), one at a time.
    pub fn upgrade_songs(self: &Rc<Self>, batch: Vec<Candidate>) {
        if let Err(why) = self.upgrade_gate() {
            self.ui().toast(why);
            return;
        }
        if batch.is_empty() || !self.start_tool() {
            return;
        }
        // Our own swaps would trigger rescans in the middle of the run.
        self.watcher.replace(None);
        let cache = self.upgrade_cache();
        let temp = cache.join("upgrade-tmp");
        let cancel = cache.join("upgrade.cancel");
        let helper = Ytm::start(&cache, self.youtube_login());
        let ready = helper.is_some() && std::fs::create_dir_all(&temp).is_ok();
        if !ready {
            self.ui().toast("YouTube Music isn’t available");
            self.finish_tool();
            return;
        }
        let helper = helper.expect("checked");
        for f in std::fs::read_dir(&temp).into_iter().flatten().flatten() {
            let _ = std::fs::remove_file(f.path());
        }
        let _ = std::fs::remove_file(&cancel);
        upgrade::clear_leftovers(batch.iter().map(|c| c.path.clone()));
        self.upgrade_stop.set(false);
        self.upgrading.set(true);

        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let total = batch.len();
            let originals = ctx.originals_dir();
            let (mut upgraded, mut nothing, mut failed, mut misses) = (0, 0, 0, 0);
            let mut ended: Option<String> = None;
            for (i, c) in batch.iter().enumerate() {
                if ctx.upgrade_stop.get() {
                    break;
                }
                let weak = Rc::downgrade(&ctx);
                let stop: Rc<dyn Fn()> = Rc::new(move || {
                    if let Some(ctx) = weak.upgrade() {
                        ctx.stop_upgrade();
                    }
                });
                let text = if total > 1 {
                    format!("Upgrading {} of {total} · {}", i + 1, c.title)
                } else {
                    format!("Upgrading “{}”", c.title)
                };
                ctx.ui()
                    .set_upgrade(Some((text, i as f64 / total as f64)), Some(stop.clone()));
                let asked = helper
                    .upgrade(&c.video_id, &temp, c.duration_ms as f64 / 1000.0, &cancel)
                    .await;
                match asked {
                    Ok(Upgrade::Cancelled) => break,
                    Ok(Upgrade::NothingBetter | Upgrade::OtherLength) => {
                        crate::log::info(&format!("“{}”: nothing better on YouTube", c.title));
                        ctx.db.note_upgrade_check(&c.video_id, now());
                        nothing += 1;
                        misses += 1;
                        if upgrade::account_lacks_it(upgraded, misses) {
                            ended = Some(
                                "YouTube offered no 256 kbps for these songs. Is the signed-in account on Premium?"
                                    .into(),
                            );
                            break;
                        }
                    }
                    Ok(Upgrade::Better(file)) => {
                        misses = 0;
                        let (song, kept, file2) = (c.clone(), originals.clone(), file.clone());
                        let swapped = gio::spawn_blocking(move || {
                            let r = upgrade::swap(&song, &file2, &kept);
                            let _ = std::fs::remove_file(&file2);
                            r
                        })
                        .await
                        .unwrap_or_else(|_| Err("the swap stopped unexpectedly".into()));
                        match swapped {
                            Ok(_) => {
                                crate::log::info(&format!("upgraded “{}” to 256 kbps", c.title));
                                upgraded += 1;
                            }
                            Err(e) => {
                                crate::log::warn(&format!("couldn’t upgrade “{}”: {e}", c.title));
                                failed += 1;
                                if failed >= MAX_FAILED {
                                    ended =
                                        Some(format!("Stopped after {MAX_FAILED} failures ({e})"));
                                    break;
                                }
                            }
                        }
                    }
                    // A refusal, a login that no longer works, a block: never
                    // push on and ask YouTube again.
                    Err(e) => {
                        crate::log::warn(&format!("upgrading “{}” stopped: {e}", c.title));
                        ended = Some(format!("YouTube stopped the upgrade: {e}"));
                        break;
                    }
                }
                // Easy on YouTube: a few seconds between songs, a longer
                // rest after each batch, and ready to stop all the while.
                if i + 1 < total {
                    if (i + 1) % upgrade::BATCH == 0 {
                        let next = (total - i - 1).min(upgrade::BATCH);
                        for left in (1..=upgrade::REST_SECS).rev() {
                            if ctx.upgrade_stop.get() {
                                break;
                            }
                            let text = format!(
                                "Resting before the next {next} · {}:{:02}",
                                left / 60,
                                left % 60
                            );
                            ctx.ui().set_upgrade(
                                Some((text, (i + 1) as f64 / total as f64)),
                                Some(stop.clone()),
                            );
                            glib::timeout_future(Duration::from_secs(1)).await;
                        }
                    } else {
                        let wait = upgrade::pause_ms(glib::random_double());
                        for _ in 0..wait / 250 {
                            if ctx.upgrade_stop.get() {
                                break;
                            }
                            glib::timeout_future(Duration::from_millis(250)).await;
                        }
                    }
                }
            }
            let stopped = ctx.upgrade_stop.get();
            ctx.ui().set_upgrade(None, None);
            let _ = std::fs::remove_file(&cancel);
            if let Ok(left) = std::fs::read_dir(&temp) {
                for f in left.flatten() {
                    let _ = std::fs::remove_file(f.path());
                }
            }
            upgrade::clear_leftovers(batch.iter().map(|c| c.path.clone()));
            drop(helper);
            ctx.finish_tool();
            let mut msg = match upgraded {
                0 => "No songs upgraded".to_string(),
                n => format!(
                    "{} upgraded to 256 kbps",
                    crate::ui::widgets::plural(n, "song")
                ),
            };
            if nothing > 0 {
                msg.push_str(&format!(" · {nothing} had nothing better"));
            }
            if failed > 0 {
                msg.push_str(&format!(" · {failed} couldn’t be swapped"));
            }
            if stopped {
                msg.push_str(" · stopped");
            }
            if let Some(why) = ended {
                msg = format!("{msg} · {why}");
            }
            ctx.ui().toast(&msg);
        });
    }

    /// The end of a tool run that touched files: watch and read again.
    fn finish_tool(self: &Rc<Self>) {
        self.upgrading.set(false);
        self.end_tool();
        if self.pref_bool("watch") {
            self.start_watching();
        }
        self.reload_library();
        self.scan();
    }

    /// How many old files are kept, and their size in bytes.
    pub fn kept_originals(&self) -> (usize, u64) {
        let kept = upgrade::kept(&self.originals_dir());
        (kept.len(), kept.iter().map(|k| k.bytes).sum())
    }

    /// Put the kept old files back in place of their upgraded songs.
    pub fn restore_originals(self: &Rc<Self>, done: impl Fn() + 'static) {
        if !self.start_tool() {
            return;
        }
        self.watcher.replace(None);
        self.ui()
            .set_task(Some(("Putting originals back…".into(), 0.0)));
        let songs: Vec<(PathBuf, String, u64)> = self
            .lib
            .borrow()
            .visible()
            .filter_map(|t| Some((t.path.clone(), t.video_id()?.to_string(), t.duration_ms)))
            .collect();
        let dir = self.originals_dir();
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let n = gio::spawn_blocking(move || upgrade::restore(&dir, &songs))
                .await
                .unwrap_or(0);
            ctx.finish_tool();
            done();
            ctx.ui().toast(&match n {
                0 => "No originals could be put back".to_string(),
                n => format!("Put back {}", crate::ui::widgets::plural(n, "original")),
            });
        });
    }

    /// Delete the kept old files for good; says how much room that freed.
    pub fn remove_originals(self: &Rc<Self>, done: impl Fn() + 'static) {
        let dir = self.originals_dir();
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let freed = gio::spawn_blocking(move || upgrade::remove_kept(&dir))
                .await
                .unwrap_or(0);
            done();
            ctx.ui().toast(&format!(
                "Removed originals · {} freed",
                glib::format_size(freed)
            ));
        });
    }
}
