# The RPM on the release page. scripts/make-release.sh runs this over a
# folder ("tree") that already holds the built program, so the RPM, the deb
# and the tarball all have the very same one inside.
#
# What each requirement is for is listed in DEPENDENCIES.md.

%global debug_package %{nil}
%global _build_id_links none
%global __provides_exclude_from ^/usr/lib/raag/.*$

Name:           raag
Version:        %{raag_version}
Release:        1
Summary:        Play your music
License:        GPL-3.0-or-later AND MIT AND Unlicense AND MPL-2.0 AND Apache-2.0 AND BSD-3-Clause AND GPL-2.0-or-later AND OFL-1.1
URL:            https://github.com/taara-apps/raag
Vendor:         Taara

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

%install
cp -a %{raag_tree}/. %{buildroot}/

%files
%license /usr/share/licenses/raag
/usr/bin/raag
/usr/lib/raag
/usr/share/applications/io.github.taara_apps.Raag.desktop
/usr/share/metainfo/io.github.taara_apps.Raag.metainfo.xml
/usr/share/icons/hicolor/scalable/apps/io.github.taara_apps.Raag.svg
/usr/share/icons/hicolor/symbolic/apps/io.github.taara_apps.Raag-symbolic.svg
/usr/share/glib-2.0/schemas/io.github.taara_apps.Raag.gschema.xml
/usr/share/gnome-shell/search-providers/io.github.taara_apps.Raag.search-provider.ini
/usr/share/dbus-1/services/io.github.taara_apps.Raag.service
