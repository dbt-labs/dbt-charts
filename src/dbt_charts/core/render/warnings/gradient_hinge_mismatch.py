"""Detector: WARN_GRADIENT_HINGE_MISMATCH — see its ``doc`` in ``core/diagnostics/codes_render.py`` for what this fires on.

The engine's bind decides it, from the scale's palette, hinge and domain and the rows; this relays the diagnostic it raised.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_GRADIENT_HINGE_MISMATCH, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, relay_bound


def detect(ctx: WarningContext) -> list[Diagnostic]:
    return relay_bound(ctx, WARN_GRADIENT_HINGE_MISMATCH)
