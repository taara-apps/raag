//! Library tidy-up: every song goes to `<Album Artist>/<Album>/<NN> <Title>.ext`
//! (the layout gytmdl already uses), named from its tags. Lyrics files and
//! folder covers come along, emptied folders are removed, and play counts,
//! favourites and lyrics stay attached because rows are updated in place.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::Library;
use super::db::{Db, TrackRow};
use crate::smart::names;

pub struct Move {
    pub id: i64,
    pub from: PathBuf,
    pub to: PathBuf,
}

/// Tags missing from a file that its path tells us.
pub struct TagFix {
    pub path: PathBuf,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
}

pub struct Plan {
    pub base: PathBuf,
    pub moves: Vec<Move>,
    pub fixes: Vec<TagFix>,
    pub in_place: usize,
}

pub enum Event {
    Progress {
        done: usize,
        total: usize,
    },
    Done {
        /// Where each song was, and where it is now.
        moved: Vec<(PathBuf, PathBuf)>,
        tagged: usize,
        errors: Vec<String>,
    },
}

/// Folder and file names that work everywhere (phones, FAT drives, Windows),
/// matching how gytmdl cleans names.
pub fn safe(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if "\\/:*?\"<>|\0".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let t = cleaned
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' ']);
    let t: String = t.chars().take(120).collect();
    if t.is_empty() { "Unknown".into() } else { t }
}

