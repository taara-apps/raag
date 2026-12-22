#!/usr/bin/env bash
# Install the ready-built Raag for the current user (~/.local), so it shows
# up in the app grid. No sudo needed. Remove it again with ./uninstall.sh.
#
# This is the install.sh inside a release's raag-<version>-<arch>-linux.tar.gz;
# to build and install from source, use scripts/install-local.sh instead.
set -Eeuo pipefail
export LC_ALL=C
here="$(cd "$(dirname "$0")" && pwd)"
assume_yes=0
want_youtube=1
for arg in "$@"; do
  case "$arg" in
    -y | --yes) assume_yes=1 ;;
    --no-youtube) want_youtube=0 ;;
    -h | --help) echo "Usage: ./install.sh [--yes] [--no-youtube]  (--yes: update an installed Raag without asking, never add a second copy; --no-youtube: skip the YouTube Music tools)"; exit 0 ;;
    *) echo "Unknown option: $arg (try --help)" >&2; exit 2 ;;
  esac
done

id=io.github.taara_apps.Raag
step="starting"
notes=()      # things that work but could be better, each with how to fix it
pause_seconds=${RAAG_INSTALL_PAUSE:-12}
bin="$HOME/.local/bin/raag"
share="$HOME/.local/share"
note() { echo "  • $*"; }
more() { echo "    $*"; }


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
  echo "  • Run ./install.sh again; it is safe to repeat (it updates, never duplicates)." >&2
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
  echo "To remove it again: ./uninstall.sh"
  linger
}

# ---- what this computer has --------------------------------------------------
family=""
if [ -r /etc/os-release ]; then
  # shellcheck disable=SC1091
  ids=$(. /etc/os-release; echo "${ID:-} ${ID_LIKE:-}")
  case " $ids " in
    *" fedora "* | *" rhel "*) family=fedora ;;
    *" debian "* | *" ubuntu "*) family=debian ;;
    *" arch "*) family=arch ;;
    *" suse "* | *" opensuse "*) family=suse ;;
  esac
fi
install_cmd() { # install_cmd package...   (printed for the person to run: never run here)
  case "$family" in
    fedora) echo "sudo dnf install $*" ;;
    debian) echo "sudo apt install $*" ;;
    arch) echo "sudo pacman -S --needed $*" ;;
    suse) echo "sudo zypper install $*" ;;
    *) echo "" ;;
  esac
}
# have_gst_any element... : at least one of them is installed.
have_gst_any() {
  command -v gst-inspect-1.0 >/dev/null 2>&1 || return 1
  local e
  for e in "$@"; do gst-inspect-1.0 --exists "$e" && return 0; done
  return 1
}

# 0. The right kind of computer, and the right user.
step="checking this is the ready-built download"
if [ ! -f "$here/raag" ]; then
  echo "There is no built \"raag\" program next to this script, so there is nothing to install." >&2
  echo >&2
  echo "This installer belongs to the ready-built download (raag-<version>-<arch>-linux.tar.gz):" >&2
  echo "unpack that and run the install.sh inside it." >&2
  echo "To build Raag from its source instead, run scripts/install-local.sh in the source folder." >&2
  linger
  exit 1
fi
step="checking this is the right kind of computer"
if [ "$(id -u)" = 0 ]; then
  echo "Run this as your own user, not as root: it installs into your home folder." >&2
  exit 1
fi
# The program's own kind (ELF machine byte: 3e is x86-64, b7 is aarch64).
machine=$(od -An -tx1 -j18 -N1 "$here/raag" 2>/dev/null | tr -d ' ')
case "$(uname -m):$machine" in
  x86_64:3e | aarch64:b7) ;;
  *) echo "This download isn't built for your kind of computer ($(uname -m)); get the matching one." >&2; exit 1 ;;
esac

# 1. Can it run here? Raag uses the GTK, libadwaita and GStreamer that
#    come with the system. Things it cannot start without stop the install
#    (with the exact command to fix them); things that only make part of it
#    work less well are installed anyway and listed at the end.
step="checking what this computer has"
problems=()      # without these Raag cannot run
pkgs_fatal=()    # packages that fix the above
soft_pkgs=()     # packages that fix the notes
fatal() { problems+=("$1"); shift; pkgs_fatal+=("$@"); }
soft() { # soft "what is missing and what it costs" package...
  local msg=$1; shift
  local cmd=""
  [ "$#" -gt 0 ] && cmd=$(install_cmd "$@")
  if [ -n "$cmd" ]; then
    notes+=("$msg"$'\n'"Fix: $cmd")
  else
    notes+=("$msg"$'\n'"Fix: install your distro's package for it (see \"Install and run\" in README.md).")
  fi
}
# pick the package name for this distro: pk fedora debian arch suse
pk() { case "$family" in fedora) echo "$1" ;; debian) echo "$2" ;; arch) echo "$3" ;; suse) echo "$4" ;; esac; }

