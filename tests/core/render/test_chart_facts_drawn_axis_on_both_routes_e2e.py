"""`ctx.charts[id]` describes the axis a board was drawn with, whichever route drew it: the
engine's own export, or the projection of the resolve the fallback ran."""

from __future__ import annotations

from collections.abc import Iterator

import pytest

from dbt_charts.core.compile import compile
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import engine_router, render, renderer
from dbt_charts.core.render.warnings import WarningContext
from dbt_charts.core.render.warnings.chart_facts import ChartFacts

from ..._run import Run
from .test_area_unstacked_reads_as_stacked_warning_e2e import (
    ScriptedBackend,
    scripted_env,
)

_YAML = """
title: Probe
charts:
  probe:
    query: q
    x: month
    y: revenue
    color: region
{chart}
rows:
  - height: 200px
    rows:
      - probe
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
width: {width}
"""

_AREA = """    type: area
    style:
      stack: zero
"""
_BAR = """    type: bar
    style:
      orientation: vertical
      axis_x:
        labels:
          expr: month(datum.value)
"""


def _rows(months: tuple[int, ...]) -> list[dict[str, object]]:
    return [
        {"month": f"2024-{m:02d}-01", "region": region, "revenue": 10 * m}
        for m in months
        for region in ("a", "b")
    ]


@pytest.fixture(autouse=True)
def _auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


def _facts(
    mode: engine_router.EngineMode,
    chart: str,
    months: tuple[int, ...],
    monkeypatch: pytest.MonkeyPatch,
    width: int = 800,
) -> ChartFacts:
    seen: list[dict[str, ChartFacts]] = []
    run_all = renderer.run_all

    def spy(ctx: WarningContext) -> list[Diagnostic]:
        seen.append(ctx.charts)
        return run_all(ctx)

    monkeypatch.setattr(renderer, "run_all", spy)
    engine_router.set_engine_mode(mode)
    result = compile(_YAML.format(chart=chart, width=width))
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(_rows(months))))
    render(result.board, run.ctx, run.ledger, format="svg")
    return seen[-1]["probe"]


@pytest.mark.parametrize(
    ("chart", "months", "stacks"),
    [
        (_AREA, (1, 2, 3, 4), True),
        # A missing month: the bar's gap fill builds the scaffold row for it.
        (_BAR, (1, 2, 4, 5), False),
    ],
)
def test_the_drawn_axis_is_the_same_on_the_engine_and_the_fallback_route(
    chart: str,
    months: tuple[int, ...],
    stacks: bool,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    drawn_by_engine = engine_router._routed["engine"]
    engine = _facts(engine_router.EngineMode.AUTO, chart, months, monkeypatch)
    assert engine_router._routed["engine"] == drawn_by_engine + 1
    legacy = _facts(engine_router.EngineMode.LEGACY, chart, months, monkeypatch)
    assert engine.axis_x == legacy.axis_x
    assert engine.orientation == legacy.orientation
    assert engine.stacks_series == legacy.stacks_series == stacks


@pytest.mark.parametrize("chart", [_AREA, _BAR])
def test_the_measure_axis_pins_are_the_same_on_the_engine_and_the_fallback_route(
    chart: str, monkeypatch: pytest.MonkeyPatch
) -> None:
    engine = _facts(engine_router.EngineMode.AUTO, chart, (1, 2, 3, 4), monkeypatch)
    legacy = _facts(engine_router.EngineMode.LEGACY, chart, (1, 2, 3, 4), monkeypatch)
    assert engine.axis_y is not None
    assert engine.axis_y == legacy.axis_y
    assert engine.axis_y.continuous_scale == "linear"


def test_a_timestamp_the_axis_cannot_place_leaves_the_fallback_projection_without_an_axis() -> (
    None
):
    """A time x whose UTC instant is past year 9999 is the draw's own error; projecting the
    fallback's axis from it reads no axis rather than failing the render."""
    yaml = """
queries:
  q:
    type: values
    columns: [month, revenue]
    values:
    - ['2000-01-01T00:00:00', 10]
    - ['9999-12-31T23:00:00-05:00', 30]
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    style:
      orientation: vertical
rows: [c]
width: 600
"""
    result = compile(yaml)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend([])))
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    assert rendered.board_error is None
