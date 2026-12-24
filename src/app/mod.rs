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
use crate::library::scanner::{self, ScanEvent};
use crate::library::{Library, Track, watcher};
use crate::library::{import, organize};
use crate::mpris;
use crate::online::{self, Song, Source};
use crate::player::{PlayState, Player, PlayerEvent, Repeat, Resolve};
use crate::smart::{Brain, Mix, Stats};
use crate::ui::common::Covers;
use crate::ui::vibe::Vibe;
use crate::ui::window::{self, Ui};

mod artists;
mod audio_output;
mod companion;
pub mod home;
mod library;
pub use library::folder_label;
mod lyrics;
mod playback;
mod playlists;
mod shape;
pub mod sleep;
mod source;
mod tags;
mod tools;
pub mod updates;
mod upgrade;
mod watchers;

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProgressStyle {
    Line,
    Squiggle,
    Live,
    Comet,
    /// How loud the song is all along, with its choruses marked.
    Shape,
}

impl ProgressStyle {
    pub const ALL: [ProgressStyle; 5] = [
        ProgressStyle::Line,
        ProgressStyle::Squiggle,
        ProgressStyle::Live,
        ProgressStyle::Comet,
        ProgressStyle::Shape,
    ];

    pub fn name(self) -> &'static str {
        match self {
            ProgressStyle::Line => "Line",
            ProgressStyle::Squiggle => "Squiggle",
            ProgressStyle::Live => "Live bars",
            ProgressStyle::Comet => "Comet",
            ProgressStyle::Shape => "Song Shape",
        }
    }

    fn key(self) -> &'static str {
        match self {
            ProgressStyle::Line => "line",
            ProgressStyle::Squiggle => "squiggle",
            ProgressStyle::Live => "live",
            ProgressStyle::Comet => "comet",
            ProgressStyle::Shape => "shape",
        }
    }
}

/// How closely the sound is followed while it plays.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Follow {
    #[default]
    Off,
    /// For the little bars beside the playing song: ten times a second.
    Loosely,
    /// For everything else that moves with the music: thirty times.
    Closely,
}

type NowFn = Box<dyn Fn(&gtk::Widget, Option<i64>, bool)>;
type FavFn = Box<dyn Fn(&gtk::Widget, i64, bool)>;
/// (widget, the song it shows or None for any, callback)
type FavWatch = (glib::WeakRef<gtk::Widget>, Option<i64>, FavFn);
type DlFn = Box<dyn Fn(&gtk::Widget, DlState)>;

/// Lyrics found online for a song.
pub(crate) struct Found {
    /// Timed LRC when `synced`, else plain text.
    text: String,
    stretched: bool,
    synced: bool,
    /// "LRCLIB", or the add-on's name.
    source: String,
}

/// Songs waiting to be downloaded, and what to call them while they are.
pub struct DownloadJob {
    label: String,
    video_ids: Vec<String>,
}

