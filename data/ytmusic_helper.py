"""Raag's bridge to YouTube Music.

Runs with gytmdl's Python (it has ytmusicapi, yt-dlp and the JS challenge
solver). Reads one JSON request per line on stdin, answers one JSON line on
stdout. Without an account (RAAG_ACCOUNT not "1") it searches, streams and
downloads anonymously and never touches the browser. Signed in, the login
is read from the browser's cookie store on demand and kept only in memory,
or (RAAG_BROWSER "file") from the cookies file RAAG_BROWSER_PROFILE names.
"""

import json
import os
import re
import signal
import sys
import urllib.request

import yt_dlp
from yt_dlp.cookies import extract_cookies_from_browser
from ytmusicapi import YTMusic

ACCOUNT = os.environ.get("RAAG_ACCOUNT") == "1"
# Inside the Flatpak: the JavaScript engine for YouTube's challenges
# ("quickjs" and its path); elsewhere yt-dlp's default (Deno).
JS_RUNTIME = os.environ.get("RAAG_JS_RUNTIME")
JS_PATH = os.environ.get("RAAG_JS_PATH")
BROWSER = os.environ.get("RAAG_BROWSER", "brave")
PROFILE = os.environ.get("RAAG_BROWSER_PROFILE") or None
QUALITY = "141/251/140/bestaudio[ext=m4a]/bestaudio"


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
_ydl = None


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


def ydl():
    global _ydl
    if _ydl is None:
        options = {
            "quiet": True,
            "no_warnings": True,
            "noplaylist": True,
            "format": QUALITY,
            "logger": Quiet(),
        }
        with_login(options)
        _ydl = yt_dlp.YoutubeDL(with_runtime(options))
    return _ydl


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
    songs = [song(s) for s in m.search(q, filter="songs", limit=20) if s.get("videoId")]
    albums = [album_item(a) for a in m.search(q, filter="albums", limit=10) if a.get("browseId")]
    artists = [
        {"browseId": a.get("browseId"), "name": a.get("artist") or a.get("title") or "", "thumb": big(a.get("thumbnails"))}
        for a in m.search(q, filter="artists", limit=6)
        if a.get("browseId")
    ]
    return {"songs": songs, "albums": albums, "artists": artists}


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


def cmd_stream(video_id):
    info = ydl().extract_info(f"https://music.youtube.com/watch?v={video_id}", download=False)
    return {
        "url": info["url"],
        "format": info.get("format_id"),
        "abr": info.get("abr"),
        "duration": info.get("duration"),
        "headers": info.get("http_headers") or {},
    }


STREAM_QUALITY = "251/140/bestaudio"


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
    with_login(options)
    with yt_dlp.YoutubeDL(with_runtime(options)) as y:
        info = y.extract_info(f"https://music.youtube.com/watch?v={vid}", download=True)
        return {"path": y.prepare_filename(info)}


_albums = {}


def album_of(browse_id):
    if browse_id not in _albums:
        _albums[browse_id] = ytm().get_album(browse_id)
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


def album_track(vid):
    """What to download for vid: the song itself, or for a music video the
    album version of the same song when YouTube Music has one (videos can
    have intros, skits and a widescreen thumbnail for a cover)."""
    t = ytm().get_watch_playlist(videoId=vid, limit=1)["tracks"][0]
    if t.get("videoType") in (None, "MUSIC_VIDEO_TYPE_ATV"):
        return t
    other = t.get("counterpart") or {}
    if other.get("videoType") == "MUSIC_VIDEO_TYPE_ATV" and re.fullmatch(r"[A-Za-z0-9_-]{1,64}", other.get("videoId") or ""):
        return ytm().get_watch_playlist(videoId=other["videoId"], limit=1)["tracks"][0]
    title = plain_title(t.get("title"))
    artists = [a.get("name") for a in t.get("artists") or [] if a.get("name")]
    if not title or not artists:
        return t
    wanted = {a.lower() for a in artists}
    length = seconds(t.get("length"))
    # The same title by one of the same artists; the closest length wins.
    matches = [
        s
        for s in ytm().search(f"{title} {artists[0]}", filter="songs", limit=10)
        if s.get("videoId")
        and plain_title(s.get("title")) == title
        and wanted & {(a.get("name") or "").lower() for a in s.get("artists") or []}
    ]
    if not matches:
        return t
    best = min(matches, key=lambda s: abs((s.get("duration_seconds") or 0) - (length or 0)))
    return ytm().get_watch_playlist(videoId=best["videoId"], limit=1)["tracks"][0]


def lyrics_of(vid):
    """YouTube Music's lyrics for a song: {"lrc", "synced"} or None. Timed
    lyrics become LRC ("♪" marks an instrumental break)."""
    lid = public().get_watch_playlist(videoId=vid, limit=1).get("lyrics")
    found = public().get_lyrics(lid, timestamps=True) if lid else None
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


def cmd_download(arg):
    """Download one song, tagged and with its cover, into arg["dir"]; Raag
    moves it into the library afterwards. AAC: 256 kbps (itag 141) when
    signed in to an account that has it, else 128 kbps (itag 140)."""
    vid, out = arg["videoId"], arg["dir"]
    if not re.fullmatch(r"[A-Za-z0-9_-]{1,64}", vid):
        raise ValueError("not a YouTube Music song")
    asked = vid
    t = album_track(vid)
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
        a = album_of(album["id"])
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
    with_login(options)
    with yt_dlp.YoutubeDL(with_runtime(options)) as y:
        info = y.extract_info(f"https://music.youtube.com/watch?v={vid}", download=True)
        path = y.prepare_filename(info)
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
    return dict(meta, path=path, lyrics=lyrics)


COMMANDS = {
    "search": lambda r: cmd_search(r["arg"]),
    "album": lambda r: cmd_album(r["arg"]),
    "artist": lambda r: cmd_artist(r["arg"]),
    "liked": lambda r: cmd_liked(),
    "playlists": lambda r: cmd_playlists(),
    "playlist": lambda r: cmd_playlist(r["arg"]),
    "stream": lambda r: cmd_stream(r["arg"]),
    "download": lambda r: cmd_download(r["arg"]),
    "fetch": lambda r: cmd_fetch(r["arg"]),
    "lyrics": lambda r: cmd_lyrics(r["arg"]),
    "check": lambda r: cmd_check(),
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
