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

/// Solid, with softly rounded corners.
const PLAY: &str =
    "M4.67 3.2v9.6a.67.67 0 0 0 1 .57l7.67-4.8a.67.67 0 0 0 0-1.14L5.67 2.63a.67.67 0 0 0-1 .57z";

/// Taara's outline icons: path data on a 24-unit grid, stroked 1.8 wide.
/// The others below are Raag's own, on a 16-unit grid.
fn taara(name: &str) -> Option<&'static str> {
    Some(match name {
        "sleep" => "M12 7.5V12l3 2M20.5 12A8.5 8.5 0 1 1 12 3.5M16 3.5h4l-4 4.5h4",
        "home" => "M4 10.5 12 4l8 6.5V19a1 1 0 0 1-1 1h-4.5v-6h-5v6H5a1 1 0 0 1-1-1z",
        "artist" => "M12 4a4 4 0 1 1 0 8 4 4 0 0 1 0-8zM4.5 20.5a7.5 7.5 0 0 1 15 0",
        "song" => {
            "M9 17.5V5l11-2v12.5M9 17.5a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0zM20 15.5a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0z"
        }
        "heart" => {
            "M12 20s-8-4.7-8-10.2A4.3 4.3 0 0 1 12 7.6a4.3 4.3 0 0 1 8 2.2C20 15.3 12 20 12 20z"
        }
        "menu" => "M4 6h16M4 12h16M4 18h16",
        "plus" => "M12 5v14M5 12h14",
        "down" => "M5 9l7 7 7-7",
        "search" => "M11 4.5a6.5 6.5 0 1 1 0 13 6.5 6.5 0 0 1 0-13zM16 16l4.5 4.5",
        "close" => "M6 6l12 12M18 6L6 18",
        "shuffle" => "M16 3h5v5M4 20L21 3M21 16v5h-5M15 15l6 6M4 4l5 5",
        "repeat" => {
            "M17 3l3.5 3.5L17 10M3.5 11V9.5a3 3 0 0 1 3-3h14M7 21l-3.5-3.5L7 14M20.5 13v1.5a3 3 0 0 1-3 3h-14"
        }
        "repeat-one" => {
            "M17 3l3.5 3.5L17 10M3.5 11V9.5a3 3 0 0 1 3-3h14M7 21l-3.5-3.5L7 14M20.5 13v1.5a3 3 0 0 1-3 3h-14M11.2 10.6l1.3-.8v4.2"
        }
        "prev" => "M6 5v14M19 5L9 12l10 7z",
        "next" => "M18 5v14M5 5l10 7-10 7z",
        "lyrics" => {
            "M11 7.601l-5.994 8.19a1 1 0 0 0 .1 1.298l.817.818a1 1 0 0 0 1.314.087L15.09 12M16.5 21.174C15.5 20.5 14.372 20 13 20c-2.058 0-3.928 2.356-6 2s-2.775-3.369-1.5-4.5M16 2a5 5 0 1 1 0 10 5 5 0 0 1 0-10z"
        }
        "queue" => {
            "M4 6h11M4 11h11M4 16h6M16 19.5V11l4-1M14.2 17.7a1.8 1.8 0 1 1 0 3.6 1.8 1.8 0 0 1 0-3.6z"
        }
        "volume" => "M11 5L6 9H3v6h3l5 4zM15.5 8.5a5 5 0 0 1 0 7M18.5 5.5a9 9 0 0 1 0 13",
        "mute" => "M11 5L6 9H3v6h3l5 4zM15.5 9.5l5 5M20.5 9.5l-5 5",
        "circle-check" => "M12 3.5a8.5 8.5 0 1 1 0 17 8.5 8.5 0 0 1 0-17zM8.5 12.5l2.5 2.5 4.5-5",
        "circle-down" => "M12 2a10 10 0 1 1 0 20 10 10 0 0 1 0-20zM12 8v8M8 12l4 4 4-4",
        "fetch" => "M12 4v11M7 10l5 5 5-5M5 20h14",
        "wifi" => {
            "M2.5 9a14 14 0 0 1 19 0M5.5 12.5a9.5 9.5 0 0 1 13 0M8.5 16a5 5 0 0 1 7 0M12 19.5v.01"
        }
        "web" => {
            "M12 3.5a8.5 8.5 0 1 1 0 17 8.5 8.5 0 0 1 0-17zM3.5 12h17M12 3.5c2.5 2.5 3.5 5.5 3.5 8.5s-1 6-3.5 8.5c-2.5-2.5-3.5-5.5-3.5-8.5s1-6 3.5-8.5z"
        }
        "lock" => {
            "M7 10.5h10a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2v-6a2 2 0 0 1 2-2zM8 10.5v-3a4 4 0 0 1 8 0v3"
        }
        "shield" => {
            "M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1zM9 12l2 2 4-4"
        }
        "refresh" => {
            "M20 11a8 8 0 0 0-14.5-4.5L4 8M4 4v4h4M4 13a8 8 0 0 0 14.5 4.5L20 16M20 20v-4h-4"
        }
        "copy" => {
            "M10 8h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-8a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2zM16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"
        }
        "external" => "M14 4h6v6M20 4l-9 9M18 14v4a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h4",
        "check" => "M5 12.5l4.5 4.5L19 7",
        "info" => "M12 3.5a8.5 8.5 0 1 1 0 17 8.5 8.5 0 0 1 0-17zM12 11v5.5M12 7.8v.01",
        "album" => {
            "M12 3.5a8.5 8.5 0 1 1 0 17 8.5 8.5 0 0 1 0-17zM12 9.5a2.5 2.5 0 1 1 0 5 2.5 2.5 0 0 1 0-5z"
        }
        "radio" => {
            "M5 8h14a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2zM7 8l10-4M6.5 12.5h3M6.5 15.5h3M15.5 11.5a2.5 2.5 0 1 1 0 5 2.5 2.5 0 0 1 0-5z"
        }
        "file" => "M6 3h8l5 5v12a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM14 3v5h5",
        "edit" => "M4 20l1-4L16.5 4.5a2.1 2.1 0 0 1 3 3L8 19l-4 1z",
        "folder" => "M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
        "sidebar" => {
            "M6 4h12a3 3 0 0 1 3 3v10a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3zM9 4v16"
        }
        "speaker" => {
            "M9 3h6a3 3 0 0 1 3 3v12a3 3 0 0 1-3 3H9a3 3 0 0 1-3-3V6a3 3 0 0 1 3-3zM12 11a3 3 0 1 1 0 6 3 3 0 0 1 0-6zM12 7.5v.01"
        }
        "headphones" => {
            "M4 17v-4a8 8 0 0 1 16 0v4M5 14h1a1.5 1.5 0 0 1 1.5 1.5v4A1.5 1.5 0 0 1 6 21H5a1.5 1.5 0 0 1-1.5-1.5v-4A1.5 1.5 0 0 1 5 14zM18 14h1a1.5 1.5 0 0 1 1.5 1.5v4A1.5 1.5 0 0 1 19 21h-1a1.5 1.5 0 0 1-1.5-1.5v-4A1.5 1.5 0 0 1 18 14z"
        }
        _ => return None,
    })
}

