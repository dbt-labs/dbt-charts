"""Bind warnings keep their per-chart scope on the whole-board engine: a failed query or an undrawn
tab does not take the other charts' warnings with it."""

from __future__ import annotations

from typing import Any

from dbt_charts.core.render import render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_QUERY = """
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
"""

_MONTHS = [
    {
        "month": m,
        "revenue": 5.0 + i,
        "heads": 10.0 * i,
        "all": 3 + 2 * i,
        "fix-linked": 4 + i,
    }
    for i, m in enumerate(("Jan", "Feb", "Mar"))
]

_PIE = """
charts:
  c:
    query: q
    type: donut
    theta: amount
    color: category
rows:
  - c
width: 600
"""


_TWO_QUERIES = """
queries:
  good:
    sql: SELECT * FROM good
    source: test_source
  bad:
    sql: SELECT * FROM bad
    source: test_source
charts:
  ok:
    query: good
    type: scatter
    x: month
    y: revenue
    color: revenue
  broken:
    query: bad
    type: bar
    x: month
    y: revenue
rows:
  - ok
  - broken
width: 600
"""


def test_a_failed_query_leaves_the_other_charts_their_bind_warnings() -> None:
    def answer(source: Any, query: Any) -> list[dict[str, Any]]:
        if "FROM bad" in str(query):
            raise RuntimeError("warehouse exploded")
        return _MONTHS

    run = Run(_TWO_QUERIES, env=scripted_env(ScriptedBackend(side_effect=answer)))
    rendered = render(run.ctx, run.ledger, format="svg")
    assert [
        w.chart for w in rendered.warnings if w.code == "WARN-REDUNDANT-ENCODING"
    ] == ["ok"]


def _palette_warned(yaml: str) -> list[str | None]:
    board_text = _QUERY + yaml
    run = Run(board_text, env=scripted_env(ScriptedBackend(_MONTHS)))
    rendered = render(run.ctx, run.ledger, format="svg")
    return [w.chart for w in rendered.warnings if w.code == "WARN-PALETTE-UNSUPPORTED"]


_BARS = """
    type: bar
    query: q
    x: month
    y: revenue
    style:
      color:
        categorical:
          palette: RdYlGn
"""

_TABS = f"""
charts:
  shown:{_BARS}  hidden:{_BARS}tabs:
  items:
    - title: One
      rows:
        - shown
    - title: Two
      rows:
        - hidden
width: 600
"""


def test_a_palette_warning_is_for_a_chart_the_render_draws() -> None:
    assert _palette_warned(_TABS) == ["shown"]


def test_a_pie_that_fails_to_resolve_raises_no_dominant_segment_warning() -> None:
    board_text = _QUERY + _PIE
    rows = [
        {"category": "A", "amount": None},
        {"category": "B", "amount": 970},
        {"category": "C", "amount": 10},
    ]
    run = Run(board_text, env=scripted_env(ScriptedBackend(rows)))
    rendered = render(run.ctx, run.ledger, format="svg")
    assert "ERR-PIE-NULL-THETA" in str(rendered.output)
    assert not [w for w in rendered.warnings if w.code == "WARN-PIE-DOMINANT-SEGMENT"]
