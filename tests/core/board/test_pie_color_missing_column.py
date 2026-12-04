"""A chart whose `color:` names a column the rows lack is an authoring error."""

from __future__ import annotations

from typing import Any

import pytest

from .._engine_render import render_chart_result

_ROWS: list[dict[str, Any]] = [  # type-state: explicit_any — test rows
    {"cat": "A", "val": 40.0},
    {"cat": "B", "val": 60.0},
]


def _render_errors(
    chart_type: str, rows: list[dict[str, Any]]
) -> list[Any]:  # type-state: explicit_any — the chart errors a test reads
    chart = (
        {"type": "pie", "theta": "val", "color": "region"}
        if chart_type == "pie"
        else {"type": "bar", "x": "cat", "y": "val", "color": "region"}
    )
    return render_chart_result(chart, rows).chart_errors


@pytest.mark.parametrize("chart_type", ["pie", "bar"])
def test_missing_color_column_with_rows_raises_registered_error(
    chart_type: str,
) -> None:
    (error,) = _render_errors(chart_type, _ROWS)
    assert error.code == "ERR-CHART-COLUMN-NOT-IN-RESULT"
    assert "Chart 'c'" in error.message
    assert "region" in error.message


def test_missing_color_column_with_zero_rows_still_resolves() -> None:
    assert _render_errors("pie", []) == []


def test_missing_group_column_raises_the_same_error_as_a_missing_color() -> None:
    result = render_chart_result(
        {
            "type": "bar",
            "x": "cat",
            "y": "val",
            "color": "cat",
            "group": "vendor",
            "style": {"stack": "zero"},
        },
        _ROWS,
    )
    (error,) = result.chart_errors
    assert error.code == "ERR-CHART-COLUMN-NOT-IN-RESULT"
    assert "vendor" in error.message
