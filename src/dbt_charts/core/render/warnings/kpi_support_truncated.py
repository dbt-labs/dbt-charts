"""Detector: WARN_KPI_SUPPORT_TRUNCATED — fires when a KPI card support line was cut.

The engine measures it where it lays the card out and raises one warning per
chart; this detector words it.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_KPI_SUPPORT_TRUNCATED, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per chart whose KPI support explainer was cut."""
    return [
        Diagnostic.from_code(
            WARN_KPI_SUPPORT_TRUNCATED,
            chart=chart_id,
            field=None,
            path=f"charts.{chart_id}.support.label",
            message=WARN_KPI_SUPPORT_TRUNCATED.message_template.format(**params),
            fix=WARN_KPI_SUPPORT_TRUNCATED.fix_template,
        )
        for chart_id, params in engine_warnings(ctx, WARN_KPI_SUPPORT_TRUNCATED)
    ]
