#!/usr/bin/env bash
# Build Raag and install it for the current user (~/.local), so it shows up
# in the GNOME app grid and its media controls get the right icon.
#
# Before building it looks for what's already there: an earlier install
# (then this is an update), leftovers from when the app was called Cadence
# (removed), other copies of Raag that could be started instead (reported),
# and libraries too old to build with. Remove it with uninstall-local.sh.
#
#   scripts/install-local.sh           check, build and install
#   scripts/install-local.sh --check   only check that this computer can build
#                                      and run Raag; changes nothing
#   scripts/install-local.sh --yes     take the default answer to every question:
#                                      update Raag if it is installed, and never
#                                      add a second copy
#   scripts/install-local.sh --no-youtube   skip setting up the YouTube Music tools
#
# It never uses sudo: when something is missing it prints the command for
# your distro and stops. A failed build keeps its output in a log file.
set -Eeuo pipefail
export LC_ALL=C
cd "$(dirname "$0")/.."

check_only=0
assume_yes=0
want_youtube=1
for arg in "$@"; do
  case "$arg" in
    --check) check_only=1 ;;
    -y | --yes) assume_yes=1 ;;
    --no-youtube) want_youtube=0 ;;
    -h | --help) sed -n '2,17p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "Unknown option: $arg (try --help)" >&2; exit 2 ;;
  esac
done
if [ "$(id -u)" = 0 ]; then
  echo "Run this as your own user, not as root: it installs into your home folder." >&2
  exit 1
fi

id=io.github.taara_apps.Raag
bin="$HOME/.local/bin/raag"
share="$HOME/.local/share"
note() { echo "  • $*"; }
more() { echo "    $*"; }
step="starting"
notes=()
pause_seconds=${RAAG_INSTALL_PAUSE:-12}

# ---- what the person sees when it ends, however it ends ----------------------
bar() { printf '%s\n' "────────────────────────────────────────────────────────────"; }

# Keep the message on screen for a while (a double-clicked or piped script's
# window would close at once). Enter skips the wait. Never waits without a
# terminal, with --yes, or when RAAG_INSTALL_PAUSE=0.
linger() {
  [ "$pause_seconds" -gt 0 ] 2>/dev/null || return 0
  [ -t 1 ] && [ -t 0 ] && [ "$assume_yes" != 1 ] || return 0
  local left=$pause_seconds
  while [ "$left" -gt 0 ]; do
    printf '\r  This window stays open for %2d more seconds. Press Enter to close now. ' "$left"
    if read -r -t 1 _; then break; fi
    left=$((left - 1))
  done
  printf '\n'
}

# Anything that goes wrong that this script didn't expect lands here, so the
# person always learns what was being done, what failed, and what to try.
on_error() {
  # A failure inside a $(...) is reported once, by the shell that ran it.
  [ "${BASHPID:-$$}" = "$$" ] || return 0
  local code=$1 line=$2 cmd=$3
  trap - ERR
  echo >&2
  bar >&2
  echo "The installation stopped: something went wrong." >&2
  bar >&2
  echo "  While:    $step" >&2
  echo "  Command:  $cmd   (line $line, exit code $code)" >&2
  echo >&2
  echo "What to try:" >&2
  echo "  • Read the message just above this box: it is the program's own explanation." >&2
  echo "  • Check there is free disk space (df -h ~) and that you can write to ~/.local." >&2
  echo "  • Run scripts/install-local.sh again; it is safe to repeat (it updates, never duplicates)." >&2
  echo "  • Still stuck? Open an issue at https://github.com/taara-apps/raag/issues" >&2
  echo "    and paste this box and the lines above it." >&2
  linger
  exit "$code"
}
trap 'on_error $? $LINENO "$BASH_COMMAND"' ERR

# What it all comes to.
finish() {
  echo
  bar
  if [ "${#notes[@]}" -eq 0 ]; then
    echo "Raag is installed, and everything it needs is in place."
  else
    echo "Raag is installed. ${#notes[@]} thing(s) to know about:"
    echo
    local n
    for n in "${notes[@]}"; do
      printf '  • %s\n' "${n%%$'\n'*}"
      case "$n" in *$'\n'*) printf '%s\n' "${n#*$'\n'}" | sed 's/^/      /' ;; esac
    done
  fi
  bar
  echo "Open Raag from Activities, or run: $bin"
  case ":$PATH:" in
    *":$HOME/.local/bin:"*) ;;
    *) echo "(~/.local/bin isn't on your PATH, so in a terminal use the full path above.)" ;;
  esac
  if pgrep -x raag >/dev/null 2>&1; then
    echo "Raag is running; quit and reopen it to use the new version."
  fi
  echo "To remove it again: scripts/uninstall-local.sh"
  linger
}


