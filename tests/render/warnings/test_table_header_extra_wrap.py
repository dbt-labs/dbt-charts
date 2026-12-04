"""WARN-TABLE-HEADER-EXTRA-WRAP reaches RenderResult.warnings, one per column.

The engine measures how many lines a header needs where it lays the header out
and warns for each column whose header takes more than two.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_CODE = "WARN-TABLE-HEADER-EXTRA-WRAP"

_ROWS = [
    {
        "region": "EMEA",
        "product_line": "Ingestion Cloud",
        "order_channel": "Partner Reseller",
        "net_revenue": "2,013,880",
    }
    for _ in range(2)
]

_LONG_LABEL = "Quarterly recurring revenue per product line"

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
      preferred_width: 800
      columns:
{columns}
rows:
  - orgs
"""


def _column(name: str, width: int) -> str:
    return f"        {name}:\n          width: {width}\n          label: {_LONG_LABEL}"


def _warnings(*columns: str) -> list[Diagnostic]:
    board = _BOARD.format(columns="\n".join(_column(c, 60) for c in columns))
    run = Run(board, env=scripted_env(ScriptedBackend(_ROWS)))
    rendered = render(run.ctx, run.ledger, format="svg")
    return [w for w in rendered.warnings if w.code == _CODE]


def test_a_header_needing_three_lines_names_the_column_and_the_space() -> None:
    (warning,) = _warnings("product_line")
    assert warning.chart == "orgs"
    assert warning.path == "charts.orgs.style.columns.product_line"
    assert "'product_line' column header" in warning.message
    assert "Only 60px were allocated for this column" in warning.message
    assert warning.fix is not None
    assert "style.columns.product_line.width" in warning.fix


def test_one_warning_per_column() -> None:
    warnings = _warnings("product_line", "order_channel")
    assert sorted(w.path for w in warnings if w.path is not None) == [
        "charts.orgs.style.columns.order_channel",
        "charts.orgs.style.columns.product_line",
    ]


def test_a_table_with_short_headers_is_silent() -> None:
    run = Run(
        _BOARD.format(columns="        region:\n          width: 200"),
        env=scripted_env(ScriptedBackend(_ROWS)),
    )
    rendered = render(run.ctx, run.ledger, format="svg")
    assert _CODE not in {w.code for w in rendered.warnings}
