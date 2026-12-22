# Quality

How this system was checked, and what it scored. Every score below comes from rendering the real files and measuring them, not from reading the code.

## Components: 500 / 500

All 141 components, in light and dark, were scored out of 500 on five checks of 100 each:

- **Contrast:** text at least 4.5 : 1 on its surface (3 : 1 for large text, icons and control edges), measured on the composited pixels, including text over pictures and gradients.
- **Targets:** every control at least 24 px, most 34–40 px, 44 px on touch. Two named exceptions: alphabet-index letters and token remove buttons, both 24 px.
- **Fit:** no text clipped, wrapped badly or overflowing its box.
- **Tokens:** every colour, corner and size comes from the token scales.
- **Principles:** one selection style, one shape family, one control per job, as the brand book sets out.

Before the fixes the set scored 466.3. The design audit found 29 issues, each now fixed.

## Design audit

Each component was checked against Nielsen’s usability heuristics, Norman’s design principles, Krug’s “don’t make me think”, Refactoring UI, Fitts’s and Hick’s laws, and WCAG 2.2. The full audit, with each finding and its fix, is the document “Taara HIG design audit”.

## Motion

Every one of the 282 component previews animates on appear. All finish within 5 s, all stand still under Reduce Motion, and the final frame of each matches its static design exactly.

## Icons: 499 / 500

All 2,205 icons were rendered and checked: every line inside the 20 × 20 live area, one 1.8 px line with round ends, ink at 16 px between 8 % and 40 % of the square, contrast in light and dark, and one unique name each. 21 icons are light or dense by nature and are named in the Icons component; with them allowed the score is 500.

## App icons

The App icons rules were checked against the Taara HIG App icons page and the real icons: for example Raag’s tile, rgb(91, 28, 18), is exactly its hue rgb(228, 70, 45) at 40 %.

## Where to see it

The Taara UI canvas holds every board in light and dark: Foundations, all components by category, App icons and Icons, each with its checks.
