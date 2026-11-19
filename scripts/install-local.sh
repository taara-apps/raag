#!/usr/bin/env bash
# Build Raag and install it for the current user (~/.local), so it shows up
# in the GNOME app grid and its media controls get the right icon.
#
# Before building it looks for what's already there: an earlier install
# (then this is an update), leftovers from when the app was called Cadence
# (removed), other copies of Raag that could be started instead (reported),
# and libraries too old to build with. Remove it with uninstall-local.sh.
set -euo pipefail
cd "$(dirname "$0")/.."

id=io.github.taara_apps.Raag
bin="$HOME/.local/bin/raag"
share="$HOME/.local/share"
note() { echo "  • $*"; }
more() { echo "    $*"; }

echo "Checking for an existing install…"
found=0

# 1. An earlier install from this script: this run updates it.
if [ -e "$bin" ]; then
  note "Raag is installed in ~/.local (from $(date -r "$bin" '+%-d %B %Y')); it will be updated."
  found=1
fi

# 2. The app's install from when it was called Cadence.
old=()
for f in "$HOME/.local/bin/cadence" \
  "$share/applications/io.github.nave.Cadence.desktop" \
  "$share/metainfo/io.github.nave.Cadence.metainfo.xml" \
  "$share/icons/hicolor/scalable/apps/io.github.nave.Cadence.svg"; do
  [ -e "$f" ] && old+=("$f")
done
if [ "${#old[@]}" -gt 0 ]; then
  note "Found the old Cadence app; it will be removed."
  found=1
fi
for dir in "$share/cadence" "$HOME/.cache/cadence"; do
  [ -d "$dir" ] || continue
  new="${dir%cadence}raag"
  if [ -d "$new" ]; then
    note "An old Cadence library is still in $dir. Raag uses $new,"
    more "so it isn't needed; delete it once you're sure: rm -r '$dir'"
  else
    note "Your Cadence library in $dir moves to $new when Raag first starts."
  fi
  found=1
done

# 3. Other copies of Raag that could start instead of this one.
for other in "$HOME/.cargo/bin/raag" /usr/local/bin/raag /usr/bin/raag; do
  if [ -e "$other" ]; then
    note "Another Raag is installed at $other. The app grid will start this install;"
    more "in a terminal, \`raag\` runs whichever comes first on your PATH."
    found=1
  fi
done
if command -v flatpak >/dev/null 2>&1; then
  for app in "$id" "$id.Devel"; do
    if flatpak info "$app" >/dev/null 2>&1; then
      note "Raag is also installed as a Flatpak ($app). Both will show in the app grid;"
      more "remove one with: flatpak uninstall $app"
      found=1
    fi
  done
fi
[ "$found" = 0 ] && note "None found; this is a fresh install."

# 4. Can this computer build it? Say so plainly instead of failing deep in
#    the build.
missing=()
command -v cargo >/dev/null 2>&1 || missing+=("Rust (cargo), 1.96 or later: https://rustup.rs")
command -v glib-compile-schemas >/dev/null 2>&1 || missing+=("glib-compile-schemas")
command -v blueprint-compiler >/dev/null 2>&1 || missing+=("blueprint-compiler")
if command -v pkg-config >/dev/null 2>&1; then
  pkg-config --atleast-version=4.16 gtk4 || missing+=("GTK 4.16 or later (development files)")
  pkg-config --atleast-version=1.8 libadwaita-1 || missing+=("libadwaita 1.8 or later (development files)")
  pkg-config --exists gstreamer-1.0 || missing+=("GStreamer (development files)")
else
  missing+=("pkg-config")
fi
if [ "${#missing[@]}" -gt 0 ]; then
  echo "Can't build Raag yet. Missing or too old:" >&2
  printf '  • %s\n' "${missing[@]}" >&2
  echo "See \"Install and run\" in README.md for your distro's packages." >&2
  exit 1
fi

echo "Building…"
cargo build --release

echo "Installing…"
install -Dm755 target/release/raag "$bin"
# The launcher starts this install by its full path, so it works even when
# ~/.local/bin isn't on PATH and never starts another copy by mistake.
mkdir -p "$share/applications"
sed -e "s|@APP_ID@|$id|g" -e "s|^Exec=raag|Exec=\"$bin\"|" "data/$id.desktop.in" > "$share/applications/$id.desktop"
chmod 644 "$share/applications/$id.desktop"
mkdir -p "$share/metainfo"
sed "s|@APP_ID@|$id|g" "data/$id.metainfo.xml.in" > "$share/metainfo/$id.metainfo.xml"
install -Dm644 "data/icons/hicolor/scalable/apps/$id.svg" "$share/icons/hicolor/scalable/apps/$id.svg"
install -Dm644 "data/icons/hicolor/symbolic/apps/$id-symbolic.svg" "$share/icons/hicolor/symbolic/apps/$id-symbolic.svg"
# Settings schema (so `gsettings` knows Raag's settings).
install -Dm644 "data/$id.gschema.xml" "$share/glib-2.0/schemas/$id.gschema.xml"
glib-compile-schemas "$share/glib-2.0/schemas"
if [ "${#old[@]}" -gt 0 ]; then
  rm -f "${old[@]}"
  echo "Removed the old Cadence app."
fi
gtk-update-icon-cache -q -t "$share/icons/hicolor" 2>/dev/null || true
update-desktop-database -q "$share/applications" 2>/dev/null || true

echo "Installed. Open Raag from Activities, or run: $bin"
case ":$PATH:" in
  *":$HOME/.local/bin:"*) ;;
  *) echo "(~/.local/bin isn't on your PATH, so in a terminal use the full path above.)" ;;
esac
if pgrep -x raag >/dev/null 2>&1; then
  echo "Raag is running; quit and reopen it to use the new version."
fi
