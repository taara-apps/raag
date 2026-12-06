//! A made-up music library for store screenshots (`--features devtools`):
//! `RAAG_MAKE_DEMO=<folder> raag` writes invented artists and albums with
//! generated cover art, songs of real length (AAC, holding faint noise) and
//! synced lyrics for a few of them, then exits. Nothing in it is anyone's
//! real music or art.

use std::path::Path;

/// (artist, album, year, genre, songs)
const CATALOGUE: &[(&str, &str, u32, &str, &[&str])] = &[
    (
        "Mira Sol",
        "Golden Hour Letters",
        2025,
        "Pop",
        &[
            "Write Me in Gold",
            "Paper Planes",
            "Sundays With You",
            "Glass Balcony",
            "Postcard From June",
            "Late Train Home",
            "Honey and Static",
            "Golden Hour",
        ],
    ),
    (
        "The Lantern Hours",
        "Paper Moons",
        2024,
        "Indie",
        &[
            "Paper Moons",
            "Small Hours",
            "Lighthouse Keeper",
            "Northern Lines",
            "Tin Roof Rain",
            "Kite Strings",
            "Wildflower Road",
            "The Long Way Round",
            "Lanterns",
        ],
    ),
    (
        "Kavi Rao",
        "Monsoon Diaries",
        2026,
        "Desi Pop",
        &[
            "Barsaat",
            "Chai at Midnight",
            "Monsoon Diaries",
            "Rooftop Stars",
            "Dil Ki Gali",
            "Train to Shimla",
            "Ghar",
        ],
    ),
    (
        "Noor Ensemble",
        "Night Garden",
        2023,
        "Ambient",
        &[
            "Moonflower",
            "Night Garden",
            "Fireflies",
            "Dew",
            "Before Dawn",
            "Quiet Water",
        ],
    ),
    (
        "Velvet Harbor",
        "Slow Tide",
        2025,
        "R&B",
        &[
            "Slow Tide",
            "Blue Velvet Sky",
            "Undertow",
            "Harbor Lights",
            "Sea Glass",
            "Say It Softly",
            "Saltwater",
            "Anchor",
        ],
    ),
    (
        "Juniper Lane",
        "Small Town Radio",
        2024,
        "Folk",
        &[
            "Small Town Radio",
            "Porch Light",
            "Juniper",
            "Dusty Boots",
            "County Fair",
            "Old Pine",
            "Homeward",
        ],
    ),
    (
        "Arjun Vale",
        "Neon Bazaar",
        2026,
        "Electronic",
        &[
            "Neon Bazaar",
            "Rickshaw Racer",
            "Signal Fire",
            "Midnight Market",
            "Chrome Lotus",
            "Afterglow",
            "City of Lights",
            "Tuk Tuk Disco",
        ],
    ),
    (
        "Emberwood",
        "Fireside Sessions",
        2022,
        "Acoustic",
        &[
            "Fireside",
            "Woodsmoke",
            "Cabin Song",
            "Embers",
            "Winter Coat",
            "Kindling",
        ],
    ),
    (
        "Sitara Collective",
        "Rooftop Ragas",
        2025,
        "Fusion",
        &[
            "Raag of the Rooftops",
            "Sitara",
            "Evening Bhairavi",
            "Kites Over Jaipur",
            "Tabla Rain",
            "Saffron Sky",
            "Nightingale",
        ],
    ),
    (
        "Lumen Drift",
        "Satellites",
        2026,
        "Electronic",
        &[
            "Satellites",
            "Orbit",
            "Low Earth",
            "Starlink Lullaby",
            "Gravity Well",
            "Re-entry",
            "Halo",
            "Afterimage",
        ],
    ),
    (
        "Pind Da Chann",
        "Sarson Di Raat",
        2025,
        "Punjabi Folk",
        &[
            "Sarson Da Khet",
            "Chann Te Chunni",
            "Pind Di Raat",
            "Tur Chalan Gey",
            "Charkha",
            "Vaisakhi Da Din",
        ],
    ),
    (
        "The Wassail Fellows",
        "Hearth and Hollow",
        2023,
        "Folk",
        &[
            "The Miller's Daughter of Thorne",
            "Hey Nonny, Hey",
            "Wassail",
            "The Ploughman's Farewell",
            "A Maid in the Meadow",
        ],
    ),
    (
        "Sham-e-Ghazal Ensemble",
        "Purani Mehfil",
        1964,
        "Ghazal",
        &[
            "Raat Ka Safar",
            "Tum Jo Mile",
            "Purani Mehfil",
            "Chaand Aaya",
        ],
    ),
];

