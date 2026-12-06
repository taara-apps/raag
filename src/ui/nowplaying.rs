//! Now Playing: a full-window view that slides up over everything, with a
//! floating cover, the hero seek bar, and Lyrics / Up Next / Details.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use super::backdrop::{Backdrop, FloatingCover, Mode};
use super::common::{CoverThumb, fmt_time, label, set_text};
use super::icons::{icon, set_icon};
use super::lyrics::LyricsView;
use super::seek::{Seek, Variant};
use super::widgets::{eq, heart, icon_button, plural, set_eq_running};
use crate::app::{Ctx, ProgressStyle};
use crate::library::Track;
use crate::player::Repeat;

/// Up Next rows built at a time.
const QUEUE_PAGE: usize = 100;

pub struct NowPlaying {
    pub root: gtk::Overlay,
    pub tabs_widget: adw::ToggleGroup,
    pub close: gtk::Button,
    pub body: gtk::Box,
    pub left: gtk::Box,
    pub cover: FloatingCover,
    tabs: adw::ToggleGroup,
    stack: gtk::Stack,
    from: gtk::Label,
    title: gtk::Label,
    artist: gtk::Button,
    album: gtk::Button,
    dot: gtk::Label,
    heart_slot: gtk::Box,
    seek: Seek,
    pos: gtk::Label,
    left_time: gtk::Label,
    style_name: gtk::Label,
    play: super::icons::PlayMorph,
    shuffle: gtk::Button,
    repeat: gtk::Button,
    repeat_img: gtk::Image,
    pub lyrics: Rc<LyricsView>,
    queue: gtk::ListBox,
    queue_meta: gtk::Label,
    pub reorder: Rc<super::reorder::Reorder>,
    queue_scroll: gtk::ScrolledWindow,
    /// How many Up Next rows to build, and where in the queue they stop.
    queue_limit: std::cell::Cell<usize>,
    queue_end: std::cell::Cell<usize>,
    queue_loading: std::cell::Cell<bool>,
    volume: gtk::Scale,
    volume_handler: gtk::glib::SignalHandlerId,
    queue_clear: gtk::Button,
    qtabs: adw::ToggleGroup,
    qstack: gtk::Stack,
    related: Rc<Suggestions>,
    random: Rc<Suggestions>,
    details: gtk::ListBox,
    /// Lyrics/details/queue are built only while Now Playing is visible.
    open: std::cell::Cell<bool>,
    stale_track: std::cell::Cell<bool>,
    stale_queue: std::cell::Cell<bool>,
    preparing: std::cell::Cell<bool>,
    /// Bumped by each change; preparation waits for the last one.
    prepare_gen: std::cell::Cell<u64>,
    playing: std::cell::Cell<bool>,
    last_pos: std::cell::Cell<(u64, u64)>,
}

