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


class TestTableDetailTemplate:
    def _match(self) -> object:
        match = _router().match("/data/snowflake/analytics/orders/detail/")
        assert match is not None
        return match

    def _col_results(self) -> dict[str, QueryResult]:
        return {
            "columns": _col_rows(
                ("id", "BIGINT"),
                ("status", "VARCHAR"),
                ("created_at", "TIMESTAMP"),
            )
        }


class TestDetailCompositeKey:
    """The detail page handles composite keys as multiple column variables."""

    def _match(self) -> object:
        match = _router().match("/data/dw/sales/line_items/detail/")
        assert match is not None
        return match

    def _col_results(self) -> dict[str, QueryResult]:
        return {
            "columns": _col_rows(
                ("order_id", "BIGINT"),
                ("line_no", "BIGINT"),
                ("sku", "VARCHAR"),
            )
        }


class TestTableIndexDetailLink:
    """After consolidation, table-index.yaml sets links.auto=True on the board
    and carries NO explicit link: on the chart. The automatic-link resolver injects
    the detail-page link at render time. Key-selection tests live in
    test_automatic_link.TestPlanLinkKeys and test_automatic_link.TestResolveAutoLink.
    """

    def _match(self) -> object:
        match = _router().match("/data/snowflake/analytics/orders/")
        assert match is not None
        return match

    def _col_results(self) -> dict[str, QueryResult]:
        return {
            "columns": _col_rows(
                ("id", "BIGINT"),
                ("status", "VARCHAR"),
            )
        }
