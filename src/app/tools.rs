//! Library tools in Preferences: Organize Library and Fix Lyrics for All Songs.

use super::*;

impl Ctx {
    // ---------- library tools ----------

    /// Where organized songs go: the folder downloads already use, or the
    /// music folder itself.
    pub fn organize_base(&self) -> PathBuf {
        let root = self.music_root();
        let existing = root.join("Music Download").join("YouTube Music");
        if existing.exists() { existing } else { root }
    }

    /// `by_main_artist`: one folder per artist, collaborations included,
    /// using the library's spelling of each name.
    pub fn organize_plan(&self, by_main_artist: bool) -> organize::Plan {
        let rows = self.db.load_tracks().unwrap_or_default();
        let main = if by_main_artist {
            organize::main_artists(&self.lib.borrow())
        } else {
            Default::default()
        };
        organize::plan(&rows, &self.organize_base(), &self.roots.borrow(), &main)
    }

    /// Before a tool touches files: nothing else may be moving them.
    pub(crate) fn start_tool(&self) -> bool {
        if self.scanning.get() || self.dl_running.get() || self.importing.get() {
            self.ui()
                .toast("Wait for the scan or downloads to finish first");
            return false;
        }
        !self.tool_running.replace(true)
    }

    pub(crate) fn end_tool(self: &Rc<Self>) {
        self.tool_running.set(false);
        self.ui().set_task(None);
    }

