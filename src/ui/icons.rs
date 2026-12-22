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

/// Taara's outline icons: path data on a 24-unit grid, all stroked 1.8
/// wide. The others below are Raag's own, on a 16-unit grid.
fn taara(name: &str) -> Option<&'static str> {
    Some(match name {
        "home" => "M4 11l8-6.5 8 6.5v8.5a1 1 0 0 1-1 1h-4.5v-6h-5v6H5a1 1 0 0 1-1-1z",
        "artist" => {
            "M12 4a4 4 0 1 1 0 8 4 4 0 0 1 0-8zM4.5 20.5c.9-3.8 4-5.8 7.5-5.8s6.6 2 7.5 5.8z"
        }
        "song" => {
            "M9 17.5V6l10-2v11.5M9 17.5a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0zM19 15.5a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0z"
        }
        "heart" => {
            "M12 20s-7.5-4.6-7.5-10.2A4.2 4.2 0 0 1 12 7.3a4.2 4.2 0 0 1 7.5 2.5C19.5 15.4 12 20 12 20z"
        }
        "menu" => "M4.5 7h15M4.5 12h15M4.5 17h15",
        "grip" => "M5 9.5h14M5 14.5h14",
        "back" => "M14.5 6l-6 6 6 6",
        "forward" => "M9.5 6l6 6-6 6",
        "plus" => "M12 5v14M5 12h14",
        "speaker" => "M7 3.5h10v17H7zM12 11.5a3 3 0 1 1 0 6 3 3 0 0 1 0-6zM12 7v.5",
        "down" => "M6 9.5l6 6 6-6",
        "search" => "M10.5 4a6.5 6.5 0 1 1 0 13 6.5 6.5 0 0 1 0-13zM15.5 15.5L20 20",
        "close" => "M6.5 6.5l11 11M17.5 6.5l-11 11",
        "shuffle" => {
            "M4 7h3.5c3 0 4 10 7 10H20M4 17h3.5c1.5 0 2.4-2.5 3.2-5M14.5 7H20M17.5 4.5L20 7l-2.5 2.5M17.5 14.5L20 17l-2.5 2.5"
        }
        "repeat" => {
            "M4 12V9.5a3 3 0 0 1 3-3h12M16.5 4l2.5 2.5-2.5 2.5M20 12v2.5a3 3 0 0 1-3 3H5M7.5 20L5 17.5 7.5 15"
        }
        "play" => "M8 5.5v13l11-6.5z",
        "prev" => "M18 6l-9 6 9 6zM7 6v12",
        "next" => "M6 6l9 6-9 6zM17 6v12",
        "lyrics" => "M5 6.5h14M5 10.5h14M5 14.5h9M5 18.5h6",
        "queue" => "M9 7h11M9 12h11M9 17h11M4.5 7h.5M4.5 12h.5M4.5 17h.5",
        "volume" => "M4.5 9.5h3l4.5-4v13l-4.5-4h-3zM15.5 9a4 4 0 0 1 0 6M18 6.5a7.5 7.5 0 0 1 0 11",
        "check" => "M5 12.5l4.5 4.5L19 7.5",
        "folder" => {
            "M3.5 7a1.5 1.5 0 0 1 1.5-1.5h4.5l2 2H19a1.5 1.5 0 0 1 1.5 1.5v9A1.5 1.5 0 0 1 19 19.5H5A1.5 1.5 0 0 1 3.5 18z"
        }
        "sidebar" => {
            "M4.5 5h15a1 1 0 0 1 1 1v12a1 1 0 0 1-1 1h-15a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM9.5 5v14"
        }
        "pin" => {
            "M12 21s-6.5-6-6.5-11a6.5 6.5 0 0 1 13 0c0 5-6.5 11-6.5 11zM12 7.5a2.5 2.5 0 1 1 0 5 2.5 2.5 0 0 1 0-5z"
        }
        "mute" => "M4.5 9.5h3l4.5-4v13l-4.5-4h-3zM16 9.5l5 5M21 9.5l-5 5",
        "repeat-one" => {
            "M4 12V9.5a3 3 0 0 1 3-3h12M16.5 4l2.5 2.5-2.5 2.5M20 12v2.5a3 3 0 0 1-3 3H5M7.5 20L5 17.5 7.5 15 M11.2 10.6l1.3-.8v4.2"
        }
        _ => return None,
    })
}

