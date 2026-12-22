# Layout and adaptiveness

Taara apps run on phones, tablets and wide desktop monitors. One layout adapts across widths, built from the same spacing, sizes and states.

## Spacing and sizes

Everything sits on a 4 px grid.

### The spacing scale

4, 8, 12, 16, 24, 32 and 48. Use 8 between related items, 16 inside cards, 24 between groups and 48 between sections.

### Control sizes

Buttons 34 px, fields 38 px, rows 44–52 px, the one main action 48 px, touch targets 44 px.

### Margins and width

Content keeps 12 px margins on phones and 24 px on wider windows. Text columns stop at about 70 characters; lists can be wider.

## Breakpoints

Change the layout at three widths, not at every pixel.

### Four layouts

Phone: one column with a bottom bar. Narrow: sidebar collapses to icons or a button. Wide: sidebar and content. Very wide: add a details panel.

## How things adapt

The same parts, rearranged.

### Sidebar → bottom bar

On phones, the sidebar’s top destinations move to a bottom bar of three to five items. The rest go in a menu.

### Dialogs → bottom sheets

On phones, dialogs and popovers open as bottom sheets that can be swiped away.

### Split view → stack

A list and its details sit side by side when there’s room, and become two pages with a back button when there isn’t.

## Interaction states

Every control has the same six states.

### Rest, hover, pressed, focus, selected, disabled

Hover adds the hover tint, pressed adds the tint again, focus adds the ring, selected uses the accent fill, disabled drops to 45 % opacity and ignores input.
