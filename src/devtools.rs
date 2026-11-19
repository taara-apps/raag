//! Developer tools, only in builds with `--features devtools`:
//! `RAAG_SNAPSHOT=/some/dir raag` renders the window to PNGs at a few
//! moments (library, playing, now playing) and quits, with playback muted;
//! with more variables it runs the benches and the headless tests that
//! scripts/headless-test.sh drives. Normal builds contain none of this.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;

use crate::app::Ctx;
use crate::debug::{TALLY, bench, mark, print_tally, profiling, thread_cpu_ms};

/// `RAAG_PROFILE=1` snapshot runs: frame pacing and where each frame's
/// main-thread time goes, while something animates.
/// Per frame: input events, update (ticks, animations), layout, paint
/// (snapshot + render), as main-thread CPU ms, then the gap since the
/// previous frame.
struct Probe {
    marks: [Option<f64>; 5],
    last_frame: i64,
    frames: Vec<[f64; 5]>,
}

thread_local! {
    static PROBE: RefCell<Option<Probe>> = const { RefCell::new(None) };
}

fn hook_probe(clock: &gtk::gdk::FrameClock) {
    let mark = |i: usize| {
        move |c: &gtk::gdk::FrameClock| {
            PROBE.with(|p| {
                let mut p = p.borrow_mut();
                let Some(p) = p.as_mut() else { return };
                if i == 0 {
                    p.marks = [None; 5];
                }
                p.marks[i] = Some(thread_cpu_ms());
                if i == 4 {
                    // Each phase runs from its mark to the next one that ran.
                    let mut f = [0.0; 5];
                    let mut from = p.marks[0].map(|t| (0, t));
                    for (j, m) in p.marks.iter().enumerate().skip(1) {
                        if let Some(t) = m {
                            if let Some((k, start)) = from {
                                f[k] = t - start;
                            }
                            from = Some((j, *t));
                        }
                    }
                    f[4] = if p.last_frame == 0 {
                        0.0
                    } else {
                        (c.frame_time() - p.last_frame) as f64 / 1000.0
                    };
                    p.last_frame = c.frame_time();
                    p.frames.push(f);
                }
            });
        }
    };
    clock.connect_flush_events(mark(0));
    clock.connect_before_paint(mark(1));
    clock.connect_layout(mark(2));
    clock.connect_paint(mark(3));
    clock.connect_after_paint(mark(4));
}

async fn probe(ctx: &Ctx, label: &str, ms: u64) {
    PROBE.with(|p| {
        p.replace(Some(Probe {
            marks: [None; 5],
            last_frame: 0,
            frames: vec![],
        }))
    });
    let win = ctx.ui().window.clone();
    let id = win.add_tick_callback(|w, _| {
        w.queue_draw();
        glib::ControlFlow::Continue
    });
    glib::timeout_future(std::time::Duration::from_millis(ms)).await;
    id.remove();
    let Some(p) = PROBE.with(|p| p.take()) else {
        return;
    };
    let f = &p.frames;
    if f.is_empty() {
        eprintln!("probe {label}: no frames");
        return;
    }
    let avg = |i: usize| f.iter().map(|x| x[i]).sum::<f64>() / f.len() as f64;
    let max = |i: usize| f.iter().map(|x| x[i]).fold(0.0, f64::max);
    let late = f.iter().skip(1).filter(|x| x[4] > 25.0).count();
    eprintln!(
        "probe {label}: {} frames, gap avg {:.1} max {:.1} ms, {late} late | events {:.1}/{:.1} update {:.1}/{:.1} layout {:.1}/{:.1} paint {:.1}/{:.1} (avg/max ms)",
        f.len(),
        avg(4),
        max(4),
        avg(0),
        max(0),
        avg(1),
        max(1),
        avg(2),
        max(2),
        avg(3),
        max(3)
    );
    for (i, x) in f
        .iter()
        .enumerate()
        .filter(|(_, x)| x[0] + x[1] + x[2] + x[3] > 25.0)
    {
        eprintln!(
            "   slow frame {i}: events {:.1} update {:.1} layout {:.1} paint {:.1} gap {:.1}",
            x[0], x[1], x[2], x[3], x[4]
        );
    }
}

/// `RAAG_GESTURE_TEST=1`: hold still on an album page and report state
/// while an outside script sends touchpad swipes (mutter's remote desktop).
async fn gesture_test(ctx: &Rc<Ctx>) {
    if std::env::var_os("RAAG_GESTURE_TEST").is_none() {
        return;
    }
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_enable_animations(true);
    }
    let ui = ctx.ui();
    ui.close_np();
    ui.window.maximize();
    ui.go_root(ctx, "albums");
    glib::timeout_future_seconds(2).await;
    let key = ctx.lib.borrow().albums.first().map(|a| a.key.clone());
    if let Some(k) = key {
        ui.show_album(ctx, &k);
    }
    glib::timeout_future_seconds(2).await;
    let now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0)
    };
    eprintln!(
        "gesture: ready {:.2} window {}x{}",
        now(),
        ui.window.width(),
        ui.window.height()
    );
    for _ in 0..90 {
        eprintln!(
            "state {:.2}: {} track={:?}",
            now(),
            ui.debug_state(),
            ctx.player.current()
        );
        glib::timeout_future(std::time::Duration::from_millis(250)).await;
    }
}

