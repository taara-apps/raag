//! The company Raag keeps: what it says about you and a song, and changing
//! direction when you skip. All from your own listening, on this computer.

use super::*;
use crate::library::db::PickedBy;
use crate::smart::steer::Mood;
use crate::smart::story::Story;

/// What Raag is minding in the queue that's playing.
#[derive(Default)]
pub(crate) struct Company {
    mood: RefCell<Mood>,
    /// Songs Raag put in the queue, with the song each was picked to follow.
    picked: RefCell<std::collections::HashMap<i64, i64>>,
    /// The queue is a shuffle, so its order is Raag's too.
    shuffled: Cell<bool>,
    /// The songs themselves are Raag's idea: a mix, or a shelf on Home.
    ideas: Cell<bool>,
    /// The queue is from last time: whose idea it was isn't known.
    from_before: Cell<bool>,
    /// Whose idea the playing song was, if it wasn't asked for itself.
    came_by: Cell<Option<PickedBy>>,
}

impl Ctx {
    /// A new queue: whatever the last one was like doesn't matter.
    pub(crate) fn new_company(&self) {
        self.company.mood.borrow_mut().clear();
        self.company.picked.borrow_mut().clear();
        self.company.shuffled.set(false);
        self.company.ideas.set(false);
        self.company.from_before.set(false);
    }

    /// The playing queue is one of Raag's own.
    pub(crate) fn queue_is_raags(&self) {
        self.company.ideas.set(true);
    }

    pub(crate) fn queue_is_from_before(&self) {
        self.company.from_before.set(true);
    }

    /// `id` starts. Worked out now, not when it ends: by then a new queue
    /// may have taken over.
    pub(crate) fn note_whose_idea(&self, id: i64) {
        let c = &self.company;
        let shuffled = c.shuffled.get() || self.player.shuffle();
        c.came_by.set(whose_idea(
            c.picked.borrow().contains_key(&id) || c.ideas.get(),
            c.from_before.get(),
            shuffled,
        ));
    }

    /// Whose idea the song that just ended was.
    pub(crate) fn whose_idea(&self, asked: bool) -> Option<PickedBy> {
        if asked {
            Some(PickedBy::You)
        } else {
            self.company.came_by.get()
        }
    }

    pub(crate) fn queue_is_shuffled(&self) {
        self.company.shuffled.set(true);
    }

    /// Raag chose `ids` to follow `seed`.
    pub(crate) fn picked(&self, ids: &[i64], seed: i64) {
        let mut p = self.company.picked.borrow_mut();
        p.extend(ids.iter().map(|id| (*id, seed)));
    }

    /// Your history with a song.
    pub fn story(&self, id: i64) -> Story {
        Story::new(&self.db.plays_of(id), now())
    }

    /// One line for the song that just started, when there's something to
    /// say: a moment between you and it, or why Raag picked it.
    pub fn moment(&self, t: &Track) -> Option<String> {
        if t.is_online() {
            return None;
        }
        let all = self.stats.borrow().total();
        self.story(t.id)
            .moment(now(), all)
            .or_else(|| self.why_picked(t.id))
    }

    /// "You play it with “Song”", for a song Raag put in the queue.
    pub fn why_picked(&self, id: i64) -> Option<String> {
        let seed = *self.company.picked.borrow().get(&id)?;
        let (lib, stats) = (self.lib.borrow(), self.stats.borrow());
        Brain::quick(&lib, &stats, now()).why(seed, id)
    }

    /// The song you most often play along with this one.
    pub fn goes_with(&self, id: i64) -> Option<String> {
        let stats = self.stats.borrow();
        let lib = self.lib.borrow();
        let linked = stats.linked(id);
        let (with, _) = linked
            .iter()
            .find(|(w, much)| *much >= 1.0 && lib.get(*w).is_some())?;
        lib.get(*with).map(|t| t.title.clone())
    }

