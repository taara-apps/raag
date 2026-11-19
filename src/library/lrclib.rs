//! Lyrics from LRCLIB (lrclib.net), an open lyrics database: synced when
//! there are, else plain. Only used for songs without timed lyrics.

use std::time::Duration;

use serde_json::Value;

use super::lyrics::{Line, parse_lrc};

const API: &str = "https://lrclib.net/api";
const USER_AGENT: &str = concat!("Raag/", env!("CARGO_PKG_VERSION"), " (GNOME music player)");

pub struct Query {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_s: f64,
    /// Slowed / sped-up edits: the original's lyrics can be time-stretched.
    pub stretchable: bool,
}

pub struct Found {
    /// Timed LRC when `synced`, else plain text.
    pub lrc: String,
    pub stretched: bool,
    pub synced: bool,
}

/// `Ok(None)` means LRCLIB has no synced lyrics for it (worth caching);
/// `Err` is a network or server problem (try again another time).
pub fn fetch(q: &Query) -> Result<Option<Found>, String> {
    if q.title.trim().is_empty() {
        return Ok(None);
    }
    // LRCLIB refuses (400) a zero length or an empty artist: leave out what
    // we don't know (streamed songs may not have them).
    let known_length = q.duration_s >= 1.0;
    let artist = !q.artist.trim().is_empty();
    // Plain lyrics of the right song, in case nothing timed turns up.
    let mut plain: Option<String> = None;
    // 1. Exact match on title, artist, album and length.
    if artist {
        let mut req = ureq::get(format!("{API}/get"))
            .query("track_name", &q.title)
            .query("artist_name", &q.artist);
        if known_length {
            req = req.query("duration", (q.duration_s.round() as i64).to_string());
        }
        if let Some(a) = q.album.as_ref().filter(|a| !a.trim().is_empty()) {
            req = req.query("album_name", a);
        }
        if let Some(v) = request(req)? {
            if let Some(lrc) = text(&v, "syncedLyrics") {
                return Ok(Some(Found {
                    lrc,
                    stretched: false,
                    synced: true,
                }));
            }
            plain = text(&v, "plainLyrics");
        }
    }

    // 2. Search, and take the synced result closest in length.
    let mut req = ureq::get(format!("{API}/search")).query("track_name", &q.title);
    if artist {
        req = req.query("artist_name", &q.artist);
    }
    let results = request(req)?
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let synced: Vec<(f64, &str)> = results
        .iter()
        .filter_map(|r| {
            let lrc = r
                .get("syncedLyrics")?
                .as_str()
                .filter(|s| !s.trim().is_empty())?;
            Some((r.get("duration")?.as_f64()?, lrc))
        })
        .collect();
    let closest = synced.iter().min_by(|a, b| {
        (a.0 - q.duration_s)
            .abs()
            .total_cmp(&(b.0 - q.duration_s).abs())
    });
    let timed = match closest {
        // Length unknown: LRCLIB's best match.
        _ if !known_length => synced.first().map(|(_, lrc)| Found {
            lrc: lrc.to_string(),
            stretched: false,
            synced: true,
        }),
        Some((d, lrc)) if (d - q.duration_s).abs() <= 4.0 => Some(Found {
            lrc: lrc.to_string(),
            stretched: false,
            synced: true,
        }),
        // 3. A slowed/sped-up edit is the original, uniformly stretched.
        Some((d, lrc))
            if q.stretchable && *d > 0.0 && (0.6..=1.5).contains(&(q.duration_s / d)) =>
        {
            parse_lrc(lrc).map(|lines| Found {
                lrc: to_lrc(&lines, q.duration_s / d),
                stretched: true,
                synced: true,
            })
        }
        _ => None,
    };
    if timed.is_some() {
        return Ok(timed);
    }
    // 4. Nothing timed: plain lyrics of a version the same length (the
    //    timing is estimated when they're shown).
    let plain = plain.or_else(|| {
        results
            .iter()
            .filter(|r| {
                !known_length
                    || r.get("duration")
                        .and_then(Value::as_f64)
                        .is_some_and(|d| (d - q.duration_s).abs() <= 5.0)
            })
            .find_map(|r| text(r, "plainLyrics"))
    });
    Ok(plain.map(|lrc| Found {
        lrc,
        stretched: false,
        synced: false,
    }))
}

/// A non-empty text field of an LRCLIB result.
fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
}

fn request(
    req: ureq::RequestBuilder<ureq::typestate::WithoutBody>,
) -> Result<Option<Value>, String> {
    let res = req
        .header("User-Agent", USER_AGENT)
        .config()
        .timeout_global(Some(Duration::from_secs(8)))
        .build()
        .call();
    match res {
        Ok(mut r) => {
            let body = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
            serde_json::from_str(&body)
                .map(Some)
                .map_err(|e| e.to_string())
        }
        // 400: a question LRCLIB won't answer; asking again won't help.
        Err(ureq::Error::StatusCode(404 | 400)) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn to_lrc(lines: &[Line], ratio: f64) -> String {
    lines
        .iter()
        .map(|l| {
            let ms = (l.ms as f64 * ratio) as u64;
            format!(
                "[{:02}:{:02}.{:02}]{}",
                ms / 60_000,
                (ms / 1000) % 60,
                (ms % 1000) / 10,
                l.text
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stretch() {
        let lines = parse_lrc("[00:10.00]a\n[01:00.00]b").unwrap();
        let out = to_lrc(&lines, 1.25);
        let again = parse_lrc(&out).unwrap();
        assert_eq!(again[1].ms, 12_500);
        assert_eq!(again[2].ms, 75_000);
    }
}
