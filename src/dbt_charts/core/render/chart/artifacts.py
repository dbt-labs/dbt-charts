"""Render data types for the chart render pipeline."""

from __future__ import annotations

from typing import Any

# Shared by render functions so their signatures don't each carry their own
# copy of this annotation.
ChartRenderData = list[dict[str, Any]]
