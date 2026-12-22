//! GNOME Shell search: songs, albums and artists from Raag's library in the
//! Activities overview (org.gnome.Shell.SearchProvider2).
//!
//! Raag answers over D-Bus as itself. When it isn't running, the Shell
//! starts it as a background service (no window); the library index is
//! then read once, off the main loop, to answer. Results are ranked by the
//! same fuzzy search as Raag's own (typos, missing spaces, Punjabi and
//! Hindi typed in Latin letters).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::app::Ctx;
use crate::library::Library;
use crate::smart::search::Query;

/// Where the provider lives on Raag's bus name (the .search-provider.ini
/// names it too).
pub const OBJECT_PATH: &str = "/io/github/taara_apps/Raag/SearchProvider";

/// How many results the Shell gets; it shows a handful.
const MAX_RESULTS: usize = 8;
/// At most this many artists, and this many albums, among them.
const PER_KIND: usize = 3;

const INTERFACE: &str = r#"
<node>
  <interface name="org.gnome.Shell.SearchProvider2">
    <method name="GetInitialResultSet">
      <arg type="as" name="terms" direction="in"/>
      <arg type="as" name="results" direction="out"/>
    </method>
    <method name="GetSubsearchResultSet">
      <arg type="as" name="previous_results" direction="in"/>
      <arg type="as" name="terms" direction="in"/>
      <arg type="as" name="results" direction="out"/>
    </method>
    <method name="GetResultMetas">
      <arg type="as" name="identifiers" direction="in"/>
      <arg type="aa{sv}" name="metas" direction="out"/>
    </method>
    <method name="ActivateResult">
      <arg type="s" name="identifier" direction="in"/>
      <arg type="as" name="terms" direction="in"/>
      <arg type="u" name="timestamp" direction="in"/>
    </method>
    <method name="LaunchSearch">
      <arg type="as" name="terms" direction="in"/>
      <arg type="u" name="timestamp" direction="in"/>
    </method>
  </interface>
</node>
"#;

/// What a result is.
#[derive(Debug, Clone, PartialEq)]
enum Hit {
    Song(i64),
    Album(String),
    Artist(String),
}

impl Hit {
    fn id(&self) -> String {
        match self {
            Hit::Song(id) => format!("song:{id}"),
            Hit::Album(key) => format!("album:{key}"),
            Hit::Artist(name) => format!("artist:{name}"),
        }
    }

    fn parse(id: &str) -> Option<Hit> {
        let (kind, rest) = id.split_once(':')?;
        match kind {
            "song" => rest.parse().ok().map(Hit::Song),
            "album" => Some(Hit::Album(rest.to_string())),
            "artist" => Some(Hit::Artist(rest.to_string())),
            _ => None,
        }
    }
}

/// The best matches for `terms` across songs, albums and artists, closest
/// first. A name that matches as an artist or an album comes before its
/// songs at the same score.
fn search(lib: &Library, terms: &[String]) -> Vec<Hit> {
    let text = terms.join(" ");
    let q = Query::new(&text);
    if q.is_empty() || text.trim().chars().count() < 2 {
        return Vec::new();
    }
    let mut hits: Vec<(f32, u8, Hit)> = Vec::new();
    for a in &lib.artists {
        if let Some(s) = q.score(&[(&a.name, 3.0)]) {
            hits.push((s, 0, Hit::Artist(a.name.clone())));
        }
    }
    for a in lib.albums.iter().filter(|a| !a.is_single) {
        if let Some(s) = q.score(&[(&a.title, 3.0), (&a.artist, 2.0)]) {
            hits.push((s, 1, Hit::Album(a.key.clone())));
        }
    }
    for t in lib.visible() {
        if let Some(s) = t.search_score(&q) {
            hits.push((s, 2, Hit::Song(t.id)));
        }
    }
    hits.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    // A mix: at most three artists and three albums, so songs show too.
    let mut per_kind = [0usize; 3];
    hits.into_iter()
        .filter(|(_, kind, _)| {
            let k = *kind as usize;
            per_kind[k] += 1;
            k == 2 || per_kind[k] <= PER_KIND
        })
        .take(MAX_RESULTS)
        .map(|(_, _, h)| h)
        .collect()
}

