//! Fuzzy search over your library: forgives typos ("karan aujal"), swapped
//! letters ("softyl"), missing spaces ("karanaujla"), accents ("beyonce"
//! finds "Beyoncé") and half-typed words, and ranks the closest first.
//!
//! Every word of the query has to match somewhere; how well each one
//! matches (whole word, start of a word, inside a word, near miss) and
//! where (title before artist before album) decides the order.

use gtk::glib;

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
        let texts: Vec<(Text, f32)> = fields.iter().map(|(t, w)| (Text::new(t), *w)).collect();
        self.score_texts(texts.iter().map(|(t, w)| (t, *w)))
    }

    /// The same for texts already taken apart.
    pub fn score_texts<'a>(
        &self,
        fields: impl Iterator<Item = (&'a Text, f32)> + Clone,
    ) -> Option<f32> {
        let mut total = 0.0;
        for q in &self.words {
            let best = fields
                .clone()
                .map(|(text, weight)| weight * word_score(q, text))
                .fold(0.0f32, f32::max);
            if best <= 0.0 {
                return None;
            }
            total += best;
        }
        Some(total)
    }
}

/// A text taken apart once, to be searched many times: its words, one after
/// another without the spaces.
#[derive(Debug, Clone, Default)]
pub struct Text {
    chars: Box<[char]>,
    /// Where each word ends.
    ends: Box<[u32]>,
}

impl Text {
    pub fn new(text: &str) -> Text {
        let (mut chars, mut ends) = (Vec::new(), Vec::new());
        for w in words(text) {
            chars.extend(w.chars());
            ends.push(chars.len() as u32);
        }
        Text {
            chars: chars.into(),
            ends: ends.into(),
        }
    }

    fn words(&self) -> impl Iterator<Item = &[char]> {
        let mut start = 0;
        self.ends.iter().map(move |end| {
            let w = &self.chars[start..*end as usize];
            start = *end as usize;
            w
        })
    }
}

