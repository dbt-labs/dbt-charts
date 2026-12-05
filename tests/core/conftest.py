"""Shared fixtures for the core tests: dbt adapter doubles."""

from __future__ import annotations

import sys
from types import ModuleType
from typing import Any

import pytest

from dbt_charts.core.column_types import ColumnType
from dbt_charts.core.dialects import SQLDialect
from dbt_charts.core.execute.backends.base import BackendRegistry
from dbt_charts.core.execute.backends.dbt_core import DbtBackend
from dbt_charts.core.execute.backends.typed_fetch import TypedRows
from dbt_charts.core.execute.compose import ResolvedQuery
from dbt_charts.core.execute.env import close_env, make_exec_env
from dbt_charts.core.execute.query_result import QueryResult, RowFetchLimit, take
from dbt_charts.core.execute.run import execute_on_backend, run_query
from dbt_charts.core.sources.models import DbtTargetSourceConfig


@pytest.fixture
def no_spog_probe(monkeypatch: pytest.MonkeyPatch) -> None:
    """Keep dbt-databricks' SPOG discovery probe off the network."""
    from dbt.adapters.databricks.spog import probe

    def offline_probe(_host: str) -> probe.HostMetadata:
        return probe.HostMetadata(host_type=None)

    monkeypatch.setattr(probe, "probe_host", offline_probe)


@pytest.fixture
def typed_via_execute(monkeypatch: pytest.MonkeyPatch) -> None:
    """Answer the dbt-adapter data query from a mocked ``adapter.execute``.

    For tests of the pool, retry and routing behavior, which script the adapter
    and assert on what it was sent; the caps the fetch was handed reach it as
    ``limit=``. The typed fetch itself is covered by
    ``execute/test_typed_fetch.py``.
    """

    def fetch(
        adapter: Any,
        dialect: SQLDialect,
        sql: str,
        time_zone: str,
        row_limit: RowFetchLimit,
    ) -> TypedRows:
        _, table = adapter.execute(sql, auto_begin=False, fetch=True, limit=row_limit)
        columns = list(table.column_names)
        rows, reason = take([tuple(row) for row in table.rows], columns, row_limit)
        return TypedRows(
            columns, rows, [ColumnType(kind="string") for _ in columns], reason
        )

    monkeypatch.setattr("dbt_charts.core.execute.backends.dbt_core.fetch_typed", fetch)


class DbtHarness:
    """A registry that routes every dbt warehouse kind to one ``DbtBackend``."""

    def __init__(
        self, project: Any, *, max_workers: int | None = None, profile_type: str
    ) -> None:  # type-state: explicit_any — test project double
        from dbt_charts.core.execute.backends.dbt_adapter_factory import (
            DBT_SOURCE_TYPES,
        )

        self.backend = DbtBackend(max_workers)
        self.registry = make_exec_env(
            project=project,
            backends=BackendRegistry(dict.fromkeys(DBT_SOURCE_TYPES, self.backend)),
            profile_type=profile_type,
        )

    def execute(
        self,
        query: Any,  # type-state: explicit_any — test query double
        variables: dict[str, Any] | None = None,  # type-state: explicit_any — test vars
        params: list[Any] | None = None,  # type-state: explicit_any — test params
        source_config: Any = None,  # type-state: explicit_any — test source
    ) -> QueryResult:
        return run_query(
            self.registry, query, variables, params, source_config=source_config
        )

    def run_resolved(
        self,
        resolved: ResolvedQuery,
        query: Any,  # type-state: explicit_any — test query double
        source: dict[str, Any],  # type-state: explicit_any — raw source fields
    ) -> QueryResult:
        """Send *resolved* to the backend for *source*, as a check that wraps the
        rendered statement does."""
        return execute_on_backend(
            self.registry,
            DbtTargetSourceConfig(**source),
            query.source,
            lambda _: resolved,
        )

    def close(self) -> None:
        close_env(self.registry)


@pytest.fixture
def fake_pyodbc(monkeypatch: pytest.MonkeyPatch) -> type[Exception]:
    """pyodbc's ``Error``, whose ``args`` lead with the SQLSTATE, on a stand-in
    module: the real one needs the system's unixODBC library to import."""
    pyodbc = ModuleType("pyodbc")
    error = type("Error", (Exception,), {})
    pyodbc.__dict__["Error"] = error
    monkeypatch.setitem(sys.modules, "pyodbc", pyodbc)
    return error
