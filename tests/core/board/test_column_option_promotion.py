"""Tests for column-option query promotion at compile time.

Pins:
1. The engine promotes options.column and top-level variable.column to
   _var_{name}_options synthetic named queries with the right SQL.
2. The variable's option-query pointer is rewritten to the synthetic name.
3. Invalid identifiers (SQL injection risk) are refused by the compile.
4. the plan's reads includes the promoted column-option query.
5. Rendering the same board twice executes the query against the adapter only
   once — second render hits the persistent cache.
6. A failing column-option query degrades the dropdown to empty without
   aborting the render.
"""

from __future__ import annotations

import pytest

from dbt_charts._engine import CompileError
from dbt_charts.core.column_types import literal_schema
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.diagnostics.codes_execute import ERR_VARIABLE_OPTIONS_FAILED
from dbt_charts.core.diagnostics.execution import QueryError
from dbt_charts.core.engine.compile import wire_diagnostic
from dbt_charts.core.execute.query_plan import QueryPlan
from dbt_charts.core.execute.query_result import QueryResult

from ..._run import Run, planned
from ..._scripted_env import ScriptedBackend, scripted_env


def _plan(board_yaml: str) -> QueryPlan:
    return planned(board_yaml).plan


def _refusal(board_yaml: str) -> list[Diagnostic]:
    with pytest.raises(CompileError) as raised:
        planned(board_yaml)
    return [wire_diagnostic(d) for d in raised.value.diagnostics]


# ─────────────────────────────────────────────────────────────────────────────
# YAML fixtures — every case in this file is one minimal board that differs only
# in the column ref it binds, so they all come from the one builder.
# ─────────────────────────────────────────────────────────────────────────────


def _board_with_column_ref(col_ref: str, top_level: bool = False) -> str:
    """Build a minimal board binding ``region`` to ``col_ref``."""
    binding = (
        f"    column: {col_ref!r}"
        if top_level
        else f"    options:\n      column: {col_ref!r}"
    )
    return f"""\
title: Column Ref Test
source: db
queries:
  sales:
    sql: SELECT 1 AS x
charts:
  c:
    query: sales
    type: bar
    x: x
    y: x
variables:
  region:
    input: select
{binding}
rows:
  - c
"""


_OPTIONS_COLUMN_YAML = _board_with_column_ref("regions.name")
_TOP_LEVEL_COLUMN_YAML = _board_with_column_ref("regions.name", top_level=True)
_INVALID_IDENTIFIER_YAML = _board_with_column_ref("regions; DROP TABLE users--")
_INVALID_COLUMN_ONLY_YAML = _board_with_column_ref("name")


# ─────────────────────────────────────────────────────────────────────────────
# Test 1: The compile promotes the column ref to the right query + key
# ─────────────────────────────────────────────────────────────────────────────


