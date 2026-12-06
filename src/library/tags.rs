//! Editing a song's details in its file (the TagEditor). Only the fields
//! that changed are touched: the file's own tag is split into what Raag
//! edits and everything else (private frames, other apps' fields), which is
//! merged back untouched. The audio is never rewritten.

use std::path::Path;

use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::FileType;
use lofty::picture::{Picture, PictureInformation, PictureType};
use lofty::prelude::*;
use lofty::tag::{ItemValue, Tag, TagItem, TagType};

/// A detail the editor shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Title,
    Artist,
    Album,
    AlbumArtist,
    Track,
    Disc,
    Year,
    Genre,
}

impl Field {
    /// The tag keys this field lives in, the one written first.
    fn keys(self) -> &'static [ItemKey] {
        match self {
            Field::Title => &[ItemKey::TrackTitle],
            Field::Artist => &[ItemKey::TrackArtist],
            Field::Album => &[ItemKey::AlbumTitle],
            Field::AlbumArtist => &[ItemKey::AlbumArtist],
            Field::Track => &[ItemKey::TrackNumber],
            Field::Disc => &[ItemKey::DiscNumber],
            Field::Year => &[ItemKey::RecordingDate, ItemKey::Year],
            Field::Genre => &[ItemKey::Genre],
        }
    }

    /// Its name, as the editor labels it.
    pub fn label(self) -> &'static str {
        match self {
            Field::Title => "Title",
            Field::Artist => "Artist",
            Field::Album => "Album",
            Field::AlbumArtist => "Album Artist",
            Field::Track => "Track Number",
            Field::Disc => "Disc Number",
            Field::Year => "Year",
            Field::Genre => "Genre",
        }
    }

    /// Whether the field holds a number (track, disc, year).
    pub fn numeric(self) -> bool {
        matches!(self, Field::Track | Field::Disc | Field::Year)
    }
}

/// A file's details as the editor shows them ("" for none).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Details {
    values: [String; 8],
    /// The front cover, if the file holds one.
    pub cover: Option<Vec<u8>>,
}

impl Details {
    pub fn get(&self, f: Field) -> &str {
        &self.values[f as usize]
    }
}

/// What to change: fields with their new text ("" clears one), and the
/// cover (`Some(None)` removes it).
#[derive(Debug, Clone, Default)]
pub struct Changes {
    pub fields: Vec<(Field, String)>,
    pub cover: Option<Option<Vec<u8>>>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty() && self.cover.is_none()
    }
}

/// What a file held before `apply`, to put back.
#[derive(Debug, Clone, Default)]
pub struct Undo {
    items: Vec<(ItemKey, Vec<String>)>,
    pictures: Option<Vec<Picture>>,
}

/// Whether Raag may write into the file.
pub fn writable(path: &Path) -> bool {
    std::fs::OpenOptions::new().write(true).open(path).is_ok()
}

/// The tag Raag reads and edits: the file's main one if it has it,
/// otherwise the first it has (as the scanner reads it).
fn chosen(file: &lofty::file::TaggedFile) -> Option<&Tag> {
    file.primary_tag().or_else(|| file.first_tag())
}

