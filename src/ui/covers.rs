//! An artist's picture: found by Raag, a picture from your files, or the
//! cover of one of their songs.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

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

/// What stands for the artist, as chosen in the dialog.
#[derive(Clone, PartialEq)]
enum Pick {
    Automatic,
    File(Vec<u8>),
    Cover(String),
}

/// Choose `name`'s picture.
pub fn choose(ctx: &Rc<Ctx>, name: &str) -> Option<adw::Dialog> {
    let songs: Vec<Track> = {
        let lib = ctx.lib.borrow();
        let artist = lib.artist(name)?;
        let ids = artist.tracks.iter();
        ids.filter_map(|id| lib.get(*id)).cloned().collect()
    };
    let covers = different(&songs);
    let dialog = adw::Dialog::builder()
        .title(format!("Picture for {name}"))
        .content_width(680)
        .build();
    let go = gtk::Button::builder()
        .label("Use Picture")
        .css_classes(["suggested-action", "text-button"])
        .sensitive(false)
        .build();
    let cancel = gtk::Button::with_label("Cancel");
    let picked: Rc<RefCell<Option<Pick>>> = Rc::default();

    // The three ways.
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    let group = gtk::CheckButton::new();
    let way = |title: &str, about: &str, art: &gtk::Widget| {
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle(about)
            .build();
        let radio = gtk::CheckButton::builder()
            .group(&group)
            .valign(gtk::Align::Center)
            .build();
        row.add_prefix(art);
        row.add_prefix(&radio);
        row.set_activatable_widget(Some(&radio));
        list.append(&row);
        (row, radio)
    };
    let circle = |icon: &str| {
        let i = gtk::Image::from_icon_name(icon);
        i.set_pixel_size(20);
        i.set_valign(gtk::Align::Center);
        i.add_css_class("way");
        i
    };
    let online = ctx.pref_bool("artist-photos") && ctx.ytm().is_some();
    let (_, automatic) = way(
        "Automatic",
        if online {
            "Their artist.jpg in your music folders, or their photo on YouTube Music"
        } else {
            "Their artist.jpg in your music folders, or a song’s cover"
        },
        circle("avatar-default-symbolic").upcast_ref(),
    );
    let mine = gtk::Stack::new();
    mine.add_named(&circle("audio-x-generic-symbolic"), Some("none"));
    let preview = adw::Avatar::new(48, None, false);
    mine.add_named(&preview, Some("picture"));
    let (row, file) = way(
        "From a picture",
        "A photo from your computer, cropped to a circle",
        mine.upcast_ref(),
    );
    file.set_sensitive(false);
    let browse = gtk::Button::builder()
        .label("Choose Picture…")
        .valign(gtk::Align::Center)
        .build();
    row.add_suffix(&browse);
    let shown = CoverThumb::new(48);
    shown.frame.add_css_class("round");
    shown.frame.set_valign(gtk::Align::Center);
    if let Some((t, _)) = covers.first() {
        shown.load(ctx, t);
    }
    let (_, from_song) = way(
        "From a song",
        if covers.is_empty() {
            "None of their songs has a cover"
        } else {
            "Any cover among their songs"
        },
        shown.frame.upcast_ref(),
    );
    from_song.set_sensitive(!covers.is_empty());

    // Every cover, once.
    let grid = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::Single)
        .homogeneous(true)
        .min_children_per_line(2)
        .max_children_per_line(5)
        .column_spacing(16)
        .row_spacing(16)
        .css_classes(["picture-grid"])
        .build();
    let mut keys = Vec::new();
    for (t, n) in &covers {
        let art = CoverThumb::new(96);
        art.frame.add_css_class("round");
        art.frame.set_halign(gtk::Align::Center);
        art.load(ctx, t);
        // The song's name, or the album's when several share the cover.
        let title = if *n == 1 || t.album.is_empty() {
            &t.title
        } else {
            &t.album
        };
        let b = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .build();
        b.append(&art.frame);
        let words = label(title, &["dim-label", "caption"]);
        words.set_xalign(0.5);
        words.set_max_width_chars(1);
        words.set_hexpand(true);
        b.append(&words);
        let child = gtk::FlowBoxChild::builder()
            .child(&b)
            .tooltip_text(title.as_str())
            .build();
        child.update_property(&[gtk::accessible::Property::Label(title)]);
        grid.append(&child);
        keys.push(t.cover_key.clone().unwrap_or_default());
    }

    let set = {
        let (picked, go) = (picked.clone(), go.downgrade());
        Rc::new(move |p: Option<Pick>| {
            if let Some(go) = go.upgrade() {
                go.set_sensitive(p.is_some());
            }
            picked.replace(p);
        })
    };
    let (s, g) = (set.clone(), grid.downgrade());
    automatic.connect_toggled(move |r| {
        if r.is_active() {
            if let Some(g) = g.upgrade() {
                g.unselect_all();
            }
            s(Some(Pick::Automatic));
        }
    });
    let picture: Rc<RefCell<Vec<u8>>> = Rc::default();
    let (s, g, p) = (set.clone(), grid.downgrade(), picture.clone());
    file.connect_toggled(move |r| {
        if r.is_active() {
            if let Some(g) = g.upgrade() {
                g.unselect_all();
            }
            s(Some(Pick::File(p.borrow().clone())));
        }
    });
    // The first cover, unless one is chosen already.
    let g = grid.downgrade();
    from_song.connect_toggled(move |r| {
        if let Some(g) = g.upgrade()
            && r.is_active()
            && g.selected_children().is_empty()
            && let Some(c) = g.child_at_index(0)
        {
            g.select_child(&c);
        }
    });
    let (s, r) = (set, from_song.downgrade());
    grid.connect_selected_children_changed(move |g| {
        let Some(at) = g.selected_children().first().map(|c| c.index()) else {
            return;
        };
        if let Some(key) = keys.get(at.max(0) as usize) {
            if let Some(r) = r.upgrade() {
                r.set_active(true);
            }
            s(Some(Pick::Cover(key.clone())));
        }
    });
    let (c, n) = (ctx.clone(), name.to_string());
    browse.connect_clicked(move |b| {
        let (c, n, picture) = (c.clone(), n.clone(), picture.clone());
        let (file, mine, preview) = (file.clone(), mine.clone(), preview.clone());
        let parent = b.root().and_downcast::<gtk::Window>();
        glib::spawn_future_local(async move {
            let Some(bytes) = picture_file(&c, parent.as_ref(), &n).await else {
                return;
            };
            let Ok(texture) = gdk::Texture::from_bytes(&glib::Bytes::from(&bytes)) else {
                return c.ui().toast("Couldn’t read that picture");
            };
            preview.set_custom_image(Some(&texture));
            mine.set_visible_child_name("picture");
            picture.replace(bytes);
            file.set_sensitive(true);
            // Chosen again when it was the one already.
            file.set_active(false);
            file.set_active(true);
        });
    });

    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(16)
        .margin_top(8)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .build();
    column.append(&list);
    column.append(&grid);
    let sw = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(560)
        .child(&column)
        .build();
    let view = adw::ToolbarView::builder().content(&sw).build();
    view.add_top_bar(&adw::HeaderBar::new());
    view.add_bottom_bar(&super::window::dialog_buttons(&cancel, &go));
    dialog.set_child(Some(&view));

    let d = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(d) = d.upgrade() {
            d.close();
        }
    });
    let (c, d, name) = (ctx.clone(), dialog.downgrade(), name.to_string());
    go.connect_clicked(move |_| {
        let Some(pick) = picked.take() else { return };
        if let Some(d) = d.upgrade() {
            d.close();
        }
        match pick {
            Pick::Automatic => c.find_artist_again(&name),
            Pick::Cover(key) => c.use_song_cover(&name, &key),
            Pick::File(bytes) => {
                let (c, name) = (c.clone(), name.clone());
                glib::spawn_future_local(async move { c.use_artist_image(&name, bytes).await });
            }
        }
    });
    dialog.present(Some(&ctx.ui().window));
    Some(dialog)
}

/// A picture from the person's files.
async fn picture_file(ctx: &Ctx, parent: Option<&gtk::Window>, name: &str) -> Option<Vec<u8>> {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("Pictures"));
    for kind in ["image/jpeg", "image/png", "image/webp"] {
        filter.add_mime_type(kind);
    }
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let chooser = gtk::FileDialog::builder()
        .title(format!("Choose a Picture of {name}"))
        .modal(true)
        .filters(&filters)
        .default_filter(&filter)
        .build();
    let file = chooser.open_future(parent).await.ok()?;
    match file.load_bytes_future().await {
        Ok((bytes, _)) => Some(bytes.to_vec()),
        Err(e) => {
            ctx.ui().toast(&format!("Couldn’t open the picture: {e}"));
            None
        }
    }
}