impl NowPlaying {
    pub fn new(ctx: &Rc<Ctx>) -> Rc<Self> {
        let root = gtk::Overlay::builder().css_classes(["np"]).build();
        root.set_child(Some(&Backdrop::new(ctx.vibe.clone(), Mode::Immersive)));
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_overlay(&content);

        // Header: close · Lyrics / Up Next / Details · window close
        // One way out, where the window's close usually is: ✕ closes the
        // player (not Raag).
        let close = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text("Close Player")
            .valign(gtk::Align::Center)
            .css_classes(["circular", "np-close"])
            .build();
        close.update_property(&[gtk::accessible::Property::Label("Close Player")]);
        close.set_size_request(34, 34);
        let tabs = adw::ToggleGroup::builder().homogeneous(true).build();
        tabs.add_css_class("capsule");
        for (name, text) in [
            ("lyrics", "Lyrics"),
            ("queue", "Up Next"),
            ("details", "Details"),
        ] {
            tabs.add(adw::Toggle::builder().name(name).label(text).build());
        }
        tabs.set_active_name(Some("lyrics"));
        tabs.set_size_request(360, -1);
        let head = gtk::CenterBox::builder()
            .margin_start(6)
            .margin_end(6)
            .css_classes(["np-head"])
            .build();

        head.set_center_widget(Some(&tabs));
        head.set_end_widget(Some(&close));
        let handle = gtk::WindowHandle::builder().child(&head).build();
        content.append(&handle);

        // Left column
        let left = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(20)
            .valign(gtk::Align::Center)
            .width_request(320)
            .build();
        let cover = FloatingCover::new(ctx.vibe.clone(), 320);
        left.append(&cover);
        let info = gtk::Box::builder().spacing(12).build();
        let words = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .build();
        let from = label("", &["np-dim", "np-from"]);
        let title = label("", &["np-title"]);
        let links = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        // Long credits must ellipsize, or they widen the whole column.
        let link = |classes: &[&str]| {
            let l = gtk::Label::builder()
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .xalign(0.0)
                .build();

            gtk::Button::builder()
                .child(&l)
                .css_classes(classes.to_vec())
                .build()
        };
        let artist = link(&["flat", "link-btn", "np-artist"]);
        artist.set_hexpand(false);
        let dot = label("·", &["np-dim"]);
        let album = link(&["flat", "link-btn", "np-album"]);
        links.append(&artist);
        links.append(&dot);
        links.append(&album);
        words.append(&from);
        words.append(&title);
        words.append(&links);
        info.append(&words);
        let heart_slot = gtk::Box::builder().valign(gtk::Align::Center).build();
        info.append(&heart_slot);
        left.append(&info);

        let seek = Seek::new(ctx.vibe.clone(), Variant::Hero);
        seek.set_style(ctx.progress_style());
        let times = gtk::CenterBox::new();
        let pos = label("0:00", &["np-dim", "caption-12", "numeric"]);
        let left_time = label("-0:00", &["np-dim", "caption-12", "numeric"]);
        let chip_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        chip_box.append(&icon("cycle", 12));
        let style_name = label(ctx.progress_style().name(), &[]);
        chip_box.append(&style_name);
        let chip = gtk::Button::builder()
            .child(&chip_box)
            .css_classes(["flat", "stchip"])
            .tooltip_text("Change progress bar style")
            .build();
        times.set_start_widget(Some(&pos));
        times.set_center_widget(Some(&chip));
        times.set_end_widget(Some(&left_time));
        let seek_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .build();
        seek_box.append(&seek);
        seek_box.append(&times);
        left.append(&seek_box);

        let shuffle = icon_button("shuffle", 20, "Shuffle", &["flat", "circular", "fb"]);
        shuffle.set_size_request(44, 44);
        let prev = icon_button("prev", 20, "Previous", &["flat", "circular", "fb"]);
        prev.set_size_request(52, 52);
        let play_img = super::icons::PlayMorph::new(28);
        let play = gtk::Button::builder()
            .child(&play_img.image)
            .css_classes(["circular", "suggested-action", "np-play"])
            .tooltip_text("Play")
            .build();
        play.set_size_request(72, 72);
        let ring = super::backdrop::PulseRing::new(ctx.vibe.clone());
        let play_wrap = gtk::Overlay::builder().valign(gtk::Align::Center).build();
        play_wrap.set_child(Some(&play));
        play_wrap.add_overlay(&ring);
        let next = icon_button("next", 20, "Next", &["flat", "circular", "fb"]);
        next.set_size_request(52, 52);
        let repeat_img = icon("repeat", 20);
        let repeat = gtk::Button::builder()
            .child(&repeat_img)
            .css_classes(["flat", "circular", "fb"])
            .valign(gtk::Align::Center)
            .tooltip_text("Repeat: off")
            .build();
        repeat.set_size_request(44, 44);
        let controls = gtk::CenterBox::new();
        controls.set_start_widget(Some(&shuffle));
        let mid = gtk::Box::builder().spacing(20).build();
        mid.append(&prev);
        mid.append(&play_wrap);
        mid.append(&next);
        controls.set_center_widget(Some(&mid));
        controls.set_end_widget(Some(&repeat));
        left.append(&controls);
        // Volume (FullPlayer guide), in step with the bar's.
        let volume_row = gtk::Box::builder()
            .spacing(10)
            .margin_start(8)
            .margin_end(8)
            .build();
        let quiet = gtk::Image::from_icon_name("audio-volume-low-symbolic");
        quiet.add_css_class("dim-label");
        let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.01);
        volume.set_hexpand(true);
        volume.set_draw_value(false);
        volume.set_value(ctx.player.volume());
        volume.set_tooltip_text(Some("Volume"));
        volume.update_property(&[gtk::accessible::Property::Label("Volume")]);
        let loud = gtk::Image::from_icon_name("audio-volume-high-symbolic");
        loud.add_css_class("dim-label");
        volume_row.append(&quiet);
        volume_row.append(&volume);
        volume_row.append(&loud);
        left.append(&volume_row);
        let c = ctx.clone();
        let volume_handler = volume.connect_value_changed(move |s| c.set_volume(s.value()));

