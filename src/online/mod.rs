//! YouTube Music: search, browse, stream and download with ytmusicapi and
//! yt-dlp (bundled in the Flatpak; elsewhere the user's gytmdl install),
//! and the user's browser login.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

use serde_json::{Value, json};

use crate::library::{Track, scanner};

const HELPER: &str = include_str!("../../data/ytmusic_helper.py");

/// A song as YouTube Music describes it.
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

/// YouTube's IDs (videos, albums, artists, playlists) are short and only
/// letters, digits, `-` and `_`. Anything else from the network is dropped
/// rather than put into a URL or a command line.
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

/// Where the Flatpak keeps its JavaScript engine for YouTube's challenges.
const BUNDLED_JS: &str = "/app/bin/qjs";

/// The Python that runs the helper: inside the Flatpak, the runtime's own,
/// with the packages the Flatpak bundles (ytmusicapi, yt-dlp); elsewhere
/// gytmdl's, found from its launcher script.
pub fn helper_python() -> Option<PathBuf> {
    if crate::host::in_flatpak() {
        return bundled().then(|| PathBuf::from("/usr/bin/python3"));
    }
    let gytmdl = crate::host::find_program("gytmdl")?;
    let first = crate::host::first_line(&gytmdl)?;
    // "#!/path/to/python -E": the interpreter is the first word.
    let py = PathBuf::from(first.strip_prefix("#!")?.split_whitespace().next()?);
    py.is_file().then_some(py)
}

/// Whether this Flatpak bundles the helper's packages and engine.
fn bundled() -> bool {
    Path::new(BUNDLED_JS).exists()
        && std::fs::read_dir("/app/lib").is_ok_and(|d| {
            d.flatten().any(|e| {
                e.file_name().to_string_lossy().starts_with("python3")
                    && e.path().join("site-packages/yt_dlp").is_dir()
            })
        })
}

/// A browser whose YouTube Music login we can use, or a cookies file
/// exported from one (`id` "file").
#[derive(Clone, Debug, PartialEq)]
pub struct Browser {
    /// What the setting saves: "librewolf", "firefox-flatpak", "cookies-file".
    pub key: String,
    /// yt-dlp's name for it; Firefox-based browsers are all "firefox".
    pub id: &'static str,
    /// "LibreWolf", or "Firefox (Flatpak)" when there's more than one.
    pub name: String,
    /// Its user data folder; yt-dlp finds the newest cookie store inside.
    /// For a cookies file, Raag's private copy of it.
    pub root: PathBuf,
}

/// The setting's value for signing in with a cookies file.
pub const COOKIES_FILE: &str = "cookies-file";

/// Where Raag keeps its copy of the cookies file the user chose: in its own
/// data folder, readable only by the user. A browser in a Flatpak (or one
/// Raag can't read) can still sign Raag in this way.
pub fn cookies_file() -> PathBuf {
    gtk::glib::user_data_dir()
        .join("raag")
        .join("youtube-cookies.txt")
}

/// Keep a private copy of the YouTube cookies in an exported cookies.txt
/// (Netscape format). Only youtube.com's cookies are kept, and only if they
/// hold a login. Returns how many were kept.
pub fn save_cookies_file(from: &Path) -> Result<usize, String> {
    let text = std::fs::read_to_string(from).map_err(|e| format!("Couldn’t read the file: {e}"))?;
    let (kept, n) = youtube_cookies(&text)?;
    let to = cookies_file();
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = to.with_extension("txt.part");
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| e.to_string())?;
        f.write_all(kept.as_bytes()).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&tmp, &to).map_err(|e| e.to_string())?;
    Ok(n)
}

/// Forget the cookies file: sign out of it.
pub fn remove_cookies_file() {
    let _ = std::fs::remove_file(cookies_file());
}

/// The youtube.com lines of a cookies.txt, and how many there are; an error
/// when it isn't one or holds no YouTube login.
fn youtube_cookies(text: &str) -> Result<(String, usize), String> {
    let mut kept = String::from("# Netscape HTTP Cookie File\n");
    let (mut n, mut login) = (0, false);
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        // "#HttpOnly_" marks a cookie, not a comment.
        let cookie = line.strip_prefix("#HttpOnly_").unwrap_or(line);
        if cookie.is_empty() || cookie.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = cookie.split('\t').collect();
        if fields.len() != 7 {
            continue;
        }
        let domain = fields[0].trim_start_matches('.');
        if domain != "youtube.com" && !domain.ends_with(".youtube.com") {
            continue;
        }
        login |= matches!(fields[5], "SAPISID" | "__Secure-3PAPISID");
        kept.push_str(line);
        kept.push('\n');
        n += 1;
    }
    if n == 0 {
        return Err("This isn’t a cookies.txt file with YouTube cookies".into());
    }
    if !login {
        return Err(
            "These cookies hold no YouTube login: export them while signed in to music.youtube.com"
                .into(),
        );
    }
    Ok((kept, n))
}

