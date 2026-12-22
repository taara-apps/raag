pub mod backdrop;
pub mod bigtitle;
pub mod checkup;
pub mod common;
pub mod covers;
pub mod drop;
pub mod eq;
pub mod font;
pub mod fullsheet;
pub mod gestures;
pub mod ground;
pub mod home;
pub mod icon_theme;
pub mod letters;
pub mod marquee;
pub mod notice;
pub mod orbit;
pub mod steps;

pub mod fresh;
pub mod heatmap;
pub mod icons;
pub mod lift;
pub mod logview;
pub mod lyrics;
pub mod menus;
pub mod merge;
pub mod nowplaying;
pub mod output;
pub mod pages;
pub mod picker;
pub mod playerbar;
pub mod progress;
pub mod pull;
pub mod rail;
pub mod reorder;
pub mod search;
pub mod seek;
pub mod selection;
pub mod sidebar;
pub mod sleep;
pub mod tageditor;
pub mod tracktable;
pub mod trouble;
pub mod updates;
pub mod vibe;
pub mod whatsnew;
pub mod widgets;
pub mod window;

thread_local! {
    static ALBUM_COLOURS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The optional "Album Colours" look: accent and surfaces tinted from the
/// playing album, a dark background with glows. Off, the app is plain
/// Taara (ink on grey, light or dark as the system says), as its design kit
/// asks; everything that draws colour or glow checks this.
pub fn album_colours() -> bool {
    ALBUM_COLOURS.with(|c| c.get())
}

pub fn set_album_colours(on: bool) {
    ALBUM_COLOURS.with(|c| c.set(on));
}

/// The Style choice in Preferences (or the system's), unless Album
/// Colours is on: its look is always dark.
pub const STYLE: lyrics::Choice<3> = ("style", ["System", "Light", "Dark"], "System");

pub fn apply_style(ctx: &crate::app::Ctx) {
    let scheme = match (album_colours(), ctx.choice(STYLE.0, &STYLE.1, STYLE.2)) {
        (true, _) | (false, "Dark") => adw::ColorScheme::ForceDark,
        (false, "Light") => adw::ColorScheme::ForceLight,
        _ => adw::ColorScheme::Default,
    };
    adw::StyleManager::default().set_color_scheme(scheme);
}

/// Ink, Taara's accent, for what Raag draws itself: the same values as
/// `--accent-color` in data/style.css.
pub fn ink() -> gtk::gdk::RGBA {
    let c = if adw::StyleManager::default().is_dark() {
        [0xde, 0xdd, 0xda]
    } else {
        [0x24, 0x1f, 0x31]
    };
    let [r, g, b] = c.map(|v: u8| f32::from(v) / 255.0);
    gtk::gdk::RGBA::new(r, g, b, 1.0)
}
