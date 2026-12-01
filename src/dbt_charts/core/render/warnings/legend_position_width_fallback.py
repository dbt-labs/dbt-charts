"""Detector: WARN_LEGEND_POSITION_WIDTH_FALLBACK — see its `doc` in
core/diagnostics/codes_render.py for what this fires on.

The engine decides the fallback where it lays the legend out, at the width the card is
placed at, and raises one warning per chart (``WarningContext.geometry_warnings``): the
authored edge as the author wrote it (``key.legend.position.edge: left``, or
``key.type: direct``) and the edge the legend stands on instead. This detector turns each
into a Diagnostic at the chart's ``style.key``.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_LEGEND_POSITION_WIDTH_FALLBACK, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per chart whose width forced its legend off the authored edge."""
    return [
        Diagnostic.from_code(
            WARN_LEGEND_POSITION_WIDTH_FALLBACK,
            chart=chart_id,
            path=f"charts.{chart_id}.style.key",
            field="key",
            message=WARN_LEGEND_POSITION_WIDTH_FALLBACK.message_template.format(
                **params
            ),
            fix=WARN_LEGEND_POSITION_WIDTH_FALLBACK.fix_template,
        )
        for chart_id, params in engine_warnings(
            ctx, WARN_LEGEND_POSITION_WIDTH_FALLBACK
        )
    ]
