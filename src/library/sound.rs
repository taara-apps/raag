//! How songs sound: tempo, energy and brightness, measured once per song
//! in the background (off the main loop, one song at a time). Raag
//! decodes a minute from the middle of the song at low quality, takes
//! its spectrum every 20 ms with GStreamer's `spectrum` element, and
//! works the rest out here:
//!
//! - tempo: from how sharply the sound rises (onsets), repeating at a
//!   steady interval, found by autocorrelation and nudged towards common
//!   tempos so it doesn't settle on half or double time;
//! - energy: how hard it hits (sharp rises), and a little how loud;
//! - brightness: where the sound's weight sits, low to high.
//!
//! Results are kept in the library database by file, so a song is heard
//! only once (again if the file changes).

use std::path::Path;
use std::time::{Duration, Instant};

use gst::prelude::*;

use super::Sound;

/// Spectra per second (one every 20 ms).
const FPS: f32 = 50.0;
/// Frequency bands, over 0 – 5.5 kHz.
const BANDS: usize = 48;
/// How much of each song to hear (ms).
const SPAN_MS: u64 = 60_000;

/// Hear `path` (a song of `duration_ms`) and describe it. `None` when it
/// can't be decoded or is too short to tell.
pub fn analyze(path: &Path, duration_ms: u64) -> Option<Sound> {
    let frames = spectra(path, duration_ms).ok()?;
    describe(&frames)
}

/// The spectra (dB per band) of a minute from the middle of the song.
fn spectra(path: &Path, duration_ms: u64) -> anyhow::Result<Vec<Vec<f32>>> {
    let uri = gst::glib::filename_to_uri(path, None)?;
    let desc = format!(
        "uridecodebin uri=\"{uri}\" ! audioconvert ! audioresample ! \
         audio/x-raw,format=F32LE,channels=1,rate=11025 ! \
         spectrum bands={BANDS} interval={} threshold=-90 post-messages=true \
         message-magnitude=true ! fakesink sync=false",
        1_000_000_000 / FPS as u64
    );
    let pipeline = gst::parse::launch(&desc)?
        .downcast::<gst::Pipeline>()
        .map_err(|_| anyhow::anyhow!("not a pipeline"))?;
    let bus = pipeline.bus().ok_or_else(|| anyhow::anyhow!("no bus"))?;
    let result = (|| {
        pipeline.set_state(gst::State::Paused)?;
        let (ok, _, _) = pipeline.state(gst::ClockTime::from_seconds(10));
        ok?;
        // From a quarter of the way in (the intro is often unlike the song).
        let start = if duration_ms > SPAN_MS + 20_000 {
            (duration_ms / 4).min(duration_ms - SPAN_MS)
        } else {
            0
        };
        pipeline.seek(
            1.0,
            gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE,
            gst::SeekType::Set,
            gst::ClockTime::from_mseconds(start),
            gst::SeekType::Set,
            gst::ClockTime::from_mseconds(start + SPAN_MS),
        )?;
        pipeline.set_state(gst::State::Playing)?;
        let mut frames = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            let Some(msg) = bus.timed_pop(gst::ClockTime::from_mseconds(500)) else {
                continue;
            };
            match msg.view() {
                gst::MessageView::Element(e) => {
                    let Some(s) = e.structure() else { continue };
                    if s.name() != "spectrum" {
                        continue;
                    }
                    if let Ok(list) = s.get::<gst::List>("magnitude") {
                        frames.push(list.iter().filter_map(|v| v.get::<f32>().ok()).collect());
                    }
                }
                gst::MessageView::Eos(_) => break,
                gst::MessageView::Error(err) => anyhow::bail!("{}", err.error()),
                _ => {}
            }
        }
        Ok(frames)
    })();
    let _ = pipeline.set_state(gst::State::Null);
    result
}

