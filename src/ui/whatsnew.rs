//! About → What's New: every release on a timeline, newest first, from the
//! AppStream metainfo (so About, Flathub and GNOME Software say the same).

use adw::prelude::*;
use gtk::glib;

use super::logview::{timeline, timeline_row};

/// As many releases as are told in full.
const RECENT: usize = 2;

#[derive(Debug, PartialEq)]
struct Release {
    version: String,
    /// "2026-12-06".
    date: String,
    summary: String,
    changes: Vec<String>,
}

/// What's New, in place of the plain text About shows. `metainfo` is the
/// AppStream XML.
pub fn page(metainfo: &str) -> gtk::Widget {
    let list = timeline("What’s New");
    let releases = releases(metainfo);
    let older = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    for (i, r) in releases.iter().enumerate() {
        // The latest are told in full, the rest when asked.
        if i >= RECENT {
            let row = adw::ExpanderRow::builder()
                .title(format!("Version {} · {}", r.version, long_date(&r.date)))
                .subtitle(glib::markup_escape_text(&r.summary))
                .build();
            let all = changes(r);
            all.set_margin_top(12);
            all.set_margin_bottom(12);
            all.set_margin_start(16);
            all.set_margin_end(16);
            row.add_row(
                &gtk::ListBoxRow::builder()
                    .activatable(false)
                    .child(&all)
                    .build(),
            );
            older.append(&row);
            continue;
        }
        let words = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .build();
        let head = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .build();
        head.append(&line(&format!("Version {}", r.version), &["title-4"]));
        head.append(&line(&long_date(&r.date), &["timeline-time"]));
        words.append(&head);
        if !r.summary.is_empty() {
            words.append(&line(&r.summary, &["heading"]));
        }
        words.append(&changes(r));
        let icon = if i == 0 {
            "starred-symbolic"
        } else {
            "object-select-symbolic"
        };
        let row = timeline_row(icon, &words);
        if i == 0 {
            row.row.add_css_class("now");
        }
        row.line.set_visible(i + 1 < releases.len().min(RECENT));
        list.append(&row.row);
    }
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .build();
    column.append(&list);
    if releases.len() > RECENT {
        column.append(&line("Earlier versions", &["caption-heading", "dim-label"]));
        column.append(&older);
    }
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(
            &adw::Clamp::builder()
                .maximum_size(560)
                .margin_top(8)
                .margin_bottom(24)
                .margin_start(24)
                .margin_end(24)
                .child(&column)
                .build(),
        )
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&scroll));
    view.upcast()
}

fn line(text: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .css_classes(classes.to_vec())
        .build()
}

/// What a release changed, one point each.
fn changes(r: &Release) -> gtk::Box {
    let all = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .build();
    for change in &r.changes {
        let row = gtk::Box::builder().spacing(8).build();
        let dot = line("•", &["dim-label", "release-change"]);
        dot.set_valign(gtk::Align::Start);
        dot.set_accessible_role(gtk::AccessibleRole::Presentation);
        row.append(&dot);
        let text = line(change, &["dim-label", "release-change"]);
        text.set_hexpand(true);
        row.append(&text);
        all.append(&row);
    }
    all
}

/// "2026-12-06" → "6 December 2026".
fn long_date(date: &str) -> String {
    let mut parts = date.splitn(3, '-').map(|p| p.parse::<i32>().ok());
    let mut next = || parts.next().flatten();
    let (Some(y), Some(m), Some(d)) = (next(), next(), next()) else {
        return date.into();
    };
    glib::DateTime::from_local(y, m, d, 12, 0, 0.0)
        .and_then(|t| t.format("%-d %B %Y"))
        .map_or_else(|_| date.into(), Into::into)
}

/// The releases in Raag's own metainfo. It's a file we write ourselves, with
/// a summary and a list in each release, so a few searches read it.
fn releases(xml: &str) -> Vec<Release> {
    between(xml, "<release ", "</release>")
        .into_iter()
        .map(|r| {
            let attr = |name: &str| {
                between(r, &format!("{name}=\""), "\"")
                    .first()
                    .map_or_else(String::new, |v| text(v))
            };
            Release {
                version: attr("version"),
                date: attr("date"),
                summary: between(r, "<p>", "</p>")
                    .first()
                    .map_or_else(String::new, |p| text(p)),
                changes: between(r, "<li>", "</li>").into_iter().map(text).collect(),
            }
        })
        .collect()
}

/// What's between each `open` and the `close` after it.
fn between<'a>(mut s: &'a str, open: &str, close: &str) -> Vec<&'a str> {
    let mut found = Vec::new();
    while let Some(i) = s.find(open) {
        s = &s[i + open.len()..];
        let Some(end) = s.find(close) else { break };
        found.push(&s[..end]);
        s = &s[end + close.len()..];
    }
    found
}

/// XML text as read: one space between words, and no entities.
fn text(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_is_read() {
        let xml = "<releases>\n<release version=\"1.2\" date=\"2026-12-06\"><description>\
            <p>Louder,\n   better.</p><ul><li>Rock &amp; roll</li><li>Two</li></ul>\
            </description></release></releases>";
        assert_eq!(
            releases(xml),
            [Release {
                version: "1.2".into(),
                date: "2026-12-06".into(),
                summary: "Louder, better.".into(),
                changes: vec!["Rock & roll".into(), "Two".into()],
            }]
        );
    }

    #[test]
    fn raags_own_notes_are_all_there() {
        let xml = include_str!("../../data/io.github.taara_apps.Raag.metainfo.xml.in");
        let all = releases(xml);
        assert_eq!(all.len(), xml.matches("<release ").count());
        for r in &all {
            assert!(!r.version.is_empty() && !r.date.is_empty());
            assert!(!r.changes.is_empty(), "{} says nothing", r.version);
            assert!(!r.changes.iter().any(|c| c.contains('<')));
        }
    }
}
