"""Detector: WARN_KPI_LABEL_TRUNCATED — fires when a KPI card label was cut
because it exceeded the two-line layout slot.

The engine measures the label where it lays the card out and raises one warning
per chart, carrying the authored text; this detector words it.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_KPI_LABEL_TRUNCATED, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per chart whose KPI label was truncated."""
    return [
        Diagnostic.from_code(
            WARN_KPI_LABEL_TRUNCATED,
            chart=chart_id,
            field=None,
            path=f"charts.{chart_id}.label",
            message=WARN_KPI_LABEL_TRUNCATED.message_template.format(**params),
            fix=WARN_KPI_LABEL_TRUNCATED.fix_template,
        )
        for chart_id, params in engine_warnings(ctx, WARN_KPI_LABEL_TRUNCATED)
    ]
