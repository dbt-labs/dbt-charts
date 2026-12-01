"""Detector: WARN_SCATTER_STACKED_IN_COLUMNS — see its `doc` in `core/diagnostics/codes_render.py` for what this fires on.

The engine decides it from the rows it draws; this relays the diagnostic it raised.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_SCATTER_STACKED_IN_COLUMNS, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, relay_bound


def detect(ctx: WarningContext) -> list[Diagnostic]:
    return relay_bound(ctx, WARN_SCATTER_STACKED_IN_COLUMNS)