/// A file's details.
pub fn read(path: &Path) -> Result<Details, String> {
    let file = lofty::read_from_path(path).map_err(|e| e.to_string())?;
    let mut d = Details::default();
    let Some(tag) = chosen(&file) else {
        return Ok(d);
    };
    let text = |k: &ItemKey| {
        tag.get_string(*k)
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };
    d.values[Field::Title as usize] = text(&ItemKey::TrackTitle);
    d.values[Field::Artist as usize] = text(&ItemKey::TrackArtist);
    d.values[Field::Album as usize] = text(&ItemKey::AlbumTitle);
    d.values[Field::AlbumArtist as usize] = text(&ItemKey::AlbumArtist);
    d.values[Field::Track as usize] = tag.track().map(|n| n.to_string()).unwrap_or_default();
    d.values[Field::Disc as usize] = tag.disk().map(|n| n.to_string()).unwrap_or_default();
    d.values[Field::Year as usize] = tag
        .get_string(ItemKey::RecordingDate)
        .or_else(|| tag.get_string(ItemKey::Year))
        .and_then(|s| s.get(..4))
        .filter(|y| y.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or_default()
        .to_string();
    d.values[Field::Genre as usize] = text(&ItemKey::Genre);
    d.cover = covers(tag).first().map(|p| p.data().to_vec());
    Ok(d)
}

/// The pictures that are "the cover": front covers, and pictures of no
/// particular kind.
fn covers(tag: &Tag) -> Vec<&Picture> {
    let mut v: Vec<&Picture> = tag
        .pictures()
        .iter()
        .filter(|p| p.pic_type() == PictureType::CoverFront)
        .collect();
    v.extend(
        tag.pictures()
            .iter()
            .filter(|p| p.pic_type() == PictureType::Other),
    );
    v
}

fn remove_covers(tag: &mut Tag) -> Vec<Picture> {
    let old: Vec<Picture> = covers(tag).into_iter().cloned().collect();
    tag.remove_picture_type(PictureType::CoverFront);
    tag.remove_picture_type(PictureType::Other);
    old
}

/// A chosen image as a cover: PNG and JPEG as they are, anything else
/// (WebP, GIF…) as a JPEG, which every player can show.
pub fn prepare_cover(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    use lofty::picture::MimeType;
    if let Ok(p) = Picture::from_reader(&mut bytes.as_slice())
        && matches!(p.mime_type(), Some(MimeType::Png | MimeType::Jpeg))
    {
        return Ok(bytes);
    }
    let img =
        image::load_from_memory(&bytes).map_err(|_| "That file isn’t an image Raag can read")?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.to_rgb8()
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// Write `changes` into the file; returns what it held before.
pub fn apply(path: &Path, changes: &Changes) -> Result<Undo, String> {
    let cover = match &changes.cover {
        Some(Some(bytes)) => {
            let mut pic = Picture::from_reader(&mut bytes.as_slice()).map_err(|e| e.to_string())?;
            pic.set_pic_type(PictureType::CoverFront);
            Some(Some(pic))
        }
        Some(None) => Some(None),
        None => None,
    };
    edit(path, |tag| {
        let mut undo = Undo::default();
        if cover.is_some()
            && matches!(
                tag.tag_type(),
                TagType::RiffInfo | TagType::AiffText | TagType::Id3v1
            )
        {
            return Err("This file can’t hold a cover".into());
        }
        for (field, value) in &changes.fields {
            for key in field.keys() {
                let old: Vec<String> = tag.get_strings(*key).map(str::to_string).collect();
                undo.items.push((*key, old));
                tag.remove_key(*key);
            }
            let value = value.trim();
            if !value.is_empty() && !tag.insert_text(field.keys()[0], value.to_string()) {
                return Err(format!("This file can’t hold {}", field.label()));
            }
        }
        if let Some(new) = cover {
            undo.pictures = Some(remove_covers(tag));
            if let Some(pic) = new {
                tag.push_picture(pic);
            }
        }
        Ok(undo)
    })
}

/// Put back what `apply` changed.
pub fn restore(path: &Path, undo: &Undo) -> Result<(), String> {
    edit(path, |tag| {
        for (key, _) in &undo.items {
            tag.remove_key(*key);
        }
        for (key, old) in &undo.items {
            for v in old {
                tag.push(TagItem::new(*key, ItemValue::Text(v.clone())));
            }
        }
        if let Some(pics) = &undo.pictures {
            remove_covers(tag);
            for p in pics {
                tag.push_picture(p.clone());
            }
        }
        Ok(())
    })
}

/// Edit the file's tag (the one `read` reads) through `f`, keeping
/// everything Raag doesn't know about, and save only that tag (nothing,
/// if `f` fails).
fn edit<R>(path: &Path, f: impl FnOnce(&mut Tag) -> Result<R, String>) -> Result<R, String> {
    use lofty::ape::ApeFile;
    use lofty::flac::FlacFile;
    use lofty::iff::aiff::AiffFile;
    use lofty::iff::wav::WavFile;
    use lofty::mp4::Mp4File;
    use lofty::mpeg::MpegFile;
    use lofty::musepack::MpcFile;
    use lofty::ogg::{OggPictureStorage, OpusFile, SpeexFile, VorbisFile};
    use lofty::wavpack::WavPackFile;

    let probe = lofty::read_from_path(path).map_err(|e| e.to_string())?;
    let kind = chosen(&probe)
        .map(|t| t.tag_type())
        .unwrap_or_else(|| probe.primary_tag_type());
    let file_type = probe.file_type();
    drop(probe);

    fn err(e: impl std::fmt::Display) -> String {
        e.to_string()
    }
    let open = || std::fs::File::open(path).map_err(|e| e.to_string());
    let opts = ParseOptions::new();
    let save = WriteOptions::default();

    // Split the concrete tag into a generic one, edit, merge back, save.
    macro_rules! via {
        // Ogg files always have their comments.
        ($file:ty, $take:ident, always) => {{
            let mut af = <$file>::read_from(&mut open()?, opts).map_err(err)?;
            let concrete = std::mem::take(af.$take());
            let (rest, mut tag) = concrete.split_tag();
            let r = f(&mut tag)?;
            rest.merge_tag(tag).save_to_path(path, save).map_err(err)?;
            Ok(r)
        }};
        ($file:ty, $take:ident) => {{
            let mut af = <$file>::read_from(&mut open()?, opts).map_err(err)?;
            let concrete = af.$take().map(std::mem::take).unwrap_or_default();
            let (rest, mut tag) = concrete.split_tag();
            let r = f(&mut tag)?;
            rest.merge_tag(tag).save_to_path(path, save).map_err(err)?;
            Ok(r)
        }};
    }

    match (kind, file_type) {
        // FLAC keeps its pictures in blocks of their own: edit them with
        // the comments, then hand them back to the file.
        (TagType::VorbisComments, FileType::Flac) => {
            let mut ff = FlacFile::read_from(&mut open()?, opts).map_err(err)?;
            let vc = ff
                .vorbis_comments_mut()
                .map(std::mem::take)
                .unwrap_or_default();
            let (rest, mut tag) = vc.split_tag();
            let blocks = ff.remove_pictures();
            for (p, _) in &blocks {
                tag.push_picture(p.clone());
            }
            let r = f(&mut tag)?;
            let mut pics = Vec::new();
            while !tag.pictures().is_empty() {
                pics.push(tag.remove_picture(0));
            }
            ff.set_vorbis_comments(rest.merge_tag(tag));
            for p in pics {
                let info = blocks
                    .iter()
                    .find(|(b, _)| *b == p)
                    .map(|(_, i)| *i)
                    .or_else(|| PictureInformation::from_picture(&p).ok());
                ff.insert_picture(p, info).map_err(err)?;
            }
            let mut out = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)
                .map_err(|e| e.to_string())?;
            ff.save_to(&mut out, save).map_err(err)?;
            Ok(r)
        }
        (TagType::VorbisComments, FileType::Vorbis) => {
            via!(VorbisFile, vorbis_comments_mut, always)
        }
        (TagType::VorbisComments, FileType::Opus) => via!(OpusFile, vorbis_comments_mut, always),
        (TagType::VorbisComments, FileType::Speex) => via!(SpeexFile, vorbis_comments_mut, always),
        (TagType::Id3v2, FileType::Mpeg) => via!(MpegFile, id3v2_mut),
        (TagType::Id3v2, FileType::Wav) => via!(WavFile, id3v2_mut),
        (TagType::Id3v2, FileType::Aiff) => via!(AiffFile, id3v2_mut),
        (TagType::Mp4Ilst, FileType::Mp4) => {
            let mut af = Mp4File::read_from(&mut open()?, opts).map_err(err)?;
            let ilst = af.ilst_mut().map(std::mem::take).unwrap_or_default();
            let (rest, mut tag) = ilst.split_tag();
            let r = f(&mut tag)?;
            let mut ilst = rest.merge_tag(tag);
            narrow_ints(&mut ilst);
            ilst.save_to_path(path, save).map_err(err)?;
            Ok(r)
        }
        (TagType::Ape, FileType::Ape) => via!(ApeFile, ape_mut),
        (TagType::Ape, FileType::Mpeg) => via!(MpegFile, ape_mut),
        (TagType::Ape, FileType::Mpc) => via!(MpcFile, ape_mut),
        (TagType::Ape, FileType::WavPack) => via!(WavPackFile, ape_mut),
        (TagType::RiffInfo, FileType::Wav) => via!(WavFile, riff_info_mut),
        (TagType::AiffText, FileType::Aiff) => via!(AiffFile, text_chunks_mut),
        _ => Err("Raag can’t write details into this kind of file yet".into()),
    }
}

/// lofty writes every signed number in an MP4 tag as four bytes. These
/// atoms hold one (two for the tempo), and readers such as GStreamer and
/// FFmpeg read only that much: a song kept as "Music" (1) would come back
/// as "Movie" (0). Put them back at their own width.
pub(crate) fn narrow_ints(ilst: &mut lofty::mp4::Ilst) {
    use lofty::mp4::{Atom, AtomData, AtomIdent, DataType};
    let narrow = [
        (*b"stik", 1),
        (*b"rtng", 1),
        (*b"akID", 1),
        (*b"hdvd", 1),
        (*b"shwm", 1),
        (*b"tmpo", 2),
    ];
    for (code, width) in narrow {
        let ident = AtomIdent::Fourcc(code);
        let Some(atom) = ilst.get(&ident) else {
            continue;
        };
        let fits = |v: i32| match width {
            1 => i8::try_from(v).is_ok(),
            _ => i16::try_from(v).is_ok(),
        };
        let data: Vec<AtomData> = atom
            .data()
            .map(|d| match d {
                AtomData::SignedInteger(v) if fits(*v) => AtomData::Unknown {
                    code: DataType::BeSignedInteger,
                    data: v.to_be_bytes()[4 - width..].to_vec(),
                },
                other => other.clone(),
            })
            .collect();
        if let Some(atom) = Atom::from_collection(ident, data) {
            ilst.replace_atom(atom);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::scanner::make_song;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("raag-tags-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn writes_only_what_changed_and_undoes() {
        let d = dir("edit");
        let song = d.join("01 One.wav");
        make_song(&song, "One", "Artist", "Album", 1).unwrap();
        // Something Raag doesn't edit, which must survive.
        let mut f = lofty::read_from_path(&song).unwrap();
        f.tag_mut(TagType::RiffInfo)
            .unwrap()
            .insert_text(ItemKey::Comment, "keep me".into());
        f.save_to_path(&song, WriteOptions::default()).unwrap();
        let audio_before = data_chunk(&std::fs::read(&song).unwrap());

        let before = read(&song).unwrap();
        assert_eq!(before.get(Field::Title), "One");
        assert_eq!(before.get(Field::Track), "1");

        let undo = apply(
            &song,
            &Changes {
                fields: vec![(Field::Title, "Uno".into()), (Field::Album, "".into())],
                cover: None,
            },
        )
        .unwrap();
        let after = read(&song).unwrap();
        assert_eq!(after.get(Field::Title), "Uno");
        assert_eq!(after.get(Field::Album), "");
        assert_eq!(after.get(Field::Artist), "Artist");
        assert_eq!(after.get(Field::Track), "1");
        let f = lofty::read_from_path(&song).unwrap();
        let tag = chosen(&f).unwrap();
        assert_eq!(tag.get_string(ItemKey::Comment), Some("keep me"));
        // The audio itself is the same.
        assert_eq!(data_chunk(&std::fs::read(&song).unwrap()), audio_before);

        restore(&song, &undo).unwrap();
        assert_eq!(read(&song).unwrap(), before);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A WAV file's audio: its "data" chunk.
    fn data_chunk(wav: &[u8]) -> Vec<u8> {
        let at = wav.windows(4).position(|w| w == b"data").unwrap();
        let len = u32::from_le_bytes(wav[at + 4..at + 8].try_into().unwrap()) as usize;
        assert!(len > 0);
        wav[at + 8..at + 8 + len].to_vec()
    }

    fn png() -> Vec<u8> {
        let img = image::RgbImage::from_pixel(4, 4, image::Rgb([200, 80, 20]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn covers_are_set_removed_and_put_back() {
        let d = dir("cover");
        let song = d.join("song.wav");
        make_song(&song, "Old", "Artist", "Album", 1).unwrap();
        // RIFF INFO has no room for pictures: nothing is written.
        let riff = std::fs::read(&song).unwrap();
        let change = Changes {
            fields: vec![(Field::Title, "New".into())],
            cover: Some(Some(png())),
        };
        assert!(apply(&song, &change).is_err());
        assert_eq!(std::fs::read(&song).unwrap(), riff);

        // With an ID3v2 tag (WAV's main kind), it is.
        let mut id3 = Tag::new(TagType::Id3v2);
        id3.set_title("Old".into());
        id3.save_to_path(&song, WriteOptions::default()).unwrap();
        let undo = apply(&song, &change).unwrap();
        let now = read(&song).unwrap();
        assert_eq!(now.get(Field::Title), "New");
        assert_eq!(now.cover.as_deref(), Some(png().as_slice()));
        let removed = apply(
            &song,
            &Changes {
                fields: vec![],
                cover: Some(None),
            },
        )
        .unwrap();
        assert_eq!(read(&song).unwrap().cover, None);
        restore(&song, &removed).unwrap();
        assert!(read(&song).unwrap().cover.is_some());
        restore(&song, &undo).unwrap();
        let back = read(&song).unwrap();
        assert_eq!(back.get(Field::Title), "Old");
        assert_eq!(back.cover, None);
        // The RIFF INFO list was left alone throughout.
        let f = lofty::read_from_path(&song).unwrap();
        let info = f.tag(TagType::RiffInfo).unwrap();
        assert_eq!(info.title().as_deref(), Some("Old"));
        assert_eq!(info.album().as_deref(), Some("Album"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A copy of a real song (RAAG_TAG_SAMPLE, any format): edited, then
    /// undone, every item and picture is as it was.
    #[test]
    #[ignore]
    fn real_file_round_trip() {
        let Some(sample) = std::env::var_os("RAAG_TAG_SAMPLE") else {
            return;
        };
        let d = dir("real");
        let ext = Path::new(&sample).extension().unwrap();
        let song = d.join("song").with_extension(ext);
        std::fs::copy(&sample, &song).unwrap();
        let snapshot = |p: &Path| {
            let f = lofty::read_from_path(p).unwrap();
            let t = chosen(&f).unwrap();
            let mut items: Vec<String> = t.items().map(|i| format!("{i:?}")).collect();
            items.sort();
            (items, t.pictures().to_vec())
        };
        let before = snapshot(&song);
        let undo = apply(
            &song,
            &Changes {
                fields: vec![
                    (Field::Title, "Changed".into()),
                    (Field::Year, "1999".into()),
                    (Field::Genre, "".into()),
                ],
                cover: Some(Some(png())),
            },
        )
        .unwrap();
        let changed = read(&song).unwrap();
        assert_eq!(changed.get(Field::Title), "Changed");
        assert_eq!(changed.get(Field::Year), "1999");
        assert_eq!(changed.cover.as_deref(), Some(png().as_slice()));
        restore(&song, &undo).unwrap();
        assert_eq!(snapshot(&song), before);
        eprintln!("kept: {}", song.display());
    }

    #[test]
    fn read_only_files_say_so() {
        let d = dir("ro");
        let song = d.join("song.wav");
        make_song(&song, "One", "Artist", "Album", 1).unwrap();
        assert!(writable(&song));
        let mut perms = std::fs::metadata(&song).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&song, perms).unwrap();
        // Root can write anyway; the check only means something otherwise.
        if std::fs::OpenOptions::new().write(true).open(&song).is_err() {
            assert!(!writable(&song));
        }
        let mut perms = std::fs::metadata(&song).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(&song, perms).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }
}
