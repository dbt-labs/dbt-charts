"""End-to-end: WARN-PLOT-HEIGHT-BELOW-MINIMUM surfaces from render() for a bar whose chrome
starves the plot."""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts.core.compile import compile
from dbt_charts.core.render import render

from ..._run import Run
from .test_area_unstacked_reads_as_stacked_warning_e2e import (
    ScriptedBackend,
    scripted_env,
)

_CODE = "WARN-PLOT-HEIGHT-BELOW-MINIMUM"

_ROWS = [
    {
        "quarter": q,
        "region": r,
        "segment": "Enterprise" if i % 2 else "SMB",
        "revenue": 100.0,
    }
    for i, (q, r) in enumerate(
        (q, r)
        for q in ("Q1", "Q2", "Q3", "Q4")
        for r in ("NA", "EMEA", "APAC", "LATAM", "Other")
    )
]


def _board(width: int, style: str = "", extra: str = "") -> str:
    return f"""
width: {width}
charts:
  c1:
    query: q
    type: bar
    title: Quarterly revenue by region
    subtitle: Grouped by region across four fiscal quarters
    x: quarter
    y: revenue
    color: region
    x_label: Fiscal quarter
    y_label: Revenue (USD)
{extra}
    style:
      key:
        legend:
          compact_columns: 2
{style}
rows:
  - c1
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
"""


def _codes(board: str) -> list[str]:
    result = compile(board)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(_ROWS)))
    return [
        w.code for w in render(result.board, run.ctx, run.ledger, format="svg").warnings
    ]


_STARVED: list[Any] = [
    pytest.param(_board(300), id="flat"),
    pytest.param(_board(300, style="      stack: zero"), id="stacked"),
    pytest.param(_board(300, style="      orientation: horizontal"), id="horizontal"),
    pytest.param(
        _board(300, extra="    multiples:\n      rows: segment"), id="faceted"
    ),
]


@pytest.mark.parametrize("board", _STARVED)
def test_a_starved_bar_warns_once(board: str) -> None:
    assert _codes(board).count(_CODE) == 1


def test_a_wide_card_does_not_warn() -> None:
    assert _CODE not in _codes(_board(640))
