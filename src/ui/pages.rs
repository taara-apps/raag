//! Library pages: Home, Albums, Artists, Songs, Favourites, the album /
//! artist / mix detail pages and search results.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;

use super::common::{CoverThumb, label};
use super::icons::icon;
use super::widgets::*;
use crate::app::Ctx;

/// Scrolling page with the design's centered column.
fn page(max: i32, top: i32, spacing: i32) -> (gtk::ScrolledWindow, gtk::Box) {
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(spacing)
        .margin_top(top)
        .margin_bottom(56)
        .css_classes(["page-column"])
        .build();
    let clamp = adw::Clamp::builder()
        .maximum_size(max)
        .tightening_threshold(max)
        .child(&content)
        .build();
    let sw = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&clamp)
        .build();
    (sw, content)
}

/// The top of a song page (cover, title, buttons…), which scrolls along
/// as its list's header.
fn song_head(spacing: i32) -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(spacing)
        .margin_top(32)
        .margin_bottom(16)
        .build()
}

/// A page that's mostly songs. Only the rows on screen exist, so a mix of
/// hundreds of songs opens and scrolls like a short one; `head` scrolls
/// away above them.
fn song_page(
    ctx: &Rc<Ctx>,
    head: &gtk::Box,
    ids: Rc<Vec<i64>>,
    mode: RowMode,
    source: &str,
) -> adw::ClampScrollable {
    let list = SongListView::with_header(ctx, mode, source, head.upcast_ref());
    list.set_ids(ids.to_vec());
    let clamp = adw::ClampScrollable::builder()
        .maximum_size(960)
        .tightening_threshold(960)
        .child(&list.view)
        .build();
    // A list view starts at its first song, with the header above the
    // top: start at the very top once the page has its size instead.
    clamp.connect_vadjustment_notify(|c| {
        let Some(adj) = c.vadjustment() else { return };
        let id: Rc<std::cell::RefCell<Option<gtk::glib::SignalHandlerId>>> = Rc::default();
        let id2 = id.clone();
        let h = adj.connect_changed(move |a| {
            if a.upper() > a.page_size() {
                a.set_value(0.0);
                if let Some(h) = id2.borrow_mut().take() {
                    a.disconnect(h);
                }
            }
        });
        id.replace(Some(h));
    });
    clamp
}

fn scroller(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(child)
        .build()
}

fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

// ---------------------------------------------------------------- grids

pub struct GridPage {
    pub root: gtk::ScrolledWindow,
    kind: GridKind,
    albums: CardGrid<crate::library::Album>,
    artists: CardGrid<(String, Vec<i64>)>,
    mixes: CardGrid<crate::smart::Mix>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum GridKind {
    Albums,
    Artists,
    Mixes,
}

impl GridPage {
    pub fn new(ctx: &Rc<Ctx>, kind: GridKind) -> Rc<Self> {
        let c = ctx.clone();
        let albums = CardGrid::new(move || {
            let (card, c) = (AlbumCard::new(&c, 160), c.clone());
            let w = card.root.clone().upcast();
            (
                w,
                Box::new(move |a: &crate::library::Album| card.fill(&c, a, None))
                    as Box<dyn Fn(&_)>,
            )
        });
        let c = ctx.clone();
        let artists = CardGrid::new(move || {
            let (card, c) = (ArtistCard::new(&c, 128), c.clone());
            let w = card.root.clone().upcast();
            (
                w,
                Box::new(move |(name, ids): &(String, Vec<i64>)| card.fill(&c, name, ids))
                    as Box<dyn Fn(&_)>,
            )
        });
        let c = ctx.clone();
        let mixes = CardGrid::new(move || {
            let (card, c) = (MixCard::new(&c, 160), c.clone());
            let w = card.root.clone().upcast();
            (
                w,
                Box::new(move |m: &crate::smart::Mix| card.fill(&c, m)) as Box<dyn Fn(&_)>,
            )
        });
        let view: gtk::Widget = match kind {
            GridKind::Albums => albums.view.clone().upcast(),
            GridKind::Artists => artists.view.clone().upcast(),
            GridKind::Mixes => mixes.view.clone().upcast(),
        };
        // ClampScrollable keeps the grid virtual (it stays the scrolling child).
        let clamp = adw::ClampScrollable::builder()
            .maximum_size(1180)
            .tightening_threshold(1180)
            .child(&view)
            .build();
        let root = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&clamp)
            .build();
        Rc::new(GridPage {
            root,
            kind,
            albums,
            artists,
            mixes,
        })
    }

    pub fn refresh(&self, ctx: &Rc<Ctx>) {
        match self.kind {
            GridKind::Albums => {
                let albums = ctx.lib.borrow().albums.clone();
                self.albums.set_items(albums, |a, b| {
                    a.len() == b.len()
                        && a.iter()
                            .zip(b)
                            .all(|(x, y)| x.key == y.key && x.tracks == y.tracks)
                });
            }
            GridKind::Artists => {
                let artists: Vec<(String, Vec<i64>)> = ctx
                    .lib
                    .borrow()
                    .artists
                    .iter()
                    .map(|a| (a.name.clone(), a.tracks.clone()))
                    .collect();
                self.artists.set_items(artists, |a, b| a == b);
            }
            GridKind::Mixes => {
                let mixes = ctx.mixes.borrow().clone();
                self.mixes.set_items(mixes, |a, b| {
                    a.len() == b.len()
                        && a.iter()
                            .zip(b)
                            .all(|(x, y)| x.id == y.id && x.tracks == y.tracks)
                });
            }
        }
    }

