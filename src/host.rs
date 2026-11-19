//! Programs and files on the computer itself.
//!
//! Normally Raag starts programs (gytmdl's Python, `pw-dump`, Settings)
//! directly. Inside a Flatpak the sandbox can't see them, so they are
//! started on the host with `flatpak-spawn --host`, which the manifest
//! allows (`--talk-name=org.freedesktop.Flatpak`). The few host files Raag
//! looks at (gytmdl's launcher, which browsers have a login) are checked the
//! same way, so the sandbox itself never reads them.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;

/// Whether Raag is running inside a Flatpak.
pub fn in_flatpak() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| Path::new("/.flatpak-info").exists())
}

/// A host program, with these environment variables (and no others from
/// Raag's environment inside a Flatpak).
pub fn command_with_env(program: impl AsRef<OsStr>, env: &[(&str, &OsStr)]) -> Command {
    if in_flatpak() {
        let mut c = Command::new("flatpak-spawn");
        // --watch-bus: the program ends when Raag does.
        c.arg("--host").arg("--watch-bus");
        for (key, value) in env {
            let mut arg = OsString::from(format!("--env={key}="));
            arg.push(value);
            c.arg(arg);
        }
        c.arg(program);
        c
    } else {
        let mut c = Command::new(program);
        for (key, value) in env {
            c.env(key, value);
        }
        c
    }
}

/// A host program.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    command_with_env(program, &[])
}

/// Whether `path` is a file on the host (following links).
pub fn is_file(path: &Path) -> bool {
    if in_flatpak() {
        quiet(command("test").arg("-f").arg(path)).is_some_and(|o| o.status.success())
    } else {
        path.is_file()
    }
}

/// The first line of a (small) file on the host.
pub fn first_line(path: &Path) -> Option<String> {
    let text = if in_flatpak() {
        let o = quiet(command("head").args(["-n", "1"]).arg(path))?;
        if !o.status.success() {
            return None;
        }
        String::from_utf8_lossy(&o.stdout).into_owned()
    } else {
        std::fs::read_to_string(path).ok()?
    };
    text.lines().next().map(str::to_string)
}

/// For each (folder, file name): whether a file of that name is at most
/// `depth` levels inside the folder on the host. One host call for all.
pub fn have_files(cases: &[(PathBuf, &str)], depth: usize) -> Vec<bool> {
    if !in_flatpak() {
        return cases
            .iter()
            .map(|(root, name)| {
                walkdir::WalkDir::new(root)
                    .max_depth(depth)
                    .into_iter()
                    .flatten()
                    .any(|e| e.file_name() == *name)
            })
            .collect();
    }
    let script = r#"depth="$1"; shift
while [ $# -ge 2 ]; do
  if [ -d "$1" ] && [ -n "$(find "$1" -maxdepth "$depth" -name "$2" -print -quit 2>/dev/null)" ]; then echo 1; else echo 0; fi
  shift 2
done"#;
    let mut cmd = command("sh");
    cmd.arg("-c").arg(script).arg("sh").arg(depth.to_string());
    for (root, name) in cases {
        cmd.arg(root).arg(name);
    }
    let answers: Vec<bool> = quiet(&mut cmd)
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(|l| l == "1")
                .collect()
        })
        .unwrap_or_default();
    // Couldn't ask: nothing found, rather than a guess.
    if answers.len() == cases.len() {
        answers
    } else {
        vec![false; cases.len()]
    }
}

/// Where a program is on the host's PATH, or in ~/.local/bin.
pub fn find_program(name: &str) -> Option<PathBuf> {
    if !in_flatpak() {
        return std::env::var_os("PATH")?
            .to_str()?
            .split(':')
            // A relative entry (".", "") would mean the current folder.
            .filter(|d| Path::new(d).is_absolute())
            .map(|d| Path::new(d).join(name))
            .chain([gtk::glib::home_dir().join(".local/bin").join(name)])
            .find(|p| p.exists());
    }
    let script =
        r#"command -v "$1" || { [ -x "$HOME/.local/bin/$1" ] && echo "$HOME/.local/bin/$1"; }"#;
    let o = quiet(command("sh").arg("-c").arg(script).arg("sh").arg(name))?;
    let path = String::from_utf8_lossy(&o.stdout)
        .lines()
        .next()?
        .trim()
        .to_string();
    path.starts_with('/').then(|| PathBuf::from(path))
}

fn quiet(cmd: &mut Command) -> Option<Output> {
    cmd.stdin(Stdio::null()).stderr(Stdio::null()).output().ok()
}
