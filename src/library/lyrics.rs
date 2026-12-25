//! Lyrics, best source first: a `.lrc` file next to the song, synced
//! lyrics found online (LRCLIB or an add-on), timed lyrics in the
//! tags, and finally plain lyrics (found online, else from the tags) with
//! estimated timing.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::Track;
use super::shape::Shape;

#[derive(Debug, Clone)]
pub struct Line {
    pub ms: u64,
    /// Empty text marks an instrumental break.
    pub text: String,
}

pub enum Source {
    Synced(PathBuf),
    /// Timed lyrics found online; `from` is "LRCLIB" or an add-on's name.
    Online {
        stretched: bool,
        from: String,
    },
    /// Plain lyrics with estimated timing: found online (`Some(from)`) or
    /// from the file's tags (`None`).
    Estimated {
        from: Option<String>,
    },
}

/// Lyrics looked up online: timed LRC or plain text.
pub struct Online<'a> {
    pub text: &'a str,
    pub stretched: bool,
    pub source: &'a str,
}

pub struct Lyrics {
    pub lines: Vec<Line>,
    pub source: Source,
}

impl Lyrics {
    /// `online`: lyrics looked up for this song, if any.
    pub fn load(t: &Track, online: Option<Online>) -> Option<Lyrics> {
        let lrc = t.path.with_extension("lrc");
        if let Some(lines) = std::fs::read_to_string(&lrc)
            .ok()
            .and_then(|s| parse_lrc(&s))
        {
            return Some(Lyrics {
                lines,
                source: Source::Synced(lrc),
            });
        }
        if let Some(o) = &online
            && let Some(lines) = parse_lrc(o.text)
        {
            return Some(Lyrics {
                lines,
                source: Source::Online {
                    stretched: o.stretched,
                    from: o.source.to_string(),
                },
            });
        }
        if let Some(lines) = t.lyrics.as_deref().and_then(parse_lrc) {
            return Some(Lyrics {
                lines,
                source: Source::Synced(t.path.clone()),
            });
        }
        // Nothing timed: plain lyrics, found online first, else the tags'.
        if let Some(o) = online.filter(|o| !o.text.trim().is_empty()) {
            return Some(Lyrics {
                lines: estimate(o.text, t.duration_ms),
                source: Source::Estimated {
                    from: Some(o.source.to_string()),
                },
            });
        }
        let text = t.lyrics.as_ref()?;
        Some(Lyrics {
            lines: estimate(text, t.duration_ms),
            source: Source::Estimated { from: None },
        })
    }

    pub fn is_synced(&self) -> bool {
        !matches!(self.source, Source::Estimated { .. })
    }

    pub fn source_label(&self, t: &Track) -> String {
        match &self.source {
            Source::Synced(p) if p == &t.path => "Synced lyrics · from the file's tags".into(),
            Source::Synced(p) => format!("Synced lyrics · {}", file_name(p)),
            Source::Online {
                stretched: false,
                from,
            } => format!("Synced lyrics · {from}"),
            Source::Online {
                stretched: true,
                from,
            } => format!("Synced lyrics · {from}, stretched to fit this version"),
            Source::Estimated { from: Some(from) } => {
                format!("Lyrics from {from} · timing is estimated")
            }
            Source::Estimated { from: None } => {
                "Lyrics from the file's tags · timing is estimated".into()
            }
        }
    }
}

pub fn lrc_name(t: &Track) -> String {
    file_name(&t.path.with_extension("lrc"))
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string()
}

/// `[mm:ss.xx] text`, possibly several stamps per line. Some files time each
/// word as well (`<mm:ss.xx>word`); those times are left out of the text.
pub fn parse_lrc(s: &str) -> Option<Vec<Line>> {
    let mut lines = Vec::new();
    for raw in s.lines() {
        let mut rest = raw.trim();
        let mut stamps = Vec::new();
        while let Some(r) = rest.strip_prefix('[') {
            let Some(end) = r.find(']') else { break };
            if let Some(ms) = parse_stamp(&r[..end]) {
                stamps.push(ms);
            }
            rest = r[end + 1..].trim_start();
        }
        if stamps.is_empty() {
            continue;
        }
        let text = without_word_times(rest);
        for ms in stamps {
            lines.push(Line {
                ms,
                text: text.to_string(),
            });
        }
    }
    if lines.len() < 2 {
        return None;
    }
    lines.sort_by_key(|l| l.ms);
    if lines[0].ms > 3000 {
        lines.insert(
            0,
            Line {
                ms: 0,
                text: String::new(),
            },
        );
    }
    Some(lines)
}

