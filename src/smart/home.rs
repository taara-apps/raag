//! Home's plan: what to show when you open Raag, worked out fresh on each
//! visit from what you listen to, when, and what you've played from Home
//! before.
//!
//! - "Right Now": a few albums, mixes or artists for this moment, with why.
//! - One true thing about your listening ("You've played Karan Aujla 14
//!   times this week"), not the same one twice in a row (planned, not shown
//!   on Home since 2026-11-20).
//! - Shelves, picked from a dozen kinds (On Repeat, Forgotten Favourites,
//!   Because You Played…, Your Evening Songs…). Each has a reason; the
//!   kinds you play from rise, the ones you ignore sink, and what you just
//!   saw makes room for something else.
//!
//! Everything here is plain data, so it's tested without a window.

use std::collections::{HashMap, HashSet};

use super::mixes::{Brain, Mix};
use super::names;
use super::stats::{Stats, TrackStats, part_of_day};
use crate::library::db::PlayRow;
use crate::library::{Library, Track};

const DAY: i64 = 86_400;
const WEEK: i64 = 7 * DAY;

/// Something Home shows as a card.
#[derive(Clone, Debug, PartialEq)]
pub enum Card {
    /// An album, by its library key.
    Album(String),
    /// An artist, by name.
    Artist(String),
    /// A mix, by id.
    Mix(String),
    /// One song.
    Song(i64),
}

/// "Right Now".
#[derive(Clone, Debug)]
pub struct Hero {
    pub card: Card,
    /// Why this, now: "You play this most in the evening".
    pub reason: String,
    /// For not showing the same one on the next visits.
    pub key: String,
    /// What Home learns from: "hero-album", "hero-mix" or "hero-artist".
    pub kind: &'static str,
}

#[derive(Clone, Debug)]
pub struct Shelf {
    pub kind: &'static str,
    pub title: String,
    /// Why it's here: "Albums you loved and haven't played in a while".
    pub reason: String,
    pub cards: Vec<Card>,
    /// What Home learned that put it here, now and then: "Moved up: you
    /// often play from here".
    pub note: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Plan {
    /// "Right Now": a few picks, the best first, shown one after another.
    pub heroes: Vec<Hero>,
    pub shelves: Vec<Shelf>,
}

impl Plan {
    /// What this plan showed, for `Input::recent` next time.
    pub fn keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self
            .shelves
            .iter()
            .map(|s| format!("shelf:{}", s.kind))
            .collect();
        keys.extend(
            self.shelves
                .iter()
                .filter(|s| s.note.is_some())
                .map(|s| format!("note:{}", s.kind)),
        );
        keys.extend(self.heroes.iter().map(|h| h.key.clone()));
        keys
    }
}

pub struct Input<'a> {
    pub lib: &'a Library,
    pub stats: &'a Stats,
    pub mixes: &'a [Mix],
    pub now: i64,
    /// The local hour (0–23), for "this evening".
    pub hour: u32,
    /// Different on every visit, so close calls go different ways.
    pub seed: u64,
    /// Per shelf kind (and Right Now's "hero-…" kinds): what Home learned.
    pub learned: &'a HashMap<String, Learned>,
    /// What the last visits showed, newest last (see `Plan::keys`).
    pub recent: &'a [String],
    /// Paths of the songs in Favourites.
    pub favs: &'a HashSet<String>,
    /// Picks and sections you asked to have out of sight for now (see
    /// `Memory::hidden_now`).
    pub hidden: &'a HashSet<String>,
}

/// How many shelves Home shows.
const SHELVES: usize = 5;
/// Cards per shelf.
const CARDS: usize = 12;

/// How many songs, best for right now first, the planner keeps in order.
const TOP_AFFINITY: usize = 3000;

pub fn plan(input: &Input) -> Plan {
    let brain = Brain::new(input.lib, input.stats, input.now).with_favs(input.favs);
    let mut rng = fastrand::Rng::with_seed(input.seed);
    let ctx = Facts::new(input, &brain);
    Plan {
        heroes: pick_heroes(&ctx, input, &mut rng),
        shelves: pick_shelves(&ctx, input, &mut rng),
    }
}

fn title_case(s: &str) -> String {
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// What Home works from, worked out once per plan.
struct Facts<'a> {
    lib: &'a Library,
    stats: &'a Stats,
    now: i64,
    slot: usize,
    /// Song → its album's key.
    album_of: HashMap<i64, &'a str>,
    /// Songs, best for right now first.
    by_affinity: Vec<(&'a Track, f32)>,
    /// Every local song's score for right now.
    affinity: HashMap<i64, f32>,
    /// Worked out once: Right Now asks about every album.
    unfinished: Vec<(&'a crate::library::Album, usize, usize)>,
    forgotten: Vec<(&'a crate::library::Album, i64)>,
}

impl<'a> Facts<'a> {
    fn new(input: &'a Input, brain: &Brain) -> Self {
        let mut album_of = HashMap::new();
        for a in &input.lib.albums {
            for id in &a.tracks {
                album_of.insert(*id, a.key.as_str());
            }
        }
        let mut by_affinity: Vec<(&Track, f32)> = input
            .lib
            .visible()
            .filter(|t| !t.is_online())
            .map(|t| (t, brain.affinity(t)))
            .collect();
        let affinity = by_affinity.iter().map(|(t, a)| (t.id, *a)).collect();
        // Home shows a handful: only the best few thousand need ordering
        // (sorting all of a 50,000-song library took most of the plan).
        if by_affinity.len() > TOP_AFFINITY {
            by_affinity.select_nth_unstable_by(TOP_AFFINITY, |a, b| b.1.total_cmp(&a.1));
            by_affinity.truncate(TOP_AFFINITY);
        }
        by_affinity.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut facts = Facts {
            lib: input.lib,
            stats: input.stats,
            now: input.now,
            slot: (input.hour as usize / 3).min(7),
            album_of,
            by_affinity,
            affinity,
            unfinished: Vec::new(),
            forgotten: Vec::new(),
        };
        facts.unfinished = facts.unfinished_albums();
        facts.forgotten = facts.forgotten_albums();
        facts
    }

    fn stat(&self, id: i64) -> Option<&TrackStats> {
        self.stats.get(id)
    }

    /// Completed listens of an album's songs, and when one was last played.
    fn album_history(&self, tracks: &[i64]) -> (u32, i64) {
        tracks
            .iter()
            .filter_map(|id| self.stat(*id))
            .fold((0, 0), |(c, l), s| (c + s.completes, l.max(s.last_played)))
    }

    /// Albums with at least two songs.
    fn albums(&self) -> impl Iterator<Item = &'a crate::library::Album> {
        self.lib.albums.iter().filter(|a| a.tracks.len() >= 2)
    }

    /// The artist you've played most since `since`, and how many times.
    fn top_artist_since(&self, since: i64) -> Option<(String, usize)> {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for p in self.stats.plays_since(since) {
            if let Some(t) = self.lib.get(p.track_id) {
                let a = t.primary_artist();
                if !a.is_empty() {
                    *counts.entry(a.to_string()).or_default() += 1;
                }
            }
        }
        counts
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
    }

    /// Plays (song's main artist) since `since`.
    fn artist_plays(&self, since: i64) -> impl Iterator<Item = (&'a str, &'a PlayRow)> + '_ {
        let lib = self.lib;
        self.stats.plays_since(since).filter_map(move |p| {
            let a = lib.get(p.track_id)?.primary_artist();
            (!a.is_empty()).then_some((a, p))
        })
    }

    /// The artist whose share of your listening grew most: the last two
    /// weeks against the three before.
    fn rising(&self) -> Option<String> {
        let split = self.now - 2 * WEEK;
        let (mut now, mut before) = (HashMap::<&str, f32>::new(), HashMap::<&str, f32>::new());
        for (a, p) in self.artist_plays(self.now - 5 * WEEK) {
            *if p.ts >= split { &mut now } else { &mut before }
                .entry(a)
                .or_default() += 1.0;
        }
        let (n_now, n_before) = (now.values().sum::<f32>(), before.values().sum::<f32>());
        if n_now < 15.0 || n_before < 15.0 {
            return None;
        }
        now.iter()
            .filter(|(_, n)| **n >= 6.0)
            .map(|(a, n)| {
                (
                    *a,
                    n / n_now - before.get(a).copied().unwrap_or(0.0) / n_before,
                )
            })
            .filter(|(_, gain)| *gain >= 0.12)
            .max_by(|x, y| x.1.total_cmp(&y.1))
            .map(|(a, _)| a.to_string())
    }

    /// Albums you started in the last two weeks and didn't finish:
    /// (album, songs heard to the end, songs).
    fn unfinished_albums(&self) -> Vec<(&'a crate::library::Album, usize, usize)> {
        let mut heard: HashMap<&str, HashSet<i64>> = HashMap::new();
        let mut last: HashMap<&str, i64> = HashMap::new();
        for p in self.stats.plays_since(self.now - 2 * WEEK) {
            if let Some(key) = self.album_of.get(&p.track_id) {
                if p.completed {
                    heard.entry(*key).or_default().insert(p.track_id);
                }
                let l = last.entry(key).or_default();
                *l = (*l).max(p.ts);
            }
        }
        let mut out: Vec<_> = self
            .lib
            .albums
            .iter()
            .filter(|a| a.tracks.len() >= 4 && !a.is_single)
            .filter_map(|a| {
                let n = heard.get(a.key.as_str())?.len();
                (n >= 2 && n < a.tracks.len()).then_some((a, n, a.tracks.len()))
            })
            .collect();
        out.sort_by_key(|(a, _, _)| std::cmp::Reverse(last.get(a.key.as_str()).copied()));
        out
    }

    /// The artist and albums you played most about a year ago.
    fn year_ago(&self) -> Option<(String, Vec<String>)> {
        let plays = self.stats.year_ago();
        if plays.len() < 10 {
            return None;
        }
        let mut artists: HashMap<&str, usize> = HashMap::new();
        let mut albums: HashMap<&str, usize> = HashMap::new();
        for p in plays {
            if let Some(t) = self.lib.get(p.track_id) {
                *artists.entry(t.primary_artist()).or_default() += 1;
            }
            if let Some(k) = self.album_of.get(&p.track_id) {
                *albums.entry(k).or_default() += 1;
            }
        }
        let artist = artists
            .into_iter()
            .filter(|(a, _)| !a.is_empty())
            .max_by(|x, y| x.1.cmp(&y.1).then(y.0.cmp(x.0)))?
            .0
            .to_string();
        let mut albums: Vec<_> = albums.into_iter().collect();
        albums.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(y.0)));
        Some((
            artist,
            albums.into_iter().map(|(k, _)| k.to_string()).collect(),
        ))
    }

    /// Albums you finished songs from a lot, but not lately.
    fn forgotten_albums(&self) -> Vec<(&'a crate::library::Album, i64)> {
        let mut out: Vec<_> = self
            .albums()
            .filter_map(|a| {
                let (completes, last) = self.album_history(&a.tracks);
                (completes >= 4 && last > 0 && self.now - last >= 3 * WEEK)
                    .then_some((a, last, completes))
            })
            .collect();
        out.sort_by_key(|(_, last, completes)| (std::cmp::Reverse(*completes), *last));
        out.into_iter().map(|(a, last, _)| (a, last)).collect()
    }
}

