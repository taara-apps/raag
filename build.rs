//! Compile the GSettings schema with every build, so `cargo run` and the
//! tests find it without installing anything (src/prefs.rs looks here
//! first; installs put it in the system's schema folder).

use std::path::PathBuf;
use std::process::Command;

const SCHEMA: &str = "data/io.github.taara_apps.Raag.gschema.xml";

fn main() {
    println!("cargo:rerun-if-changed={SCHEMA}");
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("schemas");
    std::fs::create_dir_all(&out).expect("schema dir");
    std::fs::copy(SCHEMA, out.join("io.github.taara_apps.Raag.gschema.xml")).expect("copy schema");
    let ok = Command::new("glib-compile-schemas").arg("--strict").arg(&out).status().map(|s| s.success()).unwrap_or(false);
    assert!(ok, "glib-compile-schemas failed on {SCHEMA}");
    println!("cargo:rustc-env=RAAG_SCHEMA_DIR={}", out.display());
}
