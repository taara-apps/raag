# Patterns: everyday flows

Patterns are the shared answers to jobs every app has: getting started, changing settings, finding things, undoing mistakes and waiting. Follow them so each Taara app feels familiar from the first minute.

## Onboarding

The first minute decides whether someone stays. Show the app working as soon as possible, and teach by doing, not by touring.

### One welcome, one step

A single screen that says what the app does in one sentence and offers the one step that makes it useful, here choosing a music folder.

- No multi-page tours or carousels.
- Skip is never needed because there is only one step.
- Sample content is fine if the app would otherwise be empty.

### Ask at the moment it matters

Optional features and permissions are offered when they would first help, with the reason in plain words, never as a list at first launch.

- Say what turns on and what it connects to.
- If someone says no, don’t ask again in that session.

### Teach new features in place

After an update, mark a new feature where it lives with a small New chip that disappears once used, instead of a What’s New pop-up.

- **Do:** An empty start with one clear action.
- **Don’t:** A long tour before the app can be used.

## Settings

Settings live in one window, called Preferences on Linux and Settings on Windows, macOS and phones, reached from the main menu or Ctrl , (⌘ , on macOS). Every change applies at once.

### Pages, groups, rows

Split settings into a few pages, then into titled groups of rows. Each row is a label, an optional line of help and one control.

- At most about seven pages.
- Order by how often people change them.
- Advanced settings go last, not hidden.

### Changes apply at once

There are no Save, Apply or OK buttons in Preferences. A switch takes effect the moment it moves, and closing the window keeps everything.

- Show the result live where you can, like the seek bar style.
- Risky changes get an undo toast, not a confirm box.

### Search inside settings

When an app has more than about twenty settings, add a search field at the top of Preferences that finds rows by name and by help text.

- **Do:** The change applies the moment the switch moves.
- **Don’t:** Apply and Cancel buttons in a settings window.

## Search

Search is how people move fast. It is always one key away, forgiving, and clear about what it found.

### Forgiving results

Match typos, missing spaces, accents and loose spellings. Show results grouped as the app’s own things: songs, albums and artists, or events and places.

- Highlight why it matched, such as the lyric line.
- Update results as the person types.

### Always one key away

A search button sits in the header bar of every page that has content to find, Ctrl F opens it, and typing in a list starts a search.

- Esc closes search and puts focus back.
- The app’s content also appears in the system search, where the platform has one.

### When nothing matches

Repeat what was searched, suggest one way forward, and never show an empty page with no words.

### Recent searches

Show the last few searches when the field is empty. Keep them on the device only, and offer one row to clear them.

## Undo and destructive actions

Act first and offer undo. Ask only when an action can’t be undone or reaches other people.

### Undo by default

Most actions happen at once and show a toast with Undo for about five seconds. Ctrl Z works too, and the app remembers the last fifty actions.

- The toast names what happened and how many.
- Undo puts things back exactly where they were.

### Confirm only the irreversible

An alert asks first only when there is no undo, or when the action affects files or other people. Its title is the question, its button is the verb.

- Name the exact thing: “Delete 3 Songs”, never “Are you sure?”.
- Cancel is never the red one.
- The safe choice has focus.

### Trash before delete

Deleting a file first moves it to the Trash. Permanent deletion is a separate, labelled action that always asks.

- **Do:** Do it, then offer Undo.
- **Don’t:** A vague question with Yes and No buttons for something that could have been undone.

## Feedback, loading and errors

Say what is happening, how long it will take, and what to do when it goes wrong.

### Match the wait

Under a second: show nothing. Up to a few seconds: a small spinner beside the thing that is busy. Longer: a progress bar with a count and time left.

- Never block the whole window if only one part is busy.
- Let long jobs run in the background with a way to cancel.

### Skeletons for content

When a page’s layout is known, show grey placeholders in its shape while it loads, then fill them in place without the layout jumping.

### Errors that help

Say what went wrong in plain words and what the person can do about it. Put the message next to the thing it is about.

- No codes or stack traces in the message.
- Never blame the person.
- Offer the fix as a button when there is one.

### Banners for lasting states

A banner at the top of the content shows a state that lasts, such as working offline. A toast is for something that just happened.

### Empty, but useful

An empty page says why it’s empty and offers the next step. Use a 48 px icon in the secondary colour, a short title and one line of help.

### Quiet confirmation

Confirm finished background work with a short toast. Don’t confirm things the person can already see happen.
