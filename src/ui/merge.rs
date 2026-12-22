//! Merge artists: show one artist's songs under another, or under the
//! singers they work with (for composers and producers). It only changes how
//! Raag shows them; the files and their tags stay as they are.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use super::common::CoverThumb;
use super::widgets::plural;
use crate::app::Ctx;

/// As many found artists as are listed at once.
const MOST: usize = 50;

fn list() -> gtk::ListBox {
    gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .valign(gtk::Align::Start)
        .build()
}

fn heading(text: &str) -> gtk::Label {
    let l = super::common::label(text, &["heading"]);
    l.set_accessible_role(gtk::AccessibleRole::Heading);
    l
}

/// An artist to choose: their picture, name and what's known about them.
fn artist_row(ctx: &Rc<Ctx>, name: &str, about: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(glib::markup_escape_text(name))
        .subtitle(about)
        .activatable(true)
        .build();
    let cover = CoverThumb::new(32);
    cover.frame.add_css_class("round");
    cover.frame.set_valign(gtk::Align::Center);
    let first = {
        let lib = ctx.lib.borrow();
        lib.artist(name)
            .and_then(|a| a.tracks.first())
            .and_then(|id| lib.get(*id).cloned())
    };
    if let Some(t) = first {
        ctx.show_artist_picture(&cover, name, Some(&t));
    }
    row.add_prefix(&cover.frame);
    row
}

/// As tall as what's in it, up to a point.
fn dialog(title: &str, content: &gtk::Widget, top: Option<&gtk::Widget>) -> adw::Dialog {
    let sw = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(520)
        .child(content)
        .build();
    let view = adw::ToolbarView::builder().content(&sw).build();
    view.add_top_bar(&adw::HeaderBar::new());
    if let Some(top) = top {
        view.add_top_bar(top);
    }
    adw::Dialog::builder()
        .title(title)
        .content_width(520)
        .child(&view)
        .build()
}

fn column() -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(16)
        .margin_start(24)
        .margin_end(24)
        .margin_top(8)
        .margin_bottom(24)
        .build()
}

