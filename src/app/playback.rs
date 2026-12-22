//! Playback: the listening brain, queue helpers, player events and the saved session.

use super::*;

impl Ctx {
    /// Songs opened from Files ("Open With Raag") or the command line:
    /// play the ones that are in the library, in the order given.
    pub fn open_files(self: &Rc<Self>, files: &[gio::File]) {
        let lib = self.lib.borrow();
        let ids: Vec<i64> = files
            .iter()
            .filter_map(|f| f.path())
            .filter_map(|p| {
                lib.id_for_path(&p)
                    .or_else(|| lib.id_for_path(&p.canonicalize().ok()?))
            })
            .collect();
        drop(lib);
        let outside = files.len() - ids.len();
        if !ids.is_empty() {
            self.play_ids(ids, 0, "Files");
        }
        if outside > 0 {
            let text = if outside == 1 {
                "That song isn’t in your library. Add its folder in Preferences to play it."
                    .to_string()
            } else {
                format!(
                    "{outside} songs aren’t in your library. Add their folder in Preferences to play them."
                )
            };
            self.ui().toast(&text);
        }
    }

    // ---------- brain ----------

    pub fn with_brain<R>(&self, f: impl FnOnce(&Brain) -> R) -> R {
        let lib = self.lib.borrow();
        let stats = self.stats.borrow();
        let favs = self.favs.borrow();
        f(&Brain::new(&lib, &stats, now()).with_favs(&favs))
    }

    pub(crate) fn smart_shuffle(&self, ids: &[i64], after: Option<i64>) -> Vec<i64> {
        let mut rng = self.rng.borrow_mut();
        if self.pref_bool("plain-shuffle") {
            let mut mix: Vec<i64> = ids.iter().copied().filter(|i| Some(*i) != after).collect();
            rng.shuffle(&mut mix);
            return mix;
        }
        self.with_brain(|b| b.smart_shuffle(ids, after, &mut rng))
    }

    pub(crate) fn more_like(&self, queue: &[i64]) -> Vec<i64> {
        let Some(&last) = queue.last() else {
            return vec![];
        };
        let recent: HashSet<i64> = queue.iter().rev().take(200).copied().collect();
        let mut rng = self.rng.borrow_mut();
        let ids = self.with_brain(|b| b.radio(last, 15, &recent, &mut rng));
        self.picked(&ids, last);
        ids
    }

    // ---------- playback helpers ----------

    /// Play a list, from `start`. One song by itself was asked for.
    pub fn play_ids(&self, ids: Vec<i64>, start: usize, source: &str) {
        if ids.len() == 1 {
            return self.play_song(ids, start, source);
        }
        if ids.is_empty() {
            return;
        }
        self.start_queue(&ids, source);
        self.player.play_queue(ids, start);
    }

    /// Someone pressed the song at `start`: play it, and `ids` from there.
    pub fn play_song(&self, ids: Vec<i64>, start: usize, source: &str) {
        if ids.is_empty() {
            return;
        }
        self.start_queue(&ids, source);
        self.player.play_song(ids, start);
    }

    /// What goes with starting any new queue.
    fn start_queue(&self, ids: &[i64], source: &str) {
        self.home_started(ids);
        self.new_company();
        if self.mixes.borrow().iter().any(|m| m.name == source) {
            self.queue_is_raags();
        }
        *self.source.borrow_mut() = source.to_string();
        self.ui().np.new_queue();
    }

    /// Play from a list, or toggle pause if that song is already playing.
    pub fn play_or_toggle(&self, ids: &[i64], start: usize, source: &str) {
        if ids.get(start).copied() == self.player.current() && self.player.current().is_some() {
            self.player.play_pause();
        } else {
            self.play_song(ids.to_vec(), start, source);
        }
    }

    /// Like `play_or_toggle` but for a whole collection's play button.
    pub fn play_collection(&self, ids: &[i64], source: &str) {
        if self.source.borrow().as_str() == source
            && self.player.current().is_some_and(|c| ids.contains(&c))
        {
            self.player.play_pause();
        } else {
            self.play_ids(ids.to_vec(), 0, source);
        }
    }

