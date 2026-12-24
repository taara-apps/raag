# Raag built from source, for COPR (.copr/Makefile makes the source RPM and
# fills in the version from Cargo.toml).
# The RPM on the release page has its own recipe, ../packages/raag.spec; keep
# the requirements of the two the same (../packages/DEPENDENCIES.md).
%global id io.github.taara_apps.Raag
%global debug_package %{nil}

Name:           raag
Version:        @VERSION@
Release:        2%{?dist}
Summary:        Play your music
License:        GPL-3.0-or-later AND MIT AND Unlicense AND MPL-2.0 AND Apache-2.0 AND BSD-3-Clause AND GPL-2.0-or-later AND OFL-1.1
URL:            https://github.com/taara-apps/raag
Source0:        raag-%{version}.tar.gz
Source1:        raag-%{version}-vendor.tar.xz
ExclusiveArch:  x86_64 aarch64

BuildRequires:  gcc
BuildRequires:  rust >= 1.96
BuildRequires:  cargo
BuildRequires:  meson
BuildRequires:  blueprint-compiler
BuildRequires:  glib2-devel
BuildRequires:  pkgconfig(gtk4) >= 4.20
BuildRequires:  pkgconfig(libadwaita-1) >= 1.8
BuildRequires:  pkgconfig(gstreamer-1.0)
BuildRequires:  desktop-file-utils

Requires:       gtk4 >= 4.20
Requires:       libadwaita >= 1.8
Requires:       gstreamer1-plugins-base
Requires:       gstreamer1-plugins-good
Requires:       gstreamer1-plugin-libav
Requires:       dconf
Requires:       adwaita-icon-theme
Requires:       hicolor-icon-theme
Requires:       pulseaudio-utils
Requires:       pipewire-utils
Recommends:     xdg-desktop-portal-gnome
Recommends:     pipewire-pulseaudio

%description
Raag is a music player for the GNOME desktop. It plays the music files
already on your computer, browsed by album, artist and song, with gapless
playback, playlists, lyrics and a Home that learns what you like.

%prep
%autosetup -a1
mkdir -p .cargo
cat > .cargo/config.toml <<EOF
[source.crates-io]
replace-with = "vendored-sources"
[source.vendored-sources]
directory = "vendor"
[net]
offline = true
EOF

%build
%meson --buildtype=release
%meson_build

%install
%meson_install
# Raag looks for this to know a package installed it. It says "copr", not
# "rpm": updates come with the system's, not from a file.
install -d %{buildroot}%{_prefix}/lib/raag
echo copr > %{buildroot}%{_prefix}/lib/raag/package

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/%{id}.desktop

%files
%license COPYING
%{_bindir}/raag
%{_prefix}/lib/raag
%{_datadir}/applications/%{id}.desktop
%{_datadir}/metainfo/%{id}.metainfo.xml
%{_datadir}/icons/hicolor/scalable/apps/%{id}.svg
%{_datadir}/icons/hicolor/symbolic/apps/%{id}-symbolic.svg
%{_datadir}/glib-2.0/schemas/%{id}.gschema.xml
%{_datadir}/gnome-shell/search-providers/%{id}.search-provider.ini
%{_datadir}/dbus-1/services/%{id}.service
