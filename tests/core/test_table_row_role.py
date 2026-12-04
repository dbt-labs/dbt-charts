"""A table's `row_role` names the query column that tags summary and total rows."""

from __future__ import annotations

import pytest

from ._engine_render import render_chart_result, render_chart_svg

_DATA = [
    {"company": "Apex", "revenue": 1000, "kind": "value"},
    {"company": "Total", "revenue": 1000, "kind": "total"},
]


def test_row_role_tags_the_total_row() -> None:
    svg = render_chart_svg({"type": "table", "row_role": "kind"}, _DATA)
    assert 'data-dbt-row-role="total"' in svg
    assert ">Kind<" not in svg


def test_without_row_role_no_row_is_a_total() -> None:
    assert 'data-dbt-row-role="total"' not in render_chart_svg({"type": "table"}, _DATA)


@pytest.mark.parametrize("name", ["total", "nope"])
def test_row_role_naming_no_query_column_raises(name: str) -> None:
    result = render_chart_result({"type": "table", "row_role": name}, _DATA)
    [error] = result.chart_errors
    assert "is not a query column" in error.message
