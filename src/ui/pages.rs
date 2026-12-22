//! Library pages: Home, Albums, Artists, Songs, Favourites, the album /
//! artist / mix detail pages and search results.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;

use super::common::{CoverThumb, label};
use super::icons::icon;
use super::reorder::Reorder;
use super::search::Filter;
use super::widgets::*;
use crate::app::Ctx;

/// How wide a page's content gets on a very wide window, with the space at
/// its sides.
const WIDTH: i32 = 1192;

/// Scrolling page with the design's centered column.
pub fn page(max: i32, top: i32, spacing: i32) -> (gtk::ScrolledWindow, gtk::Box) {
    new_page();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(spacing)
        .margin_top(top)
        .margin_bottom(48)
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
        .margin_top(24)
        .margin_bottom(32)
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
        .maximum_size(WIDTH)
        .tightening_threshold(WIDTH)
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
    letters: std::cell::OnceCell<Rc<super::letters::Letters>>,
}

/// Albums: choose several and play or queue all their songs.
impl super::selection::Selectable for GridPage {
    fn set_selecting(&self, on: bool) {
        self.albums.set_selecting(on);
    }

    fn select_all(&self) {
        self.albums.selection().select_all();
    }

    fn selected_songs(&self) -> Vec<i64> {
        let items = self.albums.items();
        self.albums
            .chosen()
            .into_iter()
            .filter_map(|i| items.get(i))
            .flat_map(|a| a.tracks.iter().copied())
            .collect()
    }

    fn n_selected(&self) -> u32 {
        self.albums.selection().selection().size() as u32
    }

    fn on_changed(&self, f: Box<dyn Fn(u32)>) {
        self.albums
            .selection()
            .connect_selection_changed(move |m, _, _| f(m.selection().size() as u32));
    }

    #[cfg(feature = "devtools")]
    fn choose(&self, positions: &[u32]) {
        for p in positions {
            self.albums.selection().select_item(*p, false);
        }
    }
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
            let (card, c) = (AlbumCard::new(&c, 200), c.clone());
            let (w, resize) = (card.root.clone().upcast(), card.resizer());
            (
                w,
                Box::new(move |a: &crate::library::Album| card.fill(&c, a, None))
                    as Box<dyn Fn(&_)>,
                resize,
            )
        });
        let c = ctx.clone();
        let artists = CardGrid::new(move || {
            let (card, c) = (ArtistCard::new(&c, 200), c.clone());
            let (w, resize) = (card.root.clone().upcast(), card.resizer());
            (
                w,
                Box::new(move |(name, ids): &(String, Vec<i64>)| card.fill(&c, name, ids))
                    as Box<dyn Fn(&_)>,
                resize,
            )
        });
        let c = ctx.clone();
        let mixes = CardGrid::new(move || {
            let (card, c) = (MixCard::new(&c, 200), c.clone());
            let (w, resize) = (card.root.clone().upcast(), card.resizer());
            (
                w,
                Box::new(move |m: &crate::smart::Mix| card.fill(&c, m)) as Box<dyn Fn(&_)>,
                resize,
            )
        });
        let view: gtk::Widget = match kind {
            GridKind::Albums => albums.view.clone().upcast(),
            GridKind::Artists => artists.view.clone().upcast(),
            GridKind::Mixes => mixes.view.clone().upcast(),
        };
        // The covers use the whole window, like Home's shelves.
        let root = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&view)
            .build();
        let page = Rc::new(GridPage {
            root,
            kind,
            albums,
            artists,
            mixes,
            letters: Default::default(),
        });
        let me = Rc::downgrade(&page);
        page.root.hadjustment().connect_page_size_notify(move |_| {
            // Not while GTK is in the middle of laying the page out.
            let me = me.clone();
            gtk::glib::idle_add_local_once(move || {
                if let Some(p) = me.upgrade() {
                    let width = p.root.width();
                    p.albums.fit(width);
                    p.artists.fit(width);
                    p.mixes.fit(width);
                }
            });
        });
        page
    }

    /// Albums, which are in order of name: letters down the side.
    pub fn with_letters(self: &Rc<Self>) -> gtk::Widget {
        let me = Rc::downgrade(self);
        let letters = super::letters::Letters::new(&self.root, move |at| {
            let Some(me) = me.upgrade() else { return };
            if at < me.albums.items().len() as u32 {
                // From below, so its row lands at the top.
                let a = me.root.vadjustment();
                a.set_value(a.upper());
                me.albums
                    .view
                    .scroll_to(at, gtk::ListScrollFlags::NONE, None);
            }
        });
        let root = letters.root.clone();
        let _ = self.letters.set(letters);
        root
    }

    /// Test tour: press a letter.
    #[cfg(feature = "devtools")]
    pub fn debug_letter(&self) {
        if let Some(l) = self.letters.get() {
            l.debug_press();
        }
    }

    fn set_letters(&self) {
        if let Some(l) = self.letters.get() {
            l.set(self.albums.items().iter().map(|a| a.title.clone()));
        }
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
                self.set_letters();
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
    list: Option<Rc<SongListView>>,
    /// Songs on wide windows: the sortable table (TrackList), with its own
    /// Play All / Shuffle above it.
    table: Option<Rc<super::tracktable::TrackTable>>,
    views: Option<gtk::Stack>,
}

