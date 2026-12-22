//! Scanning, watching and reloading the library, and music sitting in ~/Downloads.

use super::*;

/// Between songs while listening, at least this long.
const PAUSE: std::time::Duration = std::time::Duration::from_millis(250);

/// What listening found, either way.
enum Heard {
    Sound(crate::library::Sound),
    Tone(crate::library::tone::Tone),
}

/// Whether Listening Detail asks for the detailed way.
pub(crate) fn detailed_listening(prefs: &crate::prefs::Prefs) -> bool {
    prefs.string("sound-detail") == "Detailed"
}

impl Ctx {
    // ---------- library ----------

    pub fn scan(self: &Rc<Self>) {
        // No folders yet: the first-run page asks for one.
        self.ui().show_welcome(self);
        if self.roots.borrow().is_empty() {
            return;
        }
        if self.scanning.replace(true) {
            self.rescan_queued.set(true);
            return;
        }
        // Once: files first read before Raag knew to look for the YouTube
        // link in downloads are read again (plays and playlists stay).
        if self.db.setting("index.links").is_none() {
            self.db.forget_index();
            self.db.set_setting("index.links", "1");
        }
        self.ui().set_scanning(self, Some(0.0));
        // Nothing yet: let the pages say they're looking.
        if self.lib.borrow().tracks.is_empty() {
            self.refresh_library_views();
        }
        let started = std::time::Instant::now();
        let rx = scanner::spawn(
            self.paths.db.clone(),
            self.roots.borrow().clone(),
            self.paths.covers.clone(),
        );
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let mut last_reload = 0;
            let mut manual_toast = false;
            let mut reloading = false;
            while let Ok(ev) = rx.recv().await {
                match ev {
                    ScanEvent::Progress { done, total } => {
                        ctx.ui()
                            .set_scanning(&ctx, Some(done as f64 / total.max(1) as f64));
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
                        crate::log::info(&scan_line(
                            [
                                summary.added.len(),
                                summary.updated,
                                summary.removed,
                                summary.pending,
                            ],
                            started.elapsed().as_secs_f64(),
                        ));
                        ctx.ui().clear_problem();
                        let changed =
                            !summary.added.is_empty() || summary.updated > 0 || summary.removed > 0;
                        if changed {
                            ctx.lyrics_changed();
                        }
                        let added = summary.added;
                        if added.is_empty() {
                            manual_toast = true;
                        }
                        if changed || last_reload > 0 {
                            reloading = true;
                            // New songs are announced once they're in.
                            ctx.reload_library_then(move |c| {
                                if !added.is_empty() {
                                    c.announce_new(added);
                                }
                                c.ui().folders_changed(c);
                            });
                        }
                        if changed {
                            ctx.listen_to_songs();
                        }
                        ctx.ui().folders_changed(&ctx);
                        // Something was mid-download; look again shortly.
                        if summary.pending > 0 {
                            let c = ctx.clone();
                            glib::timeout_add_seconds_local_once(4, move || c.scan());
                        }
                        break;
                    }
                    ScanEvent::Failed(e) => {
                        ctx.ui()
                            .show_problem("Couldn’t read your music folder", &e.to_string());
                        break;
                    }
                }
            }
            ctx.scanning.set(false);
            ctx.ui().set_scanning(&ctx, None);
            // Found nothing: stop saying we're looking.
            if !reloading && ctx.lib.borrow().tracks.is_empty() {
                ctx.refresh_library_views();
            }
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

    /// Rebuild the library index from the music folders: every file is read
    /// again. Plays, favourites and playlists stay (the index is a cache).
    pub fn rebuild_index(self: &Rc<Self>) {
        crate::log::info("rebuilding the library index from the music folders");
        self.db.forget_index();
        self.rescan();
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
                many => format!("{} new songs in your library", many.len()),
            };
            (title, ids)
        };
        let toast = adw::Toast::builder()
            .title(glib::markup_escape_text(&title))
            .button_label("Play")
            .timeout(5)
            .build();
        // Away from the window: a desktop notification too.
        if !self.ui().window.is_active() {
            let n = gio::Notification::new("New Music in Your Library");
            n.set_body(Some(&title));
            n.set_default_action("app.raise");
            self.app.send_notification(Some("new-music"), &n);
        }
        let ctx = self.clone();
        toast.connect_button_clicked(move |_| ctx.play_ids(ids.clone(), 0, "New Songs"));
        self.ui().add_toast(toast);
    }

    /// Hear the songs not heard yet, one at a time in the background, to
    /// find songs that sound alike (Preferences → Library → Learn How Songs
    /// Sound), as closely as Listening Detail asks. Only reads the files.
    pub fn listen_to_songs(self: &Rc<Self>) {
        // Test runs only when asked (RAAG_SOUND_TEST), on their own copy.
        if crate::debug::active() && std::env::var_os("RAAG_SOUND_TEST").is_none() {
            return;
        }
        if !self.pref_bool("learn-sound") || self.listening.borrow().is_some() {
            return;
        }
        use std::sync::atomic::{AtomicBool, Ordering};
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        self.listening.replace(Some(stop.clone()));
        let detailed = detailed_listening(&self.prefs);
        let (tx, rx) = async_channel::unbounded::<(i64, Heard)>();
        let db_path = self.paths.db.clone();
        let halt = stop.clone();
        let spawned = std::thread::Builder::new()
            .name("raag-listen".into())
            .spawn(move || {
                let Ok(db) = crate::library::db::Db::open(&db_path) else {
                    return;
                };
                let stopped = || halt.load(Ordering::Relaxed);
                if detailed {
                    for (id, path, mtime) in db.unheard_tones() {
                        if stopped() {
                            break;
                        }
                        let began = std::time::Instant::now();
                        let tone = crate::library::tone::analyze(std::path::Path::new(&path));
                        if stopped() {
                            break;
                        }
                        db.save_tone(&path, mtime, tone);
                        if let Some(t) = tone
                            && tx.send_blocking((id, Heard::Tone(t))).is_err()
                        {
                            break;
                        }
                        // Rest as long as that took, so the processor is
                        // busy with this at most half the time.
                        std::thread::sleep(began.elapsed().max(PAUSE));
                    }
                } else {
                    for (id, path, mtime, duration) in db.unheard() {
                        if stopped() {
                            break;
                        }
                        let sound =
                            crate::library::sound::analyze(std::path::Path::new(&path), duration);
                        if stopped() {
                            break;
                        }
                        db.save_sound(&path, mtime, sound);
                        if let Some(s) = sound
                            && tx.send_blocking((id, Heard::Sound(s))).is_err()
                        {
                            break;
                        }
                        // Gently: music may be playing.
                        std::thread::sleep(PAUSE);
                    }
                }
            });
        if spawned.is_err() {
            self.listening.replace(None);
            return;
        }
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let mut n = 0;
            while let Ok((id, heard)) = rx.recv().await {
                // Switched off or over since: what's saved can wait.
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                match heard {
                    Heard::Sound(s) => ctx.lib.borrow_mut().apply_sounds(&[(id, s)]),
                    Heard::Tone(t) => ctx.lib.borrow_mut().apply_tones(&[(id, t)]),
                }
                n += 1;
            }
            if n > 0 {
                crate::log::info(&format!("listened to {n} songs"));
            }
            // Unless a newer round has taken over.
            let ours = ctx
                .listening
                .borrow()
                .as_ref()
                .is_some_and(|s| std::sync::Arc::ptr_eq(s, &stop));
            if ours {
                ctx.listening.replace(None);
            }
        });
    }

    pub fn stop_listening(&self) {
        if let Some(stop) = self.listening.take() {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Listening Detail changed: read the library again with the other
    /// measures and carry on listening that way.
    pub fn change_listening(self: &Rc<Self>) {
        self.stop_listening();
        self.reload_library_then(|c| c.listen_to_songs());
    }

    pub fn reload_library(self: &Rc<Self>) {
        self.reload_library_then(|_| {});
    }

    /// Read the library again, off the main loop (with 50,000 songs that's
    /// most of a second), then show it and run `then`. Only the newest of
    /// overlapping reloads is shown.
    pub fn reload_library_then(self: &Rc<Self>, then: impl FnOnce(&Rc<Ctx>) + 'static) {
        let generation = self.reload_gen.get() + 1;
        self.reload_gen.set(generation);
        let db_path = self.paths.db.clone();
        let detailed = detailed_listening(&self.prefs);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let lib = crate::library::db::Db::open(&db_path).ok().map(|db| {
                let t = std::time::Instant::now();
                let mut lib = Library::build_merged(
                    db.load_tracks().unwrap_or_default(),
                    &db.artist_merges(),
                );
                lib.apply_sounds(&db.load_sounds());
                if detailed {
                    lib.apply_tones(&db.load_tones());
                }
                if crate::debug::profiling() {
                    eprintln!(
                        "profile: library read and built (worker) in {:.1} ms",
                        t.elapsed().as_secs_f64() * 1000.0
                    );
                }
                lib
            });
            let _ = tx.send_blocking(lib);
        });
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            if let Ok(Some(mut lib)) = rx.recv().await
                && ctx.reload_gen.get() == generation
            {
                lib.online = std::mem::take(&mut ctx.lib.borrow_mut().online);
                *ctx.lib.borrow_mut() = lib;
                ctx.rebuild_mixes();
                ctx.refresh_library_views();
                // New downloads turn "Download" buttons into "In library".
                ctx.emit_dl();
            }
            then(&ctx);
        });
    }

    /// A scan of the music folders is under way.
    pub fn is_scanning(&self) -> bool {
        self.scanning.get()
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
                Err(e) => return crate::log::warn(&format!("cannot watch music folders: {e}")),
            };
            drop(c);
            // The first change: rescan, then watch again from scratch, so
            // folders that came with it are watched too (this task ends,
            // and the old watcher with it).
            if events.recv().await.is_err() {
                return;
            }
            // Let a burst of file events settle before rescanning.
            glib::timeout_future(Duration::from_millis(2500)).await;
            while events.try_recv().is_ok() {}
            let Some(c) = weak.upgrade() else { return };
            c.scan();
            c.start_watching();
        });
    }

    /// The music folders (LibrarySources).
    pub fn music_folders(&self) -> Vec<PathBuf> {
        self.roots.borrow().clone()
    }

    fn save_folders(self: &Rc<Self>) {
        let list: Vec<String> = self
            .roots
            .borrow()
            .iter()
            .filter_map(|p| p.to_str().map(str::to_string))
            .collect();
        let refs: Vec<&str> = list.iter().map(String::as_str).collect();
        self.prefs.set_strv("library-folders", &refs);
        self.ui().show_welcome(self);
        if self.pref_bool("watch") {
            self.start_watching();
        }
    }

    /// Add a music folder (chosen through the file portal) and scan it.
    pub fn add_folder(self: &Rc<Self>, dir: PathBuf) {
        if self.roots.borrow().contains(&dir) {
            return;
        }
        self.roots.borrow_mut().push(dir.clone());
        self.save_folders();
        crate::log::info(&format!("added music folder {}", dir.display()));
        self.scan();
    }

    /// Show `name`'s songs under `into`, or with nobody given, under the
    /// others on each song. Only how they're shown: tags stay as they are.
    pub fn merge_artist(self: &Rc<Self>, name: &str, into: Option<&str>) {
        self.db.merge_artist(name, into);
        let text = match into {
            Some(into) => format!("“{name}” now shows under “{into}”"),
            None => format!("“{name}” now shows under their singers"),
        };
        let toast = adw::Toast::builder()
            .title(glib::markup_escape_text(&text))
            .button_label("Undo")
            .timeout(5)
            .build();
        let (c, n) = (self.clone(), name.to_string());
        toast.connect_button_clicked(move |_| c.separate_artist(&n));
        let (name, into) = (name.to_string(), into.map(str::to_string));
        self.reload_library_then(move |c| {
            c.ui().artist_merged(c, &name, into.as_deref());
            c.ui().add_toast(toast);
        });
    }

    /// Smart Merge: show these artists' songs under the singers on them.
    pub fn merge_musicians(self: &Rc<Self>, names: Vec<String>) {
        for n in &names {
            self.db.merge_artist(n, None);
        }
        let toast = adw::Toast::builder()
            .title(match names.len() {
                1 => "Merged 1 artist".to_string(),
                n => format!("Merged {n} artists"),
            })
            .button_label("Undo")
            .timeout(8)
            .build();
        let c = self.clone();
        toast.connect_button_clicked(move |_| {
            for n in &names {
                c.db.separate_artist(n);
            }
            c.reload_library();
        });
        self.reload_library_then(move |c| c.ui().add_toast(toast));
    }

    /// Show a merged artist on their own again.
    pub fn separate_artist(self: &Rc<Self>, name: &str) {
        self.db.separate_artist(name);
        self.reload_library();
    }

    /// Remove a music folder. Its songs leave the library when the toast
    /// goes without Undo; the files themselves are never touched.
    pub fn remove_folder(self: &Rc<Self>, dir: PathBuf) {
        let at = self.roots.borrow().iter().position(|r| *r == dir);
        let Some(at) = at else { return };
        self.roots.borrow_mut().remove(at);
        self.save_folders();
        self.ui().folders_changed(self);
        let label = folder_label(&dir);
        let toast = adw::Toast::builder()
            .title(glib::markup_escape_text(&format!("Removed {label}")))
            .button_label("Undo")
            .timeout(5)
            .build();
        let undone = Rc::new(Cell::new(false));
        let (c, u, d) = (self.clone(), undone.clone(), dir.clone());
        toast.connect_button_clicked(move |_| {
            u.set(true);
            let at = at.min(c.roots.borrow().len());
            c.roots.borrow_mut().insert(at, d.clone());
            c.save_folders();
            c.ui().folders_changed(&c);
        });
        let c = self.clone();
        toast.connect_dismissed(move |_| {
            if undone.get() {
                return;
            }
            let remaining = c.roots.borrow().clone();
            let gone: Vec<i64> = {
                let lib = c.lib.borrow();
                leaving(&lib.tracks, &dir, &remaining)
            };
            if c.db.begin().is_ok() {
                for id in &gone {
                    let _ = c.db.delete_track(*id);
                }
                let _ = c.db.commit();
            }
            crate::log::info(&format!(
                "removed music folder {} ({} songs left the library)",
                dir.display(),
                gone.len()
            ));
            c.reload_library_then(|c| c.ui().folders_changed(c));
        });
        self.ui().add_toast(toast);
    }

    /// How many songs come from `dir`.
    pub fn songs_in(&self, dir: &std::path::Path) -> usize {
        self.lib
            .borrow()
            .tracks
            .iter()
            .filter(|t| !t.is_online() && t.path.starts_with(dir))
            .count()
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
        // Offered in Preferences → Tidy Up while there's something there.
        *self.downloads.borrow_mut() = (!found.files.is_empty()).then_some(found);
    }

    pub fn import_downloads(self: &Rc<Self>) {
        let Some(files) = self.downloads.borrow().as_ref().map(|f| f.files.clone()) else {
            return;
        };
        self.importing.set(true);
        self.ui().set_busy(Some(format!(
            "Adding {} to your library…",
            crate::ui::widgets::plural(files.len(), "song")
        )));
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
            ctx.ui().set_busy(None);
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

    // ---------- dropped on the window ----------

    /// Music dropped on the window (DropTarget): songs and folders of songs
    /// not yet in the library are copied into it as Artist/Album/file; the
    /// originals stay where they are. A toast offers Undo, which removes
    /// the copies again.
    pub fn add_dropped(self: &Rc<Self>, dropped: Vec<PathBuf>) {
        let root = self.music_root();
        let roots = self.roots.borrow().clone();
        let known: HashSet<PathBuf> = self
            .lib
            .borrow()
            .tracks
            .iter()
            .filter(|t| !t.is_online())
            .map(|t| t.path.clone())
            .collect();
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let r = root.clone();
            let work = gio::spawn_blocking(move || {
                // Songs already in a music folder (by their real place),
                // and whether the index knows them yet.
                let mut have: Vec<PathBuf> = Vec::new();
                let mut unindexed = false;
                let mut new: Vec<PathBuf> = Vec::new();
                for p in dropped {
                    let real = crate::host::real_path(&p);
                    let files: Vec<(PathBuf, PathBuf)> = if p.is_dir() {
                        walkdir::WalkDir::new(&p)
                            .follow_links(true)
                            .into_iter()
                            .flatten()
                            .filter(|e| e.file_type().is_file())
                            .map(|e| e.into_path())
                            .filter(|f| scanner::is_audio(f) && !scanner::is_partial(f))
                            .map(|f| {
                                let real = real.join(f.strip_prefix(&p).unwrap_or(&f));
                                (f, real)
                            })
                            .collect()
                    } else if scanner::is_audio(&p) {
                        vec![(p, real)]
                    } else {
                        Vec::new()
                    };
                    for (file, real) in files {
                        if known.contains(&real) {
                            have.push(real);
                        } else if roots.iter().any(|root| real.starts_with(root)) {
                            unindexed = true;
                            have.push(real);
                        } else {
                            new.push(file);
                        }
                    }
                }
                let placed = import::place(&new, &r, true);
                (have, unindexed, placed)
            })
            .await;
            let Ok((have, unindexed, placed)) = work else {
                return;
            };
            if unindexed {
                ctx.scan();
            }
            let n = placed.songs.len();
            crate::log::info(&format!(
                "dropped music: {n} copied into the library, {} already there, {} not added",
                have.len(),
                placed.errors.len()
            ));
            if n == 0 {
                let ids: Vec<i64> = {
                    let lib = ctx.lib.borrow();
                    have.iter().filter_map(|p| lib.id_for_path(p)).collect()
                };
                if !ids.is_empty() {
                    let toast = adw::Toast::builder()
                        .title(if ids.len() == 1 {
                            "That song is already in your library"
                        } else {
                            "Those songs are already in your library"
                        })
                        .button_label("Play")
                        .timeout(5)
                        .build();
                    let c = ctx.clone();
                    toast.connect_button_clicked(move |_| c.play_ids(ids.clone(), 0, "Files"));
                    ctx.ui().add_toast(toast);
                } else if let Some(e) = placed.errors.first() {
                    ctx.ui().toast(e);
                } else if have.is_empty() {
                    ctx.ui().toast("There’s no music Raag can play in that");
                }
                return;
            }
            ctx.reread_files(placed.songs.clone());
            let mut title = format!("{} added", crate::ui::widgets::plural(n, "song"));
            if !placed.errors.is_empty() {
                title = format!("{title} · {} already there", placed.errors.len());
            }
            let toast = adw::Toast::builder()
                .title(glib::markup_escape_text(&title))
                .button_label("Undo")
                .timeout(5)
                .build();
            let c = ctx.clone();
            let placed = RefCell::new(Some(placed));
            toast.connect_button_clicked(move |_| {
                let Some(placed) = placed.take() else { return };
                let (c, root) = (c.clone(), root.clone());
                glib::spawn_future_local(async move {
                    let _ = gio::spawn_blocking(move || import::take_back(&placed, &root)).await;
                    c.scan();
                });
            });
            ctx.ui().add_toast(toast);
        });
    }
}

