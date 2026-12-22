//! A record of what happened, for Preferences → Log: Raag's own messages
//! (from any thread), GTK and GLib warnings, and the toasts and problems
//! the window showed. The last 1,000 entries, kept in memory only; nothing
//! is written to disk or sent anywhere. Everything also still goes to the
//! terminal (stderr).

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

const KEEP: usize = 1000;

static ENTRIES: Mutex<VecDeque<Entry>> = Mutex::new(VecDeque::new());
/// Entries ever added, so a view can tell when there's something new.
static COUNT: AtomicU64 = AtomicU64::new(0);

/// One thing that happened.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Counts up, so later entries have higher ones.
    pub id: u64,
    /// When it happened (the last time, if it repeated).
    pub at: i64,
    pub level: Level,
    pub message: String,
    /// How many times in a row: repeats fold into one entry.
    pub times: u32,
}

impl Entry {
    /// As one line of text: "08:12:00 warning lookup failed (×12)".
    fn line(&self) -> String {
        let time = gtk::glib::DateTime::from_unix_local(self.at)
            .and_then(|d| d.format("%H:%M:%S"))
            .map(|t| t.to_string())
            .unwrap_or_default();
        let line = format!("{time} {:<7} {}", self.level.word(), self.message);
        match self.times {
            0 | 1 => line,
            n => format!("{line} (×{n})"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    let message = message.trim_end();
    eprintln!("raag: {message}");
    record(level, message);
}

fn record(level: Level, message: &str) {
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let id = COUNT.fetch_add(1, Ordering::Relaxed);
    let Ok(mut entries) = ENTRIES.lock() else {
        return;
    };
    match entries.back_mut() {
        Some(last) if last.level == level && last.message == message => {
            last.times += 1;
            last.at = at;
        }
        _ => entries.push_back(Entry {
            id,
            at,
            level,
            message: message.to_string(),
            times: 1,
        }),
    }
    while entries.len() > KEEP {
        entries.pop_front();
    }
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

/// Everything kept, oldest first.
pub fn entries() -> Vec<Entry> {
    ENTRIES
        .lock()
        .map(|e| e.iter().cloned().collect())
        .unwrap_or_default()
}

/// Everything kept as text, oldest first, one line each.
pub fn text() -> String {
    let lines: Vec<String> = entries().iter().map(Entry::line).collect();
    lines.join("\n")
}

/// How many entries have been added so far (also those since dropped).
pub fn count() -> u64 {
    COUNT.load(Ordering::Relaxed)
}

pub fn clear() {
    if let Ok(mut e) = ENTRIES.lock() {
        e.clear();
    }
    COUNT.fetch_add(1, Ordering::Relaxed);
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
            let level = match level {
                glib::LogLevel::Warning => Level::Warning,
                _ => Level::Error,
            };
            if !noise(&domain, &message) {
                record(level, &format!("{domain}: {}", no_addresses(&message)));
            }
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

/// GTK warnings only a developer can use: still on the terminal, but they
/// would bury everything else in the log. A widget that isn't laid out yet
/// is skipped for one frame.
fn noise(domain: &str, message: &str) -> bool {
    domain == "Gtk"
        && message.starts_with("Trying to snapshot")
        && message.ends_with("without a current allocation")
}

/// Without memory addresses ("GtkBox 0x555f8fda4fd0" → "GtkBox"), so the
/// same warning about several widgets folds into one entry.
fn no_addresses(message: &str) -> String {
    message
        .split(' ')
        .filter(|w| {
            !w.strip_prefix("0x")
                .is_some_and(|h| h.len() >= 6 && h.chars().all(|c| c.is_ascii_hexdigit()))
        })
        .collect::<Vec<_>>()
        .join(" ")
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
    fn developer_noise_stays_out_and_addresses_go() {
        let w = "Trying to snapshot GtkBox 0x555f8fda4fd0 without a current allocation";
        assert!(noise("Gtk", w));
        assert!(!noise("Gtk", "Failed to load the theme"));
        assert_eq!(
            no_addresses("GtkBox 0x555f8fda4fd0 is 0x2 wide"),
            "GtkBox is 0x2 wide"
        );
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
