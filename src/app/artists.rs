//! Pictures of artists: one the person chose, else `artist.jpg` from the
//! music folders, else the add-on's (when one is on), else the cover of one
//! of their songs. Looked up once for artists that come on screen, one at a
//! time in the background, and remembered.

use std::collections::HashMap;
use std::path::Path;

use super::*;
use crate::library::db::ArtistPicture;
use crate::smart::names;
use crate::ui::common::CoverThumb;
use crate::ui::ground::Ground;

/// Ask again for an artist without a picture after this long (seconds).
const ASK_AGAIN: i64 = 30 * 86_400;
/// After the add-on couldn't be reached, leave it alone this long.
const WAIT: i64 = 600;

/// Shows an artist's picture anew, if its widget still shows that artist.
type Redraw = Box<dyn FnOnce(&Rc<Ctx>)>;

/// What's known about artists' pictures, and what's being looked up.
#[derive(Default)]
pub(crate) struct ArtistPictures {
    /// By the artist's key.
    known: RefCell<HashMap<String, ArtistPicture>>,
    shown: RefCell<HashMap<String, Vec<Redraw>>>,
    /// Artists to look up; the last one seen goes first.
    wanted: RefCell<Vec<String>>,
    /// Looked for since Raag opened.
    tried: RefCell<HashSet<String>>,
    busy: Cell<bool>,
    quiet_until: Cell<i64>,
}

/// Crop a picture to its middle square and put it in the cover cache.
/// Returns its key there.
fn cache_picture(bytes: &[u8], dir: &Path) -> Option<String> {
    let key = format!("{:016x}", scanner::fnv1a(bytes));
    let img = image::load_from_memory(bytes).ok()?;
    let side = img.width().min(img.height());
    let (x, y) = ((img.width() - side) / 2, (img.height() - side) / 2);
    let mut square = std::io::Cursor::new(Vec::new());
    img.crop_imm(x, y, side, side)
        .to_rgb8()
        .write_to(&mut square, image::ImageFormat::Png)
        .ok()?;
    let palette = scanner::cache_cover(square.get_ref(), &key, dir)?;
    let _ = std::fs::write(dir.join(format!("{key}.palette")), palette);
    Some(key)
}