/// `RAAG_SCROLL_TEST=1`: on each library page, record frames while an
/// outside script scrolls it with two fingers (mutter's remote desktop):
/// how many frames, the longest gap, and the main-thread work per frame.
async fn scroll_test(ctx: &Rc<Ctx>) {
    if std::env::var_os("RAAG_SCROLL_TEST").is_none() {
        return;
    }
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_enable_animations(true);
    }
    let ui = ctx.ui();
    ui.close_np();
    ui.window.maximize();
    if let Some(clock) = ui.window.frame_clock() {
        hook_probe(&clock);
    }
    for page in ["all", "albums", "mixes", "artists", "mix"] {
        open_page(ctx, page);
        glib::timeout_future_seconds(2).await;
        restyle_bench(&ui.window, page).await;
    }
    for page in ["all", "albums", "mixes", "artists", "mix"] {
        open_page(ctx, page);
        glib::timeout_future_seconds(3).await;
        PROBE.with(|p| {
            p.replace(Some(Probe {
                marks: [None; 5],
                last_frame: 0,
                frames: vec![],
            }))
        });
        TALLY.with(|m| m.borrow_mut().clear());
        eprintln!("scroll: ready {page}");
        glib::timeout_future(std::time::Duration::from_millis(4500)).await;
        let frames = PROBE
            .with(|p| p.take())
            .map(|p| p.frames)
            .unwrap_or_default();
        let n = frames.len().max(1) as f64;
        let work: Vec<f64> = frames.iter().map(|f| f[0] + f[1] + f[2] + f[3]).collect();
        let gaps: Vec<f64> = frames.iter().skip(1).map(|f| f[4]).collect();
        let late = gaps.iter().filter(|g| **g > 20.0).count();
        let max_gap = gaps.iter().cloned().fold(0.0, f64::max);
        let mut sorted = work.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let p95 = sorted
            .get((sorted.len() as f64 * 0.95) as usize)
            .copied()
            .unwrap_or(0.0);
        eprintln!(
            "scroll: {page:<8} {} frames, {late} late (>20 ms), longest gap {max_gap:.0} ms | work avg {:.1} ms, p95 {p95:.1} ms",
            frames.len(),
            work.iter().sum::<f64>() / n
        );
        let heavy = work.iter().filter(|w| **w > 16.0).count();
        eprintln!("scroll:   {heavy} frames over 16 ms of CPU");
        print_tally();
        for f in frames
            .iter()
            .filter(|f| f[4] > 30.0 || f[0] + f[1] + f[2] + f[3] > 16.0)
            .take(6)
        {
            eprintln!(
                "scroll:   slow: events {:.1} update {:.1} layout {:.1} paint {:.1} | gap {:.0}",
                f[0], f[1], f[2], f[3], f[4]
            );
        }
    }
    eprintln!("scroll: done");
}

/// A library section, or "mix": the biggest mix ("Not played yet" holds
/// every song never played), timing how long its page takes to build.
fn open_page(ctx: &Rc<Ctx>, page: &str) {
    if page != "mix" {
        return ctx.ui().go_root(ctx, page);
    }
    let big = ctx
        .mixes
        .borrow()
        .iter()
        .max_by_key(|m| m.tracks.len())
        .map(|m| (m.id.clone(), m.name.clone(), m.tracks.len()));
    let Some((id, name, n)) = big else { return };
    let t = std::time::Instant::now();
    ctx.ui().show_mix(ctx, &id);
    eprintln!(
        "scroll: mix “{name}” ({n} songs) built in {:.0} ms",
        t.elapsed().as_secs_f64() * 1000.0
    );
}

/// What a full-window restyle costs on a page: GTK restyles every visible
/// widget when hover or focus changes on the window, which it also does
/// as content scrolls under the pointer. Compared with a plain redraw.
async fn restyle_bench(win: &impl IsA<gtk::Widget>, page: &str) {
    // Widgets GTK restyles (everything not hidden) and those on screen.
    let (mut styled, mut shown) = (0, 0);
    let mut stack = vec![win.upcast_ref::<gtk::Widget>().clone()];
    while let Some(w) = stack.pop() {
        if !w.is_visible() {
            continue;
        }
        styled += 1;
        if w.is_mapped() {
            shown += 1;
        }
        let mut c = w.first_child();
        while let Some(ch) = c {
            c = ch.next_sibling();
            stack.push(ch);
        }
    }
    for toggle in [false, true] {
        let n = Rc::new(std::cell::Cell::new(0u32));
        let n2 = n.clone();
        let t0 = thread_cpu_ms();
        let id = win.add_tick_callback(move |w, _| {
            n2.set(n2.get() + 1);
            if toggle {
                if n2.get().is_multiple_of(2) {
                    w.set_state_flags(gtk::StateFlags::PRELIGHT, false)
                } else {
                    w.unset_state_flags(gtk::StateFlags::PRELIGHT)
                }
            } else {
                w.queue_draw();
            }
            glib::ControlFlow::Continue
        });
        glib::timeout_future(std::time::Duration::from_millis(2000)).await;
        id.remove();
        let cpu = thread_cpu_ms() - t0;
        eprintln!(
            "restyle {page:<8} {styled} widgets styled, {shown} on screen | {}: {:.1} ms CPU per frame",
            if toggle {
                "hover change"
            } else {
                "redraw only "
            },
            cpu / n.get().max(1) as f64
        );
    }
}

