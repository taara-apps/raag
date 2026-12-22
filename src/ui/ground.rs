//! The ground behind Right Now's cards and an artist's name: the picture's
//! own colours as a light coming from it, gone by the far end, under a film
//! grain.
//!
//! The colours lie on a small grid, stretched over the band by the graphics
//! card. A wide, slow fade has too few shades to be smooth on a screen: it
//! breaks into stripes. The grain is what hides them, and it isn't only
//! there for its looks.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

use crate::app::Ctx;
use crate::color::{self, Palette};
use crate::library::Track;

/// Colours across and down a picture. Few enough that nothing in it can be
/// made out.
const CELLS: usize = 6;
/// The blurred picture's size before it's stretched.
const FIELD: (usize, usize) = (96, 48);
/// And how many times finer it's drawn. There's room between the shades of
/// a texture too: each pixel goes to the one above or below by chance, so
/// the faint end of the light has no steps in it.
const FINER: usize = 5;
/// Where the light comes from (the middle of the picture on the band) and how
/// far it reaches, in band widths.
const LAMP: f32 = 0.07;
const REACH: f32 = 0.84;
const FINE: (usize, usize) = (FIELD.0 * FINER, FIELD.1 * FINER);
/// The grain's tile, in device pixels.
const TILE: usize = 512;
const RADIUS: f32 = 24.0;

/// A colour as Oklab: lightness, then green to red, then blue to yellow.
type Lab = [f32; 3];
/// A picture's colours, row by row.
type Mesh = [Lab; CELLS * CELLS];

/// How light the ground is, so the words on it can be read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Light,
    Dark,
    /// Album Colours: always dark, and richer.
    Album,
}

impl Tone {
    fn now() -> Tone {
        if super::album_colours() {
            Tone::Album
        } else if adw::StyleManager::default().is_dark() {
            Tone::Dark
        } else {
            Tone::Light
        }
    }

    /// (lightness in the middle, how far from it, how much colour, the most,
    /// how much lighter it is right by the picture).
    fn range(self) -> (f32, f32, f32, f32, f32) {
        match self {
            Tone::Light => (0.85, 0.06, 1.0, 0.12, -0.02),
            Tone::Dark => (0.38, 0.08, 1.3, 0.14, 0.05),
            Tone::Album => (0.39, 0.08, 1.4, 0.15, 0.05),
        }
    }
}

fn lab(rgb: [f32; 3]) -> Lab {
    let [l, c, h] = color::rgb_to_oklch(rgb);
    [l, c * h.cos(), c * h.sin()]
}

fn rgb(c: Lab) -> [f32; 3] {
    let chroma = c[1].hypot(c[2]);
    color::oklch_to_rgb([c[0], chroma, c[2].atan2(c[1])])
}

/// The colours of `w` by `h` RGBA pixels. Each part's livelier colours count
/// for more: a plain average of a photo is mostly mud.
fn mesh_of(pixels: &[u8], w: usize, h: usize, stride: usize) -> Option<Mesh> {
    if w < CELLS || h < CELLS || pixels.len() < stride * (h - 1) + w * 4 {
        return None;
    }
    let mut sums = [[0.0f32; 4]; CELLS * CELLS];
    // Some 60 by 60 of the pixels tell as much as all of them.
    let step = (w.min(h) / 60).max(1);
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            let p = &pixels[y * stride + x * 4..][..3];
            let c = lab([p[0], p[1], p[2]].map(|v| v as f32 / 255.0));
            let weight = 0.04 + c[1].hypot(c[2]);
            let sum = &mut sums[y * CELLS / h * CELLS + x * CELLS / w];
            for i in 0..3 {
                sum[i] += c[i] * weight;
            }
            sum[3] += weight;
        }
    }
    Some(sums.map(|s| [s[0] / s[3], s[1] / s[3], s[2] / s[3]]))
}

/// Before the picture is there: its colours as the library knows them.
fn mesh_from(palette: Option<Palette>) -> Mesh {
    let (a, b) = match palette {
        Some(p) => (lab(p.accent), lab(p.second)),
        None => ([0.5, 0.0, 0.0], [0.5, 0.0, 0.0]),
    };
    std::array::from_fn(|i| {
        let (x, y) = ((i % CELLS) as f32, (i / CELLS) as f32);
        let t = (x + y) / (2 * (CELLS - 1)) as f32 * 0.6;
        std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
    })
}

