"""Mark engine constants: series-label rail geometry and line-style sharing."""

from __future__ import annotations

from typing import Final

# Largest share of the chart width the series-label rail may claim; must stay below 1.
ENDPOINT_LABEL_MAX_WIDTH_FRACTION: Final[float] = 0.33
# Largest share a rail label carrying a value may take (a fifth); past it the label wraps, then drops
# the value, so a narrow card keeps its plot.
ENDPOINT_LABEL_VALUE_MAX_WIDTH_FRACTION: Final[float] = 0.2
# Separation between adjacent endpoint labels, as a multiple of the font size.
ENDPOINT_LABEL_LINE_HEIGHT_MULTIPLIER: Final[float] = 1.3

# A line palette hands out styles in plain slot order up to this many lines; from here on, lines that
# stay apart may share one, so a crowded chart keeps its variety.
LINE_STYLE_SHARE_FROM: Final[int] = 5
# Most lines one style may serve; only the last slot, the overflow, may exceed it.
LINE_STYLE_MAX_USES: Final[int] = 2
# Two lines may share a style only while their mean vertical distance stays at or above this.
LINE_STYLE_SHARE_MIN_GAP_PX: Final[float] = 40.0
# A light-ink line (a gray series under `gray_series: light_ink`) is one fixed style whatever its slot: a thin
# dither of short butt-capped dashes that reads as a lighter value of the ink, not as one more dashed series.
LIGHT_INK_LINE_WIDTH_PX: Final[float] = 1.0
LIGHT_INK_DASH_PX: Final[float] = 1.5
LIGHT_INK_GAP_PX: Final[float] = 1.5
# A light-ink line's points (its own, a dot layer's) are rings this size around the canvas, scaled to the dither.
LIGHT_INK_RING_RADIUS_PX: Final[float] = 2.5
LIGHT_INK_RING_STROKE_PX: Final[float] = 1.0