/// Synced lyrics for a few songs: (artist, title, [(seconds, line)]).
/// (artist, title, [(seconds, line)])
type Lyrics = (&'static str, &'static str, &'static [(f32, &'static str)]);

const LYRICS: &[Lyrics] = &[
    (
        "Mira Sol",
        "Write Me in Gold",
        &[
            (6.0, "The city hums a quiet tune"),
            (11.5, "Your window glowing like the moon"),
            (17.0, "I keep the letters that you sent"),
            (22.5, "In every line, the way you meant"),
            (28.5, "So write me in gold"),
            (32.0, "Write me in gold"),
            (36.0, "When the evening light gets old"),
            (41.5, "Write me in gold"),
            (47.0, "The streetlamps blink, the trains run late"),
            (52.5, "I find your name on every gate"),
            (58.0, "And if the summer slips away"),
            (63.5, "I'll read you back another day"),
        ],
    ),
    (
        "Kavi Rao",
        "Barsaat",
        &[
            (5.0, "Baadal aaye, khidki khuli"),
            (10.0, "Raat bhi aaj thodi ruki"),
            (15.5, "Chai ki khushboo, geeli gali"),
            (21.0, "Tere bina yeh shaam adhuri"),
            (27.0, "Barsaat, barsaat"),
            (31.0, "Le aayi teri baat"),
            (36.0, "Barsaat, barsaat"),
            (40.0, "Bheegi saari raat"),
        ],
    ),
    (
        "The Lantern Hours",
        "Paper Moons",
        &[
            (6.0, "We cut our moons from paper, taped them to the sky"),
            (
                12.0,
                "Said we'd keep them shining till the morning rolled by",
            ),
            (
                18.0,
                "Now the glue has lost its patience and the corners curl",
            ),
            (
                24.0,
                "But I still look up at midnight like it's yours, my world",
            ),
            (30.0, "Paper moons, paper moons"),
            (35.0, "Fold me into June"),
            (41.0, "Paper moons, paper moons"),
            (46.0, "Hum me one more tune"),
        ],
    ),
    (
        "Pind Da Chann",
        "Sarson Da Khet",
        &[
            (6.0, "ਸਰ੍ਹੋਂ ਦੇ ਖੇਤ ਵਿੱਚ ਸੂਰਜ ਡੁੱਬਦਾ"),
            (11.0, "ਪੀਲੀ ਪੀਲੀ ਧੁੱਪ ਤੇਰੀ ਯਾਦ ਲਿਆਂਦੀ"),
            (17.0, "ਚੰਨ ਵੇ, ਚੰਨ ਵੇ, ਮੁੜ ਆ ਪਿੰਡ ਨੂੰ"),
            (23.0, "ਤੇਰੇ ਬਿਨਾਂ ਸੁੰਨਾ ਸਾਰਾ ਵਿਹੜਾ"),
            (29.0, "ਸਰ੍ਹੋਂ ਦੇ ਖੇਤ, ਸਰ੍ਹੋਂ ਦੇ ਖੇਤ"),
            (34.0, "ਹਵਾ ਵਿੱਚ ਤੇਰਾ ਨਾਂ ਲਿਖਿਆ"),
            (40.0, "ਮੁੜ ਆ ਵੇ, ਮੁੜ ਆ"),
        ],
    ),
    (
        "Kavi Rao",
        "Chai at Midnight",
        &[
            (5.0, "आधी रात को चाय की प्याली"),
            (10.0, "खिड़की पे बैठा चाँद सवाली"),
            (16.0, "तेरी बातें, तेरी हँसी"),
            (21.0, "सब कुछ है पर तू नहीं"),
            (27.0, "चाय ठंडी हो गई, याद गरम है"),
            (33.0, "यह रात भी तुझसे कुछ कम है"),
            (39.0, "लौट आ, लौट आ"),
        ],
    ),
    (
        "Sham-e-Ghazal Ensemble",
        "Raat Ka Safar",
        &[
            (8.0, "रात का सफ़र है, तन्हा हूँ मैं"),
            (15.0, "चाँदनी बिछी है राहों पर"),
            (22.0, "कोई तो पुकारे नाम मेरा"),
            (29.0, "दिल की महफ़िल सजी है आज"),
            (36.0, "आहिस्ता चल ऐ वक़्त ज़रा"),
            (43.0, "ये रात फिर न आएगी"),
        ],
    ),
    (
        "The Wassail Fellows",
        "The Miller's Daughter of Thorne",
        &[
            (
                7.0,
                "Come hither, gentle neighbours all, and hearken to my tale",
            ),
            (
                14.0,
                "Of a miller's daughter fair of Thorne, as fair as flower in vale",
            ),
            (
                21.0,
                "She wore a gown of linen grey, with ribbons blue as sky",
            ),
            (
                28.0,
                "And many a lad from Mellor Hill did sigh as she passed by",
            ),
            (35.0, "Hey nonny, nonny, hey"),
            (41.0, "The mill wheel turns by break of day"),
            (48.0, "Hey nonny, nonny, ho"),
            (54.0, "Where the quiet waters flow"),
        ],
    ),
];