/// "~/Music", or the full path outside your home.
pub fn folder_label(dir: &std::path::Path) -> String {
    match dir.strip_prefix(glib::home_dir()) {
        Ok(rel) if rel.as_os_str().is_empty() => "~".into(),
        Ok(rel) => format!("~/{}", rel.display()),
        Err(_) => dir.display().to_string(),
    }
}

/// The songs that leave the library when `removed` stops being a music
/// folder: the ones under it, except those still under another folder.
fn leaving(tracks: &[Track], removed: &std::path::Path, remaining: &[PathBuf]) -> Vec<i64> {
    tracks
        .iter()
        .filter(|t| !t.is_online() && t.path.starts_with(removed))
        .filter(|t| !remaining.iter().any(|r| t.path.starts_with(r)))
        .map(|t| t.id)
        .collect()
}

/// What a scan found, for the log: "Checked the music folders: 3 added,
/// 1 removed (0.3 s)". The numbers: added, changed, removed, still
/// downloading.
fn scan_line(found: [usize; 4], seconds: f64) -> String {
    let words = ["added", "changed", "removed", "still downloading"];
    let parts: Vec<String> = found
        .iter()
        .zip(words)
        .filter(|(n, _)| **n > 0)
        .map(|(n, word)| format!("{n} {word}"))
        .collect();
    let what = if parts.is_empty() {
        "nothing new".to_string()
    } else {
        parts.join(", ")
    };
    format!("Checked the music folders: {what} ({seconds:.1} s)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::db::TrackRow;

    #[test]
    fn scans_are_told_in_plain_words() {
        assert_eq!(
            scan_line([0, 0, 0, 0], 0.31),
            "Checked the music folders: nothing new (0.3 s)"
        );
        assert_eq!(
            scan_line([3, 0, 1, 0], 2.0),
            "Checked the music folders: 3 added, 1 removed (2.0 s)"
        );
    }

    #[test]
    fn removing_a_folder_takes_only_its_own_songs() {
        let row = |id: i64, path: &str| TrackRow {
            id,
            path: path.into(),
            title: Some(format!("Song {id}")),
            artist: Some("A".into()),
            ..Default::default()
        };
        let lib = Library::build(vec![
            row(1, "/music/a/1.flac"),
            row(2, "/music/b/2.flac"),
            row(3, "/music/a/inner/3.flac"),
            row(4, "/other/4.flac"),
        ]);
        let mut gone = leaving(
            &lib.tracks,
            std::path::Path::new("/music/a"),
            &[PathBuf::from("/other")],
        );
        gone.sort();
        assert_eq!(gone, [1, 3]);
        // A folder inside one that stays: its songs stay too.
        let gone = leaving(
            &lib.tracks,
            std::path::Path::new("/music/a/inner"),
            &[PathBuf::from("/music/a")],
        );
        assert!(gone.is_empty());
    }
}