impl ListPage {
    pub fn songs(ctx: &Rc<Ctx>) -> Rc<Self> {
        let content = gtk::Box::builder().margin_top(8).margin_bottom(24).build();
        // Play All and Shuffle scroll away with the songs, so on short
        // windows the list gets all the room.
        let list = Rc::new(SongListView::with_header(
            ctx,
            RowMode::Both,
            "All Songs",
            content.upcast_ref(),
        ));
        let clamp = adw::ClampScrollable::builder()
            .maximum_size(WIDTH)
            .tightening_threshold(WIDTH)
            .child(&list.view)
            .build();
        let list_scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&clamp)
            .build();
        // Wide: columns, sortable. Narrow: the two-line list above.
        let table = super::tracktable::TrackTable::new(ctx, "All Songs", "songs-sort");
        let bar = gtk::Box::builder()
            .spacing(8)
            .margin_top(24)
            .margin_bottom(24)
            .css_classes(["page-edge"])
            .build();
        table.letters.root.add_css_class("table-page");
        let play = pill(Some("play"), "Play All", true);
        play.add_css_class("lg");
        let (c, t) = (ctx.clone(), Rc::downgrade(&table));
        play.connect_clicked(move |_| {
            if let Some(t) = t.upgrade() {
                c.play_ids(t.ids(), 0, "All Songs");
            }
        });
        let shuffle = pill(Some("shuffle"), "Shuffle", false);
        let (c, t) = (ctx.clone(), Rc::downgrade(&table));
        shuffle.connect_clicked(move |_| {
            if let Some(t) = t.upgrade() {
                c.shuffle_ids(&t.ids(), "All Songs");
            }
        });
        bar.append(&play);
        bar.append(&shuffle);
        let wide = gtk::Box::new(gtk::Orientation::Vertical, 0);
        wide.append(&bar);
        wide.append(&table.letters.root);
        // Sized by the view showing, not the larger of the two.
        let views = gtk::Stack::builder()
            .vexpand(true)
            .vhomogeneous(false)
            .hhomogeneous(false)
            .build();
        views.add_named(&wide, Some("table"));
        views.add_named(&list_scroller, Some("list"));
        on_width(&views, |v, wide| {
            if let Some(v) = v.downcast_ref::<gtk::Stack>() {
                v.set_visible_child_name(if wide { "table" } else { "list" });
            }
        });
        // GTK first shows the list at its first song; Play All, above it,
        // should be the first thing you see.
        let seen = std::cell::Cell::new(false);
        list_scroller.connect_map(move |sw| {
            if seen.replace(true) {
                return;
            }
            let sw = sw.downgrade();
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(50), move || {
                if let Some(sw) = sw.upgrade() {
                    sw.vadjustment().set_value(0.0);
                }
            });
        });
        Rc::new(ListPage {
            root: views.clone().upcast(),
            content,
            favs: false,
            list_scroller: Some(list_scroller),
            list: Some(list),
            table: Some(table),
            views: Some(views),
        })
    }

    /// Test tour: sort the table by a column.
    #[cfg(feature = "devtools")]
    pub fn sort_by(&self, column: &str, descending: bool) {
        if let Some(t) = &self.table {
            t.sort_by(column, descending);
        }
    }

    /// While choosing, what to do with the songs is in the bar below: the
    /// buttons above the table make way.
    pub fn choosing(&self, on: bool) {
        if let Some(bar) = self
            .views
            .as_ref()
            .and_then(|v| v.child_by_name("table"))
            .and_then(|t| t.first_child())
        {
            bar.set_visible(!on);
        }
        if let Some(t) = &self.table {
            t.letters.root.set_margin_top(if on { 24 } else { 0 });
        }
    }

    /// Tell `f` the count whenever what's chosen changes.
    pub fn on_selection_changed(&self, f: Rc<dyn Fn(u32)>) {
        use super::selection::Selectable;
        if let Some(t) = &self.table {
            let f = f.clone();
            t.on_changed(Box::new(move |n| f(n)));
        }
        if let Some(l) = &self.list {
            l.on_changed(Box::new(move |n| f(n)));
        }
    }

    /// Where songs are chosen: the table, or the list on phones.
    pub fn selectable(&self) -> Option<Rc<dyn super::selection::Selectable>> {
        let (views, table, list) = (
            self.views.as_ref()?,
            self.table.as_ref()?,
            self.list.as_ref()?,
        );
        Some(if views.visible_child_name().as_deref() == Some("table") {
            table.clone() as Rc<dyn super::selection::Selectable>
        } else {
            list.clone() as Rc<dyn super::selection::Selectable>
        })
    }

    /// Both scrolled areas, whichever is showing.
    pub fn scrollers(&self) -> Vec<gtk::ScrolledWindow> {
        let table = self.table.as_ref().map(|t| t.root.clone());
        self.list_scroller.iter().cloned().chain(table).collect()
    }

    /// Album column only where there's room for it.
    pub fn set_roomy(&self, roomy: bool) {
        if let Some(t) = &self.table {
            t.set_roomy(roomy);
        }
    }

    /// The scrolled area showing, to keep its position across refreshes.
    pub fn scroller(&self) -> Option<gtk::ScrolledWindow> {
        if let (Some(views), Some(t)) = (&self.views, &self.table)
            && views.visible_child_name().as_deref() == Some("table")
        {
            return Some(t.root.clone());
        }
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
        if let Some(t) = &self.table {
            t.clear();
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
            table: None,
            views: None,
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
                let empty = super::steps::Steps::new(
                    Some("emote-love-symbolic"),
                    "No favourites yet",
                    "The songs you like, all in one place.",
                    &[
                        "Find a song you love",
                        "Select the heart next to it",
                        "Come back here to play them all",
                    ],
                );
                let find = pill(Some("search"), "Search", true);
                find.set_action_name(Some("app.search"));
                empty.add_button(&find);
                self.content.append(&empty.root);
                sw.set_child(Some(&self.content));
                return;
            }
            let ids = Rc::new(ids);
            let art = gtk::Box::builder()
                .css_classes(["fav-hero"])
                .valign(gtk::Align::End)
                .build();
            art.set_size_request(ART, ART);
            let h = icon("heart-filled", 72);
            h.set_hexpand(true);
            art.append(&h);
            let meta = format!(
                "{} · {}",
                plural(ids.len(), "song"),
                total_length(ctx, &ids)
            );
            let head = song_head(24);
            let header = detail_header(
                ctx,
                art.upcast(),
                "Collection",
                "Favourites",
                None,
                &meta,
                ids.clone(),
                "Favourites",
                header_menu(ctx, ids.clone(), vec![]),
            );
            // On phones its ⋮ is in the header bar, which it shares with the
            // other sections (see `Ui::sync_title`).
            for b in IN_BAR.take() {
                on_width(&b, |b, wide| b.set_visible(wide));
            }
            head.append(&header.root);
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
            let ids: Vec<i64> = tracks.into_iter().map(|(id, _)| id).collect();
            if let Some(t) = &self.table {
                t.set_ids(ctx, &ids);
            }
            list.set_ids(ids);
            // Phones: half the width each.
            let bar = gtk::Box::builder()
                .spacing(12)
                .homogeneous(true)
                .hexpand(true)
                .build();
            let play = pill(Some("play"), "Play All", true);
            play.add_css_class("lg");
            let shuffle = pill(Some("shuffle"), "Shuffle", false);
            shuffle.add_css_class("lg");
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

/// Favourites' ⋮, for its header bar on phones.
pub fn favourites_menu(ctx: &Rc<Ctx>) -> Option<gtk::gio::Menu> {
    header_menu(ctx, Rc::new(ctx.fav_ids()), vec![])?()
}

/// The ⋮ menu of a header for a set of songs (album, mix, artist,
/// playlist): the album menu for your files, the songs menu for streams.
fn header_menu(
    ctx: &Rc<Ctx>,
    ids: Rc<Vec<i64>>,
    artists: Vec<String>,
) -> Option<Rc<dyn Fn() -> Option<gtk::gio::Menu>>> {
    let c = ctx.clone();
    Some(Rc::new(move || {
        let lib = c.lib.borrow();
        let first = ids.first().and_then(|id| lib.get(*id).cloned());
        if first.as_ref().is_some_and(|t| !t.is_online()) {
            Some(super::menus::album(&ids, &artists, first.as_ref()))
        } else {
            let tracks: Vec<crate::library::Track> =
                ids.iter().filter_map(|id| lib.get(*id).cloned()).collect();
            Some(super::menus::songs(&tracks, super::menus::Place::default()))
        }
    }))
}

/// The cover at the top of a page, on wide windows and phones.
const ART: i32 = 200;
const ART_PHONE: i32 = 180;

/// The top of an album, mix or playlist: its picture, words and buttons.
struct Header {
    root: gtk::Box,
    buttons: gtk::Box,
    shuffle: gtk::Button,
}

impl Header {
    /// Another button, before More, which comes last everywhere.
    fn add(&self, b: &impl IsA<gtk::Widget>) {
        let mut after: gtk::Widget = self.shuffle.clone().upcast();
        while let Some(next) = after.next_sibling() {
            if next.is::<gtk::MenuButton>() {
                break;
            }
            after = next;
        }
        self.buttons.insert_child_after(b, Some(&after));
    }
}

thread_local! {
    /// What the page being made has for its header bar on phones, from the
    /// end (see `in_bar`, and `Ui::push`, which takes it).
    static IN_BAR: RefCell<Vec<gtk::Widget>> = const { RefCell::new(Vec::new()) };
}

/// On phones, this button of a page goes in its header bar.
fn in_bar(b: &impl IsA<gtk::Widget>) {
    IN_BAR.with(|l| l.borrow_mut().push(b.clone().upcast()));
}

/// A new page: nothing left over from the last one, which may have had no
/// header bar of its own (Favourites).
fn new_page() {
    IN_BAR.take();
}

/// Put the page's buttons in its header bar on phones, and back where they
/// were on anything wider.
pub fn move_to_bar(header: &adw::HeaderBar) {
    let mut all = IN_BAR.take();
    // More, at the very end, was the first one made.
    all.sort_by_key(|b| !b.is::<gtk::MenuButton>());
    for b in all {
        let Some(home) = b.parent() else { continue };
        let flat = b.has_css_class("flat");
        let bar = header.clone();
        let (at, first) = (b.prev_sibling(), std::cell::Cell::new(true));
        // The page keeps nothing alive: the button belongs to its header.
        on_width(&b, move |b, wide| {
            if first.replace(false) && wide {
                return;
            }
            let here = b.parent().is_some_and(|p| p == home);
            if wide == here {
                return;
            }
            if wide {
                bar.remove(b);
                if !flat {
                    b.remove_css_class("flat");
                }
                match home.downcast_ref::<gtk::Box>() {
                    Some(h) => h.insert_child_after(b, at.as_ref()),
                    None => {
                        if let Some(o) = home.downcast_ref::<gtk::Overlay>() {
                            o.add_overlay(b);
                        }
                    }
                }
            } else {
                match home.downcast_ref::<gtk::Box>() {
                    Some(h) => h.remove(b),
                    None => {
                        if let Some(o) = home.downcast_ref::<gtk::Overlay>() {
                            o.remove_overlay(b);
                        }
                    }
                }
                b.add_css_class("flat");
                bar.pack_end(b);
            }
        });
    }
}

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
    menu: Option<Rc<dyn Fn() -> Option<gtk::gio::Menu>>>,
) -> Header {
    let b = gtk::Box::builder()
        .spacing(32)
        .css_classes(["dhead"])
        .build();
    art.set_valign(gtk::Align::End);
    // The words take the spare width, never the cover.
    art.set_hexpand(false);
    b.append(&art);
    let info = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .valign(gtk::Align::End)
        .hexpand(true)
        .build();
    info.append(&label(kicker, &["dim-label", "kicker"]));
    let t = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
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
    info.append(&label(meta, &["dim-label", "caption-13", "numeric"]));
    let buttons = gtk::Box::builder().spacing(8).margin_top(8).build();
    // DetailHeader: Play All is the one suggested action. Phones: Shuffle
    // has its name too, and the two share the width.
    let play = pill(Some("play"), "Play All", true);
    play.add_css_class("lg");
    let (c, i, s) = (ctx.clone(), ids.clone(), source.to_string());
    play.connect_clicked(move |_| c.play_ids(i.to_vec(), 0, &s));
    let shuffle = pill(Some("shuffle"), "Shuffle", false);
    shuffle.add_css_class("lg");
    squeeze(&shuffle, false);
    let (c, i, s) = (ctx.clone(), ids.clone(), source.to_string());
    shuffle.connect_clicked(move |_| c.shuffle_ids(&i, &s));
    buttons.append(&play);
    buttons.append(&shuffle);
    // The same menu as right-clicking the album or songs.
    if let Some(make) = menu {
        let more = super::menus::button(&format!("More Options for {title}"), make);
        more.remove_css_class("flat");
        in_bar(&more);
        buttons.append(&more);
    }
    info.append(&buttons);
    b.append(&info);
    // DetailHeader: below 550sp the art goes above the text, all centred.
    let header = Header {
        root: b.clone(),
        buttons,
        shuffle: shuffle.clone(),
    };
    on_width(&b, move |b, wide| {
        let Some(b) = b.downcast_ref::<gtk::Box>() else {
            return;
        };
        b.set_orientation(if wide {
            gtk::Orientation::Horizontal
        } else {
            gtk::Orientation::Vertical
        });
        b.set_spacing(if wide { 32 } else { 16 });
        art.set_halign(if wide {
            gtk::Align::Start
        } else {
            gtk::Align::Center
        });
        resize_art(&art, if wide { ART } else { ART_PHONE });
        for b in [&play, &shuffle] {
            b.set_hexpand(!wide);
        }
        let mut c = info.first_child();
        while let Some(w) = c {
            c = w.next_sibling();
            if let Some(l) = w.downcast_ref::<gtk::Label>() {
                l.set_xalign(if wide { 0.0 } else { 0.5 });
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
    });
    header
}

/// The heart of an album: on when every song in it is a favourite. Adds the
/// missing ones, or takes them all out, with Undo.
fn album_heart(ctx: &Rc<Ctx>, ids: Rc<Vec<i64>>, title: &str) -> gtk::Button {
    fn all(ctx: &Ctx, ids: &[i64]) -> bool {
        ids.iter().all(|id| ctx.is_fav(*id))
    }
    fn paint(b: &gtk::Button, on: bool) {
        paint_heart(b, on);
        let say = if on {
            "Remove Album from Favourites"
        } else {
            "Add Album to Favourites"
        };
        b.set_tooltip_text(Some(say));
        b.update_property(&[gtk::accessible::Property::Label(say)]);
    }
    let b = heart_button(34, &["circular"]);
    paint(&b, all(ctx, &ids));
    let (w, i) = (Rc::downgrade(ctx), ids.clone());
    ctx.watch_any_fav(&b, move |b, id, _| {
        if let (Some(c), Some(b)) = (w.upgrade(), b.downcast_ref::<gtk::Button>())
            && i.contains(&id)
        {
            paint(b, all(&c, &i));
        }
    });
    let (c, title) = (ctx.clone(), title.to_string());
    b.connect_clicked(move |_| {
        let on = !all(&c, &ids);
        let flip: Vec<i64> = ids.iter().copied().filter(|i| c.is_fav(*i) != on).collect();
        for id in &flip {
            c.toggle_fav(*id);
        }
        let said = if on {
            format!("Added “{title}” to Favourites")
        } else {
            format!("Removed “{title}” from Favourites")
        };
        let toast = adw::Toast::builder()
            .title(gtk::glib::markup_escape_text(&said))
            .button_label("Undo")
            .build();
        let c2 = c.clone();
        toast.connect_button_clicked(move |_| {
            // Not the ones changed again since.
            for id in flip.iter().filter(|i| c2.is_fav(**i) == on) {
                c2.toggle_fav(*id);
            }
        });
        c.ui().add_toast(toast);
    });
    b
}

pub fn album_page(ctx: &Rc<Ctx>, key: &str) -> Option<(gtk::Widget, String, String)> {
    new_page();
    let a = ctx.lib.borrow().album(key)?.clone();
    let (sw, content) = page(WIDTH, 24, 32);
    let first = a
        .tracks
        .first()
        .and_then(|id| ctx.lib.borrow().get(*id).cloned())?;
    let cover = CoverThumb::new(ART);
    cover.frame.add_css_class("hero-cover");
    cover.load(ctx, &first);
    let kind = if a.is_single { "Single" } else { "Album" };
    let kicker = match a.year {
        Some(y) => format!("{kind} · {y}"),
        None => kind.to_string(),
    };
    let ids = Rc::new(a.tracks.clone());
    let meta = format!(
        "{} · {} · {}",
        plural(ids.len(), "song"),
        total_length(ctx, &ids),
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
        header_menu(ctx, ids.clone(), first.artists.clone()),
    );
    let heart = album_heart(ctx, ids.clone(), &a.title);
    in_bar(&heart);
    header.add(&heart);
    content.append(&header.root);
    let discs: Vec<u32> = {
        let lib = ctx.lib.borrow();
        ids.iter()
            .filter_map(|id| lib.get(*id).map(|t| t.disc_no))
            .collect()
    };
    let list = track_list(ctx, ids, RowMode::Album, &a.title);
    disc_headings(&list, discs);
    content.append(&list);
    Some((sw.upcast(), a.title, a.artist))
}

/// "Disc 1", "Disc 2"… above each disc's first song, when there's more than
/// one. Headers, not rows: a row's index is its song's place in the album.
fn disc_headings(list: &gtk::ListBox, discs: Vec<u32>) {
    if discs.windows(2).all(|d| d[0] == d[1]) {
        return;
    }
    list.set_header_func(move |row, _| {
        let i = row.index().max(0) as usize;
        let Some(&disc) = discs.get(i) else { return };
        if i > 0 && discs.get(i - 1) == Some(&disc) {
            row.set_header(None::<&gtk::Widget>);
            return;
        }
        let heading = gtk::Label::builder()
            .label(format!("Disc {disc}"))
            .xalign(0.0)
            .margin_start(12)
            .margin_top(12)
            .margin_bottom(8)
            .accessible_role(gtk::AccessibleRole::Heading)
            .css_classes(["heading"])
            .build();
        row.set_header(Some(&heading));
    });
}

/// An artist's page (ArtistPage): a band in their colour, their five most
/// played songs (Show All for the rest), their albums newest first, and
/// albums by others they appear on.
pub fn artist_page(ctx: &Rc<Ctx>, name: &str) -> Option<(gtk::Widget, String, String)> {
    new_page();
    let artist = ctx.lib.borrow().artist(name)?.clone();
    let (sw, content) = page(WIDTH, 24, 32);
    let key = crate::smart::names::key(&artist.name);
    let (own, appears): (Vec<_>, Vec<_>) = {
        let lib = ctx.lib.borrow();
        let mut own = Vec::new();
        let mut appears = Vec::new();
        for a in lib
            .albums
            .iter()
            .filter(|a| a.tracks.iter().any(|id| artist.tracks.contains(id)))
        {
            // Theirs when they're the album's artist (or the first credit).
            let lead = a
                .tracks
                .first()
                .and_then(|id| lib.get(*id))
                .map(|t| crate::smart::names::key(t.primary_artist()));
            if crate::smart::names::key(&a.artist) == key || lead.as_deref() == Some(key.as_str()) {
                own.push(a.clone());
            } else {
                appears.push(a.clone());
            }
        }
        (own, appears)
    };
    let newest_first = |v: &mut Vec<crate::library::Album>| {
        v.sort_by(|x, y| y.year.cmp(&x.year).then(y.added_at.cmp(&x.added_at)))
    };
    let (mut own, mut appears) = (own, appears);
    newest_first(&mut own);
    newest_first(&mut appears);
    let ids = Rc::new(artist.tracks.clone());

    let first = artist
        .tracks
        .first()
        .and_then(|id| ctx.lib.borrow().get(*id).cloned());
    // Most played: five, then Show All.
    let by_plays: Vec<(i64, u32)> = {
        let stats = ctx.stats.borrow();
        let mut v: Vec<(i64, u32)> = artist
            .tracks
            .iter()
            .map(|id| (*id, stats.get(*id).map_or(0, |s| s.completes)))
            .collect();
        v.sort_by_key(|p| std::cmp::Reverse(p.1));
        v
    };
    let favourite = by_plays
        .first()
        .filter(|(_, plays)| *plays > 0)
        .and_then(|(id, _)| ctx.lib.borrow().get(*id).map(|t| t.title.clone()));
    let most: Vec<i64> = by_plays.into_iter().take(5).map(|(id, _)| id).collect();
    let facts = [
        (
            "media-optical-symbolic",
            plural(own.len() + appears.len(), "release"),
        ),
        ("audio-x-generic-symbolic", plural(ids.len(), "song")),
        ("preferences-system-time-symbolic", total_length(ctx, &ids)),
    ];
    content.append(&artist_header(
        ctx,
        &artist.name,
        ids.clone(),
        first.as_ref(),
        favourite,
        &facts,
    ));

    let bar = section_head("Most played");
    if ids.len() > most.len() {
        let all = gtk::Button::builder()
            .label(format!("Show All {}", ids.len()))
            .css_classes(["text-button", "flat"])
            .valign(gtk::Align::Center)
            .build();
        let (c, i, n) = (ctx.clone(), ids.clone(), artist.name.clone());
        all.connect_clicked(move |_| {
            c.ui()
                .show_songs(&c, &format!("Songs by {n}"), &n, i.clone())
        });
        bar.append(&all);
    }
    content.append(&bar);
    content.append(&track_list(
        ctx,
        Rc::new(most),
        RowMode::Artist,
        &artist.name,
    ));

    // Their albums, then the ones they appear on.
    for (heading, albums) in [("Albums", &own), ("Appears on", &appears)] {
        if albums.is_empty() {
            continue;
        }
        content.append(&section_head(heading));
        let g = grid(2);
        for a in albums.iter() {
            g.append(&album_card(ctx, a, 148, None));
        }
        content.append(&g);
    }
    Some((sw.upcast(), artist.name.clone(), "Artist".into()))
}

/// An artist's name on a band in their colour, their photo over its edge,
/// and what to do below. On phones it's all inside the band.
fn artist_header(
    ctx: &Rc<Ctx>,
    name: &str,
    ids: Rc<Vec<i64>>,
    first: Option<&crate::library::Track>,
    favourite: Option<String>,
    facts: &[(&'static str, String)],
) -> gtk::Widget {
    let photo = CoverThumb::new(super::home::BAND_ART);
    photo.frame.add_css_class("round");
    photo.frame.add_css_class("hero-cover");
    if let Some(t) = first {
        ctx.show_artist_picture(&photo, name, Some(t));
    }

    let words = gtk::Box::new(gtk::Orientation::Vertical, 8);
    words.append(&label("Artist", &["dim-label", "kicker"]));
    let title = gtk::Label::builder()
        .label(name)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .css_classes(["detail-title"])
        .accessible_role(gtk::AccessibleRole::Heading)
        .build();
    words.append(&title);
    let most = favourite.map(|t| label(&format!("Most played: {t}"), &["body-17"]));
    if let Some(l) = &most {
        words.append(l);
    }
    // Releases step aside on phones.
    let (chip, _) = super::home::fact_chip(facts);
    words.append(&chip);

    let buttons = gtk::Box::builder().spacing(8).build();
    let play = pill(Some("play"), "Play All", true);
    play.add_css_class("lg");
    let (c, i, n) = (ctx.clone(), ids.clone(), name.to_string());
    play.connect_clicked(move |_| c.play_ids(i.to_vec(), 0, &n));
    buttons.append(&play);
    let shuffle = pill(Some("shuffle"), "Shuffle", false);
    shuffle.add_css_class("lg");
    squeeze(&shuffle, true);
    let (c, i, n) = (ctx.clone(), ids.clone(), name.to_string());
    shuffle.connect_clicked(move |_| c.shuffle_ids(&i, &n));
    buttons.append(&shuffle);
    if let Some(&seed) = ids.first() {
        let radio = pill(Some("radio"), "Radio", false);
        radio.add_css_class("lg");
        squeeze(&radio, true);
        let c = ctx.clone();
        radio.connect_clicked(move |_| c.start_radio(seed));
        buttons.append(&radio);
    }

    let (c, i, n) = (ctx.clone(), ids.clone(), name.to_string());
    let make = Rc::new(move || {
        let first = i.first().and_then(|id| c.lib.borrow().get(*id).cloned());
        Some(super::menus::artist(&n, &i, first.as_ref()))
    });
    let more = super::menus::button(&format!("More Options for {name}"), make);
    more.set_halign(gtk::Align::End);
    more.set_valign(gtk::Align::Start);
    in_bar(&more);
    let aside: Vec<gtk::Widget> = [
        chip.first_child(),
        chip.first_child().and_then(|f| f.next_sibling()),
        most.map(|l| l.upcast()),
    ]
    .into_iter()
    .flatten()
    .collect();
    let art = photo.frame.clone().upcast::<gtk::Widget>();
    let root = super::home::band_layout(super::home::BandParts {
        slot: art.clone(),
        art,
        words,
        title,
        buttons,
        aside,
        palette: ctx.artist_palette(name).or(first.map(|t| t.palette)),
    });
    root.add_overlay(&more);
    on_width(&more, |b, wide| {
        let m = if wide { 16 } else { 4 };
        b.set_margin_end(m);
        b.set_margin_top(m);
    });
    root.upcast()
}

/// All of a set of songs, on their own page ("Songs by …").
pub fn songs_page(ctx: &Rc<Ctx>, title: &str, ids: Rc<Vec<i64>>) -> gtk::Widget {
    new_page();
    let head = song_head(16);
    let t = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .wrap(true)
        .css_classes(["title-1", "detail-title"])
        .build();
    head.append(&t);
    head.append(&label(&plural(ids.len(), "song"), &["dim-label"]));
    scroller(&song_page(ctx, &head, ids, RowMode::Artist, title)).upcast()
}

/// A playlist you made: header with Play / Shuffle / More, then its songs,
/// which drag to reorder. Rebuilds itself when the playlist changes.
pub fn playlist_page(ctx: &Rc<Ctx>, id: i64) -> Option<(gtk::Widget, String, String)> {
    new_page();
    let pl = ctx.playlist(id)?;
    let (sw, content) = page(WIDTH, 24, 32);
    // One list for the page's life, refilled when the playlist changes: the
    // dragging belongs to it and to the page's scroller.
    let songs = PlaylistSongs::new(ctx, id, &sw);
    let bin = adw::Bin::builder().child(&songs.reorder.root).build();
    let fill = {
        let (c, content) = (ctx.clone(), content.clone());
        move || {
            songs.clear();
            clear(&content);
            let Some(pl) = c.playlist(id) else { return };
            let ids = Rc::new(c.playlist_ids(&pl));
            let art: gtk::Widget = if ids.is_empty() {
                let r = record_art(ART);
                r.add_css_class("hero-cover");
                r
            } else {
                mosaic(&c, &ids, ART, &["hero-cover"]).upcast()
            };
            let meta = if ids.is_empty() {
                "No songs yet".to_string()
            } else {
                format!("{} · {}", plural(ids.len(), "song"), total_length(&c, &ids))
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
                Some(playlist_menu(&c, ids.clone(), id)),
            );
            // Nothing to play yet. (More stays: it can still be renamed.)
            if ids.is_empty() {
                let mut b = header.buttons.first_child();
                while let Some(w) = b {
                    w.set_sensitive(w.is::<gtk::MenuButton>());
                    b = w.next_sibling();
                }
            } else {
                let add = pill(Some("plus"), "Add Songs…", false);
                squeeze(&add, true);
                let c2 = c.clone();
                add.connect_clicked(move |b| {
                    add_songs_dialog(&c2, id, b.upcast_ref());
                });
                in_bar(&add);
                header.add(&add);
            }
            content.append(&header.root);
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
            songs.fill(&c, &ids);
            content.append(&songs.list);
        }
    };
    fill();
    // Watched on the outermost widget, which `fill` holds nothing of: when
    // the page goes, so does everything here.
    ctx.watch_playlists(&bin, move |_| fill());
    Some((bin.upcast(), pl.name, "Playlist".into()))
}

/// Pick songs from the library to add to playlist `id`: search, tick, then
/// add them together. The ones it has already say so.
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
    // Ticked, in the order they were.
    let chosen: Rc<RefCell<Vec<i64>>> = Rc::default();
    let go = gtk::Button::builder()
        .css_classes(["suggested-action", "text-button"])
        .build();
    let count: Rc<dyn Fn()> = {
        let (go, chosen) = (go.downgrade(), chosen.clone());
        Rc::new(move || {
            let Some(go) = go.upgrade() else { return };
            let n = chosen.borrow().len();
            go.set_sensitive(n > 0);
            go.set_label(&match n {
                0 => "Add Songs".to_string(),
                1 => "Add 1 Song".to_string(),
                n => format!("Add {n} Songs"),
            });
        })
    };
    count();
    // Each row's widgets and the song it shows, by list item.
    type Row = (
        CoverThumb,
        gtk::Label,
        gtk::Label,
        gtk::CheckButton,
        gtk::Label,
        Rc<std::cell::Cell<i64>>,
    );
    let rows: Rc<RefCell<std::collections::HashMap<usize, Row>>> = Rc::default();

    let factory = gtk::SignalListItemFactory::new();
    let (r, chosen_by_rows) = (rows.clone(), chosen.clone());
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let row = gtk::Box::builder()
            .spacing(12)
            .margin_start(24)
            .margin_end(24)
            .margin_top(8)
            .margin_bottom(8)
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
        let has = label("In playlist", &["dim-label", "caption"]);
        row.append(&has);
        let tick = gtk::CheckButton::builder()
            .valign(gtk::Align::Center)
            .build();
        row.append(&tick);
        item.set_child(Some(&row));
        // The song this row shows, read when it's ticked.
        let song = Rc::new(std::cell::Cell::new(0i64));
        let (s2, chosen, count) = (song.clone(), chosen_by_rows.clone(), count.clone());
        tick.connect_toggled(move |t| {
            let id = s2.get();
            let had = chosen.borrow().contains(&id);
            if t.is_active() && !had {
                chosen.borrow_mut().push(id);
            } else if !t.is_active() && had {
                chosen.borrow_mut().retain(|x| *x != id);
            }
            count();
        });
        r.borrow_mut().insert(
            item.as_ptr() as usize,
            (cover, title, artist, tick, has, song),
        );
    });
    let r = rows.clone();
    factory.connect_teardown(move |_, item| {
        r.borrow_mut().remove(&(item.as_ptr() as usize));
    });
    let (c, ticked) = (ctx.clone(), chosen.clone());
    let bound = rows.clone();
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
        let rows = bound.borrow();
        let Some((cover, title, artist, tick, has, current)) = rows.get(&(item.as_ptr() as usize))
        else {
            return;
        };
        current.set(song);
        cover.load(&c, &t);
        title.set_label(&t.title);
        artist.set_label(&t.artist_line());
        let path = t.path.to_string_lossy().into_owned();
        let there = c.playlist(id).is_some_and(|p| p.paths.contains(&path));
        has.set_visible(there);
        tick.set_visible(!there);
        item.set_activatable(!there);
        let on = ticked.borrow().contains(&song);
        tick.set_active(on);
        tick.update_property(&[gtk::accessible::Property::Label(&format!(
            "Add {}",
            t.title
        ))]);
    });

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
        .css_classes(["add-songs"])
        .show_separators(true)
        .single_click_activate(true)
        .build();
    // Anywhere on a song ticks it.
    view.connect_activate(move |v, at| {
        let id = v
            .model()
            .and_then(|m| m.item(at))
            .and_downcast::<gtk::glib::BoxedAnyObject>()
            .map(|o| *o.borrow::<i64>());
        let tick = rows
            .borrow()
            .values()
            .find(|r| Some(r.5.get()) == id && r.3.is_mapped())
            .map(|r| r.3.clone());
        if let Some(tick) = tick {
            tick.set_active(!tick.is_active());
        }
    });
    let sw = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&view)
        .build();
    let bar = gtk::Box::builder().css_classes(["dialog-search"]).build();
    bar.append(&search);
    let tv = adw::ToolbarView::builder().content(&sw).build();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.add_top_bar(&bar);
    let cancel = gtk::Button::with_label("Cancel");
    tv.add_bottom_bar(&super::window::dialog_buttons(&cancel, &go));
    dialog.set_child(Some(&tv));
    dialog.set_focus(Some(&search));
    let c = ctx.clone();
    let d = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(d) = d.upgrade() {
            d.close();
        }
    });
    let d = dialog.downgrade();
    go.connect_clicked(move |_| {
        let ids = chosen.take();
        if let Some(d) = d.upgrade() {
            d.close();
        }
        c.add_to_playlist(id, &ids);
    });
    dialog.present(Some(parent));
    Some(dialog)
}