    pub fn organize(self: &Rc<Self>, plan: organize::Plan, fix_tags: bool) {
        if !self.start_tool() {
            return;
        }
        // Our own moves would trigger rescans halfway through.
        self.watcher.replace(None);
        self.ui()
            .set_task(Some(("Organizing your library…".into(), 0.0)));
        let (tx, rx) = async_channel::unbounded();
        let db = self.paths.db.clone();
        std::thread::spawn(move || organize::apply(plan, fix_tags, db, tx));
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            while let Ok(ev) = rx.recv().await {
                match ev {
                    organize::Event::Progress { done, total } => {
                        let text = format!("Organizing {done} of {total}");
                        ctx.ui()
                            .set_task(Some((text, done as f64 / total.max(1) as f64)));
                    }
                    organize::Event::Done {
                        moved,
                        tagged,
                        errors,
                    } => {
                        let mut msg = match (moved, tagged) {
                            (0, 0) => "Nothing needed tidying".to_string(),
                            (m, 0) => {
                                format!("Organized {}", crate::ui::widgets::plural(m, "song"))
                            }
                            (m, t) => format!(
                                "Organized {} · filled in tags for {t}",
                                crate::ui::widgets::plural(m, "song")
                            ),
                        };
                        if let Some(e) = errors.first() {
                            crate::log::warn(&format!("organize: {}", errors.join("\n")));
                            msg = format!("{msg} · {} couldn’t be moved ({e})", errors.len());
                        }
                        ctx.ui().toast(&msg);
                        break;
                    }
                }
            }
            ctx.end_tool();
            if ctx.pref_bool("watch") {
                ctx.start_watching();
            }
            ctx.reload_library();
            ctx.scan();
        });
    }

    /// Local songs that have no timed lyrics yet, with any cached download.
    pub fn songs_needing_lyrics(&self) -> Vec<(Track, Option<(String, bool)>)> {
        let lib = self.lib.borrow();
        lib.visible()
            .filter(|t| !t.is_online() && !t.path.with_extension("lrc").exists())
            .filter(|t| t.lyrics.as_deref().is_none_or(|l| parse_lrc(l).is_none()))
            .filter_map(|t| {
                let cached = t.path.to_str().and_then(|p| self.db.cached_lyrics(p));
                match cached {
                    // Timed lyrics already found: only the file is missing.
                    Some(c) if c.text.as_deref().is_some_and(|l| parse_lrc(l).is_some()) => {
                        Some((t.clone(), c.text.map(|l| (l, c.stretched))))
                    }
                    // Looked up within the last day (nothing, or only plain
                    // lyrics): skip.
                    Some(c) if now() - c.checked_at < 86_400 => None,
                    _ => Some((t.clone(), None)),
                }
            })
            .collect()
    }

    /// Find lyrics for every song that needs them: LRCLIB first, then
    /// YouTube Music (when it's on) for the songs LRCLIB has nothing timed
    /// for. Timed lyrics can be saved as `.lrc` files next to the songs so
    /// other players see them too; plain ones are shown with estimated timing.
    pub fn fix_all_lyrics(self: &Rc<Self>, save_files: bool) {
        if self.offline() {
            self.ui().toast("Turn off Work Offline to download lyrics");
            return;
        }
        let items = self.songs_needing_lyrics();
        if items.is_empty() {
            self.ui().toast("Every song already has synced lyrics");
            return;
        }
        if !self.start_tool() {
            return;
        }
        enum Ev {
            /// (path, lyrics, looked up just now)
            Found(String, Found, bool),
            Missing(String),
            Progress(usize, usize),
            /// LRCLIB asked us to slow down: waiting this many seconds, at
            /// this song of how many.
            Waiting(u64, usize, usize),
            Stopped(String),
        }
        let total = items.len();
        let tracks: std::collections::HashMap<String, Track> = items
            .iter()
            .map(|(t, _)| (t.path.to_string_lossy().into_owned(), t.clone()))
            .collect();
        let work: Vec<_> = items
            .into_iter()
            .map(|(t, cached)| (t.path.clone(), lrc_query(&t), cached))
            .collect();
        let (tx, rx) = async_channel::unbounded();
        std::thread::spawn(move || {
            let mut failures = 0;
            // Between lookups; longer once LRCLIB has asked us to slow down.
            let mut pace = Duration::from_millis(400);
            let mut busy_in_a_row = 0;
            for (i, (path, q, cached)) in work.into_iter().enumerate() {
                let key = path.to_string_lossy().into_owned();
                let found = match cached {
                    Some((lrc, stretched)) => Some((
                        Found {
                            text: lrc,
                            stretched,
                            synced: true,
                            source: "LRCLIB",
                        },
                        false,
                    )),
                    None => {
                        // Asked to slow down: wait as long as LRCLIB says,
                        // then ask again for the same song.
                        let mut answer = loop {
                            std::thread::sleep(pace);
                            match lrclib::fetch(&q) {
                                Err(lrclib::Problem::Busy(wait)) => {
                                    busy_in_a_row += 1;
                                    if busy_in_a_row > 8 {
                                        break Err(lrclib::Problem::Busy(wait));
                                    }
                                    pace = Duration::from_millis(1200);
                                    let _ = tx.send_blocking(Ev::Waiting(wait.as_secs(), i, total));
                                    std::thread::sleep(wait);
                                    let _ = tx.send_blocking(Ev::Progress(i, total));
                                }
                                other => break other,
                            }
                        };
                        if answer.is_ok() {
                            busy_in_a_row = 0;
                        }
                        if let Err(lrclib::Problem::Busy(_)) = answer {
                            answer = Err(lrclib::Problem::Failed(
                                "it keeps asking to slow down; try again later".into(),
                            ));
                        }
                        match answer {
                            Ok(f) => {
                                failures = 0;
                                f.map(|f| {
                                    (
                                        Found {
                                            text: f.lrc,
                                            stretched: f.stretched,
                                            synced: f.synced,
                                            source: "LRCLIB",
                                        },
                                        true,
                                    )
                                })
                            }
                            Err(e) => {
                                failures += 1;
                                if failures >= 5 || busy_in_a_row > 8 {
                                    let _ = tx.send_blocking(Ev::Stopped(e.to_string()));
                                    return;
                                }
                                let _ = tx.send_blocking(Ev::Progress(i + 1, total));
                                continue;
                            }
                        }
                    }
                };
                match found {
                    Some((f, fresh)) => {
                        if save_files && f.synced {
                            let _ = write_new(&path.with_extension("lrc"), &f.text);
                        }
                        let _ = tx.send_blocking(Ev::Found(key, f, fresh));
                    }
                    None => {
                        let _ = tx.send_blocking(Ev::Missing(key));
                    }
                }
                let _ = tx.send_blocking(Ev::Progress(i + 1, total));
            }
        });
        let ctx = self.clone();
        ctx.ui().set_task(Some(("Finding lyrics…".into(), 0.0)));
        glib::spawn_future_local(async move {
            // Path → what was found (None: nothing).
            let mut results: std::collections::HashMap<String, Option<Found>> = Default::default();
            let mut stopped = None;
            while let Ok(ev) = rx.recv().await {
                match ev {
                    Ev::Found(path, f, fresh) => {
                        if fresh {
                            ctx.db.cache_lyrics(
                                &path,
                                Some((&f.text, f.stretched, f.source)),
                                now(),
                            );
                            ctx.lyrics_changed();
                        }
                        results.insert(path, Some(f));
                    }
                    Ev::Missing(path) => {
                        results.insert(path, None);
                    }
                    Ev::Progress(done, total) => {
                        let text = format!("Finding lyrics · {done} of {total}");
                        ctx.ui()
                            .set_task(Some((text, done as f64 / total.max(1) as f64)));
                    }
                    Ev::Waiting(secs, done, total) => {
                        ctx.ui().set_task(Some((
                            format!(
                                "Finding lyrics · lrclib.net asked to slow down, waiting {secs} s"
                            ),
                            done as f64 / total.max(1) as f64,
                        )));
                    }
                    Ev::Stopped(e) => stopped = Some(e),
                }
            }
            // 2. YouTube Music, for what LRCLIB had nothing timed for.
            if stopped.is_none() && ctx.ytm().is_some() {
                let mut ask: Vec<String> = results
                    .iter()
                    .filter(|(_, f)| f.as_ref().is_none_or(|f| !f.synced))
                    .map(|(p, _)| p.clone())
                    .collect();
                ask.sort();
                let n = ask.len();
                for (i, path) in ask.into_iter().enumerate() {
                    ctx.ui().set_task(Some((
                        format!("Asking YouTube Music · {} of {n}", i + 1),
                        i as f64 / n.max(1) as f64,
                    )));
                    let Some(t) = tracks.get(&path) else { continue };
                    let Some(y) = ctx.youtube_lyrics(t).await else {
                        continue;
                    };
                    // Plain lyrics from YouTube Music only if LRCLIB had none.
                    if !y.synced && results.get(&path).is_some_and(Option::is_some) {
                        continue;
                    }
                    ctx.db
                        .cache_lyrics(&path, Some((&y.text, false, y.source)), now());
                    ctx.lyrics_changed();
                    if save_files && y.synced {
                        let _ =
                            write_new(&std::path::Path::new(&path).with_extension("lrc"), &y.text);
                    }
                    results.insert(path, Some(y));
                }
            }
            for (path, f) in &results {
                if f.is_none() {
                    ctx.db.cache_lyrics(path, None, now());
                }
            }
            ctx.end_tool();
            let timed = results
                .values()
                .filter(|f| f.as_ref().is_some_and(|f| f.synced))
                .count();
            let plain = results
                .values()
                .filter(|f| f.as_ref().is_some_and(|f| !f.synced))
                .count();
            let missing = results.values().filter(|f| f.is_none()).count();
            let msg = match stopped {
                Some(e) => format!(
                    "Stopped: lrclib.net isn’t answering ({e}). Found lyrics for {} so far",
                    timed + plain
                ),
                None if timed == total => format!("All {total} songs now have synced lyrics"),
                None => {
                    let mut m = format!("Synced lyrics for {timed} of {total} songs");
                    if plain > 0 {
                        m.push_str(&format!(" · {plain} more without timing"));
                    }
                    if missing > 0 {
                        m.push_str(&format!(" · {missing} not found"));
                    }
                    m
                }
            };
            ctx.ui().toast(&msg);
            let cur = ctx
                .player
                .current()
                .and_then(|id| ctx.lib.borrow().get(id).cloned());
            if cur.is_some() {
                ctx.ui().np.lyrics.set_track(&ctx, cur.as_ref());
                ctx.ui().bar.set_lyrics(&ctx, cur.as_ref());
            }
        });
    }
}