#[derive(Clone, Copy, PartialEq)]
enum Install {
    Native,
    Flatpak,
    Snap,
}

/// (key, yt-dlp name, name, user data folders under home). Chromium-based
/// browsers have to be ones yt-dlp can decrypt the cookies of; any
/// Firefox-based one works, its cookies aren't encrypted. Tor and Mullvad
/// Browser keep no logins, so they aren't here.
/// (key, yt-dlp name, name, folders): see KNOWN.
type Known = (
    &'static str,
    &'static str,
    &'static str,
    &'static [(Install, &'static str)],
);

const KNOWN: &[Known] = {
    use Install::*;
    &[
        (
            "brave",
            "brave",
            "Brave",
            &[
                (Native, ".config/BraveSoftware/Brave-Browser"),
                (
                    Flatpak,
                    ".var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser",
                ),
                (
                    Snap,
                    "snap/brave/current/.config/BraveSoftware/Brave-Browser",
                ),
            ],
        ),
        (
            "chrome",
            "chrome",
            "Google Chrome",
            &[
                (Native, ".config/google-chrome"),
                (Native, ".config/google-chrome-beta"),
                (Native, ".config/google-chrome-unstable"),
                (Flatpak, ".var/app/com.google.Chrome/config/google-chrome"),
            ],
        ),
        (
            "chromium",
            "chromium",
            "Chromium",
            &[
                (Native, ".config/chromium"),
                (Flatpak, ".var/app/org.chromium.Chromium/config/chromium"),
                (
                    Flatpak,
                    ".var/app/io.github.ungoogled_software.ungoogled_chromium/config/chromium",
                ),
                (Snap, "snap/chromium/common/chromium"),
            ],
        ),
        (
            "edge",
            "edge",
            "Microsoft Edge",
            &[
                (Native, ".config/microsoft-edge"),
                (Native, ".config/microsoft-edge-beta"),
                (Flatpak, ".var/app/com.microsoft.Edge/config/microsoft-edge"),
            ],
        ),
        (
            "vivaldi",
            "vivaldi",
            "Vivaldi",
            &[
                (Native, ".config/vivaldi"),
                (Flatpak, ".var/app/com.vivaldi.Vivaldi/config/vivaldi"),
            ],
        ),
        (
            "opera",
            "opera",
            "Opera",
            &[
                (Native, ".config/opera"),
                (Flatpak, ".var/app/com.opera.Opera/config/opera"),
                (Snap, "snap/opera/current/.config/opera"),
            ],
        ),
        (
            "whale",
            "whale",
            "Naver Whale",
            &[(Native, ".config/naver-whale")],
        ),
        (
            "firefox",
            "firefox",
            "Firefox",
            &[
                (Native, ".config/mozilla/firefox"),
                (Native, ".mozilla/firefox"),
                (
                    Flatpak,
                    ".var/app/org.mozilla.firefox/config/mozilla/firefox",
                ),
                (Flatpak, ".var/app/org.mozilla.firefox/.mozilla/firefox"),
                (Snap, "snap/firefox/common/.mozilla/firefox"),
            ],
        ),
        (
            "librewolf",
            "firefox",
            "LibreWolf",
            &[
                (Native, ".config/librewolf/librewolf"),
                (Native, ".librewolf"),
                (
                    Flatpak,
                    ".var/app/io.gitlab.librewolf-community/config/librewolf/librewolf",
                ),
                (Flatpak, ".var/app/io.gitlab.librewolf-community/.librewolf"),
            ],
        ),
        (
            "zen",
            "firefox",
            "Zen",
            &[
                (Native, ".config/zen"),
                (Native, ".zen"),
                (Flatpak, ".var/app/app.zen_browser.zen/config/zen"),
                (Flatpak, ".var/app/app.zen_browser.zen/.zen"),
            ],
        ),
        (
            "floorp",
            "firefox",
            "Floorp",
            &[
                (Native, ".floorp"),
                (Flatpak, ".var/app/one.ablaze.floorp/.floorp"),
            ],
        ),
        (
            "waterfox",
            "firefox",
            "Waterfox",
            &[
                (Native, ".waterfox"),
                (Flatpak, ".var/app/net.waterfox.waterfox/.waterfox"),
            ],
        ),
    ]
};