class TestPromotion:
    def test_options_column_produces_synthetic_query(self) -> None:
        """options.column → _var_{name}_options in the plan, listing each value."""
        q = _plan(_OPTIONS_COLUMN_YAML)["queries"]["_var_options_region"]

        assert q["type"] == "sql"
        assert "DISTINCT name" in q["sql"]
        assert "regions" in q["sql"]
        assert "COUNT" not in q["sql"].upper()
        assert "ORDER BY" in q["sql"].upper()

    def test_options_column_pointer_rewritten(self) -> None:
        """After promotion, the variable's options come from the synthetic name."""
        plan = _plan(_OPTIONS_COLUMN_YAML)
        assert plan["variable_queries"]["region"]["options"] == "_var_options_region"

    def test_top_level_column_produces_synthetic_query(self) -> None:
        """top-level variable.column → _var_{name}_options in the plan."""
        q = _plan(_TOP_LEVEL_COLUMN_YAML)["queries"]["_var_options_region"]

        assert q["type"] == "sql"
        assert "DISTINCT name" in q["sql"]
        assert "regions" in q["sql"]

    def test_top_level_column_pointer_rewritten(self) -> None:
        """After promotion from var.column, the options come from the synthetic name."""
        plan = _plan(_TOP_LEVEL_COLUMN_YAML)
        assert plan["variable_queries"]["region"]["options"] == "_var_options_region"

    def test_invalid_identifier_raises_at_compile_time(self) -> None:
        """column ref containing SQL injection chars is refused by the compile."""
        errors = _refusal(_INVALID_IDENTIFIER_YAML)
        assert any(
            "region" in e.message.lower() or "identifier" in e.message.lower()
            for e in errors
        )

    def test_column_without_dot_raises_at_compile_time(self) -> None:
        """column ref without 'table.column' dot notation is refused by the compile."""
        assert _refusal(_INVALID_COLUMN_ONLY_YAML)

    def test_column_without_dot_carries_the_registered_code(self) -> None:
        """A missing dot is an authoring mistake, not an internal defect —
        ERR-INTERNAL is a bug signal per `dbt-charts/AGENTS.md`, not a tier."""
        errors = _refusal(_INVALID_COLUMN_ONLY_YAML)

        assert [e.code for e in errors] == ["ERR-VALIDATION-FIELD"]

    def test_sql_lists_each_value_in_value_order(self) -> None:
        """One row per distinct value, ordered by value, with no count."""
        q = _plan(_OPTIONS_COLUMN_YAML)["queries"]["_var_options_region"]
        expected = "SELECT DISTINCT name FROM regions ORDER BY name"
        assert q["sql"].strip() == expected


# ─────────────────────────────────────────────────────────────────────────────
# Schema-qualified table refs. The table half of a column ref may name any
# number of dot-separated identifiers (schema.table, database.schema.table,
# BigQuery's project.dataset.table) — a table outside the connection's default
# schema is otherwise unreachable through the shorthand. Every part must still
# be a bare identifier, so the guard stays a whitelist.
# ─────────────────────────────────────────────────────────────────────────────


class TestSchemaQualifiedColumnRef:
    @pytest.mark.parametrize("top_level", [False, True], ids=["options", "top_level"])
    def test_schema_qualified_table_compiles(self, top_level: bool) -> None:
        """schema.table.column reaches a table outside the default schema."""
        q = _plan(_board_with_column_ref("gis.fact_sales.property_type", top_level))[
            "queries"
        ]["_var_options_region"]
        assert q["sql"].strip() == (
            "SELECT DISTINCT property_type FROM gis.fact_sales ORDER BY property_type"
        )

    def test_three_part_table_compiles(self) -> None:
        """database.schema.table qualification also survives — depth is not capped."""
        q = _plan(_board_with_column_ref("warehouse.gis.fact_sales.property_type"))[
            "queries"
        ]["_var_options_region"]
        assert "FROM warehouse.gis.fact_sales" in q["sql"]

    @pytest.mark.parametrize(
        "col_ref",
        [
            "gis..fact_sales.property_type",
            ".fact_sales.property_type",
            "gis.fact_sales..property_type",
            "gis.fact sales.property_type",
            'gis."fact_sales".property_type',
            "gis;DROP TABLE users--.fact_sales.property_type",
            "gis.fact_sales.property_type; DROP TABLE users--",
            "gis.fact_sales.property_type--",
            "gis.fact_sales.",
        ],
        ids=[
            "empty_middle_part",
            "leading_dot",
            "empty_part_before_column",
            "whitespace_in_table_part",
            "quoted_table_part",
            "injection_in_table",
            "injection_in_column",
            "comment_marker_in_column",
            "trailing_dot_empty_column",
        ],
    )
    def test_malformed_refs_still_rejected(self, col_ref: str) -> None:
        """Allowing dots must not open the guard to anything but bare identifiers."""
        errors = _refusal(_board_with_column_ref(col_ref))
        assert any("identifier" in e.message.lower() for e in errors), (
            f"{col_ref!r} rejected, but not for being a bad identifier: {errors}"
        )

    def test_rejection_names_the_qualified_form(self) -> None:
        """The error teaches the qualified spelling — the whole point of the fix.

        Pinned on one case rather than all nine: "identifier" alone was in the
        old message too, so without this the hint could be reverted silently.
        """
        errors = _refusal(_board_with_column_ref("gis.fact sales.col"))
        assert any("schema-qualified" in e.message for e in errors), errors


