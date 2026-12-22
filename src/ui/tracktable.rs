//! The song table on wide windows (TrackList guide): Number, Title,
//! Artist, Album and Time columns and a ⋮ that appears on hover. A click on
//! a column header sorts by it, another click reverses it, and the sort is
//! remembered. Double-click or Enter plays from that song. The playing song
//! shows moving bars in place of its number and its title in bold.
//!
//! Rows are recycled (`GtkColumnView` on a list model), and sort keys are
//! worked out once per refresh, so it stays smooth with 50,000 songs.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use super::common::{fmt_time, label};
use super::menus;
use super::widgets::{eq, heart_button, paint_heart, set_eq_running};
use crate::app::Ctx;

/// What each column sorts by, worked out once per refresh.
#[derive(Default, PartialEq)]
struct Keys {
    title: String,
    artist: String,
    album: String,
    /// Album first, then its track number, for the Album column.
    track: u32,
    ms: u64,
    /// Everything a row shows of the song, to tell whether it changed.
    look: u64,
}

fn look(t: &crate::library::Track) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&t.title, &t.artists, &t.album, &t.cover_key, &t.path).hash(&mut h);
    (t.year, t.track_no, t.duration_ms, &t.versions).hash(&mut h);
    h.finish()
}

/// Who to tell when the selection's count changes.
type Changed = Rc<RefCell<Option<Box<dyn Fn(u32)>>>>;

pub struct TrackTable {
    pub root: gtk::ScrolledWindow,
    /// What's selected (one row by a click; several while selecting).
    selection: gtk::MultiSelection,
    selecting: Rc<std::cell::Cell<bool>>,
    /// The round checks, shown while selecting.
    checks: gtk::ColumnViewColumn,
    changed: Changed,
    store: gio::ListStore,
    sorted: gtk::SortListModel,
    keys: Rc<RefCell<HashMap<i64, Keys>>>,
    /// The songs, in the order they were given.
    shown: RefCell<Vec<i64>>,
    album: gtk::ColumnViewColumn,
    /// The alphabet index, while the songs are in order of a name.
    pub letters: Rc<super::letters::Letters>,
}

/// The song a recycled cell's widget shows (kept as its name).
fn cell_song(w: &gtk::Widget) -> Option<i64> {
    w.widget_name().parse().ok()
}

/// Bind time: the cell now shows song `id`.
fn show_song(w: &impl IsA<gtk::Widget>, id: i64) {
    w.as_ref().set_widget_name(&id.to_string());
}

/// Right-click and long press on a cell: its song's menu.
fn cell_menu(ctx: &Rc<Ctx>, w: &impl IsA<gtk::Widget>) {
    let (c, weak) = (ctx.clone(), w.as_ref().downgrade());
    menus::attach(
        w,
        Rc::new(move || {
            let id = cell_song(&weak.upgrade()?)?;
            let t = c.lib.borrow().get(id).cloned()?;
            Some(menus::songs(&[t], menus::Place::default()))
        }),
    );
}

/// The song a recycled cell shows.
fn id_of(item: &gtk::ListItem) -> Option<i64> {
    item.item()
        .and_downcast::<glib::BoxedAnyObject>()
        .map(|o| *o.borrow::<i64>())
}

/// A column of plain text from `text`, sorted by `cmp`.
fn text_column(
    ctx: &Rc<Ctx>,
    title: &str,
    expand: bool,
    classes: &'static [&'static str],
    text: impl Fn(&crate::library::Track) -> String + 'static,
) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    let c = ctx.clone();
    factory.connect_setup(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            let l = label("", classes);
            // Numbers line up at their last digit.
            if classes.contains(&"numeric") {
                l.set_xalign(1.0);
            }
            cell_menu(&c, &l);
            item.set_child(Some(&l));
        }
    });
    let c = ctx.clone();
    factory.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let (Some(id), Some(l)) = (id_of(item), item.child().and_downcast::<gtk::Label>()) else {
            return;
        };
        show_song(&l, id);
        if let Some(t) = c.lib.borrow().get(id) {
            let s = text(t);
            if l.label() != s {
                l.set_label(&s);
            }
        }
    });
    gtk::ColumnViewColumn::builder()
        .title(title)
        .factory(&factory)
        .expand(expand)
        .resizable(true)
        .build()
}

