# Accessibility

Every Taara app is made for everyone: people who use a screen reader, a keyboard or switch, large text, high contrast or no motion. These rules are part of “done”, not extras.

## Seeing

Text and controls have to be readable for people with low vision and colour blindness, in light and dark.

### Contrast

Body text at least 4.5 : 1 against its background; large text, icons, control edges and focus rings at least 3 : 1. Check both styles.

### Never colour alone

State is shown with colour and a second cue: an icon, a word, a shape or position. Red alone doesn’t say “error” to everyone.

### Text that grows

Layouts survive the system text size up to 200 %. Text wraps instead of clipping; nothing important lives in fixed-height boxes.

## Using

Everything works with a keyboard alone, with touch, and with a screen reader.

### Visible focus

A 3 px focus ring with a 3 px gap, in the accent colour, on everything that can take focus. Never remove it, only restyle it.

### Big enough targets

Pointer targets are at least 24 px; touch targets 44 px. Small icons get a larger invisible hit area.

### Keyboard first

Every action can be reached and done from the keyboard, and the order makes sense when read aloud.

### Names, roles and states

Every control tells assistive technology what it is, what it’s called and its state. Icon buttons have a name; images have alt text or are marked decorative.

### Announce changes

Toasts, errors and loaded results are announced to screen readers without moving focus.

### Motion that respects the setting

With Reduce Motion on, movement becomes a simple fade or stops. Nothing flashes more than three times a second, and no animation runs longer than 5 seconds by itself.

## Understanding

Clear words and predictable behaviour help everyone, especially people with cognitive disabilities.

### Plain and predictable

Things behave the same way in every Taara app, and nothing changes on its own without the person asking.

### How to test

Before a release, run these five checks on every new screen. Automated tools catch some problems; people using the app catch the rest.

### The release checklist

Contrast, colour alone, text size, focus, targets, keyboard, names, announcements, motion and plain words. A screen isn’t done until all ten pass.
