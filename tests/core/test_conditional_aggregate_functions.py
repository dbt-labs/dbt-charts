"""A conditional rule's operand can be an aggregate of its own column.

``min()``, ``max()``, ``avg()``, ``median()`` and ``percentile(p)`` compute over
every row of the rule's column, never per series or per panel; resolve writes the
literal into the rule, so render only ever compares with a value.
"""

from __future__ import annotations

import datetime as dt
from typing import Any

from .._run import Run
from .._scripted_env import ScriptedBackend, scripted_env
from ._engine_render import one_chart_board, render_chart_result, render_chart_svg

RED = "#c62828"

# Long format: one revenue column holds both regions' series.
_ROWS: list[dict[str, Any]] = [
    {"month": "Jan", "region": "EU", "revenue": 10},
    {"month": "Jan", "region": "US", "revenue": 30},
    {"month": "Feb", "region": "EU", "revenue": 15},
    {"month": "Feb", "region": "US", "revenue": 25},
]


def _bar_fields(conditional: dict[str, Any], **kwargs: Any) -> dict[str, Any]:
    return {
        "type": "bar",
        "x": "month",
        "y": "revenue",
        "style": {"conditional": conditional},
        **kwargs,
    }


def _refusal(chart: dict[str, Any], rows: list[dict[str, Any]]) -> str:
    """The text of every error the render reports for `chart`."""
    result = render_chart_result(chart, rows, width=600)
    errors = [*result.chart_errors, *filter(None, [result.board_error])]
    assert errors, "the render raised nothing"
    return " ".join(error.message for error in errors)


def _red(rule: dict[str, Any]) -> dict[str, Any]:
    return {**rule, "marks": {"bar": {"color": RED}}}


def test_max_is_over_the_whole_column_not_per_series() -> None:
    svg = render_chart_svg(
        _bar_fields({"revenue": [_red({"eq": "max()"})]}, color="region"),
        _ROWS,
        width=600,
    )
    assert svg.count(RED) == 1


def test_max_of_a_date_column_is_its_latest_cell() -> None:
    rows = [
        {"month": "Jan", "revenue": 1, "day": dt.date(2026, 1, 31)},
        {"month": "Feb", "revenue": 2, "day": dt.date(2026, 2, 28)},
    ]
    svg = render_chart_svg(
        _bar_fields({"day": [_red({"eq": "max()"})]}), rows, width=600
    )
    assert svg.count(RED) == 1


def test_a_date_column_compares_with_its_min() -> None:
    rows = [
        {"month": "Jan", "revenue": 1, "day": dt.date(2026, 1, 31)},
        {"month": "Feb", "revenue": 2, "day": dt.date(2026, 2, 28)},
    ]
    svg = render_chart_svg(
        _bar_fields({"day": [_red({"gt": "min()"})]}), rows, width=600
    )
    assert svg.count(RED) == 1


def test_a_rule_over_an_all_null_column_is_dropped() -> None:
    rows = [{"month": "Jan", "revenue": 1, "target": None}]
    chart = _bar_fields({"target": [_red({"gt": "avg()"}), _red({"default": True})]})
    # A `values` query refuses a column holding no value to type, so the rows come from a backend.
    board = one_chart_board(
        chart,
        rows,
        width=600,
        board={"queries": {"q": {"sql": "SELECT 1", "source": "test_source"}}},
    )
    svg = (
        Run(board, env=scripted_env(ScriptedBackend(rows))).render(format="svg").output
    )
    assert isinstance(svg, str)
    assert svg.count(RED) == 1


def test_avg_of_a_text_column_is_refused() -> None:
    chart = _bar_fields({"month": [_red({"gt": "avg()"})]})
    assert "avg() needs a numeric column" in _refusal(chart, _ROWS)


def test_max_of_a_text_column_is_refused() -> None:
    chart = _bar_fields({"month": [_red({"eq": "max()"})]})
    assert "max() needs a numeric or date column" in _refusal(chart, _ROWS)


def test_a_table_rule_is_computed_over_its_column() -> None:
    fields: dict[str, Any] = {
        "type": "table",
        "style": {
            "columns": {
                "revenue": {
                    "conditional": [{"lt": "median()", "background": "#112233"}]
                }
            }
        },
    }
    svg = render_chart_svg(fields, _ROWS, width=600)
    assert svg.count("#112233") == 2


def test_a_pivot_table_refuses_a_function() -> None:
    chart = {
        "type": "table",
        "rows": ["region"],
        "columns": ["month"],
        "values": ["revenue"],
        "style": {
            "columns": {
                "Jan": {"conditional": [{"gt": "avg()", "background": "#112233"}]}
            }
        },
    }
    assert "pivot" in _refusal(chart, _ROWS)


def test_a_kpi_refuses_a_function() -> None:
    chart = {
        "type": "kpi",
        "value": "total",
        "style": {
            "conditional": {
                "total": [{"gt": "avg()", "support": {"font": {"color": RED}}}]
            }
        },
    }
    result = render_chart_result(chart, [{"total": 1}], width=600)
    assert [e.code for e in result.chart_errors] == ["ERR-KPI-CONDITIONAL-AGGREGATE"]


def test_a_table_row_rule_is_computed_over_its_column() -> None:
    fields: dict[str, Any] = {
        "type": "table",
        "style": {
            "row": {
                "conditional": {"revenue": [{"eq": "max()", "background": "#112233"}]}
            }
        },
    }
    svg = render_chart_svg(fields, _ROWS, width=600)
    assert "#112233" in svg
