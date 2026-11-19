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
        self.playlists_changed_home(true);
    }

    /// `home`: also rebuild Home's quick picks (not at startup, where the
    /// library refresh right after builds Home anyway).
    pub(crate) fn playlists_changed_home(self: &Rc<Self>, home: bool) {
        let names: Vec<(i64, String)> = self
            .playlists
            .borrow()
            .iter()
            .map(|p| (p.id, p.name.clone()))
            .collect();
        crate::ui::widgets::set_playlist_menu(names);
        self.ui().sidebar.refresh_playlists(self);
        if home {
            self.ui().refresh_home_later(self);
        }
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
        }
        self.playlists_changed();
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
        let Some((name, added)) = self.add_to_playlist_quietly(id, ids) else {
            return;
        };
        if added == 0 {
            self.ui().toast(&format!("Already in “{name}”"));
        } else {
            self.ui().toast(&if added == 1 {
                format!("Added to “{name}”")
            } else {
                format!("Added {added} songs to “{name}”")
            });
        }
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
        let toast = adw::Toast::builder()
            .title(glib::markup_escape_text(&format!("Removed from “{name}”")))
            .button_label("Undo")
            .timeout(5)
            .build();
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

    /// Drag and drop: move a song from one position to another.
    pub fn move_in_playlist(self: &Rc<Self>, id: i64, from_path: &str, to_path: &str) {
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
    }

    pub fn rename_playlist(self: &Rc<Self>, id: i64, name: &str) {
        if let Some(p) = self.playlists.borrow_mut().iter_mut().find(|p| p.id == id) {
            p.name = name.to_string();
        }
        self.db.rename_playlist(id, name);
        self.playlists_changed();
        self.ui().playlist_renamed(self, id, name);
    }

    pub fn delete_playlist(self: &Rc<Self>, id: i64) {
        let Some(gone) = self.playlist(id) else {
            return;
        };
        self.playlists.borrow_mut().retain(|p| p.id != id);
        self.db.delete_playlist(id);
        self.ui().playlist_deleted(id);
        self.playlists_changed();
        let toast = adw::Toast::builder()
            .title(glib::markup_escape_text(&format!(
                "Deleted “{}”",
                gone.name
            )))
            .button_label("Undo")
            .timeout(6)
            .build();
        let ctx = self.clone();
        toast.connect_button_clicked(move |_| {
            if let Some(new_id) = ctx.db.create_playlist(&gone.name, now()) {
                ctx.db.set_playlist_tracks(new_id, &gone.paths);
                ctx.playlists.borrow_mut().push(Playlist {
                    id: new_id,
                    ..gone.clone()
                });
                ctx.playlists_changed();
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

    pub fn toggle_fav(self: &Rc<Self>, id: i64) {
        let Some(path) = self
            .lib
            .borrow()
            .get(id)
            .and_then(|t| t.path.to_str().map(str::to_string))
        else {
            return;
        };
        let on = !self.favs.borrow().contains(&path);
        if on {
            self.favs.borrow_mut().insert(path.clone());
        } else {
            self.favs.borrow_mut().remove(&path);
        }
        self.db.set_fav(&path, on, now());
        self.fav_watchers
            .borrow_mut()
            .retain(|(w, wid, f)| match w.upgrade() {
                Some(w) => {
                    if wid.is_none_or(|w| w == id) {
                        f(&w, id, on);
                    }
                    true
                }
                None => false,
            });
        self.ui().on_favs_changed(self);
    }
}
