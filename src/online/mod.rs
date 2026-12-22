//! Music from an add-on: search, browse, play and download from somewhere
//! else, by talking to a program the person installed (`addon`). Raag itself
//! knows no such place.

pub mod addon;

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use crate::library::{Track, scanner};

pub use addon::Addon;

/// A song as the add-on describes it.
#[derive(Clone, Debug)]
pub struct Song {
    pub video_id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub duration_ms: u64,
    pub thumb: Option<String>,
}

#[derive(Clone, Debug)]
pub struct AlbumRef {
    pub browse_id: String,
    pub title: String,
    pub artist: String,
    pub year: Option<String>,
    pub thumb: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ArtistRef {
    pub browse_id: String,
    pub name: String,
    pub thumb: Option<String>,
}

#[derive(Clone, Debug)]
pub struct PlaylistRef {
    pub id: String,
    pub title: String,
}

/// An album, playlist or Liked Songs: a titled list of songs.
#[derive(Clone, Debug)]
pub struct Collection {
    pub title: String,
    pub subtitle: String,
    pub thumb: Option<String>,
    pub songs: Vec<Song>,
}

pub struct SearchResults {
    pub songs: Vec<Song>,
    pub albums: Vec<AlbumRef>,
    pub artists: Vec<ArtistRef>,
}

pub struct ArtistPage {
    pub name: String,
    pub thumb: Option<String>,
    pub songs: Vec<Song>,
    pub albums: Vec<AlbumRef>,
}

/// An add-on's IDs (songs, albums, artists, playlists) are short and only
/// letters, digits, `-` and `_`. Anything else is dropped rather than used in
/// a file name.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn id(v: &Value, k: &str) -> Option<String> {
    opt(v, k).filter(|x| valid_id(x))
}

fn s(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn flag(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool).unwrap_or(false)
}