# 1. Can this computer build and run it? Say everything that's missing at
#    once, with the command for this distro, instead of failing deep in the
#    build. Blockers stop the install; warnings are things that will limit it.
version_ge() { [ "$(printf '%s\n%s\n' "$2" "$1" | sort -V | head -n1)" = "$2" ]; }

family=other
if [ -r /etc/os-release ]; then
  ids="$(. /etc/os-release; echo "${ID:-} ${ID_LIKE:-}")"
  for d in $ids; do
    case "$d" in
      fedora | rhel) family=fedora ;;
      debian | ubuntu) family=debian ;;
      arch) family=arch ;;
      opensuse* | suse) family=suse ;;
    esac
    [ "$family" != other ] && break
  done
fi

missing=()
warnings=()
if command -v cargo >/dev/null 2>&1 && command -v rustc >/dev/null 2>&1; then
  rust=$(rustc --version | sed -n 's/^rustc \([0-9][0-9.]*\).*/\1/p')
  version_ge "${rust:-0}" 1.96 || missing+=("Rust 1.96 or later (you have ${rust:-an unknown version}): https://rustup.rs")
else
  missing+=("Rust (cargo and rustc), 1.96 or later: https://rustup.rs")
fi
command -v cc >/dev/null 2>&1 || command -v gcc >/dev/null 2>&1 || missing+=("a C compiler (gcc)")
for tool in glib-compile-schemas glib-compile-resources blueprint-compiler; do
  command -v "$tool" >/dev/null 2>&1 || missing+=("$tool")
done
if command -v pkg-config >/dev/null 2>&1; then
  pkg-config --atleast-version=4.16 gtk4 2>/dev/null || missing+=("GTK 4.16 or later (development files)")
  pkg-config --atleast-version=1.8 libadwaita-1 2>/dev/null || missing+=("libadwaita 1.8 or later (development files)")
  pkg-config --exists gstreamer-1.0 2>/dev/null || missing+=("GStreamer (development files)")
else
  missing+=("pkg-config")
fi
if command -v gst-inspect-1.0 >/dev/null 2>&1; then
  # Without these Raag stops at start-up (gst-plugins-good).
  for el in playbin3 spectrum level audiopanorama scaletempo; do
    gst-inspect-1.0 --exists "$el" || { missing+=("the GStreamer good plugins (no \"$el\")"); break; }
  done
  gst-inspect-1.0 --exists avdec_aac ||
    warnings+=("the GStreamer libav plugin: without it .m4a songs (YouTube Music downloads) won't play")
fi
command -v pw-dump >/dev/null 2>&1 || command -v pactl >/dev/null 2>&1 ||
  warnings+=("pw-dump or pactl: the Audio Output panel can't list your outputs")
free_kb=$(df -Pk . 2>/dev/null | awk 'NR==2 {print $4}')
if [ -n "${free_kb:-}" ] && [ "$free_kb" -lt 4000000 ]; then
  warnings+=("less than 4 GB free here: the first build needs a few")
fi

if [ "${#missing[@]}" -gt 0 ]; then
  echo "Can't build Raag yet. Missing or too old:" >&2
  printf '  • %s\n' "${missing[@]}" >&2
  case "$family" in
    fedora) cmd="sudo dnf install git gcc rust cargo blueprint-compiler gtk4-devel libadwaita-devel gstreamer1-devel gstreamer1-plugins-base gstreamer1-plugins-good gstreamer1-plugin-libav pipewire-utils" ;;
    debian) cmd="sudo apt install git curl build-essential pkg-config blueprint-compiler libgtk-4-dev libadwaita-1-dev libgstreamer1.0-dev gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-libav gstreamer1.0-pulseaudio gstreamer1.0-tools libglib2.0-bin pipewire-bin" ;;
    arch) cmd="sudo pacman -S --needed git base-devel rust blueprint-compiler glib2-devel gtk4 libadwaita gstreamer gst-plugins-base gst-plugins-good gst-libav pipewire" ;;
    suse) cmd="sudo zypper install git gcc pkgconf rust cargo blueprint-compiler gtk4-devel libadwaita-devel gstreamer-devel gstreamer-plugins-base gstreamer-plugins-good gstreamer-plugins-libav glib2-tools pipewire-tools" ;;
    *) cmd="" ;;
  esac
  if [ -n "$cmd" ]; then
    echo "On your distro, this installs them (run it yourself; this script never uses sudo):" >&2
    echo "  $cmd" >&2
    echo "If Rust is the problem, use rustup instead: https://rustup.rs" >&2
  else
    echo "See \"Install and run\" in README.md for your distro's packages." >&2
  fi
  linger
  exit 1
fi
if [ "${#warnings[@]}" -gt 0 ]; then
  echo "Raag can be built, but note:"
  printf '  • %s\n' "${warnings[@]}"
  for w in "${warnings[@]}"; do notes+=("$w"); done
