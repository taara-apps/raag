//! The footer player. Left, a card with the song and the line being sung
//! (word by word); then the transport with the seek bar under it; then the
//! queue and a speaker button that opens the Audio Output panel (outputs,
//! channels, volume).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use super::common::{CoverThumb, fmt_time, label, set_text};
use super::icons::{icon, set_icon};
use super::seek::{Seek, Variant};
use super::vibe::Vibe;
use super::widgets::{eq, heart, icon_button, set_eq_running};
use crate::app::{Ctx, ProgressStyle};
use crate::library::Track;
use crate::library::lyrics::{self, Line, Lyrics};
use crate::library::shape::Shape;
use crate::player::Repeat;

/// What the lyric line is showing, so it's only redrawn when that changes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    Nothing,
    Hint,
    Word(usize, usize),
}

pub struct PlayerBar {
    pub root: gtk::Box,
    vibe: Rc<Vibe>,
    cover: CoverThumb,
    title: gtk::Label,
    artist: gtk::Label,
    eq: super::eq::Eq,
    heart_slot: gtk::Box,
    play: super::icons::PlayMorph,
    shuffle: gtk::Button,
    repeat: gtk::Button,
    repeat_img: gtk::Image,
    seek: Seek,
    pos: gtk::Label,
    len: gtk::Label,
    /// The speaker button's icon (muted or not).
    vol_icon: gtk::Image,
    thin: gtk::ProgressBar,
    controls_col: gtk::Box,
    lyric: gtk::Label,
    /// Synced lines of the song playing (empty when it has none).
    lines: RefCell<Vec<Line>>,
    shown: Cell<Shown>,
    hint: RefCell<String>,
    /// Pieces hidden on narrow windows.
    pub wide: Vec<gtk::Widget>,
    narrow: Cell<bool>,
    roomy: Cell<bool>,
}

impl PlayerBar {
    pub fn new(ctx: &Rc<Ctx>) -> Rc<Self> {
        // The card: song, divider, the line being sung.
        let cover = CoverThumb::new(52);
        cover.fade_changes();
        cover.frame.add_css_class("mcov");
        let title = label("", &["row-title", "bar-title"]);
        title.set_max_width_chars(22);
        let eqw = eq();
        eqw.add_css_class("accent-eq");
        eqw.add_css_class("small");
        let trow = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        trow.append(&eqw);
        let artist = label("", &["dim-label", "bar-artist"]);
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(0)
            .valign(gtk::Align::Center)
            .build();
        text.append(&trow);
        text.append(&artist);
        let mini_box = gtk::Box::builder().spacing(12).build();
        mini_box.append(&cover.frame);
        mini_box.append(&text);
        let mini = gtk::Button::builder()
            .child(&mini_box)
            .css_classes(["flat", "mini"])
            .tooltip_text("Open Now Playing")
            .build();
        trow.prepend(&super::marquee::marquee(&title, &mini));
        let c = ctx.clone();
        mini.connect_clicked(move |_| c.ui().open_np(None));

        let sep = gtk::Separator::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["card-sep"])
            .build();
        let lyric = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .single_line_mode(true)
            // The song's name gets its room first.
            .max_width_chars(1)
            .hexpand(true)
            .css_classes(["bar-lyric"])
            .build();
        let lyric_btn = gtk::Button::builder()
            .child(&lyric)
            .css_classes(["flat", "lyric-btn"])
            .hexpand(true)
            .tooltip_text("Show Lyrics")
            .build();
        let c = ctx.clone();
        lyric_btn.connect_clicked(move |_| c.ui().open_np(Some("lyrics")));

        let card = gtk::Box::builder()
            .spacing(4)
            .css_classes(["song-card"])
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        card.append(&mini);
        card.append(&sep);
        card.append(&lyric_btn);

