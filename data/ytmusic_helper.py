"""Raag's bridge to YouTube Music.

Runs with gytmdl's Python (it has ytmusicapi, yt-dlp and the JS challenge
solver). Reads one JSON request per line on stdin, answers one JSON line on
stdout. Without an account (RAAG_ACCOUNT not "1") it searches, streams and
downloads anonymously and never touches the browser. Signed in, the login
is read from the browser's cookie store on demand and kept only in memory,
or (RAAG_BROWSER "file") from the cookies file RAAG_BROWSER_PROFILE names.
"""

import hashlib
import importlib.metadata
import io
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import urllib.request
import zipfile
from concurrent.futures import ThreadPoolExecutor

# In the RPM and the deb: the folder with the packages Raag brings along
# (yt-dlp, ytmusicapi and theirs). Before the system's own, which may be
# older or missing.
BUNDLE = os.environ.get("RAAG_BUNDLE_DIR")
if BUNDLE:
    sys.path.insert(0, BUNDLE)

# Where a yt-dlp the user downloaded is kept: one folder per version, and a
# "current" file naming the one to use.
TOOLS = os.environ.get("RAAG_TOOLS_DIR")
VERSION = re.compile(r"[0-9]+(\.[0-9]+)*")


def version_key(version):
    return tuple(int(n) for n in re.findall(r"[0-9]+", version))


def downloaded_tools():
    """The folder of the downloaded yt-dlp, if there is one and it's newer
    than the one that came with the app (an app update can overtake it)."""
    if not TOOLS:
        return None
    try:
        with open(os.path.join(TOOLS, "current")) as f:
            version = f.read().strip()
    except OSError:
        return None
    folder = os.path.join(TOOLS, version)
    if not VERSION.fullmatch(version) or not os.path.isdir(os.path.join(folder, "yt_dlp")):
        return None
    try:
        bundled = importlib.metadata.version("yt-dlp")
    except importlib.metadata.PackageNotFoundError:
        return folder
    return folder if version_key(version) > version_key(bundled) else None


def import_yt_dlp():
    """yt-dlp and the downloaded folder it came from (None: the app's own).
    A download that won't import is passed over, never fatal."""
    folder = downloaded_tools()
    if folder:
        sys.path.insert(0, folder)
        try:
            import yt_dlp
            import yt_dlp.cookies
            import yt_dlp_ejs  # noqa: F401

            return yt_dlp, folder
        except Exception as e:  # noqa: BLE001
            print(f"the downloaded yt-dlp won't load, using the app's: {e}", file=sys.stderr)
            sys.path.remove(folder)
            for name in [m for m in sys.modules if m.split(".")[0] in ("yt_dlp", "yt_dlp_ejs")]:
                del sys.modules[name]
    import yt_dlp
    import yt_dlp.cookies

    return yt_dlp, None


yt_dlp, TOOLS_IN_USE = import_yt_dlp()

from yt_dlp.cookies import extract_cookies_from_browser  # noqa: E402
from ytmusicapi import YTMusic  # noqa: E402

ACCOUNT = os.environ.get("RAAG_ACCOUNT") == "1"
# In the Flatpak and the packages: the JavaScript engine for YouTube's
# challenges ("quickjs" and its path); elsewhere yt-dlp's default (Deno).
JS_RUNTIME = os.environ.get("RAAG_JS_RUNTIME")
JS_PATH = os.environ.get("RAAG_JS_PATH")
BROWSER = os.environ.get("RAAG_BROWSER", "brave")
PROFILE = os.environ.get("RAAG_BROWSER_PROFILE") or None


def _keyring_via_libsecret(browser_keyring_name, logger):
    """A Chrome-family browser's cookie key from the GNOME keyring, through
    libsecret (the Flatpak's runtime has it; yt-dlp's own way needs the
    secretstorage package). Same lookup as yt-dlp's: the item labelled
    "<Browser> Safe Storage"."""
    try:
        import gi

        gi.require_version("Secret", "1")
        from gi.repository import Secret

        service = Secret.Service.get_sync(Secret.ServiceFlags.LOAD_COLLECTIONS, None)
        label = f"{browser_keyring_name} Safe Storage"
        for collection in service.get_collections() or []:
            if collection.get_locked():
                continue
            collection.load_items_sync(None)
            for item in collection.get_items() or []:
                if item.get_label() == label:
                    item.load_secret_sync(None)
                    value = item.get_secret()
                    if value is not None:
                        return value.get()
    except Exception as e:  # noqa: BLE001
        logger.error(f"cannot read the keyring: {e}")
    return b""


