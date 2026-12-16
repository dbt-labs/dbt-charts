"""A caller's value for a query-backed control binds as its options column's type."""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

import pytest

from dbt_charts.agent_api import ProjectSession
from dbt_charts.agent_api.query import query_board
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.execute.lookup import lookup_names
from dbt_charts.core.execute.run import Failed
from dbt_charts.core.execute.trivial_local_cache import TrivialDuckDBCache
from dbt_charts.core.project import InMemoryBoard

from ..._run import Run as BoardRun

LocalProject = Callable[..., FilesystemProject]

_BOARD = """
title: T
variables:
  flag:
    input: INPUT
    DATA_TYPE
    options:
      query: flag_options
queries:
  flag_options:
    source: db
    sql: SELECT * FROM (VALUES OPTIONS) AS t(value)
  q:
    source: db
    sql: SELECT typeof(BOUND) AS t
charts:
  c:
    query: q
    type: table
rows:
  - c
"""


def _project(
    tmp_path: Path,
    local_project: LocalProject,
    input_type: str = "select",
    data_type: str = "",
    options: str = "(true), (false)",
) -> FilesystemProject:
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  db:\n    type: duckdb\n    path: ':memory:'\n"
    )
    value = "{{ flag }}" if input_type == "select" else "{{ flag }}[1]"
    board = (
        _BOARD.replace("INPUT", input_type)
        .replace("DATA_TYPE", data_type)
        .replace("BOUND", value)
        .replace("OPTIONS", options)
    )
    (tmp_path / "charts").mkdir()
    (tmp_path / "charts" / "b.yml").write_text(board)
    return local_project(tmp_path)


def _bound_type(project: FilesystemProject, variables: dict[str, str]) -> str:
    with ProjectSession.from_project(project) as session:
        result = query_board(
            "q", Path("charts/b.yml"), project, vars=variables, env=session.env
        )
    assert result.success, result
    return result.data[0]["t"]


@pytest.mark.parametrize(
    ("options", "value", "bound"),
    [
        ("(true), (false)", "true", "BOOLEAN"),
        ("(1), (2)", "2", "INTEGER"),
        ("(DATE '2024-01-01')", "2024-01-01", "DATE"),
    ],
)
def test_url_value_binds_as_the_options_column_type(
    tmp_path: Path, local_project: LocalProject, options: str, value: str, bound: str
) -> None:
    project = _project(tmp_path, local_project, options=options)
    assert _bound_type(project, {"flag": value}) == bound
    with ProjectSession.from_project(project) as session:
        result = session.render_board(
            board=InMemoryBoard(
                project.read_text("charts/b.yml"), path=project.path("charts/b.yml")
            ),
            variables={"flag": value},
        )
    assert result.status == "ok", result.board_error


def test_multiselect_members_bind_and_pass_the_option_check(
    tmp_path: Path, local_project: LocalProject
) -> None:
    project = _project(tmp_path, local_project, input_type="multiselect")
    with ProjectSession.from_project(project) as session:
        result = session.render_board(
            board=InMemoryBoard(
                project.read_text("charts/b.yml"), path=project.path("charts/b.yml")
            ),
            variables={"flag": '["true", "false"]'},
        )
    assert result.status == "ok", result.board_error
    assert _bound_type(project, {"flag": '["true"]'}) == "BOOLEAN"


def test_declared_data_type_wins_over_the_options_column(
    tmp_path: Path, local_project: LocalProject
) -> None:
    project = _project(tmp_path, local_project, data_type="data_type: string")
    assert _bound_type(project, {"flag": "true"}) == "VARCHAR"


def test_a_failed_options_query_is_not_stored_as_the_consumers_failure(
    tmp_path: Path, local_project: LocalProject
) -> None:
    project = _project(
        tmp_path, local_project, options="(true)) AS x(value) JOIN missing"
    )
    with ProjectSession.from_project(project) as session:
        run = BoardRun(
            project.read_text("charts/b.yml"),
            env=session.env,
            variables={"flag": "true"},
        )
        outcome = run.run_misses(run.lookup(["q"]), None)["q"]
    assert isinstance(outcome, Failed)
    assert outcome.record is None


def test_an_options_query_reading_no_variable_runs_once_as_its_own_probe(
    tmp_path: Path, local_project: LocalProject
) -> None:
    project = _project(tmp_path, local_project)
    with ProjectSession.from_project(project) as session:
        runs: list[str] = []
        session.env.observers.append(lambda _type, status, _ms: runs.append(status))
        run = BoardRun(
            project.read_text("charts/b.yml"),
            env=session.env,
            variables={"flag": "true"},
        )
        outcomes = run.run_misses(run.lookup(["q", "flag_options"]), None)
    assert not any(isinstance(o, Failed) for o in outcomes.values()), outcomes
    assert runs == ["success", "success"]


def test_an_options_query_reading_a_cached_query_runs_beside_its_consumer(
    tmp_path: Path, local_project: LocalProject
) -> None:
    (tmp_path / "dbt_charts.yml").write_text(
        "sources:\n  db:\n    type: duckdb\n    path: ':memory:'\n"
    )
    (tmp_path / "charts").mkdir()
    (tmp_path / "charts" / "b.yml").write_text(
        """
title: T
source: db
variables:
  period:
    input: select
    options:
      query: periods
      column: period
    required: true
    default: All
queries:
  periods:
    sql: SELECT 'All' AS period UNION ALL SELECT n FROM {{ queries.items.cache }}
  items:
    sql: SELECT n FROM (VALUES ('a'), ('b')) AS t(n)
  shown:
    sql: SELECT n FROM {{ queries.items.cache }} WHERE {{ period }} = 'All'
charts:
  c:
    query: shown
    type: table
rows:
  - c
"""
    )
    project = local_project(tmp_path)
    with ProjectSession.from_project(project) as session:
        run = BoardRun(
            project.read_text("charts/b.yml"),
            env=session.env,
            result_cache=TrivialDuckDBCache(),
        )
        outcomes = run.run_misses(run.lookup(["shown"]), None)
    assert not any(isinstance(o, Failed) for o in outcomes.values()), outcomes


def test_an_incremental_options_query_a_render_resumes_is_not_settled_by_its_probe(
    tmp_path: Path, local_project: LocalProject
) -> None:
    project = _project(tmp_path, local_project, options="(1), (2)")
    text = project.read_text("charts/b.yml").replace(
        "  flag_options:\n", "  flag_options:\n    incremental: value\n"
    )
    cache = TrivialDuckDBCache()
    with ProjectSession.from_project(project) as session:
        for value in ["1", "2"]:
            run = BoardRun(
                text, env=session.env, variables={"flag": value}, result_cache=cache
            )
            found = lookup_names(
                run.under(None),
                run.ledger,
                ["q", "flag_options"],
                resume_incremental=True,
            )
            outcomes = run.run_misses(found, None)
            assert not any(isinstance(o, Failed) for o in outcomes.values())
