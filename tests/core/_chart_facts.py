"""A `ChartFacts` for a detector test: the engine's facts projected from a chart the test holds.

The engine fills these fields in a real render (`warnings/chart_facts.py`); a unit test of a detector
has no compiled board, so it projects the few facts a detector reads from the chart it built.
"""

from __future__ import annotations

from typing import Any

from dbt_charts.core.compile.models.chart.resolved import ResolvedChart
from dbt_charts.core.render.warnings.chart_facts import (
    AxisFacts,
    ChannelFacts,
    ChartFacts,
    drawn_charts_from_resolve,
    drawn_fields,
)
from dbt_charts.core.utils import Rows

from ._board_utils import make_test_resolved_board, make_test_resolved_chart

_FOLDS = ("bar", "line", "area", "scatter")


def facts_of(
    chart: Any,
) -> ChartFacts:  # type-state: explicit_any — a normalized or resolved test chart
    """The facts the engine would export for `chart` (a normalized chart, or a resolved one)."""
    channels = getattr(chart, "resolved_channels", None)
    if channels is not None:
        bound = {
            name: ChannelFacts(mode=channel.mode, data_field=channel.data_field)
            for name, channel in channels.items()
            if channel.mode != "literal"
        }
    else:
        color = getattr(chart, "color", None)
        bound = (
            {"color": ChannelFacts(mode="series", data_field=color)}
            if isinstance(color, str)
            else {}
        )
    chart_type = getattr(chart, "chart_type", None) or chart.type
    y = getattr(chart, "y", None)
    folded = getattr(chart, "wide_measures", None)
    if folded:
        wide = tuple(folded)
    else:
        wide = (
            tuple(str(measure) for measure in y)
            if chart_type in _FOLDS and isinstance(y, list)
            else ()
        )
    ticks = getattr(
        getattr(getattr(chart, "style", None), "axis_x", None), "ticks", None
    )
    ticks_visible = getattr(ticks, "visible", None)
    return ChartFacts(
        id=chart.id,
        chart_type=chart_type,
        chart=chart,
        resolved_channels=bound,
        series_field=getattr(chart, "color", None)
        if isinstance(getattr(chart, "color", None), str)
        else None,
        wide_measures=wide,
        stack=getattr(chart, "stack", None),
        axis_x=AxisFacts(ticks_visible=ticks_visible)
        if isinstance(ticks_visible, bool)
        else None,
    )


def drawn_facts_of(
    spec: Any,  # type-state: explicit_any — a normalized test chart
    resolved: ResolvedChart,
    rows: Rows,
) -> ChartFacts:
    """`facts_of(spec)` plus what the chart was drawn with, projected from its resolve (the
    fallback route's `drawn_charts_from_resolve`; an engine run exports the same facts)."""
    drawn = drawn_charts_from_resolve(
        make_test_resolved_board(charts={resolved.id: resolved}),
        {resolved.id: resolved},
        {resolved.id: rows},
    )
    base = facts_of(spec)
    return base.model_copy(update=drawn_fields(drawn.get(resolved.id)))


def resolved_facts_of(
    chart: Any,  # type-state: explicit_any — a normalized test chart
    rows: Rows,
) -> ChartFacts:
    """`facts_of` the chart's resolve, describing the normalized chart a detector narrows on."""
    return with_normalized_chart(facts_of(make_test_resolved_chart(chart, rows)), chart)


def with_normalized_chart(
    facts: ChartFacts,
    chart: Any,  # type-state: explicit_any — a normalized test chart
) -> ChartFacts:
    """Facts projected from a resolved chart carry the normalized chart, as a real render's do."""
    return facts.model_copy(update={"chart": chart})