fn shapes(name: &str) -> &'static [Shape] {
    match name {
        "more" => &[
            C(4.0, 8.0, 1.3, true),
            C(8.0, 8.0, 1.3, true),
            C(12.0, 8.0, 1.3, true),
        ],
        "play-filled" => &[P(PLAY, true)],
        "album" => &[
            R(2.0, 2.0, 12.0, 12.0, 2.0, false),
            C(8.0, 8.0, 3.0, false),
            C(8.0, 8.0, 0.9, true),
        ],
        "laptop" => &[R(3.0, 3.5, 10.0, 7.0, 1.2, false), P("M1.5 12.5h13", false)],
        "headphones" => &[
            P("M3 10V8.5a5 5 0 0 1 10 0V10", false),
            R(2.0, 9.5, 2.8, 4.5, 1.2, false),
            R(11.2, 9.5, 2.8, 4.5, 1.2, false),
        ],
        "tv" => &[
            R(1.8, 2.5, 12.4, 8.5, 1.5, false),
            P("M5.5 13.5h5M8 11v2.5", false),
        ],
        "customize" => &[
            P("M2.5 4.5h6M11.5 4.5h2M2.5 11.5h2M7.5 11.5h6", false),
            C(10.0, 4.5, 1.5, false),
            C(6.0, 11.5, 1.5, false),
        ],
        "pause" => &[
            R(3.5, 2.5, 3.0, 11.0, 1.0, true),
            R(9.5, 2.5, 3.0, 11.0, 1.0, true),
        ],
        "add-queue" => &[P("M2.5 4h9M2.5 8h9M2.5 12h5M12.5 9.5v5M10 12h5", false)],
        "download" => &[P("M8 2.5v8M4.5 7.5 8 11l3.5-3.5M2.5 13.5h11", false)],
        "globe" => &[
            C(8.0, 8.0, 5.8, false),
            P(
                "M2.2 8h11.6M8 2.2c1.8 1.6 2.6 3.6 2.6 5.8S9.8 12.2 8 13.8M8 2.2C6.2 3.8 5.4 5.8 5.4 8s.8 4.2 2.6 5.8",
                false,
            ),
        ],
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
        _ => &[C(8.0, 8.0, 5.0, false)],
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct LineIcon {
        pub strokes: RefCell<Option<gsk::Path>>,
        pub fills: RefCell<Option<gsk::Path>>,
        /// On Taara's 24-unit grid, not the 16-unit one.
        pub fine: std::cell::Cell<bool>,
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
            let (grid, line) = if self.fine.get() {
                (24.0, 1.8)
            } else {
                (16.0, 1.2)
            };
            s.scale(w as f32 / grid, h as f32 / grid);
            if let Some(p) = self.fills.borrow().as_ref() {
                s.append_fill(p, gsk::FillRule::Winding, color);
            }
            if let Some(p) = self.strokes.borrow().as_ref() {
                let stroke = gsk::Stroke::new(line);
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
        // A liked song's heart: the same outline, filled in.
        let full = name == "heart-filled";
        if let Some(d) = taara(if full { "heart" } else { name }) {
            let path = gsk::Path::parse(d).ok();
            obj.imp().fine.set(true);
            if full {
                obj.imp().fills.replace(path.clone());
            }
            obj.imp().strokes.replace(path);
            return obj;
        }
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
                let icon = super::shared(if p >= 1.0 { "pause" } else { "play-filled" });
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
