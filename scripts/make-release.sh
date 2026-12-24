#!/usr/bin/env bash
# Make the release files for the version in Cargo.toml:
#
#   raag-<version>.tar.gz                  the source, from the last commit
#   raag-<version>-<arch>-linux.tar.gz     the ready-built app, with
#                                          install.sh and uninstall.sh
#   raag-<version>-<arch>.rpm              for Fedora
#   raag-<version>-<arch>.deb              for Ubuntu and Debian
#   raag-<version>.flatpak                 for everything else
#   raag-<version>-sizes.json              what Check for Updates reads
#   SHA256SUMS                             checksums of all of them
#
#   scripts/make-release.sh [folder]       (default: ../releases)
#
# The files go in <folder>/<version>/. Everything has to be committed, and
# the metainfo needs a <release> entry for the version.
#
# With podman, the app is built from the source tarball in a clean Fedora 43
# container: the oldest glibc (2.42) of the distros Raag supports, so the
# build runs on all of them. Set RAAG_BUILD_IMAGE to use another image. The
# RPM and the deb are packed there too, around the same program. Without
# podman there are no packages, and without flatpak-builder no Flatpak.
#
# Set RAAG_SIGN_KEY to the ID of a GPG key to sign the RPM (this needs
# rpmsign, from Fedora's rpm-sign); the public key goes in the folder as
# raag-key.asc. From Fedora 45 on, `rpm` refuses packages without a signature.
#
# scripts/check-packages.sh tries the packages out on clean systems.
set -euo pipefail
cd "$(dirname "$0")/.."

id=io.github.taara_apps.Raag
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
out="$(realpath -m "${1:-../releases}")/$version"

# Files git doesn't know can't end up in a release: it's made from the commit.
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
  echo "Commit your changes first: the source tarball is made from the last commit." >&2
  exit 1
fi
if ! grep -q "<release version=\"$version\"" "data/$id.metainfo.xml.in"; then
  echo "Add <release version=\"$version\" date=\"…\"> to data/$id.metainfo.xml.in first." >&2
  exit 1
fi
if [ -e "$out" ]; then
  echo "$out already exists; remove it to make $version again." >&2
  exit 1
fi

# The Flatpak's store page only gets the screenshots that can be fetched while
# it's built. 0.4.0 went out with none: its tag wasn't on GitHub yet.
for url in $(sed -n 's|.*<image>\(.*\)</image>.*|\1|p' "data/$id.metainfo.xml.in"); do
  curl -fsSL --retry 2 -o /dev/null "$url" || {
    echo "Can't fetch the screenshot $url" >&2
    echo "Push it first, and give its address with a tag or commit that is on GitHub." >&2
    exit 1
  }
done
if [ -n "${RAAG_SIGN_KEY:-}" ] && ! command -v rpmsign >/dev/null 2>&1; then
  echo "RAAG_SIGN_KEY is set, but rpmsign isn't installed (sudo dnf install rpm-sign)." >&2
  exit 1
fi

echo "Testing…"
cargo test --release --locked --quiet

mkdir -p "$out"
# Same commit, same files: give everything the commit's time and no owner.
when="@$(git log -1 --format=%ct)"
tarball() { tar --sort=name --mtime="$when" --owner=0 --group=0 --numeric-owner -C "$1" -cf - "$2" | gzip -n -9 > "$3"; }

echo "Packing the source…"
git archive --format=tar --prefix="raag-$version/" HEAD | gzip -n -9 > "$out/raag-$version.tar.gz"

