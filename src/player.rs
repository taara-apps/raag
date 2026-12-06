//! GStreamer playback: gapless queue, spectrum feed for visuals, and
//! listen/skip reporting for the recommendation brain.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
        completed: bool,
        skipped: bool,
    },
    Spectrum {
        running_time: u64,
        magnitudes: Vec<f32>,
    },
    Seeked(u64),
    /// The stream volume changed (our slider, GNOME's sound settings, or
    /// PipeWire restoring a saved level).
    Volume(f64),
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
    errors_in_row: Cell<usize>,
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
            &upmix, &rg_volume, &stereo, &mono, &balance, &meter, &spectrum,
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
            errors_in_row: Cell::new(0),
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

    pub fn play_queue(&self, ids: Vec<i64>, start: usize) {
        if ids.is_empty() {
            return;
        }
        self.finish_current(Leave::Other);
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
        self.0.pending_seek.set(Some(pos_ms));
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
        if self.0.last_pos.get() > 3000 {
            self.seek_ms(0);
            return;
        }
        match self.0.index.get() {
            Some(i) if i > 0 => {
                self.finish_current(Leave::Other);
                self.load(i - 1, true);
            }
            _ => self.seek_ms(0),
        }
    }

    pub fn jump(&self, index: usize) {
        if index < self.0.queue.borrow().len() {
            self.finish_current(Leave::Other);
            self.load(index, true);
        }
    }

    pub fn stop(&self) {
        let _ = self.0.playbin.set_state(gst::State::Ready);
        self.0.last_pos.set(0);
        self.set_state(PlayState::Stopped);
    }

    pub fn seek_ms(&self, ms: u64) {
        let flags = gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE;
        if self
            .0
            .playbin
            .seek_simple(flags, gst::ClockTime::from_mseconds(ms))
            .is_ok()
        {
            self.0.last_pos.set(ms);
            self.emit(PlayerEvent::Position {
                pos_ms: ms,
                dur_ms: self.0.last_dur.get(),
            });
            self.emit(PlayerEvent::Seeked(ms));
        }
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
        self.0.queue.replace(queue);
        self.load(0, true);
        self.emit(PlayerEvent::QueueChanged);
    }

    pub fn set_shuffle(&self, on: bool) {
        if on == self.0.shuffle.get() {
            return;
        }
        self.0.shuffle.set(on);
        let cur = self.current();
        let idx = self.0.index.get();
        if on {
            let q = self.0.queue.borrow().clone();
            let split = idx.map(|i| i + 1).unwrap_or(0).min(q.len());
            let mut new_q = q[..split].to_vec();
            new_q.extend((self.0.shuffler)(&q[split..], cur));
            self.0.unshuffled.replace(Some(q));
            self.0.queue.replace(new_q);
        } else if let Some(orig) = self.0.unshuffled.take() {
            let pos = cur.and_then(|c| orig.iter().position(|i| *i == c));
            self.0.queue.replace(orig);
            if pos.is_some() {
                self.0.index.set(pos);
            }
        }
        self.prepare_gapless();
        self.emit(PlayerEvent::QueueChanged);
    }

    pub fn enqueue_next(&self, id: i64) {
        self.enqueue_next_many(&[id]);
    }

    /// Put `ids`, in order, right after the playing song. Returns where in
    /// the queue they went, for Undo.
    pub fn enqueue_next_many(&self, ids: &[i64]) -> usize {
        let current = self.current();
        let at = self.0.index.get().map(|i| i + 1).unwrap_or(0);
        let at = at.min(self.0.queue.borrow().len());
        self.0
            .queue
            .borrow_mut()
            .splice(at..at, ids.iter().copied());
        // With shuffle on, they must still be there when it's turned off.
        self.remember_unshuffled(current, ids);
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

    /// Remove an upcoming or past item (never the one playing).
    /// Clear what's up next (the playing song stays); returns what was
    /// cleared, for Undo.
    pub fn clear_upcoming(&self) -> Vec<i64> {
        let Some(cur) = self.0.index.get() else {
            return vec![];
        };
        let gone: Vec<i64> = {
            let mut q = self.0.queue.borrow_mut();
            if cur + 1 >= q.len() {
                return vec![];
            }
            q.split_off(cur + 1)
        };
        if let Some(orig) = self.0.unshuffled.borrow_mut().as_mut() {
            orig.retain(|x| !gone.contains(x));
        }
        self.prepare_gapless();
        self.emit(PlayerEvent::QueueChanged);
        gone
    }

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
        if index < cur {
            self.0.index.set(Some(cur - 1));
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

    pub fn insert(&self, index: usize, id: i64) {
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
            self.0.index.set(Some(moved_index(cur, from, to)));
        }
        self.prepare_gapless();
        self.emit(PlayerEvent::QueueChanged);
    }

    pub fn enqueue(&self, ids: &[i64]) {
        self.0.queue.borrow_mut().extend_from_slice(ids);
        if let Some(orig) = self.0.unshuffled.borrow_mut().as_mut() {
            orig.extend_from_slice(ids);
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

    /// The spectrum feeds Now Playing's visuals and the Live seek bar; it
    /// costs real CPU (30 messages a second), so it's only on while shown.
    pub fn set_spectrum(&self, on: bool) {
        if self.0.spectrum.property::<bool>("post-messages") != on {
            self.0.spectrum.set_property("post-messages", on);
        }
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
        if let Some(pos) = pb.query_position::<gst::ClockTime>() {
            self.0.last_pos.set(pos.mseconds());
        }
        if let Some(dur) = pb.query_duration::<gst::ClockTime>() {
            self.0.last_dur.set(dur.mseconds());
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
        self.0.index.set(Some(idx));
        self.0.waiting.set(None);
        let uri = match (self.0.resolve)(id) {
            Resolve::Uri(u) => u,
            Resolve::Pending => {
                // A stream being looked up: show it now, play when it's ready.
                let _ = self.0.playbin.set_state(gst::State::Ready);
                self.0.waiting.set(Some((idx, start)));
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
        if !self.0.gapless.get() {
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
        let Some((completed, skipped)) = outcome(how, pos, dur) else {
            return;
        };
        self.emit(PlayerEvent::Finished {
            id,
            listened_ms: pos,
            completed,
            skipped,
        });
    }

    fn handle(&self, msg: &gst::Message) {
        use gst::MessageView;
        match msg.view() {
            MessageView::Eos(..) => {
                self.finish_current(Leave::Ended);
                match self.next_index(true) {
                    Some(i) => self.load(i, true),
                    None => {
                        self.stop();
                        self.emit(PlayerEvent::TrackChanged(self.current()));
                    }
                }
            }
            MessageView::Error(e) => {
                let text = e.error().to_string();
                crate::log::error(&format!("playback error: {text} {:?}", e.debug()));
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
                self.0.errors_in_row.set(0);
                let fired = self.0.gapless_fired.lock().unwrap().take();
                if let Some(idx) = fired {
                    self.finish_current(Leave::Ended);
                    self.0.index.set(Some(idx));
                    self.0.last_pos.set(0);
                    self.after_track_change();
                }
            }
            MessageView::AsyncDone(..) => {
                if let Some(ms) = self.0.pending_seek.take() {
                    self.seek_ms(ms);
                }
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
}

impl ReplayGain {
    fn new(volume: gst::Element) -> Self {
        ReplayGain {
            volume,
            state: Mutex::new((RgMode::Album, RgTags::default())),
        }
    }

    fn apply(&self, mode: RgMode, tags: &RgTags) {
        self.volume.set_property("volume", rg_volume(mode, tags));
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
    fn the_queue() {
        play_next_clear_and_undo();
        removing_and_moving_keep_the_playing_song();
        shuffle_off_keeps_added_songs();
        a_shuffled_list_is_not_shuffled_again();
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
        p.insert(2, 9);
        p.set_shuffle(false);
        assert_eq!(p.queue().0, [1, 8, 9, 2, 3]);
    }

    fn play_next_clear_and_undo() {
        let p = player();
        p.restore(vec![1, 2, 3, 4, 5], 1, 0);
        assert_eq!(p.queue(), (vec![1, 2, 3, 4, 5], Some(1)));
        p.enqueue_next(9);
        assert_eq!(p.queue().0, [1, 2, 9, 3, 4, 5]);
        // Clear keeps what's played and what's playing.
        let gone = p.clear_upcoming();
        assert_eq!(gone, [9, 3, 4, 5]);
        assert_eq!(p.queue(), (vec![1, 2], Some(1)));
        // Undo puts them back after it.
        p.enqueue(&gone);
        assert_eq!(p.queue().0, [1, 2, 9, 3, 4, 5]);
        // Nothing after the last song: nothing to clear.
        p.restore(vec![1, 2], 1, 0);
        assert!(p.clear_upcoming().is_empty());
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
