//! Home's memory and planning (the plan itself is in smart/home.rs): each
//! visit is planned fresh from your listening, what Home showed lately and
//! which of its shelves you play from.

use std::path::Path;

use gtk::{gio, glib};

use super::{Ctx, now};
use crate::library::Track;
use crate::library::db::Db;
use crate::library::lyrics::{Lyrics, Online};
use crate::smart::days::Days;
use crate::smart::home::{self, Memory, Plan};

/// Today's line: a hook from a song you love, and where it's sung.
#[derive(Clone, Debug)]
pub struct Line {
    pub track_id: i64,
    pub text: String,
    pub ms: u64,
}

impl Ctx {
    fn home_memory(&self) -> Memory {
        Memory::parse(
            &self.db.setting("home.learned").unwrap_or_default(),
            &self.db.setting("home.recent").unwrap_or_default(),
        )
        .with_hidden(&self.db.setting("home.hidden").unwrap_or_default())
    }

    fn save_home_memory(&self, m: &Memory) {
        self.db.set_setting("home.learned", &m.learned_text());
        self.db.set_setting("home.recent", &m.recent_text());
        self.db.set_setting("home.hidden", &m.hidden_text(now()));
    }

    /// Run `f` with what Home plans from.
    fn with_home_input<R>(
        &self,
        memory: &Memory,
        seed: u64,
        f: impl FnOnce(&home::Input) -> R,
    ) -> R {
        let local = glib::DateTime::now_local().ok();
        let hour = local.as_ref().map_or(12, |d| d.hour() as u32);
        let lib = self.lib.borrow();
        let stats = self.stats.borrow();
        let mixes = self.mixes.borrow();
        let favs = self.favs.borrow();
        let hidden = memory.hidden_now(now());
        f(&home::Input {
            favs: &favs,
            hidden: &hidden,
            lib: &lib,
            stats: &stats,
            mixes: &mixes,
            now: now(),
            hour,
            seed,
            learned: &memory.learned,
            recent: &memory.recent,
        })
    }

    /// A new visit to Home: plan it, and remember what it shows.
    pub fn plan_home(&self) -> Plan {
        let mut memory = self.home_memory();
        let visits: u64 = self
            .db
            .setting("home.visits")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
            + 1;
        let at = now();
        // Each visit differently, and not the same on two computers.
        let seed = visits ^ (at as u64).rotate_left(17);
        let plan = self.with_home_input(&memory, seed, home::plan);
        memory.remember(&plan);
        self.save_home_memory(&memory);
        self.db.set_setting("home.visits", &visits.to_string());
        plan
    }

    /// You played or opened something from one of Home's shelves (or
    /// Right Now). What you play in the next two minutes counts as played
    /// from it, so opening an album and playing it there counts too.
    pub fn home_used(&self, kind: &str) {
        let mut memory = self.home_memory();
        memory.used(kind);
        self.save_home_memory(&memory);
        self.home_origin.replace(Some((kind.to_string(), now())));
    }

    /// Something started playing: from Home, if you just touched it.
    pub(crate) fn home_started(&self, ids: &[i64]) {
        let origin = self
            .home_origin
            .borrow_mut()
            .take()
            .filter(|(_, at)| now() - at < 120);
        self.home_session
            .replace(origin.map(|(kind, _)| (kind, ids.iter().copied().collect())));
    }

    /// A song ended. If it was played from Home, Home learns whether you
    /// listened to the end or skipped it.
    pub(crate) fn home_outcome(&self, id: i64, completed: bool, skipped: bool) {
        let kind = match self.home_session.borrow().as_ref() {
            Some((kind, ids)) if ids.contains(&id) => kind.clone(),
            _ => return,
        };
        if completed || skipped {
            let mut memory = self.home_memory();
            memory.outcome(&kind, completed, skipped);
            self.save_home_memory(&memory);
        }
    }

