"""Detector: WARN_SPARK_LABEL_TRUNCATED — fires when spark-bar row labels were
cut to fit their column.

The engine counts the cut labels where it lays the rows out and raises one
warning per chart; this detector words it.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_SPARK_LABEL_TRUNCATED, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per chart with truncated spark bar labels."""
    return [
        Diagnostic.from_code(
            WARN_SPARK_LABEL_TRUNCATED,
            chart=chart_id,
            field=None,
            path=f"charts.{chart_id}.y",
            message=WARN_SPARK_LABEL_TRUNCATED.message_template.format(**params),
            fix=WARN_SPARK_LABEL_TRUNCATED.fix_template,
        )
        for chart_id, params in engine_warnings(ctx, WARN_SPARK_LABEL_TRUNCATED)
    ]