/// The songs of a playlist: click to play from there, drag to reorder (as
/// in Up Next), the × removes (with Undo).
struct PlaylistSongs {
    id: i64,
    list: gtk::ListBox,
    reorder: Rc<Reorder>,
    /// The songs showing, in the rows' order: their ids and files.
    ids: Rc<RefCell<Rc<Vec<i64>>>>,
    paths: Rc<RefCell<Vec<String>>>,
}

impl PlaylistSongs {
    fn new(ctx: &Rc<Ctx>, id: i64, scroller: &gtk::ScrolledWindow) -> Self {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["track-list", "playlist-list"])
            .build();
        let ids: Rc<RefCell<Rc<Vec<i64>>>> = Rc::default();
        let paths: Rc<RefCell<Vec<String>>> = Rc::default();
        let (c, shown) = (ctx.clone(), ids.clone());
        list.connect_row_activated(move |_, row| {
            let Some(pl) = c.playlist(id) else { return };
            let ids = shown.borrow().clone();
            c.play_or_toggle(&ids, row.index().max(0) as usize, &pl.name)
        });
        let (c, shown) = (ctx.clone(), paths.clone());
        let reorder = Reorder::new(
            &list,
            scroller,
            Rc::new(move |from, to| {
                // Copied out: moving refills the list.
                let pair = {
                    let p = shown.borrow();
                    p.get(from).cloned().zip(p.get(to).cloned())
                };
                if let Some((a, b)) = pair {
                    c.move_in_playlist(id, &a, &b);
                }
            }),
        );
        PlaylistSongs {
            id,
            list,
            reorder,
            ids,
            paths,
        }
    }

    fn clear(&self) {
        self.reorder.clear();
        self.list.remove_all();
    }

    fn fill(&self, ctx: &Rc<Ctx>, ids: &Rc<Vec<i64>>) {
        let id = self.id;
        let lib = ctx.lib.borrow();
        let songs: Vec<_> = ids.iter().filter_map(|i| lib.get(*i)).collect();
        *self.ids.borrow_mut() = Rc::new(songs.iter().map(|t| t.id).collect());
        *self.paths.borrow_mut() = songs
            .iter()
            .map(|t| t.path.to_string_lossy().into_owned())
            .collect();
        for (i, t) in songs.into_iter().enumerate() {
            let row_box = gtk::Box::builder()
                .spacing(12)
                .margin_start(16)
                .margin_end(16)
                .margin_top(8)
                .margin_bottom(8)
                .build();
            // Its number, or the bars while it plays.
            let num = gtk::Stack::builder().width_request(24).build();
            num.add_named(
                &gtk::Label::builder()
                    .label((i + 1).to_string())
                    .css_classes(["dim-label", "numeric"])
                    .build(),
                Some("num"),
            );
            let bars = eq();
            bars.add_css_class("accent-eq");
            bars.set_halign(gtk::Align::Center);
            num.add_named(&bars, Some("eq"));
            wide_only(&num);
            row_box.append(&num);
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
            let time = label(
                &super::common::fmt_time(t.duration_ms),
                &["dim-label", "caption-13", "numeric"],
            );
            wide_only(&time);
            row_box.append(&time);
            let rm = icon_button(
                "close",
                16,
                &format!("Remove {} from this playlist", t.title),
                &["flat", "circular"],
            );
            let (c, path) = (ctx.clone(), t.path.to_string_lossy().into_owned());
            rm.connect_clicked(move |_| c.remove_from_playlist(id, &path));
            row_box.append(&rm);
            let handle = icon("grip", 16);
            handle.add_css_class("drag-handle");
            handle.set_tooltip_text(Some("Drag to Reorder"));
            row_box.append(&handle);
            let row = gtk::ListBoxRow::builder()
                .child(&row_box)
                .activatable(true)
                .build();
            let song = t.clone();
            super::menus::attach(
                &row,
                Rc::new(move || {
                    Some(super::menus::songs(
                        std::slice::from_ref(&song),
                        super::menus::Place {
                            playlist: Some(id),
                            ..Default::default()
                        },
                    ))
                }),
            );
            let tid = t.id;
            ctx.watch_now(&row, move |w, cur, playing| {
                let on = cur == Some(tid);
                if on {
                    w.add_css_class("current")
                } else {
                    w.remove_css_class("current")
                }
                num.set_visible_child_name(if on { "eq" } else { "num" });
                set_eq_running(&bars, on && playing);
            });
            self.list.append(&row);
            self.reorder.add(&row, i);
        }
    }
}

