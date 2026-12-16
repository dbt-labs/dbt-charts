"""Axis engine constants."""

from __future__ import annotations

from typing import Final

# Clear space a log axis's labels keep between neighbors, wider than the theme's `labels.min_gap` so each label
# visibly sits under its own gridline when only a few of the 1..9 rungs print.
LOG_LABEL_MIN_GAP_PX: Final[float] = 32.0
# The least gap a log axis's tightest rungs (its 9 and 10) may have for every mantissa to stay a gridline; below it
# the gridlines and ticks thin to decades, so the 6-7-8-9 rungs do not close into a dark band against the next decade.
LOG_GRID_MIN_GAP_PX: Final[float] = 4.0