fi
if [ "$check_only" = 1 ]; then
  echo "This computer can build and run Raag."
  exit 0
fi

# Ask a yes/no question. Without a terminal, or with --yes, the default
# answer is taken.
ask() { # ask "question" y|n
  local answer
  if [ "$assume_yes" = 1 ] || [ ! -t 0 ]; then
    [ "$2" = y ] && return 0 || return 1
  fi
  read -r -p "$1 $([ "$2" = y ] && echo '[Y/n]' || echo '[y/N]') " answer
  case "$answer" in
    [yY] | [yY][eE][sS]) return 0 ;;
    [nN] | [nN][oO]) return 1 ;;
    *) [ "$2" = y ] && return 0 || return 1 ;;
  esac
}

step="looking for an existing install"
echo "Checking for an existing install…"
found=0
mine=0
others=()

# 1. An earlier install from this script: this run updates it.
if [ -e "$bin" ]; then
  note "Raag is installed in ~/.local (from $(date -r "$bin" '+%-d %B %Y'))."
  mine=1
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
    note "Raag is installed at $other."
    others+=("$other")
    found=1
  fi
done
if command -v flatpak >/dev/null 2>&1; then
  for app in "$id" "$id.Devel"; do
    if flatpak info "$app" >/dev/null 2>&1; then
      note "Raag is installed as a Flatpak ($app)."
      others+=("the Flatpak $app")
      found=1
    fi
  done
fi
[ "$found" = 0 ] && note "None found; this is a fresh install."

# Already have Raag? Then this is an update of that copy, or a choice to add
# a second one: never a second one by accident.
if [ "$mine" = 1 ]; then
  if ! ask "Update the Raag installed in ~/.local?" y; then
    echo "Nothing changed."
    exit 0
  fi
elif [ "${#others[@]}" -gt 0 ]; then
  echo "Raag is already installed:"
  printf '  • %s\n' "${others[@]}"
  echo "Installing here would add a second Raag next to it, with its own icon. To update the one"
  echo "you have, use whatever installed it (for a Flatpak: flatpak update)."
  if ! ask "Add a second copy anyway?" n; then
    echo "Nothing changed."
    exit 0
  fi
fi

echo "Building… (a few minutes the first time; the output is kept in a log)"
log="${XDG_CACHE_HOME:-$HOME/.cache}/raag-install.log"
mkdir -p "$(dirname "$log")"
step="building Raag (a few minutes the first time)"
if ! cargo build --release --locked 2>&1 | tee "$log"; then
  echo >&2
  echo "The build failed. Its full output is in: $log" >&2
  echo "If you ask for help, send the last 40 lines (tail -n 40 '$log')." >&2
  linger
  exit 1
fi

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
# GNOME Shell search: where the provider is, and how the Shell starts Raag
# to answer when it isn't running (as Meson installs them).
mkdir -p "$share/gnome-shell/search-providers" "$share/dbus-1/services"
sed "s|@APP_ID@|$id|g" "data/$id.search-provider.ini.in" > "$share/gnome-shell/search-providers/$id.search-provider.ini"
sed -e "s|@APP_ID@|$id|g" -e "s|@BINDIR@|$HOME/.local/bin|g" "data/$id.service.in" > "$share/dbus-1/services/$id.service"
chmod 644 "$share/gnome-shell/search-providers/$id.search-provider.ini" "$share/dbus-1/services/$id.service"
# Settings schema (so `gsettings` knows Raag's settings).
install -Dm644 "data/$id.gschema.xml" "$share/glib-2.0/schemas/$id.gschema.xml"
glib-compile-schemas "$share/glib-2.0/schemas"
if [ "${#old[@]}" -gt 0 ]; then
  rm -f "${old[@]}"
  echo "Removed the old Cadence app."
fi
gtk-update-icon-cache -q -t "$share/icons/hicolor" 2>/dev/null || true
update-desktop-database -q "$share/applications" 2>/dev/null || true

