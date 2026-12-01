"""Detector: WARN_SUPPORT_TABLE_CELL_OVERFLOW — fires when a support_table
row's neighboring cells sit closer together than the row padding, so values run together.

The engine measures the cells where it lays the strip out and raises one warning
per chart, whose ``detail`` is what the strip needed against what a band had.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_SUPPORT_TABLE_CELL_OVERFLOW, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per chart whose strip cells outgrew their band."""
    return [
        Diagnostic.from_code(
            WARN_SUPPORT_TABLE_CELL_OVERFLOW,
            chart=chart_id,
            path=f"charts.{chart_id}.support_table",
            message=WARN_SUPPORT_TABLE_CELL_OVERFLOW.message_template.format(
                chart_id=chart_id, detail=params["detail"]
            ),
            fix=WARN_SUPPORT_TABLE_CELL_OVERFLOW.fix_template,
        )
        for chart_id, params in engine_warnings(ctx, WARN_SUPPORT_TABLE_CELL_OVERFLOW)
    ]
