//! Playlists as standard `.m3u8` files (UTF-8 M3U), so other players can
//! read them: a `#EXTM3U` header, the playlist's name (`#PLAYLIST:`), and
//! each song as `#EXTINF:seconds,Artist - Title` then its path.

use std::path::{Path, PathBuf};

/// A song as a playlist file lists it.
pub struct Entry<'a> {
    pub path: &'a str,
    pub title: &'a str,
    pub artist: &'a str,
    pub duration_ms: u64,
}

/// The text of a playlist file.
pub fn write(name: &str, entries: &[Entry]) -> String {
    let mut out = String::from("#EXTM3U\n");
    out.push_str(&format!("#PLAYLIST:{}\n", one_line(name)));
    for e in entries {
        let what = if e.artist.is_empty() {
            one_line(e.title)
        } else {
            format!("{} - {}", one_line(e.artist), one_line(e.title))
        };
        out.push_str(&format!(
            "#EXTINF:{},{what}\n{}\n",
            e.duration_ms / 1000,
            e.path
        ));
    }
    out
}

fn one_line(s: &str) -> String {
    s.replace(['\n', '\r'], " ")
}

/// A playlist file read back: its name (if it says) and its songs' paths,
/// relative ones taken from the file's own folder. Comments, blank lines
/// and web addresses are skipped.
pub fn parse(text: &str, dir: &Path) -> (Option<String>, Vec<String>) {
    let mut name = None;
    let mut paths = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        if let Some(n) = line.strip_prefix("#PLAYLIST:") {
            name = Some(n.trim().to_string()).filter(|n| !n.is_empty());
            continue;
        }
        if line.starts_with('#') || line.contains("://") && !line.starts_with("file://") {
            continue;
        }
        let path = match line.strip_prefix("file://") {
            Some(p) => PathBuf::from(percent_decode(p)),
            None => PathBuf::from(line),
        };
        let path = if path.is_absolute() {
            path
        } else {
            dir.join(path)
        };
        paths.push(path.to_string_lossy().into_owned());
    }
    (name, paths)
}

/// "%20" and friends in file:// lines.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(b) = u8::from_str_radix(&s[i + 1..(i + 3).min(s.len())], 16)
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A file name for a playlist called `name` (characters file systems
/// dislike replaced), without the extension.
pub fn file_stem(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let s = s.trim().trim_start_matches('.').to_string();
    if s.is_empty() { "Playlist".into() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_reads_back() {
        let entries = [
            Entry {
                path: "/music/Karan Aujla/Softly.m4a",
                title: "Softly",
                artist: "Karan Aujla",
                duration_ms: 192_400,
            },
            Entry {
                path: "/music/ਪੰਜਾਬੀ/ਗੀਤ.flac",
                title: "ਗੀਤ",
                artist: "",
                duration_ms: 61_000,
            },
        ];
        let text = write("Evening\\nRagas", &entries);
        assert!(text.starts_with("#EXTM3U\n#PLAYLIST:Evening"));
        assert!(text.contains("#EXTINF:192,Karan Aujla - Softly\n/music/Karan Aujla/Softly.m4a\n"));
        let (name, paths) = parse(&text, Path::new("/elsewhere"));
        assert_eq!(name.as_deref(), Some("Evening\\nRagas"));
        assert_eq!(
            paths,
            ["/music/Karan Aujla/Softly.m4a", "/music/ਪੰਜਾਬੀ/ਗੀਤ.flac"]
        );
    }

    #[test]
    fn reads_other_players_files() {
        let text = "\u{feff}#EXTM3U\r\n#EXTINF:200,Someone - Song\r\nAlbum/01 Song.mp3\r\n\
                    \r\nfile:///music/My%20Song.ogg\nhttps://radio.example/stream\n# a note\n";
        let (name, paths) = parse(text, Path::new("/home/me/Music"));
        assert_eq!(name, None);
        assert_eq!(
            paths,
            ["/home/me/Music/Album/01 Song.mp3", "/music/My Song.ogg"]
        );
    }

    #[test]
    fn safe_file_names() {
        assert_eq!(file_stem("Rock/Roll: Best?"), "Rock_Roll_ Best_");
        assert_eq!(file_stem("..hidden"), "hidden");
        assert_eq!(file_stem("  "), "Playlist");
    }
}
