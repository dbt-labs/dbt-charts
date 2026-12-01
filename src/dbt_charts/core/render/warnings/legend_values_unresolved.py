"""Detector: WARN_LEGEND_VALUES_UNRESOLVED — see its `doc` in `core/diagnostics/codes_render.py` for what this fires on.

The engine decides it from the legend domain it draws, aliases and the layered shared scale included; this relays the diagnostic it raised.
`bind::owner::speaker` says which route speaks for a chart: the engine's bind or chart-renderer's payload feed, so one raises it.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_LEGEND_VALUES_UNRESOLVED, Diagnostic
from dbt_charts.core.render.warnings.base import (
    WarningContext,
    relay_bound,
    relay_geometry,
)


def detect(ctx: WarningContext) -> list[Diagnostic]:
    return [
        *relay_bound(ctx, WARN_LEGEND_VALUES_UNRESOLVED),
        *relay_geometry(ctx, WARN_LEGEND_VALUES_UNRESOLVED),
    ]