/// A playlist's More menu: its songs' actions, then the playlist's own.
fn playlist_menu(
    ctx: &Rc<Ctx>,
    ids: Rc<Vec<i64>>,
    id: i64,
) -> Rc<dyn Fn() -> Option<gtk::gio::Menu>> {
    let songs = header_menu(ctx, ids, vec![]);
    Rc::new(move || {
        let menu = songs.as_ref().and_then(|make| make()).unwrap_or_default();
        let (own, last) = (gtk::gio::Menu::new(), gtk::gio::Menu::new());
        for (to, label, action) in [
            (&own, "Rename…", "app.playlist-rename"),
            (&own, "Export…", "app.playlist-export"),
            (&last, "Delete Playlist", "app.playlist-delete"),
        ] {
            let item = gtk::gio::MenuItem::new(Some(label), None);
            item.set_action_and_target_value(Some(action), Some(&id.to_variant()));
            to.append_item(&item);
        }
        menu.append_section(None, &own);
        menu.append_section(None, &last);
        Some(menu)
    })
}

pub fn mix_page(ctx: &Rc<Ctx>, id: &str) -> Option<(gtk::Widget, String, String)> {
    new_page();
    let m = ctx.mixes.borrow().iter().find(|m| m.id == id)?.clone();
    let head = song_head(24);
    let art = mosaic(ctx, &m.tracks, ART, &["hero-cover"]);
    let ids = Rc::new(m.tracks.clone());
    let meta = format!(
        "{} · {}",
        plural(ids.len(), "song"),
        total_length(ctx, &ids)
    );
    let header = detail_header(
        ctx,
        art.upcast(),
        "Mix · made from your library",
        &m.name,
        None,
        &meta,
        ids.clone(),
        &m.name,
        header_menu(ctx, ids.clone(), vec![]),
    );
    head.append(&header.root);
    let sw = scroller(&song_page(ctx, &head, ids, RowMode::Both, &m.name));
    Some((sw.upcast(), m.name, "Mix".into()))
}