def _use_libsecret_if_needed():
    import yt_dlp.cookies as cookies

    if not getattr(cookies, "secretstorage", None):
        cookies._get_gnome_keyring_password = _keyring_via_libsecret


# Which of YouTube's player scripts yt-dlp solves the JavaScript puzzle with.
# Its own pick, "main", can't be solved today; the TV one can.
PLAYER_SCRIPT = "tv"


def youtube_args(**more):
    """yt-dlp's YouTube settings. The player script is chosen only for the
    app's own copy: a downloaded one is newer, and may have a better pick."""
    # Only the yt-dlp that came with Raag (in the Flatpak or a package, the
    # one that runs with a bundled JavaScript engine) is told which player script to use. Any
    # other yt-dlp (the install script's, gytmdl's) is newer or unknown, and
    # some versions don't have this choice at all: they pick for themselves.
    if TOOLS_IN_USE is None and JS_RUNTIME == "quickjs":
        more = dict({"player_js_variant": [PLAYER_SCRIPT]}, **more)
    return {"youtube": more}


def with_runtime(options):
    """yt-dlp options with the JavaScript engine this Raag provides."""
    if JS_RUNTIME:
        options["js_runtimes"] = {JS_RUNTIME: {"path": JS_PATH} if JS_PATH else {}}
    return options


class Quiet:
    def debug(self, msg, *args, **kwargs):
        pass

    info = warning = debug

    def error(self, msg, *args, **kwargs):
        print(msg, file=sys.stderr)


_jar = None
_ytm = None


def need_account():
    if not ACCOUNT:
        raise PermissionError("not signed in (Preferences → Online → Sign In With Your Account)")


def cookies():
    global _jar
    need_account()
    if _jar is None:
        if BROWSER == "file":
            from yt_dlp.cookies import YoutubeDLCookieJar

            _jar = YoutubeDLCookieJar(PROFILE)
            _jar.load()
        else:
            _jar = extract_cookies_from_browser(BROWSER, PROFILE, logger=Quiet())
    return _jar


def with_login(options):
    """yt-dlp options with the login, when signed in."""
    if ACCOUNT:
        if BROWSER == "file":
            options["cookiefile"] = PROFILE
        else:
            options["cookiesfrombrowser"] = (BROWSER, PROFILE, None, None)
    return options


def ytm():
    global _ytm
    if _ytm is None and not ACCOUNT:
        _ytm = YTMusic()
    if _ytm is None:
        cookie = "; ".join(f"{c.name}={c.value}" for c in cookies() if c.domain.endswith("youtube.com"))
        _ytm = YTMusic(
            auth={
                "cookie": cookie,
                # ytmusicapi recomputes this from the SAPISID cookie per request;
                # its presence marks the headers as browser login.
                "authorization": "SAPISIDHASH 0_0",
                "x-goog-authuser": "0",
                "origin": "https://music.youtube.com",
                "x-origin": "https://music.youtube.com",
                "user-agent": "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36",
                "accept": "*/*",
                "content-type": "application/json",
            }
        )
    return _ytm


_public = None


def public():
    """A connection that isn't signed in, for what's public anyway (lyrics):
    signed in with browser cookies, YouTube Music answers lyrics requests
    with "400 Bad Request: invalid argument"."""
    global _public
    if _public is None:
        _public = YTMusic()
    return _public


def big(thumbs):
    """Largest thumbnail, asking Google's image server for 544px."""
    if not thumbs:
        return None
    url = max(thumbs, key=lambda t: t.get("width") or 0).get("url", "")
    return re.sub(r"=w\d+-h\d+", "=w544-h544", url)


def song(s, album=None, artists=None):
    arts = [a["name"] for a in (s.get("artists") or artists or []) if a.get("name")]
    alb = s.get("album") or {}
    return {
        "videoId": s.get("videoId"),
        "title": s.get("title") or "",
        "artists": arts,
        "album": (alb.get("name") if isinstance(alb, dict) else alb) or (album or {}).get("title"),
        "albumId": (alb.get("id") if isinstance(alb, dict) else None) or (album or {}).get("id"),
        "duration": s.get("duration_seconds") or 0,
        "thumb": big(s.get("thumbnails")) or (album or {}).get("thumb"),
        "track": s.get("trackNumber"),
    }


def album_item(a):
    arts = a.get("artists") or []
    return {
        "browseId": a.get("browseId"),
        "title": a.get("title") or "",
        "artist": ", ".join(x["name"] for x in arts if x.get("name")) or a.get("type") or "",
        "year": a.get("year"),
        "thumb": big(a.get("thumbnails")),
    }


