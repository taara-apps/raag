#!/usr/bin/env bash
# Install the ready-built Raag for the current user (~/.local), so it shows
# up in the app grid. No sudo needed. Remove it again with ./uninstall.sh.
#
# This is the install.sh inside a release's raag-<version>-<arch>-linux.tar.gz;
# to build and install from source, use scripts/install-local.sh instead.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"

id=io.github.taara_apps.Raag
bin="$HOME/.local/bin/raag"
share="$HOME/.local/share"
note() { echo "  • $*"; }
more() { echo "    $*"; }

# 1. Can it run here? Raag uses the GTK, libadwaita and GStreamer that
#    come with the system: they have to be there, and new enough.
problems=()
while read -r line; do
  problems+=("$line")
done < <(ldd "$here/raag" 2>&1 | grep -E "not found" | sed 's/^[[:space:]]*//' || true)
adw=$(ldd "$here/raag" 2>/dev/null | sed -n 's/.*libadwaita-1\.so[^ ]* => \([^ ]*\).*/\1/p' | head -1)
# AdwShortcutsDialog arrived in libadwaita 1.8 (GNOME 49).
if [ -n "$adw" ] && [ -e "$adw" ] && ! grep -q -a adw_shortcuts_dialog_new "$adw"; then
  problems+=("libadwaita is older than 1.8 (GNOME 49)")
fi
command -v glib-compile-schemas >/dev/null 2>&1 || problems+=("glib-compile-schemas (Debian and Ubuntu: libglib2.0-bin)")
if [ "${#problems[@]}" -gt 0 ]; then
  echo "Raag can't run on this system yet:" >&2
  printf '  • %s\n' "${problems[@]}" >&2
  echo "It needs a distro with GNOME 49 or later; see \"Install and run\" in README.md." >&2
  exit 1
fi

# 2. What's there already.
echo "Checking for an existing install…"
found=0
if [ -e "$bin" ]; then
  note "Raag is installed in ~/.local (from $(date -r "$bin" '+%-d %B %Y')); it will be replaced by this one."
  found=1
fi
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

# 3. Install.
echo "Installing…"
install -Dm755 "$here/raag" "$bin"
# The launcher starts this install by its full path, so it works even when
# ~/.local/bin isn't on PATH and never starts another copy by mistake.
mkdir -p "$share/applications"
sed "s|^Exec=raag|Exec=\"$bin\"|" "$here/share/applications/$id.desktop" > "$share/applications/$id.desktop"
chmod 644 "$share/applications/$id.desktop"
install -Dm644 "$here/share/metainfo/$id.metainfo.xml" "$share/metainfo/$id.metainfo.xml"
install -Dm644 "$here/share/icons/hicolor/scalable/apps/$id.svg" "$share/icons/hicolor/scalable/apps/$id.svg"
install -Dm644 "$here/share/icons/hicolor/symbolic/apps/$id-symbolic.svg" "$share/icons/hicolor/symbolic/apps/$id-symbolic.svg"
install -Dm644 "$here/share/glib-2.0/schemas/$id.gschema.xml" "$share/glib-2.0/schemas/$id.gschema.xml"
glib-compile-schemas "$share/glib-2.0/schemas"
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
