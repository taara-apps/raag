//! Making sense of messy download metadata: artist credits, version tags,
//! "feat." credits, junk like "(Official Video)", and filename fallbacks.

use std::path::Path;

/// Version keywords, matched on word boundaries, mapped to a display label.
const VERSION_WORDS: &[(&str, &str)] = &[
    ("lo-fi", "Lofi"),
    ("lo fi", "Lofi"),
    ("lofi", "Lofi"),
    ("slowed", "Slowed"),
    ("reverb", "Reverb"),
    ("sped up", "Sped Up"),
    ("speed up", "Sped Up"),
    ("nightcore", "Nightcore"),
    ("remix", "Remix"),
    ("mashup", "Mashup"),
    ("mash-up", "Mashup"),
    ("mash up", "Mashup"),
    ("acoustic", "Acoustic"),
    ("unplugged", "Unplugged"),
    ("live", "Live"),
    ("instrumental", "Instrumental"),
    ("extended", "Extended"),
    ("cover", "Cover"),
    ("8d", "8D"),
    ("bass boosted", "Bass Boosted"),
    ("retro", "Retro"),
    ("reprise", "Reprise"),
    ("radio edit", "Radio Edit"),
    ("female version", "Female Version"),
];

/// Words that mark a bracketed group as uploader noise rather than title.
const JUNK_WORDS: &[&str] = &[
    "official",
    "video",
    "audio",
    "lyric",
    "lyrics",
    "lyrical",
    "visualizer",
    "visualiser",
    "hd",
    "hq",
    "4k",
    "kbps",
    "320kbps",
    "full song",
    "m/v",
    "mv",
    "explicit",
    "clean",
    "out now",
    "new song",
    "latest",
    "teaser",
    "trailer",
    "status",
];

#[derive(Debug, Default, Clone, PartialEq)]
pub struct ParsedTitle {
    /// Title without version tags or featured credits.
    pub base: String,
    /// e.g. ["Lofi"], ["Slowed", "Reverb"].
    pub versions: Vec<String>,
    /// Artists from "(feat. X & Y)".
    pub featured: Vec<String>,
    /// Soundtrack notes like `From "Bad Newz"`.
    pub note: Option<String>,
    /// An alternate title in brackets, e.g. "Chela (Over Confidence)".
    pub alt: Option<String>,
}

