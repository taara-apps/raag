//! Looking for a newer Raag on GitHub: when the person asks, from the main
//! menu, and once a day if they turned that on (it's off until then, and
//! never happens while working offline). Raag says what it is about to do,
//! asks, and then makes one request for the latest release (and a second for its sizes file, if the
//! release has one). Looking costs nothing but those requests: the answer is
//! the version, what's new, how much it is to download, how the disk space
//! changes, and how to update the way this copy of Raag was installed.
//!
//! A copy installed from the ready-built download can also update itself,
//! but only when the person presses Download and Install: the file is
//! fetched from this project's own GitHub release, checked against the
//! release's published checksums, unpacked, and its `install.sh` run.

use std::path::Path;
use std::sync::atomic::{AtomicU8, AtomicU32, Ordering};
use std::time::Duration;

use serde_json::Value;

const API: &str = "https://api.github.com/repos/taara-apps/raag/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/taara-apps/raag/releases";
const USER_AGENT: &str = concat!("Raag/", env!("CARGO_PKG_VERSION"), " (GNOME music player)");

/// How this copy of Raag was installed, so the answer can say how to update
/// it and which download to size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Flatpak,
    /// The ready-built download, installed with its `install.sh`.
    Release,
    /// Built from the source with `scripts/install-local.sh`.
    Source,
    /// In `~/.local`, but not known which of the two.
    Local,
    /// The `.rpm` from the release page.
    Rpm,
    /// The `.deb` from the release page.
    Deb,
    /// The distro's own package.
    System,
    /// A development build or a `cargo run`: not something that updates.
    Development,
}

/// Which kind of install this is, from where the program is. `marker` is
/// what the install scripts wrote in `~/.local/share/raag/install-kind`, or
/// for a program outside the home folder what its package says it is, in
/// `/usr/lib/raag/package`.
pub fn classify(exe: &Path, home: &Path, flatpak: bool, devel: bool, marker: Option<&str>) -> Kind {
    if devel {
        Kind::Development
    } else if flatpak {
        Kind::Flatpak
    } else if exe.starts_with(home.join(".local")) {
        match marker.map(str::trim) {
            Some("source") => Kind::Source,
            Some("release") => Kind::Release,
            _ => Kind::Local,
        }
    } else if exe.starts_with("/usr") || exe.starts_with("/opt") {
        match marker.map(str::trim) {
            Some("rpm") => Kind::Rpm,
            Some("deb") => Kind::Deb,
            _ => Kind::System,
        }
    } else {
        Kind::Development
    }
}

/// The kind of this running copy.
pub fn kind() -> Kind {
    let home = gtk::glib::home_dir();
    let exe = std::env::current_exe().unwrap_or_default();
    let marker = if exe.starts_with(&home) {
        gtk::glib::user_data_dir().join("raag/install-kind")
    } else {
        crate::host::own_folder(&exe)
            .unwrap_or_default()
            .join("package")
    };
    let marker = std::fs::read_to_string(marker).ok();
    classify(
        &exe,
        &home,
        crate::host::in_flatpak(),
        crate::config::DEVEL,
        marker.as_deref(),
    )
}

/// A newer Raag, as the latest release describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    pub version: String,
    /// The day it came out, "2026-12-20".
    pub date: Option<String>,
    /// What's new, as plain text.
    pub notes: String,
    pub page: String,
    /// Bytes to download, for this kind of install (when there is a file).
    pub download: Option<u64>,
    /// Bytes the new version takes once installed (when the release says).
    pub installed: Option<u64>,
    /// What "Download and Install" fetches, for a copy that can update
    /// itself (the ready-built download): the file, its name, its published
    /// size and the checksums file.
    pub file: Option<InstallFiles>,
}

/// The release's files for updating a ready-built install in place.
#[derive(Debug, Clone, PartialEq)]
pub struct InstallFiles {
    pub name: String,
    pub url: String,
    pub size: u64,
    pub sums_url: String,
}

#[derive(Debug, PartialEq)]
pub enum Found {
    Newer(Update),
    /// Nothing newer; the latest release's version.
    Current(String),
}

/// `0.3.1` or `v0.3.1` as numbers; `None` if it isn't a plain version.
pub fn version(text: &str) -> Option<Vec<u64>> {
    let parts: Vec<u64> = text
        .trim()
        .trim_start_matches('v')
        .split('.')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    (!parts.is_empty()).then_some(parts)
}

/// Whether `latest` is a later version than `current`.
pub fn newer(latest: &str, current: &str) -> bool {
    match (version(latest), version(current)) {
        (Some(mut a), Some(mut b)) => {
            let n = a.len().max(b.len());
            a.resize(n, 0);
            b.resize(n, 0);
            a > b
        }
        _ => false,
    }
}