/// Four pictures, two by two, as on a mix's cover.
fn quarters(four: &[Mesh]) -> Mesh {
    let half = CELLS / 2;
    std::array::from_fn(|i| {
        let (x, y) = (i % CELLS, i / CELLS);
        let of = &four[(x / half + y / half * 2) % four.len()];
        let (x, y) = (x % half * 2, y % half * 2);
        let parts = [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)];
        std::array::from_fn(|k| parts.iter().map(|(x, y)| of[y * CELLS + x][k]).sum::<f32>() / 4.0)
    })
}

/// How bright the light is at a place on the band (both from 0 to 1): full
/// at the picture, then ever less, with no edge anywhere.
fn light(x: f32, y: f32) -> f32 {
    let d = ((x - LAMP) / REACH).hypot((y - 0.5) * 0.3);
    let t = (1.0 - d).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The light, soft enough for words, as RGBA pixels (premultiplied).
fn field(mesh: &Mesh, tone: Tone) -> Vec<u8> {
    let (middle, reach, colour, most, near) = tone.range();
    let mean = mesh.iter().map(|c| c[0]).sum::<f32>() / mesh.len() as f32;
    let far = mesh
        .iter()
        .map(|c| (c[0] - mean).abs())
        .fold(0.12, f32::max);
    // How much each cell counts at each place, along one side.
    let weights = |n: usize, span: f32| -> Vec<[f32; CELLS]> {
        (0..n)
            .map(|at| {
                let at = (at as f32 / (n - 1) as f32 / span).min(1.0) * (CELLS - 1) as f32;
                let mut w: [f32; CELLS] =
                    std::array::from_fn(|i| (-(at - i as f32).powi(2) / (2.0 * 0.8 * 0.8)).exp());
                let sum: f32 = w.iter().sum();
                w.iter_mut().for_each(|v| *v /= sum);
                w
            })
            .collect()
    };
    let (across, down) = (weights(FIELD.0, REACH), weights(FIELD.1, 1.0));
    let mut coarse = Vec::with_capacity(FIELD.0 * FIELD.1);
    for (y, wy) in down.iter().enumerate() {
        let row: [Lab; CELLS] = std::array::from_fn(|x| {
            std::array::from_fn(|k| (0..CELLS).map(|y| mesh[y * CELLS + x][k] * wy[y]).sum())
        });
        for (x, wx) in across.iter().enumerate() {
            let a = light(
                x as f32 / (FIELD.0 - 1) as f32,
                y as f32 / (FIELD.1 - 1) as f32,
            );
            let c: Lab = std::array::from_fn(|k| (0..CELLS).map(|i| row[i][k] * wx[i]).sum());
            let l = middle + (c[0] - mean) / far * reach + near * a * a;
            let chroma = c[1].hypot(c[2]);
            // Eases into the most there may be, instead of stopping at it.
            let kept = most * (chroma * colour / most).tanh();
            let s = if chroma > 0.0 { kept / chroma } else { 0.0 };
            let [r, g, b] = rgb([l, c[1] * s, c[2] * s]).map(|v| v.clamp(0.0, 1.0) * a);
            coarse.push([r, g, b, a]);
        }
    }
    let mut rng = fastrand::Rng::with_seed(5);
    let mut out = Vec::with_capacity(FINE.0 * FINE.1 * 4);
    // Where a finer pixel is on the coarse grid: before it, and how far on.
    let place = |at: usize, fine: usize, n: usize| {
        let at = at as f32 / (fine - 1) as f32 * (n - 1) as f32;
        let i = (at as usize).min(n - 2);
        (i, at - i as f32)
    };
    for y in 0..FINE.1 {
        let (cy, ty) = place(y, FINE.1, FIELD.1);
        for x in 0..FINE.0 {
            let (cx, tx) = place(x, FINE.0, FIELD.0);
            let i = cy * FIELD.0 + cx;
            let p: [f32; 4] = std::array::from_fn(|k| {
                let side = |i: usize| coarse[i][k] + (coarse[i + 1][k] - coarse[i][k]) * tx;
                let (top, bottom) = (side(i), side(i + FIELD.0));
                top + (bottom - top) * ty
            });
            // The same chance for all four, so a colour never outgrows how
            // much of it there is.
            let chance = rng.f32();
            out.extend(p.map(|v| (v * 255.0 + chance) as u8));
        }
    }
    out
}

/// The grain: light and dark specks, see-through. Fine ones, over slightly
/// bigger ones so it looks like film and not like a broken screen. Its edges
/// meet, so it can be laid out in tiles.
fn grain(strength: f32) -> Vec<u8> {
    let mut rng = fastrand::Rng::with_seed(35);
    let mut specks = || -> Vec<f32> {
        (0..TILE * TILE)
            // Three of them added up are close to a bell curve.
            .map(|_| (rng.f32() + rng.f32() + rng.f32()) * 2.0 - 3.0)
            .collect()
    };
    let (fine, soft) = (specks(), specks());
    let mut out = Vec::with_capacity(TILE * TILE * 4);
    for y in 0..TILE {
        for x in 0..TILE {
            let at = |dx: usize, dy: usize| soft[(y + dy) % TILE * TILE + (x + dx) % TILE];
            let bigger = (at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1)) / 2.0;
            let v = (fine[y * TILE + x] * 0.9 + bigger * 0.35) * strength;
            let a = (v.abs().min(1.0) * 255.0).round() as u8;
            let c = if v > 0.0 { a } else { 0 };
            out.extend([c, c, c, a]);
        }
    }
    out
}