/// A result as the Shell shows it: name, a line about it, and its cover.
fn meta(lib: &Library, covers: &std::path::Path, hit: &Hit) -> Option<glib::Variant> {
    let cover_of = |track: Option<i64>| -> Option<PathBuf> {
        let key = lib.get(track?)?.cover_key.clone()?;
        Some(covers.join(format!("{key}-256.jpg"))).filter(|p| p.exists())
    };
    let songs = |n: usize| crate::ui::widgets::plural(n, "song");
    let (name, description, cover) = match hit {
        Hit::Song(id) => {
            let t = lib.get(*id)?;
            let mut d = format!("Song by {}", t.artist_line());
            if !t.album.is_empty() && t.album != t.title {
                d.push_str(&format!(" · {}", t.album));
            }
            (t.title.clone(), d, cover_of(Some(*id)))
        }
        Hit::Album(key) => {
            let a = lib.album(key)?;
            let mut d = format!("Album by {}", a.artist);
            if let Some(y) = a.year {
                d.push_str(&format!(" · {y}"));
            }
            (a.title.clone(), d, cover_of(a.tracks.first().copied()))
        }
        Hit::Artist(name) => {
            let a = lib.artist(name)?;
            (
                a.name.clone(),
                format!("Artist · {}", songs(a.tracks.len())),
                cover_of(a.tracks.first().copied()),
            )
        }
    };
    let icon: gio::Icon = match cover {
        Some(p) => gio::FileIcon::new(&gio::File::for_path(p)).upcast(),
        None => gio::ThemedIcon::new("audio-x-generic").upcast(),
    };
    let dict = glib::VariantDict::new(None);
    dict.insert_value("id", &hit.id().to_variant());
    dict.insert_value("name", &name.to_variant());
    dict.insert_value("description", &description.to_variant());
    if let Some(icon) = icon.serialize() {
        dict.insert_value("icon", &icon);
    }
    Some(dict.end())
}

/// The library to search: the running Raag's, or one read from the index
/// (once, on a worker thread) while Raag runs only as a service.
#[derive(Default)]
struct Source {
    standalone: RefCell<Option<Rc<Library>>>,
    loading: RefCell<Vec<Box<dyn FnOnce()>>>,
}

impl Source {
    /// Call `f` once a library is available.
    fn ready(self: &Rc<Self>, ctx: &RefCell<Option<Rc<Ctx>>>, f: impl FnOnce() + 'static) {
        if ctx.borrow().is_some() || self.standalone.borrow().is_some() {
            return f();
        }
        let first = self.loading.borrow().is_empty();
        self.loading.borrow_mut().push(Box::new(f));
        if !first {
            return;
        }
        let me = self.clone();
        glib::spawn_future_local(async move {
            let lib = gio::spawn_blocking(|| {
                let db = crate::library::db::Db::open(&crate::config::Paths::new().db).ok()?;
                Some(Library::build_merged(
                    db.load_tracks().unwrap_or_default(),
                    &db.artist_merges(),
                ))
            })
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
            me.standalone.replace(Some(Rc::new(lib)));
            for f in me.loading.take() {
                f();
            }
        });
    }

    /// Run `f` with the library to search (call inside `ready`).
    fn with<R>(
        &self,
        ctx: &RefCell<Option<Rc<Ctx>>>,
        f: impl FnOnce(&Library, &std::path::Path) -> R,
    ) -> R {
        if let Some(c) = ctx.borrow().as_ref() {
            return f(&c.lib.borrow(), &c.paths.covers);
        }
        let lib = self.standalone.borrow().clone().unwrap_or_default();
        f(&lib, &crate::config::Paths::new().covers)
    }
}