    /// Shelves or picks of these kinds came on screen.
    pub fn home_seen(&self, kinds: &[&str]) {
        if kinds.is_empty() {
            return;
        }
        let mut memory = self.home_memory();
        for kind in kinds {
            memory.seen(kind);
        }
        self.save_home_memory(&memory);
    }

    /// The days you listened, over the last year.
    pub async fn days_listened(&self) -> Option<Days> {
        let path = self.paths.db.clone();
        let now = now();
        gio::spawn_blocking(move || {
            let db = Db::open(&path).ok()?;
            Some(Days::new(db.heard_since(now - 372 * 86_400), now))
        })
        .await
        .ok()
        .flatten()
    }

    /// "Show Less Like This" on a shelf or Right Now, and its Undo.
    pub fn home_less(&self, kind: &str, on: bool) {
        let mut memory = self.home_memory();
        memory.less(kind, on);
        self.save_home_memory(&memory);
    }

    /// Keep a pick or an always-there section away for a while, and Undo.
    pub fn home_hide(&self, key: &str, on: bool) {
        let mut memory = self.home_memory();
        if on {
            memory.hide(key, now());
        } else {
            memory.unhide(key);
        }
        self.save_home_memory(&memory);
    }

    /// Forget everything Home learned, hid and chose for today. Returns
    /// what was there, for Undo (`home_restore`).
    pub fn home_reset(&self) -> Vec<(&'static str, Option<String>)> {
        forget(&self.db)
    }

