# LibrarySources

Where Raag finds music, set in Preferences and on first run. A page of the PreferencesDialog built from BoxedList groups; the first-run StatusPage uses the same Add Folder… action.

## Groups

1. Music Folders: each folder with its song count and a remove button; Add Folder… at the end (`GtkFileDialog` in folder mode, through the portal).
2. Watch for New Files (`AdwSwitchRow`, on by default), and Rescan Library with the time of the last scan.

## Rules

- First run: the StatusPage "No Music Found" with Add Folder…; if `~/Music` has music, Raag offers it as the first folder instead of an empty state.
- Removing a folder removes its songs from the library and playlists only after a Toast with Undo; the files themselves are never touched.
- Scanning runs in the background with the Progress row; the library is usable while it runs.
- The library index is a cache that can be deleted and rebuilt from the folders.

## The consumer provides

The folder list, counts and scan state.