// ---------------------------------------------------------------- right now

/// How many picks "Right Now" shows.
const HEROES: usize = 5;

fn pick_heroes(f: &Facts, input: &Input, rng: &mut fastrand::Rng) -> Vec<Hero> {
    let part = part_of_day(f.slot);
    // (card, reason, score): an album's reason is worked out if picked.
    let mut options: Vec<(Card, Option<String>, f32)> = Vec::new();
    // Albums: how much you'd enjoy their best songs now.
    for a in f.albums() {
        let mut scores: Vec<f32> = a
            .tracks
            .iter()
            .filter_map(|id| f.affinity.get(id).copied())
            .collect();
        scores.sort_by(|x, y| y.total_cmp(x));
        let n = scores.len().min(3);
        if n == 0 {
            continue;
        }
        let score = scores[..n].iter().sum::<f32>() / n as f32;
        options.push((Card::Album(a.key.clone()), None, score));
    }
    let best = f.by_affinity.first().map(|(_, s)| *s).unwrap_or(1.0);
    // The mix for this time of day, and the others.
    for m in made_mixes(input).take(3) {
        let (reason, score) = match m.now_label {
            Some(_) => (format!("Made for this {part}"), best * 0.9),
            None => (
                "One of your mixes, made fresh today".to_string(),
                best * 0.6,
            ),
        };
        options.push((Card::Mix(m.id.clone()), Some(reason), score));
    }
    // Someone you've been playing a lot more lately.
    if let Some(artist) = f.rising() {
        options.push((
            Card::Artist(artist),
            Some("You've been playing them a lot more lately".into()),
            best * 0.8,
        ));
    }
    // The artist you've played most this week.
    if let Some((artist, n)) = f.top_artist_since(f.now - WEEK)
        && n >= 4
    {
        let score = f.by_affinity.first().map(|(_, s)| *s).unwrap_or(1.0) * 0.85;
        options.push((
            Card::Artist(artist.clone()),
            Some(format!("Your most-played artist this week, {n} plays")),
            score,
        ));
    }
    let kind = |c: &Card| match c {
        Card::Album(_) => "hero-album",
        Card::Artist(_) => "hero-artist",
        Card::Mix(_) => "hero-mix",
        Card::Song(_) => "hero-song",
    };
    // Albums, mixes or artists: whichever you take up more often.
    for o in options.iter_mut() {
        o.2 *= input.learned.get(kind(&o.0)).map_or(1.0, Learned::weight);
    }
    options.sort_by(|a, b| b.2.total_cmp(&a.2));
    let key = |c: &Card| match c {
        Card::Album(k) => format!("hero:album:{k}"),
        Card::Artist(a) => format!("hero:artist:{a}"),
        Card::Mix(m) => format!("hero:mix:{m}"),
        Card::Song(id) => format!("hero:song:{id}"),
    };
    options.retain(|(c, _, _)| !input.hidden.contains(&key(c)));
    // The best dozen not shown on the last visits (all of them if that
    // leaves too few); then by chance, weighted, a few of each kind at most.
    let shown: HashSet<&String> = input.recent.iter().rev().take(30).collect();
    let fresh = options
        .iter()
        .filter(|(c, _, _)| !shown.contains(&key(c)))
        .count();
    let mut pool: Vec<_> = options
        .into_iter()
        .filter(|(c, _, _)| fresh < 3 || !shown.contains(&key(c)))
        .take(12)
        .collect();
    let mut heroes = Vec::new();
    let mut per_kind: HashMap<&str, usize> = HashMap::new();
    while heroes.len() < HEROES && !pool.is_empty() {
        let total: f32 = pool.iter().map(|(_, _, s)| s.max(0.01)).sum();
        let mut roll = rng.f32() * total;
        let mut at = pool.len() - 1;
        for (i, (_, _, s)) in pool.iter().enumerate() {
            roll -= s.max(0.01);
            if roll <= 0.0 {
                at = i;
                break;
            }
        }
        let (card, reason, _) = pool.remove(at);
        let kind = kind(&card);
        let most = if kind == "hero-album" { 3 } else { 1 };
        let n = per_kind.entry(kind).or_default();
        if *n >= most {
            continue;
        }
        *n += 1;
        let reason = reason.unwrap_or_else(|| match &card {
            Card::Album(k) => f
                .lib
                .album(k)
                .map(|a| album_reason(f, a, part))
                .unwrap_or_default(),
            _ => String::new(),
        });
        heroes.push(Hero {
            key: key(&card),
            card,
            reason,
            kind,
        });
    }
    heroes
}

