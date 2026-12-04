"""WARN-TABLE-PAGE-SQUEEZED reaches RenderResult.warnings, one per squeezed table.

Fires when a table's layout slot fits fewer rows than the page its own
pagination settled on: the sizer and the paginator disagreeing, with the
paginator winning in silence. The engine words the squeeze it measured.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_CODE = "WARN-TABLE-PAGE-SQUEEZED"

_ROWS = [{"name": f"row_{i}", "value": i} for i in range(1, 41)]

_TABLE = """
  {chart_id}:
    query: q
    type: table
    style:
      pagination:
        enabled: true
        mode: pages
        page_rows: 20
"""

_BOARD = """
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
charts:{charts}
rows:
{rows}"""


def _warnings(slot_heights: dict[str, str]) -> list[Diagnostic]:
    board = _BOARD.format(
        charts="".join(_TABLE.format(chart_id=cid) for cid in slot_heights),
        rows="".join(
            f"  - height: {height}\n    rows:\n      - {cid}\n"
            for cid, height in slot_heights.items()
        ),
    )
    run = Run(board, env=scripted_env(ScriptedBackend(_ROWS)))
    rendered = render(run.ctx, run.ledger, format="svg")
    return [w for w in rendered.warnings if w.code == _CODE]


def test_a_slot_too_short_for_the_page_names_the_counts_and_the_fix() -> None:
    (warning,) = _warnings({"services": "220px"})
    assert warning.chart == "services"
    assert "of the 20 rows a page holds (40 rows total)" in warning.message
    assert warning.fix is not None
    assert "`page_rows: " in warning.fix
    assert "`style.pagination` of `charts.services`" in warning.fix


def test_a_slot_that_fits_the_page_is_silent() -> None:
    assert _warnings({"services": "900px"}) == []


def test_one_warning_per_table() -> None:
    warnings = _warnings({"services": "220px", "connections": "220px"})
    assert sorted(w.chart for w in warnings if w.chart is not None) == [
        "connections",
        "services",
    ]
