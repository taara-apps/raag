"""Two-finger touchpad scrolls on each page Raag announces (see
scroll_test in src/debug.rs), through mutter's remote desktop interface."""
import re, sys, time
import gi
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib
log = sys.argv[1]
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
rd = Gio.DBusProxy.new_sync(bus, 0, None, 'org.gnome.Mutter.RemoteDesktop', '/org/gnome/Mutter/RemoteDesktop', 'org.gnome.Mutter.RemoteDesktop')
path = rd.call_sync('CreateSession', None, 0, -1).unpack()[0]
s = Gio.DBusProxy.new_sync(bus, 0, None, 'org.gnome.Mutter.RemoteDesktop', path, 'org.gnome.Mutter.RemoteDesktop.Session')
s.call_sync('Start', None, 0, -1)
FINISH, FINGER = 1, 4
def call(m, sig, args): s.call_sync(m, GLib.Variant(sig, args), 0, -1)
def move_to(x, y):
    call('NotifyPointerMotionRelative', '(dd)', (-5000.0, -5000.0)); time.sleep(0.05)
    call('NotifyPointerMotionRelative', '(dd)', (float(x), float(y))); time.sleep(0.2)
def swipe(dy, steps, dt=0.008):
    # Like a touchpad: small deltas ~120 times a second, then lift (coasting).
    for _ in range(steps):
        call('NotifyPointerAxis', '(ddu)', (0.0, float(dy), FINGER)); time.sleep(dt)
    call('NotifyPointerAxis', '(ddu)', (0.0, 0.0, FINGER | FINISH))
seen = set()
while True:
    text = open(log).read()
    for page in re.findall(r"scroll: ready (\w+)", text):
        if page in seen: continue
        seen.add(page)
        move_to(800, 450)             # over the content
        swipe(12, 90)                # scroll down for ~0.9 s
        time.sleep(0.4)
        swipe(-14, 50, 0.006)        # quicker flick back up, then coast
    if "scroll: done" in text: break
    time.sleep(0.1)
