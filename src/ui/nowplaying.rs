//! Now Playing: a full-window view that slides up over everything, with a
//! floating cover, the hero seek bar, and Lyrics / Up Next / Details.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use super::backdrop::{Backdrop, FloatingCover, Mode};
use super::common::{CoverThumb, fmt_time, label, set_text};
use super::icons::icon;
use super::lyrics::LyricsView;
use super::seek::{Seek, Variant};
use super::widgets::{eq, heart, icon_button, plural, set_eq_running};
use crate::app::{Ctx, ProgressStyle};
use crate::library::Track;
use crate::player::Repeat;

/// Up Next rows built at a time.
const QUEUE_PAGE: usize = 40;

/// What a phone shows: one thing at a time.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Screen {
    #[default]
    Player,
    Lyrics,
    Queue,
    Details,
}

impl Screen {
    /// The tab it shows, on wide windows.
    fn tab(self) -> Option<&'static str> {
        match self {
            Screen::Player => None,
            Screen::Lyrics => Some("lyrics"),
            Screen::Queue => Some("queue"),
            Screen::Details => Some("details"),
        }
    }
}

pub struct NowPlaying {
    pub root: gtk::Overlay,
    pub tabs_widget: adw::ToggleGroup,
    body: gtk::Box,
    left: gtk::Box,
    pub cover: FloatingCover,
    /// Keeps the song's words as wide as the cover.
    info_clamp: adw::Clamp,
    /// Keeps the player and its panel together in wide windows.
    middle: adw::Clamp,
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
    head: gtk::WindowHandle,
    /// Phones: where the song is from, in the header.
    head_title: gtk::Label,
    /// Phones: the song over the lyrics, queue or details.
    mini: gtk::Box,
    mini_cover: CoverThumb,
    mini_title: gtk::Label,
    mini_artist: gtk::Label,
    mini_heart: gtk::Box,
    /// The seek line and the buttons: under the cover, or the lyrics.
    seek_box: gtk::Box,
    controls: gtk::Box,
    under: gtk::Box,
    /// Phones: the ways to the lyrics, queue and details.
    views: gtk::Box,
    view_buttons: Vec<(Screen, gtk::Button)>,
    /// Phones: a soft fade of the cover's colour behind it all.
    tint: gtk::DrawingArea,
    palette: Rc<std::cell::Cell<Option<crate::color::Palette>>>,
    phone: std::cell::Cell<bool>,
    short: std::cell::Cell<bool>,
    screen: std::cell::Cell<Screen>,
    play: super::icons::PlayMorph,
    shuffle: gtk::Button,
    repeat: gtk::Button,
    repeat_img: gtk::Image,
    pub lyrics: Rc<LyricsView>,
    queue: gtk::ListBox,
    queue_meta: gtk::Label,
    queue_note: gtk::Label,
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
    details: gtk::Box,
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
        let palette: Rc<std::cell::Cell<Option<crate::color::Palette>>> = Rc::default();
        let tint = gtk::DrawingArea::builder()
            .can_target(false)
            .visible(false)
            .build();
        let p = palette.clone();
        tint.set_draw_func(move |_, cr, w, h| paint_tint(cr, w as f64, h as f64, p.get()));
        root.add_overlay(&tint);
        // The fade is lighter in the light style.
        let (style, t) = (adw::StyleManager::default(), tint.downgrade());
        style.connect_dark_notify(move |_| {
            if let Some(t) = t.upgrade() {
                t.queue_draw();
            }
        });
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_overlay(&content);

        // Header: hide · Lyrics / Up Next / Details · more, and the
        // window's own buttons, as Now Playing fills the window.
        let tabs = adw::ToggleGroup::builder().build();
        tabs.add_css_class("capsule");
        for (name, text) in [
            ("lyrics", "Lyrics"),
            ("queue", "Up Next"),
            ("details", "Details"),
        ] {
            tabs.add(adw::Toggle::builder().name(name).label(text).build());
        }
        tabs.set_active_name(Some("lyrics"));
        let head = gtk::CenterBox::builder().css_classes(["np-head"]).build();

