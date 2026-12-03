"""Bind each placed chart's channels to its query's columns.

Stage: EXECUTE. The one pass that reads collected rows over the compiled board
before the board-wide passes that read a chart's channels.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import TYPE_CHECKING

from dbt_charts.core.compile.models.board.normalized import Board, VariableValues
from dbt_charts.core.compile.models.chart.normalized.area import AreaChart
from dbt_charts.core.compile.models.chart.normalized.bar import BarChart
from dbt_charts.core.compile.models.chart.normalized.line import LineChart
from dbt_charts.core.compile.models.chart.normalized.scatter import ScatterChart
from dbt_charts.core.compile.normalize.single_series_allocation import (
    is_single_series_eligible,
    single_series_slots,
)
from dbt_charts.core.compile.resolve import bind_channels, columns_of
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.execute.chart_data_provider import ChartDataProvider

if TYPE_CHECKING:
    from dbt_charts.core.compile.models.chart.normalized import Chart


def _map_charts(board: Board, fn: Callable[[Chart], Chart]) -> Board:
    """``board`` with ``fn`` applied to every placed chart, copying only the
    path to a chart ``fn`` replaced; the same instance when none was.

    A chart placed twice at one board level is one instance and maps to one
    instance, so the sharing the slot allocator counts on survives the copy.
    """
    mapped_by_chart: dict[int, Chart] = {}

    def walk(node: Board) -> Board:
        items = []
        for item in node.layout.items:
            if item.board is not None:
                nested = walk(item.board)
                if nested is not item.board:
                    item = item.model_copy(update={"board": nested})
            if item.chart is not None:
                key = id(item.chart)
                if key not in mapped_by_chart:
                    mapped_by_chart[key] = fn(item.chart)
                if mapped_by_chart[key] is not item.chart:
                    item = item.model_copy(update={"chart": mapped_by_chart[key]})
            items.append(item)
        if all(new is old for new, old in zip(items, node.layout.items, strict=True)):
            return node
        return node.model_copy(
            update={"layout": node.layout.model_copy(update={"items": items})}
        )

    return walk(board)


def _layer_columns(
    chart: Chart, results: ChartDataProvider, variables: VariableValues
) -> dict[str, list[str]]:
    """Each layer query's columns; a failing one is left out, so its layer keeps
    its authored spelling."""
    if not isinstance(chart, (BarChart, LineChart, AreaChart, ScatterChart)):
        return {}
    columns: dict[str, list[str]] = {}
    for name in {
        layer.query
        for layer in chart.layers
        if layer.query is not None and layer.query != chart.query_name
    }:
        try:
            columns[name] = columns_of(results.execute_query(name, variables))
        except DbtChartsError:
            continue
    return columns


def with_bound_channels(
    board: Board, results: ChartDataProvider, variables: VariableValues
) -> Board:
    """The board with every placed chart's column references and channels bound
    to its query's columns (``bind_channels``).

    Runs before the board-wide passes (automatic links, sizing), which read a
    chart's channels. A query that fails, or columns that fit no shape, leave the
    chart as authored.

    Slots are recounted only when binding made a chart ineligible (a bound
    ``color`` uses the categorical palette and takes no slot), so later charts
    shift up; a focused board recounts over its narrowed tree. The compiled
    board is shared across renders; the recount lands on copies.
    """
    lost_eligibility = False

    def bind(chart: Chart) -> Chart:
        nonlocal lost_eligibility
        if chart.query_name is None:
            return chart
        try:
            rows = results.execute_query(chart.query_name, variables)
            bound = bind_channels(
                chart, columns_of(rows), _layer_columns(chart, results, variables)
            )
        except DbtChartsError:
            return chart
        lost_eligibility |= is_single_series_eligible(
            chart
        ) and not is_single_series_eligible(bound)
        return bound

    bound_board = _map_charts(board, bind)
    if not lost_eligibility:
        return bound_board
    slots = single_series_slots(bound_board)

    def reslot(chart: Chart) -> Chart:
        if id(chart) not in slots or slots[id(chart)] == chart.rhythm_slot:
            return chart
        return chart.model_copy(update={"rhythm_slot": slots[id(chart)]})

    return _map_charts(bound_board, reslot)
