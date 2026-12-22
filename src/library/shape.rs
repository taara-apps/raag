//! A song's shape: how loud it is and how much it sounds like singing, ten
//! times a second, from start to end. It places the lines of lyrics that
//! came without times, draws the seek bar's Song
//! Shape, and says where silence at the ends begins.
//!
//! Raag decodes the whole song once at low quality (about half a second's
//! work), off the main loop. Singing is told from the music by a small
//! formula: the voice sits in the middle of the stereo picture, between
//! about 250 Hz and 4 kHz, and comes and goes with the syllables. Its
//! weights were fitted to songs whose timed lyrics were known.

use std::path::Path;
use std::time::{Duration, Instant};

use gst::prelude::*;

/// Moments per second.
pub const FPS: usize = 10;
const MS: u64 = 1000 / FPS as u64;
/// Frequency bands, 86 Hz each.
const BANDS: usize = 64;
/// The bands in twelve groups, low to high.
const EDGES: [usize; GROUPS + 1] = [0, 1, 2, 3, 5, 7, 10, 14, 19, 26, 35, 46, 64];
const GROUPS: usize = 12;
/// Quieter than this (dB) is silence.
const SILENCE: f32 = -60.0;
/// Loudness is kept from this (dB) up to 0.
const FLOOR: f32 = -72.0;

/// How much each group says "singing": its level in the middle, middle
/// against sides, how much it wavers, and how sharply it rises.
#[rustfmt::skip]
const WEIGHTS: [f32; GROUPS * 4] = [
    0.089, -0.259, 0.080, 0.489, 0.251, 0.307, -0.098, 0.023, -0.059, 0.257, 0.421,
    -0.067, 0.080, 0.036, -0.133, 0.099, 0.061, -0.084, 0.024, -0.006, -0.003, 0.048,
    0.140, -0.005, 0.022, 0.145, -0.264, 0.139, 0.067, 0.137, 0.121, 0.057, 0.048,
    0.006, 0.005, 0.015, 0.015, -0.094, -0.029, -0.009, 0.155, 0.328, 0.035, 0.123,
    0.122, 0.016, 0.079, -0.073,
];
const BIAS: f32 = 1.232;

/// Loudness and singing, `FPS` a second.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shape {
    loud: Vec<u8>,
    voice: Vec<u8>,
}

/// Where a line is sung (ms).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub start: u64,
    pub end: u64,
}

/// Hear all of `path`. `None` when it can't be decoded or is too short.
pub fn analyze(path: &Path) -> Option<Shape> {
    describe(&spectra(path).ok()?)
}

/// The middle and the sides of the stereo picture (dB per band).
type Frame = [Vec<f32>; 2];

fn spectra(path: &Path) -> anyhow::Result<Vec<Frame>> {
    let uri = gst::glib::filename_to_uri(path, None)?;
    let desc = format!(
        "uridecodebin uri=\"{uri}\" ! audioconvert ! audioresample ! \
         audio/x-raw,format=F32LE,channels=2,rate=11025 ! \
         audioconvert mix-matrix=\"<<(float)0.5,(float)0.5>,<(float)0.5,(float)-0.5>>\" ! \
         audio/x-raw,format=F32LE,channels=2 ! \
         spectrum bands={BANDS} interval={} threshold=-90 post-messages=true \
         multi-channel=true message-magnitude=true ! fakesink sync=false",
        MS * 1_000_000
    );
    let pipeline = gst::parse::launch(&desc)?
        .downcast::<gst::Pipeline>()
        .map_err(|_| anyhow::anyhow!("not a pipeline"))?;
    let bus = pipeline.bus().ok_or_else(|| anyhow::anyhow!("no bus"))?;
    let result = (|| {
        let mut frames = Vec::new();
        pipeline.set_state(gst::State::Playing)?;
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            anyhow::ensure!(Instant::now() < deadline, "took too long");
            let Some(msg) = bus.timed_pop(gst::ClockTime::from_mseconds(200)) else {
                continue;
            };
            match msg.view() {
                gst::MessageView::Element(e) => {
                    let Some(s) = e.structure().filter(|s| s.name() == "spectrum") else {
                        continue;
                    };
                    let Ok(channels) = s.get::<gst::Array>("magnitude") else {
                        continue;
                    };
                    let channel = |i: usize| -> Vec<f32> {
                        channels
                            .get(i)
                            .and_then(|c| c.get::<gst::Array>().ok())
                            .map(|a| a.iter().filter_map(|v| v.get::<f32>().ok()).collect())
                            .unwrap_or_default()
                    };
                    frames.push([channel(0), channel(1)]);
                }
                gst::MessageView::Eos(_) => return Ok(frames),
                gst::MessageView::Error(err) => anyhow::bail!("{}", err.error()),
                _ => {}
            }
        }
    })();
    let _ = pipeline.set_state(gst::State::Null);
    result
}