/// Merge `name` with another artist: the ones they work with first, or any
/// other by searching.
pub fn open(ctx: &Rc<Ctx>, name: &str) -> Option<adw::Dialog> {
    let artist = ctx.lib.borrow().artist(name)?.clone();
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search artists")
        .hexpand(true)
        .build();
    let bar = gtk::Box::builder().css_classes(["dialog-search"]).build();
    bar.append(&search);
    let content = column();
    let about = gtk::Label::builder()
        .label(format!(
            "{}’s songs will show under the artist you choose. Your files stay as they are.",
            artist.name
        ))
        .css_classes(["dim-label"])
        .wrap(true)
        .xalign(0.0)
        .build();
    content.append(&about);
    // Filled again for each search.
    let found = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(16)
        .build();
    content.append(&found);
    let dialog = dialog(
        &format!("Merge “{}”", artist.name),
        content.upcast_ref(),
        Some(bar.upcast_ref()),
    );

    // Who's chosen: None for nobody yet, Some(None) for "Not a singer".
    let into: Rc<RefCell<Option<Option<String>>>> = Rc::default();
    let go = gtk::Button::builder()
        .css_classes(["suggested-action", "text-button"])
        .build();
    let cancel = gtk::Button::with_label("Cancel");
    let say = {
        let (go, into) = (go.downgrade(), into.clone());
        move || {
            let Some(go) = go.upgrade() else { return };
            let into = into.borrow();
            go.set_sensitive(into.is_some());
            go.set_label(&match into.as_ref() {
                Some(Some(name)) => format!("Merge Into {name}"),
                Some(None) => "Show Under the Singers".into(),
                None => "Merge".into(),
            });
        }
    };
    say();
    if let Some(view) = dialog.child().and_downcast::<adw::ToolbarView>() {
        view.add_bottom_bar(&super::window::dialog_buttons(&cancel, &go));
    }
    let d = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(d) = d.upgrade() {
            d.close();
        }
    });
    let (c, d, from, chosen) = (
        ctx.clone(),
        dialog.downgrade(),
        artist.name.clone(),
        into.clone(),
    );
    go.connect_clicked(move |_| {
        let Some(into) = chosen.take() else { return };
        if let Some(d) = d.upgrade() {
            d.close();
        }
        c.merge_artist(&from, into.as_deref());
    });

    let fill = {
        let (c, artist) = (ctx.clone(), artist.clone());
        move |q: &str| {
            while let Some(w) = found.first_child() {
                found.remove(&w);
            }
            // The first of the group; the rest join it.
            let group = gtk::CheckButton::new();
            let choose = |row: &adw::ActionRow, who: Option<String>| {
                let radio = gtk::CheckButton::builder()
                    .group(&group)
                    .valign(gtk::Align::Center)
                    .active(into.borrow().as_ref() == Some(&who))
                    .build();
                row.add_prefix(&radio);
                row.set_activatable_widget(Some(&radio));
                let (into, say) = (into.clone(), say.clone());
                radio.connect_toggled(move |r| {
                    if r.is_active() {
                        into.replace(Some(who.clone()));
                        say();
                    }
                });
            };
            let q = q.trim();
            if q.is_empty() {
                if artist.collaborators.is_empty() {
                    let none = gtk::Label::builder()
                        .label(
                            "They have no songs with other artists. Search for the one you want.",
                        )
                        .css_classes(["dim-label"])
                        .wrap(true)
                        .xalign(0.0)
                        .build();
                    found.append(&none);
                    return;
                }
                let apart = list();
                let row = adw::ActionRow::builder()
                    .title("Not a singer")
                    .subtitle("Show each song under the others on it. Songs that name nobody else stay here.")
                    .activatable(true)
                    .build();
                choose(&row, None);
                apart.append(&row);
                found.append(&apart);
                found.append(&heading("Works with"));
                let l = list();
                for (name, n) in artist.collaborators.iter().take(MOST) {
                    let row = artist_row(&c, name, &format!("{} together", plural(*n, "song")));
                    choose(&row, Some(name.clone()));
                    l.append(&row);
                }
                found.append(&l);
                return;
            }
            let matches = matching(&c, q, &artist.name);
            if matches.is_empty() {
                found.append(&super::common::label(
                    "No artist by that name in your library.",
                    &["dim-label"],
                ));
                return;
            }
            let l = list();
            for (name, n) in matches {
                let row = artist_row(&c, &name, &plural(n, "song"));
                choose(&row, Some(name));
                l.append(&row);
            }
            found.append(&l);
        }
    };
    fill("");
    search.connect_search_changed(move |e| fill(&e.text()));
    dialog.set_focus(Some(&search));
    dialog.present(Some(&ctx.ui().window));
    Some(dialog)
}

/// Artists whose name has `q` in it (names that start with it first), but
/// not `but`: (name, how many songs).
fn matching(ctx: &Ctx, q: &str, but: &str) -> Vec<(String, usize)> {
    let q = q.to_lowercase();
    let lib = ctx.lib.borrow();
    let mut out: Vec<(bool, String, usize)> = lib
        .artists
        .iter()
        .filter(|a| a.name != but)
        .filter_map(|a| {
            let at = a.name.to_lowercase().find(&q)?;
            Some((at > 0, a.name.clone(), a.tracks.len()))
        })
        .collect();
    // The library has them by song count, which this keeps.
    out.sort_by_key(|a| a.0);
    out.into_iter()
        .take(MOST)
        .map(|(_, name, n)| (name, n))
        .collect()
}

