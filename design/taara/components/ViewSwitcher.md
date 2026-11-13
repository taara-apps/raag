# ViewSwitcher

Top-level sections of an app, as tabs in the header bar that move to the bottom on narrow windows. Widgets: `AdwViewStack` with `AdwViewSwitcher` (header bar) and `AdwViewSwitcherBar` (bottom bar).

## When to use

Two to five fixed sections that are equally important, like Yaad's Photos, Albums and People. More than five, or user-made collections: use a Sidebar.

For switching how one thing is shown (Din's Month, Week and Agenda views), use an `AdwToggleGroup` in the header bar instead. That changes the view, not the section.

## Rules

- Each tab has a symbolic icon and a one-word title in header capitalisation.
- Put the `AdwViewSwitcher` in the header bar's title position with `policy: wide`.
- Add an `AdwBreakpoint` at `max-width: 550sp` that hides the header switcher and reveals the `AdwViewSwitcherBar` in the `AdwToolbarView` bottom bar.
- The first tab is where the app opens. Remember the last tab between launches.
- Use `needs-attention` and badge numbers sparingly, only for something the person must act on.

## The consumer provides

The pages, each with a name, title and icon.