/// `RAAG_MAKE_DEMO=<folder>`: write the demo library there, then exit.
pub fn maybe_make_demo() {
    let Some(dir) = std::env::var_os("RAAG_MAKE_DEMO") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    if let Err(e) = gst::init() {
        eprintln!("raag: GStreamer: {e}");
        std::process::exit(1);
    }
    let mut n = 0;
    for (a, &(artist, album, year, genre, songs)) in CATALOGUE.iter().enumerate() {
        let folder = dir.join(artist).join(album);
        if let Err(e) = std::fs::create_dir_all(&folder) {
            eprintln!("raag: can't make {}: {e}", folder.display());
            std::process::exit(1);
        }
        cover(a as u32).save(folder.join("cover.jpg")).ok();
        for (i, title) in songs.iter().enumerate() {
            let seed = (a * 31 + i * 7) as u32;
            let secs = 150 + (seed * 37) % 110;
            let path = folder.join(format!("{:02} {title}.m4a", i + 1));
            if let Err(e) = song(&path, title, artist, album, i as u32 + 1, year, genre, secs) {
                eprintln!("raag: can't make {}: {e}", path.display());
            }
            if let Some((_, _, lines)) =
                LYRICS.iter().find(|(ar, t, _)| *ar == artist && t == title)
            {
                let lrc: String = lines
                    .iter()
                    .map(|(s, l)| format!("[{:02}:{:05.2}]{l}\n", (*s as u32) / 60, s % 60.0))
                    .collect();
                std::fs::write(path.with_extension("lrc"), lrc).ok();
            }
            n += 1;
        }
    }
    eprintln!("raag: demo library of {n} songs in {}", dir.display());
    std::process::exit(0);
}

