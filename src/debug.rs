//! Timing marks for profiling (`RAAG_PROFILE=1`), in every build: they
//! only print when asked. The test tour and its hooks are in devtools.rs,
//! compiled only with `--features devtools`.

use crate::app::Ctx;

/// Snapshot runs must not teach the brain fake listens or overwrite the session.
static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// Called first thing in main: startup marks are measured from here.
pub fn mark_start() {
    let _ = START.set(std::time::Instant::now());
}

/// `RAAG_BENCH=1` (with `RAAG_SNAPSHOT`): measure instead of the tour.
pub fn bench() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("RAAG_BENCH").is_some())
}

/// A startup milestone, in ms since main() began (bench and profile runs).
pub fn mark(what: &str) {
    if bench() || profiling() {
        let ms = START
            .get()
            .map(|s| s.elapsed().as_secs_f64() * 1000.0)
            .unwrap_or(0.0);
        eprintln!("mark: {what} at {ms:.0} ms");
    }
}

pub(crate) fn profiling() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("RAAG_PROFILE").is_some())
}

/// `RAAG_PROFILE=1`: log main-thread work that takes more than 4 ms.
pub fn timed<R>(what: &str, f: impl FnOnce() -> R) -> R {
    if !profiling() {
        return f();
    }
    let t = std::time::Instant::now();
    let r = f();
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    if ms > 4.0 {
        eprintln!("profile: {what} took {ms:.1} ms");
    }
    r
}

/// `timed` for a whole scope.
pub struct Timer(&'static str, Option<std::time::Instant>);

impl Timer {
    pub fn new(what: &'static str) -> Self {
        Timer(what, profiling().then(std::time::Instant::now))
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        if let Some(t) = self.1 {
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            if ms > 4.0 {
                eprintln!("profile: {} took {ms:.1} ms", self.0);
            }
        }
    }
}

thread_local! {
    pub(crate) static TALLY: std::cell::RefCell<std::collections::HashMap<String, (u32, f64)>> = Default::default();
}

/// Like `timed`, but adds up many small calls; printed by `print_tally`.
pub fn timed_quiet<R>(what: &str, f: impl FnOnce() -> R) -> R {
    if !profiling() {
        return f();
    }
    let t = std::time::Instant::now();
    let r = f();
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    TALLY.with(|m| {
        let mut m = m.borrow_mut();
        let e = m.entry(what.to_string()).or_default();
        e.0 += 1;
        e.1 += ms;
    });
    r
}

#[cfg(feature = "devtools")]
pub fn print_tally() {
    TALLY.with(|m| {
        for (k, (n, ms)) in m.borrow().iter() {
            eprintln!(
                "tally: {k}: {n} calls, {ms:.1} ms total, {:.2} ms each",
                ms / *n as f64
            );
        }
    });
}

/// CPU time this thread has used, in ms: work, not time spent waiting
/// (for the compositor, the GPU, or the next frame).
#[cfg(feature = "devtools")]
pub(crate) fn thread_cpu_ms() -> f64 {
    #[repr(C)]
    struct Timespec {
        sec: i64,
        nsec: i64,
    }
    unsafe extern "C" {
        fn clock_gettime(clock: i32, ts: *mut Timespec) -> i32;
    }
    const CLOCK_THREAD_CPUTIME_ID: i32 = 3;
    let mut ts = Timespec { sec: 0, nsec: 0 };
    // SAFETY: writes one timespec we own.
    unsafe { clock_gettime(CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    ts.sec as f64 * 1000.0 + ts.nsec as f64 / 1e6
}

/// Whether this is a test run (snapshots, benches, headless tests). Always
/// false without the devtools feature, whatever the environment says.
pub fn active() -> bool {
    cfg!(feature = "devtools") && std::env::var_os("RAAG_SNAPSHOT").is_some()
}

/// `RAAG_SILENT=1` (devtools builds only): play into a silent sink, for
/// tests that need real playback without sound, outside the test tour.
pub fn silent() -> bool {
    cfg!(feature = "devtools") && std::env::var_os("RAAG_SILENT").is_some()
}

/// Start the test tour if this is a test run.
pub fn maybe_snapshot(ctx: &std::rc::Rc<Ctx>) {
    #[cfg(feature = "devtools")]
    crate::devtools::maybe_snapshot(ctx);
    #[cfg(not(feature = "devtools"))]
    let _ = ctx;
}