        // Transport, with the seek bar under it.
        let shuffle = icon_button("shuffle", 16, "Shuffle", &["flat", "circular", "fb"]);
        shuffle.set_size_request(34, 34);
        let prev = icon_button("prev", 16, "Previous", &["flat", "circular", "fb"]);
        prev.set_size_request(34, 34);
        let play_img = super::icons::PlayMorph::new(16);
        let play = gtk::Button::builder()
            .child(&play_img.image)
            .css_classes(["circular", "suggested-action", "bar-play"])
            .valign(gtk::Align::Center)
            .tooltip_text("Play")
            .build();
        play.set_size_request(40, 40);
        let next = icon_button("next", 16, "Next", &["flat", "circular", "fb"]);
        next.set_size_request(34, 34);
        let repeat_img = icon("repeat", 16);
        let repeat = gtk::Button::builder()
            .child(&repeat_img)
            .css_classes(["flat", "circular", "fb"])
            .valign(gtk::Align::Center)
            .tooltip_text("Repeat: off")
            .build();
        repeat.set_size_request(34, 34);
        let heart_slot = gtk::Box::builder().valign(gtk::Align::Center).build();
        let controls = gtk::Box::builder()
            .spacing(8)
            .halign(gtk::Align::Center)
            .build();
        for w in [
            shuffle.upcast_ref::<gtk::Widget>(),
            prev.upcast_ref(),
            play.upcast_ref(),
            next.upcast_ref(),
            repeat.upcast_ref(),
            heart_slot.upcast_ref(),
        ] {
            controls.append(w);
        }
        let seek = Seek::new(ctx.vibe.clone(), Variant::Bar);
        seek.set_style(ctx.progress_style());
        let pos = label("0:00", &["dim-label", "bar-time", "numeric"]);
        pos.set_width_chars(5);
        pos.set_xalign(1.0);
        let len = label("0:00", &["dim-label", "bar-time", "numeric"]);
        len.set_width_chars(5);
        let seek_row = gtk::Box::builder().spacing(12).build();
        seek_row.append(&pos);
        seek_row.append(&seek);
        seek_row.append(&len);
        // Not hexpand (the seek bar would pass its expand up): the card
        // takes the spare width.
        let controls_col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .valign(gtk::Align::Center)
            .hexpand(false)
            .build();
        controls_col.set_size_request(320, -1);
        controls_col.append(&controls);
        controls_col.append(&seek_row);

        // Queue, and the Audio Output panel.
        let queue = icon_button("queue", 16, "Show Queue", &["flat", "circular", "fb"]);
        let vol_icon = icon("volume", 16);
        let vol_btn = gtk::Button::builder()
            .child(&vol_icon)
            .css_classes(["flat", "circular", "fb"])
            .valign(gtk::Align::Center)
            .tooltip_text("Audio Output and Volume")
            .build();
        vol_btn.update_property(&[gtk::accessible::Property::Label("Audio Output and Volume")]);
        let c = ctx.clone();
        vol_btn.connect_clicked(move |b| {
            super::output::show(&c, b);
        });
        let right = gtk::Box::builder()
            .spacing(8)
            .valign(gtk::Align::Center)
            .build();
        right.append(&queue);
        right.append(&vol_btn);