fn album_reason(f: &Facts, a: &crate::library::Album, part: &str) -> String {
    let (completes, last) = f.album_history(&a.tracks);
    if a.tracks
        .iter()
        .all(|id| f.stat(*id).is_none_or(|s| s.plays == 0))
    {
        return if f.now - a.added_at < 2 * WEEK {
            "New in your library".into()
        } else {
            "In your library, waiting for a first listen".into()
        };
    }
    if completes >= 4 && f.now - last >= 3 * WEEK {
        return format!("You haven't played this in {} weeks", (f.now - last) / WEEK);
    }
    if let Some((_, n, m)) = f.unfinished.iter().find(|(x, _, _)| x.key == a.key) {
        return format!("You stopped {n} songs in; {} to go", m - n);
    }
    // Is this time of day its time?
    let mut hours = [0.0f32; 8];
    for s in a.tracks.iter().filter_map(|id| f.stat(*id)) {
        for (h, v) in hours.iter_mut().zip(s.hours) {
            *h += v;
        }
    }
    let best = (0..8)
        .max_by(|x, y| hours[*x].total_cmp(&hours[*y]))
        .unwrap_or(0);
    if part_of_day(best) == part && hours[best] >= 0.8 {
        return format!("You play this most in the {part}");
    }
    let this_week = f
        .stats
        .plays_since(f.now - WEEK)
        .filter(|p| p.completed && a.tracks.contains(&p.track_id))
        .count();
    if this_week >= 3 {
        return "On repeat this week".into();
    }
    if completes >= 4 {
        return "One of your favourites".into();
    }
    "You've played this before".into()
}

// ---------------------------------------------------------------- shelves

fn pick_shelves(f: &Facts, input: &Input, rng: &mut fastrand::Rng) -> Vec<Shelf> {
    // Two that are always there (when they have something to show), outside
    // the competition: a way out of what you always play, and a way back to
    // what you used to.
    let shown = |kind: &str| !input.hidden.contains(&format!("shelf:{kind}"));
    let different = shown("different")
        .then(|| shelf_different(f, input, rng))
        .flatten();
    let forgotten = shown("forgotten").then(|| shelf_forgotten(f)).flatten();
    let taken: HashSet<i64> = different
        .iter()
        .flat_map(|s| &s.cards)
        .filter_map(|c| match c {
            Card::Song(id) => Some(*id),
            _ => None,
        })
        .collect();
    let candidates: Vec<(Shelf, f32)> = [
        shelf_mixes(input),
        shelf_repeat(f),
        shelf_new(f),
        shelf_recent(f),
        shelf_because(f),
        shelf_slot(f),
        shelf_deep(f),
        shelf_finished(f),
        shelf_artists(f),
        shelf_unplayed(f, &taken),
        shelf_unfinished(f),
        shelf_year_ago(f),
        shelf_together(f),
    ]
    .into_iter()
    .flatten()
    .collect();
    let last_visit = last_shelves(input.recent);
    let mut scored: Vec<(Shelf, f32)> = candidates
        .into_iter()
        .map(|(shelf, strength)| {
            let learned = input.learned.get(shelf.kind).map_or(1.0, Learned::weight);
            let novelty = if last_visit.contains(&format!("shelf:{}", shelf.kind)) {
                0.85
            } else {
                1.0
            };
            let score = strength * learned * novelty * (0.8 + 0.4 * rng.f32());
            (shelf, score)
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let noted: HashSet<&String> = input.recent.iter().collect();
    let mut shelves: Vec<Shelf> = scored
        .into_iter()
        .take(SHELVES)
        .enumerate()
        .map(|(i, (mut shelf, _))| {
            rotate(&mut shelf.cards, rng);
            // Near the top because of you: say so, once in a while.
            if i < 2
                && !noted.contains(&format!("note:{}", shelf.kind))
                && let Some(l) = input.learned.get(shelf.kind)
            {
                shelf.note = learned_note(l);
            }
            shelf
        })
        .collect();
    // After the third chosen shelf, then after the first.
    for (at, fixed) in [(3, forgotten), (1, different)] {
        if let Some(mut s) = fixed {
            rotate(&mut s.cards, rng);
            shelves.insert(at.min(shelves.len()), s);
        }
    }
    shelves
}

/// The shelves of the last visit: the newest shelf keys, whatever else was
/// remembered after them.
fn last_shelves(recent: &[String]) -> HashSet<&String> {
    recent
        .iter()
        .rev()
        .filter(|k| k.starts_with("shelf:"))
        .take(SHELVES)
        .collect()
}

/// Why a shelf rose, in words, when what Home learned really moved it.
fn learned_note(l: &Learned) -> Option<String> {
    if l.finished >= 5 && l.finished >= 3 * l.skipped && l.weight() >= 1.2 {
        Some("Moved up: you listen to the end of what you play from here".into())
    } else if l.used >= 3 && l.weight() >= 1.4 {
        Some("Moved up: you often play from here".into())
    } else {
        None
    }
}

/// Mostly best-first, but not the same order every visit: each card moves
/// a few places at most.
fn rotate(cards: &mut Vec<Card>, rng: &mut fastrand::Rng) {
    let mut keyed: Vec<(f32, Card)> = cards
        .drain(..)
        .enumerate()
        .map(|(i, c)| (i as f32 + rng.f32() * 4.0, c))
        .collect();
    keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
    cards.extend(keyed.into_iter().map(|(_, c)| c).take(CARDS));
}

fn shelf(
    kind: &'static str,
    title: impl Into<String>,
    reason: impl Into<String>,
    cards: Vec<Card>,
    strength: f32,
) -> (Shelf, f32) {
    (
        Shelf {
            kind,
            title: title.into(),
            reason: reason.into(),
            cards,
            note: None,
        },
        strength,
    )
}

/// The library's own mixes (Recently Played, Most Played, Recently
/// Added): in Mixes, but not "made for you".
const LIBRARY_MIXES: [&str; 3] = ["recently-played", "most-played", "recently-added"];

fn made_mixes<'a>(input: &'a Input) -> impl Iterator<Item = &'a Mix> + 'a {
    input
        .mixes
        .iter()
        .filter(|m| !LIBRARY_MIXES.contains(&m.id.as_str()))
}

fn shelf_mixes(input: &Input) -> Option<(Shelf, f32)> {
    made_mixes(input).next().is_some().then(|| {
        shelf(
            "mixes",
            "Made for You",
            "Mixes from what you play, new every day",
            made_mixes(input).map(|m| Card::Mix(m.id.clone())).collect(),
            0.65,
        )
    })
}

fn shelf_repeat(f: &Facts) -> Option<(Shelf, f32)> {
    let mut hot: Vec<(i64, f32)> = f
        .stats
        .all()
        .filter(|(id, s)| {
            s.heat >= 1.5 && f.lib.get(**id).is_some_and(|t| t.duplicate_of.is_none())
        })
        .map(|(id, s)| (*id, s.heat))
        .collect();
    if hot.len() < 4 {
        return None;
    }
    hot.sort_by(|a, b| b.1.total_cmp(&a.1));
    let top = hot[0].1;
    Some(shelf(
        "repeat",
        "On Repeat",
        "Songs you keep coming back to",
        hot.into_iter()
            .take(18)
            .map(|(id, _)| Card::Song(id))
            .collect(),
        (0.5 + top / 8.0).min(1.0),
    ))
}

fn shelf_new(f: &Facts) -> Option<(Shelf, f32)> {
    let mut fresh: Vec<_> = f
        .albums()
        .chain(f.lib.albums.iter().filter(|a| a.tracks.len() == 1))
        .filter(|a| f.now - a.added_at < 2 * WEEK && f.album_history(&a.tracks).0 == 0)
        .collect();
    if fresh.len() < 2 {
        return None;
    }
    fresh.sort_by_key(|a| std::cmp::Reverse(a.added_at));
    Some(shelf(
        "new",
        "New in Your Library",
        "Added in the last two weeks, not played yet",
        fresh
            .into_iter()
            .take(18)
            .map(|a| Card::Album(a.key.clone()))
            .collect(),
        0.8,
    ))
}

fn shelf_recent(f: &Facts) -> Option<(Shelf, f32)> {
    let mut seen = HashSet::new();
    let mut albums = Vec::new();
    let mut plays: Vec<_> = f.stats.plays_since(f.now - 2 * WEEK).collect();
    plays.sort_by_key(|p| std::cmp::Reverse(p.ts));
    for p in plays {
        if let Some(key) = f.album_of.get(&p.track_id)
            && seen.insert(*key)
        {
            albums.push(Card::Album(key.to_string()));
        }
    }
    (albums.len() >= 3).then(|| {
        shelf(
            "recent",
            "Recently Played",
            "Albums from the last two weeks",
            albums.into_iter().take(18).collect(),
            0.6,
        )
    })
}

/// Music you used to play: songs finished again and again and then left
/// alone, and the albums you loved as a whole.
fn shelf_forgotten(f: &Facts) -> Option<Shelf> {
    let long_ago = f.now - 3 * WEEK;
    // Versions of a song count together: playing the remaster isn't
    // forgetting the original.
    let lately: HashSet<usize> = f
        .stats
        .all()
        .filter(|(_, s)| s.last_played > long_ago)
        .filter_map(|(id, _)| f.lib.get(*id))
        .map(|t| t.group)
        .filter(|g| *g != usize::MAX)
        .collect();
    let albums: Vec<&crate::library::Album> = f
        .forgotten
        .iter()
        .map(|(a, _)| *a)
        // Loved as a whole: at least half its songs heard to the end.
        .filter(|a| {
            let heard = a
                .tracks
                .iter()
                .filter(|id| f.stat(**id).is_some_and(|s| s.completes > 0))
                .count();
            heard * 2 >= a.tracks.len()
        })
        .take(6)
        .collect();
    let in_albums: HashSet<i64> = albums.iter().flat_map(|a| a.tracks.clone()).collect();
    let mut songs: Vec<(i64, u32, i64)> = f
        .stats
        .all()
        .filter(|(id, s)| s.completes >= 3 && s.last_played <= long_ago && !in_albums.contains(id))
        .filter(|(id, _)| {
            f.lib.get(**id).is_some_and(|t| {
                !t.is_online() && t.duplicate_of.is_none() && !lately.contains(&t.group)
            })
        })
        .map(|(id, s)| (*id, s.completes, s.last_played))
        .collect();
    songs.sort_by_key(|(id, completes, last)| (std::cmp::Reverse(*completes), *last, *id));
    let cards: Vec<Card> = albums
        .iter()
        .map(|a| Card::Album(a.key.clone()))
        .chain(songs.into_iter().take(18).map(|(id, _, _)| Card::Song(id)))
        .collect();
    (cards.len() >= 4).then(|| {
        shelf(
            "forgotten",
            "Forgotten Favourites",
            "Music you used to play and haven't lately",
            cards,
            0.0,
        )
        .0
    })
}

/// Finished listens before "a step away from your usual" means anything.
const KNOWN_ENOUGH: u32 = 5;
/// Unheard songs compared for it, at most (planning is on the main loop).
const SAMPLE: usize = 3000;
/// How alike (`Traits::likeness`) counts as something really in common: a
/// part of a genre, a mood, or a fairly close sound; a shared language isn't enough.
const IN_COMMON: f32 = 0.6;

/// A step outside: songs never played, by artists you don't play, that
/// still have something in common with what you love.
fn shelf_different(f: &Facts, input: &Input, rng: &mut fastrand::Rng) -> Option<Shelf> {
    let finished: u32 = f.stats.all().map(|(_, s)| s.completes).sum();
    if finished < KNOWN_ENOUGH {
        return None;
    }
    let favourite = |t: &Track| t.path.to_str().is_some_and(|p| input.favs.contains(p));
    // Artists you know: anyone you've played or favourited…
    let mut known: HashSet<String> = HashSet::new();
    let mut heard: HashSet<usize> = HashSet::new();
    let mut love: HashMap<&str, f32> = HashMap::new();
    let mut loved: Vec<(&Track, f32)> = Vec::new();
    for t in f.lib.visible() {
        let stat = f.stat(t.id);
        let fav = favourite(t);
        if stat.is_none() && !fav {
            continue;
        }
        known.extend(t.artists.iter().map(|a| names::key(a)));
        heard.insert(t.group);
        let heat = stat.map_or(0.0, |s| s.heat) + if fav { 1.0 } else { 0.0 };
        *love.entry(t.primary_artist()).or_default() += heat;
        loved.push((t, heat));
    }
    heard.remove(&usize::MAX);
    // …and the people closest to the ones you love most.
    let mut love: Vec<(&str, f32)> = love.into_iter().collect();
    love.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
    for (name, _) in love.iter().take(10) {
        if let Some(a) = f.lib.artist(name) {
            known.extend(a.collaborators.iter().take(8).map(|(c, _)| names::key(c)));
        }
    }
    loved.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.id.cmp(&b.0.id)));
    loved.truncate(16);

    let mut unheard: Vec<&Track> = f
        .lib
        .visible()
        .filter(|t| {
            !t.is_online()
                && f.stat(t.id).is_none()
                && !heard.contains(&t.group)
                && !t.primary_artist().is_empty()
                && !t.artists.iter().any(|a| known.contains(&names::key(a)))
        })
        .collect();
    // A different few thousand each visit in a very large library.
    let take = unheard.len().min(SAMPLE);
    for i in 0..take {
        let j = rng.usize(i..unheard.len());
        unheard.swap(i, j);
    }
    unheard.truncate(take);

    let typical = f.lib.typical_distance();
    // The best song of each artist: (song, score with a little chance).
    let mut by_artist: HashMap<String, (i64, f32)> = HashMap::new();
    for t in unheard {
        let like = loved
            .iter()
            .map(|(l, _)| l.traits.likeness(&t.traits, typical))
            .fold(0.0, f32::max);
        if like < IN_COMMON {
            continue;
        }
        let score = like * (0.5 + rng.f32());
        let best = by_artist
            .entry(names::key(t.primary_artist()))
            .or_insert((t.id, score));
        if score > best.1 {
            *best = (t.id, score);
        }
    }
    let mut best: Vec<(i64, f32)> = by_artist.into_values().collect();
    best.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    // Guests count too: nobody turns up twice.
    let mut there: HashSet<String> = HashSet::new();
    let mut picks = Vec::new();
    for (id, _) in best {
        let Some(t) = f.lib.get(id) else { continue };
        let who: Vec<String> = t.artists.iter().map(|a| names::key(a)).collect();
        if who.iter().any(|a| there.contains(a)) {
            continue;
        }
        there.extend(who);
        picks.push(id);
        if picks.len() == CARDS {
            break;
        }
    }
    if picks.len() < 6 {
        return None;
    }
    Some(
        shelf(
            "different",
            "Something Different",
            "Songs you've never played, a step away from your usual",
            picks.into_iter().map(Card::Song).collect(),
            0.0,
        )
        .0,
    )
}

