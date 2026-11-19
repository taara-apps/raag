//! Search inside lyrics. Built once in the background from what's on hand
//! (a `.lrc` next to the song, lyrics downloaded before, lyrics in the
//! tags), a few KB a song; searching scans it in about a millisecond.
//! Matching is by phrase and whole words, without typo tolerance: across
//! thousands of lines, near misses would mostly be noise. Punjabi and Hindi
//! lines can also be found typed in English ("saade taan do"), by how
//! they sound (see `smart::translit`).

use std::path::PathBuf;

use super::lyrics::parse_lrc;
use crate::smart::search::words;
use crate::smart::translit::{has_indic, line_to_latin, sound_key, to_latin};

/// A line's words by how they sound, in Latin letters.
fn sounds(text: &str) -> String {
    words(&to_latin(text))
        .iter()
        .map(|w| sound_key(w))
        .filter(|k| !k.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// What a song's lyrics can come from, gathered on the main thread.
pub struct Source {
    pub id: i64,
    pub path: PathBuf,
    /// Downloaded before (LRCLIB), from the library database.
    pub cached: Option<String>,
    /// From the file's tags.
    pub tags: Option<String>,
}

struct Song {
    id: i64,
    /// All the song's words, and their sounds, each after a space: for
    /// "every word somewhere" in one substring search.
    all: String,
    all_keys: String,
    /// Each line as written, as searched (lower case, no accents or
    /// punctuation, words separated by single spaces), and by sound.
    lines: Vec<(String, String, String)>,
}

#[derive(Default)]
pub struct LyricsIndex {
    songs: Vec<Song>,
}

/// A song whose lyrics match, with the line to show (in Latin letters if
/// it was found by how it sounds).
pub struct Hit {
    pub id: i64,
    pub line: String,
}

impl LyricsIndex {
    /// Slow-ish (reads `.lrc` files): call from a worker thread.
    pub fn build(sources: Vec<Source>) -> LyricsIndex {
        let songs = sources
            .into_iter()
            .filter_map(|s| {
                let text = std::fs::read_to_string(s.path.with_extension("lrc"))
                    .ok()
                    .or(s.cached)
                    .or(s.tags)?;
                let raw: Vec<String> = match parse_lrc(&text) {
                    Some(lines) => lines.into_iter().map(|l| l.text).collect(),
                    None => text.lines().map(str::to_string).collect(),
                };
                let lines: Vec<(String, String, String)> = raw
                    .into_iter()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .map(|l| {
                        let folded = words(&l).join(" ");
                        let key = sounds(&l);
                        (l, folded, key)
                    })
                    .collect();
                let all = lines.iter().map(|l| format!(" {}", l.1)).collect();
                let all_keys = lines.iter().map(|l| format!(" {}", l.2)).collect();
                (!lines.is_empty()).then_some(Song {
                    id: s.id,
                    lines,
                    all,
                    all_keys,
                })
            })
            .collect();
        LyricsIndex { songs }
    }

    pub fn len(&self) -> usize {
        self.songs.len()
    }

    /// Roughly how much memory the text takes.
    #[cfg(feature = "devtools")]
    pub fn bytes(&self) -> usize {
        self.songs
            .iter()
            .map(|s| {
                s.all.len()
                    + s.all_keys.len()
                    + s.lines
                        .iter()
                        .map(|(a, b, c)| a.len() + b.len() + c.len())
                        .sum::<usize>()
            })
            .sum()
    }

    /// Songs whose lyrics have the query as a phrase (best: as written,
    /// then by sound), or all its words somewhere (next); at most `limit`.
    /// Needs 3 letters or more.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let q = words(query);
        let phrase = q.join(" ");
        if phrase.chars().count() < 3 {
            return Vec::new();
        }
        let q_keys: Vec<String> = q
            .iter()
            .map(|w| sound_key(w))
            .filter(|k| !k.is_empty())
            .collect();
        let key_phrase = q_keys.join(" ");
        // " word", " sound": a word that starts with each.
        let starts: Vec<(String, String)> = q
            .iter()
            .enumerate()
            .map(|(i, w)| {
                (
                    format!(" {w}"),
                    format!(" {}", q_keys.get(i).cloned().unwrap_or_default()),
                )
            })
            .collect();
        // Typed in English: show Punjabi and Hindi lines in Latin letters.
        let latin_query = !has_indic(query);
        let show = |line: &str| {
            if latin_query && has_indic(line) {
                line_to_latin(line)
            } else {
                line.to_string()
            }
        };
        let mut hits: Vec<(u8, Hit)> = Vec::new();
        for song in &self.songs {
            if let Some((line, _, _)) = song
                .lines
                .iter()
                .find(|(_, f, _)| contains_phrase(f, &phrase))
            {
                hits.push((
                    3,
                    Hit {
                        id: song.id,
                        line: show(line),
                    },
                ));
                continue;
            }
            if !key_phrase.is_empty()
                && let Some((line, _, _)) = song
                    .lines
                    .iter()
                    .find(|(_, _, k)| contains_phrase(k, &key_phrase))
            {
                hits.push((
                    2,
                    Hit {
                        id: song.id,
                        line: show(line),
                    },
                ));
                continue;
            }
            if q.len() > 1
                && starts.iter().all(|(w, k)| {
                    song.all.contains(w.as_str())
                        || (k.len() > 1 && song.all_keys.contains(k.as_str()))
                })
            {
                let first = song.lines.iter().find(|(_, f, key)| {
                    f.split(' ').any(|x| x.starts_with(q[0].as_str()))
                        || q_keys
                            .first()
                            .is_some_and(|k| key.split(' ').any(|x| x.starts_with(k.as_str())))
                });
                hits.push((
                    1,
                    Hit {
                        id: song.id,
                        line: first.map(|l| show(&l.0)).unwrap_or_default(),
                    },
                ));
            }
        }
        hits.sort_by_key(|h| std::cmp::Reverse(h.0));
        hits.into_iter().take(limit).map(|(_, h)| h).collect()
    }
}

/// `phrase` at word starts in `line` (both folded): "love" in "i love you"
/// and "lovely day", not in "glove".
fn contains_phrase(line: &str, phrase: &str) -> bool {
    line.match_indices(phrase)
        .any(|(i, _)| i == 0 || line.as_bytes()[i - 1] == b' ')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(songs: &[(i64, &str)]) -> LyricsIndex {
        LyricsIndex::build(
            songs
                .iter()
                .map(|(id, text)| Source {
                    id: *id,
                    path: PathBuf::from("/nonexistent/x.m4a"),
                    cached: None,
                    tags: Some(text.to_string()),
                })
                .collect(),
        )
    }

    #[test]
    fn finds_phrases_and_words() {
        let idx = index(&[
            (
                1,
                "[00:01.00]Hello from the other side\n[00:05.00]I must have called",
            ),
            (2, "Is it me you're looking for?\nHello, hello"),
            (3, "Nothing here"),
        ]);
        let hits = idx.search("other side", 10);
        assert_eq!(hits.iter().map(|h| h.id).collect::<Vec<_>>(), [1]);
        assert_eq!(hits[0].line, "Hello from the other side");
        // Punctuation and case don't matter; phrase matches come first.
        let hello = idx.search("HELLO", 10);
        assert_eq!(hello.len(), 2);
        // All the words, not as a phrase.
        assert_eq!(
            idx.search("called hello", 10)
                .iter()
                .map(|h| h.id)
                .collect::<Vec<_>>(),
            [1]
        );
        // Word starts only, and at least three letters.
        assert!(idx.search("ther", 10).is_empty());
        assert!(idx.search("he", 10).is_empty());
    }

    #[test]
    fn punjabi_and_hindi_typed_in_english() {
        let idx = index(&[
            (1, "ਸਾਡੇ ਤਾਂ ਦੋ ਹੀ ਨੇ mode\nਤੇਰੇ ਨਾਲ ਪਿਆਰ"),
            (2, "मैं तुझसे प्यार करता हूँ"),
        ]);
        // As people type it, in their own spelling.
        let hit = idx.search("saadey tan do", 10);
        assert_eq!(hit.iter().map(|h| h.id).collect::<Vec<_>>(), [1]);
        assert_eq!(hit[0].line, "Saade taan do hi ne mode");
        assert_eq!(
            idx.search("pyar karta", 10)
                .iter()
                .map(|h| h.id)
                .collect::<Vec<_>>(),
            [2]
        );
        let both = idx.search("pyaar", 10);
        assert_eq!(both.len(), 2);
        // Searching in the script itself still works.
        assert_eq!(
            idx.search("ਤੇਰੇ ਨਾਲ", 10)
                .iter()
                .map(|h| h.id)
                .collect::<Vec<_>>(),
            [1]
        );
    }

    #[test]
    fn songs_without_lyrics_cost_nothing() {
        assert_eq!(index(&[(1, ""), (2, "  \n ")]).len(), 0);
    }
}