        let row = gtk::Box::builder()
            .spacing(16)
            .css_classes(["pbar-row"])
            .build();
        row.append(&card);
        row.append(&controls_col);
        row.append(&right);
        let thin = gtk::ProgressBar::builder()
            .css_classes(["bar-thin"])
            .visible(false)
            .build();
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["pbar"])
            .build();
        root.append(&thin);
        root.append(&row);

        let wide: Vec<gtk::Widget> = vec![
            sep.clone().upcast(),
            lyric_btn.clone().upcast(),
            heart_slot.clone().upcast(),
            shuffle.clone().upcast(),
            prev.clone().upcast(),
            repeat.clone().upcast(),
            seek_row.clone().upcast(),
            right.clone().upcast(),
        ];
        let bar = Rc::new(PlayerBar {
            root,
            vibe: ctx.vibe.clone(),
            cover,
            title,
            artist,
            eq: eqw,
            heart_slot,
            play: play_img,
            shuffle,
            repeat,
            repeat_img,
            seek,
            pos,
            len,
            vol_icon,
            thin,
            controls_col,
            lyric,
            lines: RefCell::default(),
            shown: Cell::new(Shown::Nothing),
            hint: RefCell::default(),
            wide,
            narrow: Cell::new(false),
            roomy: Cell::new(true),
        });

        let c = ctx.clone();
        bar.shuffle.connect_clicked(move |_| c.toggle_shuffle());
        let c = ctx.clone();
        prev.connect_clicked(move |_| c.player.previous());
        let c = ctx.clone();
        play.connect_clicked(move |_| c.player.play_pause());
        let c = ctx.clone();
        next.connect_clicked(move |_| c.player.next());
        let c = ctx.clone();
        bar.repeat.connect_clicked(move |_| c.cycle_repeat());
        let c = ctx.clone();
        bar.seek
            .connect_seek(move |f| c.player.seek_ms((f * c.player.duration_ms() as f64) as u64));
        let c = ctx.clone();
        queue.connect_clicked(move |_| c.ui().open_np(Some("queue")));
        // Scroll on the speaker to change the volume without opening it.
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let c = ctx.clone();
        wheel.connect_scroll(move |w, _, dy| {
            let step = if w.unit() == gtk::gdk::ScrollUnit::Wheel {
                0.05
            } else {
                0.004
            };
            c.set_volume((c.player.volume() - dy * step).clamp(0.0, 1.0));
            glib::Propagation::Stop
        });
        vol_btn.add_controller(wheel);
        bar.show_volume(ctx.player.volume());
        bar.set_modes(ctx);
        bar
    }

    pub fn set_track(&self, ctx: &Rc<Ctx>, t: Option<&Track>) {
        while let Some(c) = self.heart_slot.first_child() {
            self.heart_slot.remove(&c);
        }
        match t {
            Some(t) => {
                self.cover.load(ctx, t);
                self.title.set_label(&t.title);
                self.artist.set_label(&t.artist_line());
                self.len.set_label(&fmt_time(t.duration_ms));
                match t.video_id().filter(|_| t.is_online()) {
                    Some(v) => self
                        .heart_slot
                        .append(&super::widgets::download_button(ctx, v, &t.title, 34)),
                    None => {
                        self.heart_slot
                            .append(&heart(ctx, t.id, 34, &["flat", "circular", "fb"]))
                    }
                }
            }
            None => {
                self.cover.set(None);
                self.title.set_label("Nothing playing");
                self.artist.set_label("Pick something from your library");
                self.len.set_label("0:00");
            }
        }
        self.set_lyrics(ctx, t);
    }

    /// Load the playing song's synced lyrics (again, once a download lands),
    /// and find its chorus; lyrics without times get placed for that.
    pub fn set_lyrics(&self, ctx: &Rc<Ctx>, t: Option<&Track>) {
        let lyrics = t.and_then(|t| {
            let cached = t.path.to_str().and_then(|p| ctx.db.cached_lyrics(p));
            Lyrics::load(t, cached.as_ref().and_then(|c| c.online()))
        });
        // The lines that come back are the chorus; without times, once
        // they've been placed.
        ctx.set_chorus(match (&lyrics, t) {
            (Some(l), _) if l.is_synced() => lyrics::chorus(&l.lines),
            (Some(l), Some(t)) => ctx
                .placed_lyrics(t.id, &l.lines)
                .map(|lines| lyrics::chorus(&lines))
                .unwrap_or_default(),
            _ => vec![],
        });
        let lines = lyrics
            .filter(|l| l.is_synced())
            .map(|l| l.lines)
            .unwrap_or_default();
        // The bar's one line follows Lyrics → Script ("Both" shows it as written).
        let latin = ctx.choice(
            super::lyrics::SCRIPT.0,
            &super::lyrics::SCRIPT.1,
            super::lyrics::SCRIPT.2,
        ) == "Latin";
        let lines = if latin {
            lines
                .into_iter()
                .map(|mut l| {
                    if crate::smart::translit::has_indic(&l.text) {
                        l.text = crate::smart::translit::line_to_latin(&l.text);
                    }
                    l
                })
                .collect()
        } else {
            lines
        };
        self.lines.replace(lines);
        *self.hint.borrow_mut() = t
            .filter(|t| !t.is_single && !t.album.is_empty())
            .map(|t| format!("from {}", t.album))
            .unwrap_or_default();
        self.shown.set(Shown::Nothing);
        self.render_lyric(ctx.player.position_ms());
    }

    /// The line at `pos` and the one after it (Now Playing on phones).
    pub fn lines_at(&self, pos: u64) -> Option<(String, String)> {
        let lines = self.lines.borrow();
        let idx = lines.iter().rposition(|l| l.ms <= pos).unwrap_or(0);
        let text = |i: usize| {
            lines.get(i).map(|l| match l.text.trim() {
                "" => "♪".to_string(),
                t => t.to_string(),
            })
        };
        Some((text(idx)?, text(idx + 1).unwrap_or_default()))
    }

    /// The line being sung, the word being sung in the accent colour. Lyrics
    /// only time whole lines, so words are spread across the line by length.
    fn render_lyric(&self, pos: u64) {
        let lines = self.lines.borrow();
        if lines.is_empty() {
            if self.shown.replace(Shown::Hint) != Shown::Hint {
                self.lyric.add_css_class("dim");
                // Plain text: the label was left reading markup by the
                // sung line ("TUNE & PLAY" isn't markup).
                self.lyric.set_use_markup(false);
                self.lyric.set_label(&self.hint.borrow());
            }
            return;
        }
        let idx = lines.iter().rposition(|l| l.ms <= pos).unwrap_or(0);
        let line = &lines[idx];
        let words: Vec<&str> = line.text.split_whitespace().collect();
        if words.is_empty() {
            // An instrumental break.
            if self.shown.replace(Shown::Word(idx, 0)) != Shown::Word(idx, 0) {
                self.lyric.add_css_class("dim");
                self.lyric.set_label("♪");
            }
            return;
        }
        let next = lines.get(idx + 1).map(|l| l.ms).unwrap_or(line.ms + 6000);
        let word = word_at(&words, line.ms, next, pos);
        if self.shown.replace(Shown::Word(idx, word)) == Shown::Word(idx, word) {
            return;
        }
        let a = super::seek::accent(&self.vibe);
        let hex = format!(
            "#{:02x}{:02x}{:02x}",
            (a.red() * 255.0) as u8,
            (a.green() * 255.0) as u8,
            (a.blue() * 255.0) as u8
        );
        let markup = words
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let w = glib::markup_escape_text(w);
                match i.cmp(&word) {
                    std::cmp::Ordering::Less => w.to_string(),
                    std::cmp::Ordering::Equal => format!("<span foreground=\"{hex}\">{w}</span>"),
                    std::cmp::Ordering::Greater => format!("<span fgalpha=\"72%\">{w}</span>"),
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        self.lyric.remove_css_class("dim");
        self.lyric.set_markup(&markup);
    }

    pub fn set_playing(&self, playing: bool) {
        self.play.set_playing(playing);
        if let Some(b) = self.play.image.parent() {
            let label = if playing { "Pause" } else { "Play" };
            b.set_tooltip_text(Some(label));
            b.update_property(&[gtk::accessible::Property::Label(label)]);
        }
        self.eq.set_visible(playing);
        set_eq_running(&self.eq, playing);
    }

    /// Test runs: the bar's seek bar.
    #[cfg(feature = "devtools")]
    pub fn debug_seek(&self) -> &super::seek::Seek {
        &self.seek
    }

    pub fn set_position(&self, pos: u64, dur: u64) {
        let f = if dur > 0 {
            pos as f64 / dur as f64
        } else {
            0.0
        };
        self.seek.set_duration(dur);
        self.seek.set_fraction(f);
        if self.thin.is_visible() {
            self.thin.set_fraction(f);
        }
        set_text(&self.pos, &fmt_time(pos));
        if dur > 0 {
            set_text(&self.len, &fmt_time(dur));
        }
        self.render_lyric(pos);
    }

    /// Reflect the real stream volume (ours, GNOME's, PipeWire's).
    pub fn show_volume(&self, v: f64) {
        let muted = v <= 0.001;
        set_icon(&self.vol_icon, if muted { "mute" } else { "volume" });
        // Say it's muted, not just show it.
        if let Some(b) = self.vol_icon.parent() {
            let say = if muted {
                "Audio Output and Volume, muted"
            } else {
                "Audio Output and Volume"
            };
            b.set_tooltip_text(Some(say));
            b.update_property(&[gtk::accessible::Property::Label(say)]);
        }
    }

    pub fn set_modes(&self, ctx: &Ctx) {
        let on = |b: &gtk::Button, v: bool| {
            if v {
                b.add_css_class("on")
            } else {
                b.remove_css_class("on")
            }
        };
        on(&self.shuffle, ctx.player.shuffle());
        let r = ctx.player.repeat();
        on(&self.repeat, r != Repeat::Off);
        set_icon(
            &self.repeat_img,
            if r == Repeat::One {
                "repeat-one"
            } else {
                "repeat"
            },
        );
        super::widgets::say_modes(&self.shuffle, &self.repeat, ctx.player.shuffle(), r);
    }

    pub fn set_shape(&self, shape: Option<Rc<Shape>>) {
        self.seek.set_shape(shape);
    }

    pub fn set_chorus(&self, at: &[u64]) {
        self.seek.set_marks(at);
    }

    pub fn set_style(&self, s: ProgressStyle) {
        self.seek.set_style(s);
    }

    /// Under 900 px the line being sung makes room for the song's name.
    pub fn set_roomy(&self, roomy: bool) {
        self.roomy.set(roomy);
        self.arrange();
    }

    fn arrange(&self) {
        let narrow = self.narrow.get();
        for (i, w) in self.wide.iter().enumerate() {
            // The divider and the line come first.
            w.set_visible(!narrow && (i >= 2 || self.roomy.get()));
        }
    }

    pub fn set_narrow(&self, narrow: bool) {
        self.narrow.set(narrow);
        self.arrange();
        self.thin.set_visible(narrow);
        self.controls_col
            .set_size_request(if narrow { -1 } else { 320 }, -1);
    }
}