/// `main_artist` (track id → name) files collaborations under their main
/// artist; leave it empty to use the album artist exactly as tagged.
pub fn plan(
    rows: &[TrackRow],
    base: &Path,
    roots: &[PathBuf],
    main_artist: &HashMap<i64, String>,
) -> Plan {
    let mut fixes = Vec::new();
    let mut rows: Vec<&TrackRow> = rows
        .iter()
        .filter(|r| {
            roots
                .iter()
                .any(|root| Path::new(&r.path).starts_with(root))
        })
        .collect();
    // Stable: the same library always gives the same plan.
    rows.sort_by(|a, b| a.path.cmp(&b.path));

    // First where each song would ideally go...
    let mut wanted: Vec<(i64, PathBuf, PathBuf, String, String)> = Vec::new();
    for r in rows {
        let from = PathBuf::from(&r.path);
        let root = roots
            .iter()
            .find(|root| from.starts_with(root))
            .cloned()
            .unwrap_or_default();
        let guess = names::guess_from_path(&from, &root);
        let present = |s: &Option<String>| {
            s.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let title = present(&r.title);
        let artist = present(&r.artist);
        let album = present(&r.album);
        if title.is_none() || artist.is_none() || album.is_none() {
            let fix = TagFix {
                path: from.clone(),
                title: title
                    .is_none()
                    .then(|| guess.title.clone())
                    .filter(|t| !t.is_empty()),
                artist: artist.is_none().then(|| guess.artist.clone()).flatten(),
                album: album.is_none().then(|| guess.album.clone()).flatten(),
            };
            if fix.title.is_some() || fix.artist.is_some() || fix.album.is_some() {
                fixes.push(fix);
            }
        }
        let title = title.unwrap_or_else(|| guess.title.clone());
        let folder_artist = main_artist
            .get(&r.id)
            .cloned()
            .or(present(&r.album_artist))
            .or(artist)
            .or(guess.artist.clone())
            .unwrap_or_else(|| "Unknown Artist".into());
        // Singles get a folder named after the song, like gytmdl does.
        let album = album
            .or(guess.album.clone())
            .unwrap_or_else(|| title.clone());
        let ext = from
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("m4a")
            .to_lowercase();
        let stem = match r.track_no.filter(|n| *n > 0) {
            Some(n) => format!("{n:02} {}", safe(&title)),
            None => safe(&title),
        };
        let dir = base.join(safe(&folder_artist)).join(safe(&album));
        wanted.push((r.id, from, dir, stem, ext));
    }

    // ...then songs already in place keep their spot, and every other file
    // on disk that isn't moving is off limits. A copy aiming at a taken
    // name gets "Title (2).m4a"; nothing is ever overwritten.
    let target = |dir: &Path, stem: &str, ext: &str| dir.join(format!("{stem}.{ext}"));
    let staying: HashSet<PathBuf> = wanted
        .iter()
        .filter(|(_, from, dir, stem, ext)| &target(dir, stem, ext) == from)
        .map(|w| w.1.clone())
        .collect();
    let moving: HashSet<PathBuf> = wanted
        .iter()
        .map(|w| w.1.clone())
        .filter(|f| !staying.contains(f))
        .collect();
    let mut taken = staying.clone();
    let mut moves = Vec::new();
    for (id, from, dir, stem, ext) in wanted {
        if staying.contains(&from) {
            continue;
        }
        let mut to = target(&dir, &stem, &ext);
        let mut n = 2;
        while taken.contains(&to) || (to.exists() && !moving.contains(&to)) {
            to = dir.join(format!("{stem} ({n}).{ext}"));
            n += 1;
        }
        taken.insert(to.clone());
        moves.push(Move { id, from, to });
    }
    Plan {
        base: base.to_path_buf(),
        moves,
        fixes,
        in_place: staying.len(),
    }
}

/// Everything `moved` back to where it was. Songs that have since gone
/// somewhere else stay there.
pub fn plan_back(rows: &[TrackRow], base: &Path, moved: &[(PathBuf, PathBuf)]) -> Plan {
    let ids: HashMap<&str, i64> = rows.iter().map(|r| (r.path.as_str(), r.id)).collect();
    Plan {
        base: base.to_path_buf(),
        moves: moved
            .iter()
            .filter_map(|(was, is)| {
                Some(Move {
                    id: *ids.get(is.to_str()?)?,
                    from: is.clone(),
                    to: was.clone(),
                })
            })
            .collect(),
        fixes: Vec::new(),
        in_place: 0,
    }
}

/// Track id → the artist whose folder it belongs in: the first album artist,
/// spelled the way the library spells them, so "Billa Sonipat Ala & Deepty"
/// and "Billa Sonipat Aala" both land in "Billa Sonipat Ala".
pub fn main_artists(lib: &Library) -> HashMap<i64, String> {
    let close = |a: &str, b: &str| {
        let (a, b) = (names::key(a), names::key(b));
        a == b || names::levenshtein(&a, &b) <= 1
    };
    lib.tracks
        .iter()
        .filter_map(|t| {
            let first = t
                .album_artist
                .as_deref()
                .and_then(|a| names::split_artists(a).into_iter().next());
            let name = match first {
                Some(a) => t
                    .artists
                    .iter()
                    .find(|c| close(c, &a))
                    .cloned()
                    .unwrap_or(a),
                None => t.primary_artist().to_string(),
            };
            (!name.is_empty()).then_some((t.id, name))
        })
        .collect()
}

const COVERS: [&str; 6] = [
    "cover.jpg",
    "cover.png",
    "folder.jpg",
    "folder.png",
    "front.jpg",
    "front.png",
];

/// Runs on a worker thread with its own database connection.
pub fn apply(plan: Plan, fix_tags: bool, db_path: PathBuf, tx: async_channel::Sender<Event>) {
    let mut errors = Vec::new();
    let mut tagged = 0;
    let db = match Db::open(&db_path) {
        Ok(db) => db,
        Err(e) => {
            let _ = tx.send_blocking(Event::Done {
                moved: Vec::new(),
                tagged: 0,
                errors: vec![e.to_string()],
            });
            return;
        }
    };
    let total = plan.moves.len() + if fix_tags { plan.fixes.len() } else { 0 };
    let mut done = 0;
    if fix_tags {
        for f in &plan.fixes {
            match write_tags(f) {
                Ok(()) => tagged += 1,
                Err(e) => errors.push(format!("{}: {e}", file_name(&f.path))),
            }
            done += 1;
            let _ = tx.send_blocking(Event::Progress { done, total });
        }
    }

    // Songs sitting where another song is headed step aside first (file
    // and database row together), so chains and swaps never collide.
    let targets: HashSet<&PathBuf> = plan.moves.iter().map(|m| &m.to).collect();
    let mut staged: HashMap<i64, PathBuf> = HashMap::new();
    for m in plan.moves.iter().filter(|m| targets.contains(&m.from)) {
        let tmp = m.from.with_file_name(format!(".raag-move-{}", m.id));
        if !tmp.exists() && std::fs::rename(&m.from, &tmp).is_ok() {
            let _ = db.move_track(m.id, &m.from.to_string_lossy(), &tmp.to_string_lossy());
            // Its lyrics step aside too, or two songs trading places would
            // leave one of them with the other's.
            let lrc = m.from.with_extension("lrc");
            if lrc.exists() {
                let _ = std::fs::rename(&lrc, lyrics_aside(&tmp));
            }
            staged.insert(m.id, tmp);
        }
    }
    let mut moved = Vec::new();
    let mut old_dirs: HashMap<PathBuf, HashSet<PathBuf>> = HashMap::new();
    for m in &plan.moves {
        let src = staged.get(&m.id).unwrap_or(&m.from);
        let result = if m.to.exists() {
            Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "another file is already there",
            ))
        } else {
            m.to.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|_| move_file(src, &m.to))
        };
        if let Err(e) = result {
            if src != &m.from && std::fs::rename(src, &m.from).is_ok() {
                let _ = db.move_track(m.id, &src.to_string_lossy(), &m.from.to_string_lossy());
                let (aside, home) = (lyrics_aside(src), m.from.with_extension("lrc"));
                if aside.exists() && !home.exists() {
                    let _ = std::fs::rename(aside, home);
                }
            }
            errors.push(format!("{}: {e}", file_name(&m.from)));
            continue;
        }
        moved.push((m.from.clone(), m.to.clone()));
        let (old, new) = (src.to_string_lossy(), m.to.to_string_lossy());
        if let Err(e) = db.move_track(m.id, &old, &new) {
            errors.push(format!("{}: {e}", file_name(&m.to)));
        }
        let lrc = if src == &m.from {
            m.from.with_extension("lrc")
        } else {
            lyrics_aside(src)
        };
        // Never over lyrics that are already there.
        let lrc_to = m.to.with_extension("lrc");
        if lrc.exists() && !lrc_to.exists() {
            let _ = move_file(&lrc, &lrc_to);
        } else if src != &m.from && !m.from.with_extension("lrc").exists() {
            // Somebody else's are there: leave these where they were.
            let _ = std::fs::rename(&lrc, m.from.with_extension("lrc"));
        }
        if let (Some(a), Some(b)) = (m.from.parent(), m.to.parent()) {
            old_dirs
                .entry(a.to_path_buf())
                .or_default()
                .insert(b.to_path_buf());
        }
        done += 1;
        let _ = tx.send_blocking(Event::Progress { done, total });
    }

    // Folder art follows its songs when they all went to one place; then
    // remove folders left empty, walking up to the library base.
    for (dir, targets) in &old_dirs {
        if targets.len() == 1 && !has_audio(dir) {
            let target = targets.iter().next().expect("one target");
            for name in COVERS {
                let (a, b) = (dir.join(name), target.join(name));
                if a.exists() && !b.exists() {
                    let _ = move_file(&a, &b);
                }
            }
        }
        let mut d = dir.as_path();
        while d.starts_with(&plan.base) && d != plan.base && std::fs::remove_dir(d).is_ok() {
            let Some(p) = d.parent() else { break };
            d = p;
        }
    }
    let _ = tx.send_blocking(Event::Done {
        moved,
        tagged,
        errors,
    });
}

