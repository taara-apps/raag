#!/usr/bin/env bash
# Try a release's RPM and deb on clean systems, in podman containers: install
# with nothing optional, play a song of every format through a sound server,
# press the dock's buttons, ask as GNOME search does, and uninstall.
#
#   scripts/check-packages.sh <folder> [system…]
#
# <folder> is what scripts/make-release.sh made. The systems are images, by
# default the oldest and newest each package is for. Two that are too old are
# tried as well: they have to refuse, and say why.
set -euo pipefail
cd "$(dirname "$0")/.."
[ $# -ge 1 ] || { sed -n '2,12p' "$0"; exit 2; }
out=$(realpath "$1"); shift
systems=("$@")
[ $# -gt 0 ] || systems=(registry.fedoraproject.org/fedora:43 registry.fedoraproject.org/fedora:45 docker.io/library/ubuntu:26.04 docker.io/library/debian:testing)
work=$(mktemp -d -p "${TMPDIR:-/var/tmp}")
trap 'rm -rf "$work"' EXIT
mkdir "$work/songs"
i=0
for kind in "mp3 -c:a libmp3lame" "m4a -c:a aac" "flac -c:a flac" "ogg -c:a libvorbis" "opus -c:a libopus" "wav -c:a pcm_s16le"; do
  i=$((i + 1))
  # shellcheck disable=SC2086
  ffmpeg -v error -f lavfi -i "sine=frequency=$((220 + i * 60)):duration=20" -metadata title="tone-${kind%% *}" -ac 2 ${kind#* } "$work/songs/tone-${kind%% *}.${kind%% *}"
done

inside='
set -e
log() { "$@" >/tmp/log 2>&1 || { tail -25 /tmp/log; echo "  FAIL $*"; exit 1; }; }
if command -v dnf >/dev/null; then
  add() { log dnf install -y --setopt=install_weak_deps=False "$@"; }
  remove() { log dnf remove -y raag; }
  pkg=$(ls /release/raag-*.rpm)
  extra="weston dbus-daemon pipewire-pulseaudio"
  py="python3 python3-gobject-base"
else
  export DEBIAN_FRONTEND=noninteractive
  add() { log apt-get install -y --no-install-recommends "$@"; }
  remove() { log apt-get purge -y raag; }
  pkg=$(ls /release/raag-*.deb)
  log apt-get update
  extra="weston dbus-daemon"
  py="python3 python3-gi"
fi
add "$pkg"
echo "  ok   installs"
export LC_ALL=C.UTF-8
add $py  # for the checks: Raag needs none
python3 /aux/try-inside.py before || failed=1
add $extra pipewire wireplumber $(command -v dnf >/dev/null || echo pipewire-pulse)
export XDG_RUNTIME_DIR=/tmp/run HOME=/tmp/home; mkdir -p -m 700 /tmp/run /tmp/home/Music
cp /songs/* /tmp/home/Music
dbus-run-session -- bash -c "
  weston --backend=headless --width=1200 --height=800 --socket=wl >/tmp/weston.log 2>&1 &
  pipewire >/dev/null 2>&1 & sleep 1; wireplumber >/dev/null 2>&1 & pipewire-pulse >/dev/null 2>&1 &
  sleep 3
  pactl load-module module-null-sink sink_name=quiet >/dev/null && pactl set-default-sink quiet
  export WAYLAND_DISPLAY=wl GDK_BACKEND=wayland GSK_RENDERER=cairo
  dbus-update-activation-environment WAYLAND_DISPLAY GDK_BACKEND GSK_RENDERER
  python3 /aux/try-inside.py playing" 2>/tmp/session.log || { failed=1; tail -5 /tmp/session.log; }
remove
left=$(find /usr /etc -path "*[Rr]aag*" -not -path "/usr/share/doc/*" 2>/dev/null | head)
[ -z "$left" ] && echo "  ok   uninstalls without a trace" || { echo "  FAIL left behind: $left"; failed=1; }
exit ${failed:-0}'

mounts=(-v "$out:/release:ro" -v "$work/songs:/songs:ro" -v "$PWD/build-aux/packages/try-inside.py:/aux/try-inside.py:ro")
failed=0
for system in "${systems[@]}"; do
  echo "$system"
  podman run --rm --security-opt label=disable "${mounts[@]}" "$system" bash -c "$inside" || failed=1
done
if [ $# -eq 0 ]; then
  for system in docker.io/library/debian:trixie docker.io/library/ubuntu:24.04; do
    echo "$system (too old: has to refuse)"
    said=$(podman run --rm --security-opt label=disable "${mounts[@]}" "$system" bash -c 'apt-get update >/dev/null 2>&1; apt-get install -y /release/raag-*.deb 2>&1; dpkg -s raag >/dev/null 2>&1 && echo INSTALLED; true')
    if grep -qE "Depends:? .*\\(>= " <<<"$said" && ! grep -q INSTALLED <<<"$said"; then echo "  ok   refuses"; else echo "  FAIL"; tail -5 <<<"$said"; failed=1; fi
  done
fi
[ "$failed" = 0 ] && echo "The packages work." || { echo "Something needs a look." >&2; exit 1; }