/// `RAAG_DOWNLOAD_TEST=<video id>`: download one song without an account
/// (YouTube on, signed out) and list what arrived, then play a YouTube
/// Music song. Point the Music folder and the cache somewhere disposable
/// first (XDG_CONFIG_HOME with a user-dirs.dirs, XDG_CACHE_HOME).
async fn download_test(ctx: &Rc<Ctx>) {
    let Ok(id) = std::env::var("RAAG_DOWNLOAD_TEST") else {
        return;
    };
    ctx.set_pref_bool("offline", false);
    ctx.set_pref_bool("youtube", true);
    // RAAG_DOWNLOAD_ACCOUNT=1: signed in, with the browser's login.
    ctx.set_pref_bool(
        "youtube-account",
        std::env::var_os("RAAG_DOWNLOAD_ACCOUNT").is_some(),
    );
    ctx.apply_online();
    eprintln!(
        "download: signed in with {:?}",
        ctx.youtube_login().map(|b| b.name)
    );
    eprintln!("download: music folder {}", ctx.music_root().display());
    ctx.download("test".into(), vec![id]);
    for _ in 0..90 {
        glib::timeout_future_seconds(1).await;
        if !ctx.downloading() {
            break;
        }
    }
    for f in walkdir::WalkDir::new(ctx.music_root())
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
    {
        eprintln!(
            "download: got {}",
            f.path()
                .strip_prefix(ctx.music_root())
                .unwrap_or(f.path())
                .display()
        );
    }
    // Play a YouTube Music song: it's fetched, then played from disk.
    let Some(ytm) = ctx.ytm() else { return };
    let Ok(found) = ytm.search("karan aujla softly").await else {
        return eprintln!("stream: search failed");
    };
    let ids = ctx
        .online_tracks(&found.songs[..found.songs.len().min(1)])
        .await;
    let t0 = std::time::Instant::now();
    ctx.play_ids(ids, 0, "test");
    for _ in 0..60 {
        glib::timeout_future(std::time::Duration::from_millis(500)).await;
        if ctx.player.position_ms() > 2000 {
            break;
        }
    }
    eprintln!(
        "stream: {:?}, at {} ms, started within {:.1} s",
        ctx.player.state(),
        ctx.player.position_ms(),
        t0.elapsed().as_secs_f64()
    );
}

/// `RAAG_DND_TEST=1`: report where the Up Next and playlist rows are on
/// screen, then the order of both, while an outside script drags rows.
/// `RAAG_GONE_TEST=<file>`: delete that song's file (as if it went while
/// Raag wasn't looking), play the first three songs, and report what the
/// player did and what the library holds.
async fn gone_test(ctx: &Rc<Ctx>) {
    let Some(file) = std::env::var_os("RAAG_GONE_TEST") else {
        return;
    };
    let titles = |ctx: &Rc<Ctx>| -> Vec<String> {
        ctx.lib
            .borrow()
            .visible()
            .filter(|t| !t.is_online())
            .map(|t| t.title.clone())
            .collect()
    };
    eprintln!("gone: library before {:?}", titles(ctx));
    let c = ctx.clone();
    ctx.player.connect(move |ev| match ev {
        crate::player::PlayerEvent::TrackChanged(id) => {
            eprintln!(
                "gone: now {:?}",
                id.and_then(|i| c.lib.borrow().get(i).map(|t| t.title.clone()))
            )
        }
        crate::player::PlayerEvent::Error(e) => eprintln!("gone: error {e}"),
        _ => {}
    });
    let ids: Vec<i64> = ctx
        .lib
        .borrow()
        .visible()
        .filter(|t| !t.is_online())
        .take(3)
        .map(|t| t.id)
        .collect();
    let _ = std::fs::remove_file(&file);
    ctx.play_ids(ids, 0, "test");
    glib::timeout_future_seconds(5).await;
    eprintln!(
        "gone: playing {:?} at {} ms",
        ctx.player.state(),
        ctx.player.position_ms()
    );
    eprintln!("gone: library after {:?}", titles(ctx));
}

/// `RAAG_LYRICS_TEST=1`: run Fix Lyrics for All Songs (online, with
/// YouTube Music) and report where each song's lyrics came from. Only for
/// a scratch music folder: it saves `.lrc` files beside the songs.
async fn lyrics_test(ctx: &Rc<Ctx>) {
    if std::env::var_os("RAAG_LYRICS_TEST").is_none() {
        return;
    }
    ctx.set_pref_bool("offline", false);
    ctx.set_pref_bool("youtube", true);
    ctx.apply_online();
    glib::timeout_future_seconds(2).await;
    eprintln!(
        "lyrics: {} songs need lyrics",
        ctx.songs_needing_lyrics().len()
    );
    ctx.fix_all_lyrics(true);
    for _ in 0..120 {
        glib::timeout_future_seconds(1).await;
        if !ctx.tool_running.get() {
            break;
        }
    }
    let tracks: Vec<crate::library::Track> = ctx
        .lib
        .borrow()
        .visible()
        .filter(|t| !t.is_online())
        .cloned()
        .collect();
    for t in tracks {
        let cached = t.path.to_str().and_then(|p| ctx.db.cached_lyrics(p));
        let l = crate::library::lyrics::Lyrics::load(&t, cached.as_ref().and_then(|c| c.online()));
        let file = if t.path.with_extension("lrc").exists() {
            "saved .lrc"
        } else {
            "no .lrc"
        };
        match l {
            Some(l) => eprintln!(
                "lyrics: {} — {} lines, {} ({file}); first: {:?}",
                t.title,
                l.lines.len(),
                l.source_label(&t),
                l.lines
                    .iter()
                    .find(|x| !x.text.is_empty())
                    .map(|x| x.text.clone())
            ),
            None => eprintln!("lyrics: {} — none ({file})", t.title),
        }
    }
}

async fn dnd_test(ctx: &Rc<Ctx>) {
    if std::env::var_os("RAAG_DND_TEST").is_none() {
        return;
    }
    let ui = ctx.ui();
    ui.window.maximize();
    let ids: Vec<i64> = ctx.lib.borrow().visible().take(8).map(|t| t.id).collect();
    ctx.play_ids(ids.clone(), 0, "Test");
    ui.open_np(Some("queue"));
    glib::timeout_future_seconds(3).await;
    eprintln!("dnd: queue rows {}", rows_of(ctx, "queue-list"));
    for _ in 0..24 {
        eprintln!("dnd: queue order {:?}", ctx.player.queue().0);
        glib::timeout_future(std::time::Duration::from_millis(250)).await;
    }
    ui.close_np();
    let list = ctx.create_playlist("Drag Test", &ids[..6.min(ids.len())]);
    if let Some(id) = list {
        ui.show_playlist(ctx, id, true);
    }
    glib::timeout_future_seconds(3).await;
    eprintln!("dnd: playlist rows {}", rows_of(ctx, "playlist-list"));
    for _ in 0..24 {
        let order = list
            .and_then(|id| ctx.playlist(id))
            .map(|p| ctx.playlist_ids(&p))
            .unwrap_or_default();
        eprintln!("dnd: playlist order {order:?}");
        glib::timeout_future(std::time::Duration::from_millis(250)).await;
    }
}

