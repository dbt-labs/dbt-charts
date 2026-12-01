"""Detector: WARN_TABLE_NUMERIC_ALIGN_LEFT — fires on a numeric column authored `align: left` whose rendered values are not all the same width.

The engine measures it where it lays the table out and raises the warning; this
detector words it.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_TABLE_NUMERIC_ALIGN_LEFT, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one warning per numeric column authored align: left whose rendered values are not all the same width."""
    return [
        Diagnostic.from_code(
            WARN_TABLE_NUMERIC_ALIGN_LEFT,
            chart=chart_id,
            path=f"charts.{chart_id}.style.columns.{params['column']}",
            message=WARN_TABLE_NUMERIC_ALIGN_LEFT.message_template.format(**params),
            fix=WARN_TABLE_NUMERIC_ALIGN_LEFT.fix_template,
        )
        for chart_id, params in engine_warnings(ctx, WARN_TABLE_NUMERIC_ALIGN_LEFT)
    ]