    /// Off screen for a while: free the cards; `refresh` brings them back.
    pub fn unload(&self) {
        self.albums.clear();
        self.artists.clear();
        self.mixes.clear();
    }
}

// ---------------------------------------------------------------- song lists

pub struct ListPage {
    pub root: gtk::Widget,
    content: gtk::Box,
    favs: bool,
    /// Songs: the virtualized list's scroller.
    list_scroller: Option<gtk::ScrolledWindow>,
    list: Option<SongListView>,
}

impl ListPage {
    pub fn songs(ctx: &Rc<Ctx>) -> Rc<Self> {
        let content = gtk::Box::builder()
            .spacing(10)
            .margin_top(24)
            .margin_bottom(14)
            .build();
        // Play All and Shuffle scroll away with the songs, so on short
        // windows the list gets all the room.
        let list = SongListView::with_header(ctx, RowMode::Both, "All Songs", content.upcast_ref());
        let clamp = adw::ClampScrollable::builder()
            .maximum_size(960)
            .tightening_threshold(960)
            .child(&list.view)
            .build();
        let list_scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&clamp)
            .build();
        Rc::new(ListPage {
            root: list_scroller.clone().upcast(),
            content,
            favs: false,
            list_scroller: Some(list_scroller),
            list: Some(list),
        })
    }

    /// The scrolled area, to keep its position across refreshes.
    pub fn scroller(&self) -> Option<gtk::ScrolledWindow> {
        self.list_scroller
            .clone()
            .or_else(|| self.root.clone().downcast::<gtk::ScrolledWindow>().ok())
    }

    /// Off screen for a while: free the rows; `refresh` brings them back.
    pub fn unload(&self) {
        // Favourites' list replaces the content box in its scroller; Songs
        // has its own view.
        clear(&self.content);
        if self.favs
            && let Some(sw) = self.root.downcast_ref::<gtk::ScrolledWindow>()
        {
            sw.set_child(Some(&self.content));
        }
        if let Some(list) = &self.list {
            list.clear();
        }
    }

    pub fn favourites() -> Rc<Self> {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let root = scroller(&content);
        Rc::new(ListPage {
            root: root.upcast(),
            content,
            favs: true,
            list_scroller: None,
            list: None,
        })
    }

    pub fn refresh(&self, ctx: &Rc<Ctx>) {
        clear(&self.content);
        if self.favs {
            let ids = ctx.fav_ids();
            let Some(sw) = self.root.downcast_ref::<gtk::ScrolledWindow>() else {
                return;
            };
            if ids.is_empty() {
                let empty = adw::StatusPage::builder()
                    .title("No Favourites Yet")
                    .description("Select the heart next to any song to keep it here.")
                    .vexpand(true)
                    .build();
                let i = icon("heart", 96);
                i.add_css_class("dim-label");
                empty.set_child(Some(&i));
                self.content.append(&empty);
                sw.set_child(Some(&self.content));
                return;
            }
            let ids = Rc::new(ids);
            let art = gtk::Box::builder()
                .css_classes(["fav-hero"])
                .valign(gtk::Align::End)
                .build();
            art.set_size_request(200, 200);
            let h = icon("heart-filled", 76);
            h.set_hexpand(true);
            art.append(&h);
            let meta = format!("{} · {} min", plural(ids.len(), "song"), minutes(ctx, &ids));
            let head = song_head(28);
            head.append(&detail_header(
                ctx,
                art.upcast(),
                "Collection",
                "Favourites",
                None,
                &meta,
                ids.clone(),
                "Favourites",
                false,
            ));
            sw.set_child(Some(&song_page(
                ctx,
                &head,
                ids,
                RowMode::Both,
                "Favourites",
            )));
        } else {
            let mut tracks: Vec<(i64, i64)> = ctx
                .lib
                .borrow()
                .visible()
                .map(|t| (t.id, t.added_at))
                .collect();
            tracks.sort_by_key(|t| std::cmp::Reverse(t.1));
            let Some(list) = &self.list else { return };
            list.set_ids(tracks.into_iter().map(|(id, _)| id).collect());
            let bar = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            let play = pill(Some("play"), "Play All", false);
            let shuffle = pill(Some("shuffle"), "Shuffle", false);
            let (c, i) = (ctx.clone(), list.ids());
            play.connect_clicked(move |_| c.play_ids(i.to_vec(), 0, "All Songs"));
            let (c, i) = (ctx.clone(), list.ids());
            shuffle.connect_clicked(move |_| c.shuffle_ids(&i, "All Songs"));
            bar.append(&play);
            bar.append(&shuffle);
            self.content.append(&bar);
        }
    }
}

// ---------------------------------------------------------------- details