    pub fn shuffle_ids(&self, ids: &[i64], source: &str) {
        if ids.is_empty() {
            return;
        }
        let mixed = self.smart_shuffle(ids, None);
        self.start_queue(&mixed, source);
        self.queue_is_shuffled();
        self.player.play_shuffled(mixed, ids.to_vec());
    }

    pub fn shuffle_all(&self) {
        let ids: Vec<i64> = self.lib.borrow().visible().map(|t| t.id).collect();
        self.shuffle_ids(&ids, "All Songs");
    }

    pub fn start_radio(&self, seed: i64) {
        let mut ids = vec![seed];
        let mut rng = self.rng.borrow_mut();
        ids.extend(self.with_brain(|b| b.radio(seed, 30, &HashSet::new(), &mut rng)));
        drop(rng);
        let name = self
            .lib
            .borrow()
            .get(seed)
            .map(|t| format!("{} Radio", t.title))
            .unwrap_or_default();
        let picks = ids[1..].to_vec();
        self.play_song(ids, 0, &name);
        self.picked(&picks, seed);
        self.ui().toast("Started a radio of similar songs");
    }

    /// Up Next → Related: songs that go with the one playing, not queued.
    pub fn related_songs(&self, n: usize) -> Vec<i64> {
        let Some(cur) = self.player.current().filter(|id| *id >= 0) else {
            return vec![];
        };
        let queued: HashSet<i64> = self.player.queue().0.into_iter().collect();
        let mut rng = self.rng.borrow_mut();
        self.with_brain(|b| b.radio(cur, n, &queued, &mut rng))
    }

    /// Up Next → Random: a handful from your library, not queued.
    pub fn random_songs(&self, n: usize) -> Vec<i64> {
        let queued: HashSet<i64> = self.player.queue().0.into_iter().collect();
        let mut ids: Vec<i64> = self
            .lib
            .borrow()
            .visible()
            .filter(|t| !t.is_online() && t.duplicate_of.is_none() && !queued.contains(&t.id))
            .map(|t| t.id)
            .collect();
        self.rng.borrow_mut().shuffle(&mut ids);
        ids.truncate(n);
        ids
    }

    /// Play a song now, keeping the queue: it goes in after the current
    /// song and starts.
    pub fn play_now(&self, id: i64) {
        match self.player.queue().1 {
            Some(i) => {
                self.player.enqueue_next(id);
                self.player.jump(i + 1);
            }
            None => self.play_ids(vec![id], 0, "Up Next"),
        }
    }

    /// Add songs after the others you added, with Undo.
    pub fn add_to_queue(&self, ids: &[i64], label: &str) {
        if ids.is_empty() {
            return;
        }
        let at = self.player.enqueue(ids);
        let toast = crate::ui::common::undo_toast(&format!("Added {label} to the queue"));
        self.undo_adding(toast, at, ids);
    }

    /// Put songs right after the playing one, with Undo.
    pub fn play_next(&self, ids: &[i64], label: &str) {
        if ids.is_empty() {
            return;
        }
        let at = self.player.enqueue_next_many(ids);
        let toast = crate::ui::common::undo_toast(&format!("{label} will play next"));
        self.undo_adding(toast, at, ids);
    }

    /// Show `toast`; its button takes the songs added at `at` out again.
    fn undo_adding(&self, toast: adw::Toast, at: usize, ids: &[i64]) {
        let (player, ids) = (self.player.clone(), ids.to_vec());
        toast.connect_button_clicked(move |_| {
            // Only if they're still where they were put.
            for (k, id) in ids.iter().enumerate().rev() {
                if player.queue().0.get(at + k) == Some(id) {
                    player.remove(at + k);
                }
            }
        });
        self.ui().add_toast(toast);
    }

    /// Queue → Clear: the songs you added, with Undo.
    pub fn clear_queue(&self) {
        let gone = self.player.clear_added();
        if gone.is_empty() {
            return;
        }
        let toast = crate::ui::common::undo_toast(&format!(
            "Cleared {} from the queue",
            crate::ui::widgets::plural(gone.len(), "song")
        ));
        let player = self.player.clone();
        toast.connect_button_clicked(move |_| {
            player.enqueue_next_many(&gone);
        });
        self.ui().add_toast(toast);
    }

