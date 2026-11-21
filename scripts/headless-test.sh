#!/usr/bin/env bash
# Run Raag in a private, headless GNOME session (its own mutter and
# D-Bus, so it never touches your desktop), muted, on a copy of the library
# database. Real compositor, real GPU, real animations.
#
#   scripts/headless-test.sh probe      frame pacing per page and for Now Playing
#   scripts/headless-test.sh gestures   touchpad swipes sent through mutter's
#                                       remote desktop interface
#   scripts/headless-test.sh dnd        drag rows in Up Next and a playlist
#   scripts/headless-test.sh seek       drag across the player bar's seek bar
#   scripts/headless-test.sh bench      startup time, CPU, memory and threads
#   scripts/headless-test.sh scroll     what a full-window restyle costs per
#                                       page, then two-finger scrolls on each
set -euo pipefail
cd "$(dirname "$0")/.."
mode="${1:-probe}"
cargo build --release --features devtools
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/data/raag" "$work/shots"
share="${XDG_DATA_HOME:-$HOME/.local/share}"
db="$share/raag/library.db"
[ -e "$db" ] || db="$share/cadence/library.db"   # not yet moved from the old name
sqlite3 "$db" ".backup $work/data/raag/library.db"

dbus-run-session -- bash -s "$work" "$PWD/target/release/raag" "$mode" "$PWD/scripts" <<'INNER'
work="$1"; app="$2"; mode="$3"; scripts="$4"
mutter --headless --virtual-monitor 1280x800@60 --wayland-display raag-test >"$work/mutter.log" 2>&1 &
m=$!
sleep 3
export XDG_DATA_HOME="$work/data" WAYLAND_DISPLAY=raag-test GDK_BACKEND=wayland RAAG_SNAPSHOT="$work/shots"
if [ "$mode" = bench ]; then
  RAAG_BENCH=1 timeout 300 "$app" 2>&1 | grep -E "^(mark|bench):"
  ls -l "$app" | awk '{printf "binary: %.1f MB\n", $5/1048576}'
elif [ "$mode" = dnd ]; then
  RAAG_DND_TEST=1 timeout 300 "$app" >"$work/app.log" 2>&1 &
  a=$!
  python3 "$scripts/dnd-driver.py" "$work/app.log"
  sleep 2
  kill "$a" 2>/dev/null || true
  grep -E "^dnd: .* order" "$work/app.log" | uniq
elif [ "$mode" = seek ]; then
  RAAG_SEEK_TEST=1 timeout 300 "$app" >"$work/app.log" 2>&1 &
  a=$!
  python3 "$scripts/seek-driver.py" "$work/app.log"
  sleep 3
  kill "$a" 2>/dev/null || true
  grep -E "^seek: " "$work/app.log" | uniq -c
elif [ "$mode" = scroll ]; then
  RAAG_SCROLL_TEST=1 RAAG_PROFILE=1 timeout 300 "$app" >"$work/app.log" 2>&1 &
  a=$!
  python3 "$scripts/scroll-driver.py" "$work/app.log"
  sleep 1
  kill "$a" 2>/dev/null || true
  grep -E "^(restyle|scroll:|tally)" "$work/app.log" | grep -v "slow:"
elif [ "$mode" = gestures ]; then
  RAAG_GESTURE_TEST=1 timeout 300 "$app" >"$work/app.log" 2>&1 &
  a=$!
  python3 "$scripts/gesture-driver.py" "$work/app.log"
  sleep 2
  kill "$a" 2>/dev/null || true
  grep -E "^state" "$work/app.log" | uniq -f2
else
  RAAG_PROFILE=1 timeout 300 "$app" 2>&1 | grep -E "^probe|^profile"
fi
kill "$m" 2>/dev/null || true
INNER
