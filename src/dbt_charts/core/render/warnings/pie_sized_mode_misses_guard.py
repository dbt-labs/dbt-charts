"""Detector: WARN_PIE_SIZED_MODE_MISSES_GUARD — fires when a pie drawn in a box
other than the one it was sized in keeps a labeled mode whose wheel is below the
dominance floor of the label-free wheel.

The engine measures the labeled wheel against the label-free one where it lays the
pie out and raises one warning per placement with the mode, the ratio and the floor;
this detector turns each chart's first into a Diagnostic.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_PIE_SIZED_MODE_MISSES_GUARD, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per chart whose sized labeled mode starves its wheel."""
    warnings: dict[str, Diagnostic] = {}
    for chart_id, params in engine_warnings(ctx, WARN_PIE_SIZED_MODE_MISSES_GUARD):
        if chart_id not in warnings:
            warnings[chart_id] = Diagnostic.from_code(
                WARN_PIE_SIZED_MODE_MISSES_GUARD,
                chart=chart_id,
                field=None,
                path=f"charts.{chart_id}.height",
                message=WARN_PIE_SIZED_MODE_MISSES_GUARD.message_template.format(
                    chart_id=chart_id,
                    mode=params["mode"],
                    ratio=float(params["ratio"]),
                    floor=float(params["floor"]),
                ),
                fix=WARN_PIE_SIZED_MODE_MISSES_GUARD.fix_template,
            )
    return list(warnings.values())
