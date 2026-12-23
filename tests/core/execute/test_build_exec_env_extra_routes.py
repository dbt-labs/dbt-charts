"""Tests for build_exec_env's `extra_routes` composition hook.

A host that needs its own backend for a source kind (e.g. Streamlit in
Snowflake's Snowpark session, which must run `snowflake` sources instead of a
dbt adapter) passes `extra_routes`, which replace the default route of the kinds
they name.
"""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path
from typing import Any, Never

import pytest

from dbt_charts.agent_api import ProjectSession
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.column_types import ColumnType, TypedRows
from dbt_charts.core.diagnostics.codes import ERR_ADAPTER_UNAVAILABLE
from dbt_charts.core.execute.backends.dbt_core import DbtBackend
from dbt_charts.core.execute.backends.host import HostBackend, HostQuery, HostRows
from dbt_charts.core.execute.backends.snowpark import SnowparkBackend
from dbt_charts.core.execute.compose import ResolvedQuery
from dbt_charts.core.execute.env import build_exec_env, close_env, make_exec_env
from dbt_charts.core.execute.run import run_query
from dbt_charts.core.execute.sql_literals import INLINE_PLACEHOLDERS
from dbt_charts.core.query.normalized import SqlQuery
from dbt_charts.core.sources.models import (
    DuckDBSourceConfig,
    PostgresSourceConfig,
    SnowflakeSourceConfig,
)


class _StubBackend:
    param_style = INLINE_PLACEHOLDERS

    def __init__(self) -> None:
        self.closed = False
        self.ran: list[str] = []

    def execute(self, source: Any, query: ResolvedQuery) -> TypedRows:
        self.ran.append(query.sql)
        return TypedRows(["stub"], [(True,)], [ColumnType(kind="boolean")], None)

    def schema_source(self, source: object, project: object) -> Never:
        raise NotImplementedError

    def interrupt(self) -> None:
        pass

    def close(self) -> None:
        self.closed = True


def _snowflake() -> SnowflakeSourceConfig:
    return SnowflakeSourceConfig(
        type="snowflake", account="xy12345", database="analytics"
    )


