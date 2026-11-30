"""Tests for the LAYERED_CHART_SHARED_Y_AXIS_SCALE_MISMATCH relay.

The engine decides the warning (its cases live in
``libs/chart-svg/engine/tests/it/shared_y_mismatch.rs``, pinned against what this
detector used to compute); this module only turns the engine's params into a
``Diagnostic`` anchored on the two series.
"""

from __future__ import annotations

from typing import Any

from dbt_charts.core.compile.models.chart.authored._layer import LineLayer
from dbt_charts.core.compile.models.chart.normalized import BarChart
from dbt_charts.core.diagnostics import WARN_LAYERED_CHART_SHARED_Y_AXIS_SCALE_MISMATCH
from dbt_charts.core.render.warnings import (
    WarningContext,
    layered_chart_shared_y_axis_scale_mismatch as detector,
)

from ...core._board_utils import (
    make_test_resolved_board,
    make_test_resolved_chart,
)


def _ctx(params: list[dict[str, Any]]) -> WarningContext:
    chart = BarChart(
        id="c1",
        type="bar",
        query_name="q",
        title="",
        x="month",
        y="revenue",
        layers=[LineLayer(type="line", y="rate")],
    )
    resolved = make_test_resolved_chart(chart, [])
    code = WARN_LAYERED_CHART_SHARED_Y_AXIS_SCALE_MISMATCH.code
    return WarningContext(
        board_spec=make_test_resolved_board(charts={resolved.id: resolved}),
        chart_results={resolved.id: []},
        geometry_warnings={"c1": {code: params}},
    )


def test_relays_the_engine_warning_anchored_on_both_series() -> None:
    # Both series read a column named `value` (on two queries): only the engine's
    # paths tell them apart.
    engine = {
        "chart_id": "c1",
        "col_a": "value",
        "col_b": "value",
        "reach": 0.0123,
        "path_a": "charts.c1.layers.0.y",
        "path_b": "charts.c1.y",
    }
    (warning,) = detector.detect(_ctx([engine, engine]))

    assert warning.code == WARN_LAYERED_CHART_SHARED_Y_AXIS_SCALE_MISMATCH.code
    assert warning.chart == "c1"
    assert warning.field is None
    assert warning.path == "charts.c1.layers.0.y"
    assert "'value' reaches only 1.2% of it" in warning.message
    (related,) = warning.related
    assert related.path == "charts.c1.y"
    assert related.message == (
        "'value' reaches 1.2% of the axis — this is the series that flattens"
    )


def test_silent_without_an_engine_warning() -> None:
    assert detector.detect(_ctx([])) == []
