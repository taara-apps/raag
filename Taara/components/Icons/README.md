# Icons

The Taara icon library: 2,205 line icons for anyone building an app on Taara. 123 core icons were drawn for Taara; the rest come from Lucide (ISC licence) and are redrawn at Taara’s 1.8 px line, so the whole library reads as one set.

- **Category:** Foundations › Foundations
- **Files:** `project/assets/Icons/icons.json` (every icon with its SVG, category, search tags and aliases), `project/assets/Icons/sprite.svg` (one `<symbol>` per icon, id = icon name), `project/assets/Icons/LICENSE-lucide.txt`.
- **Tokens:** stroke `currentColor` at `icon-stroke` (1.8 px); sizes 16 px in rows, buttons and menus, 20 px in header bars and tab bars, 48 px on empty pages.

## How to use

Inline, from `icons.json`:

```html
<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor"
     stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"
     aria-hidden="true"><!-- icons["house"].svg --></svg>
```

From the sprite, once `sprite.svg` is in the page:

```html
<svg width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.8"
     stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  <use href="#house"/>
</svg>
```

Set the outer attributes exactly as shown: the icon data holds shapes only, never its own colour or line width.

## Finding the right icon

Search `tags` and `aliases` as well as names: `trash` is also found as `delete`, `house` as `home`, `x` as `close`. Names are Lucide’s, so code written for Lucide works unchanged. Icons marked `core: true` are the 123 drawn for Taara; prefer them when two icons could fit.

## Guidelines

- One icon per meaning across the whole app: once `trash` means delete, never use `x` for it.
- An icon takes the colour of the text beside it: `text`, `text-secondary`, `on-accent` or `danger`. No icon has a colour of its own.
- Use only the three sizes. Every icon-only button gets a tooltip and a screen-reader name.
- Pair an icon with a label wherever there is room; icon-only is for well-known actions in tight bars.
- Light by nature, keep as they are: check, chevron-down, chevron-left, chevron-right, chevron-up, divide, dot, ellipsis, ellipsis-vertical, exclamation-mark, letter-i, minus, signal-low, signal-medium, signal-zero, space, tally-1, wifi-low, wifi-zero.
- Dense, use at 20 px and up: fence, loader-pinwheel.

## Categories

- **Accessibility** (24)
- **Accounts & access** (103)
- **Animals** (18)
- **Arrows** (182)
- **Buildings** (29)
- **Charts** (37)
- **Coding & development** (92)
- **Communication** (8)
- **Connectivity** (35)
- **Cursors** (14)
- **Design** (85)
- **Devices** (115)
- **Emoji** (14)
- **File icons** (121)
- **Finance** (47)
- **Food & beverage** (81)
- **Gaming** (40)
- **Home** (41)
- **Layout** (116)
- **Letters & digits** (101)
- **Mail** (22)
- **Mathematics** (32)
- **Medical** (35)
- **Multimedia** (67)
- **Nature** (21)
- **Navigation & places** (45)
- **Notifications** (18)
- **People** (11)
- **Photography** (34)
- **Science** (27)
- **Security** (22)
- **Shapes** (48)
- **Shopping** (22)
- **Social** (77)
- **Sports** (26)
- **Sustainability** (1)
- **Text formatting** (203)
- **Time & calendar** (57)
- **Tools** (25)
- **Transportation** (55)
- **Travel** (16)
- **Weather** (38)

## Checked

Every one of the 2,205 icons was rendered and checked: every line’s centre stays inside the 20 × 20 live area; one 1.8 px line with round ends; ink at 16 px between 8 % and 40 % of the square, except the 21 named above; text and secondary colours at least 3 : 1 on light and dark surfaces; one unique name per icon, and no alias clashes with a name. 499 / 500 when every icon must pass, 500 with the named exceptions.

## Licence

Lucide icons are © Lucide contributors and © Cole Bemis (Feather), ISC licence, kept with the files in `LICENSE-lucide.txt`. The core icons drawn for Taara are part of this system.
