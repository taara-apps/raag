//! Library tools in Preferences: Organize Library and Fix Lyrics for All Songs.

use super::*;

impl Ctx {
    // ---------- library tools ----------

    /// Where organized songs go: the folder downloads already use, or the
    /// music folder itself.
    pub fn organize_base(&self) -> PathBuf {
        let root = self.music_root();
        downloads_in(&root).unwrap_or(root)
    }

    /// `by_main_artist`: one folder per artist, collaborations included,
    /// using the library's spelling of each name. Worked out off the main
    /// thread: it looks at every file.
    pub async fn organize_plan(&self, by_main_artist: bool) -> organize::Plan {
        let main = if by_main_artist {
            crate::debug::timed("organize: main artists", || {
                organize::main_artists(&self.lib.borrow())
            })
        } else {
            Default::default()
        };
        let (db, base) = (self.paths.db.clone(), self.organize_base());
        let roots = self.roots.borrow().clone();
        gio::spawn_blocking(move || organize::plan(&rows_of(&db), &base, &roots, &main))
            .await
            .unwrap_or_else(|_| organize::Plan {
                base: PathBuf::new(),
                moves: Vec::new(),
                fixes: Vec::new(),
                in_place: 0,
            })
    }

    /// Before a tool touches files: nothing else may be moving them.
    pub(crate) fn start_tool(&self) -> bool {
        if self.scanning.get() || self.dl.running.get() || self.importing.get() {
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
        if self.start_tool() {
            self.move_songs(plan, fix_tags, false);
        }
    }

    /// Where the songs were before Organize Library last moved them.
    fn organized_file(&self) -> PathBuf {
        self.paths.db.with_file_name("organized.json")
    }

    /// How many songs Undo would put back, when there's anything to undo.
    pub fn organized(&self) -> Option<usize> {
        Some(read_moved(&self.organized_file())?.1.len())
    }

    /// Put the songs Organize Library last moved back where they were. Tags
    /// it filled in stay.
    pub fn undo_organize(self: &Rc<Self>) {
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            // It looks through the folders right after moving; that's soon
            // over.
            while ctx.scanning.get() {
                glib::timeout_future(Duration::from_millis(200)).await;
            }
            if !ctx.start_tool() {
                return;
            }
            let (db, file) = (ctx.paths.db.clone(), ctx.organized_file());
            let plan = gio::spawn_blocking(move || {
                let (base, moved) = read_moved(&file)?;
                Some(organize::plan_back(&rows_of(&db), &base, &moved))
            })
            .await
            .ok()
            .flatten();
            match plan {
                Some(plan) => ctx.move_songs(plan, false, true),
                None => {
                    ctx.end_tool();
                    ctx.ui().toast("There’s nothing to put back");
                }
            }
        });
    }

    /// Move songs as planned, once `start_tool` said yes. `back` when this
    /// is the undoing.
    fn move_songs(self: &Rc<Self>, plan: organize::Plan, fix_tags: bool, back: bool) {
        // Our own moves would trigger rescans halfway through.
        self.watcher.replace(None);
        let doing = if back { "Putting back" } else { "Organizing" };
        self.ui().set_task(Some((format!("{doing} songs…"), 0.0)));
        let (tx, rx) = async_channel::unbounded();
        let db = self.paths.db.clone();
        let base = plan.base.clone();
        std::thread::spawn(move || organize::apply(plan, fix_tags, db, tx));
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let mut undo = false;
            let mut msg = String::new();
            while let Ok(ev) = rx.recv().await {
                match ev {
                    organize::Event::Progress { done, total } => {
                        let text = format!("{doing} {done} of {total}");
                        ctx.ui()
                            .set_task(Some((text, done as f64 / total.max(1) as f64)));
                    }
                    organize::Event::Done {
                        moved,
                        tagged,
                        errors,
                    } => {
                        let songs = crate::ui::widgets::plural(moved.len(), "song");
                        msg = match (moved.len(), tagged) {
                            (0, _) if back => "No songs could be put back".to_string(),
                            (_, _) if back => format!("Put {songs} back"),
                            (0, 0) => "Nothing needed tidying".to_string(),
                            (_, 0) => format!("Organized {songs}"),
                            (_, t) => format!("Organized {songs} · filled in tags for {t}"),
                        };
                        if let Some(e) = errors.first() {
                            crate::log::warn(&format!("organize: {}", errors.join("\n")));
                            msg = format!("{msg} · {} couldn’t be moved ({e})", errors.len());
                        }
                        let file = ctx.organized_file();
                        if back {
                            // Some couldn't go back (their disk is away, say):
                            // they can be tried again.
                            if errors.is_empty() {
                                let _ = std::fs::remove_file(&file);
                            }
                        } else if !moved.is_empty() {
                            undo = write_moved(&file, &base, &moved)
                                .inspect_err(|e| crate::log::warn(&format!("organize: {e}")))
                                .is_ok();
                        }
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
            if undo {
                let toast = crate::ui::common::undo_toast(&msg);
                // Many songs have moved: time to take that in.
                toast.set_timeout(15);
                let c = ctx.clone();
                toast.connect_button_clicked(move |_| c.undo_organize());
                ctx.ui().add_toast(toast);
            } else {
                ctx.ui().toast(&msg);
            }
        });
    }

    /// Local songs that have no timed lyrics yet, with any cached download.
    pub async fn songs_needing_lyrics(&self) -> Vec<(Track, Option<(String, bool)>)> {
        let songs: Vec<Track> = crate::debug::timed("lyrics: songs", || {
            let lib = self.lib.borrow();
            lib.visible().filter(|t| !t.is_online()).cloned().collect()
        });
        let db = self.paths.db.clone();
        gio::spawn_blocking(move || {
            let found = match Db::open(&db) {
                Ok(db) => needing_lyrics(songs, &db),
                Err(_) => Vec::new(),
            };
            release_memory();
            found
        })
        .await
        .unwrap_or_default()
    }

    /// Look the library over (see `library::checkup`).
    pub async fn checkup(&self) -> crate::library::checkup::Checkup {
        let tracks = crate::debug::timed("check-up: songs", || self.lib.borrow().tracks.clone());
        let db = self.paths.db.clone();
        gio::spawn_blocking(move || {
            let found = Db::open(&db)
                .map(|db| db.all_cached_lyrics().into_keys().collect())
                .unwrap_or_default();
            let result = crate::library::checkup::check(&tracks, &rows_of(&db), &found);
            drop((tracks, found));
            release_memory();
            result
        })
        .await
        .unwrap_or_default()
    }

    /// Stop looking for lyrics; what was found stays.
    pub fn stop_lyrics(&self) {
        self.lyrics_stop
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Find lyrics for every song that needs them: LRCLIB first, then
    /// the add-on (when one is on) for the songs LRCLIB has nothing timed
    /// for. Timed lyrics can be saved as `.lrc` files next to the songs so
    /// other players see them too; plain ones are shown with estimated timing.
    pub fn fix_all_lyrics(self: &Rc<Self>, save_files: bool) {
        if self.offline() {
            self.ui().toast("Turn off Work Offline to download lyrics");
            return;
        }
        if !self.start_tool() {
            return;
        }
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let items = ctx.songs_needing_lyrics().await;
            if items.is_empty() {
                ctx.end_tool();
                ctx.ui().toast("Every song already has synced lyrics");
            } else {
                ctx.find_lyrics_for(items, save_files);
            }
        });
    }

    fn find_lyrics_for(
        self: &Rc<Self>,
        items: Vec<(Track, Option<(String, bool)>)>,
        save_files: bool,
    ) {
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
        let stop = self.lyrics_stop.clone();
        stop.store(false, std::sync::atomic::Ordering::Relaxed);
        std::thread::spawn(move || {
            let stopped = || stop.load(std::sync::atomic::Ordering::Relaxed);
            // Waits, but not for long once asked to stop.
            let rest = |long: Duration| {
                let until = std::time::Instant::now() + long;
                while !stopped() {
                    let left = until.saturating_duration_since(std::time::Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    std::thread::sleep(left.min(Duration::from_millis(200)));
                }
            };
            let mut failures = 0;
            // Between lookups; longer once LRCLIB has asked us to slow down.
            let mut pace = Duration::from_millis(400);
            let mut busy_in_a_row = 0;
            for (i, (path, q, cached)) in work.into_iter().enumerate() {
                if stopped() {
                    return;
                }
                let key = path.to_string_lossy().into_owned();
                let found = match cached {
                    Some((lrc, stretched)) => Some((
                        Found {
                            text: lrc,
                            stretched,
                            synced: true,
                            source: "LRCLIB".into(),
                        },
                        false,
                    )),
                    None => {
                        // Asked to slow down: wait as long as LRCLIB says,
                        // then ask again for the same song.
                        let mut answer = loop {
                            rest(pace);
                            if stopped() {
                                return;
                            }
                            match lrclib::fetch(&q) {
                                Err(lrclib::Problem::Busy(wait)) => {
                                    busy_in_a_row += 1;
                                    if busy_in_a_row > 8 {
                                        break Err(lrclib::Problem::Busy(wait));
                                    }
                                    pace = Duration::from_millis(1200);
                                    let _ = tx.send_blocking(Ev::Waiting(wait.as_secs(), i, total));
                                    rest(wait);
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
                                            source: "LRCLIB".into(),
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
        let c = Rc::downgrade(self);
        ctx.ui().stop_task(Rc::new(move || {
            if let Some(c) = c.upgrade() {
                c.stop_lyrics();
            }
        }));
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
                                Some((&f.text, f.stretched, f.source.as_str())),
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
            // 2. The add-on, for what LRCLIB had nothing timed for.
            let asked_to_stop = || ctx.lyrics_stop.load(std::sync::atomic::Ordering::Relaxed);
            if stopped.is_none() && !asked_to_stop() && ctx.source_can("lyrics") {
                let mut ask: Vec<String> = results
                    .iter()
                    .filter(|(_, f)| f.as_ref().is_none_or(|f| !f.synced))
                    .map(|(p, _)| p.clone())
                    .collect();
                ask.sort();
                let n = ask.len();
                for (i, path) in ask.into_iter().enumerate() {
                    if asked_to_stop() {
                        break;
                    }
                    ctx.ui().set_task(Some((
                        format!("Asking {} · {} of {n}", ctx.source_name(), i + 1),
                        i as f64 / n.max(1) as f64,
                    )));
                    let Some(t) = tracks.get(&path) else { continue };
                    let Some(y) = ctx.source_lyrics(t).await else {
                        continue;
                    };
                    // Plain lyrics from the add-on only if LRCLIB had none.
                    if !y.synced && results.get(&path).is_some_and(Option::is_some) {
                        continue;
                    }
                    ctx.db
                        .cache_lyrics(&path, Some((&y.text, false, y.source.as_str())), now());
                    ctx.lyrics_changed();
                    if save_files && y.synced {
                        let _ =
                            write_new(&std::path::Path::new(&path).with_extension("lrc"), &y.text);
                    }
                    results.insert(path, Some(y));
                }
            }
            let halted = asked_to_stop();
            for (path, f) in &results {
                // Stopped before the add-on was asked: not a no yet.
                if f.is_none() && !halted {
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
                None if halted => format!(
                    "Stopped. Found lyrics for {}",
                    crate::ui::widgets::plural(timed + plain, "song")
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

/// The folder downloads have been going to: the only one inside the music
/// folder's "Music Download", if there is one.
fn downloads_in(root: &std::path::Path) -> Option<PathBuf> {
    let mut folders = std::fs::read_dir(root.join("Music Download"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir());
    let one = folders.next()?;
    folders.next().is_none().then_some(one)
}

/// The library's songs, read on another thread.
fn rows_of(db: &std::path::Path) -> Vec<crate::library::db::TrackRow> {
    Db::open(db)
        .and_then(|db| db.load_tracks())
        .unwrap_or_default()
}

fn needing_lyrics(songs: Vec<Track>, db: &Db) -> Vec<(Track, Option<(String, bool)>)> {
    songs
        .into_iter()
        .filter(|t| t.lyrics.as_deref().is_none_or(|l| parse_lrc(l).is_none()))
        .filter(|t| !t.path.with_extension("lrc").exists())
        .filter_map(|t| {
            let cached = t.path.to_str().and_then(|p| db.cached_lyrics(p));
            match cached {
                // Timed lyrics already found: only the file is missing.
                Some(c) if c.text.as_deref().is_some_and(|l| parse_lrc(l).is_some()) => {
                    Some((t, c.text.map(|l| (l, c.stretched))))
                }
                // Looked up within the last day (nothing, or only plain
                // lyrics): skip.
                Some(c) if now() - c.checked_at < 86_400 => None,
                _ => Some((t, None)),
            }
        })
        .collect()
}

type Moved = Vec<(PathBuf, PathBuf)>;

fn write_moved(
    file: &std::path::Path,
    base: &std::path::Path,
    moved: &Moved,
) -> std::io::Result<()> {
    let json = serde_json::json!({ "base": base, "moved": moved });
    let half = file.with_extension("part");
    std::fs::write(&half, json.to_string())?;
    std::fs::rename(half, file)
}

fn read_moved(file: &std::path::Path) -> Option<(PathBuf, Moved)> {
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    let path = |v: &serde_json::Value| Some(PathBuf::from(v.as_str()?));
    let moved: Moved = json["moved"]
        .as_array()?
        .iter()
        .filter_map(|m| Some((path(&m[0])?, path(&m[1])?)))
        .collect();
    (!moved.is_empty()).then_some((path(&json["base"])?, moved))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn organizing_stays_where_downloads_are() {
        let root = std::env::temp_dir().join(format!("raag-dl-{}", std::process::id()));
        let one = root.join("Music Download/Somewhere");
        assert_eq!(downloads_in(&root), None);
        std::fs::create_dir_all(&one).unwrap();
        assert_eq!(downloads_in(&root), Some(one));
        // Two of them: no telling which.
        std::fs::create_dir_all(root.join("Music Download/Elsewhere")).unwrap();
        assert_eq!(downloads_in(&root), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn moves_are_remembered() {
        let file = std::env::temp_dir().join(format!("raag-moved-{}.json", std::process::id()));
        let moved = vec![(
            PathBuf::from("/m/a “b”\n.m4a"),
            PathBuf::from("/m/ਗੀਤ/01 b.m4a"),
        )];
        write_moved(&file, std::path::Path::new("/m"), &moved).unwrap();
        assert_eq!(read_moved(&file), Some((PathBuf::from("/m"), moved)));
        std::fs::write(&file, "{half").unwrap();
        assert_eq!(read_moved(&file), None);
        std::fs::remove_file(&file).unwrap();
    }
}
