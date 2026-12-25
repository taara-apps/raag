<div align="center">

<img src="data/icons/hicolor/scalable/apps/io.github.taara_apps.Raag.svg" width="112" alt="">

# Raag

**Play your music.**

A music player for the songs you already have.<br>
It shows their lyrics as they're sung, learns what you like, and works offline.

[**Download**](https://github.com/taara-apps/raag/releases/latest) · [Website](https://taara-apps.github.io/#/raag) · [What it does](#what-it-does) · [Install](#install-and-run)

<a href="https://taara-apps.github.io/assets/video/raag-film.mp4"><img src="docs/images/film.webp" width="880" alt="A gramophone of 1909 plays in a room full of paintings, and the song's words drift through them into Raag on a laptop. Click to watch the film with sound."></a>

[▶ Watch the film, with sound](https://taara-apps.github.io/assets/video/raag-film.mp4) (99 seconds)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="data/screenshots/09-home-dark.png">
  <img src="data/screenshots/01-home.png" alt="Raag's Home: a pick for right now, and what's new in the library">
</picture>

Raag is a GNOME app built with GTK 4, libadwaita and GStreamer, in Rust. It is
free and open source under the GNU General Public License, version 3 or later
(see [License](#license)).

## What it does

**Your library**

- Reads `~/Music`, or any folders you choose, and picks up new downloads on
  its own. Music sitting in `~/Downloads` can be moved in from Preferences →
  Library → Music in downloads.
- Cleans up messy download tags: splits "A, B & C" credits, pulls "feat." out
  of titles, recognises Lofi, Slowed, Remix and Mashup versions and groups them
  with the original, merges misspelt artists and hides duplicate copies.
- **Organize library** moves songs to `Artist/Album/01 Title.ext` from their
  tags, with their `.lrc` files and folder covers. It shows every move before
  making it, and plays, favourites and lyrics stay attached.
- Two spellings of one artist can be merged by hand, and Library check-up
  looks for things to fix.

![An album page, with its cover and its songs](data/screenshots/03-album.png)

**Lyrics**

- Synced lyrics from a `.lrc` file next to the song, from the song's own
  tags, or found online on lrclib.net. Timed lyrics found
  online are saved beside the song as a `.lrc` file. When only plain lyrics
  exist, Raag listens for the singing and places each line by ear (roughly:
  expect a line to be a few seconds off).
- Karaoke-style lyrics that move with the voice, and the line being sung in the
  player bar.
- **Punjabi and Hindi in Latin letters.** Gurmukhi and Devanagari lyrics can be
  shown as "Hinglish" for people who speak the language but don't read the
  script: Preferences → Lyrics → Script (Original, Latin or Both).

![Lyrics in the full player: the line being sung is dark, the others are grey](data/screenshots/02-lyrics.png)

![Punjabi lyrics in Gurmukhi, with Latin letters under each line](data/screenshots/06-lyrics-both.png)

**Finding things**

- Search forgives typos, missing spaces and accents ("karanaujla", "beyonce").
- Search also looks inside lyrics and shows the line that matched.
- Punjabi and Hindi titles and lyrics can be found by typing them in English,
  in your own spelling ("saade taan do", "pyar", "zindagi").
- Songs, albums and artists show up in the GNOME search (the Activities
  overview), even when Raag is closed. Flatpak keeps this off at first: turn
  on Raag in Settings → Search.

**Listening**

- Learns from the songs you finish and skip with Next, by time of day, and
  fades old habits out over two weeks. Favourites count for a little more, and
  a song just played takes a few days' rest. That builds the Mixes, a smart
  shuffle that avoids back-to-back artists and lets speed and energy flow
  from song to song, and "Keep the Music Going" radio
  when the queue ends, with room in it for songs you rarely play.
- Prefer your shuffle without opinions? Preferences → General → Plain random
  shuffle.
- Finds songs that sound alike by listening to them in the background.
  Preferences → Library → Listening detail chooses how closely: **Quick** (the
  default) hears a minute of each for tempo and energy; **Detailed** hears the
  whole song with the [bliss](https://github.com/Polochon-street/bliss-rs)
  library, for about three times the work, and can also spot calm songs.
- Up Next shows what's playing, what you added and what comes after. Drag to
  reorder it.
- A sleep timer and playback speed.
- Gapless playback, media keys and GNOME's media controls (MPRIS).
- Audio Output panel: choose the output (PipeWire, including Bluetooth devices
  with their battery level), stereo or mono, balance and live level meters.
- Seek bar styles: Line, Squiggle, Live bars (the real audio spectrum), Comet
  and Song Shape (quiet and loud parts, with a dot at each chorus).
- Ctrl+J jumps to the chorus, if the song has lyrics and repeats itself. Most
  do.
- Skips long silence where songs begin and end, but leaves albums alone.

![Mixes made from what you play](data/screenshots/08-mixes.png)

![Up Next: the song playing now, and the ones after it](data/screenshots/07-queue.png)

**Any size of window**

Raag fits narrow windows too, down to 360 × 294.

![Home, Albums, Now Playing and Artists in narrow, phone-sized windows](docs/images/phones.jpg)

The pictures and the film show recordings from before 1926,
two poems and public-domain art. [The credits](data/screenshots/CREDITS.md)
say where they come from.

## Install and run

The downloads are on the
[Releases page](https://github.com/taara-apps/raag/releases), for x86_64
computers.

| You have | Get | Then, in your Downloads folder |
| --- | --- | --- |
| Fedora 43 or later | `raag-<version>-x86_64.rpm` | `sudo dnf install ./raag-*.rpm` |
| Ubuntu 26.04 or later, Debian testing | `raag-<version>-x86_64.deb` | `sudo apt install ./raag-*.deb` |
| Any other distro, or an older one | `raag-<version>.flatpak` | `flatpak install ./raag-*.flatpak` |

Everything Raag needs comes with it or is installed along with it;
[the whole list](build-aux/packages/DEPENDENCIES.md) says what each part is
for. On a system that's too old, the RPM and the deb say so and change
nothing: take the Flatpak there.

If you installed Raag into your home folder before, remove that one first
with its `uninstall.sh` (your library stays). Otherwise the icon keeps
opening the old one. From 0.4.1 on, Raag notices when there are two, and offers
to remove the one in your home folder for you.

### In your home folder, without sudo

This needs a distro with GNOME 49 or later (see the table below). Download
`raag-<version>-x86_64-linux.tar.gz` from the
[Releases page](https://github.com/taara-apps/raag/releases), then:

```sh
tar xf raag-*-x86_64-linux.tar.gz
cd raag-*-x86_64-linux
./install.sh
```

It installs into `~/.local` for your user only and needs no `sudo`.
`./uninstall.sh` removes it again. Raag uses the GTK, libadwaita and
GStreamer that come with your distro, so you also need the GStreamer good
and libav plugins and PipeWire's tools, listed for each distro under
"Install the dependencies" below (the development packages aren't needed).

### Build from source

Building takes a few minutes the first time.

### What you need

- **libadwaita 1.8 or later**, which came with GNOME 49. That rules out some
  current releases; see the table below.
- **GTK 4**, **GStreamer** with the base and good plugins, and the libav
  plugin to play AAC (`.m4a`) files.
- **`pactl` or PipeWire's tools** (`pw-dump`) for the list of outputs in the
  Audio Output panel.
- **Rust 1.96 or later**. Some distros package an older one; if
  `rustc --version` says less, install Rust with [rustup](https://rustup.rs)
  instead:

  ```sh
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  ```

| Distro | Works with | Too old |
| --- | --- | --- |
| Fedora | 43 and later | 42 |
| Ubuntu | 26.04 LTS and later (use rustup) | 24.04 LTS |
| Debian | testing ("forky") | 13 "trixie" |
| Arch Linux, Manjaro, EndeavourOS | yes | |
| openSUSE | Tumbleweed | Leap 16 |

#### 1. Install the dependencies

**Fedora**

```sh
sudo dnf install git gcc rust cargo blueprint-compiler gtk4-devel libadwaita-devel gstreamer1-devel \
    gstreamer1-plugins-base gstreamer1-plugins-good gstreamer1-plugin-libav \
    pipewire-utils
```

**Ubuntu and Debian**

```sh
sudo apt install git curl build-essential pkg-config blueprint-compiler libgtk-4-dev libadwaita-1-dev \
    libgstreamer1.0-dev gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
    gstreamer1.0-libav gstreamer1.0-pulseaudio gstreamer1.0-tools libglib2.0-bin pipewire-bin
```

Then install Rust with rustup (above): Ubuntu's packaged Rust is too old.
On Debian testing, `sudo apt install cargo` is new enough.

**Arch Linux, Manjaro and EndeavourOS**

```sh
sudo pacman -S --needed git base-devel rust blueprint-compiler glib2-devel gtk4 libadwaita gstreamer \
    gst-plugins-base gst-plugins-good gst-libav pipewire
```

**openSUSE Tumbleweed**

```sh
sudo zypper install git gcc pkgconf rust cargo blueprint-compiler gtk4-devel libadwaita-devel \
    gstreamer-devel gstreamer-plugins-base gstreamer-plugins-good \
    gstreamer-plugins-libav glib2-tools pipewire-tools
```

**Other distros**: install a C compiler, `pkg-config`, `blueprint-compiler`, the development
packages for GTK 4, libadwaita and GStreamer, the GStreamer base, good and
libav plugins, `glib-compile-schemas` and `pw-dump`, plus Rust from rustup.

#### 2. Build and install

```sh
git clone https://github.com/taara-apps/raag.git
cd raag
./scripts/install-local.sh --check   # can this computer build it? (changes nothing)
cargo run --release                  # try it without installing
./scripts/install-local.sh           # install for your user
```

Raag builds with Meson, which runs Cargo and installs the launcher, icon,
metadata and settings schema alongside the program. Packagers and the
Flatpak use this:

```sh
meson setup _build --prefix=/usr
meson compile -C _build
meson test -C _build          # Cargo's tests, plus checks of the data files
meson install -C _build
```

`-Dprofile=development` builds the development version
(`io.github.taara_apps.Raag.Devel`) instead.

`install-local.sh` puts Raag in `~/.local`: the app in `~/.local/bin`, plus
its launcher, icon and settings schema, so it shows up in the app grid and in
GNOME's media controls. Nothing is installed system-wide and it needs no
`sudo`.

Before building, it looks at what's already there and tells you:

- an earlier install in `~/.local` is updated in place, after asking;
- the app's old install from when it was called Cadence is removed, and an
  old Cadence library is pointed out (never deleted);
- if Raag is already there some other way (a Flatpak, a system package or
  `cargo install`), it stops and says so rather than adding a second copy;
  you can still say yes to a second copy. `--yes` takes the safe answers
  (update; never add a copy);
- missing or too-old libraries (and Rust, a C compiler, the GStreamer plugins
  Raag needs) are listed together before a long build fails;
- afterwards it checks that the installed program finds its libraries.

The launcher starts Raag by its full path, so it works even if `~/.local/bin`
isn't on your `PATH`.

If the build fails, its whole output is kept in `~/.cache/raag-install.log`;
send the last forty lines (`tail -n 40 ~/.cache/raag-install.log`) when you
ask for help. `./scripts/install-local.sh --check` lists everything this
computer is missing, with the install command for your distro. The script
never uses `sudo`: it prints the command and you run it.

To update, pull the latest code and run `./scripts/install-local.sh` again.

Raag can also tell you when a newer version is out: main menu → Check for
Updates…. It says it is about to connect to GitHub and waits for your yes,
then shows what's new, how big the download is and how the disk space
changes, and how to update the way you installed it. Only a copy installed
in your home folder can update itself, when you press Download and Install.
Your library and settings carry over.

### Uninstall

```sh
./scripts/uninstall-local.sh           # remove the app, keep your library and settings
./scripts/uninstall-local.sh --purge   # also delete them (asks first)
```

The first form removes everything `install-local.sh` put in `~/.local`, so
reinstalling later picks up where you left off. `--purge` also deletes your
library, listening history, favourites, playlists and settings
(`~/.local/share/raag`, `~/.cache/raag` and Raag's GSettings). Your music
files are never touched.

### Flatpak

The Flatpak is the main development build. It uses the GNOME 51 runtime
and runs on any distro with Flatpak:

```sh
flatpak-builder --user --install --force-clean build-dir build-aux/io.github.taara_apps.Raag.Devel.json
flatpak run io.github.taara_apps.Raag.Devel
```

It's a development build, `io.github.taara_apps.Raag.Devel`, with a striped
header bar, so it installs next to a release and shows up separately in the
app grid. It keeps its own library and settings. Nothing runs outside the
sandbox: Raag lists outputs with the runtime's `pactl` and opens Sound settings over D-Bus. Of
your files it can reach the Music and Downloads folders, and the ones you
choose.

## Brand: Taara

Raag is the first app in **Taara**, a small family of focused apps for GNOME.
Taara (तारा) is Hindi for "star": each app is one star, small on its own and
part of something bigger together. Raag (राग) is the melodic framework of
Indian classical music.

The brand is quiet on purpose. Raag is built from libadwaita widgets and wears
Taara UI over them: ink instead of an accent colour, the Lexend typeface (it
comes with Raag), round controls, and light or dark as your system says. Taara
also shows up in the app icon, the
developer name, the About dialog and the colours GNOME Software uses for the
app's banner.

The principles every Taara app follows:

- **GNOME first.** The GNOME Human Interface Guidelines and libadwaita's
  widgets, in Taara's own colours and type. Light or dark is still yours.
- **One job per app.** Raag plays your music completely, and nothing else.
- **Yours, on your machine.** Data stays local by default. Smart features run
  on your computer, and the app says plainly when something goes online.
- **Warm, not loud.** Night and gold, generous space, round shapes.
- **Same places, every app.** The same widgets in the same spots, so learning
  one Taara app teaches you the others.

The identity is three colours from the GNOME palette: **night**, **star**
(gold) and **ember** (orange). They appear in the icons and the app's
metadata. Raag's icon is a tanpura leaning into its tile, with a star on its
round body.

Writing follows the same calm voice: short sentences, plain words, no
exclamation marks, and GNOME's capitalisation rules.

The full kit, with logos, icons, colour and spacing tokens, layout rules and a
card for each component, is in [`Taara/`](Taara/README.md).

Raag differs from the kit in three ways, by the app owner's choice:

- **Album colours** (Preferences → General, off by default) tints the window
  from the playing album's cover and draws glowing backgrounds. With it off,
  Raag is ink on grey.
- **The player bar** keeps the song card with the line being sung, the full
  set of controls, a seek line with times, the queue and volume.
- **The sidebar** lists Home, Mixes, Songs, Albums, Artists and Favourites,
  then your playlists. Preferences → Sidebar hides what you don't use.

## How it's built

```
                        ┌──────────────────────────────┐
  GSettings ◄── prefs ──┤             Ctx              ├── mpris ──► GNOME media controls
                        │   (app/, the main thread)    │
                        └──┬───────┬───────┬───────┬───┘
                           │       │       │       │
                       library   smart   player  online ──► an add-on, if you installed one
                       scan,     names,  GStreamer worker    (JSON lines on
                       watch,    mixes,  playbin3, thread     stdin/stdout)
                       SQLite,   search, spectrum,
                       lyrics    translit PipeWire
                           │
                           ui ── window, pages, Now Playing, lyrics, drawn widgets
```

**One owner on the main thread.** `Ctx` in `src/app/` owns the library, the
listening "brain", the player and the interface, and routes events between
them. Everything it holds lives on GTK's main thread. Slow work (scanning,
reading tags, network requests, listing audio devices) runs on worker threads
and sends results back over `async-channel`, where the main loop picks them up.
That keeps the window responsive without locks around shared state.

**Library** (`src/library/`)

- `scanner.rs` reads tags with `lofty` on a background thread. Scans are
  incremental, so only changed files are read again, and cover thumbnails and
  their colour palettes are cached.
- `db.rs` keeps songs, plays and favourites in SQLite at
  `~/.local/share/raag/library.db`. Covers are cached in `~/.cache/raag/`.
- `mod.rs` turns raw rows into clean tracks with canonical artists and grouped
  versions. `watcher.rs` notices new files, `organize.rs` and `import.rs` move
  them, and `lyrics.rs` and `lrclib.rs` find lyrics.
- `sound.rs` measures how songs sound the quick way, `tone.rs` with
  `bliss-audio`.
- `lyrics_index.rs` keeps every song's lyrics in memory for search, in their
  own script and in Latin letters.

**Smart features** (`src/smart/`), all rule based and on your computer:

- `names.rs` makes sense of messy credits and titles.
- `stats.rs` condenses listening history into scores that fade over time.
- `mixes.rs` builds the mixes, smart shuffle and radio from them.
- `search.rs` is the fuzzy search.
- `translit.rs` turns Gurmukhi and Devanagari into Latin letters, dropping the
  silent "a" the way people actually say the words, and makes sound-alike keys
  so different English spellings find the same line.

**Playback** (`src/player.rs`, `src/audio.rs`)

- GStreamer `playbin3` with a filter chain for mono, balance, the spectrum and
  level meters. The spectrum only runs while something on screen shows it.
- The player reports what happens (track changed, position, finished or
  skipped, errors) as events, and `Ctx` decides what they mean.
- `audio.rs` lists PipeWire outputs and paired Bluetooth devices.

**Interface** (`src/ui/`)

- The window is `data/ui/window.blp`: toasts over everything, an
  `AdwBottomSheet` that holds the player bar and slides Now Playing up, and an
  `AdwOverlaySplitView` with the sidebar and an `AdwNavigationView` of
  pages. The sidebar picks the top page; album, artist and playlist pages push
  on top with their own header and Back.
- Breakpoints at 900 and 600sp: below 900 the sidebar slides over the page and
  the full player shows one thing at a time; below 600 there's a mini player
  with the Orbit bar (Home, Search, Library, Playlists) under it. Raag works
  down to 360 × 294.
- Long lists (all songs, mixes, an artist's songs) are virtual `GtkListView`s
  and `GtkGridView`s, so only the rows on screen exist.
- The animated parts (lyrics, seek bar styles, backgrounds) are drawn by hand
  and share one animation state in `vibe.rs`. They only tick while something
  moves, so an idle window costs nothing.
- `color.rs` pulls a small, legible palette from each cover for Album colours.
- Interface files are written in Blueprint (`data/ui/*.blp`). `build.rs`
  compiles them with `blueprint-compiler` and builds them into the program
  as GResources, along with the settings schema it compiles for `cargo run`.
- Styling is in `data/style.css`, using libadwaita's named colours.

**Add-ons** (`src/online/`)

- An add-on is a program in its own folder. Raag starts it only when it's
  turned on and needed, and talks to it in JSON lines over stdin and stdout
  from a worker thread. Everything that comes back is checked (IDs, addresses,
  where files are) before Raag uses it. `docs/addons.md` has the details.

**Settings** (`src/prefs.rs`) are in GSettings, under
`io.github.taara_apps.Raag`, so you can read and change them from a terminal:

```sh
gsettings list-recursively io.github.taara_apps.Raag
gsettings set io.github.taara_apps.Raag album-colours true
```

`install-local.sh` installs the schema; `cargo run` uses a copy compiled at
build time by `build.rs`. The play queue is kept with the library, not in
settings.

## Privacy

Raag starts in **Work Offline** mode (Preferences → Online) and makes no
network connections until you turn it off. After that:

- **Lyrics**: for songs without timed lyrics, Raag sends the song's title,
  artist, album and length to lrclib.net. You can turn this off on its own.
- **Checking for updates**: asks GitHub for the newest version, when you ask
  or, if you turn it on, once a day.
- **An add-on** you installed and turned on connects to whatever it was made
  for. Raag passes it what you search for and play there, and, when it
  offers lyrics or photos, the names of your songs and artists.

There is no telemetry, no account with Raag, and no server of its own.

## Add-ons

Raag plays the music on your computer. An add-on is a separate program that
can bring in music from somewhere else. It's one file: Preferences → Online →
Install From File…. Raag comes with none, and doesn't
recommend any: each one is its maker's, and what it connects to is between
you and them. [How they work, and how to make one](docs/addons.md).

## Development

| Path | What's there |
| --- | --- |
| `src/app/` | `Ctx`: owns everything and routes events |
| `src/library/` | scanning, tags, SQLite, folder watching, lyrics, organizing |
| `src/smart/` | name cleanup, listening stats, mixes, search, transliteration |
| `src/player.rs`, `src/audio.rs` | GStreamer playback, outputs and devices |
| `src/online/`, `docs/addons.md` | add-ons |
| `src/ui/` | window, pages, Now Playing, lyrics, drawn widgets |
| `src/prefs.rs`, `data/*.gschema.xml` | settings |
| `data/ui/` | interface files in Blueprint, compiled into the program by `build.rs` |
| `data/style.css` | look and motion |
| `Taara/` | the Taara design guide |

Run the tests and the linter before sending a change:

```sh
cargo test
cargo clippy --all-targets
```

For anything visible, read `Taara/README.md`, `Taara/guidelines/` and the
matching card in `Taara/components/` first, and use libadwaita's named
colours rather than the kit's hex values.

Debugging and measuring:

- The test tools below are only in builds with `--features devtools`;
  normal and release builds leave them out.
- `RAAG_SNAPSHOT=/some/dir cargo run --features devtools` renders the main
  screens to PNGs, muted.
- `RAAG_PROFILE=1` logs main-thread work over 4 ms and row and card build
  times. Together with `RAAG_SNAPSHOT` it also measures frame pacing on each
  page and while Now Playing opens and closes.
- `scripts/headless-test.sh` runs Raag in a private headless GNOME session:
  `bench` measures startup, CPU, memory and threads, `probe` the frame
  pacing, `gestures` sends real touchpad swipes, `dnd` drags rows with a real
  pointer, and `scroll` scrolls long lists.

### Making a release

1. Set the new version in `Cargo.toml` and add a `<release>` entry with
   notes to `data/io.github.taara_apps.Raag.metainfo.xml.in`.
   New screenshots have to be on GitHub first, at the address given there.
2. Commit, then run `scripts/make-release.sh`. It tests, builds and writes
   the source tarball, the ready-built app (with `install.sh` and
   `uninstall.sh`), the RPM, the deb, the Flatpak, the sizes and
   `SHA256SUMS` to `../releases/<version>/`.
3. Run `scripts/check-packages.sh ../releases/<version>`. It installs the
   packages on clean Fedora, Ubuntu and Debian systems and plays music there.
4. Tag the commit (`git tag v<version>`), push it, and attach all the files
   to a GitHub release.
5. Update Flathub, COPR and the apt repository, where they're set up:
   [docs/publishing.md](docs/publishing.md).

## License

Raag is free software: you can use it, study how it works, change it and share
it, under the terms of the [GNU General Public License](COPYING) as published
by the Free Software Foundation, version 3 or (at your option) any later
version.

In plain words: anyone may use Raag for anything, at no cost. If you share a
copy of Raag, or a program changed from it or built on its code, you have to
share its source code too, under the same licence, so the people you give it
to get the same freedoms you had. Changes you keep to yourself and never share
don't have to be published.

One library Raag is built with, `bliss-audio`, is under version 3 of that
licence only. Raag's own code stays "3 or later", but a built copy of Raag, as
a whole, is shared under version 3.

Raag comes with no warranty. See [`COPYING`](COPYING) for the full terms.