/// Browsers installed for this user (native, Flatpak or Snap) that have
/// cookies, each install listed once.
pub fn browsers() -> Vec<Browser> {
    let mut all = browsers_in(&gtk::glib::home_dir());
    let file = cookies_file();
    if file.is_file() {
        all.push(Browser {
            key: COOKIES_FILE.into(),
            id: "file",
            name: "Cookies File".into(),
            root: file,
        });
    }
    all
}

fn browsers_in(home: &Path) -> Vec<Browser> {
    // Where yt-dlp looks inside a folder: Chromium's "Default/Cookies" or
    // "Default/Network/Cookies", Firefox's "<profile>/cookies.sqlite".
    let file_of = |id: &str| {
        if id == "firefox" {
            "cookies.sqlite"
        } else {
            "Cookies"
        }
    };
    // Every folder at once (one host call inside a Flatpak).
    let cases: Vec<(PathBuf, &str)> = KNOWN
        .iter()
        .flat_map(|&(_, id, _, dirs)| {
            dirs.iter()
                .map(move |&(_, dir)| (home.join(dir), file_of(id)))
        })
        .collect();
    let mut has_cookies = crate::host::have_files(&cases, 3).into_iter();
    let mut out = Vec::new();
    for &(key, id, name, dirs) in KNOWN {
        let mut found: Vec<(Install, PathBuf)> = Vec::new();
        for &(kind, dir) in dirs {
            let root = home.join(dir);
            let has = has_cookies.next().unwrap_or(false);
            // One folder per kind of install: the first one in use.
            if !found.iter().any(|(k, _)| *k == kind) && has {
                found.push((kind, root));
            }
        }
        let several = found.len() > 1;
        for (kind, root) in found {
            let (suffix, label) = match kind {
                Install::Native => ("", ""),
                Install::Flatpak => ("-flatpak", " (Flatpak)"),
                Install::Snap => ("-snap", " (Snap)"),
            };
            let name = if several {
                format!("{name}{label}")
            } else {
                name.to_string()
            };
            out.push(Browser {
                key: format!("{key}{suffix}"),
                id,
                name,
                root,
            });
        }
    }
    out
}

/// Whether the YouTube Music tools (ytmusicapi and yt-dlp, with a Python to
/// run them) are there: always in the Flatpak, elsewhere with gytmdl.
pub fn available() -> bool {
    helper_python().is_some()
}

struct Proc {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

/// One long-lived helper process, used from a worker thread.
pub struct Helper {
    python: PathBuf,
    /// The browser whose login to use; None works without an account.
    browser: Option<Browser>,
    script: PathBuf,
    proc: Option<Proc>,
    next_id: u64,
}

impl Helper {
    pub fn new(cache_dir: &Path, browser: Option<Browser>) -> Option<Helper> {
        let python = helper_python()?;
        let script = cache_dir.join("ytmusic_helper.py");
        if std::fs::read_to_string(&script).ok().as_deref() != Some(HELPER) {
            std::fs::write(&script, HELPER).ok()?;
        }
        Some(Helper {
            python,
            browser,
            script,
            proc: None,
            next_id: 0,
        })
    }

