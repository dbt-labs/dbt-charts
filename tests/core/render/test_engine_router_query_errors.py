"""A chart whose query failed is its error card on the engine path: the warehouse's
classified errors (`ERR-BINDER-UNKNOWN-RELATION`, ...) reach the engine with their text
as the template's `detail`, so the engine words the card as the current renderer does.
An error that arrives without its text (one the failure cache holds without it, or a
file-source error whose message is the operation's) is the current renderer's to draw."""

from __future__ import annotations

import logging
import tempfile
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from dbt_charts.core.compile import compile as compile_board
from dbt_charts.core.diagnostics.execution import ExecutionError
from dbt_charts.core.execute import run as run_stage
from dbt_charts.core.execute.env import ExecEnv, build_exec_env
from dbt_charts.core.execute.query_plan import QueryPlan
from dbt_charts.core.project import Project
from dbt_charts.core.render import engine_router, render

from ..._run import Run

_SOURCES_DIR = Path(tempfile.mkdtemp(prefix="dct-router-query-errors-"))
(_SOURCES_DIR / "dbt_charts.yml").write_text(
    'sources:\n  mem:\n    type: duckdb\n    path: ":memory:"\n'
)

_BOARD = """
source: mem
queries:
  good:
    sql: select 1 as n
  bad:
    sql: select n from a_table_that_is_not_there
charts:
  ok:
    query: good
    type: kpi
    value: n
  broken:
    query: bad
    type: kpi
    value: n
rows:
  - ok
  - broken
"""


@pytest.fixture(autouse=True)
def auto_mode() -> None:
    engine_router.set_engine_mode(engine_router.EngineMode.AUTO)


def _drawn(
    board_yaml: str,
    local_project: Callable[..., Project],
    mode: engine_router.EngineMode,
) -> tuple[Any, int, int]:
    """The board rendered in `mode`, with the engine and fallback draws it counted."""
    project = local_project(_SOURCES_DIR)
    result = compile_board(board_yaml, project_sources=project.sources)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=build_exec_env(project))
    engine_router.set_engine_mode(mode)
    before = engine_router.routing_counts()
    rendered = render(result.board, run.ctx, run.ledger, format="svg")
    after = engine_router.routing_counts()
    assert rendered.board_error is None, rendered.board_error
    return (
        rendered,
        after["engine"] - before["engine"],
        after["fallback"] - before["fallback"],
    )


def _same_error_card(
    board_yaml: str, local_project: Callable[..., Project], code: str
) -> None:
    legacy, _, _ = _drawn(board_yaml, local_project, engine_router.EngineMode.LEGACY)
    rendered, engine, fallback = _drawn(
        board_yaml, local_project, engine_router.EngineMode.AUTO
    )
    assert (engine, fallback) == (1, 0)
    assert [e.code for e in rendered.chart_errors] == [code]
    assert [e.message for e in rendered.chart_errors] == [
        e.message for e in legacy.chart_errors
    ]
    assert isinstance(rendered.output, str) and 'data-chart-id="ok"' in rendered.output


def test_a_chart_whose_query_failed_is_the_engines_error_card_with_the_warehouses_text(
    local_project: Callable[..., Project],
) -> None:
    _same_error_card(_BOARD, local_project, "ERR-BINDER-UNKNOWN-RELATION")


_SYNTAX_ERROR = _BOARD.replace(
    "select n from a_table_that_is_not_there", "select n from (select 1 as n"
)


def test_a_query_error_with_a_sql_position_is_the_engines_error_card(
    local_project: Callable[..., Project],
) -> None:
    _same_error_card(_SYNTAX_ERROR, local_project, "ERR-UNPARSEABLE-SQL")


def test_a_failed_query_no_chart_reads_does_not_send_the_board_to_the_current_renderer(
    local_project: Callable[..., Project],
) -> None:
    board = _BOARD.replace(
        "charts:\n  ok:",
        "  unused:\n    sql: select n from a_table_that_is_not_there\ncharts:\n  ok:",
    ).replace("  - broken\n", "")
    project = local_project(_SOURCES_DIR)
    result = compile_board(board, project_sources=project.sources)
    assert result.success and result.board is not None, result.errors
    run = Run(result.board, env=build_exec_env(project))
    drawn = engine_router.routing_counts()["engine"]
    render(result.board, run.ctx, run.ledger, format="svg")
    assert engine_router.routing_counts()["engine"] == drawn + 1


def test_a_query_that_failed_unexpectedly_keeps_its_error_card_and_the_board_is_partial(
    local_project: Callable[..., Project],
    monkeypatch: pytest.MonkeyPatch,
    caplog: pytest.LogCaptureFixture,
) -> None:
    project = local_project(_SOURCES_DIR)
    result = compile_board(_BOARD, project_sources=project.sources)
    assert result.success and result.board is not None, result.errors
    run_planned = run_stage.run_planned

    def timing_out(env: ExecEnv, plan: QueryPlan, name: str, **options: Any) -> Any:
        if name == "bad":
            raise ExecutionError("query timeout")
        return run_planned(env, plan, name, **options)

    monkeypatch.setattr(run_stage, "run_planned", timing_out)
    run = Run(result.board, env=build_exec_env(project))
    before = engine_router.routing_counts()["fallback"]
    with caplog.at_level(logging.WARNING, logger=engine_router.__name__):
        rendered = render(result.board, run.ctx, run.ledger, format="svg")
    assert rendered.board_error is None, rendered.board_error
    assert [e.code for e in rendered.chart_errors] == ["ERR-INTERNAL"]
    assert isinstance(rendered.output, str) and 'data-chart-id="ok"' in rendered.output
    assert "the query failed unexpectedly: query timeout" in caplog.text
    assert engine_router.routing_counts()["fallback"] == before + 1