/// Release notes as readable plain text: no Markdown marks, bullets as
/// bullets, the "What's new" heading and the blank runs gone.
pub fn plain_notes(markdown: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in markdown.replace("\r\n", "\n").lines() {
        let t = line.trim_end();
        let t = t.trim_start_matches('#').trim_start();
        let t = if let Some(rest) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            format!("• {rest}")
        } else {
            t.to_string()
        };
        let t = t.replace("**", "").replace('`', "");
        if t.is_empty() && out.last().is_none_or(|l| l.is_empty()) {
            continue;
        }
        out.push(t);
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    out.join("\n")
}

/// The first few things that are new, from `plain_notes`: its bullets, or
/// its first lines if it has none.
pub fn highlights(notes: &str) -> Vec<String> {
    const FEW: usize = 5;
    let bullets: Vec<String> = notes
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix("• "))
        .map(str::to_string)
        .take(FEW)
        .collect();
    if !bullets.is_empty() {
        return bullets;
    }
    let lines = notes.lines().filter(|l| !l.trim().is_empty());
    lines.take(2).map(str::to_string).collect()
}

/// What the release offers for `kind`.
struct Assets {
    /// The download's size, when there is a file.
    size: Option<u64>,
    sizes_url: Option<String>,
    /// For a ready-built install: everything needed to update it in place.
    install: Option<InstallFiles>,
}

/// The release's file for a kind of install; names as in
/// `scripts/make-release.sh`.
fn file_for(kind: Kind, version: &str, arch: &str) -> String {
    match kind {
        Kind::Flatpak => format!("raag-{version}.flatpak"),
        Kind::Release | Kind::Local => format!("raag-{version}-{arch}-linux.tar.gz"),
        Kind::Source => format!("raag-{version}.tar.gz"),
        Kind::Rpm => format!("raag-{version}-{arch}.rpm"),
        Kind::Deb => format!("raag-{version}-{arch}.deb"),
        Kind::System | Kind::Development => String::new(),
    }
}