    pub fn home_restore(&self, was: &[(&'static str, Option<String>)]) {
        restore(&self.db, was);
    }

    /// Today's line: the one already chosen today, or else a new one (not
    /// from the song of the last few days). Reading lyrics files and the
    /// lyrics cache happens off the main loop.
    pub async fn line_for_today(&self) -> Option<Line> {
        let today = glib::DateTime::now_local()
            .and_then(|d| d.format("%F"))
            .map(|d| d.to_string())
            .unwrap_or_default();
        let db_path = self.paths.db.clone();
        // Chosen earlier today: only that song's lyrics need reading.
        let chosen = self
            .db
            .setting("home.line")
            .and_then(|v| chosen_line(&v, &today))
            .and_then(|(ms, path)| {
                let lib = self.lib.borrow();
                let t = lib.visible().find(|t| t.path == Path::new(&path))?;
                Some((t.clone(), ms))
            });
        if let Some((track, ms)) = chosen {
            let path = db_path.clone();
            let line = gio::spawn_blocking(move || {
                let db = Db::open(&path).ok();
                line_of(db.as_ref(), &track, Some(ms))
            })
            .await
            .ok()
            .flatten();
            if line.is_some() {
                return line;
            }
        }

        let tracks: Vec<Track> = {
            let lib = self.lib.borrow();
            let stats = self.stats.borrow();
            home::line_candidates(&lib, &stats, &self.favs.borrow(), now())
                .into_iter()
                .filter_map(|id| lib.get(id).cloned())
                .collect()
        };
        let recent = self.home_memory().recent;
        let tracks: Vec<_> = tracks
            .into_iter()
            .filter(|t| !recent.contains(&format!("line:{}", t.id)))
            .collect();
        let seed = now() as u64;
        let (found, path) = gio::spawn_blocking(move || {
            let db = Db::open(&db_path).ok();
            let mut hooks = Vec::new();
            for t in &tracks {
                if let Some(line) = line_of(db.as_ref(), t, None) {
                    hooks.push((line, t.path.clone()));
                    if hooks.len() == 6 {
                        break;
                    }
                }
            }
            // One of the best few, by chance.
            (!hooks.is_empty()).then(|| {
                let i = fastrand::Rng::with_seed(seed).usize(..hooks.len());
                hooks.swap_remove(i)
            })
        })
        .await
        .ok()
        .flatten()?;
        if let Some(path) = path.to_str() {
            self.db
                .set_setting("home.line", &format!("{today}\t{}\t{path}", found.ms));
        }
        let mut memory = self.home_memory();
        memory.recent.push(format!("line:{}", found.track_id));
        self.save_home_memory(&memory);
        Some(found)
    }

    /// Play a song from a moment in it.
    pub fn play_from(&self, id: i64, ms: u64, source: &str) {
        self.home_used("line");
        self.home_started(&[id]);
        *self.source.borrow_mut() = source.to_string();
        self.player.restore(vec![id], 0, ms);
        self.player.play();
    }
}

/// The settings that make up what Home remembers.
const MEMORY_KEYS: [&str; 5] = [
    "home.learned",
    "home.recent",
    "home.hidden",
    "home.line",
    "home.visits",
];

/// Clear Home's memory, returning what it was.
fn forget(db: &Db) -> Vec<(&'static str, Option<String>)> {
    MEMORY_KEYS
        .iter()
        .map(|key| {
            let was = db.setting(key);
            db.delete_setting(key);
            (*key, was)
        })
        .collect()
}

fn restore(db: &Db, was: &[(&'static str, Option<String>)]) {
    for (key, value) in was {
        match value {
            Some(v) => db.set_setting(key, v),
            None => db.delete_setting(key),
        }
    }
}

/// (moment, song path) from the setting `home.line`, if it was chosen on
/// `today` ("day\tms\tpath").
fn chosen_line(setting: &str, today: &str) -> Option<(u64, String)> {
    let mut it = setting.splitn(3, '\t');
    if it.next()? != today {
        return None;
    }
    let ms = it.next()?.parse().ok()?;
    Some((ms, it.next()?.to_string()))
}

/// A song's line: the one sung at `at`, or else its hook. Only songs with
/// timed lyrics have one: the line has to start where it's sung.
fn line_of(db: Option<&Db>, t: &Track, at: Option<u64>) -> Option<Line> {
    let cached = db.and_then(|db| t.path.to_str().and_then(|p| db.cached_lyrics(p)));
    let online = cached.as_ref().and_then(|c| {
        Some(Online {
            text: c.text.as_deref()?,
            stretched: c.stretched,
            source: &c.source,
        })
    });
    let lyrics = Lyrics::load(t, online)?;
    if !lyrics.is_synced() {
        return None;
    }
    let found = match at {
        Some(ms) => lyrics
            .lines
            .iter()
            .find(|l| l.ms == ms && !l.text.trim().is_empty())?,
        None => {
            let words: Vec<String> = lyrics.lines.iter().map(|l| l.text.clone()).collect();
            let hook = home::hook(&words)?;
            lyrics.lines.iter().find(|l| l.text.trim() == hook)?
        }
    };
    Some(Line {
        track_id: t.id,
        text: found.text.trim().to_string(),
        ms: found.ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_forgets_and_undo_remembers() {
        let path = std::env::temp_dir().join(format!("raag-home-{}.db", std::process::id()));
        let db = Db::open(&path).unwrap();
        db.set_setting("home.learned", "repeat 3 1 0 0 0\n");
        db.set_setting("home.hidden", "99 shelf:different\n");
        db.set_setting("section", "home");
        let was = forget(&db);
        assert_eq!(db.setting("home.learned"), None);
        assert_eq!(db.setting("home.hidden"), None);
        // Only Home's memory.
        assert_eq!(db.setting("section").as_deref(), Some("home"));
        restore(&db, &was);
        assert_eq!(
            db.setting("home.hidden").as_deref(),
            Some("99 shelf:different\n")
        );
        assert_eq!(db.setting("home.line"), None);
        drop(db);
        for ext in ["db", "db-wal", "db-shm"] {
            let _ = std::fs::remove_file(path.with_extension(ext));
        }
    }

    #[test]
    fn a_line_lasts_the_day() {
        let stored = "2026-12-05\t61500\t/music/A B/song.mp3";
        assert_eq!(
            chosen_line(stored, "2026-12-05"),
            Some((61500, "/music/A B/song.mp3".to_string()))
        );
        assert_eq!(chosen_line(stored, "2026-12-06"), None);
        assert_eq!(chosen_line("nonsense", "2026-12-05"), None);
    }
}