/// Smart Merge: everyone who looks like a composer or producer rather than a
/// singer, ticked; what stays ticked is merged into the singers.
pub fn smart(ctx: &Rc<Ctx>) -> Option<adw::Dialog> {
    let found = ctx.lib.borrow().likely_musicians();
    if found.is_empty() {
        ctx.ui().toast("Every artist has songs of their own");
        return None;
    }
    let content = column();
    let about = gtk::Label::builder()
.label("These are never alone on a song or named first, so they’re probably composers and producers. Their songs will show under the singers instead. Guest singers can end up here too: untick the ones you want to keep. Your files stay as they are.")
        .css_classes(["dim-label"])
        .wrap(true)
        .xalign(0.0)
        .build();
    content.append(&about);
    let l = list();
    let checks: Rc<Vec<(String, gtk::CheckButton)>> = Rc::new(
        found
            .into_iter()
            .map(|(name, n, with)| {
                let mut singers = with.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
                if with.len() > 3 {
                    singers.push_str(&format!(" and {} more", with.len() - 3));
                }
                let about = format!("{} with {singers}", plural(n, "song"));
                let row = artist_row(ctx, &name, &glib::markup_escape_text(&about));
                let check = gtk::CheckButton::builder()
                    .active(true)
                    .valign(gtk::Align::Center)
                    .build();
                row.add_prefix(&check);
                row.set_activatable_widget(Some(&check));
                l.append(&row);
                (name, check)
            })
            .collect(),
    );
    content.append(&l);
    let dialog = dialog("Smart merge", content.upcast_ref(), None);
    let go = gtk::Button::builder()
        .css_classes(["suggested-action", "text-button"])
        .build();
    let cancel = gtk::Button::builder().label("Cancel").build();
    let foot = gtk::Box::builder()
        .spacing(8)
        .css_classes(["dialog-foot"])
        .build();
    // Easier to tick a few than to untick a hundred.
    let all = gtk::Button::builder()
        .label("Untick All")
        .css_classes(["flat", "text-button"])
        .hexpand(true)
        .halign(gtk::Align::Start)
        .build();
    let c = checks.clone();
    all.connect_clicked(move |b| {
        let on = c.iter().all(|c| !c.1.is_active());
        for (_, check) in c.iter() {
            check.set_active(on);
        }
        b.set_label(if on { "Untick All" } else { "Tick All" });
    });
    foot.append(&all);
    foot.append(&cancel);
    foot.append(&go);
    if let Some(view) = dialog.child().and_downcast::<adw::ToolbarView>() {
        view.add_bottom_bar(&foot);
    }
    let count = {
        let (checks, go) = (Rc::downgrade(&checks), go.downgrade());
        move || {
            if let (Some(checks), Some(go)) = (checks.upgrade(), go.upgrade()) {
                let n = checks.iter().filter(|c| c.1.is_active()).count();
                go.set_sensitive(n > 0);
                go.set_label(&match n {
                    1 => "Merge 1 Artist".to_string(),
                    n => format!("Merge {n} Artists"),
                });
            }
        }
    };
    count();
    for (_, check) in checks.iter() {
        let count = count.clone();
        check.connect_toggled(move |_| count());
    }
    let d = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(d) = d.upgrade() {
            d.close();
        }
    });
    let (c, d) = (ctx.clone(), dialog.downgrade());
    go.connect_clicked(move |_| {
        let names = checks
            .iter()
            .filter(|c| c.1.is_active())
            .map(|c| c.0.clone())
            .collect();
        if let Some(d) = d.upgrade() {
            d.close();
        }
        c.merge_musicians(names);
    });
    dialog.present(Some(&ctx.ui().window));
    Some(dialog)
}

/// Everyone who was merged, to take them apart again.
pub fn manage(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>) {
    let content = column();
    let l = list();
    for (name, into) in ctx.db.artist_merges() {
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&name))
            .subtitle(glib::markup_escape_text(&match &into {
                Some(into) => format!("Shows under {into}"),
                None => "Not a singer: shows under the others on each song".into(),
            }))
            .build();
        let apart = gtk::Button::builder()
            .label("Separate")
            .valign(gtk::Align::Center)
            .build();
        let (c, r) = (ctx.clone(), row.downgrade());
        apart.connect_clicked(move |_| {
            c.separate_artist(&name);
            if let Some(r) = r.upgrade() {
                r.set_visible(false);
            }
        });
        row.add_suffix(&apart);
        l.append(&row);
    }
    content.append(&l);
    dialog("Merged artists", content.upcast_ref(), None).present(Some(parent));
}