/// The file to download for `kind` among the release's assets, with its
/// size, and the sizes file if the release has one.
fn pick_assets(release: &Value, kind: Kind, version: &str, arch: &str) -> Assets {
    let assets = release
        .get("assets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let wanted = file_for(kind, version, arch);
    let find = |name: &str| {
        assets
            .iter()
            .find(|a| a.get("name").and_then(Value::as_str) == Some(name))
    };
    let url_of = |name: &str| {
        find(name).and_then(|a| a.get("browser_download_url")?.as_str().map(str::to_string))
    };
    let size = find(&wanted).and_then(|a| a.get("size")?.as_u64());
    let install = match (kind, size, url_of(&wanted), url_of("SHA256SUMS")) {
        (Kind::Release, Some(size), Some(url), Some(sums_url)) => Some(InstallFiles {
            name: wanted.clone(),
            url,
            size,
            sums_url,
        }),
        _ => None,
    };
    Assets {
        size,
        sizes_url: url_of(&format!("raag-{version}-sizes.json")),
        install,
    }
}

/// The installed size the release's sizes file gives for `kind`.
pub fn installed_from(sizes: &Value, kind: Kind) -> Option<u64> {
    let key = match kind {
        Kind::Flatpak => "flatpak",
        Kind::Release | Kind::Local => "release",
        Kind::Source => "source",
        Kind::Rpm | Kind::Deb => "package",
        _ => return None,
    };
    sizes.get(key)?.as_u64()
}

/// Read the latest release against this version. `fetch_sizes` gets the
/// sizes file's address and returns its contents.
pub fn read_release(
    release: &Value,
    current: &str,
    kind: Kind,
    arch: &str,
    fetch_sizes: impl FnOnce(&str) -> Option<Value>,
) -> Result<Found, String> {
    let tag = release
        .get("tag_name")
        .and_then(Value::as_str)
        .ok_or("GitHub's answer had no version in it")?;
    let latest = tag.trim_start_matches('v').to_string();
    if !newer(&latest, current) {
        return Ok(Found::Current(latest));
    }
    let assets = pick_assets(release, kind, &latest, arch);
    let installed = assets
        .sizes_url
        .and_then(|u| fetch_sizes(&u))
        .and_then(|s| installed_from(&s, kind));
    Ok(Found::Newer(Update {
        notes: plain_notes(release.get("body").and_then(Value::as_str).unwrap_or("")),
        page: release
            .get("html_url")
            .and_then(Value::as_str)
            .unwrap_or(RELEASES_PAGE)
            .to_string(),
        date: release
            .get("published_at")
            .and_then(Value::as_str)
            .and_then(|d| d.get(..10))
            .map(str::to_string),
        version: latest,
        download: assets.size,
        installed,
        file: assets.install,
    }))
}

fn get(url: &str) -> Result<Value, String> {
    let mut r = ureq::get(url)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/vnd.github+json")
        .config()
        .timeout_global(Some(Duration::from_secs(10)))
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(|e| e.to_string())?;
    match r.status().as_u16() {
        200..=299 => {
            let body = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
            serde_json::from_str(&body).map_err(|e| e.to_string())
        }
        404 => Err("There are no releases to look at yet".into()),
        403 | 429 => Err("GitHub says too many questions just now; try again in a while".into()),
        code => Err(format!("GitHub answered with status {code}")),
    }
}

/// Ask GitHub for the latest release. Blocking: run it off the main loop.
pub fn check(kind: Kind) -> Result<Found, String> {
    let release = get(API)?;
    read_release(
        &release,
        env!("CARGO_PKG_VERSION"),
        kind,
        std::env::consts::ARCH,
        |url| get(url).ok(),
    )
}

/// What this copy takes on disk now, measured the way the release's sizes
/// file measures a new one: the program file; for a Flatpak all of the
/// app's files; for a package the program and what's in its own folder.
pub fn installed_now(kind: Kind) -> Option<u64> {
    let all_of = |dir: &Path| -> u64 {
        walkdir::WalkDir::new(dir)
            .into_iter()
            .flatten()
            .filter_map(|e| e.metadata().ok())
            .filter(|m| m.is_file())
            .map(|m| m.len())
            .sum()
    };
    let program = || {
        let exe = std::env::current_exe().ok()?;
        let size = std::fs::metadata(&exe).ok()?.len();
        Some((exe, size))
    };
    match kind {
        Kind::Flatpak => Some(all_of(Path::new("/app"))),
        Kind::Release | Kind::Local | Kind::Source => program().map(|(_, size)| size),
        Kind::Rpm | Kind::Deb => program()
            .map(|(exe, size)| size + crate::host::own_folder(&exe).map_or(0, |d| all_of(&d))),
        Kind::System | Kind::Development => None,
    }
}

/// How the disk space changes, as a sentence for the answer.
pub fn disk_change(
    now: Option<u64>,
    installed: Option<u64>,
    format: impl Fn(u64) -> String,
) -> String {
    match (now, installed) {
        (Some(now), Some(new)) if new >= now => {
            format!(
                "Once installed, it takes about {} more disk space than now",
                format(new - now)
            )
        }
        (Some(now), Some(new)) => {
            format!(
                "Once installed, it takes about {} less disk space than now",
                format(now - new)
            )
        }
        (None, Some(new)) => format!(
            "Once installed, it takes about {} of disk space",
            format(new)
        ),
        _ => "The release doesn’t say how much disk space it takes".into(),
    }
}

// ---- Download and Install --------------------------------------------------

/// Where the update is fetched from. Anything else is refused.
const TRUSTED: &str = "https://github.com/taara-apps/raag/releases/download/";

/// SHA-256 of some bytes, as lowercase hex (so no extra crate is needed to
/// check a download).
pub fn sha256_hex(mut feed: impl FnMut(&mut dyn FnMut(&[u8]))) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    fn block(h: &mut [u32; 8], chunk: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, b) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*b);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = *h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [
                t1.wrapping_add(t2),
                v[0],
                v[1],
                v[2],
                v[3].wrapping_add(t1),
                v[4],
                v[5],
                v[6],
            ];
        }
        for (a, b) in h.iter_mut().zip(v) {
            *a = a.wrapping_add(b);
        }
    }
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut pending: Vec<u8> = Vec::new();
    let mut total: u64 = 0;
    feed(&mut |data: &[u8]| {
        total += data.len() as u64;
        pending.extend_from_slice(data);
        let whole = pending.len() / 64 * 64;
        for chunk in pending[..whole].as_chunks::<64>().0 {
            block(&mut h, chunk);
        }
        pending.drain(..whole);
    });
    pending.push(0x80);
    while pending.len() % 64 != 56 {
        pending.push(0);
    }
    pending.extend_from_slice(&(total * 8).to_be_bytes());
    for chunk in pending.as_chunks::<64>().0 {
        block(&mut h, chunk);
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

/// The checksum a `SHA256SUMS` file lists for `name`.
pub fn checksum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, file) = line.split_once(char::is_whitespace)?;
        let file = file.trim_start().trim_start_matches('*');
        (file == name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

fn fetch(url: &str, limit: Duration) -> Result<ureq::Body, String> {
    let r = ureq::get(url)
        .header("User-Agent", USER_AGENT)
        .config()
        .timeout_global(Some(limit))
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(|e| format!("couldn’t reach GitHub ({e})"))?;
    match r.status().as_u16() {
        200..=299 => Ok(r.into_body()),
        code => Err(format!(
            "GitHub answered with status {code} for the download"
        )),
    }
}

/// The last few lines of what a program said, for an error.
fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(4)..].join(" / ")
}