/// How many of each kind Search shows before "Show All".
const PER_GROUP: usize = 5;

/// Search results (Search guide), the whole library, closest first and
/// forgiving typos: Songs, Albums and Artists, five of each with Show All,
/// then songs whose lyrics match. Nothing: a compact No Results.
pub fn search_page(ctx: &Rc<Ctx>, query: &str, only: Filter) -> (gtk::Widget, usize) {
    let (sw, content) = page(WIDTH, 24, 32);
    let q = crate::smart::search::Query::new(query);
    let (albums, artists, ids) = {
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
            .take(60)
            .map(|(_, a)| a.clone())
            .collect();
        let mut artists: Vec<(f32, &crate::library::Artist)> = lib
            .artists
            .iter()
            .filter_map(|a| Some((q.score(&[(&a.name, 3.0)])?, a)))
            .collect();
        artists.sort_by(|a, b| b.0.total_cmp(&a.0));
        let artists: Vec<(String, Vec<i64>)> = artists
            .into_iter()
            .take(60)
            .map(|(_, a)| (a.name.clone(), a.tracks.clone()))
            .collect();
        let mut songs: Vec<(f32, i64)> = lib
            .visible()
            .filter_map(|t| Some((t.search_score(&q)?, t.id)))
            .collect();
        songs.sort_by(|a, b| b.0.total_cmp(&a.0));
        let ids: Vec<i64> = songs.into_iter().take(200).map(|(_, id)| id).collect();
        (albums, artists, ids)
    };
    // Lyrics: songs not already found by name.
    let lyric_hits: Vec<(i64, String)> = ctx
        .search_lyrics(query, 60)
        .into_iter()
        .filter(|h| only == Filter::Lyrics || !ids.contains(&h.id))
        .map(|h| (h.id, h.line))
        .collect();
    let n = match only {
        Filter::All => albums.len() + artists.len() + ids.len() + lyric_hits.len(),
        Filter::Songs => ids.len(),
        Filter::Albums => albums.len(),
        Filter::Artists => artists.len(),
        Filter::Lyrics => lyric_hits.len(),
    };
    if n == 0 {
        let about = match only {
            Filter::All => "Nothing in your library matches.",
            Filter::Songs => "No song in your library matches. All may have more.",
            Filter::Albums => "No album in your library matches. All may have more.",
            Filter::Artists => "No artist in your library matches. All may have more.",
            Filter::Lyrics => "No lyrics in your library match. All may have more.",
        };
        content.append(&nothing_found(query, about));
        return (sw.upcast(), 0);
    }
    // One kind: all of it, at once.
    match only {
        Filter::All => {}
        Filter::Songs => {
            let list = song_page(
                ctx,
                &song_head(0),
                Rc::new(ids),
                RowMode::Both,
                "Search Results",
            );
            return (scroller(&list).upcast(), n);
        }
        Filter::Albums => {
            let g = grid(2);
            for a in &albums {
                g.append(&album_card(ctx, a, 148, None));
            }
            content.append(&g);
            return (sw.upcast(), n);
        }
        Filter::Artists => {
            let g = grid(2);
            for (name, tracks) in &artists {
                let card = ArtistCard::new(ctx, 120);
                card.fill(ctx, name, tracks);
                g.append(&card.root);
            }
            content.append(&g);
            return (sw.upcast(), n);
        }
        Filter::Lyrics => {
            content.append(&lyric_list(ctx, lyric_hits, "Search Results"));
            return (sw.upcast(), n);
        }
    }
    let q = query.trim().to_string();
    if !ids.is_empty() {
        let all = Rc::new(ids);
        let (c, a, q2) = (ctx.clone(), all.clone(), q.clone());
        content.append(&group_head(
            "Songs",
            all.len(),
            Box::new(move || {
                let w = songs_page(&c, &format!("Songs Matching “{q2}”"), a.clone());
                c.ui()
                    .show_from_search(&c, w, "Songs".into(), format!("Matching “{q2}”"));
            }),
        ));
        let five: Vec<i64> = all.iter().take(PER_GROUP).copied().collect();
        content.append(&track_list(
            ctx,
            Rc::new(five),
            RowMode::Both,
            "Search Results",
        ));
    }
    if !albums.is_empty() {
        let all = Rc::new(albums);
        let (c, a, q2) = (ctx.clone(), all.clone(), q.clone());
        content.append(&group_head(
            "Albums",
            all.len(),
            Box::new(move || {
                let (sw, page) = page(WIDTH, 24, 32);
                let g = grid(2);
                for al in a.iter() {
                    g.append(&album_card(&c, al, 148, None));
                }
                page.append(&g);
                c.ui().show_from_search(
                    &c,
                    sw.upcast(),
                    "Albums".into(),
                    format!("Matching “{q2}”"),
                );
            }),
        ));
        let g = grid(2);
        for a in all.iter().take(PER_GROUP) {
            g.append(&album_card(ctx, a, 148, None));
        }
        content.append(&g);
    }
    if !artists.is_empty() {
        let all = Rc::new(artists);
        let artist_grid = |c: &Rc<Ctx>, list: &[(String, Vec<i64>)]| {
            let g = grid(2);
            for (name, tracks) in list {
                let card = ArtistCard::new(c, 120);
                card.fill(c, name, tracks);
                g.append(&card.root);
            }
            g
        };
        let (c, a, q2) = (ctx.clone(), all.clone(), q.clone());
        content.append(&group_head(
            "Artists",
            all.len(),
            Box::new(move || {
                let (sw, page) = page(WIDTH, 24, 32);
                page.append(&artist_grid(&c, &a));
                c.ui().show_from_search(
                    &c,
                    sw.upcast(),
                    "Artists".into(),
                    format!("Matching “{q2}”"),
                );
            }),
        ));
        content.append(&artist_grid(ctx, &all[..all.len().min(PER_GROUP)]));
    }
    if !lyric_hits.is_empty() {
        let all = Rc::new(lyric_hits);
        let (c, a, q2) = (ctx.clone(), all.clone(), q.clone());
        content.append(&group_head(
            "In lyrics",
            all.len(),
            Box::new(move || {
                let (sw, page) = page(WIDTH, 24, 32);
                page.append(&lyric_list(&c, a.to_vec(), "Search Results"));
                c.ui().show_from_search(
                    &c,
                    sw.upcast(),
                    "In Lyrics".into(),
                    format!("Matching “{q2}”"),
                );
            }),
        ));
        let five: Vec<(i64, String)> = all.iter().take(PER_GROUP).cloned().collect();
        content.append(&lyric_list(ctx, five, "Search Results"));
    }
    (sw.upcast(), n)
}

