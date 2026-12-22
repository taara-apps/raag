//! Preferences → Log: what happened lately as a timeline, newest first. Each
//! entry has an icon in a circle on a line, what happened, and when. A
//! message too long for its line opens with a click or Enter.

use adw::prelude::*;
use gtk::{glib, pango};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use crate::log::{Entry, Level};

/// How many entries show at first; Show Older brings the rest.
const FIRST: usize = 30;

struct Row {
    id: u64,
    entry: Entry,
    row: gtk::ListBoxRow,
    text: gtk::Label,
    time: gtk::Label,
    line: gtk::Box,
    arrow: gtk::Image,
}

pub struct LogView {
    pub root: gtk::Box,
    list: gtk::ListBox,
    older: gtk::Button,
    rows: RefCell<VecDeque<Row>>,
    limit: Cell<usize>,
    /// `log::count()` when it was last filled.
    shown: Cell<u64>,
}

impl LogView {
    pub fn new() -> Rc<Self> {
        let list = timeline("Log");
        let nothing = gtk::Label::builder()
            .label("Nothing yet")
            .margin_top(16)
            .margin_bottom(24)
            .css_classes(["dim-label"])
            .build();
        list.set_placeholder(Some(&nothing));
        let older = gtk::Button::builder()
            .label("Show Older")
            .halign(gtk::Align::Center)
            .css_classes(["text-button", "flat"])
            .visible(false)
            .build();
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .build();
        root.append(&list);
        root.append(&older);
        let view = Rc::new(Self {
            root,
            list,
            older,
            rows: RefCell::default(),
            limit: Cell::new(FIRST),
            shown: Cell::new(u64::MAX),
        });

        let v = Rc::downgrade(&view);
        view.list.connect_row_activated(move |_, row| {
            if let Some(v) = v.upgrade() {
                v.toggle(row.index());
            }
        });
        let v = Rc::downgrade(&view);
        view.older.connect_clicked(move |_| {
            if let Some(v) = v.upgrade() {
                v.limit.set(usize::MAX);
                v.empty();
                v.fill();
            }
        });
        // Filled when it's opened, then kept up to date while it's showing.
        let v = Rc::downgrade(&view);
        view.root.connect_map(move |root| {
            let Some(v) = v.upgrade() else { return };
            v.fill();
            for r in v.rows.borrow().iter() {
                r.time.set_label(&time_line(&r.entry));
            }
            let (v, root) = (Rc::downgrade(&v), root.downgrade());
            glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
                let Some(v) = v.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if !root.upgrade().is_some_and(|r| r.is_mapped()) {
                    return glib::ControlFlow::Break;
                }
                v.fill();
                v.mark_long();
                glib::ControlFlow::Continue
            });
        });
        view
    }

    fn empty(&self) {
        self.list.remove_all();
        self.rows.borrow_mut().clear();
        self.shown.set(u64::MAX);
    }

    /// Bring the rows in line with the log: new ones on top, dropped ones gone.
    pub fn fill(&self) {
        let n = crate::log::count();
        if self.shown.replace(n) == n {
            return;
        }
        let entries = crate::log::entries();
        let limit = self.limit.get();
        let from = entries.len().saturating_sub(limit);
        let keep = &entries[from..];
        let oldest = keep.first().map_or(u64::MAX, |e| e.id);
        let mut rows = self.rows.borrow_mut();
        while rows.back().is_some_and(|r| r.id < oldest) {
            if let Some(r) = rows.pop_back() {
                self.list.remove(&r.row);
            }
        }
        for e in keep {
            match rows.front_mut() {
                Some(top) if e.id < top.id => {}
                Some(top) if e.id == top.id => {
                    top.entry = e.clone();
                    top.time.set_label(&time_line(e));
                }
                _ => {
                    let row = build(e);
                    self.list.prepend(&row.row);
                    rows.push_front(row);
                }
            }
        }
        // The line joins entries, so the last one has none.
        let last = rows.len().saturating_sub(1);
        for (i, r) in rows.iter().enumerate() {
            r.line.set_visible(i < last);
        }
        self.older.set_visible(from > 0);
    }

    /// Rows whose text is cut off can be opened, and show it with an arrow.
    fn mark_long(&self) {
        for r in self.rows.borrow().iter() {
            let open = r.text.ellipsize() == pango::EllipsizeMode::None;
            let long = open || r.text.layout().is_ellipsized();
            if r.row.is_activatable() != long {
                r.row.set_activatable(long);
                r.arrow.set_visible(long);
            }
        }
    }

    fn toggle(&self, index: i32) {
        let rows = self.rows.borrow();
        let Some(r) = usize::try_from(index).ok().and_then(|i| rows.get(i)) else {
            return;
        };
        let open = r.text.ellipsize() == pango::EllipsizeMode::None;
        r.text.set_wrap(!open);
        r.text.set_ellipsize(if open {
            pango::EllipsizeMode::End
        } else {
            pango::EllipsizeMode::None
        });
        r.text.set_single_line_mode(open);
        r.arrow.set_icon_name(Some(if open {
            "pan-down-symbolic"
        } else {
            "pan-up-symbolic"
        }));
        r.row
            .update_state(&[gtk::accessible::State::Expanded(Some(!open))]);
    }
}

