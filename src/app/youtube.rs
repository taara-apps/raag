//! YouTube Music: search, streaming, downloads and the sidebar.

use super::*;

impl Ctx {
    // ---------- YouTube Music ----------

    /// Where a song's audio comes from. Streams are looked up in the
    /// background; downloaded songs play from disk.
    pub(crate) fn resolve(self: &Rc<Self>, id: i64) -> Resolve {
        let lib = self.lib.borrow();
        let Some(t) = lib.get(id) else {
            return Resolve::Missing;
        };
        if !t.is_online() {
            // Deleted or moved since the last scan: skip it, and rescan so it
            // leaves the lists too (GStreamer would only say "not found").
            if !t.path.is_file() {
                drop(lib);
                self.file_gone();
                return Resolve::Missing;
            }
            return t.uri().map(Resolve::Uri).unwrap_or(Resolve::Missing);
        }
        // Downloaded: play the copy, if it's still there.
        if let Some(local) = t
            .video_id()
            .and_then(|v| lib.local_for_video(v))
            .and_then(|l| lib.get(l))
        {
            if local.path.is_file() {
                if let Some(uri) = local.uri() {
                    return Resolve::Uri(uri);
                }
            } else {
                self.file_gone();
            }
        }
        let video = t.video_id().map(str::to_string);
        drop(lib);
        // Fetched before, and still in the cache.
        if let Some((url, _)) = self.streams.borrow().get(&id)
            && glib::filename_from_uri(url).is_ok_and(|(p, _)| p.exists())
        {
            return Resolve::Uri(url.clone());
        }
        match (video, self.ytm()) {
            (Some(v), Some(_)) => {
                self.start_resolve(id, v);
                Resolve::Pending
            }
            _ => Resolve::Missing,
        }
    }