/// A group's heading, with Show All when there are more than five.
fn group_head(title: &str, total: usize, show_all: Box<dyn Fn()>) -> gtk::Box {
    let bar = section_head(title);
    if total > PER_GROUP {
        let all = gtk::Button::builder()
            .label(format!("Show All {total}"))
            .css_classes(["text-button", "flat"])
            .valign(gtk::Align::Center)
            .build();
        all.connect_clicked(move |_| show_all());
        bar.append(&all);
    }
    bar
}

// ---------------------------------------------------------------- YouTube Music

/// A page that says what it waits for until its content arrives.
pub fn loading_page(text: &str) -> (gtk::ScrolledWindow, gtk::Box) {
    // Grey shapes where the songs will be. They hold still.
    let (sw, content) = page(WIDTH, 24, 32);
    let shape = |w: i32, h: i32, class: &str| {
        let b = gtk::Box::builder()
            .css_classes(["skeleton", class])
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Center)
            .build();
        b.set_size_request(w, h);
        b
    };
    let rows = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["skeleton-card"])
        .build();
    for i in 0..8 {
        let row = gtk::Box::builder().spacing(12).build();
        row.append(&shape(40, 40, "cover"));
        let lines = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .valign(gtk::Align::Center)
            .build();
        // Names differ in length.
        lines.append(&shape(150 + (i * 53) % 130, 12, "line"));
        lines.append(&shape(90 + (i * 37) % 80, 12, "line"));
        row.append(&lines);
        rows.append(&row);
    }
    let all = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(16)
        .accessible_role(gtk::AccessibleRole::Status)
        .build();
    all.append(&label(text, &["dim-label", "caption-13"]));
    all.append(&rows);
    content.append(&all);
    (sw, content)
}

