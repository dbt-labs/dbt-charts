"""Detector: WARN_PALETTE_UNSUPPORTED — see its ``doc`` in ``core/diagnostics/codes_render.py`` for what this fires on.

The compile decides a categorical palette's name, from the style as it was authored, and the engine's
bind a continuous scale's; this relays both, the categorical ones first.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_PALETTE_UNSUPPORTED, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, relay_bound


def detect(ctx: WarningContext) -> list[Diagnostic]:
    return relay_bound(ctx, WARN_PALETTE_UNSUPPORTED)