#[allow(clippy::too_many_arguments)]
fn detail_header(
    ctx: &Rc<Ctx>,
    art: gtk::Widget,
    kicker: &str,
    title: &str,
    link: Option<(String, Box<dyn Fn()>)>,
    meta: &str,
    ids: Rc<Vec<i64>>,
    source: &str,
    queue_btn: bool,
) -> gtk::Widget {
    let b = gtk::Box::builder()
        .spacing(28)
        .css_classes(["dhead"])
        .build();
    art.set_valign(gtk::Align::End);
    b.append(&art);
    let info = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .valign(gtk::Align::End)
        .hexpand(true)
        .build();
    info.append(&label(kicker, &["dim-label", "kicker"]));
    let t = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .wrap(true)
        .css_classes(["detail-title"])
        .build();
    info.append(&t);
    if let Some((text, f)) = link {
        let l = gtk::Button::builder()
            .label(&text)
            .css_classes(["flat", "link-btn"])
            .halign(gtk::Align::Start)
            .build();
        l.connect_clicked(move |_| f());
        info.append(&l);
    }
    info.append(&label(meta, &["dim-label", "caption-13"]));
    // Wraps onto a second line rather than widening the window.
    let buttons = adw::WrapBox::builder()
        .child_spacing(10)
        .line_spacing(10)
        .margin_top(14)
        .build();
    let play = pill(Some("play"), "Play", false);
    let (c, i, s) = (ctx.clone(), ids.clone(), source.to_string());
    play.connect_clicked(move |_| c.play_ids(i.to_vec(), 0, &s));
    let shuffle = pill(Some("shuffle"), "Shuffle", false);
    let (c, i, s) = (ctx.clone(), ids.clone(), source.to_string());
    shuffle.connect_clicked(move |_| c.shuffle_ids(&i, &s));
    buttons.append(&play);
    buttons.append(&shuffle);
    if queue_btn {
        let q = icon_button("add-queue", 16, "Add to queue", &["circular"]);
        q.set_size_request(44, 44);
        let (c, i, s) = (ctx.clone(), ids.clone(), source.to_string());
        q.connect_clicked(move |_| c.enqueue(&i, &s));
        buttons.append(&q);
    }
    info.append(&buttons);
    b.append(&info);
    // DetailHeader: below 550sp the art goes above the text, all centred.
    let (art, info, title, buttons) = (art.clone(), info.clone(), t.clone(), buttons.clone());
    on_width(&b, move |b, wide| {
        let Some(b) = b.downcast_ref::<gtk::Box>() else {
            return;
        };
        b.set_orientation(if wide {
            gtk::Orientation::Horizontal
        } else {
            gtk::Orientation::Vertical
        });
        b.set_spacing(if wide { 28 } else { 18 });
        let (align, x) = if wide {
            (gtk::Align::Fill, 0.0)
        } else {
            (gtk::Align::Center, 0.5)
        };
        art.set_halign(if wide {
            gtk::Align::Start
        } else {
            gtk::Align::Center
        });
        info.set_halign(align);
        let mut c = info.first_child();
        while let Some(w) = c {
            c = w.next_sibling();
            if let Some(l) = w.downcast_ref::<gtk::Label>() {
                l.set_xalign(x);
                l.set_justify(if wide {
                    gtk::Justification::Left
                } else {
                    gtk::Justification::Center
                });
            } else if w.is::<gtk::Button>() {
                w.set_halign(if wide {
                    gtk::Align::Start
                } else {
                    gtk::Align::Center
                });
            }
        }
        title.set_xalign(x);
        buttons.set_align(x);
    });
    b.upcast()
}

pub fn album_page(ctx: &Rc<Ctx>, key: &str) -> Option<(gtk::Widget, String, String)> {
    let a = ctx.lib.borrow().album(key)?.clone();
    let (sw, content) = page(960, 32, 28);
    let first = a
        .tracks
        .first()
        .and_then(|id| ctx.lib.borrow().get(*id).cloned())?;
    let cover = CoverThumb::new(220);
    cover.frame.add_css_class("hero-cover");
    cover.load(ctx, &first);
    let kind = if a.is_single { "Single" } else { "Album" };
    let kicker = match a.year {
        Some(y) => format!("{kind} · {y}"),
        None => kind.to_string(),
    };
    let ids = Rc::new(a.tracks.clone());
    let meta = format!(
        "{} · {} min · {}",
        plural(ids.len(), "song"),
        minutes(ctx, &ids),
        first.format()
    );
    let (c, artist) = (ctx.clone(), a.artist.clone());
    let link: Box<dyn Fn()> = Box::new(move || c.ui().show_artist(&c, &artist));
    let header = detail_header(
        ctx,
        cover.frame.upcast(),
        &kicker,
        &a.title,
        Some((a.artist.clone(), link)),
        &meta,
        ids.clone(),
        &a.title,
        true,
    );
    content.append(&header);
    content.append(&track_list(ctx, ids, RowMode::Album, &a.title));
    Some((sw.upcast(), a.title, a.artist))
}

