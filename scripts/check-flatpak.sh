#!/usr/bin/env bash
# Check a built Flatpak has everything the YouTube Music helper needs (its
# Python packages, libsecret, an image library, the JavaScript engine),
# without installing it:
#
#   scripts/check-flatpak.sh <build-dir>
#
# Run it after flatpak-builder, before installing or bundling. To check an
# app in a repo instead, check it out first:
#   ostree checkout --user-mode --repo=<repo> app/<id>/x86_64/master <dir>
set -euo pipefail
# The build folder as given, before moving to the project folder.
[ $# -eq 1 ] && set -- "$(realpath -m "$1")"
cd "$(dirname "$0")/.."

if [ $# -ne 1 ] || [ ! -d "$1/files" ]; then
  echo "Say which build to check: the folder flatpak-builder built into, e.g." >&2
  echo "  scripts/check-flatpak.sh ~/Documents/flathub-raag/builddir" >&2
  exit 2
fi
dir="$1"

out=$(printf '{"id":1,"cmd":"check"}\n' |
  flatpak build "$dir" env RAAG_JS_PATH=/app/bin/qjs \
    python3 -I -c "$(cat data/ytmusic_helper.py)")
echo "$out" | python3 -I -c '
import json, sys
r = json.loads(sys.stdin.readline())
if not r.get("ok"):
    sys.exit("The helper failed: " + r.get("error", "?"))
if r["data"]:
    sys.exit("Missing in the Flatpak:\n  " + "\n  ".join(r["data"]))
print("The Flatpak has everything the helper needs.")'
