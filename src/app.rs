//! Application context: owns the library, brain, player and UI, and routes
//! events between them.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use adw::prelude::*;
use gtk::{gio, glib};

use crate::color::{self, Palette};
use crate::config::{self, Paths};
use crate::library::db::{Db, PlayRow};
use crate::library::lrclib;
use crate::library::lyrics::parse_lrc;
use crate::library::{import, organize};
use crate::library::scanner::{self, ScanEvent};
use crate::library::{Library, Track, watcher};
use crate::mpris;
use crate::online::{self, Song, Ytm};
use crate::player::{PlayState, Player, PlayerEvent, Repeat, Resolve};
use crate::smart::{Brain, Mix, Stats};
use crate::ui::common::Covers;
use crate::ui::vibe::Vibe;
use crate::ui::window::{self, Ui};

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProgressStyle {
    Line,
    Squiggle,
    Live,
    Comet,
}

impl ProgressStyle {
    pub const ALL: [ProgressStyle; 4] = [ProgressStyle::Line, ProgressStyle::Squiggle, ProgressStyle::Live, ProgressStyle::Comet];

    pub fn name(self) -> &'static str {
        match self {
            ProgressStyle::Line => "Line",
            ProgressStyle::Squiggle => "Squiggle",
            ProgressStyle::Live => "Live bars",
            ProgressStyle::Comet => "Comet",
        }
    }

    fn key(self) -> &'static str {
        match self {
            ProgressStyle::Line => "line",
            ProgressStyle::Squiggle => "squiggle",
            ProgressStyle::Live => "live",
            ProgressStyle::Comet => "comet",
        }
    }
}

/// Home sections the user can switch off ("Customize Home").
pub const HOME_SECTIONS: [(&str, &str); 8] = [
    ("downloads", "New downloads"),
    ("quick", "Quick picks"),
    ("mixes", "Made for you"),
    ("played", "Recently played"),
    ("artists", "Your top artists"),
    ("repeat", "On repeat"),
    ("recent", "Recently added"),
    ("rediscover", "Jump back in"),
];

type NowFn = Box<dyn Fn(&gtk::Widget, Option<i64>, bool)>;
type FavFn = Box<dyn Fn(&gtk::Widget, i64, bool)>;
/// (widget, the song it shows or None for any, callback)
type FavWatch = (glib::WeakRef<gtk::Widget>, Option<i64>, FavFn);
type DlFn = Box<dyn Fn(&gtk::Widget, DlState)>;

/// Lyrics found online for a song.
struct Found {
    /// Timed LRC when `synced`, else plain text.
    text: String,
    stretched: bool,
    synced: bool,
    /// "LRCLIB" or "YouTube Music".
    source: &'static str,
}

/// Songs waiting to be downloaded, and what to call them while they are.
pub struct DownloadJob {
    label: String,
    video_ids: Vec<String>,
}

/// A playlist you made. Songs are kept by file path, so they survive
/// rescans and moves made by Organize Library.
#[derive(Clone, Debug)]
pub struct Playlist {
    pub id: i64,
    pub name: String,
    pub paths: Vec<String>,
}

type PlaylistFn = Box<dyn Fn(&gtk::Widget)>;

/// What a song's download button should show.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DlState {
    Available,
    Queued,
    InLibrary,
}

pub struct Ctx {
    pub app: adw::Application,
    pub paths: Paths,
    pub db: Db,
    /// Settings (GSettings).
    pub prefs: crate::prefs::Prefs,
    pub lib: RefCell<Library>,
    pub stats: RefCell<Stats>,
    pub mixes: RefCell<Vec<Mix>>,
    pub player: Player,
    pub vibe: Rc<Vibe>,
    pub covers: Covers,
    pub ui: OnceCell<Ui>,
    pub mpris: RefCell<Option<Rc<mpris_server::Player>>>,
    /// "Playing from …"
    pub source: RefCell<String>,
    pub favs: RefCell<HashSet<String>>,
    pub downloads: RefCell<Option<import::Found>>,
    /// Songs with an LRCLIB lookup in flight.
    lyrics_pending: RefCell<HashSet<i64>>,
    /// Songs whose lookup failed (offline, rate-limited) → when.
    lyrics_failed: RefCell<std::collections::HashMap<i64, i64>>,
    pub importing: Cell<bool>,
    rng: RefCell<fastrand::Rng>,
    roots: RefCell<Vec<PathBuf>>,
    scanning: Cell<bool>,
    rescan_queued: Cell<bool>,
    rescan_requested: Cell<bool>,
    watcher: RefCell<Option<notify::RecommendedWatcher>>,
    /// Bumped whenever watching starts or stops, so a slow start that was
    /// overtaken is dropped.
    watch_gen: Cell<u64>,
    inhibit: Cell<Option<u32>>,
    hold: RefCell<Option<gio::ApplicationHoldGuard>>,
    accent: gtk::CssProvider,
    last_save: Cell<i64>,
    library_was_empty: Cell<bool>,
    now_watchers: RefCell<Vec<(glib::WeakRef<gtk::Widget>, NowFn)>>,
    fav_watchers: RefCell<Vec<FavWatch>>,
    dl_watchers: RefCell<Vec<(glib::WeakRef<gtk::Widget>, String, DlFn)>>,
    /// YouTube Music: running when it's turned on, gytmdl is installed and
    /// we're not working offline.
    ytm: RefCell<Option<Ytm>>,
    /// Stream URLs by online track id, with when they were fetched.
    streams: RefCell<std::collections::HashMap<i64, (String, i64)>>,
    resolving: RefCell<HashSet<i64>>,
    dl_queue: RefCell<std::collections::VecDeque<DownloadJob>>,
    /// A rescan is on its way because a song's file went missing.
    gone_rescan: Cell<bool>,
    dl_running: Cell<bool>,
    /// Lyrics search: the index, whether it's out of date, and whether a
    /// rebuild is running.
    lyrics_index: RefCell<Rc<crate::library::lyrics_index::LyricsIndex>>,
    lyrics_stale: Cell<bool>,
    lyrics_building: Cell<bool>,
    /// Video ids queued or downloading.
    dl_pending: RefCell<HashSet<String>>,
    /// A library tool (organize, fix lyrics) is running.
    pub tool_running: Cell<bool>,
    pub playlists: RefCell<Vec<Playlist>>,
    /// The Audio Output panel while it's open (for live levels).
    pub output_panel: RefCell<Option<Rc<crate::ui::output::Panel>>>,
    last_output_check: Cell<i64>,
    playlist_watchers: RefCell<Vec<(glib::WeakRef<gtk::Widget>, PlaylistFn)>>,
}

impl Ctx {
    pub fn start(app: &adw::Application) -> Rc<Ctx> {
        let paths = Paths::new();
        let db = Db::open(&paths.db).expect("cannot open library database");
        let prefs = crate::prefs::Prefs::open();
        prefs.migrate_from(&db);
        // Older versions handed downloads a temporary cookie file; one may
        // be left from a download that was cut short. (Not from test runs:
        // they share the real runtime folder.)
        if !crate::debug::active() {
            let _ = std::fs::remove_file(glib::user_runtime_dir().join("raag-ytm-cookies.txt"));
        }
        crate::debug::mark("activate");
        let lib = Library::build(db.load_tracks().unwrap_or_default());
        crate::debug::mark("library loaded");
        let stats = Stats::from_plays(&db.load_plays().unwrap_or_default(), now());
        let roots: Vec<PathBuf> = Some(prefs.strv("library-folders").into_iter().map(PathBuf::from).collect())
            .filter(|v: &Vec<PathBuf>| !v.is_empty())
            .unwrap_or_else(config::default_roots);
        let favs: HashSet<String> = db.load_favs().into_iter().collect();
        let playlists: Vec<Playlist> = db.load_playlists().into_iter().map(|(id, name, paths)| Playlist { id, name, paths }).collect();
        let covers = Covers::new(paths.covers.clone());

        let ctx = Rc::new_cyclic(|weak: &Weak<Ctx>| {
            let (w1, w2, w3) = (weak.clone(), weak.clone(), weak.clone());
            let player = Player::new(
                Box::new(move |id| w1.upgrade().map(|c| c.resolve(id)).unwrap_or(Resolve::Missing)),
                Box::new(move |queue| w2.upgrade().map(|c| c.more_like(queue)).unwrap_or_default()),
                Box::new(move |ids, first| {
                    w3.upgrade().map(|c| c.smart_shuffle(ids, first)).unwrap_or_else(|| ids.to_vec())
                }),
            )
            .expect("GStreamer playbin is missing");
            Ctx {
                app: app.clone(),
                library_was_empty: Cell::new(lib.tracks.is_empty()),
                lib: RefCell::new(lib),
                stats: RefCell::new(stats),
                mixes: RefCell::default(),
                paths,
                db,
                prefs,
                player,
                vibe: Rc::new(Vibe::default()),
                covers,
                ui: OnceCell::new(),
                mpris: RefCell::new(None),
                source: RefCell::new(String::new()),
                favs: RefCell::new(favs),
                downloads: RefCell::new(None),
                lyrics_pending: RefCell::default(),
                lyrics_failed: RefCell::default(),
                importing: Cell::new(false),
                rng: RefCell::new(fastrand::Rng::new()),
                roots: RefCell::new(roots),
                scanning: Cell::new(false),
                rescan_queued: Cell::new(false),
                rescan_requested: Cell::new(false),
                watcher: RefCell::new(None),
                watch_gen: Cell::new(0),
                inhibit: Cell::new(None),
                hold: RefCell::new(None),
                accent: gtk::CssProvider::new(),
                last_save: Cell::new(0),
                now_watchers: RefCell::default(),
                fav_watchers: RefCell::default(),
                dl_watchers: RefCell::default(),
                ytm: RefCell::new(None),
                streams: RefCell::default(),
                resolving: RefCell::default(),
                dl_queue: RefCell::default(),
                gone_rescan: Cell::new(false),
                dl_running: Cell::new(false),
                lyrics_index: RefCell::default(),
                lyrics_stale: Cell::new(true),
                lyrics_building: Cell::new(false),
                dl_pending: RefCell::default(),
                tool_running: Cell::new(false),
                playlists: RefCell::new(playlists),
                output_panel: RefCell::new(None),
                last_output_check: Cell::new(0),
                playlist_watchers: RefCell::default(),
            }
        });

        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &ctx.accent, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
            let settings = gtk::Settings::for_display(&display);
            ctx.vibe.motion.set(settings.is_gtk_enable_animations());
            let c = ctx.clone();
            settings.connect_gtk_enable_animations_notify(move |s| c.vibe.motion.set(s.is_gtk_enable_animations()));
        }
        let p = ctx.player.clone();
        ctx.vibe.set_clock(move || p.running_time_ns());
        let album = ctx.pref_bool("album-colours");
        ctx.vibe.match_colors.set(album);
        crate::ui::set_album_colours(album);
        crate::ui::apply_style(&ctx);
        *ctx.source.borrow_mut() = ctx.db.setting("session.source").unwrap_or_default();

