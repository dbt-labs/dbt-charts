"""Tests for auto-link resolver: row-grain table detail, FK-dimension drill,
filter cell links, and multi-dimension chart auto-link.

Consolidation: after the resolver is live the table-index template no longer
synthesizes the link inline. The regression test at the bottom verifies that
/data/.../index pages still produce a detail link identically.
"""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path
from typing import TYPE_CHECKING

import pytest

if TYPE_CHECKING:
    from dbt_charts.core.registered_views.router import RouteMatch
    from dbt_charts.core.template.query_result import QueryResult

from dbt_charts.core.project import Project
from dbt_charts.core.render.link_facts import LinkQuery


class _DuckdbSchema:
    """Every source runs on DuckDB, which keeps names as written."""

    def dialect_of(self, source: str) -> str:
        return "duckdb"


def _sql_query(sql: str, source: str = "dw") -> LinkQuery:
    return LinkQuery(source, sql=sql)


# ---------------------------------------------------------------------------
# Where a query's rows come from: the base-table facts the engine decides links from
# ---------------------------------------------------------------------------


class TestSourceSchemaTableBailConditions:
    """source_schema_table bails on queries that don't map to a single base table.

    These were formerly tested via resolve_column_set_link, but the bail logic
    lives entirely in source_schema_table — test it directly.
    """

    def test_multi_join_returns_empty(self) -> None:
        """source_schema_table itself always bails on JOINs (no env
        param) — fail-closed, unaffected by this file's FK-proven JOIN
        resolution which lives in _loc_for_query instead."""
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query(
            "SELECT o.id, c.name FROM orders o JOIN customers c ON o.cust_id = c.id"
        )
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)

    def test_cte_returns_empty(self) -> None:
        """Bails because `orders` has no schema prefix — not because of the CTE
        itself (schema-qualified single-CTE-wrap queries now resolve; see
        TestCteGrainResolution.test_simple_cte_wrap_resolves)."""
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query("WITH cte AS (SELECT * FROM orders) SELECT * FROM cte")
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)

    def test_subquery_returns_empty(self) -> None:
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query("SELECT * FROM (SELECT id, name FROM orders) sub")
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)

    def test_no_schema_bails(self) -> None:
        """SQL FROM bare table (no schema prefix) — can't build canonical path."""
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query("SELECT * FROM orders")
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)

    def test_group_by_bails_with_require_row_grain(self) -> None:
        """Aggregated query with require_row_grain=True bails."""
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query(
            "SELECT customer_id, COUNT(*) AS n FROM analytics.orders GROUP BY customer_id"
        )
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)

    def test_distinct_bails_with_require_row_grain(self) -> None:
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query("SELECT DISTINCT customer_id FROM analytics.orders")
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)

    def test_aggregate_function_bails_with_require_row_grain(self) -> None:
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query("SELECT id, SUM(amount) AS total FROM analytics.orders")
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)

    def test_catalog_qualified_bails(self) -> None:
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query("SELECT id FROM mydb.analytics.orders")
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)


# ---------------------------------------------------------------------------
# CTE grain resolution (new): schema-qualified CTEs now resolve
# ---------------------------------------------------------------------------


class TestCteGrainResolution:
    """source_schema_table resolves CTE-wrapped row-grain queries.

    These tests were failing before the resolver was added — the old code
    unconditionally bailed on any CTE. They verify the new behavior.
    """

    def test_simple_cte_wrap_resolves(self) -> None:
        """CTE wrapping a schema-qualified table → resolves to base (source, schema, table)."""
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query(
            "WITH cte AS (SELECT * FROM analytics.orders) SELECT * FROM cte"
        )
        loc = source_schema_table(query, _DuckdbSchema(), require_row_grain=True)
        assert loc == ("dw", "analytics", "orders")

    def test_cte_aggregate_in_body_bails(self) -> None:
        """GROUP BY inside CTE body → still bails (aggregation collapses grain)."""
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query(
            "WITH agg AS (SELECT user_id, COUNT(*) AS n FROM analytics.events GROUP BY 1)"
            " SELECT * FROM agg"
        )
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)

    def test_cte_distinct_in_body_bails(self) -> None:
        """DISTINCT inside CTE body → still bails."""
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query(
            "WITH cte AS (SELECT DISTINCT user_id FROM analytics.orders) SELECT * FROM cte"
        )
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)

    def test_cte_agg_function_in_body_bails(self) -> None:
        """Aggregate function inside CTE body → still bails."""
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query(
            "WITH cte AS (SELECT id, SUM(amount) AS total FROM analytics.orders)"
            " SELECT * FROM cte"
        )
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)

    def test_cte_subquery_in_body_bails(self) -> None:
        """Subquery inside CTE body → still bails."""
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query(
            "WITH cte AS (SELECT * FROM analytics.orders"
            " WHERE id = (SELECT MAX(id) FROM analytics.orders)) SELECT * FROM cte"
        )
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)

    def test_cte_join_in_body_bails(self) -> None:
        """JOIN inside CTE body → bails (can't prove grain without FK proof here)."""
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query(
            "WITH cte AS (SELECT o.id, c.name FROM analytics.orders o"
            " JOIN analytics.customers c ON o.cust_id = c.id) SELECT * FROM cte"
        )
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)

    def test_cte_chart_mark_path_still_bails(self) -> None:
        """require_row_grain=False (chart mark path) → CTE still bails (unchanged)."""
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query(
            "WITH cte AS (SELECT * FROM analytics.orders) SELECT * FROM cte"
        )
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=False)

    def test_cte_catalog_qualified_base_bails(self) -> None:
        """CTE over catalog-qualified base table (3-part name) → bails."""
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query(
            "WITH cte AS (SELECT * FROM db.schema.orders) SELECT * FROM cte"
        )
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)

    def test_outer_select_ignores_cte_bails(self) -> None:
        """Outer FROM doesn't reference the CTE at all → must not resolve to the
        CTE's base table.

        Regression test: the resolver
        validated the CTE body thoroughly but never checked what the outer
        query actually reads from. This degenerate query defines a CTE over
        `t1` but the outer SELECT reads from `t2` entirely — resolving to
        `t1` here would emit a drill for the wrong table.
        """
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query(
            "WITH x AS (SELECT a FROM analytics.t1) SELECT b FROM analytics.t2"
        )
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)

    def test_outer_select_references_unrelated_name_bails(self) -> None:
        """Outer FROM is a bare name that isn't the CTE's alias → bails.

        Same bug class as test_outer_select_ignores_cte_bails, but the outer
        table reference is unqualified rather than schema-qualified — must
        still fail the "outer FROM is this CTE" check, not fall through to
        some other bail path by accident.
        """
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query(
            "WITH cte AS (SELECT * FROM analytics.orders) SELECT * FROM other_name"
        )
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)

    def test_outer_select_distinct_bails(self) -> None:
        """DISTINCT on the *outer* SELECT (CTE body itself is clean) → bails.

        Regression test: the guard
        checked GROUP BY/DISTINCT/aggregate functions inside the CTE body but
        not on the outer SELECT that actually produces the emitted rows. This
        is exactly the non-goal the task calls out — an aggregated/deduped
        result must never get a per-row detail drill.
        """
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query(
            "WITH c AS (SELECT * FROM analytics.tickets)"
            " SELECT DISTINCT owner_id, status FROM c"
        )
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)

    def test_outer_select_aggregate_function_bails(self) -> None:
        """Aggregate function on the *outer* SELECT (CTE body itself is clean)
        → bails. Same bug class as test_outer_select_distinct_bails."""
        from dbt_charts.core.render.link_facts import source_schema_table

        query = _sql_query(
            "WITH c AS (SELECT amount FROM analytics.orders)"
            " SELECT SUM(amount) AS total FROM c"
        )
        assert not source_schema_table(query, _DuckdbSchema(), require_row_grain=True)


