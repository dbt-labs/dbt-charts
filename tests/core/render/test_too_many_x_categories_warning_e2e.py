"""End-to-end: WARN-TOO-MANY-X-CATEGORIES surfaces from render() on the engine, for each family that draws a category x axis."""

from __future__ import annotations

from datetime import date
from typing import Any

import pytest

from dbt_charts.core.compile import compile
from dbt_charts.core.render import render

from ..._run import Run
from .test_area_unstacked_reads_as_stacked_warning_e2e import (
    ScriptedBackend,
    scripted_env,
)

_CODE = "WARN-TOO-MANY-X-CATEGORIES"


def _rows(n: int) -> list[dict[str, Any]]:
    return [{"cat": f"c{i}", "other": f"o{i}", "val": float(i)} for i in range(n)]


def _board(chart_type: str, extra: str = "") -> str:
    # A bar over text x draws horizontally by default, which has no category x axis.
    if chart_type == "bar" and not extra:
        extra = "    style:\n      orientation: vertical\n"
    y = "    y: other\n" if chart_type == "heatmap" else "    y: val\n"
    color = "    color: val\n" if chart_type == "heatmap" else ""
    return f"""
width: 1200
charts:
  c1:
    query: q
    type: {chart_type}
    x: cat
{y}{color}{extra}
rows:
  - c1
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
"""


def _codes(board: str, rows: list[dict[str, Any]]) -> list[str]:
    result = compile(board)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(rows)))
    return [
        w.code for w in render(result.board, run.ctx, run.ledger, format="svg").warnings
    ]


@pytest.mark.parametrize("chart_type", ["bar", "line", "area", "scatter", "heatmap"])
def test_a_crowded_category_x_warns_once(chart_type: str) -> None:
    assert _codes(_board(chart_type), _rows(60)).count(_CODE) == 1


@pytest.mark.parametrize("chart_type", ["bar", "scatter"])
def test_fifty_categories_do_not_warn(chart_type: str) -> None:
    assert _CODE not in _codes(_board(chart_type), _rows(50))


def test_a_horizontal_bar_does_not_warn() -> None:
    board = _board("bar", extra="    style:\n      orientation: horizontal\n")
    assert _CODE not in _codes(board, _rows(60))


def test_a_bar_over_many_time_buckets_words_itself_in_time_buckets() -> None:
    rows = [
        {"month": date(2020 + i // 12, i % 12 + 1, 1), "val": float(i)}
        for i in range(55)
    ]
    board = _board(
        "bar",
        "    style:\n      orientation: vertical\n      axis_x:\n        type: temporal\n",
    ).replace("x: cat", "x: month")
    result = compile(board)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(rows)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    [found] = [w for w in rendered.warnings if w.code == _CODE]
    message = found.message + " | " + (found.fix or "")
    assert "distinct time buckets" in message and "coarser time grain" in message