# ─────────────────────────────────────────────────────────────────────────────
# Test 2: the plan's reads includes promoted column-option query
# ─────────────────────────────────────────────────────────────────────────────


class TestCollectAllQueryNamesIncludesColumnOption:
    def test_options_column_included_in_all_query_names(self) -> None:
        """Promoted column-option query joins the parallel pre-render phase."""
        assert "_var_options_region" in _plan(_OPTIONS_COLUMN_YAML)["reads"]

    def test_top_level_column_included_in_all_query_names(self) -> None:
        assert "_var_options_region" in _plan(_TOP_LEVEL_COLUMN_YAML)["reads"]


# ─────────────────────────────────────────────────────────────────────────────
# Test 3: Cache test — second render hits the cache, not the adapter again
# ─────────────────────────────────────────────────────────────────────────────

_RENDER_CACHE_YAML = """\
title: Cache Test
source: db
queries:
  sales:
    sql: SELECT 1 AS x, 1 AS y
charts:
  c:
    query: sales
    type: bar
    x: x
    y: y
variables:
  region:
    input: select
    options:
      column: regions.name
rows:
  - c
"""


class TestColumnOptionUsesNamedQueryCache:
    def test_second_render_does_not_re_execute_column_option_query(self) -> None:
        """Column-option query hits the executor cache on second render, not the adapter."""
        registry_backend = ScriptedBackend(
            QueryResult(
                data=[{"name": "East"}], schema=literal_schema([{"name": "East"}])
            )
        )
        registry = scripted_env(registry_backend)
        executor = Run(_RENDER_CACHE_YAML, env=registry)

        # First render: pre-execute all queries (what renderer.py does)
        all_names = executor.ctx.plan["reads"]
        executor.run_misses(executor.lookup(all_names), 8)

        calls_after_first_render = registry_backend.execute.call_count

        # Second render: same pre-execute — the column-option query is cached
        executor.run_misses(executor.lookup(all_names), 8)

        # The adapter must not have been called again for the column option query
        assert registry_backend.execute.call_count == calls_after_first_render


# ─────────────────────────────────────────────────────────────────────────────
# Test 4: a failing column-option query fails loudly, naming the variable
# ─────────────────────────────────────────────────────────────────────────────

_FAILING_OPTIONS_YAML = """\
title: Failing Options Test
source: db
queries:
  sales:
    sql: SELECT 1 AS x, 1 AS y
charts:
  c:
    query: sales
    type: bar
    x: x
    y: y
variables:
  region:
    input: select
    options:
      column: regions.name
rows:
  - c
"""


class TestFailingColumnOptionQuery:
    """An empty dropdown looks like a table with no rows; a missing table must
    not render that way."""

    def test_render_fails_when_column_option_query_fails(self) -> None:
        from dbt_charts.core.render.renderer import render

        def adapter_execute(_source, query):
            if "regions" in query.sql:
                return QueryResult(
                    data=None, error=QueryError("no such table: regions")
                )
            return QueryResult(
                data=[{"x": 1, "y": 2}], schema=literal_schema([{"x": 1, "y": 2}])
            )

        registry_backend = ScriptedBackend(side_effect=adapter_execute)
        registry = scripted_env(registry_backend)
        executor = Run(_FAILING_OPTIONS_YAML, env=registry)

        rendered = render(executor.ctx, executor.ledger, format="svg")

        assert rendered.output is None
        assert rendered.board_error is not None
        assert rendered.board_error.code == ERR_VARIABLE_OPTIONS_FAILED.code
        assert "no such table: regions" in rendered.board_error.message
