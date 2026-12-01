"""The chart-title truncation and the variable-buttons overflow warnings reach
`RenderResult.warnings` on the route the board is drawn by: the whole-board engine and
the current renderer the engine's refusals fall back to."""

from __future__ import annotations

from collections.abc import Iterator

import pytest

from dbt_charts.core.compile import compile
from dbt_charts.core.render import engine_router, render

from ..._run import Run
from .test_area_unstacked_reads_as_stacked_warning_e2e import (
    ScriptedBackend,
    scripted_env,
)

_TITLE = """
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    title: A chart title far longer than the narrow card it is drawn in can hold on one line
rows:
  - c
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
width: 260
"""

_BUTTONS = """
width: 320
style:
  variables:
    overflow: menu
variables:
  first:
    input: radio
    options:
      static: [Alpha segment, Bravo segment, Charlie segment, Delta segment]
text: Buttons.
"""

_ROWS = [{"month": "Jan", "revenue": 10}, {"month": "Feb", "revenue": 20}]


def _warnings(
    yaml: str, mode: engine_router.EngineMode
) -> list[tuple[str, str | None]]:
    engine_router.set_engine_mode(mode)
    result = compile(yaml)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(_ROWS)))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    return [(w.code, w.path) for w in rendered.warnings]


@pytest.fixture(autouse=True)
def _auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]
)
def test_a_cut_chart_title_warns_on_both_routes(
    mode: engine_router.EngineMode,
) -> None:
    assert ("WARN-CHART-TITLE-TRUNCATED", "charts.c.title") in _warnings(_TITLE, mode)


@pytest.mark.parametrize(
    "mode", [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]
)
def test_overflowing_buttons_warn_on_both_routes(
    mode: engine_router.EngineMode,
) -> None:
    assert ("WARN-VARIABLE-BUTTONS-OVERFLOW", "variables.first") in _warnings(
        _BUTTONS, mode
    )
