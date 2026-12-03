"""What a data detector reads of a chart, from the compiled model and the engine's cascade.

`WarningContext.charts[chart_id]` holds it for every chart the render drew, whichever route drew
it. The authored fields (`x`, `y`, `color`, `theta`, `layers`, `field_labels`, ...) are on `chart`,
the compiled chart as written, which a detector narrows by its normalized class. Every other field
is a fact the engine's cascade decides, exported from Rust with no second Python cascade; a field
no engine export fills is `None`.
"""

from __future__ import annotations

import contextvars
from collections.abc import Generator
from contextlib import contextmanager
from dataclasses import dataclass
from typing import Annotated, Any

from pydantic import BaseModel, ConfigDict, SkipValidation

from dbt_charts import _engine
from dbt_charts.core.compile.chart_facts import chart_facts_report
from dbt_charts.core.compile.models.board.normalized import Board, Layout
from dbt_charts.core.compile.models.chart.normalized import (
    AreaChart,
    BarChart,
    Chart,
    HeatmapChart,
    PieChart,
)
from dbt_charts.core.compile.models.chart.resolved._partition import PartitionAxis
from dbt_charts.core.compile.resolve.chart._pattern import pattern_series
from dbt_charts.core.compile.template.variables import VariableValues
from dbt_charts.core.render.sizing import active_layout_items


class ChannelFacts(BaseModel):
    """One encoding channel as the engine bound it (`resolved_channels[channel]`)."""

    model_config = ConfigDict(frozen=True, extra="forbid")

    mode: str
    data_field: str


class AxisFacts(BaseModel):
    """The baked axis style a detector reads (`style.axis_x`, `style.axis_y`)."""

    model_config = ConfigDict(frozen=True, extra="forbid")

    time_unit: str | None = None
    type: str | None = None
    zero_anchored: bool | None = None
    is_quantitative: bool | None = None
    domain_min: float | None = None
    domain_max: float | None = None
    continuous_scale: str | None = None
    # The authored numeric `scale.continuous.domain`, in authored order.
    authored_domain: tuple[float, float] | None = None
    # A zero stack's top flush with its tallest total (a bar's `stacked_domain_max`).
    stacked_domain_max: float | None = None
    # The `domainMin` a zero-anchored axis pins: the baked ladder's lowest rung, none for an authored `scale.values`.
    pinned_floor: float | None = None
    tick_values: tuple[float, ...] | None = None
    # None where the ticks are `auto`.
    ticks_visible: bool | None = None


class FactUnavailable(RuntimeError):  # noqa: N818 — a missing fact, not an error condition of the caller
    """A detector read a fact the engine could not derive for a chart."""

    def __init__(self, chart_id: str, field: str, reason: str) -> None:
        super().__init__(f"chart {chart_id!r}: {field} is unavailable: {reason}")


class DrawnChart(BaseModel):
    """What a cartesian chart was drawn with beside its picture: the engine's bind export
    (`RenderedBoard.chart_facts[chart]`)."""

    model_config = ConfigDict(frozen=True, extra="forbid")

    line_mark_connect: bool | None
    stacks_series: bool
    horizontal: bool
    # The measure axis as the bake left it; `None` where it is no value scale.
    y_axis: AxisFacts | None
    # The small-multiples partition the rows split on: each facet field with its values in panel order.
    panel_axes: tuple[PartitionAxis, ...] = ()


@dataclass
class DrawnCharts:
    """The engine's export of the draw that painted this render; `None` until the engine draws.

    A draw also records into the sink a caller opened around the render (`outer`)."""

    charts: dict[str, DrawnChart] | None = None
    outer: DrawnCharts | None = None


_drawn_sinks: contextvars.ContextVar[DrawnCharts | None] = contextvars.ContextVar(
    "drawn_charts_sink", default=None
)


@contextmanager
def collect_drawn_charts() -> Generator[DrawnCharts]:
    sink = DrawnCharts(outer=_drawn_sinks.get())
    token = _drawn_sinks.set(sink)
    try:
        yield sink
    finally:
        _drawn_sinks.reset(token)


def record_drawn_charts(
    wire: dict[str, dict[str, Any]],  # type-state: explicit_any — engine export JSON
) -> None:
    """The engine drew the board: its per-chart export is what the charts were drawn with."""
    sink = _drawn_sinks.get()
    if sink is not None:
        charts = {
            chart_id: DrawnChart.model_validate(drawn)
            for chart_id, drawn in wire.items()
        }
        while sink is not None:
            sink.charts = charts
            sink = sink.outer


