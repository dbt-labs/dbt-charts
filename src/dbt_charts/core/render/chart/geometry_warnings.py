"""Render-time capture of the warnings the engine raises about a laid-out chart.

Mirrors ``plot_width_floor_record.py``'s ContextVar-sink shape: a band, panel or
label-slot width is a fact of the laid-out chart, so the engine reports it as a
warning and the matching detector (``render/warnings``) turns the captured
params into a ``Diagnostic``. ``_collect_render_warnings`` opens the sink around
its render pass; ``engine.py`` records into it; ``WarningContext.geometry_warnings``
carries the result.
"""

from __future__ import annotations

import contextvars
from collections.abc import Generator, Mapping
from contextlib import contextmanager
from typing import Any

from dbt_charts.core.compile.models.chart.resolved import (
    ResolvedChart,
    ResolvedPieChart,
)
from dbt_charts.core.compile.models.chart.resolved._base import (
    _CartesianResolvedChartFields,
)
from dbt_charts.core.compile.models.primitives import PieMode
from dbt_charts.core.diagnostics import WARN_LEGEND_POSITION_WIDTH_FALLBACK

EngineParams = dict[str, Any]  # type-state: explicit_any — engine warning params
# chart id -> warning code -> the engine's params for each time it raised it.
GeometryWarnings = dict[str, dict[str, list[EngineParams]]]

_sinks: contextvars.ContextVar[tuple[GeometryWarnings, ...]] = contextvars.ContextVar(
    "geometry_warning_sinks", default=()
)
# chart id -> the narrowest painted width its placement warnings were recorded at.
_placement_widths: contextvars.ContextVar[tuple[dict[str, float], ...]] = (
    contextvars.ContextVar("geometry_placement_widths", default=())
)


# A donut's total wider than its hole is one record per chart: the last painted placement
# that overflows writes it, and a narrower placement's claim of the other warnings never
# clears it, since the hole depends on the slot's height as well as its width. A column
# block's share of its card is one record per chart too, written by whichever render of
# the chart measures it last, a sizing probe included: the chart-renderer measures the
# block at the slot pass, which a painted placement does not repeat.
KEPT_GEOMETRY_WARNINGS = frozenset(
    {"WARN-PIE-TOTAL-EXCEEDS-INNER-RADIUS", "WARN-PLOT-WIDTH-BELOW-MINIMUM"}
)


@contextmanager
def collect_geometry_warnings() -> Generator[GeometryWarnings]:
    """Open a fresh sink; yield the collected map of chart id to code to params."""
    collected: GeometryWarnings = {}
    token = _sinks.set((*_sinks.get(), collected))
    widths_token = _placement_widths.set((*_placement_widths.get(), {}))
    try:
        yield collected
    finally:
        _placement_widths.reset(widths_token)
        _sinks.reset(token)


def claim_placement(chart_id: str, width: float) -> bool:
    """Whether a painted render at `width` speaks for the chart's placement warnings.

    A chart placed twice is judged at its narrowest placement, where crowding shows;
    a render at the same width replaces an earlier one. With no sink open every
    render claims.
    """
    widths = _placement_widths.get()
    if not widths:
        return True
    recorded = widths[-1].get(chart_id)
    if recorded is not None and width > recorded:
        return False
    widths[-1][chart_id] = width
    return True


def reset_geometry_warnings(chart_id: str) -> None:
    """Forget what an earlier painted render of the chart raised, once a render at its
    narrowest placement so far replaces it."""
    sinks = _sinks.get()
    if sinks:
        kept = {
            code: found
            for code, found in sinks[-1].pop(chart_id, {}).items()
            if code in KEPT_GEOMETRY_WARNINGS
        }
        if kept:
            sinks[-1][chart_id] = kept


def record_geometry_warning(code: str, params: EngineParams) -> None:
    """Record a warning into the innermost open sink; a no-op with none open."""
    sinks = _sinks.get()
    if sinks:
        found = sinks[-1].setdefault(params["chart_id"], {})
        if code in KEPT_GEOMETRY_WARNINGS:
            found[code] = [params]
        else:
            found.setdefault(code, []).append(params)


def record_legend_width_fallbacks(
    sink: GeometryWarnings, charts: Mapping[str, tuple[ResolvedChart, PieMode | None]]
) -> None:
    """Record, for every placed chart the resolved board says a narrow card moved off
    its authored key edge, the warning the engine raises when it lays that chart out
    (the engine's params). A chart the sink already holds the warning for was drawn
    by the engine, which spoke for it; this covers the boards the current renderer
    draws, until it is deleted."""
    for chart_id, (chart, pie_mode) in charts.items():
        if (
            chart_id in sink
            and WARN_LEGEND_POSITION_WIDTH_FALLBACK.code in sink[chart_id]
        ):
            continue
        if isinstance(chart, ResolvedPieChart):
            attachment = None if pie_mode is None else chart.attachment_in(pie_mode)
            if attachment is None or attachment.overridden_edge is None:
                continue
            authored_edge, resolved_edge = (
                attachment.overridden_edge,
                attachment.placement,
            )
        elif isinstance(chart, _CartesianResolvedChartFields):
            if chart.legend.position_overridden_by_width is None:
                continue
            authored_edge = chart.legend.position_overridden_by_width
            resolved_edge = chart.legend.position.edge
        else:
            continue
        params = {
            "chart_id": chart_id,
            "authored_edge": "key.type: direct"
            if authored_edge == "direct"
            else f"key.legend.position.edge: {authored_edge}",
            "resolved_edge": resolved_edge,
        }
        sink.setdefault(chart_id, {}).setdefault(
            WARN_LEGEND_POSITION_WIDTH_FALLBACK.code, []
        ).append(params)
