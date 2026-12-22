# App icons

Each Taara app has one icon from the Night set: a real object that comes from the app’s name, drawn in light tints of one hue on a deep tile of that hue, with a small Taara star inlaid in the object. The icons themselves are in the **App icons** asset group (`project/assets/App-icons/`); these rules come from the Taara HIG App icons page and the App icons board on the Taara UI canvas.

| App | Object | Angle |
| --- | --- | --- |
| Raag | tanpura | long, 40° |
| Din | calendar pad | flat, −8° |
| Lekha | ledger | flat, −8° |
| Panna | pen | long, 40° |
| Yaad | note | flat, −8° |
| Peti | chest | flat, −8° |
| Taara | the Taara mark, gold on ink | — |

## The family rules

- **Tile.** A squircle (superellipse, n = 5), 448 × 448 px centred on the 512 grid, leaving 32 px all round. Under it sits a small flat shadow: the same shape 6 px lower in black at about 12 % opacity. Everything in the icon is clipped to the tile.
- **Colour.** Tile = hue with 60 % black. Cast shadow 80 % black, dark parts 40 % black; paper and faces get 25, 50 or 75 % white. These are the only colours in an icon: one hue and its ramp, with no black, grey or white of their own. Only the Taara mark has two hues: gold on ink. Shown: Raag’s ramp, measured from its icon.
- **Edge.** A 5 px line drawn just inside the tile edge, in the app’s 50 % tint at 22 % opacity. It is barely visible on light backgrounds but keeps the deep tile from vanishing on a black dock or dark wallpaper. It follows the squircle exactly. Shown: a tile corner on black, enlarged.
- **One object.** One object that comes from the app’s name, large enough to be the whole icon. No sparkles, no background scene, no second object and no text or letters; the star belongs inside the object, not beside it.
- **Angle.** Flat, wide objects (a calendar, a book, a chest) tilt −8°, right side up, so they look placed on a table and not stuck to the tile. Long, thin objects (an instrument neck, a pen) run at about 40°, rising to the top right.
- **Light.** Light always comes from the top left. Each part gets one base tone, plus one darker tone on the side facing the bottom right. That is all the shading there is: no highlights, gradients, glass, glow, texture or inner shadows.
- **Cast shadow.** A flat copy of the object’s outline, 22 px right and 24 px down on the 512 grid, in the hue with 80 % black. No blur and no transparency. Because the light is top left, it always falls to the bottom right and is clipped by the tile.
- **Distinct hues.** No two apps share a hue, and neighbouring hues should be far apart on the colour wheel, so they stay apart in a dock at 32 px. Before choosing a hue for a new app, put its tile beside every existing one at 32 px and check you can still tell them apart.

## Building a long icon (40°)

For long objects such as Raag’s tanpura or Panna’s pen.

