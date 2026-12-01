"""Detector: WARN_PIE_TOTAL_EXCEEDS_INNER_RADIUS — see its `doc` in
core/diagnostics/codes_render.py for what this fires on.

The engine measures the formatted total against the hole the wheel actually
draws and raises one warning per chart (``WarningContext.geometry_warnings``).
This detector is policy-only: it words each, so the warning fires on exactly
what rendered.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_PIE_TOTAL_EXCEEDS_INNER_RADIUS, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per donut whose center total overflows the hole."""
    return [
        Diagnostic.from_code(
            WARN_PIE_TOTAL_EXCEEDS_INNER_RADIUS,
            chart=chart_id,
            path=f"charts.{chart_id}.style.total.value.format",
            field="format",
            message=WARN_PIE_TOTAL_EXCEEDS_INNER_RADIUS.message_template.format(
                chart_id=chart_id,
                formatted_value=params["formatted_value"],
                text_width=params["text_width"],
                hole_diameter=params["hole_diameter"],
                slot_width=params["slot_width"],
                slot_height=params["slot_height"],
            ),
            fix=WARN_PIE_TOTAL_EXCEEDS_INNER_RADIUS.fix_template,
        )
        for chart_id, params in engine_warnings(
            ctx, WARN_PIE_TOTAL_EXCEEDS_INNER_RADIUS
        )
    ]
