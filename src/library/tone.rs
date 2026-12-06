//! The detailed way of hearing a song (Preferences → Library → Listening
//! Detail): GStreamer decodes all of it at low quality and the `bliss-audio`
//! crate turns the samples into 23 numbers as they arrive: tempo, how noisy
//! and how bright it is, how loud, and which notes it leans on. Songs whose
//! numbers are close sound alike. The quick way is `library::sound`.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bliss_audio::{AnalysisIndex, Analyzer};
use gst::prelude::*;

/// How many numbers describe a song's tone.
pub const FEATURES: usize = 23;

/// A song as bliss hears it: each number from -1 to 1, in bliss's order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tone {
    pub features: [f32; FEATURES],
}

const TEMPO: usize = AnalysisIndex::Tempo as usize;
const ZCR: usize = AnalysisIndex::Zcr as usize;
const BRIGHTNESS: usize = AnalysisIndex::MeanSpectralCentroid as usize;
const LOUDNESS: usize = AnalysisIndex::MeanLoudness as usize;

/// Below all three, a song counts as calm.
const CALM_LOUDNESS: f32 = 0.7;
const CALM_BRIGHTNESS: f32 = -0.7;
const CALM_ZCR: f32 = -0.85;

impl Tone {
    /// How differently two songs sound: bliss's own weighting, which
    /// listens less to tempo and shares one voice among the thirteen
    /// note measures. (Worked out here so a radio over a big library
    /// doesn't allocate for every song.)
    pub fn distance(&self, other: &Tone) -> f32 {
        self.features
            .iter()
            .zip(&other.features)
            .enumerate()
            .map(|(i, (a, b))| {
                let weight = match i {
                    TEMPO => 0.25,
                    1..=9 => 1.0,
                    _ => 3.0 / 13.0,
                };
                weight * (a - b) * (a - b)
            })
            .sum::<f32>()
            .sqrt()
    }

    /// Soft, and neither bright nor busy. (Tempo isn't considered.)
    pub fn is_calm(&self) -> bool {
        self.features[LOUDNESS] < CALM_LOUDNESS
            && self.features[BRIGHTNESS] < CALM_BRIGHTNESS
            && self.features[ZCR] < CALM_ZCR
    }
}

/// The rate bliss expects.
const RATE: usize = 22_050;
/// No more than this much of a song is heard (an hour-long mix has said
/// what it has to say by then).
const MOST: usize = 10 * 60 * RATE;

/// Hear `path`. `None` when it can't be decoded or is too short to tell.
pub fn analyze(path: &Path) -> Option<Tone> {
    hear(path).ok()
}

