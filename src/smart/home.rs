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
    /// (key, text): one thing about your listening.
    pub insight: Option<(String, String)>,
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
        keys.extend(self.insight.iter().map(|(k, _)| k.clone()));
        keys.extend(self.heroes.iter().map(|h| h.key.clone()));
        keys
    }
}

pub struct Input<'a> {
    pub lib: &'a Library,
    pub stats: &'a Stats,
    pub mixes: &'a [Mix],
    pub now: i64,
    /// The local hour (0–23), for the greeting and "this evening".
    pub hour: u32,
    /// Different on every visit, so close calls go different ways.
    pub seed: u64,
    /// Per shelf kind (and Right Now's "hero-…" kinds): what Home learned.
    pub learned: &'a HashMap<String, Learned>,
    /// What the last visits showed, newest last (see `Plan::keys`).
    pub recent: &'a [String],
    /// When Home was last opened before this visit.
    pub last_visit: Option<i64>,
    /// Seconds east of UTC, for telling days apart.
    pub utc_offset: i64,
}

/// How many shelves Home shows.
const SHELVES: usize = 5;
/// Cards per shelf.
const CARDS: usize = 12;

/// How many songs, best for right now first, the planner keeps in order.
const TOP_AFFINITY: usize = 3000;

pub fn plan(input: &Input) -> Plan {
    let brain = Brain::new(input.lib, input.stats, input.now);
    let mut rng = fastrand::Rng::with_seed(input.seed);
    let ctx = Facts::new(input, &brain);
    Plan {
        insight: pick_insight(&ctx, input, &mut rng),
        heroes: pick_heroes(&ctx, input, &mut rng),
        shelves: pick_shelves(&ctx, input, &mut rng),
    }
}

/// A count at the start of a sentence: "Six", "Twelve" from 11 on as digits.
fn number_word(n: i64) -> String {
    const WORDS: [&str; 11] = [
        "Zero", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten",
    ];
    WORDS
        .get(n as usize)
        .map_or_else(|| n.to_string(), |w| w.to_string())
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
    brain: &'a Brain<'a>,
    now: i64,
    slot: usize,
    /// Song → its album's key.
    album_of: HashMap<i64, &'a str>,
    /// Songs, best for right now first.
    by_affinity: Vec<(&'a Track, f32)>,
    utc_offset: i64,
}

impl<'a> Facts<'a> {
    fn new(input: &'a Input, brain: &'a Brain<'a>) -> Self {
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
        // Home shows a handful: only the best few thousand need ordering
        // (sorting all of a 50,000-song library took most of the plan).
        if by_affinity.len() > TOP_AFFINITY {
            by_affinity.select_nth_unstable_by(TOP_AFFINITY, |a, b| b.1.total_cmp(&a.1));
            by_affinity.truncate(TOP_AFFINITY);
        }
        by_affinity.sort_by(|a, b| b.1.total_cmp(&a.1));
        Facts {
            lib: input.lib,
            stats: input.stats,
            brain,
            now: input.now,
            slot: (input.hour as usize / 3).min(7),
            album_of,
            by_affinity,
            utc_offset: input.utc_offset,
        }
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

    /// The local day a time falls on (days since 1970).
    fn day(&self, ts: i64) -> i64 {
        (ts + self.utc_offset).div_euclid(DAY)
    }

    fn is_weekend(&self, ts: i64) -> bool {
        // 1 January 1970 was a Thursday: 0 is Thursday, 2 Saturday, 3 Sunday.
        matches!(self.day(ts).rem_euclid(7), 2 | 3)
    }

    /// Plays (song's main artist) since `since`.
    fn artist_plays(&self, since: i64) -> impl Iterator<Item = (&'a str, &'a PlayRow)> + '_ {
        let lib = self.lib;
        self.stats.plays_since(since).filter_map(move |p| {
            let a = lib.get(p.track_id)?.primary_artist();
            (!a.is_empty()).then_some((a, p))
        })
    }

    /// The artist you've played on the most days in a row, up to today
    /// (or yesterday): (artist, days).
    fn streak(&self) -> Option<(String, i64)> {
        let mut days: HashMap<&str, HashSet<i64>> = HashMap::new();
        for (a, p) in self.artist_plays(self.now - 5 * WEEK) {
            days.entry(a).or_default().insert(self.day(p.ts));
        }
        let today = self.day(self.now);
        days.into_iter()
            .filter_map(|(a, d)| {
                let end = if d.contains(&today) { today } else { today - 1 };
                let n = (0..).take_while(|i| d.contains(&(end - i))).count() as i64;
                (n >= 3).then(|| (a.to_string(), n))
            })
            .max_by(|x, y| x.1.cmp(&y.1).then(y.0.cmp(&x.0)))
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

    /// Who weekends (or weekdays, today being one) are for: an artist
    /// whose share is at least twice as big on those days.
    fn day_kind_artist(&self) -> Option<(String, bool)> {
        let weekend = self.is_weekend(self.now);
        let (mut on, mut off) = (HashMap::<&str, f32>::new(), HashMap::<&str, f32>::new());
        for (a, p) in self.artist_plays(self.now - 5 * WEEK) {
            *if self.is_weekend(p.ts) == weekend {
                &mut on
            } else {
                &mut off
            }
            .entry(a)
            .or_default() += 1.0;
        }
        let (n_on, n_off) = (on.values().sum::<f32>(), off.values().sum::<f32>());
        if n_on < 10.0 || n_off < 10.0 {
            return None;
        }
        on.iter()
            .filter(|(_, n)| **n >= 5.0)
            .map(|(a, n)| (*a, n / n_on, off.get(a).copied().unwrap_or(0.0) / n_off))
            .filter(|(_, s_on, s_off)| *s_on >= 0.15 && *s_on >= 2.0 * s_off)
            .max_by(|x, y| x.1.total_cmp(&y.1))
            .map(|(a, _, _)| (a.to_string(), weekend))
    }

    /// Albums you started in the last two weeks and didn't finish:
    /// (album, songs heard to the end, songs).
    fn unfinished(&self) -> Vec<(&'a crate::library::Album, usize, usize)> {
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
                (completes >= 4 && last > 0 && self.now - last >= 3 * WEEK).then_some((a, last))
            })
            .collect();
        out.sort_by_key(|(a, last)| (std::cmp::Reverse(self.album_history(&a.tracks).0), *last));
        out
    }
}