fn shelf_because(f: &Facts) -> Option<(Shelf, f32)> {
    // The artist of the last song you finished.
    let mut plays: Vec<_> = f
        .stats
        .plays_since(f.now - 3 * DAY)
        .filter(|p| p.completed)
        .collect();
    plays.sort_by_key(|p| p.ts);
    let artist = f
        .lib
        .get(plays.last()?.track_id)?
        .primary_artist()
        .to_string();
    let found = f.lib.artist(&artist)?;
    let mut names: Vec<String> = vec![found.name.clone()];
    names.extend(found.collaborators.iter().take(4).map(|(c, _)| c.clone()));
    let wanted: HashSet<String> = names.iter().map(|n| names::key(n)).collect();
    let mut albums: Vec<_> = f
        .lib
        .albums
        .iter()
        .filter(|a| {
            a.tracks
                .iter()
                .filter_map(|id| f.lib.get(*id))
                .any(|t| t.artists.iter().any(|x| wanted.contains(&names::key(x))))
        })
        .filter(|a| f.album_history(&a.tracks).1 < f.now - DAY)
        .collect();
    if albums.len() < 3 {
        return None;
    }
    // Theirs first, then the people they work with.
    albums.sort_by_key(|a| !a.artist.contains(&found.name));
    Some(shelf(
        "because",
        format!("More from {} and Friends", found.name),
        "Their albums, and the artists they work with",
        albums
            .iter()
            .take(18)
            .map(|a| Card::Album(a.key.clone()))
            .collect(),
        0.75,
    ))
}

fn shelf_slot(f: &Facts) -> Option<(Shelf, f32)> {
    let mut songs: Vec<(i64, f32)> = f
        .stats
        .all()
        .filter(|(id, s)| {
            s.hours[f.slot] >= 0.5 && f.lib.get(**id).is_some_and(|t| t.duplicate_of.is_none())
        })
        .map(|(id, s)| (*id, s.hours[f.slot]))
        .collect();
    if songs.len() < 5 {
        return None;
    }
    songs.sort_by(|a, b| b.1.total_cmp(&a.1));
    let part = part_of_day(f.slot);
    Some(shelf(
        "slot",
        format!("Your {} Songs", title_case(part)),
        format!("What you usually play in the {part}"),
        songs
            .into_iter()
            .take(18)
            .map(|(id, _)| Card::Song(id))
            .collect(),
        0.7,
    ))
}