/// Which word of a line is being sung at `pos` (`words.len()` once the line
/// is done). Lines are timed, words aren't: they get time by length, at
/// about 14 characters a second, never running into the next line.
fn word_at(words: &[&str], start: u64, next: u64, pos: u64) -> usize {
    let weights: Vec<f64> = words
        .iter()
        .map(|w| w.chars().count() as f64 + 1.0)
        .collect();
    let total: f64 = weights.iter().sum();
    let gap = next.saturating_sub(start).max(1) as f64;
    let speech = (gap * 0.9).min(total * 70.0 + 500.0).max(300.0);
    let f = (pos.saturating_sub(start) as f64 / speech).clamp(0.0, 1.0);
    if f >= 1.0 {
        return words.len();
    }
    let mut at = f * total;
    for (i, w) in weights.iter().enumerate() {
        if at < *w {
            return i;
        }
        at -= w;
    }
    words.len()
}

#[cfg(test)]
mod tests {
    use super::word_at;

    #[test]
    fn words_light_up_in_order() {
        let words = ["round", "the", "kitchen,", "round", "the"];
        let (start, next) = (10_000, 14_000);
        assert_eq!(word_at(&words, start, next, 10_000), 0);
        let mut last = 0;
        for t in (10_000..14_000).step_by(100) {
            let w = word_at(&words, start, next, t);
            assert!(w >= last, "never goes backwards");
            last = w;
        }
        // Sung through well before the next line starts.
        assert_eq!(word_at(&words, start, next, 13_500), words.len());
        // A short gap squeezes the words in rather than overrunning.
        assert_eq!(word_at(&words, 0, 800, 750), words.len());
    }
}