fn hear(path: &Path) -> anyhow::Result<Tone> {
    let uri = gst::glib::filename_to_uri(path, None)?;
    let desc = format!(
        "uridecodebin uri=\"{uri}\" ! audioconvert ! audioresample ! \
         audio/x-raw,format=F32LE,channels=1,rate={RATE} ! \
         fakesink name=out sync=false"
    );
    let pipeline = gst::parse::launch(&desc)?
        .downcast::<gst::Pipeline>()
        .map_err(|_| anyhow::anyhow!("not a pipeline"))?;
    let bus = pipeline.bus().ok_or_else(|| anyhow::anyhow!("no bus"))?;
    let analyzer = Arc::new(Mutex::new(Some(Analyzer::new()?)));
    let heard = Arc::new(AtomicUsize::new(0));
    let pad = pipeline
        .by_name("out")
        .and_then(|sink| sink.static_pad("sink"))
        .ok_or_else(|| anyhow::anyhow!("no sink"))?;
    {
        let (analyzer, heard) = (analyzer.clone(), heard.clone());
        pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            if heard.load(Ordering::Relaxed) < MOST
                && let Some(map) = info.buffer().and_then(|b| b.map_readable().ok())
                && let Ok(mut analyzer) = analyzer.lock()
                && let Some(a) = analyzer.as_mut()
            {
                let samples: Vec<f32> = map
                    .as_slice()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b))
                    .collect();
                heard.fetch_add(samples.len(), Ordering::Relaxed);
                if a.push(&samples).is_err() {
                    analyzer.take();
                }
            }
            gst::PadProbeReturn::Ok
        });
    }
    let result = (|| {
        pipeline.set_state(gst::State::Playing)?;
        let deadline = Instant::now() + Duration::from_secs(120);
        while heard.load(Ordering::Relaxed) < MOST {
            anyhow::ensure!(Instant::now() < deadline, "took too long");
            let Some(msg) = bus.timed_pop(gst::ClockTime::from_mseconds(200)) else {
                continue;
            };
            match msg.view() {
                gst::MessageView::Eos(_) => break,
                gst::MessageView::Error(err) => anyhow::bail!("{}", err.error()),
                _ => {}
            }
        }
        Ok(())
    })();
    let _ = pipeline.set_state(gst::State::Null);
    result?;
    let analyzer = analyzer
        .lock()
        .ok()
        .and_then(|mut a| a.take())
        .ok_or_else(|| anyhow::anyhow!("analysis failed"))?;
    let analysis = analyzer.finish()?;
    let features: [f32; FEATURES] = analysis
        .as_vec()
        .try_into()
        .map_err(|_| anyhow::anyhow!("not the features expected"))?;
    // Silence and the like can leave gaps.
    anyhow::ensure!(
        features.iter().all(|f| f.is_finite()),
        "nothing to tell from it"
    );
    Ok(Tone { features })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Five seconds of mono 16-bit WAV.
    fn wav(name: &str, sample: impl FnMut(usize) -> f32) -> std::path::PathBuf {
        let data: Vec<u8> = (0..5 * RATE)
            .map(sample)
            .flat_map(|v| ((v * 12_000.0) as i16).to_le_bytes())
            .collect();
        let mut file = b"RIFF".to_vec();
        file.extend((36 + data.len() as u32).to_le_bytes());
        file.extend(b"WAVEfmt ");
        for v in [
            16u32,
            0x0001_0001,
            RATE as u32,
            2 * RATE as u32,
            0x0010_0002,
        ] {
            file.extend(v.to_le_bytes());
        }
        file.extend(b"data");
        file.extend((data.len() as u32).to_le_bytes());
        file.extend(data);
        let path =
            std::env::temp_dir().join(format!("raag-tone-{}-{name}.wav", std::process::id()));
        std::fs::write(&path, file).unwrap();
        path
    }

    /// Our own distance is bliss's default one.
    #[test]
    fn distance_matches_bliss() {
        use bliss_audio::{Analysis, FeaturesVersion};
        let make = |seed| {
            let mut rng = fastrand::Rng::with_seed(seed);
            let mut features = [0.0; FEATURES];
            features.fill_with(|| rng.f32() * 2.0 - 1.0);
            Tone { features }
        };
        let (a, b) = (make(1), make(2));
        let theirs =
            |t: Tone| Analysis::new(t.features.to_vec(), FeaturesVersion::Version2).unwrap();
        let want = theirs(a).distance(&theirs(b));
        assert!(
            (a.distance(&b) - want).abs() < 1e-4,
            "{} {want}",
            a.distance(&b)
        );
    }

    #[test]
    fn hears_a_hum_apart_from_a_hiss() {
        gst::init().unwrap();
        let hum = wav("hum", |i| {
            (i as f32 * 220.0 * std::f32::consts::TAU / RATE as f32).sin()
        });
        let mut rng = fastrand::Rng::with_seed(1);
        let hiss = wav("hiss", move |_| rng.f32() * 2.0 - 1.0);
        let (a, b) = (analyze(&hum), analyze(&hiss));
        let _ = (std::fs::remove_file(hum), std::fs::remove_file(hiss));
        let (a, b) = (a.unwrap(), b.unwrap());
        assert!(
            b.features[BRIGHTNESS] > a.features[BRIGHTNESS] + 0.2,
            "{a:?} {b:?}"
        );
        assert!(b.features[ZCR] > a.features[ZCR], "{a:?} {b:?}");
        assert!(a.distance(&b) > a.distance(&a));
        assert!(analyze(Path::new("/nowhere.flac")).is_none());
    }
}