pub fn artist_page(ctx: &Rc<Ctx>, name: &str) -> Option<(gtk::Widget, String, String)> {
    let artist = ctx.lib.borrow().artist(name)?.clone();
    let content = song_head(24);
    let cover = CoverThumb::new(180);
    cover.frame.add_css_class("round");
    cover.frame.add_css_class("hero-cover");
    if let Some(t) = artist
        .tracks
        .first()
        .and_then(|id| ctx.lib.borrow().get(*id).cloned())
    {
        cover.load(ctx, &t);
    }
    let albums: Vec<_> = {
        let lib = ctx.lib.borrow();
        lib.albums
            .iter()
            .filter(|a| a.tracks.iter().any(|id| artist.tracks.contains(id)))
            .cloned()
            .collect()
    };
    let kicker = match artist.collaborators.first() {
        Some((c, _)) => format!("Artist · often with {c}"),
        None => "Artist".into(),
    };
    let ids = Rc::new(artist.tracks.clone());
    let meta = format!(
        "{} · {} · {} min",
        plural(albums.len(), "release"),
        plural(ids.len(), "song"),
        minutes(ctx, &ids)
    );
    let header = detail_header(
        ctx,
        cover.frame.upcast(),
        &kicker,
        &artist.name,
        None,
        &meta,
        ids.clone(),
        &artist.name,
        false,
    );
    // Smart extra: radio from this artist and their collaborators.
    if let Some(buttons) = header
        .last_child()
        .and_then(|info| info.last_child())
        .and_downcast::<adw::WrapBox>()
    {
        let radio = pill(Some("radio"), "Radio", false);
        radio.set_tooltip_text(Some("This artist and their collaborators"));
        let (c, seed) = (ctx.clone(), artist.tracks[0]);
        radio.connect_clicked(move |_| c.start_radio(seed));
        buttons.append(&radio);
    }
    content.append(&header);
    content.append(&label("Releases", &["section-title-17"]));
    let g = grid(2);
    for a in &albums {
        g.append(&album_card(ctx, a, 148, a.year.map(|y| y.to_string())));
    }
    content.append(&g);
    content.append(&label("Songs", &["section-title-17"]));
    let sw = scroller(&song_page(
        ctx,
        &content,
        ids,
        RowMode::Artist,
        &artist.name,
    ));
    Some((sw.upcast(), artist.name.clone(), "Artist".into()))
}

/// A playlist you made: header with Play / Shuffle / More, then its songs,
/// which drag to reorder. Rebuilds itself when the playlist changes.
pub fn playlist_page(ctx: &Rc<Ctx>, id: i64) -> Option<(gtk::Widget, String, String)> {
    let pl = ctx.playlist(id)?;
    let (sw, content) = page(960, 32, 28);
    let fill = {
        let (c, content) = (ctx.clone(), content.clone());
        move || {
            clear(&content);
            let Some(pl) = c.playlist(id) else { return };
            let ids = Rc::new(c.playlist_ids(&pl));
            let art: gtk::Widget = if ids.is_empty() {
                let r = record_art(220);
                r.add_css_class("hero-cover");
                r
            } else {
                mosaic(&c, &ids, 220, &["hero-cover"]).upcast()
            };
            let meta = if ids.is_empty() {
                "No songs yet".to_string()
            } else {
                format!("{} · {} min", plural(ids.len(), "song"), minutes(&c, &ids))
            };
            let header = detail_header(
                &c,
                art,
                "Playlist",
                &pl.name,
                None,
                &meta,
                ids.clone(),
                &pl.name,
                true,
            );
            if let Some(buttons) = header
                .last_child()
                .and_then(|info| info.last_child())
                .and_downcast::<adw::WrapBox>()
            {
                let menu = gtk::gio::Menu::new();
                for (label, action) in [
                    ("Rename…", "app.playlist-rename"),
                    ("Delete Playlist", "app.playlist-delete"),
                ] {
                    let item = gtk::gio::MenuItem::new(Some(label), None);
                    item.set_action_and_target_value(Some(action), Some(&id.to_variant()));
                    menu.append_item(&item);
                }
                // Nothing to play yet.
                if ids.is_empty() {
                    let mut b = buttons.first_child();
                    while let Some(w) = b {
                        w.set_sensitive(false);
                        b = w.next_sibling();
                    }
                }
                let add = icon_button("plus", 16, "Add Songs…", &["circular"]);
                add.set_size_request(44, 44);
                let c2 = c.clone();
                add.connect_clicked(move |b| {
                    add_songs_dialog(&c2, id, b.upcast_ref());
                });
                buttons.append(&add);
                // A plain round button (a MenuButton wouldn't take the round style).
                let more = icon_button("menu", 16, "More", &["circular"]);
                more.set_size_request(44, 44);
                more.connect_clicked(move |b| {
                    let pop = gtk::PopoverMenu::from_model(Some(&menu));
                    pop.set_parent(b);
                    pop.connect_closed(|p| {
                        let p = p.clone();
                        gtk::glib::idle_add_local_once(move || p.unparent());
                    });
                    pop.popup();
                });
                buttons.append(&more);
            }
            content.append(&header);
            if ids.is_empty() {
                let hint = gtk::Label::builder()
                    .label("Pick songs from your library, or right-click any song and choose Add to Playlist.")
                    .css_classes(["dim-label"])
                    .halign(gtk::Align::Start)
                    .wrap(true)
                    .xalign(0.0)
                    .build();
                content.append(&hint);
                let add = pill(Some("plus"), "Add Songs…", false);
                add.set_halign(gtk::Align::Start);
                let c2 = c.clone();
                add.connect_clicked(move |b| {
                    add_songs_dialog(&c2, id, b.upcast_ref());
                });
                content.append(&add);
                return;
            }
            content.append(&playlist_songs(&c, id, &pl.name, ids));
        }
    };
    fill();
    ctx.watch_playlists(&sw, move |_| fill());
    Some((sw.upcast(), pl.name, "Playlist".into()))
}