# Not /tmp: that's memory on many systems, and a build takes a few GB. Beside
# the Flatpak's downloads, which have to be on the same disk as its build.
cache="${XDG_CACHE_HOME:-$HOME/.cache}/raag-release"
mkdir -p "$cache"
stage=$(mktemp -d -p "$cache")
trap 'rm -rf "$stage"' EXIT
# Neutral paths in panic messages instead of the builder's home folder.
# Separated by 0x1f (CARGO_ENCODED_RUSTFLAGS), so a folder name with a space is fine.
us=$(printf '\037')
remap="--remap-path-prefix=$HOME/.cargo/registry/src=/cargo${us}--remap-path-prefix=/root/.cargo/registry/src=/cargo${us}--remap-path-prefix=$PWD=/raag${us}--remap-path-prefix=/build=/raag"
image="${RAAG_BUILD_IMAGE:-registry.fedoraproject.org/fedora:43}"
if command -v podman >/dev/null 2>&1; then
  echo "Building the app in $image (a few minutes)…"
  mkdir "$stage/build"
  # Kept afterwards (raag-build), so the next release starts quicker.
  podman build -q -t raag-build - >/dev/null <<EOF
FROM $image
RUN dnf install -y -q gcc rust cargo blueprint-compiler gtk4-devel libadwaita-devel gstreamer1-devel glib2 rpm-build dpkg >/tmp/dnf.log 2>&1 || { tail -20 /tmp/dnf.log; exit 1; }
EOF
  podman run --rm --security-opt label=disable \
    -v "$out/raag-$version.tar.gz:/src.tar.gz:ro" -v "$stage/build:/out" \
    -e CARGO_ENCODED_RUSTFLAGS="$remap" raag-build bash -c '
      set -e
      mkdir /build && tar xzf /src.tar.gz -C /build --strip-components=1 && cd /build
      cargo build --release --locked --quiet
      cp target/release/raag /out/raag'
  app="$stage/build/raag"
else
  echo "podman isn't installed: building here. This build only runs on systems with" >&2
  echo "glibc $(ldd --version | head -1 | grep -o '[0-9.]*$') or newer." >&2
  CARGO_ENCODED_RUSTFLAGS="$remap" cargo build --release --locked
  app=target/release/raag
fi

echo "Packing the app…"
name="raag-$version-$(uname -m)-linux"
d="$stage/$name"
install -Dm755 "$app" "$d/raag"
mkdir -p "$d/share/applications" "$d/share/metainfo"
sed "s|@APP_ID@|$id|g" "data/$id.desktop.in" > "$d/share/applications/$id.desktop"
sed "s|@APP_ID@|$id|g" "data/$id.metainfo.xml.in" > "$d/share/metainfo/$id.metainfo.xml"
chmod 644 "$d/share/applications/$id.desktop" "$d/share/metainfo/$id.metainfo.xml"
install -Dm644 "data/icons/hicolor/scalable/apps/$id.svg" "$d/share/icons/hicolor/scalable/apps/$id.svg"
install -Dm644 "data/icons/hicolor/symbolic/apps/$id-symbolic.svg" "$d/share/icons/hicolor/symbolic/apps/$id-symbolic.svg"
install -Dm644 "data/$id.gschema.xml" "$d/share/glib-2.0/schemas/$id.gschema.xml"
mkdir -p "$d/share/gnome-shell/search-providers" "$d/share/dbus-1/services"
sed "s|@APP_ID@|$id|g" "data/$id.search-provider.ini.in" > "$d/share/gnome-shell/search-providers/$id.search-provider.ini"
# @BINDIR@ is filled in by install.sh, where it knows the install folder.
sed "s|@APP_ID@|$id|g" "data/$id.service.in" > "$d/share/dbus-1/services/$id.service"
chmod 644 "$d/share/gnome-shell/search-providers/$id.search-provider.ini" "$d/share/dbus-1/services/$id.service"
install -Dm755 scripts/release-install.sh "$d/install.sh"
install -Dm755 scripts/uninstall-local.sh "$d/uninstall.sh"
install -Dm644 README.md "$d/README.md"
install -Dm644 COPYING "$d/COPYING"
tarball "$stage" "$name" "$out/$name.tar.gz"

sizes="\"release\": $(stat -c %s "$d/raag"), \"source\": $(stat -c %s "$d/raag")"

