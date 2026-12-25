//! Developer tools, only in builds with `--features devtools`:
//! `RAAG_SNAPSHOT=/some/dir raag` renders the window to PNGs at a few
//! moments (library, playing, now playing) and quits, with playback muted;
//! with more variables it runs the benches and the headless tests that
//! scripts/headless-test.sh drives. Normal builds contain none of this.

mod showcase;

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

/// `RAAG_DOWNLOAD_TEST=<song id>` (with `RAAG_ADDON=<add-on>`): download one
/// song without an account and list what arrived, then play one. Point the Music folder and the cache somewhere disposable
/// first (XDG_CONFIG_HOME with a user-dirs.dirs, XDG_CACHE_HOME).
async fn download_test(ctx: &Rc<Ctx>) {
    let Ok(id) = std::env::var("RAAG_DOWNLOAD_TEST") else {
        return;
    };
    ctx.set_pref_bool("offline", false);
    use_addon(ctx);
    // RAAG_DOWNLOAD_ACCOUNT=1: signed in.
    ctx.set_pref_bool(
        "addon-account",
        std::env::var_os("RAAG_DOWNLOAD_ACCOUNT").is_some(),
    );
    ctx.apply_online();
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
    // Play a song: it's fetched, then played from disk.
    let Some(source) = ctx.source() else { return };
    let Ok(found) = source.search("song").await else {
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
    let Ok(dir) = std::env::var("RAAG_SNAPSHOT") else {
        return;
    };
    let wait = |s| glib::timeout_future_seconds(s);
    ctx.ui().debug_search("tone", true);
    wait(4).await;
    shot(ctx, &format!("{dir}/addon-search.png")).await;
    ctx.ui().show_online_album(ctx, "sine-language");
    wait(2).await;
    shot(ctx, &format!("{dir}/addon-album.png")).await;
    let d = crate::ui::window::preferences(ctx, "online");
    adw::prelude::AdwDialogExt::present(&d, Some(&ctx.ui().window));
    wait(3).await;
    shot(ctx, &format!("{dir}/addon-preferences.png")).await;
    adw::prelude::AdwDialogExt::close(&d);
    // Offline means none of it, at once.
    ctx.set_pref_bool("offline", true);
    ctx.apply_online();
    wait(1).await;
    eprintln!("offline: add-on running {}", ctx.source().is_some());
    shot(ctx, &format!("{dir}/addon-offline.png")).await;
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
/// the add-on `RAAG_ADDON`) and report where each song's lyrics came from. Only for
/// a scratch music folder: it saves `.lrc` files beside the songs.
async fn lyrics_test(ctx: &Rc<Ctx>) {
    if std::env::var_os("RAAG_LYRICS_TEST").is_none() {
        return;
    }
    ctx.set_pref_bool("offline", false);
    use_addon(ctx);
    ctx.apply_online();
    glib::timeout_future_seconds(2).await;
    eprintln!(
        "lyrics: {} songs need lyrics",
        ctx.songs_needing_lyrics().await.len()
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

/// Turn on the add-on `RAAG_ADDON` names.
/// `RAAG_ADDON_FILE=<file>` (with RAAG_SNAPSHOT): install that add-on the way
/// a person does, look for updates, remove it and take that back.
async fn addon_file_test(ctx: &Rc<Ctx>, dir: &str) {
    fn button(w: &gtk::Widget, label: &str) -> Option<gtk::Button> {
        if let Some(b) = w.downcast_ref::<gtk::Button>()
            && b.label().as_deref() == Some(label)
            && b.is_mapped()
        {
            return Some(b.clone());
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            if let Some(b) = button(&c, label) {
                return Some(b);
            }
            child = c.next_sibling();
        }
        None
    }
    let wait = |s| glib::timeout_future_seconds(s);
    let press = |label: &str| {
        let found = button(ctx.ui().window.upcast_ref(), label);
        eprintln!("addon-file: press {label}: {}", found.is_some());
        if let Some(b) = found {
            b.emit_clicked();
        }
    };
    let state = |when: &str| {
        let all = crate::online::addon::installed();
        let names: Vec<&str> = all.iter().map(|a| a.name.as_str()).collect();
        eprintln!(
            "addon-file: {when}: installed {names:?}, on {:?}, running {}, offline {}",
            ctx.prefs.string("addon"),
            ctx.source().is_some(),
            ctx.offline()
        );
    };
    let d = crate::ui::window::preferences(ctx, "online");
    adw::prelude::AdwDialogExt::present(&d, Some(&ctx.ui().window));
    wait(2).await;
    state("before");
    shot(ctx, &format!("{dir}/file-1-none.png")).await;
    press("Install From File…");
    wait(3).await;
    shot(ctx, &format!("{dir}/file-2-ask.png")).await;
    press("Install and Turn On");
    wait(4).await;
    state("installed");
    shot(ctx, &format!("{dir}/file-3-installed.png")).await;
    if let Some(b) = button(ctx.ui().window.upcast_ref(), "Remove") {
        b.grab_focus();
    }
    press("Check for Updates");
    wait(8).await;
    shot(ctx, &format!("{dir}/file-4-checked.png")).await;
    if button(ctx.ui().window.upcast_ref(), "Update").is_some() {
        press("Update");
        wait(20).await;
        state("updated");
        shot(ctx, &format!("{dir}/file-5-updated.png")).await;
        press("Go Back");
        wait(5).await;
        shot(ctx, &format!("{dir}/file-6-back.png")).await;
    }
    press("Remove");
    wait(1).await;
    state("removed");
    shot(ctx, &format!("{dir}/file-7-removed.png")).await;
    press("Undo");
    wait(2).await;
    state("undone");
}

fn use_addon(ctx: &Ctx) {
    let id = std::env::var("RAAG_ADDON").unwrap_or_default();
    ctx.prefs.set_string("addon", &id);
}

/// Processes Raag started (an add-on).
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
    // Scrolling at a steady, brisk 3,000 px a second (a quick flick),
    // back and forth: Home's shelves, the Albums grid, the Songs list.
    for root in ["home", "albums", "all"] {
        ui.go_root(ctx, root);
        wait(3).await;
        let sw = match root {
            "home" => Some(ui.home.root.clone()),
            "albums" => ui.albums_scroller(),
            _ => ui.songs_scroller(),
        };
        let Some(sw) = sw else { continue };
        let start = std::time::Instant::now();
        let tick = sw.add_tick_callback(move |sw, _| {
            let adj = sw.vadjustment();
            let span = (adj.upper() - adj.page_size()).max(1.0);
            let travelled = start.elapsed().as_secs_f64() * 3000.0;
            // There and back, as far as it goes.
            let at = travelled % (2.0 * span);
            adj.set_value(if at > span { 2.0 * span - at } else { at });
            glib::ControlFlow::Continue
        });
        measure(&format!("scrolling {root}"), 6).await;
        tick.remove();
    }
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

/// `RAAG_MAKE_LIBRARY=<folder>,<songs>`: write a generated library of that
/// many small, real, tagged songs (artists of two ten-song albums), then
/// exit. For testing scans and big libraries.
pub fn maybe_make_library() {
    let Ok(spec) = std::env::var("RAAG_MAKE_LIBRARY") else {
        return;
    };
    let (dir, n) = spec.split_once(',').unwrap_or((&spec, "50000"));
    let dir = std::path::PathBuf::from(dir);
    let n: usize = n.trim().parse().unwrap_or(50_000);
    let start = std::time::Instant::now();
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
    let done = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for w in 0..workers {
            let (dir, done) = (&dir, &done);
            s.spawn(move || {
                for i in (w..n).step_by(workers) {
                    let (artist, album, track) = (i / 20, (i / 10) % 2, i % 10);
                    // Names at least two letters apart, so they aren't
                    // taken for misspellings of each other.
                    let w: String = (0..5)
                        .map(|k| (b'a' + ((artist / 26usize.pow(k)) % 26) as u8) as char)
                        .collect();
                    let name = format!("{w} {w}");
                    let album_name = format!("Album {artist:04}-{}", album + 1);
                    let path = dir
                        .join(&name)
                        .join(&album_name)
                        .join(format!("{:02} Song {i:05}.wav", track + 1));
                    if path.exists() {
                        continue;
                    }
                    if let Err(e) = crate::library::scanner::make_song(
                        &path,
                        &format!("Song {i:05}"),
                        &name,
                        &album_name,
                        track as u32 + 1,
                    ) {
                        eprintln!("raag: couldn't make {}: {e}", path.display());
                    }
                    let d = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    if d % 5000 == 0 {
                        eprintln!("raag: made {d} of {n} songs");
                    }
                }
            });
        }
    });
    eprintln!(
        "raag: library of {n} songs in {} ({:.1} s)",
        dir.display(),
        start.elapsed().as_secs_f64()
    );
    std::process::exit(0);
}

/// `RAAG_MUSIC_DIR`: test runs use this music folder instead of the
/// chosen ones.
pub fn music_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("RAAG_MUSIC_DIR").map(std::path::PathBuf::from)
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
    if let Some(dir) = std::env::var_os("RAAG_FILM") {
        let ctx = ctx.clone();
        glib::spawn_future_local(async move { film(&ctx, &std::path::PathBuf::from(dir)).await });
        return;
    }
    if let Some(out) = std::env::var_os("RAAG_STORE_SHOTS") {
        let ctx = ctx.clone();
        glib::spawn_future_local(
            async move { store_shots(&ctx, &std::path::PathBuf::from(out)).await },
        );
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
        if std::env::var_os("RAAG_ADDON_FILE").is_some() {
            addon_file_test(&ctx, &dir).await;
            return ctx.ui().window.application().unwrap().quit();
        }
        if std::env::var_os("RAAG_DOWNLOAD_TEST").is_some() {
            download_test(&ctx).await;
            return ctx.ui().window.application().unwrap().quit();
        }
        // RAAG_PIECES=1 (or Dark): only the small parts, quickly.
        if let Ok(style) = std::env::var("RAAG_PIECES") {
            if style.ends_with("Dark") {
                ctx.set_choice("style", "Dark");
                crate::ui::apply_style(&ctx);
            }
            if style.ends_with("Album") {
                ctx.set_album_colours(true);
            }
            if let Some(spec) = style.strip_prefix("Showcase:") {
                showcase::run(&ctx, &dir, spec).await;
            } else if style.starts_with("Perf") {
                let ids = ctx.lib.borrow().visible().map(|t| t.id).collect::<Vec<_>>();
                ctx.play_ids(ids, 0, "All Songs");
                perf_test(&ctx).await;
            } else if style.starts_with("Widths") {
                widths(&ctx).await;
            } else if style.starts_with("Updates") {
                showcase::updates_fit(&ctx, &dir).await;
            } else if style.starts_with("Space") {
                spacing(&ctx, &dir).await;
            } else if let Some(theme) = style.strip_prefix("Icons:") {
                // "Use System Icons" with this icon theme.
                if let Some(s) = gtk::Settings::default() {
                    crate::apply_icon_theme(&s, true);
                    s.set_gtk_icon_theme_name(Some(theme));
                }
                ctx.ui().go_root(&ctx, "all");
                wait(2).await;
                shot(&ctx, &format!("{dir}/i-songs.png")).await;
                let key = ctx.lib.borrow().albums[0].key.clone();
                ctx.ui().show_album(&ctx, &key);
                wait(2).await;
                shot(&ctx, &format!("{dir}/i-album.png")).await;
            } else {
                pieces(&ctx, &dir).await;
            }
            ctx.app.quit();
            return;
        }
        shot(&ctx, &format!("{dir}/01-start.png")).await;
        // A wide window: Home uses all of it.
        ctx.ui().window.set_default_size(1480, 920);
        wait(2).await;
        shot(&ctx, &format!("{dir}/01g-home-wide.png")).await;
        ctx.ui().window.set_default_size(900, 640);
        wait(2).await;
        // Right Now moves on by itself (it holds still with animations off).
        if let Some(s) = gtk::Settings::default() {
            s.set_gtk_enable_animations(true);
        }
        wait(9).await;
        shot(&ctx, &format!("{dir}/01a-banner-next.png")).await;
        if let Some(s) = gtk::Settings::default() {
            s.set_gtk_enable_animations(false);
        }
        // Halfway through a slide (animations on for a moment).
        if let Some(car) = ctx.ui().home.banner()
            && car.n_pages() > 1
        {
            if let Some(s) = gtk::Settings::default() {
                s.set_gtk_enable_animations(true);
            }
            let next = (car.position().round() as u32 + 1) % car.n_pages();
            car.scroll_to(&car.nth_page(next), true);
            glib::timeout_future(std::time::Duration::from_millis(60)).await;
            shot(&ctx, &format!("{dir}/01c-banner-sliding.png")).await;
            glib::timeout_future(std::time::Duration::from_millis(60)).await;
            shot(&ctx, &format!("{dir}/01d-banner-sliding.png")).await;
            glib::timeout_future(std::time::Duration::from_millis(600)).await;
            if let Some(s) = gtk::Settings::default() {
                s.set_gtk_enable_animations(false);
            }
        }
        // Album Colours: each Right Now card in its own cover's colour.
        ctx.set_album_colours(true);
        wait(2).await;
        shot(&ctx, &format!("{dir}/01e-banner-album-colours.png")).await;
        if let Some(car) = ctx.ui().home.banner()
            && car.n_pages() > 1
        {
            car.scroll_to(&car.nth_page(1), false);
        }
        wait(1).await;
        shot(&ctx, &format!("{dir}/01f-banner-album-colours.png")).await;
        ctx.set_album_colours(false);
        // Further down Home: the line for today and the shelves.
        {
            let adj = ctx.ui().home.root.vadjustment();
            adj.set_value(adj.page_size() * 0.8);
        }
        wait(1).await;
        shot(&ctx, &format!("{dir}/01b-home-shelves.png")).await;
        ctx.ui().home.root.vadjustment().set_value(0.0);
        ctx.player.set_volume(0.0);
        ctx.shuffle_all();
        ctx.player.set_volume(0.0);
        wait(4).await;
        shot(&ctx, &format!("{dir}/02-playing.png")).await;
        audit_controls(&ctx, "home");
        ctx.ui().go_root(&ctx, "all");
        wait(2).await;
        shot(&ctx, &format!("{dir}/03-songs.png")).await;
        audit_controls(&ctx, "songs");
        // Shift+F10 on a focused song opens its menu (a popover: logged,
        // not shot).
        {
            fn find(w: &gtk::Widget) -> Option<gtk::Widget> {
                if w.is::<gtk::ColumnView>() && w.is_mapped() {
                    return Some(w.clone());
                }
                let mut c = w.first_child();
                while let Some(x) = c {
                    if let Some(f) = find(&x) {
                        return Some(f);
                    }
                    c = x.next_sibling();
                }
                None
            }
            let window = ctx.ui().window.clone();
            if let Some(cv) = find(window.upcast_ref()) {
                cv.grab_focus();
                wait(1).await;
                let opened = crate::ui::menus::open_for_focus(window.upcast_ref());
                crate::log::info(&format!("tour: keyboard song menu opened: {opened}"));
                wait(1).await;
                gtk::prelude::WidgetExt::activate_action(&cv, "menu.close", None).ok();
            }
        }
        ctx.ui().sort_songs("artist", true);
        wait(2).await;
        shot(&ctx, &format!("{dir}/03b-songs-by-artist.png")).await;
        ctx.ui().sort_songs("", false);
        // SelectionMode: three songs chosen, then two albums.
        ctx.ui().debug_choose(&ctx.app, &[1, 2, 4]);
        wait(1).await;
        shot(&ctx, &format!("{dir}/03c-songs-selecting.png")).await;
        audit_controls(&ctx, "selecting");
        // The PlaylistPicker for those three (in a dialog: popovers are
        // surfaces of their own, which window shots don't catch).
        let ids = ctx.ui().chosen_songs();
        if let Some(w) = crate::ui::menus::picker_for(&ids) {
            w.set_margin_top(12);
            w.set_margin_bottom(12);
            w.set_margin_start(12);
            w.set_margin_end(12);
            let d = adw::Dialog::builder().child(&w).build();
            adw::prelude::AdwDialogExt::present(&d, Some(&ctx.ui().window));
            wait(1).await;
            shot(&ctx, &format!("{dir}/03d-playlist-picker.png")).await;
            adw::prelude::AdwDialogExt::close(&d);
        }
        // New Playlist (a FormDialog), closed without making one.
        gtk::prelude::ActionGroupExt::activate_action(
            &ctx.ui().window.application().unwrap(),
            "playlist-new",
            Some(&(-1i64).to_variant()),
        );
        wait(1).await;
        shot(&ctx, &format!("{dir}/03h-new-playlist.png")).await;
        if let Some(d) = adw::prelude::AdwApplicationWindowExt::visible_dialog(&ctx.ui().window) {
            adw::prelude::AdwDialogExt::close(&d);
        }
        wait(1).await;
        // Music dragged over the window.
        crate::ui::drop::debug_show(true);
        wait(1).await;
        shot(&ctx, &format!("{dir}/03g-drop-music.png")).await;
        crate::ui::drop::debug_show(false);
        // The TagEditor for those three (fields they differ on say Mixed),
        // then for one.
        for (name, ids) in [
            ("03e-edit-details-mixed", ids.clone()),
            ("03f-edit-details", ids[..1].to_vec()),
        ] {
            crate::ui::tageditor::open(&ctx, &ids);
            wait(2).await;
            shot(&ctx, &format!("{dir}/{name}.png")).await;
            if let Some(d) = adw::prelude::AdwApplicationWindowExt::visible_dialog(&ctx.ui().window)
            {
                adw::prelude::AdwDialogExt::close(&d);
            }
            wait(1).await;
        }
        ctx.ui().exit_selection(&ctx.app);
        ctx.ui().go_root(&ctx, "albums");
        wait(2).await;
        shot(&ctx, &format!("{dir}/04-albums.png")).await;
        audit_controls(&ctx, "albums");
        ctx.ui().debug_choose(&ctx.app, &[0, 3]);
        wait(1).await;
        shot(&ctx, &format!("{dir}/04e-albums-selecting.png")).await;
        ctx.ui().exit_selection(&ctx.app);
        ctx.ui().go_root(&ctx, "mixes");
        wait(2).await;
        shot(&ctx, &format!("{dir}/04-mixes.png")).await;
        // Back to Home: a new visit, planned fresh.
        ctx.ui().go_root(&ctx, "home");
        wait(3).await;
        shot(&ctx, &format!("{dir}/04b-home-again.png")).await;
        // Today's line, played from where it's sung: it lights up.
        if let Some((id, ms)) = ctx.ui().home.line_at() {
            ctx.play_from(id, ms, "Home");
            ctx.player.set_volume(0.0);
            wait(3).await;
            shot(&ctx, &format!("{dir}/04c-home-line-playing.png")).await;
            let adj = ctx.ui().home.root.vadjustment();
            adj.set_value(adj.page_size() * 0.9);
            wait(1).await;
            shot(&ctx, &format!("{dir}/04d-home-following.png")).await;
            adj.set_value(0.0);
        }
        let artist = ctx.lib.borrow().artists.first().map(|a| a.name.clone());
        if let Some(a) = artist {
            ctx.ui().show_artist(&ctx, &a);
        }
        wait(2).await;
        shot(&ctx, &format!("{dir}/05-artist.png")).await;
        audit_controls(&ctx, "artist");
        let mix = ctx.mixes.borrow().first().map(|m| m.id.clone());
        if let Some(m) = mix {
            ctx.ui().show_mix(&ctx, &m);
        }
        wait(2).await;
        shot(&ctx, &format!("{dir}/06-mix.png")).await;
        // The add-on: search, stream the first song (silent sink).
        if let Some(source) = ctx.source() {
            ctx.ui().debug_search("song", true);
            wait(14).await;
            shot(&ctx, &format!("{dir}/06b-yt-search.png")).await;
            if let Ok(res) = source.search("song").await {
                let ids = ctx
                    .online_tracks(&res.songs[..3.min(res.songs.len())])
                    .await;
                ctx.play_ids(ids, 0, "Test");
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
        audit_controls(&ctx, "np-lyrics");
        // A few songs of your own, so all three parts show.
        let yours: Vec<i64> = ctx.lib.borrow().visible().take(5).map(|t| t.id).collect();
        ctx.player.enqueue(&yours);
        ctx.ui().np.set_tab("queue");
        wait(2).await;
        shot(&ctx, &format!("{dir}/08-np-queue.png")).await;
        audit_controls(&ctx, "np-queue");
        // Holding the 2nd row two slots down: it lifts, a line shows where
        // it would land.
        ctx.ui().np.reorder.hold(1, 2);
        glib::timeout_future(std::time::Duration::from_millis(400)).await;
        shot(&ctx, &format!("{dir}/08b-np-queue-drag.png")).await;
        ctx.ui().np.reorder.release();
        wait(1).await;
        shot(&ctx, &format!("{dir}/08c-np-queue-dropped.png")).await;
        ctx.ui().np.set_queue_tab("related");
        wait(1).await;
        shot(&ctx, &format!("{dir}/08d-np-related.png")).await;
        ctx.ui().np.set_queue_tab("random");
        wait(1).await;
        shot(&ctx, &format!("{dir}/08e-np-random.png")).await;
        ctx.ui().np.set_queue_tab("queue");
        ctx.ui().np.set_tab("details");
        let style_before = ctx.progress_style();
        ctx.set_progress_style(crate::app::ProgressStyle::Comet);
        wait(2).await;
        shot(&ctx, &format!("{dir}/09-np-details-comet.png")).await;
        audit_controls(&ctx, "np-details");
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
        // The sidebar slides (animations on just for this): mid-close, then
        // mid-open.
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_enable_animations(true);
            for name in ["15b-sidebar-closing", "15c-sidebar-opening"] {
                gtk::prelude::ActionGroupExt::activate_action(&ctx.app, "toggle-sidebar", None);
                glib::timeout_future(std::time::Duration::from_millis(90)).await;
                shot(&ctx, &format!("{dir}/{name}.png")).await;
                wait(1).await;
            }
            settings.set_gtk_enable_animations(false);
        }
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
        audit_controls(&ctx, "narrow");
        ctx.ui().go_root(&ctx, "home");
        wait(3).await;
        shot(&ctx, &format!("{dir}/11b-narrow-home.png")).await;
        // Narrow: the sidebar is a page of its own; its button opens it.
        gtk::prelude::ActionGroupExt::activate_action(&ctx.app, "toggle-sidebar", None);
        wait(1).await;
        shot(&ctx, &format!("{dir}/16-narrow-sidebar.png")).await;
        gtk::prelude::ActionGroupExt::activate_action(&ctx.app, "toggle-sidebar", None);
        for (place, file) in [
            (crate::ui::orbit::Place::Library, "16b-phone-library"),
            (crate::ui::orbit::Place::Playlists, "16c-phone-playlists"),
        ] {
            ctx.ui().orbit_to(&ctx, place);
            wait(1).await;
            shot(&ctx, &format!("{dir}/{file}.png")).await;
        }
        gtk::prelude::ActionGroupExt::activate_action(&ctx.app, "toggle-sidebar", None);
        wait(1).await;
        for (tab, file) in [
            (None, "12-narrow-np"),
            (Some("lyrics"), "12b-narrow-np-lyrics"),
            (Some("queue"), "12c-narrow-np-queue"),
        ] {
            ctx.ui().open_np(tab);
            wait(3).await;
            shot(&ctx, &format!("{dir}/{file}.png")).await;
        }
        ctx.ui().close_np();
        // 600 to 899 px: the sidebar slides over the page.
        ctx.ui().window.set_default_size(760, 720);
        wait(2).await;
        ctx.ui().go_root(&ctx, "all");
        wait(2).await;
        shot(&ctx, &format!("{dir}/12d-medium.png")).await;
        gtk::prelude::ActionGroupExt::activate_action(&ctx.app, "toggle-sidebar", None);
        wait(2).await;
        shot(&ctx, &format!("{dir}/12e-medium-sidebar.png")).await;
        gtk::prelude::ActionGroupExt::activate_action(&ctx.app, "toggle-sidebar", None);
        // The smallest size Taara apps support.
        ctx.ui().close_np();
        ctx.ui().window.set_default_size(360, 294);
        wait(3).await;
        shot(&ctx, &format!("{dir}/13-smallest.png")).await;
        // Every page must fit GNOME's smallest window (360 px wide).
        {
            let min = |c: &Rc<Ctx>| c.ui().split.measure(gtk::Orientation::Horizontal, -1).0;
            for page in ["home", "all", "mixes", "albums", "artists", "favs"] {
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
            ("library", "23b-prefs-library"),
            ("log", "23c-prefs-log"),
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
        shell_search_test(&ctx).await;
        perf_test(&ctx).await;
        scroll_test(&ctx).await;
        gesture_test(&ctx).await;
        dnd_test(&ctx).await;
        seek_test(&ctx).await;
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
/// Menus, the banner, toasts, empty pages: what the tour walks past.
/// Where each part of a page starts and ends, for checking spacing.
fn bounds(root: &gtk::Widget, page: &str) {
    let mut todo: Vec<gtk::Widget> = vec![root.clone()];
    while let Some(w) = todo.pop() {
        if !w.is_mapped() {
            continue;
        }
        let words = w
            .downcast_ref::<gtk::Label>()
            .map(|l| l.text().chars().take(24).collect::<String>());
        let kind = w.type_().name();
        let worth = words.as_deref().is_some_and(|t| !t.is_empty())
            || w.is::<gtk::Button>()
            || w.is::<gtk::Image>()
            || w.is::<gtk::Switch>()
            || w.is::<gtk::ListBoxRow>()
            || w.is::<adw::HeaderBar>()
            || w.is::<adw::ToggleGroup>();
        if worth && let Some(b) = w.compute_bounds(root) {
            eprintln!(
                "at {page}: {kind} x {:.0}-{:.0} y {:.0}-{:.0} {}",
                b.x(),
                b.x() + b.width(),
                b.y(),
                b.y() + b.height(),
                words.unwrap_or_default()
            );
        }
        let mut c = w.last_child();
        while let Some(x) = c {
            c = x.prev_sibling();
            todo.push(x);
        }
    }
}

/// RAAG_PIECES=Space (or SpaceDark, SpaceAlbum): every page and every Preferences page, with numbers.
async fn spacing(ctx: &Rc<Ctx>, dir: &str) {
    let wait = |ms: u64| glib::timeout_future(std::time::Duration::from_millis(ms));
    let ids: Vec<i64> = ctx.lib.borrow().visible().take(12).map(|t| t.id).collect();
    ctx.play_ids(ids.clone(), 0, "All Songs");
    ctx.player.enqueue(&ids[6..9]);
    // Something of each kind for Preferences → Log.
    ctx.ui().toast("Added “Chaand Aaya” to the queue");
    for _ in 0..3 {
        crate::log::warn("lyrics lookup failed: no connection");
    }
    crate::log::warn(
        "cannot read /home/me/Music/Sitara Collective/Rooftop Ragas/04 Monsoon.m4a: \
         the file ends before its tags do, so it was left out of the library",
    );
    crate::log::info("listened to 5 songs");
    for (w, h, size) in [(1000, 720, "w"), (420, 820, "n")] {
        ctx.ui().window.set_default_size(w, h);
        wait(1500).await;
        for page in ["general", "library", "lyrics", "sidebar", "online", "log"] {
            let d = crate::ui::window::preferences(ctx, page);
            adw::prelude::AdwDialogExt::present(&d, Some(&ctx.ui().window));
            wait(1000).await;
            bounds(d.upcast_ref(), &format!("{size}-prefs-{page}"));
            shot(ctx, &format!("{dir}/{size}-prefs-{page}.png")).await;
            // A long message in the log, opened.
            if page == "log" {
                let mut todo = vec![d.clone().upcast::<gtk::Widget>()];
                while let Some(w) = todo.pop() {
                    if w.has_css_class("activatable")
                        && w.ancestor(gtk::ListBox::static_type())
                            .is_some_and(|l| l.has_css_class("timeline"))
                    {
                        w.activate();
                    }
                    let mut c = w.first_child();
                    while let Some(x) = c {
                        c = x.next_sibling();
                        todo.push(x);
                    }
                }
                wait(1200).await;
                shot(ctx, &format!("{dir}/{size}-prefs-log-open.png")).await;
            }
            adw::prelude::AdwDialogExt::force_close(&d);
            wait(500).await;
        }
        for page in ["home", "mixes", "all", "albums", "artists", "favs"] {
            ctx.ui().go_root(ctx, page);
            wait(1500).await;
            bounds(ctx.ui().window.upcast_ref(), &format!("{size}-{page}"));
            shot(ctx, &format!("{dir}/{size}-{page}.png")).await;
        }
        let key = ctx.lib.borrow().albums[0].key.clone();
        ctx.ui().show_album(ctx, &key);
        wait(1500).await;
        bounds(ctx.ui().window.upcast_ref(), &format!("{size}-album"));
        shot(ctx, &format!("{dir}/{size}-album.png")).await;
        ctx.ui().go_root(ctx, "all");
        for tab in ["lyrics", "queue", "details"] {
            ctx.ui().open_np(Some(tab));
            wait(1200).await;
            bounds(ctx.ui().window.upcast_ref(), &format!("{size}-np-{tab}"));
            shot(ctx, &format!("{dir}/{size}-np-{tab}.png")).await;
        }
        ctx.ui().close_np();
        wait(800).await;
    }
}

async fn pieces(ctx: &Rc<Ctx>, dir: &str) {
    let wait = |ms: u64| glib::timeout_future(std::time::Duration::from_millis(ms));
    let ids: Vec<i64> = ctx.lib.borrow().visible().take(12).map(|t| t.id).collect();
    ctx.play_ids(ids.clone(), 0, "All Songs");
    ctx.player.enqueue(&ids[6..9]);
    ctx.ui().go_root(ctx, "all");
    wait(1500).await;
    shot(ctx, &format!("{dir}/p01-songs.png")).await;
    // Menus are surfaces of their own.
    let song = ctx.lib.borrow().get(ids[2]).cloned();
    if let Some(song) = song {
        let place = crate::ui::menus::Place {
            queue: Some(2),
            ..Default::default()
        };
        let menu = crate::ui::menus::songs(std::slice::from_ref(&song), place);
        for (menu, file) in [
            (menu, "p02-menu-song"),
            (crate::ui::menus::player(&song), "p03-menu-player"),
        ] {
            let pop = gtk::PopoverMenu::from_model(Some(&menu));
            menu_shot(ctx, &pop, &format!("{dir}/{file}.png")).await;
        }
    }
    let pop = gtk::PopoverMenu::from_model(Some(&crate::ui::sidebar::main_menu()));
    menu_shot(ctx, &pop, &format!("{dir}/p04-menu-main.png")).await;
    // A ⋮ menu opened again and again keeps its icons.
    {
        let c = ctx.clone();
        let id = ids[2];
        let b = crate::ui::menus::button(
            "More",
            Rc::new(move || {
                let song = c.lib.borrow().get(id).cloned()?;
                Some(crate::ui::menus::songs(&[song], Default::default()))
            }),
        );
        ctx.ui().bar.root.append(&b);
        for n in 1..=3 {
            b.popup();
            wait(700).await;
            let mut shown = 0;
            let mut todo: Vec<gtk::Widget> = b.popover().into_iter().map(|p| p.upcast()).collect();
            while let Some(w) = todo.pop() {
                if w.is::<gtk::Image>()
                    && w.is_visible()
                    && w.parent()
                        .is_some_and(|p| p.type_().name() == "GtkModelButton")
                {
                    shown += 1;
                }
                let mut c = w.first_child();
                while let Some(x) = c {
                    c = x.next_sibling();
                    todo.push(x);
                }
            }
            eprintln!("menu: opened {n} times, {shown} icons showing");
            b.popdown();
            wait(400).await;
        }
        ctx.ui().bar.root.remove(&b);
    }
    // What's New opens at the release notes.
    gtk::prelude::ActionGroupExt::activate_action(&ctx.app, "whats-new", None);
    wait(1500).await;
    shot(ctx, &format!("{dir}/p16-whats-new.png")).await;
    if let Some(d) = adw::prelude::AdwApplicationWindowExt::visible_dialog(&ctx.ui().window) {
        adw::prelude::AdwDialogExt::force_close(&d);
    }
    wait(800).await;
    // The banner, over a page, and a toast with Undo.
    ctx.ui().show_problem(
        "Couldn’t read your music folder",
        "The disk isn’t connected.",
    );
    ctx.add_to_queue(&ids[..1], "“Chaand Aaya”");
    wait(1200).await;
    shot(ctx, &format!("{dir}/p05-banner-toast.png")).await;
    ctx.ui().clear_problem();
    // Empty pages.
    ctx.ui().debug_search("zzqqxx", false);
    wait(1500).await;
    shot(ctx, &format!("{dir}/p06-no-results.png")).await;
    ctx.ui().debug_search("", false);
    let favs = ctx.fav_ids();
    for id in &favs {
        ctx.toggle_fav(*id);
    }
    ctx.ui().go_root(ctx, "favs");
    wait(1200).await;
    shot(ctx, &format!("{dir}/p07-no-favourites.png")).await;
    for id in &favs {
        ctx.toggle_fav(*id);
    }
    let steps = crate::ui::window::welcome_page(ctx);
    let d = adw::Dialog::builder()
        .content_width(600)
        .content_height(420)
        .child(&steps)
        .build();
    adw::prelude::AdwDialogExt::present(&d, Some(&ctx.ui().window));
    wait(1500).await;
    shot(ctx, &format!("{dir}/p08-welcome.png")).await;
    let (sw, _) = crate::ui::pages::loading_page("Loading album…");
    adw::prelude::AdwDialogExt::set_child(&d, Some(&sw));
    wait(800).await;
    shot(ctx, &format!("{dir}/p09-loading.png")).await;
    adw::prelude::AdwDialogExt::close(&d);
    wait(800).await;
    for page in ["general", "online"] {
        let d = crate::ui::window::preferences(ctx, page);
        adw::prelude::AdwDialogExt::present(&d, Some(&ctx.ui().window));
        wait(1200).await;
        shot(ctx, &format!("{dir}/p10-prefs-{page}.png")).await;
        adw::prelude::AdwDialogExt::close(&d);
        wait(600).await;
    }
    ctx.ui().open_np(Some("queue"));
    wait(1500).await;
    ctx.ui().np.reorder.hold(0, 1);
    wait(400).await;
    shot(ctx, &format!("{dir}/p11-queue-drag.png")).await;
    ctx.ui().np.reorder.release();
    wait(800).await;
    ctx.ui().undo();
    wait(800).await;
    shot(ctx, &format!("{dir}/p12-queue-undone.png")).await;
    ctx.ui().close_np();
    wait(800).await;
    ctx.ui().window.set_default_size(420, 820);
    ctx.ui().go_root(ctx, "all");
    wait(2000).await;
    shot(ctx, &format!("{dir}/p13-phone.png")).await;
    ctx.ui().open_np(None);
    wait(2000).await;
    shot(ctx, &format!("{dir}/p14-phone-np.png")).await;
    // Escape goes from the queue to the player, then closes it.
    ctx.ui().open_np(Some("queue"));
    wait(800).await;
    shot(ctx, &format!("{dir}/p17-phone-queue.png")).await;
    ctx.ui().np_back();
    wait(800).await;
    eprintln!("escape: player still open: {}", ctx.ui().debug_sheet().0);
    ctx.ui().np_back();
    wait(800).await;
    eprintln!("escape again: player open: {}", ctx.ui().debug_sheet().0);
    wait(800).await;
    let d = crate::ui::window::preferences(ctx, "general");
    adw::prelude::AdwDialogExt::present(&d, Some(&ctx.ui().window));
    wait(1500).await;
    shot(ctx, &format!("{dir}/p15-phone-prefs.png")).await;
}

/// A menu on its own, as it looks open.
async fn menu_shot(ctx: &Ctx, pop: &gtk::PopoverMenu, path: &str) {
    crate::ui::menus::dress(pop);
    pop.set_parent(&ctx.ui().bar.root);
    pop.set_has_arrow(false);
    pop.popup();
    glib::timeout_future(std::time::Duration::from_millis(900)).await;
    let paintable = gtk::WidgetPaintable::new(Some(pop));
    let snap = gtk::Snapshot::new();
    paintable.snapshot(&snap, pop.width() as f64, pop.height() as f64);
    if let (Some(node), Some(renderer)) = (snap.to_node(), pop.renderer()) {
        let _ = renderer.render_texture(&node, None).save_to_png(path);
    }
    pop.popdown();
    glib::timeout_future(std::time::Duration::from_millis(400)).await;
    pop.unparent();
}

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

/// Accessibility audit: every icon-only control on screen needs a tooltip
/// (Raag sets the accessible name with it) and must take keyboard focus.
/// Logs each one that doesn't, with where it is.
pub fn audit_controls(ctx: &Rc<Ctx>, place: &str) {
    fn has_text(w: &gtk::Widget) -> bool {
        if let Some(l) = w.downcast_ref::<gtk::Label>() {
            return !l.label().is_empty() && l.is_visible();
        }
        let mut c = w.first_child();
        while let Some(x) = c {
            if has_text(&x) {
                return true;
            }
            c = x.next_sibling();
        }
        false
    }
    fn path(w: &gtk::Widget) -> String {
        let mut parts = Vec::new();
        let mut cur = Some(w.clone());
        while let Some(x) = cur {
            let classes = x.css_classes().join(".");
            if !classes.is_empty() {
                parts.push(format!("{}.{classes}", x.type_().name()));
            }
            cur = x.parent();
            if parts.len() >= 4 {
                break;
            }
        }
        parts.join(" < ")
    }
    /// Clicked with the main button through a gesture (cards, rows).
    fn clickable(w: &gtk::Widget) -> bool {
        let list = w.observe_controllers();
        (0..list.n_items()).any(|i| {
            list.item(i)
                .and_downcast::<gtk::GestureClick>()
                .is_some_and(|g| g.button() == 1)
        })
    }
    /// Something here or around it takes focus and activates.
    fn reachable(w: &gtk::Widget) -> bool {
        let mut cur = Some(w.clone());
        while let Some(x) = cur {
            if x.is_focusable()
                || x.is::<gtk::ListBoxRow>()
                || x.is::<gtk::FlowBoxChild>()
                || x.type_().name().contains("RowWidget")
                || x.type_().name().contains("GridChild")
            {
                return true;
            }
            cur = x.parent();
        }
        false
    }
    fn walk(w: &gtk::Widget, out: &mut Vec<String>) {
        if !w.is_visible() || !w.is_child_visible() {
            return;
        }
        // GTK's and libadwaita's own (window controls, Back, a menu
        // button's inner toggle) come named.
        if w.is::<gtk::WindowControls>() || w.has_css_class("back") {
            return;
        }
        // While the full player is open, libadwaita's bottom sheet dims
        // what's behind it with a widget of its own (AdwGizmo) that closes
        // it on a click; Escape does from the keyboard.
        let sheet_click = w.type_().name() == "AdwGizmo";
        if clickable(w) && !sheet_click && !w.is::<gtk::Button>() && !reachable(w) {
            let list = w.observe_controllers();
            let what: Vec<String> = (0..list.n_items())
                .filter_map(|i| list.item(i).and_downcast::<gtk::EventController>())
                .map(|c| {
                    format!(
                        "{}({:?},{:?})",
                        c.type_().name(),
                        c.name(),
                        c.propagation_phase()
                    )
                })
                .collect();
            out.push(format!(
                "click only, no keyboard: {} in {} [{}]",
                w.type_().name(),
                path(w),
                what.join(" ")
            ));
        }
        let inner_toggle = w.parent().is_some_and(|p| p.is::<gtk::MenuButton>());
        let control = !inner_toggle
            && (w.is::<gtk::Button>() || w.is::<gtk::MenuButton>() || w.is::<gtk::ToggleButton>());
        if control && !has_text(w) {
            if w.tooltip_text().is_none_or(|t| t.is_empty()) {
                out.push(format!("no tooltip: {}", path(w)));
            }
            if !w.is_focusable() && !w.can_focus() {
                out.push(format!("no keyboard focus: {}", path(w)));
            }
        }
        let mut c = w.first_child();
        while let Some(x) = c {
            walk(&x, out);
            c = x.next_sibling();
        }
    }
    let mut out = Vec::new();
    walk(ctx.ui().window.upcast_ref(), &mut out);
    out.sort();
    out.dedup();
    for o in &out {
        crate::log::info(&format!("a11y {place}: {o}"));
    }
    crate::log::info(&format!("a11y {place}: {} problems", out.len()));
}

/// Wait for the window's next painted frame; returns ms waited.
async fn next_paint(ctx: &Ctx) -> f64 {
    let t = std::time::Instant::now();
    let win = ctx.ui().window.clone();
    let Some(clock) = win.frame_clock() else {
        return 0.0;
    };
    let (tx, rx) = async_channel::bounded::<()>(1);
    let id: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
    let i2 = id.clone();
    let c2 = clock.clone();
    let h = clock.connect_after_paint(move |_| {
        let _ = tx.try_send(());
        if let Some(h) = i2.borrow_mut().take() {
            c2.disconnect(h);
        }
    });
    id.replace(Some(h));
    win.queue_draw();
    let _ = rx.recv().await;
    t.elapsed().as_secs_f64() * 1000.0
}

/// Each of Raag's threads: name and CPU seconds so far.
fn thread_times() -> Vec<(String, f64)> {
    let tick = 100.0;
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else {
        return vec![];
    };
    let mut out: Vec<(String, f64)> = dir
        .flatten()
        .filter_map(|e| {
            let stat = std::fs::read_to_string(e.path().join("stat")).ok()?;
            let (head, rest) = stat.rsplit_once(')')?;
            let name = head.split_once('(')?.1.to_string();
            let f: Vec<&str> = rest.split_whitespace().collect();
            let t = f.get(11)?.parse::<f64>().ok()? + f.get(12)?.parse::<f64>().ok()?;
            Some((name, t / tick))
        })
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out
}

/// `RAAG_PIECES=Widths`: every section keeps to the window after it was
/// bigger, and the sidebar stays as wide.
async fn widths(ctx: &Rc<Ctx>) {
    let wait = |ms: u64| glib::timeout_future(std::time::Duration::from_millis(ms));
    let ui = ctx.ui();
    let roots = ["home", "mixes", "all", "albums", "artists", "favs"];
    // (all of it, the sidebar)
    let parts = || {
        let mut found = vec![ui.window.clone().upcast::<gtk::Widget>()];
        while let Some(w) = found.pop() {
            if let Some(s) = w.downcast_ref::<adw::OverlaySplitView>() {
                return (s.width(), s.sidebar().map_or(0, |s| s.width()));
            }
            let mut child = w.first_child();
            while let Some(c) = child {
                child = c.next_sibling();
                found.push(c);
            }
        }
        (0, 0)
    };
    // As wide as a big screen, then smaller while Home is showing.
    let sizes = [2560, 1600, 1000, 2000, 1200];
    for (compact, width) in [false, true]
        .into_iter()
        .flat_map(|c| sizes.map(|w| (c, w)))
    {
        ctx.set_pref_bool("compact", compact);
        ui.apply_dense(ctx);
        ui.go_root(ctx, "home");
        ui.window.set_default_size(width, 940);
        wait(500).await;
        for root in roots {
            ui.go_root(ctx, root);
            wait(400).await;
            let (has, (takes, side)) = (ui.window.width(), parts());
            let ok = takes <= has;
            let mark = if ok { "ok" } else { "TOO WIDE" };
            eprintln!(
                "widths: {width} {root}, compact {compact}: window {has}, page {takes}, sidebar {side}: {mark}"
            );
        }
    }
}

/// `RAAG_PERF=1` (alone with `RAAG_PIECES=Perf`): how long page switches take, how smooth Home scrolls,
/// whether memory grows with use, and which threads do the work.
async fn perf_test(ctx: &Rc<Ctx>) {
    if std::env::var_os("RAAG_PERF").is_none() {
        return;
    }
    // The tools: all of it, of which the "profile:" lines before each hold
    // up the window.
    let t = std::time::Instant::now();
    let _ = ctx.organize_plan(true).await;
    eprintln!("perf: organize plan {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let _ = ctx.songs_needing_lyrics().await;
    eprintln!("perf: songs needing lyrics {:?}", t.elapsed());
    let t = std::time::Instant::now();
    let _ = ctx.checkup().await;
    eprintln!("perf: check-up {:?}", t.elapsed());
    let wait = |ms: u64| glib::timeout_future(std::time::Duration::from_millis(ms));
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_enable_animations(true);
    }
    if let Some(clock) = ctx.ui().window.frame_clock() {
        hook_probe(&clock);
    }
    let ui = ctx.ui();
    ui.window.set_default_size(1480, 900);
    wait(2000).await;
    let rss = || proc_stats(std::process::id()).map_or(0, |s| s.1);
    eprintln!("perf: memory at start {} MB", rss() / 1024);

    // Page switches: click to the first frame showing it, and the frames
    // of the switch.
    let roots = ["home", "all", "albums", "artists", "mixes", "favs"];
    for round in 0..3 {
        for root in roots {
            let t = std::time::Instant::now();
            ui.go_root(ctx, root);
            let first = next_paint(ctx).await;
            let _ = first;
            let shown = t.elapsed().as_secs_f64() * 1000.0;
            if round > 0 {
                probe(ctx, &format!("switch to {root} (round {round})"), 500).await;
            } else {
                wait(500).await;
            }
            eprintln!("perf: switch to {root} (round {round}): first frame after {shown:.0} ms");
        }
    }

    // Home: a smooth scroll down and back, as a touchpad would.
    ui.go_root(ctx, "home");
    wait(1500).await;
    let adj = ui.home.root.vadjustment();
    let total = (adj.upper() - adj.page_size()).max(0.0);
    eprintln!(
        "perf: home is {:.0} px tall ({:.0} to scroll)",
        adj.upper(),
        total
    );
    let start = std::time::Instant::now();
    let a = adj.clone();
    let id = ui.window.add_tick_callback(move |_, _| {
        let t = start.elapsed().as_secs_f64() / 3.0;
        let k = if t < 0.5 { t * 2.0 } else { 2.0 - t * 2.0 };
        a.set_value(total * k.clamp(0.0, 1.0));
        glib::ControlFlow::Continue
    });
    probe(ctx, "home scroll", 3000).await;
    id.remove();

    // Leak check: Home's widgets should all go when Home is rebuilt.
    {
        fn collect(w: &gtk::Widget, out: &mut Vec<(String, glib::WeakRef<gtk::Widget>)>) {
            let name = format!("{}.{}", w.type_().name(), w.css_classes().join("."));
            out.push((name, w.downgrade()));
            let mut c = w.first_child();
            while let Some(x) = c {
                collect(&x, out);
                c = x.next_sibling();
            }
        }
        ui.go_root(ctx, "home");
        wait(1500).await;
        let mut old = Vec::new();
        collect(ui.home.root.upcast_ref(), &mut old);
        let total = old.len();
        ui.go_root(ctx, "albums");
        wait(300).await;
        ui.go_root(ctx, "home");
        wait(2500).await;
        let root_ptr = ui.home.root.clone().upcast::<gtk::Widget>();
        let mut alive: std::collections::BTreeMap<String, usize> = Default::default();
        let mut now = Vec::new();
        collect(root_ptr.upcast_ref(), &mut now);
        let current: std::collections::HashSet<gtk::Widget> =
            now.iter().filter_map(|(_, w)| w.upgrade()).collect();
        for (name, w) in &old {
            if let Some(w) = w.upgrade()
                && !current.contains(&w)
            {
                *alive.entry(name.clone()).or_default() += 1;
            }
        }
        let leaked: usize = alive.values().sum();
        eprintln!("perf: home rebuilt: {leaked} of its {total} old widgets still alive");
        for (name, n) in alive.iter().take(40) {
            eprintln!("perf:   leaked {n} × {name}");
        }
    }

    // The same for the whole window: each library page rebuilt by a
    // library reload, and the queue and lyrics as songs change.
    {
        fn collect(w: &gtk::Widget, out: &mut Vec<(String, glib::WeakRef<gtk::Widget>)>) {
            let name = format!("{}.{}", w.type_().name(), w.css_classes().join("."));
            out.push((name, w.downgrade()));
            let mut c = w.first_child();
            while let Some(x) = c {
                collect(&x, out);
                c = x.next_sibling();
            }
        }
        async fn survivors(
            ctx: &Rc<Ctx>,
            label: &str,
            old: Vec<(String, glib::WeakRef<gtk::Widget>)>,
        ) {
            glib::timeout_future(std::time::Duration::from_millis(2500)).await;
            let mut now = Vec::new();
            collect(ctx.ui().window.upcast_ref(), &mut now);
            let current: std::collections::HashSet<gtk::Widget> =
                now.iter().filter_map(|(_, w)| w.upgrade()).collect();
            let mut alive: std::collections::BTreeMap<String, usize> = Default::default();
            for (name, w) in &old {
                if let Some(w) = w.upgrade()
                    && !current.contains(&w)
                    && w.root().is_none()
                {
                    *alive.entry(name.clone()).or_default() += 1;
                }
            }
            let n: usize = alive.values().sum();
            eprintln!("perf: {label}: {n} of {} old widgets left over", old.len());
            for (name, k) in alive.iter().take(15) {
                eprintln!("perf:   leaked {k} × {name}");
            }
        }
        for root in ["all", "albums", "artists", "mixes", "favs"] {
            ui.go_root(ctx, root);
            wait(1500).await;
            let mut old = Vec::new();
            collect(ui.window.upcast_ref(), &mut old);
            let (tx, rx) = async_channel::bounded::<()>(1);
            ctx.reload_library_then(move |_| {
                let _ = tx.try_send(());
            });
            let _ = rx.recv().await;
            survivors(ctx, &format!("{root} after a library reload"), old).await;
        }
        ui.open_np(Some("queue"));
        wait(1500).await;
        let mut old = Vec::new();
        collect(ui.window.upcast_ref(), &mut old);
        for _ in 0..3 {
            ctx.player.next();
            wait(800).await;
        }
        survivors(ctx, "queue after three songs", old).await;
        ui.open_np(Some("lyrics"));
        wait(1500).await;
        let mut old = Vec::new();
        collect(ui.window.upcast_ref(), &mut old);
        for _ in 0..3 {
            ctx.player.next();
            wait(800).await;
        }
        survivors(ctx, "lyrics after three songs", old).await;
        ui.close_np();
        wait(500).await;
    }

    // Widgets per section, after visiting each.
    {
        fn count(w: &gtk::Widget) -> usize {
            let mut n = 1;
            let mut c = w.first_child();
            while let Some(x) = c {
                n += count(&x);
                c = x.next_sibling();
            }
            n
        }
        for root in ["home", "all", "albums", "artists", "mixes", "favs"] {
            ui.go_root(ctx, root);
            wait(1200).await;
        }
        let pages = [
            ("home", ui.home.root.clone().upcast::<gtk::Widget>()),
            ("albums", ui.albums.root.clone().upcast()),
            ("artists", ui.artists.root.clone().upcast()),
            ("mixes", ui.mixes.root.clone().upcast()),
        ];
        for (name, w) in pages {
            eprintln!("perf: widgets in {name}: {}", count(&w));
        }
        eprintln!(
            "perf: widgets in the whole window: {}",
            count(ui.window.upcast_ref())
        );
        eprintln!(
            "perf: widgets in the full player: {}",
            count(ui.np.root.upcast_ref())
        );
    }

    // Memory over use: rounds of switching.
    let before = rss();
    for round in 0..60 {
        if round % 10 == 0 {
            eprintln!("perf: memory after {round} rounds {} MB", rss() / 1024);
        }
        for root in roots {
            ui.go_root(ctx, root);
            next_paint(ctx).await;
            wait(60).await;
        }
    }
    wait(3000).await;
    let after = rss();
    eprintln!(
        "perf: memory {} MB before 60 rounds of switching, {} MB after ({:+} MB)",
        before / 1024,
        after / 1024,
        (after as i64 - before as i64) / 1024
    );
    // Stay on one section: the others free their cards after half a
    // minute, and the memory goes back to the system.
    ui.go_root(ctx, "favs");
    wait(40_000).await;
    eprintln!("perf: memory after 40 s on one section {} MB", rss() / 1024);
    if let Ok(maps) = std::fs::read_to_string("/proc/self/smaps") {
        let mut by: std::collections::HashMap<String, u64> = Default::default();
        let mut name = String::new();
        for line in maps.lines() {
            let first = line.split_whitespace().next().unwrap_or("");
            if first.contains('-') && first.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
                name = line
                    .split_whitespace()
                    .nth(5)
                    .unwrap_or("[anonymous]")
                    .to_string();
            } else if let Some(v) = line.strip_prefix("Rss:") {
                let kb: u64 = v.trim().trim_end_matches(" kB").trim().parse().unwrap_or(0);
                *by.entry(name.clone()).or_default() += kb;
            }
        }
        let mut v: Vec<_> = by.into_iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1));
        for (n, kb) in v.iter().take(8) {
            eprintln!("perf:   {:>5} MB {n}", kb / 1024);
        }
    }
    eprintln!(
        "perf: cores available {}",
        std::thread::available_parallelism().map_or(0, |n| n.get())
    );
    for (name, secs) in thread_times().iter().take(12) {
        eprintln!("perf: thread {name:<16} {secs:.2} s CPU");
    }
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_enable_animations(false);
    }
}

/// GNOME Shell search, asked over D-Bus as the Shell would: results for a
/// query, and what the Shell shows for them.
async fn shell_search_test(ctx: &Rc<Ctx>) {
    use gtk::gio;
    let Some(conn) = ctx.app.dbus_connection() else {
        eprintln!("shell search: no D-Bus connection");
        return;
    };
    let name = ctx.app.application_id().map(|s| s.to_string());
    let call = |method: &str, args: glib::Variant| {
        conn.call_future(
            name.as_deref(),
            crate::shell_search::OBJECT_PATH,
            "org.gnome.Shell.SearchProvider2",
            method,
            Some(&args),
            None,
            gio::DBusCallFlags::NONE,
            5000,
        )
    };
    let query = ctx
        .lib
        .borrow()
        .artists
        .first()
        .map(|a| {
            a.name
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_lowercase()
        })
        .unwrap_or_default();
    match call("GetInitialResultSet", (vec![query.clone()],).to_variant()).await {
        Ok(r) => {
            let (ids,): (Vec<String>,) = r.get().unwrap_or_default();
            eprintln!("shell search: \"{query}\" → {ids:?}");
            match call("GetResultMetas", (ids,).to_variant()).await {
                Ok(m) => {
                    let metas = m.child_value(0);
                    for i in 0..metas.n_children().min(4) {
                        let d = glib::VariantDict::new(Some(&metas.child_value(i)));
                        eprintln!(
                            "shell search:   {:?} — {:?} (icon: {})",
                            d.lookup::<String>("name").ok().flatten(),
                            d.lookup::<String>("description").ok().flatten(),
                            d.contains("icon")
                        );
                    }
                }
                Err(e) => eprintln!("shell search: metas failed: {e}"),
            }
        }
        Err(e) => eprintln!("shell search: failed: {e}"),
    }
}

/// `RAAG_SEEK_TEST=1`: where the player bar's seek bar is, then its state
/// while an outside script drags across it (scripts/seek-driver.py).
async fn seek_test(ctx: &Rc<Ctx>) {
    if std::env::var_os("RAAG_SEEK_TEST").is_none() {
        return;
    }
    let ui = ctx.ui();
    ui.window.maximize();
    let ids: Vec<i64> = ctx.lib.borrow().visible().take(8).map(|t| t.id).collect();
    ctx.play_ids(ids, 0, "Test");
    glib::timeout_future_seconds(3).await;
    let seek = ui.bar.debug_seek().clone();
    let win = ui.window.clone();
    if let Some(b) = seek.compute_bounds(&win) {
        eprintln!("seek: bar {},{},{},{}", b.x(), b.y(), b.width(), b.height());
    }
    for _ in 0..90 {
        let (frac, drag) = seek.debug_state();
        let (open, bar) = ui.debug_sheet();
        eprintln!(
            "seek: {:.2} state open={open} bar={bar} frac={frac:.3} drag={drag:?} pos={} mapped={}",
            glib::real_time() as f64 / 1e6,
            ctx.player.position_ms(),
            seek.is_mapped()
        );
        glib::timeout_future(std::time::Duration::from_millis(250)).await;
    }
}

/// `RAAG_STORE_SHOTS=<folder>` (with a demo library as RAAG_MUSIC_DIR, see
/// demo.rs): a few weeks of made-up listening, then the store screenshots.
async fn prepare_demo(ctx: &Rc<Ctx>, out: &std::path::Path) {
    let wait = |ms: u64| glib::timeout_future(std::time::Duration::from_millis(ms));
    std::fs::create_dir_all(out).ok();
    let ui = ctx.ui();
    ui.window.set_default_size(1200, 780);
    // The demo library, scanned.
    for _ in 0..120 {
        if ctx.lib.borrow().tracks.len() >= 60 {
            break;
        }
        wait(500).await;
    }
    wait(2000).await;
    let tracks: Vec<(i64, String, String, u64)> = ctx
        .lib
        .borrow()
        .visible()
        .map(|t| (t.id, t.artist_line(), t.title.clone(), t.duration_ms))
        .collect();
    eprintln!("store: {} songs", tracks.len());

    // Listening: favourite artists most, over the last three weeks.
    if ctx.db.load_plays().unwrap_or_default().is_empty() {
        let mut rng = fastrand::Rng::with_seed(7);
        let now = crate::app::now();
        let liked = [
            "Mira Sol",
            "Kavi Rao",
            "Arjun Vale",
            "Velvet Harbor",
            "Pind Da Chann",
            "The Lantern Hours",
        ];
        for (id, artist, _, dur) in &tracks {
            let n = if liked.contains(&artist.as_str()) {
                rng.u32(3..9)
            } else {
                rng.u32(0..3)
            };
            for _ in 0..n {
                let ts = now - rng.i64(3600..21 * 86_400);
                let skipped = rng.u8(0..10) == 0;
                let listened = if skipped { dur / 5 } else { *dur };
                let play = crate::library::db::PlayRow {
                    track_id: *id,
                    ts,
                    listened_ms: listened,
                    completed: !skipped,
                    skipped,
                };
                ctx.db.insert_play(&play, *dur, None);
            }
        }
        *ctx.stats.borrow_mut() = crate::smart::Stats::from_plays(
            &ctx.db.load_plays().unwrap_or_default(),
            crate::app::now(),
        );
    }
    for (id, _, title, _) in &tracks {
        if [
            "Write Me in Gold",
            "Barsaat",
            "Slow Tide",
            "Neon Bazaar",
            "Paper Moons",
        ]
        .contains(&title.as_str())
            && !ctx.is_fav(*id)
        {
            ctx.toggle_fav(*id);
        }
    }
    if ctx.playlists.borrow().is_empty() {
        let ids: Vec<i64> = tracks
            .iter()
            .filter(|(_, a, _, _)| {
                ["Mira Sol", "Juniper Lane", "Velvet Harbor"].contains(&a.as_str())
            })
            .take(12)
            .map(|(id, ..)| *id)
            .collect();
        ctx.create_playlist("Road Trip", &ids);
    }
    let (tx, rx) = async_channel::bounded::<()>(1);
    ctx.reload_library_then(move |_| {
        let _ = tx.try_send(());
    });
    let _ = rx.recv().await;
}

async fn store_shots(ctx: &Rc<Ctx>, out: &std::path::Path) {
    prepare_demo(ctx, out).await;
    // RAAG_STORE_STYLE=Dark or Light, or Album for Album Colours.
    match std::env::var("RAAG_STORE_STYLE").as_deref() {
        Ok("Album") => ctx.set_album_colours(true),
        Ok(style) => {
            ctx.set_choice("style", style);
            crate::ui::apply_style(ctx);
        }
        Err(_) => {}
    }
    let wait = |ms: u64| glib::timeout_future(std::time::Duration::from_millis(ms));
    let ui = ctx.ui();
    // Playing the song with lyrics, a little way in.
    let album: Vec<i64> = {
        let lib = ctx.lib.borrow();
        let mut v: Vec<&crate::library::Track> = lib
            .visible()
            .filter(|t| t.album == "Golden Hour Letters")
            .collect();
        v.sort_by_key(|t| t.track_no);
        v.iter().map(|t| t.id).collect()
    };
    ctx.play_ids(album, 0, "Golden Hour Letters");
    wait(1500).await;
    ctx.player.seek_ms(30_500);
    wait(1500).await;

    // A fresh visit, so Home plans with the library and listening above.
    ui.go_root(ctx, "all");
    wait(800).await;
    ui.go_root(ctx, "home");
    wait(4000).await;
    shot(ctx, &out.join("home.png").to_string_lossy()).await;

    let key = ctx
        .lib
        .borrow()
        .visible()
        .find(|t| t.album == "Paper Moons")
        .map(crate::library::album_key);
    if let Some(key) = key {
        ui.show_album(ctx, &key);
        wait(2500).await;
        shot(ctx, &out.join("album.png").to_string_lossy()).await;
    }

    ui.open_np(Some("lyrics"));
    wait(1500).await;
    ctx.player.seek_ms(29_000);
    wait(3000).await;
    shot(ctx, &out.join("lyrics.png").to_string_lossy()).await;
    // The queue, while that song plays.
    ui.open_np(Some("queue"));
    wait(1500).await;
    shot(ctx, &out.join("queue.png").to_string_lossy()).await;
    ui.close_np();
    wait(1500).await;

    // Lyrics in other languages: (title, file name, seconds in).
    for (title, name, at) in [
        ("Sarson Da Khet", "lyrics-punjabi.png", 24_000),
        ("Chai at Midnight", "lyrics-hindi.png", 22_000),
        (
            "The Miller's Daughter of Thorne",
            "lyrics-old-english.png",
            29_000,
        ),
        ("Raat Ka Safar", "lyrics-ghazal.png", 30_000),
    ] {
        let id = ctx
            .lib
            .borrow()
            .visible()
            .find(|t| t.title == title)
            .map(|t| t.id);
        let Some(id) = id else {
            eprintln!("store: no song called {title}");
            continue;
        };
        ctx.play_ids(vec![id], 0, title);
        wait(1500).await;
        ui.open_np(Some("lyrics"));
        wait(1500).await;
        ctx.player.seek_ms(at);
        wait(3500).await;
        shot(ctx, &out.join(name).to_string_lossy()).await;
        // Punjabi and Hindi again in Latin letters, and with both.
        if name.contains("punjabi") || name.contains("hindi") {
            for (script, suffix) in [("Latin", "latin"), ("Both", "both")] {
                set_script(ctx, script);
                wait(1500).await;
                shot(
                    ctx,
                    &out.join(name.replace(".png", &format!("-{suffix}.png")))
                        .to_string_lossy(),
                )
                .await;
            }
            set_script(ctx, "Original");
        }
        ui.close_np();
        wait(1200).await;
    }

    // Mixes, a playlist and a search.
    ui.go_root(ctx, "mixes");
    wait(2500).await;
    shot(ctx, &out.join("mixes.png").to_string_lossy()).await;
    let playlist = ctx.playlists.borrow().first().map(|p| p.id);
    if let Some(id) = playlist {
        ui.show_playlist(ctx, id, false);
        wait(2500).await;
        shot(ctx, &out.join("playlist.png").to_string_lossy()).await;
    }
    ui.go_root(ctx, "all");
    wait(1200).await;
    ui.debug_search("sarson", false);
    wait(3000).await;
    shot(ctx, &out.join("search.png").to_string_lossy()).await;
    ui.debug_search("", false);
    wait(1200).await;

    ui.go_root(ctx, "all");
    wait(2500).await;
    shot(ctx, &out.join("songs.png").to_string_lossy()).await;

    ui.go_root(ctx, "artists");
    wait(2500).await;
    shot(ctx, &out.join("artists.png").to_string_lossy()).await;

    eprintln!("store: done");
    ctx.player.pause();
    ctx.app.quit();
}

/// The lyrics script setting (Original, Latin or Both), applied at once.
fn set_script(ctx: &Rc<Ctx>, value: &str) {
    ctx.set_choice("lyrics.script", value);
    ctx.ui().np.lyrics.restyle(ctx);
    let playing = ctx
        .player
        .current()
        .and_then(|id| ctx.lib.borrow().get(id).cloned());
    ctx.ui().bar.set_lyrics(ctx, playing.as_ref());
}

/// `RAAG_FILM=<folder>` (with RAAG_SNAPSHOT and a demo library): a scripted
/// tour of the real app, for screen recording. It waits for the file
/// `<folder>/go`, then prints `film: <scene> <seconds>` as each scene
/// begins, so the footage can be cut to the scenes. The Punjabi and Hindi
/// scenes are recorded twice with identical timing (as written, then in
/// Latin letters) so the two can be swiped between.
async fn film(ctx: &Rc<Ctx>, dir: &std::path::Path) {
    let wait = |ms: u64| glib::timeout_future(std::time::Duration::from_millis(ms));
    let ui = ctx.ui();
    ui.window.set_default_size(1120, 700);
    ui.window.fullscreen();
    prepare_demo(ctx, dir).await;
    ctx.player.pause();
    set_script(ctx, "Original");
    ui.go_root(ctx, "all");
    wait(800).await;
    while !dir.join("go").exists() {
        wait(100).await;
    }
    let t0 = std::time::Instant::now();
    let scene = |name: &str| eprintln!("film: {name} {:.2}", t0.elapsed().as_secs_f64());
    let find = |title: &str| {
        ctx.lib
            .borrow()
            .visible()
            .find(|t| t.title == title)
            .map(|t| t.id)
    };
    let play = |title: &str, at: u64| {
        if let Some(id) = find(title) {
            ctx.play_ids(vec![id], 0, title);
            ctx.player.seek_ms(at);
        }
    };
    // One lyrics take: the same song from the same moment, every time.
    let take =
        |name: &'static str, title: &'static str, at: u64, script: &'static str, secs: u64| {
            let ctx = ctx.clone();
            async move {
                let ui = ctx.ui();
                set_script(&ctx, script);
                eprintln!("film: {name} {:.2}", t0.elapsed().as_secs_f64());
                if let Some(id) = ctx
                    .lib
                    .borrow()
                    .visible()
                    .find(|t| t.title == title)
                    .map(|t| t.id)
                {
                    ctx.play_ids(vec![id], 0, title);
                    ctx.player.seek_ms(at);
                }
                glib::timeout_future(std::time::Duration::from_millis(1200)).await;
                ui.open_np(Some("lyrics"));
                glib::timeout_future(std::time::Duration::from_millis(secs * 1000)).await;
                ui.close_np();
                glib::timeout_future(std::time::Duration::from_millis(1500)).await;
            }
        };

    scene("home");
    ui.go_root(ctx, "home");
    wait(9000).await;

    take("english", "Write Me in Gold", 2_500, "Original", 12).await;
    take("punjabi-original", "Sarson Da Khet", 2_500, "Original", 11).await;
    take("punjabi-latin", "Sarson Da Khet", 2_500, "Latin", 11).await;
    take("punjabi-both", "Sarson Da Khet", 2_500, "Both", 9).await;
    take("hindi-original", "Chai at Midnight", 1_500, "Original", 11).await;
    take("hindi-latin", "Chai at Midnight", 1_500, "Latin", 11).await;
    set_script(ctx, "Original");

    scene("queue");
    ctx.play_ids(
        ctx.lib
            .borrow()
            .visible()
            .filter(|t| t.album == "Paper Moons")
            .map(|t| t.id)
            .collect(),
        0,
        "Paper Moons",
    );
    wait(1500).await;
    ui.open_np(Some("queue"));
    wait(7000).await;
    ui.close_np();
    wait(1500).await;

    scene("albums");
    ui.go_root(ctx, "albums");
    wait(3500).await;
    let key = ctx
        .lib
        .borrow()
        .visible()
        .find(|t| t.album == "Hearth and Hollow")
        .map(crate::library::album_key);
    if let Some(key) = key {
        ui.show_album(ctx, &key);
        wait(4000).await;
        ui.back();
        wait(1500).await;
    }
    scene("mixes");
    ui.go_root(ctx, "mixes");
    wait(4000).await;
    scene("playlist");
    let playlist = ctx.playlists.borrow().first().map(|p| p.id);
    if let Some(id) = playlist {
        ui.show_playlist(ctx, id, true);
        wait(4500).await;
    }

    scene("search");
    ui.go_root(ctx, "all");
    wait(800).await;
    let query = "paper moon";
    for i in 1..=query.len() {
        ui.debug_search(&query[..i], false);
        wait(190).await;
    }
    wait(5000).await;
    ui.debug_search("", false);
    wait(1500).await;

    scene("colours");
    ui.go_root(ctx, "home");
    play("Barsaat", 1_000);
    wait(3000).await;
    ctx.set_album_colours(true);
    wait(6000).await;
    ui.open_np(Some("lyrics"));
    wait(10_000).await;

    scene("end");
    ctx.player.pause();
    ctx.app.quit();
}
