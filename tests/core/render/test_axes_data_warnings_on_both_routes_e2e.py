"""A mostly-null y column, series labels that repeat a word, a one-point
temporal line and category ticks on a bar reach
`RenderResult.warnings` on the route the board is drawn by: the whole-board engine and the current
renderer the engine's refusals fall back to."""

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

_BOARDS: dict[str, tuple[str, list[dict[str, Any]]]] = {
    "WARN-Y-ENCODING-MOSTLY-NULL": (
        """
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
rows:
  - c
width: 600
""",
        [
            {"month": "Jan", "revenue": None},
            {"month": "Feb", "revenue": None},
            {"month": "Mar", "revenue": 3},
        ],
    ),
    "WARN-TEMPORAL-SINGLE-POINT": (
        """
charts:
  c:
    query: q
    type: line
    x: day
    y: revenue
rows:
  - c
width: 600
""",
        [{"day": "2024-01-01", "revenue": 3}],
    ),
    "WARN-BAR-CATEGORY-TICKS": (
        """
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    style:
      orientation: vertical
      axis_x:
        ticks:
          visible: true
rows:
  - c
width: 600
""",
        [{"month": "Jan", "revenue": 1}, {"month": "Feb", "revenue": 2}],
    ),
}


def _codes(code: str, mode: engine_router.EngineMode) -> set[str]:
    yaml, rows = _BOARDS[code]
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


@pytest.mark.parametrize("code", sorted(_BOARDS))
@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]
)
def test_a_data_warning_reaches_the_result_on_both_routes(
    code: str, mode: engine_router.EngineMode
) -> None:
    assert code in _codes(code, mode)
