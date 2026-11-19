#!/usr/bin/env bash
# Make the release files for the version in Cargo.toml:
#
#   raag-<version>.tar.gz                  the source, from the last commit
#   raag-<version>-<arch>-linux.tar.gz     the ready-built app, with
#                                          install.sh and uninstall.sh
#   SHA256SUMS                             checksums of both
#
#   scripts/make-release.sh [folder]       (default: ../releases)
#
# The files go in <folder>/<version>/. Everything has to be committed, and
# the metainfo needs a <release> entry for the version.
#
# With podman, the app is built from the source tarball in a clean Fedora 43
# container: the oldest glibc (2.42) of the distros Raag supports, so the
# build runs on all of them. Set RAAG_BUILD_IMAGE to use another image.
set -euo pipefail
cd "$(dirname "$0")/.."

id=io.github.taara_apps.Raag
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
out="$(realpath -m "${1:-../releases}")/$version"

if [ -n "$(git status --porcelain)" ]; then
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

echo "Testing…"
cargo test --release --locked --quiet

mkdir -p "$out"
# Same commit, same files: give everything the commit's time and no owner.
when="@$(git log -1 --format=%ct)"
tarball() { tar --sort=name --mtime="$when" --owner=0 --group=0 --numeric-owner -C "$1" -cf - "$2" | gzip -n -9 > "$3"; }

echo "Packing the source…"
git archive --format=tar --prefix="raag-$version/" HEAD | gzip -n -9 > "$out/raag-$version.tar.gz"

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
# Neutral paths in panic messages instead of the builder's home folder.
remap="--remap-path-prefix=$HOME/.cargo/registry/src=/cargo --remap-path-prefix=/root/.cargo/registry/src=/cargo --remap-path-prefix=$PWD=/raag --remap-path-prefix=/build=/raag"
image="${RAAG_BUILD_IMAGE:-registry.fedoraproject.org/fedora:43}"
if command -v podman >/dev/null 2>&1; then
  echo "Building the app in $image (a few minutes)…"
  mkdir "$stage/build"
  podman run --rm --security-opt label=disable \
    -v "$out/raag-$version.tar.gz:/src.tar.gz:ro" -v "$stage/build:/out" \
    -e RUSTFLAGS="$remap" "$image" bash -c '
      set -e
      dnf install -y -q gcc rust cargo blueprint-compiler gtk4-devel libadwaita-devel gstreamer1-devel glib2 >/tmp/dnf.log 2>&1 \
        || { tail -20 /tmp/dnf.log; exit 1; }
      mkdir /build && tar xzf /src.tar.gz -C /build --strip-components=1 && cd /build
      cargo build --release --locked --quiet
      cp target/release/raag /out/raag'
  app="$stage/build/raag"
else
  echo "podman isn't installed: building here. This build only runs on systems with" >&2
  echo "glibc $(ldd --version | head -1 | grep -o '[0-9.]*$') or newer." >&2
  RUSTFLAGS="$remap" cargo build --release --locked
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
install -Dm755 scripts/release-install.sh "$d/install.sh"
install -Dm755 scripts/uninstall-local.sh "$d/uninstall.sh"
install -Dm644 README.md "$d/README.md"
install -Dm644 COPYING "$d/COPYING"
tarball "$stage" "$name" "$out/$name.tar.gz"

(cd "$out" && sha256sum "raag-$version.tar.gz" "$name.tar.gz" > SHA256SUMS)
echo "Done: $out"
ls -l "$out"
