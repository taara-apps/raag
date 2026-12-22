//! GStreamer playback: gapless queue, spectrum feed for visuals, and
//! listen/skip reporting for the recommendation brain.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gst::prelude::*;
use gtk::glib;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayState {
    Stopped,
    Playing,
    Paused,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Repeat {
    Off,
    All,
    One,
}

#[derive(Debug, Clone)]
pub enum PlayerEvent {
    TrackChanged(Option<i64>),
    State(PlayState),
    Position {
        pos_ms: u64,
        dur_ms: u64,
    },
    QueueChanged,
    /// A track stopped playing, naturally or because the user moved on.
    Finished {
        id: i64,
        listened_ms: u64,
        /// How long its sound lasts, 0 when that isn't known.
        length_ms: u64,
        completed: bool,
        skipped: bool,
        /// Someone asked for this very song: pressed it, or added it to
        /// the queue. Otherwise it came along with the others.
        asked: bool,
    },
    Spectrum {
        running_time: u64,
        magnitudes: Vec<f32>,
    },
    Seeked(u64),
    /// The stream volume changed (our slider, GNOME's sound settings, or
    /// PipeWire restoring a saved level).
    Volume(f64),
    /// The song it was to stop after has ended (see `set_last_song`).
    LastSongEnded,
    /// Left and right levels, 0–1 (only while the output panel listens).
    Level(f32, f32),
    Error(String),
    /// A song couldn't play and was skipped; `missing` when its file is gone
    /// (moved or deleted since the last scan).
    CantPlay {
        id: i64,
        missing: bool,
    },
}

/// GStreamer's parts the player is made of (see `Player::new`).
const PARTS: [&str; 9] = [
    "playbin3",
    "audioconvert",
    "audioresample",
    "volume",
    "capsfilter",
    "scaletempo",
    "audiopanorama",
    "level",
    "spectrum",
];

/// The first of them that isn't installed.
pub fn missing_part() -> Option<&'static str> {
    PARTS
        .into_iter()
        .find(|name| gst::ElementFactory::find(name).is_none())
}

/// Whether it's the way out to the speakers that failed, not the song.
fn output_failed(e: &gst::message::Error) -> bool {
    e.src()
        .and_then(|s| s.downcast_ref::<gst::Element>())
        .and_then(|el| el.factory())
        .and_then(|f| f.metadata("klass").map(|k| k.contains("Sink")))
        .unwrap_or(false)
}

/// Whether `uri` is a local file that isn't there any more.
fn file_gone(uri: &str) -> bool {
    gst::glib::filename_from_uri(uri).is_ok_and(|(path, _)| !path.exists())
}

/// Where a song's audio is: ready, still being looked up (streams), or gone.
pub enum Resolve {
    Uri(String),
    Pending,
    Missing,
}

pub type Resolver = Box<dyn Fn(i64) -> Resolve>;
/// Given the queue so far, more songs to keep the music going.
pub type Extender = Box<dyn Fn(&[i64]) -> Vec<i64>>;
pub type Shuffler = Box<dyn Fn(&[i64], Option<i64>) -> Vec<i64>>;
/// Silence to skip at a song's ends (ms).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Trim {
    /// Begin here.
    pub start: u64,
    /// Go on to the next song here.
    pub end: Option<u64>,
}

/// How fast songs can play, slowest first.
pub const SPEEDS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

type Listener = Rc<dyn Fn(&PlayerEvent)>;

struct Inner {
    playbin: gst::Element,
    spectrum: gst::Element,
    mono: gst::Element,
    balance: gst::Element,
    meter: gst::Element,
    /// ReplayGain: By Album, By Track or Off (see `ReplayGain`).
    replaygain: Arc<ReplayGain>,
    /// pulsesink, whose `device` picks the output (None in test runs).
    sink: Option<gst::Element>,
    bus_watch: RefCell<Option<gst::bus::BusWatchGuard>>,
    queue: RefCell<Vec<i64>>,
    unshuffled: RefCell<Option<Vec<i64>>>,
    index: Cell<Option<usize>>,
    /// "Next from you": how many songs right after the playing one were
    /// added with Play Next or Add to Queue.
    added: Cell<usize>,
    /// How many songs up to the playing one were yours too, in a row (so
    /// going back knows which were).
    heard: Cell<usize>,
    /// The playing song was asked for by itself (see `Finished`).
    asked: Cell<bool>,
    /// Whether the song about to load is, when that's known already.
    asking: Cell<Option<bool>>,
    state: Cell<PlayState>,
    repeat: Cell<Repeat>,
    shuffle: Cell<bool>,
    autoplay: Cell<bool>,
    gapless: Cell<bool>,
    last_pos: Cell<u64>,
    last_dur: Cell<u64>,
    gapless_next: Arc<Mutex<Option<(usize, String)>>>,
    gapless_fired: Arc<Mutex<Option<usize>>>,
    pending_seek: Cell<Option<u64>>,
    /// A saved session's place: (queue index, ms), until it loads.
    resume: Cell<Option<(usize, u64)>>,
    /// Played on into a song that begins with silence: skip it then, once
    /// the end of the song before has left the speakers.
    skip_at: Cell<Option<Instant>>,
    /// How fast it plays: 1 is as it was recorded.
    speed: Cell<f64>,
    /// The sleep timer: stop when this song ends.
    last_song: Cell<bool>,
    /// For the songs whose silence is known, by id.
    trims: RefCell<HashMap<i64, Trim>>,
    errors_in_row: Cell<usize>,
    /// The sound output went away mid-song and is being looked for again.
    reconnecting: Cell<bool>,
    /// Waiting for a stream's address: (queue index, start playing).
    waiting: Cell<Option<(usize, bool)>>,
    /// Paused internally to refill a network buffer.
    buffering: Cell<bool>,
    resolve: Resolver,
    extend: Extender,
    shuffler: Shuffler,
    listeners: RefCell<Vec<Listener>>,
}

#[derive(Clone)]
pub struct Player(Rc<Inner>);