fn has_word(hay: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = hay[start..].find(needle) {
        let a = start + pos;
        let b = a + needle.len();
        let before_ok = hay[..a]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let after_ok = hay[b..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        start = a + needle.len().max(1);
        if start >= hay.len() {
            break;
        }
    }
    false
}

fn versions_in(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let mut out: Vec<String> = Vec::new();
    for (word, label) in VERSION_WORDS {
        if has_word(&lower, word) && !out.iter().any(|v| v == label) {
            out.push(label.to_string());
        }
    }
    out
}

fn is_junk(text: &str) -> bool {
    let lower = text.to_lowercase();
    JUNK_WORDS.iter().any(|w| has_word(&lower, w))
}

/// Strips a "feat." style prefix, returning the credited names.
fn featured_prefix(text: &str) -> Option<&str> {
    let lower = text.to_ascii_lowercase();
    for p in ["featuring ", "feat. ", "feat ", "ft. ", "ft ", "with "] {
        if lower.starts_with(p) {
            return Some(text[p.len()..].trim());
        }
    }
    None
}

fn clean_quotes(s: &str) -> String {
    s.replace(['"', '“', '”', '_'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse_title(raw: &str) -> ParsedTitle {
    let mut out = ParsedTitle::default();
    let mut text = raw.trim().to_string();

    // "Song | Singer | Label" → "Song"; strip hashtags.
    if let Some(i) = text.find(" | ") {
        text.truncate(i);
    }
    if let Some(i) = text.find(" #") {
        text.truncate(i);
    }

    // Walk bracketed groups, deciding what each one means.
    let mut base = String::new();
    let mut rest = text.as_str();
    while let Some(open) = rest.find(['(', '[']) {
        let close_ch = if rest[open..].starts_with('(') {
            ')'
        } else {
            ']'
        };
        let Some(close_rel) = rest[open + 1..].find(close_ch) else {
            break;
        };
        let close = open + 1 + close_rel;
        base.push_str(&rest[..open]);
        let inner = rest[open + 1..close].trim();
        let vs = versions_in(inner);
        if let Some(names) = featured_prefix(inner) {
            out.featured.extend(split_artists(names));
        } else if inner.to_ascii_lowercase().starts_with("from ") {
            out.note = Some(clean_quotes(inner));
        } else if is_junk(inner) {
            // drop it
        } else if !vs.is_empty() {
            for v in vs {
                if !out.versions.contains(&v) {
                    out.versions.push(v);
                }
            }
        } else if !inner.is_empty() {
            out.alt = Some(inner.to_string());
            base.push_str(" (");
            base.push_str(inner);
            base.push(')');
        }
        base.push(' ');
        rest = &rest[close + 1..];
    }
    base.push_str(rest);

    // Unbracketed "feat." credit: "Song feat. X".
    let lower = base.to_ascii_lowercase();
    for p in [" feat. ", " ft. ", " featuring ", " feat "] {
        if let Some(i) = lower.find(p) {
            out.featured.extend(split_artists(&base[i + p.len()..]));
            base.truncate(i);
            break;
        }
    }

    // "Song - Slowed & Reverb" / "Song - Remix"
    if let Some(i) = base.rfind(" - ") {
        let tail = &base[i + 3..];
        let vs = versions_in(tail);
        if !vs.is_empty() || is_junk(tail) {
            for v in vs {
                if !out.versions.contains(&v) {
                    out.versions.push(v);
                }
            }
            base.truncate(i);
        }
    }

    // Glued trailing tags: "Chela(Over Confidence)Lofi", "Panchi Retro".
    loop {
        let trimmed = base.trim_end();
        // Just after the last separator, which may be more than one byte
        // (a non-breaking space).
        let word_start = trimmed
            .char_indices()
            .rev()
            .find(|(_, c)| !c.is_alphanumeric() && *c != '-')
            .map(|(i, c)| i + c.len_utf8())
            .unwrap_or(0);
        if word_start == 0 {
            break;
        }
        let word = &trimmed[word_start..];
        let vs = versions_in(word);
        if vs.is_empty() {
            break;
        }
        for v in vs {
            if !out.versions.contains(&v) {
                out.versions.push(v);
            }
        }
        base.truncate(word_start);
    }

    let base = base.split_whitespace().collect::<Vec<_>>().join(" ");
    let base = base
        .trim_matches(|c: char| c == '-' || c == '|' || c.is_whitespace())
        .to_string();
    out.base = if base.is_empty() {
        raw.trim().to_string()
    } else {
        base
    };
    out
}

/// Splits a combined credit like "Karan Aujla, Ikky & NAV" into names.
pub fn split_artists(s: &str) -> Vec<String> {
    const SEPS: &[&str] = &[
        ", ",
        " & ",
        " x ",
        " × ",
        " feat. ",
        " feat ",
        " ft. ",
        " featuring ",
        " vs. ",
        " vs ",
        "; ",
        " / ",
        " + ",
    ];
    let mut out: Vec<String> = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        let lower = rest.to_ascii_lowercase();
        let hit = SEPS
            .iter()
            .filter_map(|sep| lower.find(sep).map(|i| (i, sep.len())))
            .min_by_key(|(i, _)| *i);
        let (part, next) = match hit {
            Some((i, len)) => (&rest[..i], &rest[i + len..]),
            None => (rest, ""),
        };
        let name = part.trim().trim_matches(|c| c == ',' || c == '&').trim();
        if !name.is_empty() && !out.iter().any(|o| key(o) == key(name)) {
            out.push(name.to_string());
        }
        rest = next.trim_start();
    }
    out
}

/// Comparison key: lowercase letters and digits only (any script).
pub fn key(s: &str) -> String {
    // Most names, and four times as fast.
    if s.is_ascii() {
        return s
            .bytes()
            .filter(u8::is_ascii_alphanumeric)
            .map(|b| b.to_ascii_lowercase() as char)
            .collect();
    }
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

pub fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

pub fn join_artists(names: &[String]) -> String {
    match names.len() {
        0 => "Unknown artist".into(),
        1 => names[0].clone(),
        n => format!("{} & {}", names[..n - 1].join(", "), names[n - 1]),
    }
}

/// The song's ID in the web link a download carries in its tags: the `v` of
/// `https://…?v=ID`.
pub fn link_id(text: &str) -> Option<String> {
    let at = text.find("://")?;
    let query = &text[at..][text[at..].find('?')?..];
    let v = query[1..]
        .split(['&', '#', ' '])
        .find_map(|p| p.strip_prefix("v="))?;
    let id: String = v
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    (8..=64).contains(&id.len()).then_some(id)
}

#[derive(Debug, Default, PartialEq)]
pub struct PathGuess {
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
}

/// Best guess for files with no tags: "01 - Artist - Title.mp3" or the
/// usual layout "<root>/Artist/Album/01 Title.m4a".
pub fn guess_from_path(path: &Path, root: &Path) -> PathGuess {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown");
    let mut s = stem.to_string();
    if !s.contains(' ') {
        s = s.replace('_', " ");
    }
    // Leading track numbers: "01 ", "01. ", "01 - "
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=3).contains(&digits) {
        let after = s[digits..].trim_start_matches(['.', '-', ' ', ')']);
        if after.len() < s.len() - digits {
            s = after.to_string();
        }
    }
    let mut guess = PathGuess {
        title: s.clone(),
        ..Default::default()
    };
    if let Some((artist, title)) = s.split_once(" - ") {
        guess.artist = Some(artist.trim().to_string());
        guess.title = title.trim().to_string();
    }

    let rel: Vec<String> = path
        .strip_prefix(root)
        .ok()
        .map(|r| {
            r.parent()
                .into_iter()
                .flat_map(|p| p.components())
                .filter_map(|c| c.as_os_str().to_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if rel.len() >= 2 {
        guess.album = Some(rel[rel.len() - 1].clone());
        guess
            .artist
            .get_or_insert_with(|| rel[rel.len() - 2].clone());
    } else if rel.len() == 1 {
        guess.artist.get_or_insert_with(|| rel[0].clone());
    }
    guess
}

#[cfg(test)]
mod tests {
    #[test]
    fn non_breaking_space_before_a_tag() {
        // Used to panic: the separator is two bytes in UTF-8.
        let c = parse_title("Panchi\u{a0}Lofi");
        assert_eq!(c.base, "Panchi");
        assert!(c.versions.iter().any(|v| v == "Lofi"));
        let _ = parse_title("Ishq\u{a0}\u{2009}Hai");
    }

    use super::*;

    #[test]
    fn the_quick_key_is_the_same_key() {
        for (name, want) in [
            ("Guns N' Roses", "gunsnroses"),
            ("Simon & Garfunkel", "simongarfunkel"),
            ("blink-182", "blink182"),
            ("  AC/DC_ ", "acdc"),
            ("Beyoncé", "beyoncé"),
        ] {
            assert_eq!(key(name), want);
            // The long way round gives the same.
            let long: String = name
                .chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(|c| c.to_lowercase())
                .collect();
            assert_eq!(key(name), long);
        }
    }

    #[test]
    fn lofi_glued() {
        let p = parse_title("2 Gulaab(Lofi)");
        assert_eq!(p.base, "2 Gulaab");
        assert_eq!(p.versions, vec!["Lofi"]);
    }

    #[test]
    fn mashup() {
        let p = parse_title("2 Gulaab x Aashiq x Fallin Star(Mashup)");
        assert_eq!(p.base, "2 Gulaab x Aashiq x Fallin Star");
        assert_eq!(p.versions, vec!["Mashup"]);
    }

    #[test]
    fn alt_title_and_trailing_lofi() {
        let p = parse_title("Marta Na Bhole Ka Chela(Over Confidence)Lofi");
        assert_eq!(p.base, "Marta Na Bhole Ka Chela (Over Confidence)");
        assert_eq!(p.alt.as_deref(), Some("Over Confidence"));
        assert_eq!(p.versions, vec!["Lofi"]);
    }

    #[test]
    fn featured() {
        let p = parse_title("Chu Gon Do ? (feat. Satnam Singh 5 Rivers & Mad Yardies)");
        assert_eq!(p.base, "Chu Gon Do ?");
        assert_eq!(p.featured, vec!["Satnam Singh 5 Rivers", "Mad Yardies"]);
    }

    #[test]
    fn from_note() {
        let p = parse_title("Tauba Tauba (From \"Bad Newz\")");
        assert_eq!(p.base, "Tauba Tauba");
        assert_eq!(p.note.as_deref(), Some("From Bad Newz"));
    }

    #[test]
    fn remix_and_junk() {
        assert_eq!(parse_title("Daytona (Remix)").versions, vec!["Remix"]);
        let p = parse_title("Kids (Official Video) | Latest Punjabi Song 2024");
        assert_eq!(p.base, "Kids");
        assert!(p.versions.is_empty());
        let p = parse_title("Song Name - Slowed & Reverb");
        assert_eq!(p.base, "Song Name");
        assert_eq!(p.versions, vec!["Slowed", "Reverb"]);
    }

    #[test]
    fn plain_titles_untouched() {
        assert_eq!(
            parse_title("Damru Ala Mera Yaar").base,
            "Damru Ala Mera Yaar"
        );
        assert_eq!(parse_title("Deliver Me").versions, Vec::<String>::new());
        assert_eq!(parse_title("Real One's").base, "Real One's");
    }

    #[test]
    fn artists() {
        assert_eq!(
            split_artists("Karan Aujla, Ikky & NAV"),
            vec!["Karan Aujla", "Ikky", "NAV"]
        );
        assert_eq!(
            split_artists("Billa Sonipat Ala & Mix By Masters"),
            vec!["Billa Sonipat Ala", "Mix By Masters"]
        );
        assert_eq!(levenshtein(&key("Gurlez Akhtar"), &key("Gurlej Akhtar")), 1);
    }

    #[test]
    fn ids_in_links() {
        let id = |t: &str| link_id(t);
        assert_eq!(
            id("https://music.example.com/watch?v=ufCaQrNCUC4").as_deref(),
            Some("ufCaQrNCUC4")
        );
        assert_eq!(
            id("from https://example.com/watch?list=x&v=ab_cd-ef12#t").as_deref(),
            Some("ab_cd-ef12")
        );
        assert_eq!(id("https://example.com/album/12"), None);
        assert_eq!(id("https://example.com/?v=1"), None);
        assert_eq!(id("what about v=abcdefghijk"), None);
    }

    #[test]
    fn path_guess() {
        let root = Path::new("/m");
        let g = guess_from_path(Path::new("/m/Karan Aujla/Four Me/02 Who They_.m4a"), root);
        assert_eq!(g.title, "Who They_");
        assert_eq!(g.artist.as_deref(), Some("Karan Aujla"));
        assert_eq!(g.album.as_deref(), Some("Four Me"));
        let g = guess_from_path(Path::new("/m/03 - Badshah - God Damn.mp3"), root);
        assert_eq!(g.artist.as_deref(), Some("Badshah"));
        assert_eq!(g.title, "God Damn");
    }
}
