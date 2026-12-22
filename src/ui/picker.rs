//! PlaylistPicker: "Add to Playlist" for one or more songs. Each playlist
//! has a check (all the songs are in it), a partial check (some are) or
//! none; a click adds them or takes them out at once, with Undo. A search
//! field appears once there are more than eight playlists, and New
//! Playlist… makes one with the songs in it.

use std::rc::Rc;

use adw::prelude::*;

use crate::app::Ctx;

/// More playlists than this, and the picker gets a search field.
const SEARCH_FROM: usize = 8;

/// Show the playlist's state for the songs on its check.
fn paint(check: &gtk::CheckButton, (n, of): (usize, usize)) {
    check.set_inconsistent(n > 0 && n < of);
    check.set_active(of > 0 && n == of);
}

pub fn picker(ctx: &Rc<Ctx>, ids: &[i64]) -> gtk::Widget {
    let ids: Rc<Vec<i64>> = Rc::new(ids.to_vec());
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .width_request(260)
        .build();
    let lists = ctx.playlists.borrow().clone();
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search playlists")
        .visible(lists.len() > SEARCH_FROM)
        .build();
    root.append(&search);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["navigation-sidebar"])
        .build();
    let mut rows: Vec<(i64, gtk::CheckButton)> = Vec::new();
    for p in &lists {
        let check = gtk::CheckButton::builder()
            .label(&p.name)
            .can_focus(false)
            .can_target(false)
            .build();
        paint(&check, ctx.in_playlist(p.id, &ids));
        let row = gtk::ListBoxRow::builder().child(&check).build();
        row.set_widget_name(&p.name.to_lowercase());
        list.append(&row);
        rows.push((p.id, check));
    }
    // A click (or Enter) adds the songs, or takes them out.
    let (c, i) = (ctx.clone(), ids.clone());
    list.connect_row_activated(move |_, row| {
        let Some((id, check)) = rows.get(row.index().max(0) as usize) else {
            return;
        };
        c.toggle_in_playlist(*id, &i);
        paint(check, c.in_playlist(*id, &i));
    });
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .max_content_height(320)
        .propagate_natural_height(true)
        .child(&list)
        .visible(!lists.is_empty())
        .build();
    root.append(&scroll);
    let l = list.downgrade();
    search.connect_search_changed(move |s| {
        let q = s.text().to_lowercase();
        if let Some(l) = l.upgrade() {
            let mut row = l.first_child();
            while let Some(r) = row {
                r.set_visible(q.is_empty() || r.widget_name().contains(q.as_str()));
                row = r.next_sibling();
            }
        }
    });
    if !lists.is_empty() {
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    }
    let new = gtk::Button::builder()
        .label("New Playlist…")
        .css_classes(["text-button", "flat"])
        .build();
    let (c, i) = (ctx.clone(), ids.clone());
    new.connect_clicked(move |b| {
        if let Some(p) = b
            .ancestor(gtk::Popover::static_type())
            .and_downcast::<gtk::Popover>()
        {
            p.popdown();
        }
        c.app
            .activate_action("playlist-new-songs", Some(&i.to_variant()));
    });
    root.append(&new);
    root.upcast()
}