/// Pick songs from the library to add to playlist `id`: search, then +
/// on each (it turns into a check). One toast at the end says how many.
pub fn add_songs_dialog(ctx: &Rc<Ctx>, id: i64, parent: &gtk::Widget) -> Option<adw::Dialog> {
    let pl = ctx.playlist(id)?;
    let dialog = adw::Dialog::builder()
        .title(format!("Add to “{}”", pl.name))
        .content_width(520)
        .content_height(640)
        .build();
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search your library")
        .hexpand(true)
        .build();
    let store = gtk::gio::ListStore::new::<gtk::glib::BoxedAnyObject>();
    let added = Rc::new(std::cell::Cell::new(0usize));
    // Each row's widgets and the song it shows, by list item.
    type Row = (
        CoverThumb,
        gtk::Label,
        gtk::Label,
        gtk::Button,
        Rc<std::cell::Cell<i64>>,
    );
    let rows: Rc<RefCell<std::collections::HashMap<usize, Row>>> = Rc::default();

    let factory = gtk::SignalListItemFactory::new();
    let (c, r, added_by_rows) = (ctx.clone(), rows.clone(), added.clone());
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let row = gtk::Box::builder()
            .spacing(12)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        let cover = CoverThumb::new(40);
        cover.frame.add_css_class("small");
        row.append(&cover.frame);
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        let title = label("", &["row-title"]);
        title.set_max_width_chars(1);
        let artist = label("", &["dim-label", "caption-13"]);
        artist.set_max_width_chars(1);
        text.append(&title);
        text.append(&artist);
        row.append(&text);
        let add = icon_button("plus", 16, "Add to Playlist", &["flat", "circular"]);
        row.append(&add);
        item.set_child(Some(&row));
        item.set_activatable(false);
        // The song this row shows, read when + is pressed.
        let song = Rc::new(std::cell::Cell::new(0i64));
        let (c2, s2, a2) = (c.clone(), song.clone(), add.clone());
        let added = added_by_rows.clone();
        add.connect_clicked(move |_| {
            if let Some((_, n)) = c2.add_to_playlist_quietly(id, &[s2.get()]) {
                added.set(added.get() + n);
            }
            show_added(&a2, true);
        });
        r.borrow_mut()
            .insert(item.as_ptr() as usize, (cover, title, artist, add, song));
    });
    let r = rows.clone();
    factory.connect_teardown(move |_, item| {
        r.borrow_mut().remove(&(item.as_ptr() as usize));
    });
    let c = ctx.clone();
    factory.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(obj) = item.item().and_downcast::<gtk::glib::BoxedAnyObject>() else {
            return;
        };
        let song = *obj.borrow::<i64>();
        let Some(t) = c.lib.borrow().get(song).cloned() else {
            return;
        };
        let rows = rows.borrow();
        let Some((cover, title, artist, add, current)) = rows.get(&(item.as_ptr() as usize)) else {
            return;
        };
        current.set(song);
        cover.load(&c, &t);
        title.set_label(&t.title);
        artist.set_label(&t.artist_line());
        let path = t.path.to_string_lossy().into_owned();
        show_added(add, c.playlist(id).is_some_and(|p| p.paths.contains(&path)));
    });
    fn show_added(b: &gtk::Button, done: bool) {
        if let Some(img) = b.child().and_downcast::<gtk::Image>() {
            super::icons::set_icon(&img, if done { "check" } else { "plus" });
        }
        b.set_sensitive(!done);
        b.set_tooltip_text(Some(if done {
            "In this playlist"
        } else {
            "Add to Playlist"
        }));
    }

    let fill = {
        let (c, store) = (ctx.clone(), store.clone());
        move |q: &str| {
            let q = crate::smart::search::Query::new(q);
            let lib = c.lib.borrow();
            let mut found: Vec<(f32, i64)> = lib
                .visible()
                .filter_map(|t| Some((t.search_score(&q)?, t.id)))
                .collect();
            // Closest first once something's typed; otherwise library order.
            if !q.is_empty() {
                found.sort_by(|a, b| b.0.total_cmp(&a.0));
            }
            let ids: Vec<gtk::glib::BoxedAnyObject> = found
                .into_iter()
                .map(|(_, id)| gtk::glib::BoxedAnyObject::new(id))
                .collect();
            store.splice(0, store.n_items(), &ids);
        }
    };
    fill("");
    search.connect_search_changed(move |e| fill(&e.text()));

    let view = gtk::ListView::builder()
        .model(&gtk::NoSelection::new(Some(store)))
        .factory(&factory)
        .css_classes(["navigation-sidebar", "add-songs"])
        .build();
    let sw = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&view)
        .build();
    let bar = gtk::Box::builder()
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    bar.append(&search);
    let tv = adw::ToolbarView::builder().content(&sw).build();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.add_top_bar(&bar);
    dialog.set_child(Some(&tv));
    dialog.set_focus(Some(&search));
    let c = ctx.clone();
    let name = pl.name.clone();
    dialog.connect_closed(move |_| match added.get() {
        0 => {}
        1 => c.ui().toast(&format!("Added a song to “{name}”")),
        n => c.ui().toast(&format!("Added {n} songs to “{name}”")),
    });
    dialog.present(Some(parent));
    Some(dialog)
}

