pub mod backdrop;
pub mod bigtitle;
pub mod common;
pub mod drop;
pub mod eq;
pub mod font;
pub mod gestures;
pub mod home;
pub mod icon_theme;
pub mod letters;
pub mod marquee;
pub mod notice;
pub mod steps;

pub mod icons;
pub mod lyrics;
pub mod menus;
pub mod nowplaying;
pub mod output;
pub mod pages;
pub mod picker;
pub mod playerbar;
pub mod progress;
pub mod reorder;
pub mod seek;
pub mod selection;
pub mod sidebar;
pub mod tageditor;
pub mod tracktable;
pub mod vibe;
pub mod widgets;
pub mod window;

thread_local! {
    static ALBUM_COLOURS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The optional "Album Colours" look: accent and surfaces tinted from the
/// playing album, a dark background with glows. Off, the app is plain
/// libadwaita (system accent, light or dark as the system says), as Taara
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
