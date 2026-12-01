"""Detector: WARN_ANNOTATION_NOTHING_DRAWN: see the code's `doc` in
core/diagnostics/codes_render.py.

The engine decides it: the bind raises one warning per annotation whose scope has nothing to
draw, and the layout one per annotation it placed nowhere. This relays the diagnostics it raised;
`bind::owner::speaker` says whether the bind or chart-renderer's payload feed raised it for a chart.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_ANNOTATION_NOTHING_DRAWN, Diagnostic
from dbt_charts.core.render.warnings.base import (
    WarningContext,
    relay_bound,
    relay_geometry,
)


def detect(ctx: WarningContext) -> list[Diagnostic]:
    return [
        *relay_bound(ctx, WARN_ANNOTATION_NOTHING_DRAWN),
        *relay_geometry(ctx, WARN_ANNOTATION_NOTHING_DRAWN),
    ]
