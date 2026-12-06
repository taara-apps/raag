//! Saving the details people edit in the TagEditor into the songs' files,
//! with Undo, then reading the files again so the library shows them.

use std::path::PathBuf;

use super::*;
use crate::library::tags::{self, Changes, Undo};

impl Ctx {
    /// Write `changes` into the files at `paths` (off the main loop), then
    /// re-read them. A toast says how it went and offers Undo.
    pub fn save_details(self: &Rc<Self>, paths: Vec<PathBuf>, changes: Changes) {
        if paths.is_empty() || changes.is_empty() {
            return;
        }
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let written = gio::spawn_blocking(move || {
                let mut done: Vec<(PathBuf, Undo)> = Vec::new();
                let mut failed: Vec<String> = Vec::new();
                for path in paths {
                    match tags::apply(&path, &changes) {
                        Ok(undo) => done.push((path, undo)),
                        Err(e) => {
                            crate::log::warn(&format!(
                                "cannot save details for {}: {e}",
                                path.display()
                            ));
                            failed.push(e);
                        }
                    }
                }
                (done, failed)
            })
            .await;
            let Ok((done, failed)) = written else { return };
            ctx.reread_files(done.iter().map(|(p, _)| p.clone()).collect());

            let n = done.len();
            let title = match (n, failed.first()) {
                (0, Some(e)) => format!("Couldn’t save details: {}", lower_first(e)),
                (_, Some(_)) => format!(
                    "Details saved for {n} of {} songs; the others can’t be changed",
                    n + failed.len()
                ),
                (1, None) => "Details saved".to_string(),
                _ => format!("Details saved for {n} songs"),
            };
            if done.is_empty() {
                ctx.ui().toast(&title);
                return;
            }
            let toast = adw::Toast::builder()
                .title(glib::markup_escape_text(&title))
                .button_label("Undo")
                .timeout(5)
                .build();
            let c = ctx.clone();
            let done = RefCell::new(Some(done));
            toast.connect_button_clicked(move |_| {
                if let Some(done) = done.take() {
                    c.undo_details(done);
                }
            });
            ctx.ui().add_toast(toast);
        });
    }

    /// Write the old values back.
    fn undo_details(self: &Rc<Self>, done: Vec<(PathBuf, Undo)>) {
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let back = gio::spawn_blocking(move || {
                let mut paths = Vec::new();
                for (path, undo) in done {
                    match tags::restore(&path, &undo) {
                        Ok(()) => paths.push(path),
                        Err(e) => crate::log::warn(&format!(
                            "cannot put details back for {}: {e}",
                            path.display()
                        )),
                    }
                }
                paths
            })
            .await;
            if let Ok(paths) = back {
                ctx.reread_files(paths);
            }
        });
    }

    /// Read these files into the library again now, then show the change
    /// everywhere (the playing song's bar too).
    pub(crate) fn reread_files(self: &Rc<Self>, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let db = self.paths.db.clone();
        let covers = self.paths.covers.clone();
        let roots = self.roots.borrow().clone();
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let read = gio::spawn_blocking(move || {
                scanner::reread(&db, &roots, &covers, &paths).map_err(|e| e.to_string())
            })
            .await;
            if let Ok(Err(e)) = read {
                crate::log::warn(&format!("cannot read edited songs: {e}"));
            }
            ctx.reload_library_then(|c| c.refresh_playing());
        });
    }

    /// The playing song's details changed (not the song): show them again
    /// without the rest of what a new song brings.
    pub(crate) fn refresh_playing(self: &Rc<Self>) {
        let track = self
            .player
            .current()
            .and_then(|id| self.lib.borrow().get(id).cloned());
        let Some(t) = track else { return };
        self.vibe.set_palette(t.palette);
        self.apply_accent(t.palette);
        let rx = self.covers.now_playing(&t);
        let (ctx, id) = (self.clone(), t.id);
        glib::spawn_future_local(async move {
            if let Ok((full, blur)) = rx.recv().await
                && ctx.player.current() == Some(id)
            {
                ctx.vibe.set_cover(full, blur);
            }
        });
        self.ui().set_track(self, Some(&t));
        self.emit_now();
        mpris::set_track(self, Some(&t));
    }
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().chain(c).collect(),
        None => String::new(),
    }
}
