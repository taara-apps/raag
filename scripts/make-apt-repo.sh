#!/usr/bin/env bash
# Make a signed apt repository out of a release's deb, as plain files any web
# server (GitHub Pages) can give out. With it, `apt upgrade` updates Raag.
#
#   RAAG_SIGN_KEY=<key id> scripts/make-apt-repo.sh <release folder> <folder> <address>
#
# <release folder> is what scripts/make-release.sh made, <folder> where the
# repository goes (its deb is replaced by the new one), and <address> where
# people will find it, such as https://taara-apps.github.io/apt.
# Needs ar (binutils), xz and gpg. Setting it all up: docs/publishing.md.
set -euo pipefail
[ $# = 3 ] || { sed -n '2,11p' "$0"; exit 2; }
: "${RAAG_SIGN_KEY:?set it to the ID of the GPG key to sign with}"
release=$(realpath "$1"); mkdir -p "$2"; repo=$(realpath "$2"); address=${3%/}

shopt -s nullglob
debs=("$release"/raag-*.deb)
[ "${#debs[@]}" -gt 0 ] || { echo "There is no deb in $release." >&2; exit 1; }

rm -rf "$repo/pool" "$repo/dists"
mkdir -p "$repo/pool"
declare -A packages
for deb in "${debs[@]}"; do
  control=$(ar p "$deb" control.tar.xz | tar -xJO ./control)
  arch=$(sed -n 's/^Architecture: //p' <<<"$control")
  version=$(sed -n 's/^Version: //p' <<<"$control")
  file="pool/raag_${version}_$arch.deb"
  cp "$deb" "$repo/$file"
  packages[$arch]="$control
Filename: $file
Size: $(stat -c %s "$deb")
SHA256: $(sha256sum "$deb" | cut -d' ' -f1)"
done

cd "$repo"
for arch in "${!packages[@]}"; do
  d="dists/stable/main/binary-$arch"
  mkdir -p "$d"
  printf '%s\n\n' "${packages[$arch]}" > "$d/Packages"
  gzip -n -9 -k "$d/Packages"
done
cd dists/stable
index=$(find main -type f | LC_ALL=C sort)
{
  echo "Origin: Taara"
  echo "Label: Raag"
  echo "Suite: stable"
  echo "Codename: stable"
  echo "Date: $(LC_ALL=C date -Ru)"
  echo "Architectures: ${!packages[*]}"
  echo "Components: main"
  echo "SHA256:"
  for f in $index; do echo " $(sha256sum "$f" | cut -d' ' -f1) $(stat -c %s "$f") $f"; done
} > Release
gpg --batch --yes --local-user "$RAAG_SIGN_KEY" --clearsign -o InRelease Release
gpg --batch --yes --local-user "$RAAG_SIGN_KEY" --armor --detach-sign -o Release.gpg Release
cd "$repo"

# What people save in /etc/apt/sources.list.d: the address, with the key in it.
{
  echo "Types: deb"
  echo "URIs: $address"
  echo "Suites: stable"
  echo "Components: main"
  echo "Architectures: ${!packages[*]}"
  echo "Signed-By:"
  gpg --batch --armor --export "$RAAG_SIGN_KEY" | sed 's/^$/./; s/^/ /'
} > raag.sources
echo "Done: $repo"