/// A list whose rows are joined by a line (What's New has one too).
pub fn timeline(name: &str) -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .valign(gtk::Align::Start)
        .css_classes(["timeline"])
        .build();
    list.update_property(&[gtk::accessible::Property::Label(name)]);
    list
}

/// One event: its icon in a circle on the line, and `words` beside it.
pub struct TimelineRow {
    pub row: gtk::ListBoxRow,
    pub content: gtk::Box,
    pub icon: gtk::Image,
    /// Down to the next event: hidden on the last one.
    pub line: gtk::Box,
}

pub fn timeline_row(icon: &str, words: &gtk::Box) -> TimelineRow {
    let icon = gtk::Image::builder()
        .icon_name(icon)
        .css_classes(["timeline-icon"])
        .build();
    let line = gtk::Box::builder()
        .vexpand(true)
        .halign(gtk::Align::Center)
        .css_classes(["timeline-line"])
        .build();
    let track = gtk::Box::new(gtk::Orientation::Vertical, 0);
    track.append(&icon);
    track.append(&line);
    words.set_hexpand(true);
    words.set_margin_top(3);
    words.set_margin_bottom(24);
    let content = gtk::Box::builder().spacing(16).build();
    content.append(&track);
    content.append(words);
    let row = gtk::ListBoxRow::builder()
        .child(&content)
        .activatable(false)
        .build();
    TimelineRow {
        row,
        content,
        icon,
        line,
    }
}

fn build(e: &Entry) -> Row {
    let text = gtk::Label::builder()
        .label(plain(&e.message))
        .xalign(0.0)
        .wrap_mode(pango::WrapMode::WordChar)
        .ellipsize(pango::EllipsizeMode::End)
        .single_line_mode(true)
        .css_classes(["timeline-title"])
        .build();
    let time = gtk::Label::builder()
        .label(time_line(e))
        .xalign(0.0)
        .css_classes(["timeline-time"])
        .build();
    let words = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(1)
        .build();
    words.append(&text);
    words.append(&time);
    let arrow = gtk::Image::builder()
        .icon_name("pan-down-symbolic")
        .valign(gtk::Align::Start)
        .visible(false)
        .css_classes(["dim-label"])
        .build();
    let on = timeline_row(icon_for(e), &words);
    if e.level != Level::Info {
        on.icon
            .update_property(&[gtk::accessible::Property::Label("Problem")]);
    }
    on.content.append(&arrow);
    Row {
        id: e.id,
        entry: e.clone(),
        row: on.row,
        text,
        time,
        line: on.line,
        arrow,
    }
}

/// The message as a sentence of its own: "toast: " is only for the copied
/// text, and it starts with a capital.
fn plain(message: &str) -> String {
    let message = message.strip_prefix("toast: ").unwrap_or(message);
    let mut chars = message.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// "8:12 AM", "Yesterday at 6:02 PM · 12 times", "18 November".
fn time_line(e: &Entry) -> String {
    let when = super::window::when(e.at);
    let when = when
        .strip_prefix("today at ")
        .or_else(|| when.strip_prefix("on "))
        .unwrap_or(&when);
    let when = plain(when);
    match e.times {
        0 | 1 => when,
        n => format!("{when} · {n} times"),
    }
}

fn icon_for(e: &Entry) -> &'static str {
    let text = e.message.strip_prefix("toast: ").unwrap_or(&e.message);
    let is_toast = text.len() != e.message.len();
    let starts = |words: &[&str]| words.iter().any(|w| text.starts_with(w));
    if e.level != Level::Info || starts(&["Couldn", "Can’t", "Can't"]) {
        "dialog-warning-symbolic"
    } else if starts(&[
        "Checked the music",
        "added music",
        "removed music",
        "rebuilding",
    ]) {
        "folder-music-symbolic"
    } else if starts(&["listened", "downloaded", "upgraded", "dropped music"]) {
        "audio-x-generic-symbolic"
    } else if starts(&["playlist"]) {
        "view-list-symbolic"
    } else if is_toast {
        "object-select-symbolic"
    } else {
        "dialog-information-symbolic"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(level: Level, message: &str) -> Entry {
        Entry {
            id: 0,
            at: 0,
            level,
            message: message.into(),
            times: 1,
        }
    }

    #[test]
    fn messages_read_as_sentences() {
        assert_eq!(plain("toast: Added to queue"), "Added to queue");
        assert_eq!(plain("élan: missing"), "Élan: missing");
        assert_eq!(plain(""), "");
    }

    #[test]
    fn problems_get_the_warning_icon() {
        let icon = |level, text| icon_for(&entry(level, text));
        assert_eq!(icon(Level::Error, "x"), "dialog-warning-symbolic");
        assert_eq!(
            icon(Level::Info, "toast: Couldn’t save"),
            "dialog-warning-symbolic"
        );
        assert_eq!(
            icon(Level::Info, "toast: Added to queue"),
            "object-select-symbolic"
        );
        assert_eq!(icon(Level::Info, "hello"), "dialog-information-symbolic");
    }
}
