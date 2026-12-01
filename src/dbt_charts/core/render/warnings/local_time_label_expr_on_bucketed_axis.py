"""Detector: WARN_LOCAL_TIME_LABEL_EXPR_ON_BUCKETED_AXIS — see its `doc` in `core/diagnostics/codes_render.py` for what this fires on.

The engine decides it from the chart's authored `axis_x.labels.expr` and the x-type law over its rows
(`bind::board::local_time_label_expr`); this relays the diagnostic it raised.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import (
    WARN_LOCAL_TIME_LABEL_EXPR_ON_BUCKETED_AXIS,
    Diagnostic,
)
from dbt_charts.core.render.warnings.base import WarningContext, relay_bound


def detect(ctx: WarningContext) -> list[Diagnostic]:
    return relay_bound(ctx, WARN_LOCAL_TIME_LABEL_EXPR_ON_BUCKETED_AXIS)