/// Loudness and singing from spectra. `None` for under ten seconds.
fn describe(frames: &[Frame]) -> Option<Shape> {
    let full = |f: &Frame| f.iter().all(|c| c.len() == BANDS);
    if frames.len() < FPS * 10 || !frames.iter().all(full) {
        return None;
    }
    let power = |db: f32| 10f32.powf(db / 10.0);
    let db = |p: f32| 10.0 * p.max(1e-9).log10();
    let loud = frames
        .iter()
        .map(|f| {
            let level = db(f.iter().flatten().map(|d| power(*d)).sum());
            to_byte((level - FLOOR) / -FLOOR)
        })
        .collect();

    // Four measures of each group, each against the song's own average.
    let mut score = vec![BIAS; frames.len()];
    let mut add = |mut v: Vec<f32>, weight: f32| {
        standardize(&mut v);
        for (s, x) in score.iter_mut().zip(v) {
            *s += weight * x;
        }
    };
    for g in 0..GROUPS {
        let level = |channel: usize| -> Vec<f32> {
            frames
                .iter()
                .map(|f| {
                    let bands = &f[channel][EDGES[g]..EDGES[g + 1]];
                    db(bands.iter().map(|d| power(*d)).sum())
                })
                .collect()
        };
        let (mid, side) = (level(0), level(1));
        let centred: Vec<f32> = mid.iter().zip(&side).map(|(m, s)| m - s).collect();
        let around = smooth(&mid, 8);
        let apart: Vec<f32> = mid
            .iter()
            .zip(&around)
            .map(|(m, a)| (m - a).powi(2))
            .collect();
        let waver = smooth(&apart, 8).into_iter().map(f32::sqrt).collect();
        let rises: Vec<f32> = std::iter::once(0.0)
            .chain(mid.windows(2).map(|w| (w[1] - w[0]).max(0.0)))
            .collect();
        add(smooth(&mid, 3), WEIGHTS[g]);
        add(smooth(&centred, 3), WEIGHTS[GROUPS + g]);
        add(waver, WEIGHTS[2 * GROUPS + g]);
        add(smooth(&rises, 10), WEIGHTS[3 * GROUPS + g]);
    }
    let voice = score
        .into_iter()
        .map(|s| to_byte(1.0 / (1.0 + (-s).exp())))
        .collect();
    Some(Shape { loud, voice })
}

fn to_byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// The average of each value and the `k` on either side.
fn smooth(v: &[f32], k: usize) -> Vec<f32> {
    let mut sums = vec![0f64; v.len() + 1];
    for (i, x) in v.iter().enumerate() {
        sums[i + 1] = sums[i] + f64::from(*x);
    }
    (0..v.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(k), (i + k + 1).min(v.len()));
            ((sums[b] - sums[a]) / (b - a) as f64) as f32
        })
        .collect()
}

/// Around 0, in steps of the usual spread.
fn standardize(v: &mut [f32]) {
    let n = v.len().max(1) as f32;
    let mean = v.iter().sum::<f32>() / n;
    let spread = (v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / n)
        .sqrt()
        .max(0.5);
    for x in v {
        *x = ((*x - mean) / spread).clamp(-3.0, 3.0);
    }
}

/// `lay_out` looks at the song in steps of this many moments.
const STEP: usize = 2;
/// What counts as singing when laying out lines.
const SUNG: f32 = 0.5;
/// How much a line minds being sung faster or slower than the others.
const PACE: f32 = 15.0;
/// How much lines like to begin where the singing picks up.
const PICKUP: f32 = 12.0;
/// The longest break between two lines, in steps.
const BREAK: usize = 150;

