"""`identifier(variable)` on a run: a variable's value is the table a query reads, and only
when it is one of the variable's own options."""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

import duckdb
import pytest

from dbt_charts.agent_api import ProjectSession
from dbt_charts.agent_api.query import lookup_board_query_sql, query_board
from dbt_charts.agent_api.validate import validate_paths
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.project import InMemoryBoard

LocalProject = Callable[..., FilesystemProject]

_OPTIONS_FROM_A_QUERY = """
variables:
  pick:
    input: select
    options:
      query: tables
      column: table_name
queries:
  tables:
    source: db
    sql: SELECT table_name FROM information_schema.tables WHERE table_schema = 'main'
"""
_STATIC_OPTIONS = """
variables:
  pick:
    input: select
    options:
      static: [orders, refunds]
queries:
"""
_BOARD = """title: T
VARIABLES
  detail:
    source: db
    sql: SELECT * FROM main.{{ identifier(pick) }}
charts:
  c:
    query: detail
    type: table
rows:
  - c
"""


def _project(
    tmp_path: Path, local_project: LocalProject, variables: str
) -> FilesystemProject:
    tmp_path.mkdir(exist_ok=True)
    database = tmp_path / "wh.duckdb"
    with duckdb.connect(str(database)) as connection:
        connection.execute("CREATE TABLE orders AS SELECT 1 AS o")
        connection.execute("CREATE TABLE refunds AS SELECT 2 AS r")
    (tmp_path / "dbt_charts.yml").write_text(
        f"sources:\n  db:\n    type: duckdb\n    path: {database}\n"
    )
    (tmp_path / "charts").mkdir()
    (tmp_path / "charts" / "b.yml").write_text(
        _BOARD.replace("VARIABLES\n", variables.lstrip("\n"))
    )
    return local_project(tmp_path)


def _rows(project: FilesystemProject, value: str) -> list[dict[str, object]]:
    with ProjectSession.from_project(project) as session:
        result = query_board(
            "detail",
            Path("charts/b.yml"),
            project,
            vars={"pick": value},
            env=session.env,
        )
    assert result.success, result
    return result.data


def _failure_code(project: FilesystemProject, value: str) -> str | None:
    with ProjectSession.from_project(project) as session:
        result = query_board(
            "detail",
            Path("charts/b.yml"),
            project,
            vars={"pick": value},
            env=session.env,
        )
    assert not result.success
    return result.error_code


@pytest.mark.parametrize(
    ("variables", "picked", "rows"),
    [
        (_OPTIONS_FROM_A_QUERY, "orders", [{"o": 1}]),
        (_OPTIONS_FROM_A_QUERY, "refunds", [{"r": 2}]),
        (_STATIC_OPTIONS, "refunds", [{"r": 2}]),
    ],
)
def test_a_named_query_run_reads_the_picked_table(
    tmp_path: Path,
    local_project: LocalProject,
    variables: str,
    picked: str,
    rows: list[dict[str, object]],
) -> None:
    project = _project(tmp_path, local_project, variables)
    assert _rows(project, picked) == rows


@pytest.mark.parametrize("variables", [_OPTIONS_FROM_A_QUERY, _STATIC_OPTIONS])
def test_a_value_outside_the_options_is_refused_before_it_reaches_sql(
    tmp_path: Path, local_project: LocalProject, variables: str
) -> None:
    project = _project(tmp_path, local_project, variables)
    assert _failure_code(project, "secrets") == "ERR-VARIABLE-VALUE-NOT-IN-OPTIONS"


def test_a_render_reads_the_picked_table(
    tmp_path: Path, local_project: LocalProject
) -> None:
    project = _project(tmp_path, local_project, _OPTIONS_FROM_A_QUERY)
    with ProjectSession.from_project(project) as session:
        result = session.render_board(
            board=InMemoryBoard(
                project.read_text("charts/b.yml"), path=project.path("charts/b.yml")
            ),
            variables={"pick": "refunds"},
        )
    assert result.status == "ok", result.board_error
    assert isinstance(result.data, dict)
    chart = result.data["items"][0]
    assert chart["data"] == [{"r": 2}]


def test_the_sql_preview_checks_static_options_and_cannot_check_query_options(
    tmp_path: Path, local_project: LocalProject
) -> None:
    static = _project(tmp_path / "s", local_project, _STATIC_OPTIONS)
    preview = lookup_board_query_sql(
        "detail", Path("charts/b.yml"), project=static, vars={"pick": "orders"}
    )
    assert preview.success and '"orders"' in (preview.sql or "")
    queried = _project(tmp_path / "q", local_project, _OPTIONS_FROM_A_QUERY)
    unavailable = lookup_board_query_sql(
        "detail", Path("charts/b.yml"), project=queried, vars={"pick": "orders"}
    )
    assert unavailable.error_code == "ERR-IDENTIFIER-OPTIONS-UNAVAILABLE"


def test_the_warehouse_check_reports_a_query_it_cannot_vouch_for_unchecked(
    tmp_path: Path, local_project: LocalProject
) -> None:
    project = _project(tmp_path, local_project, _OPTIONS_FROM_A_QUERY)
    with ProjectSession.from_project(project) as session:
        [report] = validate_paths(
            [Path("charts/b.yml")], project=project, env=session.env
        )
    assert report.success, report.errors
    unchecked = [
        w for w in report.warnings if w.code == "WARN-WAREHOUSE-CHECK-UNAVAILABLE"
    ]
    assert [w.query for w in unchecked] == ["detail"]
    assert "identifier(pick)" in unchecked[0].message
