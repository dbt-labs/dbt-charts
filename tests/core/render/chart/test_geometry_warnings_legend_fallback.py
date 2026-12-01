"""The current renderer's producer of WARN_LEGEND_POSITION_WIDTH_FALLBACK: it records, in the
engine's params, what resolve decided for a chart the engine did not draw."""

from __future__ import annotations

from typing import Any

from dbt_charts.core.compile.models.chart.normalized import BarChart, KpiChart
from dbt_charts.core.compile.models.style.authored import BarChartStylePatch
from dbt_charts.core.diagnostics import WARN_LEGEND_POSITION_WIDTH_FALLBACK
from dbt_charts.core.render.chart.geometry_warnings import (
    GeometryWarnings,
    record_legend_width_fallbacks,
)

from ..._board_utils import make_test_resolved_chart

_ROWS: list[dict[str, Any]] = [
    {"cat": "a", "series": "s1", "val": 1},
    {"cat": "a", "series": "s2", "val": 2},
]
_CODE = WARN_LEGEND_POSITION_WIDTH_FALLBACK.code


def _bar(edge: str) -> BarChart:
    return BarChart(
        id="c1",
        type="bar",
        query_name="q",
        x="cat",
        y="val",
        color="series",
        style=BarChartStylePatch.model_validate(
            {"key": {"legend": {"position": {"edge": edge}}}}
        ),
    )


def _recorded(
    chart: Any, width: float, sink: GeometryWarnings | None = None
) -> GeometryWarnings:
    sink = {} if sink is None else sink
    resolved = make_test_resolved_chart(chart, _ROWS, width=width)
    record_legend_width_fallbacks(sink, {resolved.id: (resolved, None)})
    return sink


def test_a_tiny_card_moved_off_its_authored_edge_is_recorded_in_the_engines_params() -> (
    None
):
    assert _recorded(_bar("bottom"), 200.0) == {
        "c1": {
            _CODE: [
                {
                    "chart_id": "c1",
                    "authored_edge": "key.legend.position.edge: bottom",
                    "resolved_edge": "top",
                }
            ]
        }
    }


def test_a_card_that_holds_the_edge_records_nothing() -> None:
    assert _recorded(_bar("bottom"), 600.0) == {}


def test_a_top_edge_the_card_agrees_with_records_nothing() -> None:
    assert _recorded(_bar("top"), 200.0) == {}


def test_a_chart_the_engine_spoke_for_is_not_recorded_twice() -> None:
    held: GeometryWarnings = {"c1": {_CODE: [{"chart_id": "c1"}]}}
    assert _recorded(_bar("bottom"), 200.0, held) == {
        "c1": {_CODE: [{"chart_id": "c1"}]}
    }


def test_a_chart_with_no_cartesian_legend_records_nothing() -> None:
    kpi = KpiChart(id="c1", type="kpi", query_name="q", value="val")
    assert _recorded(kpi, 200.0) == {}