    /// Take the song `id` at `at` out of the queue, with Undo.
    pub fn remove_from_queue(&self, at: usize, id: i64) {
        let (queue, playing) = self.player.queue();
        // The queue may have moved on since the menu opened.
        if queue.get(at) != Some(&id) {
            return;
        }
        let yours = playing.is_some_and(|p| at > p && at <= p + self.player.added());
        if self.player.remove(at).is_none() {
            return;
        }
        let title = self.lib.borrow().get(id).map(|t| t.title.clone());
        let toast =
            crate::ui::common::undo_toast(&format!("Removed “{}”", title.unwrap_or_default()));
        let player = self.player.clone();
        toast.connect_button_clicked(move |_| player.insert(at, id, yours));
        self.ui().add_toast(toast);
    }

    /// Drag and drop in the queue; Ctrl+Z moves it back.
    pub fn move_in_queue(&self, from: usize, to: usize) {
        self.player.move_item(from, to);
        let (player, after) = (self.player.clone(), self.player.queue().0);
        self.ui().can_undo(move || {
            // Only while the queue is still as the move left it.
            if player.queue().0 == after {
                player.move_item(to, from);
            }
        });
    }

    pub fn set_shuffle(&self, on: bool) {
        self.player.set_shuffle(on);
        self.prefs.set_bool("shuffle", on);
        self.ui().set_modes(self);
        mpris::set_modes(self);
    }

    pub fn toggle_shuffle(&self) {
        let on = !self.player.shuffle();
        self.set_shuffle(on);
    }

    pub fn set_repeat(&self, r: Repeat) {
        self.player.set_repeat(r);
        self.prefs.set_string(
            "repeat",
            match r {
                Repeat::Off => "off",
                Repeat::All => "all",
                Repeat::One => "one",
            },
        );
        self.ui().set_modes(self);
        mpris::set_modes(self);
    }

    /// Play faster or slower, until Raag closes.
    pub fn set_speed(&self, speed: f64) {
        self.player.set_speed(speed);
        self.ui().set_modes(self);
        mpris::set_modes(self);
    }

    pub fn cycle_repeat(&self) {
        let r = match self.player.repeat() {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        };
        self.set_repeat(r);
    }

    pub fn set_autoplay(&self, on: bool) {
        self.player.set_autoplay(on);
        self.set_pref_bool("autoplay", on);
    }

    pub fn set_volume(&self, v: f64) {
        self.player.set_volume(v);
        self.prefs
            .set_double("volume", (v * 1000.0).round() / 1000.0);
    }

    // ---------- player events ----------

    pub(crate) fn on_player_event(self: &Rc<Self>, ev: &PlayerEvent) {
        match ev {
            PlayerEvent::Spectrum {
                running_time,
                magnitudes,
            } => {
                self.vibe.push_spectrum(*running_time, magnitudes.clone());
            }
            PlayerEvent::TrackChanged(id) => self.on_track_changed(*id),
            PlayerEvent::State(s) => self.on_state(*s),
            PlayerEvent::Position { pos_ms, dur_ms } => {
                // Playing in the background: nothing to show.
                if self.ui().window.is_visible() {
                    self.ui().set_position(*pos_ms, *dur_ms);
                    self.vibe.pos.set(*pos_ms);
                    self.update_spectrum();
                    if self.vibe.motion.get() {
                        let heard = self.following.get() != super::Follow::Off;
                        if heard {
                            self.vibe.tick(glib::monotonic_time());
                        }
                        crate::ui::eq::step(heard.then(|| self.vibe.little_bars()));
                    }
                }
                if let Some(m) = self.mpris.borrow().as_ref() {
                    m.set_position(mpris_server::Time::from_millis(*pos_ms as i64));
                }
                if now() - self.last_save.get() > 10 {
                    self.save_session();
                }
            }
            PlayerEvent::Seeked(ms) => mpris::seeked(self, *ms),
            PlayerEvent::Volume(v) => {
                self.ui().bar.show_volume(*v);
                self.ui().np.show_volume(*v);
                mpris::set_volume(self, *v);
                if let Some(p) = self.output_panel.borrow().as_ref() {
                    p.show_volume(*v);
                }
            }
            PlayerEvent::Level(l, r) => {
                if let Some(p) = self.output_panel.borrow().as_ref() {
                    p.set_levels(*l, *r);
                }
            }
            PlayerEvent::QueueChanged => {
                self.ui().np.refresh_queue(self);
                self.hear_shapes();
            }
            PlayerEvent::Finished { .. } if crate::debug::active() => {}
            // Streams aren't part of the library's listening history.
            PlayerEvent::Finished { id, .. } if *id < 0 => {}
            PlayerEvent::Finished {
                id,
                listened_ms,
                length_ms,
                completed,
                skipped,
                asked,
            } => {
                self.home_outcome(*id, *completed, *skipped);
                let play = PlayRow {
                    track_id: *id,
                    ts: now(),
                    listened_ms: *listened_ms,
                    completed: *completed,
                    skipped: *skipped,
                };
                self.db
                    .insert_play(&play, *length_ms, self.whose_idea(*asked));
                self.stats.borrow_mut().add(&play);
                self.mind_skips(*id, *completed, *skipped);
            }
            PlayerEvent::LastSongEnded => self.slept(),
            PlayerEvent::Error(e) => self.ui().toast(e),
            PlayerEvent::CantPlay { id, missing } => {
                let title = self
                    .lib
                    .borrow()
                    .get(*id)
                    .map(|t| t.title.clone())
                    .unwrap_or_else(|| "this song".into());
                if *missing {
                    self.ui().toast(&format!(
                        "Couldn’t find “{title}”: its file was moved or deleted"
                    ));
                    // Take it out of the library (and find it if it moved).
                    self.scan();
                } else {
                    self.ui().toast(&format!("Couldn’t play “{title}”"));
                }
            }
        }
    }

