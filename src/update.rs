//! Looking for a newer Raag on GitHub: only when the person asks, from the
//! main menu. Raag says it is about to connect, asks, and then makes one
//! request for the latest release (and a second for its sizes file, if the
//! release has one). Nothing is downloaded or installed: the answer is the
//! version, what's new, how much it is to download, how the disk space
//! changes, and how to update the way this copy of Raag was installed.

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

/// The file to download for `kind` among the release's assets, with its
/// size, and the name of the sizes file if the release has one.
fn pick_assets(
    release: &Value,
    kind: Kind,
    version: &str,
    arch: &str,
) -> (Option<u64>, Option<String>) {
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
    let size = assets
        .iter()
        .find(|a| a.get("name").and_then(Value::as_str) == Some(wanted.as_str()))
        .and_then(|a| a.get("size")?.as_u64());
    let sizes_name = format!("raag-{version}-sizes.json");
    let sizes_url = assets
        .iter()
        .find(|a| a.get("name").and_then(Value::as_str) == Some(sizes_name.as_str()))
        .and_then(|a| a.get("browser_download_url")?.as_str().map(str::to_string));
    (size, sizes_url)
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
    let (download, sizes_url) = pick_assets(release, kind, &latest, arch);
    let installed = sizes_url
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
        download,
        installed,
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
}