    /// A song ended or was skipped. After two skips in a row in a shuffle,
    /// a radio or what Raag plays on with, what comes next changes: less
    /// like those, more like what you did listen to. What you added
    /// yourself stays where it is.
    pub(crate) fn mind_skips(self: &Rc<Self>, id: i64, completed: bool, skipped: bool) {
        let Some(m) = self.company.mood.borrow_mut().heard(id, completed, skipped) else {
            return;
        };
        if !self.pref_bool("follow-skips") {
            return;
        }
        let rest = self.player.rest();
        let radio = rest
            .first()
            .is_some_and(|id| self.company.picked.borrow().contains_key(id));
        let shuffled = (self.company.shuffled.get() || self.player.shuffle())
            && !self.pref_bool("plain-shuffle");
        if !radio && !shuffled {
            return;
        }
        // A radio starts again from the last song you stayed with.
        let fresh = m.stayed.last().filter(|_| radio).map(|seed| {
            let queued: HashSet<i64> = self.player.queue().0.into_iter().collect();
            let mut rng = self.rng.borrow_mut();
            let ids = self.with_brain(|b| b.radio(*seed, rest.len().max(15), &queued, &mut rng));
            (ids, *seed)
        });
        let next = match fresh {
            Some((ids, seed)) if ids.len() >= 5 => {
                self.picked(&ids, seed);
                ids
            }
            _ => rest.clone(),
        };
        let (next, way) = {
            let (lib, stats) = (self.lib.borrow(), self.stats.borrow());
            let b = Brain::quick(&lib, &stats, now());
            let next = b.steer(&next, &m);
            let way = b.direction(&next, &m.skipped);
            (next, way)
        };
        if next == rest {
            return;
        }
        self.player.set_rest(next.clone());
        crate::log::info(&format!("two skips in a row: {way}"));
        let toast = crate::ui::common::undo_toast(way);
        let player = self.player.clone();
        toast.connect_button_clicked(move |_| {
            player.set_rest(still_to_come(&rest, &next, &player.rest()));
        });
        self.ui().add_toast(toast);
    }
}

/// Whose idea a song was that nobody asked for by itself; `None` when
/// that isn't known.
fn whose_idea(raags: bool, from_before: bool, shuffled: bool) -> Option<PickedBy> {
    match (raags, from_before, shuffled) {
        (true, ..) => Some(PickedBy::Raag),
        (_, true, _) => None,
        (.., true) => Some(PickedBy::Shuffle),
        _ => Some(PickedBy::List),
    }
}

/// The queue as it was (`old`), without the songs heard since it became
/// `new`, of which `left` are still to come.
fn still_to_come(old: &[i64], new: &[i64], left: &[i64]) -> Vec<i64> {
    let mut left = left.to_vec();
    let mut heard: Vec<i64> = new.to_vec();
    heard.retain(|id| match left.iter().position(|l| l == id) {
        Some(at) => {
            left.swap_remove(at);
            false
        }
        None => true,
    });
    let mut old = old.to_vec();
    for id in heard {
        if let Some(at) = old.iter().position(|o| *o == id) {
            old.remove(at);
        }
    }
    old
}

#[cfg(test)]
mod tests {
    use super::{PickedBy, still_to_come, whose_idea};

    #[test]
    fn whose_idea_a_song_was() {
        assert_eq!(whose_idea(false, false, false), Some(PickedBy::List));
        assert_eq!(whose_idea(false, false, true), Some(PickedBy::Shuffle));
        // Raag's radio, also at the end of a shuffle or last time's queue.
        assert_eq!(whose_idea(true, true, true), Some(PickedBy::Raag));
        assert_eq!(whose_idea(false, true, true), None);
    }

    #[test]
    fn undo_does_not_bring_back_what_was_heard() {
        // 3 came first in the new order, and plays now.
        assert_eq!(
            still_to_come(&[1, 2, 3, 4], &[3, 4, 1, 2], &[4, 1, 2]),
            [1, 2, 4]
        );
        // A radio's fresh picks: all of the old ones come back.
        assert_eq!(still_to_come(&[1, 2], &[7, 8, 9], &[8, 9]), [1, 2]);
        // Twice in the queue, heard once.
        assert_eq!(still_to_come(&[1, 2, 1], &[1, 1, 2], &[1, 2]), [2, 1]);
    }
}
