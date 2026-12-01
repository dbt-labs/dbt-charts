"""Detector: WARN_LAYERED_CHART_SHARED_Y_AXIS_SCALE_MISMATCH — see its `doc` in `core/diagnostics/codes_render.py` for what this fires on.

The engine decides it from the y axis the chart is drawn with (`bind::plot::layered_scale::detect`): the engine's own bind for a chart it
draws, chart-renderer's payload for a chart it draws. A chart is on one route, so no diagnostic is relayed twice.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import (
    WARN_LAYERED_CHART_SHARED_Y_AXIS_SCALE_MISMATCH,
    Diagnostic,
)
from dbt_charts.core.render.warnings.base import (
    WarningContext,
    relay_bound,
    relay_geometry,
)


def detect(ctx: WarningContext) -> list[Diagnostic]:
    return [
        *relay_bound(ctx, WARN_LAYERED_CHART_SHARED_Y_AXIS_SCALE_MISMATCH),
        *relay_geometry(ctx, WARN_LAYERED_CHART_SHARED_Y_AXIS_SCALE_MISMATCH),
    ]
