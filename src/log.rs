//! A record of what happened, for Preferences → Log: Raag's own messages
//! (from any thread), GTK and GLib warnings, and the toasts and problems
//! the window showed. The last 1,000 lines, kept in memory only; nothing
//! is written to disk or sent anywhere. Everything also still goes to the
//! terminal (stderr).

use std::collections::VecDeque;
use std::sync::Mutex;

const KEEP: usize = 1000;

static LINES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
/// The last message and how many times in a row it came, so repeats fold
/// into one line ("… (×12)").
static LAST: Mutex<(String, u32)> = Mutex::new((String::new(), 0));
/// Lines ever added, so a view can tell when there's something new.
static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[derive(Clone, Copy)]
pub enum Level {
    Info,
    Warning,
    Error,
}

impl Level {
    fn word(self) -> &'static str {
        match self {
            Level::Info => "info",
            Level::Warning => "warning",
            Level::Error => "error",
        }
    }
}

/// Note `message` at `level` (and print it).
pub fn add(level: Level, message: &str) {
    let time = gtk::glib::DateTime::now_local()
        .and_then(|d| d.format("%H:%M:%S"))
        .map(|t| t.to_string())
        .unwrap_or_default();
    let message = message.trim_end();
    eprintln!("raag: {message}");
    let line = format!("{time} {:<7} {message}", level.word());
    let repeats = LAST.lock().ok().map(|mut last| {
        if last.0 == message {
            last.1 += 1;
        } else {
            *last = (message.to_string(), 1);
        }
        last.1
    });
    if let Ok(mut lines) = LINES.lock() {
        match repeats {
            Some(n) if n > 1 && !lines.is_empty() => {
                lines.pop_back();
                lines.push_back(format!("{line} (×{n})"));
            }
            _ => lines.push_back(line),
        }
        while lines.len() > KEEP {
            lines.pop_front();
        }
    }
    COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

pub fn info(message: &str) {
    add(Level::Info, message);
}

pub fn warn(message: &str) {
    add(Level::Warning, message);
}

pub fn error(message: &str) {
    add(Level::Error, message);
}

/// Everything kept, oldest first, one line each.
pub fn text() -> String {
    LINES
        .lock()
        .map(|l| l.iter().cloned().collect::<Vec<_>>().join("\n"))
        .unwrap_or_default()
}

/// How many lines have been added so far (also those since dropped).
pub fn count() -> u64 {
    COUNT.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn clear() {
    if let Ok(mut l) = LINES.lock() {
        l.clear();
    }
    if let Ok(mut last) = LAST.lock() {
        *last = (String::new(), 0);
    }
    COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// Also keep GTK's and GLib's warnings and criticals (they still go to the
/// terminal as before).
pub fn catch_glib_warnings() {
    use gtk::glib;
    glib::log_set_writer_func(|level, fields| {
        if matches!(
            level,
            glib::LogLevel::Error | glib::LogLevel::Critical | glib::LogLevel::Warning
        ) {
            let field = |name: &str| {
                fields
                    .iter()
                    .find(|f| f.key() == name)
                    .and_then(|f| f.value_str().map(str::to_string))
            };
            let domain = field("GLIB_DOMAIN").unwrap_or_else(|| "GLib".into());
            let message = field("MESSAGE").unwrap_or_default();
            if harmless(&domain, &message) {
                return glib::LogWriterOutput::Handled;
            }
            let line = format!("{domain}: {message}");
            if let Ok(mut lines) = LINES.lock() {
                let time = glib::DateTime::now_local()
                    .and_then(|d| d.format("%H:%M:%S"))
                    .map(|t| t.to_string())
                    .unwrap_or_default();
                let word = match level {
                    glib::LogLevel::Warning => "warning",
                    _ => "error",
                };
                lines.push_back(format!("{time} {word:<7} {line}"));
                while lines.len() > KEEP {
                    lines.pop_front();
                }
            }
            COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        glib::log_writer_default(level, fields)
    });
}

/// GTK warnings that say nothing is wrong, left out of the log: the
/// compositor reporting a frame's display time twice, a frame late.
fn harmless(domain: &str, message: &str) -> bool {
    domain == "Gdk"
        && (message.starts_with("Duplicate call to gdk_frame_timings_presented()")
            || message.starts_with("gdk_frame_timings_presented() called on discarded frame"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_timing_noise_is_left_out() {
        assert!(harmless(
            "Gdk",
            "Duplicate call to gdk_frame_timings_presented() with different values: \
             presentation time is 16.664ms off from expected"
        ));
        assert!(harmless(
            "Gdk",
            "gdk_frame_timings_presented() called on discarded frame."
        ));
        assert!(!harmless(
            "Gdk",
            "Error 71 (Protocol error) dispatching to Wayland display."
        ));
        assert!(!harmless(
            "Gtk",
            "Duplicate call to gdk_frame_timings_presented()"
        ));
    }

    #[test]
    fn keeps_the_last_lines() {
        clear();
        let before = count();
        for i in 0..(KEEP + 5) {
            add(Level::Info, &format!("line {i}"));
        }
        let t = text();
        assert_eq!(t.lines().count(), KEEP);
        assert!(
            t.lines()
                .last()
                .unwrap()
                .ends_with(&format!("line {}", KEEP + 4))
        );
        assert!(!t.contains("line 4\n"));
        assert!(count() > before);
        clear();
        assert!(text().is_empty());
        // The same thing again and again: one line, counted.
        for _ in 0..3 {
            warn("lookup failed");
        }
        warn("something else");
        let t = text();
        assert_eq!(t.lines().count(), 2, "{t}");
        assert!(
            t.lines().next().unwrap().ends_with("lookup failed (×3)"),
            "{t}"
        );
        clear();
    }
}