fn shelf_deep(f: &Facts) -> Option<(Shelf, f32)> {
    // The artist you love most, by how much you finish their songs.
    let (name, _) = f
        .lib
        .artists
        .iter()
        .map(|a| {
            let love: f32 = a
                .tracks
                .iter()
                .filter_map(|id| f.stat(*id))
                .map(|s| s.heat)
                .sum();
            (a, love)
        })
        .filter(|(_, love)| *love > 1.0)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(a, l)| (a.name.clone(), l))?;
    let artist = f.lib.artist(&name)?;
    let cuts: Vec<Card> = artist
        .tracks
        .iter()
        .filter(|id| f.stat(**id).is_none_or(|s| s.plays <= 1))
        .filter(|id| f.lib.get(**id).is_some_and(|t| t.duplicate_of.is_none()))
        .map(|id| Card::Song(*id))
        .collect();
    (cuts.len() >= 4).then(|| {
        shelf(
            "deep",
            format!("Deep Cuts from {name}"),
            "Songs by an artist you love that you've barely played",
            cuts.into_iter().take(18).collect(),
            0.55,
        )
    })
}

fn shelf_finished(f: &Facts) -> Option<(Shelf, f32)> {
    let mut songs: Vec<(i64, u32)> = f
        .stats
        .all()
        .filter(|(id, s)| s.completes >= 3 && s.skips == 0 && f.lib.get(**id).is_some())
        .map(|(id, s)| (*id, s.completes))
        .collect();
    if songs.len() < 5 {
        return None;
    }
    songs.sort_by_key(|s| std::cmp::Reverse(s.1));
    Some(shelf(
        "finished",
        "Always Finished",
        "Songs you've never skipped",
        songs
            .into_iter()
            .take(18)
            .map(|(id, _)| Card::Song(id))
            .collect(),
        0.5,
    ))
}

fn shelf_artists(f: &Facts) -> Option<(Shelf, f32)> {
    let mut artists: Vec<(String, f32)> = f
        .lib
        .artists
        .iter()
        .map(|a| {
            let heat: f32 = a
                .tracks
                .iter()
                .filter_map(|id| f.stat(*id))
                .map(|s| s.heat)
                .sum();
            (a.name.clone(), heat)
        })
        .filter(|(_, h)| *h > 0.5)
        .collect();
    if artists.len() < 4 {
        return None;
    }
    artists.sort_by(|a, b| b.1.total_cmp(&a.1));
    Some(shelf(
        "artists",
        "Your Top Artists",
        "Who you've been listening to lately",
        artists
            .into_iter()
            .take(18)
            .map(|(n, _)| Card::Artist(n))
            .collect(),
        0.5,
    ))
}

fn shelf_together(f: &Facts) -> Option<(Shelf, f32)> {
    // A song you finished lately that you often play with others.
    let mut plays: Vec<_> = f
        .stats
        .plays_since(f.now - 7 * DAY)
        .filter(|p| p.completed)
        .collect();
    plays.sort_by_key(|p| std::cmp::Reverse(p.ts));
    let mut seen = HashSet::new();
    for p in plays {
        if !seen.insert(p.track_id) {
            continue;
        }
        let Some(t) = f.lib.get(p.track_id) else {
            continue;
        };
        let songs: Vec<Card> = f
            .stats
            .linked(t.id)
            .into_iter()
            .filter(|(id, _)| f.lib.get(*id).is_some_and(|x| x.duplicate_of.is_none()))
            .map(|(id, _)| Card::Song(id))
            .take(18)
            .collect();
        if songs.len() >= 4 {
            return Some(shelf(
                "together",
                format!("Goes With {}", t.title),
                "Songs you usually play alongside it",
                songs,
                0.75,
            ));
        }
    }
    None
}

fn shelf_unfinished(f: &Facts) -> Option<(Shelf, f32)> {
    let albums = &f.unfinished;
    (albums.len() >= 2).then(|| {
        shelf(
            "unfinished",
            "Pick Up Where You Left Off",
            "Albums you started lately and didn't finish",
            albums
                .iter()
                .map(|(a, _, _)| Card::Album(a.key.clone()))
                .collect(),
            0.7,
        )
    })
}

fn shelf_year_ago(f: &Facts) -> Option<(Shelf, f32)> {
    let (_, albums) = f.year_ago()?;
    (albums.len() >= 3).then(|| {
        shelf(
            "yearago",
            "A Year Ago",
            "What you were playing this time last year",
            albums.into_iter().take(18).map(Card::Album).collect(),
            0.8,
        )
    })
}

fn shelf_unplayed(f: &Facts, taken: &HashSet<i64>) -> Option<(Shelf, f32)> {
    // From every song, not the best few thousand: in a big library those
    // are mostly played already.
    let mut songs: Vec<(i64, f32)> = f
        .lib
        .visible()
        .filter(|t| {
            f.now - t.added_at > 30 * DAY
                && f.stat(t.id).is_none()
                && t.duplicate_of.is_none()
                && !taken.contains(&t.id)
        })
        .filter_map(|t| Some((t.id, *f.affinity.get(&t.id)?)))
        .collect();
    if songs.len() < 6 {
        return None;
    }
    songs.sort_by(|a, b| b.1.total_cmp(&a.1));
    songs.truncate(18);
    Some(shelf(
        "unplayed",
        "Never Played",
        "In your library a while, waiting for a first listen",
        songs.into_iter().map(|(id, _)| Card::Song(id)).collect(),
        0.45,
    ))
}

/// What Home learned about one kind of shelf (or of Right Now).
#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub struct Learned {
    pub shown: u32,
    /// Times you played or opened something from it.
    pub used: u32,
    /// Songs played from it that you listened to the end…
    pub finished: u32,
    /// …and that you skipped.
    pub skipped: u32,
    /// Times you asked for less of it.
    pub less: u32,
}

impl Learned {
    /// How much to favour this kind: about 0.7× for one you never use, up
    /// to ~2× for one you use every time; what you then do with its songs
    /// counts (finished 1.4×, skipped 0.6×), and each "show less" halves it.
    pub fn weight(&self) -> f32 {
        let used = (0.7 + 1.6 * (self.used as f32 + 1.0) / (self.shown as f32 + 5.0)).min(2.2);
        let (f, s) = (self.finished as f32, self.skipped as f32);
        let outcome = 0.6 + 0.8 * (f + 1.0) / (f + s + 2.0);
        let less = 0.5f32.powi(self.less.min(4) as i32);
        used * outcome * less
    }

    /// Old counts fade, so what you like now matters more than a year ago.
    fn fade(&mut self) {
        if self.shown >= 200 || self.finished + self.skipped >= 200 {
            *self = Learned {
                shown: self.shown / 2,
                used: self.used / 2,
                finished: self.finished / 2,
                skipped: self.skipped / 2,
                less: self.less,
            };
        }
    }
}

/// What Home remembers between visits, kept as two plain-text settings.
#[derive(Default, Debug, PartialEq)]
pub struct Memory {
    pub learned: HashMap<String, Learned>,
    /// What the last visits showed, newest last.
    pub recent: Vec<String>,
    /// Picks and sections hidden for a while: key → until when.
    pub hidden: HashMap<String, i64>,
}

/// How long "Hide This Pick", and "Show Less" on a section that is always
/// there, keep it away.
pub const HIDE_FOR: i64 = 30 * DAY;

/// How many shown things Home remembers.
const REMEMBER: usize = 80;

impl Memory {
    /// From the settings `home.learned` ("kind shown used finished skipped
    /// less" lines) and `home.recent` (one key per line).
    pub fn parse(learned: &str, recent: &str) -> Self {
        let learned = learned
            .lines()
            .filter_map(|l| {
                let mut it = l.split_whitespace();
                let kind = it.next()?.to_string();
                let mut n = || it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                let l = Learned {
                    shown: n(),
                    used: n(),
                    finished: n(),
                    skipped: n(),
                    less: n(),
                };
                Some((kind, l))
            })
            .collect();
        let recent = recent
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect();
        Memory {
            learned,
            recent,
            hidden: HashMap::new(),
        }
    }

