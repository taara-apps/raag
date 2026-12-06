//! Widgets that react to the current song, favourites and downloads.

use super::*;

impl Ctx {
    // ---------- watchers (rows that react to the current song / hearts) ----------

    /// Call `f` now and whenever the current song or play state changes,
    /// for as long as `widget` lives.
    pub fn watch_now(
        &self,
        widget: &impl IsA<gtk::Widget>,
        f: impl Fn(&gtk::Widget, Option<i64>, bool) + 'static,
    ) {
        let w = widget.upcast_ref::<gtk::Widget>();
        f(
            w,
            self.player.current(),
            self.player.state() == PlayState::Playing,
        );
        self.now_watchers
            .borrow_mut()
            .push((w.downgrade(), Box::new(f)));
    }

    pub(crate) fn emit_now(&self) {
        let cur = self.player.current();
        let playing = self.player.state() == PlayState::Playing;
        // The list is taken out while calling, so a watcher may add another
        // (a widget it builds); those were already told when they joined.
        let mut watchers = std::mem::take(&mut *self.now_watchers.borrow_mut());
        watchers.retain(|(w, f)| match w.upgrade() {
            Some(w) => {
                f(&w, cur, playing);
                true
            }
            None => false,
        });
        let mut list = self.now_watchers.borrow_mut();
        watchers.append(&mut list);
        *list = watchers;
    }

    pub fn watch_fav(
        &self,
        widget: &impl IsA<gtk::Widget>,
        id: i64,
        f: impl Fn(&gtk::Widget, bool) + 'static,
    ) {
        let w = widget.upcast_ref::<gtk::Widget>();
        f(w, self.is_fav(id));
        self.fav_watchers.borrow_mut().push((
            w.downgrade(),
            Some(id),
            Box::new(move |w, _, on| f(w, on)),
        ));
    }

    /// For a widget that shows different songs over time (a reused list
    /// row): told about every favourite change, with the song's id.
    pub fn watch_any_fav(
        &self,
        widget: &impl IsA<gtk::Widget>,
        f: impl Fn(&gtk::Widget, i64, bool) + 'static,
    ) {
        self.fav_watchers.borrow_mut().push((
            widget.upcast_ref::<gtk::Widget>().downgrade(),
            None,
            Box::new(f),
        ));
    }
}
