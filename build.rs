//! Build steps Cargo runs before compiling Raag (with `cargo` and under
//! Meson alike):
//!
//! - The GSettings schema is compiled into OUT_DIR, so `cargo run` and the
//!   tests find it without installing anything (src/prefs.rs looks there
//!   first; installs put it in the system's schema folder).
//! - Every Blueprint file in data/ui/ is compiled to a `.ui` file and
//!   bundled, with the other resources, into `raag.gresource`, which
//!   main.rs builds into the program.

use std::path::{Path, PathBuf};
use std::process::Command;

const SCHEMA: &str = "data/io.github.taara_apps.Raag.gschema.xml";
const UI: &str = "data/ui";
/// Where the resources live inside the program.
const PREFIX: &str = "/io/github/taara_apps/Raag";

fn main() {
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    schema(&out);
    resources(&out);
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
        "blueprint-compiler (is it installed?)",
    );

    let mut files = String::new();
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

fn run(cmd: &mut Command, what: &str) {
    let ok = cmd.status().map(|s| s.success()).unwrap_or(false);
    assert!(ok, "{what} failed");
}
