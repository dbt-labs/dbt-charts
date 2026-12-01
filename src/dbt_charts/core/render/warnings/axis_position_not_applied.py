"""Detector: WARN_AXIS_POSITION_NOT_APPLIED — see its ``doc`` in ``core/diagnostics/codes_render.py`` for what this fires on.

The engine's bar bind settles the axis edges and decides it; this relays the diagnostic it raised.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_AXIS_POSITION_NOT_APPLIED, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, relay_bound


def detect(ctx: WarningContext) -> list[Diagnostic]:
    return relay_bound(ctx, WARN_AXIS_POSITION_NOT_APPLIED)
