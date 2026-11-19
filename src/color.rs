//! Pulls a small, legible palette out of cover art.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// Vivid color for glows, bars and the accent.
    pub accent: [f32; 3],
    /// A second hue for gradients.
    pub second: [f32; 3],
    /// Deep background tone.
    pub dark: [f32; 3],
}

impl Default for Palette {
    fn default() -> Self {
        Palette {
            accent: [0.55, 0.42, 0.98],
            second: [0.22, 0.62, 0.95],
            dark: [0.06, 0.05, 0.11],
        }
    }
}

impl Palette {
    /// Plain libadwaita dark with the default blue accent.
    pub fn neutral() -> Palette {
        Palette {
            accent: [0.21, 0.52, 0.89],
            second: [0.57, 0.25, 0.67],
            dark: [0.114, 0.114, 0.125],
        }
    }

    pub fn lerp(&self, other: &Palette, t: f32) -> Palette {
        let mix = |a: [f32; 3], b: [f32; 3]| {
            [
                a[0] + (b[0] - a[0]) * t,
                a[1] + (b[1] - a[1]) * t,
                a[2] + (b[2] - a[2]) * t,
            ]
        };
        Palette {
            accent: mix(self.accent, other.accent),
            second: mix(self.second, other.second),
            dark: mix(self.dark, other.dark),
        }
    }

    pub fn encode(&self) -> String {
        [self.accent, self.second, self.dark]
            .iter()
            .map(|c| hex(*c))
            .collect::<Vec<_>>()
            .join(";")
    }

    pub fn decode(s: &str) -> Option<Palette> {
        let mut it = s.split(';').map(parse_hex);
        Some(Palette {
            accent: it.next()??,
            second: it.next()??,
            dark: it.next()??,
        })
    }
}

pub fn hex(c: [f32; 3]) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]))
}

fn parse_hex(s: &str) -> Option<[f32; 3]> {
    let s = s.strip_prefix('#')?;
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([
        ((v >> 16) & 0xff) as f32 / 255.0,
        ((v >> 8) & 0xff) as f32 / 255.0,
        (v & 0xff) as f32 / 255.0,
    ])
}

pub fn rgb_to_hsl(c: [f32; 3]) -> [f32; 3] {
    let (r, g, b) = (c[0], c[1], c[2]);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < 1e-6 {
        return [0.0, 0.0, l];
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [h / 6.0, s, l]
}

pub fn hsl_to_rgb(hsl: [f32; 3]) -> [f32; 3] {
    let [h, s, l] = hsl;
    if s <= 0.0 {
        return [l, l, l];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let f = |mut t: f32| {
        if t < 0.0 {
            t += 1.0
        }
        if t > 1.0 {
            t -= 1.0
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0)]
}

fn hue_dist(a: f32, b: f32) -> f32 {
    let d = (a - b).abs();
    d.min(1.0 - d)
}

/// `rgb` is tightly packed RGB8 pixels of a small thumbnail.
pub fn extract(rgb: &[u8]) -> Palette {
    // 4-bit-per-channel buckets: (sum r, sum g, sum b, count)
    let mut buckets = vec![(0u32, 0u32, 0u32, 0u32); 4096];
    for px in rgb.as_chunks::<3>().0 {
        let i = ((px[0] as usize >> 4) << 8) | ((px[1] as usize >> 4) << 4) | (px[2] as usize >> 4);
        let b = &mut buckets[i];
        b.0 += px[0] as u32;
        b.1 += px[1] as u32;
        b.2 += px[2] as u32;
        b.3 += 1;
    }
    let mut colors: Vec<([f32; 3], [f32; 3], f32)> = buckets
        .iter()
        .filter(|b| b.3 > 0)
        .map(|b| {
            let n = b.3 as f32;
            let c = [
                b.0 as f32 / n / 255.0,
                b.1 as f32 / n / 255.0,
                b.2 as f32 / n / 255.0,
            ];
            let hsl = rgb_to_hsl(c);
            let light_w = (1.0 - (hsl[2] - 0.5).abs() * 1.7).clamp(0.05, 1.0);
            let score = n * (0.12 + hsl[1] * 1.6) * light_w;
            (c, hsl, score)
        })
        .collect();
    if colors.is_empty() {
        return Palette::default();
    }
    colors.sort_by(|a, b| b.2.total_cmp(&a.2));

    let top = colors[0].1;
    let gray = top[1] < 0.12;
    let accent_hsl = [
        top[0],
        if gray { 0.12 } else { top[1].max(0.5) },
        top[2].clamp(0.56, 0.68),
    ];

    let second_hsl = colors
        .iter()
        .skip(1)
        .find(|c| c.1[1] > 0.2 && hue_dist(c.1[0], top[0]) > 0.1)
        .map(|c| [c.1[0], c.1[1].max(0.45), c.1[2].clamp(0.45, 0.6)])
        .unwrap_or([(top[0] + 0.11) % 1.0, accent_hsl[1], 0.5]);

    let dark_hsl = [top[0], (accent_hsl[1] * 0.7).min(0.55), 0.09];

    Palette {
        accent: hsl_to_rgb(accent_hsl),
        second: hsl_to_rgb(second_hsl),
        dark: hsl_to_rgb(dark_hsl),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let p = Palette::default();
        let q = Palette::decode(&p.encode()).unwrap();
        assert!((p.accent[0] - q.accent[0]).abs() < 0.01);
    }

    #[test]
    fn red_cover_gives_red_accent() {
        let mut px = Vec::new();
        for _ in 0..900 {
            px.extend_from_slice(&[200, 30, 40]);
        }
        for _ in 0..100 {
            px.extend_from_slice(&[10, 10, 10]);
        }
        let p = extract(&px);
        assert!(p.accent[0] > p.accent[1] && p.accent[0] > p.accent[2]);
    }
}

fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// sRGB → OKLCH (lightness, chroma, hue in radians).
pub fn rgb_to_oklch(c: [f32; 3]) -> [f32; 3] {
    let (r, g, b) = (to_linear(c[0]), to_linear(c[1]), to_linear(c[2]));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let ok_l = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let bb = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    [ok_l, (a * a + bb * bb).sqrt(), bb.atan2(a)]
}

pub fn oklch_to_rgb(lch: [f32; 3]) -> [f32; 3] {
    let [l, c, h] = lch;
    let (a, b) = (c * h.cos(), c * h.sin());
    let l_ = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m_ = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        to_srgb(4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_94 * s_),
        to_srgb(-1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_38 * s_),
        to_srgb(-0.004_196_077 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_),
    ]
}

/// `oklch(from <tint> L C h)`: keep the hue, set lightness and chroma.
pub fn tint(c: [f32; 3], l: f32, chroma: f32) -> [f32; 3] {
    let h = rgb_to_oklch(c)[2];
    oklch_to_rgb([l, chroma, h])
}

#[cfg(test)]
mod oklch_tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let c = [0.8, 0.3, 0.1];
        let back = oklch_to_rgb(rgb_to_oklch(c));
        for i in 0..3 {
            assert!((c[i] - back[i]).abs() < 0.01);
        }
    }
}
