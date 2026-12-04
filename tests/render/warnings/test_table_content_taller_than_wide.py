"""WARN-TABLE-CONTENT-TALLER-THAN-WIDE reaches RenderResult.warnings, per column.

The engine measures each wrapped text cell where it wraps it and warns once per
column whose worst cell takes more lines than the column is wide.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_CODE = "WARN-TABLE-CONTENT-TALLER-THAN-WIDE"

_PARAGRAPH = (
    "Customer reported intermittent sync failures across three connectors and "
    "requested a full backfill before the quarter close"
)

_ROWS = [
    {"ticket": f"T-{i:03d}", "notes": _PARAGRAPH, "summary": _PARAGRAPH}
    for i in range(4)
]

_BOARD = """
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
charts:
  tickets:
    query: q
    type: table
    style:
      preferred_width: 800
      max_lines: all
      columns:
        notes:
          width: 90
{summary}
rows:
  - tickets
"""


def _warnings(summary_width: int | None) -> list[Diagnostic]:
    summary = (
        ""
        if summary_width is None
        else f"        summary:\n          width: {summary_width}"
    )
    run = Run(_BOARD.format(summary=summary), env=scripted_env(ScriptedBackend(_ROWS)))
    rendered = render(run.ctx, run.ledger, format="svg")
    return [w for w in rendered.warnings if w.code == _CODE]


def test_names_the_column_the_worst_cell_and_how_many_cells_tripped() -> None:
    (warning,) = _warnings(None)
    assert warning.chart == "tickets"
    assert warning.path == "charts.tickets.style.columns.notes"
    assert "'notes' column" in warning.message
    assert "4 cell(s)" in warning.message
    assert "90px" in warning.message
    assert warning.fix is not None
    assert "style.columns.notes.width" in warning.fix


def test_one_warning_per_column() -> None:
    warnings = _warnings(90)
    assert sorted(w.path for w in warnings if w.path is not None) == [
        "charts.tickets.style.columns.notes",
        "charts.tickets.style.columns.summary",
    ]
