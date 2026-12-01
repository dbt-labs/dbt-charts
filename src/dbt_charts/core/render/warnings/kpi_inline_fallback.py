"""Detector: WARN_KPI_INLINE_VARIANT_FALLBACK_TO_STACKED — fires when an inline KPI fell back to the stacked layout.

The engine measures it where it lays the card out and raises one warning per
chart; this detector words it.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import (
    WARN_KPI_INLINE_VARIANT_FALLBACK_TO_STACKED,
    Diagnostic,
)
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per chart whose inline KPI fell back to stacked."""
    return [
        Diagnostic.from_code(
            WARN_KPI_INLINE_VARIANT_FALLBACK_TO_STACKED,
            chart=chart_id,
            field=None,
            path=f"charts.{chart_id}.style.variant",
            message=WARN_KPI_INLINE_VARIANT_FALLBACK_TO_STACKED.message_template.format(
                **params
            ),
            fix=WARN_KPI_INLINE_VARIANT_FALLBACK_TO_STACKED.fix_template,
        )
        for chart_id, params in engine_warnings(
            ctx, WARN_KPI_INLINE_VARIANT_FALLBACK_TO_STACKED
        )
    ]