    fn spawn(&self) -> std::io::Result<Proc> {
        let env: Vec<(&str, &std::ffi::OsStr)> = match &self.browser {
            Some(b) => vec![
                ("RAAG_ACCOUNT", "1".as_ref()),
                ("RAAG_BROWSER", b.id.as_ref()),
                ("RAAG_BROWSER_PROFILE", b.root.as_os_str()),
            ],
            // No account: the helper never opens a browser's cookie store.
            None => vec![("RAAG_ACCOUNT", "0".as_ref())],
        };
        let mut cmd = std::process::Command::new(&self.python);
        cmd.envs(env).arg("-I").arg(&self.script);
        if self.browser.is_none() {
            cmd.env_remove("RAAG_BROWSER")
                .env_remove("RAAG_BROWSER_PROFILE");
        }
        // Inside the Flatpak, yt-dlp solves YouTube's challenges with the
        // bundled QuickJS (elsewhere, with Deno as gytmdl does).
        if crate::host::in_flatpak() {
            cmd.env("RAAG_JS_RUNTIME", "quickjs")
                .env("RAAG_JS_PATH", BUNDLED_JS);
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
                        .map_err(|e| format!("cannot start YouTube Music helper: {e}"))?,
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
                return Err("the YouTube Music helper stopped".into());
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
    /// Quit the Python process; the next call starts it again.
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

type Job = (String, Value, async_channel::Sender<Result<Value, String>>);

/// Async front-end: requests run one at a time on a worker thread.
#[derive(Clone)]
pub struct Ytm {
    tx: std::sync::mpsc::Sender<Job>,
}

impl Ytm {
    /// Starts the helper's worker; it (and the helper process) stop when the
    /// last clone of this is dropped. The Python helper itself only starts on
    /// the first request and quits after five idle minutes (it's ~65 MB).
    /// `browser`: whose login to use, or None to work without an account.
    pub fn start(cache_dir: &Path, browser: Option<Browser>) -> Option<Ytm> {
        let mut helper = Helper::new(cache_dir, browser)?;
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        std::thread::spawn(move || {
            loop {
                match rx.recv_timeout(std::time::Duration::from_secs(300)) {
                    Ok((cmd, arg, reply)) => {
                        let _ = reply.send_blocking(helper.call(&cmd, arg));
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => helper.stop(),
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        Some(Ytm { tx })
    }

    async fn call(&self, cmd: &str, arg: Value) -> Result<Value, String> {
        let (rtx, rrx) = async_channel::bounded(1);
        self.tx
            .send((cmd.to_string(), arg, rtx))
            .map_err(|e| e.to_string())?;
        rrx.recv().await.map_err(|e| e.to_string())?
    }

    pub async fn search(&self, q: &str) -> Result<SearchResults, String> {
        let v = self.call("search", json!(q)).await?;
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

    pub async fn album(&self, browse_id: &str) -> Result<Collection, String> {
        if !valid_id(browse_id) {
            return Err("not a YouTube Music album".into());
        }
        let v = self.call("album", json!(browse_id)).await?;
        let sub = [s(&v, "artist"), opt(&v, "year").unwrap_or_default()]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        Ok(collection(&v, sub))
    }

    pub async fn artist(&self, browse_id: &str) -> Result<ArtistPage, String> {
        if !valid_id(browse_id) {
            return Err("not a YouTube Music artist".into());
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
        Ok(collection(&v, "Your likes on YouTube Music".into()))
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
            return Err("not a YouTube Music playlist".into());
        }
        let v = self.call("playlist", json!(id)).await?;
        Ok(collection(&v, "Playlist on YouTube Music".into()))
    }

    /// A song's audio, fetched into `dir` (or the copy already there) to
    /// play from disk: YouTube refuses the ranged requests a player makes
    /// on its streaming addresses.
    pub async fn fetch(&self, video_id: &str, dir: &Path) -> Result<PathBuf, String> {
        if !valid_id(video_id) {
            return Err("not a YouTube Music song".into());
        }
        let v = self
            .call(
                "fetch",
                json!({ "videoId": video_id, "dir": dir.to_string_lossy() }),
            )
            .await?;
        let path = PathBuf::from(s(&v, "path"));
        // Only ever a file in the folder we asked for.
        if path.parent() != Some(dir) || !path.is_file() {
            return Err("the song didn't arrive".into());
        }
        Ok(path)
    }

    /// Download one song into `dir`, tagged and with its cover. Signed in,
    /// with the browser's login and Premium quality where there is one.
    /// `lyrics`: also fetch the song's lyrics from YouTube Music.
    pub async fn download(
        &self,
        video_id: &str,
        dir: &Path,
        lyrics: bool,
    ) -> Result<Downloaded, String> {
        if !valid_id(video_id) {
            return Err("not a YouTube Music song".into());
        }
        let v = self
            .call(
                "download",
                json!({ "videoId": video_id, "dir": dir.to_string_lossy(), "lyrics": lyrics }),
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
        })
    }

    /// YouTube Music's lyrics for a song: by its ID when it's known, else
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

/// Lyrics found on YouTube Music: timed LRC when `synced`, else plain.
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
        synced: v.get("synced").and_then(Value::as_bool).unwrap_or(false),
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
}

/// Download cover art into the cover cache; returns (cover key, palette).
pub fn fetch_cover(url: &str, cover_dir: &Path) -> Option<Cover> {
    let key = format!("{:016x}", scanner::fnv1a(url.as_bytes()));
    let path = cover_dir.join(format!("{key}-256.jpg"));
    let palette_file = cover_dir.join(format!("{key}.palette"));
    if path.exists() {
        return Some((key, std::fs::read_to_string(&palette_file).ok()));
    }
    // Cover addresses come from YouTube's answers: https only, and never
    // wait on a server forever.
    if !url.starts_with("https://") {
        return None;
    }
    let mut res = ureq::get(url)
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(15)))
        .build()
        .call()
        .ok()?;
    let bytes = res.body_mut().read_to_vec().ok()?;
    let palette = scanner::cache_cover(&bytes, &key, cover_dir);
    if let Some(p) = &palette {
        let _ = std::fs::write(&palette_file, p);
    }
    Some((key, palette))
}

/// (cover key, encoded palette) for a downloaded cover.
pub type Cover = (String, Option<String>);

/// Fetch many covers in parallel (a few at a time): (url, cover) pairs.
pub fn fetch_covers(
    urls: Vec<String>,
    cover_dir: PathBuf,
) -> async_channel::Receiver<Vec<(String, Option<Cover>)>> {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let chunks: Vec<Vec<String>> = urls
            .chunks(urls.len().div_ceil(6).max(1))
            .map(<[String]>::to_vec)
            .collect();
        let handles: Vec<_> = chunks
            .into_iter()
            .map(|chunk| {
                let dir = cover_dir.clone();
                std::thread::spawn(move || {
                    chunk
                        .into_iter()
                        .map(|u| (u.clone(), fetch_cover(&u, &dir)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let all = handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect();
        let _ = tx.send_blocking(all);
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_from_the_network_are_checked() {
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
    fn cookies_files_keep_only_a_youtube_login() {
        let line = |d: &str, name: &str| format!("{d}\tTRUE\t/\tTRUE\t1900000000\t{name}\tv\n");
        let text = format!(
            "# Netscape HTTP Cookie File\n# a comment\n\n{}{}#HttpOnly_{}{}",
            line(".youtube.com", "SAPISID"),
            line(".google.com", "SID"),
            line(".youtube.com", "LOGIN_INFO"),
            line("music.youtube.com", "PREF").replace('\n', "\r\n"),
        );
        let (kept, n) = youtube_cookies(&text).unwrap();
        assert_eq!(n, 3);
        assert!(!kept.contains("google.com"));
        assert!(kept.contains("#HttpOnly_.youtube.com"));
        assert!(!kept.contains('\r'));
        // Not a cookies file, or YouTube cookies without a login.
        assert!(youtube_cookies("hello\nworld\n").is_err());
        assert!(youtube_cookies(&line(".youtube.com", "PREF")).is_err());
        assert!(youtube_cookies(&line(".notyoutube.com", "SAPISID")).is_err());
    }

    #[test]
    fn finds_every_browser_install_with_a_login() {
        let home = std::env::temp_dir().join(format!("raag-browsers-{}", std::process::id()));
        let touch = |p: &str| {
            let p = home.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"").unwrap();
        };
        touch(".var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser/Default/Cookies");
        touch(
            ".var/app/io.gitlab.librewolf-community/config/librewolf/librewolf/abc.default-release/cookies.sqlite",
        );
        touch(".mozilla/firefox/xyz.default/cookies.sqlite");
        touch("snap/firefox/common/.mozilla/firefox/q.default/cookies.sqlite");
        touch(".config/google-chrome/Default/Network/Cookies");
        // A leftover folder without a login isn't listed.
        std::fs::create_dir_all(home.join(".config/vivaldi/Default")).unwrap();
        let found = browsers_in(&home);
        std::fs::remove_dir_all(&home).unwrap();
        let got: Vec<(&str, &str, &str)> = found
            .iter()
            .map(|b| (b.key.as_str(), b.id, b.name.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("brave-flatpak", "brave", "Brave"),
                ("chrome", "chrome", "Google Chrome"),
                ("firefox", "firefox", "Firefox"),
                ("firefox-snap", "firefox", "Firefox (Snap)"),
                ("librewolf-flatpak", "firefox", "LibreWolf"),
            ]
        );
    }
}