    pub(crate) fn vibe_palette_target(&self) -> Palette {
        self.player
            .current()
            .and_then(|id| self.lib.borrow().get(id).map(|t| t.palette))
            .unwrap_or_default()
    }

    pub(crate) fn on_track_changed(self: &Rc<Self>, id: Option<i64>) {
        if let Some(id) = id {
            self.note_whose_idea(id);
        }
        let track: Option<Track> = id.and_then(|id| self.lib.borrow().get(id).cloned());
        match &track {
            Some(t) => {
                self.vibe.set_palette(t.palette);
                // Decode the big cover off the main thread; skip if the song
                // changed again before it was ready.
                let rx = self.covers.now_playing(t);
                let (ctx, id) = (self.clone(), t.id);
                glib::spawn_future_local(async move {
                    if let Ok((full, blur)) = rx.recv().await
                        && ctx.player.current() == Some(id)
                    {
                        ctx.vibe.set_cover(full, blur);
                    }
                });
                self.apply_accent(t.palette);
                self.notify(t);
                self.lyrics_for_playing(t);
            }
            None => self.vibe.set_cover(None, None),
        }
        self.vibe.new_song();
        // First, so the lyrics are placed right away when that's known.
        self.hear();
        self.ui().set_track(self, track.as_ref());
        self.background_status();
        self.emit_now();
        mpris::set_track(self, track.as_ref());
        self.save_session();
    }

    pub(crate) fn on_state(self: &Rc<Self>, s: PlayState) {
        let playing = s == PlayState::Playing;
        self.vibe.set_playing(playing);
        self.ui().set_playing(playing);
        self.emit_now();
        mpris::set_state(self, s);
        if playing {
            if self.inhibit.get().is_none() {
                let win = self.ui().window.clone();
                let cookie = self.app.inhibit(
                    Some(&win),
                    gtk::ApplicationInhibitFlags::SUSPEND,
                    Some("Playing music"),
                );
                // 0 means the session can't inhibit (e.g. no session manager).
                if cookie > 0 {
                    self.inhibit.set(Some(cookie));
                }
            }
        } else if let Some(cookie) = self.inhibit.take() {
            self.app.uninhibit(cookie);
        }
        self.save_session();
    }

