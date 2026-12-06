//! Looking for a newer Raag on GitHub: only when the person asks, from the
//! main menu. Raag says it is about to connect, asks, and then makes one
//! request for the latest release (and a second for its sizes file, if the
//! release has one). Looking costs nothing but those requests: the answer is
//! the version, what's new, how much it is to download, how the disk space
//! changes, and how to update the way this copy of Raag was installed.
//!
//! A copy installed from the ready-built download can also update itself,
//! but only when the person presses Download and Install: the file is
//! fetched from this project's own GitHub release, checked against the
//! release's published checksums, unpacked, and its `install.sh` run.

use std::path::Path;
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
    /// The distro's own package.
    System,
    /// A development build or a `cargo run`: not something that updates.
    Development,
}

/// Which kind of install this is, from where the program is. `marker` is
/// what the install scripts wrote in `~/.local/share/raag/install-kind`.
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
        Kind::System
    } else {
        Kind::Development
    }
}

/// The kind of this running copy.
pub fn kind() -> Kind {
    let home = gtk::glib::home_dir();
    let exe = std::env::current_exe().unwrap_or_default();
    let marker = std::fs::read_to_string(gtk::glib::user_data_dir().join("raag/install-kind")).ok();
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

/// What the release offers for `kind`.
struct Assets {
    /// The download's size, when there is a file.
    size: Option<u64>,
    sizes_url: Option<String>,
    /// For a ready-built install: everything needed to update it in place.
    install: Option<InstallFiles>,
}

/// The file to download for `kind` among the release's assets, with its
/// size, and the sizes file if the release has one.
fn pick_assets(release: &Value, kind: Kind, version: &str, arch: &str) -> Assets {
    let assets = release
        .get("assets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let wanted = match kind {
        Kind::Flatpak => format!("raag-{version}.flatpak"),
        Kind::Release | Kind::Local => format!("raag-{version}-{arch}-linux.tar.gz"),
        Kind::Source => format!("raag-{version}.tar.gz"),
        Kind::System | Kind::Development => String::new(),
    };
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
/// file measures a new one: the program file, or for a Flatpak all of the
/// app's files.
pub fn installed_now(kind: Kind) -> Option<u64> {
    match kind {
        Kind::Flatpak => Some(
            walkdir::WalkDir::new("/app")
                .into_iter()
                .flatten()
                .filter_map(|e| e.metadata().ok())
                .filter(|m| m.is_file())
                .map(|m| m.len())
                .sum(),
        ),
        Kind::Release | Kind::Local | Kind::Source => {
            std::fs::metadata(std::env::current_exe().ok()?)
                .ok()
                .map(|m| m.len())
        }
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
            format!("About {} more than now once installed", format(new - now))
        }
        (Some(now), Some(new)) => {
            format!("About {} less than now once installed", format(now - new))
        }
        (None, Some(new)) => format!("Takes about {} once installed", format(new)),
        _ => "The release doesn't say how much room it takes".into(),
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

/// Download the new ready-built Raag, check it, and run its installer to
/// update this copy. Blocking: run it off the main loop. `work` is a folder
/// of Raag's own to unpack in; it is emptied first and removed after.
pub fn install(files: &InstallFiles, version: &str, work: &Path) -> Result<(), String> {
    // The only folder this ever empties is Raag's own scratch folder.
    if !work.ends_with("raag/update") {
        return Err("the working folder isn’t Raag’s own".into());
    }
    for url in [&files.url, &files.sums_url] {
        if !url.starts_with(TRUSTED) {
            return Err("the release points somewhere other than this project’s GitHub".into());
        }
    }
    install_from(files, version, work)
}

fn install_from(files: &InstallFiles, version: &str, work: &Path) -> Result<(), String> {
    use std::io::{Read, Write};
    let _ = std::fs::remove_dir_all(work);
    std::fs::create_dir_all(work)
        .map_err(|e| format!("couldn’t make a folder to work in ({e})"))?;
    let result = (|| {
        // The published checksum first: if it isn't there, nothing is downloaded.
        let sums = fetch(&files.sums_url, Duration::from_secs(30))?
            .read_to_string()
            .map_err(|e| format!("couldn’t read the checksums ({e})"))?;
        let want = checksum_for(&sums, &files.name)
            .ok_or("the release’s checksums don’t list this download")?;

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
            out.write_all(&buf[..n])
                .map_err(|e| format!("couldn’t save the download ({e})"))?;
        }
        out.flush().map_err(|e| e.to_string())?;
        drop(out);
        if got != files.size {
            return Err(format!(
                "the download is incomplete ({got} of {} bytes)",
                files.size
            ));
        }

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
    result
}

/// How to update, in the way this copy was installed.
pub fn how_to(kind: Kind, update: &Update) -> String {
    let arch = std::env::consts::ARCH;
    let v = &update.version;
    match kind {
        Kind::Flatpak => format!(
            "Update with GNOME Software, or in a terminal: flatpak update {}",
            crate::config::APP_ID
        ),
        Kind::Release => format!(
            "Download raag-{v}-{arch}-linux.tar.gz from the release page, unpack it and run ./install.sh. It offers to update this copy."
        ),
        Kind::Source => "In your Raag folder, run git pull, then ./scripts/install-local.sh. It offers to update this copy.".into(),
        Kind::Local => format!(
            "If you built Raag yourself: git pull, then ./scripts/install-local.sh. If you installed the download: get raag-{v}-{arch}-linux.tar.gz from the release page and run its ./install.sh."
        ),
        Kind::System => "This Raag came from your distribution: update it with your software centre or package manager when the new version reaches it.".into(),
        Kind::Development => "This is a development build; it isn't updated this way.".into(),
    }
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
    fn says_how_the_disk_changes() {
        let mb = |b: u64| format!("{} MB", b / 1_000_000);
        assert_eq!(
            disk_change(Some(20_000_000), Some(25_000_000), mb),
            "About 5 MB more than now once installed"
        );
        assert_eq!(
            disk_change(Some(30_000_000), Some(25_000_000), mb),
            "About 5 MB less than now once installed"
        );
        assert_eq!(
            disk_change(None, Some(25_000_000), mb),
            "Takes about 25 MB once installed"
        );
        assert!(disk_change(Some(1), None, mb).contains("doesn't say"));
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
        assert!(install(&f, "9.9.9", &work).is_err());
        // Never empties a folder that isn't Raag's own scratch folder.
        let precious = std::env::temp_dir().join("raag-update-test-precious");
        std::fs::create_dir_all(&precious).unwrap();
        std::fs::write(precious.join("keep.txt"), "mine").unwrap();
        let good = InstallFiles {
            url: "https://github.com/taara-apps/raag/releases/download/v9/x.tar.gz".into(),
            ..f
        };
        assert!(install(&good, "9.9.9", &precious).is_err());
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
            "#!/bin/sh\ntouch \"$PWD/../../ran-with-$1-$2\"\necho 'Raag is installed.'\n",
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
        let err = install_from(&files(port), "9.9.9", &work).unwrap_err();
        assert!(err.contains("checksum"), "{err}");
        assert!(!base.join("ran-with---yes---no-youtube").exists());

        let port = serve(sums_ok, bytes.clone());
        install_from(&files(port), "9.9.9", &work).expect("a good download installs");
        assert!(base.join("pack").exists());
        assert!(!work.exists(), "the working folder is cleaned up");
        let _ = std::fs::remove_dir_all(&base);
    }
}
