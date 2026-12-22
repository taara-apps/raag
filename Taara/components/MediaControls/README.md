# Media controls

Shuffle, Previous, Play/Pause (the filled one), Next and Repeat under the seek bar; then volume, and a row of secondary options: Lyrics, Sleep Timer, Output, Queue and More (speed, Go to Album, Go to Artist). Shuffle and Repeat use the toggle-button on state.

## Seek bar styles

The person picks one in Settings › Progress Bar; Squiggle is the default.

- **Line:** a plain 3 px line with a round thumb.
- **Squiggle:** a wave up to the playhead, a flat line after it.
- **Live Bars:** a row of level bars, the played part in `accent`.
- **Comet:** a line with a fading tail and a round head.
- **Song Shape:** thin 2 px bars on a 3 px step that follow the song’s loudness; the quiet intro and outro show as dots. The played part is `accent`, the rest `control-edge`, so the unplayed shape still shows.

All five use the same `fill` track, the same 44 px touch target and the same keyboard steps; under Reduce Motion the wave and bars stand still.

- **Category:** Content › Media and images
- **Motion:** on appear it gives a short press (scale to 94 % and back); rises 8 px and fades in, in 350 ms on the Friction curve. Nothing moves under Reduce Motion, and nothing runs longer than 5 s.
- **Tokens:** colours come from the colour tokens (accent for selection and the main action, fill for secondary controls, view for surfaces); corners from the radius scale; controls are 34–40 px tall.
