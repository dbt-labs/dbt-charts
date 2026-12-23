"""Tests for HostBackend: board queries run through a host's own function.

Covers:
- the host function receives inlined SQL, the setup statements (time zone first)
  and the fetch limit
- rows past the ceiling are cut and flagged; the host's iterator is read no
  further than the row that decides the cut
- a failure in the host function is a query error, never an empty success
- columns and types of different length are refused
- a naive datetime in a column declared datetime_tz is refused
- live schema introspection is refused: the connection is the host's
"""

from __future__ import annotations

from collections.abc import Iterator
from datetime import datetime
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.column_types import ColumnType
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.codes import ERR_WAREHOUSE_RUNTIME
from dbt_charts.core.diagnostics.execution import ExecutionError
from dbt_charts.core.execute.backends.base import BackendRegistry
from dbt_charts.core.execute.backends.host import HostBackend, HostQuery, HostRows
from dbt_charts.core.execute.env import ExecEnv, make_exec_env
from dbt_charts.core.execute.run import run_query
from dbt_charts.core.execute.sql_literals import INLINE_PLACEHOLDERS
from dbt_charts.core.query.normalized import SqlQuery
from dbt_charts.core.sources.models import SnowflakeSourceConfig

INTEGER = ColumnType(kind="integer")


def _source() -> SnowflakeSourceConfig:
    return SnowflakeSourceConfig(
        type="snowflake", account="xy12345", database="analytics"
    )


def _env(host: HostBackend, tmp_path: Path) -> ExecEnv:
    return make_exec_env(
        project=FilesystemProject(tmp_path),
        backends=BackendRegistry({"snowflake": host}),
    )


def test_param_style_is_inline_placeholders() -> None:
    assert (
        HostBackend(lambda query: HostRows([], [], [])).param_style
        is INLINE_PLACEHOLDERS
    )


def test_host_receives_inlined_sql_setup_and_limit(tmp_path: Path) -> None:
    received: list[HostQuery] = []

    def run(query: HostQuery) -> HostRows:
        received.append(query)
        return HostRows(["id"], [INTEGER], [(5,)])

    result = run_query(
        _env(HostBackend(run), tmp_path),
        SqlQuery(
            sql="SELECT id FROM t WHERE id = {{ id }}",
            source="sf",
            setup_sql="CREATE TEMP TABLE x AS SELECT 1",
            limit=7,
        ),
        variables={"id": 5},
        source_config=_source(),
    )

    assert result.is_success, result.error
    assert result.data == [{"id": 5}]
    (query,) = received
    assert query.sql == "SELECT id FROM t WHERE id = 5"
    assert query.setup_sql == (
        "ALTER SESSION SET TIMEZONE = 'UTC'",
        "CREATE TEMP TABLE x AS SELECT 1",
    )
    assert query.time_zone == "UTC"
    assert query.max_rows == 7


def test_rows_past_the_ceiling_are_cut_and_flagged(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("DCT_MAX_ROWS_CEILING", "3")
    host = HostBackend(
        lambda query: HostRows(["id"], [INTEGER], iter([(i,) for i in range(10)]))
    )

    result = run_query(
        _env(host, tmp_path),
        SqlQuery(sql="SELECT id FROM t", source="sf"),
        source_config=_source(),
    )

    assert len(result.data) == 3
    assert result.truncated_reason == "max_rows"


def test_the_hosts_rows_are_not_read_past_the_cut(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("DCT_MAX_ROWS_CEILING", "2")

    def rows() -> Iterator[tuple[int]]:
        yield from ((i,) for i in range(3))
        raise AssertionError("read past the row that decides the cut")

    host = HostBackend(lambda query: HostRows(["id"], [INTEGER], rows()))

    result = run_query(
        _env(host, tmp_path),
        SqlQuery(sql="SELECT id FROM t", source="sf"),
        source_config=_source(),
    )

    assert len(result.data) == 2
    assert result.truncated_reason == "max_rows"


def test_host_failure_returns_error_not_empty_success(tmp_path: Path) -> None:
    def run(query: HostQuery) -> HostRows:
        raise RuntimeError("SQL compilation error: bad table")

    result = run_query(
        _env(HostBackend(run), tmp_path),
        SqlQuery(sql="SELECT * FROM missing", source="sf"),
        source_config=_source(),
    )

    assert result.error is not None and result.error.code is ERR_WAREHOUSE_RUNTIME
    assert result.data == []
    assert "bad table" in str(result.error)


def test_columns_and_types_of_different_length_are_refused(tmp_path: Path) -> None:
    host = HostBackend(lambda query: HostRows(["a", "b"], [INTEGER], [(1, 2)]))

    result = run_query(
        _env(host, tmp_path),
        SqlQuery(sql="SELECT 1", source="sf"),
        source_config=_source(),
    )

    assert result.is_success is False
    assert "2 columns but 1 types" in str(result.error)


def test_a_naive_datetime_in_a_datetime_tz_column_is_refused(tmp_path: Path) -> None:
    host = HostBackend(
        lambda query: HostRows(
            ["at"], [ColumnType(kind="datetime_tz")], [(datetime(2026, 1, 1, 9),)]
        )
    )

    with pytest.raises(ExecutionError, match="declared datetime_tz but holds a naive"):
        run_query(
            _env(host, tmp_path),
            SqlQuery(sql="SELECT 1", source="sf"),
            source_config=_source(),
        )


def test_schema_source_is_refused(tmp_path: Path) -> None:
    host = HostBackend(lambda query: HostRows([], [], []))
    with pytest.raises(DbtChartsError, match="no live schema introspection"):
        host.schema_source(_source(), FilesystemProject(tmp_path))
