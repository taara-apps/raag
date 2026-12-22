# What Raag needs, and who brings it

Every library and program Raag uses while it runs, what goes wrong without
it, and where each kind of install gets it. "Asked for" means the package
names it as a requirement, so `dnf` or `apt` installs it along with Raag.
`scripts/check-packages.sh` installs the packages on clean systems, with
nothing optional, and checks this list by using it.

| What | For | Without it | Flatpak | RPM (Fedora) | deb (Ubuntu, Debian) |
| --- | --- | --- | --- | --- | --- |
| GTK 4.20, libadwaita 1.8 | the whole app | doesn't start | GNOME runtime | `gtk4`, `libadwaita` | `libgtk-4-1`, `libadwaita-1-0` |
| GLib, Pango, Cairo, Graphene | under GTK | doesn't start | GNOME runtime | found by `rpmbuild` | `libglib2.0-0t64`, `libpango-1.0-0`, `libcairo2`, `libgraphene-1.0-0` |
| glibc 2.42, libgcc | under everything | doesn't start | GNOME runtime | found by `rpmbuild` | `libc6`, `libgcc-s1` |
| GStreamer and its base plugins | playing, Ogg Vorbis, Opus | says what's missing | GNOME runtime | `gstreamer1-plugins-base` | `gstreamer1.0-plugins-base` |
| GStreamer good plugins | the player's own chain, FLAC, WAV, MP3, M4A files | says what's missing | GNOME runtime | `gstreamer1-plugins-good` | `gstreamer1.0-plugins-good` |
| GStreamer libav plugin | AAC, which is most `.m4a` files | those songs are skipped | GNOME runtime | `gstreamer1-plugin-libav` | `gstreamer1.0-libav` |
| Sound output (`pulsesink`) | the speakers | silence | GNOME runtime | in the good plugins | `gstreamer1.0-pulseaudio` |
| dconf | keeping settings | settings are forgotten | GNOME runtime | `dconf` | `dconf-gsettings-backend` |
| Adwaita and hicolor icons | icons Taara doesn't draw | blank spots | GNOME runtime | `adwaita-icon-theme`, `hicolor-icon-theme` | the same names |
| `pactl` | outputs and Bluetooth in Audio Output | an empty list | GNOME runtime | `pulseaudio-utils` | `pulseaudio-utils` |
| `pw-dump` | nicer names for outputs | plain names | not used | `pipewire-utils` | `pipewire-bin` |
| SQLite, Lexend, Taara's icons, 150 or so Rust crates | the library, the look, the rest | can't be missing | **in the program** | **in the program** | **in the program** |

Not required, but asked for politely (installed by default, and Raag copes
without them): a desktop portal for the GNOME file dialogs, and PipeWire's sound
server.

Nothing is downloaded while installing. An add-on the person installs
themselves (see `docs/addons.md`) brings its own programs; the packages have
none.

## Where the packages install

| System | Package | |
| --- | --- | --- |
| Fedora 43 and later | RPM | |
| Ubuntu 26.04 and later | deb | |
| Debian 14 "forky" (testing) | deb | |
| Anything older, or anything else | Flatpak | `apt` and `dnf` refuse the packages there and name what's too old; nothing is changed |

They are for x86-64 computers.