def cmd_search(q):
    m = ytm()
    # Three requests at once: one after another they take three times as long.
    with ThreadPoolExecutor(max_workers=3) as pool:
        found = [
            pool.submit(m.search, q, filter=kind, limit=limit)
            for kind, limit in (("songs", 20), ("albums", 10), ("artists", 6))
        ]
        songs, albums, artists = (f.result() for f in found)
    songs = [song(s) for s in songs if s.get("videoId")]
    albums = [album_item(a) for a in albums if a.get("browseId")]
    artists = [
        {"browseId": a.get("browseId"), "name": a.get("artist") or a.get("title") or "", "thumb": big(a.get("thumbnails"))}
        for a in artists
        if a.get("browseId")
    ]
    return {"songs": songs, "albums": albums, "artists": artists}


def cmd_artist_photo(name):
    """Artists by this name with their photos; the account isn't used."""
    found = public().search(name, filter="artists", limit=5)
    return {
        "artists": [
            {"name": a.get("artist") or a.get("title") or "", "thumb": big(a.get("thumbnails"))}
            for a in found
        ]
    }


def cmd_album(browse_id):
    a = ytm().get_album(browse_id)
    info = {"title": a.get("title"), "id": browse_id, "thumb": big(a.get("thumbnails"))}
    return {
        "title": a.get("title") or "",
        "artist": ", ".join(x["name"] for x in a.get("artists") or [] if x.get("name")),
        "year": a.get("year"),
        "thumb": info["thumb"],
        "tracks": [song(t, album=info, artists=a.get("artists")) for t in a.get("tracks") or [] if t.get("videoId")],
    }


def cmd_artist(browse_id):
    a = ytm().get_artist(browse_id)
    return {
        "name": a.get("name") or "",
        "thumb": big(a.get("thumbnails")),
        "songs": [song(s) for s in (a.get("songs") or {}).get("results") or [] if s.get("videoId")],
        "albums": [album_item(x) for x in (a.get("albums") or {}).get("results") or [] if x.get("browseId")],
    }


def cmd_liked():
    need_account()
    p = ytm().get_liked_songs(limit=1000)
    return {"title": "Liked Songs", "tracks": [song(t) for t in p.get("tracks") or [] if t.get("videoId")]}


def cmd_playlists():
    need_account()
    return [
        {"playlistId": p.get("playlistId"), "title": p.get("title") or "", "count": p.get("count"), "thumb": big(p.get("thumbnails"))}
        for p in ytm().get_library_playlists(limit=200)
        if p.get("playlistId") and p.get("playlistId") != "LM"
    ]


def cmd_playlist(pid):
    p = ytm().get_playlist(pid, limit=1000)
    return {
        "title": p.get("title") or "",
        "tracks": [song(t) for t in p.get("tracks") or [] if t.get("videoId")],
    }


STREAM_QUALITY = "251/140/bestaudio"

# The one source that gives audio without YouTube's JavaScript puzzle, which
# takes seconds to try.
FAST_CLIENT = "visionos"


def song_url(vid):
    return f"https://music.youtube.com/watch?v={vid}"


def grab(options, vid):
    """One try at downloading vid: (the file's path, YouTube's format id)."""
    with yt_dlp.YoutubeDL(with_runtime(options)) as y:
        info = y.extract_info(song_url(vid), download=True)
        return y.prepare_filename(info), info.get("format_id")


def quick(options, vid):
    """Signed out, from FAST_CLIENT: no JavaScript puzzle to solve."""
    return grab(dict(options, extractor_args={"youtube": {"player_client": [FAST_CLIENT]}}), vid)


def signed_out(options, vid, fast):
    """Without the login. With "fast", FAST_CLIENT is asked first, and the
    usual way only if that fails. The usual way leaves FAST_CLIENT out, so
    it doesn't break along with the shortcut."""
    if fast:
        try:
            return quick(options, vid)
        except yt_dlp.utils.DownloadError as e:
            print(f"fast loading failed, trying the usual way: {e}", file=sys.stderr)
            clear_partial(options, vid)
    try:
        return grab(dict(options, extractor_args=youtube_args(player_client=["default", "-" + FAST_CLIENT])), vid)
    except yt_dlp.utils.DownloadError as e:
        if fast:
            raise
        # Without a JavaScript engine the usual sources give nothing ("No
        # player clients" or "Requested format is not available"): the
        # shortcut needs none, so it is the last resort.
        print(f"the usual way failed, trying the shortcut: {e}", file=sys.stderr)
        clear_partial(options, vid)
        return quick(options, vid)


def signed_in(options, vid):
    """With the login, from the sources yt-dlp picks for it: that is what
    gets Premium quality, and songs only your account can hear."""
    return grab(with_login(dict(options, extractor_args=youtube_args())), vid)


