"""What `ctx.charts` holds and the geometry-sink warnings reach a render's result on the route
the board is drawn by: the whole-board engine and the current renderer its refusals fall back to."""

from __future__ import annotations

from collections.abc import Iterator
from types import SimpleNamespace
from typing import Any

import pytest

from dbt_charts.core.compile import compile
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import engine_router, render
from dbt_charts.core.render.warnings import registry
from dbt_charts.core.render.warnings.base import WarningContext

from ..._run import Run
from .test_area_unstacked_reads_as_stacked_warning_e2e import (
    ScriptedBackend,
    scripted_env,
)

_MODES = [engine_router.EngineMode.LEGACY, engine_router.EngineMode.AUTO]

_BOARD = """
width: 400
charts:
  bars:
    query: q
    type: bar
    x: cat
    y: val
  own:
    query: q
    type: line
    x: cat
    y: val
    style:
      color:
        categorical:
          palette:
            - "#112233"
            - "#445566"
  card:
    query: k
    type: kpi
    value: val
    label: "Total Revenue This Quarter Across All Global Regions"
rows:
  - bars
  - own
  - card
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
  k:
    sql: SELECT * FROM t
    source: test_source
"""

_KPI_BOARD = """
width: 200
charts:
  card:
    query: k
    type: kpi
    value: val
    label: "Total Revenue This Quarter Across All Global Regions"
rows:
  - card
queries:
  k:
    sql: SELECT * FROM t
    source: test_source
"""

_ROWS = [{"cat": "a", "val": 1}, {"cat": "b", "val": 2}]


@pytest.fixture(autouse=True)
def _auto_mode() -> Iterator[None]:
    yield
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


def _render(
    mode: engine_router.EngineMode,
    board: str = _BOARD,
    rows: list[dict[str, Any]] = _ROWS,
) -> list[Diagnostic]:
    engine_router.set_engine_mode(mode)
    result = compile(board)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend(rows)))
    return render(result.board, run.ctx, run.ledger, format="svg").warnings


@pytest.mark.parametrize("mode", _MODES)
def test_a_geometry_sink_warning_reaches_the_result_on_both_routes(
    mode: engine_router.EngineMode,
) -> None:
    assert "WARN-KPI-LABEL-TRUNCATED" in {
        w.code for w in _render(mode, _KPI_BOARD, [{"val": 42}])
    }


@pytest.mark.parametrize("mode", _MODES)
def test_the_charts_arrive_in_ctx_charts_on_both_routes(
    mode: engine_router.EngineMode, monkeypatch: pytest.MonkeyPatch
) -> None:
    seen: list[WarningContext] = []

    def spy(ctx: WarningContext) -> list[Diagnostic]:
        seen.append(ctx)
        return []

    monkeypatch.setattr(registry, "DETECTORS", [SimpleNamespace(detect=spy)])
    _render(mode)
    charts: dict[str, Any] = seen[-1].charts
    assert set(charts) == {"bars", "own", "card"}
    assert charts["bars"].chart_type == "bar"


_BAD_STYLE_BOARD = """
queries:
  q:
    type: values
    rows:
      - {a: x, b: 1}
charts:
  good:
    type: bar
    query: q
    x: a
    y: b
  bad:
    query: q
    type: bar
    x: a
    y: b
    style:
      marks:
        bar:
          color: nosuch.shade
rows:
  - good
  - bad
"""


@pytest.mark.parametrize("mode", _MODES)
def test_a_chart_with_no_facts_is_named_with_its_reason_never_dropped(
    mode: engine_router.EngineMode, monkeypatch: pytest.MonkeyPatch
) -> None:
    seen: list[WarningContext] = []

    def spy(ctx: WarningContext) -> list[Diagnostic]:
        seen.append(ctx)
        return []

    monkeypatch.setattr(registry, "DETECTORS", [SimpleNamespace(detect=spy)])
    engine_router.set_engine_mode(mode)
    result = compile(_BAD_STYLE_BOARD)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=scripted_env(ScriptedBackend([])))
    render(result.board, run.ctx, run.ledger, format="svg")
    ctx = seen[-1]
    # Every chart is in exactly one of the two: facts, or a reason.
    assert set(ctx.charts) | set(ctx.charts_failed) == {"good", "bad"}
    assert not set(ctx.charts) & set(ctx.charts_failed)
    assert all(ctx.charts_failed.values())


