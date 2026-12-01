"""Detector: WARN_LINE_JOINS_MISSING_PERIODS — see its `doc` in `core/diagnostics/codes_render.py` for what this fires on.

The engine decides it from the rows it draws and the line it breaks; this relays the diagnostic it raised.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_LINE_JOINS_MISSING_PERIODS, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, relay_geometry


def detect(ctx: WarningContext) -> list[Diagnostic]:
    return relay_geometry(ctx, WARN_LINE_JOINS_MISSING_PERIODS)
