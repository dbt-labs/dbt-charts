"""What the Rust compile's cascade decides about each chart, read from its board.

One reader for every per-chart fact the host takes from the engine (`bind::board::ChartFacts`
on the Rust side): a lane that needs a fact adds a field there and to the TypedDict below, never
a second export.
"""

from __future__ import annotations

import json
from typing import TypedDict

from dbt_charts import _engine


class ChannelWire(TypedDict):
    """One bound channel (`bind::board::ChannelFacts`)."""

    mode: str
    data_field: str


class AxisXWire(TypedDict):
    """The x axis as the style cascade walks it (`bind::board::AxisXFacts`)."""

    time_unit: str | None
    type: str | None
    continuous_scale: str | None
    # None where the ticks are `auto`.
    ticks_visible: bool | None


class ChartFactsWire(TypedDict):
    """One chart's record as the engine writes it."""

    # The palette the chart's `color:` series paint from; empty for a family with no category colors.
    palette: list[str]
    # None for a family with no cartesian x axis.
    axis_x: AxisXWire | None
    # A bar's `vertical`/`horizontal` where its style and layers decide it, else None (it reads the rows).
    orientation: str | None
    # Whether the chart's key is visible and the entries its author listed in `key.legend.values`;
    # null for a family with no cartesian legend.
    legend_visible: bool | None
    legend_values: list[str] | None
    # `{"color": ...}` when the chart binds a color channel; a wide chart's data_field is the folded label field.
    resolved_channels: dict[str, ChannelWire]
    # The measures of a wide `y: [a, b]` on a family that folds it.
    wide_measures: list[str]
    # The stack mode the chart's style bakes; None for a family with no stack.
    stack: str | None
    # The side (`left`/`right`) each of the chart's `layers:` authors for `axis_y.position`, in order; None where a layer authors none.
    layer_axis_positions: list[str | None]
    # The family the chart resolves to: a funnel is a bar, a donut a pie, `map` a geoshape.
    chart_type: str
    # Whether the chart authors a `multiples:` partition.
    multiples: bool
    # Whether a bar chart authors `y_start:`.
    y_start: bool
    # A pie or donut's baked hole (0 is a solid pie); None for any other family.
    inner_radius: float | None
    # Each field above the engine could not derive, by name, with why; such a field holds its default.
    unavailable: dict[str, str]


class FactsReport(TypedDict):
    """Every chart's facts, and the charts that have none."""

    charts: dict[str, ChartFactsWire]
    # Charts that draw their error card because their own style fails to lay over its scope, with why.
    failed: dict[str, str]


def chart_facts_report(compiled: _engine.CompiledBoard) -> FactsReport:
    """Every chart of the board with its facts, and each chart that has none with the reason."""
    report: FactsReport = json.loads(compiled.chart_facts_json())
    return report


def chart_facts(compiled: _engine.CompiledBoard) -> dict[str, ChartFactsWire]:
    """`{public chart id: facts}` for every chart that has facts, with no data."""
    return chart_facts_report(compiled)["charts"]
