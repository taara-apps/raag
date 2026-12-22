//! Your playlists and favourites.

use super::*;

impl Ctx {
    // ---------- playlists ----------

    pub fn playlist(&self, id: i64) -> Option<Playlist> {
        self.playlists.borrow().iter().find(|p| p.id == id).cloned()
    }

    /// The songs of a playlist that are in the library, in order.
    pub fn playlist_ids(&self, p: &Playlist) -> Vec<i64> {
        let lib = self.lib.borrow();
        p.paths
            .iter()
            .filter_map(|path| lib.id_for_path(std::path::Path::new(path)))
            .collect()
    }

    /// Call `f` whenever any playlist changes, for as long as `widget` lives.
    pub fn watch_playlists(
        &self,
        widget: &impl IsA<gtk::Widget>,
        f: impl Fn(&gtk::Widget) + 'static,
    ) {
        self.playlist_watchers
            .borrow_mut()
            .push((widget.upcast_ref::<gtk::Widget>().downgrade(), Box::new(f)));
    }

    pub(crate) fn playlists_changed(self: &Rc<Self>) {
        let names: Vec<(i64, String)> = self
            .playlists
            .borrow()
            .iter()
            .map(|p| (p.id, p.name.clone()))
            .collect();
        crate::ui::menus::set_playlists(names);
        self.ui().sidebar.refresh_playlists(self);
        let live: Vec<(gtk::Widget, usize)> = {
            let mut ws = self.playlist_watchers.borrow_mut();
            ws.retain(|(w, _)| w.upgrade().is_some());
            ws.iter()
                .enumerate()
                .filter_map(|(i, (w, _))| Some((w.upgrade()?, i)))
                .collect()
        };
        for (w, i) in live {
            let ws = self.playlist_watchers.borrow();
            if let Some((_, f)) = ws.get(i) {
                f(&w);
            }
        }
    }

    pub(crate) fn save_playlist(self: &Rc<Self>, id: i64) {
        if let Some(p) = self.playlist(id) {
            self.db.set_playlist_tracks(id, &p.paths);
            self.write_playlist_file(&p);
        }
        self.playlists_changed();
    }

    // ---------- playlist files (.m3u8) ----------

    /// Where playlists are kept as `.m3u8` files: Raag's data folder.
    pub(crate) fn playlists_dir(&self) -> std::path::PathBuf {
        self.paths
            .db
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .join("playlists")
    }

    /// A playlist's file (named after it; two with one name get the id).
    fn playlist_file(&self, p: &Playlist) -> std::path::PathBuf {
        let mut files = self.playlist_files();
        // One that was just taken out of the list still has its name.
        let gone = || format!("{}.m3u8", crate::library::m3u::file_stem(&p.name));
        files
            .remove(&p.id)
            .unwrap_or_else(|| self.playlists_dir().join(gone()))
    }

    /// Every playlist's file.
    fn playlist_files(&self) -> std::collections::HashMap<i64, std::path::PathBuf> {
        let lists = self.playlists.borrow();
        let names: Vec<(i64, &str)> = lists.iter().map(|p| (p.id, p.name.as_str())).collect();
        let dir = self.playlists_dir();
        let files = crate::library::m3u::files(&names);
        files.into_iter().map(|(i, f)| (i, dir.join(f))).collect()
    }

    /// A playlist went or got another name: one that had to share its name
    /// may have it to itself now, and its file follows.
    fn rename_files_from(&self, before: &std::collections::HashMap<i64, std::path::PathBuf>) {
        for (id, now) in self.playlist_files() {
            if let Some(old) = before.get(&id)
                && *old != now
                && !now.exists()
            {
                let _ = std::fs::rename(old, &now);
            }
        }
    }