/// The playing song's title is bold.
fn show_bold(title: &gtk::Widget, current: bool) {
    if current {
        title.add_css_class("current");
    } else {
        title.remove_css_class("current");
    }
}

/// The # cell: its number, or the bars while it's the current song.
fn show_playing(cell: &gtk::Widget, current: bool, playing: bool) {
    let Some(stack) = cell.downcast_ref::<gtk::Stack>() else {
        return;
    };
    stack.set_visible_child_name(if current { "playing" } else { "num" });
    if let Some(bars) = stack
        .child_by_name("playing")
        .and_downcast::<super::eq::Eq>()
    {
        set_eq_running(&bars, current && playing);
    }
}

impl TrackTable {
    /// `sort_key` is the setting that remembers the sort ("title:asc").
    pub fn new(ctx: &Rc<Ctx>, source: &'static str, sort_key: &'static str) -> Rc<Self> {
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        let keys: Rc<RefCell<HashMap<i64, Keys>>> = Rc::default();
        let view = gtk::ColumnView::builder()
            .show_row_separators(false)
            .show_column_separators(false)
            .reorderable(false)
            .css_classes(["track-table"])
            .build();
        let sorted = gtk::SortListModel::builder()
            .model(&store)
            .sorter(&view.sorter().expect("a column view has a sorter"))
            .incremental(true)
            .build();
        let selection = gtk::MultiSelection::new(Some(sorted.clone()));
        view.set_model(Some(&selection));
        let selecting: Rc<std::cell::Cell<bool>> = Rc::default();

        // SelectionMode: a round check on each row, while selecting.
        let check_f = gtk::SignalListItemFactory::new();
        check_f.connect_setup(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let check = gtk::CheckButton::builder()
                .can_focus(false)
                .can_target(false)
                .css_classes(["selection-mode"])
                .build();
            let ch = check.downgrade();
            item.connect_selected_notify(move |it| {
                if let Some(ch) = ch.upgrade() {
                    ch.set_active(it.is_selected());
                }
            });
            item.set_child(Some(&check));
        });
        check_f.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            if let (Some(id), Some(ch)) =
                (id_of(item), item.child().and_downcast::<gtk::CheckButton>())
            {
                show_song(&ch, id);
                ch.set_active(item.is_selected());
            }
        });
        let checks = gtk::ColumnViewColumn::builder()
            .factory(&check_f)
            .visible(false)
            .build();
        checks.set_fixed_width(56);

        // #: position, or moving bars for the playing song.
        let num = gtk::SignalListItemFactory::new();
        let c = ctx.clone();
        num.connect_setup(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let stack = gtk::Stack::new();
            stack.add_named(&label("", &["dim-label", "numeric"]), Some("num"));
            let bars = eq();
            bars.add_css_class("accent-eq");
            // In line with the numbers.
            bars.set_halign(gtk::Align::Start);
            stack.add_named(&bars, Some("playing"));
            c.watch_now(&stack, move |w, cur, playing| {
                show_playing(w, cur.is_some() && cur == cell_song(w), playing);
            });
            cell_menu(&c, &stack);
            // Sorting moves rows without binding them again: follow the
            // row's place.
            let st = stack.downgrade();
            item.connect_position_notify(move |it| {
                if let Some(l) = st
                    .upgrade()
                    .and_then(|s| s.child_by_name("num"))
                    .and_downcast::<gtk::Label>()
                {
                    l.set_label(&(it.position().saturating_add(1)).to_string());
                }
            });
            item.set_child(Some(&stack));
        });
        let c = ctx.clone();
        num.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let (Some(id), Some(stack)) = (id_of(item), item.child().and_downcast::<gtk::Stack>())
            else {
                return;
            };
            show_song(&stack, id);
            if let Some(l) = stack.child_by_name("num").and_downcast::<gtk::Label>() {
                l.set_label(&(item.position() + 1).to_string());
            }
            show_playing(
                stack.upcast_ref(),
                c.player.current() == Some(id),
                c.player.state() == crate::player::PlayState::Playing,
            );
        });
        let num_col = gtk::ColumnViewColumn::builder()
            .title("#")
            .factory(&num)
            .build();
        num_col.set_fixed_width(64);

        // Title. The bars in the first column mark the playing song.
        let title_f = gtk::SignalListItemFactory::new();
        let c = ctx.clone();
        title_f.connect_setup(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let l = label("", &["table-title"]);
            c.watch_now(&l, |w, cur, _| {
                show_bold(w, cur.is_some() && cur == cell_song(w))
            });
            cell_menu(&c, &l);
            item.set_child(Some(&l));
        });
        let c = ctx.clone();
        title_f.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let (Some(id), Some(l)) = (id_of(item), item.child().and_downcast::<gtk::Label>())
            else {
                return;
            };
            show_song(&l, id);
            if let Some(t) = c.lib.borrow().get(id) {
                let text = if t.versions.is_empty() {
                    t.title.clone()
                } else {
                    format!("{} ({})", t.title, t.versions.join(", "))
                };
                l.set_label(&text);
            }
            show_bold(l.upcast_ref(), c.player.current() == Some(id));
        });
        let title_col = gtk::ColumnViewColumn::builder()
            .title("Title")
            .factory(&title_f)
            .expand(true)
            .resizable(true)
            .build();

        let artist_col = text_column(ctx, "Artist", true, &["dim-label"], |t| t.artist_line());
        let album_col = text_column(ctx, "Album", true, &["dim-label"], |t| t.album.clone());
        let time_col = text_column(ctx, "Time", false, &["dim-label", "numeric"], |t| {
            fmt_time(t.duration_ms)
        });
        time_col.set_fixed_width(68);

        // The heart: always there on songs you like, on hover elsewhere.
        let heart_f = gtk::SignalListItemFactory::new();
        let c = ctx.clone();
        heart_f.connect_setup(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let b = heart_button(34, &["flat", "circular", "ract"]);
            // As big as the table's rows allow (style.css).
            b.set_size_request(-1, -1);
            let c2 = c.clone();
            b.connect_clicked(move |b| {
                if let Some(id) = cell_song(b.upcast_ref()) {
                    c2.toggle_fav(id);
                }
            });
            c.watch_any_fav(&b, |w, changed, on| {
                if cell_song(w) == Some(changed)
                    && let Some(b) = w.downcast_ref::<gtk::Button>()
                {
                    paint_heart(b, on);
                }
            });
            item.set_child(Some(&b));
        });
        let c = ctx.clone();
        heart_f.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            if let (Some(id), Some(b)) = (id_of(item), item.child().and_downcast::<gtk::Button>()) {
                show_song(&b, id);
                paint_heart(&b, c.is_fav(id));
            }
        });
        let heart_col = gtk::ColumnViewColumn::builder().factory(&heart_f).build();
        heart_col.set_fixed_width(52);

        // ⋮, shown on hover (and to the keyboard), the same as right-click.
        let more = gtk::SignalListItemFactory::new();
        let c = ctx.clone();
        more.connect_setup(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let mine: Rc<RefCell<glib::WeakRef<gtk::MenuButton>>> = Rc::default();
            let (c2, m) = (c.clone(), mine.clone());
            let b = menus::button(
                "More Options for This Song",
                Rc::new(move || {
                    let id = cell_song(m.borrow().upgrade()?.upcast_ref())?;
                    let t = c2.lib.borrow().get(id).cloned()?;
                    Some(menus::songs(&[t], menus::Place::default()))
                }),
            );
            mine.replace(b.downgrade());
            b.add_css_class("ract");
            item.set_child(Some(&b));
        });
        let c = ctx.clone();
        more.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let (Some(id), Some(b)) = (id_of(item), item.child().and_downcast::<gtk::MenuButton>())
            else {
                return;
            };
            show_song(&b, id);
            if let Some(t) = c.lib.borrow().get(id) {
                let tip = format!("More Options for {}", t.title);
                b.set_tooltip_text(Some(&tip));
                b.update_property(&[gtk::accessible::Property::Label(&tip)]);
            }
        });
        let more_col = gtk::ColumnViewColumn::builder().factory(&more).build();
        more_col.set_fixed_width(52);

        // Sorting: every column but # and ⋮.
        let sorter = |k: Rc<RefCell<HashMap<i64, Keys>>>,
                      by: fn(&Keys, &Keys) -> std::cmp::Ordering| {
            gtk::CustomSorter::new(move |a, b| {
                let id = |o: &glib::Object| {
                    o.downcast_ref::<glib::BoxedAnyObject>()
                        .map(|o| *o.borrow::<i64>())
                        .unwrap_or(0)
                };
                let keys = k.borrow();
                match (keys.get(&id(a)), keys.get(&id(b))) {
                    (Some(x), Some(y)) => by(x, y).into(),
                    _ => gtk::Ordering::Equal,
                }
            })
        };
        title_col.set_sorter(Some(&sorter(keys.clone(), |x, y| x.title.cmp(&y.title))));
        artist_col.set_sorter(Some(&sorter(keys.clone(), |x, y| {
            x.artist
                .cmp(&y.artist)
                .then(x.album.cmp(&y.album))
                .then(x.track.cmp(&y.track))
        })));
        album_col.set_sorter(Some(&sorter(keys.clone(), |x, y| {
            x.album.cmp(&y.album).then(x.track.cmp(&y.track))
        })));
        time_col.set_sorter(Some(&sorter(keys.clone(), |x, y| x.ms.cmp(&y.ms))));

        for col in [
            &checks,
            &num_col,
            &title_col,
            &artist_col,
            &album_col,
            &heart_col,
            &more_col,
            &time_col,
        ] {
            view.append_column(col);
        }
        title_col.set_id(Some("title"));
        artist_col.set_id(Some("artist"));
        album_col.set_id(Some("album"));
        time_col.set_id(Some("time"));

        // Time's heading stands over its numbers. GTK has no setting for
        // it, so it's done on the heading itself.
        let mut todo: Vec<gtk::Widget> = view.first_child().into_iter().collect();
        while let Some(w) = todo.pop() {
            if w.downcast_ref::<gtk::Label>()
                .is_some_and(|l| l.label() == "Time")
            {
                if let Some(b) = w.parent() {
                    b.set_halign(gtk::Align::End);
                }
                break;
            }
            let mut child = w.first_child();
            while let Some(c) = child {
                child = c.next_sibling();
                todo.push(c);
            }
        }

        // The remembered sort, then remember changes.
        let saved = ctx.prefs.string(sort_key);
        if let Some((col, dir)) = saved.split_once(':') {
            let column = [&title_col, &artist_col, &album_col, &time_col]
                .into_iter()
                .find(|c| c.id().as_deref() == Some(col));
            if let Some(column) = column {
                let order = if dir == "desc" {
                    gtk::SortType::Descending
                } else {
                    gtk::SortType::Ascending
                };
                view.sort_by_column(Some(column), order);
            }
        }
        let c = ctx.clone();
        if let Some(s) = view.sorter().and_downcast::<gtk::ColumnViewSorter>() {
            // A new order starts at its top: once the sorted rows arrive
            // (sorting happens a bit at a time), go to the first one.
            let to_top: Rc<std::cell::Cell<bool>> = Rc::default();
            let (t, v) = (to_top.clone(), view.downgrade());
            sorted.connect_items_changed(move |m, _, _, _| {
                if !t.get() {
                    return;
                }
                if let Some(v) = v.upgrade()
                    && m.n_items() > 0
                {
                    v.scroll_to(0, None, gtk::ListScrollFlags::NONE, None);
                }
                if m.pending() == 0 {
                    t.set(false);
                }
            });
            let (sm, v) = (sorted.clone(), view.downgrade());
            s.connect_changed(move |s, _| {
                // Sorted already (no sort, or a quick one): to the top now.
                if sm.pending() == 0 {
                    if let Some(v) = v.upgrade()
                        && sm.n_items() > 0
                    {
                        v.scroll_to(0, None, gtk::ListScrollFlags::NONE, None);
                    }
                } else {
                    to_top.set(true);
                }
                let value = match s.primary_sort_column().and_then(|c| c.id()) {
                    Some(id) => format!(
                        "{id}:{}",
                        if s.primary_sort_order() == gtk::SortType::Descending {
                            "desc"
                        } else {
                            "asc"
                        }
                    ),
                    None => String::new(),
                };
                c.prefs.set_string(sort_key, &value);
            });
        }

        let root = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["table-card"])
            .child(&view)
            .build();
        let changed: Changed = Rc::default();
        let ch = changed.clone();
        selection.connect_selection_changed(move |m, _, _| {
            if let Some(f) = ch.borrow().as_ref() {
                f(m.selection().size() as u32);
            }
        });
        // While selecting, a click toggles the song instead of selecting
        // only it.
        let click = gtk::GestureClick::builder().button(1).build();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (sel, on, model) = (selection.clone(), selecting.clone(), sorted.clone());
        click.connect_pressed(move |g, _, x, y| {
            if !on.get() {
                return;
            }
            let Some(view) = g.widget() else { return };
            let mut w = view.pick(x, y, gtk::PickFlags::DEFAULT);
            let id = loop {
                let Some(cur) = w else { return };
                if let Some(id) = cell_song(&cur) {
                    break id;
                }
                if cur == view {
                    return;
                }
                w = cur.parent();
            };
            let pos = (0..model.n_items()).find(|i| {
                model
                    .item(*i)
                    .and_downcast::<glib::BoxedAnyObject>()
                    .is_some_and(|o| *o.borrow::<i64>() == id)
            });
            if let Some(pos) = pos {
                g.set_state(gtk::EventSequenceState::Claimed);
                if sel.is_selected(pos) {
                    sel.unselect_item(pos);
                } else {
                    sel.select_item(pos, false);
                }
            }
        });
        view.add_controller(click);
        // Letters down the side when sorted by a name: worked out again once
        // the songs or their order have changed (which comes in steps).
        let (v, sm) = (view.downgrade(), sorted.downgrade());
        let letters = super::letters::Letters::new(&root, move |at| {
            let (Some(v), Some(m)) = (v.upgrade(), sm.upgrade()) else {
                return;
            };
            if at < m.n_items() {
                // From below, so it lands at the top.
                if let Some(a) = v.vadjustment() {
                    a.set_value(a.upper());
                }
                v.scroll_to(at, None, gtk::ListScrollFlags::NONE, None);
            }
        });
        let soon: Rc<std::cell::Cell<bool>> = Rc::default();
        let (lt, kt, v, sm) = (
            Rc::downgrade(&letters),
            keys.clone(),
            view.downgrade(),
            sorted.downgrade(),
        );
        let relabel: Rc<dyn Fn()> = Rc::new(move || {
            if soon.replace(true) {
                return;
            }
            let (lt, keys, v, sm, soon) =
                (lt.clone(), kt.clone(), v.clone(), sm.clone(), soon.clone());
            glib::idle_add_local_once(move || {
                soon.set(false);
                let (Some(letters), Some(v), Some(m)) = (lt.upgrade(), v.upgrade(), sm.upgrade())
                else {
                    return;
                };
                if m.pending() > 0 {
                    return;
                }
                let name: Option<fn(&Keys) -> &String> = v
                    .sorter()
                    .and_downcast::<gtk::ColumnViewSorter>()
                    .and_then(|s| s.primary_sort_column())
                    .and_then(|c| match c.id().as_deref() {
                        Some("title") => Some((|k: &Keys| &k.title) as fn(&Keys) -> &String),
                        Some("artist") => Some(|k: &Keys| &k.artist),
                        Some("album") => Some(|k: &Keys| &k.album),
                        _ => None,
                    });
                let Some(name) = name else {
                    return letters.set(std::iter::empty());
                };
                let keys = keys.borrow();
                letters.set((0..m.n_items()).filter_map(|i| {
                    let o = m.item(i).and_downcast::<glib::BoxedAnyObject>()?;
                    let id = *o.borrow::<i64>();
                    keys.get(&id).map(|k| name(k).clone())
                }));
            });
        });
        let r = relabel.clone();
        sorted.connect_items_changed(move |_, _, _, _| r());
        let r = relabel.clone();
        sorted.connect_pending_notify(move |_| r());
        if let Some(s) = view.sorter() {
            s.connect_changed(move |_, _| relabel());
        }
        let table = Rc::new(TrackTable {
            root,
            selection,
            selecting,
            checks,
            changed,
            store,
            shown: RefCell::default(),
            sorted,
            keys,
            album: album_col,
            letters,
        });

        // Double-click or Enter: play from here, in the order shown.
        let (c, w) = (ctx.clone(), Rc::downgrade(&table));
        view.connect_activate(move |_, pos| {
            if let Some(t) = w.upgrade() {
                let ids = t.ids();
                c.play_song(ids, pos as usize, source);
            }
        });
        table
    }

    /// Show `ids` (in their own order until a column is sorted).
    pub fn set_ids(&self, ctx: &Ctx, ids: &[i64]) {
        let mut keys = HashMap::with_capacity(ids.len());
        {
            let lib = ctx.lib.borrow();
            for id in ids {
                if let Some(t) = lib.get(*id) {
                    keys.insert(
                        *id,
                        Keys {
                            title: t.title.to_lowercase(),
                            artist: t.artist_line().to_lowercase(),
                            album: t.album.to_lowercase(),
                            track: t.track_no,
                            ms: t.duration_ms,
                            look: look(t),
                        },
                    );
                }
            }
        }
        // The same songs, looking the same: nothing to do.
        let same = *self.shown.borrow() == ids && *self.keys.borrow() == keys;
        if same {
            return;
        }
        *self.keys.borrow_mut() = keys;
        *self.shown.borrow_mut() = ids.to_vec();
        let objs: Vec<glib::BoxedAnyObject> = ids
            .iter()
            .map(|id| glib::BoxedAnyObject::new(*id))
            .collect();
        self.store.splice(0, self.store.n_items(), &objs);
    }

    /// The songs in the order shown.
    pub fn ids(&self) -> Vec<i64> {
        (0..self.sorted.n_items())
            .filter_map(|i| self.sorted.item(i))
            .filter_map(|o| o.downcast::<glib::BoxedAnyObject>().ok())
            .map(|o| *o.borrow::<i64>())
            .collect()
    }

    /// Album only where there's room for it.
    pub fn set_roomy(&self, roomy: bool) {
        self.album.set_visible(roomy);
    }

    /// Sort by the column `id` ("title", "artist", "album", "time").
    #[cfg(feature = "devtools")]
    pub fn sort_by(&self, id: &str, descending: bool) {
        let Some(view) = self.root.child().and_downcast::<gtk::ColumnView>() else {
            return;
        };
        let cols = view.columns();
        let col = (0..cols.n_items())
            .filter_map(|i| cols.item(i).and_downcast::<gtk::ColumnViewColumn>())
            .find(|c| c.id().as_deref() == Some(id));
        let order = if descending {
            gtk::SortType::Descending
        } else {
            gtk::SortType::Ascending
        };
        view.sort_by_column(col.as_ref(), order);
    }

    pub fn clear(&self) {
        self.store.remove_all();
        self.shown.borrow_mut().clear();
        self.keys.borrow_mut().clear();
    }
}

impl super::selection::Selectable for TrackTable {
    fn set_selecting(&self, on: bool) {
        self.selecting.set(on);
        self.checks.set_visible(on);
        if !on {
            self.selection.unselect_all();
        }
    }

    fn select_all(&self) {
        self.selection.select_all();
    }

    fn selected_songs(&self) -> Vec<i64> {
        super::selection::positions(&self.selection.selection())
            .into_iter()
            .filter_map(|p| self.sorted.item(p))
            .filter_map(|o| o.downcast::<glib::BoxedAnyObject>().ok())
            .map(|o| *o.borrow::<i64>())
            .collect()
    }

    fn n_selected(&self) -> u32 {
        self.selection.selection().size() as u32
    }

    fn on_changed(&self, f: Box<dyn Fn(u32)>) {
        self.changed.replace(Some(f));
    }

    #[cfg(feature = "devtools")]
    fn choose(&self, positions: &[u32]) {
        for p in positions {
            self.selection.select_item(*p, false);
        }
    }
}