// ---------------------------------------------------------------- insight

fn pick_insight(f: &Facts, input: &Input, rng: &mut fastrand::Rng) -> Option<(String, String)> {
    choose(insight_options(f, input), input.recent, rng)
}

/// Every true thing Home could say: (key, text, how interesting).
fn insight_options(f: &Facts, input: &Input) -> Vec<(String, String, f32)> {
    let mut options: Vec<(String, String, f32)> = Vec::new();
    if f.stats.is_empty() {
        options.push((
            "insight:new-listener".into(),
            "Play a few songs and Raag will start to learn what you like.".into(),
            1.0,
        ));
        return options;
    }
    // New music since you were last here.
    if let Some(last) = input.last_visit {
        let n = f
            .lib
            .visible()
            .filter(|t| t.added_at > last && !t.is_online())
            .count();
        if n > 0 {
            let text = if n == 1 {
                "A new song arrived since your last visit.".to_string()
            } else {
                format!("{n} new songs arrived since your last visit.")
            };
            options.push((format!("insight:new-since:{last}"), text, 0.9));
        }
    }
    // This week's favourite.
    if let Some((artist, n)) = f.top_artist_since(f.now - WEEK)
        && n >= 5
    {
        options.push((
            format!("insight:week-artist:{artist}"),
            format!("You've played {artist} {n} times this week."),
            0.8,
        ));
    }
    // Time spent listening this week.
    let ms: u64 = f
        .stats
        .plays_since(f.now - WEEK)
        .map(|p| p.listened_ms)
        .sum();
    let minutes = ms / 60_000;
    if minutes >= 20 {
        let (h, m) = (minutes / 60, minutes % 60);
        let text = match (h, m) {
            (0, m) => format!("You've listened for {m} minutes this week."),
            (1, 0) => "You've listened for an hour this week.".to_string(),
            (h, 0) => format!("You've listened for {h} hours this week."),
            (1, m) => format!("You've listened for an hour and {m} minutes this week."),
            (h, m) => format!("You've listened for {h} hours and {m} minutes this week."),
        };
        options.push(("insight:week-time".into(), text, 0.5));
    }
    // Someone you never skip.
    let mut per_artist: HashMap<String, (u32, u32)> = HashMap::new();
    for (id, s) in f.stats.all() {
        if let Some(t) = f.lib.get(*id) {
            let e = per_artist
                .entry(t.primary_artist().to_string())
                .or_default();
            e.0 += s.plays;
            e.1 += s.skips;
        }
    }
    if let Some((artist, (plays, _))) = per_artist
        .iter()
        .filter(|(a, (plays, skips))| {
            !a.is_empty() && *plays >= 8 && (*skips as f32) < 0.05 * *plays as f32
        })
        .max_by_key(|(_, (plays, _))| *plays)
    {
        options.push((
            format!("insight:finisher:{artist}"),
            format!("You finish almost every {artist} song you start."),
            0.6 + (*plays as f32 / 200.0).min(0.2),
        ));
    }
    // An old favourite gone quiet.
    if let Some((a, last)) = f.forgotten_albums().first() {
        let weeks = (f.now - last) / WEEK;
        options.push((
            format!("insight:forgotten:{}", a.key),
            format!("It's been {weeks} weeks since you played {}.", a.title),
            0.6,
        ));
    }
    // Who this time of day belongs to.
    let mut slot_love: HashMap<String, f32> = HashMap::new();
    for (id, s) in f.stats.all() {
        if let Some(t) = f.lib.get(*id) {
            *slot_love.entry(t.primary_artist().to_string()).or_default() += s.hours[f.slot];
        }
    }
    if let Some((artist, w)) = slot_love
        .iter()
        .filter(|(a, _)| !a.is_empty())
        .max_by(|a, b| a.1.total_cmp(b.1))
        && *w >= 1.0
    {
        let part = part_of_day(f.slot);
        options.push((
            format!("insight:slot:{}:{artist}", f.slot),
            format!("Your {part}s lean towards {artist}."),
            0.55,
        ));
    }
    // A streak.
    if let Some((artist, n)) = f.streak() {
        options.push((
            format!("insight:streak:{artist}"),
            format!("{} days in a row with {artist}.", number_word(n)),
            0.7 + (n as f32 / 30.0).min(0.25),
        ));
    }
    // Where your taste is going.
    if let Some(artist) = f.rising() {
        options.push((
            format!("insight:rising:{artist}"),
            format!("Lately you've been playing a lot more {artist}."),
            0.7,
        ));
    }
    // Weekends (or weekdays).
    if let Some((artist, weekend)) = f.day_kind_artist() {
        let days = if weekend { "Weekends" } else { "Weekdays" };
        options.push((
            format!("insight:days:{weekend}:{artist}"),
            format!("{days} are for {artist}."),
            0.6,
        ));
    }
    // This time last year.
    if let Some((artist, _)) = f.year_ago() {
        options.push((
            format!("insight:year-ago:{artist}"),
            format!("This time last year, you were playing {artist} most."),
            0.8,
        ));
    }
    // An album left halfway.
    if let Some((a, n, m)) = f.unfinished().first() {
        options.push((
            format!("insight:unfinished:{}", a.key),
            format!("You're {n} songs into {}, with {} to go.", a.title, m - n),
            0.5,
        ));
    }
    // How much music there is.
    let songs: Vec<&Track> = f.lib.visible().filter(|t| !t.is_online()).collect();
    if songs.len() >= 20 {
        let minutes = songs.iter().map(|t| t.duration_ms).sum::<u64>() / 60_000;
        let length = match minutes / 60 {
            0 => format!("{minutes} minutes"),
            1 => "over an hour".to_string(),
            h => format!("{h} hours"),
        };
        options.push((
            "insight:library".into(),
            format!(
                "{} songs, {length} of music, all on this computer.",
                songs.len()
            ),
            0.2,
        ));
    }
    options
}