if [ -d "$stage/build" ]; then
  echo "Packing the RPM and the deb…"
  t="$stage/tree"
  install -Dm755 "$app" "$t/usr/bin/raag"
  mkdir -p "$t/usr/lib/raag"
  cp -r "$d/share" "$t/usr/share"
  sed -i "s|@BINDIR@|/usr/bin|g" "$t/usr/share/dbus-1/services/$id.service"
  chmod -R u=rwX,go=rX "$t"
  sizes="$sizes, \"package\": $(stat -c %s "$app")"
  mkdir "$stage/packages"
  podman run --rm --network none --security-opt label=disable \
    -v "$t:/tree:ro" -v "$PWD/build-aux/packages:/aux:ro" -v "$PWD/COPYING:/COPYING:ro" -v "$stage/packages:/out" \
    -e VERSION="$version" -e SOURCE_DATE_EPOCH="${when#@}" raag-build bash -c '
      set -e
      cp -r /tree /rpm && echo rpm > /rpm/usr/lib/raag/package
      install -Dm644 /COPYING /rpm/usr/share/licenses/raag/COPYING
      rpmbuild -bb --quiet --define "raag_version $VERSION" --define "raag_tree /rpm" --define "_topdir /rpmbuild" /aux/raag.spec
      cp /rpmbuild/RPMS/*/raag-*.rpm "/out/raag-$VERSION-$(uname -m).rpm"

      cp -r /tree /deb && echo deb > /deb/usr/lib/raag/package
      mkdir -p /deb/DEBIAN /deb/usr/share/doc/raag
      { echo "Raag, https://github.com/taara-apps/raag"; echo; echo "GPL-3.0-or-later. The full text is in /usr/share/common-licenses/GPL-3."; } > /deb/usr/share/doc/raag/copyright
      case $(uname -m) in x86_64) arch=amd64 ;; aarch64) arch=arm64 ;; esac
      sed "s|@VERSION@|$VERSION|; s|@ARCH@|$arch|; s|@SIZE@|$(du -sk /deb/usr | cut -f1)|" /aux/control.in > /deb/DEBIAN/control
      (cd /deb && find usr -type f -print0 | sort -z | xargs -0 md5sum > DEBIAN/md5sums)
      find /deb -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
      dpkg-deb --root-owner-group -Zxz -b /deb "/out/raag-$VERSION-$(uname -m).deb" >/dev/null'
  if [ -n "${RAAG_SIGN_KEY:-}" ]; then
    echo "Signing the RPM…"
    rpmsign --define "_gpg_name $RAAG_SIGN_KEY" --addsign "$stage/packages/"*.rpm
    gpg --batch --armor --export "$RAAG_SIGN_KEY" > "$out/raag-key.asc"
  else
    echo "RAAG_SIGN_KEY isn't set: the RPM has no signature (see docs/publishing.md)." >&2
  fi
  cp "$stage/packages/"* "$out/"
fi

if command -v flatpak-builder >/dev/null 2>&1; then
  echo "Building the Flatpak (a few minutes)…"
  mkdir "$stage/source"
  tar xzf "$out/raag-$version.tar.gz" -C "$stage/source" --strip-components=1
  # Offline, from the crates listed in cargo-sources.json, as Flathub does.
  flatpak-builder --user --force-clean --disable-rofiles-fuse --state-dir="$cache/flatpak" \
    --repo="$stage/repo" "$stage/flatpak" "$stage/source/build-aux/$id.local.json" > "$stage/flatpak.log" 2>&1 \
    || { tail -40 "$stage/flatpak.log"; exit 1; }
  sizes="$sizes, \"flatpak\": $(find "$stage/flatpak/files" -type f -printf '%s\n' | awk '{n += $1} END {print n}')"
  # The runtime comes from Flathub, also where it isn't set up yet.
  flatpak build-bundle --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
    "$stage/repo" "$out/raag-$version.flatpak" "$id"
fi

# What the app's Check for Updates reads to tell people how much room the
# new version takes, for each kind of install.
printf '{%s}\n' "$sizes" > "$out/raag-$version-sizes.json"

(cd "$out" && sha256sum raag-* > SHA256SUMS)
echo "Done: $out"
ls -l "$out"