fn opt(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| match x {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

fn list<T>(v: &Value, k: &str, f: impl Fn(&Value) -> Option<T>) -> Vec<T> {
    v.get(k)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(f).collect())
        .unwrap_or_default()
}

fn song(v: &Value) -> Option<Song> {
    Some(Song {
        video_id: id(v, "videoId")?,
        title: s(v, "title"),
        artists: list(v, "artists", |a| a.as_str().map(str::to_string)),
        album: opt(v, "album"),
        duration_ms: v.get("duration").and_then(Value::as_u64).unwrap_or(0) * 1000,
        thumb: opt(v, "thumb"),
    })
}

fn album_ref(v: &Value) -> Option<AlbumRef> {
    Some(AlbumRef {
        browse_id: id(v, "browseId")?,
        title: s(v, "title"),
        artist: s(v, "artist"),
        year: opt(v, "year"),
        thumb: opt(v, "thumb"),
    })
}

fn collection(v: &Value, subtitle: String) -> Collection {
    Collection {
        title: s(v, "title"),
        subtitle,
        thumb: opt(v, "thumb"),
        songs: list(v, "tracks", song),
    }
}

impl Song {
    pub fn track(&self) -> Track {
        Track::online(
            &self.video_id,
            &self.title,
            self.artists.clone(),
            self.album.clone(),
            self.duration_ms,
        )
    }
}

/// A login the add-on can use, as it lists them.
#[derive(Clone, Debug, PartialEq)]
pub struct Login {
    /// What the setting saves.
    pub key: String,
    pub name: String,
}

/// The add-on's own version, as it reports it.
#[derive(Debug, PartialEq)]
pub struct Version {
    pub version: String,
    /// It updated itself, and can go back to what it came with.
    pub updated: bool,
}

/// How to start an add-on: which one, whose login, and where it may keep
/// things it can make again.
#[derive(Clone)]
pub struct Launch {
    pub addon: Addon,
    /// None works without an account; an empty string lets the add-on pick.
    pub login: Option<String>,
    pub cache_dir: PathBuf,
}

impl Launch {
    fn blocking(&self, cmd: &str) -> Result<Value, String> {
        Helper::new(self.clone()).call(cmd, Value::Null)
    }

    /// The logins it could use. Blocking.
    pub fn logins(&self) -> Result<Vec<Login>, String> {
        let v = self.blocking("logins")?;
        Ok(list(&v, "logins", |l| {
            Some(Login {
                key: opt(l, "key")?,
                name: opt(l, "name")?,
            })
        }))
    }

    /// Hand it an exported login (a cookies.txt). It keeps its own copy.
    /// Returns the login's key. Blocking.
    pub fn login_file(&self, file: &std::path::Path) -> Result<String, String> {
        let v = Helper::new(self.clone()).call("login_file", json!({ "path": file }))?;
        opt(&v, "key").ok_or_else(|| "it didn’t take the file".to_string())
    }

    /// Which version it is. Blocking.
    pub fn version(&self) -> Result<Version, String> {
        let v = self.blocking("version")?;
        Ok(Version {
            version: s(&v, "version"),
            updated: flag(&v, "updated"),
        })
    }

    /// What there is to update, in its own words (empty when nothing is).
    /// Only ever when the person asks. Blocking.
    pub fn newer(&self) -> Result<String, String> {
        Ok(s(&self.blocking("newer")?, "newer"))
    }

    /// Let it update itself: only ever when the person asks. Blocking.
    /// Returns the version, and whether it's a new one.
    pub fn update(&self) -> Result<(String, bool), String> {
        let v = self.blocking("update")?;
        Ok((s(&v, "version"), flag(&v, "updated")))
    }

    /// Back to the version it came with. Blocking.
    pub fn reset(&self) -> Result<(), String> {
        self.blocking("reset").map(|_| ())
    }
}

struct Proc {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

/// How asking for a song's best version went.
#[derive(Debug, PartialEq)]
pub enum Upgrade {
    /// Downloaded, in better quality.
    Better(PathBuf),
    /// There's nothing better (or the song is gone).
    NothingBetter,
    /// What there is has another length: not the same recording.
    OtherLength,
    /// Stopped by the user.
    Cancelled,
}

/// One long-lived helper process, used from a worker thread.
pub struct Helper {
    launch: Launch,
    proc: Option<Proc>,
    next_id: u64,
}

impl Helper {
    pub fn new(launch: Launch) -> Helper {
        Helper {
            launch,
            proc: None,
            next_id: 0,
        }
    }

    fn spawn(&self) -> std::io::Result<Proc> {
        let cache = self
            .launch
            .cache_dir
            .join("addons")
            .join(&self.launch.addon.id);
        std::fs::create_dir_all(&cache)?;
        let program = &self.launch.addon.program;
        let mut cmd = std::process::Command::new(program);
        cmd.env("RAAG_CACHE_DIR", cache);
        match &self.launch.login {
            Some(key) => cmd.env("RAAG_LOGIN", key),
            None => cmd.env_remove("RAAG_LOGIN"),
        };
        if let Some(folder) = program.parent() {
            cmd.current_dir(folder);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let stdin = child.stdin.take().expect("piped");
        let stdout = BufReader::new(child.stdout.take().expect("piped"));
        Ok(Proc {
            child,
            stdin,
            stdout,
        })
    }

    /// Blocking request/response; restarts the helper if it died.
    pub fn call(&mut self, cmd: &str, arg: Value) -> Result<Value, String> {
        for attempt in 0..2 {
            if self.proc.is_none() {
                self.proc = Some(
                    self.spawn()
                        .map_err(|e| format!("{} didn’t start: {e}", self.launch.addon.name))?,
                );
            }
            self.next_id += 1;
            let line = json!({ "id": self.next_id, "cmd": cmd, "arg": arg }).to_string();
            let p = self.proc.as_mut().unwrap();
            let mut reply = String::new();
            let ok = writeln!(p.stdin, "{line}").is_ok()
                && p.stdin.flush().is_ok()
                && p.stdout.read_line(&mut reply).unwrap_or(0) > 0;
            if !ok {
                if let Some(mut p) = self.proc.take() {
                    let _ = p.child.kill();
                }
                if attempt == 0 {
                    continue;
                }
                return Err(format!("{} stopped unexpectedly", self.launch.addon.name));
            }
            let v: Value = serde_json::from_str(&reply).map_err(|e| e.to_string())?;
            return if v.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(v.get("data").cloned().unwrap_or(Value::Null))
            } else {
                Err(s(&v, "error"))
            };
        }
        unreachable!()
    }
}

impl Helper {
    /// Quit the add-on's process; the next call starts it again.
    pub fn stop(&mut self) {
        if let Some(mut p) = self.proc.take() {
            let _ = p.child.kill();
            let _ = p.child.wait();
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        if let Some(mut p) = self.proc.take() {
            let _ = p.child.kill();
        }
    }
}

struct Job {
    cmd: String,
    arg: Value,
    /// Which search this is, for searches: only the newest is still wanted.
    search: Option<u64>,
    reply: async_channel::Sender<Result<Value, String>>,
}

impl Job {
    /// A search that was typed over while it waited its turn.
    fn superseded(&self, newest: &AtomicU64) -> bool {
        self.search
            .is_some_and(|n| n != newest.load(Ordering::Relaxed))
    }
}

/// One thread running `helper`'s requests in the order they're sent.
fn worker(mut helper: Helper, newest: Arc<AtomicU64>) -> std::sync::mpsc::Sender<Job> {
    let (tx, rx) = std::sync::mpsc::channel::<Job>();
    std::thread::spawn(move || {
        loop {
            match rx.recv_timeout(std::time::Duration::from_secs(300)) {
                Ok(job) => {
                    let result = if job.superseded(&newest) {
                        Err("a newer search replaced this one".into())
                    } else {
                        helper.call(&job.cmd, job.arg)
                    };
                    let _ = job.reply.send_blocking(result);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => helper.stop(),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    tx
}

/// Async front-end: requests run one at a time on a worker thread, and
/// loading a song to play on a second one, so nothing waits for it.
#[derive(Clone)]
pub struct Source {
    pub addon: Addon,
    tx: std::sync::mpsc::Sender<Job>,
    /// Songs being loaded to play: a whole song can take a while.
    songs: std::sync::mpsc::Sender<Job>,
    /// Pictures: a page of covers mustn't hold up a search.
    pictures: std::sync::mpsc::Sender<Job>,
    /// The number of the newest search asked for.
    searches: Arc<AtomicU64>,
}

impl Source {
    /// Starts the workers; they (and the add-on's processes) stop when the
    /// last clone of this is dropped. A process only starts on its worker's
    /// first request and quits after five idle minutes.
    pub fn start(launch: Launch) -> Source {
        let searches = Arc::new(AtomicU64::new(0));
        Source {
            addon: launch.addon.clone(),
            tx: worker(Helper::new(launch.clone()), searches.clone()),
            songs: worker(Helper::new(launch.clone()), searches.clone()),
            pictures: worker(Helper::new(launch), searches.clone()),
            searches,
        }
    }

    async fn call(&self, cmd: &str, arg: Value) -> Result<Value, String> {
        Self::send(&self.tx, cmd, arg, None).await
    }

    async fn send(
        to: &std::sync::mpsc::Sender<Job>,
        cmd: &str,
        arg: Value,
        search: Option<u64>,
    ) -> Result<Value, String> {
        let (reply, rrx) = async_channel::bounded(1);
        to.send(Job {
            cmd: cmd.to_string(),
            arg,
            search,
            reply,
        })
        .map_err(|e| e.to_string())?;
        rrx.recv().await.map_err(|e| e.to_string())?
    }

    pub async fn search(&self, q: &str) -> Result<SearchResults, String> {
        let n = self.searches.fetch_add(1, Ordering::Relaxed) + 1;
        let v = Self::send(&self.tx, "search", json!(q), Some(n)).await?;
        Ok(SearchResults {
            songs: list(&v, "songs", song),
            albums: list(&v, "albums", album_ref),
            artists: list(&v, "artists", |a| {
                Some(ArtistRef {
                    browse_id: id(a, "browseId")?,
                    name: s(a, "name"),
                    thumb: opt(a, "thumb"),
                })
            }),
        })
    }

    /// The covers for these `thumb`s, which only the add-on understands: it
    /// fetches the pictures, so Raag itself connects to nobody. Each comes as
    /// (thumb, cover) as soon as it's there; the channel closes after the last.
    pub fn covers(
        &self,
        thumbs: Vec<String>,
        cover_dir: PathBuf,
    ) -> async_channel::Receiver<(String, Option<Cover>)> {
        let (tx, rx) = async_channel::unbounded();
        let pictures = self.pictures.clone();
        std::thread::spawn(move || {
            let mut seen = HashSet::new();
            let mut want = Vec::new();
            for thumb in thumbs {
                if !seen.insert(thumb.clone()) {
                    continue;
                }
                match cached_cover(&thumb, &cover_dir) {
                    Some(c) => drop(tx.send_blocking((thumb, Some(c)))),
                    None => want.push(thumb),
                }
            }
            // A folder of its own: two pages may want the same picture.
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let temp = cover_dir.join(format!("arriving-{}-{n}", std::process::id()));
            let _ = std::fs::create_dir_all(&temp);
            for some in want.chunks(COVERS_AT_ONCE) {
                // Nobody is waiting any more: the page has gone.
                if tx.is_closed() {
                    break;
                }
                let (reply, answer) = async_channel::bounded(1);
                let asked = pictures.send(Job {
                    cmd: "covers".into(),
                    arg: json!({ "thumbs": some, "dir": temp.to_string_lossy() }),
                    search: None,
                    reply,
                });
                let files = match asked.ok().and_then(|_| answer.recv_blocking().ok()) {
                    Some(Ok(v)) => v,
                    Some(Err(e)) => {
                        crate::log::warn(&format!("covers from the add-on: {e}"));
                        Value::Null
                    }
                    None => Value::Null,
                };
                for thumb in some {
                    // Only ever a file in the folder we asked for.
                    let picture = files
                        .get(thumb)
                        .and_then(Value::as_str)
                        .map(PathBuf::from)
                        .filter(|p| p.parent() == Some(temp.as_path()));
                    let cover = picture.and_then(|p| keep_cover(thumb, &p, &cover_dir));
                    let _ = tx.send_blocking((thumb.clone(), cover));
                }
            }
            let _ = std::fs::remove_dir_all(&temp);
        });
        rx
    }

    /// `covers`, waiting for all of them.
    pub async fn all_covers(
        &self,
        thumbs: Vec<String>,
        cover_dir: PathBuf,
    ) -> Vec<(String, Option<Cover>)> {
        let rx = self.covers(thumbs, cover_dir);
        let mut all = Vec::new();
        while let Ok(found) = rx.recv().await {
            all.push(found);
        }
        all
    }

    pub async fn album(&self, browse_id: &str) -> Result<Collection, String> {
        if !valid_id(browse_id) {
            return Err("that isn’t an album".into());
        }
        let v = self.call("album", json!(browse_id)).await?;
        let sub = [s(&v, "artist"), opt(&v, "year").unwrap_or_default()]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        Ok(collection(&v, sub))
    }

    /// The address of an artist's photo. Only an artist by exactly this name
    /// counts: better no photo than somebody else's.
    pub async fn artist_photo(&self, name: &str) -> Result<Option<String>, String> {
        let v = self.call("artist_photo", json!(name)).await?;
        let key = crate::smart::names::key(name);
        let found = list(&v, "artists", |a| Some((s(a, "name"), opt(a, "thumb"))));
        Ok(found
            .into_iter()
            .find(|(n, _)| crate::smart::names::key(n) == key)
            .and_then(|(_, thumb)| thumb))
    }

    pub async fn artist(&self, browse_id: &str) -> Result<ArtistPage, String> {
        if !valid_id(browse_id) {
            return Err("that isn’t an artist".into());
        }
        let v = self.call("artist", json!(browse_id)).await?;
        Ok(ArtistPage {
            name: s(&v, "name"),
            thumb: opt(&v, "thumb"),
            songs: list(&v, "songs", song),
            albums: list(&v, "albums", album_ref),
        })
    }

    pub async fn liked(&self) -> Result<Collection, String> {
        let v = self.call("liked", Value::Null).await?;
        Ok(collection(&v, format!("Your likes on {}", self.addon.name)))
    }

    pub async fn playlists(&self) -> Result<Vec<PlaylistRef>, String> {
        let v = self.call("playlists", Value::Null).await?;
        Ok(v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|p| {
                        Some(PlaylistRef {
                            id: id(p, "playlistId")?,
                            title: s(p, "title"),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    pub async fn playlist(&self, id: &str) -> Result<Collection, String> {
        if !valid_id(id) {
            return Err("that isn’t a playlist".into());
        }
        let v = self.call("playlist", json!(id)).await?;
        Ok(collection(&v, format!("Playlist on {}", self.addon.name)))
    }

    /// A song's audio, fetched into `dir` (or the copy already there) to
    /// play from disk.
    pub async fn fetch(&self, video_id: &str, dir: &Path) -> Result<PathBuf, String> {
        if !valid_id(video_id) {
            return Err("that isn’t a song".into());
        }
        let arg = json!({ "videoId": video_id, "dir": dir.to_string_lossy()  });
        let v = Self::send(&self.songs, "fetch", arg, None).await?;
        let path = PathBuf::from(s(&v, "path"));
        // Only ever a file in the folder we asked for.
        if path.parent() != Some(dir) || !path.is_file() {
            return Err("the song didn't arrive".into());
        }
        Ok(path)
    }

    /// Download one song into `dir`, tagged and with its cover.
    /// `lyrics`: also fetch the song's lyrics.
    pub async fn download(
        &self,
        video_id: &str,
        dir: &Path,
        lyrics: bool,
    ) -> Result<Downloaded, String> {
        if !valid_id(video_id) {
            return Err("that isn’t a song".into());
        }
        let v = self
            .call(
                "download",
                json!({ "videoId": video_id, "dir": dir.to_string_lossy(), "lyrics": lyrics  }),
            )
            .await?;
        let path = PathBuf::from(s(&v, "path"));
        // Only ever a file in the folder we asked for.
        if path.parent() != Some(dir) || !path.is_file() {
            return Err("the download didn't arrive".into());
        }
        Ok(Downloaded {
            path,
            title: s(&v, "title"),
            artists: list(&v, "artists", |a| a.as_str().map(str::to_string)),
            album: opt(&v, "album"),
            album_artist: s(&v, "albumArtist"),
            track: v
                .get("track")
                .and_then(|t| t.as_u64().or_else(|| t.as_str()?.parse().ok()))
                .map(|n| n as u32),
            lyrics: found_lyrics(v.get("lyrics")),
            signed_out: opt(&v, "signedOut"),
        })
    }

    /// Ask for a better version of a song Raag has at a lower
    /// quality, into `dir`. Needs the login; never gives a lower quality.
    /// Creating the file `cancel` stops it, even in the middle of a download.
    pub async fn upgrade(
        &self,
        video_id: &str,
        dir: &Path,
        seconds: f64,
        cancel: &Path,
    ) -> Result<Upgrade, String> {
        if !valid_id(video_id) {
            return Err("that isn’t a song".into());
        }
        let v = self
            .call(
                "upgrade",
                json!({
                    "videoId": video_id,
                    "dir": dir.to_string_lossy(),
                    "seconds": seconds,
                    "cancel": cancel.to_string_lossy(),
                }),
            )
            .await?;
        match s(&v, "status").as_str() {
            "upgraded" => {
                let path = PathBuf::from(s(&v, "path"));
                // Only ever a file in the folder we asked for.
                if path.parent() != Some(dir) || !path.is_file() {
                    return Err("the download didn't arrive".into());
                }
                Ok(Upgrade::Better(path))
            }
            "nobetter" => Ok(Upgrade::NothingBetter),
            "other" => Ok(Upgrade::OtherLength),
            "cancelled" => Ok(Upgrade::Cancelled),
            other => Err(format!("unexpected answer: {other}")),
        }
    }

    /// The add-on's lyrics for a song: by its ID when it's known, else
    /// looked up by title, artist and length (seconds).
    pub async fn lyrics(
        &self,
        video_id: Option<&str>,
        title: &str,
        artist: &str,
        duration_s: u64,
    ) -> Result<Option<FoundLyrics>, String> {
        let video_id = video_id.filter(|v| valid_id(v));
        let v = self.call("lyrics", json!({ "videoId": video_id, "title": title, "artist": artist, "duration": duration_s })).await?;
        Ok(found_lyrics(Some(&v)))
    }
}

/// Lyrics the add-on found: timed LRC when `synced`, else plain.
pub struct FoundLyrics {
    pub text: String,
    pub synced: bool,
}

fn found_lyrics(v: Option<&Value>) -> Option<FoundLyrics> {
    let v = v?;
    let text = s(v, "lrc");
    // Kept to a sane size: it's shown and searched, never run.
    (!text.trim().is_empty() && text.len() < 200_000).then(|| FoundLyrics {
        text,
        synced: flag(v, "synced"),
    })
}

/// A downloaded song, tagged, waiting in a temporary
/// folder to be moved into the library.
pub struct Downloaded {
    pub path: PathBuf,
    pub title: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub album_artist: String,
    pub track: Option<u32>,
    pub lyrics: Option<FoundLyrics>,
    /// Signed in, but this one came without the login: why.
    pub signed_out: Option<String>,
}

/// How many pictures an add-on is asked for at a time, so the first ones show
/// before the last have come.
const COVERS_AT_ONCE: usize = 8;

/// No cover is this big (bytes).
const LARGEST_COVER: u64 = 20 << 20;

fn cover_key(thumb: &str) -> String {
    format!("{:016x}", scanner::fnv1a(thumb.as_bytes()))
}

/// A cover that's already in the cover cache.
fn cached_cover(thumb: &str, cover_dir: &Path) -> Option<Cover> {
    let key = cover_key(thumb);
    let there = cover_dir.join(format!("{key}-256.jpg")).exists();
    there.then(|| {
        let palette = std::fs::read_to_string(cover_dir.join(format!("{key}.palette"))).ok();
        (key, palette)
    })
}

/// Put a picture the add-on fetched into the cover cache.
fn keep_cover(thumb: &str, picture: &Path, cover_dir: &Path) -> Option<Cover> {
    if std::fs::metadata(picture).ok()?.len() > LARGEST_COVER {
        return None;
    }
    let key = cover_key(thumb);
    let palette = scanner::cache_cover(&std::fs::read(picture).ok()?, &key, cover_dir);
    if let Some(p) = &palette {
        let _ = std::fs::write(cover_dir.join(format!("{key}.palette")), p);
    }
    // Not a picture after all.
    let kept = cover_dir.join(format!("{key}-256.jpg")).exists();
    kept.then_some((key, palette))
}

/// (cover key, encoded palette) for a downloaded cover.
pub type Cover = (String, Option<String>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_from_an_add_on_are_checked() {
        assert!(valid_id("dQw4w9WgXcQ"));
        assert!(valid_id("MPREb_abc-123"));
        for bad in ["", "abc&list=LM", "../x", "a b", "x\n", "é"] {
            assert!(!valid_id(bad), "{bad:?}");
        }
        assert!(!valid_id(&"a".repeat(65)));
        let v = serde_json::json!({ "videoId": "abc&list=LM", "title": "x" });
        assert!(song(&v).is_none());
    }

    #[test]
    fn only_the_newest_search_is_still_wanted() {
        let newest = AtomicU64::new(2);
        let job = |search| Job {
            cmd: "search".into(),
            arg: Value::Null,
            search,
            reply: async_channel::bounded(1).0,
        };
        assert!(job(Some(1)).superseded(&newest));
        assert!(!job(Some(2)).superseded(&newest));
        // Anything that isn't a search always runs.
        assert!(!job(None).superseded(&newest));
    }

    #[test]
    fn covers_come_from_the_add_on_and_once_each() {
        let (launch, work) = radio("covers", None);
        let dir = work.join("covers");
        std::fs::create_dir_all(&dir).unwrap();
        let source = Source::start(launch);
        // "elsewhere" answers with a file outside the folder.
        let want = ["blue", "none", "blue", "elsewhere"].map(String::from);
        let ask = || {
            let (source, want, dir) = (source.clone(), want.to_vec(), dir.clone());
            let mut got = gtk::glib::MainContext::new()
                .block_on(async move { source.all_covers(want, dir).await });
            got.sort();
            got.into_iter()
                .map(|(t, c)| (t, c.is_some()))
                .collect::<Vec<_>>()
        };
        let expected = [("blue", true), ("elsewhere", false), ("none", false)]
            .map(|(t, c)| (t.to_string(), c));
        assert_eq!(ask(), expected);
        assert!(cached_cover("blue", &dir).is_some());
        // The second time, the kept one does.
        assert_eq!(ask(), expected);
        // What came in is cleared away (the thread is just finishing).
        std::thread::sleep(std::time::Duration::from_millis(200));
        let left = std::fs::read_dir(&dir).unwrap().flatten();
        assert_eq!(left.filter(|e| e.path().is_dir()).count(), 0);
        std::fs::remove_dir_all(&work).unwrap();
    }

    fn radio(name: &str, login: Option<&str>) -> (Launch, PathBuf) {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/online/fixtures");
        let work = std::env::temp_dir().join(format!("raag-{name}-{}", std::process::id()));
        std::fs::create_dir_all(work.join("songs")).unwrap();
        let addon = addon::installed_in(&fixtures).remove(0);
        let launch = Launch {
            addon,
            login: login.map(str::to_string),
            cache_dir: work.join("cache"),
        };
        (launch, work)
    }

    #[test]
    fn an_add_on_is_searched_played_and_downloaded_from() {
        let (launch, work) = radio("radio", None);
        let songs = work.join("songs");
        assert_eq!(launch.addon.name, "Test Radio");
        let source = Source::start(launch);
        gtk::glib::MainContext::new().block_on(async {
            let found = source.search("tone").await.unwrap();
            // The song with a path for an ID is left out.
            assert_eq!(found.songs.len(), 2);
            assert_eq!(found.albums[0].title, "Sine Language");
            let id = &found.songs[0].video_id;
            let file = source.fetch(id, &songs).await.unwrap();
            assert_eq!(file.parent(), Some(songs.as_path()));
            let got = source.download(id, &songs, true).await.unwrap();
            assert_eq!((got.title.as_str(), got.track), ("First Tone", Some(1)));
            assert!(source.fetch("../up", &songs).await.is_err());
            let album = source.album("sine-language").await.unwrap();
            assert_eq!(album.subtitle, "The Test Tones · 2026");
            let words = source.lyrics(None, "First Tone", "", 12).await.unwrap();
            assert!(words.unwrap().synced);
            assert_eq!(source.playlists().await.unwrap().len(), 1);
        });
        std::fs::remove_dir_all(&work).unwrap();
    }

    #[test]
    fn an_add_on_that_falls_over_is_started_again() {
        let (launch, work) = radio("crash", None);
        let source = Source::start(launch);
        gtk::glib::MainContext::new().block_on(async {
            let error = |r: Result<SearchResults, String>| r.err().unwrap();
            assert!(error(source.search("wrong").await).contains("the mast fell over"));
            assert_eq!(
                error(source.search("crash").await),
                "Test Radio stopped unexpectedly"
            );
            assert_eq!(source.search("tone").await.unwrap().songs.len(), 2);
        });
        std::fs::remove_dir_all(&work).unwrap();
    }

    #[test]
    fn an_add_on_hears_of_a_login_only_when_signed_in() {
        for login in [None, Some(""), Some("b")] {
            let (launch, work) = radio("login", login);
            let said = Helper::new(launch.clone())
                .call("reset", Value::Null)
                .unwrap();
            assert_eq!(said.get("login").and_then(Value::as_str), login);
            assert_eq!(launch.logins().unwrap().len(), 2);
            assert_eq!(launch.version().unwrap().version, "1.0");
            assert_eq!(launch.newer().unwrap(), "Version 1.1");
            std::fs::remove_dir_all(&work).unwrap();
        }
    }
}