fn texture(data: Vec<u8>, (w, h): (usize, usize), format: gdk::MemoryFormat) -> gdk::Texture {
    let stride = data.len() / h;
    let bytes = glib::Bytes::from_owned(data);
    gdk::MemoryTexture::new(w as i32, h as i32, format, &bytes, stride).upcast()
}

fn grain_tile(tone: Tone) -> gdk::Texture {
    thread_local! {
        static TILES: RefCell<[Option<gdk::Texture>; 2]> = const { RefCell::new([None, None]) };
    }
    let light = tone == Tone::Light;
    TILES.with_borrow_mut(|t| {
        t[light as usize]
            .get_or_insert_with(|| {
                let strength = if light { 0.034 } else { 0.042 };
                let format = gdk::MemoryFormat::R8g8b8a8Premultiplied;
                texture(grain(strength), (TILE, TILE), format)
            })
            .clone()
    })
}

mod imp {
    use super::*;

    /// A mesh, and how it was last drawn.
    pub struct Layer {
        pub mesh: Mesh,
        pub drawn: Option<(Tone, gdk::Texture)>,
    }

    impl Layer {
        fn texture(&mut self, tone: Tone) -> gdk::Texture {
            match &self.drawn {
                Some((t, tex)) if *t == tone => tex.clone(),
                _ => {
                    let format = gdk::MemoryFormat::R8g8b8a8Premultiplied;
                    let tex = texture(field(&self.mesh, tone), FINE, format);
                    self.drawn = Some((tone, tex.clone()));
                    tex
                }
            }
        }
    }