while read -r line; do
  problems+=("a library Raag needs is missing: $line")
done < <({ ldd "$here/raag" 2>&1 || true; } | grep -E "not found" | sed 's/^[[:space:]]*//' || true)
if [ "${#problems[@]}" -gt 0 ]; then
  pkgs_fatal+=($(pk gtk4\ libadwaita libgtk-4-1\ libadwaita-1-0 gtk4\ libadwaita libgtk-4-1\ libadwaita-1-0))
fi
adw=$({ ldd "$here/raag" 2>/dev/null || true; } | sed -n 's/.*libadwaita-1\.so[^ ]* => \([^ ]*\).*/\1/p' | head -1)
# AdwShortcutsDialog arrived in libadwaita 1.8 (GNOME 49).
if [ -n "$adw" ] && [ -e "$adw" ] && ! grep -q -a adw_shortcuts_dialog_new "$adw"; then
  problems+=("libadwaita is older than 1.8 (GNOME 49 or later is needed). Update your system, or use the Flatpak.")
fi
# GStreamer: without these Raag stops at start-up.
if ! command -v gst-inspect-1.0 >/dev/null 2>&1; then
  fatal "GStreamer's tools are missing (gst-inspect-1.0)" $(pk gstreamer1 gstreamer1.0-tools gstreamer gstreamer-utils)
else
  for el in playbin3 audioconvert; do
    gst-inspect-1.0 --exists "$el" || fatal "the GStreamer base plugins (no \"$el\")" $(pk gstreamer1-plugins-base gstreamer1.0-plugins-base gst-plugins-base gstreamer-plugins-base)
  done
  for el in spectrum level audiopanorama scaletempo volume; do
    gst-inspect-1.0 --exists "$el" || { fatal "the GStreamer good plugins (no \"$el\")" $(pk gstreamer1-plugins-good gstreamer1.0-plugins-good gst-plugins-good gstreamer-plugins-good); break; }
  done
  # Playing needs a way out to the speakers.
  have_gst_any pulsesink pipewiresink alsasink || fatal "no GStreamer audio output (PulseAudio, PipeWire or ALSA)" $(pk gstreamer1-plugins-good gstreamer1.0-pulseaudio gst-plugins-good gstreamer-plugins-good)
fi
command -v glib-compile-schemas >/dev/null 2>&1 || fatal "glib-compile-schemas is missing" $(pk glib2 libglib2.0-bin glib2 glib2-tools)

if [ "${#problems[@]}" -gt 0 ]; then
  echo "Raag can't run on this system yet. Missing:" >&2
  printf '  • %s\n' "${problems[@]}" >&2
  echo >&2
  cmd=""
  [ "${#pkgs_fatal[@]}" -gt 0 ] && cmd=$(install_cmd $(printf '%s\n' "${pkgs_fatal[@]}" | sort -u | tr '\n' ' '))
  if [ -n "$cmd" ]; then
    echo "This installs them. Run it yourself (this script never uses sudo), then run ./install.sh again:" >&2
    echo "  $cmd" >&2
  else
    echo "See \"Install and run\" in README.md for your distro's packages." >&2
  fi
  echo "Raag needs a distro with GNOME 49 or later." >&2
  linger
  exit 1
fi

# The rest only makes things work less well; install anyway, and say so.
if command -v gst-inspect-1.0 >/dev/null 2>&1; then
  have_gst_any mpg123audiodec avdec_mp3 || soft "MP3 files can't be played: no MP3 decoder for GStreamer." $(pk gstreamer1-plugin-libav gstreamer1.0-libav gst-libav gstreamer-plugins-libav)
  have_gst_any avdec_aac faad || soft "M4A and AAC files (and every YouTube Music download) can't be played: no AAC decoder for GStreamer." $(pk gstreamer1-plugin-libav gstreamer1.0-libav gst-libav gstreamer-plugins-libav)
  have_gst_any flacdec avdec_flac || soft "FLAC files can't be played: no FLAC decoder for GStreamer." $(pk gstreamer1-plugins-good gstreamer1.0-plugins-good gst-plugins-good gstreamer-plugins-good)
  have_gst_any vorbisdec avdec_vorbis || soft "Ogg Vorbis files can't be played: no Vorbis decoder for GStreamer." $(pk gstreamer1-plugins-base gstreamer1.0-plugins-base gst-plugins-base gstreamer-plugins-base)
  have_gst_any opusdec avdec_opus || soft "Opus files can't be played: no Opus decoder for GStreamer." $(pk gstreamer1-plugins-base gstreamer1.0-plugins-base gst-plugins-base gstreamer-plugins-base)
fi
{ command -v pactl >/dev/null 2>&1 && command -v pw-dump >/dev/null 2>&1; } ||
  soft "The player bar's \"Playing on\" list of speakers will be empty: pactl or pw-dump is missing." $(pk "pipewire-utils pulseaudio-utils" "pipewire-bin pulseaudio-utils" "pipewire libpulse" "pipewire-tools pulseaudio-utils")
