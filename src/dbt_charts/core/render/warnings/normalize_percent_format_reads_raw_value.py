"""Detector: WARN_NORMALIZE_PERCENT_FORMAT_READS_RAW_VALUE — see its `doc` in `core/diagnostics/codes_render.py` for what this fires on.

The engine decides it from the format the chart's measure axis would print and the raw values of each stack group
(`bind::families::cartesian::normalize_percent_format`); this relays the diagnostic it raised.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import (
    WARN_NORMALIZE_PERCENT_FORMAT_READS_RAW_VALUE,
    Diagnostic,
)
from dbt_charts.core.render.warnings.base import WarningContext, relay_bound


def detect(ctx: WarningContext) -> list[Diagnostic]:
    return relay_bound(ctx, WARN_NORMALIZE_PERCENT_FORMAT_READS_RAW_VALUE)