/// How far an update has got.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stage {
    /// Bytes so far.
    Downloading(u64),
    /// Against the release's checksums.
    Checking,
    /// From here on it can't be stopped.
    Installing,
}

/// Stops an update, up to the moment its installer starts.
#[derive(Default)]
pub struct Stop(AtomicU8);

impl Stop {
    const RUNNING: u8 = 0;
    const STOPPED: u8 = 1;
    const INSTALLING: u8 = 2;

    fn turn(&self, to: u8) -> bool {
        let (r, a) = (Ordering::AcqRel, Ordering::Acquire);
        self.0.compare_exchange(Self::RUNNING, to, r, a).is_ok()
    }

    /// Stop the update. False when it's too late for that.
    pub fn stop(&self) -> bool {
        self.turn(Self::STOPPED)
    }

    pub fn stopped(&self) -> bool {
        self.0.load(Ordering::Acquire) == Self::STOPPED
    }

    fn check(&self) -> Result<(), String> {
        if self.stopped() {
            Err("it was stopped".into())
        } else {
            Ok(())
        }
    }

    /// The installer is about to start, unless the update was stopped.
    fn begin_installing(&self) -> Result<(), String> {
        if self.turn(Self::INSTALLING) {
            Ok(())
        } else {
            Err("it was stopped".into())
        }
    }
}

/// Download the new ready-built Raag, check it, and run its installer to
/// update this copy, telling `tell` how it goes. Blocking: run it off the
/// main loop. `work` is a folder of Raag's own to unpack in; what this
/// leaves there is removed after.
pub fn install(
    files: &InstallFiles,
    version: &str,
    work: &Path,
    stop: &Stop,
    tell: &dyn Fn(Stage),
) -> Result<(), String> {
    // The only folder this ever empties is Raag's own scratch folder.
    if !work.ends_with("raag/update") {
        return Err("the working folder isn’t Raag’s own".into());
    }
    for url in [&files.url, &files.sums_url] {
        if !url.starts_with(TRUSTED) {
            return Err("the release points somewhere other than this project’s GitHub".into());
        }
    }
    install_from(files, version, work, stop, tell)
}

fn install_from(
    files: &InstallFiles,
    version: &str,
    base: &Path,
    stop: &Stop,
    tell: &dyn Fn(Stage),
) -> Result<(), String> {
    use std::io::{Read, Write};
    // Each try has a folder of its own: one that was stopped may still be
    // waiting for the network when the next one starts.
    static TRY: AtomicU32 = AtomicU32::new(0);
    let n = TRY.fetch_add(1, Ordering::Relaxed);
    if n == 0 {
        // Whatever a crash left behind.
        let _ = std::fs::remove_dir_all(base);
    }
    let work = &base.join(format!("{}-{n}", std::process::id()));
    std::fs::create_dir_all(work)
        .map_err(|e| format!("couldn’t make a folder to work in ({e})"))?;
    let result = (|| {
        // The published checksum first: if it isn't there, nothing is downloaded.
        let sums = fetch(&files.sums_url, Duration::from_secs(30))?
            .read_to_string()
            .map_err(|e| format!("couldn’t read the checksums ({e})"))?;
        let want = checksum_for(&sums, &files.name)
            .ok_or("the release’s checksums don’t list this download")?;

        stop.check()?;
        tell(Stage::Downloading(0));
        let archive = work.join(&files.name);
        let mut body = fetch(&files.url, Duration::from_secs(20 * 60))?;
        let mut out = std::fs::File::create(&archive)
            .map_err(|e| format!("couldn’t save the download ({e})"))?;
        let mut reader = body.as_reader();
        let mut buf = vec![0u8; 64 * 1024];
        let mut got: u64 = 0;
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("the download broke off ({e})"))?;
            if n == 0 {
                break;
            }
            got += n as u64;
            if got > files.size.saturating_add(1024 * 1024) {
                return Err("the download is bigger than the release says".into());
            }
            stop.check()?;
            out.write_all(&buf[..n])
                .map_err(|e| format!("couldn’t save the download ({e})"))?;
            tell(Stage::Downloading(got));
        }
        out.flush().map_err(|e| e.to_string())?;
        drop(out);
        if got != files.size {
            return Err(format!(
                "the download is incomplete ({got} of {} bytes)",
                files.size
            ));
        }

        tell(Stage::Checking);
        let mut file = std::fs::File::open(&archive).map_err(|e| e.to_string())?;
        let mut read_err = None;
        let have = sha256_hex(|sink| {
            let mut chunk = vec![0u8; 64 * 1024];
            loop {
                match file.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => sink(&chunk[..n]),
                    Err(e) => {
                        read_err = Some(e.to_string());
                        break;
                    }
                }
            }
        });
        if let Some(e) = read_err {
            return Err(format!("couldn’t check the download ({e})"));
        }
        if have != want {
            return Err(
                "the download doesn’t match the release’s checksum, so it was not installed".into(),
            );
        }

        let tar = std::process::Command::new("tar")
            .arg("-xzf")
            .arg(&archive)
            .arg("--no-same-owner")
            .arg("-C")
            .arg(work)
            .output()
            .map_err(|e| format!("couldn’t run tar to unpack it ({e})"))?;
        if !tar.status.success() {
            return Err(format!(
                "couldn’t unpack the download ({})",
                tail(&String::from_utf8_lossy(&tar.stderr))
            ));
        }
        let dir = work.join(files.name.trim_end_matches(".tar.gz"));
        let script = dir.join("install.sh");
        if !script.is_file() {
            return Err("the download has no installer in it".into());
        }
        stop.begin_installing()?;
        tell(Stage::Installing);
        // --yes: update this copy, never add a second one. No YouTube
        // tools: the ones already set up are kept, and nothing new is
        // fetched behind the person's back.
        let run = std::process::Command::new("bash")
            .arg(&script)
            .args(["--yes", "--no-youtube"])
            .env("RAAG_INSTALL_PAUSE", "0")
            .current_dir(&dir)
            .output()
            .map_err(|e| format!("couldn’t run the installer ({e})"))?;
        let said = String::from_utf8_lossy(&run.stdout).to_string()
            + &String::from_utf8_lossy(&run.stderr);
        if !run.status.success() {
            return Err(format!("the installer stopped: {}", tail(&said)));
        }
        if !said.contains("Raag is installed") {
            return Err(format!(
                "the installer didn’t change anything: {}",
                tail(&said)
            ));
        }
        crate::log::info(&format!("updated to Raag {version}"));
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(work);
    // Gone too, unless another try is using it.
    let _ = std::fs::remove_dir(base);
    result
}

