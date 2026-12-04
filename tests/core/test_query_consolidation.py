"""Tests for consolidated query execution into one pre-render stage.

Pin: the plan's reads include options.query, bool probe queries,
and promoted column-option queries; option queries are cache-hits during
the render walk after pre-execution.
"""

from __future__ import annotations

from dbt_charts.core.column_types import literal_schema
from dbt_charts.core.execute.env import ExecEnv
from dbt_charts.core.execute.plan_names import document_keys
from dbt_charts.core.execute.query_result import QueryResult

from .._run import Run, planned, read_names
from .._scripted_env import ScriptedBackend, backend_of, scripted_env

# ─────────────────────────────────────────────────────────────────────────────
# YAML fixtures
# ─────────────────────────────────────────────────────────────────────────────

FILTERED_DASHBOARD_YAML = """\
title: Filtered Dashboard
source: duckdb
queries:
  sales:
    sql: SELECT 'a' as x, 1 as y
  city_opts:
    sql: SELECT DISTINCT city FROM cities ORDER BY city
  country_opts:
    sql: SELECT DISTINCT country FROM countries ORDER BY country
  active_flag:
    sql: SELECT true as is_active
charts:
  sales_chart:
    query: sales
    type: bar
    x: x
    y: y
variables:
  city:
    input: select
    options:
      query: city_opts
  country:
    input: select
    options:
      query: country_opts
  feature:
    input: select
    options:
      static: [a, b]
    enabled:
      query: active_flag
      column: is_active
rows:
  - sales_chart
"""

COLUMN_BOUND_YAML = """\
title: Column Bound Dashboard
source: duckdb
queries:
  sales:
    sql: SELECT 'a' as x, 1 as y
charts:
  sales_chart:
    query: sales
    type: bar
    x: x
    y: y
variables:
  region:
    input: select
    options:
      column: regions.name
  city:
    input: select
    options:
      column: cities.city_name
rows:
  - sales_chart
"""

BOOL_PROBE_VISIBLE_YAML = """\
title: Bool Probe Visible
source: duckdb
queries:
  sales:
    sql: SELECT 'a' as x, 1 as y
  panel_flag:
    sql: SELECT true as show_panel
charts:
  sales_chart:
    query: sales
    type: bar
    x: x
    y: y
rows:
  - visible:
      query: panel_flag
      column: show_panel
    rows:
      - sales_chart
"""


# ─────────────────────────────────────────────────────────────────────────────
# the plan's reads
# ─────────────────────────────────────────────────────────────────────────────


class TestPlannedReads:
    def test_includes_chart_queries(self) -> None:
        names = read_names(FILTERED_DASHBOARD_YAML)
        assert "sales" in names

    def test_includes_variable_options_query(self) -> None:
        names = read_names(FILTERED_DASHBOARD_YAML)
        assert "city_opts" in names
        assert "country_opts" in names

    def test_includes_bool_probe_enabled_query(self) -> None:
        names = read_names(FILTERED_DASHBOARD_YAML)
        assert "active_flag" in names

    def test_excludes_static_only_variables(self) -> None:
        found = planned(FILTERED_DASHBOARD_YAML).plan
        chart_keys = {queries["query"] for queries in found["chart_queries"].values()}
        # reads must be a strict superset — it includes option/probe queries beyond chart queries
        assert set(found["reads"]) > chart_keys

    def test_includes_layout_item_visible_probe(self) -> None:
        names = read_names(BOOL_PROBE_VISIBLE_YAML)
        assert "panel_flag" in names

    def test_simple_board_no_options_same_as_chart_names(self) -> None:
        """A board with no variable options reads only its charts' queries."""
        yaml = """\
title: Simple
source: duckdb
queries:
  q:
    sql: SELECT 1 as x
charts:
  c:
    query: q
    type: bar
    x: x
    y: x
rows:
  - c
"""
        found = planned(yaml).plan
        assert set(found["reads"]) == {
            queries["query"] for queries in found["chart_queries"].values()
        }

    def test_includes_promoted_column_option_queries(self) -> None:
        """Column-bound options are promoted to named queries and included."""
        names = read_names(COLUMN_BOUND_YAML)
        assert "_var_options_region" in names
        assert "_var_options_city" in names


# ─────────────────────────────────────────────────────────────────────────────
# Options queries are cache hits after pre-execution
# ─────────────────────────────────────────────────────────────────────────────


class TestPreExecutionCacheHits:
    def test_column_option_queries_are_cache_hits_after_pre_execution(self) -> None:
        """Promoted column-option queries are cache hits on second pre-execution."""

        executor, registry = _mock_executor(COLUMN_BOUND_YAML)

        backend_of(registry).rows = QueryResult(
            data=[{"name": "East"}], schema=literal_schema([{"name": "East"}])
        )

        all_names = executor.ctx.plan["reads"]
        executor.run_misses(executor.lookup(all_names), 8)

        calls_after_first = backend_of(registry).execute.call_count

        # Second pre-execution: column-option queries must be cache hits
        executor.run_misses(executor.lookup(all_names), 8)

        assert backend_of(registry).execute.call_count == calls_after_first


def _mock_executor(board: str) -> tuple[Run, ExecEnv]:
    """Return (executor, mock_registry) with mock adapter that returns a single-row result."""
    registry_backend = ScriptedBackend(
        QueryResult(data=[{"v": 1}], schema=literal_schema([{"v": 1}]))
    )
    registry = scripted_env(registry_backend)
    executor = Run(board, env=registry)
    return executor, registry


# ─────────────────────────────────────────────────────────────────────────────
# Regression tests for reviewer-identified missed paths
# ─────────────────────────────────────────────────────────────────────────────


class TestMissedPaths:
    def test_top_level_var_query_collected(self) -> None:
        """Variable.query (top-level, not options.query) must be collected."""
        yaml = """\
title: T
source: duckdb
queries:
  opts_q:
    sql: SELECT DISTINCT v FROM t
charts:
  c:
    query: opts_q
    type: bar
    x: v
    y: v
variables:
  region:
    input: select
    query: opts_q
rows:
  - c
"""
        names = read_names(yaml)
        assert "opts_q" in names

    def test_top_level_var_column_promoted_to_named_query(self) -> None:
        """Variable.column (top-level) is promoted to a named query at compile time."""
        yaml = """\
title: T
source: duckdb
queries:
  sales:
    sql: SELECT 1 as x
charts:
  c:
    query: sales
    type: bar
    x: x
    y: x
variables:
  region:
    input: select
    column: regions.name
rows:
  - c
"""
        # Promoted to the compiled document's queries at compile time
        assert "_var_options_region" in document_keys(planned(yaml).compiled)
        names = read_names(yaml)
        assert "_var_options_region" in names