def clear_partial(options, vid):
    """Forget a half-finished try, so the next one can't carry on from
    another format's bytes."""
    out = os.path.dirname(options["outtmpl"])
    for name in os.listdir(out):
        if name.startswith(vid + ".") and name.endswith((".part", ".ytdl")):
            os.remove(os.path.join(out, name))


def cmd_fetch(arg):
    """A song's audio into arg["dir"] for playing (YouTube refuses the
    ranged requests a player makes on its streaming addresses). Reuses a
    copy that's already there."""
    vid, out = arg["videoId"], arg["dir"]
    if not re.fullmatch(r"[A-Za-z0-9_-]{1,64}", vid):
        raise ValueError("not a YouTube Music song")
    for name in os.listdir(out):
        if name.startswith(vid + ".") and not name.endswith((".part", ".ytdl")):
            return {"path": os.path.join(out, name)}
    options = {
        "quiet": True,
        "no_warnings": True,
        "noplaylist": True,
        "format": STREAM_QUALITY,
        "outtmpl": os.path.join(out, "%(id)s.%(ext)s"),
        "logger": Quiet(),
    }
    return {"path": play_audio(options, vid, arg.get("fast"))}


def play_audio(options, vid, fast):
    """A song to play. The login gets nothing better here (the formats are
    the same), and its route is slower: so signed in, the quick way goes
    first, and the login is for what that can't reach."""
    if not ACCOUNT:
        return signed_out(options, vid, fast)[0]
    if fast:
        try:
            return quick(options, vid)[0]
        except yt_dlp.utils.DownloadError as e:
            print(f"fast loading failed, using the login: {e}", file=sys.stderr)
            clear_partial(options, vid)
        return signed_in(options, vid)[0]
    try:
        return signed_in(options, vid)[0]
    except Exception as e:  # noqa: BLE001
        print(f"loading with the login failed, trying without: {e}", file=sys.stderr)
        clear_partial(options, vid)
        return signed_out(options, vid, False)[0]


def download_audio(options, vid, fast):
    """A song to keep: (path, format id, why the login wasn't used). Signed
    in, the login goes first (Premium quality); if that fails, the song is
    still fetched without it, and the reason comes back."""
    if not ACCOUNT:
        return (*signed_out(options, vid, fast), None)
    try:
        return (*signed_in(options, vid), None)
    except Exception as e:  # noqa: BLE001
        why = f"{type(e).__name__}: {e}"
        clear_partial(options, vid)
        # Signed out there's no 141, only 128 kbps.
        options = dict(options, format="140/bestaudio[ext=m4a]")
        try:
            return (*signed_out(options, vid, fast), why)
        except Exception:
            # Neither way: what went wrong with the account says more.
            raise e from None


def about(ask):
    """Ask YouTube Music something about a song; if the login can't, ask
    again without it."""
    try:
        return ask(ytm())
    except Exception as e:  # noqa: BLE001
        if not ACCOUNT:
            raise
        print(f"asking with the login failed, asking without: {e}", file=sys.stderr)
        return ask(public())


_albums = {}


def album_of(browse_id, api=None):
    if browse_id not in _albums:
        _albums[browse_id] = (api or ytm()).get_album(browse_id)
    return _albums[browse_id]


def names(artists):
    """"A, B & C", as Raag reads credits."""
    artists = [a for a in artists if a]
    return " & ".join([", ".join(artists[:-1]), artists[-1]]) if len(artists) > 1 else (artists[0] if artists else "")


def cover_bytes(url):
    """The cover as JPEG, from Google's image server only (https)."""
    if not url or not url.startswith("https://"):
        return None
    with urllib.request.urlopen(url, timeout=15) as r:
        data = r.read(8 * 1024 * 1024 + 1)
    return data if len(data) <= 8 * 1024 * 1024 and data[:3] == b"\xff\xd8\xff" else None


# "(Official Video)", "[Lyric Video]", "(Visualizer)" and the like.
VIDEO_WORDS = re.compile(r"\s*[(\[][^)\]]*\b(official|video|lyrics?|audio|visuali[sz]er)\b[^)\]]*[)\]]", re.I)


def plain_title(title):
    return re.sub(r"\s+", " ", VIDEO_WORDS.sub("", title or "")).strip().lower()


def seconds(length):
    """"3:25" → 205."""
    try:
        parts = [int(p) for p in (length or "").split(":")]
    except ValueError:
        return None
    total = 0
    for p in parts:
        total = total * 60 + p
    return total or None