/// The songs of a playlist: click to play from there, drag to reorder,
/// the × removes (with Undo).
fn playlist_songs(ctx: &Rc<Ctx>, id: i64, name: &str, ids: Rc<Vec<i64>>) -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["track-list", "playlist-list"])
        .build();
    let lib = ctx.lib.borrow();
    let paths: Rc<Vec<String>> = Rc::new(
        ids.iter()
            .filter_map(|i| lib.get(*i))
            .map(|t| t.path.to_string_lossy().into_owned())
            .collect(),
    );
    let reorder: Rc<dyn Fn(usize, usize)> = {
        let (c, paths) = (ctx.clone(), paths.clone());
        Rc::new(move |from, to| {
            if let (Some(a), Some(b)) = (paths.get(from), paths.get(to)) {
                c.move_in_playlist(id, a, b);
            }
        })
    };
    for (i, tid) in ids.iter().enumerate() {
        let Some(t) = lib.get(*tid) else { continue };
        let row_box = gtk::Box::builder()
            .spacing(12)
            .margin_start(10)
            .margin_end(8)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        let handle = icon("grip", 16);
        handle.add_css_class("drag-handle");
        handle.set_tooltip_text(Some("Drag to reorder"));
        row_box.append(&handle);
        let cover = CoverThumb::new(40);
        cover.frame.add_css_class("small");
        cover.load(ctx, t);
        row_box.append(&cover.frame);
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        let title = label(&t.title, &["row-title"]);
        title.set_max_width_chars(1);
        text.append(&title);
        let sub = label(
            &if t.is_single {
                t.artist_line()
            } else {
                format!("{} · {}", t.artist_line(), t.album)
            },
            &["dim-label", "caption-13"],
        );
        sub.set_max_width_chars(1);
        text.append(&sub);
        row_box.append(&text);
        row_box.append(&label(
            &super::common::fmt_time(t.duration_ms),
            &["dim-label", "caption-13", "numeric"],
        ));
        let rm = icon_button(
            "close",
            14,
            &format!("Remove {} from this playlist", t.title),
            &["flat", "circular", "ract"],
        );
        rm.set_size_request(32, 32);
        let (c, path) = (ctx.clone(), t.path.to_string_lossy().into_owned());
        rm.connect_clicked(move |_| c.remove_from_playlist(id, &path));
        row_box.append(&rm);
        let row = gtk::ListBoxRow::builder()
            .child(&row_box)
            .activatable(true)
            .build();
        attach_track_menu(&row, t);
        let tid = t.id;
        ctx.watch_now(&row, move |w, cur, _| {
            if cur == Some(tid) {
                w.add_css_class("current")
            } else {
                w.remove_css_class("current")
            }
        });
        make_draggable(&row, i, reorder.clone());
        list.append(&row);
    }
    drop(lib);
    let (c, name) = (ctx.clone(), name.to_string());
    list.connect_row_activated(move |_, row| {
        c.play_or_toggle(&ids, row.index().max(0) as usize, &name)
    });
    list
}

pub fn mix_page(ctx: &Rc<Ctx>, id: &str) -> Option<(gtk::Widget, String, String)> {
    let m = ctx.mixes.borrow().iter().find(|m| m.id == id)?.clone();
    let head = song_head(28);
    let art = mosaic(ctx, &m.tracks, 220, &["hero-cover"]);
    let ids = Rc::new(m.tracks.clone());
    let meta = format!("{} · {} min", plural(ids.len(), "song"), minutes(ctx, &ids));
    head.append(&detail_header(
        ctx,
        art.upcast(),
        "Mix · made from your downloads",
        &m.name,
        None,
        &meta,
        ids.clone(),
        &m.name,
        true,
    ));
    let sw = scroller(&song_page(ctx, &head, ids, RowMode::Both, &m.name));
    Some((sw.upcast(), m.name, "Mix".into()))
}

pub fn search_page(ctx: &Rc<Ctx>, query: &str) -> (gtk::Widget, usize) {
    let (sw, content) = page(1180, 24, 20);
    // Fuzzy, closest first (typos, missing spaces and accents forgiven).
    let q = crate::smart::search::Query::new(query);
    let (albums, ids) = {
        let lib = ctx.lib.borrow();
        let mut albums: Vec<(f32, &crate::library::Album)> = lib
            .albums
            .iter()
            .filter(|a| !a.is_single)
            .filter_map(|a| Some((q.score(&[(&a.title, 3.0), (&a.artist, 2.0)])?, a)))
            .collect();
        albums.sort_by(|a, b| b.0.total_cmp(&a.0));
        let albums: Vec<_> = albums
            .into_iter()
            .take(12)
            .map(|(_, a)| a.clone())
            .collect();
        let mut songs: Vec<(f32, i64)> = lib
            .visible()
            .filter_map(|t| Some((t.search_score(&q)?, t.id)))
            .collect();
        songs.sort_by(|a, b| b.0.total_cmp(&a.0));
        let ids: Vec<i64> = songs.into_iter().take(40).map(|(_, id)| id).collect();
        (albums, ids)
    };
    // Lyrics: songs not already found by name.
    let lyric_hits: Vec<(i64, String)> = ctx
        .search_lyrics(query, 30)
        .into_iter()
        .filter(|h| !ids.contains(&h.id))
        .take(20)
        .map(|h| (h.id, h.line))
        .collect();
    let n = albums.len() + ids.len() + lyric_hits.len();
    if n == 0 {
        let empty = adw::StatusPage::builder()
            .title("No Results Found")
            .description(format!(
                "Nothing in your library matches “{}”.",
                gtk::glib::markup_escape_text(query.trim())
            ))
            .vexpand(true)
            .build();
        let i = icon("search", 96);
        i.add_css_class("dim-label");
        empty.set_child(Some(&i));
        content.append(&empty);
        return (sw.upcast(), 0);
    }
    if !albums.is_empty() {
        content.append(&label("Albums", &["section-title-17"]));
        let g = grid(2);
        for a in &albums {
            g.append(&album_card(ctx, a, 148, None));
        }
        content.append(&g);
    }
    if !ids.is_empty() {
        let l = label("Songs", &["section-title-17"]);
        l.set_margin_top(8);
        content.append(&l);
        content.append(&track_list(
            ctx,
            Rc::new(ids),
            RowMode::Both,
            "Search Results",
        ));
    }
    if !lyric_hits.is_empty() {
        let l = label("In Lyrics", &["section-title-17"]);
        l.set_margin_top(8);
        content.append(&l);
        content.append(&lyric_list(ctx, lyric_hits, "Search Results"));
    }
    (sw.upcast(), n)
}

