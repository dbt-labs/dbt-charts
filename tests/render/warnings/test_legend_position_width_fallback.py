"""WARN-LEGEND-POSITION-WIDTH-FALLBACK reaches RenderResult.warnings, at style.key.

The engine decides the fallback where it lays the legend out: a card in the tiny
width tier cannot hold a non-top key edge, so the legend moves and the warning
names the authored key.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_CODE = "WARN-LEGEND-POSITION-WIDTH-FALLBACK"

_BOARD = """
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
charts:
  c1:
    query: q
    type: bar
    x: cat
    y: val
    color: series
    style:
      key:
        legend:
          position:
            edge: bottom
rows:
  - c1
width: {width}
"""

_ROWS = [
    {"cat": "a", "series": "s1", "val": 1},
    {"cat": "a", "series": "s2", "val": 2},
]


def _warnings(width: int) -> list[Diagnostic]:
    run = Run(_BOARD.format(width=width), env=scripted_env(ScriptedBackend(_ROWS)))
    rendered = render(run.ctx, run.ledger, format="svg")
    return [w for w in rendered.warnings if w.code == _CODE]


def test_an_authored_edge_the_card_cannot_hold_names_the_authored_key() -> None:
    (warning,) = _warnings(200)
    assert warning.chart == "c1"
    assert warning.path == "charts.c1.style.key"
    assert warning.field == "key"
    assert "authored `key.legend.position.edge: bottom`" in warning.message
    assert warning.fix


def test_a_card_that_holds_the_edge_is_silent() -> None:
    assert _warnings(900) == []
