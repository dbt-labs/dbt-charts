"""Detector: WARN_LAYER_X_DOMAIN_PAINT_ORDER — see its `doc` in
core/diagnostics/codes_render.py for what this fires on.

The engine declines to place a layer's own x categories into the base's order
where the base states none, and raises one warning per chart carrying the
count, the sampled values and the x field; this words each as a Diagnostic.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_LAYER_X_DOMAIN_PAINT_ORDER, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per chart whose shared x domain is paint-ordered."""
    return [
        Diagnostic.from_code(
            WARN_LAYER_X_DOMAIN_PAINT_ORDER,
            chart=chart_id,
            field=params["x_field"],
            path=f"charts.{chart_id}.x",
            message=WARN_LAYER_X_DOMAIN_PAINT_ORDER.message_template.format(**params),
            fix=WARN_LAYER_X_DOMAIN_PAINT_ORDER.fix_template,
        )
        for chart_id, params in engine_warnings(ctx, WARN_LAYER_X_DOMAIN_PAINT_ORDER)
    ]
