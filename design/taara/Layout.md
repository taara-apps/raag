# Layout and Components

Every Taara app is built from the same libadwaita widgets, placed in the same spots. Someone who has used Raag should know where everything is in Yaad and Din without looking. GNOME's design guidelines already define how each widget behaves; this section decides which one Taara uses for each job and where it goes.

## The skeleton

```
AdwApplicationWindow
└─ AdwToastOverlay
   └─ AdwToolbarView
      ├─ AdwHeaderBar            start: sidebar toggle or back · centre: title or view switcher · end: page action, search, primary menu
      ├─ content                 AdwNavigationSplitView, AdwViewStack or AdwClamp
      └─ bottom bar (optional)   AdwViewSwitcherBar when narrow, or the NowPlayingBar
```

The component cards show each part: AppWindow, HeaderBar, Sidebar, ViewSwitcher, NowPlayingBar, BoxedList, MediaGrid, StatusPage, Buttons, Toast, AlertDialog, PreferencesDialog and AboutDialog.

## Where things always go

| Thing | Place | Widget |
| --- | --- | --- |
| App settings | Primary menu → Preferences (Ctrl+,) | AdwPreferencesDialog |
| Keyboard shortcuts | Primary menu → Keyboard Shortcuts (Ctrl+?) | AdwShortcutsDialog |
| About and credits | Primary menu → About *App* (last item) | AdwAboutDialog |
| Primary menu | Rightmost button of the content header bar | GtkMenuButton, `primary` |
| Search | Button left of the primary menu, reveals a search bar (Ctrl+F) | GtkSearchBar + GtkSearchEntry |
| Back | Leftmost in the header bar on subpages | AdwNavigationView (automatic) |
| Sections (2 to 5, fixed) | Header bar centre, bottom bar when narrow | AdwViewSwitcher + AdwViewSwitcherBar |
| Sections (many, or user-made) | Sidebar | AdwNavigationSplitView |
| Add a new item | Header bar start of the sidebar, or end of the content header | Flat button, `list-add-symbolic` |
| Confirmations | Bottom of the window | AdwToast |
| Empty and error states | The whole content area | AdwStatusPage |
| Persistent warnings ("Library folder missing") | Under the header bar | AdwBanner |

## The three apps

| | Raag | Yaad | Din |
| --- | --- | --- | --- |
| Navigation | Sidebar: Songs, Albums, Artists, Playlists | View switcher: Photos, Albums, People | Sidebar: list of calendars |
| Main view | Album grid (MediaGrid cards), song list | Photo grid (MediaGrid tiles) by date | Month, Week, Agenda via an AdwToggleGroup in the header |
| Item page | Album page with track list | Photo viewer, details in a side panel | Event dialog (AdwDialog) |
| Bottom bar | NowPlayingBar | View switcher bar when narrow | None |
| Empty state | "No Music Found" + Add Folder… | "No Photos Found" + Add Folder… | "No Events Today" |

## Sizes and breakpoints

- Default window size 900 × 640. Every app must work at 360 × 294.
- Two breakpoints, the same in every app (`AdwBreakpoint` conditions):
  - `max-width: 550sp`: collapse the sidebar into pages, move the view switcher to the bottom bar.
  - `max-width: 400sp`: hide secondary header buttons (move them into the primary menu), drop previous and next from the NowPlayingBar.
- Lists and settings sit in an `AdwClamp` with maximum size 600.
- Use the 6px spacing scale: 6 between linked buttons, 12 widget margins, 18 between groups, 24 page margins on small windows, 36 on wide ones.

## Keyboard shortcuts in every app

| Shortcut | Action |
| --- | --- |
| Ctrl+F | Search |
| Ctrl+, | Preferences |
| Ctrl+? | Keyboard Shortcuts |
| Ctrl+W | Close the window |
| Ctrl+Q | Quit |
| F9 | Show or hide the sidebar |
| F10 | Open the primary menu |
| Ctrl+A | Select all (grids and lists) |
| Delete | Move selected items to trash, with an Undo toast |
| Escape | Leave selection mode, close search, close dialogs |

## What never changes

- No custom title bars, window colours, fonts or accent colours. Taara apps look like GNOME first.
- One `suggested-action` button visible at a time.
- Undo instead of "Are you sure?" whenever the action can be undone.
- Every icon-only button has a tooltip.
- `components/bundle.css` only draws the mockups on these cards and on the website. Apps never load it: they use the real widgets.
