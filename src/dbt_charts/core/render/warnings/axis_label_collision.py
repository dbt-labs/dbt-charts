"""Detector: WARN_AXIS_LABEL_COLLISION — see its `doc` in
core/diagnostics/codes_render.py for what this fires on.

The engine raises the warning at the point its overlap strategies (skip/tilt) give
up on an x axis; this detector words each one from its params.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_AXIS_LABEL_COLLISION, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per chart whose x-axis labels never fit."""
    return [
        Diagnostic.from_code(
            WARN_AXIS_LABEL_COLLISION,
            chart=chart_id,
            path=f"charts.{chart_id}.x",
            field=params["field"],
            message=WARN_AXIS_LABEL_COLLISION.message_template.format(**params),
            fix=WARN_AXIS_LABEL_COLLISION.fix_template,
        )
        for chart_id, params in engine_warnings(ctx, WARN_AXIS_LABEL_COLLISION)
    ]