        // Right: lyrics / queue / details
        let lyrics = LyricsView::new(ctx.vibe.clone());
        let queue_meta = label("", &["np-dim", "caption-13"]);
        let qhead = gtk::Box::builder()
            .margin_start(18)
            .margin_end(18)
            .margin_top(14)
            .margin_bottom(8)
            .build();
        // Queue, and two kinds of songs to add to it.
        let qtabs = adw::ToggleGroup::builder()
            .valign(gtk::Align::Center)
            .css_classes(["round"])
            .build();
        for (name, text, tip) in [
            ("queue", "Queue", "What plays next"),
            ("related", "Related", "Songs that go with the one playing"),
            ("random", "Random", "A handful from your library"),
        ] {
            qtabs.add(
                adw::Toggle::builder()
                    .name(name)
                    .label(text)
                    .tooltip(tip)
                    .build(),
            );
        }
        qtabs.set_active_name(Some("queue"));
        qhead.append(&qtabs);
        // Double-click or Enter plays a song now (one click doesn't).
        let queue = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .activate_on_single_click(false)
            .css_classes(["queue-list"])
            .build();
        let c = ctx.clone();
        queue.connect_row_activated(move |_, row| {
            let Ok(i) = row.widget_name().parse::<usize>() else {
                return;
            };
            if Some(i) == c.player.queue().1 {
                c.player.play_pause();
            } else {
                c.player.jump(i);
            }
        });
        let qscroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&queue)
            .build();
        let reorder = {
            let c = ctx.clone();
            super::reorder::Reorder::new(
                &queue,
                &qscroll,
                Rc::new(move |from, to| c.player.move_item(from, to)),
            )
        };
        let qpanel = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["np-panel"])
            .margin_top(8)
            .build();
        let related = Suggestions::new(ctx, "related");
        let random = Suggestions::new(ctx, "random");
        let qstack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .transition_duration(150)
            .vexpand(true)
            .build();
        let qbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
        // How much is up next, and Clear (with Undo).
        let meta_row = gtk::Box::builder()
            .spacing(6)
            .margin_start(18)
            .margin_end(12)
            .margin_top(2)
            .margin_bottom(6)
            .build();
        queue_meta.set_hexpand(true);
        meta_row.append(&queue_meta);
        let queue_clear = gtk::Button::builder()
            .label("Clear")
            .tooltip_text("Remove everything up next")
            .css_classes(["flat"])
            .valign(gtk::Align::Center)
            .build();
        let c = ctx.clone();
        queue_clear.connect_clicked(move |_| c.clear_queue());
        meta_row.append(&queue_clear);
        qbox.append(&meta_row);
        qbox.append(&reorder.root);
        qstack.add_named(&qbox, Some("queue"));
        qstack.add_named(&related.root, Some("related"));
        qstack.add_named(&random.root, Some("random"));
        qpanel.append(&qhead);
        qpanel.append(&qstack);
        let qclamp = adw::Clamp::builder()
            .maximum_size(560)
            .child(&qpanel)
            .build();
        let details = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list", "np-details"])
            .valign(gtk::Align::Start)
            .build();
        let dscroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(
                &adw::Clamp::builder()
                    .maximum_size(560)
                    .margin_top(8)
                    .margin_bottom(16)
                    .child(&details)
                    .build(),
            )
            .build();
        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .hexpand(true)
            .build();
        stack.add_named(&lyrics.root, Some("lyrics"));
        stack.add_named(&qclamp, Some("queue"));
        stack.add_named(&dscroll, Some("details"));

        let body = gtk::Box::builder()
            .spacing(56)
            .margin_start(48)
            .margin_end(48)
            .margin_bottom(28)
            .vexpand(true)
            .build();
        body.append(&left);
        body.append(&stack);
        // On windows too short for the player, it scrolls instead of
        // cutting off the controls.
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&body)
            .css_classes(["np-scroll"])
            .build();
        content.append(&scroll);

        let np = Rc::new(NowPlaying {
            tabs_widget: tabs.clone(),
            root,
            close,
            body,
            left,
            cover,
            tabs,
            stack,
            from,
            title,
            artist,
            album,
            dot,
            heart_slot,
            seek,
            pos,
            left_time,
            style_name,
            play: play_img,
            shuffle,
            repeat,
            repeat_img,
            lyrics,
            queue,
            queue_meta,
            reorder,
            queue_scroll: qscroll.clone(),
            queue_limit: std::cell::Cell::new(QUEUE_PAGE),
            queue_end: std::cell::Cell::new(0),
            queue_loading: std::cell::Cell::new(false),
            volume,
            volume_handler,
            queue_clear,
            qtabs: qtabs.clone(),
            qstack,
            related,
            random,
            details,
            open: std::cell::Cell::new(false),
            stale_track: std::cell::Cell::new(true),
            stale_queue: std::cell::Cell::new(true),
            preparing: std::cell::Cell::new(false),
            prepare_gen: std::cell::Cell::new(0),
            playing: std::cell::Cell::new(false),
            last_pos: std::cell::Cell::new((0, 0)),
        });

        // Near the bottom of Up Next (by wheel, keys or a swipe): more rows,
        // added when idle so nothing changes mid-layout.
        let (c, weak) = (ctx.clone(), Rc::downgrade(&np));
        np.queue_scroll
            .vadjustment()
            .connect_value_changed(move |a| {
                if a.value() + a.page_size() < a.upper() - 200.0 {
                    return;
                }
                let Some(np) = weak.upgrade() else { return };
                if np.queue_loading.replace(true) {
                    return;
                }
                let (c, weak) = (c.clone(), weak.clone());
                glib::idle_add_local_once(move || {
                    if let Some(np) = weak.upgrade() {
                        np.load_more_queue(&c);
                        np.queue_loading.set(false);
                    }
                });
            });

        let (c, weak) = (ctx.clone(), Rc::downgrade(&np));
        qtabs.connect_active_name_notify(move |g| {
            let Some(np) = weak.upgrade() else { return };
            if let Some(n) = g.active_name() {
                np.qstack.set_visible_child_name(&n);
            }
            np.catch_up(&c);
        });
        let s = np.stack.clone();
        let (c, weak) = (ctx.clone(), Rc::downgrade(&np));
        np.tabs.connect_active_name_notify(move |g| {
            if let Some(n) = g.active_name() {
                s.set_visible_child_name(&n);
            }
            if let Some(np) = weak.upgrade() {
                np.catch_up(&c);
            }
        });
        let c = ctx.clone();
        np.close.connect_clicked(move |_| c.ui().close_np());
        let c = ctx.clone();
        np.shuffle.connect_clicked(move |_| c.toggle_shuffle());
        let c = ctx.clone();
        prev.connect_clicked(move |_| c.player.previous());
        let c = ctx.clone();
        play.connect_clicked(move |_| c.player.play_pause());
        let c = ctx.clone();
        next.connect_clicked(move |_| c.player.next());
        let c = ctx.clone();
        np.repeat.connect_clicked(move |_| c.cycle_repeat());
        let c = ctx.clone();
        np.seek
            .connect_seek(move |f| c.player.seek_ms((f * c.player.duration_ms() as f64) as u64));
        let c = ctx.clone();
        chip.connect_clicked(move |_| {
            let cur = c.progress_style();
            let i = ProgressStyle::ALL
                .iter()
                .position(|s| *s == cur)
                .unwrap_or(0);
            c.set_progress_style(ProgressStyle::ALL[(i + 1) % ProgressStyle::ALL.len()]);
        });
        let c = ctx.clone();
        np.artist.connect_clicked(move |_| {
            let name = c.player.current().and_then(|id| {
                c.lib
                    .borrow()
                    .get(id)
                    .map(|t| t.primary_artist().to_string())
            });
            if let Some(n) = name {
                c.ui().show_artist(&c, &n);
            }
        });
        let c = ctx.clone();
        np.album.connect_clicked(move |_| {
            let key = c.player.current().and_then(|id| {
                let lib = c.lib.borrow();
                lib.get(id)
                    .and_then(|t| lib.album_of(t).map(|a| a.key.clone()))
            });
            if let Some(k) = key {
                c.ui().show_album(&c, &k);
            }
        });
        np.set_modes(ctx);
        np
    }

    /// Short windows: just the player (title, seek, controls); the lyrics,
    /// queue and details come back when there's room.
    pub fn set_short(&self, short: bool) {
        self.stack.set_visible(!short);
        self.tabs_widget.set_visible(!short);
    }

    /// The tab showing: "lyrics", "queue" or "details".
    pub fn tab(&self) -> Option<String> {
        self.tabs.active_name().map(|s| s.to_string())
    }

    pub fn set_tab(&self, tab: &str) {
        self.tabs.set_active_name(Some(tab));
    }

    /// Called when Now Playing opens or changes tab: build what went stale.
    pub fn set_open(&self, ctx: &Rc<Ctx>, open: bool) {
        self.open.set(open);
        self.sync_live();
        if open {
            let (pos, dur) = self.last_pos.get();
            self.set_position(pos, dur);
        }
        if open {
            self.catch_up(ctx);
        }
    }

    /// Bring stale parts up to date: right away while showing, otherwise in
    /// the background when the app is idle, so opening Now Playing never has
    /// to build anything in the middle of its slide.
    fn catch_up(&self, ctx: &Rc<Ctx>) {
        if !self.open.get() {
            self.prepare_later(ctx);
            return;
        }
        self.rebuild_track(ctx);
        if self.tabs.active_name().as_deref() == Some("queue") {
            match self.qtabs.active_name().as_deref() {
                Some("related") => self.related.show(ctx, false),
                Some("random") => self.random.show(ctx, false),
                _ => {
                    if self.stale_queue.get() {
                        self.rebuild_queue(ctx);
                    }
                }
            }
        }
    }

    fn rebuild_track(&self, ctx: &Rc<Ctx>) {
        if self.stale_track.replace(false) {
            let t = ctx
                .player
                .current()
                .and_then(|id| ctx.lib.borrow().get(id).cloned());
            crate::debug::timed("now playing: lyrics", || {
                self.lyrics.set_track(ctx, t.as_ref())
            });
            if let Some(t) = &t {
                self.set_details(ctx, t);
            }
        }
    }

    fn prepare_later(&self, ctx: &Rc<Ctx>) {
        // Wait for things to settle (songs skipped in a row, a queue being
        // edited) so the work happens once, and not while you scroll.
        let generation = self.prepare_gen.get() + 1;
        self.prepare_gen.set(generation);
        if self.preparing.get() {
            return;
        }
        let c = ctx.clone();
        glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || {
            let np = &c.ui().np;
            if np.prepare_gen.get() == generation {
                np.prepare_now(&c);
            }
        });
    }

    fn prepare_now(&self, ctx: &Rc<Ctx>) {
        if self.preparing.replace(true) {
            return;
        }
        // One part per idle moment: lyrics and details first, then the queue.
        let c = ctx.clone();
        glib::idle_add_local_full(glib::Priority::LOW, move || {
            let np = &c.ui().np;
            if np.stale_track.get() {
                np.rebuild_track(&c);
                return glib::ControlFlow::Continue;
            }
            if np.stale_queue.get() {
                np.rebuild_queue(&c);
            }
            np.preparing.set(false);
            glib::ControlFlow::Break
        });
    }

    pub fn set_track(&self, ctx: &Rc<Ctx>, t: Option<&Track>) {
        while let Some(c) = self.heart_slot.first_child() {
            self.heart_slot.remove(&c);
        }
        // Lyrics, details and the queue are rebuilt lazily.
        self.stale_track.set(true);
        self.stale_queue.set(true);
        let Some(t) = t else {
            self.lyrics.set_track(ctx, None);
            self.title.set_label("Nothing playing");
            self.from.set_label("");
            set_link(&self.artist, "Pick something from your library");
            self.album.set_visible(false);
            self.dot.set_visible(false);
            self.stale_track.set(false);
            return;
        };
        let source = ctx.source.borrow().clone();
        self.from.set_label(&format!(
            "Playing from {}",
            if source.is_empty() {
                t.album.clone()
            } else {
                source
            }
        ));
        self.title.set_label(&t.title);
        set_link(&self.artist, &t.artist_line());
        let show_album = !t.is_single && !t.album.is_empty();
        set_link(&self.album, &t.album);
        self.album.set_visible(show_album);
        self.dot.set_visible(show_album);
        match t.video_id().filter(|_| t.is_online()) {
            Some(v) => self
                .heart_slot
                .append(&super::widgets::download_button(ctx, v, &t.title, 44)),
            None => self
                .heart_slot
                .append(&heart(ctx, t.id, 44, &["flat", "circular", "fb"])),
        }
        self.catch_up(ctx);
    }

    fn set_details(&self, ctx: &Ctx, t: &Track) {
        self.details.remove_all();
        let lib = ctx.lib.borrow();
        let album = lib.album_of(t);
        let path = t
            .path
            .strip_prefix(gtk::glib::home_dir())
            .map(|p| format!("~/{}", p.display()))
            .unwrap_or_else(|_| t.path.display().to_string());
        let mut rows: Vec<(&str, String)> =
            vec![("Title", t.title.clone()), ("Artist", t.artist_line())];
        if !t.album.is_empty() {
            rows.push(("Album", t.album.clone()));
        }
        if let Some(a) = album {
            let discs: Vec<u32> = a
                .tracks
                .iter()
                .filter_map(|id| lib.get(*id).map(|t| t.disc_no))
                .collect();
            let on_disc = discs.iter().filter(|d| **d == t.disc_no).count();
            rows.push(("Track", format!("{} of {on_disc}", t.track_no)));
            if on_disc < discs.len() {
                rows.push(("Disc", t.disc_no.to_string()));
            }
        }
        if let Some(y) = t.year {
            rows.push(("Year", y.to_string()));
        }
        if !t.versions.is_empty() {
            rows.push(("Version", t.versions.join(" · ")));
        }
        if let Some(n) = &t.note {
            rows.push(("Note", n.clone()));
        }
        rows.push(("Length", fmt_time(t.duration_ms)));
        rows.push(("Format", t.format()));
        if let Some(s) = ctx.stats.borrow().get(t.id) {
            rows.push(("Plays", format!("{} · {} skipped", s.completes, s.skips)));
        }
        rows.push(("File", path));
        for (k, v) in rows {
            let b = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(1)
                .margin_start(14)
                .margin_end(14)
                .margin_top(10)
                .margin_bottom(10)
                .build();
            b.append(&label(k, &["np-dim", "caption-12"]));
            let val = gtk::Label::builder()
                .label(&v)
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .selectable(true)
                .build();
            b.append(&val);
            self.details.append(
                &gtk::ListBoxRow::builder()
                    .child(&b)
                    .activatable(false)
                    .build(),
            );
        }
    }

    pub fn set_playing(&self, playing: bool) {
        self.play.set_playing(playing);
        if let Some(b) = self.play.image.parent() {
            let label = if playing { "Pause" } else { "Play" };
            b.set_tooltip_text(Some(label));
            b.update_property(&[gtk::accessible::Property::Label(label)]);
        }
        self.playing.set(playing);
        self.sync_live();
    }

    /// Endless CSS animations (the play ring, instrumental dots) only run
    /// while Now Playing is open and playing: GTK keeps animating them, and
    /// repainting at 60 fps, even while they're out of sight.
    fn sync_live(&self) {
        if self.open.get() && self.playing.get() {
            self.root.add_css_class("live")
        } else {
            self.root.remove_css_class("live")
        }
    }

    /// Nothing here is visible while closed, so it only catches up on open.
    pub fn set_position(&self, pos: u64, dur: u64) {
        self.last_pos.set((pos, dur));
        if !self.open.get() {
            return;
        }
        self.seek.set_duration(dur);
        self.seek.set_fraction(if dur > 0 {
            pos as f64 / dur as f64
        } else {
            0.0
        });
        set_text(&self.pos, &fmt_time(pos));
        set_text(
            &self.left_time,
            &format!("-{}", fmt_time(dur.saturating_sub(pos))),
        );
        self.lyrics.set_position(pos);
    }

    /// The stream's volume changed (ours, a shortcut, GNOME's): follow it.
    pub fn show_volume(&self, v: f64) {
        if (self.volume.value() - v).abs() > 0.001 {
            self.volume.block_signal(&self.volume_handler);
            self.volume.set_value(v);
            self.volume.unblock_signal(&self.volume_handler);
        }
    }

    pub fn set_modes(&self, ctx: &Ctx) {
        let on = |b: &gtk::Button, v: bool| {
            if v {
                b.add_css_class("on")
            } else {
                b.remove_css_class("on")
            }
        };
        on(&self.shuffle, ctx.player.shuffle());
        let r = ctx.player.repeat();
        on(&self.repeat, r != Repeat::Off);
        set_icon(
            &self.repeat_img,
            if r == Repeat::One {
                "repeat-one"
            } else {
                "repeat"
            },
        );
        super::widgets::say_modes(&self.shuffle, &self.repeat, ctx.player.shuffle(), r);
    }

    pub fn set_style(&self, s: ProgressStyle) {
        self.seek.set_style(s);
        self.style_name.set_label(s.name());
    }

    /// Up Next's own tabs: "queue", "related" or "random".
    #[cfg(feature = "devtools")]
    pub fn set_queue_tab(&self, name: &str) {
        self.qtabs.set_active_name(Some(name));
    }

    pub fn refresh_queue(&self, ctx: &Rc<Ctx>) {
        self.stale_queue.set(true);
        if self.open.get() && self.tabs.active_name().as_deref() == Some("queue") {
            self.rebuild_queue(ctx);
        } else {
            self.prepare_later(ctx);
        }
    }

    fn rebuild_queue(&self, ctx: &Rc<Ctx>) {
        let _t = crate::debug::Timer::new("now playing: queue");
        self.stale_queue.set(false);
        self.queue.remove_all();
        let (queue, index) = ctx.player.queue();
        let cur = index.unwrap_or(0);
        let remaining = queue.len().saturating_sub(cur + 1);
        let mut meta = if remaining > 0 {
            format!("{} up next", plural(remaining, "song"))
        } else {
            "Last song".into()
        };
        if ctx.player.shuffle() {
            meta.push_str(" · smart shuffle");
        } else if ctx.player.autoplay() && ctx.player.repeat() == Repeat::Off {
            meta.push_str(" · keeps going");
        }
        self.queue_meta.set_label(&meta);
        self.queue_clear.set_visible(remaining > 0);
        // Show a little history and what's coming, a screenful or several at
        // a time: reaching the bottom brings the next lot.
        let start = cur.saturating_sub(3);
        let end = queue.len().min(start + self.queue_limit.get());
        self.reorder.clear();
        self.append_queue_rows(ctx, &queue, index, start..end);
    }

    /// The next lot of Up Next rows, when the list is scrolled to its end.
    fn load_more_queue(&self, ctx: &Rc<Ctx>) {
        // Not under a held row, and a stale list is about to be rebuilt.
        if self.reorder.is_dragging() || self.stale_queue.get() {
            return;
        }
        let (queue, index) = ctx.player.queue();
        let from = self.queue_end.get();
        if from >= queue.len() {
            return;
        }
        self.queue_limit.set(self.queue_limit.get() + QUEUE_PAGE);
        let end = queue.len().min(from + QUEUE_PAGE);
        self.append_queue_rows(ctx, &queue, index, from..end);
    }

    /// A queue was started afresh: back to the first lot, at the top.
    pub fn new_queue(&self) {
        self.queue_limit.set(QUEUE_PAGE);
        self.queue_scroll.vadjustment().set_value(0.0);
    }

    fn append_queue_rows(
        &self,
        ctx: &Rc<Ctx>,
        queue: &[i64],
        index: Option<usize>,
        range: std::ops::Range<usize>,
    ) {
        let cur = index.unwrap_or(0);
        self.queue_end.set(range.end);
        let lib = ctx.lib.borrow();
        for i in range {
            let Some(t) = lib.get(queue[i]) else { continue };
            let is_cur = Some(i) == index;
            let row_box = gtk::Box::builder()
                .spacing(12)
                .margin_start(8)
                .margin_end(6)
                .margin_top(6)
                .margin_bottom(6)
                .build();
            let grip = icon("grip", 16);
            grip.add_css_class("drag-handle");
            grip.set_tooltip_text(Some("Drag to reorder"));
            row_box.append(&grip);
            let cov = CoverThumb::new(40);
            cov.frame.add_css_class("small");
            cov.load(ctx, t);
            let cov_o = gtk::Overlay::new();
            cov_o.set_child(Some(&cov.frame));
            if is_cur {
                let shade = gtk::Box::builder().css_classes(["cov-shade"]).build();
                let e = eq();
                e.add_css_class("white-eq");
                set_eq_running(&e, ctx.player.state() == crate::player::PlayState::Playing);
                shade.append(&e);
                e.set_hexpand(true);
                cov_o.add_overlay(&shade);
            }
            row_box.append(&cov_o);
            let text = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .hexpand(true)
                .valign(gtk::Align::Center)
                .build();
            let tl = label(&t.title, &["row-title"]);
            tl.set_max_width_chars(1);
            text.append(&tl);
            let al = label(&t.artist_line(), &["np-dim", "caption-13"]);
            al.set_max_width_chars(1);
            text.append(&al);
            row_box.append(&text);
            row_box.append(&label(
                &fmt_time(t.duration_ms),
                &["np-dim", "caption-13", "numeric"],
            ));
            if is_cur {
                row_box.append(&gtk::Box::builder().width_request(32).build());
            } else {
                let rm = icon_button(
                    "close",
                    14,
                    &format!("Remove {} from Queue", t.title),
                    &["flat", "circular", "fb", "ract"],
                );
                rm.set_size_request(32, 32);
                let (c, title) = (ctx.clone(), t.title.clone());
                rm.connect_clicked(move |_| {
                    let Some(id) = c.player.remove(i) else { return };
                    let toast = adw::Toast::builder()
                        .title(glib::markup_escape_text(&format!("Removed “{title}”")))
                        .button_label("Undo")
                        .timeout(4)
                        .build();
                    let c2 = c.clone();
                    toast.connect_button_clicked(move |_| c2.player.insert(i, id));
                    c.ui().add_toast(toast);
                });
                row_box.append(&rm);
            }
            let row = gtk::ListBoxRow::builder().child(&row_box).build();
            // Delete removes the focused song, as its ✕ does.
            if let Some(rm) = row_box.last_child().and_downcast::<gtk::Button>() {
                let keys = gtk::EventControllerKey::new();
                keys.connect_key_pressed(move |_, key, _, _| {
                    if matches!(key, gtk::gdk::Key::Delete | gtk::gdk::Key::KP_Delete) {
                        rm.emit_clicked();
                        return glib::Propagation::Stop;
                    }
                    glib::Propagation::Proceed
                });
                row.add_controller(keys);
            }
            if is_cur {
                row.add_css_class("qcur");
            }
            if i < cur {
                row.add_css_class("played");
            }
            row.set_widget_name(&i.to_string());
            self.queue.append(&row);
            self.reorder.add(&row, i);
        }
    }
}

