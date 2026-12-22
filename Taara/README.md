# Taara

Ink on a light blue-grey surface. Taara is the shared look of the open source apps Raag, Din, Lekha, Panna, Yaad and Peti: every colour is a token, controls are pills, and colour is only for meaning.

This system holds 142 components, grouped by category, each with a live preview in light and dark, guidelines and motion. It was built from the Taara Human Interface Guidelines (https://taara-apps.github.io/design/), then extended with components compared against Apple, Samsung One UI, HarmonyOS, GNOME, KDE, Windows Fluent and Material 3, and audited against Nielsen, Norman, Krug, Refactoring UI and WCAG 2.2.

Taara apps are Linux first: each one is made and released on Linux (any desktop), then follows on Windows, macOS, Android, iOS and the web. One look stays the same everywhere; each platform’s own window controls, menus, file pickers and shortcuts are followed. Today Raag and Din run on Linux and Peti in the browser. See `guidelines/Platforms.md` and `guidelines/Platform-labels.md`.

## Principles

1. **One shape family.** Controls are pills (`radius-pill`).
2. **One corner scale, G2 corners.** Pill, 24, 16, 12, 8, 4 (`radius-pill`, `radius-xl`, `radius-lg`, `radius-md`, `radius-sm`, `radius-xs`). Outer corners are rounder than inner ones: outer radius ≥ inner radius + padding. Corners have continuous curvature (G2): where the browser supports `corner-shape`, draw them as `superellipse(1.5)` at about 1.35× the radius (5, 11, 16, 22, 32 px) so they look the same size; elsewhere they stay round. Pills, circles and thin bars stay round. The app icon tile is a squircle too (n = 5).
3. **One selection style.** Selected and on means the `accent` fill with `on-accent` text. Never a soft tint for selection; `tint` only marks a parent level or "you are here" in secondary navigation.
4. **One control per job.** Square picks many (check box), round picks one (radio), a pill runs an action.
5. **Ink, not colour.** The accent is near-black ink in light and near-white in dark. Colour is only for meaning: `danger`, `success`, `warning`, `star`.
6. **Readable first.** Text meets WCAG AA (4.5:1) on its ground in both themes; icons use 1.8 px lines; buttons are at least 24 px, Taara controls 34–40 px, touch targets 44 px.
7. **Motion stops within 5 seconds** and is off with Reduce Motion.
8. **Undo, not "Are you sure?"** Act at once and offer Undo in a toast; ask first only when the loss is large.
9. **Private and local.** No network, no accounts, no telemetry, no web views, no AI features.

## Content fundamentals

- **Header Caps** on buttons, menu items and window titles: "Play All", "Add to Playlist…", "Choose Music Folder".
- **Sentence case** for labels, notes and headings: "Show lyrics", "Library folder not found".
- **Verbs on buttons** that say what happens: "Delete", not "OK". An ellipsis (…) when the action opens something that needs more input.
- **Tabular figures** for numbers that change: times, counts, prices.
- **Errors in words** under the field; never blame the person. Empty states give two or three numbered first steps.

## Visual foundations

**Colour.** Two themes, light and dark. Light: `window` #f1f3f5 behind everything, `view` white for content, `fill` for filled controls, `text` #182431. Dark: `window` #1c1c1e behind everything (the same grey as `view`, so content and the player bar sit on one surface), `view` #1c1c1e, `fill` #2c2c2e. Three quiet greys do edges: `separator` for dividers, `control-edge` for field and box outlines (3:1), `track` for tracks, grabbers and outlined chips. `inkline` pills (tooltip, tip, toast) stay dark in both themes.

**Type.** One family, Lexend (a Google Font, loaded from Google Fonts), plus JetBrains Mono for code. Six sizes: 32 headline, 20 title, 16 heading and body, 14 callout and label, 12 caption, 11 caption-2. 12 and 11 are close, so tell them apart by weight and colour too.

**Spacing.** A 4 px grid: `space-1` 4 through `space-12` 48. Tiles and cards pad 24 and 16; rows pad 12 by 16.

**Depth.** Soft, long shadows, only on things that float: `shadow-1` cards, `shadow-2` popovers, menus and toasts, `shadow-3` dialogs and sheets. Grouped lists and cards use a shadow and no border. In dark mode raised surfaces also get a 1 px light edge (built into the dark shadow tokens).

**Controls.** Buttons and icon buttons 34 px (`control-button`), search 36 px, text fields 40 px, switches 52 × 28 with I and O marks. Fields are filled with a 1 px `control-edge` outline; focused fields get a 2 px `accent` outline.

## Iconography

Line icons at 16 px in rows and buttons, 20 px in header bars, 48 px on empty pages, drawn with 1.8 px rounded strokes (`icon-stroke`) in `currentColor`. The library has 2,205 icons in `project/assets/Icons/icons.json` and `project/assets/Icons/sprite.svg`: 123 core icons drawn for Taara, and the rest from Lucide (ISC licence) redrawn at 1.8 px. Use names, tags and aliases from `icons.json`; prefer `core` icons when two could fit. Use only well-known icons, each with a tooltip and a screen-reader name. Icon-only toolbars get text labels where there is room. See the Icons component for how to use them. There is no logo file in this system yet: use the app name in Lexend.

## Motion

Every component has a short entrance that plays once when it appears and replays on hover in the previews: pop, rise, drop, slide, press, fill or draw, as its README says. 350 ms (`motion-base`) on the Friction curve, `cubic-bezier(.2, 0, 0, 1)`, no bounce. Large surfaces, such as a hero backdrop, and the logo’s twinkle use 450 ms (`motion-large`). Items in a list or grid appear one after another, 60 ms apart, for at most six steps. Loading motion (spinners, skeletons, playing bars) repeats at most three times and stops within 5 s (`motion-limit`). Under Reduce Motion nothing moves: things simply appear in place.

## Not in Taara

- **Floating action button:** main actions sit in the header bar.
- **Web views:** private and local, no web content.
- **Sign-in and accounts:** no accounts or network calls.
- **Pattern lock:** apps hold no secrets of their own; the system locks the device.
- **Classic menu bar:** menus live in the header bar; macOS keeps only its small native App, Edit and Window menus.
- **Result pages:** success is a toast. **Confirmation for small actions:** use Undo.


## Guidelines

Written rules that sit beside the components, in the `guidelines` folder:

- **Foundations:** `Accessibility.md`, `Writing-style.md`, `App-naming.md`, `Inputs.md`, `Layout-and-adaptiveness.md`, `Branding.md`, `More-foundations.md`
- **Patterns:** `Patterns-everyday.md` (onboarding, settings, search, undo, feedback and loading) and `Patterns-content-and-system.md` (notifications, privacy, files, drag and drop, entering data, playback, help)
- **Platforms:** `Platforms.md` (Linux first, then every platform) and `Platform-labels.md` (where an app runs and its version, on cards, app pages and Download)
- **Resources:** `Resources.md`

## More in this system

- **App icons** (`App-icons.md`, assets in the App icons group): the Night set, the family rules, and step-by-step guides for building a long (40°) or flat (−8°) icon.
- **Icons** (the Icons component, files in the Icons group): 2,205 line icons with search tags and aliases.
- **Quality** (`Quality.md`): how the components, motion and icons were checked, and their scores.

## Components

- **Foundations** (10): Foundations: Accent colour, Typeface, Surfaces and colour scheme, Text styles, Icon style, Icons, Elevation and shadows, Focus ring, Motion, Selection highlight
- **Content** (17): Media and images: Avatar, Image frame, Album header, Now playing, Media controls, Playing indicator, Playing bar, Overlaid controls, Drawing tools; Text and data: Big number, Chart, Calendar month, Lyrics, Marquee, Code block, Keyboard key, QR code
- **Layout and organisation** (21): Lists and tables: Grouped list, Section header, Field rows, Details list, Timeline list, Table, Tree, Column browser, Queue, Swipe actions, Drag to reorder, Selection mode; Collections and containers: Grid view, Media tile, Mosaic, Carousel, Card, Expander, Split view, Form layout, Separator
- **Menus and actions** (18): Buttons: Button, Icon button, Toggle button, Split button, Button group, Link, Menu button, Dropdown, Floating action button; Menus and toolbars: Menu, Nested menu, Context menu with preview, Share sheet, Selection toolbar, Action bar, Bottom toolbar, Rich text toolbar, Menu bar
- **Navigation and search** (16): Navigation: Header bar, Collapsing title, Sidebar, Navigation rail, View switcher, Orbit bar, Document tabs, Tab overview, Breadcrumb, Back navigation, Pagination, Steps, Alphabet index, Jump links; Search: Search field, Search with scopes
- **Presentation** (15): Popups: Popover, Tooltip, Tip; Dialogs and sheets: Alert dialog, Dialog, Bottom sheet, Side panel, Welcome screen; Windows and scrolling: Window frame, Preferences window, About window, Shortcuts window, Scrollbar, Page indicator, Pull to refresh
- **Selection and input** (27): Choices: Check box, Radio button, Switch, Toggle group, Chips and tags, Rating, Dual list; Values: Slider, Range slider, Stepper; Text input: Text field, Password field, Text area, Autocomplete, Combo box, Token field, Code entry, Editable label, Copy field, File drop zone; Pickers: Date picker, Date range picker, Time picker, Colour picker, Emoji picker, Wheel picker, Font picker
- **Status** (13): Progress: Progress bar, Ring progress, Spinner, Inline loading, Skeleton, Gauge; Messages: Toast, Inline confirm, Result page, Banner, Empty state; Badges: Badge, Dot badge
- **System experiences** (5): System experiences: Live activity, System notification, Home-screen widget, Quick actions, Status bar

Each component's folder has a `README.md` (what it is, when to use it, its motion) and a `preview.html` drawn with the tokens, so it follows the light and dark themes.