/// Tempo, energy and brightness from spectra (dB per band, `FPS` a
/// second). `None` for under ten seconds, or silence.
pub fn describe(frames: &[Vec<f32>]) -> Option<Sound> {
    if frames.len() < (FPS * 10.0) as usize {
        return None;
    }
    let power = |db: f32| 10f32.powf(db / 10.0);
    // Loudness per frame (dB) and where its weight sits.
    let mut loud = Vec::with_capacity(frames.len());
    let mut centroid = 0.0f64;
    let mut weight = 0.0f64;
    for f in frames {
        let p: Vec<f32> = f.iter().map(|d| power(*d)).collect();
        let total: f32 = p.iter().sum();
        loud.push(10.0 * total.max(1e-12).log10());
        for (i, v) in p.iter().enumerate() {
            centroid += (i as f64 + 0.5) * *v as f64;
        }
        weight += total as f64;
    }
    let mean_loud = loud.iter().sum::<f32>() / loud.len() as f32;
    if mean_loud < -70.0 || weight <= 0.0 {
        return None;
    }
    let brightness = ((centroid / weight) as f32 / BANDS as f32 / 0.35).clamp(0.0, 1.0);

    // Onsets: how much each band rose since the last frame.
    let mut flux: Vec<f32> = frames
        .windows(2)
        .map(|w| {
            w[1].iter()
                .zip(&w[0])
                .map(|(now, before)| (now - before).max(0.0))
                .sum::<f32>()
        })
        .collect();
    // Only what stands out from the moment's general level.
    let k = 8;
    let smooth: Vec<f32> = (0..flux.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(k), (i + k + 1).min(flux.len()));
            flux[a..b].iter().sum::<f32>() / (b - a) as f32
        })
        .collect();
    for (f, s) in flux.iter_mut().zip(&smooth) {
        *f = (*f - s).max(0.0);
    }
    // How hard it hits: the average rise that stands out.
    let punch = flux.iter().sum::<f32>() / flux.len() as f32;

    // The interval the onsets repeat at, 60–200 BPM, preferring ~115.
    let acf = |lag: usize| -> f32 {
        flux.iter()
            .zip(&flux[lag..])
            .map(|(a, b)| a * b)
            .sum::<f32>()
            / (flux.len() - lag) as f32
    };
    let (lo, hi) = ((60.0 * FPS / 200.0) as usize, (60.0 * FPS / 60.0) as usize);
    let scores: Vec<(usize, f32)> = (lo..=hi)
        .map(|lag| {
            let bpm = 60.0 * FPS / lag as f32;
            let prior = (-((bpm / 115.0).log2().powi(2)) / (2.0 * 0.6f32.powi(2))).exp();
            (lag, acf(lag) * prior)
        })
        .collect();
    let (best, _) = scores.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1))?;
    // Between frames: fit a parabola through the peak and its neighbours.
    let at = |lag: usize| scores.iter().find(|(l, _)| *l == lag).map(|(_, v)| *v);
    let shift = match (at(best - 1), at(best), at(best + 1)) {
        (Some(a), Some(b), Some(c)) if a - 2.0 * b + c != 0.0 => {
            (0.5 * (a - c) / (a - 2.0 * b + c)).clamp(-0.5, 0.5)
        }
        _ => 0.0,
    };
    let tempo = 60.0 * FPS / (best as f32 + shift);

    // Energy: mostly how hard it hits, partly how loud (quiet songs are
    // often mastered loud, so loudness alone misleads). Scaled on a real
    // library: punch runs ~12–50, loudness ~-45 to -15 dB.
    let hits = ((punch - 15.0) / 30.0).clamp(0.0, 1.0);
    let level = ((mean_loud + 35.0) / 20.0).clamp(0.0, 1.0);
    let energy = 0.6 * hits + 0.4 * level;
    Some(Sound {
        tempo: (tempo * 10.0).round() / 10.0,
        energy,
        brightness,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Thirty seconds of a beat at `bpm`: a burst across all bands on each
    /// beat over a quiet floor, `level` dB loud.
    fn beat(bpm: f32, level: f32, high: bool) -> Vec<Vec<f32>> {
        beat_hitting(bpm, level, high, 25.0)
    }

    /// Like `beat`, each beat `hit` dB above the floor.
    fn beat_hitting(bpm: f32, level: f32, high: bool, hit: f32) -> Vec<Vec<f32>> {
        let every = 60.0 * FPS / bpm;
        (0..(30.0 * FPS) as usize)
            .map(|i| {
                let on = (i as f32 % every) < 1.0;
                (0..BANDS)
                    .map(|b| {
                        let tilt = if high {
                            b as f32 / BANDS as f32 * 10.0 - 20.0
                        } else {
                            -(b as f32) / BANDS as f32 * 40.0
                        };
                        if on { level + tilt } else { level - hit + tilt }
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn finds_the_tempo() {
        for bpm in [90.0, 120.0, 140.0] {
            let s = describe(&beat(bpm, -20.0, false)).unwrap();
            assert!((s.tempo - bpm).abs() < bpm * 0.04, "{bpm}: {}", s.tempo);
        }
    }

    #[test]
    fn loud_and_bright_versus_soft_and_dark() {
        let loud = describe(&beat(128.0, -10.0, true)).unwrap();
        let soft = describe(&beat_hitting(128.0, -40.0, false, 6.0)).unwrap();
        assert!(loud.energy > soft.energy + 0.3, "{loud:?} {soft:?}");
        assert!(loud.brightness > soft.brightness + 0.2, "{loud:?} {soft:?}");
        // Too short, or silence: nothing to say.
        assert!(describe(&beat(128.0, -20.0, false)[..100]).is_none());
        assert!(describe(&beat(128.0, -95.0, false)).is_none());
    }
}