class ChartFacts(BaseModel):
    model_config = ConfigDict(frozen=True, extra="forbid")

    id: str
    chart_type: str
    chart: Annotated[Chart, SkipValidation]
    stack: str | None = None
    orientation: str | None = None
    # Fields that make small-multiples panels, and the fold of a wide `y: [a, b]`.
    panel_axes: tuple[PartitionAxis, ...] = ()
    wide_measures: tuple[str, ...] = ()
    x_date_range: tuple[str, str] | None = None
    resolved_channels: dict[str, ChannelFacts] = {}
    # The column that splits the chart's series: `color:`, else a `pattern:` field no axis names (what resolve
    # folds into `color`, which the compile's channels do not).
    series_field: str | None = None
    # Needs the run: `RenderedBoard.chart_facts`, not the data-free compile.
    stacks_series: bool | None = None
    axis_x: AxisFacts | None = None
    axis_y: AxisFacts | None = None
    line_mark_connect: bool | None = None
    line_mark_curve: str | None = None
    area_mark_curve: str | None = None
    legend_visible: bool | None = None
    legend_values: tuple[str, ...] | None = None
    # Each field the engine could not derive, by name, with why; such a field holds its default.
    unavailable: dict[str, str] = {}
    # The chart's title as the template filled it.
    title: str | None = None

    def need(self, field: str) -> None:
        """Raise if the engine could not derive `field` for this chart: a detector that reads it must not
        take its default for a fact."""
        if field in self.unavailable:
            raise FactUnavailable(self.id, field, self.unavailable[field])


def _series_field(chart: Chart) -> str | None:
    """`pattern_series` over a chart that has a `pattern:`; every other chart's `color:` is its series."""
    if isinstance(chart, BarChart | AreaChart | HeatmapChart):
        chart = pattern_series(chart, chart.x, chart.y)
    elif isinstance(chart, PieChart):
        chart = pattern_series(chart)
    color = getattr(
        chart, "color", None
    )  # type-state: silent_fallback — a family with no color channel has no series
    return color if isinstance(color, str) else None


def _tuple_or_none(values: list[str] | None) -> tuple[str, ...] | None:
    return None if values is None else tuple(values)


def drawn_chart_ids(board: Board, variables: VariableValues) -> set[str]:
    """The charts the board's layout draws: the open tab of each tabs layout and every visible item."""
    drawn: set[str] = set()

    def walk(layout: Layout) -> None:
        for item in active_layout_items(layout, variables):
            if item.chart is not None:
                drawn.add(item.chart.id)
            if item.board is not None:
                walk(item.board.layout)

    walk(board.layout)
    return drawn


def chart_facts_of(
    compiled: _engine.CompiledBoard, board: Board, variables: VariableValues
) -> tuple[dict[str, ChartFacts], dict[str, str]]:
    """`(ctx.charts, ctx.charts_failed)` for `board` (the prepared board, which carries the board-wide category-color plan): each compiled chart beside the facts the engine's
    cascade decides for it, and each chart with none beside why. It
    reads the compiled board and never a resolve. Only a chart the layout draws under `variables` is in either; a chart is in exactly one of the two; a detector
    reads the first and never takes a missing chart for a fact."""
    try:
        report = chart_facts_report(compiled)
    except _engine.RenderDiagnosticError as error:
        # The engine could not lay the board's styles out at all: no chart has facts, and each says why.
        return {}, {chart_id: str(error) for chart_id in board.charts}
    charts: dict[str, ChartFacts] = {}
    failed: dict[str, str] = {}
    drawn = drawn_chart_ids(board, variables)
    for chart_id, chart in board.charts.items():
        if chart_id not in drawn:
            continue
        if chart_id in report["failed"]:
            failed[chart_id] = report["failed"][chart_id]
            continue
        if chart_id not in report["charts"]:
            failed[chart_id] = "the engine's compile holds no such chart"
            continue
        wire = report["charts"][chart_id]
        charts[chart_id] = ChartFacts(
            id=chart_id,
            series_field=_series_field(chart),
            chart_type=chart.type,
            chart=chart,
            legend_visible=wire["legend_visible"],
            legend_values=_tuple_or_none(wire["legend_values"]),
            resolved_channels={
                channel: ChannelFacts.model_validate(bound)
                for channel, bound in wire["resolved_channels"].items()
            },
            stack=wire["stack"],
            wide_measures=tuple(wire["wide_measures"]),
            axis_x=None if wire["axis_x"] is None else AxisFacts(**wire["axis_x"]),
            orientation=wire["orientation"],
            unavailable=wire["unavailable"],
        )
    return charts, failed


def with_drawn_charts(
    charts: dict[str, ChartFacts], drawn: dict[str, DrawnChart]
) -> dict[str, ChartFacts]:
    """`charts` with what each cartesian chart was drawn with. It comes after `chart_facts_of`
    because the x axis is a verdict over the rows the board ran, which the compile never holds."""
    return {
        chart_id: facts.model_copy(update=drawn_fields(drawn.get(chart_id)))
        for chart_id, facts in charts.items()
    }


def drawn_fields(
    drawn: DrawnChart
    | None,  # type-state: optional — a chart not drawn as a cartesian plane
) -> dict[str, Any]:  # type-state: explicit_any — ChartFacts keyword arguments
    if drawn is None:
        return {}
    return {
        "stacks_series": drawn.stacks_series,
        "line_mark_connect": drawn.line_mark_connect,
        "axis_y": drawn.y_axis,
        "orientation": "horizontal" if drawn.horizontal else "vertical",
        "panel_axes": drawn.panel_axes,
    }
