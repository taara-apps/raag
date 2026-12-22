//! Search's filter chips and the searches made before.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;

use super::common::label;
use super::widgets::icon_button;
use crate::app::Ctx;

const SETTING: &str = "recent-searches";
/// How many searches are remembered.
const KEPT: usize = 8;

/// What search shows: everything, or one kind of thing.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Filter {
    #[default]
    All,
    Songs,
    Albums,
    Artists,
    Lyrics,
}

/// The chips under the search field. One is always chosen.
pub struct Chips {
    pub root: gtk::ScrolledWindow,
    all: gtk::ToggleButton,
    now: Rc<Cell<Filter>>,
}

impl Chips {
    /// `changed` runs when another chip is chosen.
    pub fn new(changed: impl Fn() + 'static) -> Self {
        let row = gtk::Box::builder().spacing(8).build();
        let now: Rc<Cell<Filter>> = Rc::default();
        let changed: Rc<dyn Fn()> = Rc::new(changed);
        let mut all: Option<gtk::ToggleButton> = None;
        for (filter, name) in [
            (Filter::All, "All"),
            (Filter::Songs, "Songs"),
            (Filter::Albums, "Albums"),
            (Filter::Artists, "Artists"),
            (Filter::Lyrics, "Lyrics"),
        ] {
            let b = gtk::ToggleButton::builder()
                .label(name)
                .css_classes(["chip"])
                .active(filter == Filter::All)
                .build();
            b.set_group(all.as_ref());
            let (now, changed) = (now.clone(), changed.clone());
            b.connect_toggled(move |b| {
                if b.is_active() && now.replace(filter) != filter {
                    changed();
                }
            });
            row.append(&b);
            all.get_or_insert(b);
        }
        let root = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hscrollbar_policy(gtk::PolicyType::External)
            .child(&row)
            .visible(false)
            .build();
        Chips {
            root,
            all: all.expect("the first chip"),
            now,
        }
    }

    pub fn filter(&self) -> Filter {
        self.now.get()
    }

    /// Back to All, for the next search.
    pub fn reset(&self) {
        self.all.set_active(true);
    }

    /// Test tour: choose a chip by its name.
    #[cfg(feature = "devtools")]
    pub fn debug_choose(&self, name: &str) {
        let mut c = self.all.parent().and_then(|row| row.first_child());
        while let Some(w) = c {
            c = w.next_sibling();
            if let Ok(b) = w.downcast::<gtk::ToggleButton>()
                && b.label().as_deref() == Some(name)
            {
                b.set_active(true);
            }
        }
    }
}

/// `list` with `query` first. A search typed further ("moo", then "moon")
/// takes the place of its beginning.
fn with(list: &[String], query: &str) -> Vec<String> {
    let query = query.trim();
    let low = query.to_lowercase();
    if low.is_empty() {
        return list.to_vec();
    }
    let mut out = vec![query.to_string()];
    for (i, old) in list.iter().enumerate() {
        let o = old.to_lowercase();
        if o != low && !(i == 0 && low.starts_with(&o)) {
            out.push(old.clone());
        }
    }
    out.truncate(KEPT);
    out
}

pub fn recent(ctx: &Ctx) -> Vec<String> {
    ctx.prefs.strv(SETTING)
}

fn save(ctx: &Ctx, list: &[String]) {
    let list: Vec<&str> = list.iter().map(String::as_str).collect();
    ctx.prefs.set_strv(SETTING, &list);
}

/// Remember a search that found something.
pub fn remember(ctx: &Ctx, query: &str) {
    let before = recent(ctx);
    let now = with(&before, query);
    if now != before {
        save(ctx, &now);
    }
}

/// Forget some searches, with Undo. `again` fills the page anew.
fn forget(ctx: &Rc<Ctx>, left: Vec<String>, said: &str, again: &Rc<dyn Fn()>) {
    let before = recent(ctx);
    save(ctx, &left);
    again();
    let toast = adw::Toast::builder()
        .title(gtk::glib::markup_escape_text(said))
        .button_label("Undo")
        .build();
    let (c, again) = (ctx.clone(), again.clone());
    toast.connect_button_clicked(move |_| {
        save(&c, &before);
        again();
    });
    ctx.ui().add_toast(toast);
}

/// The page before you type: what you looked for lately. `pick` searches
/// for one of them.
pub fn recent_page(
    ctx: &Rc<Ctx>,
    pick: Rc<dyn Fn(&str)>,
    again: Rc<dyn Fn()>,
) -> gtk::ScrolledWindow {
    let (sw, content) = super::pages::page(640, 24, 8);
    let list = recent(ctx);
    let head = gtk::Box::builder().spacing(8).build();
    let h = label("Recent searches", &["section-title"]);
    h.set_hexpand(true);
    h.set_accessible_role(gtk::AccessibleRole::Heading);
    head.append(&h);
    let clear = gtk::Button::builder()
        .label("Clear")
        .css_classes(["flat"])
        .valign(gtk::Align::Center)
        .build();
    let (c, a) = (ctx.clone(), again.clone());
    clear.connect_clicked(move |_| forget(&c, Vec::new(), "Recent searches cleared", &a));
    head.append(&clear);
    content.append(&head);
    let rows = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["recent-list"])
        .build();
    for q in &list {
        let line = gtk::Box::builder().spacing(12).margin_start(12).build();
        let clock = gtk::Image::from_icon_name("preferences-system-time-symbolic");
        clock.add_css_class("dim-label");
        line.append(&clock);
        let name = label(q, &["row-title"]);
        name.set_hexpand(true);
        line.append(&name);
        let gone = icon_button("close", 16, &format!("Forget “{q}”"), &["flat", "circular"]);
        gone.set_margin_top(4);
        gone.set_margin_bottom(4);
        gone.set_margin_end(4);
        let (c, a, q2) = (ctx.clone(), again.clone(), q.clone());
        gone.connect_clicked(move |_| {
            let left = recent(&c).into_iter().filter(|x| *x != q2).collect();
            forget(&c, left, &format!("“{q2}” forgotten"), &a);
        });
        line.append(&gone);
        rows.append(&gtk::ListBoxRow::builder().child(&line).build());
    }
    rows.connect_row_activated(move |_, row| {
        if let Some(q) = list.get(row.index().max(0) as usize) {
            pick(q);
        }
    });
    content.append(&rows);
    sw
}

#[cfg(test)]
mod tests {
    use super::{KEPT, with};

    fn list(words: &[&str]) -> Vec<String> {
        words.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_latest_search_comes_first_and_once() {
        assert_eq!(with(&list(&["b", "Moon"]), " moon "), list(&["moon", "b"]));
        assert_eq!(with(&list(&["b"]), "  "), list(&["b"]));
        // Typed further: the beginning wasn't a search of its own.
        assert_eq!(with(&list(&["moo", "mo"]), "moon"), list(&["moon", "mo"]));
        let many: Vec<String> = (0..KEPT).map(|i| format!("old {i}")).collect();
        let now = with(&many, "new");
        assert_eq!((now.len(), now[0].as_str()), (KEPT, "new"));
    }
}
