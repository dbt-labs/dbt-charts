"""Detector: WARN_LAYER_DATA_OUTSIDE_DOMAIN: see its `doc` in
core/diagnostics/codes_render.py for what this fires on.

The engine decides it, one warning per chart, column and pinned domain, anchored on the layer's own
`axis_y.scale.domain` or the chart's `style.axis_y.scale.continuous.domain`; this relays the
diagnostics it raised.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_LAYER_DATA_OUTSIDE_DOMAIN, Diagnostic
from dbt_charts.core.render.warnings.base import WarningContext, relay_bound


def detect(ctx: WarningContext) -> list[Diagnostic]:
    return relay_bound(ctx, WARN_LAYER_DATA_OUTSIDE_DOMAIN)
