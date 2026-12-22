//! Lexend, the Taara typeface, inside Raag: it needn't be installed on the
//! computer, and other apps don't see it.

use gtk::glib;
use gtk::prelude::*;

/// Latin, then the accented letters and signs most songs don't need.
const FILES: [(&str, &[u8]); 2] = [
    (
        "lexend-latin.ttf",
        include_bytes!("../../data/fonts/lexend-latin.ttf"),
    ),
    (
        "lexend-latin-ext.ttf",
        include_bytes!("../../data/fonts/lexend-latin-ext.ttf"),
    ),
];

/// Give Lexend to this program's text. Pango only reads fonts from files,
/// so they are written to Raag's cache once. If that fails, the text is in
/// the system's font, which is a pity and nothing more.
pub fn load() {
    let dir = glib::user_cache_dir().join("raag/fonts");
    let Some(map) = gtk::Label::new(None).pango_context().font_map() else {
        return;
    };
    for (name, bytes) in FILES {
        let path = dir.join(name);
        let there = std::fs::metadata(&path).is_ok_and(|m| m.len() == bytes.len() as u64);
        if !there
            && let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, bytes))
        {
            crate::log::warn(&format!("font: couldn't write {name}: {e}"));
            continue;
        }
        if let Err(e) = map.add_font_file(&path) {
            crate::log::warn(&format!("font: couldn't load {name}: {e}"));
        }
    }
}
