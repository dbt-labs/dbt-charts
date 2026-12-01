"""Detector: WARN_SERIES_LABEL_TRUNCATED and WARN_RAIL_VALUE_DROPPED — see their
``doc`` in ``core/diagnostics/codes_render.py`` for what each fires on.

The engine's endpoint rail raises each warning once per (chart, authored field),
carrying the count, the quoted names and the grammar the message needs: a chart
with thirty long categories has one problem, not thirty. The path points at the
key the author actually wrote — ``color`` for a series-color chart, ``y`` for a
wide-form area, which has no color key at all.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import (
    WARN_RAIL_VALUE_DROPPED,
    WARN_SERIES_LABEL_TRUNCATED,
    Diagnostic,
)
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per (chart, authored field, fate) the rail gave labels."""
    return [
        Diagnostic.from_code(
            code,
            chart=chart_id,
            field=None,
            path=f"charts.{chart_id}.{params['authored_field']}",
            message=code.message_template.format(**params),
            fix=code.fix_template.format(**params),
        )
        for code in (WARN_SERIES_LABEL_TRUNCATED, WARN_RAIL_VALUE_DROPPED)
        for chart_id, params in engine_warnings(ctx, code)
    ]