/// How to update a copy that doesn't update itself.
#[derive(Debug, PartialEq)]
pub struct HowTo {
    /// "Installed with Flatpak".
    pub from: &'static str,
    pub about: String,
    pub steps: Vec<&'static str>,
    /// For a terminal.
    pub command: Option<String>,
}

/// How to update, in the way this copy was installed.
pub fn how_to(kind: Kind, update: &Update) -> HowTo {
    let arch = std::env::consts::ARCH;
    let file = match kind {
        Kind::Flatpak | Kind::Rpm | Kind::Deb => file_for(kind, &update.version, arch),
        _ => file_for(Kind::Release, &update.version, arch),
    };
    match kind {
        // The Flatpak comes from the release page as a single file: there's
        // no store behind it that would bring updates by itself.
        Kind::Flatpak => HowTo {
            from: "Installed with Flatpak",
            about: format!("Download {file} from the release page. Installing it updates this copy; your library and settings stay."),
            steps: vec![
                "Download it from the release page",
                "Open it with Software, or use the command in your Downloads folder",
                "Restart Raag when it’s done",
            ],
            command: Some(format!("flatpak install ./{file}")),
        },
        Kind::Source => HowTo {
            from: "Built from the source",
            about: "You built this copy yourself, so the update is built the same way. That needs a few GB of free space while it works.".into(),
            steps: vec![
                "Open a terminal in your Raag folder",
                "Get the new source and install it",
                "Restart Raag when it’s done",
            ],
            command: Some("git pull && ./scripts/install-local.sh".into()),
        },
        Kind::Release => HowTo {
            from: "Installed from the download",
            about: format!("This release has no file Raag can install by itself. If {file} is on the release page, you can install it by hand."),
            steps: vec![
                "Download it from the release page and unpack it",
                "Run its install.sh, which offers to update this copy",
                "Restart Raag when it’s done",
            ],
            command: None,
        },
        Kind::Local => HowTo {
            from: "Installed in your home folder",
            about: format!("If you built Raag yourself, run the command below in your Raag folder. If you installed the download, get {file} from the release page and run its install.sh."),
            steps: vec![],
            command: Some("git pull && ./scripts/install-local.sh".into()),
        },
        Kind::Rpm | Kind::Deb => HowTo {
            from: "Installed from a package",
            about: format!("Download {file} from the release page. Installing it updates this copy; your library and settings stay."),
            steps: vec![
                "Download it from the release page",
                "Open it and choose Install, or use the command in your Downloads folder",
                "Restart Raag when it’s done",
            ],
            command: Some(match kind {
                Kind::Rpm => format!("sudo dnf install ./{file}"),
                _ => format!("sudo apt install ./{file}"),
            }),
        },
        Kind::System | Kind::Development => HowTo {
            from: "Installed by your distribution",
            about: "The update comes from your distribution, which can take a little longer to have it.".into(),
            steps: vec![
                "Open Software, or your package manager",
                "Look for updates and choose Raag",
                "Restart Raag when it’s done",
            ],
            command: None,
        },
    }
}

