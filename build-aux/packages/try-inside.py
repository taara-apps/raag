"""Runs inside a clean container, after Raag was installed from its package
(see scripts/check-packages.sh). Uses what the package asked for and nothing
else. Prints a line for each thing tried; exits 1 when any failed."""

import json
import os
import pathlib
import subprocess
import sys
import time

bad = 0


def say(ok, what, more=""):
    global bad
    bad += not ok
    print(f"  {'ok  ' if ok else 'FAIL'} {what}{': ' + str(more) if more else ''}", flush=True)


def before():
    """Without anything but the package's own requirements."""
    out = subprocess.run(["ldd", "/usr/bin/raag"], capture_output=True, text=True).stdout
    say("not found" not in out, "every library is there", [x for x in out.splitlines() if "not found" in x] or "")
    kind = pathlib.Path("/usr/lib/raag/package").read_text().strip()
    say(kind in ("rpm", "deb"), "knows its package", kind)
    for f in ("glib-2.0/schemas/gschemas.compiled",):
        say(b"taara_apps.Raag" in pathlib.Path("/usr/share", f).read_bytes(), "settings are set up")
    for tool in ("pactl", "pw-dump"):
        say(any(os.access(f"{d}/{tool}", os.X_OK) for d in os.environ["PATH"].split(":")), tool)
    env = dict(os.environ, RAAG_JS_RUNTIME="quickjs", RAAG_JS_PATH="/usr/lib/raag/bin/qjs",
               RAAG_BUNDLE_DIR="/usr/lib/raag/python")
    asked = '{"id":1,"cmd":"check"}\n{"id":2,"cmd":"version"}\n'
    r = subprocess.run(["/usr/bin/python3", "-I", "-X", "pycache_prefix=/tmp/pyc", "/aux/ytmusic_helper.py"],
                       input=asked, env=env, capture_output=True, text=True)
    lines = [json.loads(x) for x in r.stdout.splitlines()]
    say(len(lines) == 2 and lines[0].get("data") == [], "YouTube Music's tools", (lines or [r.stderr[-300:]])[0].get("data") if lines else r.stderr[-300:])
    say(len(lines) == 2 and lines[1]["ok"], "yt-dlp", lines[1].get("data") if len(lines) == 2 else "")
    js = subprocess.run(["/usr/lib/raag/bin/qjs", "-e", "console.log(6*7)"], capture_output=True, text=True).stdout.strip()
    say(js == "42", "QuickJS runs", js)


def playing():
    """In a session with a screen and a sound server: play every format."""
    from gi.repository import Gio, GLib
    # What the welcome page does when its button is pressed.
    Gio.Settings.new("io.github.taara_apps.Raag").set_strv("library-folders", [os.environ["HOME"] + "/Music"])
    Gio.Settings.sync()
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    app = "io.github.taara_apps.Raag"
    name = "org.mpris.MediaPlayer2." + app

    def prop(key):
        try:
            return bus.call_sync(name, "/org/mpris/MediaPlayer2", "org.freedesktop.DBus.Properties", "Get",
                                 GLib.Variant("(ss)", ("org.mpris.MediaPlayer2.Player", key)), None, 0, 2000, None).unpack()[0]
        except GLib.Error:
            return None

    def wait(what, seconds=15):
        until = time.time() + seconds
        while time.time() < until:
            if what():
                return True
            time.sleep(0.2)
        return False

    log = open("/tmp/raag.log", "w")
    raag = subprocess.Popen(["raag"], stdout=log, stderr=log)
    say(wait(lambda: prop("PlaybackStatus")), "Raag opens")
    time.sleep(4)  # the first scan
    for song in sorted(pathlib.Path(os.environ["HOME"], "Music").iterdir()):
        subprocess.run(["raag", str(song)], stdout=log, stderr=log, timeout=20)
        heard = wait(lambda: song.stem in str((prop("Metadata") or {}).get("xesam:title"))
                     and prop("PlaybackStatus") == "Playing" and (prop("Position") or 0) > 400_000, 12)
        say(heard, f"plays {song.suffix[1:]}", "" if heard else [prop("PlaybackStatus"), prop("Position"), prop("Metadata")])
    for action, want in (("play-pause", "Paused"), ("shuffle", "Playing"), ("next", "Playing"), ("search", "Playing")):
        code = subprocess.run(["raag", "--do", action], stdout=log, stderr=log, timeout=20).returncode
        say(code == 0 and wait(lambda: prop("PlaybackStatus") == want, 5), f"dock: {action}")
    say(raag.poll() is None, "still running")
    bus.call_sync(app, "/" + app.replace(".", "/"), "org.gtk.Actions", "Activate",
                  GLib.Variant("(sava{sv})", ("quit", [], {})), None, 0, 3000, None)
    try:
        say(raag.wait(10) == 0, "closes cleanly", raag.returncode)
    except subprocess.TimeoutExpired:
        say(False, "closes cleanly")
        raag.kill()
    # GNOME search starts it like this, with no window.
    r = bus.call_sync(app, "/io/github/taara_apps/Raag/SearchProvider", "org.gnome.Shell.SearchProvider2",
                      "GetInitialResultSet", GLib.Variant("(as)", (["tone"],)), None, 0, 25000, None).unpack()
    say(len(r[0]) > 0, "answers GNOME search from closed", f"{len(r[0])} found")
    text = open("/tmp/raag.log").read()
    trouble = [x for x in text.splitlines() if any(w in x for w in ("CRITICAL", "panick", "playback error", "can't start"))]
    say(not trouble, "nothing went wrong in its log", trouble[:4] or "")


{"before": before, "playing": playing}[sys.argv[1]]()
sys.exit(bad > 0)
