"""A ``sort.by`` column absent from the query rows must fail, not render unsorted."""

from __future__ import annotations

from typing import Any

import pytest

from ._engine_render import render_chart_result

_ROWS = [
    {"title": "A", "genre": "rpg", "sessions": 10, "crash_rate": 0.3},
    {"title": "B", "genre": "fps", "sessions": 20, "crash_rate": 0.1},
]


def _bar(
    sort_by: str, color: str | None = "genre"
) -> dict[str, Any]:  # type-state: explicit_any — authored chart YAML
    chart: dict[str, Any] = {  # type-state: explicit_any — authored chart YAML
        "type": "bar",
        "x": "title",
        "y": "sessions",
        "sort": {"by": sort_by, "order": "desc"},
    }
    if color is not None:
        chart["color"] = color
    return chart


@pytest.mark.parametrize("color", ["genre", None])
def test_missing_sort_column_raises(color: str | None) -> None:
    [error] = render_chart_result(_bar("nonexistent_col", color), _ROWS).chart_errors
    assert error.code == "ERR-SORT-FIELD-NOT-FOUND"
    assert "nonexistent_col" in error.message


def test_sort_column_missing_from_a_later_row_raises() -> None:
    rows = [*_ROWS, {"title": "C", "genre": "rpg", "sessions": 5}]
    [error] = render_chart_result(_bar("crash_rate"), rows).chart_errors
    assert "crash_rate" in error.message


def test_missing_sort_column_raises_on_line() -> None:
    chart = {
        "type": "line",
        "x": "title",
        "y": "sessions",
        "sort": {"by": "nope", "order": "asc"},
    }
    error = render_chart_result(chart, _ROWS).board_error
    assert error is not None
    assert error.code == "ERR-SORT-FIELD-NOT-FOUND"
    assert "nope" in error.message
