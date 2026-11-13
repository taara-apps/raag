"""Drags Up Next and playlist rows in a headless mutter (see headless-test.sh)."""
import re, sys, time
import gi
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib
log = sys.argv[1]
def wait_for(tag):
    while True:
        m = re.search(tag + r" (\S+)", open(log).read())
        if m: return {int(k): tuple(map(float, v.split(','))) for k, v in (r.split(':') for r in m.group(1).split(';'))}
        time.sleep(0.3)
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
rd = Gio.DBusProxy.new_sync(bus, 0, None, 'org.gnome.Mutter.RemoteDesktop', '/org/gnome/Mutter/RemoteDesktop', 'org.gnome.Mutter.RemoteDesktop')
path = rd.call_sync('CreateSession', None, 0, -1).unpack()[0]
s = Gio.DBusProxy.new_sync(bus, 0, None, 'org.gnome.Mutter.RemoteDesktop', path, 'org.gnome.Mutter.RemoteDesktop.Session')
s.call_sync('Start', None, 0, -1)
pos = [0.0, 0.0]
def call(m, sig, args): s.call_sync(m, GLib.Variant(sig, args), 0, -1)
def home():
    call('NotifyPointerMotionRelative', '(dd)', (-5000.0, -5000.0)); pos[0] = pos[1] = 0.0; time.sleep(0.05)
def move_to(x, y, steps=1, dt=0.0):
    for i in range(1, steps + 1):
        tx, ty = pos[0] + (x - pos[0]) / (steps - i + 1), pos[1] + (y - pos[1]) / (steps - i + 1)
        call('NotifyPointerMotionRelative', '(dd)', (tx - pos[0], ty - pos[1])); pos[0], pos[1] = tx, ty
        time.sleep(dt)
def button(down): call('NotifyPointerButton', '(ib)', (272, down))
def drag(rows, frm, to, below):
    x, y, w, h = rows[frm]
    tx, ty, tw, th = rows[to]
    home(); move_to(x + w * 0.45, y + h / 2); time.sleep(0.3)
    button(True); time.sleep(0.15)
    move_to(x + w * 0.45, y + h / 2 + 12, 6, 0.02)
    move_to(tx + tw * 0.45, ty + th * (0.78 if below else 0.22), 25, 0.02); time.sleep(0.3)
    button(False); time.sleep(1.2)
q = wait_for("dnd: queue rows")
print(f"step {time.time():.2f}: drag queue row 2 below row 5", flush=True)
drag(q, 2, 5, True)
p = wait_for("dnd: playlist rows")
print(f"step {time.time():.2f}: drag playlist row 4 above row 0", flush=True)
drag(p, 4, 0, False)
print("step done", flush=True)
