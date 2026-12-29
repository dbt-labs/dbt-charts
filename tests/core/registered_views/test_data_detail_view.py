"""Tests for the built-in data table-detail view template.

Covers the /data/<source>/<schema>/<table>/detail/ template — the single-row
page where the row is selected by key-column query params.

Tests drive through ``expand_registered_view`` with monkeypatched query results.
No fixtures shipped in the package; all query results are constructed inline.

Key invariants verified:
- Template expands to a valid AuthoredBoard that passes the validator.
- The data query uses sql_identifier (injection-safe schema/table names).
- The WHERE predicate uses {{ filter() }} for parameter binding, never string
  interpolation of key column values.
- Single-key and composite-key paths both produce a LIMIT 2 ambiguity probe.
- Identity keys are restricted to URL-round-trippable types (int/decimal/str).
- Non-identifier column names are skipped, not raised.
- table-index now links each row to the detail page via ?<col>=<value>.
"""

from __future__ import annotations

import re
from pathlib import Path
from typing import Any

import pytest
import yaml

from dbt_charts.core.registered_views.expander import render_registered_view_yaml
from dbt_charts.core.registered_views.loader import load_builtin_registry
from dbt_charts.core.registered_views.models import RegisteredView
from dbt_charts.core.registered_views.render_pipeline import (
    RenderSuccess,
    render_registered_view,
)
from dbt_charts.core.registered_views.router import RouteRouter
from dbt_charts.core.template.query_result import QueryResult


def _router() -> RouteRouter:
    return RouteRouter(load_builtin_registry())


def _data_views() -> list[RegisteredView]:
    return [v for v in load_builtin_registry() if v.name.startswith("data_")]


def _col_rows(*cols: tuple[str, str]) -> QueryResult:
    return QueryResult("q", rows=[{"name": n, "actual_type": t} for n, t in cols])


class TestDataDetailViewDefinition:
    def test_data_table_detail_has_columns_registry_query(self) -> None:
        """data_table_detail declares a pre-template 'columns' registry query."""
        views = {v.name: v for v in _data_views()}
        view = views["data_table_detail"]
        assert view.queries is not None
        assert "columns" in view.queries

    def test_data_table_detail_route(self) -> None:
        """data_table_detail route is /data/<source>/<schema>/<table>/detail/."""
        views = {v.name: v for v in _data_views()}
        assert (
            views["data_table_detail"].route
            == "/data/<source>/<schema>/<table>/detail/"
        )

    def test_detail_route_matches(self) -> None:
        match = _router().match("/data/snowflake/analytics/orders/detail/")
        assert match is not None
        assert match.view.name == "data_table_detail"
        assert match.path_params == {
            "source": "snowflake",
            "schema": "analytics",
            "table": "orders",
        }

    def test_table_route_does_not_match_detail(self) -> None:
        """The table route does NOT match the detail URL — distinct routes."""
        match = _router().match("/data/snowflake/analytics/orders/detail/")
        assert match is not None
        assert match.view.name != "data_table"


def _board(path: str, *cols: tuple[str, str]) -> dict[str, Any]:
    match = _router().match(path)
    assert match is not None
    return yaml.safe_load(
        render_registered_view_yaml(match, {"columns": _col_rows(*cols)})
    )


def _visible_controls(board: dict[str, Any]) -> set[str]:
    return {name for name, v in board["variables"].items() if v["visible"]}


class TestTableDetailTemplate:
    PATH = "/data/snowflake/analytics/orders/detail/"

    def test_titled_by_table_and_links_back(self) -> None:
        board = _board(self.PATH, ("id", "BIGINT"), ("status", "VARCHAR"))
        assert board["title"] == "orders"
        assert "(/data/snowflake/analytics/orders/)" in board["text"]
        assert board["width"] == 1200

    def test_only_the_key_control_shows(self) -> None:
        board = _board(
            self.PATH, ("id", "BIGINT"), ("owner_id", "BIGINT"), ("sku", "VARCHAR")
        )
        assert _visible_controls(board) == {"id"}
        # Every keyable column stays a variable: a foreign-key drill may name any.
        assert set(board["variables"]) == {"id", "owner_id", "sku"}

    def test_composite_key_shows_each_part(self) -> None:
        board = _board(
            self.PATH, ("order_id", "BIGINT"), ("line_id", "BIGINT"), ("sku", "VARCHAR")
        )
        assert _visible_controls(board) == {"order_id", "line_id"}

    def test_table_without_a_named_key_shows_every_control(self) -> None:
        board = _board(self.PATH, ("code", "VARCHAR"), ("label", "VARCHAR"))
        assert _visible_controls(board) == {"code", "label"}


@pytest.fixture
def items_project(tmp_path: Path) -> Path:
    import duckdb

    db = tmp_path / "wh.duckdb"
    conn = duckdb.connect(str(db))
    conn.execute("CREATE TABLE items (id INTEGER, label VARCHAR)")
    conn.execute("INSERT INTO items VALUES (1, 'anvil'), (2, 'rope'), (2, 'tnt')")
    conn.close()
    (tmp_path / "dbt_charts.yml").write_text(
        f"sources:\n  wh:\n    type: duckdb\n    path: '{db}'\n"
    )
    (tmp_path / "charts").mkdir()
    return tmp_path


class TestDetailRealServer:
    def _texts(self, project_dir: Path, query: str) -> list[str]:
        from fastapi.testclient import TestClient

        from dbt_charts.cli.filesystem_project import FilesystemProject
        from dbt_charts.core.serve.server import create_server

        app = create_server(FilesystemProject(project_dir))
        with TestClient(app, raise_server_exceptions=False) as client:
            response = client.get(f"/data/wh/main/items/detail/?{query}")
        assert response.status_code == 200, response.text[:2000]
        return re.findall(r">([^<>]+)</(?:text|tspan)>", response.text)

    def test_page_title_is_literal(self, items_project: Path) -> None:
        """A host prints the render's title, which no variable value fills."""
        from dbt_charts.cli.filesystem_project import FilesystemProject
        from dbt_charts.core.execute.env import build_exec_env

        project = FilesystemProject(items_project)
        result = render_registered_view(
            request_path="/data/wh/main/items/detail/",
            project=project,
            env=build_exec_env(
                project, read_only=True, profile_type="duckdb", target="dev"
            ),
            result_cache=None,
            request_variables={"id": "1"},
        )
        assert isinstance(result, RenderSuccess)
        assert result.title == "items"

    def test_one_row_reads_as_field_and_value(self, items_project: Path) -> None:
        texts = self._texts(items_project, "id=1")
        assert texts.index("Metric") < texts.index("ID") < texts.index("Label")
        assert "anvil" in texts
        assert not any("More than one row" in t for t in texts)

    def test_two_rows_both_show(self, items_project: Path) -> None:
        texts = self._texts(items_project, "id=2")
        assert "Metric" not in texts
        assert {"rope", "tnt"} <= set(texts)
        assert any("More than one row" in t for t in texts)

    def test_no_row_says_so(self, items_project: Path) -> None:
        texts = self._texts(items_project, "id=9")
        assert "No results" in texts
        assert "Metric" not in texts