/// "i:x,y,w,h;…" for the rows of the list with this style class, in
/// surface coordinates.
fn rows_of(ctx: &Ctx, class: &str) -> String {
    let win = ctx.ui().window.clone();
    fn find(w: &gtk::Widget, class: &str) -> Option<gtk::Widget> {
        if w.has_css_class(class) && w.is_mapped() {
            return Some(w.clone());
        }
        let mut c = w.first_child();
        while let Some(x) = c {
            if let Some(f) = find(&x, class) {
                return Some(f);
            }
            c = x.next_sibling();
        }
        None
    }
    let Some(list) = find(win.upcast_ref(), class) else {
        return String::new();
    };
    let (sx, sy) = win.surface_transform();
    let mut out = Vec::new();
    let mut c = list.first_child();
    let mut i = 0;
    while let Some(row) = c {
        if let Some(b) = row.compute_bounds(&win) {
            out.push(format!(
                "{i}:{:.0},{:.0},{:.0},{:.0}",
                b.x() as f64 + sx,
                b.y() as f64 + sy,
                b.width(),
                b.height()
            ));
        }
        i += 1;
        c = row.next_sibling();
    }
    out.join(";")
}

/// Open and close Now Playing a few times with animations on, measuring.
async fn probe_now_playing(ctx: &Rc<Ctx>) {
    if !profiling() {
        return;
    }
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_enable_animations(true);
    }
    if let Some(clock) = ctx.ui().window.frame_clock() {
        hook_probe(&clock);
    }
    let ui = ctx.ui();
    ui.window.set_default_size(1280, 800);
    glib::timeout_future_seconds(2).await;
    probe(ctx, "idle library", 1000).await;
    // Which part of the window costs frame time?
    for root in ["all", "albums", "mixes", "favs"] {
        ui.go_root(ctx, root);
        glib::timeout_future_seconds(1).await;
        probe(ctx, &format!("page {root} (playing)"), 1200).await;
    }
    ui.go_root(ctx, "favs");
    ctx.player.pause();
    glib::timeout_future_seconds(1).await;
    probe(ctx, "page favs (paused)", 1200).await;
    ctx.player.play();
    ui.toggle_sidebar(ctx);
    glib::timeout_future_seconds(1).await;
    probe(ctx, "page favs, no sidebar (playing)", 1200).await;
    ui.toggle_sidebar(ctx);
    ui.go_root(ctx, "all");
    for tab in ["lyrics", "queue", "details"] {
        ui.open_np(Some(tab));
        probe(ctx, &format!("open ({tab})"), 900).await;
        probe(ctx, &format!("open idle ({tab})"), 1000).await;
        ui.close_np();
        probe(ctx, &format!("close ({tab})"), 900).await;
        probe(ctx, "after close", 1000).await;
    }
}

// ---------------------------------------------------------------- bench

/// CPU time (all threads) in clock ticks, memory and threads of a process.
fn proc_stats(pid: u32) -> Option<(u64, u64, u64)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = stat.rsplit_once(')')?.1;
    let f: Vec<&str> = rest.split_whitespace().collect();
    let ticks = f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?;
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let field = |k: &str| {
        status
            .lines()
            .find(|l| l.starts_with(k))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
    };
    Some((ticks, field("VmRSS:"), field("Threads:")))
}

/// Processes Raag started (the YouTube helper, gytmdl).
fn children(pid: u32) -> Vec<(u32, String)> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return vec![];
    };
    dir.flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(|p| {
            let stat = std::fs::read_to_string(format!("/proc/{p}/stat")).ok()?;
            let (head, rest) = stat.rsplit_once(')')?;
            let ppid: u32 = rest.split_whitespace().nth(1)?.parse().ok()?;
            (ppid == pid).then(|| {
                (
                    p,
                    head.split_once('(')
                        .map(|x| x.1.to_string())
                        .unwrap_or_default(),
                )
            })
        })
        .collect()
}

async fn measure(label: &str, secs: u64) {
    PROBE.with(|p| {
        p.replace(Some(Probe {
            marks: [None; 5],
            last_frame: 0,
            frames: vec![],
        }))
    });
    let me = std::process::id();
    let kids = |pid| {
        children(pid)
            .into_iter()
            .filter_map(|(p, _)| proc_stats(p))
            .fold((0, 0), |a, s| (a.0 + s.0, a.1 + s.1))
    };
    let (t0, _, _) = proc_stats(me).unwrap_or_default();
    let (k0, _) = kids(me);
    let w0 = std::time::Instant::now();
    glib::timeout_future_seconds(secs as u32).await;
    let wall = w0.elapsed().as_secs_f64();
    let (t1, rss, threads) = proc_stats(me).unwrap_or_default();
    let (k1, krss) = kids(me);
    let hz = 100.0;
    let cpu = (t1 - t0) as f64 / hz / wall * 100.0;
    let kcpu = k1.saturating_sub(k0) as f64 / hz / wall * 100.0;
    let names: Vec<String> = children(me).into_iter().map(|(_, n)| n).collect();
    let frames = PROBE
        .with(|p| p.take())
        .map(|p| p.frames)
        .unwrap_or_default();
    let work = if frames.is_empty() {
        0.0
    } else {
        frames
            .iter()
            .map(|f| f[0] + f[1] + f[2] + f[3])
            .sum::<f64>()
            / frames.len() as f64
    };
    eprintln!(
        "bench:   frames {:.1}/s, {work:.1} ms main-thread work each",
        frames.len() as f64 / wall
    );
    eprintln!(
        "bench: {label:<28} cpu {cpu:5.1}%  rss {:5.1} MB  threads {threads:3} | helpers {:?} cpu {kcpu:4.1}% rss {:5.1} MB",
        rss as f64 / 1024.0,
        names,
        krss as f64 / 1024.0
    );
}

