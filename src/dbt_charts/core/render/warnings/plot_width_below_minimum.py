"""Detector: WARN_PLOT_WIDTH_BELOW_MINIMUM — see its `doc` in
core/diagnostics/codes_render.py for what this fires on.

The fact ("the column block already claims most of the card's width") exists
only once the column block's own font-measured width is known, which needs the
executed query's rows. The engine measures it where it lays the strip out and
raises one warning per chart, carrying every number the message names.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_PLOT_WIDTH_BELOW_MINIMUM, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per chart whose support_table column block
    already claims most of the card's width."""
    return [
        Diagnostic.from_code(
            WARN_PLOT_WIDTH_BELOW_MINIMUM,
            chart=chart_id,
            message=WARN_PLOT_WIDTH_BELOW_MINIMUM.message_template.format(**params),
            fix=WARN_PLOT_WIDTH_BELOW_MINIMUM.fix_template,
        )
        for chart_id, params in engine_warnings(ctx, WARN_PLOT_WIDTH_BELOW_MINIMUM)
    ]