class TestExtraRoutes:
    def test_extra_route_runs_its_source_kind(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        stub = _StubBackend()
        registry = build_exec_env(
            local_project(tmp_path), extra_routes={"snowflake": stub}
        )
        run_query(
            registry, SqlQuery(sql="SELECT 1", source="sf"), source_config=_snowflake()
        )
        assert stub.ran == ["SELECT 1"]

    def test_registry_close_closes_extra_routes(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        stub = _StubBackend()
        registry = build_exec_env(
            local_project(tmp_path), extra_routes={"snowflake": stub}
        )
        close_env(registry)
        assert stub.closed

    def test_no_extra_routes_leaves_the_dbt_backend_on_snowflake(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        registry = build_exec_env(local_project(tmp_path))
        assert isinstance(registry.backends.for_source(_snowflake()), DbtBackend)

    def test_extra_route_leaves_other_kinds_alone(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        registry = build_exec_env(
            local_project(tmp_path), extra_routes={"snowflake": _StubBackend()}
        )
        postgres = PostgresSourceConfig(
            type="postgres", host="h", dbname="d", user="u", password="p"
        )
        assert isinstance(registry.backends.for_source(postgres), DbtBackend)


class _NoSession:
    def sql(self, query: str, /) -> Any:
        raise AssertionError("session must not be used")

    def get_current_database(self) -> str | None:
        raise AssertionError("session must not be used")

    def get_current_schema(self) -> str | None:
        raise AssertionError("session must not be used")


def test_from_project_rejects_extra_routes_with_an_injected_registry(
    tmp_path: Path,
) -> None:
    project = FilesystemProject(tmp_path)
    with pytest.raises(ValueError, match="extra_routes_factory"):
        ProjectSession.from_project(
            project,
            env=build_exec_env(project),
            extra_routes_factory=lambda: {
                "snowflake": SnowparkBackend(session=_NoSession())
            },
        )


def test_refresh_builds_fresh_extra_routes(tmp_path: Path) -> None:
    made: list[_StubBackend] = []

    def factory() -> dict[str, Any]:
        made.append(_StubBackend())
        return {"snowflake": made[-1]}

    session = ProjectSession.from_project(
        FilesystemProject(tmp_path), extra_routes_factory=factory
    )
    assert session.env is not None

    session.refresh()
    assert session.env is not None

    assert made[0].closed
    assert not made[1].closed


class TestClosedRoutes:
    def test_routes_are_the_whole_map_and_build_no_default_backend(
        self,
        tmp_path: Path,
        local_project: Callable[..., FilesystemProject],
        monkeypatch: pytest.MonkeyPatch,
    ) -> None:
        def refuse(*args: Any, **kwargs: Any) -> None:
            raise AssertionError("a default backend was built")

        for module, name in (
            ("duckdb_local", "DuckDBBackend"),
            ("sqlite", "SqliteBackend"),
        ):
            monkeypatch.setattr(
                f"dbt_charts.core.execute.backends.{module}.{name}", refuse
            )
        monkeypatch.setattr("dbt_charts.core.execute.env.warehouse_routes", refuse)
        stub = _StubBackend()

        registry = build_exec_env(local_project(tmp_path), routes={"snowflake": stub})

        assert registry.backends.for_source(_snowflake()) is stub
        assert not registry.backends.serves(
            DuckDBSourceConfig(type="duckdb", path=":memory:")
        )

    def test_routes_with_extra_routes_is_refused(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        with pytest.raises(ValueError, match="extra_routes"):
            build_exec_env(
                local_project(tmp_path),
                routes={"snowflake": _StubBackend()},
                extra_routes={"snowflake": _StubBackend()},
            )

    def test_session_runs_its_route_and_nothing_else(self, tmp_path: Path) -> None:
        ran: list[str] = []

        def run(query: HostQuery) -> HostRows:
            ran.append(query.sql)
            return HostRows(["n"], [ColumnType(kind="integer")], [(1,)])

        session = ProjectSession.from_project(
            FilesystemProject(tmp_path),
            routes_factory=lambda: {"snowflake": HostBackend(run)},
        )
        snowflake = run_query(
            session.env,
            SqlQuery(sql="SELECT 1", source="sf"),
            source_config=_snowflake(),
        )
        duckdb = run_query(
            session.env,
            SqlQuery(sql="SELECT 1", source="db"),
            source_config=DuckDBSourceConfig(type="duckdb", path=":memory:"),
        )

        assert snowflake.data == [{"n": 1}] and ran == ["SELECT 1"]
        assert duckdb.error is not None and duckdb.error.code is ERR_ADAPTER_UNAVAILABLE

    def test_refresh_builds_fresh_routes(self, tmp_path: Path) -> None:
        made: list[_StubBackend] = []

        def factory() -> dict[str, Any]:
            made.append(_StubBackend())
            return {"snowflake": made[-1]}

        session = ProjectSession.from_project(
            FilesystemProject(tmp_path), routes_factory=factory
        )
        assert session.env is not None
        session.refresh()
        assert session.env is not None

        assert made[0].closed and not made[1].closed

    @pytest.mark.parametrize("other", ["extra_routes_factory", "env"])
    def test_from_project_refuses_routes_factory_beside(
        self, tmp_path: Path, other: str
    ) -> None:
        project = FilesystemProject(tmp_path)
        beside: dict[str, Any] = {
            "extra_routes_factory": lambda: {},
            "env": make_exec_env(project),
        }
        with pytest.raises(ValueError, match="routes_factory"):
            ProjectSession.from_project(
                project, routes_factory=lambda: {}, **{other: beside[other]}
            )
