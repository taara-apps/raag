//! Scanning, watching and reloading the library, and music sitting in ~/Downloads.

use super::*;

impl Ctx {
    // ---------- library ----------

    pub fn scan(self: &Rc<Self>) {
        if self.scanning.replace(true) {
            self.rescan_queued.set(true);
            return;
        }
        self.ui().set_scanning(Some(0.0));
        let rx = scanner::spawn(
            self.paths.db.clone(),
            self.roots.borrow().clone(),
            self.paths.covers.clone(),
        );
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let mut last_reload = 0;
            let mut manual_toast = false;
            while let Ok(ev) = rx.recv().await {
                match ev {
                    ScanEvent::Progress { done, total } => {
                        ctx.ui()
                            .set_scanning(Some(done as f64 / total.max(1) as f64));
                    }
                    ScanEvent::Batch => {
                        // First run: show songs as they arrive. Otherwise wait
                        // for the end, so downloads don't trigger rebuild storms.
                        if ctx.lib.borrow().tracks.is_empty() && now() - last_reload >= 2 {
                            last_reload = now();
                            ctx.reload_library();
                        }
                    }
                    ScanEvent::Done(summary) => {
                        crate::debug::mark("scan done");
                        ctx.ui().clear_problem();
                        let changed =
                            !summary.added.is_empty() || summary.updated > 0 || summary.removed > 0;
                        if changed {
                            ctx.lyrics_changed();
                        }
                        if changed || last_reload > 0 {
                            ctx.reload_library();
                        }
                        if !summary.added.is_empty() {
                            ctx.announce_new(summary.added);
                        } else {
                            manual_toast = true;
                        }
                        // Something was mid-download; look again shortly.
                        if summary.pending > 0 {
                            let c = ctx.clone();
                            glib::timeout_add_seconds_local_once(4, move || c.scan());
                        }
                        break;
                    }
                    ScanEvent::Failed(e) => {
                        ctx.ui()
                            .show_problem(&format!("Couldn’t read your music folder: {e}"));
                        break;
                    }
                }
            }
            ctx.scanning.set(false);
            ctx.ui().set_scanning(None);
            if manual_toast && ctx.rescan_requested.take() {
                let n = ctx.lib.borrow().visible().count();
                ctx.ui()
                    .toast(&format!("Library is up to date · {n} songs"));
            }
            if ctx.rescan_queued.replace(false) {
                ctx.scan();
            }
        });
    }

    pub fn rescan(self: &Rc<Self>) {
        self.rescan_requested.set(true);
        self.scan();
    }

    pub(crate) fn announce_new(self: &Rc<Self>, added: Vec<i64>) {
        if self.library_was_empty.replace(false) {
            let n = self.lib.borrow().visible().count();
            self.ui()
                .toast(&format!("Found {n} songs. Welcome to Raag"));
            return;
        }
        let (title, ids) = {
            let lib = self.lib.borrow();
            let ids: Vec<i64> = added
                .into_iter()
                .filter(|id| lib.get(*id).is_some_and(|t| t.duplicate_of.is_none()))
                .collect();
            let title = match ids.as_slice() {
                [] => return,
                [one] => {
                    let t = lib.get(*one).unwrap();
                    format!("New: {} · {}", t.title, t.artist_line())
                }
                many => format!("{} new songs downloaded", many.len()),
            };
            (title, ids)
        };
        let toast = adw::Toast::builder()
            .title(glib::markup_escape_text(&title))
            .button_label("Play")
            .timeout(8)
            .build();
        let ctx = self.clone();
        toast.connect_button_clicked(move |_| ctx.play_ids(ids.clone(), 0, "New downloads"));
        self.ui().add_toast(toast);
    }

    pub fn reload_library(self: &Rc<Self>) {
        let rows = crate::debug::timed("load tracks", || self.db.load_tracks().unwrap_or_default());
        let mut lib = crate::debug::timed("build library", || Library::build(rows));
        lib.online = std::mem::take(&mut self.lib.borrow_mut().online);
        *self.lib.borrow_mut() = lib;
        self.rebuild_mixes();
        self.refresh_library_views();
        // New downloads turn "Download" buttons into "In library".
        self.emit_dl();
    }

    pub(crate) fn rebuild_mixes(&self) {
        let mixes = crate::debug::timed("mixes", || self.with_brain(|b| b.mixes()));
        *self.mixes.borrow_mut() = mixes;
    }

    pub fn refresh_library_views(self: &Rc<Self>) {
        self.ui().refresh_library(self);
    }

    /// Watching means one inotify watch per folder; setting those up took
    /// a fifth of a second on the main thread, so it happens on a worker.
    pub(crate) fn start_watching(self: &Rc<Self>) {
        let generation = self.watch_gen.get() + 1;
        self.watch_gen.set(generation);
        let roots = self.roots.borrow().clone();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(watcher::watch(&roots).map_err(|e| e.to_string()));
        });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(result) = rx.recv().await else { return };
            let Some(c) = weak.upgrade() else { return };
            if c.watch_gen.get() != generation {
                return;
            }
            let events = match result {
                Ok((w, events)) => {
                    c.watcher.replace(Some(w));
                    events
                }
                Err(e) => return eprintln!("raag: cannot watch music folders: {e}"),
            };
            drop(c);
            while events.recv().await.is_ok() {
                // Let a burst of file events settle before rescanning.
                glib::timeout_future(Duration::from_millis(2500)).await;
                while events.try_recv().is_ok() {}
                let Some(c) = weak.upgrade() else { break };
                c.scan();
            }
        });
    }

    /// Replace the music folder.
    pub fn set_root(self: &Rc<Self>, dir: PathBuf) {
        *self.roots.borrow_mut() = vec![dir.clone()];
        if let Some(s) = dir.to_str() {
            self.prefs.set_strv("library-folders", &[s]);
        }
        if self.pref_bool("watch") {
            self.start_watching();
        }
        self.scan();
    }

    // ---------- ~/Downloads ----------

    pub fn check_downloads(&self) {
        let Some(dir) = import::downloads_dir() else {
            return;
        };
        if self.music_root().starts_with(&dir) || dir.starts_with(self.music_root()) {
            return;
        }
        let found = import::find(&dir);
        let dismissed = self
            .db
            .setting("downloads.dismissed")
            .and_then(|s| s.parse::<usize>().ok());
        let show = !found.files.is_empty() && dismissed != Some(found.files.len());
        *self.downloads.borrow_mut() = show.then_some(found);
    }

    pub fn dismiss_downloads(self: &Rc<Self>) {
        if let Some(f) = self.downloads.borrow_mut().take() {
            self.db
                .set_setting("downloads.dismissed", &f.files.len().to_string());
        }
        self.ui().home.refresh(self);
        self.ui()
            .toast("Hidden until new files show up in ~/Downloads");
    }

    pub fn import_downloads(self: &Rc<Self>) {
        let Some(files) = self.downloads.borrow().as_ref().map(|f| f.files.clone()) else {
            return;
        };
        self.importing.set(true);
        self.ui().home.refresh(self);
        let root = self.music_root();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(import::import(&files, &root));
        });
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let Ok((moved, errors)) = rx.recv().await else {
                return;
            };
            ctx.importing.set(false);
            ctx.downloads.replace(None);
            ctx.check_downloads();
            ctx.ui().home.refresh(&ctx);
            ctx.scan();
            let mut msg = format!(
                "{moved} song{} added to your library",
                if moved == 1 { "" } else { "s" }
            );
            if let Some(e) = errors.first() {
                msg = format!("{msg} · {e}");
            }
            ctx.ui().toast(&msg);
        });
    }
}