/// `artist.jpg` (or .png) beside these songs or one folder up.
fn folder_picture(songs: &[PathBuf]) -> Option<Vec<u8>> {
    let mut dirs: Vec<&Path> = Vec::new();
    for s in songs {
        for d in [s.parent(), s.parent().and_then(Path::parent)]
            .into_iter()
            .flatten()
        {
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
    }
    dirs.iter()
        .flat_map(|d| ["artist.jpg", "artist.jpeg", "artist.png"].map(|n| d.join(n)))
        .find_map(|p| std::fs::read(p).ok())
}

impl Ctx {
    /// Read the remembered pictures. Those the cache has lost are made again
    /// from the person's own picture, or looked up again.
    pub(crate) fn load_artist_pictures(&self) {
        let known = self
            .db
            .artist_pictures()
            .into_iter()
            .filter_map(|(key, p)| {
                if let Some(c) = &p.cover_key
                    // A song's cover comes back with the song.
                    && p.source != "cover"
                    && !self.covers.path(c, 256).exists()
                {
                    cache_picture(&self.db.artist_image(&key)?, &self.paths.covers)?;
                }
                Some((key, p))
            })
            .collect();
        self.artist_pictures.known.replace(known);
    }

    /// The artist's own picture, as a cover key.
    pub fn artist_picture(&self, name: &str) -> Option<String> {
        self.artist_pictures
            .known
            .borrow()
            .get(&names::key(name))?
            .cover_key
            .clone()
    }

    /// The colours of the artist's own picture.
    pub fn artist_palette(&self, name: &str) -> Option<Palette> {
        let key = self.artist_picture(name)?;
        let file = self.paths.covers.join(format!("{key}.palette"));
        Palette::decode(&std::fs::read_to_string(file).ok()?)
    }

    /// The colours behind an artist: their picture's, or `song`'s cover's
    /// until there is one.
    pub fn artist_ground(self: &Rc<Self>, name: &str, song: Option<&Track>) -> Ground {
        let palette = self.artist_palette(name);
        let ground = Ground::new(palette.or(song.map(|t| t.palette)));
        self.show_artist_colours(&ground, name, song.and_then(|t| t.cover_key.clone()));
        ground
    }

    fn show_artist_colours(self: &Rc<Self>, ground: &Ground, name: &str, cover: Option<String>) {
        if let Some(key) = self.artist_picture(name).or(cover.clone()) {
            ground.show(self, &[key], crate::ui::home::BAND_ART);
        }
        let (ground, artist) = (ground.downgrade(), name.to_string());
        self.when_pictured(
            name,
            Box::new(move |ctx| {
                if let Some(ground) = ground.upgrade() {
                    ctx.show_artist_colours(&ground, &artist, cover);
                }
            }),
        );
    }

    /// Show an artist: their picture, or `song`'s cover until there is one.
    pub fn show_artist_picture(
        self: &Rc<Self>,
        cover: &CoverThumb,
        name: &str,
        song: Option<&Track>,
    ) {
        match (self.artist_picture(name), song) {
            (Some(key), _) => cover.load_key(self, Some(&key)),
            (None, Some(t)) => {
                cover.load(self, t);
                self.want_artist_picture(name);
            }
            (None, None) => cover.set(None),
        }
        // Shown again when a picture arrives or is changed.
        let (name, song, again) = (name.to_string(), song.cloned(), cover.still());
        let key = name.clone();
        self.when_pictured(
            &key,
            Box::new(move |ctx| {
                if let Some(cover) = again() {
                    ctx.show_artist_picture(&cover, &name, song.as_ref());
                }
            }),
        );
    }

    fn when_pictured(&self, name: &str, redraw: Redraw) {
        let mut shown = self.artist_pictures.shown.borrow_mut();
        let list = shown.entry(names::key(name)).or_default();
        // Cards are reused as lists scroll; only the latest few matter.
        if list.len() > 24 {
            list.drain(..12);
        }
        list.push(redraw);
    }

    fn redraw_artist(self: &Rc<Self>, key: &str) {
        let list = self.artist_pictures.shown.borrow_mut().remove(key);
        for redraw in list.unwrap_or_default() {
            redraw(self);
        }
    }

    /// Whether an add-on may be asked for artists' pictures.
    fn artist_pictures_online(&self) -> bool {
        self.pref_bool("artist-photos")
            && self.source_can("photos")
            && now() > self.artist_pictures.quiet_until.get()
    }

    fn want_artist_picture(self: &Rc<Self>, name: &str) {
        let pics = &self.artist_pictures;
        let key = names::key(name);
        let asked = pics.known.borrow().get(&key).map(|p| (p.chosen(), p.at));
        if asked.is_some_and(|(chosen, at)| chosen || now() - at < ASK_AGAIN)
            || pics.tried.borrow().contains(&key)
        {
            return;
        }
        let mut wanted = pics.wanted.borrow_mut();
        wanted.retain(|n| n != name);
        wanted.push(name.to_string());
        if pics.busy.replace(true) {
            return;
        }
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            loop {
                let next = ctx.artist_pictures.wanted.borrow_mut().pop();
                let Some(name) = next else { break };
                ctx.find_artist_picture(&name).await;
            }
            ctx.artist_pictures.busy.set(false);
        });
    }

    /// An add-on was turned on or off: artists may be looked up again,
    /// those on screen right away.
    pub(crate) fn retry_artist_pictures(self: &Rc<Self>) {
        self.artist_pictures.tried.borrow_mut().clear();
        self.artist_pictures.quiet_until.set(0);
        let shown: Vec<String> = self
            .artist_pictures
            .shown
            .borrow()
            .keys()
            .cloned()
            .collect();
        for key in shown {
            self.redraw_artist(&key);
        }
    }

    async fn find_artist_picture(self: &Rc<Self>, name: &str) {
        let key = names::key(name);
        let songs: Vec<PathBuf> = {
            let lib = self.lib.borrow();
            let Some(a) = lib.artist(name) else { return };
            a.tracks
                .iter()
                .filter_map(|id| lib.get(*id))
                .filter(|t| !t.is_online())
                .take(30)
                .map(|t| t.path.clone())
                .collect()
        };
        let dir = self.paths.covers.clone();
        let local = gio::spawn_blocking(move || cache_picture(&folder_picture(&songs)?, &dir))
            .await
            .ok()
            .flatten();
        let online = self.artist_pictures_online();
        let found = match local {
            Some(k) => Some(k),
            None if !online => {
                // Until an add-on is turned on (see `apply_online`).
                self.artist_pictures.tried.borrow_mut().insert(key);
                return;
            }
            None => {
                let Some(source) = self.source() else { return };
                match source.artist_photo(name).await {
                    Ok(Some(url)) => {
                        let dir = self.paths.covers.clone();
                        let got = source.all_covers(vec![url], dir).await;
                        got.into_iter().find_map(|(_, c)| c).map(|c| c.0)
                    }
                    Ok(None) => None,
                    Err(e) => {
                        crate::log::warn(&format!("couldn’t look for artists’ photos: {e}"));
                        self.artist_pictures.quiet_until.set(now() + WAIT);
                        return;
                    }
                }
            }
        };
        self.artist_pictures.tried.borrow_mut().insert(key.clone());
        // Chosen by the person meanwhile: theirs stays.
        let theirs = self
            .artist_pictures
            .known
            .borrow()
            .get(&key)
            .is_some_and(ArtistPicture::chosen);
        if theirs {
            return;
        }
        self.set_artist_picture(
            &key,
            Some(ArtistPicture {
                source: "found".into(),
                cover_key: found,
                at: now(),
                image: None,
            }),
        );
    }

    /// Remember a picture (or forget it) and show it wherever the artist is.
    fn set_artist_picture(self: &Rc<Self>, key: &str, p: Option<ArtistPicture>) {
        self.db.save_artist_picture(key, p.as_ref());
        {
            let mut known = self.artist_pictures.known.borrow_mut();
            match p {
                // The file itself stays in the database.
                Some(p) => known.insert(key.to_string(), ArtistPicture { image: None, ..p }),
                None => known.remove(key),
            };
        }
        self.redraw_artist(key);
    }

    /// What's remembered for an artist, with the person's own file, so it
    /// can be put back.
    fn remembered_picture(&self, key: &str) -> Option<ArtistPicture> {
        let p = self.artist_pictures.known.borrow().get(key).cloned()?;
        let image = p.image.clone().or_else(|| self.db.artist_image(key));
        Some(ArtistPicture { image, ..p })
    }

    /// The person's own choice for an artist, with Undo.
    fn choose_artist_picture(self: &Rc<Self>, name: &str, p: Option<ArtistPicture>, done: &str) {
        let key = names::key(name);
        let before = self.remembered_picture(&key);
        self.artist_pictures.tried.borrow_mut().remove(&key);
        self.set_artist_picture(&key, p);
        let toast = crate::ui::common::undo_toast(done);
        let c = self.clone();
        toast.connect_button_clicked(move |_| c.set_artist_picture(&key, before.clone()));
        self.ui().add_toast(toast);
    }

    /// Use this image for an artist.
    pub async fn use_artist_image(self: &Rc<Self>, name: &str, bytes: Vec<u8>) {
        let dir = self.paths.covers.clone();
        let made = gio::spawn_blocking(move || Some((cache_picture(&bytes, &dir)?, bytes))).await;
        let Some((cover, image)) = made.ok().flatten() else {
            self.ui().toast("Couldn’t read that picture");
            return;
        };
        let p = ArtistPicture {
            source: "chosen".into(),
            cover_key: Some(cover),
            at: now(),
            image: Some(image),
        };
        self.choose_artist_picture(name, Some(p), &format!("New photo for “{name}”"));
    }

    /// Show this cover of one of their songs instead of a photo.
    pub fn use_song_cover(self: &Rc<Self>, name: &str, cover: &str) {
        let p = ArtistPicture {
            source: "cover".into(),
            cover_key: Some(cover.to_string()),
            at: now(),
            image: None,
        };
        let done = format!("“{name}” shows a song’s cover");
        self.choose_artist_picture(name, Some(p), &done);
    }

    /// Look for this artist's photo now, and say how it went.
    pub fn find_artist_again(self: &Rc<Self>, name: &str) {
        let (ctx, name) = (self.clone(), name.to_string());
        glib::spawn_future_local(async move {
            let pics = &ctx.artist_pictures;
            let key = names::key(&name);
            // Asked for by hand: not put off by an earlier failure.
            pics.quiet_until.set(0);
            pics.tried.borrow_mut().remove(&key);
            // With its file: looking again writes over the saved one.
            let before = ctx.remembered_picture(&key);
            pics.known.borrow_mut().remove(&key);
            if ctx.artist_pictures_online() {
                ctx.ui().toast(&format!("Looking for a photo of “{name}”"));
            }
            ctx.find_artist_picture(&name).await;
            let found = pics.known.borrow().get(&key).cloned();
            if found.as_ref().is_some_and(|p| p.cover_key.is_some()) {
                // With Undo, back to what it was.
                pics.known.borrow_mut().remove(&key);
                if let Some(b) = before {
                    pics.known.borrow_mut().insert(key, b);
                }
                let done = format!("New photo for “{name}”");
                return ctx.choose_artist_picture(&name, found, &done);
            }
            // Nothing new: keep what it had.
            let failed = pics.quiet_until.get() > 0;
            if before.is_some() {
                ctx.set_artist_picture(&key, before);
            }
            let toast = if ctx.artist_pictures_online() {
                adw::Toast::new(&glib::markup_escape_text(&format!(
                    "No photo of “{name}” on {}",
                    ctx.source_name()
                )))
            } else if failed {
                adw::Toast::new("The add-on didn’t answer. Try again later")
            } else {
                let why = if ctx.pref_bool("offline") {
                    "Looking for photos needs Work Offline off and an add-on that has them"
                } else if !ctx.source_can("photos") {
                    "Looking for photos needs an add-on that has them"
                } else {
                    "Artist Photos is off"
                };
                adw::Toast::builder()
                    .title(why)
                    .button_label("Open Preferences")
                    .action_name("app.preferences-online")
                    .build()
            };
            ctx.ui().add_toast(toast);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_cropped_to_their_middle() {
        let dir = std::env::temp_dir().join(format!("raag-artist-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Red, then green, then red: only the green is in the middle square.
        let img = image::RgbImage::from_fn(900, 300, |x, _| {
            image::Rgb(if (300..600).contains(&x) {
                [0, 200, 0]
            } else {
                [200, 0, 0]
            })
        });
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let file = dir.join("artist.png");
        std::fs::write(&file, png.get_ref()).unwrap();
        // Found beside the album's folder, as music is usually sorted.
        let song = dir.join("Album/01 Song.flac");
        let bytes = folder_picture(&[song]).unwrap();
        let key = cache_picture(&bytes, &dir).unwrap();
        let out = image::open(dir.join(format!("{key}-256.jpg")))
            .unwrap()
            .to_rgb8();
        assert_eq!(out.dimensions(), (256, 256));
        assert!(out.get_pixel(5, 128)[1] > 150 && out.get_pixel(250, 128)[1] > 150);
        assert!(cache_picture(b"not a picture", &dir).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
