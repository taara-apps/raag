# Icons

2,205 line icons on a 24 grid, 1.8 px line, round ends, colour from `currentColor`.

- `icons.json`: every icon by name, with its SVG shapes, category, search tags, aliases, source (`taara` or `lucide`) and `core: true` for the 123 drawn for Taara. Wrap the shapes in `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">`.
- `sprite.svg`: one `<symbol id="name">` per icon, for `<use href="#name">`.
- `core/`: the 123 core icons as single SVG files, drawn in the light-theme text colour #182431; in an app use `currentColor` instead.
- `LICENSE-lucide.txt`: the ISC licence for the Lucide icons.

See the Icons component for sizes, colour and how to pick an icon.
