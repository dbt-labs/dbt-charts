"""Detector: WARN_CHART_TITLE_TRUNCATED — fires when a chart title or subtitle
was cut with an ellipsis during the title-overflow pass.

The engine reports each cut (``WarningContext.geometry_warnings``), with the field
and the text as authored; one ``Diagnostic`` fires per (chart, authored_field) pair
so title and subtitle each get a squiggle on their own YAML line.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_CHART_TITLE_TRUNCATED, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per (chart, authored_field) whose title was truncated."""
    return [
        Diagnostic.from_code(
            WARN_CHART_TITLE_TRUNCATED,
            chart=chart_id,
            field=None,
            path=f"charts.{chart_id}.{params['authored_field']}",
            message=WARN_CHART_TITLE_TRUNCATED.message_template.format(
                chart_id=chart_id,
                authored_field=params["authored_field"],
                authored_text=params["authored_text"],
            ),
            fix=WARN_CHART_TITLE_TRUNCATED.fix_template,
        )
        for chart_id, params in engine_warnings(ctx, WARN_CHART_TITLE_TRUNCATED)
    ]
