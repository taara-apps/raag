"""Sends two-finger swipes to Raag in a headless mutter (see headless-test.sh)."""
import sys
import time

import gi
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib

log = sys.argv[1]
while 'gesture: ready' not in open(log).read():
    time.sleep(0.3)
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
def swipe(dx, dy, steps, dt=0.012):
    for _ in range(steps):
        call('NotifyPointerAxis', '(ddu)', (float(dx), float(dy), FINGER)); time.sleep(dt)
    call('NotifyPointerAxis', '(ddu)', (0.0, 0.0, FINGER | FINISH))
def step(name):
    print(f"step {time.time():.2f}: {name}", flush=True)
step("swipe back on album page"); move_to(800, 400); swipe(-25, 0, 18); time.sleep(1.5)
step("swipe up on player bar"); move_to(640, 770); swipe(0, 25, 18); time.sleep(1.5)
step("swipe down on now playing cover"); move_to(250, 330); swipe(0, -25, 18); time.sleep(1.5)
step("short slow drag up on bar (should fall back)"); move_to(640, 770); swipe(0, 3, 25, 0.03); time.sleep(1.5)
step("swipe left on bar (next song)"); move_to(640, 770); swipe(20, 0, 12); time.sleep(1.5)
step("swipe right on bar (previous)"); move_to(640, 770); swipe(-20, 0, 12); time.sleep(1.5)
step("open again, then scroll through the queue (should stay open)"); move_to(640, 770); swipe(0, 25, 18); time.sleep(1.5)
move_to(950, 400); swipe(0, 25, 18); time.sleep(1.5)
step("done")
