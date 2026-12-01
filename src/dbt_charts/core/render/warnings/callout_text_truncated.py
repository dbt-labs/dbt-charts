"""Detector: WARN_CALLOUT_TEXT_TRUNCATED — fires when callout text was cut to fit
its card.

The engine raises one warning per cut field, carrying the authored text; this
detector words it once per (chart, field).
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_CALLOUT_TEXT_TRUNCATED, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per (chart, authored_field) whose callout text was truncated."""
    first = {
        (chart_id, params["authored_field"]): params
        for chart_id, params in reversed(
            list(engine_warnings(ctx, WARN_CALLOUT_TEXT_TRUNCATED))
        )
    }
    return [
        Diagnostic.from_code(
            WARN_CALLOUT_TEXT_TRUNCATED,
            chart=chart_id,
            field=None,
            path=f"charts.{chart_id}.{field}",
            message=WARN_CALLOUT_TEXT_TRUNCATED.message_template.format(**params),
            fix=WARN_CALLOUT_TEXT_TRUNCATED.fix_template,
        )
        for (chart_id, field), params in first.items()
    ]
