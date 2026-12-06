//! Build steps Cargo runs before compiling Raag (with `cargo` and under
//! Meson alike):
//!
//! - The GSettings schema is compiled into OUT_DIR, so `cargo run` and the
//!   tests find it without installing anything (src/prefs.rs looks there
//!   first; installs put it in the system's schema folder).
//! - Every Blueprint file in data/ui/ is compiled to a `.ui` file and
//!   bundled, with the AppStream metainfo (which the About dialog reads),
//!   into `raag.gresource`, which main.rs builds into the program.

use std::path::{Path, PathBuf};
use std::process::Command;

const SCHEMA: &str = "data/io.github.taara_apps.Raag.gschema.xml";
const UI: &str = "data/ui";
const METAINFO: &str = "data/io.github.taara_apps.Raag.metainfo.xml.in";
/// Where the resources live inside the program.
const PREFIX: &str = "/io/github/taara_apps/Raag";

fn main() {
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    schema(&out);
    resources(&out);
    // Meson's -Dprofile=development: a development build (src/config.rs).
    println!("cargo::rustc-check-cfg=cfg(raag_devel)");
    println!("cargo:rerun-if-env-changed=RAAG_PROFILE");
    if std::env::var("RAAG_PROFILE").is_ok_and(|p| p == "development") {
        println!("cargo:rustc-cfg=raag_devel");
    }
}

fn schema(out: &Path) {
    println!("cargo:rerun-if-changed={SCHEMA}");
    let dir = out.join("schemas");
    std::fs::create_dir_all(&dir).expect("schema dir");
    std::fs::copy(SCHEMA, dir.join("io.github.taara_apps.Raag.gschema.xml")).expect("copy schema");
    run(
        Command::new("glib-compile-schemas")
            .arg("--strict")
            .arg(&dir),
        "glib-compile-schemas",
    );
    println!("cargo:rustc-env=RAAG_SCHEMA_DIR={}", dir.display());
}

fn resources(out: &Path) {
    println!("cargo:rerun-if-changed={UI}");
    let mut blueprints: Vec<PathBuf> = std::fs::read_dir(UI)
        .expect("data/ui")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "blp"))
        .collect();
    blueprints.sort();
    let ui_out = out.join("ui");
    let _ = std::fs::remove_dir_all(&ui_out);
    std::fs::create_dir_all(&ui_out).expect("ui dir");
    run(
        Command::new("blueprint-compiler")
            .arg("batch-compile")
            .arg(&ui_out)
            .arg(UI)
            .args(&blueprints),
        "blueprint-compiler",
    );

    // The metainfo, with this build's app ID filled in (as Meson does).
    println!("cargo:rerun-if-changed={METAINFO}");
    println!("cargo:rerun-if-env-changed=RAAG_APP_ID");
    let app_id =
        std::env::var("RAAG_APP_ID").unwrap_or_else(|_| "io.github.taara_apps.Raag".into());
    let metainfo = std::fs::read_to_string(METAINFO)
        .expect("metainfo")
        .replace("@APP_ID@", &app_id);
    std::fs::write(out.join("metainfo.xml"), metainfo).expect("write metainfo");

    let mut files = String::from("    <file>metainfo.xml</file>\n");
    for b in &blueprints {
        let name = b.with_extension("ui");
        let name = name.file_name().and_then(|n| n.to_str()).expect("ui name");
        files.push_str(&format!(
            "    <file preprocess=\"xml-stripblanks\">ui/{name}</file>\n"
        ));
    }
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<gresources>\n  <gresource prefix=\"{PREFIX}\">\n{files}  </gresource>\n</gresources>\n"
    );
    let manifest = out.join("raag.gresource.xml");
    std::fs::write(&manifest, xml).expect("write gresource.xml");
    run(
        Command::new("glib-compile-resources")
            .arg("--sourcedir")
            .arg(out)
            .arg("--target")
            .arg(out.join("raag.gresource"))
            .arg(&manifest),
        "glib-compile-resources",
    );
}

/// Run a build tool. When it isn't installed, or fails, say which one and
/// what installs it: this is the first thing someone building from source
/// meets, and "failed to run custom build command" says nothing.
fn run(cmd: &mut Command, what: &str) {
    let tool = cmd.get_program().to_string_lossy().into_owned();
    match cmd.status() {
        Ok(s) if s.success() => {}
        Ok(s) => panic!("{what}: `{tool}` failed ({s}). Its message is above, under \"stderr\"."),
        Err(e) => panic!(
            "{what}: can't run `{tool}` ({e}). It is probably not installed: {}.\n\
             To check everything Raag needs at once, run scripts/install-local.sh --check",
            hint(&tool)
        ),
    }
}

/// Which package has a build tool, by distribution.
fn hint(tool: &str) -> &'static str {
    match tool {
        "blueprint-compiler" => {
            "install `blueprint-compiler` (Fedora, Arch, Manjaro, Debian, Ubuntu, openSUSE)"
        }
        "glib-compile-resources" => {
            "it comes with GLib's development tools: `glib2-devel` (Fedora, openSUSE), `glib2` or `glib2-devel` (Arch, Manjaro), `libglib2.0-dev-bin` (Debian, Ubuntu)"
        }
        "glib-compile-schemas" => {
            "install `glib2` (Fedora, Arch, Manjaro), `glib2-tools` (openSUSE), `libglib2.0-bin` (Debian, Ubuntu)"
        }
        _ => "install it with your package manager",
    }
}