    /// Add the setting `home.hidden` ("until key" lines).
    pub fn with_hidden(mut self, hidden: &str) -> Self {
        self.hidden = hidden
            .lines()
            .filter_map(|l| {
                let (until, key) = l.split_once(' ')?;
                Some((key.to_string(), until.parse().ok()?))
            })
            .collect();
        self
    }

    /// `home.hidden`, without what has come back by `now`.
    pub fn hidden_text(&self, now: i64) -> String {
        let mut live: Vec<_> = self.hidden.iter().filter(|(_, u)| **u > now).collect();
        live.sort();
        live.into_iter()
            .map(|(key, until)| format!("{until} {key}\n"))
            .collect()
    }

    /// What's out of sight at `now`.
    pub fn hidden_now(&self, now: i64) -> HashSet<String> {
        self.hidden
            .iter()
            .filter(|(_, until)| **until > now)
            .map(|(key, _)| key.clone())
            .collect()
    }

    pub fn hide(&mut self, key: &str, now: i64) {
        self.hidden.insert(key.to_string(), now + HIDE_FOR);
    }

    pub fn unhide(&mut self, key: &str) {
        self.hidden.remove(key);
    }

    pub fn learned_text(&self) -> String {
        let mut kinds: Vec<_> = self.learned.iter().collect();
        kinds.sort_by(|a, b| a.0.cmp(b.0));
        kinds
            .into_iter()
            .map(|(k, l)| {
                format!(
                    "{k} {} {} {} {} {}\n",
                    l.shown, l.used, l.finished, l.skipped, l.less
                )
            })
            .collect()
    }

    pub fn recent_text(&self) -> String {
        self.recent.iter().map(|k| format!("{k}\n")).collect()
    }

    fn entry(&mut self, kind: &str) -> &mut Learned {
        self.learned.entry(kind.to_string()).or_default()
    }

    /// A new plan: remember what it holds, so the next one differs.
    pub fn remember(&mut self, plan: &Plan) {
        self.recent.extend(plan.keys());
        let extra = self.recent.len().saturating_sub(REMEMBER);
        self.recent.drain(..extra);
    }

    /// A shelf or pick of this kind came on screen. Only what you could
    /// see counts as passed over.
    pub fn seen(&mut self, kind: &str) {
        let e = self.entry(kind);
        e.fade();
        e.shown += 1;
    }

    /// You played or opened something from a shelf.
    pub fn used(&mut self, kind: &str) {
        let e = self.entry(kind);
        e.used = (e.used + 1).min(e.shown.max(1));
    }

    /// A song you played from a shelf ended: heard to the end, or skipped.
    pub fn outcome(&mut self, kind: &str, completed: bool, skipped: bool) {
        let e = self.entry(kind);
        if completed {
            e.finished += 1;
        } else if skipped {
            e.skipped += 1;
        }
        e.fade();
    }

    /// "Show Less Like This", and its Undo.
    pub fn less(&mut self, kind: &str, on: bool) {
        let e = self.entry(kind);
        e.less = if on {
            e.less + 1
        } else {
            e.less.saturating_sub(1)
        };
    }
}

// ---------------------------------------------------------------- a line for today