/// The most interesting option not shown lately (or, if all were, the
/// one shown longest ago), with a little chance in it.
fn choose(
    options: Vec<(String, String, f32)>,
    recent: &[String],
    rng: &mut fastrand::Rng,
) -> Option<(String, String)> {
    let age = |key: &str| recent.iter().rev().position(|k| k == key);
    options
        .into_iter()
        .map(|(k, t, interest)| {
            // Shown on the last visit: hardly; a few visits ago: less.
            let freshness = match age(&k) {
                None => 1.0,
                Some(n) if n < 8 => 0.1,
                Some(n) if n < 20 => 0.6,
                Some(_) => 0.9,
            };
            let score = interest * freshness * (0.75 + 0.5 * rng.f32());
            (k, t, score)
        })
        .max_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(k, t, _)| (k, t))
}

// ---------------------------------------------------------------- right now

/// How many picks "Right Now" shows.
const HEROES: usize = 5;

fn pick_heroes(f: &Facts, input: &Input, rng: &mut fastrand::Rng) -> Vec<Hero> {
    let part = part_of_day(f.slot);
    let mut options: Vec<(Card, String, f32)> = Vec::new();
    // Albums: how much you'd enjoy their best songs now.
    for a in f.albums() {
        let mut scores: Vec<f32> = a
            .tracks
            .iter()
            .filter_map(|id| f.lib.get(*id))
            .map(|t| f.brain.affinity(t))
            .collect();
        scores.sort_by(|x, y| y.total_cmp(x));
        let n = scores.len().min(3);
        if n == 0 {
            continue;
        }
        let score = scores[..n].iter().sum::<f32>() / n as f32;
        options.push((Card::Album(a.key.clone()), album_reason(f, a, part), score));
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
        options.push((Card::Mix(m.id.clone()), reason, score));
    }
    // Someone you've been playing a lot more lately.
    if let Some(artist) = f.rising() {
        options.push((
            Card::Artist(artist),
            "You've been playing them a lot more lately".into(),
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
            format!("Your most-played artist this week, {n} plays"),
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
    if completes == 0 {
        return if f.now - a.added_at < 2 * WEEK {
            "New in your library".into()
        } else {
            "In your library, waiting for a first listen".into()
        };
    }
    if completes >= 4 && f.now - last >= 3 * WEEK {
        return format!("You haven't played this in {} weeks", (f.now - last) / WEEK);
    }
    if let Some((_, n, m)) = f.unfinished().into_iter().find(|(x, _, _)| x.key == a.key) {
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
    if f.now - last < WEEK {
        return "On repeat this week".into();
    }
    "One of your favourites".into()
}

// ---------------------------------------------------------------- shelves

fn pick_shelves(f: &Facts, input: &Input, rng: &mut fastrand::Rng) -> Vec<Shelf> {
    let candidates: Vec<(Shelf, f32)> = [
        shelf_mixes(input),
        shelf_repeat(f),
        shelf_new(f),
        shelf_recent(f),
        shelf_forgotten(f),
        shelf_because(f),
        shelf_slot(f),
        shelf_deep(f),
        shelf_finished(f),
        shelf_artists(f),
        shelf_unplayed(f),
        shelf_unfinished(f),
        shelf_year_ago(f),
        shelf_together(f),
    ]
    .into_iter()
    .flatten()
    .collect();
    let last_visit: HashSet<&String> = input.recent.iter().rev().take(10).collect();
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
    scored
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

fn shelf_forgotten(f: &Facts) -> Option<(Shelf, f32)> {
    let albums = f.forgotten_albums();
    (albums.len() >= 3).then(|| {
        shelf(
            "forgotten",
            "Forgotten Favourites",
            "Albums you loved and haven't played in a while",
            albums
                .into_iter()
                .take(18)
                .map(|(a, _)| Card::Album(a.key.clone()))
                .collect(),
            0.75,
        )
    })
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
        format!("Because You Played {}", found.name),
        "Their albums, and the artists they work with",
        albums
            .into_iter()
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
    let albums = f.unfinished();
    (albums.len() >= 2).then(|| {
        shelf(
            "unfinished",
            "Pick Up Where You Left Off",
            "Albums you started lately and didn't finish",
            albums
                .into_iter()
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

fn shelf_unplayed(f: &Facts) -> Option<(Shelf, f32)> {
    let mut songs: Vec<&Track> = f
        .by_affinity
        .iter()
        .map(|(t, _)| *t)
        .filter(|t| {
            f.now - t.added_at > 30 * DAY && f.stat(t.id).is_none() && t.duplicate_of.is_none()
        })
        .collect();
    if songs.len() < 6 {
        return None;
    }
    songs.truncate(18);
    Some(shelf(
        "unplayed",
        "Never Played",
        "In your library a while, waiting for a first listen",
        songs.into_iter().map(|t| Card::Song(t.id)).collect(),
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
}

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
        Memory { learned, recent }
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

    /// A plan was shown: count its shelves and Right Now, and remember
    /// what it showed.
    pub fn shown(&mut self, plan: &Plan) {
        let kinds = plan
            .shelves
            .iter()
            .map(|s| s.kind)
            .chain(plan.heroes.iter().map(|h| h.kind));
        for kind in kinds {
            let e = self.entry(kind);
            e.fade();
            e.shown += 1;
        }
        self.recent.extend(plan.keys());
        let extra = self.recent.len().saturating_sub(REMEMBER);
        self.recent.drain(..extra);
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
pub fn line_candidates(lib: &Library, stats: &Stats, now: i64) -> Vec<i64> {
    let brain = Brain::new(lib, stats, now);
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
            last_visit: Some(NOW - 2 * DAY),
            utc_offset: 0,
        })
    }

    #[test]
    fn a_new_listener_is_told_raag_will_learn() {
        let lib = library();
        let stats = Stats::from_plays(&[], NOW);
        let p = plan_with(&lib, &stats, 1, &[], &HashMap::new());
        assert!(p.insight.unwrap().1.contains("learn"));
        // Still something to play right now.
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
        // The insight is one of the true things about this history.
        let (_, text) = p.insight.unwrap();
        assert!(
            text.contains("Karan Aujla")
                || text.contains("listened")
                || text.contains("Bipolar")
                || text.contains("new song"),
            "{text}"
        );
    }

    #[test]
    fn every_visit_is_different() {
        let lib = library();
        let stats = Stats::from_plays(&history(), NOW);
        let learned = HashMap::new();
        let mut recent: Vec<String> = Vec::new();
        let mut insights = HashSet::new();
        let mut heroes = HashSet::new();
        for visit in 0..4 {
            let p = plan_with(&lib, &stats, visit, &recent, &learned);
            insights.insert(p.insight.clone().unwrap().0);
            if let Some(h) = p.heroes.first() {
                heroes.insert(h.key.clone());
            }
            recent.extend(p.keys());
        }
        assert!(insights.len() >= 3, "{insights:?}");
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
        m.shown(&p);
        let kind = p.shelves[0].kind;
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
            m.shown(&p);
        }
        assert!(m.recent.len() <= REMEMBER);
    }

    fn options(lib: &Library, stats: &Stats) -> Vec<String> {
        let learned = HashMap::new();
        let input = Input {
            lib,
            stats,
            mixes: &[],
            now: NOW,
            hour: 20,
            seed: 0,
            learned: &learned,
            recent: &[],
            last_visit: None,
            utc_offset: 0,
        };
        let brain = Brain::new(lib, stats, NOW);
        let f = Facts::new(&input, &brain);
        insight_options(&f, &input)
            .into_iter()
            .map(|(_, t, _)| t)
            .collect()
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
        let said = options(&lib, &stats);
        // Karan Aujla every day this week.
        assert!(
            said.iter()
                .any(|t| t == "Six days in a row with Karan Aujla."),
            "{said:?}"
        );
        assert!(
            said.iter()
                .any(|t| t == "This time last year, you were playing Navaan Sandhu most."),
            "{said:?}"
        );
        // Inferno: three of its four songs, four days ago.
        assert!(
            said.iter()
                .any(|t| t == "You're 3 songs into Inferno, with 1 to go."),
            "{said:?}"
        );
        let p = plan_with(&lib, &stats, 1, &[], &HashMap::new());
        assert!(p.keys().iter().any(|k| k.starts_with("insight:")));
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