    /// A song's file has gone: rescan (soon, and once) to forget it.
    pub(crate) fn file_gone(self: &Rc<Self>) {
        if self.gone_rescan.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(c) = weak.upgrade() {
                c.gone_rescan.set(false);
                c.scan();
            }
        });
    }

    pub(crate) fn start_resolve(self: &Rc<Self>, id: i64, video_id: String) {
        let Some(ytm) = self.ytm() else { return };
        if !self.resolving.borrow_mut().insert(id) {
            return;
        }
        let ctx = self.clone();
        let dir = self.stream_cache();
        let fast = self.pref_bool("youtube-fast");
        glib::spawn_future_local(async move {
            let res = match std::fs::create_dir_all(&dir) {
                Ok(()) => ytm.fetch(&video_id, &dir, fast).await,
                Err(e) => Err(e.to_string()),
            };
            ctx.resolving.borrow_mut().remove(&id);
            match res.and_then(|p| {
                glib::filename_to_uri(&p, None)
                    .map(|u| u.to_string())
                    .map_err(|e| e.to_string())
            }) {
                Ok(url) => {
                    ctx.streams.borrow_mut().insert(id, (url, now()));
                    ctx.player.resolved(id);
                    trim_stream_cache(&dir);
                }
                Err(e) => {
                    crate::log::warn(&format!("stream lookup failed: {e}"));
                    ctx.ui()
                        .toast("Couldn’t stream this song from YouTube Music");
                    ctx.player.resolve_failed(id);
                }
            }
        });
    }

    /// Where songs played from YouTube Music are kept (trimmed to 300 MB).
    pub(crate) fn stream_cache(&self) -> std::path::PathBuf {
        self.paths
            .covers
            .parent()
            .unwrap_or(&self.paths.covers)
            .join("streams")
    }

    /// Make YouTube Music songs playable (downloaded ones map to the local
    /// file) and fetch their covers. Returns their track ids, in order.
    pub async fn online_tracks(self: &Rc<Self>, songs: &[Song]) -> Vec<i64> {
        let (ids, want) = self.add_online_tracks(songs);
        self.load_online_covers(want).await;
        ids
    }

    /// `online_tracks` without waiting for the covers: the ids, and the
    /// (id, address) of each cover still to pass to `load_online_covers`.
    pub fn add_online_tracks(&self, songs: &[Song]) -> (Vec<i64>, Vec<(i64, String)>) {
        let mut ids = Vec::with_capacity(songs.len());
        let mut want: Vec<(i64, String)> = Vec::new();
        {
            let mut lib = self.lib.borrow_mut();
            for song in songs {
                if let Some(local) = lib.local_for_video(&song.video_id) {
                    ids.push(local);
                    continue;
                }
                let t = song.track();
                let id = t.id;
                let has_cover = lib.online.get(&id).is_some_and(|o| o.cover_key.is_some());
                if !has_cover {
                    lib.online.insert(id, t);
                    if let Some(u) = &song.thumb {
                        want.push((id, u.clone()));
                    }
                }
                ids.push(id);
            }
        }
        (ids, want)
    }

    pub async fn load_online_covers(&self, want: Vec<(i64, String)>) {
        if want.is_empty() {
            return;
        }
        let urls = want.iter().map(|(_, u)| u.clone()).collect();
        let found: std::collections::HashMap<String, online::Cover> =
            online::fetch_covers(urls, self.paths.covers.clone())
                .await
                .into_iter()
                .filter_map(|(u, c)| Some((u, c?)))
                .collect();
        for (id, url) in want {
            if let Some(cover) = found.get(&url) {
                self.set_online_cover(id, cover);
            }
        }
    }

    /// Give an online song the cover that arrived for it.
    pub fn set_online_cover(&self, id: i64, (key, palette): &online::Cover) {
        if let Some(t) = self.lib.borrow_mut().online.get_mut(&id) {
            t.cover_key = Some(key.clone());
            t.palette = palette
                .as_deref()
                .and_then(Palette::decode)
                .unwrap_or_default();
        }
    }

    /// A cover for a collection header (album, playlist, artist).
    pub async fn online_cover(self: &Rc<Self>, url: Option<String>) -> Option<gtk::gdk::Texture> {
        let url = url?;
        let all = online::fetch_covers(vec![url], self.paths.covers.clone()).await;
        let (_, c) = all.into_iter().next()?;
        let (key, _) = c?;
        gtk::gdk::Texture::from_filename(self.covers.path(&key, 512)).ok()
    }

    pub fn ytm(&self) -> Option<Ytm> {
        self.ytm.borrow().clone()
    }

    /// "Work Offline": nothing connects to the internet.
    pub fn offline(&self) -> bool {
        self.pref_bool("offline")
    }

    pub fn lyrics_online(&self) -> bool {
        !self.offline() && self.pref_bool("lyrics-online")
    }

    /// The browser whose login YouTube Music uses: the chosen one if it's
    /// still installed, else the first one found.
    pub fn youtube_browser(&self) -> Option<online::Browser> {
        let all = online::browsers();
        let chosen = self.prefs.string("youtube-browser");
        // The same install, else the same browser installed another way
        // ("brave" from before Raag told installs apart), else the first.
        let base = |k: &str| {
            k.trim_end_matches("-flatpak")
                .trim_end_matches("-snap")
                .to_string()
        };
        all.iter()
            .find(|b| b.key == chosen)
            .or_else(|| all.iter().find(|b| base(&b.key) == base(&chosen)))
            .or(all.first())
            .cloned()
    }

    /// Whether YouTube Music uses the account signed in in a browser (likes,
    /// playlists, Premium quality) rather than working without one.
    pub fn youtube_account(&self) -> bool {
        self.pref_bool("youtube-account")
    }

    /// The browser login to use, if signing in is on.
    pub fn youtube_login(&self) -> Option<online::Browser> {
        if self.youtube_account() {
            self.youtube_browser()
        } else {
            None
        }
    }

    /// Start or stop YouTube Music to match the settings, and show or hide
    /// it in search and the sidebar.
    pub fn apply_online(self: &Rc<Self>) {
        let want = !self.offline() && self.pref_bool("youtube") && online::available();
        let running = self.ytm.borrow().is_some();
        if want && !running {
            let cache = self
                .paths
                .covers
                .parent()
                .unwrap_or(&self.paths.covers)
                .to_path_buf();
            let ytm = Ytm::start(&cache, self.youtube_login());
            *self.ytm.borrow_mut() = ytm;
        } else if !want && running {
            // Dropping the last handle ends the worker and its helper process.
            self.ytm.replace(None);
            self.streams.borrow_mut().clear();
        }
        let on = self.ytm.borrow().is_some();
        self.ui().set_youtube(self, on);
        if on != running {
            self.retry_artist_pictures();
        }
        if on && !running {
            // Don't start the helper just for a section that's hidden; and
            // let startup finish first.
            let weak = Rc::downgrade(self);
            glib::timeout_add_seconds_local_once(4, move || {
                if let Some(c) = weak.upgrade() {
                    c.load_youtube_sidebar();
                }
            });
        }
    }

    /// After changing the browser: restart the helper with the new login.
    pub fn restart_youtube(self: &Rc<Self>) {
        self.ytm.replace(None);
        self.streams.borrow_mut().clear();
        // Your likes and playlists are only there while signed in.
        self.ui().sidebar.clear_youtube(self);
        self.apply_online();
    }

    /// Liked Songs and playlists in the sidebar, if signed in.
    pub fn load_youtube_sidebar(self: &Rc<Self>) {
        let Some(ytm) = self.ytm() else { return };
        if !self.youtube_account() {
            return;
        }
        if !crate::ui::sidebar::shows(self, "youtube") || self.ui().sidebar.has_youtube() {
            return;
        }
        if crate::debug::active() && !crate::debug::bench() {
            return;
        }
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            match ytm.playlists().await {
                // Turned off while loading: leave it hidden.
                Ok(p) if ctx.ytm().is_some() => ctx.ui().sidebar.set_youtube(&ctx, &p),
                Ok(_) => {}
                Err(e) => {
                    crate::log::warn(&format!("YouTube Music playlists unavailable: {e}"));
                    // Probably offline at startup: try again once the network is back.
                    let monitor = gio::NetworkMonitor::default();
                    let handler: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
                    let (c, h) = (ctx.clone(), handler.clone());
                    let id = monitor.connect_network_changed(move |m, available| {
                        if available
                            && c.ytm().is_some()
                            && let Some(id) = h.borrow_mut().take()
                        {
                            m.disconnect(id);
                            c.load_youtube_sidebar();
                        }
                    });
                    handler.replace(Some(id));
                }
            }
        });
    }

    pub fn dl_state(&self, video_id: &str) -> DlState {
        if self.lib.borrow().local_for_video(video_id).is_some() {
            DlState::InLibrary
        } else if self.dl.pending.borrow().contains(video_id) {
            DlState::Queued
        } else {
            DlState::Available
        }
    }

    pub fn watch_dl(
        &self,
        widget: &impl IsA<gtk::Widget>,
        video_id: &str,
        f: impl Fn(&gtk::Widget, DlState) + 'static,
    ) {
        let w = widget.upcast_ref::<gtk::Widget>();
        f(w, self.dl_state(video_id));
        self.dl
            .watchers
            .borrow_mut()
            .push((w.downgrade(), video_id.to_string(), Box::new(f)));
    }

    pub(crate) fn emit_dl(&self) {
        let watchers = std::mem::take(&mut *self.dl.watchers.borrow_mut());
        let mut keep = Vec::with_capacity(watchers.len());
        for (w, vid, f) in watchers {
            if let Some(widget) = w.upgrade() {
                f(&widget, self.dl_state(&vid));
                keep.push((w, vid, f));
            }
        }
        self.dl.watchers.borrow_mut().extend(keep);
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

    /// Finish the song being fetched, then no more: the ones waiting can be
    /// downloaded again later.
    pub fn stop_downloads(&self) {
        self.dl.stop.set(true);
        let waiting: Vec<DownloadJob> = self.dl.queue.borrow_mut().drain(..).collect();
        let mut pending = self.dl.pending.borrow_mut();
        for id in waiting.iter().flat_map(|j| &j.video_ids) {
            pending.remove(id);
        }
        drop(pending);
        self.emit_dl();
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
            // Turned off with songs still waiting: they aren't any more.
            self.dl.queue.borrow_mut().clear();
            self.dl.pending.borrow_mut().clear();
            self.ui().set_download(None);
            self.emit_dl();
            return;
        }
        self.dl.running.set(true);
        self.dl.stop.set(false);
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
                None if ctx.dl.stop.get() => ctx.ui().toast("Downloads stopped"),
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

    /// Where downloads go: next to the user's existing gytmdl downloads.
    pub(crate) fn download_dir(&self) -> PathBuf {
        let root = self.music_root();
        let existing = root.join("Music Download").join("YouTube Music");
        if existing.exists() {
            existing
        } else {
            root.join("YouTube Music")
        }
    }

    /// Download songs: a helper of their own (so search and streaming aren't
    /// held up) fetches and tags each one, then it's filed as
    /// Artist/Album/NN Title.m4a. Nothing is ever overwritten. Signed in, the
    /// helper uses the browser's login (kept in its memory) for Premium
    /// quality where the account has it.
    pub(crate) async fn download_songs(
        self: &Rc<Self>,
        ids: &[String],
        label: &str,
    ) -> Option<String> {
        let cache = self
            .paths
            .covers
            .parent()
            .unwrap_or(&self.paths.covers)
            .to_path_buf();
        let Some(helper) = Ytm::start(&cache, self.youtube_login()) else {
            return Some("YouTube Music isn’t installed".into());
        };
        let temp = cache.join("download-tmp");
        if let Err(e) = std::fs::create_dir_all(&temp) {
            return Some(e.to_string());
        }
        // Leftovers of a download that was cut short.
        for f in std::fs::read_dir(&temp).into_iter().flatten().flatten() {
            let _ = std::fs::remove_file(f.path());
        }
        let total = ids.len();
        let mut error = None;
        // Songs that arrived without the login (so at 128 kbps).
        let mut without = 0;
        for (i, id) in ids.iter().enumerate() {
            // Offline means now, not after this album.
            if self.ytm().is_none() {
                self.dl.stop.set(true);
            }
            if self.dl.stop.get() {
                break;
            }
            let text = if total > 1 {
                format!("Downloading {} of {total} · {label}", i + 1)
            } else {
                format!("Downloading “{label}”")
            };
            self.ui()
                .set_download(Some((text, i as f64 / total.max(1) as f64)));
            let c = Rc::downgrade(self);
            self.ui().stop_download(Rc::new(move || {
                if let Some(c) = c.upgrade() {
                    c.stop_downloads();
                }
            }));
            let result = match helper
                .download(
                    id,
                    &temp,
                    self.lyrics_online(),
                    self.pref_bool("youtube-fast"),
                )
                .await
            {
                Ok(mut d) => {
                    crate::log::info(&format!("downloaded “{}” (format {})", d.title, d.format));
                    if let Some(why) = &d.signed_out {
                        without += 1;
                        crate::log::warn(&format!(
                            "“{}” was downloaded without your sign-in: {why}",
                            d.title
                        ));
                    }
                    let (root, lyrics) = (self.download_dir(), d.lyrics.take());
                    gio::spawn_blocking(move || file_download(&d, &root))
                        .await
                        .unwrap_or_else(|_| Err("the file couldn’t be moved".into()))
                        .map(|saved| (saved, lyrics))
                }
                Err(e) => Err(e),
            };
            match result {
                // Its lyrics too, while we know exactly which song it is.
                Ok((Some(saved), Some(l))) => {
                    if let Some(p) = saved.to_str() {
                        self.db
                            .cache_lyrics(p, Some((&l.text, false, "YouTube Music")), now());
                        self.lyrics_changed();
                    }
                    if l.synced {
                        self.save_lrc(&saved, &l.text);
                    }
                }
                Ok(_) => {}
                Err(e) => error = Some(e),
            }
        }
        match without {
            0 => {}
            1 => self
                .ui()
                .toast("Downloaded without your sign-in, at 128 kbps"),
            n => self.ui().toast(&format!(
                "{n} songs downloaded without your sign-in, at 128 kbps"
            )),
        }
        error
    }
}