/// `text` without the times some files put before each word, in either kind
/// of bracket. Anything else in brackets is part of the song.
fn without_word_times(text: &str) -> Cow<'_, str> {
    let mut out = String::new();
    // Copied up to here; `at` is where the next bracket is looked for.
    let (mut done, mut at) = (0, 0);
    while let Some(open) = text[at..].find(['<', '[']).map(|i| at + i) {
        let close = if text[open..].starts_with('<') {
            '>'
        } else {
            ']'
        };
        at = open + 1;
        // No time is longer than this, so a stray bracket costs nothing.
        let end = text.as_bytes()[at..]
            .iter()
            .take(16)
            .position(|b| *b == close as u8);
        if let Some(end) = end.map(|i| at + i)
            && parse_stamp(&text[at..end]).is_some()
        {
            out.push_str(&text[done..open]);
            (done, at) = (end + 1, end + 1);
        }
    }
    if done == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[done..]);
    // The times had spaces around them.
    Cow::Owned(out.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// "mm:ss.xx" in milliseconds.
fn parse_stamp(s: &str) -> Option<u64> {
    let (m, rest) = s.split_once(':')?;
    let m: u32 = m.trim().parse().ok()?;
    let secs: f64 = rest.trim().parse().ok()?;
    if !secs.is_finite() || secs.is_sign_negative() {
        return None;
    }
    Some((u64::from(m) * 60_000).saturating_add((secs * 1000.0) as u64))
}

/// Best guess without timestamps: lines get time in proportion to their
/// length (long lines take longer to sing), blank lines a short breath,
/// leaving room for an intro and outro.
fn estimate(text: &str, dur_ms: u64) -> Vec<Line> {
    let mut raw: Vec<&str> = Vec::new();
    for l in text.lines().map(str::trim) {
        // Collapse runs of blank lines into one break.
        if l.is_empty() && raw.last().is_none_or(|p| p.is_empty()) {
            continue;
        }
        raw.push(l);
    }
    let dur = dur_ms.max(30_000) as f64;
    let start = (dur * 0.06).min(12_000.0);
    let end = (dur - 12_000.0).max(start + 1.0);
    let weight = |l: &str| {
        if l.is_empty() {
            6.0
        } else {
            l.chars().count().max(8) as f64
        }
    };
    let total: f64 = raw.iter().map(|l| weight(l)).sum::<f64>().max(1.0);
    let mut lines = vec![Line {
        ms: 0,
        text: String::new(),
    }];
    let mut at = start;
    for l in raw {
        lines.push(Line {
            ms: at as u64,
            text: l.to_string(),
        });
        at += (end - start) * weight(l) / total;
    }
    lines
}

/// A break between two lines shorter than this isn't shown (ms).
const SHORT_BREAK: u64 = 6_000;

/// `lines` with guessed times (from `estimate`), placed where the song is
/// heard to be sung instead, with the long breaks in between. `None` when
/// that can't be told.
pub fn place(lines: &[Line], shape: &Shape) -> Option<Vec<Line>> {
    let sung: Vec<&str> = lines
        .iter()
        .map(|l| l.text.as_str())
        .filter(|l| !l.is_empty())
        .collect();
    let chars: Vec<usize> = sung.iter().map(|l| l.chars().count()).collect();
    let spans = shape.lay_out(&chars)?;
    let mut out = Vec::with_capacity(lines.len());
    let mut until = 0;
    for (text, span) in sung.into_iter().zip(spans) {
        if span.start >= until + SHORT_BREAK || (out.is_empty() && span.start > 3_000) {
            out.push(Line {
                ms: until,
                text: String::new(),
            });
        }
        out.push(Line {
            ms: span.start,
            text: text.to_string(),
        });
        until = span.end;
    }
    Some(out)
}

/// Where the chorus begins, each time: the lines that come back most, as a
/// block of two to four. Empty when nothing is sung twice.
pub fn chorus(lines: &[Line]) -> Vec<u64> {
    let sung: Vec<(u64, String)> = lines
        .iter()
        .map(|l| (l.ms, crate::smart::names::key(&l.text)))
        .filter(|(_, text)| !text.is_empty())
        .collect();
    let mut best: Vec<u64> = vec![];
    let mut most = 0;
    for size in [4, 3, 2] {
        if sung.len() < size * 2 {
            continue;
        }
        let mut seen: HashMap<Vec<&str>, Vec<usize>> = HashMap::new();
        for (i, block) in sung.windows(size).enumerate() {
            let words: Vec<&str> = block.iter().map(|(_, t)| t.as_str()).collect();
            let at = seen.entry(words).or_default();
            // Not counting it twice where it overlaps itself.
            if at.last().is_none_or(|last| last + size <= i) {
                at.push(i);
            }
        }
        // The same block sung again straight away is one chorus, not two.
        let apart = |at: &[usize]| -> Vec<usize> {
            let mut out: Vec<usize> = vec![];
            let mut last = None;
            for i in at {
                if last.is_none_or(|l: usize| l + size < *i) {
                    out.push(*i);
                }
                last = Some(*i);
            }
            out
        };
        for at in seen.values() {
            let at = apart(at);
            let worth = at.len() * (size + 1);
            let earlier = at
                .first()
                .zip(best.first())
                .is_some_and(|(i, b)| sung[*i].0 < *b);
            if at.len() >= 2 && (worth > most || (worth == most && earlier)) {
                most = worth;
                best = at.iter().map(|i| sung[*i].0).collect();
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc() {
        let l = parse_lrc("[00:12.50]Hello\n[01:02.00][01:30.00]Chorus\n").unwrap();
        assert_eq!(l[0].text, "");
        assert_eq!(l[1].ms, 12_500);
        assert_eq!(l[2].ms, 62_000);
        assert_eq!(l.len(), 4);
        assert!(parse_lrc("just words\nmore words").is_none());
    }

    #[test]
    fn word_times_arent_words() {
        let text = |s: &str| {
            let two = format!("{s}\n[00:59.00]End");
            parse_lrc(&two).unwrap().remove(1).text
        };
        for (written, sung) in [
            ("[00:10.00]<00:10.00>Hello <00:10.50>world", "Hello world"),
            (
                "[00:10.00] <00:10.00> Hello <00:10.50> world <00:11.00>",
                "Hello world",
            ),
            ("[00:10.00]Hello [00:10.50]world", "Hello world"),
            ("[00:10.00]<00:10.00>Hel<00:10.20>lo", "Hello"),
            ("[00:10.00]<00:10.00>ਸਾਡੇ <00:10.50>ਤਾਂ", "ਸਾਡੇ ਤਾਂ"),
            // These are lyrics.
            ("[00:10.00]I <3 you", "I <3 you"),
            ("[00:10.00]a < b > c", "a < b > c"),
            ("[00:10.00]meet me <at 10:30>", "meet me <at 10:30>"),
            ("[00:10.00]Ooh [x2]", "Ooh [x2]"),
            ("[00:10.00]Two  spaces", "Two  spaces"),
        ] {
            assert_eq!(text(written), sung, "{written}");
        }
    }

    #[test]
    fn times_that_make_no_sense_are_left_alone() {
        for bad in [
            "9999999999999999999:00",
            "00:nan",
            "00:inf",
            "-1:00",
            "00:-5",
            "00:",
        ] {
            assert_eq!(parse_stamp(bad), None, "{bad}");
        }
        assert_eq!(parse_stamp("75:03.5"), Some(4_503_500));
    }

    /// Stress: whatever is in the file, reading it ends well.
    #[test]
    fn any_file_at_all_can_be_read() {
        let mut rng = fastrand::Rng::with_seed(3);
        let bits = [
            "[",
            "]",
            "<",
            ">",
            ":",
            ".",
            "00:10.00",
            "[00:12.50]",
            "<00:13.00>",
            "\n",
            " ",
            "9",
            "-",
            "nan",
            "ਸਾਡੇ",
            "é",
            "\u{feff}",
            "word",
            "[ti:",
            "999999999999999999",
        ];
        for _ in 0..50_000 {
            let n = rng.usize(0..40);
            let file: String = (0..n).map(|_| bits[rng.usize(..bits.len())]).collect();
            for l in parse_lrc(&file).unwrap_or_default().windows(2) {
                assert!(l[0].ms <= l[1].ms, "{file:?}");
            }
        }
        // One endless line, and very many short ones.
        let long = format!("[00:01.00]{}\n[00:02.00]b", "<00:01.00>a ".repeat(200_000));
        assert_eq!(parse_lrc(&long).unwrap().len(), 2);
        let many: String = (0..100_000).map(|i| format!("[{i}:00]line\n")).collect();
        assert_eq!(parse_lrc(&many).unwrap().len(), 100_000);
    }

    fn timed(words: &str) -> Vec<Line> {
        let line = |(i, w): (usize, &str)| Line {
            ms: i as u64 * 1000,
            text: if w == "-" { "" } else { w }.to_string(),
        };
        words.split(' ').enumerate().map(line).collect()
    }

    #[test]
    fn the_chorus_is_what_comes_back() {
        // Verse, chorus (b c d), verse, chorus, bridge, chorus.
        let l = timed("a1 a2 b c d - v1 v2 b c d x y B, c d");
        assert_eq!(chorus(&l), [2_000, 8_000, 13_000]);
        // Sung twice in a row is one chorus.
        let l = timed("a1 b c b c v1 v2 b c b c v3");
        assert_eq!(chorus(&l), [1_000, 7_000]);
        assert!(chorus(&timed("a b c d e f g h")).is_empty());
        assert!(chorus(&[]).is_empty());
    }

    #[test]
    fn placed_lines_keep_their_words_and_show_long_breaks() {
        let voice = |i: usize| (100..200).contains(&i) || (500..600).contains(&i);
        let bytes: Vec<u8> = std::iter::repeat_n(200, 800)
            .chain((0..800).map(|i| if voice(i) { 230 } else { 10 }))
            .collect();
        let shape = Shape::from_bytes(&bytes).unwrap();
        let words = "one line here\nand another one\n\nthen a third line\nand a fourth";
        let placed = place(&estimate(words, 80_000), &shape).unwrap();
        let text: Vec<&str> = placed.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            text,
            [
                "",
                "one line here",
                "and another one",
                "",
                "then a third line",
                "and a fourth"
            ]
        );
        assert!(placed.windows(2).all(|w| w[0].ms <= w[1].ms), "{placed:?}");
        assert!(placed[4].ms.abs_diff(50_000) <= 1_500, "{placed:?}");
    }

    #[test]
    fn timed_beats_plain_and_online_plain_beats_the_tags() {
        let mut t = Track::online("abcdefghijk", "Song", vec!["A".into()], None, 120_000);
        t.path = PathBuf::from("/nonexistent/Song.m4a");
        let online = |text| {
            Some(Online {
                text,
                stretched: false,
                source: "Radio",
            })
        };
        let label = |l: Option<Lyrics>, t: &Track| l.map(|l| l.source_label(t));

        // Online timed lyrics beat timed lyrics in the tags.
        t.lyrics = Some("[00:01.00]from the\n[00:03.00]tags".into());
        assert_eq!(
            label(
                Lyrics::load(&t, online("[00:02.00]found\n[00:04.00]online")),
                &t
            )
            .unwrap(),
            "Synced lyrics · Radio"
        );
        // Timed lyrics in the tags beat plain lyrics found online.
        assert_eq!(
            label(Lyrics::load(&t, online("plain online")), &t).unwrap(),
            "Synced lyrics · from the file's tags"
        );
        // Plain online lyrics beat plain lyrics in the tags; timing is estimated.
        t.lyrics = Some("plain tags".into());
        let l = Lyrics::load(&t, online("first line\nsecond line")).unwrap();
        assert!(!l.is_synced());
        assert_eq!(
            l.source_label(&t),
            "Lyrics from Radio · timing is estimated"
        );
        assert!(l.lines.iter().any(|x| x.text == "second line"));
        // Nothing online: the tags' plain lyrics.
        assert_eq!(
            label(Lyrics::load(&t, None), &t).unwrap(),
            "Lyrics from the file's tags · timing is estimated"
        );
    }
}
