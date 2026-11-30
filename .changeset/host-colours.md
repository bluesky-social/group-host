---
default: minor
---

# A host's operator sets the colour that acts, and the console's palette

`PRIMARY_COLOR` and `PRIMARY_COLOR_DARK`, each `#rgb` or `#rrggbb`, make the console's buttons, links and marks the operator's colour, with their hover, wash and link line mixed from it and the text on a button whichever of white or the page's ink reads better. Without a dark one, the light one is lifted lighter. `PALETTE` sets the rest of the console, its paper, cards, lines and ink: `paper`, its own warm one, or a gray faintly tinted to go with a primary colour, `slate` (blue), `neutral` (none), `sage` (green) or `mauve` (purple). `getBrand` answers them as `colors` and `palette`; the host refuses to start on any other colour or palette. In dark, the quietest text reads more clearly on the console's wells.