fn word_score(q: &[char], text: &Text) -> f32 {
    let mut best = 0.0f32;
    for w in text.words() {
        if w == q {
            return EXACT;
        }
        // Only what would be better than the best so far is looked at.
        if best < PREFIX && w.starts_with(q) {
            best = PREFIX;
        } else if best < TYPO && near(q, w) {
            best = TYPO;
        }
    }
    // "karanaujla", or part of a word ("aujla" in "karanaujla").
    if best < INSIDE && q.len() >= 3 && contains(&text.chars, q) {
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

/// Longer words than this have to be typed right.
const LONGEST: usize = 48;

/// Optimal string alignment distance ≤ `max` (a swap of two neighbours
/// counts as one edit).
fn within(a: &[char], b: &[char], max: usize) -> bool {
    let (n, m) = (a.len(), b.len());
    if n.abs_diff(m) > max {
        return false;
    }
    if m > LONGEST {
        return a == b;
    }
    // Three rows are all it takes: this one and the two before it.
    let mut before = [0usize; LONGEST + 1];
    let mut last = [0usize; LONGEST + 1];
    for (j, v) in last.iter_mut().enumerate() {
        *v = j;
    }
    for i in 1..=n {
        let mut row = [0usize; LONGEST + 1];
        row[0] = i;
        let mut row_min = i;
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (last[j] + 1).min(row[j - 1] + 1).min(last[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(before[j - 2] + 1);
            }
            row[j] = v;
            row_min = row_min.min(v);
        }
        if row_min > max {
            return false;
        }
        before = last;
        last = row;
    }
    last[m] <= max
}

/// Lower case, accents dropped, split on anything that isn't part of a
/// word.
pub fn words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        // An accent written on its own after its letter ("e" + "´").
        if is_accent(c) {
            continue;
        }
        if is_word_char(c) {
            fold(c, &mut cur);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The accents of Latin, Greek and Cyrillic. Indic vowel signs are letters
/// in their own right and aren't among them.
fn is_accent(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036F}')
}

/// Letters and digits, plus combining marks: Gurmukhi, Devanagari and
/// other Indic vowel signs aren't "alphabetic", but they're part of a word.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
        || matches!(c as u32, 0x0300..=0x036F | 0x0900..=0x0963 | 0x0966..=0x0DFF | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

/// `c` onto `out`, Latin letters without their accents ("é" → "e") and as
/// people type them ("æ" → "ae").
fn fold(c: char, out: &mut String) {
    let typed = match c {
        'æ' => "ae",
        'œ' => "oe",
        'ß' => "ss",
        'þ' => "th",
        'ø' => "o",
        'đ' | 'ð' => "d",
        'ł' => "l",
        'ħ' => "h",
        'ı' => "i",
        'ŋ' => "n",
        '\u{00C0}'..='\u{024F}' | '\u{1E00}'..='\u{1EFF}' => {
            let mut b = [0; 4];
            let apart = glib::normalize(c.encode_utf8(&mut b), glib::NormalizeMode::All);
            out.extend(apart.chars().filter(|c| !is_accent(*c)));
            return;
        }
        _ => return out.push(c),
    };
    out.push_str(typed);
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

    #[test]
    fn plain_letters_find_accented_names() {
        for (typed, name) in [
            ("dvorak", "Dvořák"),
            ("trai", "Trại"),
            ("nguyen", "Nguyễn"),
            ("strasse", "Straße"),
            ("aeon", "Æon"),
            ("sigur ros", "Sigur Rós"),
            ("bjork", "Björk"),
            ("motorhead", "Motörhead"),
            ("oeuvre", "Œuvre"),
            ("mo", "MØ"),
            ("sezen", "Şezen"),
            ("lodz", "Łódź"),
            ("beyonce", "Beyonce\u{301}"),
        ] {
            let exact = Query::new(typed).words.len() as f32;
            let got = Query::new(typed).score(&[(name, 1.0)]);
            assert_eq!(got, Some(exact), "{typed} should be exactly {name}");
            // And typed with its accents, it still finds itself.
            assert_eq!(Query::new(name).score(&[(name, 1.0)]), Some(exact));
        }
        // Indic vowel signs aren't accents.
        assert_ne!(words("ਸਾਡੇ"), words("ਸਡ"));
        assert_ne!(words("दिल"), words("दल"));
    }

    /// The textbook way: a whole table, no short cuts.
    fn distance(a: &[char], b: &[char]) -> usize {
        let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
        for i in 0..=a.len() {
            for j in 0..=b.len() {
                d[i][j] = if i == 0 || j == 0 {
                    i + j
                } else {
                    let cost = usize::from(a[i - 1] != b[j - 1]);
                    let mut v = (d[i - 1][j] + 1)
                        .min(d[i][j - 1] + 1)
                        .min(d[i - 1][j - 1] + cost);
                    if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                        v = v.min(d[i - 2][j - 2] + 1);
                    }
                    v
                };
            }
        }
        d[a.len()][b.len()]
    }

    #[test]
    fn typos_are_counted_right() {
        let mut rng = fastrand::Rng::with_seed(7);
        for _ in 0..20_000 {
            // Few letters, so that near misses are common.
            let mut word = |most| -> Vec<char> {
                (0..rng.usize(0..=most))
                    .map(|_| rng.char('a'..='c'))
                    .collect()
            };
            let (a, b) = (word(9), word(9));
            for max in 1..=2 {
                assert_eq!(within(&a, &b, max), distance(&a, &b) <= max, "{a:?} {b:?}");
            }
        }
        let long = vec!['a'; LONGEST + 5];
        assert!(within(&long, &long, 1) && !within(&long[1..], &long, 1));
    }

    #[test]
    fn any_text_at_all_can_be_searched() {
        let mut rng = fastrand::Rng::with_seed(11);
        for _ in 0..3_000 {
            let n = rng.usize(0..60);
            let text: String = (0..n).map(|_| rng.char(..)).collect();
            let q = Query::new(&text);
            let found = q.score(&[(&text, 1.0)]);
            // Whatever it is, it finds itself.
            assert_eq!(found, Some(q.words.len() as f32), "{text:?}");
        }
    }
}
