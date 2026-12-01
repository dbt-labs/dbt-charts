"""Detector: WARN_TABLE_PAGE_SQUEEZED — fires when the layout slot forced a smaller table page than the table asked for.

The engine measures it where it lays the table out and raises the warning; this
detector words it.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_TABLE_PAGE_SQUEEZED, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one warning per table whose slot cut its page down."""
    return [
        Diagnostic.from_code(
            WARN_TABLE_PAGE_SQUEEZED,
            chart=chart_id,
            message=WARN_TABLE_PAGE_SQUEEZED.message_template.format(**params),
            fix=WARN_TABLE_PAGE_SQUEEZED.fix_template.format(**params),
        )
        for chart_id, params in engine_warnings(ctx, WARN_TABLE_PAGE_SQUEEZED)
    ]