    #[derive(Default)]
    pub struct Ground {
        /// What was there before, and what's there now.
        pub under: RefCell<Option<Layer>>,
        pub over: RefCell<Option<Layer>>,
        pub shown: Cell<f64>,
        pub fade: RefCell<Option<adw::TimedAnimation>>,
        /// Bumped by each `show`, so late pictures for an earlier one are
        /// dropped.
        pub ticket: Cell<u64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Ground {
        const NAME: &'static str = "RaagGround";
        type Type = super::Ground;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Ground {}

    impl WidgetImpl for Ground {
        // (Light or dark being switched changes the words' colour, and with
        // it this is drawn again.)
        fn snapshot(&self, s: &gtk::Snapshot) {
            let obj = self.obj();
            let (w, h) = (obj.width() as f32, obj.height() as f32);
            if w <= 0.0 || h <= 0.0 {
                return;
            }
            let tone = Tone::now();
            let full = graphene::Rect::new(0.0, 0.0, w, h);
            let radius = RADIUS.min(w / 2.0).min(h / 2.0);
            s.push_rounded_clip(&gsk::RoundedRect::from_rect(full, radius));
            let shown = self.shown.get();
            if shown < 1.0
                && let Some(l) = self.under.borrow_mut().as_mut()
            {
                s.push_opacity(1.0 - shown);
                s.append_texture(&l.texture(tone), &full);
                s.pop();
            }
            if let Some(l) = self.over.borrow_mut().as_mut() {
                s.push_opacity(shown);
                s.append_texture(&l.texture(tone), &full);
                s.pop();
            }
            // One speck to a pixel of the screen, whatever its scale.
            let scale = obj
                .native()
                .and_then(|n| n.surface())
                .map_or(1.0, |f| f.scale()) as f32;
            let side = TILE as f32 / scale;
            let tile = graphene::Rect::new(0.0, 0.0, side, side);
            // The grain goes on a little past the light, whose last faint
            // shades need it most, and is gone at the end too.
            s.push_mask(gsk::MaskMode::Alpha);
            let ink = |a| gdk::RGBA::new(0.0, 0.0, 0.0, a);
            s.append_linear_gradient(
                &full,
                &graphene::Point::new(0.0, 0.0),
                &graphene::Point::new(w, 0.0),
                &[
                    gsk::ColorStop::new(0.7, ink(1.0)),
                    gsk::ColorStop::new(0.88, ink(0.55)),
                    gsk::ColorStop::new(1.0, ink(0.0)),
                ],
            );
            s.pop();
            s.push_repeat(&full, Some(&tile));
            s.append_texture(&grain_tile(tone), &tile);
            s.pop();
            s.pop();
            s.pop();
        }
    }
}

glib::wrapper! {
    pub struct Ground(ObjectSubclass<imp::Ground>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Ground {
    /// Starts out in the colours the library knows, if any.
    pub fn new(palette: Option<Palette>) -> Self {
        let g: Self = glib::Object::new();
        g.set_accessible_role(gtk::AccessibleRole::Presentation);
        g.imp().over.replace(Some(imp::Layer {
            mesh: mesh_from(palette),
            drawn: None,
        }));
        g.imp().shown.set(1.0);
        g
    }

    /// Behind a track, an album or an artist without a picture.
    pub fn of_track(ctx: &Ctx, t: Option<&Track>) -> Self {
        let g = Self::new(t.map(|t| t.palette));
        if let Some(key) = t.and_then(|t| t.cover_key.clone()) {
            g.show(ctx, &[key], super::home::BAND_ART);
        }
        g
    }

    /// Behind a mix: the covers its own is made of.
    pub fn of_songs(ctx: &Ctx, ids: &[i64]) -> Self {
        let lib = ctx.lib.borrow();
        let first = ids.first().and_then(|id| lib.get(*id));
        let g = Self::new(first.map(|t| t.palette));
        let mut keys: Vec<String> = Vec::new();
        for key in ids.iter().filter_map(|id| lib.get(*id)?.cover_key.clone()) {
            if !keys.contains(&key) {
                keys.push(key);
            }
            if keys.len() == 4 {
                break;
            }
        }
        g.show(ctx, &keys, super::home::BAND_ART / 2);
        g
    }

    /// Take the colours of these pictures (cover keys), shown `size` px wide
    /// next to the ground: that way they're only read once.
    pub fn show(&self, ctx: &Ctx, keys: &[String], size: i32) {
        let ticket = self.imp().ticket.get() + 1;
        self.imp().ticket.set(ticket);
        let found: Rc<RefCell<Vec<Option<Mesh>>>> = Rc::new(RefCell::new(vec![None; keys.len()]));
        let left = Rc::new(Cell::new(keys.len()));
        for (i, key) in keys.iter().enumerate() {
            let (found, left, me) = (found.clone(), left.clone(), self.downgrade());
            ctx.covers
                .with_key(key, super::common::cover_px(size), move |tex| {
                    found.borrow_mut()[i] = tex.and_then(read);
                    left.set(left.get() - 1);
                    let Some(me) = me.upgrade() else { return };
                    if left.get() > 0 || me.imp().ticket.get() != ticket {
                        return;
                    }
                    let all: Vec<Mesh> = found.borrow().iter().flatten().copied().collect();
                    match all.as_slice() {
                        [] => {}
                        [one] => me.set(*one),
                        four => me.set(quarters(four)),
                    }
                });
        }
    }

    fn set(&self, mesh: Mesh) {
        let imp = self.imp();
        let old = imp.over.replace(Some(imp::Layer { mesh, drawn: None }));
        imp.under.replace(old);
        // Not on screen yet: nothing to fade from.
        if !self.is_mapped() {
            imp.shown.set(1.0);
            return self.queue_draw();
        }
        let me = self.downgrade();
        let target = adw::CallbackAnimationTarget::new(move |v| {
            if let Some(me) = me.upgrade() {
                me.imp().shown.set(v);
                me.queue_draw();
            }
        });
        imp.shown.set(0.0);
        let fade = adw::TimedAnimation::new(self, 0.0, 1.0, 350, target);
        fade.play();
        if let Some(before) = imp.fade.replace(Some(fade)) {
            before.pause();
        }
    }
}

fn read(tex: &gdk::Texture) -> Option<Mesh> {
    let mut d = gdk::TextureDownloader::new(tex);
    d.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = d.download_bytes();
    mesh_of(&bytes, tex.width() as usize, tex.height() as usize, stride)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(at: impl Fn(usize, usize) -> [u8; 3]) -> Mesh {
        let pixels: Vec<u8> = (0..120 * 120)
            .flat_map(|i| {
                let [r, g, b] = at(i % 120, i / 120);
                [r, g, b, 255]
            })
            .collect();
        mesh_of(&pixels, 120, 120, 480).unwrap()
    }

    fn luminance(p: &[u8]) -> f32 {
        let lin = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(p[0]) + 0.7152 * lin(p[1]) + 0.0722 * lin(p[2])
    }

    #[test]
    fn the_picture_is_where_it_was() {
        let m = picture(|x, _| if x < 60 { [220, 30, 30] } else { [30, 60, 220] });
        for tone in [Tone::Light, Tone::Dark, Tone::Album] {
            let f = field(&m, tone);
            let at = |x: usize| &f[(FINE.1 / 2 * FINE.0 + x) * 4..][..4];
            let (l, r) = (at(0), at(FINE.0 * 6 / 10));
            assert!(l[0] > l[2], "red at the left: {tone:?} {l:?}");
            assert!(r[2] > r[0], "blue at the right: {tone:?} {r:?}");
        }
    }

    #[test]
    fn the_light_fades_all_the_way() {
        let across: Vec<f32> = (0..=100).map(|x| light(x as f32 / 100.0, 0.5)).collect();
        assert!(across[7] > 0.99);
        assert!(across[7..].windows(2).all(|w| w[1] <= w[0]));
        assert_eq!(across[95], 0.0, "nothing left to be cut off at the end");
        assert!(across.windows(2).all(|w| (w[0] - w[1]).abs() < 0.03));
    }

    #[test]
    fn words_can_be_read_on_any_picture() {
        let pictures = [
            picture(|_, _| [255, 255, 255]),
            picture(|_, _| [0, 0, 0]),
            picture(|_, _| [255, 240, 0]),
            picture(|_, _| [0, 0, 255]),
            picture(|x, y| {
                if (x / 40 + y / 40) % 2 == 0 {
                    [0, 0, 0]
                } else {
                    [255, 255, 0]
                }
            }),
            picture(|x, y| [(x * 2) as u8, 255, (y * 2) as u8]),
            mesh_from(None),
            mesh_from(Some(Palette::default())),
        ];
        for (i, m) in pictures.iter().enumerate() {
            for tone in [Tone::Light, Tone::Dark, Tone::Album] {
                // The quieter words: four fifths of the text's colour.
                let text = if tone == Tone::Light { 0x1c } else { 0xff } as f32;
                let page = if tone == Tone::Light { 0xff } else { 0x1c } as f32;
                for p in field(m, tone).chunks(4) {
                    let through = page * (1.0 - p[3] as f32 / 255.0);
                    let p = &[p[0], p[1], p[2]].map(|v| (v as f32 + through) as u8);
                    let word: Vec<u8> = p
                        .iter()
                        .map(|v| (*v as f32 * 0.2 + text * 0.8) as u8)
                        .collect();
                    let (a, b) = (luminance(p), luminance(&word));
                    let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                    assert!(contrast >= 4.5, "{i} {tone:?} {p:?}: {contrast}");
                }
            }
        }
    }

    #[test]
    fn grain_neither_lightens_nor_darkens() {
        let g = grain(0.034);
        let sum: i64 = g
            .chunks(4)
            .map(|p| {
                if p[0] > 0 {
                    p[3] as i64
                } else {
                    -(p[3] as i64)
                }
            })
            .sum();
        let mean = sum as f64 / (TILE * TILE) as f64;
        assert!(mean.abs() < 0.2, "{mean}");
        // Strong enough to hide a step from one shade to the next.
        let spread = g.chunks(4).map(|p| p[3] as f64).sum::<f64>() / (TILE * TILE) as f64;
        assert!(spread > 4.0, "{spread}");
    }
}
