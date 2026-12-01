"""Detector: WARN_KPI_ALIGN_OVERFLOW — fires when an authored `style.align` could not apply because a text run overflowed the card.

The engine measures it where it lays the card out and raises one warning per
chart; this detector words it.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_KPI_ALIGN_OVERFLOW, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per chart whose authored align could not apply."""
    return [
        Diagnostic.from_code(
            WARN_KPI_ALIGN_OVERFLOW,
            chart=chart_id,
            field=None,
            path=f"charts.{chart_id}.style.align",
            message=WARN_KPI_ALIGN_OVERFLOW.message_template.format(**params),
            fix=WARN_KPI_ALIGN_OVERFLOW.fix_template,
        )
        for chart_id, params in engine_warnings(ctx, WARN_KPI_ALIGN_OVERFLOW)
    ]
