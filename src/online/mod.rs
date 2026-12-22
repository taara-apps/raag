//! YouTube Music: search, browse, stream and download with ytmusicapi and
//! yt-dlp (bundled in the Flatpak; elsewhere the user's gytmdl install),
//! and the user's browser login.

use std::collections::{HashSet, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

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
const FLATPAK_JS: &str = "/app/bin/qjs";

/// The distro's (or the runtime's) Python, whatever else is first on PATH.
const SYSTEM_PYTHON: &str = "/usr/bin/python3";

/// The YouTube Music tools inside the RPM and deb packages, in a folder of
/// Raag's own: `python/` (yt-dlp, ytmusicapi and what they need, the same
/// versions as in the Flatpak) and `bin/qjs`. Not in Python's folders, so
/// they never meet the distro's own yt-dlp.
struct Packaged {
    python: PathBuf,
    js: PathBuf,
}

/// The tools packaged with the program at `exe`: `/usr/bin/raag` has them in
/// `/usr/lib/raag`.
fn packaged_with(exe: &Path) -> Option<Packaged> {
    let dir = crate::host::own_folder(exe)?;
    let found = Packaged {
        python: dir.join("python"),
        js: dir.join("bin/qjs"),
    };
    (found.python.join("yt_dlp").is_dir() && found.js.is_file()).then_some(found)
}

fn packaged() -> Option<Packaged> {
    packaged_with(&std::env::current_exe().ok()?)
}

/// The Python that runs the helper: inside the Flatpak, the runtime's own,
/// with the packages the Flatpak bundles (ytmusicapi, yt-dlp); with an RPM
/// or deb, the system's, with the packages Raag brings; elsewhere
/// the private environment Raag's install script sets up, or else gytmdl's
/// Python, found from its launcher script.
pub fn helper_python() -> Option<PathBuf> {
    if crate::host::in_flatpak() {
        return bundled().then(|| PathBuf::from(SYSTEM_PYTHON));
    }
    // Before an environment left from an older install: that one ages.
    if packaged().is_some() && Path::new(SYSTEM_PYTHON).is_file() {
        return Some(PathBuf::from(SYSTEM_PYTHON));
    }
    let own = tools_env().join("bin/python3");
    if own.is_file() {
        return Some(own);
    }
    let gytmdl = crate::host::find_program("gytmdl")?;
    let first = crate::host::first_line(&gytmdl)?;
    // "#!/path/to/python -E": the interpreter is the first word.
    let py = PathBuf::from(first.strip_prefix("#!")?.split_whitespace().next()?);
    py.is_file().then_some(py)
}

/// Whether this Flatpak bundles the helper's packages and engine.
fn bundled() -> bool {
    Path::new(FLATPAK_JS).exists()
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
        // ytmusicapi signs requests with this one; without it, no login.
        login |= fields[5] == "__Secure-3PAPISID";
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

/// The Python environment the install script makes for the YouTube Music
/// tools (ytmusicapi, yt-dlp and a JavaScript engine), outside the Flatpak.
pub fn tools_env() -> PathBuf {
    gtk::glib::user_data_dir().join("raag").join("youtube-env")
}

/// Where a yt-dlp the user downloaded is kept (see "update" in the helper).
pub fn tools_dir() -> PathBuf {
    gtk::glib::user_data_dir()
        .join("raag")
        .join("youtube-tools")
}

/// Go back to the yt-dlp that came with Raag: forget which download to use.
/// The files stay until the next update, as a running helper may hold them.
pub fn use_bundled_tools(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(dir.join("current")) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The yt-dlp in use, as the helper reports it.
#[derive(Debug, PartialEq)]
pub struct Tools {
    pub version: String,
    /// Downloaded by the user rather than the one that came with Raag.
    pub downloaded: bool,
}

/// Which yt-dlp is in use. Blocking; doesn't use the network.
pub fn tools_version(cache_dir: &Path) -> Result<Tools, String> {
    let mut helper = Helper::new(cache_dir, None).ok_or("YouTube Music isn’t installed")?;
    let v = helper.call("version", Value::Null)?;
    Ok(Tools {
        version: s(&v, "version"),
        downloaded: v
            .get("downloaded")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// Download the newest yt-dlp from PyPI: only ever when the user asks.
/// Blocking. Returns the version, and whether it's a new one.
pub fn update_tools(cache_dir: &Path) -> Result<(String, bool), String> {
    // Its own helper, without the account.
    let mut helper = Helper::new(cache_dir, None).ok_or("YouTube Music isn’t installed")?;
    let v = helper.call("update", Value::Null)?;
    let new = v.get("updated").and_then(Value::as_bool).unwrap_or(false);
    Ok((s(&v, "version"), new))
}

/// Whether the YouTube Music tools (ytmusicapi and yt-dlp, with a Python to
/// run them) are there: always in the Flatpak, the RPM and the deb;
/// elsewhere once they're set up.
pub fn available() -> bool {
    helper_python().is_some()
}

struct Proc {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

/// How asking for a song's best version went.
#[derive(Debug, PartialEq)]
pub enum Upgrade {
    /// Downloaded, at 256 kbps.
    Better(PathBuf),
    /// YouTube has nothing better (or the song is gone).
    NothingBetter,
    /// What YouTube has is another length: not the same recording.
    OtherLength,
    /// Stopped by the user.
    Cancelled,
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
        cmd.envs(env).env("RAAG_TOOLS_DIR", tools_dir()).arg("-I");
        let packaged = packaged().filter(|_| self.python == Path::new(SYSTEM_PYTHON));
        if packaged.is_some() {
            // Python can't write beside the package's files; without its
            // compiled copies somewhere, every start takes seconds.
            let mut cache = std::ffi::OsString::from("pycache_prefix=");
            cache.push(self.script.with_file_name("pycache"));
            cmd.arg("-X").arg(cache);
        }
        cmd.arg(&self.script);
        if self.browser.is_none() {
            cmd.env_remove("RAAG_BROWSER")
                .env_remove("RAAG_BROWSER_PROFILE");
        }
        // In the Flatpak and the packages, yt-dlp solves YouTube's
        // challenges with the QuickJS they bring (elsewhere, with Deno as
        // gytmdl does).
        if crate::host::in_flatpak() {
            cmd.env("RAAG_JS_RUNTIME", "quickjs")
                .env("RAAG_JS_PATH", FLATPAK_JS);
        } else if let Some(p) = packaged {
            cmd.env("RAAG_JS_RUNTIME", "quickjs")
                .env("RAAG_JS_PATH", p.js)
                .env("RAAG_BUNDLE_DIR", p.python);
        } else if self.python.starts_with(tools_env()) {
            // The environment's own Deno, so yt-dlp finds it.
            let bin = tools_env().join("bin");
            let path = std::env::var_os("PATH").unwrap_or_default();
            let mut dirs = vec![bin];
            dirs.extend(std::env::split_paths(&path));
            if let Ok(joined) = std::env::join_paths(dirs) {
                cmd.env("PATH", joined);
            }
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
pub struct Ytm {
    tx: std::sync::mpsc::Sender<Job>,
    /// Songs being loaded to play: a whole song can take a while.
    songs: std::sync::mpsc::Sender<Job>,
    /// The number of the newest search asked for.
    searches: Arc<AtomicU64>,
}

impl Ytm {
    /// Starts the workers; they (and their helper processes) stop when the
    /// last clone of this is dropped. A Python helper only starts on its
    /// worker's first request and quits after five idle minutes (each is
    /// ~65 MB). `browser`: whose login to use, or None to work without an
    /// account.
    pub fn start(cache_dir: &Path, browser: Option<Browser>) -> Option<Ytm> {
        let searches = Arc::new(AtomicU64::new(0));
        let tx = worker(Helper::new(cache_dir, browser.clone())?, searches.clone());
        let songs = worker(Helper::new(cache_dir, browser)?, searches.clone());
        Some(Ytm {
            tx,
            songs,
            searches,
        })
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
    /// `fast`: try the quick source first (see Preferences → Online).
    pub async fn fetch(&self, video_id: &str, dir: &Path, fast: bool) -> Result<PathBuf, String> {
        if !valid_id(video_id) {
            return Err("not a YouTube Music song".into());
        }
        let arg = json!({ "videoId": video_id, "dir": dir.to_string_lossy(), "fast": fast });
        let v = Self::send(&self.songs, "fetch", arg, None).await?;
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
        fast: bool,
    ) -> Result<Downloaded, String> {
        if !valid_id(video_id) {
            return Err("not a YouTube Music song".into());
        }
        let v = self
            .call(
                "download",
                json!({ "videoId": video_id, "dir": dir.to_string_lossy(), "lyrics": lyrics, "fast": fast }),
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
            format: s(&v, "format"),
            signed_out: opt(&v, "signedOut"),
        })
    }

    /// Ask for the best version (256 kbps) of a song Raag has at a lower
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
            return Err("not a YouTube Music song".into());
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
                // Only ever a file in the folder we asked for, at the best quality.
                if path.parent() != Some(dir) || !path.is_file() || s(&v, "format") != "141" {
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
    /// YouTube's number for the audio format ("141" is 256 kbps AAC).
    pub format: String,
    /// Signed in, but this one came without the login: why.
    pub signed_out: Option<String>,
}

/// How many covers are fetched at once.
const COVERS_AT_ONCE: usize = 6;

/// One HTTP client for every cover, so connections are reused instead of
/// set up again for each picture.
fn cover_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(15)))
            .max_idle_connections_per_host(COVERS_AT_ONCE)
            .build()
            .into()
    })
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
    let mut res = cover_agent().get(url).call().ok()?;
    let bytes = res.body_mut().read_to_vec().ok()?;
    let palette = scanner::cache_cover(&bytes, &key, cover_dir);
    if let Some(p) = &palette {
        let _ = std::fs::write(&palette_file, p);
    }
    Some((key, palette))
}

/// (cover key, encoded palette) for a downloaded cover.
pub type Cover = (String, Option<String>);

/// Fetch many covers, a few at a time in the order given: (url, cover) pairs,
/// each sent as soon as it's there. The channel closes after the last one.
pub fn stream_covers(
    urls: Vec<String>,
    cover_dir: PathBuf,
) -> async_channel::Receiver<(String, Option<Cover>)> {
    let (tx, rx) = async_channel::unbounded();
    // Once each: two threads mustn't write the same picture.
    let mut seen = HashSet::new();
    let queue: VecDeque<String> = urls
        .into_iter()
        .filter(|u| seen.insert(u.clone()))
        .collect();
    let workers = queue.len().min(COVERS_AT_ONCE);
    let queue = Arc::new(Mutex::new(queue));
    for _ in 0..workers {
        let (queue, tx, dir) = (queue.clone(), tx.clone(), cover_dir.clone());
        std::thread::spawn(move || {
            loop {
                let next = queue.lock().ok().and_then(|mut q| q.pop_front());
                let Some(url) = next else { break };
                let cover = fetch_cover(&url, &dir);
                if tx.send_blocking((url, cover)).is_err() {
                    break;
                }
            }
        });
    }
    rx
}

/// `stream_covers`, waiting for all of them.
pub async fn fetch_covers(urls: Vec<String>, cover_dir: PathBuf) -> Vec<(String, Option<Cover>)> {
    let rx = stream_covers(urls, cover_dir);
    let mut all = Vec::new();
    while let Ok(found) = rx.recv().await {
        all.push(found);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_brings_its_own_tools() {
        let base = std::env::temp_dir().join(format!("raag-packaged-{}", std::process::id()));
        let exe = base.join("usr/bin/raag");
        assert!(packaged_with(&exe).is_none());
        let own = base.join("usr/lib/raag");
        std::fs::create_dir_all(own.join("python/yt_dlp")).unwrap();
        std::fs::create_dir_all(own.join("bin")).unwrap();
        // Half of it is no use.
        assert!(packaged_with(&exe).is_none());
        std::fs::write(own.join("bin/qjs"), "").unwrap();
        assert_eq!(packaged_with(&exe).unwrap().js, own.join("bin/qjs"));
        std::fs::remove_dir_all(&base).unwrap();
    }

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
    fn going_back_to_the_bundled_tools_forgets_only_the_pointer() {
        let dir = std::env::temp_dir().join(format!("raag-tools-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("2030.1.1")).unwrap();
        std::fs::write(dir.join("current"), "2030.1.1").unwrap();
        use_bundled_tools(&dir).unwrap();
        assert!(!dir.join("current").exists());
        // The files stay for any helper still running from them.
        assert!(dir.join("2030.1.1").is_dir());
        // Already bundled: nothing to do, not an error.
        use_bundled_tools(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_cover_is_reported_once() {
        let dir = std::env::temp_dir().join(format!("raag-covers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cached = "https://example.com/cached.jpg";
        let key = format!("{:016x}", scanner::fnv1a(cached.as_bytes()));
        std::fs::write(dir.join(format!("{key}-256.jpg")), b"").unwrap();
        // Not https, so never asked of the network.
        let urls = [cached, "no-1", cached, "no-2"].map(String::from).to_vec();
        let rx = stream_covers(urls, dir.clone());
        let mut got = Vec::new();
        while let Ok((url, cover)) = rx.recv_blocking() {
            got.push((url, cover.map(|c| c.0)));
        }
        got.sort();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            got,
            [
                (cached.to_string(), Some(key)),
                ("no-1".to_string(), None),
                ("no-2".to_string(), None),
            ]
        );
    }

    #[test]
    fn cookies_files_keep_only_a_youtube_login() {
        let line = |d: &str, name: &str| format!("{d}\tTRUE\t/\tTRUE\t1900000000\t{name}\tv\n");
        let text = format!(
            "# Netscape HTTP Cookie File\n# a comment\n\n{}{}#HttpOnly_{}{}",
            line(".youtube.com", "__Secure-3PAPISID"),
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
        assert!(youtube_cookies(&line(".notyoutube.com", "__Secure-3PAPISID")).is_err());
        // SAPISID alone isn't enough for ytmusicapi.
        assert!(youtube_cookies(&line(".youtube.com", "SAPISID")).is_err());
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