        let down = icon_button("down", 20, "Hide Now Playing", &["flat", "circular"]);
        let c = ctx.clone();
        down.connect_clicked(move |_| c.ui().close_np());
        let head_title = label("", &["head-title"]);
        let c = ctx.clone();
        let menu: Rc<dyn Fn() -> Option<gtk::gio::Menu>> = Rc::new(move || {
            let id = c.player.current()?;
            let song = c.lib.borrow().get(id).cloned()?;
            Some(super::menus::player(&song))
        });
        let more = super::menus::button("More Options", menu.clone());
        let middle = gtk::Box::builder().valign(gtk::Align::Center).build();
        middle.append(&tabs);
        middle.append(&head_title);
        let buttons = |side: gtk::PackType| {
            let w = gtk::WindowControls::new(side);
            w.set_valign(gtk::Align::Center);
            super::widgets::wide_only(&w);
            w
        };
        let starts = gtk::Box::builder().valign(gtk::Align::Center).build();
        starts.append(&buttons(gtk::PackType::Start));
        starts.append(&down);
        let ends = gtk::Box::builder().valign(gtk::Align::Center).build();
        ends.append(&super::sleep::button(
            ctx,
            gtk::PositionType::Bottom,
            &["flat", "circular", "fb"],
        ));
        ends.append(&more);
        ends.append(&buttons(gtk::PackType::End));
        head.set_start_widget(Some(&starts));
        head.set_center_widget(Some(&middle));
        head.set_end_widget(Some(&ends));
        let handle = gtk::WindowHandle::builder().child(&head).build();
        content.append(&handle);

