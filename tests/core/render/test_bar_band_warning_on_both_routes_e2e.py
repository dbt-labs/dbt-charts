"""A bar chart whose bands are too narrow reaches `RenderResult.warnings` on the route the
board is drawn by: the whole-board engine and the current renderer its refusals fall back to."""

from __future__ import annotations

from collections.abc import Iterator
from datetime import date, timedelta

import pytest

from dbt_charts.core.compile import compile
from dbt_charts.core.render import engine_router, render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_BOARD = """
queries:
  q:
    sql: SELECT day, val FROM t
    source: test_source
charts:
  c:
    query: q
    type: bar
    x: day
    y: val
  filler:
    query: q
    type: bar
    x: day
    y: val
cols:
  - id: narrow
    width: 150
    rows:
      - c
  - filler
"""

_ROWS = [{"day": date(2026, 1, 1) + timedelta(days=i), "val": i} for i in range(100)]


@pytest.fixture(autouse=True)
def _auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]
)
def test_a_narrow_bar_band_warns_on_both_routes(
    mode: engine_router.EngineMode,
) -> None:
    engine_router.set_engine_mode(mode)
    result = compile(_BOARD)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(_ROWS)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    found = [w for w in rendered.warnings if w.code == "WARN-BAR-BAND-WIDTH-TOO-NARROW"]
    assert [w.path for w in found] == ["charts.c.x"]
    assert found[0].field == "day"