/// Where resident memory lives: heap, GPU driver mappings, files.
fn smaps(label: &str) {
    let Ok(s) = std::fs::read_to_string("/proc/self/smaps") else {
        return;
    };
    let (mut heap, mut gpu, mut file, mut other) = (0u64, 0u64, 0u64, 0u64);
    let mut kind = 0;
    for l in s.lines() {
        if l.chars().next().is_some_and(|c| c.is_ascii_hexdigit()) && l.contains('-') {
            let name = l.split_whitespace().nth(5).unwrap_or("");
            kind = if name.is_empty() || name == "[heap]" {
                0
            } else if name.contains("/dev/dri")
                || name.contains("drm")
                || name.contains("i915")
                || name.contains("memfd")
            {
                1
            } else if name.starts_with('/') {
                2
            } else {
                3
            };
        } else if let Some(v) = l.strip_prefix("Rss:") {
            let kb: u64 = v
                .split_whitespace()
                .next()
                .and_then(|x| x.parse().ok())
                .unwrap_or(0);
            match kind {
                0 => heap += kb,
                1 => gpu += kb,
                2 => file += kb,
                _ => other += kb,
            }
        }
    }
    eprintln!(
        "bench: memory {label}: heap {} MB, gpu {} MB, files {} MB, other {} MB",
        heap / 1024,
        gpu / 1024,
        file / 1024,
        other / 1024
    );
}

async fn run_bench(ctx: &Rc<Ctx>) {
    let wait = |s: u32| glib::timeout_future_seconds(s);
    let ui = ctx.ui();
    ui.window.set_default_size(1280, 800);
    ui.window.maximize();
    if let Some(clock) = ui.window.frame_clock() {
        hook_probe(&clock);
    }
    wait(4).await;
    measure("idle after startup", 5).await;
    smaps("at startup");
    let ids: Vec<i64> = ctx
        .lib
        .borrow()
        .visible()
        .filter(|t| !t.is_online())
        .take(40)
        .map(|t| t.id)
        .collect();
    ctx.play_ids(ids, 0, "Bench");
    ui.go_root(ctx, "all");
    wait(2).await;
    measure("playing, All", 10).await;
    ctx.player.pause();
    wait(1).await;
    measure("paused, All", 8).await;
    ctx.player.play();
    ui.open_np(Some("lyrics"));
    wait(2).await;
    measure("playing, Now Playing", 10).await;
    ui.close_np();
    for root in ["albums", "artists", "all", "favs", "mixes"] {
        ui.go_root(ctx, root);
        wait(2).await;
    }
    measure("playing, after all pages", 6).await;
    smaps("after pages");
    // The heavy pages free themselves after two minutes out of sight.
    wait(125).await;
    measure("2 min after browsing", 5).await;

    ui.window.set_visible(false);
    wait(1).await;
    measure("playing, window hidden", 10).await;
    ui.window.present();
    wait(1).await;
    eprintln!("bench: done");
    ctx.player.pause();
    ctx.app.quit();
}