// ---------------------------------------------------------------- YouTube Music

/// A page that shows a spinner until its content arrives.
pub fn loading_page(text: &str) -> (gtk::ScrolledWindow, gtk::Box) {
    let (sw, content) = page(1180, 32, 24);
    let spin = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(80)
        .halign(gtk::Align::Center)
        .build();
    let sp = adw::Spinner::new();
    sp.set_size_request(32, 32);
    spin.append(&sp);
    spin.append(&label(text, &["dim-label"]));
    content.append(&spin);
    (sw, content)
}

fn show_error(content: &gtk::Box, what: &str, e: &str) {
    clear(content);
    let st = adw::StatusPage::builder()
        .title(format!("Couldn’t load {what}"))
        .description(gtk::glib::markup_escape_text(&format!(
            "YouTube Music didn’t answer: {e}"
        )))
        .vexpand(true)
        .build();
    let i = icon("globe", 96);
    i.add_css_class("dim-label");
    st.set_child(Some(&i));
    content.append(&st);
}

fn cover_key(key: Option<&(String, Option<String>)>) -> Option<&str> {
    key.map(|k| k.0.as_str())
}

fn yt_album_card(
    ctx: &Rc<Ctx>,
    a: &crate::online::AlbumRef,
    cover: Option<&str>,
    size: i32,
) -> gtk::Widget {
    let thumb = CoverThumb::new(size);
    thumb.frame.add_css_class("card-cover");
    thumb.load_key(ctx, cover);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 4);
    body.append(&thumb.frame);
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(1)
        .margin_top(6)
        .margin_start(2)
        .margin_end(2)
        .build();
    let t = label(&a.title, &["card-title"]);
    t.set_max_width_chars(1);
    text.append(&t);
    let sub = [a.artist.clone(), a.year.clone().unwrap_or_default()]
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let s = label(&sub, &["dim-label", "caption-13"]);
    s.set_max_width_chars(1);
    text.append(&s);
    body.append(&text);
    let b = gtk::Button::builder()
        .child(&body)
        .css_classes(["card-body", "flat"])
        .halign(gtk::Align::Start)
        .build();
    b.set_size_request(size, -1);
    let (c, id) = (ctx.clone(), a.browse_id.clone());
    b.connect_clicked(move |_| c.ui().show_online_album(&c, &id));
    let o = gtk::Overlay::builder()
        .css_classes(["card"])
        .halign(gtk::Align::Start)
        .build();
    o.set_child(Some(&b));
    o.upcast()
}

fn yt_artist_card(ctx: &Rc<Ctx>, a: &crate::online::ArtistRef, cover: Option<&str>) -> gtk::Widget {
    let thumb = CoverThumb::new(128);
    thumb.frame.add_css_class("round");
    thumb.frame.set_halign(gtk::Align::Center);
    thumb.load_key(ctx, cover);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
    body.append(&thumb.frame);
    let n = gtk::Label::builder()
        .label(&a.name)
        .css_classes(["card-title"])
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .max_width_chars(1)
        .build();
    body.append(&n);
    let b = gtk::Button::builder()
        .child(&body)
        .css_classes(["artist-card", "flat"])
        .build();
    b.set_size_request(150, -1);
    let (c, id) = (ctx.clone(), a.browse_id.clone());
    b.connect_clicked(move |_| c.ui().show_online_artist(&c, &id));
    b.upcast()
}

/// "Your Library | YouTube Music" results for a query.
pub async fn fill_online_search(ctx: &Rc<Ctx>, content: &gtk::Box, q: &str) -> Option<usize> {
    let ytm = ctx.ytm()?;
    let res = match ytm.search(q).await {
        Ok(r) => r,
        Err(e) => {
            show_error(content, "search results", &e);
            return Some(0);
        }
    };
    let ids = Rc::new(ctx.online_tracks(&res.songs).await);
    let urls: Vec<String> = res
        .albums
        .iter()
        .filter_map(|a| a.thumb.clone())
        .chain(res.artists.iter().filter_map(|a| a.thumb.clone()))
        .collect();
    let covers: std::collections::HashMap<String, (String, Option<String>)> =
        crate::online::fetch_covers(urls, ctx.paths.covers.clone())
            .recv()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(u, c)| Some((u, c?)))
            .collect();
    clear(content);
    let n = ids.len() + res.albums.len() + res.artists.len();
    if n == 0 {
        let st = adw::StatusPage::builder()
            .title("No Results Found")
            .description(format!(
                "YouTube Music has nothing for “{}”.",
                gtk::glib::markup_escape_text(q.trim())
            ))
            .vexpand(true)
            .build();
        content.append(&st);
        return Some(0);
    }
    if !ids.is_empty() {
        content.append(&heading(
            "Songs",
            Some("Click to stream · download to keep it offline"),
        ));
        content.append(&track_list(
            ctx,
            ids,
            RowMode::Both,
            &format!("“{}” on YouTube Music", q.trim()),
        ));
    }
    if !res.albums.is_empty() {
        let l = label("Albums", &["section-title-17"]);
        content.append(&l);
        let row = gtk::Box::builder().spacing(20).margin_bottom(8).build();
        for a in &res.albums {
            row.append(&yt_album_card(
                ctx,
                a,
                cover_key(a.thumb.as_ref().and_then(|u| covers.get(u))),
                160,
            ));
        }
        let sc = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .child(&row)
            .build();
        content.append(&sc);
    }
    if !res.artists.is_empty() {
        content.append(&label("Artists", &["section-title-17"]));
        let row = gtk::Box::builder().spacing(14).build();
        for a in &res.artists {
            row.append(&yt_artist_card(
                ctx,
                a,
                cover_key(a.thumb.as_ref().and_then(|u| covers.get(u))),
            ));
        }
        let sc = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .child(&row)
            .build();
        content.append(&sc);
    }
    Some(n)
}