impl Shape {
    /// As kept in the library database: loudness, then singing.
    pub fn to_bytes(&self) -> Vec<u8> {
        [self.loud.as_slice(), &self.voice].concat()
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Shape> {
        if bytes.is_empty() || !bytes.len().is_multiple_of(2) {
            return None;
        }
        let (loud, voice) = bytes.split_at(bytes.len() / 2);
        Some(Shape {
            loud: loud.to_vec(),
            voice: voice.to_vec(),
        })
    }

    pub fn duration_ms(&self) -> u64 {
        self.loud.len() as u64 * MS
    }

    /// How much the sound at `ms` is singing, 0–1.
    pub fn voice_at(&self, ms: u64) -> f32 {
        let at = (ms / MS) as usize;
        let (a, b) = (at.saturating_sub(2), (at + 3).min(self.voice.len()));
        if a >= b {
            return 0.0;
        }
        let sum: u32 = self.voice[a..b].iter().map(|v| u32::from(*v)).sum();
        sum as f32 / (b - a) as f32 / 255.0
    }

    /// Where the sound begins and ends: what's outside is silence.
    pub fn sounding(&self) -> Span {
        let silence = to_byte((SILENCE - FLOOR) / -FLOOR);
        let heard = |v: &u8| *v > silence;
        let first = self.loud.iter().position(heard);
        let last = self.loud.iter().rposition(heard);
        match (first, last) {
            (Some(a), Some(b)) => Span {
                start: a as u64 * MS,
                end: (b as u64 + 1) * MS,
            },
            _ => Span {
                start: 0,
                end: self.duration_ms(),
            },
        }
    }

    /// The song in `n` bars, each as tall as it is loud (0–1). The quietest
    /// parts are low and the loudest full height, whatever the song's level.
    pub fn bars(&self, n: usize) -> Vec<f32> {
        let len = self.loud.len();
        if n == 0 || len == 0 {
            return vec![];
        }
        let v: Vec<f32> = (0..n)
            .map(|i| {
                let a = i * len / n;
                let b = ((i + 1) * len / n).clamp(a + 1, len);
                let sum: u32 = self.loud[a..b].iter().map(|v| u32::from(*v)).sum();
                sum as f32 / (b - a) as f32
            })
            .collect();
        let mut sorted = v.clone();
        sorted.sort_by(f32::total_cmp);
        let top = sorted[n - 1];
        // A long fade or a silent end shouldn't flatten the rest. An even
        // song keeps even bars (32 is about 9 dB).
        let low = sorted[n / 10].min(top - 32.0);
        v.into_iter()
            .map(|x| ((x - low) / (top - low)).clamp(0.0, 1.0))
            .collect()
    }

    /// Where each line of `chars` letters is sung: of all the ways to lay
    /// the lines along the song in order, the one that covers the singing
    /// best, leaves the breaks empty, begins lines where the singing picks
    /// up and sings them all at about the same pace. `None` when there's
    /// too little singing, or too little room, to tell.
    pub fn lay_out(&self, chars: &[usize]) -> Option<Vec<Span>> {
        let raw: Vec<f32> = self.voice.iter().map(|v| f32::from(*v) / 255.0).collect();
        let voice = smooth(&raw, 1);
        let (n, m) = (voice.len() / STEP, chars.len());
        // Past this many it's not a song, and the sums get out of hand.
        if m < 2 || n < 2 || n * m > 10_000_000 {
            return None;
        }
        let sung = (0..n).filter(|i| voice[i * STEP] > SUNG).count();
        if sung < m.max(n / 20) {
            return None;
        }
        // Singing (above 0) and music (below) up to each step.
        let mut sum = vec![0f32; n + 1];
        for i in 0..n {
            let v = voice[i * STEP..(i + 1) * STEP].iter().sum::<f32>() / STEP as f32;
            sum[i + 1] = sum[i] + v - SUNG;
        }
        let weight = |c: usize| (c.max(8) as f32).powf(0.6);
        let total: f32 = chars.iter().map(|c| weight(*c)).sum();
        let pace = (sung as f32).max(n as f32 * 0.3) / total;
        let steps_a_second = (FPS / STEP) as f32;
        let len: Vec<f32> = chars
            .iter()
            .map(|c| (weight(*c) * pace).clamp(steps_a_second, 14.0 * steps_a_second))
            .collect();
        let starts: Vec<f32> = (0..n)
            .map(|a| {
                let at = a * STEP;
                let mean = |a: usize, b: usize| {
                    let part = &raw[a.min(raw.len() - 1)..b.clamp(a + 1, raw.len())];
                    part.iter().sum::<f32>() / part.len().max(1) as f32
                };
                if at + 1 >= raw.len() || at == 0 {
                    return 0.0;
                }
                let lift = mean(at, at + 6) - mean(at.saturating_sub(6), at);
                lift.max(-0.3) * PICKUP
            })
            .collect();

        // best[b]: the best score with the current line starting at step b.
        let mut best: Vec<f32> = (0..n).map(|a| starts[a] - sum[a]).collect();
        let mut back = vec![vec![0u32; n]; m];
        // How long a line with room for `d` steps is sung.
        let lasts = |line: usize, d: usize| {
            if d as f32 <= 1.5 * len[line] {
                d
            } else {
                (len[line] * 1.2) as usize
            }
        };
        for line in 0..m - 1 {
            let least = (len[line] * 0.4).max(3.0) as usize;
            let most = (len[line] * 2.5) as usize + BREAK;
            // (how long it's sung, what that pace costs) for each length.
            let table: Vec<(usize, f32)> = (least..most)
                .map(|d| {
                    let lasts = lasts(line, d).max(1);
                    (lasts, PACE * (lasts as f32 / len[line]).ln().powi(2))
                })
                .collect();
            let mut next = vec![f32::NEG_INFINITY; n];
            for a in 0..n {
                if best[a] == f32::NEG_INFINITY {
                    continue;
                }
                for (k, (lasts, cost)) in table.iter().enumerate() {
                    let b = a + least + k;
                    if b >= n {
                        break;
                    }
                    let score = best[a] + 2.0 * sum[a + lasts] - sum[a] - sum[b] - cost + starts[b];
                    if score > next[b] {
                        next[b] = score;
                        back[line + 1][b] = a as u32;
                    }
                }
            }
            best = next;
        }
        let last = len[m - 1] as usize;
        let score = |a: usize| {
            let end = (a + last).min(n);
            let cut = if end - a < last { PACE } else { 0.0 };
            best[a] + 2.0 * sum[end] - sum[a] - sum[n] - cut
        };
        let mut at = (0..n).max_by(|a, b| score(*a).total_cmp(&score(*b)))?;
        if best[at] == f32::NEG_INFINITY {
            return None;
        }
        let ms = |step: usize| (step * STEP) as u64 * MS;
        let mut spans = vec![Span { start: 0, end: 0 }; m];
        let mut until = (at + last).min(n);
        for line in (0..m).rev() {
            spans[line] = Span {
                start: ms(at),
                end: ms(until),
            };
            if line > 0 {
                let from = back[line][at] as usize;
                until = from + lasts(line - 1, at - from);
                at = from;
            }
        }
        Some(spans)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A song sung during `parts` (seconds), loud in `loud`.
    fn song(secs: usize, parts: &[(usize, usize)], loud: &[(usize, usize)]) -> Shape {
        let within = |i: usize, of: &[(usize, usize)]| {
            of.iter().any(|(a, b)| (a * FPS..b * FPS).contains(&i))
        };
        let fill = |of: &[(usize, usize)], yes: u8, no: u8| {
            (0..secs * FPS)
                .map(|i| if within(i, of) { yes } else { no })
                .collect()
        };
        Shape {
            loud: fill(loud, 230, 150),
            voice: fill(parts, 230, 20),
        }
    }

    #[test]
    fn lines_go_where_the_singing_is() {
        // Two verses of four lines, with a long break between them.
        let s = song(120, &[(20, 40), (70, 90)], &[]);
        let spans = s.lay_out(&[30; 8]).unwrap();
        assert!(
            spans.windows(2).all(|w| w[0].end <= w[1].start),
            "{spans:?}"
        );
        let near = |ms: u64, secs: u64| ms.abs_diff(secs * 1000) <= 1500;
        assert!(near(spans[0].start, 20), "{spans:?}");
        assert!(spans[3].end <= 41_500, "{spans:?}");
        assert!(near(spans[4].start, 70), "{spans:?}");
        assert!(spans[7].end <= 92_000, "{spans:?}");
    }

    #[test]
    fn no_singing_or_no_room_places_nothing() {
        assert!(song(120, &[], &[]).lay_out(&[30; 8]).is_none());
        assert!(song(12, &[(0, 12)], &[]).lay_out(&[30; 200]).is_none());
        assert!(song(120, &[(20, 40)], &[]).lay_out(&[]).is_none());
        assert!(Shape::default().lay_out(&[30; 8]).is_none());
    }

    #[test]
    fn silence_at_the_ends_is_found_but_not_in_the_middle() {
        let mut s = song(60, &[], &[]);
        s.loud[..40].fill(0);
        s.loud[300..350].fill(0);
        s.loud[500..].fill(5);
        assert_eq!(
            s.sounding(),
            Span {
                start: 4_000,
                end: 50_000
            }
        );
        s.loud.fill(0);
        assert_eq!(s.sounding().end, 60_000);
    }

    #[test]
    fn bars_show_quiet_and_loud() {
        let s = song(100, &[], &[(50, 100)]);
        let bars = s.bars(10);
        assert_eq!(bars.len(), 10);
        assert!(bars[0] < 0.1 && bars[9] > 0.9, "{bars:?}");
        assert!(s.bars(0).is_empty());
        // More bars than moments.
        assert_eq!(song(1, &[], &[]).bars(50).len(), 50);
    }

    #[test]
    fn kept_and_read_back() {
        let s = song(20, &[(5, 10)], &[(3, 9)]);
        assert_eq!(Shape::from_bytes(&s.to_bytes()), Some(s));
        assert!(Shape::from_bytes(&[]).is_none());
        assert!(Shape::from_bytes(&[1, 2, 3]).is_none());
    }

    #[test]
    fn a_voice_is_told_from_the_music() {
        // Music on both sides all along; from 30 s to 60 s something in the
        // middle of the voice's range comes and goes, four times a second.
        let frames: Vec<Frame> = (0..900)
            .map(|i| {
                let sung = (300..600).contains(&i) && i % 5 < 3;
                let mid = (0..BANDS)
                    .map(|b| {
                        if sung && (3..40).contains(&b) {
                            -25.0
                        } else {
                            -50.0
                        }
                    })
                    .collect();
                [mid, vec![-50.0; BANDS]]
            })
            .collect();
        let s = describe(&frames).unwrap();
        assert!(s.voice_at(45_000) > s.voice_at(10_000) + 0.3);
        assert!(describe(&frames[..50]).is_none());
    }

    /// How far off the placed lines are on real songs: RAAG_LRC_DIR is a
    /// folder of songs with `.lrc` files beside them (only read).
    #[test]
    #[ignore]
    fn against_real_lyrics() {
        gst::init().unwrap();
        let mut todo = vec![std::path::PathBuf::from(
            std::env::var("RAAG_LRC_DIR").unwrap(),
        )];
        let mut songs = vec![];
        while let Some(dir) = todo.pop() {
            for p in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()) {
                if p.is_dir() {
                    todo.push(p);
                } else if p.extension().is_some_and(|x| x != "lrc")
                    && p.with_extension("lrc").exists()
                {
                    songs.push(p);
                }
            }
        }
        songs.sort();
        let mut typical = vec![];
        for p in songs.iter().step_by((songs.len() / 60).max(1)) {
            let text = std::fs::read_to_string(p.with_extension("lrc")).unwrap();
            let Some(lines) = crate::library::lyrics::parse_lrc(&text) else {
                continue;
            };
            let lines: Vec<_> = lines.iter().filter(|l| !l.text.is_empty()).collect();
            let chars: Vec<usize> = lines.iter().map(|l| l.text.chars().count()).collect();
            let Some(spans) = analyze(p).and_then(|s| s.lay_out(&chars)) else {
                continue;
            };
            let mut off: Vec<u64> = spans
                .iter()
                .zip(&lines)
                .map(|(s, l)| s.start.abs_diff(l.ms))
                .collect();
            off.sort();
            typical.push(off[off.len() / 2]);
        }
        typical.sort();
        println!(
            "{} songs, typically {} ms off",
            typical.len(),
            typical[typical.len() / 2]
        );
        assert!(typical[typical.len() / 2] < 4_500);
    }
}