/// Whether the daily look is due: a day since the last one that worked.
/// A clock set back doesn't put it off for ever.
pub fn due(now: i64, last: i64) -> bool {
    last > now || now - last >= 24 * 60 * 60
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release() -> Value {
        json!({
            "tag_name": "v0.3.0",
            "html_url": "https://github.com/taara-apps/raag/releases/tag/v0.3.0",
            "body": "Raag 0.3.0 does more.\r\n\r\n## What's new\r\n\r\n- **Updates.** Check from the menu.\r\n- Faster `scan`.\r\n",
            "assets": [
                {"name": "raag-0.3.0-x86_64-linux.tar.gz", "size": 6_000_000},
                {"name": "raag-0.3.0.flatpak", "size": 11_000_000},
                {"name": "raag-0.3.0.tar.gz", "size": 1_300_000},
                {"name": "raag-0.3.0-sizes.json", "size": 60, "browser_download_url": "https://example.test/sizes.json"},
            ]
        })
    }

    #[test]
    fn compares_versions_by_number_not_by_text() {
        assert!(newer("0.10.0", "0.9.9"));
        assert!(newer("v1.0", "0.9.9"));
        assert!(newer("0.2.3", "0.2.2"));
        assert!(!newer("0.2.2", "0.2.2"));
        assert!(!newer("0.2.1", "0.2.2"));
        assert!(!newer("0.2", "0.2.0"));
        assert!(!newer("nightly", "0.2.2"));
    }

    #[test]
    fn finds_the_right_download_for_each_kind() {
        let sizes = |_: &str| {
            Some(json!({"release": 20_000_000, "flatpak": 40_000_000, "source": 21_000_000}))
        };
        let found = |kind| match read_release(&release(), "0.2.2", kind, "x86_64", sizes).unwrap() {
            Found::Newer(u) => u,
            other => panic!("{other:?}"),
        };
        assert_eq!(found(Kind::Flatpak).download, Some(11_000_000));
        assert_eq!(found(Kind::Flatpak).installed, Some(40_000_000));
        assert_eq!(found(Kind::Release).download, Some(6_000_000));
        assert_eq!(found(Kind::Source).download, Some(1_300_000));
        assert_eq!(found(Kind::Source).installed, Some(21_000_000));
        // The packages from the release page say how to install them.
        for (kind, command) in [
            (Kind::Flatpak, "flatpak install ./raag-1.2.3.flatpak"),
            (Kind::Rpm, "sudo dnf install ./raag-1.2.3-"),
            (Kind::Deb, "sudo apt install ./raag-1.2.3-"),
        ] {
            let mut u = found(kind);
            u.version = "1.2.3".into();
            assert!(how_to(kind, &u).command.unwrap().starts_with(command));
        }
        // A distro package is the distro's to download.
        assert_eq!(found(Kind::System).download, None);
        assert_eq!(found(Kind::System).installed, None);
        assert_eq!(found(Kind::Release).version, "0.3.0");
    }

    #[test]
    fn says_nothing_rather_than_guess_sizes() {
        // No sizes file, or one that can't be read: the download size
        // still shows, the installed size doesn't.
        for fetched in [None, Some(json!({"nope": 1}))] {
            let f = read_release(&release(), "0.2.2", Kind::Release, "aarch64", |_| {
                fetched.clone()
            });
            let Found::Newer(u) = f.unwrap() else {
                panic!()
            };
            // No aarch64 build in this release.
            assert_eq!(u.download, None);
            assert_eq!(u.installed, None);
        }
    }

    #[test]
    fn up_to_date_and_odd_answers() {
        let same = read_release(&release(), "0.3.0", Kind::Flatpak, "x86_64", |_| None);
        assert_eq!(same, Ok(Found::Current("0.3.0".into())));
        let ahead = read_release(&release(), "0.4.0", Kind::Flatpak, "x86_64", |_| None);
        assert_eq!(ahead, Ok(Found::Current("0.3.0".into())));
        assert!(read_release(&json!({}), "0.2.2", Kind::Flatpak, "x86_64", |_| None).is_err());
    }

    #[test]
    fn notes_are_plain_text() {
        let Found::Newer(u) =
            read_release(&release(), "0.2.2", Kind::Flatpak, "x86_64", |_| None).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            u.notes,
            "Raag 0.3.0 does more.\n\nWhat's new\n\n• Updates. Check from the menu.\n• Faster scan."
        );
    }

    #[test]
    fn picks_out_whats_new() {
        let notes = "Out now.\n\n• One\n• Two\n• Three\n• Four\n• Five\n• Six";
        assert_eq!(highlights(notes), ["One", "Two", "Three", "Four", "Five"]);
        assert_eq!(
            highlights("Just fixes.\n\nSee you."),
            ["Just fixes.", "See you."]
        );
        assert!(highlights("").is_empty());
    }

    #[test]
    fn looks_once_a_day() {
        const DAY: i64 = 24 * 60 * 60;
        assert!(due(1_000_000, 0));
        assert!(!due(1_000_000, 1_000_000 - DAY + 1));
        assert!(due(1_000_000, 1_000_000 - DAY));
        // The clock was wrong last time.
        assert!(due(1_000_000, 9_000_000));
    }

    #[test]
    fn says_how_the_disk_changes() {
        let mb = |b: u64| format!("{} MB", b / 1_000_000);
        assert_eq!(
            disk_change(Some(20_000_000), Some(25_000_000), mb),
            "Once installed, it takes about 5 MB more disk space than now"
        );
        assert_eq!(
            disk_change(Some(30_000_000), Some(25_000_000), mb),
            "Once installed, it takes about 5 MB less disk space than now"
        );
        assert_eq!(
            disk_change(None, Some(25_000_000), mb),
            "Once installed, it takes about 25 MB of disk space"
        );
        assert!(disk_change(Some(1), None, mb).contains("doesn’t say"));
    }

    #[test]
    fn knows_how_it_was_installed() {
        let home = Path::new("/home/me");
        let local = Path::new("/home/me/.local/bin/raag");
        assert_eq!(classify(local, home, true, false, None), Kind::Flatpak);
        assert_eq!(classify(local, home, false, true, None), Kind::Development);
        assert_eq!(
            classify(local, home, false, false, Some("source\n")),
            Kind::Source
        );
        assert_eq!(
            classify(local, home, false, false, Some("release")),
            Kind::Release
        );
        assert_eq!(classify(local, home, false, false, None), Kind::Local);
        assert_eq!(
            classify(Path::new("/usr/bin/raag"), home, false, false, None),
            Kind::System
        );
        for (says, kind) in [("rpm\n", Kind::Rpm), ("deb\n", Kind::Deb)] {
            let exe = Path::new("/usr/bin/raag");
            assert_eq!(classify(exe, home, false, false, Some(says)), kind);
        }
        assert_eq!(
            classify(
                Path::new("/home/me/code/raag/target/release/raag"),
                home,
                false,
                false,
                None
            ),
            Kind::Development
        );
    }

    #[test]
    fn sha256_matches_the_known_answers() {
        assert_eq!(
            sha256_hex(|_| {}),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(|sink| sink(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // In pieces, across the 64-byte block edge: same answer as in one go.
        let long = vec![b'a'; 1000];
        let whole = sha256_hex(|sink| sink(&long));
        let pieces = sha256_hex(|sink| {
            for c in long.chunks(37) {
                sink(c);
            }
        });
        assert_eq!(whole, pieces);
        assert_eq!(
            whole,
            "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3"
        );
    }

    #[test]
    fn finds_a_files_checksum() {
        let h = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let sums = format!("{h}  raag-1.0.0.tar.gz\n{h}  other\nnot a line\n");
        assert_eq!(checksum_for(&sums, "raag-1.0.0.tar.gz").as_deref(), Some(h));
        assert_eq!(checksum_for(&sums, "missing"), None);
        assert_eq!(
            checksum_for("short  raag-1.0.0.tar.gz", "raag-1.0.0.tar.gz"),
            None
        );
    }

    #[test]
    fn only_a_ready_built_install_can_update_itself() {
        let mut release = release();
        release["tag_name"] = json!("v0.4.0");
        release["assets"] = json!([
            {"name": "raag-0.4.0-x86_64-linux.tar.gz", "size": 6_000_000,
             "browser_download_url": "https://github.com/taara-apps/raag/releases/download/v0.4.0/raag-0.4.0-x86_64-linux.tar.gz"},
            {"name": "SHA256SUMS", "size": 300,
             "browser_download_url": "https://github.com/taara-apps/raag/releases/download/v0.4.0/SHA256SUMS"},
        ]);
        let file = |kind| match read_release(&release, "0.3.0", kind, "x86_64", |_| None) {
            Ok(Found::Newer(u)) => u.file,
            other => panic!("{other:?}"),
        };
        let f = file(Kind::Release).expect("a ready-built install can update");
        assert_eq!(f.name, "raag-0.4.0-x86_64-linux.tar.gz");
        assert_eq!(f.size, 6_000_000);
        assert!(file(Kind::Flatpak).is_none());
        assert!(file(Kind::Source).is_none());
        assert!(file(Kind::Local).is_none());
        // Without the checksums file there is nothing to check against.
        release["assets"].as_array_mut().unwrap().pop();
        assert!(matches!(
            read_release(&release, "0.3.0", Kind::Release, "x86_64", |_| None),
            Ok(Found::Newer(Update { file: None, .. }))
        ));
    }

    #[test]
    fn refuses_files_from_anywhere_else() {
        let f = InstallFiles {
            name: "raag-9.9.9-x86_64-linux.tar.gz".into(),
            url: "https://evil.example/raag.tar.gz".into(),
            size: 1,
            sums_url: "https://github.com/taara-apps/raag/releases/download/v9/SHA256SUMS".into(),
        };
        let work = std::env::temp_dir().join("raag-update-test-refuse/raag/update");
        assert!(install(&f, "9.9.9", &work, &Stop::default(), &|_| ()).is_err());
        // Never empties a folder that isn't Raag's own scratch folder.
        let precious = std::env::temp_dir().join("raag-update-test-precious");
        std::fs::create_dir_all(&precious).unwrap();
        std::fs::write(precious.join("keep.txt"), "mine").unwrap();
        let good = InstallFiles {
            url: "https://github.com/taara-apps/raag/releases/download/v9/x.tar.gz".into(),
            ..f
        };
        assert!(install(&good, "9.9.9", &precious, &Stop::default(), &|_| ()).is_err());
        assert!(precious.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(&precious);
    }

    /// The whole update, against a tiny local server: download, check, unpack,
    /// run the installer. A wrong checksum must stop it before any unpacking.
    #[test]
    fn updates_from_a_download_and_refuses_a_bad_one() {
        use std::io::{Read, Write};
        let base = std::env::temp_dir().join(format!("raag-update-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let pack = base.join("pack/raag-9.9.9-x86_64-linux");
        std::fs::create_dir_all(&pack).unwrap();
        std::fs::write(
            pack.join("install.sh"),
            "#!/bin/sh\ntouch \"$PWD/../../../ran-with-$1-$2\"\necho 'Raag is installed.'\n",
        )
        .unwrap();
        let name = "raag-9.9.9-x86_64-linux.tar.gz";
        let tar = std::process::Command::new("tar")
            .args(["-czf"])
            .arg(base.join(name))
            .arg("-C")
            .arg(base.join("pack"))
            .arg("raag-9.9.9-x86_64-linux")
            .status()
            .unwrap();
        assert!(tar.success());
        let bytes = std::fs::read(base.join(name)).unwrap();
        let good = sha256_hex(|sink| sink(&bytes));
        let sums_ok = format!("{good}  {name}\n");
        let sums_bad = format!("{}  {name}\n", "0".repeat(64));

        let serve = |sums: String, bytes: Vec<u8>| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            std::thread::spawn(move || {
                for _ in 0..2 {
                    let Ok((mut c, _)) = listener.accept() else {
                        return;
                    };
                    let mut req = [0u8; 2048];
                    let n = c.read(&mut req).unwrap_or(0);
                    let head = String::from_utf8_lossy(&req[..n]).to_string();
                    let body = if head.starts_with("GET /sums") {
                        sums.clone().into_bytes()
                    } else {
                        bytes.clone()
                    };
                    let _ = write!(
                        c,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = c.write_all(&body);
                }
            });
            port
        };
        let files = |port: u16| InstallFiles {
            name: name.into(),
            url: format!("http://127.0.0.1:{port}/file"),
            size: bytes.len() as u64,
            sums_url: format!("http://127.0.0.1:{port}/sums"),
        };

        let work = base.join("work");
        let port = serve(sums_bad, bytes.clone());
        let err =
            install_from(&files(port), "9.9.9", &work, &Stop::default(), &|_| ()).unwrap_err();
        assert!(err.contains("checksum"), "{err}");
        assert!(!base.join("ran-with---yes---no-youtube").exists());

        // Stopped on the way: nothing is installed, nothing is left behind.
        let port = serve(sums_ok.clone(), bytes.clone());
        let stop = Stop::default();
        let tell = |s| {
            if s == Stage::Checking {
                assert!(stop.stop());
            }
        };
        let err = install_from(&files(port), "9.9.9", &work, &stop, &tell).unwrap_err();
        assert!(err.contains("stopped"), "{err}");
        assert!(!base.join("ran-with---yes---no-youtube").exists());
        assert!(!work.exists());

        let port = serve(sums_ok, bytes.clone());
        let told = std::cell::RefCell::new(Vec::new());
        let tell = |s| told.borrow_mut().push(s);
        let stop = Stop::default();
        install_from(&files(port), "9.9.9", &work, &stop, &tell).expect("a good download installs");
        let told = told.into_inner();
        assert_eq!(told[0], Stage::Downloading(0));
        assert!(told.contains(&Stage::Downloading(bytes.len() as u64)));
        assert_eq!(told[told.len() - 2..], [Stage::Checking, Stage::Installing]);
        assert!(!stop.stop(), "too late to stop it");
        assert!(base.join("pack").exists());
        assert!(!work.exists(), "the working folder is cleaned up");
        let _ = std::fs::remove_dir_all(&base);
    }
}
