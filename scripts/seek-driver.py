"""Drags across the player bar's seek bar in a headless mutter, with a
little vertical wobble as a hand would (see headless-test.sh)."""
import re, sys, time
import gi
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib
log = sys.argv[1]
while True:
    m = re.search(r"seek: bar (\S+)", open(log).read())
    if m:
        x, y, w, h = map(float, m.group(1).split(','))
        break
    time.sleep(0.3)
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
rd = Gio.DBusProxy.new_sync(bus, 0, None, 'org.gnome.Mutter.RemoteDesktop', '/org/gnome/Mutter/RemoteDesktop', 'org.gnome.Mutter.RemoteDesktop')
path = rd.call_sync('CreateSession', None, 0, -1).unpack()[0]
s = Gio.DBusProxy.new_sync(bus, 0, None, 'org.gnome.Mutter.RemoteDesktop', path, 'org.gnome.Mutter.RemoteDesktop.Session')
STREAM = None
try:
    sc = Gio.DBusProxy.new_sync(bus, 0, None, 'org.gnome.Mutter.ScreenCast', '/org/gnome/Mutter/ScreenCast', 'org.gnome.Mutter.ScreenCast')
    sid = s.get_cached_property('SessionId').unpack()
    spath = sc.call_sync('CreateSession', GLib.Variant('(a{sv})', ({'remote-desktop-session-id': GLib.Variant('s', sid)},)), 0, -1).unpack()[0]
    scs = Gio.DBusProxy.new_sync(bus, 0, None, 'org.gnome.Mutter.ScreenCast', spath, 'org.gnome.Mutter.ScreenCast.Session')
    STREAM = scs.call_sync('RecordMonitor', GLib.Variant('(sa{sv})', ('', {})), 0, -1).unpack()[0]
except Exception as e:
    print(f"step: no touch ({e})", flush=True)
s.call_sync('Start', None, 0, -1)
pos = [0.0, 0.0]
def call(m, sig, args): s.call_sync(m, GLib.Variant(sig, args), 0, -1)
def move_to(px, py, steps=1, dt=0.0):
    for i in range(1, steps + 1):
        tx = pos[0] + (px - pos[0]) / (steps - i + 1)
        ty = pos[1] + (py - pos[1]) / (steps - i + 1)
        call('NotifyPointerMotionRelative', '(dd)', (tx - pos[0], ty - pos[1])); pos[0], pos[1] = tx, ty
        time.sleep(dt)
call('NotifyPointerMotionRelative', '(dd)', (-5000.0, -5000.0)); time.sleep(0.05)
cy = y + h / 2
def mouse_scrub(name, drift):
    move_to(x + w * 0.2, cy); time.sleep(0.4)
    print(f"step {time.time():.2f}: {name} press", flush=True)
    call('NotifyPointerButton', '(ib)', (272, True)); time.sleep(0.1)
    for i in range(10):
        move_to(x + w * (0.2 + 0.05 * (i + 1)), cy + drift * (i + 1) / 10, 3, 0.02)
    time.sleep(0.2)
    print(f"step {time.time():.2f}: {name} release", flush=True)
    call('NotifyPointerButton', '(ib)', (272, False)); time.sleep(2.5)
def touch_scrub(name, drift):
    # Touch needs the stream's absolute coordinates: the virtual monitor's.
    print(f"step {time.time():.2f}: {name} down", flush=True)
    call('NotifyTouchDown', '(sudd)', (STREAM, 0, x + w * 0.2, cy)); time.sleep(0.1)
    for i in range(10):
        call('NotifyTouchMotion', '(sudd)', (STREAM, 0, x + w * (0.2 + 0.05 * (i + 1)), cy + drift * (i + 1) / 10))
        time.sleep(0.05)
    time.sleep(0.2)
    print(f"step {time.time():.2f}: {name} up", flush=True)
    call('NotifyTouchUp', '(u)', (0,)); time.sleep(2.5)
FINISH, FINGER = 1, 4
def touchpad_press_and_swipe(name, dy):
    """Press the touchpad on the knob and move with a second finger: GTK
    gets the held button and a two-finger scroll at once."""
    move_to(x + w * 0.3, cy); time.sleep(0.4)
    print(f"step {time.time():.2f}: {name} press", flush=True)
    call('NotifyPointerButton', '(ib)', (272, True)); time.sleep(0.1)
    for i in range(30):
        move_to(x + w * (0.3 + 0.01 * (i + 1)), cy, 1, 0)
        call('NotifyPointerAxis', '(ddu)', (0.0, float(dy), FINGER)); time.sleep(0.01)
    call('NotifyPointerAxis', '(ddu)', (0.0, 0.0, FINGER | FINISH)); time.sleep(0.2)
    print(f"step {time.time():.2f}: {name} release", flush=True)
    call('NotifyPointerButton', '(ib)', (272, False)); time.sleep(2.5)
for dy in (8.0, -8.0):
    touchpad_press_and_swipe(f"touchpad press + two-finger scroll dy={dy}", dy)
    print(f"step {time.time():.2f}: Escape", flush=True)
    call('NotifyKeyboardKeycode', '(ub)', (1, True)); call('NotifyKeyboardKeycode', '(ub)', (1, False)); time.sleep(2.5)
print("step done", flush=True)
