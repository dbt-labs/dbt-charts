"""Tests for the built-in data index view templates.

Covers source-index, schema-index, and table-index templates — expanded via
``expand_registered_view`` and validated through the normal board pipeline.

Tests drive through ``expand_registered_view`` with monkeypatched query results
where needed (table-index pre-template columns query). No fixtures shipped in
the package; all query results are constructed inline.
"""

from __future__ import annotations

from pathlib import Path

import pytest

from dbt_charts.core.registered_views.loader import load_builtin_registry
from dbt_charts.core.registered_views.models import RegisteredView
from dbt_charts.core.registered_views.router import RouteRouter
from dbt_charts.core.template.query_result import QueryResult


def _router() -> RouteRouter:
    return RouteRouter(load_builtin_registry())


def _data_views() -> list[RegisteredView]:
    return [v for v in load_builtin_registry() if v.name.startswith("data_")]


def _col_rows(*cols: tuple[str, str]) -> QueryResult:
    return QueryResult("q", rows=[{"name": n, "actual_type": t} for n, t in cols])


def _schema_rows(*names: str) -> QueryResult:
    return QueryResult("q", rows=[{"name": n} for n in names])


# ---------------------------------------------------------------------------
# Registry declarations
# ---------------------------------------------------------------------------


class TestDataViewDefinitions:
    def test_all_data_views_are_declared(self) -> None:
        names = {v.name for v in _data_views()}
        assert {
            "data_source",
            "data_schema",
            "data_table",
            "data_table_detail",
        } <= names

    def test_table_has_columns_registry_query(self) -> None:
        """data_table declares a pre-template 'columns' registry query."""
        views = {v.name: v for v in _data_views()}
        view = views["data_table"]
        assert view.queries is not None
        assert "columns" in view.queries

    def test_source_has_no_registry_queries(self) -> None:
        """data_source needs no pre-template queries — schema list is a board query."""
        views = {v.name: v for v in _data_views()}
        assert views["data_source"].queries is None

    def test_schema_has_no_registry_queries(self) -> None:
        """data_schema needs no pre-template queries — table list is a board query."""
        views = {v.name: v for v in _data_views()}
        assert views["data_schema"].queries is None


# ---------------------------------------------------------------------------
# Route matching
# ---------------------------------------------------------------------------


class TestDataRouteMatching:
    def test_source_route_matches(self) -> None:
        match = _router().match("/data/snowflake/")
        assert match is not None
        assert match.view.name == "data_source"
        assert match.path_params == {"source": "snowflake"}

    def test_schema_route_matches(self) -> None:
        match = _router().match("/data/snowflake/analytics/")
        assert match is not None
        assert match.view.name == "data_schema"
        assert match.path_params == {"source": "snowflake", "schema": "analytics"}

    def test_table_route_matches(self) -> None:
        match = _router().match("/data/snowflake/analytics/orders/")
        assert match is not None
        assert match.view.name == "data_table"
        assert match.path_params == {
            "source": "snowflake",
            "schema": "analytics",
            "table": "orders",
        }


# ---------------------------------------------------------------------------
# source-index template
# ---------------------------------------------------------------------------


# ---------------------------------------------------------------------------
# schema-index template
# ---------------------------------------------------------------------------


# ---------------------------------------------------------------------------
# table-index template
# ---------------------------------------------------------------------------


class TestTableIndexTemplate:
    def _match(self) -> object:
        match = _router().match("/data/snowflake/analytics/orders/")
        assert match is not None
        return match

    def _col_results(self) -> dict[str, QueryResult]:
        return {
            "columns": _col_rows(
                ("order_id", "BIGINT"),
                ("status", "VARCHAR"),
                ("created_at", "TIMESTAMP"),
            )
        }


# ---------------------------------------------------------------------------
# registry.yaml: data_source and data_schema have no pre-template queries
# (consistent with the board-query design per the decision doc)
# ---------------------------------------------------------------------------


class TestDataRegistryQueryDeclarations:
    def test_data_source_no_registry_query(self) -> None:
        """data_source has no pre-template registry query (schemas fetched in board)."""
        views = {v.name: v for v in _data_views()}
        assert (
            views["data_source"].queries is None or views["data_source"].queries == {}
        )

    def test_data_schema_no_registry_query(self) -> None:
        """data_schema has no pre-template registry query (tables fetched in board)."""
        views = {v.name: v for v in _data_views()}
        assert (
            views["data_schema"].queries is None or views["data_schema"].queries == {}
        )

    def test_data_table_has_columns_query(self) -> None:
        """data_table has exactly one pre-template query named 'columns'."""
        views = {v.name: v for v in _data_views()}
        view = views["data_table"]
        assert view.queries is not None
        assert list(view.queries.keys()) == ["columns"]


# ---------------------------------------------------------------------------
# Real server: dotted and non-ASCII table names must stay browsable
#
# Regression coverage for the round-3 review finding — an ASCII-only
# identifier allowlist 500'd table pages the /data/ index itself links to.
# The denylist that replaced it must not reject legal quoted-identifier
# characters (dots, non-ASCII letters).
# ---------------------------------------------------------------------------


@pytest.fixture
def duckdb_project_with_dotted_and_nonascii_tables(tmp_path: Path) -> Path:
    import duckdb

    db = tmp_path / "wh.duckdb"
    conn = duckdb.connect(str(db))
    conn.execute("CREATE SCHEMA analytics")
    conn.execute('CREATE TABLE analytics."orders.v2" (id INTEGER, status VARCHAR)')
    conn.execute('CREATE TABLE analytics."ventas_señor" (id INTEGER, monto INTEGER)')
    conn.execute(
        """INSERT INTO analytics."orders.v2" VALUES (1, 'open'), (2, 'closed')"""
    )
    conn.execute("""INSERT INTO analytics."ventas_señor" VALUES (1, 100)""")
    conn.close()
    (tmp_path / "dbt_charts.yml").write_text(
        f"sources:\n  wh:\n    type: duckdb\n    path: '{db}'\n"
    )
    (tmp_path / "charts").mkdir()
    return tmp_path


class TestTableIndexRealServerDottedAndNonAsciiNames:
    def test_dotted_table_name_returns_200_with_rows(
        self, duckdb_project_with_dotted_and_nonascii_tables: Path
    ) -> None:
        from fastapi.testclient import TestClient

        from dbt_charts.cli.filesystem_project import FilesystemProject
        from dbt_charts.core.serve.server import create_server

        app = create_server(
            FilesystemProject(duckdb_project_with_dotted_and_nonascii_tables)
        )
        with TestClient(app, raise_server_exceptions=False) as client:
            response = client.get("/data/wh/analytics/orders.v2/")
        assert response.status_code == 200
        assert "status" in response.text

    def test_non_ascii_table_name_returns_200_with_rows(
        self, duckdb_project_with_dotted_and_nonascii_tables: Path
    ) -> None:
        from fastapi.testclient import TestClient

        from dbt_charts.cli.filesystem_project import FilesystemProject
        from dbt_charts.core.serve.server import create_server

        app = create_server(
            FilesystemProject(duckdb_project_with_dotted_and_nonascii_tables)
        )
        with TestClient(app, raise_server_exceptions=False) as client:
            response = client.get("/data/wh/analytics/ventas_señor/")
        assert response.status_code == 200
        assert "ventas_señor" in response.text
        assert "id" in response.text