    /// The `.m3u8` text of a playlist.
    pub(crate) fn playlist_text(&self, p: &Playlist) -> String {
        use crate::library::m3u::{Entry, write};
        let lib = self.lib.borrow();
        let info: Vec<(String, String, u64)> = p
            .paths
            .iter()
            .map(|path| {
                match lib
                    .id_for_path(std::path::Path::new(path))
                    .and_then(|id| lib.get(id))
                {
                    Some(t) => (t.title.clone(), t.artist_line(), t.duration_ms),
                    None => (
                        std::path::Path::new(path)
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        String::new(),
                        0,
                    ),
                }
            })
            .collect();
        let entries: Vec<Entry> = p
            .paths
            .iter()
            .zip(&info)
            .map(|(path, (title, artist, ms))| Entry {
                path,
                title,
                artist,
                duration_ms: *ms,
            })
            .collect();
        write(&p.name, &entries)
    }

    fn write_playlist_file(&self, p: &Playlist) {
        let file = self.playlist_file(p);
        let result = std::fs::create_dir_all(self.playlists_dir())
            .and_then(|_| crate::library::m3u::save(&file, &self.playlist_text(p)));
        if let Err(e) = result {
            crate::log::warn(&format!("couldn't save {}: {e}", file.display()));
        }
    }