pub fn maybe_snapshot(ctx: &Rc<Ctx>) {
    let Ok(dir) = std::env::var("RAAG_SNAPSHOT") else {
        return;
    };
    // First frame on screen.
    if let Some(clock) = ctx.ui().window.frame_clock() {
        let id: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
        let i = id.clone();
        let h = clock.connect_after_paint(move |c| {
            mark("first frame");
            if let Some(h) = i.borrow_mut().take() {
                c.disconnect(h);
            }
        });
        id.replace(Some(h));
    }
    if bench() {
        let ctx = ctx.clone();
        glib::spawn_future_local(async move { run_bench(&ctx).await });
        return;
    }
    // Instant transitions: a window behind others gets very few frames.
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_enable_animations(false);
    }
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        let wait = |s: u32| glib::timeout_future_seconds(s);
        ctx.ui().window.set_default_size(900, 640);
        wait(6).await;
        shot(&ctx, &format!("{dir}/01-start.png")).await;
        ctx.player.set_volume(0.0);
        ctx.shuffle_all();
        ctx.player.set_volume(0.0);
        wait(4).await;
        shot(&ctx, &format!("{dir}/02-playing.png")).await;
        ctx.ui().go_root(&ctx, "all");
        wait(2).await;
        shot(&ctx, &format!("{dir}/03-songs.png")).await;
        ctx.ui().go_root(&ctx, "albums");
        wait(2).await;
        shot(&ctx, &format!("{dir}/04-albums.png")).await;
        ctx.ui().go_root(&ctx, "mixes");
        wait(2).await;
        shot(&ctx, &format!("{dir}/04-mixes.png")).await;
        let artist = ctx.lib.borrow().artists.first().map(|a| a.name.clone());
        if let Some(a) = artist {
            ctx.ui().show_artist(&ctx, &a);
        }
        wait(2).await;
        shot(&ctx, &format!("{dir}/05-artist.png")).await;
        let mix = ctx.mixes.borrow().first().map(|m| m.id.clone());
        if let Some(m) = mix {
            ctx.ui().show_mix(&ctx, &m);
        }
        wait(2).await;
        shot(&ctx, &format!("{dir}/06-mix.png")).await;
        // YouTube Music: search, stream the first song (silent sink).
        if let Some(ytm) = ctx.ytm() {
            ctx.ui().debug_search("karan aujla wavy", true);
            wait(14).await;
            shot(&ctx, &format!("{dir}/06b-yt-search.png")).await;
            if let Ok(res) = ytm.search("karan aujla wavy").await {
                let ids = ctx
                    .online_tracks(&res.songs[..3.min(res.songs.len())])
                    .await;
                ctx.play_ids(ids, 0, "YouTube Music");
            }
            wait(10).await;
            eprintln!(
                "snapshot: stream state={:?} pos={}ms",
                ctx.player.state(),
                ctx.player.position_ms()
            );
            ctx.ui().debug_search("", false);
        }
        ctx.ui().open_np(Some("lyrics"));
        wait(3).await;
        shot(&ctx, &format!("{dir}/07-np-lyrics.png")).await;
        ctx.ui().np.set_tab("queue");
        wait(2).await;
        shot(&ctx, &format!("{dir}/08-np-queue.png")).await;
        ctx.ui().np.set_tab("details");
        let style_before = ctx.progress_style();
        ctx.set_progress_style(crate::app::ProgressStyle::Comet);
        wait(2).await;
        shot(&ctx, &format!("{dir}/09-np-details-comet.png")).await;
        ctx.set_progress_style(crate::app::ProgressStyle::Live);
        ctx.ui().close_np();
        ctx.ui().go_root(&ctx, "artists");
        wait(2).await;
        shot(&ctx, &format!("{dir}/10-artists-live.png")).await;
        // F9 hides the sidebar on a wide window, and brings it back.
        gtk::prelude::ActionGroupExt::activate_action(&ctx.app, "toggle-sidebar", None);
        wait(1).await;
        shot(&ctx, &format!("{dir}/15-f9-hidden.png")).await;
        gtk::prelude::ActionGroupExt::activate_action(&ctx.app, "toggle-sidebar", None);
        wait(1).await;
        // Ctrl+F on an album page: search opens on the top page.
        let album = ctx.lib.borrow().albums.get(3).map(|a| a.key.clone());
        if let Some(a) = album {
            ctx.ui().show_album(&ctx, &a);
            wait(1).await;
        }
        gtk::prelude::ActionGroupExt::activate_action(&ctx.app, "search", None);
        wait(1).await;
        shot(&ctx, &format!("{dir}/17-search-from-page.png")).await;
        gtk::prelude::ActionGroupExt::activate_action(&ctx.app, "search", None);
        wait(1).await;
        ctx.set_progress_style(style_before);
        ctx.ui().window.set_default_size(420, 820);
        ctx.ui().go_root(&ctx, "all");
        wait(3).await;
        shot(&ctx, &format!("{dir}/11-narrow.png")).await;
        // Narrow: the sidebar is a page of its own; its button opens it.
        gtk::prelude::ActionGroupExt::activate_action(&ctx.app, "toggle-sidebar", None);
        wait(1).await;
        shot(&ctx, &format!("{dir}/16-narrow-sidebar.png")).await;
        gtk::prelude::ActionGroupExt::activate_action(&ctx.app, "toggle-sidebar", None);
        wait(1).await;
        ctx.ui().open_np(Some("lyrics"));
        wait(3).await;
        shot(&ctx, &format!("{dir}/12-narrow-np.png")).await;
        // The smallest size Taara apps support.
        ctx.ui().close_np();
        ctx.ui().window.set_default_size(360, 294);
        wait(3).await;
        shot(&ctx, &format!("{dir}/13-smallest.png")).await;
        // Every page must fit GNOME's smallest window (360 px wide).
        {
            let min = |c: &Rc<Ctx>| c.ui().split.measure(gtk::Orientation::Horizontal, -1).0;
            for page in ["all", "mixes", "albums", "artists", "favs"] {
                ctx.ui().go_root(&ctx, page);
                wait(1).await;
                eprintln!("width: {page} needs {} px", min(&ctx));
            }
            let album = ctx.lib.borrow().albums.first().map(|a| a.key.clone());
            if let Some(a) = album {
                ctx.ui().show_album(&ctx, &a);
                wait(1).await;
                eprintln!("width: album page needs {} px", min(&ctx));
            }
            let artist = ctx.lib.borrow().artists.first().map(|a| a.name.clone());
            if let Some(a) = artist {
                ctx.ui().show_artist(&ctx, &a);
                wait(1).await;
                eprintln!("width: artist page needs {} px", min(&ctx));
            }
            let mix = ctx.mixes.borrow().first().map(|m| m.id.clone());
            if let Some(m) = mix {
                ctx.ui().show_mix(&ctx, &m);
                wait(1).await;
                eprintln!("width: mix page needs {} px", min(&ctx));
            }
            ctx.ui().go_root(&ctx, "all");
            wait(1).await;
            let tall = ctx.ui().split.measure(gtk::Orientation::Vertical, 360).0;
            eprintln!("height: the library needs {tall} px (window 294)");
        }
        ctx.ui().open_np(Some("lyrics"));
        wait(3).await;
        shot(&ctx, &format!("{dir}/14-smallest-np.png")).await;
        // An artist page scrolled to the end: the last song must sit above
        // the player bar, not under it.
        let artist = ctx.lib.borrow().artists.first().map(|a| a.name.clone());
        if let Some(a) = artist {
            ctx.ui().show_artist(&ctx, &a);
            wait(2).await;
            let mut stack = vec![ctx.ui().window.clone().upcast::<gtk::Widget>()];
            while let Some(w) = stack.pop() {
                if let Some(sw) = w.downcast_ref::<gtk::ScrolledWindow>()
                    && sw.is_mapped()
                    && sw.child().is_some_and(|c| c.is::<adw::ClampScrollable>())
                {
                    let adj = sw.vadjustment();
                    adj.set_value(adj.upper());
                }
                let mut c = w.first_child();
                while let Some(x) = c {
                    c = x.next_sibling();
                    stack.push(x);
                }
            }
            wait(2).await;
            shot(&ctx, &format!("{dir}/21-artist-end.png")).await;
            wait(2).await;
        }
        // Fuzzy search: misspelt, squashed and half-typed queries.
        for q in [
            "karan aujal",
            "softyl",
            "karanaujla",
            "nirvar panu",
            "billie eilsh",
            "26 kisan",
        ] {
            let query = crate::smart::search::Query::new(q);
            let lib = ctx.lib.borrow();
            let mut hits: Vec<(f32, String)> = lib
                .visible()
                .filter_map(|t| {
                    Some((
                        t.search_score(&query)?,
                        format!("{} · {}", t.title, t.artist_line()),
                    ))
                })
                .collect();
            hits.sort_by(|a, b| b.0.total_cmp(&a.0));
            let top: Vec<&str> = hits.iter().take(3).map(|h| h.1.as_str()).collect();
            eprintln!("fuzzy: {q:?} → {} matches; top {top:?}", hits.len());
        }
        // Lyrics search: rebuild the index (timed), then a few phrases.
        ctx.ui().window.set_default_size(900, 640);
        ctx.lyrics_changed();
        let t0 = std::time::Instant::now();
        ctx.refresh_lyrics_index();
        while ctx.lyrics_index_stats().2 && t0.elapsed().as_secs() < 30 {
            glib::timeout_future(std::time::Duration::from_millis(20)).await;
        }
        let (songs, bytes, _) = ctx.lyrics_index_stats();
        eprintln!(
            "lyrics: index of {songs} songs, {:.1} MB of text, ready in {:.0} ms",
            bytes as f64 / 1e6,
            t0.elapsed().as_secs_f64() * 1000.0
        );
        for q in [
            "hennessy",
            "chill mode",
            "saade taan do",
            "pyar",
            "dil nahi",
            "zindagi",
            "tere naal",
            "billboard",
            "zzqx",
        ] {
            let t = std::time::Instant::now();
            let hits = ctx.search_lyrics(q, 30);
            let top: Vec<String> = hits
                .iter()
                .take(2)
                .map(|h| {
                    format!(
                        "{} · {}",
                        ctx.lib
                            .borrow()
                            .get(h.id)
                            .map(|t| t.title.clone())
                            .unwrap_or_default(),
                        h.line
                    )
                })
                .collect();
            eprintln!(
                "lyrics: {q:?} → {} songs in {:.2} ms; {top:?}",
                hits.len(),
                t.elapsed().as_secs_f64() * 1000.0
            );
        }
        // Real lines in Latin letters, to read through.
        {
            let lib = ctx.lib.borrow();
            let mut shown = 0;
            for t in lib.visible() {
                let Some(l) = crate::library::lyrics::Lyrics::load(t, None) else {
                    continue;
                };
                for line in l
                    .lines
                    .iter()
                    .filter(|l| crate::smart::translit::has_indic(&l.text))
                    .take(2)
                {
                    eprintln!(
                        "translit: {}  →  {}",
                        line.text,
                        crate::smart::translit::line_to_latin(&line.text)
                    );
                    shown += 1;
                }
                if shown >= 16 {
                    break;
                }
            }
        }
        ctx.ui().debug_search("saade taan do", false);
        wait(2).await;
        shot(&ctx, &format!("{dir}/25-lyrics-search.png")).await;
        wait(1).await;
        // Now Playing lyrics with Script set to Both, then Latin, on a song
        // whose lyrics are in Gurmukhi or Devanagari.
        let indic = ctx
            .lib
            .borrow()
            .visible()
            .find(|t| {
                crate::library::lyrics::Lyrics::load(t, None).is_some_and(|l| {
                    l.lines
                        .iter()
                        .filter(|l| crate::smart::translit::has_indic(&l.text))
                        .count()
                        > 5
                })
            })
            .map(|t| t.id);
        if let Some(id) = indic {
            ctx.play_ids(vec![id], 0, "test");
            wait(2).await;
            ctx.player.seek_ms(40_000);
        }
        for (script, file) in [("Both", "26-lyrics-both"), ("Latin", "27-lyrics-latin")] {
            ctx.set_choice(crate::ui::lyrics::SCRIPT.0, script);
            ctx.ui().np.lyrics.restyle(&ctx);
            ctx.ui().open_np(Some("lyrics"));
            wait(3).await;
            shot(&ctx, &format!("{dir}/{file}.png")).await;
            wait(2).await;
        }
        ctx.set_choice(crate::ui::lyrics::SCRIPT.0, "Original");
        ctx.ui().np.lyrics.restyle(&ctx);
        ctx.ui().close_np();
        wait(1).await;
        ctx.ui().debug_search("billie eilsh", false);
        wait(2).await;
        shot(&ctx, &format!("{dir}/24-fuzzy-search.png")).await;
        wait(2).await;
        ctx.ui().debug_search("", false);
        wait(1).await;

        // Preferences pages with choice switches.
        ctx.ui().window.set_default_size(900, 640);
        for (page, file) in [
            ("general", "18-prefs-general"),
            ("lyrics", "19-prefs-lyrics"),
            ("sidebar", "20-prefs-sidebar"),
            ("online", "23-prefs-online"),
        ] {
            let d = crate::ui::window::preferences(&ctx, page);
            adw::prelude::AdwDialogExt::present(&d, Some(&ctx.ui().window));
            wait(2).await;
            shot(&ctx, &format!("{dir}/{file}.png")).await;
            wait(2).await;
            adw::prelude::AdwDialogExt::close(&d);
            wait(1).await;
        }
        // The About window, with the app's icon.
        gtk::prelude::ActionGroupExt::activate_action(&ctx.app, "about", None);
        wait(2).await;
        shot(&ctx, &format!("{dir}/22-about.png")).await;
        wait(2).await;
        // The shortcuts list (data/ui/shortcuts-dialog.blp).
        gtk::prelude::ActionGroupExt::activate_action(&ctx.app, "shortcuts", None);
        wait(2).await;
        shot(&ctx, &format!("{dir}/23-shortcuts.png")).await;
        wait(1).await;
        let mut stack = vec![ctx.ui().window.clone().upcast::<gtk::Widget>()];
        while let Some(w) = stack.pop() {
            if let Some(d) = w.downcast_ref::<adw::AboutDialog>() {
                adw::prelude::AdwDialogExt::close(d);
            }
            if let Some(d) = w.downcast_ref::<adw::ShortcutsDialog>() {
                adw::prelude::AdwDialogExt::close(d);
            }
            let mut c = w.first_child();
            while let Some(x) = c {
                c = x.next_sibling();
                stack.push(x);
            }
        }
        wait(1).await;
        // Your first playlist, then its Add Songs dialog.
        ctx.ui().close_np();
        ctx.ui().window.set_default_size(900, 640);
        let first = ctx.playlists.borrow().first().map(|p| p.id);
        if let Some(id) = first {
            ctx.ui().show_playlist(&ctx, id, false);
            wait(3).await;
            shot(&ctx, &format!("{dir}/15-playlist.png")).await;
            let dialog = crate::ui::pages::add_songs_dialog(&ctx, id, ctx.ui().window.upcast_ref());
            wait(3).await;
            shot(&ctx, &format!("{dir}/16-add-songs.png")).await;
            wait(2).await;
            // Press + on the first song: it joins the playlist and shows a check.
            let before = ctx.playlist(id).map_or(0, |p| p.paths.len());
            let mut stack: Vec<gtk::Widget> = gtk::Window::list_toplevels()
                .into_iter()
                .filter_map(|w| w.downcast::<gtk::Widget>().ok())
                .collect();
            let mut pressed = false;
            while let Some(w) = stack.pop() {
                if !pressed
                    && let Some(b) = w.downcast_ref::<gtk::Button>()
                    && b.tooltip_text().as_deref() == Some("Add to Playlist")
                    && b.is_mapped()
                {
                    b.emit_clicked();
                    pressed = true;
                    eprintln!(
                        "add-songs: pressed +, button now says {:?}, sensitive {}",
                        b.tooltip_text(),
                        b.is_sensitive()
                    );
                }
                let mut c = w.first_child();
                while let Some(x) = c {
                    c = x.next_sibling();
                    stack.push(x);
                }
            }
            let after = ctx.playlist(id).map_or(0, |p| p.paths.len());
            eprintln!("add-songs: playlist had {before} songs, now {after}");
            wait(2).await;
            shot(&ctx, &format!("{dir}/17-added.png")).await;
            wait(2).await;
            if let Some(d) = dialog {
                adw::prelude::AdwDialogExt::close(&d);
            }
            wait(1).await;
        }
        wait(2).await;
        scroll_test(&ctx).await;
        gesture_test(&ctx).await;
        dnd_test(&ctx).await;
        download_test(&ctx).await;
        gone_test(&ctx).await;
        lyrics_test(&ctx).await;
        probe_now_playing(&ctx).await;
        print_tally();
        ctx.player.pause();
        ctx.app.quit();
    });
}