/// Songs being downloaded from an add-on, one job at a time.
#[derive(Default)]
struct SongDownloads {
    queue: RefCell<std::collections::VecDeque<DownloadJob>>,
    running: Cell<bool>,
    /// No more after the song being fetched.
    stop: Cell<bool>,
    /// Video ids queued or downloading.
    pending: RefCell<HashSet<String>>,
    /// Download buttons, told when their song's state changes.
    watchers: RefCell<Vec<(glib::WeakRef<gtk::Widget>, String, DlFn)>>,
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
    pub(crate) lyrics_pending: RefCell<HashSet<i64>>,
    /// Asked the Background portal this session.
    background_asked: Cell<bool>,
    /// Bumped by each library reload, so only the newest is shown.
    reload_gen: Cell<u64>,
    /// Hearing songs in the background (library::sound): set to stop it.
    listening: RefCell<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>>,
    /// Home: the shelf you last touched and when, until something plays.
    home_origin: RefCell<Option<(String, i64)>>,
    /// Home: the shelf what's playing came from, and its songs.
    home_session: RefCell<Option<(String, HashSet<i64>)>>,
    pub(crate) artist_pictures: artists::ArtistPictures,
    /// Songs whose lookup failed (offline, rate-limited) → when.
    pub(crate) lyrics_failed: RefCell<std::collections::HashMap<i64, i64>>,
    /// The playing song's shape and the next one's, by id; `None` when it
    /// couldn't be heard.
    shapes: RefCell<std::collections::HashMap<i64, Option<Rc<crate::library::shape::Shape>>>>,
    hearing_shape: Cell<bool>,
    /// The song and shape on screen now.
    shape_shown: Cell<Option<(i64, *const crate::library::shape::Shape)>>,
    placed: RefCell<Option<shape::Placed>>,
    /// Where the playing song's chorus begins, each time (ms).
    chorus: RefCell<Vec<u64>>,
    /// How closely the sound is being followed.
    following: Cell<Follow>,
    pub importing: Cell<bool>,
    rng: RefCell<fastrand::Rng>,
    company: companion::Company,
    pub(crate) sleep: sleep::Sleep,
    /// What came with an update and hasn't been used yet.
    pub(crate) fresh: crate::ui::fresh::Fresh,
    lyrics_stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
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
    /// The add-on music comes from: running when one is turned on and we're
    /// not working offline.
    addon_source: RefCell<Option<Source>>,
    /// Stream URLs by online track id, with when they were fetched.
    streams: RefCell<std::collections::HashMap<i64, (String, i64)>>,
    resolving: RefCell<HashSet<i64>>,
    dl: SongDownloads,
    /// A rescan is on its way because a song's file went missing.
    gone_rescan: Cell<bool>,
    /// Lyrics search: the index, whether it's out of date, and whether a
    /// rebuild is running.
    lyrics_index: RefCell<Rc<crate::library::lyrics_index::LyricsIndex>>,
    lyrics_stale: Cell<bool>,
    lyrics_building: Cell<bool>,
    /// A library tool (organize, fix lyrics) is running.
    pub tool_running: Cell<bool>,
    /// Stop was pressed while songs were being upgraded.
    pub upgrade_stop: Cell<bool>,
    /// Songs are being upgraded right now.
    pub upgrading: Cell<bool>,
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
        crate::debug::mark("activate");
        let mut lib =
            Library::build_merged(db.load_tracks().unwrap_or_default(), &db.artist_merges());
        lib.apply_sounds(&db.load_sounds());
        if library::detailed_listening(&prefs) {
            lib.apply_tones(&db.load_tones());
        }
        crate::debug::mark("library loaded");
        let stats = Stats::from_plays(&db.load_plays().unwrap_or_default(), now());
        let mut roots: Vec<PathBuf> = prefs
            .strv("library-folders")
            .into_iter()
            .map(PathBuf::from)
            .collect();
        #[cfg(feature = "devtools")]
        if let Some(dir) = crate::devtools::music_dir() {
            roots = vec![dir];
        }
        // Libraries from before folders were chosen used ~/Music: keep it.
        // A new one starts with none, and the first-run page asks.
        if roots.is_empty() && !lib.tracks.is_empty() {
            roots = config::default_roots();
            let list: Vec<&str> = roots.iter().filter_map(|p| p.to_str()).collect();
            prefs.set_strv("library-folders", &list);
        }
        let favs: HashSet<String> = db.load_favs().into_iter().collect();
        let playlists: Vec<Playlist> = db
            .load_playlists()
            .into_iter()
            .map(|(id, name, paths)| Playlist { id, name, paths })
            .collect();
        let covers = Covers::new(paths.covers.clone());