fn shapes(name: &str) -> &'static [Shape] {
    match name {
        // Two rows of three dots: take hold here.
        "grip" => &[
            C(6.0, 3.33, 1.25, true),
            C(6.0, 8.0, 1.25, true),
            C(6.0, 12.67, 1.25, true),
            C(10.0, 3.33, 1.25, true),
            C(10.0, 8.0, 1.25, true),
            C(10.0, 12.67, 1.25, true),
        ],
        "play" | "play-filled" => &[P(PLAY, true)],
        "laptop" => &[R(3.0, 3.5, 10.0, 7.0, 1.2, false), P("M1.5 12.5h13", false)],
        "tv" => &[
            R(1.8, 2.5, 12.4, 8.5, 1.5, false),
            P("M5.5 13.5h5M8 11v2.5", false),
        ],
        "pause" => &[
            R(4.0, 3.0, 2.67, 10.0, 0.67, true),
            R(9.33, 3.0, 2.67, 10.0, 0.67, true),
        ],
        "download" => &[P("M8 2.5v8M4.5 7.5 8 11l3.5-3.5M2.5 13.5h11", false)],
        "globe" => &[
            C(8.0, 8.0, 5.8, false),
            P(
                "M2.2 8h11.6M8 2.2c1.8 1.6 2.6 3.6 2.6 5.8S9.8 12.2 8 13.8M8 2.2C6.2 3.8 5.4 5.8 5.4 8s.8 4.2 2.6 5.8",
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
        [(4.67, 2.6), (9.2, 5.26), (9.2, 10.74), (4.67, 13.4)],
        [(9.2, 5.26), (13.7, 8.0), (13.7, 8.0), (9.2, 10.74)],
    ];
    const PAUSE: [Quad; 2] = [
        [(4.0, 3.0), (6.67, 3.0), (6.67, 13.0), (4.0, 13.0)],
        [(9.33, 3.0), (12.0, 3.0), (12.0, 13.0), (9.33, 13.0)],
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