/// A search that found nothing, and what to try instead.
fn nothing_found(query: &str, about: &str) -> gtk::Widget {
    super::steps::Steps::new(
        Some("system-search-symbolic"),
        &format!("No results for “{}”", query.trim()),
        about,
        &[
            "Check the spelling",
            "Try fewer words, or only the artist",
            "A line from the lyrics works too",
        ],
    )
    .root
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
) -> (gtk::Widget, CoverThumb) {
    let thumb = CoverThumb::new(size);
    thumb.frame.add_css_class("card-cover");
    thumb.load_key(ctx, cover);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&thumb.frame);
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(0)
        .margin_top(8)
        .margin_start(0)
        .margin_end(0)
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
    (o.upcast(), thumb)
}

fn yt_artist_card(ctx: &Rc<Ctx>, a: &crate::online::ArtistRef) -> (gtk::Widget, CoverThumb) {
    let thumb = CoverThumb::new(128);
    thumb.frame.add_css_class("round");
    thumb.frame.set_halign(gtk::Align::Center);
    thumb.load_key(ctx, None);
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
    (b.upcast(), thumb)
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
    // Results first; the pictures are filled in as soon as they're here.
    let (ids, want) = ctx.add_online_tracks(&res.songs);
    let ids = Rc::new(ids);
    let mut rows = Vec::new();
    let mut cards = Vec::new();
    clear(content);
    let n = ids.len() + res.albums.len() + res.artists.len();
    if n == 0 {
        content.append(&nothing_found(q, "Nothing on YouTube Music matches."));
        return Some(0);
    }
    if !ids.is_empty() {
        content.append(&heading(
            "Songs",
            Some("Click to stream · download to keep it offline"),
        ));
        let (list, found) = track_list_with_rows(
            ctx,
            ids,
            RowMode::Both,
            &format!("“{}” on YouTube Music", q.trim()),
        );
        content.append(&list);
        rows = found;
    }
    if !res.albums.is_empty() {
        let l = label("Albums", &["section-title-17"]);
        content.append(&l);
        let row = gtk::Box::builder().spacing(24).margin_bottom(8).build();
        for a in &res.albums {
            let (card, thumb) = yt_album_card(ctx, a, None, 160);
            row.append(&card);
            cards.extend(a.thumb.clone().map(|u| (u, thumb)));
        }
        let sc = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .child(&row)
            .build();
        content.append(&sc);
    }
    if !res.artists.is_empty() {
        content.append(&label("Artists", &["section-title-17"]));
        let row = gtk::Box::builder().spacing(12).build();
        for a in &res.artists {
            let (card, thumb) = yt_artist_card(ctx, a);
            row.append(&card);
            cards.extend(a.thumb.clone().map(|u| (u, thumb)));
        }
        let sc = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .child(&row)
            .build();
        content.append(&sc);
    }
    fill_search_covers(ctx, content, want, rows, cards);
    Some(n)
}