def album_track(vid, api):
    """What to download for vid: the song itself, or for a music video the
    album version of the same song when YouTube Music has one (videos can
    have intros, skits and a widescreen thumbnail for a cover)."""
    t = api.get_watch_playlist(videoId=vid, limit=1)["tracks"][0]
    if t.get("videoType") in (None, "MUSIC_VIDEO_TYPE_ATV"):
        return t
    other = t.get("counterpart") or {}
    if other.get("videoType") == "MUSIC_VIDEO_TYPE_ATV" and re.fullmatch(r"[A-Za-z0-9_-]{1,64}", other.get("videoId") or ""):
        return api.get_watch_playlist(videoId=other["videoId"], limit=1)["tracks"][0]
    title = plain_title(t.get("title"))
    artists = [a.get("name") for a in t.get("artists") or [] if a.get("name")]
    if not title or not artists:
        return t
    wanted = {a.lower() for a in artists}
    length = seconds(t.get("length"))
    # The same title by one of the same artists; the closest length wins.
    matches = [
        s
        for s in api.search(f"{title} {artists[0]}", filter="songs", limit=10)
        if s.get("videoId")
        and plain_title(s.get("title")) == title
        and wanted & {(a.get("name") or "").lower() for a in s.get("artists") or []}
    ]
    if not matches:
        return t
    best = min(matches, key=lambda s: abs((s.get("duration_seconds") or 0) - (length or 0)))
    return api.get_watch_playlist(videoId=best["videoId"], limit=1)["tracks"][0]


def lyrics_of(vid):
    """YouTube Music's lyrics for a song: {"lrc", "synced"} or None. Timed
    lyrics become LRC ("♪" marks an instrumental break)."""
    try:
        lid = public().get_watch_playlist(videoId=vid, limit=1).get("lyrics")
        found = public().get_lyrics(lid, timestamps=True) if lid else None
    except (KeyError, IndexError, TypeError):
        # ytmusicapi trips over some songs' data (a track without its
        # "videoId"): for us that's a song without lyrics, not an error.
        return None
    if not found or not found.get("lyrics"):
        return None
    lines = found["lyrics"]
    if found.get("hasTimestamps"):
        out = []
        for line in lines:
            ms = int(line.start_time)
            text = "" if line.text.strip() == "♪" else line.text
            out.append(f"[{ms // 60000:02}:{ms // 1000 % 60:02}.{ms % 1000 // 10:02}]{text}")
        return {"lrc": "\n".join(out), "synced": True}
    return {"lrc": lines, "synced": False}


def cmd_lyrics(arg):
    """Lyrics for a song: by its YouTube ID when it's known, else the song
    with the same title by the same artist, within 5 seconds of its length."""
    vid = arg.get("videoId")
    if vid and not re.fullmatch(r"[A-Za-z0-9_-]{1,64}", vid):
        raise ValueError("not a YouTube Music song")
    if not vid:
        title, artist, length = plain_title(arg.get("title")), arg.get("artist") or "", arg.get("duration") or 0
        if not title or not artist:
            return None
        for s in public().search(f"{title} {artist}", filter="songs", limit=5):
            close = not length or abs((s.get("duration_seconds") or 0) - length) <= 5
            by = {(a.get("name") or "").lower() for a in s.get("artists") or []}
            if s.get("videoId") and close and plain_title(s.get("title")) == title and artist.lower() in by:
                vid = s["videoId"]
                break
    return lyrics_of(vid) if vid else None


