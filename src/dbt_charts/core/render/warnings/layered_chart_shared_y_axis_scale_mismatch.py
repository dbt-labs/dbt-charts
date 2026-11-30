"""Detector: WARN_LAYERED_CHART_SHARED_Y_AXIS_SCALE_MISMATCH — see its `doc`
in core/diagnostics/codes_render.py for what this fires on.

The engine decides it (a chart with typed overlay layers on one shared y scale,
one series reaching under 6% of that axis); this module relays it. The
diagnostic marks where each series was authored: `path` on the widest and
`related` on the one that gets crushed; the engine names both paths.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import (
    WARN_LAYERED_CHART_SHARED_Y_AXIS_SCALE_MISMATCH,
    Diagnostic,
    RelatedLocation,
)
from dbt_charts.core.render.warnings.base import WarningContext, engine_warnings


def detect(ctx: WarningContext) -> list[Diagnostic]:
    """Return one Diagnostic per layered chart the engine found a crushed y series in."""
    warnings: list[Diagnostic] = []
    seen: set[str] = set()
    for chart_id, params in engine_warnings(
        ctx, WARN_LAYERED_CHART_SHARED_Y_AXIS_SCALE_MISMATCH
    ):
        if chart_id in seen:
            continue
        seen.add(chart_id)
        warnings.append(
            Diagnostic.from_code(
                WARN_LAYERED_CHART_SHARED_Y_AXIS_SCALE_MISMATCH,
                chart=chart_id,
                field=None,
                path=params["path_a"],
                related=(
                    RelatedLocation(
                        path=params["path_b"],
                        message=(
                            f"{params['col_b']!r} reaches {params['reach']:.1%} of "
                            "the axis — this is the series that flattens"
                        ),
                    ),
                ),
                message=WARN_LAYERED_CHART_SHARED_Y_AXIS_SCALE_MISMATCH.message_template.format(
                    **params
                ),
                fix=WARN_LAYERED_CHART_SHARED_Y_AXIS_SCALE_MISMATCH.fix_template,
            )
        )
    return warnings