1. **Pick an object with roots and its hue.** Something a person in India knows by sight: an instrument, a craft tool, a household thing. It should come from the app’s name (Raag → tanpura, Din → calendar, Peti → chest). Pick one hue that no other app uses, then work out the ramp: tile = hue × 0.4 (60 % black), dark parts × 0.6, cast shadow × 0.2, tints = hue mixed 25 / 50 / 75 % with white. Raag: hue #e4462d, tile #5b1c12.
2. **One round mass, big and cropped.** Draw the main body as one round mass in the 50 % tint, with its darker side in the 25 % tint at the bottom right. At least one part runs off the tile edge; the clip does the crop, never a hard straight cut inside the tile.
3. **One long line at 40°.** The second shape is a long line (neck, handle, pen) on the 40° diagonal, rising to the top right. Body colour is the full hue, its underside 40 % black. Keep it thick enough to survive at 32 px. Small parts on it, such as pegs, go in the dark tone and sit behind it.
4. **The flat cast shadow.** Duplicate every part of the object as one flat silhouette in the hue with 80 % black (Raag #2e0e09). Move it 22 px right and 24 px down on the 512 grid and put it behind the object. No blur, no opacity and no gradient; the tile clips it like everything else.
5. **One craft detail.** Add one detail the real object has: an inlay ring, stitching, rivets or a clasp. Draw it in the tile colour or the dark tone, so it reads as cut into the surface. Raag’s is a dotted ring. One detail only.
6. **Inlay the star.** Put the four-point Taara star in the middle of that detail in the tile colour, as if it were inlaid in the same material. Never stick it on top as a badge, and never give it its own shadow, outline or a second colour (gold-on-ink is for the Taara mark only).
7. **Fine lines and the edge.** If the object has fine parts, such as strings, wires or ruled lines, draw them as one set of 3 px lines in the 75 % tint, evenly spaced. Never mix two sets. Last, add the 5 px edge: a line just inside the tile in the 50 % tint at 22 % opacity.
8. **Few parts, check it small.** Count the shapes and compare with Raag. If yours needs many more, merge or drop parts. Put it beside Raag and the rest of the set at 512, 64 and 32 px, on light and on black. At 32 px the object should still be named at a glance and its hue should not be confused with any other app’s.

## Building a flat icon (−8°)

For flat objects such as Din, Lekha and Peti. The sizes here are measured from the real Din icon.

1. **Pick a flat object and its hue.** A flat, wide object that comes from the app’s name: a calendar (Din), a ledger (Lekha), a chest (Peti), a note (Yaad). Work out the ramp the same way as for any icon: tile = hue × 0.4, cast shadow × 0.2, dark parts × 0.6, tints 25 / 50 / 75 % white. Shown: Din’s ramp, measured from its tile.
2. **Draw the face whole and centred.** Unlike the long icons, a flat object is not cropped: draw it whole, with the tile showing on every side. On Din the object is about three quarters of the tile wide. The face is the lightest tint (75 %); a band or lid can take the full hue.
3. **Give it a side.** Light is top left, so the object’s thickness shows on the right and bottom edges, in a darker tone than the face (the 50 % tint). Keep it one simple strip, like the edge of Din’s pad or Lekha’s pages.
4. **Tilt it −8°.** Turn the whole object −8° around its centre, right side up, so it looks laid on a table and not stuck flat on the tile. Check it is still whole and not touching the tile edge after turning.
5. **Cast a flat shadow.** A flat silhouette of the turned object in the hue with 80 % black, moved 22 px right and 24 px down, behind it. No blur, no transparency. On a whole object the shadow shows as a dark band along the right and bottom.
6. **Add one craft detail.** One detail the real object has, in the dark tone (40 % black): binding rings on Din, a strap on Lekha, metal bands on Peti. Rings and clasps may rise above the face, but stay inside the tile.
7. **Inlay the star, add the marks.** The Taara star sits in the middle of the face in the full hue, as if printed or set into it. Then one set of small marks, such as Din’s dots, in the 50 % tint, leaving space round the star.
8. **Compare with the flat set.** Put it beside Din, Lekha and Peti at 512, 64 and 32 px, on light and on black. All flat objects should sit at the same size and the same −8° turn, so the set looks like a row of things on one table.

## Do and don’t

- **Do:** Draw one real object with roots, big and cropped by the tile, with the star set into its own decoration.
- **Don’t:** A plain sign on a shared tile reads as any app, not as this one. `oldraag.png` shows this.
- **Don’t:** No highlights, gradients, glass or glow: matte light with a base tone and a darker side.
- **Don’t:** One object. Nothing floats around it.
- **Do:** The star is an inlay inside the object’s own detail, never stuck on top.

## Tool icons

Peti’s tools use the same tile, tones, edge and cast shadow. Each takes the hue of its group and shows a simple sign in place of an object, because a page of a hundred objects would be too busy. See `tools.png`.

## Check it small

Before an icon ships, look at it beside the whole set at 512, 64 and 32 px, on light and on black. At 32 px the object should still be named at a glance and its hue told apart from every other app’s.
