"""Detector: WARN_SERIES_LABELS_REPEAT_WORD — see its `doc` in `core/diagnostics/codes_render.py` for what this fires on.

The engine decides it from the series labels it draws, words included; this relays the diagnostic it raised.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_SERIES_LABELS_REPEAT_WORD, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, relay_bound


def detect(ctx: WarningContext) -> list[Diagnostic]:
    return relay_bound(ctx, WARN_SERIES_LABELS_REPEAT_WORD)