def square_jpeg(data):
    """A cover cut square from the middle (video thumbnails are 16:9), with
    Pillow when it's there (gytmdl brings it), else ffmpeg (the Flatpak's
    runtime has it; its GdkPixbuf can't load images in the sandbox)."""
    try:
        import io
        from PIL import Image
    except ImportError:
        return _square_jpeg_ffmpeg(data)
    try:
        img = Image.open(io.BytesIO(data))
        w, h = img.size
        if w == h:
            return data
        side = min(w, h)
        img = img.convert("RGB").crop(((w - side) // 2, (h - side) // 2, (w + side) // 2, (h + side) // 2))
        buf = io.BytesIO()
        img.save(buf, "JPEG", quality=92)
        return buf.getvalue()
    except Exception:
        return data


def _square_jpeg_ffmpeg(data):
    import subprocess

    try:
        done = subprocess.run(
            ["ffmpeg", "-v", "error", "-f", "image2pipe", "-i", "-", "-vf", "crop=min(iw\\,ih):min(iw\\,ih)",
             "-frames:v", "1", "-q:v", "2", "-f", "mjpeg", "-"],
            input=data, capture_output=True, timeout=30, check=True,
        )
        return done.stdout or data
    except Exception:
        return data


def cmd_check():
    """What this helper needs, so a build that lacks something is caught
    before a download fails on it: [] when it's all there."""
    missing = []
    for name in ("yt_dlp", "yt_dlp.cookies", "ytmusicapi", "requests", "mutagen.mp4"):
        try:
            __import__(name)
        except Exception as e:  # noqa: BLE001
            missing.append(f"{name}: {type(e).__name__}: {e}")
    try:
        import gi

        gi.require_version("Secret", "1")
        from gi.repository import Secret  # noqa: F401
    except Exception as e:  # noqa: BLE001
        missing.append(f"libsecret: {e}")
    try:
        import PIL.Image  # noqa: F401
    except ImportError:
        import shutil

        if not shutil.which("ffmpeg"):
            missing.append("Pillow or ffmpeg, to square covers")
    if JS_PATH and not os.path.isfile(JS_PATH):
        missing.append(f"JavaScript engine: no {JS_PATH}")
    return missing


# Updating yt-dlp, when the user asks: from PyPI only, each file checked
# against the checksum PyPI lists, and tried out before it's used.
INDEX = "https://pypi.org/pypi/"
FILES = "https://files.pythonhosted.org/"
LARGEST = 40 * 1024 * 1024
TRY_OUT = """
import sys
folder = sys.argv[1]
sys.path.insert(0, folder)
import yt_dlp, yt_dlp.cookies, yt_dlp_ejs
assert yt_dlp.__file__.startswith(folder) and yt_dlp_ejs.__file__.startswith(folder)
yt_dlp.YoutubeDL({"quiet": True}).close()
"""


def get(url, host):
    if not url.startswith(host):
        raise ValueError(f"not from {host}")
    with urllib.request.urlopen(url, timeout=30) as r:
        if not r.geturl().startswith(host):
            raise ValueError(f"sent elsewhere than {host}")
        data = r.read(LARGEST + 1)
    if len(data) > LARGEST:
        raise ValueError("the download is far too big")
    return data


def release(name, version=None):
    path = f"{name}/{version}/json" if version else f"{name}/json"
    return json.loads(get(INDEX + path, INDEX))


def wheel(meta):
    """The release's pure-Python package, checked."""
    found = [u for u in meta["urls"] if u["filename"].endswith("-py3-none-any.whl") and not u.get("yanked")]
    if not found:
        raise ValueError("this release has no package Raag can use")
    data = get(found[0]["url"], FILES)
    if hashlib.sha256(data).hexdigest() != found[0]["digests"]["sha256"]:
        raise ValueError("the download doesn't match its checksum")
    return data


def unpack(data, folder):
    with zipfile.ZipFile(io.BytesIO(data)) as z:
        for name in z.namelist():
            if name.startswith(("/", "\\")) or ".." in name.replace("\\", "/").split("/"):
                raise ValueError("an unsafe file name in the download")
        z.extractall(folder)


def needs_newer_python(spec):
    least = re.search(r">=\s*([0-9]+)\.([0-9]+)", spec or "")
    return bool(least) and sys.version_info[:2] < (int(least[1]), int(least[2]))


def cmd_update():
    """Download the newest yt-dlp, with the solver it asks for."""
    if not TOOLS:
        raise ValueError("nowhere to keep the download")
    using = yt_dlp.version.__version__
    latest = release("yt-dlp")
    version = latest["info"]["version"]
    if not VERSION.fullmatch(version):
        raise ValueError("an odd version number")
    if version_key(version) <= version_key(using):
        return {"version": using, "updated": False}
    if needs_newer_python(latest["info"].get("requires_python")):
        raise ValueError(f"yt-dlp {version} needs a newer Python than this app has")
    pins = [re.match(r"yt-dlp-ejs==([0-9.]+)", r) for r in latest["info"].get("requires_dist") or []]
    pin = next((m[1] for m in pins if m), None)
    if not pin or not VERSION.fullmatch(pin):
        raise ValueError(f"yt-dlp {version} doesn't say which solver it needs")
    packages = [wheel(latest), wheel(release("yt-dlp-ejs", pin))]
    os.makedirs(TOOLS, exist_ok=True)
    staging = tempfile.mkdtemp(dir=TOOLS, prefix="new-")
    try:
        for data in packages:
            unpack(data, staging)
        tried = subprocess.run([sys.executable, "-I", "-B", "-c", TRY_OUT, staging], capture_output=True, timeout=60)
        if tried.returncode:
            raise ValueError(f"yt-dlp {version} doesn't run here, so Raag keeps {using}")
        folder = os.path.join(TOOLS, version)
        shutil.rmtree(folder, ignore_errors=True)
        os.rename(staging, folder)
    finally:
        shutil.rmtree(staging, ignore_errors=True)
    pointer = os.path.join(TOOLS, "current")
    with open(pointer + ".part", "w") as f:
        f.write(version)
    os.replace(pointer + ".part", pointer)
    # The one in use stays: running helpers still load parts of it.
    keep = {version, os.path.basename(TOOLS_IN_USE or "")}
    for name in os.listdir(TOOLS):
        path = os.path.join(TOOLS, name)
        if os.path.isdir(path) and name not in keep:
            shutil.rmtree(path, ignore_errors=True)
    return {"version": version, "updated": True}


def cmd_version():
    return {"version": yt_dlp.version.__version__, "downloaded": TOOLS_IN_USE is not None}


_upgrade_ydl = None
_watching = None

# Answers that mean "this song has nothing for us", not "something is wrong".
GONE = ("Video unavailable", "Private video", "has been removed", "not available in your country")


def watch_for_cancel(path):
    """Quit at once when the file at path appears: the way Raag stops an
    upgrade in the middle of a download. (Raag asks again, sees the file,
    and is told "cancelled".)"""
    global _watching
    if _watching == path:
        return
    _watching = path
    import threading
    import time

    def watch():
        while True:
            if os.path.exists(path):
                os._exit(0)
            time.sleep(0.2)

    threading.Thread(target=watch, daemon=True).start()


def upgrade_info(y, vid):
    """What YouTube offers for vid, without choosing yet: (info, why not).
    The one request for this song."""
    try:
        return y.extract_info(song_url(vid), download=False, process=False), None
    except yt_dlp.utils.DownloadError as e:
        if any(g in str(e) for g in GONE):
            return None, "nobetter"
        raise


def upgrade_fits(info, seconds):
    """"ok", "nobetter" (no 141) or "other" (another length) for info."""
    if not any(f.get("format_id") == "141" for f in info.get("formats") or []):
        return "nobetter"
    if info.get("duration") and abs(info["duration"] - seconds) > 2:
        return "other"
    return "ok"


def cmd_upgrade(arg):
    """Download the 256 kbps version (itag 141) of a song Raag has at a lower
    quality, only if there is one of the same length. Signed in only, 141
    only: never the 128 kbps that downloads fall back to, which would spend
    data for nothing. One YoutubeDL for the whole run, so the browser's login
    is read once."""
    global _upgrade_ydl
    vid, out = arg["videoId"], arg["dir"]
    if not re.fullmatch(r"[A-Za-z0-9_-]{1,64}", vid):
        raise ValueError("not a YouTube Music song")
    need_account()
    watch_for_cancel(arg["cancel"])
    if os.path.exists(arg["cancel"]):
        return {"status": "cancelled"}
    if _upgrade_ydl is None:
        options = with_login(
            {
                "quiet": True,
                "no_warnings": True,
                "noplaylist": True,
                "format": "141",
                "outtmpl": os.path.join(out, "%(id)s.%(ext)s"),
                "logger": Quiet(),
                "extractor_args": youtube_args(),
            }
        )
        _upgrade_ydl = yt_dlp.YoutubeDL(with_runtime(options))
    y = _upgrade_ydl
    seconds = arg["seconds"]
    info, fits = upgrade_info(y, vid)
    if info is not None:
        fits = upgrade_fits(info, seconds)
    if fits != "ok":
        # A music video may have an album version with its own address
        # (the one a download would have used): look once.
        other = None
        if fits != "nobetter" or info is not None:
            try:
                other = about(lambda api: album_track(vid, api)).get("videoId")
            except Exception:  # noqa: BLE001
                other = None
        if not other or other == vid:
            return {"status": fits}
        vid = other
        info, fits = upgrade_info(y, vid)
        fits = fits or upgrade_fits(info, seconds)
        if fits != "ok":
            return {"status": fits}
    clear_partial({"outtmpl": os.path.join(out, "x")}, vid)
    done = y.process_ie_result(info, download=True)
    path = y.prepare_filename(done)
    return {"status": "upgraded", "path": path, "format": done.get("format_id"), "videoId": vid}


def cmd_download(arg):
    """Download one song, tagged and with its cover, into arg["dir"]; Raag
    moves it into the library afterwards. AAC: 256 kbps (itag 141) when
    signed in to an account that has it, else 128 kbps (itag 140)."""
    vid, out = arg["videoId"], arg["dir"]
    if not re.fullmatch(r"[A-Za-z0-9_-]{1,64}", vid):
        raise ValueError("not a YouTube Music song")
    asked = vid
    t = about(lambda api: album_track(vid, api))
    vid = t.get("videoId") or vid
    artists = [a.get("name") for a in t.get("artists") or [] if a.get("name")]
    album = t.get("album") or {}
    title = t.get("title") or ""
    if t.get("videoType") not in (None, "MUSIC_VIDEO_TYPE_ATV"):
        # Still a video (there's no album version): "Song (Official Video)" → "Song".
        title = VIDEO_WORDS.sub("", title).strip() or title
    meta = {"title": title, "artists": artists, "album": album.get("name"), "albumArtist": names(artists[:1]), "track": None, "tracks": None, "year": None}
    thumb = big(t.get("thumbnail"))
    if album.get("id"):
        a = about(lambda api: album_of(album["id"], api))
        meta["albumArtist"] = names([x.get("name") for x in a.get("artists") or []]) or meta["albumArtist"]
        meta["year"] = a.get("year")
        meta["tracks"] = len(a.get("tracks") or []) or None
        # The album's copy can have its own ID; then match the title.
        tracks = a.get("tracks") or []
        same = [x for x in tracks if x.get("videoId") == vid] or [x for x in tracks if (x.get("title") or "").lower() == meta["title"].lower()]
        meta["track"] = same[0].get("trackNumber") if same else None
        thumb = big(a.get("thumbnails")) or thumb
    options = {
        "quiet": True,
        "no_warnings": True,
        "noplaylist": True,
        "format": "141/140/bestaudio[ext=m4a]" if ACCOUNT else "140/bestaudio[ext=m4a]",
        "outtmpl": os.path.join(out, "%(id)s.%(ext)s"),
        "logger": Quiet(),
    }
    path, itag, why = download_audio(options, vid, arg.get("fast"))
    from mutagen.mp4 import MP4, MP4Cover

    tags = MP4(path)
    tags["\xa9nam"] = [meta["title"]]
    tags["\xa9ART"] = [names(artists)]
    if meta["album"]:
        tags["\xa9alb"] = [meta["album"]]
    if meta["albumArtist"]:
        tags["aART"] = [meta["albumArtist"]]
    if meta["track"]:
        tags["trkn"] = [(int(meta["track"]), int(meta["tracks"] or 0))]
    if meta["year"]:
        tags["\xa9day"] = [str(meta["year"])]
    try:
        art = cover_bytes(thumb)
        if art:
            tags["covr"] = [MP4Cover(square_jpeg(art), imageformat=MP4Cover.FORMAT_JPEG)]
    except OSError:
        pass  # no cover is better than no song
    # Where it came from, as gytmdl writes it: Raag reads this to know the
    # song (the one that was asked for) is downloaded.
    tags["\xa9url"] = [f"https://music.youtube.com/watch?v={asked}"]
    tags.save()
    lyrics = None
    if arg.get("lyrics"):
        try:
            lyrics = lyrics_of(vid)
        except Exception:
            pass  # the song matters more than its lyrics
    return dict(meta, path=path, lyrics=lyrics, format=itag, signedOut=why)


COMMANDS = {
    "search": lambda r: cmd_search(r["arg"]),
    "album": lambda r: cmd_album(r["arg"]),
    "artist": lambda r: cmd_artist(r["arg"]),
    "artist_photo": lambda r: cmd_artist_photo(r["arg"]),
    "liked": lambda r: cmd_liked(),
    "playlists": lambda r: cmd_playlists(),
    "playlist": lambda r: cmd_playlist(r["arg"]),
    "download": lambda r: cmd_download(r["arg"]),
    "upgrade": lambda r: cmd_upgrade(r["arg"]),
    "fetch": lambda r: cmd_fetch(r["arg"]),
    "lyrics": lambda r: cmd_lyrics(r["arg"]),
    "check": lambda r: cmd_check(),
    "update": lambda r: cmd_update(),
    "version": lambda r: cmd_version(),
}


def main():
    if ACCOUNT and BROWSER != "file":
        _use_libsecret_if_needed()
    # Ctrl+C in Raag's terminal is for Raag; we stop when stdin closes.
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    for line in sys.stdin:
        if not line.strip():
            continue
        req = {}
        try:
            req = json.loads(line)
            data = COMMANDS[req["cmd"]](req)
            out = {"id": req.get("id"), "ok": True, "data": data}
        except Exception as e:  # report, keep serving
            out = {"id": req.get("id"), "ok": False, "error": f"{type(e).__name__}: {e}"}
        try:
            sys.stdout.write(json.dumps(out) + "\n")
            sys.stdout.flush()
        except BrokenPipeError:
            # Raag has quit: nobody is listening any more.
            os.dup2(os.open(os.devnull, os.O_WRONLY), sys.stdout.fileno())
            return


if __name__ == "__main__":
    main()
