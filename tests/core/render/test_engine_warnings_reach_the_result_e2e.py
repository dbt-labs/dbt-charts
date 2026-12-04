"""The engine's finished warnings reach a render's result."""

from __future__ import annotations

from typing import Any

from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import render

from ..._run import Run
from .test_area_unstacked_reads_as_stacked_warning_e2e import (
    ScriptedBackend,
    scripted_env,
)

_KPI_BOARD = """
width: 200
charts:
  card:
    query: k
    type: kpi
    value: val
    label: "Total Revenue This Quarter Across All Global Regions"
rows:
  - card
queries:
  k:
    sql: SELECT * FROM t
    source: test_source
"""

_ROWS = [{"cat": "a", "val": 1}, {"cat": "b", "val": 2}]


def _render(
    board: str,
    rows: list[dict[str, Any]],
) -> list[Diagnostic]:
    run = Run(board, env=scripted_env(ScriptedBackend(rows)))
    return render(run.ctx, run.ledger, format="svg").warnings


def test_a_kpi_label_warning_reaches_the_result() -> None:
    assert "WARN-KPI-LABEL-TRUNCATED" in {
        w.code for w in _render(_KPI_BOARD, [{"val": 42}])
    }


_WARNED_BOARD = """
width: 400
style:
  charts:
    color:
      categorical:
        palette: parula
charts:
  own:
    query: q
    type: bar
    x: cat
    y: val
    style:
      color:
        categorical:
          palette: RdYlGn
  scoped:
    query: q
    type: line
    x: cat
    y: val
  plain:
    query: q
    type: bar
    x: cat
    y: val
    style:
      color:
        categorical:
          palette: ["#112233", "#445566"]
rows:
  - own
  - scoped
  - plain
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
"""


def test_the_warned_palette_name_is_the_one_it_was_authored_with() -> None:
    """A chart's own palette wins over the board's, and the one it inherits warns under the board's name."""
    warned = {
        w.chart: w.message
        for w in _render(_WARNED_BOARD, _ROWS)
        if w.code == "WARN-PALETTE-UNSUPPORTED"
    }
    assert {
        chart: "'" + message.split("'")[3] + "'" for chart, message in warned.items()
    } == {
        "own": "'RdYlGn'",
        "scoped": "'parula'",
    }