    /// Tint accent and surfaces from the album (oklch with the album's hue,
    /// fixed lightness/chroma), or fall back to ink.
    pub(crate) fn apply_accent(&self, p: Palette) {
        if !self.vibe.match_colors.get() {
            self.accent.load_from_string("");
            return;
        }
        let t = p.accent;
        let t2 = p.second;
        let hex = color::hex;
        let c = |l: f32, ch: f32| hex(color::tint(t, l, ch));
        let c2 = |l: f32, ch: f32| hex(color::tint(t2, l, ch));
        let css = format!(
            ":root {{
                --accent-color: {accent_d};
                --accent-bg-color: {accent_bg};
                --accent-fg-color: #ffffff;
                --window-bg-color: {win};
                --view-bg-color: {view};
                --headerbar-bg-color: {head};
                --sidebar-bg-color: {side};
                --popover-bg-color: {pop};
                --dialog-bg-color: {win};
            }}
            .pbar {{ background-image: linear-gradient(90deg, {pb1}, {pb2} 55%, {head}); }}",
            accent_d = c(0.84, 0.12),
            accent_bg = c(0.5, 0.16),
            win = c(0.21, 0.035),
            view = c(0.18, 0.03),
            head = c(0.23, 0.045),
            side = c(0.25, 0.055),
            pop = c(0.29, 0.05),
            pb1 = c(0.32, 0.09),
            pb2 = c2(0.26, 0.05),
        );
        self.accent.load_from_string(&css);
    }

    pub(crate) fn notify(&self, t: &Track) {
        let win = &self.ui().window;
        if win.is_active() || !self.pref_bool("notify") {
            return;
        }
        let n = gio::Notification::new(&t.title);
        n.set_body(Some(&t.artist_line()));
        if let Some(key) = &t.cover_key {
            n.set_icon(&gio::FileIcon::new(&gio::File::for_path(
                self.covers.path(key, 256),
            )));
        }
        n.set_default_action("app.raise");
        self.app.send_notification(Some("now-playing"), &n);
    }

    // ---------- session ----------

    pub fn save_session(&self) {
        self.last_save.set(now());
        if crate::debug::active() {
            return;
        }
        let (queue, index) = self.player.queue();
        let Some(index) = index else { return };
        // Keep a window around the current song so huge queues stay cheap.
        let start = index.saturating_sub(100);
        let end = (index + 400).min(queue.len());
        let ids: Vec<String> = queue[start..end].iter().map(|i| i.to_string()).collect();
        self.db.set_settings(&[
            ("session.queue", &ids.join(",")),
            ("session.index", &(index - start).to_string()),
            ("session.pos", &self.player.position_ms().to_string()),
            ("session.added", &self.player.added().to_string()),
            ("session.source", &self.source.borrow()),
        ]);
    }

    pub(crate) fn restore_session(&self) {
        let Some(q) = self.db.setting("session.queue") else {
            return;
        };
        let lib = self.lib.borrow();
        let index: usize = self
            .db
            .setting("session.index")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let pos: u64 = self
            .db
            .setting("session.pos")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let all: Vec<i64> = q.split(',').filter_map(|s| s.parse().ok()).collect();
        if index >= all.len() {
            return;
        }
        // The songs you added that are still in the library.
        let added: usize = self
            .db
            .setting("session.added")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let added = all[index + 1..]
            .iter()
            .take(added)
            .filter(|id| lib.get(**id).is_some())
            .count();
        let Some((ids, new_index)) = still_there(&all, index, |id| lib.get(id).is_some()) else {
            return;
        };
        drop(lib);
        self.queue_is_from_before();
        self.player.restore(ids, new_index, pos);
        self.player.set_added(added);
    }
}

/// A saved queue without the songs that are gone, and where the one that was
/// playing is in it now. (It may be in there more than once.)
fn still_there(
    all: &[i64],
    index: usize,
    known: impl Fn(i64) -> bool,
) -> Option<(Vec<i64>, usize)> {
    if !known(*all.get(index)?) {
        return None;
    }
    let before = all[..index].iter().filter(|id| known(**id)).count();
    let ids = all.iter().copied().filter(|id| known(*id)).collect();
    Some((ids, before))
}

#[cfg(test)]
mod tests {
    use super::still_there;

    #[test]
    fn a_saved_queue_comes_back_at_the_same_place() {
        let known = |id: i64| id != 9;
        // Song 1 twice: the second one was playing.
        assert_eq!(
            still_there(&[1, 9, 2, 1, 3], 3, known),
            Some((vec![1, 2, 1, 3], 2))
        );
        assert_eq!(still_there(&[1, 9], 1, known), None);
        assert_eq!(still_there(&[1], 4, known), None);
    }
}