/// Where a song's lyrics wait while it does, next to `tmp`.
fn lyrics_aside(tmp: &Path) -> PathBuf {
    let mut name = tmp.as_os_str().to_owned();
    name.push(".lrc");
    name.into()
}

/// Move a file to where there is none, to another disk too. When that
/// fails, the file is still where it was and there's no half of it at `to`.
pub(super) fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let moved = std::fs::copy(from, to).and_then(|_| std::fs::remove_file(from));
    if moved.is_err() && from.exists() {
        let _ = std::fs::remove_file(to);
    }
    moved
}

fn has_audio(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|rd| rd.flatten().any(|e| super::scanner::is_audio(&e.path())))
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Fills in only what's missing; existing tags are never changed (and
/// everything else in the file is kept, see `tags`).
fn write_tags(f: &TagFix) -> Result<(), String> {
    use super::tags::{self, Changes, Field};
    let now = tags::read(&f.path)?;
    let fields = [
        (Field::Title, &f.title),
        (Field::Artist, &f.artist),
        (Field::Album, &f.album),
    ]
    .into_iter()
    .filter_map(|(field, v)| Some((field, v.clone()?)))
    .filter(|(field, _)| now.get(*field).is_empty())
    .collect();
    let changes = Changes {
        fields,
        cover: None,
    };
    if !changes.is_empty() {
        tags::apply(&f.path, &changes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i64, path: &str, title: &str, artist: &str, album: &str, n: u32) -> TrackRow {
        TrackRow {
            id,
            path: path.into(),
            title: Some(title.into()),
            artist: Some(artist.into()),
            album: Some(album.into()),
            track_no: Some(n),
            ..Default::default()
        }
    }

    #[test]
    fn apply_moves_files_and_keeps_history() {
        let base = std::env::temp_dir().join(format!("raag-organize-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let messy = base.join("messy folder");
        std::fs::create_dir_all(&messy).unwrap();
        for f in ["a.m4a", "a.lrc", "cover.jpg"] {
            std::fs::write(messy.join(f), f).unwrap();
        }
        let db_path = base.join("test.db");
        let db = Db::open(&db_path).unwrap();
        let a = messy.join("a.m4a").to_string_lossy().into_owned();
        let id = db
            .upsert(&row(0, &a, "Song", "Artist", "Album", 3))
            .unwrap();
        db.set_fav(&a, true, 1);

        let rows = db.load_tracks().unwrap();
        let p = plan(&rows, &base, std::slice::from_ref(&base), &HashMap::new());
        assert_eq!(p.moves.len(), 1);
        let (tx, rx) = async_channel::unbounded();
        apply(p, false, db_path.clone(), tx);
        let mut done = None;
        while let Ok(ev) = rx.try_recv() {
            if let Event::Done { moved, errors, .. } = ev {
                done = Some((moved, errors));
            }
        }
        let new = base.join("Artist/Album/03 Song.m4a");
        let moved = vec![(PathBuf::from(&a), new.clone())];
        assert_eq!(done, Some((moved.clone(), vec![])));
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "a.m4a");
        assert!(new.with_extension("lrc").exists());
        assert!(base.join("Artist/Album/cover.jpg").exists());
        assert!(!messy.exists(), "emptied folder is removed");
        let rows = db.load_tracks().unwrap();
        assert_eq!(
            (rows[0].id, rows[0].path.as_str()),
            (id, new.to_str().unwrap())
        );
        assert_eq!(db.load_favs(), vec![new.to_string_lossy().into_owned()]);

        // Undo: all of it back, folders too.
        let gone = (base.join("was.m4a"), base.join("somewhere else.m4a"));
        let p = plan_back(&rows, &base, &[moved[0].clone(), gone]);
        assert_eq!(p.moves.len(), 1);
        let (tx, rx) = async_channel::unbounded();
        apply(p, false, db_path, tx);
        while rx.try_recv().is_ok() {}
        for f in ["a.m4a", "a.lrc", "cover.jpg"] {
            assert_eq!(std::fs::read_to_string(messy.join(f)).unwrap(), f);
        }
        assert!(!base.join("Artist").exists());
        assert_eq!(db.load_favs(), vec![a.clone()]);
        assert_eq!(db.load_tracks().unwrap()[0].path, a);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_song_that_could_not_go_back_can_later() {
        let base = std::env::temp_dir().join(format!("raag-organize-back-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("new")).unwrap();
        let db_path = base.join("test.db");
        let db = Db::open(&db_path).unwrap();
        let mut moved = Vec::new();
        for n in ["1.m4a", "2.m4a"] {
            let (was, is) = (base.join(n), base.join("new").join(n));
            std::fs::write(&is, n).unwrap();
            db.upsert(&row(0, is.to_str().unwrap(), n, "Artist", "Album", 1))
                .unwrap();
            moved.push((was, is));
        }
        let undo = || {
            let p = plan_back(&db.load_tracks().unwrap(), &base, &moved);
            let (tx, rx) = async_channel::unbounded();
            apply(p, false, db_path.clone(), tx);
            std::iter::from_fn(|| rx.try_recv().ok())
                .find_map(|ev| match ev {
                    Event::Done { moved, errors, .. } => Some((moved.len(), errors.len())),
                    _ => None,
                })
                .unwrap()
        };
        // Somebody put a file where the first one was.
        std::fs::write(&moved[0].0, "theirs").unwrap();
        assert_eq!(undo(), (1, 1));
        assert_eq!(std::fs::read_to_string(&moved[0].0).unwrap(), "theirs");
        assert_eq!(std::fs::read_to_string(&moved[0].1).unwrap(), "1.m4a");
        std::fs::remove_file(&moved[0].0).unwrap();
        assert_eq!(undo(), (1, 0), "only the one that was left");
        assert_eq!(std::fs::read_to_string(&moved[0].0).unwrap(), "1.m4a");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A copy aimed at a song that's already in place must not replace it,
    /// and a song moving into a spot another song is leaving must not clash.
    #[test]
    fn never_overwrites_and_handles_chains() {
        let base = std::env::temp_dir().join(format!("raag-organize-chain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let put = |rel: &str, body: &str| {
            let p = base.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, body).unwrap();
            p.to_string_lossy().into_owned()
        };
        // In place, and a stray copy of it that sorts first.
        let kept = put("X/Song/01 Song.m4a", "original");
        let copy = put("A copy/01 Song.m4a", "copy");
        // Chain: "Old" is where "New" belongs, and "Old" itself moves on.
        let leaving = put("Y/Two/01 One.m4a", "one");
        let arriving = put("B/01 One.m4a", "two");
        let db_path = base.join("test.db");
        let db = Db::open(&db_path).unwrap();
        let id_kept = db.upsert(&row(0, &kept, "Song", "X", "Song", 1)).unwrap();
        db.upsert(&row(0, &copy, "Song", "X", "Song", 1)).unwrap();
        let id_leaving = db.upsert(&row(0, &leaving, "One", "Y", "One", 1)).unwrap();
        let id_arriving = db.upsert(&row(0, &arriving, "One", "Y", "Two", 1)).unwrap();

        let p = plan(
            &db.load_tracks().unwrap(),
            &base,
            std::slice::from_ref(&base),
            &HashMap::new(),
        );
        assert_eq!(p.in_place, 1);
        let (tx, rx) = async_channel::unbounded();
        apply(p, false, db_path, tx);
        while let Ok(ev) = rx.try_recv() {
            if let Event::Done { errors, .. } = ev {
                assert!(errors.is_empty(), "{errors:?}");
            }
        }
        let read = |rel: &str| std::fs::read_to_string(base.join(rel)).unwrap();
        assert_eq!(read("X/Song/01 Song.m4a"), "original");
        assert_eq!(read("X/Song/01 Song (2).m4a"), "copy");
        assert_eq!(read("Y/One/01 One.m4a"), "one");
        assert_eq!(read("Y/Two/01 One.m4a"), "two");
        let rows = db.load_tracks().unwrap();
        let path_of = |id: i64| rows.iter().find(|r| r.id == id).unwrap().path.clone();
        assert_eq!(path_of(id_kept), kept);
        assert_eq!(
            path_of(id_leaving),
            base.join("Y/One/01 One.m4a").to_string_lossy()
        );
        assert_eq!(
            path_of(id_arriving),
            base.join("Y/Two/01 One.m4a").to_string_lossy()
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn songs_trading_places_keep_their_own_lyrics() {
        let base = std::env::temp_dir().join(format!("raag-organize-lrc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let (a, b) = (base.join("a.m4a"), base.join("b.m4a"));
        let db_path = base.join("test.db");
        let db = Db::open(&db_path).unwrap();
        let mut moves = Vec::new();
        for (from, to, who) in [(&a, &b, "a"), (&b, &a, "b")] {
            std::fs::write(from, who).unwrap();
            std::fs::write(from.with_extension("lrc"), who).unwrap();
            let path = from.to_string_lossy();
            let id = db.upsert(&row(0, &path, who, "X", "Y", 1)).unwrap();
            moves.push(Move {
                id,
                from: from.clone(),
                to: to.clone(),
            });
        }
        let plan = Plan {
            base: base.clone(),
            moves,
            fixes: vec![],
            in_place: 0,
        };
        let (tx, _rx) = async_channel::unbounded();
        apply(plan, false, db_path, tx);
        let read = |p: &Path| std::fs::read_to_string(p).unwrap();
        for (at, who) in [(&b, "a"), (&a, "b")] {
            assert_eq!(read(at), who);
            assert_eq!(read(&at.with_extension("lrc")), who, "its own lyrics");
        }
        assert_eq!(
            std::fs::read_dir(&base)
                .unwrap()
                .flatten()
                .filter(|e| { e.file_name().to_string_lossy().starts_with(".raag") })
                .count(),
            0
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn names_are_safe() {
        assert_eq!(safe("Bacthafu*up"), "Bacthafu_up");
        assert_eq!(safe("AC/DC"), "AC_DC");
        assert_eq!(safe("  ...hidden. "), "hidden");
        assert_eq!(safe(""), "Unknown");
    }

    #[test]
    fn plans_moves_and_skips_tidy_files() {
        let base = PathBuf::from("/nonexistent/Music");
        let rows = [
            row(
                1,
                "/nonexistent/Music/Karan Aujla/Hukam/01 Hukam.m4a",
                "Hukam",
                "Karan Aujla",
                "Hukam",
                1,
            ),
            row(
                2,
                "/nonexistent/Music/random.mp3",
                "Wavy",
                "Karan Aujla",
                "Wavy",
                1,
            ),
            row(
                3,
                "/nonexistent/Music/copy.mp3",
                "Wavy",
                "Karan Aujla",
                "Wavy",
                1,
            ),
            row(4, "/elsewhere/x.mp3", "X", "Y", "Z", 1),
        ];
        let p = plan(&rows, &base, std::slice::from_ref(&base), &HashMap::new());
        assert_eq!(p.in_place, 1);
        assert_eq!(p.moves.len(), 2);
        let targets: Vec<_> = p
            .moves
            .iter()
            .map(|m| m.to.to_string_lossy().into_owned())
            .collect();
        assert!(targets.contains(&"/nonexistent/Music/Karan Aujla/Wavy/01 Wavy.mp3".to_string()));
        assert!(
            targets.contains(&"/nonexistent/Music/Karan Aujla/Wavy/01 Wavy (2).mp3".to_string())
        );
    }
}