/// A song of `secs` seconds: AAC at 128 kbps in an .m4a file, like a
/// download, holding very faint noise (silence would encode to almost
/// nothing and look odd), tagged.
#[allow(clippy::too_many_arguments)]
fn song(
    path: &Path,
    title: &str,
    artist: &str,
    album: &str,
    track: u32,
    year: u32,
    genre: &str,
    secs: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    use gst::prelude::*;
    use lofty::config::WriteOptions;
    use lofty::prelude::*;
    use lofty::tag::{Tag, TagType};
    let buffers = secs * 44_100 / 1024 + 1;
    let pipeline = gst::parse::launch(&format!(
        "audiotestsrc wave=pink-noise volume=0.003 num-buffers={buffers} samplesperbuffer=1024 \
         ! audio/x-raw,rate=44100,channels=2 ! audioconvert \
         ! fdkaacenc bitrate=128000 ! mp4mux ! filesink location=\"{}\"",
        path.display()
    ))?;
    pipeline.set_state(gst::State::Playing)?;
    let bus = pipeline.bus().ok_or("no bus")?;
    for msg in bus.iter_timed(gst::ClockTime::NONE) {
        match msg.view() {
            gst::MessageView::Eos(..) => break,
            gst::MessageView::Error(e) => {
                pipeline.set_state(gst::State::Null)?;
                return Err(e.error().to_string().into());
            }
            _ => {}
        }
    }
    pipeline.set_state(gst::State::Null)?;
    let mut tag = Tag::new(TagType::Mp4Ilst);
    tag.set_title(title.to_string());
    tag.set_artist(artist.to_string());
    tag.set_album(album.to_string());
    tag.set_track(track);
    tag.insert_text(ItemKey::RecordingDate, year.to_string());
    tag.insert_text(ItemKey::Genre, genre.to_string());
    tag.save_to_path(path, WriteOptions::default())?;
    // Dated a while ago, so it isn't taken for a download in progress.
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
    std::fs::File::options()
        .write(true)
        .open(path)?
        .set_modified(then)?;
    Ok(())
}

/// Abstract cover art, one of a few kinds, in a palette of its own.
fn cover(seed: u32) -> image::RgbImage {
    const S: u32 = 600;
    let hue = (seed * 67 % 360) as f32;
    let a = hsv(hue, 0.55, 0.95);
    let b = hsv((hue + 40.0) % 360.0, 0.75, 0.45);
    let c = hsv((hue + 180.0) % 360.0, 0.35, 0.98);
    let mix = |p: [f32; 3], q: [f32; 3], t: f32| {
        let t = t.clamp(0.0, 1.0);
        [
            p[0] + (q[0] - p[0]) * t,
            p[1] + (q[1] - p[1]) * t,
            p[2] + (q[2] - p[2]) * t,
        ]
    };
    image::RgbImage::from_fn(S, S, |x, y| {
        let (fx, fy) = (x as f32 / S as f32, y as f32 / S as f32);
        let mut px = mix(a, b, (fx + fy) / 2.0);
        match seed % 5 {
            // A sun low over bands.
            0 => {
                let d = ((fx - 0.5).powi(2) + (fy - 0.55).powi(2)).sqrt();
                if d < 0.22 && fy < 0.62 {
                    px = mix(c, a, d / 0.22 * 0.4);
                }
                if fy > 0.62 {
                    let band = (((fy - 0.62) * 40.0) as u32).is_multiple_of(2);
                    px = mix(b, if band { a } else { b }, 0.6);
                }
            }
            // Rings.
            1 => {
                let d = ((fx - 0.5).powi(2) + (fy - 0.5).powi(2)).sqrt();
                if ((d * 22.0) as u32).is_multiple_of(2) && d < 0.42 {
                    px = mix(px, c, 0.55);
                }
            }
            // Diagonal stripes.
            2 => {
                if (((fx + fy) * 9.0) as u32).is_multiple_of(2) {
                    px = mix(px, c, 0.35);
                }
            }
            // Dots.
            3 => {
                let (gx, gy) = ((fx * 8.0).fract() - 0.5, (fy * 8.0).fract() - 0.5);
                if (gx * gx + gy * gy).sqrt() < 0.18 + 0.12 * fy {
                    px = mix(px, c, 0.7);
                }
            }
            // Waves.
            _ => {
                let w = (fx * 12.0 + (fy * 6.0).sin() * 2.0).sin();
                if w > 0.6 {
                    px = mix(px, c, 0.5);
                }
            }
        }
        image::Rgb([
            (px[0] * 255.0) as u8,
            (px[1] * 255.0) as u8,
            (px[2] * 255.0) as u8,
        ])
    })
}

fn hsv(h: f32, s: f32, v: f32) -> [f32; 3] {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r + m, g + m, b + m]
}