# YouTube Music tools: Raag's own private Python environment with ytmusicapi,
# yt-dlp and a JavaScript engine (Deno), so YouTube Music works without any
# further setup. Nothing outside ~/.local/share/raag is touched. Skipped with
# --no-youtube; a failure here never stops the install.
if [ "$want_youtube" = 1 ]; then
  env_dir="${XDG_DATA_HOME:-$share}/raag/youtube-env"
  echo "Setting up the YouTube Music tools (this downloads about 140 MB)…"
  if ! command -v python3 >/dev/null 2>&1; then
    note "python3 isn't installed, so YouTube Music is not set up. Install it (Fedora: sudo dnf install python3), then run this again."
  elif ! { python3 -m venv --clear "$env_dir" >/dev/null 2>&1 && "$env_dir/bin/python3" -m pip --version >/dev/null 2>&1; }; then
    note "Python can't make an environment here, so YouTube Music is not set up."
    more "Fedora: sudo dnf install python3-pip   Debian and Ubuntu: sudo apt install python3-venv"
    more "Then run this again."
    [ -z "${env_dir:-}" ] || find "$env_dir" -maxdepth 0 -type d -empty -delete 2>/dev/null || true
  elif "$env_dir/bin/python3" -m pip install --quiet --disable-pip-version-check ytmusicapi yt-dlp yt-dlp-ejs mutagen requests secretstorage deno \
      && "$env_dir/bin/python3" -c "import yt_dlp, yt_dlp_ejs, ytmusicapi, mutagen.mp4, requests" 2>/dev/null; then
    note "YouTube Music tools are ready. Turn YouTube Music on in Preferences, Online."
  else
    note "Couldn't download the YouTube Music tools (are you online?). Raag works without them; run this again to retry."
  fi
fi

# Fix hints for the notes at the end.
pk() { case "$family" in fedora) echo "$1" ;; debian) echo "$2" ;; arch) echo "$3" ;; suse) echo "$4" ;; esac; }
soft() {
  local msg=$1; shift
  local cmd=""
  case "$family:$#" in *:0) ;; fedora:*) cmd="sudo dnf install $*" ;; debian:*) cmd="sudo apt install $*" ;; arch:*) cmd="sudo pacman -S --needed $*" ;; suse:*) cmd="sudo zypper install $*" ;; esac
  if [ -n "$cmd" ]; then notes+=("$msg"$'\n'"Fix: $cmd"); else notes+=("$msg"$'\n'"Fix: install your distro's package for it."); fi
}

# YouTube Music tools: Raag's own private Python environment with ytmusicapi,
# yt-dlp and a JavaScript engine (Deno), so YouTube Music works without any
# further setup. Nothing outside ~/.local/share/raag is touched. Skipped with
# --no-youtube; a failure here never stops the install, but is listed at the end.
if [ "$want_youtube" = 1 ]; then
  step="setting up the YouTube Music tools"
  env_dir="${XDG_DATA_HOME:-$share}/raag/youtube-env"
  yt_log=$(mktemp)
  echo "Setting up the YouTube Music tools (this downloads about 140 MB)…"
  again="(After fixing it, run scripts/install-local.sh again.)"
  if ! command -v python3 >/dev/null 2>&1; then
    soft "YouTube Music isn't set up: Python 3 isn't installed. $again" $(pk python3 python3 python python3)
  elif ! python3 -m venv --clear "$env_dir" >"$yt_log" 2>&1 || ! "$env_dir/bin/python3" -m pip --version >>"$yt_log" 2>&1; then
    soft "YouTube Music isn't set up: Python can't make its own environment here ($(tail -1 "$yt_log" | cut -c1-120)). $again" $(pk "python3-pip" "python3-venv python3-pip" "python-pip" "python3-pip")
  elif "$env_dir/bin/python3" -m pip install --quiet --disable-pip-version-check ytmusicapi yt-dlp yt-dlp-ejs mutagen requests secretstorage deno >"$yt_log" 2>&1; then
    if "$env_dir/bin/python3" -c "import yt_dlp, yt_dlp_ejs, ytmusicapi, mutagen.mp4, requests" >"$yt_log" 2>&1; then
      note "YouTube Music tools are ready. Turn YouTube Music on in Preferences, Online."
    else
      notes+=("YouTube Music tools were downloaded but don't start: $(tail -1 "$yt_log" | cut -c1-140)"$'\n'"Fix: run scripts/install-local.sh again; if it repeats, open an issue with that line.")
    fi
  else
    reason=$(grep -iE "error|could not|failed|no matching|connection|resolve" "$yt_log" | tail -2 | cut -c1-160 || true)
    notes+=("The YouTube Music tools couldn't be downloaded. Raag plays your own music fine without them."$'\n'"Why: ${reason:-see below}"$'\n'"Fix: check your internet connection, then run scripts/install-local.sh again to retry. (Or skip them with --no-youtube.)")
  fi
  rm -f "$yt_log"
fi

# So Raag's Check for Updates knows how to say to update this copy.
mkdir -p "${XDG_DATA_HOME:-$share}/raag"
echo source > "${XDG_DATA_HOME:-$share}/raag/install-kind"

# Did it come out right? Libraries it needs, and its settings, are there.
if ldd "$bin" 2>&1 | grep -q "not found"; then
  echo "Installed, but some libraries it needs are missing:" >&2
  ldd "$bin" 2>&1 | grep "not found" >&2 || true
  exit 1
fi
gsettings list-keys "$id" >/dev/null 2>&1 ||
  echo "(Installed, but gsettings can't see Raag's settings yet; log out and in if Raag misbehaves.)"

step="finishing"
finish