        let ctx = Rc::new_cyclic(|weak: &Weak<Ctx>| {
            let (w1, w2, w3) = (weak.clone(), weak.clone(), weak.clone());
            let player = Player::new(
                Box::new(move |id| {
                    w1.upgrade()
                        .map(|c| c.resolve(id))
                        .unwrap_or(Resolve::Missing)
                }),
                Box::new(move |queue| w2.upgrade().map(|c| c.more_like(queue)).unwrap_or_default()),
                Box::new(move |ids, first| {
                    w3.upgrade()
                        .map(|c| c.smart_shuffle(ids, first))
                        .unwrap_or_else(|| ids.to_vec())
                }),
            )
            .unwrap_or_else(|e| {
                // Missing parts were looked for first (ui::trouble): this is
                // GStreamer failing in some other way.
                eprintln!("Raag can't start: GStreamer doesn't work here ({e}).");
                std::process::exit(1);
            });
            Ctx {
                app: app.clone(),
                library_was_empty: Cell::new(lib.tracks.is_empty()),
                lib: RefCell::new(lib),
                fresh: crate::ui::fresh::Fresh::load(&db, stats.total() == 0),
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
                listening: RefCell::default(),
                reload_gen: Cell::new(0),
                background_asked: Cell::new(false),
                home_origin: RefCell::default(),
                home_session: RefCell::default(),
                artist_pictures: Default::default(),
                lyrics_failed: RefCell::default(),
                shapes: RefCell::default(),
                hearing_shape: Cell::new(false),
                shape_shown: Cell::new(None),
                placed: RefCell::default(),
                chorus: RefCell::default(),
                following: Cell::default(),
                importing: Cell::new(false),
                rng: RefCell::new(fastrand::Rng::new()),
                company: Default::default(),
                sleep: Default::default(),
                lyrics_stop: Default::default(),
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
                addon_source: RefCell::new(None),
                streams: RefCell::default(),
                resolving: RefCell::default(),
                dl: SongDownloads::default(),
                gone_rescan: Cell::new(false),
                lyrics_index: RefCell::default(),
                lyrics_stale: Cell::new(true),
                lyrics_building: Cell::new(false),
                tool_running: Cell::new(false),
                upgrade_stop: Cell::new(false),
                upgrading: Cell::new(false),
                playlists: RefCell::new(playlists),
                output_panel: RefCell::new(None),
                last_output_check: Cell::new(0),
                playlist_watchers: RefCell::default(),
            }
        });