/// Offer Raag's library to GNOME Shell search. `ctx` is the running Raag
/// (None until its window opens); `start` opens it. Called before the
/// application takes its name on the bus: the Shell asks the moment the name
/// appears, and a Raag that isn't listening yet has no answer.
///
/// Keep the connection this returns until the application has run: let go
/// before that, it closes, and the application opens another.
#[must_use]
pub fn register(
    app: &adw::Application,
    ctx: Rc<RefCell<Option<Rc<Ctx>>>>,
    start: Rc<dyn Fn() -> Option<Rc<Ctx>>>,
) -> Option<gio::DBusConnection> {
    // The same connection the application will use.
    let conn = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok()?;
    let info = match gio::DBusNodeInfo::for_xml(INTERFACE) {
        Ok(node) => node.lookup_interface("org.gnome.Shell.SearchProvider2"),
        Err(e) => {
            crate::log::warn(&format!("search provider: {e}"));
            None
        }
    }?;
    let source: Rc<Source> = Rc::default();
    let app_weak = app.downgrade();
    let result = conn
        .register_object(OBJECT_PATH, &info)
        .method_call(move |_, _, _, _, method, params, invocation| {
            // Hold the app while answering, so a service-only Raag doesn't
            // quit halfway.
            let hold = app_weak.upgrade().map(|a| a.hold());
            match method {
                "GetInitialResultSet" | "GetSubsearchResultSet" => {
                    let terms: Vec<String> = if method == "GetInitialResultSet" {
                        params.get::<(Vec<String>,)>().map(|p| p.0)
                    } else {
                        params.get::<(Vec<String>, Vec<String>)>().map(|p| p.1)
                    }
                    .unwrap_or_default();
                    let (s, c) = (source.clone(), ctx.clone());
                    source.ready(&ctx, move || {
                        let ids: Vec<String> = s
                            .with(&c, |lib, _| search(lib, &terms))
                            .iter()
                            .map(Hit::id)
                            .collect();
                        invocation.return_value(Some(&(ids,).to_variant()));
                        drop(hold);
                    });
                }
                "GetResultMetas" => {
                    let ids = params
                        .get::<(Vec<String>,)>()
                        .map(|p| p.0)
                        .unwrap_or_default();
                    let (s, c) = (source.clone(), ctx.clone());
                    source.ready(&ctx, move || {
                        let metas: Vec<glib::Variant> = s.with(&c, |lib, covers| {
                            ids.iter()
                                .filter_map(|id| Hit::parse(id))
                                .filter_map(|h| meta(lib, covers, &h))
                                .collect()
                        });
                        let arr = glib::Variant::array_from_iter_with_type(
                            glib::VariantTy::VARDICT,
                            metas,
                        );
                        invocation.return_value(Some(&glib::Variant::tuple_from_iter([arr])));
                        drop(hold);
                    });
                }
                "ActivateResult" => {
                    let id = params
                        .get::<(String, Vec<String>, u32)>()
                        .map(|p| p.0)
                        .unwrap_or_default();
                    if let (Some(c), Some(hit)) = (start(), Hit::parse(&id)) {
                        match hit {
                            Hit::Song(id) => c.play_ids(vec![id], 0, "Search"),
                            Hit::Album(key) => c.ui().show_album(&c, &key),
                            Hit::Artist(name) => c.ui().show_artist(&c, &name),
                        }
                        c.raise();
                    }
                    invocation.return_value(None);
                    drop(hold);
                }
                "LaunchSearch" => {
                    let terms = params
                        .get::<(Vec<String>, u32)>()
                        .map(|p| p.0)
                        .unwrap_or_default();
                    if let Some(c) = start() {
                        c.raise();
                        c.ui().search_for(&terms.join(" "));
                    }
                    invocation.return_value(None);
                    drop(hold);
                }
                _ => {
                    invocation.return_error(
                        gio::DBusError::UnknownMethod,
                        &format!("No method {method}"),
                    );
                    drop(hold);
                }
            }
        })
        .build();
    if let Err(e) = result {
        crate::log::warn(&format!("search provider: {e}"));
    }
    Some(conn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::db::TrackRow;

    fn lib() -> Library {
        let row = |id: i64, title: &str, artist: &str, album: &str| TrackRow {
            id,
            path: format!("/m/{id}.flac"),
            title: Some(title.into()),
            artist: Some(artist.into()),
            album: Some(album.into()),
            track_no: Some(id as u32),
            ..Default::default()
        };
        Library::build(vec![
            row(1, "Softly", "Karan Aujla", "Making Memories"),
            row(2, "Admirin' You", "Karan Aujla", "Making Memories"),
            row(3, "Persona", "Nirvair Pannu", "Persona"),
            row(4, "Bloom", "Nirvair Pannu", "Persona"),
        ])
    }

    #[test]
    fn finds_artists_albums_and_songs() {
        let lib = lib();
        let t = |s: &str| vec![s.to_string()];
        assert_eq!(
            search(&lib, &t("karan"))[0],
            Hit::Artist("Karan Aujla".into())
        );
        // A typo still finds the song.
        assert!(search(&lib, &t("sofly")).contains(&Hit::Song(1)));
        let hits = search(&lib, &["making".into(), "memories".into()]);
        assert!(matches!(&hits[0], Hit::Album(_)));
        assert!(search(&lib, &t("x")).is_empty());
        assert!(search(&lib, &t("zzzzqq")).is_empty());
        // Songs make it in next to the artist and album.
        let karan = search(&lib, &t("karan"));
        assert!(karan.iter().any(|h| matches!(h, Hit::Song(_))));
    }

    #[test]
    fn ids_round_trip() {
        for h in [
            Hit::Song(42),
            Hit::Album("karan aujla\u{1f}making memories".into()),
            Hit::Artist("Nirvair: Pannu".into()),
        ] {
            assert_eq!(Hit::parse(&h.id()), Some(h));
        }
        assert_eq!(Hit::parse("nonsense"), None);
    }

    #[test]
    fn metas_name_and_describe() {
        let lib = lib();
        let m = meta(&lib, std::path::Path::new("/nowhere"), &Hit::Song(1)).unwrap();
        let d = glib::VariantDict::new(Some(&m));
        assert_eq!(
            d.lookup::<String>("name").unwrap().as_deref(),
            Some("Softly")
        );
        assert_eq!(
            d.lookup::<String>("description").unwrap().as_deref(),
            Some("Song by Karan Aujla · Making Memories")
        );
        assert!(d.contains("icon"));
    }
}