command -v update-desktop-database >/dev/null 2>&1 ||
  soft "Raag may not show up in Activities until you log out and in: desktop-file-utils is missing." $(pk desktop-file-utils desktop-file-utils desktop-file-utils desktop-file-utils)
command -v gtk-update-icon-cache >/dev/null 2>&1 ||
  soft "Raag's icon may take a log out and in to appear: gtk-update-icon-cache is missing." $(pk gtk3 libgtk-3-bin gtk3 gtk3-tools)
[ -e /usr/share/icons/Adwaita/index.theme ] || [ -e /usr/share/icons/Adwaita/symbolic ] ||
  soft "Some icons will be blank: the Adwaita icon theme is missing." $(pk adwaita-icon-theme adwaita-icon-theme adwaita-icon-theme adwaita-icon-theme)
command -v pgrep >/dev/null 2>&1 || true

# 2. What's there already.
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
if [ -e "$bin" ]; then
  note "Raag is installed in ~/.local (from $(date -r "$bin" '+%-d %B %Y'))."
  mine=1
  found=1
fi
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
  echo "Installing this would add a second Raag next to it, with its own icon. To update the one"
  echo "you have, use whatever installed it (for a Flatpak: flatpak update)."
  if ! ask "Add a second copy anyway?" n; then
    echo "Nothing changed."
    exit 0
  fi
fi

# 3. Install.
step="copying Raag into ~/.local"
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
mkdir -p "$share/gnome-shell/search-providers" "$share/dbus-1/services"
install -Dm644 "$here/share/gnome-shell/search-providers/$id.search-provider.ini" "$share/gnome-shell/search-providers/$id.search-provider.ini"
sed "s|@BINDIR@|$HOME/.local/bin|g" "$here/share/dbus-1/services/$id.service" > "$share/dbus-1/services/$id.service"
chmod 644 "$share/dbus-1/services/$id.service"
install -Dm644 "$here/share/glib-2.0/schemas/$id.gschema.xml" "$share/glib-2.0/schemas/$id.gschema.xml"
glib-compile-schemas "$share/glib-2.0/schemas"
gtk-update-icon-cache -q -t "$share/icons/hicolor" 2>/dev/null || true
update-desktop-database -q "$share/applications" 2>/dev/null || true

# YouTube Music tools: Raag's own private Python environment with ytmusicapi,
# yt-dlp and a JavaScript engine (Deno), so YouTube Music works without any
# further setup. Nothing outside ~/.local/share/raag is touched. Skipped with
# --no-youtube; a failure here never stops the install, but is listed at the end.
if [ "$want_youtube" = 1 ]; then
  step="setting up the YouTube Music tools"
  env_dir="${XDG_DATA_HOME:-$share}/raag/youtube-env"
  yt_log=$(mktemp)
  echo "Setting up the YouTube Music tools (this downloads about 140 MB)…"
  again="(After fixing it, run ./install.sh again.)"
  if ! command -v python3 >/dev/null 2>&1; then
    soft "YouTube Music isn't set up: Python 3 isn't installed. $again" $(pk python3 python3 python python3)
  elif ! python3 -m venv --clear "$env_dir" >"$yt_log" 2>&1 || ! "$env_dir/bin/python3" -m pip --version >>"$yt_log" 2>&1; then
    soft "YouTube Music isn't set up: Python can't make its own environment here ($(tail -1 "$yt_log" | cut -c1-120)). $again" $(pk "python3-pip" "python3-venv python3-pip" "python-pip" "python3-pip")
  elif "$env_dir/bin/python3" -m pip install --quiet --disable-pip-version-check ytmusicapi yt-dlp yt-dlp-ejs mutagen requests secretstorage deno >"$yt_log" 2>&1; then
    if "$env_dir/bin/python3" -c "import yt_dlp, yt_dlp_ejs, ytmusicapi, mutagen.mp4, requests" >"$yt_log" 2>&1; then
      note "YouTube Music tools are ready. Turn YouTube Music on in Preferences, Online."
    else
      notes+=("YouTube Music tools were downloaded but don't start: $(tail -1 "$yt_log" | cut -c1-140)"$'\n'"Fix: run ./install.sh again; if it repeats, open an issue with that line.")
    fi
  else
    reason=$(grep -iE "error|could not|failed|no matching|connection|resolve" "$yt_log" | tail -2 | cut -c1-160 || true)
    notes+=("The YouTube Music tools couldn't be downloaded. Raag plays your own music fine without them."$'\n'"Why: ${reason:-see below}"$'\n'"Fix: check your internet connection, then run ./install.sh again to retry. (Or skip them with --no-youtube.)")
  fi
  rm -f "$yt_log"
fi

# So Raag's Check for Updates knows how to say to update this copy.
mkdir -p "${XDG_DATA_HOME:-$share}/raag"
echo release > "${XDG_DATA_HOME:-$share}/raag/install-kind"

step="finishing"
finish