        ctx.load_artist_pictures();
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &ctx.accent,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
            let settings = gtk::Settings::for_display(&display);
            ctx.vibe.motion.set(settings.is_gtk_enable_animations());
            let c = ctx.clone();
            settings.connect_gtk_enable_animations_notify(move |s| {
                c.vibe.motion.set(s.is_gtk_enable_animations());
                c.vibe.poke();
                c.ui().show_album_colours(crate::ui::album_colours());
            });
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
        ctx.apply_replaygain();
        ctx.player.set_shuffle(ctx.prefs.bool("shuffle"));
        ctx.player
            .set_repeat(match Some(ctx.prefs.string("repeat")).as_deref() {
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
                c.ui()
                    .set_position(c.player.position_ms(), c.player.duration_ms());
            }
        });
        std::thread::spawn(crate::online::addon::tidy);
        crate::debug::timed("startup: online", || ctx.apply_online());
        crate::debug::timed("startup: playlists", || {
            ctx.sync_playlist_files();
            ctx.playlists_changed()
        });

        crate::debug::timed("startup: downloads check", || ctx.check_downloads());
        crate::debug::timed("startup: library views", || ctx.refresh_library_views());
        crate::debug::timed("startup: restore session", || ctx.restore_session());
        ctx.resume_after_restart();
        if ctx.pref_bool("watch") {
            crate::debug::timed("startup: watcher", || ctx.start_watching());
        }
        crate::debug::timed("startup: scan start", || ctx.scan());
        crate::debug::timed("startup: mpris", || mpris::start(&ctx));
        crate::debug::timed("startup: accent", || {
            ctx.apply_accent(ctx.vibe_palette_target())
        });

        // Keep Home current as the day moves on.
        let weak = Rc::downgrade(&ctx);
        glib::timeout_add_seconds_local(30 * 60, move || {
            let Some(c) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            c.stats.borrow_mut().age_to(now());
            c.rebuild_mixes();
            c.check_downloads();
            c.ui().refresh_on_timer(&c);
            c.check_daily();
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
                c.offer_one_copy();
            }
        });
        let weak = Rc::downgrade(&ctx);
        ctx.ui().window.connect_is_active_notify(move |w| {
            let Some(c) = weak.upgrade() else { return };
            if w.is_active() {
                c.refresh_output();
            }
            c.ui().window_active(&c, w.is_active());
        });
        // Once things have settled: hear songs not heard yet.
        let weak = Rc::downgrade(&ctx);
        glib::timeout_add_seconds_local_once(20, move || {
            if let Some(c) = weak.upgrade() {
                c.listen_to_songs();
                c.check_daily();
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
    pub fn choice(
        &self,
        key: &str,
        options: &[&'static str],
        default: &'static str,
    ) -> &'static str {
        let v = self.prefs.string(&crate::prefs::key(key));
        options.iter().copied().find(|o| *o == v).unwrap_or(default)
    }

    pub fn set_choice(&self, key: &str, value: &str) {
        self.prefs.set_string(&crate::prefs::key(key), value);
    }

    pub fn progress_style(&self) -> ProgressStyle {
        let key = self.prefs.string("progress-style");
        ProgressStyle::ALL
            .into_iter()
            .find(|s| s.key() == key)
            .unwrap_or(ProgressStyle::Line)
    }

    pub fn set_progress_style(&self, s: ProgressStyle) {
        self.prefs.set_string("progress-style", s.key());
        self.ui().set_progress_style(s);
        self.update_spectrum();
    }

    /// Analyse the sound only while something on screen shows it: closely
    /// for Now Playing or the Live seek bar, loosely for the little bars
    /// beside the playing song.
    pub fn update_spectrum(&self) {
        let Some(ui) = self.ui.get() else { return };
        let follow = if !ui.window.is_visible() {
            Follow::Off
        } else if ui.np_open() || self.progress_style() == ProgressStyle::Live {
            Follow::Closely
        } else if crate::ui::eq::showing() && self.vibe.motion.get() {
            Follow::Loosely
        } else {
            Follow::Off
        };
        if self.following.replace(follow) == follow {
            return;
        }
        self.player.set_spectrum(match follow {
            Follow::Off => None,
            Follow::Loosely => Some(std::time::Duration::from_millis(100)),
            Follow::Closely => Some(std::time::Duration::from_micros(33_333)),
        });
        if follow == Follow::Off {
            self.vibe.clear_spectrum();
        }
    }

    /// Preferences → ReplayGain onto the player.
    pub fn apply_replaygain(&self) {
        use crate::player::RgMode;
        let r = crate::ui::lyrics::REPLAYGAIN;
        let mode = match self.choice(r.0, &r.1, r.2) {
            "By Track" => RgMode::Track,
            "Off" => RgMode::Off,
            _ => RgMode::Album,
        };
        self.player.set_replaygain(mode);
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
        self.roots
            .borrow()
            .first()
            .cloned()
            .unwrap_or_else(|| config::default_roots().remove(0))
    }

    /// "~/Music"
    pub fn music_root_label(&self) -> String {
        let root = self.music_root();
        match root.strip_prefix(glib::home_dir()) {
            Ok(rel) => format!("~/{}", rel.display()),
            Err(_) => root.display().to_string(),
        }
    }

    // ---------- window lifecycle ----------

    /// Closing the window while music plays keeps it playing in the background.
    pub fn on_close_request(&self) -> glib::Propagation {
        self.save_session();
        if self.player.state() == PlayState::Playing && self.pref_bool("background") {
            self.ui().window.set_visible(false);
            self.hold.replace(Some(self.app.hold()));
            self.request_background();
            self.background_status();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    }

    /// Ask the Background portal to let Raag keep playing with its window
    /// closed (once a session; the answer goes to the Log).
    fn request_background(&self) {
        if self.background_asked.replace(true) {
            return;
        }
        let Some(conn) = self.app.dbus_connection() else {
            return;
        };
        let args = background_request_args();
        let c2 = conn.clone();
        conn.call(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Background",
            "RequestBackground",
            Some(&args),
            None,
            gio::DBusCallFlags::NONE,
            -1,
            gio::Cancellable::NONE,
            move |res| match res {
                Ok(v) => {
                    // The answer comes as a Response on the request's path.
                    let Some(handle) = v.child_value(0).get::<glib::variant::ObjectPath>() else {
                        return;
                    };
                    // Kept until the answer arrives, then dropped (which
                    // unsubscribes).
                    let keep: std::rc::Rc<std::cell::RefCell<Option<gio::SignalSubscription>>> =
                        Default::default();
                    let k = keep.clone();
                    let sub = c2.subscribe_to_signal(
                        Some("org.freedesktop.portal.Desktop"),
                        Some("org.freedesktop.portal.Request"),
                        Some("Response"),
                        Some(handle.as_str()),
                        None,
                        gio::DBusSignalFlags::NONE,
                        move |sig| {
                            let params = sig.parameters;
                            let code = params.child_value(0).get::<u32>().unwrap_or(2);
                            let results = glib::VariantDict::new(Some(&params.child_value(1)));
                            let allowed = code == 0
                                && results
                                    .lookup_value("background", None)
                                    .and_then(|b| b.get::<bool>())
                                    .unwrap_or(false);
                            crate::log::info(if allowed {
                                "background playback: allowed"
                            } else {
                                "background playback: not allowed by the system"
                            });
                            let k = k.clone();
                            glib::idle_add_local_once(move || {
                                k.take();
                            });
                        },
                    );
                    keep.replace(Some(sub));
                }
                Err(e) => crate::log::warn(&format!("background portal: {e}")),
            },
        );
    }

    /// While in the background: tell GNOME what's playing (shown in its
    /// list of background apps).
    pub(crate) fn background_status(&self) {
        if self.ui().window.is_visible() || !self.background_asked.get() {
            return;
        }
        let Some(conn) = self.app.dbus_connection() else {
            return;
        };
        let text = self
            .player
            .current()
            .and_then(|id| {
                self.lib
                    .borrow()
                    .get(id)
                    .map(|t| format!("Playing {} by {}", t.title, t.artist_line()))
            })
            .unwrap_or_else(|| "Playing music".into());
        conn.call(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Background",
            "SetStatus",
            Some(&background_status_args(&text)),
            None,
            gio::DBusCallFlags::NONE,
            -1,
            gio::Cancellable::NONE,
            |res| {
                if let Err(e) = res {
                    crate::log::warn(&format!("background status: {e}"));
                }
            },
        );
    }

    pub fn raise(&self) {
        self.hold.replace(None);
        self.ui().window.present();
    }

    pub fn shutdown(&self) {
        self.stop_listening();
        self.save_session();
        self.player.shutdown();
    }
}

/// RequestBackground's arguments, (sa{sv}): the parent window (none) and
/// the options. A tuple of Rust values would wrap the options in a variant
/// (sv), which the portal refuses.
fn background_request_args() -> glib::Variant {
    let opts = glib::VariantDict::new(None);
    opts.insert("reason", "Keep playing music after the window is closed");
    opts.insert("autostart", false);
    opts.insert("dbus-activatable", false);
    glib::Variant::tuple_from_iter(["".to_variant(), opts.end()])
}

/// SetStatus's arguments, (a{sv}): the message, at most 96 characters.
fn background_status_args(text: &str) -> glib::Variant {
    let opts = glib::VariantDict::new(None);
    opts.insert("message", text.chars().take(96).collect::<String>());
    glib::Variant::tuple_from_iter([opts.end()])
}

fn lrc_query(t: &Track) -> lrclib::Query {
    lrclib::Query {
        title: t.title.clone(),
        artist: t.primary_artist().to_string(),
        album: (!t.is_single && !t.album.is_empty()).then(|| t.album.clone()),
        duration_s: t.duration_ms as f64 / 1000.0,
        stretchable: t
            .versions
            .iter()
            .any(|v| matches!(v.as_str(), "Slowed" | "Sped Up" | "Nightcore")),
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
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?
        .write_all(text.as_bytes())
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

/// Move a downloaded song into the library, as `Album Artist/Album/NN
/// Title.m4a` (what Organize Library makes, too); returns where it went. If
/// that file is already there, the new copy is dropped and it's `None`.
fn file_download(
    d: &online::Downloaded,
    root: &std::path::Path,
) -> Result<Option<PathBuf>, String> {
    use crate::library::organize::safe;
    let artist = if d.album_artist.is_empty() {
        d.artists.first().cloned().unwrap_or_default()
    } else {
        d.album_artist.clone()
    };
    let dir = root
        .join(safe(&artist))
        .join(safe(d.album.as_deref().unwrap_or(&d.title)));
    // Only ever a kind of song Raag plays.
    let kind = d
        .path
        .extension()
        .and_then(|e| e.to_str())
        .filter(|_| crate::library::scanner::is_audio(&d.path))
        .ok_or("what arrived isn’t a song")?
        .to_ascii_lowercase();
    let name = match d.track {
        Some(n) => format!("{n:02} {}.{kind}", safe(&d.title)),
        None => format!("{}.{kind}", safe(&d.title)),
    };
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = dir.join(name);
    // create_new: never replaces a file, even one that appeared just now.
    let result = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
    {
        Ok(mut out) => std::fs::File::open(&d.path)
            .and_then(|mut src| std::io::copy(&mut src, &mut out))
            .map(|_| Some(target.clone()))
            .map_err(|e| {
                // Half a song is no song.
                let _ = std::fs::remove_file(&target);
                e.to_string()
            }),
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
            m.is_file().then(|| {
                (
                    m.modified().unwrap_or(std::time::UNIX_EPOCH),
                    m.len(),
                    e.path(),
                )
            })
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
    fn background_portal_calls_have_its_signatures() {
        assert_eq!(
            super::background_request_args().type_().as_str(),
            "(sa{sv})"
        );
        let status = super::background_status_args(&"é".repeat(200));
        assert_eq!(status.type_().as_str(), "(a{sv})");
        let opts = gtk::glib::VariantDict::new(Some(&status.child_value(0)));
        let msg: String = opts.lookup("message").unwrap().unwrap();
        assert_eq!(msg.chars().count(), 96);
    }

    #[test]
    fn downloads_are_filed_and_never_replace_a_file() {
        let base = std::env::temp_dir().join(format!("raag-file-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("tmp")).unwrap();
        let song = |bytes: &str| {
            let p = base.join("tmp").join("abc.m4a");
            std::fs::write(&p, bytes).unwrap();
            crate::online::Downloaded {
                path: p,
                title: "Soft/ly".into(),
                artists: vec!["A".into()],
                album: Some("Making Memories".into()),
                album_artist: "A & B".into(),
                track: Some(3),
                lyrics: None,
                signed_out: None,
            }
        };
        let root = base.join("Music");
        let dest = root.join("A & B/Making Memories/03 Soft_ly.m4a");
        assert_eq!(
            super::file_download(&song("first"), &root).unwrap(),
            Some(dest.clone())
        );
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "first");
        // A second copy of the same song leaves the first alone.
        assert_eq!(super::file_download(&song("second"), &root).unwrap(), None);
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "first");
        assert!(!base.join("tmp/abc.m4a").exists());
        // It keeps the kind it arrived as, and only songs get in.
        let mut other = song("third");
        other.path = base.join("tmp/abc.OPUS");
        std::fs::write(&other.path, "third").unwrap();
        assert_eq!(
            super::file_download(&other, &root).unwrap(),
            Some(dest.with_extension("opus"))
        );
        other.path = base.join("tmp/abc.sh");
        std::fs::write(&other.path, "echo no").unwrap();
        assert!(super::file_download(&other, &root).is_err());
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
        assert_eq!(
            std::fs::read_to_string(dir.join("01 Song.lrc")).unwrap(),
            "[00:01.00]downloaded"
        );
        // Already there: left exactly as it was.
        assert!(!save_lrc_beside(&song, "[00:01.00]other").unwrap());
        assert_eq!(
            std::fs::read_to_string(dir.join("01 Song.lrc")).unwrap(),
            "[00:01.00]downloaded"
        );
        // The song is gone: nothing written.
        let missing = dir.join("02 Gone.m4a");
        assert!(!save_lrc_beside(&missing, "x").unwrap());
        assert!(!dir.join("02 Gone.lrc").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