/// An album, playlist or Liked Songs from YouTube Music.
pub async fn fill_online_collection(
    ctx: &Rc<Ctx>,
    content: &gtk::Box,
    coll: Result<crate::online::Collection, String>,
    kicker: &str,
) -> Option<(String, String)> {
    let coll = match coll {
        Ok(c) => c,
        Err(e) => {
            show_error(content, "this from YouTube Music", &e);
            return None;
        }
    };
    let ids = Rc::new(ctx.online_tracks(&coll.songs).await);
    let cover_url = coll
        .thumb
        .clone()
        .or_else(|| coll.songs.first().and_then(|s| s.thumb.clone()));
    let cover = ctx.online_cover(cover_url).await;
    clear(content);
    let art = CoverThumb::new(220);
    art.frame.add_css_class("hero-cover");
    art.set(cover.as_ref());
    let meta = format!(
        "{} · {} min{}",
        plural(ids.len(), "song"),
        minutes(ctx, &ids),
        if coll.subtitle.is_empty() {
            String::new()
        } else {
            format!(" · {}", coll.subtitle)
        }
    );
    let header = detail_header(
        ctx,
        art.frame.upcast(),
        kicker,
        &coll.title,
        None,
        &meta,
        ids.clone(),
        &coll.title,
        true,
    );
    if let Some(buttons) = header
        .last_child()
        .and_then(|info| info.last_child())
        .and_downcast::<adw::WrapBox>()
    {
        let videos: Vec<String> = coll.songs.iter().map(|s| s.video_id.clone()).collect();
        let missing = videos
            .iter()
            .filter(|v| ctx.dl_state(v) == crate::app::DlState::Available)
            .count();
        let dl = pill(
            Some("download"),
            if missing == 0 {
                "Downloaded"
            } else {
                "Download"
            },
            false,
        );
        dl.set_sensitive(missing > 0);
        dl.set_tooltip_text(Some(&format!(
            "Save {} to {}",
            plural(missing, "song"),
            ctx.music_root_label()
        )));
        let (c, title) = (ctx.clone(), coll.title.clone());
        dl.connect_clicked(move |b| {
            c.download(title.clone(), videos.clone());
            b.set_sensitive(false);
        });
        buttons.append(&dl);
    }
    content.append(&header);
    content.append(&track_list(ctx, ids, RowMode::Both, &coll.title));
    Some((coll.title, coll.subtitle))
}

pub async fn fill_online_artist(
    ctx: &Rc<Ctx>,
    content: &gtk::Box,
    browse_id: &str,
) -> Option<String> {
    let ytm = ctx.ytm()?;
    let a = match ytm.artist(browse_id).await {
        Ok(a) => a,
        Err(e) => {
            show_error(content, "this artist", &e);
            return None;
        }
    };
    let ids = Rc::new(ctx.online_tracks(&a.songs).await);
    let cover = ctx.online_cover(a.thumb.clone()).await;
    let urls: Vec<String> = a.albums.iter().filter_map(|x| x.thumb.clone()).collect();
    let covers: std::collections::HashMap<String, (String, Option<String>)> =
        crate::online::fetch_covers(urls, ctx.paths.covers.clone())
            .recv()
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(u, c)| Some((u, c?)))
            .collect();
    clear(content);
    let art = CoverThumb::new(180);
    art.frame.add_css_class("round");
    art.frame.add_css_class("hero-cover");
    art.set(cover.as_ref());
    let meta = format!(
        "{} · {}",
        plural(ids.len(), "top song"),
        plural(a.albums.len(), "release")
    );
    content.append(&detail_header(
        ctx,
        art.frame.upcast(),
        "Artist · YouTube Music",
        &a.name,
        None,
        &meta,
        ids.clone(),
        &a.name,
        true,
    ));
    if !ids.is_empty() {
        content.append(&label("Top songs", &["section-title-17"]));
        content.append(&track_list(ctx, ids, RowMode::Both, &a.name));
    }
    if !a.albums.is_empty() {
        content.append(&label("Releases", &["section-title-17"]));
        let g = grid(2);
        for al in &a.albums {
            g.append(&yt_album_card(
                ctx,
                al,
                cover_key(al.thumb.as_ref().and_then(|u| covers.get(u))),
                148,
            ));
        }
        content.append(&g);
    }
    Some(a.name)
}