        // Phones, over the lyrics, the queue and the details: a grabber
        // that goes back, and the song.
        let mini = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["np-mini"])
            .visible(false)
            .build();
        let grab = gtk::Button::builder()
            .child(
                &gtk::Box::builder()
                    .css_classes(["sheet-handle"])
                    .halign(gtk::Align::Center)
                    .valign(gtk::Align::Center)
                    .build(),
            )
            .css_classes(["flat", "np-grab"])
            .tooltip_text("Back to Player")
            .build();
        grab.update_property(&[gtk::accessible::Property::Label("Back to Player")]);
        mini.append(&grab);
        let song = gtk::Box::builder().spacing(12).build();
        let mini_cover = CoverThumb::new(48);
        mini_cover.frame.add_css_class("small");
        song.append(&mini_cover.frame);
        let mini_words = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .hexpand(true)
            .build();
        let mini_title = label("", &["card-title"]);
        let mini_artist = label("", &["np-dim", "caption-13"]);
        mini_words.append(&mini_title);
        mini_words.append(&mini_artist);
        song.append(&mini_words);
        let mini_heart = gtk::Box::builder().valign(gtk::Align::Center).build();
        song.append(&mini_heart);
        song.append(&super::menus::button("More Options", menu));
        mini.append(&song);
        content.append(&mini);

        // Left column
        let left = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .valign(gtk::Align::Center)
            .width_request(320)
            // The lyrics take the spare width.
            .hexpand(false)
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
        let links = gtk::Box::new(gtk::Orientation::Horizontal, 8);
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
        words.append(&super::marquee::marquee(&title, &info));
        words.append(&links);
        info.append(&words);
        let heart_slot = gtk::Box::builder().valign(gtk::Align::Start).build();
        info.append(&heart_slot);
        // Never wider than the cover, however long the credits are.
        let info_clamp = adw::Clamp::builder()
            .maximum_size(320)
            .tightening_threshold(320)
            .child(&info)
            .build();
        left.append(&info_clamp);

        let seek = Seek::new(ctx.vibe.clone(), Variant::Hero);
        seek.set_style(ctx.progress_style());
        let times = gtk::CenterBox::new();
        let pos = label("0:00", &["np-dim", "caption-12", "numeric"]);
        let left_time = label("−0:00", &["np-dim", "caption-12", "numeric"]);
        left_time.set_xalign(1.0);
        times.set_start_widget(Some(&pos));
        times.set_end_widget(Some(&left_time));
        let seek_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .build();
        seek_box.append(&seek);
        seek_box.append(&times);
        left.append(&seek_box);

        let shuffle = icon_button("shuffle", 20, "Shuffle", &["flat", "circular", "fb"]);
        shuffle.set_size_request(44, 44);
        let prev = icon_button("prev", 20, "Previous", &["flat", "circular", "fb"]);
        prev.set_size_request(44, 44);
        let play_img = super::icons::PlayMorph::new(20);
        let play = gtk::Button::builder()
            .child(&play_img.image)
            .css_classes(["circular", "suggested-action", "np-play"])
            .tooltip_text("Play")
            .build();
        play.set_size_request(56, 56);
        let ring = super::backdrop::PulseRing::new(ctx.vibe.clone());
        let play_wrap = gtk::Overlay::builder().valign(gtk::Align::Center).build();
        play_wrap.set_child(Some(&play));
        play_wrap.add_overlay(&ring);
        let next = icon_button("next", 20, "Next", &["flat", "circular", "fb"]);
        next.set_size_request(44, 44);
        let repeat_img = icon("repeat", 20);
        let repeat = gtk::Button::builder()
            .child(&repeat_img)
            .css_classes(["flat", "circular", "fb"])
            .valign(gtk::Align::Center)
            .tooltip_text("Repeat: off")
            .build();
        repeat.set_size_request(44, 44);
        // Spread evenly, the first and last at the cover's edges.
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        for (w, align) in [
            (shuffle.upcast_ref::<gtk::Widget>(), gtk::Align::Start),
            (prev.upcast_ref(), gtk::Align::Center),
            (play_wrap.upcast_ref(), gtk::Align::Center),
            (next.upcast_ref(), gtk::Align::Center),
            (repeat.upcast_ref(), gtk::Align::End),
        ] {
            w.set_halign(align);
            w.set_hexpand(align == gtk::Align::Center);
            controls.append(w);
        }
        left.append(&controls);
        // Volume (FullPlayer guide), in step with the bar's.
        let volume_row = gtk::Box::builder().spacing(4).build();
        let speaker = gtk::Image::from_icon_name("audio-volume-high-symbolic");
        speaker.add_css_class("np-dim");
        let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.01);
        volume.set_hexpand(true);
        volume.add_css_class("np-volume");
        volume.set_draw_value(false);
        volume.set_value(ctx.player.volume());
        volume.set_tooltip_text(Some("Volume"));
        volume.update_property(&[gtk::accessible::Property::Label("Volume")]);
        volume_row.append(&speaker);
        volume_row.append(&volume);
        left.append(&volume_row);
        let c = ctx.clone();
        let volume_handler = volume.connect_value_changed(move |s| c.set_volume(s.value()));

        // Right: lyrics / queue / details
        let lyrics = LyricsView::new(ctx.vibe.clone());
        let queue_meta = label("", &["section-title"]);
        queue_meta.set_accessible_role(gtk::AccessibleRole::Heading);
        let queue_note = label("", &["np-dim", "caption-13"]);
        let qhead = gtk::Box::builder().margin_bottom(16).build();
        // Queue, and two kinds of songs to add to it.
        let qtabs = adw::ToggleGroup::builder()
            .valign(gtk::Align::Center)
            .css_classes(["round"])
            .build();
        // Phones: as wide as the window.
        super::widgets::on_width(&qtabs, |t, wide| t.set_hexpand(!wide));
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
                Rc::new(move |from, to| c.move_in_queue(from, to)),
            )
        };
        let qpanel = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["np-panel"])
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
            .spacing(8)
            .margin_start(EDGE)
            .margin_end(EDGE)
            .build();
        let meta_words = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .build();
        meta_words.append(&queue_meta);
        meta_words.append(&queue_note);
        meta_row.append(&meta_words);
        let queue_clear = gtk::Button::builder()
            .label("Clear")
            .tooltip_text("Remove the songs you added")
            .css_classes(["text-button", "flat"])
            .valign(gtk::Align::End)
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
            .maximum_size(PANEL)
            .child(&qpanel)
            .build();
        let details = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(24)
            .margin_start(EDGE)
            .margin_end(EDGE)
            .margin_bottom(24)
            .valign(gtk::Align::Start)
            .css_classes(["np-details"])
            .build();
        let dscroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(
                &adw::Clamp::builder()
                    .maximum_size(PANEL)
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

        let body = gtk::Box::builder().vexpand(true).build();
        body.append(&left);
        body.append(&stack);
        let under = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .visible(false)
            .build();
        body.append(&under);
        let middle = adw::Clamp::builder().child(&body).build();
        // On windows too short for the player, it scrolls instead of
        // cutting off the controls.
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            // Big windows: the player and its panel stay together, in the
            // middle.
            .child(&middle)
            .css_classes(["np-scroll"])
            .build();
        content.append(&scroll);

        // Phones: the lyrics, the output, the queue and the details, one
        // press away. The one showing is ink; press it again to go back.
        let views = gtk::Box::builder()
            .homogeneous(true)
            .accessible_role(gtk::AccessibleRole::Navigation)
            .css_classes(["np-views"])
            .visible(false)
            .build();
        let view = |name: &str, tip: &str| {
            let b = icon_button(name, 20, tip, &["flat", "fb"]);
            b.set_size_request(56, 44);
            b.set_halign(gtk::Align::Center);
            views.append(&b);
            b
        };
        let to_lyrics = view("lyrics", "Lyrics");
        let output = view("speaker", "Audio Output");
        let to_queue = view("queue", "Up Next");
        let to_details = view("info", "Details");
        let c = ctx.clone();
        output.connect_clicked(move |b| {
            super::output::show(&c, b);
        });
        content.append(&views);

        let np = Rc::new(NowPlaying {
            tabs_widget: tabs.clone(),
            root,
            body,
            left,
            cover,
            info_clamp,
            middle,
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
            head: handle,
            head_title,
            mini,
            mini_cover,
            mini_title,
            mini_artist,
            mini_heart,
            seek_box,
            controls,
            under,
            views,
            view_buttons: vec![
                (Screen::Lyrics, to_lyrics),
                (Screen::Queue, to_queue),
                (Screen::Details, to_details),
            ],
            tint,
            palette,
            phone: std::cell::Cell::new(false),
            short: std::cell::Cell::new(false),
            screen: std::cell::Cell::default(),
            play: play_img,
            shuffle,
            repeat,
            repeat_img,
            lyrics,
            queue,
            queue_meta,
            queue_note,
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
        for (screen, button) in &np.view_buttons {
            let (weak, screen) = (Rc::downgrade(&np), *screen);
            button.connect_clicked(move |_| {
                let Some(np) = weak.upgrade() else { return };
                let here = np.screen.get() == screen;
                np.show_screen(if here { Screen::Player } else { screen });
            });
        }
        let weak = Rc::downgrade(&np);
        grab.connect_clicked(move |_| {
            if let Some(np) = weak.upgrade() {
                np.back();
            }
        });
        // A swipe up from the buttons at the bottom opens the lyrics.
        let up = gtk::GestureSwipe::new();
        up.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&np);
        up.connect_swipe(move |_, x, y| {
            if y < -200.0
                && y.abs() > x.abs()
                && let Some(np) = weak.upgrade()
            {
                np.show_screen(Screen::Lyrics);
            }
        });
        np.views.add_controller(up);
        np.arrange();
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
        self.short.set(short);
        self.arrange();
    }

    /// The cover, and what's under it, grow with the window.
    pub fn fit(&self, width: i32, height: i32) {
        let phone = width < 600;
        let size = player_size(width, height);
        let (gap, side, top) = match width {
            ..600 => (8, if self.inside() { 16 - EDGE } else { 24 }, 8),
            600..900 => (24, 24, 24),
            _ => (64, 64, 32),
        };
        self.body.set_spacing(gap);
        self.body.set_margin_start(side);
        self.body.set_margin_end(side);
        self.body.set_margin_top(top);
        self.body.set_margin_bottom(if phone { 8 } else { top });
        self.left.set_spacing(if phone { 16 } else { 12 });
        self.left.set_valign(if width < 900 {
            gtk::Align::Start
        } else {
            gtk::Align::Center
        });
        let most = size + gap + 800 + 2 * side;
        self.middle.set_maximum_size(most);
        self.middle.set_tightening_threshold(most);
        if size == self.cover.size() {
            return;
        }
        self.cover.set_size(size);
        self.left.set_width_request(size);
        self.info_clamp.set_maximum_size(size);
        self.info_clamp.set_tightening_threshold(size);
    }

    /// A phone's lyrics, queue or details are showing.
    fn inside(&self) -> bool {
        self.phone.get() && self.screen.get() != Screen::Player
    }

    /// Under 600 px: one thing at a time.
    pub fn set_phone(&self, phone: bool) {
        self.phone.set(phone);
        self.arrange();
    }

    fn show_screen(&self, screen: Screen) {
        self.screen.set(screen);
        if let Some(tab) = screen.tab() {
            self.set_tab(tab);
        }
        self.arrange();
    }

    /// Phones: from the lyrics or the queue back to the player. False when
    /// it's the player that's showing.
    pub fn back(&self) -> bool {
        let inside = self.inside();
        if inside {
            self.show_screen(Screen::Player);
        }
        inside
    }

    /// Opening: the player, or straight to the lyrics or the queue.
    pub fn open_at(&self, tab: Option<&str>) {
        match tab {
            Some("lyrics") => self.show_screen(Screen::Lyrics),
            Some("queue") => self.show_screen(Screen::Queue),
            Some(_) => self.show_screen(Screen::Details),
            None => self.show_screen(Screen::Player),
        }
    }

    /// Show what belongs on this width and screen.
    fn arrange(&self) {
        let (phone, short) = (self.phone.get(), self.short.get());
        let screen = self.screen.get();
        let inside = self.inside();
        self.body.set_orientation(if phone {
            gtk::Orientation::Vertical
        } else {
            gtk::Orientation::Horizontal
        });
        self.left.set_visible(!inside);
        self.left.set_halign(if phone {
            gtk::Align::Center
        } else {
            gtk::Align::Fill
        });
        self.stack.set_visible(if phone { inside } else { !short });
        self.tabs_widget.set_visible(!phone && !short);
        self.head_title.set_visible(phone);
        self.head.set_visible(!inside);
        self.mini.set_visible(inside);
        self.views.set_visible(phone);
        self.tint.set_visible(phone && !super::album_colours());
        self.from.set_visible(!phone);
        self.cover.set_visible(!short);
        self.cover.set_at_start(!phone);
        // The lyrics keep the seek line and the buttons under them.
        let home = if inside && screen == Screen::Lyrics && !short {
            &self.under
        } else {
            &self.left
        };
        if self.seek_box.parent().as_ref() != Some(home.upcast_ref()) {
            for w in [
                self.seek_box.upcast_ref::<gtk::Widget>(),
                self.controls.upcast_ref(),
            ] {
                if let Some(p) = w.parent().and_downcast::<gtk::Box>() {
                    p.remove(w);
                }
            }
            if home == &self.left {
                self.left
                    .insert_child_after(&self.seek_box, Some(&self.info_clamp));
                self.left
                    .insert_child_after(&self.controls, Some(&self.seek_box));
            } else {
                self.under.append(&self.seek_box);
                self.under.append(&self.controls);
            }
        }
        self.under.set_visible(home == &self.under);
        for (s, b) in &self.view_buttons {
            let here = inside && *s == screen;
            if here {
                b.add_css_class("on");
            } else {
                b.remove_css_class("on");
            }
            b.update_state(&[gtk::accessible::State::Selected(Some(here))]);
        }
        if let Some(w) = self.root.root() {
            self.fit(w.width(), w.height());
        }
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

    /// The line over the title: where the music comes from, or something
    /// better to say.
    pub fn show_from(&self, ctx: &Ctx) {
        let song = ctx
            .player
            .current()
            .and_then(|id| ctx.lib.borrow().get(id).cloned());
        let Some(t) = song else { return };
        let source = ctx.source.borrow().clone();
        let from = if source.is_empty() { &t.album } else { &source };
        self.head_title.set_label(&format!("From {from}"));
        let line = ctx
            .sleep_line()
            .or_else(|| ctx.moment(&t))
            .unwrap_or_else(|| format!("From {from}"));
        self.from.set_label(&line);
        self.from.set_tooltip_text(Some(&line));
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
        for slot in [&self.heart_slot, &self.mini_heart] {
            super::common::clear(slot);
        }
        self.palette.set(t.map(|t| t.palette));
        self.tint.queue_draw();
        // Lyrics, details and the queue are rebuilt lazily.
        self.stale_track.set(true);
        self.stale_queue.set(true);
        let Some(t) = t else {
            self.lyrics.set_track(ctx, None);
            self.title.set_label("Nothing playing");
            self.from.set_label("");
            self.head_title.set_label("");
            self.mini_title.set_label("");
            self.mini_artist.set_label("");
            self.mini_cover.set(None);
            set_link(&self.artist, "Pick something from your library");
            self.album.set_visible(false);
            self.dot.set_visible(false);
            self.stale_track.set(false);
            return;
        };
        self.show_from(ctx);
        self.mini_title.set_label(&t.title);
        self.mini_artist.set_label(&t.artist_line());
        self.mini_cover.load(ctx, t);
        self.title.set_label(&t.title);
        set_link(&self.artist, &t.artist_line());
        let show_album = !t.is_single && !t.album.is_empty();
        set_link(&self.album, &t.album);
        self.album.set_visible(show_album);
        self.dot.set_visible(show_album);
        for (slot, classes) in [
            (&self.heart_slot, ["circular", "np-heart"]),
            (&self.mini_heart, ["circular", "flat"]),
        ] {
            match t.video_id().filter(|_| t.is_online()) {
                Some(v) => slot.append(&super::widgets::download_button(ctx, v, &t.title, 44)),
                None => slot.append(&heart(ctx, t.id, 44, &classes)),
            }
        }
        self.catch_up(ctx);
    }

    fn set_details(&self, ctx: &Rc<Ctx>, t: &Track) {
        super::common::clear(&self.details);
        let lib = ctx.lib.borrow();
        let album = lib.album_of(t);
        let path = t
            .path
            .strip_prefix(gtk::glib::home_dir())
            .map(|p| format!("~/{}", p.display()))
            .unwrap_or_else(|_| t.path.display().to_string());
        let mut song: Vec<(&str, String)> =
            vec![("Title", t.title.clone()), ("Artist", t.artist_line())];
        if !t.album.is_empty() {
            song.push(("Album", t.album.clone()));
        }
        if let Some(a) = album {
            let discs: Vec<u32> = a
                .tracks
                .iter()
                .filter_map(|id| lib.get(*id).map(|t| t.disc_no))
                .collect();
            let on_disc = discs.iter().filter(|d| **d == t.disc_no).count();
            song.push(("Track", format!("{} of {on_disc}", t.track_no)));
            if on_disc < discs.len() {
                song.push(("Disc", t.disc_no.to_string()));
            }
        }
        if let Some(y) = t.year {
            song.push(("Year", y.to_string()));
        }
        if !t.versions.is_empty() {
            song.push(("Version", t.versions.join(" · ")));
        }
        if let Some(n) = &t.note {
            song.push(("Note", n.clone()));
        }
        let file = vec![("Length", fmt_time(t.duration_ms)), ("Format", t.format())];
        let mut parts = vec![("Song", song), ("File", file)];
        if !t.is_online() {
            parts.insert(0, ("You and this song", you_and(ctx, t)));
        }
        let head = gtk::Box::builder().spacing(8).build();
        let h = label("About this song", &["section-title"]);
        h.set_hexpand(true);
        h.set_accessible_role(gtk::AccessibleRole::Heading);
        head.append(&h);
        let act = |icon: &str, text: &str, action: &str, target: glib::Variant| {
            let b = super::widgets::pill(Some(icon), text, false);
            b.set_action_name(Some(action));
            b.set_action_target_value(Some(&target));
            b
        };
        if !t.is_online() {
            head.append(&act(
                "edit",
                "Edit Details…",
                "app.edit-details",
                vec![t.id].to_variant(),
            ));
        }
        self.details.append(&head);
        for (name, rows) in parts {
            let part = gtk::Box::new(gtk::Orientation::Vertical, 8);
            let h = label(name, &["heading"]);
            h.set_accessible_role(gtk::AccessibleRole::Heading);
            part.append(&h);
            let list = super::common::boxed_list();
            for (k, v) in rows {
                let b = detail_row();
                let l = label(k, &[]);
                l.set_valign(gtk::Align::Start);
                b.append(&l);
                let val = detail_words(&v, &["np-dim", "numeric"]);
                val.set_xalign(1.0);
                val.set_justify(gtk::Justification::Right);
                b.append(&val);
                list.append(&still_row(&b));
            }
            if name == "File" && !t.is_online() {
                let b = detail_row();
                let words = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .hexpand(true)
                    .build();
                words.append(&label("Location", &[]));
                words.append(&detail_words(&path, &["np-dim", "caption-13"]));
                b.append(&words);
                let show = act(
                    "folder",
                    "Show in Files",
                    "app.open-folder",
                    t.path.to_string_lossy().to_variant(),
                );
                super::widgets::squeeze(&show, true);
                b.append(&show);
                list.append(&still_row(&b));
            }
            part.append(&list);
            self.details.append(&part);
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
            &format!("−{}", fmt_time(dur.saturating_sub(pos))),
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
        super::widgets::show_modes(&self.shuffle, &self.repeat, &self.repeat_img, &ctx.player);
    }

    pub fn set_shape(&self, shape: Option<Rc<crate::library::shape::Shape>>) {
        self.seek.set_shape(shape);
    }

    pub fn set_chorus(&self, at: &[u64]) {
        self.seek.set_marks(at);
    }

    pub fn set_style(&self, s: ProgressStyle) {
        self.seek.set_style(s);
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
        let added = ctx.player.added();
        let meta = if remaining > 0 {
            format!("{} up next", plural(remaining, "song"))
        } else {
            "Last song".into()
        };
        let note = if ctx.player.shuffle() {
            "Smart shuffle"
        } else if ctx.player.autoplay() && ctx.player.repeat() == Repeat::Off {
            "Keeps going when the queue ends"
        } else {
            ""
        };
        self.queue_note.set_label(note);
        self.queue_note.set_visible(!note.is_empty());
        self.queue_meta.set_label(&meta);
        self.queue_clear.set_visible(added > 0);
        // The playing song and what's coming, a screenful or several at a
        // time: reaching the bottom brings the next lot.
        let start = cur;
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
        let added = ctx.player.added();
        self.queue_end.set(range.end);
        let source = ctx.source.borrow().clone();
        let lib = ctx.lib.borrow();
        for i in range {
            // Three parts: the playing song, the songs you added, and what
            // plays after them.
            if i == cur {
                self.caption("Now playing");
            } else if i == cur + 1 && added > 0 {
                self.caption("Next from you");
            } else if i == cur + 1 + added {
                self.caption(&if source.is_empty() {
                    "Then".to_string()
                } else {
                    format!("Then from {source}")
                });
            }
            let Some(t) = lib.get(queue[i]) else { continue };
            let is_cur = Some(i) == index;
            let cell = super::widgets::song_cell("np-dim");
            cell.cover.load(ctx, t);
            cell.title.set_label(&t.title);
            cell.sub.set_label(&t.artist_line());
            let row_box = cell.line;
            row_box.set_margin_start(16);
            row_box.set_margin_end(if is_cur { 16 } else { 8 });
            if is_cur {
                let e = eq();
                e.add_css_class("accent-eq");
                e.set_valign(gtk::Align::Center);
                set_eq_running(&e, ctx.player.state() == crate::player::PlayState::Playing);
                row_box.append(&e);
            }
            let time = label(
                &fmt_time(t.duration_ms),
                &["np-dim", "caption-13", "numeric"],
            );
            super::widgets::wide_only(&time);
            row_box.append(&time);
            let (c, id) = (ctx.clone(), t.id);
            let menu: Rc<dyn Fn() -> Option<gtk::gio::Menu>> = Rc::new(move || {
                let song = c.lib.borrow().get(id).cloned()?;
                let place = super::menus::Place {
                    queue: (!is_cur).then_some(i),
                    ..Default::default()
                };
                Some(super::menus::songs(&[song], place))
            });
            if !is_cur {
                let more =
                    super::menus::button(&format!("More Options for {}", t.title), menu.clone());
                // Phones: hold the row for the menu.
                super::widgets::wide_only(&more);
                row_box.append(&more);
                let grip = icon("grip", 16);
                grip.add_css_class("drag-handle");
                grip.set_tooltip_text(Some("Drag to Reorder"));
                row_box.append(&grip);
            }
            let row = gtk::ListBoxRow::builder()
                .child(&row_box)
                .css_classes(["part"])
                .build();
            // Each part is a card of its own, round at its two ends.
            if i == cur || i == cur + 1 || i == cur + 1 + added {
                row.add_css_class("first");
            }
            if i == cur || i == cur + added || i + 1 == queue.len() {
                row.add_css_class("last");
            }
            if is_cur {
                row.add_css_class("current");
            }
            super::menus::attach(&row, menu);
            if !is_cur {
                // Delete, or a swipe to the left, removes it as the menu does.
                let keys = gtk::EventControllerKey::new();
                let c = ctx.clone();
                keys.connect_key_pressed(move |_, key, _, _| {
                    if matches!(key, gtk::gdk::Key::Delete | gtk::gdk::Key::KP_Delete) {
                        c.remove_from_queue(i, id);
                        return glib::Propagation::Stop;
                    }
                    glib::Propagation::Proceed
                });
                row.add_controller(keys);
                let swipe = gtk::GestureSwipe::builder().touch_only(true).build();
                let c = ctx.clone();
                swipe.connect_swipe(move |_, x, y| {
                    if x < -300.0 && x.abs() > y.abs() * 2.0 {
                        c.remove_from_queue(i, id);
                    }
                });
                row.add_controller(swipe);
            }
            row.set_widget_name(&i.to_string());
            self.queue.append(&row);
            // Everything still to come can be put in another order; a song
            // dropped among yours becomes one of yours.
            if i > cur {
                self.reorder.add(&row, i);
            } else {
                self.reorder.settle_row(&row);
            }
        }
    }

    /// A part's name, between the queue's rows.
    fn caption(&self, text: &str) {
        let l = label(text, &["np-dim", "np-from"]);
        l.set_accessible_role(gtk::AccessibleRole::Heading);
        let row = gtk::ListBoxRow::builder()
            .child(&l)
            .activatable(false)
            .selectable(false)
            .focusable(false)
            .css_classes(["queue-caption"])
            .build();
        self.reorder.settle_row(&row);
        self.queue.append(&row);
    }
}

/// How wide the queue and the details get.
const PANEL: i32 = 560;
/// Room round a card for its shadow, inside something that scrolls.
const EDGE: i32 = 8;

/// How wide the player is: beside its panel, or alone on a phone, always
/// leaving room for the controls under the cover.
fn player_size(width: i32, height: i32) -> i32 {
    match width {
        ..600 => (width - 48).min(height - 430).clamp(200, 420),
        600..900 => 272.min(height - 380).max(220),
        _ => (width / 4).min(height - 380).clamp(280, 560),
    }
}

/// Your history with a song, from your own listening.
fn you_and(ctx: &Ctx, t: &Track) -> Vec<(&'static str, String)> {
    use crate::smart::story::times;
    let s = ctx.story(t.id);
    let date = |ts: i64, format: &str| {
        gtk::glib::DateTime::from_unix_local(ts)
            .and_then(|d| d.format(format))
            .map(|d| d.trim().to_string())
            .unwrap_or_default()
    };
    let Some(first) = s.first else {
        return vec![("First played", "Just now".to_string())];
    };
    let mut rows = vec![("First played", date(first, "%-e %B %Y"))];
    let mut heard = if s.completes == 0 {
        "Not yet".to_string()
    } else {
        times(s.completes)
    };
    if s.skips > 0 {
        heard += &format!(" · skipped {}", times(s.skips));
    }
    rows.push(("Heard to the end", heard));
    if let Some(part) = s.mostly {
        let when = match part {
            "late night" => "Late at night".to_string(),
            "night" => "At night".to_string(),
            part => format!("In the {part}"),
        };
        rows.push(("Your time for it", when));
    }
    if let Some((at, n)) = s.best_month {
        rows.push((
            "Most played in",
            format!("{} · {}", date(at, "%B %Y"), times(n)),
        ));
    }
    if let Some(with) = ctx.goes_with(t.id) {
        rows.push(("You play it with", with));
    }
    if let Some(why) = ctx.why_picked(t.id) {
        rows.push(("Why it’s playing", why));
    }
    rows
}

/// A row of the details, its words, and the list row they go in.
fn detail_row() -> gtk::Box {
    gtk::Box::builder()
        .spacing(12)
        .margin_start(16)
        .margin_end(16)
        .margin_top(12)
        .margin_bottom(12)
        .build()
}

fn detail_words(text: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .css_classes(classes.to_vec())
        .hexpand(true)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .selectable(true)
        .build()
}

fn still_row(child: &gtk::Box) -> gtk::ListBoxRow {
    gtk::ListBoxRow::builder()
        .child(child)
        .activatable(false)
        .build()
}

/// Phones: the cover's colour behind Now Playing, fading downwards.
fn paint_tint(cr: &gtk::cairo::Context, w: f64, h: f64, palette: Option<crate::color::Palette>) {
    use crate::color::tint;
    let Some(p) = palette else { return };
    let stops = if adw::StyleManager::default().is_dark() {
        [(0.43, 0.045), (0.31, 0.02), (0.245, 0.004)]
    } else {
        [(0.88, 0.06), (0.94, 0.03), (0.985, 0.006)]
    };
    let grad = gtk::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
    for (at, (l, chroma)) in [0.0, 0.24, 1.0].into_iter().zip(stops) {
        let [r, g, b] = tint(p.accent, l, chroma);
        grad.add_color_stop_rgb(at, r as f64, g as f64, b as f64);
    }
    let _ = cr.set_source(&grad);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();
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
        let note = label("", &["section-title"]);
        note.set_wrap(true);
        note.set_lines(2);
        note.set_hexpand(true);
        note.set_accessible_role(gtk::AccessibleRole::Heading);
        let bar = gtk::Box::builder()
            .spacing(4)
            .margin_start(EDGE)
            .margin_end(EDGE)
            .margin_bottom(8)
            .build();
        bar.append(&note);
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["track-list"])
            .valign(gtk::Align::Start)
            .margin_start(EDGE)
            .margin_end(EDGE)
            .margin_top(4)
            .margin_bottom(24)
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
                .css_classes(["text-button", "flat"])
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
            .css_classes(["text-button", "flat"])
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
            _ => "Picked by chance".into(),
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
        let cell = super::widgets::song_cell("np-dim");
        cell.cover.load(ctx, t);
        cell.title.set_label(&t.title);
        cell.sub.set_label(&t.artist_line());
        let b = cell.line;
        b.set_margin_start(16);
        b.set_margin_end(8);
        b.append(&label(
            &fmt_time(t.duration_ms),
            &["np-dim", "caption-13", "numeric"],
        ));
        let next = icon_button(
            "next",
            16,
            &format!("Play “{}” Next", t.title),
            &["flat", "circular", "fb"],
        );
        let add = icon_button(
            "plus",
            16,
            &format!("Add “{}” to Queue", t.title),
            &["flat", "circular", "fb"],
        );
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
        cell.text.add_controller(click);
        row
    }
}

fn set_link(b: &gtk::Button, text: &str) {
    if let Some(l) = b.child().and_downcast::<gtk::Label>() {
        l.set_label(text);
    }
}
