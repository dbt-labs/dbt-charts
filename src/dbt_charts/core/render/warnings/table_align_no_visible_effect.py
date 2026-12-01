"""Detector: WARN_TABLE_ALIGN_NO_VISIBLE_EFFECT — fires on a numeric column authored `align: left` that paints identically to decimal alignment.

The engine measures it where it lays the table out and raises the warning; this
detector words it.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_TABLE_ALIGN_NO_VISIBLE_EFFECT, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one warning per numeric column authored align: left that paints identically to decimal alignment."""
    return [
        Diagnostic.from_code(
            WARN_TABLE_ALIGN_NO_VISIBLE_EFFECT,
            chart=chart_id,
            path=f"charts.{chart_id}.style.columns.{params['column']}",
            message=WARN_TABLE_ALIGN_NO_VISIBLE_EFFECT.message_template.format(
                **params
            ),
            fix=WARN_TABLE_ALIGN_NO_VISIBLE_EFFECT.fix_template,
        )
        for chart_id, params in engine_warnings(ctx, WARN_TABLE_ALIGN_NO_VISIBLE_EFFECT)
    ]