/// Up Next → Related or Random: songs to play now or add to the queue.
struct Suggestions {
    root: gtk::Box,
    kind: &'static str,
    note: gtk::Label,
    list: gtk::ListBox,
    ids: std::cell::RefCell<Vec<i64>>,
    /// Related: the song they were picked for.
    made_for: std::cell::Cell<Option<i64>>,
}

impl Suggestions {
    fn new(ctx: &Rc<Ctx>, kind: &'static str) -> Rc<Self> {
        let note = label("", &["np-dim", "caption-13"]);
        note.set_hexpand(true);
        let bar = gtk::Box::builder()
            .spacing(6)
            .margin_start(18)
            .margin_end(12)
            .margin_top(2)
            .margin_bottom(4)
            .build();
        bar.append(&note);
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["queue-list"])
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&bar);
        root.append(&scroll);
        let me = Rc::new(Suggestions {
            root,
            kind,
            note,
            list,
            ids: std::cell::RefCell::default(),
            made_for: std::cell::Cell::new(None),
        });
        if kind == "random" {
            let again = gtk::Button::builder()
                .label("Shuffle Again")
                .css_classes(["flat"])
                .tooltip_text("Pick another handful")
                .build();
            let (c, w) = (ctx.clone(), Rc::downgrade(&me));
            again.connect_clicked(move |_| {
                if let Some(me) = w.upgrade() {
                    me.show(&c, true);
                }
            });
            bar.append(&again);
        }
        let all = gtk::Button::builder()
            .label("Add All")
            .css_classes(["flat"])
            .tooltip_text("Add all of these to the end of the queue")
            .build();
        let (c, w) = (ctx.clone(), Rc::downgrade(&me));
        all.connect_clicked(move |_| {
            let Some(me) = w.upgrade() else { return };
            let ids = me.ids.borrow().clone();
            c.add_to_queue(&ids, &plural(ids.len(), "song"));
            me.show(&c, true);
        });
        bar.append(&all);
        me
    }

    /// Fill the list: when asked (`fresh`), when empty, or (Related) when
    /// the song playing changed.
    fn show(self: &Rc<Self>, ctx: &Rc<Ctx>, fresh: bool) {
        let cur = ctx.player.current();
        let stale = match self.kind {
            "related" => self.made_for.get() != cur,
            _ => self.ids.borrow().is_empty(),
        };
        if !fresh && !stale {
            return;
        }
        self.made_for.set(cur);
        let ids = if self.kind == "related" {
            ctx.related_songs(25)
        } else {
            ctx.random_songs(25)
        };
        let lib = ctx.lib.borrow();
        let note = match (self.kind, cur.and_then(|id| lib.get(id))) {
            ("related", Some(t)) if !ids.is_empty() => format!("Goes with “{}”", t.title),
            ("related", _) => "Play something to see songs that go with it".into(),
            _ => "A handful from your library, picked by chance".into(),
        };
        self.note.set_label(&note);
        self.list.remove_all();
        for id in &ids {
            let Some(t) = lib.get(*id) else { continue };
            self.list.append(&self.row(ctx, t));
        }
        drop(lib);
        self.ids.replace(ids);
    }

    fn row(self: &Rc<Self>, ctx: &Rc<Ctx>, t: &Track) -> gtk::ListBoxRow {
        let b = gtk::Box::builder()
            .spacing(12)
            .margin_start(8)
            .margin_end(6)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        let cov = CoverThumb::new(40);
        cov.frame.add_css_class("small");
        cov.load(ctx, t);
        b.append(&cov.frame);
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        let tl = label(&t.title, &["row-title"]);
        tl.set_max_width_chars(1);
        text.append(&tl);
        let al = label(&t.artist_line(), &["np-dim", "caption-13"]);
        al.set_max_width_chars(1);
        text.append(&al);
        b.append(&text);
        b.append(&label(
            &fmt_time(t.duration_ms),
            &["np-dim", "caption-13", "numeric"],
        ));
        let next = icon_button(
            "queue",
            14,
            &format!("Play “{}” Next", t.title),
            &["flat", "circular", "fb"],
        );
        next.set_size_request(32, 32);
        let add = icon_button(
            "plus",
            14,
            &format!("Add “{}” to Queue", t.title),
            &["flat", "circular", "fb"],
        );
        add.set_size_request(32, 32);
        b.append(&next);
        b.append(&add);
        let row = gtk::ListBoxRow::builder()
            .child(&b)
            .tooltip_text(format!("Play {} — {}", t.title, t.artist_line()))
            .build();
        let id = t.id;
        // Once added, it leaves this list (it's in the queue now).
        let gone = {
            let (w, row) = (Rc::downgrade(self), row.downgrade());
            move || {
                if let (Some(me), Some(row)) = (w.upgrade(), row.upgrade()) {
                    me.list.remove(&row);
                    me.ids.borrow_mut().retain(|x| *x != id);
                }
            }
        };
        let (c, title, g) = (ctx.clone(), t.title.clone(), gone.clone());
        next.connect_clicked(move |_| {
            c.play_next(&[id], &format!("“{title}”"));
            g();
        });
        let (c, title, g) = (ctx.clone(), t.title.clone(), gone.clone());
        add.connect_clicked(move |_| {
            c.add_to_queue(&[id], &format!("“{title}”"));
            g();
        });
        let c = ctx.clone();
        row.connect_activate(move |_| {
            c.play_now(id);
            gone();
        });
        // A click on the row plays it (rows in a plain ListBox only
        // activate from the keyboard otherwise).
        let click = gtk::GestureClick::new();
        let r = row.downgrade();
        click.connect_released(move |g, n, _, _| {
            if n == 1
                && g.current_button() == 1
                && let Some(r) = r.upgrade()
            {
                r.activate();
            }
        });
        text.add_controller(click);
        row
    }
}

fn set_link(b: &gtk::Button, text: &str) {
    if let Some(l) = b.child().and_downcast::<gtk::Label>() {
        l.set_label(text);
    }
}
