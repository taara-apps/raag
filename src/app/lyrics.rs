//! Lyrics: searching inside them, finding them online and saving them.

use super::*;

impl Ctx {
    // ---------- lyrics search ----------

    /// Lyrics were downloaded or saved, or the library changed: the index
    /// is rebuilt the next time it's searched.
    pub fn lyrics_changed(&self) {
        self.lyrics_stale.set(true);
    }

    /// Songs whose lyrics match `q` (empty while the index is first being
    /// built; search runs again when it's ready).
    pub fn search_lyrics(
        self: &Rc<Self>,
        q: &str,
        limit: usize,
    ) -> Vec<crate::library::lyrics_index::Hit> {
        if self.lyrics_stale.get() {
            self.refresh_lyrics_index();
        }
        self.lyrics_index.borrow().search(q, limit)
    }

    /// (songs with lyrics, bytes of text, still building) for tests.
    #[cfg(feature = "devtools")]
    pub fn lyrics_index_stats(&self) -> (usize, usize, bool) {
        let i = self.lyrics_index.borrow();
        (
            i.len(),
            i.bytes(),
            self.lyrics_building.get() || self.lyrics_stale.get(),
        )
    }

    /// Rebuild the lyrics index on a worker thread (it reads `.lrc` files).
    pub fn refresh_lyrics_index(self: &Rc<Self>) {
        if self.lyrics_building.get() || !self.lyrics_stale.get() {
            return;
        }
        self.lyrics_building.set(true);
        self.lyrics_stale.set(false);
        let mut cached = self.db.all_cached_lyrics();
        let sources: Vec<crate::library::lyrics_index::Source> = self
            .lib
            .borrow()
            .visible()
            .filter(|t| !t.is_online())
            .map(|t| crate::library::lyrics_index::Source {
                id: t.id,
                cached: t.path.to_str().and_then(|p| cached.remove(p)),
                path: t.path.clone(),
                tags: t.lyrics.clone(),
            })
            .collect();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(crate::library::lyrics_index::LyricsIndex::build(sources));
        });
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let Ok(index) = rx.recv().await else { return };
            crate::debug::mark(&format!("lyrics index: {} songs", index.len()));
            ctx.lyrics_index.replace(Rc::new(index));
            ctx.lyrics_building.set(false);
            // Something changed meanwhile: go again. Otherwise show the
            // results to a search that's open.
            if ctx.lyrics_stale.get() {
                ctx.refresh_lyrics_index();
            } else if let Some(ui) = ctx.ui.get() {
                ui.search_again();
            }
        });
    }

    /// Whether a download is running or waiting.
    #[cfg(feature = "devtools")]
    pub fn downloading(&self) -> bool {
        self.dl.running.get() || !self.dl.queue.borrow().is_empty()
    }

    /// Queue songs to download (one, or an album's or playlist's).
    pub fn download(self: &Rc<Self>, label: String, video_ids: Vec<String>) {
        if self.ytm().is_none() {
            self.ui()
                .toast("Turn on YouTube Music in Preferences to download");
            return;
        }
        let ids: Vec<String> = video_ids
            .into_iter()
            .filter(|v| self.dl_state(v) == DlState::Available)
            .collect();
        if ids.is_empty() {
            return;
        }
        self.dl.pending.borrow_mut().extend(ids.iter().cloned());
        self.dl.queue.borrow_mut().push_back(DownloadJob {
            label: label.clone(),
            video_ids: ids,
        });
        self.emit_dl();
        self.ui().toast(&format!("Downloading “{label}”"));
        self.run_downloads();
    }

    pub(crate) fn run_downloads(self: &Rc<Self>) {
        if self.dl.running.get() {
            return;
        }
        let Some(job) = self.dl.queue.borrow_mut().pop_front() else {
            self.ui().set_download(None);
            return;
        };
        if self.ytm().is_none() {
            return;
        }
        self.dl.running.set(true);
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let label = job.label.clone();
            let ids = job.video_ids.clone();
            ctx.ui()
                .set_download(Some((format!("Preparing “{label}”…"), 0.0)));
            let error = ctx.download_songs(&ids, &label).await;
            {
                let mut pending = ctx.dl.pending.borrow_mut();
                for id in &ids {
                    pending.remove(id);
                }
            }
            ctx.dl.running.set(false);
            match error {
                None => ctx.ui().toast(&format!("Downloaded “{label}”")),
                Some(e) => {
                    crate::log::warn(&format!("download problem with “{label}”: {e}"));
                    ctx.ui()
                        .toast(&format!("Download problem with “{label}”: {e}"))
                }
            }
            // Pick the new files up now (the watcher may be off).
            ctx.scan();
            ctx.emit_dl();
            ctx.run_downloads();
        });
    }

    // ---------- lyrics ----------

    /// A song just started: make sure it gets synced lyrics, saved next to
    /// it as `Song.lrc` when that's turned on and it doesn't have one yet.
    pub(crate) fn lyrics_for_playing(self: &Rc<Self>, t: &Track) {
        if t.is_online() || t.path.with_extension("lrc").exists() {
            return;
        }
        // Timed lyrics in the tags are already the real thing.
        if t.lyrics.as_deref().is_some_and(|l| parse_lrc(l).is_some()) {
            return;
        }
        let cached = t.path.to_str().and_then(|p| self.db.cached_lyrics(p));
        match cached {
            // Timed: save them beside the song (if that's on).
            Some(c) if c.text.as_deref().is_some_and(|l| parse_lrc(l).is_some()) => {
                self.save_lrc(&t.path, c.text.as_deref().unwrap_or_default())
            }
            // Nothing, or only plain lyrics, when we last asked: try again
            // for timed ones after a week.
            Some(c) if now() - c.checked_at < 7 * 86_400 => {}
            _ => {
                self.lookup_lyrics(t);
            }
        }
    }

    /// Write downloaded lyrics beside the song, never over an existing file.
    pub(crate) fn save_lrc(&self, song: &std::path::Path, lrc: &str) {
        // Test runs play real songs; they must never write into the library.
        if !self.pref_bool("lyrics-save-files") || crate::debug::active() {
            return;
        }
        if let Err(e) = save_lrc_beside(song, lrc) {
            crate::log::warn(&format!(
                "couldn’t save lyrics next to {}: {e}",
                song.display()
            ));
        }
    }

    /// Look up lyrics in the background: LRCLIB first, then YouTube Music
    /// (when it's on) if LRCLIB has nothing timed. Timed lyrics beat plain
    /// ones, which are shown with estimated timing. Returns whether a lookup
    /// is running. A failed lookup waits 10 minutes before retrying.
    pub fn lookup_lyrics(self: &Rc<Self>, t: &Track) -> bool {
        if !self.lyrics_online() {
            return false;
        }
        if self
            .lyrics_failed
            .borrow()
            .get(&t.id)
            .is_some_and(|at| now() - at < 600)
        {
            return false;
        }
        self.find_lyrics(t)
    }

    /// Look up this one song's lyrics now, because the person asked: also
    /// with automatic lookups off or after one that failed, but never while
    /// working offline. Returns whether a lookup is running.
    pub fn find_lyrics(self: &Rc<Self>, t: &Track) -> bool {
        if self.offline() {
            return false;
        }
        if !self.lyrics_pending.borrow_mut().insert(t.id) {
            return true;
        }
        let Some(path) = t.path.to_str().map(str::to_string) else {
            self.lyrics_pending.borrow_mut().remove(&t.id);
            return false;
        };
        self.lyrics_failed.borrow_mut().remove(&t.id);
        let q = lrc_query(t);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(lrclib::fetch(&q).map_err(|e| e.to_string()));
        });
        let (ctx, id, t) = (self.clone(), t.id, t.clone());
        glib::spawn_future_local(async move {
            let Ok(result) = rx.recv().await else { return };
            let lrclib = match result {
                Ok(found) => Ok(found.map(|f| Found {
                    text: f.lrc,
                    stretched: f.stretched,
                    synced: f.synced,
                    source: "LRCLIB",
                })),
                Err(e) => Err(e),
            };
            let found = match lrclib {
                Ok(Some(f)) if f.synced => Ok(Some(f)),
                other => match ctx.youtube_lyrics(&t).await {
                    Some(y)
                        if y.synced
                            || other.as_ref().is_ok_and(Option::is_none)
                            || other.is_err() =>
                    {
                        Ok(Some(y))
                    }
                    _ => other,
                },
            };
            ctx.lyrics_pending.borrow_mut().remove(&id);
            match found {
                Ok(found) => {
                    ctx.db.cache_lyrics(
                        &path,
                        found
                            .as_ref()
                            .map(|f| (f.text.as_str(), f.stretched, f.source)),
                        now(),
                    );
                    ctx.lyrics_changed();
                    if let Some(f) = found.filter(|f| f.synced) {
                        ctx.save_lrc(std::path::Path::new(&path), &f.text);
                    }
                }
                // Offline or rate-limited: back off quietly.
                Err(e) => {
                    crate::log::warn(&format!("lyrics lookup failed: {e}"));
                    ctx.lyrics_failed.borrow_mut().insert(id, now());
                }
            }
            if ctx.player.current() == Some(id) {
                let t = ctx.lib.borrow().get(id).cloned();
                ctx.ui().np.lyrics.set_track(&ctx, t.as_ref());
                ctx.ui().bar.set_lyrics(&ctx, t.as_ref());
            }
        });
        true
    }

    /// A song's lyrics from YouTube Music, if it's on: by the song's own
    /// YouTube ID when it was downloaded from there, else by title, main
    /// artist and length.
    pub(crate) async fn youtube_lyrics(&self, t: &Track) -> Option<Found> {
        let ytm = self.ytm()?;
        let found = ytm
            .lyrics(
                t.video_id(),
                &t.title,
                t.primary_artist(),
                t.duration_ms / 1000,
            )
            .await;
        match found {
            Ok(f) => f.map(|f| Found {
                text: f.text,
                stretched: false,
                synced: f.synced,
                source: "YouTube Music",
            }),
            Err(e) => {
                crate::log::warn(&format!("YouTube Music lyrics lookup failed: {e}"));
                None
            }
        }
    }
}
