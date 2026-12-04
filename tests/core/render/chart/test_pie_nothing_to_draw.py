"""A pie over no rows draws its empty frame; one over all-zero thetas is its
chart's error."""

from __future__ import annotations

from typing import Any

from ..._engine_render import render_chart_result, render_chart_svg

Rows = list[dict[str, Any]]

_PIE = {"type": "pie", "theta": "v", "color": "n"}


def test_a_pie_over_no_rows_draws_its_empty_frame() -> None:
    empty = {"q": {"type": "values", "columns": ["n", "v"], "values": []}}
    svg = render_chart_svg(_PIE, [], width=500, board={"queries": empty})
    assert "arc mark" not in svg


def test_a_pie_over_all_zero_thetas_is_its_charts_error() -> None:
    rows = [{"n": "a", "v": 0}, {"n": "b", "v": 0}]
    result = render_chart_result(_PIE, rows, width=500)
    assert result.board_error is None
    assert [e.code for e in result.chart_errors] == ["ERR-PIE-THETA-INVALID"]
    assert "the total is zero" in result.chart_errors[0].message
