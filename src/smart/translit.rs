//! Gurmukhi and Devanagari in Latin letters, the way people type Punjabi
//! and Hindi ("ਸਾਡੇ ਤਾਂ ਦੋ" → "saade taan do", "मैं तुझसे प्यार करता हूँ" →
//! "main tujhse pyaar karta hoon"), so lyrics can be read by people who
//! speak the language but don't read the script, and searched by typing in
//! English.
//!
//! Rule based, no data files: letters and vowel signs map to sounds; the
//! silent "a" Hindi and Punjabi drop is dropped ("karna", not "karana");
//! long vowels follow common spelling ("aa" inside a word, "a" at its end:
//! "jaana"). Everything else (Latin, digits, punctuation) passes through.
//!
//! `sound_key` reduces a Latin word to how it sounds, so "pyar", "pyaar"
//! and "piyaar", or "zindagi" and "zindgi", find each other.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum V {
    /// The inherent "a" of a consonant, which may be silent.
    Inherent,
    /// No vowel (halant, or a silent inherent "a").
    None,
    A,
    Aa,
    I,
    Ii,
    U,
    Uu,
    Ri,
    E,
    Ai,
    O,
    Au,
}

#[derive(Clone, Debug)]
struct Unit {
    /// The consonant's sound; None for a vowel on its own.
    cons: Option<&'static str>,
    vowel: V,
    nasal: bool,
    /// Gurmukhi addak: the consonant is doubled.
    double: bool,
    visarga: bool,
}

/// Whether `s` has any Gurmukhi or Devanagari.
pub fn has_indic(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c as u32, 0x0900..=0x097F | 0x0A00..=0x0A7F))
}

/// `s` in Latin letters (lower case; other scripts and Latin pass through).
pub fn to_latin(s: &str) -> String {
    if !has_indic(s) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut word: Vec<char> = Vec::new();
    for c in s.chars() {
        if is_indic(c) {
            word.push(c);
        } else {
            if !word.is_empty() {
                out.push_str(&word_to_latin(&word));
                word.clear();
            }
            out.push(match c {
                '।' | '॥' => '.',
                c => c,
            });
        }
    }
    if !word.is_empty() {
        out.push_str(&word_to_latin(&word));
    }
    out
}

/// A line for display: Latin, the first letter capitalised.
pub fn line_to_latin(s: &str) -> String {
    let l = to_latin(s);
    let mut c = l.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => l,
    }
}

fn is_indic(c: char) -> bool {
    // Danda is punctuation; everything else in the two blocks is a word.
    matches!(c as u32, 0x0900..=0x0963 | 0x0966..=0x097F | 0x0A00..=0x0A7F)
}

fn consonant(c: char) -> Option<&'static str> {
    Some(match c {
        // Gurmukhi
        'ਕ' => "k",
        'ਖ' => "kh",
        'ਗ' => "g",
        'ਘ' => "gh",
        'ਙ' => "ng",
        'ਚ' => "ch",
        'ਛ' => "chh",
        'ਜ' => "j",
        'ਝ' => "jh",
        'ਞ' => "ny",
        'ਟ' => "t",
        'ਠ' => "th",
        'ਡ' => "d",
        'ਢ' => "dh",
        'ਣ' => "n",
        'ਤ' => "t",
        'ਥ' => "th",
        'ਦ' => "d",
        'ਧ' => "dh",
        'ਨ' => "n",
        'ਪ' => "p",
        'ਫ' => "ph",
        'ਬ' => "b",
        'ਭ' => "bh",
        'ਮ' => "m",
        'ਯ' => "y",
        'ਰ' => "r",
        'ਲ' => "l",
        'ਵ' => "v",
        'ੜ' => "r",
        'ਸ' => "s",
        'ਹ' => "h",
        // ਸ਼ ਖ਼ ਗ਼ ਜ਼ ਫ਼ ਲ਼, precomposed (escapes: an editor can split them).
        '\u{0A36}' => "sh",
        '\u{0A59}' => "kh",
        '\u{0A5A}' => "gh",
        '\u{0A5B}' => "z",
        '\u{0A5E}' => "f",
        '\u{0A33}' => "l",
        // Devanagari
        'क' => "k",
        'ख' => "kh",
        'ग' => "g",
        'घ' => "gh",
        'ङ' => "ng",
        'च' => "ch",
        'छ' => "chh",
        'ज' => "j",
        'झ' => "jh",
        'ञ' => "ny",
        'ट' => "t",
        'ठ' => "th",
        'ड' => "d",
        'ढ' => "dh",
        'ण' => "n",
        'त' => "t",
        'थ' => "th",
        'द' => "d",
        'ध' => "dh",
        'न' => "n",
        'ऩ' => "n",
        'प' => "p",
        'फ' => "ph",
        'ब' => "b",
        'भ' => "bh",
        'म' => "m",
        'य' => "y",
        'र' => "r",
        'ऱ' => "r",
        'ल' => "l",
        'ळ' => "l",
        'ऴ' => "l",
        'व' => "v",
        'श' => "sh",
        'ष' => "sh",
        'स' => "s",
        'ह' => "h",
        // क़ ख़ ग़ ज़ ड़ ढ़ फ़ य़, precomposed.
        '\u{0958}' => "q",
        '\u{0959}' => "kh",
        '\u{095A}' => "gh",
        '\u{095B}' => "z",
        '\u{095C}' => "r",
        '\u{095D}' => "rh",
        '\u{095E}' => "f",
        '\u{095F}' => "y",
        _ => return None,
    })
}