_PINNED_BOARD = """
width: 400
style:
  charts:
    category_colors:
      series:
        values:
          a: "#112233"
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
charts:
  one:
    query: q
    type: bar
    x: cat
    y: val
    color: series
  two:
    query: q
    type: line
    x: cat
    y: val
    color: series
  plain:
    query: q
    type: bar
    x: cat
    y: val
rows:
  - one
  - two
  - plain
"""

_PINNED_ROWS = [
    {"cat": "x", "series": "a", "val": 1},
    {"cat": "x", "series": "b", "val": 2},
]


_WARNED_BOARD = """
width: 400
style:
  charts:
    color:
      categorical:
        palette: parula
charts:
  own:
    query: q
    type: bar
    x: cat
    y: val
    style:
      color:
        categorical:
          palette: RdYlGn
  scoped:
    query: q
    type: line
    x: cat
    y: val
  plain:
    query: q
    type: bar
    x: cat
    y: val
    style:
      color:
        categorical:
          palette: ["#112233", "#445566"]
rows:
  - own
  - scoped
  - plain
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
"""


@pytest.mark.parametrize("mode", _MODES)
def test_the_warned_palette_name_is_the_one_it_was_authored_with(
    mode: engine_router.EngineMode,
) -> None:
    """A chart's own palette wins over the board's, and the one it inherits warns under the board's name."""
    warned = {
        w.chart: w.message
        for w in _render(mode, _WARNED_BOARD)
        if w.code == "WARN-PALETTE-UNSUPPORTED"
    }
    assert {
        chart: "'" + message.split("'")[3] + "'" for chart, message in warned.items()
    } == {
        "own": "'RdYlGn'",
        "scoped": "'parula'",
    }


_TABS_BOARD = """
width: 400
charts:
  first:
    query: q
    type: bar
    x: cat
    y: val
  second:
    query: q
    type: bar
    x: cat
    y: val
tabs:
  items:
    - title: One
      rows:
        - first
    - title: Two
      rows:
        - second
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
"""


@pytest.mark.parametrize("mode", _MODES)
def test_a_chart_in_a_tab_that_is_not_open_has_no_facts(
    mode: engine_router.EngineMode, monkeypatch: pytest.MonkeyPatch
) -> None:
    seen: list[WarningContext] = []

    def spy(ctx: WarningContext) -> list[Diagnostic]:
        seen.append(ctx)
        return []

    monkeypatch.setattr(registry, "DETECTORS", [SimpleNamespace(detect=spy)])
    _render(mode, _TABS_BOARD)
    assert set(seen[-1].charts) == {"first"}
    assert "second" not in seen[-1].charts_failed


_HIDDEN_BOARD = """
width: 400
variables:
  show:
    input: checkbox
    default: false
charts:
  first:
    query: q
    type: bar
    x: cat
    y: val
  second:
    query: q
    type: bar
    x: cat
    y: val
rows:
  - first
  - visible: "{{ show }}"
    rows:
      - second
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
"""


@pytest.mark.parametrize("mode", _MODES)
def test_a_chart_in_a_hidden_section_has_no_facts_and_never_fails_the_board(
    mode: engine_router.EngineMode, monkeypatch: pytest.MonkeyPatch
) -> None:
    seen: list[WarningContext] = []

    def spy(ctx: WarningContext) -> list[Diagnostic]:
        seen.append(ctx)
        return []

    monkeypatch.setattr(registry, "DETECTORS", [SimpleNamespace(detect=spy)])
    _render(mode, _HIDDEN_BOARD)
    assert set(seen[-1].charts) == {"first"}


_AXIS_BOARD = """
width: 400
charts:
  bars:
    query: q
    type: bar
    x: cat
    y: val
    style:
      axis_x:
        ticks:
          visible: true
rows:
  - bars
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
"""


@pytest.mark.parametrize("mode", _MODES)
def test_the_drawn_export_adds_to_the_walked_x_axis_and_never_replaces_it(
    mode: engine_router.EngineMode, monkeypatch: pytest.MonkeyPatch
) -> None:
    seen: list[WarningContext] = []

    def spy(ctx: WarningContext) -> list[Diagnostic]:
        seen.append(ctx)
        return []

    monkeypatch.setattr(registry, "DETECTORS", [SimpleNamespace(detect=spy)])
    _render(mode, _AXIS_BOARD)
    axis = seen[-1].charts["bars"].axis_x
    assert axis is not None
    assert axis.ticks_visible is True