        // Until it's changed here, the system remembers the volume.
        if ctx.prefs.is_set("volume") {
            ctx.player.set_volume(ctx.prefs.double("volume"));
        }
        ctx.player.set_autoplay(ctx.pref_bool("autoplay"));
        ctx.player.set_mono(ctx.pref_bool("audio.mono"));
        ctx.player.set_balance(ctx.prefs.double("audio-balance"));
        if let Some(dev) = Some(ctx.prefs.string("audio-device")).filter(|d| !d.is_empty()) {
            ctx.player.set_output(Some(&dev));
        }
        ctx.player.set_gapless(ctx.pref_bool("gapless"));
        ctx.player.set_shuffle(ctx.prefs.bool("shuffle"));
        ctx.player.set_repeat(match Some(ctx.prefs.string("repeat")).as_deref() {
            Some("all") => Repeat::All,
            Some("one") => Repeat::One,
            _ => Repeat::Off,
        });

        ctx.rebuild_mixes();
        let ui = window::build(&ctx);
        let _ = ctx.ui.set(ui);
        crate::debug::mark("window built");

        let c = ctx.clone();
        ctx.player.connect(move |ev| c.on_player_event(ev));
        ctx.update_spectrum();
        let c = ctx.clone();
        ctx.ui().window.connect_visible_notify(move |w| {
            c.update_spectrum();
            if w.is_visible() {
                c.ui().set_position(c.player.position_ms(), c.player.duration_ms());
            }
        });
        crate::debug::timed("startup: online", || ctx.apply_online());
        crate::debug::timed("startup: playlists", || ctx.playlists_changed_home(false));

        crate::debug::timed("startup: downloads check", || ctx.check_downloads());
        crate::debug::timed("startup: library views", || ctx.refresh_library_views());
        crate::debug::timed("startup: restore session", || ctx.restore_session());
        if ctx.pref_bool("watch") {
            crate::debug::timed("startup: watcher", || ctx.start_watching());
        }
        crate::debug::timed("startup: scan start", || ctx.scan());
        crate::debug::timed("startup: mpris", || mpris::start(&ctx));
        crate::debug::timed("startup: accent", || ctx.apply_accent(ctx.vibe_palette_target()));

        // Keep Home current as the day moves on.
        let weak = Rc::downgrade(&ctx);
        glib::timeout_add_seconds_local(30 * 60, move || {
            let Some(c) = weak.upgrade() else { return glib::ControlFlow::Break };
            c.rebuild_mixes();
            c.check_downloads();
            c.refresh_library_views();
            glib::ControlFlow::Continue
        });