/// The hook of a song: the lyric line it repeats most (a good length, a
/// few words), or failing that, a line from its middle. `None` for songs
/// with too few lines.
pub fn hook(lines: &[String]) -> Option<String> {
    let good = |l: &str| {
        let n = l.chars().count();
        // Three different words at least: not "hey re re re re".
        let words: HashSet<String> = l.split_whitespace().map(|w| w.to_lowercase()).collect();
        (12..=90).contains(&n) && words.len() >= 3
    };
    let lines: Vec<&str> = lines
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();
    if lines.len() < 4 {
        return None;
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for l in lines.iter().filter(|l| good(l)) {
        *counts.entry(*l).or_default() += 1;
    }
    let first_seen = |l: &str| lines.iter().position(|x| *x == l).unwrap_or(usize::MAX);
    if let Some((line, _)) = counts
        .iter()
        .filter(|(_, n)| **n >= 2)
        .max_by(|a, b| a.1.cmp(b.1).then(first_seen(b.0).cmp(&first_seen(a.0))))
    {
        return Some(line.to_string());
    }
    let mid = lines.len() / 2;
    lines[mid..]
        .iter()
        .chain(lines[..mid].iter())
        .find(|l| good(l))
        .map(|l| l.to_string())
}

/// Songs whose hook might be today's line: ones you love, best first.
pub fn line_candidates(lib: &Library, stats: &Stats, favs: &HashSet<String>, now: i64) -> Vec<i64> {
    let brain = Brain::new(lib, stats, now).with_favs(favs);
    let mut songs: Vec<(i64, f32)> = lib
        .visible()
        .filter(|t| !t.is_online() && stats.get(t.id).is_some_and(|s| s.completes >= 1))
        .map(|t| (t.id, brain.affinity(t)))
        .collect();
    songs.sort_by(|a, b| b.1.total_cmp(&a.1));
    songs.into_iter().take(30).map(|(id, _)| id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::db::{PlayRow, TrackRow};

    const NOW: i64 = 1_800_000_000;

    /// A library: 6 albums of 4 songs by different artists, one of them
    /// added yesterday.
    fn library() -> Library {
        let mut rows = Vec::new();
        let mut id = 0;
        for (a, artist) in [
            "Bipolar",
            "Making Memories",
            "Persona",
            "Inferno",
            "Roar",
            "Fresh",
        ]
        .iter()
        .zip([
            "Navaan Sandhu",
            "Karan Aujla",
            "Nirvair Pannu",
            "Jxggi",
            "Khasa Aala Chahar",
            "New Artist",
        ]) {
            for n in 1..=4 {
                id += 1;
                rows.push(TrackRow {
                    id,
                    path: format!("/music/{artist}/{a}/{n:02} Song {id}.m4a"),
                    title: Some(format!("Song {id}")),
                    artist: Some(artist.to_string()),
                    album: Some(a.to_string()),
                    album_artist: Some(artist.to_string()),
                    track_no: Some(n),
                    duration_ms: 200_000,
                    added_at: if *a == "Fresh" {
                        NOW - DAY
                    } else {
                        NOW - 90 * DAY
                    },
                    ..Default::default()
                });
            }
        }
        Library::build(rows)
    }

    fn play(id: i64, ago: i64, completed: bool) -> PlayRow {
        PlayRow {
            track_id: id,
            ts: NOW - ago,
            listened_ms: if completed { 200_000 } else { 20_000 },
            completed,
            skipped: !completed,
        }
    }

    /// Lots of Karan Aujla this week (songs 5–8), some Inferno, Bipolar
    /// loved long ago.
    fn history() -> Vec<PlayRow> {
        let mut plays = Vec::new();
        for day in 0..6 {
            for id in 5..=8 {
                plays.push(play(id, day * DAY + 3600 * id, true));
            }
        }
        for week in 5..9 {
            for id in 1..=4 {
                plays.push(play(id, week * WEEK, true));
            }
        }
        plays.push(play(9, 2 * DAY, false));
        for id in 13..=15 {
            plays.push(play(id, 4 * DAY, true));
        }
        plays
    }

    fn plan_with(
        lib: &Library,
        stats: &Stats,
        seed: u64,
        recent: &[String],
        learned: &HashMap<String, Learned>,
    ) -> Plan {
        plan(&Input {
            lib,
            stats,
            mixes: &[],
            now: NOW,
            hour: 20,
            seed,
            learned,
            recent,
            favs: &HashSet::new(),
            hidden: &HashSet::new(),
        })
    }

    #[test]
    fn a_new_listener_has_something_to_play() {
        let lib = library();
        let stats = Stats::from_plays(&[], NOW);
        let p = plan_with(&lib, &stats, 1, &[], &HashMap::new());
        assert!(!p.heroes.is_empty());
    }

    #[test]
    fn it_learns_from_listening() {
        let lib = library();
        let stats = Stats::from_plays(&history(), NOW);
        let p = plan_with(&lib, &stats, 7, &[], &HashMap::new());
        let kinds: Vec<&str> = p.shelves.iter().map(|s| s.kind).collect();
        assert!(kinds.contains(&"repeat"), "{kinds:?}");
        assert!(kinds.contains(&"recent"), "{kinds:?}");
    }

    #[test]
    fn every_visit_is_different() {
        let lib = library();
        let stats = Stats::from_plays(&history(), NOW);
        let learned = HashMap::new();
        let mut recent: Vec<String> = Vec::new();
        let mut heroes = HashSet::new();
        for visit in 0..4 {
            let p = plan_with(&lib, &stats, visit, &recent, &learned);
            if let Some(h) = p.heroes.first() {
                heroes.insert(h.key.clone());
            }
            recent.extend(p.keys());
        }
        assert!(heroes.len() >= 3, "{heroes:?}");
    }

    #[test]
    fn shelves_you_play_from_rise() {
        let lib = library();
        let stats = Stats::from_plays(&history(), NOW);
        let mut learned = HashMap::new();
        // Shown often and never played from, versus played from every time.
        learned.insert(
            "repeat".to_string(),
            Learned {
                shown: 30,
                ..Default::default()
            },
        );
        learned.insert(
            "recent".to_string(),
            Learned {
                shown: 30,
                used: 30,
                ..Default::default()
            },
        );
        let mut first_recent = 0;
        for seed in 0..20 {
            let p = plan_with(&lib, &stats, seed, &[], &learned);
            let pos = |k: &str| p.shelves.iter().position(|s| s.kind == k).unwrap_or(99);
            if pos("recent") < pos("repeat") {
                first_recent += 1;
            }
        }
        assert!(
            first_recent >= 18,
            "recent ranked first {first_recent} of 20 times"
        );
    }

    #[test]
    fn memory_round_trips_and_learns() {
        let lib = library();
        let stats = Stats::from_plays(&history(), NOW);
        let p = plan_with(&lib, &stats, 3, &[], &HashMap::new());
        let mut m = Memory::default();
        let kind = p.shelves[0].kind;
        m.remember(&p);
        m.seen(kind);
        m.used(kind);
        m.used(kind);
        // Can't have played from it more often than it was shown.
        assert_eq!((m.learned[kind].shown, m.learned[kind].used), (1, 1));
        m.outcome(kind, true, false);
        m.outcome(kind, false, true);
        m.less(kind, true);
        let back = Memory::parse(&m.learned_text(), &m.recent_text());
        assert_eq!(back, m);
        for _ in 0..40 {
            m.remember(&p);
        }
        assert!(m.recent.len() <= REMEMBER);
    }

    #[test]
    fn moments_from_your_history() {
        let lib = library();
        let mut plays = history();
        // Bipolar's songs, a year ago.
        for n in 0..12 {
            plays.push(play(1 + n % 4, 365 * DAY + n * 3600, true));
        }
        let stats = Stats::from_plays(&plays, NOW);
        let learned = HashMap::new();
        let input = Input {
            lib: &lib,
            stats: &stats,
            mixes: &[],
            now: NOW,
            hour: 20,
            seed: 0,
            learned: &learned,
            recent: &[],
            favs: &HashSet::new(),
            hidden: &HashSet::new(),
        };
        let brain = Brain::new(&lib, &stats, NOW);
        let f = Facts::new(&input, &brain);
        assert_eq!(f.year_ago().unwrap().0, "Navaan Sandhu");
        // Inferno: three of its four songs, four days ago.
        let (a, n, m) = f.unfinished[0];
        assert_eq!((a.title.as_str(), n, m), ("Inferno", 3, 4));
    }

    #[test]
    fn it_says_what_it_learned_once_in_a_while() {
        let lib = library();
        let stats = Stats::from_plays(&history(), NOW);
        let mut learned = HashMap::new();
        learned.insert(
            "recent".to_string(),
            Learned {
                shown: 10,
                used: 9,
                ..Default::default()
            },
        );
        let p = plan_with(&lib, &stats, 2, &[], &learned);
        let recent = p.shelves.iter().find(|s| s.kind == "recent").unwrap();
        assert_eq!(
            recent.note.as_deref(),
            Some("Moved up: you often play from here")
        );
        // Not again on the next visits.
        let p = plan_with(&lib, &stats, 3, &p.keys(), &learned);
        assert!(p.shelves.iter().all(|s| s.note.is_none()));
    }

    #[test]
    fn right_now_is_a_few_different_picks() {
        let lib = library();
        let stats = Stats::from_plays(&history(), NOW);
        let p = plan_with(&lib, &stats, 5, &[], &HashMap::new());
        assert!(p.heroes.len() >= 3, "{:?}", p.heroes);
        let keys: HashSet<&String> = p.heroes.iter().map(|h| &h.key).collect();
        assert_eq!(keys.len(), p.heroes.len());
        assert!(p.heroes.iter().filter(|h| h.kind == "hero-album").count() <= 3);
    }

    #[test]
    fn what_you_do_after_playing_counts() {
        let base = Learned {
            shown: 20,
            used: 10,
            ..Default::default()
        };
        let finished = Learned {
            finished: 15,
            ..base
        };
        let skipped = Learned {
            skipped: 15,
            ..base
        };
        let less = Learned { less: 1, ..base };
        assert!(finished.weight() > base.weight());
        assert!(skipped.weight() < base.weight());
        assert!((less.weight() - base.weight() / 2.0).abs() < 1e-4);
        // Older settings had two numbers per kind.
        let m = Memory::parse("repeat 4 2\n", "");
        assert_eq!(
            m.learned["repeat"],
            Learned {
                shown: 4,
                used: 2,
                ..Default::default()
            }
        );
    }

    #[test]
    fn the_hook_is_the_line_sung_most() {
        let lines: Vec<String> = [
            "Ni main tere naal hi rehna",
            "Verse line number one here",
            "Saade taan do hi ne mode",
            "Verse line number two here",
            "Saade taan do hi ne mode",
            "Saade taan do hi ne mode",
            "Short",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(hook(&lines).as_deref(), Some("Saade taan do hi ne mode"));
        // Nothing repeated: a line from the middle.
        let plain: Vec<String> = [
            "One two three four",
            "Five six seven eight",
            "Nine ten eleven twelve",
            "Last line of it all",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(hook(&plain).as_deref(), Some("Nine ten eleven twelve"));
        assert_eq!(hook(&plain[..2]), None);
        // Filler syllables aren't a hook, however often they're sung.
        let filler: Vec<String> = [
            "हे रे रे रे रे",
            "हे रे रे रे रे",
            "हे रे रे रे रे",
            "Tere naal hi rehna ae",
            "Kithe chaliye tu dass",
            "Last line of the song",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_ne!(hook(&filler).as_deref(), Some("हे रे रे रे रे"));
    }
}

#[cfg(test)]
mod outside_and_back {
    use super::*;
    use crate::library::db::{PlayRow, TrackRow};

    const NOW: i64 = 1_800_000_000;

    fn row(id: i64, artist: &str, album: &str, title: &str, genre: &str) -> TrackRow {
        TrackRow {
            id,
            path: format!("/music/{artist}/{album}/{id}.mp3"),
            title: Some(title.into()),
            artist: Some(artist.into()),
            album: Some(album.into()),
            album_artist: Some(artist.into()),
            genre: Some(genre.into()),
            duration_ms: 200_000,
            added_at: NOW - 90 * DAY,
            ..Default::default()
        }
    }

    /// Alpha is who you play; "Alpha, Beta" makes Beta a collaborator;
    /// seven strangers share the genre (two songs each) and one doesn't.
    fn library() -> Library {
        let mut rows = vec![
            row(1, "Alpha", "First", "One", "Punjabi"),
            row(2, "Alpha", "First", "Two", "Punjabi"),
            row(3, "Alpha", "First", "Three", "Punjabi"),
            row(4, "Alpha", "First", "Four", "Punjabi"),
            row(5, "Alpha, Beta", "Duets", "Together", "Punjabi"),
            row(6, "Beta", "Alone", "By Myself", "Punjabi"),
            row(7, "Jazzer", "Smoke", "Blue", "Jazz"),
        ];
        for n in 0..7 {
            for song in 0..2 {
                let id = 10 + n * 2 + song;
                rows.push(row(
                    id,
                    &format!("Stranger {n}"),
                    &format!("Record {n}"),
                    &format!("Tune {id}"),
                    "Punjabi",
                ));
            }
        }
        // Stranger 0 also guests on a newcomer's song.
        rows.push(row(
            40,
            "Newcomer, Stranger 0",
            "Guests",
            "Visit",
            "Punjabi",
        ));
        Library::build(rows)
    }

    fn finished(id: i64, ago: i64) -> PlayRow {
        PlayRow {
            track_id: id,
            ts: NOW - ago,
            listened_ms: 200_000,
            completed: true,
            skipped: false,
        }
    }

    fn plan_of(lib: &Library, plays: &[PlayRow], hidden: &[&str]) -> Plan {
        let stats = Stats::from_plays(plays, NOW);
        let hidden: HashSet<String> = hidden.iter().map(|s| s.to_string()).collect();
        plan(&Input {
            lib,
            stats: &stats,
            mixes: &[],
            now: NOW,
            hour: 20,
            seed: 4,
            learned: &HashMap::new(),
            recent: &[],
            favs: &HashSet::new(),
            hidden: &hidden,
        })
    }

    fn songs(p: &Plan, kind: &str) -> Option<Vec<i64>> {
        p.shelves.iter().find(|s| s.kind == kind).map(|s| {
            s.cards
                .iter()
                .filter_map(|c| match c {
                    Card::Song(id) => Some(*id),
                    _ => None,
                })
                .collect()
        })
    }

    #[test]
    fn something_different_steps_outside() {
        let lib = library();
        // Not enough listening yet to know what "usual" is.
        let few: Vec<PlayRow> = (1..=4).map(|id| finished(id, DAY)).collect();
        assert!(songs(&plan_of(&lib, &few, &[]), "different").is_none());

        let plays: Vec<PlayRow> = (0..8).map(|n| finished(1 + n % 4, DAY + n)).collect();
        let p = plan_of(&lib, &plays, &[]);
        let picks = songs(&p, "different").unwrap();
        // One per stranger: not you, not your artist's friend, not a genre
        // with nothing in common.
        assert!((7..=8).contains(&picks.len()), "{picks:?}");
        let artists: Vec<&str> = picks
            .iter()
            .flat_map(|id| &lib.get(*id).unwrap().artists)
            .map(String::as_str)
            .collect();
        let once: HashSet<&&str> = artists.iter().collect();
        assert_eq!(once.len(), artists.len(), "{artists:?}");
        assert!(
            artists
                .iter()
                .all(|a| a.starts_with("Stranger") || *a == "Newcomer"),
            "{artists:?}"
        );
        // Not twice on one page.
        let unplayed = songs(&p, "unplayed").unwrap_or_default();
        assert!(picks.iter().all(|id| !unplayed.contains(id)));
        // Near the top, and gone while hidden.
        assert_eq!(p.shelves[1].kind, "different");
        let p = plan_of(&lib, &plays, &["shelf:different"]);
        assert!(songs(&p, "different").is_none());
    }

    #[test]
    fn forgotten_favourites_are_songs_you_left_alone() {
        let lib = library();
        let mut plays = Vec::new();
        for id in [10, 12, 14, 16, 18] {
            for n in 0..3 {
                plays.push(finished(id, 5 * WEEK + n * DAY));
            }
        }
        // One of them you went back to.
        plays.push(finished(18, DAY));
        let p = plan_of(&lib, &plays, &[]);
        let mut old = songs(&p, "forgotten").unwrap();
        old.sort();
        assert_eq!(old, [10, 12, 14, 16]);
        assert!(songs(&plan_of(&lib, &plays, &["shelf:forgotten"]), "forgotten").is_none());
        // Three isn't a shelf.
        plays.push(finished(16, DAY));
        assert!(songs(&plan_of(&lib, &plays, &[]), "forgotten").is_none());
    }

    #[test]
    fn playing_another_version_is_not_forgetting() {
        let mut rows: Vec<TrackRow> = (1..=5)
            .map(|n| row(n, "Solo", &format!("LP {n}"), &format!("Tune {n}"), "Pop"))
            .collect();
        // The same song again, on a compilation.
        rows.push(row(9, "Solo", "Hits", "Tune 5", "Pop"));
        let lib = Library::build(rows);
        let mut plays = Vec::new();
        for id in 1..=5 {
            for n in 0..3 {
                plays.push(finished(id, 5 * WEEK + n * DAY));
            }
        }
        plays.push(finished(9, DAY));
        let old = songs(&plan_of(&lib, &plays, &[]), "forgotten").unwrap();
        assert!(!old.contains(&5), "{old:?}");
        assert_eq!(old.len(), 4);
    }

    #[test]
    fn a_whole_loved_album_is_one_card() {
        let lib = library();
        let mut plays = Vec::new();
        for id in 1..=4 {
            plays.push(finished(id, 6 * WEEK));
        }
        for id in [10, 12, 14] {
            for n in 0..3 {
                plays.push(finished(id, 5 * WEEK + n * DAY));
            }
        }
        let p = plan_of(&lib, &plays, &[]);
        let shelf = p.shelves.iter().find(|s| s.kind == "forgotten").unwrap();
        let albums = shelf
            .cards
            .iter()
            .filter(|c| matches!(c, Card::Album(_)))
            .count();
        assert_eq!((albums, shelf.cards.len()), (1, 4), "{:?}", shelf.cards);
    }

    #[test]
    fn reasons_do_not_overclaim() {
        let lib = library();
        let album = lib
            .albums
            .iter()
            .find(|a| a.title == "First")
            .unwrap()
            .clone();
        let reason = |plays: &[PlayRow]| {
            let stats = Stats::from_plays(plays, NOW);
            let learned = HashMap::new();
            let input = Input {
                lib: &lib,
                stats: &stats,
                mixes: &[],
                now: NOW,
                hour: 20,
                seed: 0,
                learned: &learned,
                recent: &[],
                favs: &HashSet::new(),
                hidden: &HashSet::new(),
            };
            let brain = Brain::new(&lib, &stats, NOW);
            // "this morning" never matches plays stamped in the evening.
            album_reason(&Facts::new(&input, &brain), &album, "nowhere")
        };
        assert_eq!(reason(&[]), "In your library, waiting for a first listen");
        let skip = PlayRow {
            completed: false,
            skipped: true,
            ..finished(1, DAY)
        };
        assert_ne!(
            reason(std::slice::from_ref(&skip)),
            "In your library, waiting for a first listen"
        );
        assert_ne!(reason(&[skip]), "On repeat this week");
        assert_eq!(
            reason(&[finished(1, 2 * WEEK)]),
            "You've played this before"
        );
        let week: Vec<PlayRow> = (1..=4).map(|id| finished(id, DAY)).collect();
        assert_eq!(reason(&week), "On repeat this week");
        let old: Vec<PlayRow> = (1..=4).map(|id| finished(id, 2 * WEEK)).collect();
        assert_eq!(reason(&old), "One of your favourites");
    }

    #[test]
    fn hidden_things_come_back_after_a_while() {
        let lib = library();
        let mut m = Memory::default();
        m.hide("hero:album:x y", NOW);
        m.hide("shelf:different", NOW - 2 * HIDE_FOR);
        let back = Memory::default().with_hidden(&m.hidden_text(NOW));
        assert_eq!(
            back.hidden_now(NOW),
            HashSet::from(["hero:album:x y".to_string()])
        );
        assert!(back.hidden_now(NOW + HIDE_FOR + 1).is_empty());
        // A hidden pick stays out of Right Now.
        let first = plan_of(&lib, &[], &[]).heroes[0].key.clone();
        let p = plan_of(&lib, &[], &[&first]);
        assert!(p.heroes.iter().all(|h| h.key != first));
    }

    #[test]
    fn only_what_was_seen_counts_and_the_last_page_is_remembered() {
        let mut m = Memory::default();
        m.used("repeat");
        m.seen("repeat");
        m.seen("repeat");
        assert_eq!(m.learned["repeat"].shown, 2);
        // Right Now's keys and the day's line don't push shelves out.
        let mut recent: Vec<String> = (0..SHELVES).map(|n| format!("shelf:k{n}")).collect();
        recent.extend((0..HEROES).map(|n| format!("hero:album:{n}")));
        recent.push("line:7".into());
        assert_eq!(last_shelves(&recent).len(), SHELVES);
    }
}