/// Fetch the pictures of search results already on screen, showing each one
/// as it arrives: the songs' first, then albums and artists.
fn fill_search_covers(
    ctx: &Rc<Ctx>,
    content: &gtk::Box,
    want: Vec<(i64, String)>,
    rows: Vec<SongRow>,
    cards: Vec<(String, CoverThumb)>,
) {
    let urls = want
        .iter()
        .map(|(_, u)| u.clone())
        .chain(cards.iter().map(|(u, _)| u.clone()))
        .collect();
    let rx = crate::online::stream_covers(urls, ctx.paths.covers.clone());
    let (ctx, content) = (ctx.clone(), content.clone());
    gtk::glib::spawn_future_local(async move {
        while let Ok((url, cover)) = rx.recv().await {
            // Typed past: these results are gone. Dropping `rx` stops the
            // downloads, leaving the bandwidth to the newer search.
            if content.root().is_none() {
                break;
            }
            let Some(cover) = cover else { continue };
            for (id, _) in want.iter().filter(|(_, u)| *u == url) {
                ctx.set_online_cover(*id, &cover);
                for row in rows.iter().filter(|r| r.shown_id() == Some(*id)) {
                    row.reload_cover(&ctx);
                }
                // Played before its cover arrived: show it in the player too.
                if ctx.player.current() == Some(*id) {
                    ctx.refresh_playing();
                }
            }
            for (_, thumb) in cards.iter().filter(|(u, _)| *u == url) {
                thumb.load_key(&ctx, Some(&cover.0));
            }
        }
    });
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
    let art = CoverThumb::new(ART);
    art.frame.add_css_class("hero-cover");
    art.set(cover.as_ref());
    let meta = format!(
        "{} · {}{}",
        plural(ids.len(), "song"),
        total_length(ctx, &ids),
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
        header_menu(ctx, ids.clone(), vec![]),
    );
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
        squeeze(&dl, true);
        header.add(&dl);
    }
    content.append(&header.root);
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
            .await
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
    let header = detail_header(
        ctx,
        art.frame.upcast(),
        "Artist · YouTube Music",
        &a.name,
        None,
        &meta,
        ids.clone(),
        &a.name,
        header_menu(ctx, ids.clone(), vec![]),
    );
    content.append(&header.root);
    if !ids.is_empty() {
        content.append(&label("Top songs", &["section-title-17"]));
        content.append(&track_list(ctx, ids, RowMode::Both, &a.name));
    }
    if !a.albums.is_empty() {
        content.append(&label("Releases", &["section-title-17"]));
        let g = grid(2);
        for al in &a.albums {
            g.append(
                &yt_album_card(
                    ctx,
                    al,
                    cover_key(al.thumb.as_ref().and_then(|u| covers.get(u))),
                    148,
                )
                .0,
            );
        }
        content.append(&g);
    }
    Some(a.name)
}