        ctx.ui().window.present();
        crate::debug::mark("window presented");
        // Lyrics search, built in the background once startup has settled.
        let weak = Rc::downgrade(&ctx);
        glib::timeout_add_seconds_local_once(5, move || {
            if let Some(c) = weak.upgrade() {
                c.refresh_lyrics_index();
            }
        });
        // "Playing on …": a moment after startup, and whenever the window
        // comes back into focus (headphones may have come or gone).
        let weak = Rc::downgrade(&ctx);
        glib::timeout_add_seconds_local_once(2, move || {
            if let Some(c) = weak.upgrade() {
                c.refresh_output();
            }
        });
        let weak = Rc::downgrade(&ctx);
        ctx.ui().window.connect_is_active_notify(move |w| {
            if w.is_active()
                && let Some(c) = weak.upgrade() {
                    c.refresh_output();
                }
        });
        crate::debug::maybe_snapshot(&ctx);
        ctx
    }

    pub fn ui(&self) -> &Ui {
        self.ui.get().expect("UI is built")
    }

    // ---------- preferences ----------

    /// An on/off setting; `key` is the app's name for it ("audio.mono"),
    /// see `prefs::key`. Defaults are in the schema.
    pub fn pref_bool(&self, key: &str) -> bool {
        self.prefs.bool(&crate::prefs::key(key))
    }

    pub fn set_pref_bool(&self, key: &str, on: bool) {
        self.prefs.set_bool(&crate::prefs::key(key), on);
    }

    /// One of `options`, stored under `key`.
    pub fn choice(&self, key: &str, options: &[&'static str], default: &'static str) -> &'static str {
        let v = self.prefs.string(&crate::prefs::key(key));
        options.iter().copied().find(|o| *o == v).unwrap_or(default)
    }

    pub fn set_choice(&self, key: &str, value: &str) {
        self.prefs.set_string(&crate::prefs::key(key), value);
    }

    pub fn progress_style(&self) -> ProgressStyle {
        let key = self.prefs.string("progress-style");
        ProgressStyle::ALL.into_iter().find(|s| s.key() == key).unwrap_or(ProgressStyle::Line)
    }

    pub fn set_progress_style(&self, s: ProgressStyle) {
        self.prefs.set_string("progress-style", s.key());
        self.ui().set_progress_style(s);
        self.update_spectrum();
    }

    /// Analyse the sound only while something on screen shows it: Now
    /// Playing, or the Live seek bar, in a visible window.
    pub fn update_spectrum(&self) {
        let Some(ui) = self.ui.get() else { return };
        let shown = ui.window.is_visible() && (ui.np_open() || self.progress_style() == ProgressStyle::Live);
        self.player.set_spectrum(shown);
        if !shown {
            self.vibe.clear_spectrum();
        }
    }

    pub fn home_section(&self, key: &str) -> bool {
        self.pref_bool(&format!("home.{key}"))
    }

    pub fn set_album_colours(&self, on: bool) {
        self.set_pref_bool("album-colours", on);
        self.vibe.match_colors.set(on);
        crate::ui::set_album_colours(on);
        crate::ui::apply_style(self);
        self.vibe.refresh_palette();
        self.apply_accent(self.vibe_palette_target());
        self.ui().show_album_colours(on);
    }

    pub fn set_watch(self: &Rc<Self>, on: bool) {
        self.set_pref_bool("watch", on);
        if on {
            self.start_watching();
            self.scan();
        } else {
            self.watch_gen.set(self.watch_gen.get() + 1);
            self.watcher.replace(None);
        }
    }

    pub fn music_root(&self) -> PathBuf {
        self.roots.borrow().first().cloned().unwrap_or_else(|| config::default_roots().remove(0))
    }

    /// "~/Music"
    pub fn music_root_label(&self) -> String {
        let root = self.music_root();
        match root.strip_prefix(glib::home_dir()) {
            Ok(rel) => format!("~/{}", rel.display()),
            Err(_) => root.display().to_string(),
        }
    }

    // ---------- watchers (rows that react to the current song / hearts) ----------

    /// Call `f` now and whenever the current song or play state changes,
    /// for as long as `widget` lives.
    pub fn watch_now(&self, widget: &impl IsA<gtk::Widget>, f: impl Fn(&gtk::Widget, Option<i64>, bool) + 'static) {
        let w = widget.upcast_ref::<gtk::Widget>();
        f(w, self.player.current(), self.player.state() == PlayState::Playing);
        self.now_watchers.borrow_mut().push((w.downgrade(), Box::new(f)));
    }

    fn emit_now(&self) {
        let cur = self.player.current();
        let playing = self.player.state() == PlayState::Playing;
        self.now_watchers.borrow_mut().retain(|(w, f)| match w.upgrade() {
            Some(w) => {
                f(&w, cur, playing);
                true
            }
            None => false,
        });
    }

    pub fn watch_fav(&self, widget: &impl IsA<gtk::Widget>, id: i64, f: impl Fn(&gtk::Widget, bool) + 'static) {
        let w = widget.upcast_ref::<gtk::Widget>();
        f(w, self.is_fav(id));
        self.fav_watchers.borrow_mut().push((w.downgrade(), Some(id), Box::new(move |w, _, on| f(w, on))));
    }

    /// For a widget that shows different songs over time (a reused list
    /// row): told about every favourite change, with the song's id.
    pub fn watch_any_fav(&self, widget: &impl IsA<gtk::Widget>, f: impl Fn(&gtk::Widget, i64, bool) + 'static) {
        self.fav_watchers.borrow_mut().push((widget.upcast_ref::<gtk::Widget>().downgrade(), None, Box::new(f)));
    }

    // ---------- audio output ----------

    /// Play through this output from now on (remembered).
    pub fn set_output(self: &Rc<Self>, o: &crate::audio::Output) {
        self.prefs.set_string("audio-device", &o.node);
        self.player.set_output(Some(&o.node));
        self.ui().sidebar.set_output(&o.name, o.kind.icon());
    }

    /// Which of `outputs` Raag plays through: the one picked, if it's
    /// there, else the system default.
    pub fn current_output(&self, outputs: &[crate::audio::Output]) -> Option<usize> {
        let picked = self.prefs.string("audio-device");
        outputs.iter().position(|o| !picked.is_empty() && o.node == picked).or_else(|| outputs.iter().position(|o| o.default))
    }

    /// A fresh device list: keep "Playing on" in the sidebar right.
    pub fn note_outputs(&self, outputs: &[crate::audio::Output]) {
        self.last_output_check.set(now());
        match self.current_output(outputs).and_then(|i| outputs.get(i)) {
            Some(o) => self.ui().sidebar.set_output(&o.name, o.kind.icon()),
            None => self.ui().sidebar.set_output("System default", "speaker"),
        }
    }

    /// Look the outputs up in the background (startup, coming back to the
    /// window: headphones may have come or gone).
    pub fn refresh_output(self: &Rc<Self>) {
        if now() - self.last_output_check.get() < 15 {
            return;
        }
        self.last_output_check.set(now());
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(crate::audio::outputs());
        });
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            if let Ok(outputs) = rx.recv().await {
                ctx.note_outputs(&outputs);
            }
        });
    }

    pub fn set_mono(&self, on: bool) {
        self.set_pref_bool("audio.mono", on);
        self.player.set_mono(on);
    }

    pub fn set_balance(&self, v: f64) {
        self.prefs.set_double("audio-balance", (v * 100.0).round() / 100.0);
        self.player.set_balance(v);
    }

    // ---------- playlists ----------

    pub fn playlist(&self, id: i64) -> Option<Playlist> {
        self.playlists.borrow().iter().find(|p| p.id == id).cloned()
    }

    /// The songs of a playlist that are in the library, in order.
    pub fn playlist_ids(&self, p: &Playlist) -> Vec<i64> {
        let lib = self.lib.borrow();
        p.paths.iter().filter_map(|path| lib.id_for_path(std::path::Path::new(path))).collect()
    }

    /// Call `f` whenever any playlist changes, for as long as `widget` lives.
    pub fn watch_playlists(&self, widget: &impl IsA<gtk::Widget>, f: impl Fn(&gtk::Widget) + 'static) {
        self.playlist_watchers.borrow_mut().push((widget.upcast_ref::<gtk::Widget>().downgrade(), Box::new(f)));
    }

    fn playlists_changed(self: &Rc<Self>) {
        self.playlists_changed_home(true);
    }

    /// `home`: also rebuild Home's quick picks (not at startup, where the
    /// library refresh right after builds Home anyway).
    fn playlists_changed_home(self: &Rc<Self>, home: bool) {
        let names: Vec<(i64, String)> = self.playlists.borrow().iter().map(|p| (p.id, p.name.clone())).collect();
        crate::ui::widgets::set_playlist_menu(names);
        self.ui().sidebar.refresh_playlists(self);
        if home {
            self.ui().refresh_home_later(self);
        }
        let live: Vec<(gtk::Widget, usize)> = {
            let mut ws = self.playlist_watchers.borrow_mut();
            ws.retain(|(w, _)| w.upgrade().is_some());
            ws.iter().enumerate().filter_map(|(i, (w, _))| Some((w.upgrade()?, i))).collect()
        };
        for (w, i) in live {
            let ws = self.playlist_watchers.borrow();
            if let Some((_, f)) = ws.get(i) {
                f(&w);
            }
        }
    }

    fn save_playlist(self: &Rc<Self>, id: i64) {
        if let Some(p) = self.playlist(id) {
            self.db.set_playlist_tracks(id, &p.paths);
        }
        self.playlists_changed();
    }

    /// Paths of local songs (streams can't go in a playlist).
    fn paths_of(&self, ids: &[i64]) -> Vec<String> {
        let lib = self.lib.borrow();
        ids.iter().filter_map(|id| lib.get(*id)).filter(|t| !t.is_online()).map(|t| t.path.to_string_lossy().into_owned()).collect()
    }

    pub fn create_playlist(self: &Rc<Self>, name: &str, ids: &[i64]) -> Option<i64> {
        let id = self.db.create_playlist(name, now())?;
        let paths = self.paths_of(ids);
        self.playlists.borrow_mut().push(Playlist { id, name: name.to_string(), paths: paths.clone() });
        self.db.set_playlist_tracks(id, &paths);
        self.playlists_changed();
        self.ui().toast(&if paths.is_empty() { format!("Made “{name}”") } else { format!("Made “{name}” with {}", crate::ui::widgets::plural(paths.len(), "song")) });
        Some(id)
    }

    pub fn add_to_playlist(self: &Rc<Self>, id: i64, ids: &[i64]) {
        let Some((name, added)) = self.add_to_playlist_quietly(id, ids) else { return };
        if added == 0 {
            self.ui().toast(&format!("Already in “{name}”"));
        } else {
            self.ui().toast(&if added == 1 { format!("Added to “{name}”") } else { format!("Added {added} songs to “{name}”") });
        }
    }

    /// Add songs without a toast; returns the playlist's name and how many
    /// were new to it.
    pub fn add_to_playlist_quietly(self: &Rc<Self>, id: i64, ids: &[i64]) -> Option<(String, usize)> {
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
            let Some(p) = lists.iter_mut().find(|p| p.id == id) else { return };
            let Some(at) = p.paths.iter().position(|x| x == path) else { return };
            p.paths.remove(at);
            (p.name.clone(), at)
        };
        self.save_playlist(id);
        let toast = adw::Toast::builder().title(glib::markup_escape_text(&format!("Removed from “{name}”"))).button_label("Undo").timeout(5).build();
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
            let Some(p) = lists.iter_mut().find(|p| p.id == id) else { return };
            let (Some(from), Some(to)) = (p.paths.iter().position(|x| x == from_path), p.paths.iter().position(|x| x == to_path)) else { return };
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
        let Some(gone) = self.playlist(id) else { return };
        self.playlists.borrow_mut().retain(|p| p.id != id);
        self.db.delete_playlist(id);
        self.ui().playlist_deleted(id);
        self.playlists_changed();
        let toast = adw::Toast::builder().title(glib::markup_escape_text(&format!("Deleted “{}”", gone.name))).button_label("Undo").timeout(6).build();
        let ctx = self.clone();
        toast.connect_button_clicked(move |_| {
            if let Some(new_id) = ctx.db.create_playlist(&gone.name, now()) {
                ctx.db.set_playlist_tracks(new_id, &gone.paths);
                ctx.playlists.borrow_mut().push(Playlist { id: new_id, ..gone.clone() });
                ctx.playlists_changed();
            }
        });
        self.ui().add_toast(toast);
    }

    // ---------- favourites ----------

    pub fn is_fav(&self, id: i64) -> bool {
        let lib = self.lib.borrow();
        lib.get(id).and_then(|t| t.path.to_str()).is_some_and(|p| self.favs.borrow().contains(p))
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
        let Some(path) = self.lib.borrow().get(id).and_then(|t| t.path.to_str().map(str::to_string)) else { return };
        let on = !self.favs.borrow().contains(&path);
        if on {
            self.favs.borrow_mut().insert(path.clone());
        } else {
            self.favs.borrow_mut().remove(&path);
        }
        self.db.set_fav(&path, on, now());
        self.fav_watchers.borrow_mut().retain(|(w, wid, f)| match w.upgrade() {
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

    // ---------- library ----------

    pub fn scan(self: &Rc<Self>) {
        if self.scanning.replace(true) {
            self.rescan_queued.set(true);
            return;
        }
        self.ui().set_scanning(Some(0.0));
        let rx = scanner::spawn(self.paths.db.clone(), self.roots.borrow().clone(), self.paths.covers.clone());
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let mut last_reload = 0;
            let mut manual_toast = false;
            while let Ok(ev) = rx.recv().await {
                match ev {
                    ScanEvent::Progress { done, total } => {
                        ctx.ui().set_scanning(Some(done as f64 / total.max(1) as f64));
                    }
                    ScanEvent::Batch => {
                        // First run: show songs as they arrive. Otherwise wait
                        // for the end, so downloads don't trigger rebuild storms.
                        if ctx.lib.borrow().tracks.is_empty() && now() - last_reload >= 2 {
                            last_reload = now();
                            ctx.reload_library();
                        }
                    }
                    ScanEvent::Done(summary) => {
                        crate::debug::mark("scan done");
                        ctx.ui().clear_problem();
                        let changed = !summary.added.is_empty() || summary.updated > 0 || summary.removed > 0;
                        if changed {
                            ctx.lyrics_changed();
                        }
                        if changed || last_reload > 0 {
                            ctx.reload_library();
                        }
                        if !summary.added.is_empty() {
                            ctx.announce_new(summary.added);
                        } else {
                            manual_toast = true;
                        }
                        // Something was mid-download; look again shortly.
                        if summary.pending > 0 {
                            let c = ctx.clone();
                            glib::timeout_add_seconds_local_once(4, move || c.scan());
                        }
                        break;
                    }
                    ScanEvent::Failed(e) => {
                        ctx.ui().show_problem(&format!("Couldn’t read your music folder: {e}"));
                        break;
                    }
                }
            }
            ctx.scanning.set(false);
            ctx.ui().set_scanning(None);
            if manual_toast && ctx.rescan_requested.take() {
                let n = ctx.lib.borrow().visible().count();
                ctx.ui().toast(&format!("Library is up to date · {n} songs"));
            }
            if ctx.rescan_queued.replace(false) {
                ctx.scan();
            }
        });
    }

    pub fn rescan(self: &Rc<Self>) {
        self.rescan_requested.set(true);
        self.scan();
    }

    fn announce_new(self: &Rc<Self>, added: Vec<i64>) {
        if self.library_was_empty.replace(false) {
            let n = self.lib.borrow().visible().count();
            self.ui().toast(&format!("Found {n} songs. Welcome to Raag"));
            return;
        }
        let (title, ids) = {
            let lib = self.lib.borrow();
            let ids: Vec<i64> = added.into_iter().filter(|id| lib.get(*id).is_some_and(|t| t.duplicate_of.is_none())).collect();
            let title = match ids.as_slice() {
                [] => return,
                [one] => {
                    let t = lib.get(*one).unwrap();
                    format!("New: {} · {}", t.title, t.artist_line())
                }
                many => format!("{} new songs downloaded", many.len()),
            };
            (title, ids)
        };
        let toast = adw::Toast::builder().title(glib::markup_escape_text(&title)).button_label("Play").timeout(8).build();
        let ctx = self.clone();
        toast.connect_button_clicked(move |_| ctx.play_ids(ids.clone(), 0, "New downloads"));
        self.ui().add_toast(toast);
    }

    pub fn reload_library(self: &Rc<Self>) {
        let rows = crate::debug::timed("load tracks", || self.db.load_tracks().unwrap_or_default());
        let mut lib = crate::debug::timed("build library", || Library::build(rows));
        lib.online = std::mem::take(&mut self.lib.borrow_mut().online);
        *self.lib.borrow_mut() = lib;
        self.rebuild_mixes();
        self.refresh_library_views();
        // New downloads turn "Download" buttons into "In library".
        self.emit_dl();
    }

    fn rebuild_mixes(&self) {
        let mixes = crate::debug::timed("mixes", || self.with_brain(|b| b.mixes()));
        *self.mixes.borrow_mut() = mixes;
    }

    pub fn refresh_library_views(self: &Rc<Self>) {
        self.ui().refresh_library(self);
    }

    /// Watching means one inotify watch per folder; setting those up took
    /// a fifth of a second on the main thread, so it happens on a worker.
    fn start_watching(self: &Rc<Self>) {
        let generation = self.watch_gen.get() + 1;
        self.watch_gen.set(generation);
        let roots = self.roots.borrow().clone();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(watcher::watch(&roots).map_err(|e| e.to_string()));
        });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(result) = rx.recv().await else { return };
            let Some(c) = weak.upgrade() else { return };
            if c.watch_gen.get() != generation {
                return;
            }
            let events = match result {
                Ok((w, events)) => {
                    c.watcher.replace(Some(w));
                    events
                }
                Err(e) => return eprintln!("raag: cannot watch music folders: {e}"),
            };
            drop(c);
            while events.recv().await.is_ok() {
                // Let a burst of file events settle before rescanning.
                glib::timeout_future(Duration::from_millis(2500)).await;
                while events.try_recv().is_ok() {}
                let Some(c) = weak.upgrade() else { break };
                c.scan();
            }
        });
    }

    /// Replace the music folder.
    pub fn set_root(self: &Rc<Self>, dir: PathBuf) {
        *self.roots.borrow_mut() = vec![dir.clone()];
        if let Some(s) = dir.to_str() {
            self.prefs.set_strv("library-folders", &[s]);
        }
        if self.pref_bool("watch") {
            self.start_watching();
        }
        self.scan();
    }

    // ---------- ~/Downloads ----------

    pub fn check_downloads(&self) {
        let Some(dir) = import::downloads_dir() else { return };
        if self.music_root().starts_with(&dir) || dir.starts_with(self.music_root()) {
            return;
        }
        let found = import::find(&dir);
        let dismissed = self.db.setting("downloads.dismissed").and_then(|s| s.parse::<usize>().ok());
        let show = !found.files.is_empty() && dismissed != Some(found.files.len());
        *self.downloads.borrow_mut() = show.then_some(found);
    }

    pub fn dismiss_downloads(self: &Rc<Self>) {
        if let Some(f) = self.downloads.borrow_mut().take() {
            self.db.set_setting("downloads.dismissed", &f.files.len().to_string());
        }
        self.ui().home.refresh(self);
        self.ui().toast("Hidden until new files show up in ~/Downloads");
    }

    pub fn import_downloads(self: &Rc<Self>) {
        let Some(files) = self.downloads.borrow().as_ref().map(|f| f.files.clone()) else { return };
        self.importing.set(true);
        self.ui().home.refresh(self);
        let root = self.music_root();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(import::import(&files, &root));
        });
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let Ok((moved, errors)) = rx.recv().await else { return };
            ctx.importing.set(false);
            ctx.downloads.replace(None);
            ctx.check_downloads();
            ctx.ui().home.refresh(&ctx);
            ctx.scan();
            let mut msg = format!("{moved} song{} added to your library", if moved == 1 { "" } else { "s" });
            if let Some(e) = errors.first() {
                msg = format!("{msg} · {e}");
            }
            ctx.ui().toast(&msg);
        });
    }

    // ---------- YouTube Music ----------

    /// Where a song's audio comes from. Streams are looked up in the
    /// background; downloaded songs play from disk.
    fn resolve(self: &Rc<Self>, id: i64) -> Resolve {
        let lib = self.lib.borrow();
        let Some(t) = lib.get(id) else { return Resolve::Missing };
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
        if let Some(local) = t.video_id().and_then(|v| lib.local_for_video(v)).and_then(|l| lib.get(l)) {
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
    fn file_gone(self: &Rc<Self>) {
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

    fn start_resolve(self: &Rc<Self>, id: i64, video_id: String) {
        if !self.resolving.borrow_mut().insert(id) {
            return;
        }
        let Some(ytm) = self.ytm() else { return };
        let ctx = self.clone();
        let dir = self.stream_cache();
        glib::spawn_future_local(async move {
            let res = match std::fs::create_dir_all(&dir) {
                Ok(()) => ytm.fetch(&video_id, &dir).await,
                Err(e) => Err(e.to_string()),
            };
            ctx.resolving.borrow_mut().remove(&id);
            match res.and_then(|p| glib::filename_to_uri(&p, None).map(|u| u.to_string()).map_err(|e| e.to_string())) {
                Ok(url) => {
                    ctx.streams.borrow_mut().insert(id, (url, now()));
                    ctx.player.resolved(id);
                    trim_stream_cache(&dir);
                }
                Err(e) => {
                    eprintln!("raag: stream lookup failed: {e}");
                    ctx.ui().toast("Couldn’t stream this song from YouTube Music");
                    ctx.player.resolve_failed(id);
                }
            }
        });
    }

    /// Where songs played from YouTube Music are kept (trimmed to 300 MB).
    fn stream_cache(&self) -> std::path::PathBuf {
        self.paths.covers.parent().unwrap_or(&self.paths.covers).join("streams")
    }

    /// Make YouTube Music songs playable (downloaded ones map to the local
    /// file) and fetch their covers. Returns their track ids, in order.
    pub async fn online_tracks(self: &Rc<Self>, songs: &[Song]) -> Vec<i64> {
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
        if !want.is_empty() {
            let urls: Vec<String> = want.iter().map(|(_, u)| u.clone()).collect();
            if let Ok(covers) = online::fetch_covers(urls, self.paths.covers.clone()).recv().await {
                let found: std::collections::HashMap<String, (String, Option<String>)> =
                    covers.into_iter().filter_map(|(u, c)| Some((u, c?))).collect();
                let mut lib = self.lib.borrow_mut();
                for (id, url) in want {
                    if let (Some(t), Some((key, pal))) = (lib.online.get_mut(&id), found.get(&url)) {
                        t.cover_key = Some(key.clone());
                        t.palette = pal.as_deref().and_then(Palette::decode).unwrap_or_default();
                    }
                }
            }
        }
        ids
    }

    /// A cover for a collection header (album, playlist, artist).
    pub async fn online_cover(self: &Rc<Self>, url: Option<String>) -> Option<gtk::gdk::Texture> {
        let url = url?;
        let rx = online::fetch_covers(vec![url], self.paths.covers.clone());
        let (_, c) = rx.recv().await.ok()?.into_iter().next()?;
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
        let base = |k: &str| k.trim_end_matches("-flatpak").trim_end_matches("-snap").to_string();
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
        if self.youtube_account() { self.youtube_browser() } else { None }
    }

    /// Start or stop YouTube Music to match the settings, and show or hide
    /// it in search and the sidebar.
    pub fn apply_online(self: &Rc<Self>) {
        let want = !self.offline() && self.pref_bool("youtube") && online::available();
        let running = self.ytm.borrow().is_some();
        if want && !running {
            let cache = self.paths.covers.parent().unwrap_or(&self.paths.covers).to_path_buf();
            let ytm = Ytm::start(&cache, self.youtube_login());
            *self.ytm.borrow_mut() = ytm;
        } else if !want && running {
            // Dropping the last handle ends the worker and its helper process.
            self.ytm.replace(None);
            self.streams.borrow_mut().clear();
        }
        let on = self.ytm.borrow().is_some();
        self.ui().set_youtube(self, on);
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
                    eprintln!("raag: YouTube Music playlists unavailable: {e}");
                    // Probably offline at startup: try again once the network is back.
                    let monitor = gio::NetworkMonitor::default();
                    let handler: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
                    let (c, h) = (ctx.clone(), handler.clone());
                    let id = monitor.connect_network_changed(move |m, available| {
                        if available && c.ytm().is_some() && let Some(id) = h.borrow_mut().take() {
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
        } else if self.dl_pending.borrow().contains(video_id) {
            DlState::Queued
        } else {
            DlState::Available
        }
    }

    pub fn watch_dl(&self, widget: &impl IsA<gtk::Widget>, video_id: &str, f: impl Fn(&gtk::Widget, DlState) + 'static) {
        let w = widget.upcast_ref::<gtk::Widget>();
        f(w, self.dl_state(video_id));
        self.dl_watchers.borrow_mut().push((w.downgrade(), video_id.to_string(), Box::new(f)));
    }

    fn emit_dl(&self) {
        let watchers = std::mem::take(&mut *self.dl_watchers.borrow_mut());
        let mut keep = Vec::with_capacity(watchers.len());
        for (w, vid, f) in watchers {
            if let Some(widget) = w.upgrade() {
                f(&widget, self.dl_state(&vid));
                keep.push((w, vid, f));
            }
        }
        self.dl_watchers.borrow_mut().extend(keep);
    }

    /// Where downloads go: next to the user's existing gytmdl downloads.
    fn download_dir(&self) -> PathBuf {
        let root = self.music_root();
        let existing = root.join("Music Download").join("YouTube Music");
        if existing.exists() { existing } else { root.join("YouTube Music") }
    }

    /// Download songs: a helper of their own (so search and streaming aren't
    /// held up) fetches and tags each one, then it's filed as
    /// Artist/Album/NN Title.m4a. Nothing is ever overwritten. Signed in, the
    /// helper uses the browser's login (kept in its memory) for Premium
    /// quality where the account has it.
    async fn download_songs(self: &Rc<Self>, ids: &[String], label: &str) -> Option<String> {
        let cache = self.paths.covers.parent().unwrap_or(&self.paths.covers).to_path_buf();
        let Some(helper) = Ytm::start(&cache, self.youtube_login()) else { return Some("YouTube Music isn’t installed".into()) };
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
        for (i, id) in ids.iter().enumerate() {
            let text = if total > 1 { format!("Downloading {} of {total} · {label}", i + 1) } else { format!("Downloading “{label}”") };
            self.ui().sidebar.set_download(Some((text, i as f64 / total.max(1) as f64)));
            let result = match helper.download(id, &temp, self.lyrics_online()).await {
                Ok(d) => file_download(&d, &self.download_dir()).map(|saved| (saved, d.lyrics)),
                Err(e) => Err(e),
            };
            match result {
                // Its lyrics too, while we know exactly which song it is.
                Ok((Some(saved), Some(l))) => {
                    if let Some(p) = saved.to_str() {
                        self.db.cache_lyrics(p, Some((&l.text, false, "YouTube Music")), now());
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
        error
    }

    // ---------- lyrics search ----------

    /// Lyrics were downloaded or saved, or the library changed: the index
    /// is rebuilt the next time it's searched.
    pub fn lyrics_changed(&self) {
        self.lyrics_stale.set(true);
    }

    /// Songs whose lyrics match `q` (empty while the index is first being
    /// built; search runs again when it's ready).
    pub fn search_lyrics(self: &Rc<Self>, q: &str, limit: usize) -> Vec<crate::library::lyrics_index::Hit> {
        if self.lyrics_stale.get() {
            self.refresh_lyrics_index();
        }
        self.lyrics_index.borrow().search(q, limit)
    }

    /// (songs with lyrics, bytes of text, still building) for tests.
    pub fn lyrics_index_stats(&self) -> (usize, usize, bool) {
        let i = self.lyrics_index.borrow();
        (i.len(), i.bytes(), self.lyrics_building.get() || self.lyrics_stale.get())
    }

    /// Rebuild the lyrics index on a worker thread (it reads `.lrc` files).
    pub fn refresh_lyrics_index(self: &Rc<Self>) {
        if self.lyrics_building.get() || !self.lyrics_stale.get() {
            return;
        }
        self.lyrics_building.set(true);
        self.lyrics_stale.set(false);
        let mut cached = self.db.all_cached_lyrics();
        let sources: Vec<crate::library::lyrics_index::Source> = self
            .lib
            .borrow()
            .visible()
            .filter(|t| !t.is_online())
            .map(|t| crate::library::lyrics_index::Source {
                id: t.id,
                cached: t.path.to_str().and_then(|p| cached.remove(p)),
                path: t.path.clone(),
                tags: t.lyrics.clone(),
            })
            .collect();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(crate::library::lyrics_index::LyricsIndex::build(sources));
        });
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let Ok(index) = rx.recv().await else { return };
            crate::debug::mark(&format!("lyrics index: {} songs", index.len()));
            ctx.lyrics_index.replace(Rc::new(index));
            ctx.lyrics_building.set(false);
            // Something changed meanwhile: go again. Otherwise show the
            // results to a search that's open.
            if ctx.lyrics_stale.get() {
                ctx.refresh_lyrics_index();
            } else if let Some(ui) = ctx.ui.get() {
                ui.search_again();
            }
        });
    }

    /// Whether a download is running or waiting.
    pub fn downloading(&self) -> bool {
        self.dl_running.get() || !self.dl_queue.borrow().is_empty()
    }

    /// Queue songs to download (one, or an album's or playlist's).
    pub fn download(self: &Rc<Self>, label: String, video_ids: Vec<String>) {
        if self.ytm().is_none() {
            self.ui().toast("Turn on YouTube Music in Preferences to download");
            return;
        }
        let ids: Vec<String> = video_ids.into_iter().filter(|v| self.dl_state(v) == DlState::Available).collect();
        if ids.is_empty() {
            return;
        }
        self.dl_pending.borrow_mut().extend(ids.iter().cloned());
        self.dl_queue.borrow_mut().push_back(DownloadJob { label: label.clone(), video_ids: ids });
        self.emit_dl();
        self.ui().toast(&format!("Downloading “{label}”"));
        self.run_downloads();
    }

    fn run_downloads(self: &Rc<Self>) {
        if self.dl_running.get() {
            return;
        }
        let Some(job) = self.dl_queue.borrow_mut().pop_front() else {
            self.ui().sidebar.set_download(None);
            return;
        };
        if self.ytm().is_none() {
            return;
        }
        self.dl_running.set(true);
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let label = job.label.clone();
            let ids = job.video_ids.clone();
            ctx.ui().sidebar.set_download(Some((format!("Preparing “{label}”…"), 0.0)));
            let error = ctx.download_songs(&ids, &label).await;
            {
                let mut pending = ctx.dl_pending.borrow_mut();
                for id in &ids {
                    pending.remove(id);
                }
            }
            ctx.dl_running.set(false);
            match error {
                None => ctx.ui().toast(&format!("Downloaded “{label}”")),
                Some(e) => {
                    eprintln!("raag: download problem with “{label}”: {e}");
                    ctx.ui().toast(&format!("Download problem with “{label}”: {e}"))
                }
            }
            // Pick the new files up now (the watcher may be off).
            ctx.scan();
            ctx.emit_dl();
            ctx.run_downloads();
        });
    }

    // ---------- lyrics ----------

    /// A song just started: make sure it gets synced lyrics, saved next to
    /// it as `Song.lrc` when that's turned on and it doesn't have one yet.
    fn lyrics_for_playing(self: &Rc<Self>, t: &Track) {
        if t.is_online() || t.path.with_extension("lrc").exists() {
            return;
        }
        // Timed lyrics in the tags are already the real thing.
        if t.lyrics.as_deref().is_some_and(|l| parse_lrc(l).is_some()) {
            return;
        }
        let cached = t.path.to_str().and_then(|p| self.db.cached_lyrics(p));
        match cached {
            // Timed: save them beside the song (if that's on).
            Some(c) if c.text.as_deref().is_some_and(|l| parse_lrc(l).is_some()) => self.save_lrc(&t.path, c.text.as_deref().unwrap_or_default()),
            // Nothing, or only plain lyrics, when we last asked: try again
            // for timed ones after a week.
            Some(c) if now() - c.checked_at < 7 * 86_400 => {}
            _ => {
                self.lookup_lyrics(t);
            }
        }
    }

    /// Write downloaded lyrics beside the song, never over an existing file.
    fn save_lrc(&self, song: &std::path::Path, lrc: &str) {
        // Test runs play real songs; they must never write into the library.
        if !self.pref_bool("lyrics-save-files") || crate::debug::active() {
            return;
        }
        if let Err(e) = save_lrc_beside(song, lrc) {
            eprintln!("raag: couldn’t save lyrics next to {}: {e}", song.display());
        }
    }

    /// Look up lyrics in the background: LRCLIB first, then YouTube Music
    /// (when it's on) if LRCLIB has nothing timed. Timed lyrics beat plain
    /// ones, which are shown with estimated timing. Returns whether a lookup
    /// is running. A failed lookup waits 10 minutes before retrying.
    pub fn lookup_lyrics(self: &Rc<Self>, t: &Track) -> bool {
        if !self.lyrics_online() {
            return false;
        }
        if self.lyrics_failed.borrow().get(&t.id).is_some_and(|at| now() - at < 600) {
            return false;
        }
        if !self.lyrics_pending.borrow_mut().insert(t.id) {
            return true;
        }
        let Some(path) = t.path.to_str().map(str::to_string) else { return false };
        let q = lrc_query(t);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(lrclib::fetch(&q));
        });
        let (ctx, id, t) = (self.clone(), t.id, t.clone());
        glib::spawn_future_local(async move {
            let Ok(result) = rx.recv().await else { return };
            let lrclib = match result {
                Ok(found) => Ok(found.map(|f| Found { text: f.lrc, stretched: f.stretched, synced: f.synced, source: "LRCLIB" })),
                Err(e) => Err(e),
            };
            let found = match lrclib {
                Ok(Some(f)) if f.synced => Ok(Some(f)),
                other => match ctx.youtube_lyrics(&t).await {
                    Some(y) if y.synced || other.as_ref().is_ok_and(Option::is_none) || other.is_err() => Ok(Some(y)),
                    _ => other,
                },
            };
            ctx.lyrics_pending.borrow_mut().remove(&id);
            match found {
                Ok(found) => {
                    ctx.db.cache_lyrics(&path, found.as_ref().map(|f| (f.text.as_str(), f.stretched, f.source)), now());
                    ctx.lyrics_changed();
                    if let Some(f) = found.filter(|f| f.synced) {
                        ctx.save_lrc(std::path::Path::new(&path), &f.text);
                    }
                }
                // Offline or rate-limited: back off quietly.
                Err(e) => {
                    eprintln!("raag: lyrics lookup failed: {e}");
                    ctx.lyrics_failed.borrow_mut().insert(id, now());
                }
            }
            if ctx.player.current() == Some(id) {
                let t = ctx.lib.borrow().get(id).cloned();
                ctx.ui().np.lyrics.set_track(&ctx, t.as_ref());
                ctx.ui().bar.set_lyrics(&ctx, t.as_ref());
            }
        });
        true
    }

    /// A song's lyrics from YouTube Music, if it's on: by the song's own
    /// YouTube ID when it was downloaded from there, else by title, main
    /// artist and length.
    async fn youtube_lyrics(&self, t: &Track) -> Option<Found> {
        let ytm = self.ytm()?;
        let found = ytm.lyrics(t.video_id(), &t.title, t.primary_artist(), t.duration_ms / 1000).await;
        match found {
            Ok(f) => f.map(|f| Found { text: f.text, stretched: false, synced: f.synced, source: "YouTube Music" }),
            Err(e) => {
                eprintln!("raag: YouTube Music lyrics lookup failed: {e}");
                None
            }
        }
    }

    // ---------- library tools ----------

    /// Where organized songs go: the folder downloads already use, or the
    /// music folder itself.
    pub fn organize_base(&self) -> PathBuf {
        let root = self.music_root();
        let existing = root.join("Music Download").join("YouTube Music");
        if existing.exists() { existing } else { root }
    }

    /// `by_main_artist`: one folder per artist, collaborations included,
    /// using the library's spelling of each name.
    pub fn organize_plan(&self, by_main_artist: bool) -> organize::Plan {
        let rows = self.db.load_tracks().unwrap_or_default();
        let main = if by_main_artist { organize::main_artists(&self.lib.borrow()) } else { Default::default() };
        organize::plan(&rows, &self.organize_base(), &self.roots.borrow(), &main)
    }

    /// Before a tool touches files: nothing else may be moving them.
    fn start_tool(&self) -> bool {
        if self.scanning.get() || self.dl_running.get() || self.importing.get() {
            self.ui().toast("Wait for the scan or downloads to finish first");
            return false;
        }
        !self.tool_running.replace(true)
    }

    fn end_tool(self: &Rc<Self>) {
        self.tool_running.set(false);
        self.ui().sidebar.set_task(None);
    }

    pub fn organize(self: &Rc<Self>, plan: organize::Plan, fix_tags: bool) {
        if !self.start_tool() {
            return;
        }
        // Our own moves would trigger rescans halfway through.
        self.watcher.replace(None);
        self.ui().sidebar.set_task(Some(("Organizing your library…".into(), 0.0)));
        let (tx, rx) = async_channel::unbounded();
        let db = self.paths.db.clone();
        std::thread::spawn(move || organize::apply(plan, fix_tags, db, tx));
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            while let Ok(ev) = rx.recv().await {
                match ev {
                    organize::Event::Progress { done, total } => {
                        let text = format!("Organizing {done} of {total}");
                        ctx.ui().sidebar.set_task(Some((text, done as f64 / total.max(1) as f64)));
                    }
                    organize::Event::Done { moved, tagged, errors } => {
                        let mut msg = match (moved, tagged) {
                            (0, 0) => "Nothing needed tidying".to_string(),
                            (m, 0) => format!("Organized {}", crate::ui::widgets::plural(m, "song")),
                            (m, t) => format!("Organized {} · filled in tags for {t}", crate::ui::widgets::plural(m, "song")),
                        };
                        if let Some(e) = errors.first() {
                            eprintln!("raag: organize: {}", errors.join("\n"));
                            msg = format!("{msg} · {} couldn’t be moved ({e})", errors.len());
                        }
                        ctx.ui().toast(&msg);
                        break;
                    }
                }
            }
            ctx.end_tool();
            if ctx.pref_bool("watch") {
                ctx.start_watching();
            }
            ctx.reload_library();
            ctx.scan();
        });
    }

    /// Local songs that have no timed lyrics yet, with any cached download.
    pub fn songs_needing_lyrics(&self) -> Vec<(Track, Option<(String, bool)>)> {
        let lib = self.lib.borrow();
        lib.visible()
            .filter(|t| !t.is_online() && !t.path.with_extension("lrc").exists())
            .filter(|t| t.lyrics.as_deref().is_none_or(|l| parse_lrc(l).is_none()))
            .filter_map(|t| {
                let cached = t.path.to_str().and_then(|p| self.db.cached_lyrics(p));
                match cached {
                    // Timed lyrics already found: only the file is missing.
                    Some(c) if c.text.as_deref().is_some_and(|l| parse_lrc(l).is_some()) => Some((t.clone(), c.text.map(|l| (l, c.stretched)))),
                    // Looked up within the last day (nothing, or only plain
                    // lyrics): skip.
                    Some(c) if now() - c.checked_at < 86_400 => None,
                    _ => Some((t.clone(), None)),
                }
            })
            .collect()
    }

    /// Find lyrics for every song that needs them: LRCLIB first, then
    /// YouTube Music (when it's on) for the songs LRCLIB has nothing timed
    /// for. Timed lyrics can be saved as `.lrc` files next to the songs so
    /// other players see them too; plain ones are shown with estimated timing.
    pub fn fix_all_lyrics(self: &Rc<Self>, save_files: bool) {
        if self.offline() {
            self.ui().toast("Turn off Work Offline to download lyrics");
            return;
        }
        let items = self.songs_needing_lyrics();
        if items.is_empty() {
            self.ui().toast("Every song already has synced lyrics");
            return;
        }
        if !self.start_tool() {
            return;
        }
        enum Ev {
            /// (path, lyrics, looked up just now)
            Found(String, Found, bool),
            Missing(String),
            Progress(usize, usize),
            Stopped(String),
        }
        let total = items.len();
        let tracks: std::collections::HashMap<String, Track> = items.iter().map(|(t, _)| (t.path.to_string_lossy().into_owned(), t.clone())).collect();
        let work: Vec<_> = items.into_iter().map(|(t, cached)| (t.path.clone(), lrc_query(&t), cached)).collect();
        let (tx, rx) = async_channel::unbounded();
        std::thread::spawn(move || {
            let mut failures = 0;
            for (i, (path, q, cached)) in work.into_iter().enumerate() {
                let key = path.to_string_lossy().into_owned();
                let found = match cached {
                    Some((lrc, stretched)) => Some((Found { text: lrc, stretched, synced: true, source: "LRCLIB" }, false)),
                    None => {
                        std::thread::sleep(Duration::from_millis(150));
                        match lrclib::fetch(&q) {
                            Ok(f) => {
                                failures = 0;
                                f.map(|f| (Found { text: f.lrc, stretched: f.stretched, synced: f.synced, source: "LRCLIB" }, true))
                            }
                            Err(e) => {
                                failures += 1;
                                if failures >= 5 {
                                    let _ = tx.send_blocking(Ev::Stopped(e));
                                    return;
                                }
                                let _ = tx.send_blocking(Ev::Progress(i + 1, total));
                                continue;
                            }
                        }
                    }
                };
                match found {
                    Some((f, fresh)) => {
                        if save_files && f.synced {
                            let _ = write_new(&path.with_extension("lrc"), &f.text);
                        }
                        let _ = tx.send_blocking(Ev::Found(key, f, fresh));
                    }
                    None => {
                        let _ = tx.send_blocking(Ev::Missing(key));
                    }
                }
                let _ = tx.send_blocking(Ev::Progress(i + 1, total));
            }
        });
        let ctx = self.clone();
        ctx.ui().sidebar.set_task(Some(("Finding lyrics…".into(), 0.0)));
        glib::spawn_future_local(async move {
            // Path → what was found (None: nothing).
            let mut results: std::collections::HashMap<String, Option<Found>> = Default::default();
            let mut stopped = None;
            while let Ok(ev) = rx.recv().await {
                match ev {
                    Ev::Found(path, f, fresh) => {
                        if fresh {
                            ctx.db.cache_lyrics(&path, Some((&f.text, f.stretched, f.source)), now());
                            ctx.lyrics_changed();
                        }
                        results.insert(path, Some(f));
                    }
                    Ev::Missing(path) => {
                        results.insert(path, None);
                    }
                    Ev::Progress(done, total) => {
                        let text = format!("Finding lyrics · {done} of {total}");
                        ctx.ui().sidebar.set_task(Some((text, done as f64 / total.max(1) as f64)));
                    }
                    Ev::Stopped(e) => stopped = Some(e),
                }
            }
            // 2. YouTube Music, for what LRCLIB had nothing timed for.
            if stopped.is_none() && ctx.ytm().is_some() {
                let mut ask: Vec<String> = results.iter().filter(|(_, f)| f.as_ref().is_none_or(|f| !f.synced)).map(|(p, _)| p.clone()).collect();
                ask.sort();
                let n = ask.len();
                for (i, path) in ask.into_iter().enumerate() {
                    ctx.ui().sidebar.set_task(Some((format!("Asking YouTube Music · {} of {n}", i + 1), i as f64 / n.max(1) as f64)));
                    let Some(t) = tracks.get(&path) else { continue };
                    let Some(y) = ctx.youtube_lyrics(t).await else { continue };
                    // Plain lyrics from YouTube Music only if LRCLIB had none.
                    if !y.synced && results.get(&path).is_some_and(Option::is_some) {
                        continue;
                    }
                    ctx.db.cache_lyrics(&path, Some((&y.text, false, y.source)), now());
                    ctx.lyrics_changed();
                    if save_files && y.synced {
                        let _ = write_new(&std::path::Path::new(&path).with_extension("lrc"), &y.text);
                    }
                    results.insert(path, Some(y));
                }
            }
            for (path, f) in &results {
                if f.is_none() {
                    ctx.db.cache_lyrics(path, None, now());
                }
            }
            ctx.end_tool();
            let timed = results.values().filter(|f| f.as_ref().is_some_and(|f| f.synced)).count();
            let plain = results.values().filter(|f| f.as_ref().is_some_and(|f| !f.synced)).count();
            let missing = results.values().filter(|f| f.is_none()).count();
            let msg = match stopped {
                Some(e) => format!("Stopped: lrclib.net isn’t answering ({e}). Found lyrics for {} so far", timed + plain),
                None if timed == total => format!("All {total} songs now have synced lyrics"),
                None => {
                    let mut m = format!("Synced lyrics for {timed} of {total} songs");
                    if plain > 0 {
                        m.push_str(&format!(" · {plain} more without timing"));
                    }
                    if missing > 0 {
                        m.push_str(&format!(" · {missing} not found"));
                    }
                    m
                }
            };
            ctx.ui().toast(&msg);
            let cur = ctx.player.current().and_then(|id| ctx.lib.borrow().get(id).cloned());
            if cur.is_some() {
                ctx.ui().np.lyrics.set_track(&ctx, cur.as_ref());
                ctx.ui().bar.set_lyrics(&ctx, cur.as_ref());
            }
        });
    }

    // ---------- brain ----------

    pub fn with_brain<R>(&self, f: impl FnOnce(&Brain) -> R) -> R {
        let lib = self.lib.borrow();
        let stats = self.stats.borrow();
        f(&Brain::new(&lib, &stats, now()))
    }

    fn smart_shuffle(&self, ids: &[i64], first: Option<i64>) -> Vec<i64> {
        let mut rng = self.rng.borrow_mut();
        self.with_brain(|b| b.smart_shuffle(ids, first, &mut rng))
    }

    fn more_like(&self, queue: &[i64]) -> Vec<i64> {
        let Some(&last) = queue.last() else { return vec![] };
        let recent: HashSet<i64> = queue.iter().rev().take(200).copied().collect();
        let mut rng = self.rng.borrow_mut();
        self.with_brain(|b| b.radio(last, 15, &recent, &mut rng))
    }

    // ---------- playback helpers ----------

    pub fn play_ids(&self, ids: Vec<i64>, start: usize, source: &str) {
        if ids.is_empty() {
            return;
        }
        *self.source.borrow_mut() = source.to_string();
        self.player.play_queue(ids, start);
    }

    /// Play from a list, or toggle pause if that song is already playing.
    pub fn play_or_toggle(&self, ids: &[i64], start: usize, source: &str) {
        if ids.get(start).copied() == self.player.current() && self.player.current().is_some() {
            self.player.play_pause();
        } else {
            self.play_ids(ids.to_vec(), start, source);
        }
    }

    /// Like `play_or_toggle` but for a whole collection's play button.
    pub fn play_collection(&self, ids: &[i64], source: &str) {
        if self.source.borrow().as_str() == source && self.player.current().is_some_and(|c| ids.contains(&c)) {
            self.player.play_pause();
        } else {
            self.play_ids(ids.to_vec(), 0, source);
        }
    }

    pub fn shuffle_ids(&self, ids: &[i64], source: &str) {
        let mixed = self.smart_shuffle(ids, None);
        self.play_ids(mixed, 0, source);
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
        let name = self.lib.borrow().get(seed).map(|t| format!("{} Radio", t.title)).unwrap_or_default();
        self.play_ids(ids, 0, &name);
        self.ui().toast("Started a radio of similar artists and collaborators");
    }

    pub fn enqueue(&self, ids: &[i64], label: &str) {
        self.player.enqueue(ids);
        self.ui().toast(&format!("“{label}” added to queue"));
    }

    pub fn set_shuffle(&self, on: bool) {
        self.player.set_shuffle(on);
        self.prefs.set_bool("shuffle", on);
        self.ui().set_modes(self);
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
        self.prefs.set_double("volume", (v * 1000.0).round() / 1000.0);
    }

    // ---------- player events ----------

    fn on_player_event(self: &Rc<Self>, ev: &PlayerEvent) {
        match ev {
            PlayerEvent::Spectrum { running_time, magnitudes } => {
                self.vibe.push_spectrum(*running_time, magnitudes.clone());
            }
            PlayerEvent::TrackChanged(id) => self.on_track_changed(*id),
            PlayerEvent::State(s) => self.on_state(*s),
            PlayerEvent::Position { pos_ms, dur_ms } => {
                // Playing in the background: nothing to show.
                if self.ui().window.is_visible() {
                    self.ui().set_position(*pos_ms, *dur_ms);
                    crate::ui::eq::step();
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
                if let Some(p) = self.output_panel.borrow().as_ref() {
                    p.show_volume(*v);
                }
            }
            PlayerEvent::Level(l, r) => {
                if let Some(p) = self.output_panel.borrow().as_ref() {
                    p.set_levels(*l, *r);
                }
            }
            PlayerEvent::QueueChanged => self.ui().np.refresh_queue(self),
            PlayerEvent::Finished { .. } if crate::debug::active() => {}
            // Streams aren't part of the library's listening history.
            PlayerEvent::Finished { id, .. } if *id < 0 => {}
            PlayerEvent::Finished { id, listened_ms, completed, skipped } => {
                let ts = now();
                self.db.insert_play(*id, ts, *listened_ms, *completed, *skipped);
                self.stats.borrow_mut().add(&PlayRow { track_id: *id, ts, completed: *completed, skipped: *skipped });
            }
            PlayerEvent::Error(e) => self.ui().toast(e),
        }
    }

    fn vibe_palette_target(&self) -> Palette {
        self.player
            .current()
            .and_then(|id| self.lib.borrow().get(id).map(|t| t.palette))
            .unwrap_or_default()
    }

    fn on_track_changed(self: &Rc<Self>, id: Option<i64>) {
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
                        && ctx.player.current() == Some(id) {
                            ctx.vibe.set_cover(full, blur);
                        }
                });
                self.apply_accent(t.palette);
                self.notify(t);
                self.lyrics_for_playing(t);
            }
            None => self.vibe.set_cover(None, None),
        }
        self.ui().set_track(self, track.as_ref());
        self.emit_now();
        mpris::set_track(self, track.as_ref());
        self.save_session();
    }

    fn on_state(self: &Rc<Self>, s: PlayState) {
        let playing = s == PlayState::Playing;
        self.vibe.set_playing(playing);
        self.ui().set_playing(playing);
        self.emit_now();
        mpris::set_state(self, s);
        if playing {
            if self.inhibit.get().is_none() {
                let win = self.ui().window.clone();
                let cookie = self.app.inhibit(Some(&win), gtk::ApplicationInhibitFlags::SUSPEND, Some("Playing music"));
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
    /// fixed lightness/chroma), or fall back to the system accent.
    fn apply_accent(&self, p: Palette) {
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
                --cad-tint: {tint};
            }}
            .pbar {{ background-image: linear-gradient(90deg, {pb1}, {pb2} 55%, {head}); }}
            .cad-sidebar {{ background-image: linear-gradient(180deg, {side}, {side2}); }}
            .cad-tile-sel {{ background-color: alpha({sel}, 0.22); }}",
            accent_d = c(0.84, 0.12),
            accent_bg = c(0.5, 0.16),
            win = c(0.21, 0.035),
            view = c(0.18, 0.03),
            head = c(0.23, 0.045),
            side = c(0.25, 0.055),
            side2 = c2(0.23, 0.05),
            pop = c(0.29, 0.05),
            tint = c(0.68, 0.17),
            pb1 = c(0.32, 0.09),
            pb2 = c2(0.26, 0.05),
            sel = c(0.62, 0.15),
        );
        self.accent.load_from_string(&css);
    }

    fn notify(&self, t: &Track) {
        let win = &self.ui().window;
        if win.is_active() || !self.pref_bool("notify") {
            return;
        }
        let n = gio::Notification::new(&t.title);
        n.set_body(Some(&t.artist_line()));
        if let Some(key) = &t.cover_key {
            n.set_icon(&gio::FileIcon::new(&gio::File::for_path(self.covers.path(key, 256))));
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
        self.db.set_setting("session.queue", &ids.join(","));
        self.db.set_setting("session.index", &(index - start).to_string());
        self.db.set_setting("session.pos", &self.player.position_ms().to_string());
        self.db.set_setting("session.source", &self.source.borrow());
    }

    fn restore_session(&self) {
        let Some(q) = self.db.setting("session.queue") else { return };
        let lib = self.lib.borrow();
        let index: usize = self.db.setting("session.index").and_then(|s| s.parse().ok()).unwrap_or(0);
        let pos: u64 = self.db.setting("session.pos").and_then(|s| s.parse().ok()).unwrap_or(0);
        let all: Vec<i64> = q.split(',').filter_map(|s| s.parse().ok()).collect();
        let Some(&current) = all.get(index) else { return };
        let ids: Vec<i64> = all.into_iter().filter(|id| lib.get(*id).is_some()).collect();
        let Some(new_index) = ids.iter().position(|i| *i == current) else { return };
        drop(lib);
        self.player.restore(ids, new_index, pos);
    }

    // ---------- window lifecycle ----------

    /// Closing the window while music plays keeps it playing in the background.
    pub fn on_close_request(&self) -> glib::Propagation {
        self.save_session();
        if self.player.state() == PlayState::Playing && self.pref_bool("background") {
            self.ui().window.set_visible(false);
            self.hold.replace(Some(self.app.hold()));
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    }

    pub fn raise(&self) {
        self.hold.replace(None);
        self.ui().window.present();
    }

    pub fn shutdown(&self) {
        self.save_session();
        self.player.shutdown();
    }
}

fn lrc_query(t: &Track) -> lrclib::Query {
    lrclib::Query {
        title: t.title.clone(),
        artist: t.primary_artist().to_string(),
        album: (!t.is_single && !t.album.is_empty()).then(|| t.album.clone()),
        duration_s: t.duration_ms as f64 / 1000.0,
        stretchable: t.versions.iter().any(|v| matches!(v.as_str(), "Slowed" | "Sped Up" | "Nightcore")),
    }
}

/// `Song.lrc` next to `song`: written only if the song is there and has no
/// lyrics file yet. Returns whether it wrote one.
fn save_lrc_beside(song: &std::path::Path, lrc: &str) -> std::io::Result<bool> {
    if !song.is_file() {
        return Ok(false);
    }
    match write_new(&song.with_extension("lrc"), lrc) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

/// Create `path` with `text`, failing if it already exists (so a lyrics file
/// someone already has is never replaced, even in a race).
fn write_new(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::OpenOptions::new().write(true).create_new(true).open(path)?.write_all(text.as_bytes())
}


/// Return freed memory to the system (glibc keeps it in its pools
/// otherwise, so a page we let go of would still count against us).
pub fn release_memory() {
    #[cfg(target_env = "gnu")]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: plain glibc call, no pointers involved.
        unsafe { malloc_trim(0) };
    }
}

/// Move a song downloaded without an account into the library, as
/// `Album Artist/Album/NN Title.m4a` (gytmdl's layout). If that file is
/// already there, the new copy is dropped instead.
/// Move a downloaded song into the library; returns where it went (`None`
/// when that file was already there).
fn file_download(d: &online::Downloaded, root: &std::path::Path) -> Result<Option<PathBuf>, String> {
    use crate::library::organize::safe;
    let artist = if d.album_artist.is_empty() { d.artists.first().cloned().unwrap_or_default() } else { d.album_artist.clone() };
    let dir = root.join(safe(&artist)).join(safe(d.album.as_deref().unwrap_or(&d.title)));
    let name = match d.track {
        Some(n) => format!("{n:02} {}.m4a", safe(&d.title)),
        None => format!("{}.m4a", safe(&d.title)),
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = dir.join(name);
    // create_new: never replaces a file, even one that appeared just now.
    let result = match std::fs::OpenOptions::new().write(true).create_new(true).open(&target) {
        Ok(mut out) => std::fs::File::open(&d.path)
            .and_then(|mut src| std::io::copy(&mut src, &mut out))
            .map(|_| Some(target))
            .map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
        Err(e) => Err(e.to_string()),
    };
    let _ = std::fs::remove_file(&d.path);
    result
}

/// Keep the songs fetched for playing under 300 MB: the oldest go first.
fn trim_stream_cache(dir: &std::path::Path) {
    const LIMIT: u64 = 300 * 1024 * 1024;
    let mut files: Vec<(std::time::SystemTime, u64, std::path::PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            m.is_file().then(|| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, len, path) in files {
        if total <= LIMIT {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn downloads_are_filed_and_never_replace_a_file() {
        let base = std::env::temp_dir().join(format!("raag-file-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("tmp")).unwrap();
        let song = |bytes: &str| {
            let p = base.join("tmp").join("abc.m4a");
            std::fs::write(&p, bytes).unwrap();
            crate::online::Downloaded { path: p, title: "Soft/ly".into(), artists: vec!["A".into()], album: Some("Making Memories".into()), album_artist: "A & B".into(), track: Some(3), lyrics: None }
        };
        let root = base.join("Music");
        let dest = root.join("A & B/Making Memories/03 Soft_ly.m4a");
        assert_eq!(super::file_download(&song("first"), &root).unwrap(), Some(dest.clone()));
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "first");
        // A second copy of the same song leaves the first alone.
        assert_eq!(super::file_download(&song("second"), &root).unwrap(), None);
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "first");
        assert!(!base.join("tmp/abc.m4a").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }

    use super::*;

    #[test]
    fn lyrics_files_are_never_replaced() {
        let dir = std::env::temp_dir().join(format!("raag-lrc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let song = dir.join("01 Song.m4a");
        std::fs::write(&song, "audio").unwrap();

        // New: written beside the song.
        assert!(save_lrc_beside(&song, "[00:01.00]downloaded").unwrap());
        assert_eq!(std::fs::read_to_string(dir.join("01 Song.lrc")).unwrap(), "[00:01.00]downloaded");
        // Already there: left exactly as it was.
        assert!(!save_lrc_beside(&song, "[00:01.00]other").unwrap());
        assert_eq!(std::fs::read_to_string(dir.join("01 Song.lrc")).unwrap(), "[00:01.00]downloaded");
        // The song is gone: nothing written.
        let missing = dir.join("02 Gone.m4a");
        assert!(!save_lrc_beside(&missing, "x").unwrap());
        assert!(!dir.join("02 Gone.lrc").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
