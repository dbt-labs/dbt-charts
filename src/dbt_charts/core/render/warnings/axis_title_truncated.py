"""Detector: WARN_AXIS_TITLE_TRUNCATED — see its ``doc`` in
``core/diagnostics/codes_render.py`` for what this fires on.

The engine raises one warning per axis title its wrap cut with an ellipsis. The
path points at the authored YAML field ("x_label" or "y_label") so the editor
squiggle lands on the right line: horizontal bars swap the plot's channels, but
the warning always carries the authored field name.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_AXIS_TITLE_TRUNCATED, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per (chart, authored_field) whose axis title was truncated."""
    return [
        Diagnostic.from_code(
            WARN_AXIS_TITLE_TRUNCATED,
            chart=chart_id,
            field=None,
            path=f"charts.{chart_id}.{params['authored_field']}",
            message=WARN_AXIS_TITLE_TRUNCATED.message_template.format(**params),
            fix=WARN_AXIS_TITLE_TRUNCATED.fix_template,
        )
        for chart_id, params in engine_warnings(ctx, WARN_AXIS_TITLE_TRUNCATED)
    ]
