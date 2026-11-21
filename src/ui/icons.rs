//! The design's line icons, drawn from their SVG path data so they stay
//! crisp at any size and pick up the theme color like symbolic icons.

use std::cell::RefCell;

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

#[derive(Clone, Copy)]
enum Shape {
    /// SVG path data, stroked unless `filled`.
    P(&'static str, bool),
    /// Circle (cx, cy, r).
    C(f32, f32, f32, bool),
    /// Rounded rect (x, y, w, h, r).
    R(f32, f32, f32, f32, f32, bool),
}
use Shape::*;

const PLAY: &str = "M4.5 2.9v10.2c0 .6.6.9 1.1.6l8-5.1c.5-.3.5-.9 0-1.2l-8-5.1c-.5-.3-1.1 0-1.1.6z";
const HEART: &str = "M8 13.6S2 10.1 2 5.9C2 4.1 3.4 2.6 5.2 2.6c1.2 0 2.2.6 2.8 1.6.6-1 1.6-1.6 2.8-1.6 1.8 0 3.2 1.5 3.2 3.3 0 4.2-6 7.7-6 7.7z";
const SHUFFLE: &str = "M1.5 4.5h2.1c1.3 0 2.4.7 3 1.8l2.8 4.4c.6 1.1 1.7 1.8 3 1.8h2.1M1.5 11.5h2.1c1 0 1.9-.4 2.5-1.2M9.9 5.7c.6-.8 1.5-1.2 2.5-1.2h2.1M12.5 2.5l2 2-2 2M12.5 9.5l2 2-2 2";
const REPEAT: &str = "M2.5 8V7a2.5 2.5 0 0 1 2.5-2.5h8.5M11.5 2.5l2 2-2 2M13.5 8v1a2.5 2.5 0 0 1-2.5 2.5H2.5M4.5 9.5l-2 2 2 2";
const SPEAKER: &str = "M2 6.2c0-.4.3-.7.7-.7h1.8L7.3 3c.3-.3.7 0 .7.4v9.2c0 .4-.4.7-.7.4L4.5 10.5H2.7c-.4 0-.7-.3-.7-.7z";

fn shapes(name: &str) -> &'static [Shape] {
    match name {
        "home" => &[P(
            "M2.5 7.2 8 2.5l5.5 4.7V13c0 .3-.2.5-.5.5H9.8V10H6.2v3.5H3c-.3 0-.5-.2-.5-.5z",
            false,
        )],
        "album" => &[
            R(2.0, 2.0, 12.0, 12.0, 2.0, false),
            C(8.0, 8.0, 3.0, false),
            C(8.0, 8.0, 0.9, true),
        ],
        "artist" => &[
            C(8.0, 5.3, 2.8, false),
            P("M2.5 14c.6-2.9 2.9-4.6 5.5-4.6s4.9 1.7 5.5 4.6", false),
        ],
        "song" => &[
            P("M6 12.3V3.6l7.5-1.6v8.6", false),
            C(4.2, 12.3, 1.8, false),
            C(11.7, 10.6, 1.8, false),
        ],
        "heart" => &[P(HEART, false)],
        "heart-filled" => &[P(HEART, true)],
        "menu" => &[P("M2.5 4h11M2.5 8h11M2.5 12h11", false)],
        // Six dots: "drag me".
        "grip" => &[
            C(6.0, 3.5, 1.1, true),
            C(10.0, 3.5, 1.1, true),
            C(6.0, 8.0, 1.1, true),
            C(10.0, 8.0, 1.1, true),
            C(6.0, 12.5, 1.1, true),
            C(10.0, 12.5, 1.1, true),
        ],
        "back" => &[P("M10 3 5 8l5 5", false)],
        "forward" => &[P("m6 3 5 5-5 5", false)],
        "plus" => &[P("M8 3v10M3 8h10", false)],
        "laptop" => &[R(3.0, 3.5, 10.0, 7.0, 1.2, false), P("M1.5 12.5h13", false)],
        "speaker" => &[
            R(4.0, 1.5, 8.0, 13.0, 2.0, false),
            C(8.0, 9.8, 2.2, false),
            C(8.0, 4.6, 0.9, true),
        ],
        "headphones" => &[
            P("M3 10V8.5a5 5 0 0 1 10 0V10", false),
            R(2.0, 9.5, 2.8, 4.5, 1.2, false),
            R(11.2, 9.5, 2.8, 4.5, 1.2, false),
        ],
        "tv" => &[
            R(1.8, 2.5, 12.4, 8.5, 1.5, false),
            P("M5.5 13.5h5M8 11v2.5", false),
        ],
        "down" => &[P("m3 6 5 5 5-5", false)],
        "search" => &[C(7.0, 7.0, 4.5, false), P("m10.5 10.5 3.5 3.5", false)],
        "close" => &[P("m4.5 4.5 7 7m0-7-7 7", false)],
        "customize" => &[
            P("M2.5 4.5h6M11.5 4.5h2M2.5 11.5h2M7.5 11.5h6", false),
            C(10.0, 4.5, 1.5, false),
            C(6.0, 11.5, 1.5, false),
        ],
        "shuffle" => &[P(SHUFFLE, false)],
        "repeat" => &[P(REPEAT, false)],
        "repeat-one" => &[P(REPEAT, false), P("M7.2 7.1 8.3 6.4v3.3", false)],
        "play" => &[P(PLAY, true)],
        "pause" => &[
            R(3.5, 2.5, 3.0, 11.0, 1.0, true),
            R(9.5, 2.5, 3.0, 11.0, 1.0, true),
        ],
        "prev" => &[
            P(
                "M13.5 3.3v9.4c0 .6-.6.9-1.1.6L6 8.6c-.4-.3-.4-.9 0-1.2l6.4-4.7c.5-.3 1.1 0 1.1.6z",
                true,
            ),
            R(2.5, 2.5, 2.5, 11.0, 1.0, true),
        ],
        "next" => &[
            P(
                "M2.5 3.3v9.4c0 .6.6.9 1.1.6l6.4-4.7c.4-.3.4-.9 0-1.2L3.6 2.7c-.5-.3-1.1 0-1.1.6z",
                true,
            ),
            R(11.0, 2.5, 2.5, 11.0, 1.0, true),
        ],
        "lyrics" => &[
            P(
                "M3 2.5h10c.6 0 1 .4 1 1v6.5c0 .6-.4 1-1 1H8.2L5 13.5V11H3c-.6 0-1-.4-1-1V3.5c0-.6.4-1 1-1z",
                false,
            ),
            P("M5 5.5h6M5 8h4", false),
        ],
        "queue" => &[
            P("M2.5 4h11M2.5 8h11M2.5 12h6", false),
            P("M11 10v4l3.2-2z", true),
        ],
        "add-queue" => &[P("M2.5 4h9M2.5 8h9M2.5 12h5M12.5 9.5v5M10 12h5", false)],
        "volume" => &[
            P(SPEAKER, true),
            P(
                "M10.5 5.6c.7.6 1 1.5 1 2.4s-.3 1.8-1 2.4M12.5 3.6c1.2 1.1 2 2.7 2 4.4s-.8 3.3-2 4.4",
                false,
            ),
        ],
        "mute" => &[P(SPEAKER, true), P("m10.5 6 4 4m0-4-4 4", false)],
        "download" => &[P("M8 2.5v8M4.5 7.5 8 11l3.5-3.5M2.5 13.5h11", false)],
        "check" => &[P("m3.5 8.5 3 3 6-7", false)],
        "globe" => &[
            C(8.0, 8.0, 5.8, false),
            P(
                "M2.2 8h11.6M8 2.2c1.8 1.6 2.6 3.6 2.6 5.8S9.8 12.2 8 13.8M8 2.2C6.2 3.8 5.4 5.8 5.4 8s.8 4.2 2.6 5.8",
                false,
            ),
        ],
        "folder" => &[P(
            "M2 4.5c0-.6.4-1 1-1h3.2l1.6 1.6H13c.6 0 1 .4 1 1v5.9c0 .6-.4 1-1 1H3c-.6 0-1-.4-1-1z",
            false,
        )],
        "cycle" => &[P(
            "M2.5 8a5.5 5.5 0 0 1 9.6-3.7M13.5 8a5.5 5.5 0 0 1-9.6 3.7M12.5 1.8v2.7H9.8M3.5 14.2v-2.7h2.7",
            false,
        )],
        "radio" => &[
            C(8.0, 8.0, 1.6, true),
            P(
                "M5.2 5.2a4 4 0 0 0 0 5.6M10.8 5.2a4 4 0 0 1 0 5.6M3.1 3.1a7 7 0 0 0 0 9.8M12.9 3.1a7 7 0 0 1 0 9.8",
                false,
            ),
        ],
        "sidebar" => &[R(2.0, 2.5, 12.0, 11.0, 2.0, false), P("M6.5 2.5v11", false)],
        "pin" => &[P(
            "M6 2.5h4M6.8 2.5 6.4 6.6 4.5 8.5v1h7v-1L9.6 6.6 9.2 2.5M8 9.5v4",
            false,
        )],
        _ => &[C(8.0, 8.0, 5.0, false)],
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct LineIcon {
        pub strokes: RefCell<Option<gsk::Path>>,
        pub fills: RefCell<Option<gsk::Path>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LineIcon {
        const NAME: &'static str = "RaagLineIcon";
        type Type = super::LineIcon;
        type Interfaces = (gdk::Paintable, gtk::SymbolicPaintable);
    }

    impl ObjectImpl for LineIcon {}

    impl LineIcon {
        fn draw(&self, snapshot: &gdk::Snapshot, w: f64, h: f64, color: &gdk::RGBA) {
            let Some(s) = snapshot.downcast_ref::<gtk::Snapshot>() else {
                return;
            };
            s.save();
            s.scale(w as f32 / 16.0, h as f32 / 16.0);
            if let Some(p) = self.fills.borrow().as_ref() {
                s.append_fill(p, gsk::FillRule::Winding, color);
            }
            if let Some(p) = self.strokes.borrow().as_ref() {
                let stroke = gsk::Stroke::new(1.5);
                stroke.set_line_cap(gsk::LineCap::Round);
                stroke.set_line_join(gsk::LineJoin::Round);
                s.append_stroke(p, &stroke, color);
            }
            s.restore();
        }
    }

    impl PaintableImpl for LineIcon {
        fn intrinsic_width(&self) -> i32 {
            16
        }
        fn intrinsic_height(&self) -> i32 {
            16
        }
        fn snapshot(&self, snapshot: &gdk::Snapshot, w: f64, h: f64) {
            self.draw(snapshot, w, h, &gdk::RGBA::WHITE);
        }
    }

    impl SymbolicPaintableImpl for LineIcon {
        fn snapshot_symbolic(
            &self,
            snapshot: &gdk::Snapshot,
            w: f64,
            h: f64,
            colors: &[gdk::RGBA],
        ) {
            let c = colors.first().copied().unwrap_or(gdk::RGBA::WHITE);
            self.draw(snapshot, w, h, &c);
        }
    }
}

glib::wrapper! {
    pub struct LineIcon(ObjectSubclass<imp::LineIcon>) @implements gdk::Paintable, gtk::SymbolicPaintable;
}

impl LineIcon {
    pub fn new(name: &str) -> Self {
        let obj: Self = glib::Object::new();
        let strokes = gsk::PathBuilder::new();
        let fills = gsk::PathBuilder::new();
        let (mut has_s, mut has_f) = (false, false);
        for shape in shapes(name) {
            let (b, filled) = match shape {
                P(_, f) | C(.., f) | R(.., f) => (if *f { &fills } else { &strokes }, *f),
            };
            match shape {
                P(d, _) => {
                    if let Ok(p) = gsk::Path::parse(d) {
                        b.add_path(&p);
                    }
                }
                C(x, y, r, _) => b.add_circle(&graphene::Point::new(*x, *y), *r),
                R(x, y, w, h, r, _) => b.add_rounded_rect(&gsk::RoundedRect::from_rect(
                    graphene::Rect::new(*x, *y, *w, *h),
                    *r,
                )),
            }
            if filled { has_f = true } else { has_s = true }
        }
        let imp = obj.imp();
        if has_s {
            imp.strokes.replace(Some(strokes.to_path()));
        }
        if has_f {
            imp.fills.replace(Some(fills.to_path()));
        }
        obj
    }
}

thread_local! {
    /// One shared, pre-parsed paintable per icon (images can share it).
    static CACHE: RefCell<std::collections::HashMap<String, LineIcon>> = RefCell::default();
}

fn shared(name: &str) -> LineIcon {
    CACHE.with(|c| {
        c.borrow_mut()
            .entry(name.to_string())
            .or_insert_with(|| LineIcon::new(name))
            .clone()
    })
}

/// An image showing one of the design's icons at `size` px.
pub fn icon(name: &str, size: i32) -> gtk::Image {
    let img = gtk::Image::from_paintable(Some(&shared(name)));
    img.set_pixel_size(size);
    img
}

/// Swap the icon shown by an image made with [`icon`].
pub fn set_icon(img: &gtk::Image, name: &str) {
    img.set_paintable(Some(&shared(name)));
}

/// Play turning into Pause: the triangle's two halves become the two bars
/// (`progress` 0 is Play, 1 is Pause). At rest it draws the icons
/// themselves; in between, the two shapes on their way.
mod morph_imp {
    use std::cell::Cell;

    use super::*;

    #[derive(Default)]
    pub struct PlayPause {
        pub progress: Cell<f32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PlayPause {
        const NAME: &'static str = "RaagPlayPause";
        type Type = super::PlayPause;
        type Interfaces = (gdk::Paintable, gtk::SymbolicPaintable);
    }

    impl ObjectImpl for PlayPause {}

    /// Corners of the four-sided shapes, in the icons' 16-unit box:
    /// top left, top right, bottom right, bottom left.
    type Quad = [(f32, f32); 4];
    const PLAY: [Quad; 2] = [
        [(4.5, 2.9), (9.2, 5.42), (9.2, 10.58), (4.5, 13.1)],
        [(9.2, 5.42), (14.0, 8.0), (14.0, 8.0), (9.2, 10.58)],
    ];
    const PAUSE: [Quad; 2] = [
        [(3.5, 2.5), (6.5, 2.5), (6.5, 13.5), (3.5, 13.5)],
        [(9.5, 2.5), (12.5, 2.5), (12.5, 13.5), (9.5, 13.5)],
    ];

    impl PlayPause {
        fn draw(&self, snapshot: &gdk::Snapshot, w: f64, h: f64, color: &gdk::RGBA) {
            let p = self.progress.get().clamp(0.0, 1.0);
            if p <= 0.0 || p >= 1.0 {
                let icon = super::shared(if p >= 1.0 { "pause" } else { "play" });
                icon.snapshot_symbolic(snapshot, w, h, &[*color]);
                return;
            }
            let Some(s) = snapshot.downcast_ref::<gtk::Snapshot>() else {
                return;
            };
            let b = gsk::PathBuilder::new();
            for (from, to) in PLAY.iter().zip(PAUSE.iter()) {
                for (i, ((x0, y0), (x1, y1))) in from.iter().zip(to.iter()).enumerate() {
                    let (x, y) = (x0 + (x1 - x0) * p, y0 + (y1 - y0) * p);
                    if i == 0 {
                        b.move_to(x, y);
                    } else {
                        b.line_to(x, y);
                    }
                }
                b.close();
            }
            let path = b.to_path();
            s.save();
            s.scale(w as f32 / 16.0, h as f32 / 16.0);
            s.append_fill(&path, gsk::FillRule::Winding, color);
            // A thin round-joined edge stands in for the icons' rounded corners.
            let edge = gsk::Stroke::new(0.8);
            edge.set_line_join(gsk::LineJoin::Round);
            s.append_stroke(&path, &edge, color);
            s.restore();
        }
    }

    impl PaintableImpl for PlayPause {
        fn intrinsic_width(&self) -> i32 {
            16
        }
        fn intrinsic_height(&self) -> i32 {
            16
        }
        fn snapshot(&self, snapshot: &gdk::Snapshot, w: f64, h: f64) {
            self.draw(snapshot, w, h, &gdk::RGBA::WHITE);
        }
    }

    impl SymbolicPaintableImpl for PlayPause {
        fn snapshot_symbolic(
            &self,
            snapshot: &gdk::Snapshot,
            w: f64,
            h: f64,
            colors: &[gdk::RGBA],
        ) {
            let c = colors.first().copied().unwrap_or(gdk::RGBA::WHITE);
            self.draw(snapshot, w, h, &c);
        }
    }
}

glib::wrapper! {
    pub struct PlayPause(ObjectSubclass<morph_imp::PlayPause>) @implements gdk::Paintable, gtk::SymbolicPaintable;
}

/// A Play button's icon that morphs into Pause and back (about 200 ms,
/// with an AdwTimedAnimation, so reduced motion makes it a plain swap).
pub struct PlayMorph {
    pub image: gtk::Image,
    paint: PlayPause,
    anim: adw::TimedAnimation,
}

impl PlayMorph {
    #[allow(clippy::new_without_default)]
    pub fn new(size: i32) -> Self {
        let paint: PlayPause = glib::Object::new();
        let image = gtk::Image::from_paintable(Some(&paint));
        image.set_pixel_size(size);
        let p = paint.clone();
        let target = adw::CallbackAnimationTarget::new(move |v| {
            p.imp().progress.set(v as f32);
            p.invalidate_contents();
        });
        let anim = adw::TimedAnimation::new(&image, 0.0, 1.0, 200, target);
        anim.set_easing(adw::Easing::EaseInOutCubic);
        PlayMorph { image, paint, anim }
    }

    /// Show Pause (playing) or Play, morphing from what's shown now.
    pub fn set_playing(&self, playing: bool) {
        use adw::prelude::*;
        let to = if playing { 1.0 } else { 0.0 };
        let now = self.paint.imp().progress.get() as f64;
        if (now - to).abs() < f64::EPSILON && self.anim.state() != adw::AnimationState::Playing {
            return;
        }
        self.anim.pause();
        self.anim.set_value_from(now);
        self.anim.set_value_to(to);
        self.anim.play();
    }
}