/// Capture right after a frame is painted, while the render tree is fresh
/// (the backdrop invalidates it every frame).
/// Save the window as a PNG at the next repaint, and wait until it's saved,
/// so the tour's next step doesn't land in the picture.
async fn shot(ctx: &Ctx, path: &str) {
    let win = ctx.ui().window.clone();
    let Some(clock) = win.frame_clock() else {
        return;
    };
    let (tx, rx) = async_channel::bounded::<()>(1);
    let path = path.to_string();
    let handler: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
    let h = handler.clone();
    let id = clock.connect_after_paint(move |clock| {
        let (w, h2) = (win.width() as f64, win.height() as f64);
        let paintable = gtk::WidgetPaintable::new(Some(&win));
        let snap = gtk::Snapshot::new();
        paintable.snapshot(&snap, w, h2);
        if let (Some(node), Some(renderer)) = (snap.to_node(), win.renderer()) {
            let tex = renderer.render_texture(&node, None);
            if let Err(e) = tex.save_to_png(&path) {
                eprintln!("raag: snapshot failed: {e}");
            }
        } else {
            eprintln!("raag: nothing to snapshot for {path}");
        }
        if let Some(id) = h.borrow_mut().take() {
            clock.disconnect(id);
        }
        let _ = tx.try_send(());
    });
    handler.replace(Some(id));
    ctx.ui().window.queue_draw();
    let timeout = glib::timeout_future(std::time::Duration::from_secs(3));
    first_of(rx.recv(), timeout).await;
}

/// Whichever finishes first: the shot being saved, or the timeout.
async fn first_of(
    saved: impl std::future::Future<Output = Result<(), async_channel::RecvError>>,
    timeout: impl std::future::Future<Output = ()>,
) {
    let saved = std::pin::pin!(saved);
    let timeout = std::pin::pin!(timeout);
    let mut saved = Some(saved);
    let mut timeout = Some(timeout);
    std::future::poll_fn(move |cx| {
        if let Some(f) = saved.as_mut()
            && f.as_mut().poll(cx).is_ready()
        {
            return std::task::Poll::Ready(());
        }
        if let Some(f) = timeout.as_mut()
            && f.as_mut().poll(cx).is_ready()
        {
            return std::task::Poll::Ready(());
        }
        std::task::Poll::Pending
    })
    .await
}