    /// At startup: the files are the playlists. One edited by another app
    /// wins; one without a file gets one; a new file becomes a playlist.
    pub(crate) fn sync_playlist_files(self: &Rc<Self>) {
        use crate::library::m3u::parse;
        let dir = self.playlists_dir();
        let mut known = std::collections::HashSet::new();
        let lists = self.playlists.borrow().clone();
        for p in &lists {
            let file = self.playlist_file(p);
            known.insert(file.clone());
            match std::fs::read_to_string(&file) {
                Ok(text) => {
                    let (_, paths) = parse(&text, &dir);
                    if paths != p.paths {
                        self.db.set_playlist_tracks(p.id, &paths);
                        if let Some(q) = self
                            .playlists
                            .borrow_mut()
                            .iter_mut()
                            .find(|q| q.id == p.id)
                        {
                            q.paths = paths;
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.write_playlist_file(p),
                // There, but unreadable: not ours to write over.
                Err(e) => crate::log::warn(&format!("couldn't read {}: {e}", file.display())),
            }
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return;
        };
        for e in entries.filter_map(Result::ok) {
            let path = e.path();
            let m3u = path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("m3u8") || x.eq_ignore_ascii_case("m3u"));
            if !m3u || known.contains(&path) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let (name, paths) = parse(&text, &dir);
            let name = name.unwrap_or_else(|| {
                path.file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Playlist".into())
            });
            // One Raag once wrote under another name, of a playlist it has.
            let same = |p: &Playlist| p.name == name && p.paths == paths;
            if self.playlists.borrow().iter().any(same) {
                let _ = std::fs::remove_file(&path);
                continue;
            }
            if let Some(id) = self.db.create_playlist(&name, now()) {
                self.db.set_playlist_tracks(id, &paths);
                self.playlists
                    .borrow_mut()
                    .push(Playlist { id, name, paths });
                crate::log::info(&format!("playlist found: {}", path.display()));
            }
        }
    }

    /// Export…: a copy of the playlist's file wherever you choose.
    pub fn export_playlist(self: &Rc<Self>, id: i64) {
        let Some(p) = self.playlist(id) else { return };
        let text = self.playlist_text(&p);
        let dialog = gtk::FileDialog::builder()
            .title("Export Playlist")
            .initial_name(format!("{}.m3u8", crate::library::m3u::file_stem(&p.name)))
            .modal(true)
            .build();
        let c = self.clone();
        dialog.save(
            Some(&self.ui().window),
            gio::Cancellable::NONE,
            move |res| {
                let Ok(file) = res else { return };
                match file.replace_contents(
                    text.as_bytes(),
                    None,
                    false,
                    gio::FileCreateFlags::REPLACE_DESTINATION,
                    gio::Cancellable::NONE,
                ) {
                    Ok(_) => c.ui().toast(&format!("Exported “{}”", p.name)),
                    Err(e) => c
                        .ui()
                        .toast(&format!("Couldn’t export the playlist: {}", e.message())),
                }
            },
        );
    }

    /// Paths of local songs (streams can't go in a playlist).
    pub(crate) fn paths_of(&self, ids: &[i64]) -> Vec<String> {
        let lib = self.lib.borrow();
        ids.iter()
            .filter_map(|id| lib.get(*id))
            .filter(|t| !t.is_online())
            .map(|t| t.path.to_string_lossy().into_owned())
            .collect()
    }

    pub fn create_playlist(self: &Rc<Self>, name: &str, ids: &[i64]) -> Option<i64> {
        let id = self.db.create_playlist(name, now())?;
        let paths = self.paths_of(ids);
        self.playlists.borrow_mut().push(Playlist {
            id,
            name: name.to_string(),
            paths: paths.clone(),
        });
        self.db.set_playlist_tracks(id, &paths);
        if let Some(p) = self.playlist(id) {
            self.write_playlist_file(&p);
        }
        self.playlists_changed();
        self.ui().toast(&if paths.is_empty() {
            format!("Made “{name}”")
        } else {
            format!(
                "Made “{name}” with {}",
                crate::ui::widgets::plural(paths.len(), "song")
            )
        });
        Some(id)
    }

    pub fn add_to_playlist(self: &Rc<Self>, id: i64, ids: &[i64]) {
        let before = self.playlist(id).map(|p| p.paths);
        let Some((name, added)) = self.add_to_playlist_quietly(id, ids) else {
            return;
        };
        if added == 0 {
            self.ui().toast(&format!("Already in “{name}”"));
            return;
        }
        let title = if added == 1 {
            format!("Added to “{name}”")
        } else {
            format!("Added {added} songs to “{name}”")
        };
        self.toast_undo_playlist(id, &title, before);
    }

    /// How many of `ids` (your files) are in playlist `id`, of how many.
    pub fn in_playlist(&self, id: i64, ids: &[i64]) -> (usize, usize) {
        let paths = self.paths_of(ids);
        let n = self
            .playlist(id)
            .map_or(0, |p| paths.iter().filter(|x| p.paths.contains(x)).count());
        (n, paths.len())
    }

    /// PlaylistPicker: all of `ids` already in the playlist → take them
    /// out; otherwise put the missing ones in. A toast with Undo says which.
    pub fn toggle_in_playlist(self: &Rc<Self>, id: i64, ids: &[i64]) {
        let (n, of) = self.in_playlist(id, ids);
        if of == 0 {
            return;
        }
        if n < of {
            return self.add_to_playlist(id, ids);
        }
        let before = self.playlist(id).map(|p| p.paths);
        let paths: std::collections::HashSet<String> = self.paths_of(ids).into_iter().collect();
        let name = {
            let mut lists = self.playlists.borrow_mut();
            let Some(p) = lists.iter_mut().find(|p| p.id == id) else {
                return;
            };
            p.paths.retain(|x| !paths.contains(x));
            p.name.clone()
        };
        self.save_playlist(id);
        let title = if of == 1 {
            format!("Removed from “{name}”")
        } else {
            format!("Removed {of} songs from “{name}”")
        };
        self.toast_undo_playlist(id, &title, before);
    }

    /// A toast whose Undo puts playlist `id` back as it was (`before`).
    fn toast_undo_playlist(self: &Rc<Self>, id: i64, title: &str, before: Option<Vec<String>>) {
        let toast = crate::ui::common::undo_toast(title);
        let ctx = self.clone();
        toast.connect_button_clicked(move |_| {
            let Some(before) = before.clone() else { return };
            if let Some(p) = ctx.playlists.borrow_mut().iter_mut().find(|p| p.id == id) {
                p.paths = before;
            }
            ctx.save_playlist(id);
        });
        self.ui().add_toast(toast);
    }

    /// Add songs without a toast; returns the playlist's name and how many
    /// were new to it.
    pub fn add_to_playlist_quietly(
        self: &Rc<Self>,
        id: i64,
        ids: &[i64],
    ) -> Option<(String, usize)> {
        let new = self.paths_of(ids);
        let (name, added) = {
            let mut lists = self.playlists.borrow_mut();
            let p = lists.iter_mut().find(|p| p.id == id)?;
            let fresh: Vec<String> = new.into_iter().filter(|x| !p.paths.contains(x)).collect();
            p.paths.extend(fresh.iter().cloned());
            (p.name.clone(), fresh.len())
        };
        if added > 0 {
            self.save_playlist(id);
        }
        Some((name, added))
    }

    /// Remove songs, with one Undo for all of them.
    pub fn remove_songs_from_playlist(self: &Rc<Self>, id: i64, ids: &[i64]) {
        let paths: std::collections::HashSet<String> = {
            let lib = self.lib.borrow();
            ids.iter()
                .filter_map(|i| lib.get(*i))
                .map(|t| t.path.to_string_lossy().into_owned())
                .collect()
        };
        let (name, before) = {
            let mut lists = self.playlists.borrow_mut();
            let Some(p) = lists.iter_mut().find(|p| p.id == id) else {
                return;
            };
            let before = p.paths.clone();
            p.paths.retain(|x| !paths.contains(x));
            if p.paths.len() == before.len() {
                return;
            }
            (p.name.clone(), before)
        };
        let n = before.len() - self.playlist(id).map_or(0, |p| p.paths.len());
        self.save_playlist(id);
        let toast = crate::ui::common::undo_toast(&format!(
            "Removed {} from “{name}”",
            crate::ui::widgets::plural(n, "song")
        ));
        let ctx = self.clone();
        toast.connect_button_clicked(move |_| {
            if let Some(p) = ctx.playlists.borrow_mut().iter_mut().find(|p| p.id == id) {
                p.paths = before.clone();
            }
            ctx.save_playlist(id);
        });
        self.ui().add_toast(toast);
    }

    /// Remove a song, with Undo.
    pub fn remove_from_playlist(self: &Rc<Self>, id: i64, path: &str) {
        let (name, at) = {
            let mut lists = self.playlists.borrow_mut();
            let Some(p) = lists.iter_mut().find(|p| p.id == id) else {
                return;
            };
            let Some(at) = p.paths.iter().position(|x| x == path) else {
                return;
            };
            p.paths.remove(at);
            (p.name.clone(), at)
        };
        self.save_playlist(id);
        let toast = crate::ui::common::undo_toast(&format!("Removed from “{name}”"));
        let (ctx, path) = (self.clone(), path.to_string());
        toast.connect_button_clicked(move |_| {
            if let Some(p) = ctx.playlists.borrow_mut().iter_mut().find(|p| p.id == id) {
                let at = at.min(p.paths.len());
                p.paths.insert(at, path.clone());
            }
            ctx.save_playlist(id);
        });
        self.ui().add_toast(toast);
    }

    /// Drag and drop: move a song to another's place. Ctrl+Z puts it back.
    pub fn move_in_playlist(self: &Rc<Self>, id: i64, from_path: &str, to_path: &str) {
        let Some(was) = self.playlist(id).map(|p| p.paths.clone()) else {
            return;
        };
        {
            let mut lists = self.playlists.borrow_mut();
            let Some(p) = lists.iter_mut().find(|p| p.id == id) else {
                return;
            };
            let (Some(from), Some(to)) = (
                p.paths.iter().position(|x| x == from_path),
                p.paths.iter().position(|x| x == to_path),
            ) else {
                return;
            };
            let item = p.paths.remove(from);
            p.paths.insert(to, item);
        }
        self.save_playlist(id);
        let moved = self.playlist(id).map(|p| p.paths.clone());
        let c = self.clone();
        self.ui().can_undo(move || {
            // Only while the playlist is still as the move left it.
            if c.playlist(id).map(|p| p.paths.clone()) != moved {
                return;
            }
            if let Some(p) = c.playlists.borrow_mut().iter_mut().find(|p| p.id == id) {
                p.paths = was.clone();
            }
            c.save_playlist(id);
        });
    }

    pub fn rename_playlist(self: &Rc<Self>, id: i64, name: &str) {
        let before = self.playlist_files();
        if let Some(p) = self.playlists.borrow_mut().iter_mut().find(|p| p.id == id) {
            p.name = name.to_string();
        }
        self.db.rename_playlist(id, name);
        self.rename_files_from(&before);
        if let Some(p) = self.playlist(id) {
            self.write_playlist_file(&p);
        }
        self.playlists_changed();
        self.ui().playlist_renamed(id, name);
    }

    pub fn delete_playlist(self: &Rc<Self>, id: i64) {
        let Some(gone) = self.playlist(id) else {
            return;
        };
        let before = self.playlist_files();
        let _ = std::fs::remove_file(self.playlist_file(&gone));
        self.playlists.borrow_mut().retain(|p| p.id != id);
        self.rename_files_from(&before);
        self.db.delete_playlist(id);
        self.ui().playlist_deleted(id);
        self.playlists_changed();
        let toast = crate::ui::common::undo_toast(&format!("Deleted “{}”", gone.name));
        let ctx = self.clone();
        toast.connect_button_clicked(move |_| {
            if let Some(new_id) = ctx.db.create_playlist(&gone.name, now()) {
                ctx.playlists.borrow_mut().push(Playlist {
                    id: new_id,
                    ..gone.clone()
                });
                ctx.save_playlist(new_id);
            }
        });
        self.ui().add_toast(toast);
    }

    // ---------- favourites ----------

    pub fn is_fav(&self, id: i64) -> bool {
        let lib = self.lib.borrow();
        lib.get(id)
            .and_then(|t| t.path.to_str())
            .is_some_and(|p| self.favs.borrow().contains(p))
    }

    pub fn fav_ids(&self) -> Vec<i64> {
        let favs = self.favs.borrow();
        self.lib
            .borrow()
            .visible()
            .filter(|t| t.path.to_str().is_some_and(|p| favs.contains(p)))
            .map(|t| t.id)
            .collect()
    }

    /// Whether there's anything in Favourites.
    pub fn has_favs(&self) -> bool {
        let favs = self.favs.borrow();
        !favs.is_empty()
            && self
                .lib
                .borrow()
                .visible()
                .any(|t| t.path.to_str().is_some_and(|p| favs.contains(p)))
    }

    pub fn toggle_fav(self: &Rc<Self>, id: i64) {
        self.set_favs(&[id], !self.is_fav(id));
    }

    /// Make these songs favourites, or not any more: saved together, and
    /// what lists favourites is told once.
    pub fn set_favs(self: &Rc<Self>, ids: &[i64], on: bool) {
        let songs: Vec<(i64, String)> = {
            let lib = self.lib.borrow();
            ids.iter()
                .filter_map(|id| Some((*id, lib.get(*id)?.path.to_str()?.to_string())))
                .collect()
        };
        if songs.is_empty() {
            return;
        }
        let _ = self.db.begin();
        for (_, path) in &songs {
            if on {
                self.favs.borrow_mut().insert(path.clone());
            } else {
                self.favs.borrow_mut().remove(path);
            }
            self.db.set_fav(path, on, now());
        }
        let _ = self.db.commit();
        self.fav_watchers.borrow_mut().retain(|(w, wid, f)| {
            let Some(w) = w.upgrade() else { return false };
            for (id, _) in &songs {
                if wid.is_none_or(|w| w == *id) {
                    f(&w, *id, on);
                }
            }
            true
        });
        self.ui().on_favs_changed(self);
    }
}
