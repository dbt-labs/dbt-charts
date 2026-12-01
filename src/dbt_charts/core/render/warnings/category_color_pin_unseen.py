"""Detector: WARN_CATEGORY_COLOR_PIN_UNSEEN — see its ``doc`` in ``core/diagnostics/codes_render.py`` for what this fires on.

The engine decides it; this relays the diagnostic it raised.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_CATEGORY_COLOR_PIN_UNSEEN, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, relay_bound


def detect(ctx: WarningContext) -> list[Diagnostic]:
    return relay_bound(ctx, WARN_CATEGORY_COLOR_PIN_UNSEEN)
