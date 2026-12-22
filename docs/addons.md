# Add-ons

Raag plays the music on your computer, and that's all it comes with. An
add-on is a separate program that brings music from somewhere else: your own
server, a radio archive, a folder in the cloud. Raag shows its songs in
search and the sidebar, plays them, and can download them into your library
if the add-on offers that.

Raag ships no add-ons, recommends none and has no list of them. Whoever makes
an add-on is responsible for what it does and what it connects to.

## For people using one

1. Download the add-on. It's one file, and it can stay packed.
2. In Raag, open Preferences → Online and press **Install From File…**
3. Choose the file. Raag shows what it is, then installs it and turns it on.

The same page has everything else: turning it off, checking for updates (if
the add-on offers that) and **Remove**. To put a newer one in by hand, install
its file the same way; your sign-in and settings stay.

An add-on is somebody else's program, and it can do everything Raag can:
read your music, connect to the internet. Only install one you trust. None is
started until you turn it on, one is used at a time, and Work Offline stops
it.

## For people making one

A folder with letters, digits, `-` and `_` in its name, holding `addon.json`
and a program:

```json
{
  "protocol": 1,
  "name": "Community Radio",
  "run": "run",
  "about": "Recordings from the station's own archive.",
  "features": ["lyrics"]
}
```

To hand it out, pack that folder into one file: `tar czf radio.tar.gz radio`.
That's what people choose with Install From File…. Files and folders only, no
links, up to 200 MB. It lands in `~/.local/share/raag/addons/`, or for the
Flatpak in `~/.var/app/io.github.taara_apps.Raag/data/raag/addons/`; while
you're working on it, you can put the folder there yourself.

- `name` is what people see, and what the folder for downloads is called.
- `run` is the program's file name. It has to be in this folder and
  executable. If it's a shell script, end it with `exec`, so stopping it stops
  what it started.
- `features` says which extras it has: `account`, `photos`, `lyrics`,
  `upgrade`, `update`, `login-file`.
- `keep` names the files and folders in it that are the person's, such as a
  sign-in or settings. They stay when a newer version is installed over it.
- `account_note` and `update_note` are shown beside those switches: say what
  is read, and what is downloaded.

Raag starts the program when it's needed and stops it after five idle
minutes. There can be several running at once. It gets `RAAG_CACHE_DIR` (a
folder for things it can make again) and, only when the person signed in,
`RAAG_LOGIN` (a key from `logins`, or empty for "you choose").

### The conversation

One JSON object per line. Raag writes requests to the program's standard
input and reads one answer for each, in order, from its standard output:

```
→ {"id": 1, "cmd": "search", "arg": "lantern"}
← {"id": 1, "ok": true, "data": {"songs": [], "albums": [], "artists": []}}
← {"id": 1, "ok": false, "error": "what went wrong, for a person to read"}
```

Anything written to standard error lands in Raag's own output.

| `cmd` | `arg` | `data` |
| --- | --- | --- |
| `search` | the words | `{songs, albums, artists}` |
| `album` | an album's `browseId` | `{title, artist, year, thumb, tracks}` |
| `artist` | an artist's `browseId` | `{name, thumb, songs, albums}` |
| `playlist` | a `playlistId` | `{title, tracks}` |
| `fetch` | `{videoId, dir}` | `{path}`: the audio, as a file in `dir` named `<videoId>.<ext>` |
| `download` | `{videoId, dir, lyrics}` | `{path, title, artists, album, albumArtist, track, lyrics, signedOut}`: a tagged file in `dir`; Raag files it. `signedOut` says why the account wasn't used |
| `covers` | `{thumbs, dir}` | `{thumb: path}`: each picture (JPEG, PNG or WebP) as a file in `dir`; leave out what there isn't |
| `playlists` (account) | | `[{playlistId, title}]` |
| `liked` (account) | | `{title, tracks}` |
| `logins` (account) | | `{logins: [{key, name}]}` |
| `login_file` (login-file) | `{path}` | `{key}`: an exported `cookies.txt` the person chose; keep your own copy, and return the login's key |
| `artist_photo` (photos) | a name | `{artists: [{name, thumb}]}` |
| `lyrics` (lyrics) | `{videoId or null, title, artist, duration}` | `{lrc, synced}` |
| `upgrade` (upgrade) | `{videoId, dir, seconds, cancel}` | `{status, path}`: `upgraded`, `nobetter`, `other` (another length) or `cancelled`. Stop when the file `cancel` appears |
| `version` (update) | | `{version, updated}`: `updated` when there's a version to go back to |
| `newer` (update) | | `{newer}`: what an update would bring, in words ("Version 1.2"), or empty. It downloads nothing yet |
| `update`, `reset` (update) | | `{version, updated}`: replace what's in the add-on's own folder, or put the last version back |

A song is `{videoId, title, artists, album, duration, thumb}`, with the
duration in seconds; an album `{browseId, title, artist, year, thumb}`; an
artist `{browseId, name, thumb}`. IDs are at most 64 letters, digits, `-` and
`_`; anything else is dropped. `thumb` is whatever
lets your program find the picture again: Raag only hands it back in `covers`,
and never connects anywhere for an add-on itself. (`videoId` is
only a name: any song has one.)

So Raag knows a download when it sees it again, put a web link ending in
`?v=<videoId>` in the file's `©url` or comment tag.

`src/online/fixtures/radio` is a small working add-on, used by the tests.
