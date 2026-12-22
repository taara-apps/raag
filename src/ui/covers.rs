//! "Use a Song’s Cover": every cover among an artist's songs, to choose
//! which one stands for the artist.

use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;

use super::common::{CoverThumb, label};
use crate::app::Ctx;
use crate::library::Track;

/// One song for each different cover, with how many songs have it.
fn different(songs: &[Track]) -> Vec<(&Track, usize)> {
    let mut seen = HashSet::new();
    songs
        .iter()
        .filter_map(|t| {
            let key = t.cover_key.as_ref()?;
            let n = songs.iter().filter(|x| x.cover_key.as_ref() == Some(key));
            seen.insert(key).then(|| (t, n.count()))
        })
        .collect()
}

/// The covers of `name`'s songs; choosing one closes the dialog.
pub fn choose(ctx: &Rc<Ctx>, name: &str) -> Option<adw::Dialog> {
    let songs: Vec<Track> = {
        let lib = ctx.lib.borrow();
        let artist = lib.artist(name)?;
        let ids = artist.tracks.iter();
        ids.filter_map(|id| lib.get(*id)).cloned().collect()
    };
    let covers = different(&songs);
    if covers.is_empty() {
        ctx.ui().toast(&format!("No song by “{name}” has a cover"));
        return None;
    }
    let grid = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(2)
        .max_children_per_line(4)
        .column_spacing(12)
        .row_spacing(16)
        .valign(gtk::Align::Start)
        .margin_start(16)
        .margin_end(16)
        .margin_top(8)
        .margin_bottom(24)
        .css_classes(["card-grid"])
        .build();
    let dialog = adw::Dialog::builder()
        .title(format!("Choose a Cover for {name}"))
        .content_width(600)
        .content_height(600)
        .build();
    for (t, n) in covers {
        let art = CoverThumb::new(120);
        art.load(ctx, t);
        // The song's name, or the album's when several share the cover.
        let (title, about) = match n {
            1 => (&t.title, t.artist_line()),
            _ if t.album.is_empty() => (&t.title, format!("and {} more", n - 1)),
            _ => (&t.album, format!("{n} songs")),
        };
        let b = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .build();
        b.append(&art.frame);
        let words = [
            label(title, &["card-title"]),
            label(&about, &["dim-label", "caption"]),
        ];
        for l in &words {
            l.set_max_width_chars(1);
            l.set_hexpand(true);
            b.append(l);
        }
        let button = gtk::Button::builder()
            .child(&b)
            .halign(gtk::Align::Center)
            .tooltip_text(title.as_str())
            .css_classes(["flat", "card-body"])
            .build();
        let (c, d, name) = (ctx.clone(), dialog.downgrade(), name.to_string());
        let key = t.cover_key.clone().unwrap_or_default();
        button.connect_clicked(move |_| {
            c.use_song_cover(&name, &key);
            if let Some(d) = d.upgrade() {
                d.close();
            }
        });
        grid.append(&button);
    }
    let sw = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&grid)
        .build();
    let view = adw::ToolbarView::builder().content(&sw).build();
    view.add_top_bar(&adw::HeaderBar::new());
    dialog.set_child(Some(&view));
    dialog.present(Some(&ctx.ui().window));
    Some(dialog)
}
