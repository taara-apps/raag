#!/usr/bin/env bash
# Remove Raag from ~/.local (installed by install-local.sh or a release's install.sh).
#
#   scripts/uninstall-local.sh                 remove the app; keep your library,
#                                              listening history and settings
#   scripts/uninstall-local.sh --purge         also delete those (asks first)
#   scripts/uninstall-local.sh --purge --yes   ... without asking
#
# Your music files are never touched.
set -euo pipefail

purge=0
yes=0
for arg in "$@"; do
  case "$arg" in
    --purge) purge=1 ;;
    -y | --yes) yes=1 ;;
    -h | --help) sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "Unknown option: $arg (try --help)" >&2; exit 2 ;;
  esac
done

id=io.github.taara_apps.Raag
local_share="$HOME/.local/share"           # where install-local.sh puts things
schemas="$local_share/glib-2.0/schemas"
data="${XDG_DATA_HOME:-$HOME/.local/share}/raag"   # where Raag keeps its library
cache="${XDG_CACHE_HOME:-$HOME/.cache}/raag"

if pgrep -x raag >/dev/null 2>&1; then
  if [ "$purge" = 1 ]; then
    echo "Raag is running. Quit it first (in the app menu, or: pkill -x raag)." >&2
    exit 1
  fi
  echo "Raag is running; it keeps working until you quit it."
fi

if [ "$purge" = 1 ] && [ "$yes" = 0 ]; then
  echo "This also deletes Raag's library, listening history, favourites,"
  echo "playlists, lyrics cache and settings:"
  echo "  $data"
  echo "  $cache"
  echo "Your music files are not touched. Old song files kept by Upgrade Audio"
  echo "Quality ($data/originals) are kept too, as they are your music;"
  echo "delete that folder yourself if you want them gone."
  read -r -p "Delete them? [y/N] " answer
  case "$answer" in
    [yY] | [yY][eE][sS]) ;;
    *) echo "Nothing was removed."; exit 0 ;;
  esac
fi

removed=0
remove() {
  if [ -e "$1" ]; then
    rm -rf -- "$1"
    echo "Removed $1"
    removed=$((removed + 1))
  fi
}

# Settings go first: gsettings can only reset them while the schema is
# still installed.
if [ "$purge" = 1 ] && gsettings list-keys "$id" >/dev/null 2>&1; then
  gsettings reset-recursively "$id"
  echo "Reset Raag's settings"
fi

remove "$HOME/.local/bin/raag"
remove "$local_share/applications/$id.desktop"
remove "$local_share/metainfo/$id.metainfo.xml"
remove "$local_share/icons/hicolor/scalable/apps/$id.svg"
remove "$local_share/icons/hicolor/symbolic/apps/$id-symbolic.svg"
remove "$schemas/$id.gschema.xml"
remove "$local_share/gnome-shell/search-providers/$id.search-provider.ini"
remove "$local_share/dbus-1/services/$id.service"
# What versions before 0.4 set up.
for old in youtube-env youtube-tools youtube-cookies.txt; do remove "$data/$old"; done

# Recompile the other apps' schemas. With none left, glib-compile-schemas
# does nothing and would leave Raag in the compiled file, so delete that.
if [ -d "$schemas" ]; then
  if compgen -G "$schemas/*.gschema.xml" >/dev/null; then
    glib-compile-schemas "$schemas"
  else
    rm -f "$schemas/gschemas.compiled"
  fi
fi

gtk-update-icon-cache -q -t "$local_share/icons/hicolor" 2>/dev/null || true
update-desktop-database -q "$local_share/applications" 2>/dev/null || true

if [ "$purge" = 1 ]; then
  # Everything of Raag's except the old song files Upgrade Audio Quality
  # kept: those are audio, not data to throw away with a purge.
  if [ -d "$data/originals" ]; then
    find "$data" -mindepth 1 -maxdepth 1 ! -name originals -exec rm -rf -- {} +
    echo "Kept $data/originals (your old song files)"
    removed=$((removed + 1))
  else
    remove "$data"
  fi
  remove "$cache"
fi

if [ "$removed" = 0 ]; then
  echo "Raag isn't installed in ~/.local; nothing to remove."
elif [ "$purge" = 1 ]; then
  echo "Raag is uninstalled, with its library and settings."
else
  echo "Raag is uninstalled. Your library and settings are kept in $data;"
  echo "run with --purge to delete them too."
fi