# ---------------------------------------------------------------------------
# CTE alias tracking: emitted key param uses output column name
# ---------------------------------------------------------------------------


class TestTableIndexDetailLinkRegression:
    """Verify /data/.../index still links to detail page after template block removal."""

    def _col_results(self) -> dict[str, QueryResult]:
        from dbt_charts.core.template.query_result import QueryResult

        return {
            "columns": QueryResult(
                "q",
                rows=[
                    {"name": "id", "actual_type": "BIGINT"},
                    {"name": "status", "actual_type": "VARCHAR"},
                ],
            )
        }

    def _match(self) -> RouteMatch | None:
        from dbt_charts.core.registered_views.loader import load_builtin_registry
        from dbt_charts.core.registered_views.router import RouteRouter

        router = RouteRouter(load_builtin_registry())
        return router.match("/data/snowflake/analytics/orders/")


# ---------------------------------------------------------------------------
# End-to-end render wiring — real DuckDB executor exercising the full path
# ---------------------------------------------------------------------------


def _setup_sqlite_project(tmp_path) -> tuple[str, str]:
    """Set up a minimal project with a SQLite source registered at the project level.

    Returns (db_path_str, source_name) where the source is registered in
    dbt_charts.yml so build_exec_env(local_project(tmp_path)) can resolve it.
    The SQLiteSchemaSource (used by the LayeredSchemaResolver) can then profile
    the table via pragma_table_info without requiring a dbt adapter.
    """
    import sqlite3

    import yaml

    db_path = tmp_path / "orders.sqlite"
    conn = sqlite3.connect(str(db_path))
    conn.execute("CREATE TABLE orders (id INTEGER, status TEXT)")
    conn.execute("INSERT INTO orders VALUES (1, 'open')")
    conn.commit()
    conn.close()

    # Register the source at the project level so resolve_source_config("dw")
    # works in the LayeredSchemaResolver path.
    sources_yaml = {"sources": {"dw": {"type": "sqlite", "path": str(db_path)}}}
    (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

    return str(db_path), "dw"


class TestAutoLinkRenderWiring:
    """Integration: renderer → chart resolution → fetch_column_rows_for_link()
    → the engine's key choice → link injected onto resolved chart.

    Uses a SQLite source registered at the project level (dbt_charts.yml) so
    the LayeredSchemaResolver can profile the table via SQLiteSchemaSource
    (pragma_table_info) without requiring a dbt adapter. The source must be
    project-level (not board-level) because resolve_source_config only looks
    at project sources.
    """

    def _board_yaml(self, source_name: str, automatic_link: bool = True) -> str:
        flag = "true" if automatic_link else "false"
        return f"""\
title: "Orders"
links:
  auto: {flag}
source: {source_name}
queries:
  rows:
    source: {source_name}
    sql: SELECT id, status FROM main.orders
rows:
  - row_data
charts:
  row_data:
    title: "Orders"
    type: table
    query: rows
"""

    def test_rendered_html_contains_automatic_link_href(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """Full render with a SQLite source produces a cell-link href pointing to
        the canonical /data/<source>/<schema>/<table>/detail/ URL.

        This exercises the real wiring:
          renderer.render() reads the board's links.auto
          → chart resolution during the sizing pass synthesizes the auto-link
          → fetch_column_rows_for_link() → LayeredSchemaResolver.profile_table()
            → SQLiteSchemaSource.pragma_table_info → actual_type="INTEGER"
          → the engine's key choice picks "id" (INTEGER → encode=False)
          → synthesized link /data/dw/main/orders/detail/?id={{ id }}
          → table renderer emits cell-link href.
        """
        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        _db_path, source_name = _setup_sqlite_project(tmp_path)
        board_text = self._board_yaml(source_name)

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="html")
        html = rendered.output
        assert isinstance(html, str)

        # The cell-link renderer emits hrefs like:
        #   /data/dw/main/orders/detail/?id=1
        assert "/data/dw/main/orders/detail/" in html, (
            "Expected auto-link href '/data/dw/main/orders/detail/' in rendered HTML. "
            "This verifies the full wiring: renderer → fetch_column_rows_for_link → "
            "SQLiteSchemaSource → the engine's key choice → link on chart. "
            f"Rendered output (first 3000 chars): {html[:3000]}"
        )

    def test_automatic_link_off_emits_no_detail_href(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """When links.auto is off (default), the table chart emits no cell-link href."""
        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        _db_path, source_name = _setup_sqlite_project(tmp_path)
        board_text = self._board_yaml(source_name, automatic_link=False)

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="html")
        html = rendered.output
        assert isinstance(html, str)

        assert "/data/dw/" not in html, (
            "With links.auto off, no /data/ href should appear in rendered HTML."
        )

    def test_fk_automatic_link_does_not_bake_role_column_as_display_column(
        self,
        tmp_path,
        local_project: Callable[..., Project],
        monkeypatch: pytest.MonkeyPatch,
    ) -> None:
        """The FK per-column link path synthesizes ``resolved.columns`` from the
        data keys and bakes them onto the resolved chart. The renderer then takes
        its authored-columns branch and never runs the data-key role-strip, so a
        cascading ``style.row.role`` column would surface as a spurious "Row Role"
        display column unless the sizer excludes it when deriving the visible set.

        The dbt-manifest FK-edge discovery is
        stubbed (it needs a manifest this sqlite harness has no reason to carry);
        everything downstream — the column synthesis under test, the render — runs
        real.
        """
        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import link_facts as link_facts_mod, render

        from ..._run import Run

        _db_path, source_name = _setup_sqlite_project(tmp_path)

        # Force the FK per-column path to fire without a dbt manifest.
        def _fake_drill(*_a: object, **_k: object) -> dict[str, object]:
            return {
                "location": {"source": "dw", "schema": "main", "table": "orders"},
                "foreign_keys": [
                    {
                        "from_table": "orders",
                        "from_column": "status",
                        "to_table": "statuses",
                        "to_column": "name",
                    }
                ],
            }

        monkeypatch.setattr(link_facts_mod, "_drill", _fake_drill)

        board_yaml = f"""\
title: "Orders"
links:
  auto: true
source: {source_name}
queries:
  rows:
    source: {source_name}
    sql: "SELECT id, status, 'value' AS _df_row_role FROM main.orders"
rows:
  - row_data
charts:
  row_data:
    title: "Orders"
    type: table
    query: rows
    style:
      row:
        role: _df_row_role
"""
        board_text = board_yaml

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        html = render(executor.ctx, executor.ledger, format="html").output
        assert isinstance(html, str)

        # The FK path fired (baked columns) — otherwise this test is a no-op.
        assert "/data/dw/main/orders/detail/" in html, (
            "expected the FK auto-link href — the column-baking path must run "
            "for this regression to mean anything"
        )
        # ...but the cascading role column must never render as a display column.
        assert "Row Role" not in html, (
            "role marker column must not render even when FK auto-link bakes "
            "resolved.columns from the raw data keys"
        )


# ---------------------------------------------------------------------------
# Regression: auto-link must survive cache hits (links must appear on render 2+)
# ---------------------------------------------------------------------------


class TestAutoLinkCacheHitRegression:
    """Regression test for the bug where auto-link links vanish on cached renders.

    Root cause: render sourced column types from an ephemeral per-request
    cursor description cache populated only on a fresh query execution. On a
    cache hit the DuckDB file cache returned data to a new executor that had
    never executed the query, so that cache stayed empty → column_rows empty →
    the engine's key choice returns [] → link dropped.

    Fix: source column types from the LayeredSchemaResolver (stable across
    requests and cache hits/misses) rather than from the ephemeral per-request
    cursor description cache.

    Uses a SQLite source so SQLiteSchemaSource can profile the table via
    pragma_table_info without requiring a dbt adapter.
    """

    def _board_yaml(self, source_name: str) -> str:
        return f"""\
title: "Orders"
links:
  auto: true
source: {source_name}
queries:
  rows:
    source: {source_name}
    sql: SELECT id, status FROM main.orders
rows:
  - row_data
charts:
  row_data:
    title: "Orders"
    type: table
    query: rows
"""

    def test_automatic_link_present_on_second_request_with_duckdb_cache(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """Links must appear on every request, even when the DuckDB file cache is warm.

        This is the regression from #4320: dct serve creates a fresh Executor per
        request with an empty per-request cursor description cache. When the DuckDB
        file cache has a cached result, execute_query() returns early from
        the cache lookup without re-executing the query, so that cache stays empty →
        column_rows empty → the engine's key choice returns [] → link dropped.

        The fix: source column types from LayeredSchemaResolver (stable across
        requests) rather than from the ephemeral per-executor cursor cache.
        """
        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.execute.trivial_local_cache import TrivialDuckDBCache
        from dbt_charts.core.render import render

        from ..._run import Run

        _db_path, source_name = _setup_sqlite_project(tmp_path)
        board_text = self._board_yaml(source_name)

        cache_path = tmp_path / "cache.duckdb"
        env = build_exec_env(local_project(tmp_path))

        # Request 1: fresh executor, empty caches — query executes, result cache warms.
        result_cache_1 = TrivialDuckDBCache(db_path=cache_path)
        executor_1 = Run(
            board_text,
            env=env,
            use_cache=True,
            result_cache=result_cache_1,
        )
        html_1 = render(executor_1.ctx, executor_1.ledger, format="html").output
        assert isinstance(html_1, str)
        result_cache_1.close()

        # Request 2: NEW executor (simulating next HTTP request). Its per-request
        # cursor description cache starts empty. _lookup_cached finds the result in
        # the DuckDB file cache → returns early without executing → that cache stays
        # empty. This is where the old code dropped the link.
        result_cache_2 = TrivialDuckDBCache(db_path=cache_path)
        executor_2 = Run(
            board_text,
            env=env,
            use_cache=True,
            result_cache=result_cache_2,
        )
        html_2 = render(executor_2.ctx, executor_2.ledger, format="html").output
        assert isinstance(html_2, str)
        result_cache_2.close()

        detail_prefix = "/data/dw/main/orders/detail/"

        assert detail_prefix in html_1, (
            "Request 1 (DuckDB cache miss) must contain auto-link href. "
            f"Got (first 2000 chars): {html_1[:2000]}"
        )
        assert detail_prefix in html_2, (
            "Request 2 (DuckDB cache HIT, fresh executor) must also contain "
            "auto-link href — this is the regression: links vanished on every "
            "cached render. "
            f"Got (first 2000 chars): {html_2[:2000]}"
        )


# ---------------------------------------------------------------------------
# String/UUID key support — percent-encoding
# ---------------------------------------------------------------------------


class TestAutoLinkStringKeyEndToEnd:
    """Integration: full render with a VARCHAR id emits percent-encoded cell hrefs."""

    def _board_yaml(self, source_name: str) -> str:
        return f"""\
title: "Users"
links:
  auto: true
source: {source_name}
queries:
  rows:
    source: {source_name}
    sql: SELECT id, name FROM main.users
rows:
  - user_data
charts:
  user_data:
    title: "Users"
    type: table
    query: rows
"""

    def test_rendered_html_contains_encoded_varchar_id_href(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """Full render with a SQLite source having a TEXT id produces encoded cell hrefs.

        VARCHAR id → template {{ id | urlencode }} → href /data/dw/main/users/detail/?id=<encoded>
        """
        import sqlite3

        import yaml

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        db_path = tmp_path / "users.sqlite"
        conn = sqlite3.connect(str(db_path))
        conn.execute("CREATE TABLE users (id TEXT, name TEXT)")
        conn.execute("INSERT INTO users VALUES ('user@example.com', 'Alice')")
        conn.commit()
        conn.close()

        sources_yaml = {"sources": {"dw": {"type": "sqlite", "path": str(db_path)}}}
        (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

        board_text = self._board_yaml("dw")

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="html")
        html = rendered.output
        assert isinstance(html, str)

        # The href must contain the encoded email — @ → %40
        assert "detail/?id=user%40example.com" in html, (
            "Expected percent-encoded href with user%40example.com. "
            f"First 3000 chars: {html[:3000]}"
        )


# ---------------------------------------------------------------------------
# FK-dimension drill
# ---------------------------------------------------------------------------


class TestFkDrillPrecedence:
    """FK-drill links (per-column) coexist with row-level detail link (fallback).

    Precedence:
      explicit col_config.link > FK-drill per-column link > chart_root_link (row-level)
    """

    def test_fk_column_gets_drill_link_not_row_detail(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """A table over deal with owner_id declared FK → owner_id cells link to
        /data/db/main/owner/detail/ not the deal detail page.

        Uses SQLite (registered at project level in dbt_charts.yml) so the
        env can resolve the source. The manifest.json is written
        into target/ so _all_manifest_relationships() finds the FK edge.
        """
        import json
        import sqlite3

        import yaml

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.inspect.sources.dbt import extract_all_relationships
        from dbt_charts.core.render import render

        from ..._run import Run

        # Populate a SQLite file with the deal table (main. is the default schema)
        db_path = tmp_path / "deals.sqlite"
        conn = sqlite3.connect(str(db_path))
        conn.execute(
            "CREATE TABLE deal (id INTEGER PRIMARY KEY, owner_id TEXT, stage TEXT)"
        )
        conn.execute("INSERT INTO deal VALUES (1, 'owner_001', 'open')")
        conn.commit()
        conn.close()

        # Register the source at project level so build_exec_env picks it up
        sources_yaml = {"sources": {"db": {"type": "sqlite", "path": str(db_path)}}}
        (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

        # Write a manifest with a declared relationships: test FK edge
        manifest = {
            "nodes": {
                "test.fk": {
                    "resource_type": "test",
                    "test_metadata": {
                        "name": "relationships",
                        "kwargs": {
                            "to": "ref('owner')",
                            "field": "owner_id",
                            "column_name": "owner_id",
                        },
                    },
                    "column_name": "owner_id",
                    "attached_node": "model.deal",
                },
                "model.deal": {
                    "resource_type": "model",
                    "name": "deal",
                    "alias": "deal",
                },
                "model.owner": {
                    "resource_type": "model",
                    "name": "owner",
                    "alias": "owner",
                },
            }
        }
        fk_edges = extract_all_relationships(manifest)
        assert any(
            e["from_table"] == "deal" and e["from_column"] == "owner_id"
            for e in fk_edges
        ), f"FK edge deal.owner_id not found in: {fk_edges}"

        target_dir = tmp_path / "target"
        target_dir.mkdir()
        (target_dir / "manifest.json").write_text(json.dumps(manifest))

        # Board YAML: source references project-level "db" (not inline)
        board_yaml = """\
title: "Deals"
links:
  auto: true
source: db
queries:
  rows:
    source: db
    sql: SELECT id, owner_id, stage FROM main.deal
rows:
  - chart
charts:
  chart:
    title: "Deals"
    type: table
    query: rows
"""
        board_text = board_yaml

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="html")
        html = rendered.output
        assert isinstance(html, str)

        # owner_id cells must link to /data/db/main/owner/detail/ (FK drill)
        # schema is "main" because the SQL uses main.deal
        assert "/data/db/main/owner/detail/" in html, (
            "Expected FK drill link '/data/db/main/owner/detail/' for owner_id column. "
            f"Rendered HTML (first 3000 chars): {html[:3000]}"
        )
        # id cells should link to the deal detail page (row-level detail fallback)
        assert "/data/db/main/deal/detail/" in html, (
            "Expected row-level detail link '/data/db/main/deal/detail/' for id column. "
            f"Rendered HTML (first 3000 chars): {html[:3000]}"
        )


# ---------------------------------------------------------------------------
# FK-column drill injection: authored link survives, table with no FKs gets
# row-level detail link (regression guard for the inlined injection logic)
# ---------------------------------------------------------------------------


class TestChartAutoLinkRenderSingle:
    """Integration: non-table charts pick up auto-link when links.auto is on.

    Tests that chart resolution during the sizing pass synthesizes a link
    for bar charts with dimension channels, using the unified resolver.
    """

    def test_bar_chart_x_fk_gets_entity_detail_link(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """Bar chart with x=owner_id (declared FK) → entity detail link in SVG."""
        import json
        import sqlite3

        import yaml

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        db_path = tmp_path / "deals.sqlite"
        conn = sqlite3.connect(str(db_path))
        conn.execute("CREATE TABLE deal (owner_id TEXT, revenue REAL)")
        conn.execute("INSERT INTO deal VALUES ('owner_001', 50000.0)")
        conn.execute("INSERT INTO deal VALUES ('owner_002', 75000.0)")
        conn.commit()
        conn.close()

        sources_yaml = {"sources": {"db": {"type": "sqlite", "path": str(db_path)}}}
        (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

        manifest = {
            "nodes": {
                "test.fk": {
                    "resource_type": "test",
                    "test_metadata": {
                        "name": "relationships",
                        "kwargs": {
                            "to": "ref('owner')",
                            "field": "owner_id",
                            "column_name": "owner_id",
                        },
                    },
                    "column_name": "owner_id",
                    "attached_node": "model.deal",
                },
                "model.deal": {
                    "resource_type": "model",
                    "name": "deal",
                    "alias": "deal",
                },
                "model.owner": {
                    "resource_type": "model",
                    "name": "owner",
                    "alias": "owner",
                },
            }
        }
        target_dir = tmp_path / "target"
        target_dir.mkdir()
        (target_dir / "manifest.json").write_text(json.dumps(manifest))

        board_yaml = """\
title: "Revenue by Owner"
links:
  auto: true
source: db
queries:
  rows:
    source: db
    sql: SELECT owner_id, SUM(revenue) AS revenue FROM main.deal GROUP BY owner_id
rows:
  - chart
charts:
  chart:
    title: "Revenue by Owner"
    type: bar
    query: rows
    x: owner_id
    y: revenue
"""
        board_text = board_yaml

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="svg")
        svg = rendered.output
        assert isinstance(svg, str)

        # The bar chart marks should have hrefs pointing to owner entity detail
        assert "/data/db/main/owner/detail/" in svg, (
            "Expected entity detail href '/data/db/main/owner/detail/' in bar chart SVG. "
            f"SVG snippet (first 3000 chars): {svg[:3000]}"
        )

    def test_bar_chart_two_plain_text_dims_produces_encoded_filter_link(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """Bar x=region (TEXT), color=plan (TEXT) → encoded filter link.

        String dimension values are percent-encoded by the engine, so region='east' and plan='pro' produce safe
        query-string parameters. Two string channels → both appear in the filter URL.
        """
        import sqlite3

        import yaml

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        db_path = tmp_path / "sales.sqlite"
        conn = sqlite3.connect(str(db_path))
        conn.execute("CREATE TABLE sales (region TEXT, plan TEXT, revenue REAL)")
        conn.execute("INSERT INTO sales VALUES ('east', 'pro', 10.0)")
        conn.execute("INSERT INTO sales VALUES ('west', 'free', 5.0)")
        conn.commit()
        conn.close()

        sources_yaml = {"sources": {"db": {"type": "sqlite", "path": str(db_path)}}}
        (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

        board_yaml = """\
title: "Sales"
links:
  auto: true
source: db
queries:
  rows:
    source: db
    sql: SELECT region, plan, SUM(revenue) AS revenue FROM main.sales GROUP BY region, plan
rows:
  - chart
charts:
  chart:
    title: "Sales by region and plan"
    type: bar
    query: rows
    x: region
    color: plan
    y: revenue
"""
        board_text = board_yaml

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="svg")
        svg = rendered.output
        assert isinstance(svg, str)

        # Both region and plan are TEXT — the engine percent-encodes them.
        assert "/data/db/main/sales/?region=" in svg, (
            "Bar chart with TEXT dimensions must produce an encoded filter link. "
            f"SVG snippet (first 3000 chars): {svg[:3000]}"
        )

    def test_chart_explicit_link_not_overwritten(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """Explicit link: on a bar chart is not overwritten by auto-link."""
        import sqlite3

        import yaml

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        db_path = tmp_path / "regions.sqlite"
        conn = sqlite3.connect(str(db_path))
        conn.execute("CREATE TABLE region (name TEXT, revenue REAL)")
        conn.execute("INSERT INTO region VALUES ('east', 100.0)")
        conn.commit()
        conn.close()

        sources_yaml = {"sources": {"db": {"type": "sqlite", "path": str(db_path)}}}
        (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

        board_yaml = """\
title: "Revenue"
links:
  auto: true
source: db
queries:
  rows:
    source: db
    sql: SELECT name, revenue FROM main.region
rows:
  - chart
charts:
  chart:
    title: "Revenue by region"
    type: bar
    query: rows
    x: name
    y: revenue
    link: /custom/{{ x }}/report
"""
        board_text = board_yaml

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="svg")
        svg = rendered.output
        assert isinstance(svg, str)

        # Authored link: must survive; no auto-link path injection
        assert "/custom/" in svg, (
            "Authored link: '/custom/...' must be preserved in bar chart SVG. "
            f"SVG snippet (first 3000 chars): {svg[:3000]}"
        )
        # Auto-link should NOT override
        assert "/data/db/" not in svg, (
            "Auto-link must not override explicit link: in bar chart. "
            f"SVG snippet (first 3000 chars): {svg[:3000]}"
        )


# ---------------------------------------------------------------------------
# Regression: FK-keyed table rows link to their OWN table detail
# (not the FK-referenced parent entity)
# ---------------------------------------------------------------------------


class TestFkKeyedTableOwnDetail:
    """Regression: a table whose primary key IS an FK must still link each row
    to its own /data/.../detail/ URL, not the parent entity's detail page.

    Pattern: 1:1 extension table where ``user_profile.id`` references ``user.id``.
    The row identity IS the FK column value, but the link should be:
      /data/db/main/user_profile/detail/?id=<value>  (own table)
    NOT:
      /data/db/main/user/detail/?id=<value>  (parent entity — WRONG)

    This was the regression introduced by the unification: passing fk_edges to
    resolve_column_set_link with row_detail=True caused the single-FK key path
    to redirect to the referenced entity instead of the own table.

    Fix: _synthesize_automatic_link passes fk_edges=[] for the table path;
    the FK drill injects FK-drill on NON-identity columns only.
    """

    def test_fk_keyed_table_links_to_own_detail(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """Table with id=FK still links rows to own table detail, not parent.

        user_profile.id references user.id (1:1 extension pattern).
        Auto-link on user_profile table must emit:
          /data/db/main/user_profile/detail/?id=...
        NOT:
          /data/db/main/user/detail/?id=...
        """
        import json
        import sqlite3

        import yaml

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        db_path = tmp_path / "profiles.sqlite"
        conn = sqlite3.connect(str(db_path))
        # user_profile.id is an FK to user.id — 1:1 extension table
        conn.execute("CREATE TABLE user_profile (id INTEGER, bio TEXT)")
        conn.execute("INSERT INTO user_profile VALUES (1, 'Alice bio')")
        conn.execute("INSERT INTO user_profile VALUES (2, 'Bob bio')")
        conn.commit()
        conn.close()

        sources_yaml = {"sources": {"db": {"type": "sqlite", "path": str(db_path)}}}
        (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

        # FK edge: user_profile.id → user.id (identity key is an FK)
        manifest = {
            "nodes": {
                "test.fk_profile_user": {
                    "resource_type": "test",
                    "test_metadata": {
                        "name": "relationships",
                        "kwargs": {
                            "to": "ref('user')",
                            "field": "id",
                            "column_name": "id",
                        },
                    },
                    "column_name": "id",
                    "attached_node": "model.user_profile",
                },
                "model.user_profile": {
                    "resource_type": "model",
                    "name": "user_profile",
                    "alias": "user_profile",
                },
                "model.user": {
                    "resource_type": "model",
                    "name": "user",
                    "alias": "user",
                },
            }
        }
        target_dir = tmp_path / "target"
        target_dir.mkdir()
        (target_dir / "manifest.json").write_text(json.dumps(manifest))

        board_yaml = """\
title: "User Profiles"
links:
  auto: true
source: db
queries:
  rows:
    source: db
    sql: SELECT id, bio FROM main.user_profile
rows:
  - chart
charts:
  chart:
    title: "User Profiles"
    type: table
    query: rows
"""
        board_text = board_yaml

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="html")
        html = rendered.output
        assert isinstance(html, str)

        # Row-level link MUST point to own table (user_profile), not parent (user)
        assert "/data/db/main/user_profile/detail/" in html, (
            "FK-keyed table must link rows to its OWN table detail URL, "
            "not the parent entity. "
            f"Rendered HTML (first 3000 chars): {html[:3000]}"
        )
        # Must NOT redirect to the FK-referenced parent entity
        assert "/data/db/main/user/detail/" not in html, (
            "Row-level link must NOT redirect to FK parent (user) — "
            "the key is the row's own identity, even when it's also an FK. "
            f"Rendered HTML (first 3000 chars): {html[:3000]}"
        )


# ---------------------------------------------------------------------------
# Regression: non-identity FK column suppressed when table has no plain id
# (deal.owner_id should drill to /owner/detail/, not be silently skipped)
# ---------------------------------------------------------------------------


class TestNonIdentityFkNotSuppressed:
    """Regression: a table whose identity key set is ALL *_id columns (because
    there is no plain ``id`` column) must NOT suppress FK drill on non-identity
    FK columns like ``owner_id``.

    Root cause: ``the engine's key choice`` returns every ``*_id`` column when no plain
    ``id`` exists (composite FK identity).  ``the FK drill`` then
    classifies ALL those ``*_id`` columns as ``identity_keys`` and skips FK-drill
    injection on them — including ``owner_id``, which is a genuine FK to a
    different table, not deal's own PK.

    Correct behavior for the deal table (no ``id`` column):
    - ``deal_id`` → own-table detail URL (PK / identity key)
    - ``owner_id`` → FK-drill link to owner/detail/ (non-identity FK column)
    Both must be present simultaneously.
    """

    def test_pk_and_non_identity_fk_both_present(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """Table with deal_id (PK) + owner_id (FK to owner) and no plain id:
        deal_id → own-table detail, owner_id → owner detail. Both must appear.
        """
        import json
        import sqlite3

        import yaml

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        db_path = tmp_path / "deals.sqlite"
        conn = sqlite3.connect(str(db_path))
        # No plain "id" column — deal_id and owner_id are both *_id columns.
        conn.execute(
            "CREATE TABLE deal (deal_id INTEGER PRIMARY KEY, owner_id TEXT, stage TEXT)"
        )
        conn.execute("INSERT INTO deal VALUES (1, 'owner_001', 'open')")
        conn.commit()
        conn.close()

        sources_yaml = {"sources": {"db": {"type": "sqlite", "path": str(db_path)}}}
        (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

        # FK edge: deal.owner_id → owner.owner_id (recommended, confidence 0.9)
        manifest = {
            "nodes": {
                "test.fk_deal_owner": {
                    "resource_type": "test",
                    "test_metadata": {
                        "name": "relationships",
                        "kwargs": {
                            "to": "ref('owner')",
                            "field": "owner_id",
                            "column_name": "owner_id",
                        },
                    },
                    "column_name": "owner_id",
                    "attached_node": "model.deal",
                },
                "model.deal": {
                    "resource_type": "model",
                    "name": "deal",
                    "alias": "deal",
                },
                "model.owner": {
                    "resource_type": "model",
                    "name": "owner",
                    "alias": "owner",
                },
            }
        }
        target_dir = tmp_path / "target"
        target_dir.mkdir()
        (target_dir / "manifest.json").write_text(json.dumps(manifest))

        board_yaml = """\
title: "Deals"
links:
  auto: true
source: db
queries:
  rows:
    source: db
    sql: SELECT deal_id, owner_id, stage FROM main.deal
rows:
  - chart
charts:
  chart:
    title: "Deals"
    type: table
    query: rows
"""
        board_text = board_yaml

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="html")
        html = rendered.output
        assert isinstance(html, str)

        # deal_id cells → own-table detail (root link)
        assert "/data/db/main/deal/detail/" in html, (
            "Expected own-table detail link '/data/db/main/deal/detail/' for deal_id. "
            f"Rendered HTML (first 3000 chars): {html[:3000]}"
        )
        # owner_id cells → FK drill to owner detail
        assert "/data/db/main/owner/detail/" in html, (
            "Expected FK-drill link '/data/db/main/owner/detail/' for owner_id. "
            "This is the regression: owner_id was silently suppressed because "
            "the engine's key choice returned it as part of the identity key set when no "
            "plain 'id' column existed, causing the FK drill to skip it. "
            f"Rendered HTML (first 3000 chars): {html[:3000]}"
        )


# ---------------------------------------------------------------------------
# Regression: measure on x must NOT drive a link
# ---------------------------------------------------------------------------


class TestMeasureOnXNoLink:
    """Regression: a measure column on the x channel must not generate an auto-link.

    Pattern: scatter chart x=revenue (quantitative/float) — revenue is a measure,
    not a dimension, so no drill link should be synthesized.

    Before the fix: _synthesize_automatic_link unconditionally added x to channel_cols,
    so a scatter with x=revenue produced a wrong filter link like
      /data/db/main/sales/?revenue={{ x }}&...
    which makes no semantic sense (filtering by a continuous measure value).
    """

    def test_scatter_measure_x_no_link(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """Scatter chart with x=revenue (float measure) emits no auto-link href."""
        import sqlite3

        import yaml

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        db_path = tmp_path / "sales.sqlite"
        conn = sqlite3.connect(str(db_path))
        conn.execute("CREATE TABLE sales (revenue REAL, n_deals INTEGER, region TEXT)")
        conn.execute("INSERT INTO sales VALUES (50000.0, 5, 'east')")
        conn.execute("INSERT INTO sales VALUES (75000.0, 8, 'west')")
        conn.commit()
        conn.close()

        sources_yaml = {"sources": {"db": {"type": "sqlite", "path": str(db_path)}}}
        (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

        board_yaml = """\
title: "Sales Scatter"
links:
  auto: true
source: db
queries:
  rows:
    source: db
    sql: SELECT revenue, n_deals FROM main.sales
rows:
  - chart
charts:
  chart:
    title: "Revenue vs Deals"
    type: scatter
    query: rows
    x: revenue
    y: n_deals
"""
        board_text = board_yaml

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="svg")
        svg = rendered.output
        assert isinstance(svg, str)

        # Measure on x must NOT drive a link — no /data/ href expected
        assert "/data/db/" not in svg, (
            "Scatter chart with x=revenue (float measure) must not produce an "
            "auto-link. Revenue is a measure, not a dimension — linking by a "
            "continuous float value is semantically wrong. "
            f"SVG snippet (first 3000 chars): {svg[:3000]}"
        )

    def test_horizontal_bar_links_on_x_not_on_measure_y(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """Horizontal bar chart auto-links on x=region, never on y=amount.

        Bar semantics fix x=category, y=measure regardless of orientation
        (see _bake_cartesian_axes docstring) — style.orientation only flips
        which screen axis renders which channel. Auto-link must key off the
        category (x), never the measure (y), on a horizontal bar exactly as
        it would on a vertical one.
        """
        import sqlite3

        import yaml

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        db_path = tmp_path / "revenue.sqlite"
        conn = sqlite3.connect(str(db_path))
        conn.execute("CREATE TABLE revenue (region TEXT, amount REAL)")
        conn.execute("INSERT INTO revenue VALUES ('east', 50000.0)")
        conn.execute("INSERT INTO revenue VALUES ('west', 75000.0)")
        conn.commit()
        conn.close()

        sources_yaml = {"sources": {"db": {"type": "sqlite", "path": str(db_path)}}}
        (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

        board_yaml = """\
title: "Revenue by Region (Horizontal)"
links:
  auto: true
source: db
queries:
  rows:
    source: db
    sql: SELECT region, amount FROM main.revenue
rows:
  - chart
charts:
  chart:
    title: "Revenue by Region"
    type: bar
    query: rows
    x: region
    y: amount
    style:
      orientation: horizontal
"""
        board_text = board_yaml

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="svg")
        svg = rendered.output
        assert isinstance(svg, str)

        # y=amount is the measure axis regardless of orientation — must NOT
        # drive a link. The dimension is x=region, which must.
        assert "/data/db/main/revenue/?amount=" not in svg, (
            "Horizontal bar with y=amount (measure axis) must not produce a "
            "filter link on the measure column. "
            f"SVG snippet (first 3000 chars): {svg[:3000]}"
        )
        assert "/data/db/main/revenue/?region=" in svg, (
            "Horizontal bar with x=region (category) must produce a filter "
            "link on the category column, same as a vertical bar would. "
            f"SVG snippet (first 3000 chars): {svg[:3000]}"
        )


# ---------------------------------------------------------------------------
# Chart filter links: string dimension values are percent-encoded
# (the engine encodes the ASCII delimiter set)
# ---------------------------------------------------------------------------


class TestChartFilterLinkUrlSafety:
    """Chart filter links for string dimension columns are percent-encoded by the engine.

    The encoding covers the ASCII delimiter set that structurally corrupts a
    ?col=value query string.
    """

    def test_string_dimension_ampersand_produces_encoded_filter_link(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """Bar x=region (TEXT) with value 'A&B' produces an encoded filter link.

        The engine encodes '&' as '%26', so '?region=A%26B' is
        a structurally valid query string the client-side variable interceptor
        can parse back correctly.
        """
        import sqlite3

        import yaml

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        db_path = tmp_path / "sales.sqlite"
        conn = sqlite3.connect(str(db_path))
        conn.execute("CREATE TABLE sales (region TEXT, revenue REAL)")
        conn.execute("INSERT INTO sales VALUES ('A&B', 100.0)")
        conn.execute("INSERT INTO sales VALUES ('north east', 50.0)")
        conn.commit()
        conn.close()

        sources_yaml = {"sources": {"db": {"type": "sqlite", "path": str(db_path)}}}
        (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

        board_yaml = """\
title: "Sales"
links:
  auto: true
source: db
queries:
  rows:
    source: db
    sql: SELECT region, SUM(revenue) AS revenue FROM main.sales GROUP BY region
rows:
  - chart
charts:
  chart:
    title: "Sales by region"
    type: bar
    query: rows
    x: region
    y: revenue
"""
        board_text = board_yaml

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="svg")
        svg = rendered.output
        assert isinstance(svg, str)

        # String dimension with '&' → encoded filter link (%26 for ampersand)
        assert "/data/db/main/sales/?region=" in svg, (
            "Bar chart with TEXT dimension 'region' must produce an encoded filter "
            "link — '&' encodes to '%26' by the engine. "
            f"SVG snippet (first 3000 chars): {svg[:3000]}"
        )
        assert "A%26B" in svg, (
            "Value 'A&B' must be encoded as 'A%26B' in the href. "
            f"SVG snippet (first 3000 chars): {svg[:3000]}"
        )

    def test_string_dimension_space_produces_encoded_filter_link(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """Bar x=name (TEXT) with value 'north east' produces an encoded filter link.

        Space is encoded as '%20' by the engine.
        """
        import sqlite3

        import yaml

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        db_path = tmp_path / "regions.sqlite"
        conn = sqlite3.connect(str(db_path))
        conn.execute("CREATE TABLE region (name TEXT, revenue REAL)")
        conn.execute("INSERT INTO region VALUES ('north east', 100.0)")
        conn.commit()
        conn.close()

        sources_yaml = {"sources": {"db": {"type": "sqlite", "path": str(db_path)}}}
        (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

        board_yaml = """\
title: "Revenue"
links:
  auto: true
source: db
queries:
  rows:
    source: db
    sql: SELECT name, revenue FROM main.region
rows:
  - chart
charts:
  chart:
    title: "Revenue by region"
    type: bar
    query: rows
    x: name
    y: revenue
"""
        board_text = board_yaml

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="svg")
        svg = rendered.output
        assert isinstance(svg, str)

        # Space encoded as '%20'
        assert "/data/db/main/region/?name=" in svg, (
            "Bar chart with TEXT dimension containing spaces must produce an "
            "encoded filter link — space encodes to '%20' by the engine. "
            f"SVG snippet (first 3000 chars): {svg[:3000]}"
        )
        assert "north%20east" in svg, (
            "Value 'north east' must be encoded as 'north%20east' in the href. "
            f"SVG snippet (first 3000 chars): {svg[:3000]}"
        )

    def test_full_delimiter_set_round_trips_through_urllib(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """A value hitting every encoded character decodes back to the original.

        Exercises %, +, #, ?, / and = together (not just & and space, covered
        above), including a leading '%' to pin the encode-% -first ordering:
        if % were encoded after another substitution, this value would
        double-encode and fail to round-trip.
        """
        import re
        import sqlite3
        from urllib.parse import parse_qs

        import yaml

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        original = "100%+a&b#c?d/e=f"
        db_path = tmp_path / "labels.sqlite"
        conn = sqlite3.connect(str(db_path))
        conn.execute("CREATE TABLE labels (name TEXT, revenue REAL)")
        conn.execute("INSERT INTO labels VALUES (?, 100.0)", (original,))
        conn.commit()
        conn.close()

        sources_yaml = {"sources": {"db": {"type": "sqlite", "path": str(db_path)}}}
        (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

        board_yaml = """\
title: "Labels"
links:
  auto: true
source: db
queries:
  rows:
    source: db
    sql: SELECT name, revenue FROM main.labels
rows:
  - chart
charts:
  chart:
    title: "Revenue by label"
    type: bar
    query: rows
    x: name
    y: revenue
"""
        board_text = board_yaml

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="svg")
        svg = rendered.output
        assert isinstance(svg, str)

        match = re.search(r"/data/db/main/labels/\?name=([^\"]+)", svg)
        assert match is not None, (
            f"Filter link not found in SVG. First 3000 chars: {svg[:3000]}"
        )
        decoded = parse_qs(f"name={match.group(1)}")["name"][0]
        assert decoded == original


# ---------------------------------------------------------------------------
# Chart filter links: derived / aliased columns must not produce links
# ---------------------------------------------------------------------------


class TestChartFilterLinkAliasedColumnBail:
    """Chart filter links must not be synthesized for SQL-alias / derived columns.

    source_schema_table() proves one base table, but the channel columns may
    be SQL aliases or computed expressions (e.g. SELECT region AS segment).
    The resolver must validate channel columns against the table's actual
    columns and bail (no link) for aliases or derived columns.
    """

    def test_aliased_dimension_column_produces_no_link(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """SELECT region AS segment — 'segment' is not a base-table column.

        The resolver must bail (no link) when the dimension column ('segment')
        is not present in the table's actual schema columns ('region').
        """
        import sqlite3

        import yaml

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        db_path = tmp_path / "sales.sqlite"
        conn = sqlite3.connect(str(db_path))
        conn.execute("CREATE TABLE sales (region TEXT, revenue REAL)")
        conn.execute("INSERT INTO sales VALUES ('east', 100.0)")
        conn.commit()
        conn.close()

        sources_yaml = {"sources": {"db": {"type": "sqlite", "path": str(db_path)}}}
        (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

        board_yaml = """\
title: "Sales by segment"
links:
  auto: true
source: db
queries:
  rows:
    source: db
    sql: SELECT region AS segment, SUM(revenue) AS revenue FROM main.sales GROUP BY region
rows:
  - chart
charts:
  chart:
    title: "Sales by segment"
    type: bar
    query: rows
    x: segment
    y: revenue
"""
        board_text = board_yaml

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="svg")
        svg = rendered.output
        assert isinstance(svg, str)

        # 'segment' is an alias for 'region' — not in the base table's schema
        assert "/data/db/main/sales/?segment=" not in svg, (
            "Bar chart with aliased dimension 'segment' (SQL alias for 'region') "
            "must NOT produce a filter link — 'segment' is not a real column of "
            "the 'sales' table, so filtering by it would return 0 rows. "
            f"SVG snippet (first 3000 chars): {svg[:3000]}"
        )


class TestIntegerDimChartFilterLink:
    """Integer dimension channels produce filter-by-dimension links end-to-end.

    Guards against _synthesize_automatic_link silently bailing on integer-typed
    dimension columns. The negative path (string dims bailing) was the only
    path previously tested; this pins the positive path.
    """

    def test_integer_dimension_produces_filter_link(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """Bar x=quarter (INTEGER), no FK edge → filter link in SVG."""
        import sqlite3

        import yaml

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        db_path = tmp_path / "sales.sqlite"
        conn = sqlite3.connect(str(db_path))
        conn.execute("CREATE TABLE sales (quarter INTEGER, revenue REAL)")
        conn.execute("INSERT INTO sales VALUES (1, 100.0)")
        conn.execute("INSERT INTO sales VALUES (2, 150.0)")
        conn.commit()
        conn.close()

        sources_yaml = {"sources": {"db": {"type": "sqlite", "path": str(db_path)}}}
        (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

        board_yaml = """\
title: "Sales by Quarter"
links:
  auto: true
source: db
queries:
  rows:
    source: db
    sql: SELECT quarter, SUM(revenue) AS revenue FROM main.sales GROUP BY quarter
rows:
  - chart
charts:
  chart:
    title: "Revenue by quarter"
    type: bar
    query: rows
    x: quarter
    y: revenue
"""
        board_text = board_yaml

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="svg")
        svg = rendered.output
        assert isinstance(svg, str)

        assert "/data/db/main/sales/?quarter=" in svg, (
            "Bar chart with INTEGER dimension 'quarter' must produce a filter link. "
            f"SVG snippet (first 3000 chars): {svg[:3000]}"
        )

    def test_two_integer_dimensions_produce_multi_param_filter_link(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """Bar x=year (INTEGER), color=quarter (INTEGER) → both params in filter link."""
        import sqlite3

        import yaml

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        db_path = tmp_path / "sales.sqlite"
        conn = sqlite3.connect(str(db_path))
        conn.execute("CREATE TABLE sales (year INTEGER, quarter INTEGER, revenue REAL)")
        conn.execute("INSERT INTO sales VALUES (2024, 1, 100.0)")
        conn.execute("INSERT INTO sales VALUES (2024, 2, 150.0)")
        conn.commit()
        conn.close()

        sources_yaml = {"sources": {"db": {"type": "sqlite", "path": str(db_path)}}}
        (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

        board_yaml = """\
title: "Sales"
links:
  auto: true
source: db
queries:
  rows:
    source: db
    sql: SELECT year, quarter, SUM(revenue) AS revenue FROM main.sales GROUP BY year, quarter
rows:
  - chart
charts:
  chart:
    title: "Revenue by year and quarter"
    type: bar
    query: rows
    x: year
    color: quarter
    y: revenue
"""
        board_text = board_yaml

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        rendered = render(executor.ctx, executor.ledger, format="svg")
        svg = rendered.output
        assert isinstance(svg, str)

        assert "/data/db/main/sales/?year=" in svg, (
            "Multi-integer-dim bar chart must produce a filter link with 'year' param. "
            f"SVG snippet (first 3000 chars): {svg[:3000]}"
        )
        assert "quarter=" in svg, (
            "Multi-integer-dim bar chart must include 'quarter' param in filter link. "
            f"SVG snippet (first 3000 chars): {svg[:3000]}"
        )


# ---------------------------------------------------------------------------
# Regression: FK auto-link on pivot table's rows: dimension must coexist with
# correct pivot column headers
# ---------------------------------------------------------------------------


class TestFkPivotTableColumnsAndLinks:
    """Regression: pivot table with FK edges on its rows: dimension must render:
    (a) pivoted leaf column headers (Q1, Q2), not the tidy dimension key (quarter)
    (b) the FK href on the rows: dimension column (region)

    Both properties must hold simultaneously. If a future change restores the
    pre-refactor path that uses columns_promoted as-is (ignoring pivot status),
    (a) would break. If a change suppresses FK link synthesis for pivot tables
    entirely, (b) would break.
    """

    def test_fk_link_and_pivot_headers_coexist(
        self, tmp_path: Path, local_project: Callable[..., Project]
    ) -> None:
        """Pivot table with a FK edge on the rows: dimension renders both:

        (a) pivoted leaf headers Q1 / Q2, NOT the tidy 'quarter' column name,
        (b) the FK href for region cells (/data/dw/main/regions/detail/).

        This pins the current-main behavior so regressions surface immediately:
        - restoring the pre-refactor columns_promoted-as-visible-set path → (a) fails
        - suppressing FK link synthesis for all pivot tables → (b) fails
        """
        import json
        import sqlite3

        import yaml

        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.render import render

        from ..._run import Run

        # Tidy data: one row per (region, quarter) combination.  No GROUP BY in
        # the query — the pivot transform happens in the render layer, not SQL.
        # source_schema_table resolves plain SELECT to (dw, main, sales), which
        # allows fk_column_links to fetch FK edges for `sales`.
        db_path = tmp_path / "sales.sqlite"
        conn = sqlite3.connect(str(db_path))
        conn.execute("CREATE TABLE sales (region TEXT, quarter TEXT, revenue REAL)")
        conn.execute("INSERT INTO sales VALUES ('East', 'Q1', 100.0)")
        conn.execute("INSERT INTO sales VALUES ('East', 'Q2', 200.0)")
        conn.execute("INSERT INTO sales VALUES ('West', 'Q1', 150.0)")
        conn.execute("INSERT INTO sales VALUES ('West', 'Q2', 250.0)")
        conn.commit()
        conn.close()

        sources_yaml = {"sources": {"dw": {"type": "sqlite", "path": str(db_path)}}}
        (tmp_path / "dbt_charts.yml").write_text(yaml.dump(sources_yaml))

        # FK edge: sales.region → regions.region  (declared dbt relationship)
        # resolve_fk_column_links emits: region → /data/dw/main/regions/detail/
        manifest = {
            "nodes": {
                "test.fk_sales_regions": {
                    "resource_type": "test",
                    "test_metadata": {
                        "name": "relationships",
                        "kwargs": {
                            "to": "ref('regions')",
                            "field": "region",
                            "column_name": "region",
                        },
                    },
                    "column_name": "region",
                    "attached_node": "model.sales",
                },
                "model.sales": {
                    "resource_type": "model",
                    "name": "sales",
                    "alias": "sales",
                },
                "model.regions": {
                    "resource_type": "model",
                    "name": "regions",
                    "alias": "regions",
                },
            }
        }
        target_dir = tmp_path / "target"
        target_dir.mkdir()
        (target_dir / "manifest.json").write_text(json.dumps(manifest))

        board_yaml = """\
title: "Regional Sales"
links:
  auto: true
source: dw
queries:
  data:
    source: dw
    sql: SELECT region, quarter, revenue FROM main.sales
rows:
  - chart
charts:
  chart:
    title: "Regional Sales"
    type: table
    query: data
    rows:
      - region
    columns:
      - quarter
    values:
      - revenue
"""
        board_text = board_yaml

        executor = Run(
            board_text,
            env=build_exec_env(local_project(tmp_path)),
        )
        html = render(executor.ctx, executor.ledger, format="html").output
        assert isinstance(html, str)

        # (a) Pivot renders with leaf column headers from data values (Q1, Q2),
        # not the tidy dimension column name ('quarter').
        assert "Q1" in html, (
            "Pivot table must render leaf column header 'Q1', not the tidy "
            f"dimension key 'quarter'. HTML (first 3000 chars): {html[:3000]}"
        )
        assert "Q2" in html, (
            "Pivot table must render leaf column header 'Q2'. "
            f"HTML (first 3000 chars): {html[:3000]}"
        )

        # (b) FK href renders on the rows: dimension (region) cells.
        assert "/data/dw/main/regions/detail/" in html, (
            "FK link for pivot rows: dimension column 'region' must render as "
            "cell hrefs pointing to /data/dw/main/regions/detail/. "
            f"HTML (first 3000 chars): {html[:3000]}"
        )


def test_a_corrupt_manifest_fails_the_chart_not_the_render(
    tmp_path, local_project: Callable[..., Project]
) -> None:
    """The FK edges come from ``target/manifest.json``; a lookup that raises is
    that chart's error card, never a raise out of ``render()``."""
    from dbt_charts.core.execute.env import build_exec_env
    from dbt_charts.core.render import render

    from ..._run import Run

    _setup_sqlite_project(tmp_path)
    (tmp_path / "target").mkdir()
    (tmp_path / "target" / "manifest.json").write_text("{not json")
    board_yaml = """\
title: "Orders"
links:
  auto: true
source: dw
queries:
  rows:
    source: dw
    sql: "SELECT id, status FROM main.orders"
rows:
  - orders
charts:
  orders:
    title: "Orders"
    type: table
    query: rows
"""
    run = Run(board_yaml, env=build_exec_env(local_project(tmp_path)))
    rendered = render(run.ctx, run.ledger, format="html")
    assert rendered.board_error is None
    assert rendered.output is not None
    assert rendered.chart_errors


class _FakeSchema:
    """What the link probe answers: one table's columns and the manifest's foreign keys."""

    def __init__(
        self,
        columns: list[dict[str, str]],
        edges: list[dict[str, str]] | None = None,
    ) -> None:
        self._columns = columns
        self._edges = edges or []

    def dialect_of(self, source: str) -> str:
        return "duckdb"

    def columns_of(self, loc: tuple[str, str, str]) -> list[dict[str, str]]:
        return self._columns

    def fk_edges_of(self, source: str, table: str) -> list[dict[str, str]]:
        return self._edges


_ORDERS_JOIN = (
    "SELECT o.id, c.name FROM main.orders o JOIN main.customers c ON o.cust_id = c.id"
)
_ORDERS_TO_CUSTOMERS = {
    "from_table": "orders",
    "from_column": "cust_id",
    "to_table": "customers",
    "to_column": "id",
}


class TestRowGrainFacts:
    """What the engine reads of a table's rows: where they come from, the table's
    columns and what each base column is called in the output."""

    def test_a_join_over_a_declared_foreign_key_resolves_to_its_spine(self) -> None:
        from dbt_charts.core.render.link_facts import _loc_for_query

        proven = _FakeSchema([], [_ORDERS_TO_CUSTOMERS])
        assert _loc_for_query(_sql_query(_ORDERS_JOIN), proven) == (
            "dw",
            "main",
            "orders",
        )
        assert not _loc_for_query(_sql_query(_ORDERS_JOIN), _FakeSchema([]))

    def test_a_cte_alias_is_traced_and_an_unlisted_key_is_not_assumed(self) -> None:
        """`id` here is the ticket number: the base `id` is never selected, so the
        engine must not drill by the output's `id`."""
        from dbt_charts.core.render.link_facts import _row_grain

        schema = _FakeSchema(
            [
                {"name": "id", "actual_type": "BIGINT"},
                {"name": "ticket_number", "actual_type": "BIGINT"},
                {"name": "subject", "actual_type": "VARCHAR"},
            ]
        )
        query = _sql_query(
            "WITH t AS (SELECT ticket_number AS id, subject FROM main.tickets) "
            "SELECT * FROM t"
        )
        facts = _row_grain(query, schema)
        assert facts is not None
        assert facts["location"] == {
            "source": "dw",
            "schema": "main",
            "table": "tickets",
        }
        assert facts["outputs"] == {"ticket_number": "id", "subject": "subject"}
        assert facts["unlisted_kept"] is False

    def test_a_column_reports_whether_a_url_carries_its_values_exactly(self) -> None:
        from dbt_charts.core.render.link_facts import _row_grain

        schema = _FakeSchema(
            [
                {"name": "id", "actual_type": "BIGINT"},
                {"name": "ratio", "actual_type": "DOUBLE"},
            ]
        )
        facts = _row_grain(_sql_query("SELECT * FROM main.orders"), schema)
        assert facts is not None
        assert {c["name"]: c["identity_keyable"] for c in facts["columns"]} == {
            "id": True,
            "ratio": False,
        }

    def test_a_table_over_aggregated_sql_has_no_row_grain(self) -> None:
        from dbt_charts.core.render.link_facts import _row_grain

        sql = "SELECT status, count(*) AS n FROM main.orders GROUP BY 1"
        assert _row_grain(_sql_query(sql), _FakeSchema([])) is None
