//! Home's memory and planning (the plan itself is in smart/home.rs): each
//! visit is planned fresh from your listening, what Home showed lately and
//! which of its shelves you play from.

use gtk::{gio, glib};

use super::{Ctx, now};
use crate::library::db::Db;
use crate::library::lyrics::{Lyrics, Online};
use crate::smart::home::{self, Memory, Plan};

/// Today's line: a hook from a song you love, and where it's sung.
#[derive(Clone, Debug)]
pub struct Line {
    pub track_id: i64,
    pub text: String,
    pub ms: u64,
    /// The song's timed lyrics: (start ms, words).
    pub lines: Vec<(u64, String)>,
}

impl Ctx {
    fn home_memory(&self) -> Memory {
        Memory::parse(
            &self.db.setting("home.learned").unwrap_or_default(),
            &self.db.setting("home.recent").unwrap_or_default(),
        )
    }

    fn save_home_memory(&self, m: &Memory) {
        self.db.set_setting("home.learned", &m.learned_text());
        self.db.set_setting("home.recent", &m.recent_text());
    }

    /// Run `f` with what Home plans from.
    fn with_home_input<R>(
        &self,
        memory: &Memory,
        seed: u64,
        f: impl FnOnce(&home::Input) -> R,
    ) -> R {
        let last_visit = self
            .db
            .setting("home.last-visit")
            .and_then(|v| v.parse().ok());
        let local = glib::DateTime::now_local().ok();
        let hour = local.as_ref().map_or(12, |d| d.hour() as u32);
        let utc_offset = local.as_ref().map_or(0, |d| d.utc_offset().as_seconds());
        let lib = self.lib.borrow();
        let stats = self.stats.borrow();
        let mixes = self.mixes.borrow();
        f(&home::Input {
            lib: &lib,
            stats: &stats,
            mixes: &mixes,
            now: now(),
            hour,
            seed,
            learned: &memory.learned,
            recent: &memory.recent,
            last_visit,
            utc_offset,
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
        memory.shown(&plan);
        self.save_home_memory(&memory);
        self.db.set_setting("home.visits", &visits.to_string());
        self.db.set_setting("home.last-visit", &at.to_string());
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

    /// "Show Less Like This" on a shelf or Right Now, and its Undo.
    pub fn home_less(&self, kind: &str, on: bool) {
        let mut memory = self.home_memory();
        memory.less(kind, on);
        self.save_home_memory(&memory);
    }

    /// Find today's line (off the main loop: it reads lyrics files and the
    /// lyrics cache). Not the song of the last few visits.
    pub async fn line_for_today(&self) -> Option<Line> {
        let tracks: Vec<crate::library::Track> = {
            let lib = self.lib.borrow();
            let stats = self.stats.borrow();
            home::line_candidates(&lib, &stats, now())
                .into_iter()
                .filter_map(|id| lib.get(id).cloned())
                .collect()
        };
        let recent = self.home_memory().recent;
        let tracks: Vec<_> = tracks
            .into_iter()
            .filter(|t| !recent.contains(&format!("line:{}", t.id)))
            .collect();
        let db_path = self.paths.db.clone();
        let seed = now() as u64;
        let found = gio::spawn_blocking(move || {
            let db = Db::open(&db_path).ok();
            let mut hooks = Vec::new();
            for t in &tracks {
                let cached = db
                    .as_ref()
                    .and_then(|db| t.path.to_str().and_then(|p| db.cached_lyrics(p)));
                let online = cached.as_ref().and_then(|c| {
                    Some(Online {
                        text: c.text.as_deref()?,
                        stretched: c.stretched,
                        source: &c.source,
                    })
                });
                let Some(lyrics) = Lyrics::load(t, online) else {
                    continue;
                };
                // Only timed lyrics: the line has to start where it's sung.
                if !lyrics.is_synced() {
                    continue;
                }
                let lines: Vec<String> = lyrics.lines.iter().map(|l| l.text.clone()).collect();
                if let Some(hook) = home::hook(&lines)
                    && let Some(l) = lyrics.lines.iter().find(|l| l.text.trim() == hook)
                {
                    hooks.push(Line {
                        track_id: t.id,
                        text: hook,
                        ms: l.ms,
                        lines: lyrics
                            .lines
                            .iter()
                            .map(|l| (l.ms, l.text.clone()))
                            .collect(),
                    });
                    if hooks.len() == 6 {
                        break;
                    }
                }
            }
            // One of the best few, by chance.
            if hooks.is_empty() {
                None
            } else {
                let i = fastrand::Rng::with_seed(seed).usize(..hooks.len());
                Some(hooks.swap_remove(i))
            }
        })
        .await
        .ok()
        .flatten()?;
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
