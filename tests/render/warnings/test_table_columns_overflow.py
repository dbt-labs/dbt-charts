"""WARN-TABLE-COLUMNS-OVERFLOW reaches RenderResult.warnings, one per table.

Fires when a table needs more width than the slot it was given: its columns'
minimum readable widths sum past the tile, so the table overflows its slot and
columns clip or collide. There is no magnitude threshold: the renderer's own
widen boundary is the line. The engine adds the column that sets the floor when
a word in its header or cells cannot be broken.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_CODE = "WARN-TABLE-COLUMNS-OVERFLOW"

_LONG_ID = "act_2zGAXPCi8w3MckVTMpVT3OSQ3Ni"

_ROWS = [
    {
        "org_id": _LONG_ID,
        "table_name": "weekly_skip_events",
        "skips": 175000,
        "clones": 226,
        "views": 439000000,
    }
    for _ in range(5)
]

_BOARD = """
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
charts:
  orgs:
    query: q
    type: table
    style:
      column_layout:
        overflow: fit
  other:
    query: q
    type: table
    style:
      column_layout:
        overflow: fit
  filler_text:
    query: q
    type: kpi
    value: skips
cols:
  - id: narrow
    width: 220
    rows:
      - orgs
      - other
  - filler_text
"""

_ROOMY = """
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
charts:
  orgs:
    query: q
    type: table
rows:
  - orgs
"""


def _warnings(board: str) -> list[Diagnostic]:
    run = Run(board, env=scripted_env(ScriptedBackend(_ROWS)))
    rendered = render(run.ctx, run.ledger, format="svg")
    return [w for w in rendered.warnings if w.code == _CODE]


def test_fires_when_table_overflows_slot() -> None:
    """A warning naming the table and both widths."""
    warnings = _warnings(_BOARD)
    orgs = next(w for w in warnings if w.chart == "orgs")
    assert "overflows its slot" in orgs.message
    assert "needed" in orgs.message
    assert "px available" in orgs.message
    assert orgs.fix


def test_no_overflow_no_warning() -> None:
    assert _warnings(_ROOMY) == []


def test_one_warning_per_table() -> None:
    warnings = _warnings(_BOARD)
    assert sorted(w.chart for w in warnings if w.chart is not None) == [
        "orgs",
        "other",
    ]


def test_the_message_never_names_a_cell_value() -> None:
    message = next(w for w in _warnings(_BOARD) if w.chart == "orgs").message
    assert _LONG_ID not in message
