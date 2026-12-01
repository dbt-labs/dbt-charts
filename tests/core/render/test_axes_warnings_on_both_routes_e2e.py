"""An annotation drawn nowhere, x labels that never fit, a truncated axis title (drawn or hidden)
and a faceted chart's cut subtitle reach `RenderResult.warnings` on the route the board is drawn
by: the whole-board engine and the current renderer the engine's refusals fall back to. A case is
named by its warning code, then what it shows."""

from __future__ import annotations

from collections.abc import Iterator
from typing import Any

import pytest

from dbt_charts.core.compile import compile
from dbt_charts.core.render import engine_router, render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_QUERY = """
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
"""

_LONG_TITLE = (
    "Connections Timeline Count Connections Observed Across All Categories "
    "Over The Past Twelve Months"
)

_BOARDS: dict[str, tuple[str, list[dict[str, Any]]]] = {
    "WARN-ANNOTATION-NOTHING-DRAWN": (
        """
charts:
  c:
    query: q
    type: line
    x: month
    y: revenue
    style:
      axis_y:
        scale:
          continuous:
            type: log
    annotations:
      - type: rule
        y: 1000
rows:
  - c
width: 600
""",
        [{"month": f"2024-{m:02d}-01", "revenue": float(m)} for m in range(1, 7)],
    ),
    "WARN-AXIS-LABEL-COLLISION": (
        """
charts:
  c:
    query: q
    type: scatter
    x: segment
    y: revenue
rows:
  - c
width: 600
""",
        [{"segment": f"Segment {i:02}", "revenue": i * 10} for i in range(80)],
    ),
    "WARN-AXIS-TITLE-TRUNCATED": (
        f"""
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    y_label: "{_LONG_TITLE}"
rows:
  - c
width: 300
""",
        [{"month": "Jan", "revenue": 10}],
    ),
    "WARN-AXIS-TITLE-TRUNCATED/a title a tiny card hides": (
        """
charts:
  c:
    query: q
    type: heatmap
    x: region
    y: region
    color: revenue
rows:
  - c
width: 30
""",
        [{"region": r, "revenue": v} for r, v in (("North", 1), ("South", 2))],
    ),
    "WARN-CHART-TITLE-TRUNCATED/a faceted heatmap's subtitle": (
        """
charts:
  c:
    query: q
    type: heatmap
    title: Heatmap
    subtitle: "No known defects - series naming, mark extent, geometry and render warnings all checked."
    x: x_time
    y: series
    color: value
    multiples:
      columns: panel
rows:
  - c
width: 300
""",
        [
            {"x_time": f"t{t}", "series": s, "panel": p, "value": t}
            for t in range(4)
            for s in ("a", "b")
            for p in ("P1", "P2")
        ],
    ),
}


def _codes(case: str, mode: engine_router.EngineMode) -> set[str]:
    yaml, rows = _BOARDS[case]
    engine_router.set_engine_mode(mode)
    result = compile(_QUERY + yaml)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(rows)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    return {w.code for w in rendered.warnings}


@pytest.fixture(autouse=True)
def _auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


@pytest.mark.parametrize("case", sorted(_BOARDS))
@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]
)
def test_an_axes_warning_reaches_the_result_on_both_routes(
    case: str, mode: engine_router.EngineMode
) -> None:
    assert case.split("/")[0] in _codes(case, mode)


_FACETED: dict[str, tuple[str, list[dict[str, Any]]]] = {
    "a faceted line, its height solved over several draws": (
        """
charts:
  c:
    query: q
    type: line
    x: month
    y: crates
    multiples:
      rows: fruit
cols:
  - width: 62%
    rows:
      - c
  - text: Give each series its own small chart, drawn on the same scales.
width: 420
""",
        [
            {"month": f"2024-{m:02d}-01", "fruit": fruit, "crates": float(m)}
            for fruit in ("apple", "pear", "plum", "fig", "kiwi")
            for m in range(1, 13)
        ],
    ),
    "a vertical faceted bar on a short card": (
        """
charts:
  c:
    query: q
    type: bar
    height: 60
    x: region
    y: revenue
    multiples:
      rows: panel
    style:
      orientation: vertical
rows:
  - c
width: 600
""",
        [
            {"panel": panel, "region": region, "revenue": 100.0 + i}
            for panel in ("A", "B")
            for i, region in enumerate(("North", "South", "East", "West"))
        ],
    ),
}


def _title_warnings(case: str, mode: engine_router.EngineMode) -> set[str]:
    yaml, rows = _FACETED[case]
    engine_router.set_engine_mode(mode)
    result = compile(_QUERY + yaml)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(rows)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    return {
        w.message for w in rendered.warnings if w.code == "WARN-AXIS-TITLE-TRUNCATED"
    }


@pytest.mark.parametrize("case", sorted(_FACETED))
def test_a_faceted_chart_warns_of_the_titles_the_legacy_route_cuts(case: str) -> None:
    """The engine reports the draw it keeps, and a bar's title as its row header wraps it too."""
    legacy = _title_warnings(case, engine_router.EngineMode.LEGACY)
    assert legacy
    assert _title_warnings(case, engine_router.EngineMode.AUTO) == legacy
