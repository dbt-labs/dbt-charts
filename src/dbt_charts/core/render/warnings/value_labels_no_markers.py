"""Detector: WARN_VALUE_LABELS_NO_MARKERS — see its `doc` in `core/diagnostics/codes_render.py` for what this fires on.

The engine decides it from the laid-out labels, anchor and field included; this relays the diagnostic it raised.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_VALUE_LABELS_NO_MARKERS, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, relay_geometry


def detect(ctx: WarningContext) -> list[Diagnostic]:
    return relay_geometry(ctx, WARN_VALUE_LABELS_NO_MARKERS)