impl Player {
    pub fn new(resolve: Resolver, extend: Extender, shuffler: Shuffler) -> anyhow::Result<Self> {
        let playbin = gst::ElementFactory::make("playbin3")
            .build()
            .or_else(|_| gst::ElementFactory::make("playbin").build())?;
        // Embedded cover art is a video stream; never open a video window.
        playbin.set_property_from_str("flags", "audio+soft-volume");
        let spectrum = gst::ElementFactory::make("spectrum")
            .property("bands", 256u32)
            .property("threshold", -80i32)
            .property("interval", 33_333_333u64)
            // Off until something on screen shows the sound (see set_spectrum).
            .property("post-messages", false)
            .build()?;
        // Our own chain, so Mono and Balance only touch Raag's sound:
        // everything becomes stereo, an optional mono mix, balance, the L/R
        // meter (silent until the output panel shows it), then the spectrum.
        let mono = gst::ElementFactory::make("audioconvert")
            .name("mono")
            .build()?;
        let balance = gst::ElementFactory::make("audiopanorama")
            .name("balance")
            .build()?;
        balance.set_property_from_str("method", "simple");
        let meter = gst::ElementFactory::make("level")
            .name("meter")
            .property("interval", 50_000_000u64)
            .property("post-messages", false)
            .build()?;
        let stereo = gst::ElementFactory::make("capsfilter")
            .property(
                "caps",
                gst::Caps::builder("audio/x-raw")
                    .field("channels", 2)
                    .build(),
            )
            .build()?;
        let upmix = gst::ElementFactory::make("audioconvert").build()?;
        // Faster or slower without voices turning into mice or giants. At
        // the usual speed it passes everything through.
        let tempo = gst::ElementFactory::make("scaletempo").build()?;
        // ReplayGain: a volume set from each song's tags as they pass, so a
        // song's gain starts exactly where the song does (gapless too).
        let rg_volume = gst::ElementFactory::make("volume")
            .name("replaygain")
            .build()?;
        let replaygain = Arc::new(ReplayGain::new(rg_volume.clone()));
        let rg = replaygain.clone();
        if let Some(pad) = rg_volume.static_pad("sink") {
            pad.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
                if let Some(gst::PadProbeData::Event(ev)) = &info.data {
                    match ev.view() {
                        gst::EventView::StreamStart(_) => rg.new_song(),
                        gst::EventView::Tag(t) => rg.tags(t.tag()),
                        _ => {}
                    }
                }
                gst::PadProbeReturn::Ok
            });
        }
        let filter = gst::Bin::with_name("channels");
        let chain = [
            &upmix, &tempo, &rg_volume, &stereo, &mono, &balance, &meter, &spectrum,
        ];
        filter.add_many(chain)?;
        gst::Element::link_many(chain)?;
        filter.add_pad(&gst::GhostPad::with_target(
            &upmix.static_pad("sink").expect("sink pad"),
        )?)?;
        filter.add_pad(&gst::GhostPad::with_target(
            &spectrum.static_pad("src").expect("src pad"),
        )?)?;
        playbin.set_property("audio-filter", &filter);
        // Screenshot runs must stay silent without touching the real
        // stream volume, which PipeWire remembers per app.
        let mut audio_sink = None;
        if crate::debug::active() || crate::debug::silent() || cfg!(test) {
            let sink = gst::ElementFactory::make("fakesink")
                .property("sync", true)
                .build()?;
            playbin.set_property("audio-sink", &sink);
        } else if let Ok(sink) = gst::ElementFactory::make("pulsesink").build() {
            // Music-sized buffering: 10 ms chunks (the default) keep Bluetooth
            // links like LDAC busy and fragile; 50 ms within a 500 ms buffer
            // is relaxed and still feels instant.
            sink.set_property("buffer-time", 500_000i64);
            sink.set_property("latency-time", 50_000i64);
            let props = gst::Structure::builder("props")
                .field("media.role", "music")
                .field("application.icon_name", crate::config::APP_ID)
                .build();
            sink.set_property("stream-properties", &props);
            playbin.set_property("audio-sink", &sink);
            audio_sink = Some(sink);
        }

        let gapless_next: Arc<Mutex<Option<(usize, String)>>> = Arc::default();
        let gapless_fired: Arc<Mutex<Option<usize>>> = Arc::default();
        {
            let next = gapless_next.clone();
            let fired = gapless_fired.clone();
            playbin.connect("about-to-finish", false, move |args| {
                let pb = args[0].get::<gst::Element>().ok()?;
                if let Some((idx, uri)) = next.lock().unwrap().take() {
                    pb.set_property("uri", &uri);
                    *fired.lock().unwrap() = Some(idx);
                }
                None
            });
        }

        let inner = Rc::new(Inner {
            playbin,
            spectrum: spectrum.clone(),
            mono,
            balance,
            meter,
            replaygain,
            sink: audio_sink,
            bus_watch: RefCell::new(None),
            queue: RefCell::default(),
            unshuffled: RefCell::default(),
            index: Cell::new(None),
            added: Cell::new(0),
            heard: Cell::new(0),
            asked: Cell::new(false),
            asking: Cell::new(None),
            state: Cell::new(PlayState::Stopped),
            repeat: Cell::new(Repeat::Off),
            shuffle: Cell::new(false),
            autoplay: Cell::new(true),
            gapless: Cell::new(true),
            last_pos: Cell::new(0),
            last_dur: Cell::new(0),
            gapless_next,
            gapless_fired,
            pending_seek: Cell::new(None),
            resume: Cell::new(None),
            skip_at: Cell::new(None),
            speed: Cell::new(1.0),
            last_song: Cell::new(false),
            trims: RefCell::default(),
            errors_in_row: Cell::new(0),
            reconnecting: Cell::new(false),
            waiting: Cell::new(None),
            buffering: Cell::new(false),
            resolve,
            extend,
            shuffler,
            listeners: RefCell::default(),
        });

        let bus = inner.playbin.bus().expect("playbin has a bus");
        let weak = Rc::downgrade(&inner);
        let guard = bus.add_watch_local(move |_, msg| {
            if let Some(inner) = weak.upgrade() {
                Player(inner).handle(msg);
            }
            glib::ControlFlow::Continue
        })?;
        inner.bus_watch.replace(Some(guard));

        // Volume notifications can come from the sink's thread; hop to ours.
        let (vtx, vrx) = async_channel::unbounded::<f64>();
        inner.playbin.connect_notify(Some("volume"), move |pb, _| {
            let _ = vtx.try_send(pb.property::<f64>("volume"));
        });
        let weak = Rc::downgrade(&inner);
        glib::spawn_future_local(async move {
            while let Ok(mut v) = vrx.recv().await {
                while let Ok(newer) = vrx.try_recv() {
                    v = newer;
                }
                let Some(inner) = weak.upgrade() else { break };
                Player(inner).emit(PlayerEvent::Volume(v));
            }
        });

        let weak: Weak<Inner> = Rc::downgrade(&inner);
        // 10× a second: lyrics should change on the beat, not a quarter-second late.
        glib::timeout_add_local(Duration::from_millis(100), move || {
            let Some(inner) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let p = Player(inner);
            if p.state() == PlayState::Playing {
                p.poll_position();
            }
            glib::ControlFlow::Continue
        });

        Ok(Player(inner))
    }

    pub fn connect(&self, f: impl Fn(&PlayerEvent) + 'static) {
        self.0.listeners.borrow_mut().push(Rc::new(f));
    }

    fn emit(&self, ev: PlayerEvent) {
        let listeners: Vec<_> = self.0.listeners.borrow().clone();
        for l in listeners {
            l(&ev);
        }
    }

    // ---- queries ----

    pub fn state(&self) -> PlayState {
        self.0.state.get()
    }

    pub fn current(&self) -> Option<i64> {
        self.0
            .index
            .get()
            .and_then(|i| self.0.queue.borrow().get(i).copied())
    }

    pub fn queue(&self) -> (Vec<i64>, Option<usize>) {
        (self.0.queue.borrow().clone(), self.0.index.get())
    }

    /// The song `by` places from the one playing.
    pub fn queued(&self, by: isize) -> Option<i64> {
        let at = self.0.index.get()?.checked_add_signed(by)?;
        self.0.queue.borrow().get(at).copied()
    }

    /// The silence to skip, for the songs where it's known. If the playing
    /// song is still in the silence it begins with, that's skipped now.
    pub fn set_trims(&self, trims: HashMap<i64, Trim>) {
        let had = self.trim().start;
        self.0.trims.replace(trims);
        let start = self.trim().start;
        if had > 0 || self.0.last_pos.get() + 1_000 >= start || self.0.skip_at.get().is_some() {
            return;
        }
        if self.0.last_dur.get() > 0 {
            self.seek_ms(start);
        } else if self.0.pending_seek.get().is_none() {
            // Still opening: go there as soon as it can.
            self.0.pending_seek.set(Some(start));
        }
    }

    /// What to skip of the playing song.
    fn trim(&self) -> Trim {
        self.current()
            .and_then(|id| self.0.trims.borrow().get(&id).copied())
            .unwrap_or_default()
    }

    /// How many of the next songs are ones you added.
    pub fn added(&self) -> usize {
        let left = match self.0.index.get() {
            Some(i) => self.0.queue.borrow().len().saturating_sub(i + 1),
            None => 0,
        };
        self.0.added.get().min(left)
    }

    /// As saved with the session.
    pub fn set_added(&self, n: usize) {
        self.0.added.set(n);
        self.0.added.set(self.added());
        self.emit(PlayerEvent::QueueChanged);
    }

    /// The song at `idx` plays now. Songs you added that were passed are
    /// done.
    fn go_to(&self, idx: usize) {
        let (n, was) = (self.added(), self.0.index.replace(Some(idx)));
        let asking = self.0.asking.take();
        let Some(was) = was else {
            self.0.asked.set(asking.unwrap_or(false));
            return;
        };
        let passed = idx.saturating_sub(was);
        if passed > n || idx < was {
            self.0.added.set(0);
            self.0.heard.set(0);
        } else {
            self.0.added.set(n - passed);
            self.0.heard.set(self.0.heard.get() + passed);
        }
        // The same song again (Repeat, a stream that's ready) stays as it
        // was.
        if let Some(asked) = asking.or((idx != was).then(|| self.0.heard.get() > 0)) {
            self.0.asked.set(asked);
        }
    }

    /// Going back to `idx`: what you added still comes next, with the ones
    /// you just heard, and the songs that weren't yours follow them.
    fn step_back(&self, idx: usize) {
        let Some(was) = self.0.index.get().filter(|w| idx < *w) else {
            return;
        };
        let (n, back) = (self.added(), was - idx);
        let yours = self.0.heard.get().min(back);
        // Only the others in between have to move out of the way.
        let others = back - yours;
        if n + yours > 0 {
            self.0.queue.borrow_mut()[idx + 1..=was + n].rotate_left(others);
        }
        self.0.added.set(n + yours);
        self.0.heard.set(self.0.heard.get() - yours);
        self.0.index.set(Some(idx));
    }

    pub fn position_ms(&self) -> u64 {
        self.0.last_pos.get()
    }

    pub fn duration_ms(&self) -> u64 {
        self.0.last_dur.get()
    }

    pub fn shuffle(&self) -> bool {
        self.0.shuffle.get()
    }

    pub fn repeat(&self) -> Repeat {
        self.0.repeat.get()
    }

    pub fn autoplay(&self) -> bool {
        self.0.autoplay.get()
    }

    /// Pipeline running time, used to line visuals up with what you hear.
    /// Running time of the audio being heard now (minus output latency).
    pub fn running_time_ns(&self) -> Option<u64> {
        let rt = self.0.playbin.current_running_time()?.nseconds();
        let latency = self
            .0
            .playbin
            .downcast_ref::<gst::Pipeline>()
            .map(|p| p.latency().map(|l| l.nseconds()).unwrap_or(0))
            .unwrap_or(0);
        Some(rt.saturating_sub(latency))
    }

    // ---- control ----

    /// Play `ids` from the one at `start`, which was pressed itself.
    pub fn play_song(&self, ids: Vec<i64>, start: usize) {
        self.start_queue(ids, start, true);
    }

    /// Play `ids` from `start`: nobody asked for that song in particular.
    pub fn play_queue(&self, ids: Vec<i64>, start: usize) {
        self.start_queue(ids, start, false);
    }

    fn start_queue(&self, ids: Vec<i64>, start: usize, asked: bool) {
        if ids.is_empty() {
            return;
        }
        self.finish_current(Leave::Other);
        self.0.asking.set(Some(asked));
        self.0.added.set(0);
        self.0.heard.set(0);
        let start = start.min(ids.len() - 1);
        if self.0.shuffle.get() {
            let first = ids[start];
            let rest: Vec<i64> = ids.iter().copied().filter(|i| *i != first).collect();
            let mut q = vec![first];
            q.extend((self.0.shuffler)(&rest, Some(first)));
            self.0.unshuffled.replace(Some(ids));
            self.0.queue.replace(q);
            self.load(0, true);
        } else {
            self.0.unshuffled.replace(None);
            self.0.queue.replace(ids);
            self.load(start, true);
        }
        self.emit(PlayerEvent::QueueChanged);
    }

    /// Load a saved session without starting playback.
    pub fn restore(&self, ids: Vec<i64>, index: usize, pos_ms: u64) {
        if index >= ids.len() {
            return;
        }
        self.0.queue.replace(ids);
        self.0.added.set(0);
        self.0.heard.set(0);
        self.0.asking.set(Some(false));
        self.0.resume.set(Some((index, pos_ms)));
        self.load(index, false);
        self.0.last_pos.set(pos_ms);
        self.emit(PlayerEvent::QueueChanged);
    }

    pub fn play(&self) {
        if let Some((idx, _)) = self.0.waiting.get() {
            self.0.waiting.set(Some((idx, true)));
            self.set_state(PlayState::Playing);
            return;
        }
        match self.state() {
            PlayState::Playing => {}
            PlayState::Paused => {
                if !self.0.buffering.get() {
                    let _ = self.0.playbin.set_state(gst::State::Playing);
                }
                self.set_state(PlayState::Playing);
            }
            PlayState::Stopped => {
                let idx = self.0.index.get().unwrap_or(0);
                if idx < self.0.queue.borrow().len() {
                    self.load(idx, true);
                }
            }
        }
    }

    pub fn pause(&self) {
        if let Some((idx, _)) = self.0.waiting.get() {
            self.0.waiting.set(Some((idx, false)));
            self.set_state(PlayState::Paused);
            return;
        }
        if self.state() == PlayState::Playing {
            let _ = self.0.playbin.set_state(gst::State::Paused);
            self.set_state(PlayState::Paused);
            self.poll_position();
        }
    }

    /// Pause when the playing song ends, with the next one ready.
    pub fn set_last_song(&self, on: bool) {
        self.0.last_song.set(on);
        self.prepare_gapless();
    }

    /// How loud, on top of the volume (which it leaves alone): 1 is as
    /// always, 0 silent.
    pub fn set_fade(&self, level: f64) {
        self.0.replaygain.set_fade(level);
    }

    /// The song ended (naturally): on to the next, or pause there when it
    /// was to be the last.
    fn go_on(&self, next: usize) {
        let last = self.0.last_song.take();
        self.load(next, !last);
        if last {
            self.emit(PlayerEvent::LastSongEnded);
        }
    }

    pub fn play_pause(&self) {
        if self.state() == PlayState::Playing {
            self.pause()
        } else {
            self.play()
        }
    }

    pub fn next(&self) {
        self.finish_current(Leave::Next);
        match self.next_index(false) {
            Some(i) => self.load(i, true),
            None => self.stop(),
        }
    }

    pub fn previous(&self) {
        // Where the song is first heard, past any silence.
        let top = self.trim().start;
        if self.0.last_pos.get() > top + 3000 {
            self.seek_ms(top);
            return;
        }
        match self.0.index.get() {
            Some(i) if i > 0 => {
                self.finish_current(Leave::Other);
                self.step_back(i - 1);
                self.0.asking.set(Some(true));
                self.load(i - 1, true);
            }
            _ => self.seek_ms(top),
        }
    }

    pub fn jump(&self, index: usize) {
        if index < self.0.queue.borrow().len() {
            self.finish_current(Leave::Other);
            self.step_back(index);
            self.0.asking.set(Some(true));
            self.load(index, true);
        }
    }

    pub fn stop(&self) {
        let _ = self.0.playbin.set_state(gst::State::Ready);
        self.0.last_pos.set(0);
        self.set_state(PlayState::Stopped);
    }

    pub fn seek_ms(&self, ms: u64) {
        self.try_seek(ms);
    }

    /// Go where the song should begin, if that's not its first moment. Kept
    /// for later when the song isn't open far enough yet.
    fn settle(&self) {
        if let Some(ms) = self.0.pending_seek.take()
            && !self.try_seek(ms)
        {
            self.0.pending_seek.set(Some(ms));
        }
    }

    pub fn speed(&self) -> f64 {
        self.0.speed.get()
    }

    /// Play faster or slower, this song and the ones after it.
    pub fn set_speed(&self, speed: f64) {
        let speed = speed.clamp(SPEEDS[0], SPEEDS[SPEEDS.len() - 1]);
        if self.0.speed.replace(speed) == speed {
            return;
        }
        self.prepare_gapless();
        if self.state() != PlayState::Stopped && self.0.waiting.get().is_none() {
            // From here on. A song still opening goes where it was headed.
            let at = self.0.pending_seek.get().unwrap_or_else(|| {
                self.poll_position();
                self.0.last_pos.get()
            });
            self.0.pending_seek.set(Some(at));
            // The next song is already on its way, at the old speed: open
            // this one again without it.
            if self.0.gapless_fired.lock().unwrap().take().is_some() {
                self.reopen();
            } else {
                self.settle();
            }
        }
    }

    /// Open the playing song again, to go on where `pending_seek` says.
    fn reopen(&self) {
        let Some(Resolve::Uri(uri)) = self.current().map(|id| (self.0.resolve)(id)) else {
            return;
        };
        let pb = &self.0.playbin;
        let _ = pb.set_state(gst::State::Ready);
        pb.set_property("uri", &uri);
        let _ = pb.set_state(if self.state() == PlayState::Playing {
            gst::State::Playing
        } else {
            gst::State::Paused
        });
    }

    fn try_seek(&self, ms: u64) -> bool {
        let flags = gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE;
        let done = self
            .0
            .playbin
            // The speed is part of every seek: one without it would go back
            // to the usual one.
            .seek(
                self.0.speed.get(),
                flags,
                gst::SeekType::Set,
                gst::ClockTime::from_mseconds(ms),
                gst::SeekType::None,
                gst::ClockTime::NONE,
            )
            .is_ok();
        if done {
            self.0.last_pos.set(ms);
            self.emit(PlayerEvent::Position {
                pos_ms: ms,
                dur_ms: self.0.last_dur.get(),
            });
            self.emit(PlayerEvent::Seeked(ms));
        }
        done
    }

    pub fn set_volume(&self, v: f64) {
        self.0.playbin.set_property("volume", v.clamp(0.0, 1.0));
    }

    pub fn set_repeat(&self, r: Repeat) {
        self.0.repeat.set(r);
        self.prepare_gapless();
    }

    pub fn set_autoplay(&self, on: bool) {
        self.0.autoplay.set(on);
        self.ensure_lookahead();
        self.prepare_gapless();
    }

    /// Play `queue`, already shuffled from `original`: it isn't shuffled
    /// again, and with shuffle on, turning it off brings `original` back.
    pub fn play_shuffled(&self, queue: Vec<i64>, original: Vec<i64>) {
        if queue.is_empty() {
            return;
        }
        self.finish_current(Leave::Other);
        self.0
            .unshuffled
            .replace(self.0.shuffle.get().then_some(original));
        self.0.asking.set(Some(false));
        self.0.queue.replace(queue);
        self.0.added.set(0);
        self.0.heard.set(0);
        self.load(0, true);
        self.emit(PlayerEvent::QueueChanged);
    }

    pub fn set_shuffle(&self, on: bool) {
        if on == self.0.shuffle.get() {
            return;
        }
        self.0.shuffle.set(on);
        self.0.heard.set(0);
        let cur = self.current();
        let idx = self.0.index.get();
        if on {
            let q = self.0.queue.borrow().clone();
            // The songs you added keep their places.
            let split = idx.map_or(0, |i| i + 1 + self.added()).min(q.len());
            let mut new_q = q[..split].to_vec();
            new_q.extend((self.0.shuffler)(&q[split..], cur));
            self.0.unshuffled.replace(Some(q));
            self.0.queue.replace(new_q);
        } else if let Some(mut orig) = self.0.unshuffled.take() {
            // The songs you added still come next.
            let yours: Vec<i64> = idx.map_or(vec![], |i| {
                self.0.queue.borrow()[i + 1..i + 1 + self.added()].to_vec()
            });
            take_each(&mut orig, &yours);
            let pos = match cur.and_then(|c| orig.iter().position(|i| *i == c)) {
                Some(p) => Some(p),
                // Playing one of those twice over: put it back at the front.
                None => cur.map(|c| {
                    orig.insert(0, c);
                    0
                }),
            };
            let at = pos.map_or(0, |p| p + 1);
            orig.splice(at..at, yours);
            self.0.queue.replace(orig);
            if pos.is_some() {
                self.0.index.set(pos);
            }
        }
        self.prepare_gapless();
        self.emit(PlayerEvent::QueueChanged);
    }

    /// Play Next: the top of what you added.
    pub fn enqueue_next(&self, id: i64) {
        self.enqueue_next_many(&[id]);
    }

    /// Put `ids`, in order, right after the playing song. Returns where in
    /// the queue they went, for Undo.
    pub fn enqueue_next_many(&self, ids: &[i64]) -> usize {
        self.add_yours(0, ids)
    }

    /// Add to Queue: after the other songs you added, before what plays
    /// after them. Returns where they went, for Undo.
    pub fn enqueue(&self, ids: &[i64]) -> usize {
        self.add_yours(self.added(), ids)
    }

    /// Put `ids` among the songs you added, after the first `skip`.
    fn add_yours(&self, skip: usize, ids: &[i64]) -> usize {
        let playing = self.0.index.get();
        let at = playing.map_or(0, |i| i + 1 + skip);
        let (at, prev) = {
            let mut q = self.0.queue.borrow_mut();
            let at = at.min(q.len());
            let prev = at.checked_sub(1).map(|i| q[i]);
            q.splice(at..at, ids.iter().copied());
            (at, prev)
        };
        if playing.is_some() {
            self.0.added.set(self.0.added.get() + ids.len());
        }
        // With shuffle on, they must still be there when it's turned off.
        self.remember_unshuffled(prev, ids);
        self.prepare_gapless();
        self.emit(PlayerEvent::QueueChanged);
        at
    }

    /// Mirror songs added mid-queue into the order shuffle will restore:
    /// after `prev`, or at the start when there is none.
    fn remember_unshuffled(&self, prev: Option<i64>, ids: &[i64]) {
        if let Some(orig) = self.0.unshuffled.borrow_mut().as_mut() {
            let at = prev
                .and_then(|p| orig.iter().position(|x| *x == p))
                .map_or(0, |i| i + 1);
            orig.splice(at..at, ids.iter().copied());
        }
    }

    /// Clear the songs you added (what plays after them stays); returns what
    /// was cleared, for Undo (`enqueue_next_many`).
    pub fn clear_added(&self) -> Vec<i64> {
        let Some(cur) = self.0.index.get() else {
            return vec![];
        };
        let n = self.added();
        if n == 0 {
            return vec![];
        }
        let gone: Vec<i64> = self
            .0
            .queue
            .borrow_mut()
            .drain(cur + 1..cur + 1 + n)
            .collect();
        self.0.added.set(0);
        if let Some(orig) = self.0.unshuffled.borrow_mut().as_mut() {
            take_each(orig, &gone);
        }
        self.prepare_gapless();
        self.emit(PlayerEvent::QueueChanged);
        gone
    }

    /// What plays after the songs you added.
    pub fn rest(&self) -> Vec<i64> {
        let from = self.0.index.get().map_or(0, |i| i + 1 + self.added());
        let q = self.0.queue.borrow();
        q.get(from..).unwrap_or_default().to_vec()
    }

    /// Play `ids` after the songs you added, instead of what was there.
    pub fn set_rest(&self, ids: Vec<i64>) {
        let Some(cur) = self.0.index.get() else {
            return;
        };
        let from = cur + 1 + self.added();
        let old = self.rest();
        self.0
            .queue
            .borrow_mut()
            .splice(from.., ids.iter().copied());
        // Turning shuffle off brings back the order of the songs that
        // stayed; new ones go at the end.
        if let Some(orig) = self.0.unshuffled.borrow_mut().as_mut() {
            let mut gone = old.clone();
            take_each(&mut gone, &ids);
            take_each(orig, &gone);
            let mut new = ids;
            take_each(&mut new, &old);
            orig.extend(new);
        }
        self.prepare_gapless();
        self.emit(PlayerEvent::QueueChanged);
    }

    /// Remove an upcoming or past item (never the one playing).
    pub fn remove(&self, index: usize) -> Option<i64> {
        let cur = self.0.index.get()?;
        if index == cur {
            return None;
        }
        let id = {
            let mut q = self.0.queue.borrow_mut();
            if index >= q.len() {
                return None;
            }
            q.remove(index)
        };
        if self.is_yours(index, cur) {
            self.0.added.set(self.0.added.get() - 1);
        }
        if index < cur {
            self.0.index.set(Some(cur - 1));
            self.0.heard.set(0);
        }
        if let Some(orig) = self.0.unshuffled.borrow_mut().as_mut()
            && let Some(p) = orig.iter().position(|x| *x == id)
        {
            orig.remove(p);
        }
        self.prepare_gapless();
        self.emit(PlayerEvent::QueueChanged);
        Some(id)
    }

    /// Is the song at `index` one you added (with `cur` playing)?
    fn is_yours(&self, index: usize, cur: usize) -> bool {
        index > cur && index <= cur + self.0.added.get()
    }

    /// Put a removed song back at `index`; `yours` if it was one you added.
    pub fn insert(&self, index: usize, id: i64, yours: bool) {
        // The song may have changed since: keep the two parts apart.
        let index = match self.0.index.get() {
            Some(cur) if yours => index.clamp(cur + 1, cur + 1 + self.added()),
            Some(cur) if index > cur => index.max(cur + 1 + self.added()),
            _ => index,
        };
        if yours {
            self.0.added.set(self.added() + 1);
        }

        let prev = {
            let q = self.0.queue.borrow();
            index.min(q.len()).checked_sub(1).map(|i| q[i])
        };
        self.remember_unshuffled(prev, &[id]);
        {
            let mut q = self.0.queue.borrow_mut();
            let at = index.min(q.len());
            q.insert(at, id);
            if let Some(cur) = self.0.index.get()
                && at <= cur
            {
                self.0.index.set(Some(cur + 1));
                self.0.heard.set(0);
            }
        }
        self.prepare_gapless();
        self.emit(PlayerEvent::QueueChanged);
    }

    /// Drag and drop in Up Next: move one item to a new position.
    pub fn move_item(&self, from: usize, to: usize) {
        {
            let mut q = self.0.queue.borrow_mut();
            if from >= q.len() || to >= q.len() || from == to {
                return;
            }
            let id = q.remove(from);
            q.insert(to, id);
        }
        if let Some(cur) = self.0.index.get() {
            let (was, now) = (self.is_yours(from, cur), self.is_yours(to, cur));
            let n = self.0.added.get();
            self.0.added.set(match (was, now) {
                (true, false) => n - 1,
                (false, true) => n + 1,
                _ => n,
            });
            if from <= cur || to <= cur {
                self.0.heard.set(0);
            }
            self.0.index.set(Some(moved_index(cur, from, to)));
        }
        self.prepare_gapless();
        self.emit(PlayerEvent::QueueChanged);
    }

    /// ReplayGain by album, by track, or off (right away, also mid-song).
    pub fn set_replaygain(&self, mode: RgMode) {
        self.0.replaygain.set_mode(mode);
    }

    /// Mix both channels into each ear (takes effect while playing).
    pub fn set_mono(&self, on: bool) {
        set_mono(&self.0.mono, on);
    }

    /// -1 (left only) … 0 (centre) … 1 (right only).
    pub fn set_balance(&self, v: f64) {
        self.0
            .balance
            .set_property("panorama", v.clamp(-1.0, 1.0) as f32);
    }

    /// L/R levels for the output panel, 20 a second, only while it's open.
    pub fn set_meter(&self, on: bool) {
        self.0.meter.set_property("post-messages", on);
    }

    /// Play through this PipeWire/Pulse sink (`node.name`), or the system
    /// default with None. pulsesink moves the running stream, no gap.
    pub fn set_output(&self, name: Option<&str>) {
        if let Some(sink) = &self.0.sink {
            sink.set_property("device", name);
        }
    }

    /// The spectrum feeds everything that moves with the music; it costs
    /// real CPU, so it's only on while shown, and only as often as needed.
    pub fn set_spectrum(&self, every: Option<Duration>) {
        if let Some(every) = every {
            self.0
                .spectrum
                .set_property("interval", every.as_nanos() as u64);
        }
        self.0
            .spectrum
            .set_property("post-messages", every.is_some());
    }

    pub fn set_gapless(&self, on: bool) {
        self.0.gapless.set(on);
        self.prepare_gapless();
    }

    pub fn volume(&self) -> f64 {
        self.0.playbin.property::<f64>("volume")
    }

    /// A stream's address arrived: start it if it's the one we wait for,
    /// and use it for gapless playback if it's next.
    pub fn resolved(&self, id: i64) {
        if let Some((idx, start)) = self.0.waiting.get()
            && self.0.queue.borrow().get(idx) == Some(&id)
        {
            self.load(idx, start);
            return;
        }
        self.prepare_gapless();
    }

    /// A stream couldn't be found; move on if we were waiting for it.
    pub fn resolve_failed(&self, id: i64) {
        if let Some((idx, _)) = self.0.waiting.get()
            && self.0.queue.borrow().get(idx) == Some(&id)
        {
            self.0.waiting.set(None);
            self.skip_broken();
        }
    }

    pub fn shutdown(&self) {
        let _ = self.0.playbin.set_state(gst::State::Null);
    }

    // ---- internals ----

    fn set_state(&self, s: PlayState) {
        if self.0.state.get() != s {
            self.0.state.set(s);
            self.emit(PlayerEvent::State(s));
        }
    }

    fn poll_position(&self) {
        let pb = &self.0.playbin;
        let before = self.0.last_pos.get();
        if let Some(pos) = pb.query_position::<gst::ClockTime>() {
            self.0.last_pos.set(pos.mseconds());
        }
        if let Some(dur) = pb.query_duration::<gst::ClockTime>() {
            self.0.last_dur.set(dur.mseconds());
        }
        if self.0.last_dur.get() > 0 && self.0.last_pos.get() > before {
            self.settle();
            // Really playing. Starting isn't enough: a song without a
            // decoder starts too, and then fails.
            if self.state() == PlayState::Playing {
                self.0.errors_in_row.set(0);
                self.0.reconnecting.set(false);
            }
        }
        if self.0.skip_at.get().is_some_and(|at| Instant::now() >= at) {
            self.0.skip_at.set(None);
            let start = self.trim().start;
            if self.0.last_pos.get() + 1_000 < start {
                self.seek_ms(start);
                return;
            }
        }
        // Only silence from here on: that's the end of the song, unless
        // nothing follows or someone went there themselves.
        if self.state() == PlayState::Playing
            && reached(self.trim().end, before, self.0.last_pos.get())
            && let Some(next) = self.next_index(true)
        {
            self.finish_current(Leave::Ended);
            self.go_on(next);
            return;
        }
        self.emit(PlayerEvent::Position {
            pos_ms: self.0.last_pos.get(),
            dur_ms: self.0.last_dur.get(),
        });
    }

    fn load(&self, idx: usize, start: bool) {
        let Some(id) = self.0.queue.borrow().get(idx).copied() else {
            return;
        };
        self.go_to(idx);
        self.0.waiting.set(None);
        // Where the song before was headed is nothing to this one.
        self.0.pending_seek.set(None);
        self.0.skip_at.set(None);
        let resume = self.0.resume.take().filter(|(i, _)| *i == idx);
        let uri = match (self.0.resolve)(id) {
            Resolve::Uri(u) => u,
            Resolve::Pending => {
                // A stream being looked up: show it now, play when it's ready.
                let _ = self.0.playbin.set_state(gst::State::Ready);
                self.0.waiting.set(Some((idx, start)));
                self.0.resume.set(resume);
                self.0.last_pos.set(0);
                self.set_state(if start {
                    PlayState::Playing
                } else {
                    PlayState::Paused
                });
                self.after_track_change();
                return;
            }
            Resolve::Missing => {
                self.emit(PlayerEvent::Error(
                    "This song is no longer in your library".into(),
                ));
                self.skip_broken();
                return;
            }
        };
        if file_gone(&uri) {
            self.emit(PlayerEvent::CantPlay { id, missing: true });
            self.skip_broken();
            return;
        }
        self.0.buffering.set(false);
        *self.0.gapless_fired.lock().unwrap() = None;
        let pb = &self.0.playbin;
        let _ = pb.set_state(gst::State::Ready);
        pb.set_property("uri", &uri);
        self.0.last_pos.set(0);
        self.0.last_dur.set(0);
        let top = Some(self.trim().start).filter(|ms| *ms > 0);
        // At another speed even the start is somewhere to go, as that's
        // when the speed is set.
        let fast = (self.0.speed.get() != 1.0).then_some(0);
        self.0
            .pending_seek
            .set(resume.map(|(_, ms)| ms).or(top).or(fast));
        let target = if start {
            gst::State::Playing
        } else {
            gst::State::Paused
        };
        if pb.set_state(target).is_err() {
            self.emit(PlayerEvent::CantPlay { id, missing: false });
            self.skip_broken();
            return;
        }
        self.set_state(if start {
            PlayState::Playing
        } else {
            PlayState::Paused
        });
        self.after_track_change();
    }

    fn skip_broken(&self) {
        let n = self.0.errors_in_row.get() + 1;
        self.0.errors_in_row.set(n);
        if n > self.0.queue.borrow().len().min(20) {
            self.0.errors_in_row.set(0);
            self.stop();
            return;
        }
        match self.next_index(false) {
            Some(i) => self.load(i, true),
            None => self.stop(),
        }
    }

    fn after_track_change(&self) {
        self.ensure_lookahead();
        self.emit(PlayerEvent::TrackChanged(self.current()));
        self.prepare_gapless();
    }

    /// Keep the music going: top up the queue with radio picks near the end.
    fn ensure_lookahead(&self) {
        if !self.0.autoplay.get() || self.0.repeat.get() != Repeat::Off {
            return;
        }
        let Some(i) = self.0.index.get() else { return };
        if i + 1 < self.0.queue.borrow().len() {
            return;
        }
        let more = (self.0.extend)(&self.0.queue.borrow());
        if !more.is_empty() {
            if let Some(orig) = self.0.unshuffled.borrow_mut().as_mut() {
                orig.extend_from_slice(&more);
            }
            self.0.queue.borrow_mut().extend(more);
            self.emit(PlayerEvent::QueueChanged);
        }
    }

    fn next_index(&self, natural: bool) -> Option<usize> {
        let len = self.0.queue.borrow().len();
        let i = self.0.index.get()?;
        if natural && self.0.repeat.get() == Repeat::One {
            return Some(i);
        }
        if i + 1 < len {
            Some(i + 1)
        } else if self.0.repeat.get() != Repeat::Off && len > 0 {
            Some(0)
        } else {
            None
        }
    }

    fn prepare_gapless(&self) {
        // A song that follows without a gap would begin at the usual speed.
        if !self.0.gapless.get() || self.0.last_song.get() || self.0.speed.get() != 1.0 {
            *self.0.gapless_next.lock().unwrap() = None;
            return;
        }
        let next = self.next_index(true).and_then(|i| {
            let id = *self.0.queue.borrow().get(i)?;
            match (self.0.resolve)(id) {
                Resolve::Uri(u) => Some((i, u)),
                _ => None,
            }
        });
        *self.0.gapless_next.lock().unwrap() = next;
    }

    fn finish_current(&self, how: Leave) {
        let Some(id) = self.current() else { return };
        let ended = how == Leave::Ended;
        if self.state() == PlayState::Stopped && !ended {
            return;
        }
        let dur = self.0.last_dur.get();
        let pos = if ended { dur } else { self.0.last_pos.get() };
        // Silence passed over wasn't listened to.
        let (heard, length) = sounding(self.trim(), pos, dur);
        let Some((completed, skipped)) = outcome(how, heard, length) else {
            return;
        };
        self.emit(PlayerEvent::Finished {
            id,
            listened_ms: heard,
            length_ms: length,
            completed,
            skipped,
            asked: self.0.asked.get(),
        });
    }

    fn handle(&self, msg: &gst::Message) {
        use gst::MessageView;
        match msg.view() {
            MessageView::Eos(..) => {
                self.finish_current(Leave::Ended);
                match self.next_index(true) {
                    Some(i) => self.go_on(i),
                    None => {
                        self.stop();
                        if self.0.last_song.take() {
                            self.emit(PlayerEvent::LastSongEnded);
                        }
                        self.emit(PlayerEvent::TrackChanged(self.current()));
                    }
                }
            }
            // Whatever still comes in after stopping is old news.
            MessageView::Error(_) if self.state() == PlayState::Stopped => {}
            MessageView::Error(e) => {
                let text = e.error().to_string();
                crate::log::error(&format!("playback error: {text} {:?}", e.debug()));
                // No speakers: the next song would fail too, and the one
                // after it. Wait here, where the song was.
                if output_failed(e) {
                    let at = self.0.index.get().zip(Some(self.0.last_pos.get()));
                    self.stop();
                    // One failure is told several times; hear it once.
                    let _ = self.0.playbin.set_state(gst::State::Null);
                    if let Some(bus) = self.0.playbin.bus() {
                        bus.set_flushing(true);
                        bus.set_flushing(false);
                    }
                    let at = at.filter(|(_, ms)| *ms > 0);
                    self.0.resume.set(at);
                    // It was playing until now: the sound server restarts
                    // after an update, or waking up. Look for it once more
                    // before bothering anyone.
                    if at.is_some() && !self.0.reconnecting.replace(true) {
                        let weak = Rc::downgrade(&self.0);
                        glib::timeout_add_local_once(Duration::from_millis(1_500), move || {
                            if let Some(p) = weak.upgrade().map(Player)
                                && p.0.resume.get() == at
                                && p.state() == PlayState::Stopped
                            {
                                p.play();
                            }
                        });
                        return;
                    }
                    self.emit(PlayerEvent::Error(
                        "Can’t reach your speakers. Check the sound output, then press play".into(),
                    ));
                    return;
                }
                // The song that failed: the next one when the switch to it
                // (gapless) was under way, else the current one.
                let fired = *self.0.gapless_fired.lock().unwrap();
                let id = fired
                    .and_then(|i| self.0.queue.borrow().get(i).copied())
                    .or_else(|| self.current());
                let uri = self
                    .0
                    .playbin
                    .property::<Option<String>>("current-uri")
                    .unwrap_or_default();
                match id {
                    Some(id) => self.emit(PlayerEvent::CantPlay {
                        id,
                        missing: file_gone(&uri),
                    }),
                    None => self.emit(PlayerEvent::Error(text)),
                }
                self.skip_broken();
            }
            MessageView::StreamStart(..) => {
                let fired = self.0.gapless_fired.lock().unwrap().take();
                if let Some(idx) = fired {
                    self.finish_current(Leave::Ended);
                    // Asked to stop when the next was already on its way.
                    if self.0.last_song.get() {
                        self.go_on(idx);
                        return;
                    }
                    self.go_to(idx);
                    self.0.last_pos.set(0);
                    // A little more than the output holds (see `new`).
                    self.0
                        .skip_at
                        .set(Some(Instant::now() + Duration::from_millis(600)));
                    self.after_track_change();
                }
            }
            MessageView::AsyncDone(..) => {
                self.settle();
                self.poll_position();
            }
            MessageView::DurationChanged(..) => self.poll_position(),
            // Streams: pause to refill when the network falls behind.
            MessageView::Buffering(b) => {
                let pct = b.percent();
                if pct < 100 && !self.0.buffering.get() && self.state() == PlayState::Playing {
                    self.0.buffering.set(true);
                    let _ = self.0.playbin.set_state(gst::State::Paused);
                } else if pct >= 100 && self.0.buffering.get() {
                    self.0.buffering.set(false);
                    if self.state() == PlayState::Playing {
                        let _ = self.0.playbin.set_state(gst::State::Playing);
                    }
                }
            }
            MessageView::Element(e) => {
                let Some(s) = e.structure() else { return };
                if s.has_name("level") {
                    // Peak in dB → 0–1 over a 60 dB range.
                    let peaks: Vec<f32> = s
                        .get::<gst::glib::ValueArray>("peak")
                        .map(|a| {
                            a.iter()
                                .filter_map(|v| v.get::<f64>().ok())
                                .map(|db| ((db + 60.0) / 60.0).clamp(0.0, 1.0) as f32)
                                .collect()
                        })
                        .unwrap_or_default();
                    if let [l, r, ..] = peaks[..] {
                        self.emit(PlayerEvent::Level(l, r));
                    }
                    return;
                }
                if !s.has_name("spectrum") {
                    return;
                }
                let running_time = s.get::<u64>("running-time").unwrap_or(0);
                if let Ok(list) = s.get::<gst::List>("magnitude") {
                    let magnitudes: Vec<f32> =
                        list.iter().filter_map(|v| v.get::<f32>().ok()).collect();
                    self.emit(PlayerEvent::Spectrum {
                        running_time,
                        magnitudes,
                    });
                }
            }
            _ => {}
        }
    }
}

