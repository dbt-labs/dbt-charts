"""Series-name ink contrast floors. Accessibility minimums, never authorable."""

from __future__ import annotations

from typing import Final

# Floor for a dark series name painted inside its own band: on a mid-tone band no ink in the
# band's hue clears 4.5 (even white reaches 4.2 on a mid green), only near-black does.
SERIES_NAME_DARK_INK_MIN_CONTRAST: Final[float] = 3.0
# How far past its band's own chroma a dark band name's ink may go; the gamut-maximal ink glows.
SERIES_NAME_DARK_INK_CHROMA_STRETCH: Final[float] = 1.5
# A dark band leaves room for a light name to sit paler and quieter than a dark name does on a
# mid band: a higher floor, and half the band's chroma so the name does not glow.
SERIES_NAME_LIGHT_INK_MIN_CONTRAST: Final[float] = 4.0
SERIES_NAME_LIGHT_INK_CHROMA_STRETCH: Final[float] = 0.5
