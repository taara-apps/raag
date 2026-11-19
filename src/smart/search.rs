//! Fuzzy search over your library: forgives typos ("karan aujal"), swapped
//! letters ("softyl"), missing spaces ("karanaujla"), accents ("beyonce"
//! finds "Beyoncé") and half-typed words, and ranks the closest first.
//!
//! Every word of the query has to match somewhere; how well each one
//! matches (whole word, start of a word, inside a word, near miss) and
//! where (title before artist before album) decides the order.

/// A query, ready to score many songs against.
pub struct Query {
    words: Vec<Vec<char>>,
}

/// How well one query word matches one field word, best first.
const EXACT: f32 = 1.0;
const PREFIX: f32 = 0.85;
const INSIDE: f32 = 0.6;
const TYPO: f32 = 0.45;

impl Query {
    pub fn new(q: &str) -> Query {
        Query {
            words: words(q).into_iter().map(|w| w.chars().collect()).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// `fields`: (text, weight). None unless every query word matches;
    /// higher is closer.
    pub fn score(&self, fields: &[(&str, f32)]) -> Option<f32> {
        if self.words.is_empty() {
            return Some(0.0);
        }
        let prepared: Vec<(Vec<Vec<char>>, Vec<char>, f32)> = fields
            .iter()
            .map(|(text, weight)| {
                let ws = words(text);
                let joined: Vec<char> = ws.concat().chars().collect();
                (
                    ws.into_iter().map(|w| w.chars().collect()).collect(),
                    joined,
                    *weight,
                )
            })
            .collect();
        let mut total = 0.0;
        for q in &self.words {
            let best = prepared
                .iter()
                .map(|(ws, joined, weight)| weight * word_score(q, ws, joined))
                .fold(0.0f32, f32::max);
            if best <= 0.0 {
                return None;
            }
            total += best;
        }
        Some(total)
    }
}

fn word_score(q: &[char], words: &[Vec<char>], joined: &[char]) -> f32 {
    let mut best = 0.0f32;
    for w in words {
        let s = if w == q {
            EXACT
        } else if w.starts_with(q) {
            PREFIX
        } else if near(q, w) {
            TYPO
        } else {
            0.0
        };
        best = best.max(s);
    }
    // "karanaujla", or part of a word ("aujla" in "karanaujla").
    if best < INSIDE && q.len() >= 3 && contains(joined, q) {
        best = INSIDE;
    }
    best
}

/// A typo away: the whole word, or the start of a longer one as far as
/// the query goes ("softyl" ~ "softly", "aujal" ~ "aujla").
fn near(q: &[char], w: &[char]) -> bool {
    let allowed = match q.len() {
        0..=3 => return false,
        4..=6 => 1,
        _ => 2,
    };
    within(q, w, allowed) || (w.len() > q.len() && within(q, &w[..q.len()], allowed))
}

fn contains(hay: &[char], needle: &[char]) -> bool {
    needle.len() <= hay.len() && hay.windows(needle.len()).any(|w| w == needle)
}

/// Optimal string alignment distance ≤ `max` (a swap of two neighbours
/// counts as one edit).
fn within(a: &[char], b: &[char], max: usize) -> bool {
    if a.len().abs_diff(b.len()) > max {
        return false;
    }
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, v) in d[0].iter_mut().enumerate() {
        *v = j;
    }
    for i in 1..=n {
        let mut row_min = usize::MAX;
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = v;
            row_min = row_min.min(v);
        }
        if row_min > max {
            return false;
        }
    }
    d[n][m] <= max
}

/// Lower case, accents dropped, split on anything that isn't part of a
/// word.
pub fn words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        let c = fold(c);
        if is_word_char(c) {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Letters and digits, plus combining marks: Gurmukhi, Devanagari and
/// other Indic vowel signs aren't "alphabetic", but they're part of a word.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
        || matches!(c as u32, 0x0300..=0x036F | 0x0900..=0x0963 | 0x0966..=0x0DFF | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

/// Latin letters without their accents ("é" → "e").
fn fold(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => 'i',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ś' | 'š' | 'ș' => 's',
        'ť' | 'ț' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        'ł' => 'l',
        'ß' => 's',
        c => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(q: &str, title: &str, artist: &str) -> Option<f32> {
        Query::new(q).score(&[(title, 3.0), (artist, 2.0)])
    }

    #[test]
    fn forgives_typos_spaces_accents_and_half_words() {
        assert!(s("softly", "Softly", "Karan Aujla").is_some());
        assert!(
            s("softyl", "Softly", "Karan Aujla").is_some(),
            "swapped letters"
        );
        assert!(
            s("karan aujal", "Softly", "Karan Aujla").is_some(),
            "a typo"
        );
        assert!(
            s("karanaujla", "Softly", "Karan Aujla").is_some(),
            "no space"
        );
        assert!(s("beyonce", "Halo", "Beyoncé").is_some(), "accents");
        assert!(s("auj", "Softly", "Karan Aujla").is_some(), "half a word");
        assert!(
            s("SOFTLY karan", "Softly", "Karan Aujla").is_some(),
            "case, any order"
        );
    }

    #[test]
    fn indic_words_stay_whole() {
        // ਸਾਡੇ ("saade"): the vowel signs belong to the word.
        assert_eq!(words("ਸਾਡੇ ਤਾਂ ਦੋ"), ["ਸਾਡੇ", "ਤਾਂ", "ਦੋ"]);
        assert!(s("ਸਾਡੇ", "ਸਾਡੇ ਤਾਂ ਦੋ ਹੀ ਨੇ", "X").is_some());
    }

    #[test]
    fn every_word_must_match() {
        assert!(s("softly drake", "Softly", "Karan Aujla").is_none());
        assert!(s("xyzzy", "Softly", "Karan Aujla").is_none());
        // Short words need to be right: "ab" isn't a typo of "an".
        assert!(s("ab", "An Ode", "X").is_none());
    }

    #[test]
    fn closer_matches_rank_higher() {
        let exact = s("softly", "Softly", "X").unwrap();
        let prefix = s("soft", "Softly", "X").unwrap();
        let typo = s("sofltyy", "Softly", "X").unwrap();
        assert!(exact > prefix && prefix > typo);
        // The title counts more than the artist.
        assert!(s("ikky", "Ikky", "Karan Aujla").unwrap() > s("ikky", "Softly", "Ikky").unwrap());
    }
}