/// The sound a consonant takes with a nukta (dot) under it.
fn with_nukta(base: &'static str, c: char) -> &'static str {
    match (base, c) {
        ("s", 'ਸ') => "sh",
        ("j", _) => "z",
        ("ph", _) => "f",
        ("k", _) => "q",
        ("d", 'ड') => "r",
        ("dh", 'ढ') => "rh",
        _ => base,
    }
}

fn vowel_sign(c: char) -> Option<V> {
    Some(match c {
        'ਾ' | 'ा' => V::Aa,
        'ਿ' | 'ि' => V::I,
        'ੀ' | 'ी' => V::Ii,
        'ੁ' | 'ु' => V::U,
        'ੂ' | 'ू' => V::Uu,
        'ृ' => V::Ri,
        'ੇ' | 'े' | 'ॅ' | 'ॆ' => V::E,
        'ੈ' | 'ै' => V::Ai,
        'ੋ' | 'ो' | 'ॉ' | 'ॊ' => V::O,
        'ੌ' | 'ौ' => V::Au,
        _ => return None,
    })
}

fn vowel_letter(c: char) -> Option<V> {
    Some(match c {
        'ਅ' | 'अ' | 'ੲ' | 'ੳ' => V::A,
        'ਆ' | 'आ' => V::Aa,
        'ਇ' | 'इ' => V::I,
        'ਈ' | 'ई' => V::Ii,
        'ਉ' | 'उ' => V::U,
        'ਊ' | 'ऊ' => V::Uu,
        'ऋ' => V::Ri,
        'ਏ' | 'ए' | 'ऍ' | 'ऎ' => V::E,
        'ਐ' | 'ऐ' => V::Ai,
        'ਓ' | 'ओ' | 'ऑ' | 'ऒ' => V::O,
        'ਔ' | 'औ' => V::Au,
        _ => return None,
    })
}

fn digit(c: char) -> Option<char> {
    match c as u32 {
        0x0966..=0x096F => char::from_digit(c as u32 - 0x0966, 10),
        0x0A66..=0x0A6F => char::from_digit(c as u32 - 0x0A66, 10),
        _ => None,
    }
}

fn word_to_latin(chars: &[char]) -> String {
    let mut units: Vec<Unit> = Vec::new();
    let mut out = String::new();
    let mut double_next = false;
    let mut last_base = ' ';
    let gurmukhi = chars.iter().any(|c| matches!(*c as u32, 0x0A00..=0x0A7F));
    let mut prev = ' ';
    for &c in chars {
        let after = std::mem::replace(&mut prev, c);
        // Gurmukhi ਹ written under a letter (੍ਹ) only adds an "h":
        // ਪੜ੍ਹਨਾ is "parhna".
        if c == 'ਹ'
            && after == '੍'
            && let Some(u) = units.last_mut()
            && let Some(base) = u.cons
        {
            u.cons = Some(aspirated(base));
            u.vowel = V::Inherent;
            continue;
        }
        if let Some(d) = digit(c) {
            out.push_str(&render(&mut units, gurmukhi));
            out.push(d);
            continue;
        }
        if let Some(sound) = consonant(c) {
            units.push(Unit {
                cons: Some(sound),
                vowel: V::Inherent,
                nasal: false,
                double: std::mem::take(&mut double_next),
                visarga: false,
            });
            last_base = c;
            continue;
        }
        if let Some(v) = vowel_letter(c) {
            units.push(Unit {
                cons: None,
                vowel: v,
                nasal: false,
                double: false,
                visarga: false,
            });
            continue;
        }
        let last = units.last_mut();
        match (c, last) {
            ('਼' | '़', Some(u)) => {
                if let Some(base) = u.cons {
                    u.cons = Some(with_nukta(base, last_base));
                }
            }
            ('੍' | '्', Some(u)) => u.vowel = V::None,
            ('ਂ' | 'ੰ' | 'ं' | 'ँ', Some(u)) => u.nasal = true,
            ('ਃ' | 'ः', Some(u)) => u.visarga = true,
            ('ੱ', _) => double_next = true,
            (c, Some(u)) if vowel_sign(c).is_some() => {
                let v = vowel_sign(c).unwrap_or(V::A);
                // ੲ / ੳ only carry a vowel sign; a vowel letter with one
                // takes that vowel.
                u.vowel = v;
            }
            ('ॐ', _) => out.push_str("om"),
            _ => {}
        }
    }
    out.push_str(&render(&mut units, gurmukhi));
    out
}

fn aspirated(c: &'static str) -> &'static str {
    match c {
        "r" => "rh",
        "n" => "nh",
        "m" => "mh",
        "l" => "lh",
        "v" => "vh",
        "y" => "yh",
        other => other,
    }
}

/// Drop the silent "a"s, then spell the syllables.
fn render(units: &mut Vec<Unit>, gurmukhi: bool) -> String {
    if units.is_empty() {
        return String::new();
    }
    let n = units.len();
    let has_vowel = |u: &Unit| u.vowel != V::None;
    // At the end of a word of more than one syllable ("dil", "film"), but
    // not after a cluster ending in r, y or v ("mitra", "satya").
    if n > 1 {
        let last = &units[n - 1];
        let after_cluster = units[n - 2].cons.is_some()
            && units[n - 2].vowel == V::None
            && matches!(last.cons, Some("r" | "y" | "v"));
        if last.cons.is_some()
            && last.vowel == V::Inherent
            && !last.nasal
            && !last.visarga
            && !after_cluster
        {
            units[n - 1].vowel = V::None;
        }
    }
    // Inside a word, between two sounded syllables ("kar-na", "kam-re"),
    // right to left so two in a row don't both go.
    for i in (1..n.saturating_sub(1)).rev() {
        let u = &units[i];
        // Not after a nasal: "zin-da-gi", "an-dar".
        if u.cons.is_some()
            && u.vowel == V::Inherent
            && !u.nasal
            && !units[i - 1].nasal
            && has_vowel(&units[i - 1])
            && units[i + 1].cons.is_some()
            && has_vowel(&units[i + 1])
        {
            units[i].vowel = V::None;
        }
    }
    let mut s = String::new();
    for i in 0..n {
        let u = &units[i];
        let last = i == n - 1;
        if let Some(c) = u.cons {
            if u.double && c.len() == 1 {
                s.push_str(c);
            }
            s.push_str(c);
        }
        // An "i" before another vowel: "y" at a word's start before "aa"
        // or "u" ("pyaar", "kyun"), otherwise "iy" ("liye", "yaariyaan").
        let next = units
            .get(i + 1)
            .filter(|n| n.cons.is_none())
            .map(|n| n.vowel);
        let v = match u.vowel {
            V::I | V::Ii if next.is_some() && u.cons.is_some() => {
                if i == 0 && matches!(next, Some(V::Aa | V::U | V::Uu)) {
                    "y"
                } else {
                    "iy"
                }
            }
            V::Inherent | V::A => "a",
            V::None => "",
            V::Aa if last && !u.nasal => "a",
            V::Aa => "aa",
            V::I => "i",
            V::Ii if last => "i",
            V::Ii => "ee",
            V::U => "u",
            V::Uu if last && (!u.nasal || gurmukhi) => "u",
            V::Uu => "oo",
            V::Ri => "ri",
            // "में" is "mein".
            V::E if last && u.nasal => "ei",
            V::E => "e",
            V::Ai => "ai",
            V::O => "o",
            V::Au => "au",
        };
        s.push_str(v);
        // Punjabi "ਨੂੰ", "ਮੈਨੂੰ" are written "nu", "mainu".
        let dropped = gurmukhi && last && u.vowel == V::Uu;
        if u.nasal && !dropped {
            let labial = units
                .get(i + 1)
                .and_then(|n| n.cons)
                .is_some_and(|c| matches!(c, "p" | "ph" | "b" | "bh" | "m"));
            s.push(if labial { 'm' } else { 'n' });
        }
        if u.visarga {
            s.push('h');
        }
    }
    units.clear();
    // ज्ञ is said "gy" ("gyaan").
    s.replace("jny", "gy")
}

/// How a Latin word sounds, for matching spellings of the same word:
/// long vowels, doubled letters, "h" after a consonant (aspiration),
/// w/v, z/j, q/k, ph/f, and the easily dropped "a" inside a word all
/// count as the same.
pub fn sound_key(word: &str) -> String {
    let w: String = word
        .chars()
        .flat_map(char::to_lowercase)
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let w = w
        .replace("ph", "f")
        .replace("ee", "i")
        .replace("oo", "u")
        .replace('w', "v")
        .replace('z', "j")
        .replace('q', "k");
    let w = w.strip_suffix("ey").map(|s| format!("{s}e")).unwrap_or(w);
    let vowel = |c: char| matches!(c, 'a' | 'e' | 'i' | 'o' | 'u');
    let mut out = String::with_capacity(w.len());
    for (i, c) in w.chars().enumerate() {
        let prev = out.chars().last();
        // Aspiration: "bh" ~ "b", "kh" ~ "k"...
        if c == 'h' && prev.is_some_and(|p| !vowel(p)) {
            continue;
        }
        // Doubled letters.
        if prev == Some(c) {
            continue;
        }
        // The "a" inside a word ("zindagi" ~ "zindgi"), not a starting one.
        if c == 'a' && i > 0 {
            continue;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn punjabi() {
        assert_eq!(to_latin("ਸਾਡੇ ਤਾਂ ਦੋ ਹੀ ਨੇ mode"), "saade taan do hi ne mode");
        assert_eq!(to_latin("ਤੇਰੇ ਨਾਲ ਪਿਆਰ ਕਰਕੇ"), "tere naal pyaar karke");
        assert_eq!(to_latin("ਵਿੱਚ ਪੱਕਾ"), "vich pakka");
        assert_eq!(to_latin("ਸੱਜਣਾ"), "sajjna");
        assert_eq!(to_latin("ਮੁੰਡਿਆਂ"), "mundiyaan");
        assert_eq!(to_latin("ਕਿਉਂ"), "kyun");
        assert_eq!(to_latin("ਪੜ੍ਹਨਾ"), "parhna");
        assert_eq!(to_latin("ਯਾਰੀਆਂ"), "yaariyaan");
        assert_eq!(to_latin("ਤੂੰ ਮੈਨੂੰ ਸਾਨੂੰ"), "tu mainu saanu");
    }

    #[test]
    fn hindi() {
        assert_eq!(
            to_latin("मैं तुझसे प्यार करता हूँ"),
            "main tujhse pyaar karta hoon"
        );
        assert_eq!(to_latin("दिल नहीं जाना"), "dil nahin jaana");
        assert_eq!(to_latin("बच्चा कमरे में"), "bachcha kamre mein");
        assert_eq!(to_latin("मित्र ज्ञान"), "mitra gyaan");
        assert_eq!(to_latin("ज़िंदगी"), "zindagi");
        assert_eq!(to_latin("लिए अंदर"), "liye andar");
        assert_eq!(to_latin("फ़िल्म, १२३।"), "film, 123.");
    }

    #[test]
    fn latin_passes_through() {
        assert_eq!(to_latin("Billboard 'ਤੇ"), "Billboard 'te");
        assert_eq!(line_to_latin("ਸਾਡੇ"), "Saade");
        assert!(!has_indic("plain"));
    }

    #[test]
    fn spellings_of_one_word_sound_alike() {
        for (a, b) in [
            ("pyar", "pyaar"),
            ("zindagi", "zindgi"),
            ("saadey", "saade"),
            ("dekhna", "dekna"),
            ("jindagi", "zindagi"),
            ("vich", "wich"),
            ("pakka", "paka"),
        ] {
            assert_eq!(sound_key(a), sound_key(b), "{a} / {b}");
        }
        assert_ne!(sound_key("dil"), sound_key("dol"));
    }
}