/// A 2×2 mix matrix on an audioconvert: both channels averaged into each
/// ear, or straight through.
fn set_mono(convert: &gst::Element, on: bool) {
    let row =
        |a: f32, b: f32| gst::Array::new([a.to_send_value(), b.to_send_value()]).to_send_value();
    let m = if on {
        [row(0.5, 0.5), row(0.5, 0.5)]
    } else {
        [row(1.0, 0.0), row(0.0, 1.0)]
    };
    convert.set_property("mix-matrix", gst::Array::new(m));
}

/// Take one of each of `gone` out of `from` (a song can be there twice).
fn take_each(from: &mut Vec<i64>, gone: &[i64]) {
    for id in gone {
        if let Some(p) = from.iter().rposition(|x| x == id) {
            from.remove(p);
        }
    }
}

/// Where the item at `cur` ends up after another item moves `from` → `to`.
fn moved_index(cur: usize, from: usize, to: usize) -> usize {
    if cur == from {
        return to;
    }
    let mut c = cur;
    if from < c {
        c -= 1;
    }
    if to <= c {
        c += 1;
    }
    c
}

#[cfg(test)]
mod gone_tests {
    #[test]
    fn missing_local_files_are_told_apart() {
        let dir = std::env::temp_dir().join(format!("raag-gone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let here = dir.join("Song & Co.flac");
        std::fs::write(&here, b"").unwrap();
        let uri = |p: &std::path::Path| gst::glib::filename_to_uri(p, None).unwrap().to_string();
        assert!(!super::file_gone(&uri(&here)));
        assert!(super::file_gone(&uri(&dir.join("gone.flac"))));
        // Streams aren't files: never "gone".
        assert!(!super::file_gone("https://example.com/a.m4a"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod move_tests {
    use super::moved_index;

    #[test]
    fn current_song_stays_put_when_others_move() {
        // queue a b C d e, C playing at 2
        assert_eq!(moved_index(2, 4, 0), 3); // e to the front
        assert_eq!(moved_index(2, 0, 4), 1); // a to the end
        assert_eq!(moved_index(2, 3, 4), 2); // reorder after it
        assert_eq!(moved_index(2, 2, 0), 0); // the playing song itself
        assert_eq!(moved_index(2, 4, 3), 2); // swap two upcoming
    }
}

#[cfg(test)]
mod channel_tests {
    use gst::prelude::*;

    /// Mono must switch while a song plays: a left-only tone goes through
    /// the same audioconvert mix-matrix the player uses, and the right
    /// channel has to come alive. Silent (fakesink). Needs GStreamer's base
    /// and good plugins, hence ignored by default.
    #[test]
    #[ignore]
    fn mono_switches_while_playing() {
        gst::init().unwrap();
        let p = gst::parse::launch(
            "audiotestsrc is-live=true freq=440 ! audio/x-raw,channels=1,rate=48000 ! audiopanorama panorama=-1 method=simple ! \
             audioconvert ! audio/x-raw,channels=2 ! audioconvert name=mix ! level name=lv interval=100000000 ! fakesink sync=true",
        )
        .unwrap()
        .downcast::<gst::Pipeline>()
        .unwrap();
        let right = |p: &gst::Pipeline, ms: u64| {
            let bus = p.bus().unwrap();
            let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
            let mut last = f64::NAN;
            while std::time::Instant::now() < end {
                if let Some(msg) = bus.timed_pop(gst::ClockTime::from_mseconds(100))
                    && let gst::MessageView::Element(e) = msg.view()
                    && let Some(s) = e.structure()
                    && let Ok(rms) = s.get::<gst::glib::ValueArray>("rms")
                {
                    last = rms.get(1).and_then(|v| v.get::<f64>().ok()).unwrap_or(last);
                }
            }
            last
        };
        p.set_state(gst::State::Playing).unwrap();
        let before = right(&p, 600);
        super::set_mono(&p.by_name("mix").unwrap(), true);
        let after = right(&p, 800);
        p.set_state(gst::State::Null).unwrap();
        assert!(before < -100.0, "right starts silent ({before} dB)");
        assert!(
            after > -20.0,
            "right plays after switching to mono ({after} dB)"
        );
    }
}

#[cfg(test)]
mod silence_tests {
    use super::*;

    /// Real songs of a few seconds, played (to nowhere) in real time: hence
    /// ignored by default.
    #[test]
    #[ignore]
    fn silence_at_the_ends_is_passed_over() {
        gst::init().unwrap();
        let dir = std::env::temp_dir().join(format!("raag-silence-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Three seconds of silence, two of sound, four of silence.
        let file = dir.join("song.wav");
        let make = gst::parse::launch(&format!(
            "concat name=c ! audioconvert ! wavenc ! filesink location={} \
             audiotestsrc wave=silence num-buffers=30 samplesperbuffer=4410 ! audio/x-raw,rate=44100 ! c. \
             audiotestsrc num-buffers=20 samplesperbuffer=4410 ! audio/x-raw,rate=44100 ! c. \
             audiotestsrc wave=silence num-buffers=40 samplesperbuffer=4410 ! audio/x-raw,rate=44100 ! c.",
            file.display()
        ))
        .unwrap();
        make.set_state(gst::State::Playing).unwrap();
        make.bus()
            .unwrap()
            .timed_pop_filtered(gst::ClockTime::from_seconds(10), &[gst::MessageType::Eos])
            .expect("made the song");
        make.set_state(gst::State::Null).unwrap();

        let uri = gst::glib::filename_to_uri(&file, None).unwrap().to_string();
        let p = Player::new(
            Box::new(move |_| Resolve::Uri(uri.clone())),
            Box::new(|_| vec![]),
            Box::new(|ids, _| ids.to_vec()),
        )
        .unwrap();
        let began = std::time::Instant::now();
        // (ms since the start, what happened)
        let log: Rc<RefCell<Vec<(u128, String)>>> = Rc::default();
        let l = log.clone();
        p.connect(move |e| {
            let what = match e {
                PlayerEvent::TrackChanged(id) => format!("song {id:?}"),
                PlayerEvent::Finished { completed, .. } => format!("finished {completed}"),
                PlayerEvent::Position { pos_ms, .. } => format!("at {pos_ms}"),
                _ => return,
            };
            l.borrow_mut().push((began.elapsed().as_millis(), what));
        });
        let trim = Trim {
            start: 2_700,
            end: Some(5_500),
        };
        // As the app does: known only once the song is announced.
        let weak = Rc::downgrade(&p.0);
        p.connect(move |e| {
            if let (PlayerEvent::TrackChanged(Some(id)), Some(p)) = (e, weak.upgrade()) {
                Player(p).set_trims([(*id, trim)].into());
            }
        });
        let context = glib::MainContext::default();
        let run = |ms: u64| {
            let until = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < until {
                context.iteration(false);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        p.play_queue(vec![1, 2, 3], 0);
        run(11_000);
        // Previous goes to the song before, though this one is past 3 s.
        p.jump(1);
        run(800);
        assert!(
            p.position_ms() > 3_000,
            "{}, after {:?}",
            p.position_ms(),
            log.borrow()
        );
        p.previous();
        assert_eq!(p.current(), Some(1));
        // Moving on before a song opened takes nothing along.
        p.jump(1);
        p.0.trims.borrow_mut().clear();
        assert_eq!(p.0.pending_seek.get(), Some(2_700));
        p.0.listeners.borrow_mut().pop();
        p.jump(2);
        assert_eq!(p.0.pending_seek.get(), None);
        p.shutdown();
        std::fs::remove_dir_all(&dir).unwrap();
        let log = log.borrow();
        let when = |what: &str| {
            log.iter()
                .filter(|(_, w)| w == what)
                .map(|(ms, _)| *ms)
                .collect::<Vec<_>>()
        };
        println!("{log:?}");
        // Each takes 2.8 s instead of 9; the last plays out, having nothing
        // to go on to.
        let (second, third) = (when("song Some(2)"), when("song Some(3)"));
        assert!((2_300..4_000).contains(&second[0]), "{second:?}");
        assert!((5_000..7_500).contains(&third[0]), "{third:?}");
        let on_their_own = when("finished true")
            .into_iter()
            .filter(|ms| *ms < 9_000)
            .count();
        assert_eq!(on_their_own, 2);
    }

    /// Twice as fast takes half as long, also after a seek, and for the
    /// songs after it.
    #[test]
    #[ignore]
    fn faster_is_faster() {
        gst::init().unwrap();
        let file = std::env::temp_dir().join(format!("raag-speed-{}.wav", std::process::id()));
        let make = gst::parse::launch(&format!(
            "audiotestsrc num-buffers=80 samplesperbuffer=4410 ! audio/x-raw,rate=44100 ! \
             audioconvert ! wavenc ! filesink location={}",
            file.display()
        ))
        .unwrap();
        make.set_state(gst::State::Playing).unwrap();
        make.bus()
            .unwrap()
            .timed_pop_filtered(gst::ClockTime::from_seconds(10), &[gst::MessageType::Eos])
            .expect("made the song");
        make.set_state(gst::State::Null).unwrap();
        let uri = gst::glib::filename_to_uri(&file, None).unwrap().to_string();
        let p = Player::new(
            Box::new(move |_| Resolve::Uri(uri.clone())),
            Box::new(|_| vec![]),
            Box::new(|ids, _| ids.to_vec()),
        )
        .unwrap();
        let context = glib::MainContext::default();
        let run = |ms: u64| {
            let until = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < until {
                context.iteration(false);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        // How much of the song goes by in a second.
        let pace = || {
            run(400);
            let (from, at) = (p.position_ms(), Instant::now());
            run(1_000);
            (p.position_ms() - from) as f64 / at.elapsed().as_millis() as f64
        };
        p.play_queue(vec![1, 2, 3], 0);
        let usual = pace();
        assert!((0.8..1.2).contains(&usual), "{usual}");
        p.set_speed(2.0);
        let fast = pace();
        assert!((1.7..2.3).contains(&fast), "{fast}");
        p.seek_ms(1_000);
        let sought = pace();
        assert!((1.7..2.3).contains(&sought), "after a seek: {sought}");
        p.seek_ms(7_000);
        run(700);
        assert_eq!(p.current(), Some(2));
        let next = pace();
        assert!((1.7..2.3).contains(&next), "the next song: {next}");
        p.set_speed(0.5);
        let slow = pace();
        assert!((0.35..0.65).contains(&slow), "{slow}");
        // Changed when the song after it was already handed over.
        p.set_speed(1.0);
        p.seek_ms(7_400);
        run(150);
        p.set_speed(2.0);
        run(2_000);
        assert_eq!(p.current(), Some(3));
        let late = pace();
        assert!((1.7..2.3).contains(&late), "handed over: {late}");
        p.shutdown();
        std::fs::remove_file(&file).unwrap();
    }

    /// Songs that all fail are given up on, however well they start, and
    /// though autoplay always has another one.
    #[test]
    #[ignore]
    fn broken_songs_dont_go_on_for_ever() {
        gst::init().unwrap();
        let file = std::env::temp_dir().join(format!("raag-broken-{}.wav", std::process::id()));
        std::fs::write(&file, b"RIFF\x24\0\0\0WAVEnot music at all").unwrap();
        let uri = gst::glib::filename_to_uri(&file, None).unwrap().to_string();
        let p = Player::new(
            Box::new(move |_| Resolve::Uri(uri.clone())),
            Box::new(|queue| vec![queue.len() as i64 + 1]),
            Box::new(|ids, _| ids.to_vec()),
        )
        .unwrap();
        p.play_queue(vec![1, 2, 3], 0);
        let context = glib::MainContext::default();
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until && p.state() != PlayState::Stopped {
            context.iteration(false);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(p.state(), PlayState::Stopped);
        assert!(p.queue().0.len() < 30);
        p.shutdown();
        std::fs::remove_file(&file).unwrap();
    }

    /// The sleep timer's "End of This Song", asked for early and when the
    /// next song is already on its way, and its fade.
    #[test]
    #[ignore]
    fn the_music_stops_after_this_song() {
        gst::init().unwrap();
        let file = std::env::temp_dir().join(format!("raag-sleep-{}.wav", std::process::id()));
        let make = gst::parse::launch(&format!(
            "audiotestsrc num-buffers=30 samplesperbuffer=4410 ! audio/x-raw,rate=44100 ! \
             audioconvert ! wavenc ! filesink location={}",
            file.display()
        ))
        .unwrap();
        make.set_state(gst::State::Playing).unwrap();
        make.bus()
            .unwrap()
            .timed_pop_filtered(gst::ClockTime::from_seconds(10), &[gst::MessageType::Eos])
            .expect("made the song");
        make.set_state(gst::State::Null).unwrap();
        let uri = gst::glib::filename_to_uri(&file, None).unwrap().to_string();
        let p = Player::new(
            Box::new(move |_| Resolve::Uri(uri.clone())),
            Box::new(|_| vec![]),
            Box::new(|ids, _| ids.to_vec()),
        )
        .unwrap();
        let context = glib::MainContext::default();
        // Until `done`, for so long at most.
        let run = |ms: u64, done: &dyn Fn() -> bool| {
            let until = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < until && !done() {
                context.iteration(false);
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        p.play_queue(vec![1, 2, 3], 0);
        run(500, &|| false);
        p.set_last_song(true);
        // Asked before the next song was handed over, or after.
        for (next, playing) in [(2, 1), (3, 2)] {
            assert_eq!(
                (p.current(), p.state()),
                (Some(playing), PlayState::Playing)
            );
            run(6_000, &|| p.state() == PlayState::Paused);
            assert_eq!((p.current(), p.state()), (Some(next), PlayState::Paused));
            // And it stays there.
            run(500, &|| false);
            assert_eq!(p.current(), Some(next));
            assert!(p.position_ms() < 200, "{}", p.position_ms());
            if next == 3 {
                break;
            }
            let fired = p.0.gapless_fired.clone();
            p.play();
            run(6_000, &|| fired.lock().unwrap().is_some());
            assert!(fired.lock().unwrap().is_some(), "handed over by itself");
            p.set_last_song(true);
        }
        // The fade leaves the volume alone.
        let volume = p.volume();
        p.set_fade(0.25);
        assert_eq!(p.0.replaygain.volume.property::<f64>("volume"), 0.25);
        assert_eq!(p.volume(), volume);
        p.shutdown();
        std::fs::remove_file(&file).unwrap();
    }
}

/// How ReplayGain levels songs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RgMode {
    /// Albums keep their own dynamics (quiet songs stay quiet).
    Album,
    /// Every song at about the same loudness.
    Track,
    Off,
}

/// A song's ReplayGain tags: (track gain, track peak, album gain, album
/// peak); gains in dB, peaks as a fraction of full scale.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct RgTags {
    pub track_gain: Option<f64>,
    pub track_peak: Option<f64>,
    pub album_gain: Option<f64>,
    pub album_peak: Option<f64>,
}

/// The volume for `tags` in `mode`: the gain (falling back to the other
/// kind when one is missing), never so much that the peak would clip.
pub fn rg_volume(mode: RgMode, tags: &RgTags) -> f64 {
    let (gain, peak) = match mode {
        RgMode::Off => return 1.0,
        RgMode::Album => (
            tags.album_gain.or(tags.track_gain),
            tags.album_peak.or(tags.track_peak),
        ),
        RgMode::Track => (
            tags.track_gain.or(tags.album_gain),
            tags.track_peak.or(tags.album_peak),
        ),
    };
    let Some(gain) = gain else { return 1.0 };
    let mut v = 10f64.powf(gain / 20.0);
    if let Some(peak) = peak.filter(|p| *p > 0.0) {
        v = v.min(1.0 / peak);
    }
    v.clamp(0.0, 4.0)
}

/// ReplayGain on the audio chain's `volume`, fed from the stream (it runs
/// on GStreamer's thread as tags pass, and on ours when the mode changes).
struct ReplayGain {
    volume: gst::Element,
    state: Mutex<(RgMode, RgTags)>,
    /// The sleep timer turning the music down (see `set_fade`).
    fade: Mutex<f64>,
}

impl ReplayGain {
    fn new(volume: gst::Element) -> Self {
        ReplayGain {
            volume,
            state: Mutex::new((RgMode::Album, RgTags::default())),
            fade: Mutex::new(1.0),
        }
    }

    fn apply(&self, mode: RgMode, tags: &RgTags) {
        let fade = *self.fade.lock().unwrap();
        self.volume
            .set_property("volume", rg_volume(mode, tags) * fade);
    }

    fn set_fade(&self, level: f64) {
        *self.fade.lock().unwrap() = level.clamp(0.0, 1.0);
        let s = self.state.lock().unwrap();
        self.apply(s.0, &s.1);
    }

    fn set_mode(&self, mode: RgMode) {
        let mut s = self.state.lock().unwrap();
        s.0 = mode;
        self.apply(s.0, &s.1);
    }

    /// A new song begins: no gain until its tags say.
    fn new_song(&self) {
        let mut s = self.state.lock().unwrap();
        s.1 = RgTags::default();
        self.apply(s.0, &s.1);
    }

    fn tags(&self, tags: &gst::TagListRef) {
        use gst::tags::{AlbumGain, AlbumPeak, TrackGain, TrackPeak};
        let mut s = self.state.lock().unwrap();
        let t = &mut s.1;
        if let Some(v) = tags.get::<TrackGain>() {
            t.track_gain = Some(v.get());
        }
        if let Some(v) = tags.get::<TrackPeak>() {
            t.track_peak = Some(v.get());
        }
        if let Some(v) = tags.get::<AlbumGain>() {
            t.album_gain = Some(v.get());
        }
        if let Some(v) = tags.get::<AlbumPeak>() {
            t.album_peak = Some(v.get());
        }
        let (mode, tags) = (s.0, s.1);
        drop(s);
        self.apply(mode, &tags);
    }
}

/// How a song was left.
#[derive(Clone, Copy, PartialEq)]
enum Leave {
    /// It played to its end.
    Ended,
    /// Next: the one way of saying "not this one".
    Next,
    /// Something else was picked: says nothing about this song.
    Other,
}

/// How far into a song's sound `pos` is, and how long that sound lasts,
/// without the silence at its ends.
fn sounding(trim: Trim, pos: u64, dur: u64) -> (u64, u64) {
    let end = trim.end.unwrap_or(dur);
    let heard = if trim.end.is_some() {
        pos.min(end)
    } else {
        pos
    };
    (
        heard.saturating_sub(trim.start),
        end.saturating_sub(trim.start),
    )
}

/// Whether playing on from `before` to `now` passed `mark` (a jump over it
/// doesn't count).
fn reached(mark: Option<u64>, before: u64, now: u64) -> bool {
    mark.is_some_and(|m| before < m && m <= now && now - before < 2_000)
}

/// Whether leaving `pos` into a song of `dur` (both ms) counts as heard to
/// the end, and as skipped. `None`: left too soon to count at all.
fn outcome(how: Leave, pos: u64, dur: u64) -> Option<(bool, bool)> {
    if how != Leave::Ended && pos < 1000 {
        return None;
    }
    let completed = how == Leave::Ended || (dur > 0 && pos * 100 >= dur * 85);
    let skipped = how == Leave::Next && !completed && (dur == 0 || pos * 2 < dur);
    Some((completed, skipped))
}

#[cfg(test)]
mod queue_tests {
    use super::*;

    /// A player that never makes a sound: every song is "still being
    /// looked up", so nothing loads, and its output is a fake sink.
    fn player() -> Player {
        gst::init().unwrap();
        Player::new(
            Box::new(|_| Resolve::Pending),
            Box::new(|_| vec![]),
            Box::new(|ids, _| ids.to_vec()),
        )
        .unwrap()
    }

    /// One test, so one player: its timers use GLib's global main loop,
    /// which only one test thread can own at a time.
    #[test]
    fn only_next_skips() {
        assert_eq!(outcome(Leave::Next, 20_000, 200_000), Some((false, true)));
        assert_eq!(outcome(Leave::Other, 20_000, 200_000), Some((false, false)));
        // Past halfway is neither; near the end counts as heard.
        assert_eq!(outcome(Leave::Next, 120_000, 200_000), Some((false, false)));
        assert_eq!(outcome(Leave::Other, 180_000, 200_000), Some((true, false)));
        assert_eq!(outcome(Leave::Ended, 0, 0), Some((true, false)));
        assert_eq!(outcome(Leave::Next, 500, 200_000), None);
    }

    #[test]
    fn silence_is_not_listened_to() {
        let trim = Trim {
            start: 4_700,
            end: Some(104_700),
        };
        // A moment into the sound is too soon to say anything.
        let (heard, length) = sounding(trim, 4_800, 110_000);
        assert_eq!((heard, length), (100, 100_000));
        assert_eq!(outcome(Leave::Next, heard, length), None);
        let (heard, length) = sounding(trim, 110_000, 110_000);
        assert_eq!((heard, length), (100_000, 100_000));
        assert_eq!(outcome(Leave::Ended, heard, length), Some((true, false)));
        assert_eq!(sounding(Trim::default(), 5_000, 110_000), (5_000, 110_000));
        // The length isn't always known.
        assert_eq!(sounding(Trim::default(), 5_000, 0), (5_000, 0));
    }

    #[test]
    fn the_silent_end_is_reached_by_playing_not_by_seeking() {
        assert!(reached(Some(100_000), 99_950, 100_050));
        assert!(!reached(Some(100_000), 100_050, 100_150));
        assert!(!reached(Some(100_000), 20_000, 110_000));
        assert!(!reached(None, 99_950, 100_050));
    }

    #[test]
    fn the_queue() {
        // Another test may be holding the main loop for a moment.
        let context = glib::MainContext::default();
        let _mine = loop {
            match context.acquire() {
                Ok(mine) => break mine,
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        stopping_after_a_song();
        play_next_clear_and_undo();
        yours_come_before_the_rest();
        knows_what_was_asked_for();
        yours_survive_shuffle();
        going_back_takes_no_album_songs();
        removing_and_moving_keep_the_playing_song();
        shuffle_off_keeps_added_songs();
        a_new_rest_keeps_what_you_added();
        a_shuffled_list_is_not_shuffled_again();
    }

    fn stopping_after_a_song() {
        let p = player();
        p.restore(vec![1, 2, 3], 0, 0);
        p.play();
        let told = Rc::new(Cell::new(0));
        let t = told.clone();
        p.connect(move |ev| {
            if matches!(ev, PlayerEvent::LastSongEnded) {
                t.set(t.get() + 1);
            }
        });
        p.set_last_song(true);
        assert!(p.0.gapless_next.lock().unwrap().is_none());
        // The next song is there, waiting; pressing play goes on as always.
        p.go_on(1);
        assert_eq!((p.current(), p.state()), (Some(2), PlayState::Paused));
        p.play();
        p.go_on(2);
        assert_eq!((p.current(), p.state()), (Some(3), PlayState::Playing));
        assert_eq!(told.get(), 1);
    }

    fn a_shuffled_list_is_not_shuffled_again() {
        let p = player();
        p.set_shuffle(true);
        p.play_shuffled(vec![3, 1, 2], vec![1, 2, 3]);
        assert_eq!(p.queue(), (vec![3, 1, 2], Some(0)));
        // Shuffle off: back to the list's own order, same song playing.
        p.set_shuffle(false);
        assert_eq!(p.queue(), (vec![1, 2, 3], Some(2)));
        // Played with shuffle off, there's nothing to go back to.
        p.play_shuffled(vec![2, 3, 1], vec![1, 2, 3]);
        p.set_shuffle(true);
        p.set_shuffle(false);
        assert_eq!(p.queue().0, [2, 3, 1]);
    }

    fn shuffle_off_keeps_added_songs() {
        let p = player();
        p.restore(vec![1, 2, 3], 0, 0);
        p.set_shuffle(true);
        assert_eq!(p.enqueue_next_many(&[8, 9]), 1);
        assert_eq!(p.queue().0, [1, 8, 9, 2, 3]);
        p.set_shuffle(false);
        assert_eq!(p.queue(), (vec![1, 8, 9, 2, 3], Some(0)));
        // The same for a removal that was undone.
        p.set_shuffle(true);
        assert_eq!(p.remove(2), Some(9));
        p.insert(2, 9, true);
        p.set_shuffle(false);
        assert_eq!(p.queue().0, [1, 8, 9, 2, 3]);
    }

    fn a_new_rest_keeps_what_you_added() {
        let p = player();
        p.restore(vec![1, 2, 3, 4], 0, 0);
        p.enqueue_next(9);
        assert_eq!(p.rest(), [2, 3, 4]);
        p.set_rest(vec![4, 3, 2]);
        assert_eq!(p.queue(), (vec![1, 9, 4, 3, 2], Some(0)));
        assert_eq!(p.added(), 1);
        // Other songs altogether, while shuffled: none of the old ones
        // come back with shuffle off, and none of the new ones are lost.
        p.set_shuffle(true);
        p.set_rest(vec![7, 8]);
        assert_eq!(p.queue().0, [1, 9, 7, 8]);
        p.set_shuffle(false);
        assert_eq!(p.queue().0, [1, 9, 7, 8]);
        // Reordered while shuffled: the order from before returns.
        p.set_shuffle(true);
        p.set_rest(vec![8, 7]);
        p.set_shuffle(false);
        assert_eq!(p.queue().0, [1, 9, 7, 8]);
    }

    fn play_next_clear_and_undo() {
        let p = player();
        p.restore(vec![1, 2, 3, 4, 5], 1, 0);
        assert_eq!(p.queue(), (vec![1, 2, 3, 4, 5], Some(1)));
        p.enqueue_next(9);
        assert_eq!(p.queue().0, [1, 2, 9, 3, 4, 5]);
        // Clear takes out only what you added.
        let gone = p.clear_added();
        assert_eq!(gone, [9]);
        assert_eq!(p.queue(), (vec![1, 2, 3, 4, 5], Some(1)));
        assert_eq!(p.added(), 0);
        // Undo puts it back where it was.
        p.enqueue_next_many(&gone);
        assert_eq!(p.queue().0, [1, 2, 9, 3, 4, 5]);
        assert_eq!(p.added(), 1);
        // Nothing added: nothing to clear.
        p.restore(vec![1, 2], 0, 0);
        assert!(p.clear_added().is_empty());
        assert_eq!(p.queue().0, [1, 2]);
    }

    /// Whether each song left behind had been asked for by itself.
    fn knows_what_was_asked_for() {
        let p = player();
        let log: Rc<RefCell<Vec<(i64, bool)>>> = Rc::default();
        let l = log.clone();
        p.connect(move |e| {
            if let PlayerEvent::Finished { id, asked, .. } = e {
                l.borrow_mut().push((*id, *asked));
            }
        });
        // Far enough in to count.
        let on = |f: &dyn Fn()| {
            p.0.last_pos.set(5_000);
            f();
        };
        p.play_queue(vec![1, 2, 3], 0);
        p.enqueue(&[9]);
        on(&|| p.next());
        on(&|| p.next());
        on(&|| p.jump(0));
        // The one playing keeps its own answer when a new queue starts.
        on(&|| p.play_song(vec![4, 5], 1));
        on(&|| p.play_queue(vec![6], 0));
        assert_eq!(
            log.borrow()[..],
            [(1, false), (9, true), (2, false), (1, true), (5, true)]
        );
    }

    fn yours_come_before_the_rest() {
        let p = player();
        p.restore(vec![1, 2, 3], 0, 0);
        // Add to Queue goes after your others, Play Next on top of them.
        p.enqueue(&[8]);
        p.enqueue(&[9]);
        p.enqueue_next(7);
        assert_eq!(p.queue().0, [1, 7, 8, 9, 2, 3]);
        assert_eq!(p.added(), 3);
        // Playing them uses them up; going back brings them back.
        p.next();
        assert_eq!((p.current(), p.added()), (Some(7), 2));
        p.previous();
        assert_eq!((p.current(), p.added()), (Some(1), 3));
        // Removing one, and Undo.
        assert_eq!(p.remove(2), Some(8));
        assert_eq!(p.added(), 2);
        p.insert(2, 8, true);
        assert_eq!((p.queue().0, p.added()), (vec![1, 7, 8, 9, 2, 3], 3));
        // One that wasn't yours goes back among the rest.
        assert_eq!(p.remove(4), Some(2));
        p.insert(4, 2, false);
        assert_eq!((p.queue().0, p.added()), (vec![1, 7, 8, 9, 2, 3], 3));
        // Reordering stays within yours; a song moved in becomes yours.
        p.move_item(1, 3);
        assert_eq!((p.queue().0, p.added()), (vec![1, 8, 9, 7, 2, 3], 3));
        p.move_item(5, 1);
        assert_eq!((p.queue().0, p.added()), (vec![1, 3, 8, 9, 7, 2], 4));
        // Playing a song past them all leaves none; a new queue too.
        p.jump(5);
        assert_eq!(p.added(), 0);
        p.enqueue(&[5]);
        p.play_queue(vec![1, 2], 0);
        assert_eq!(p.added(), 0);
        // A saved count that no longer fits is cut down.
        p.set_added(9);
        assert_eq!(p.added(), 1);
    }

    fn going_back_takes_no_album_songs() {
        let p = player();
        p.restore(vec![1, 2, 3], 1, 0);
        p.enqueue(&[9]);
        // 2 was never yours, so it plays after 9 and Clear leaves it.
        p.previous();
        assert_eq!((p.queue().0, p.added()), (vec![1, 9, 2, 3], 1));
        assert_eq!(p.clear_added(), [9]);
        assert_eq!(p.queue().0, [1, 2, 3]);
        // Back past one you added and one you didn't.
        p.restore(vec![1, 2, 3], 1, 0);
        p.enqueue(&[8, 9]);
        p.next();
        assert_eq!((p.current(), p.added()), (Some(8), 1));
        p.jump(0);
        assert_eq!((p.queue(), p.added()), ((vec![1, 8, 9, 2, 3], Some(0)), 2));
        // Round to the start again with Repeat: none of it is yours.
        p.restore(vec![1, 2], 0, 0);
        p.set_repeat(Repeat::All);
        p.jump(1);
        p.enqueue(&[9]);
        p.next();
        p.next();
        assert_eq!((p.current(), p.added()), (Some(1), 0));
        assert_eq!(p.queue().0, [1, 2, 9]);
    }

    fn yours_survive_shuffle() {
        let p = player();
        p.restore(vec![1, 2, 3, 4], 0, 0);
        p.enqueue(&[8, 9]);
        p.set_shuffle(true);
        assert_eq!((p.queue().0, p.added()), (vec![1, 8, 9, 2, 3, 4], 2));
        p.jump(4);
        p.enqueue(&[7]);
        p.set_shuffle(false);
        // Playing 3: what you added is still next, then the list goes on.
        let (q, i) = p.queue();
        let i = i.unwrap();
        assert_eq!(q[i..], [3, 7, 4]);
        assert_eq!(p.added(), 1);
        // The same song added again while it's playing.
        p.enqueue(&[3]);
        p.set_shuffle(true);
        p.set_shuffle(false);
        let (q, i) = p.queue();
        assert_eq!(q[i.unwrap()..], [3, 7, 3, 4]);
    }

    fn removing_and_moving_keep_the_playing_song() {
        let p = player();
        p.restore(vec![1, 2, 3, 4, 5], 2, 0);
        // The playing song can't be removed; one before it shifts it.
        assert_eq!(p.remove(2), None);
        assert_eq!(p.remove(0), Some(1));
        assert_eq!(p.queue(), (vec![2, 3, 4, 5], Some(1)));
        // Moving a song past the playing one.
        p.move_item(3, 0);
        assert_eq!(p.queue().0, [5, 2, 3, 4]);
        assert_eq!(p.current(), Some(3));
    }
}

#[cfg(test)]
mod rg_tests {
    use super::*;

    #[test]
    fn replaygain_levels_and_never_clips() {
        let tags = RgTags {
            track_gain: Some(-6.0),
            track_peak: Some(0.9),
            album_gain: Some(-3.0),
            album_peak: Some(0.95),
        };
        assert!((rg_volume(RgMode::Track, &tags) - 0.501).abs() < 0.01);
        assert!((rg_volume(RgMode::Album, &tags) - 0.708).abs() < 0.01);
        assert_eq!(rg_volume(RgMode::Off, &tags), 1.0);
        // A quiet song turned up stops where its peak would clip.
        let quiet = RgTags {
            track_gain: Some(12.0),
            track_peak: Some(0.5),
            ..Default::default()
        };
        assert!((rg_volume(RgMode::Track, &quiet) - 2.0).abs() < 1e-9);
        // Only track tags: By Album uses them.
        assert!((rg_volume(RgMode::Album, &quiet) - 2.0).abs() < 1e-9);
        // No tags: unchanged.
        assert_eq!(rg_volume(RgMode::Album, &RgTags::default()), 1.0);
    }
}
