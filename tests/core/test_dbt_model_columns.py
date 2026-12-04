"""Tests for core/dbt_model_columns.py — static model output columns from the manifest."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.dbt_manifest import LoadedManifest, load_manifest
from dbt_charts.core.dbt_model_columns import (
    check_model_columns,
    resolve_model_output_columns,
)
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.engine.host_facts import HostQuery


def _project_with_manifest(
    tmp_path: Path, nodes: dict, adapter_type: str = "postgres"
) -> FilesystemProject:
    (tmp_path / "dbt_charts.yml").write_text("name: p\n")
    (tmp_path / "target").mkdir()
    (tmp_path / "target" / "manifest.json").write_text(
        json.dumps({"metadata": {"adapter_type": adapter_type}, "nodes": nodes})
    )
    return FilesystemProject(tmp_path)


def _model(name: str, sql: str, resource_type: str = "model") -> dict:
    return {
        "resource_type": resource_type,
        "name": name,
        "schema": "main",
        "raw_code": sql,
    }


class TestResolveModelOutputColumns:
    def test_explicit_projections_resolve(self, tmp_path):
        project = _project_with_manifest(
            tmp_path,
            {
                "model.p.orders": _model(
                    "orders", "SELECT id AS user_id, amount FROM raw"
                )
            },
        )
        loaded = load_manifest(project)
        assert loaded is not None
        resolved = resolve_model_output_columns(loaded)
        assert resolved["orders"].columns == {"user_id", "amount"}
        assert resolved["orders"].unresolved is None

    def test_jinja_in_the_model_body_still_resolves_projections(self, tmp_path):
        sql = "SELECT customer_id FROM {{ ref('stg_orders') }} WHERE d > '{{ var(\"day\") }}'"
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].columns == {"customer_id"}

    def test_select_star_is_unresolved_never_guessed(self, tmp_path):
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", "SELECT * FROM raw")}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_trailing_select_star_from_final_cte_resolves(self, tmp_path):
        """The dbt style guide's `select * from final` idiom: the CTE's own
        projection is known, so the trailing star must resolve through it
        instead of declaring the model unresolved (dbt-labs/dbt-charts#40)."""
        sql = (
            "WITH final AS (\n"
            "    SELECT customer_id, sales_channel FROM raw\n"
            ")\n"
            "SELECT * FROM final"
        )
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].columns == {"customer_id", "sales_channel"}
        assert resolved["orders"].unresolved is None

    def test_trailing_select_star_resolves_through_chained_ctes(self, tmp_path):
        sql = (
            "WITH base AS (\n"
            "    SELECT customer_id, sales_channel FROM raw\n"
            "),\n"
            "final AS (\n"
            "    SELECT * FROM base\n"
            ")\n"
            "SELECT * FROM final"
        )
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].columns == {"customer_id", "sales_channel"}
        assert resolved["orders"].unresolved is None

    def test_select_star_from_non_cte_table_stays_unresolved(self, tmp_path):
        """Only a same-statement CTE is resolved — a bare table (or another
        dbt model reached via ref()) is not something this static read can
        know the columns of."""
        sql = "WITH final AS (SELECT id FROM raw) SELECT * FROM raw"
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_select_star_alongside_other_projections_stays_unresolved(self, tmp_path):
        sql = (
            "WITH final AS (SELECT id, amount FROM raw)\n"
            "SELECT *, amount * 2 AS doubled FROM final"
        )
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_qualified_star_from_matching_alias_resolves(self, tmp_path):
        sql = "WITH final AS (SELECT id, amount FROM raw) SELECT f.* FROM final f"
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].columns == {"id", "amount"}
        assert resolved["orders"].unresolved is None

    def test_qualified_star_with_mismatched_qualifier_stays_unresolved(self, tmp_path):
        sql = "WITH final AS (SELECT id, amount FROM raw) SELECT wrong.* FROM final f"
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_star_with_explicit_cte_column_list_stays_unresolved(self, tmp_path):
        """`WITH final (x, y) AS (...)` renames the CTE's own output — this
        static read does not replay that mapping."""
        sql = (
            "WITH final (customer_key, channel) AS "
            "(SELECT customer_id, sales_channel FROM raw)\n"
            "SELECT * FROM final"
        )
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_star_from_table_alias_with_column_list_stays_unresolved(self, tmp_path):
        """`FROM final AS f(x, y)` renames the FROM source's output the same
        way — also not replayed."""
        sql = (
            "WITH final AS (SELECT customer_id, sales_channel FROM raw)\n"
            "SELECT * FROM final AS f(customer_key, channel)"
        )
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_star_from_schema_qualified_name_stays_unresolved(self, tmp_path):
        """A dotted name is a real table, never a same-statement CTE
        reference — a CTE alias is always bare."""
        sql = "WITH final AS (SELECT id FROM raw)\nSELECT * FROM analytics.final"
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_star_from_pivoted_cte_stays_unresolved(self, tmp_path):
        sql = (
            "WITH final AS (SELECT id, month, amount FROM raw)\n"
            "SELECT * FROM final PIVOT (SUM(amount) FOR month IN ('jan', 'feb')) AS p"
        )
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_star_with_lateral_view_stays_unresolved(self, tmp_path):
        sql = (
            "WITH final AS (SELECT id, tags FROM raw)\n"
            "SELECT * FROM final LATERAL VIEW explode(tags) t2 AS tag"
        )
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}, adapter_type="spark"
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    @pytest.mark.parametrize(
        "star_clause",
        ["* EXCEPT (amount)", "* REPLACE (amount * 2 AS amount)"],
    )
    def test_star_with_bigquery_modifier_stays_unresolved(self, tmp_path, star_clause):
        sql = (
            "WITH final AS (SELECT id, amount FROM raw)\n"
            f"SELECT {star_clause} FROM final"
        )
        project = _project_with_manifest(
            tmp_path,
            {"model.p.orders": _model("orders", sql)},
            adapter_type="bigquery",
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    @pytest.mark.parametrize(
        "star_clause",
        ["* RENAME (amount AS total)", "* EXCLUDE (amount)"],
    )
    def test_star_with_snowflake_modifier_stays_unresolved(self, tmp_path, star_clause):
        sql = (
            "WITH final AS (SELECT id, amount FROM raw)\n"
            f"SELECT {star_clause} FROM final"
        )
        project = _project_with_manifest(
            tmp_path,
            {"model.p.orders": _model("orders", sql)},
            adapter_type="snowflake",
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_star_through_cte_named_after_its_own_ref_does_not_recurse_forever(
        self, tmp_path
    ):
        """A staging model whose CTE happens to share the ref()'d model's
        name (a common dbt import-CTE pattern) skeletonizes to a CTE that
        reads a source of its own name — this must never recurse until
        RecursionError, whether it's caught by the via-dbt ambiguity check or
        the cycle guard beneath it (both fire here since the ref()'d name and
        the CTE's own alias coincide)."""
        sql = "WITH stg AS (SELECT * FROM {{ ref('stg') }}) SELECT * FROM stg"
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_literal_self_referencing_cte_stays_unresolved(self, tmp_path):
        """A CTE reading from a bare name identical to its own alias, with no
        dbt ref()/source() call anywhere — the via-dbt ambiguity check can't
        fire here, so this pins the ``seen``-based cycle guard on its own."""
        sql = "WITH stg AS (SELECT * FROM stg) SELECT * FROM stg"
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_star_from_name_ambiguous_with_a_dbt_ref_stays_unresolved(self, tmp_path):
        """A staging CTE's alias coincidentally matches the bare name a
        ref()/source() substitution produces elsewhere in the same
        statement. Substitution erases which occurrence is which, so
        resolving `final`'s star through the same-named CTE would silently
        claim the wrong model's columns (the CTE's `{id}` instead of the
        ref()'d model's real, unknown output) rather than staying unresolved.
        """
        sql = (
            "WITH stg_orders AS (SELECT id FROM {{ ref('stg_orders') }}),\n"
            "final AS (SELECT * FROM {{ ref('stg_orders') }} WHERE id > 0)\n"
            "SELECT * FROM final"
        )
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_nested_with_inside_cte_stays_unresolved(self, tmp_path):
        """A CTE with its own inner WITH clause could locally shadow an
        outer CTE's name — not something this static read attempts to
        replay, so it stays unresolved rather than risk resolving through
        the wrong scope."""
        sql = (
            "WITH final AS (\n"
            "    WITH inner_cte AS (SELECT id, amount FROM raw)\n"
            "    SELECT * FROM inner_cte\n"
            ")\n"
            "SELECT * FROM final"
        )
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_nested_with_shadowing_an_outer_cte_name_stays_unresolved(self, tmp_path):
        """The real hazard the nested-WITH guard exists for: `final`'s own
        body locally reuses the name `x`, which the top-level `WITH` clause
        also defines. Without the guard, resolving `final`'s trailing star
        would fall through to the *outer* `x` (columns `{id}`) instead of the
        locally-shadowing inner one (`{amount}`) — a wrong but "complete"
        claim, not a warning. This must stay unresolved instead."""
        sql = (
            "WITH x AS (SELECT id FROM raw),\n"
            "final AS (\n"
            "    WITH x AS (SELECT amount FROM raw)\n"
            "    SELECT * FROM x\n"
            ")\n"
            "SELECT * FROM final"
        )
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_nested_with_on_a_set_operation_cte_body_stays_unresolved(self, tmp_path):
        """sqlglot attaches a CTE's nested WITH to the set-operation node when
        its body is a UNION, not to either arm's own SELECT — the guard must
        catch it there too, not just on a plain-SELECT CTE body."""
        sql = (
            "WITH x AS (SELECT id FROM raw),\n"
            "final AS (\n"
            "    WITH x AS (SELECT amount FROM raw)\n"
            "    SELECT * FROM x\n"
            "    UNION ALL\n"
            "    SELECT * FROM x\n"
            ")\n"
            "SELECT * FROM final"
        )
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_star_with_match_recognize_stays_unresolved(self, tmp_path):
        """MATCH_RECOGNIZE's MEASURES clause introduces columns that exist
        nowhere in the FROM source's own projection list."""
        sql = (
            "WITH final AS (SELECT id, amount FROM raw)\n"
            "SELECT * FROM final MATCH_RECOGNIZE (\n"
            "    PARTITION BY id ORDER BY amount\n"
            "    MEASURES COUNT(*) AS mn\n"
            "    PATTERN (a b)\n"
            "    DEFINE a AS amount > 0\n"
            ")"
        )
        project = _project_with_manifest(
            tmp_path,
            {"model.p.orders": _model("orders", sql)},
            adapter_type="snowflake",
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_macro_in_projection_position_is_unresolved(self, tmp_path):
        project = _project_with_manifest(
            tmp_path,
            {
                "model.p.orders": _model(
                    "orders", "SELECT {{ dbt_utils.star(ref('x')) }} FROM raw"
                )
            },
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_seeds_are_always_unresolved_even_when_partially_documented(self, tmp_path):
        """Manifest seed `columns` hold only what someone documented, not the
        CSV header — a complete claim built on it hard-fails boards reading
        the undocumented columns."""
        node = _model("customers", "", resource_type="seed")
        node["columns"] = {"code": {}, "name": {}}
        project = _project_with_manifest(tmp_path, {"seed.p.customers": node})
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["customers"].unresolved is not None

    def test_config_header_does_not_defeat_resolution(self, tmp_path):
        """`{{ config(materialized='table') }}` heads most real models; its
        skeleton placeholder must not turn every one of them unresolved."""
        sql = "{{ config(materialized='table') }}\nSELECT product_id, amount FROM raw"
        project = _project_with_manifest(
            tmp_path, {"model.p.sales": _model("sales", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["sales"].columns == {"product_id", "amount"}
        assert resolved["sales"].unresolved is None

    def test_disagreeing_jinja_branches_are_unresolved(self, tmp_path):
        sql = (
            "{% if var('x') %} SELECT order_id, customer_id FROM raw "
            "{% else %} SELECT order_id, customer_hash FROM raw {% endif %}"
        )
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None
        assert "branches" in resolved["orders"].unresolved

    def test_agreeing_jinja_branches_resolve(self, tmp_path):
        sql = (
            "{% if var('x') %} SELECT order_id FROM raw_a "
            "{% else %} SELECT order_id FROM raw_b {% endif %}"
        )
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].columns == {"order_id"}

    def test_templated_projection_suffix_is_unresolved(self, tmp_path):
        sql = "SELECT id, amount_{{ var('currency') }} FROM raw"
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_snapshots_are_unresolved_because_dbt_injects_meta_columns(self, tmp_path):
        project = _project_with_manifest(
            tmp_path,
            {
                "snapshot.p.s1": _model(
                    "s1", "SELECT id FROM raw", resource_type="snapshot"
                )
            },
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["s1"].unresolved is not None


class TestMemoAndManifestIdentity:
    def test_memo_hits_on_relpath_and_version_not_object_identity(self, tmp_path):
        """Two loads of the same manifest version must share one derivation;
        an id()-keyed memo misses (and can collide after GC reuses the id)."""
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", "SELECT id FROM raw")}
        )
        raw = json.loads((tmp_path / "target" / "manifest.json").read_text())
        a = LoadedManifest(
            raw=raw,
            relpath="target/manifest.json",
            version=project.file_version("target/manifest.json"),
        )
        b = LoadedManifest(
            raw=json.loads(json.dumps(raw)),
            relpath="target/manifest.json",
            version=a.version,
        )
        assert resolve_model_output_columns(a) is resolve_model_output_columns(b)

    def test_a_new_manifest_version_is_rederived(self, tmp_path):
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", "SELECT id FROM raw")}
        )
        assert resolve_model_output_columns(load_manifest(project))[
            "orders"
        ].columns == {"id"}
        manifest_path = tmp_path / "target" / "manifest.json"
        manifest_path.write_text(
            json.dumps(
                {
                    "metadata": {"adapter_type": "postgres"},
                    "nodes": {
                        "model.p.orders": _model("orders", "SELECT id2 FROM raw")
                    },
                }
            )
        )
        assert resolve_model_output_columns(load_manifest(project))[
            "orders"
        ].columns == {"id2"}


class TestDuplicateModelNames:
    def test_two_nodes_sharing_a_lowercased_name_are_unresolved(self, tmp_path):
        """Cross-package name collisions must not silently last-win — either
        node's columns would be a guess about which relation the ref meant."""
        project = _project_with_manifest(
            tmp_path,
            {
                "model.p.orders": _model("orders", "SELECT id FROM raw"),
                "model.other.Orders": _model("Orders", "SELECT amount FROM raw2"),
            },
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None
        assert "share" in resolved["orders"].unresolved


class TestJinjaHeaderStripping:
    def test_config_header_with_nested_jinja_is_stripped(self, tmp_path):
        sql = (
            '{{ config(materialized="table", post_hook="{{ grant_select(this) }}") }}\n'
            "SELECT id, amount FROM raw"
        )
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].columns == {"id", "amount"}

    def test_leading_jinja_comment_and_sql_comment_are_stripped(self, tmp_path):
        sql = (
            "{# owner: data-eng #}\n"
            "-- staging model\n"
            "{{ config(materialized='view') }}\n"
            "SELECT id FROM raw"
        )
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].columns == {"id"}


class TestCompiledCodePreference:
    def test_compiled_code_is_preferred_over_raw_code(self, tmp_path):
        """A compiled manifest carries jinja-rendered SQL — a model unresolved
        under raw_code must resolve from compiled_code."""
        node = _model("orders", "SELECT {{ dbt_utils.star(ref('x')) }} FROM raw")
        node["compiled_code"] = "SELECT id, amount FROM analytics.raw"
        project = _project_with_manifest(tmp_path, {"model.p.orders": node})
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].columns == {"id", "amount"}
        assert resolved["orders"].unresolved is None


class TestRealWorldHeaders:
    def test_config_header_with_dict_literal_is_stripped(self, tmp_path):
        """meta={...} / grants={...} put lone braces inside the call — the
        header strip must cross them."""
        sql = (
            "{{ config(materialized='table', meta={'owner': 'data-eng'}) }}\n"
            "SELECT id, amount FROM raw"
        )
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].columns == {"id", "amount"}
        assert resolved["orders"].unresolved is None

    def test_leading_set_statement_is_stripped(self, tmp_path):
        sql = "{% set label = 'net' %}\nSELECT id FROM raw"
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].columns == {"id"}
        assert resolved["orders"].unresolved is None


class TestUnionModels:
    def test_union_takes_columns_from_the_first_arm(self, tmp_path):
        sql = "SELECT id, amount FROM a UNION ALL SELECT id, amount FROM b"
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].columns == {"id", "amount"}


class TestForeignAdapterTypes:
    @pytest.mark.parametrize("adapter_type", ["sqlserver", "vertica"])
    def test_foreign_adapter_types_never_crash_the_derivation(
        self, tmp_path, adapter_type
    ):
        """adapter_type is written by the user's dbt project. `sqlserver` pins
        the alias map (→ tsql); `vertica` has neither a sqlglot module nor an
        alias entry and pins the fail-closed guard to the generic-parse path —
        without it, sqlglot's dialect lookup raises an uncaught ValueError."""
        (tmp_path / "dbt_charts.yml").write_text("name: p\n")
        (tmp_path / "target").mkdir()
        (tmp_path / "target" / "manifest.json").write_text(
            json.dumps(
                {
                    "metadata": {"adapter_type": adapter_type},
                    "nodes": {
                        "model.p.orders": _model("orders", "SELECT id, amount FROM raw")
                    },
                }
            )
        )
        project = FilesystemProject(tmp_path)
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].columns == {"id", "amount"}


class TestProjectionShapesBelowTheTopLevel:
    def test_unaliased_count_star_is_unresolved_never_a_fabricated_column(
        self, tmp_path
    ):
        """count(*) has no authored output name — alias_or_name renders it as
        the literal '*', which must not enter a complete claim."""
        project = _project_with_manifest(
            tmp_path,
            {
                "model.p.orders": _model(
                    "orders", "SELECT customer_id, count(*) FROM raw GROUP BY 1"
                )
            },
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_columns_function_projection_is_unresolved(self, tmp_path):
        project = _project_with_manifest(
            tmp_path,
            {
                "model.p.wide": _model(
                    "wide",
                    "SELECT columns('^amount_') FROM raw",
                )
            },
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["wide"].unresolved is not None


class TestProjectionNameProvenance:
    def test_unaliased_subscript_projection_is_unresolved(self, tmp_path):
        """payload['event_type'] has no authored output name — sqlglot's
        output_name renders the subscript literal, a name no engine emits."""
        project = _project_with_manifest(
            tmp_path,
            {
                "model.p.events": _model(
                    "events", "SELECT user_id, payload['event_type'] FROM raw"
                )
            },
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["events"].unresolved is not None

    def test_unaliased_json_extract_projection_is_unresolved(self, tmp_path):
        project = _project_with_manifest(
            tmp_path,
            {"model.p.events": _model("events", "SELECT j -> 'id' FROM raw")},
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["events"].unresolved is not None

    def test_unaliased_literal_projection_is_unresolved(self, tmp_path):
        project = _project_with_manifest(
            tmp_path,
            {"model.p.orders": _model("orders", "SELECT 'US', id FROM raw")},
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_unaliased_cast_is_unresolved_because_its_name_is_dialect_lore(
        self, tmp_path
    ):
        """Postgres names CAST(amount AS INT) after the inner column; BigQuery
        says f0_, DuckDB the expression text — a guess, not an authored name."""
        project = _project_with_manifest(
            tmp_path,
            {
                "model.p.orders": _model(
                    "orders", "SELECT id, CAST(amount AS INT) FROM raw"
                )
            },
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].unresolved is not None

    def test_aliased_and_parenthesized_projections_resolve(self, tmp_path):
        project = _project_with_manifest(
            tmp_path,
            {
                "model.p.orders": _model(
                    "orders", "SELECT 'US' AS country, (amount) FROM raw"
                )
            },
        )
        resolved = resolve_model_output_columns(load_manifest(project))
        assert resolved["orders"].columns == {"country", "amount"}
        assert resolved["orders"].unresolved is None


def _host_query(
    sql: str, setup_sql: str | None = None, source: str | None = None
) -> HostQuery:
    return {
        "authored": True,
        "type": "sql",
        "source": source,
        "sql": sql,
        "setup_sql": setup_sql,
        "dialect": None,
    }


def _check(project: FilesystemProject, **queries: HostQuery) -> list[Diagnostic]:
    return check_model_columns(queries, project)


class TestCheckModelColumns:
    def test_column_renamed_in_the_model_but_not_yet_built_fails(
        self, tmp_path: Path
    ) -> None:
        """The model file now says user_id while the warehouse still has
        customer_id: a board reading customer_id fails at validate time."""
        project = _project_with_manifest(
            tmp_path,
            {
                "model.p.orders": _model(
                    "orders", "SELECT id AS user_id, amount FROM raw"
                )
            },
        )
        (error,) = _check(
            project, q=_host_query("SELECT customer_id FROM {{ ref('orders') }}")
        )
        assert error.code == "ERR-DBT-MODEL-COLUMN-MISSING"
        assert "customer_id" in error.message and "orders" in error.message
        assert "user_id" in (error.hint or "")
        assert error.query == "q"

    def test_missing_column_error_suggests_the_close_name(self, tmp_path: Path) -> None:
        project = _project_with_manifest(
            tmp_path,
            {"model.p.orders": _model("orders", "SELECT id, amount_usd FROM raw")},
        )
        (error,) = _check(
            project, q=_host_query("SELECT amount FROM {{ ref('orders') }}")
        )
        assert "amount_usd" in (error.hint or "")

    def test_typo_caught_through_trailing_select_star_final_cte(
        self, tmp_path: Path
    ) -> None:
        sql = "WITH final AS (SELECT customer_id, sales_channel FROM raw) SELECT * FROM final"
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", sql)}
        )
        found = _check(
            project, q=_host_query("SELECT sales_chanel FROM {{ ref('orders') }}")
        )
        assert [d.code for d in found] == ["ERR-DBT-MODEL-COLUMN-MISSING"]

    def test_matching_column_and_case_differences_pass_clean(
        self, tmp_path: Path
    ) -> None:
        project = _project_with_manifest(
            tmp_path,
            {"model.p.orders": _model("orders", "SELECT CUSTOMER_ID, amount FROM raw")},
        )
        assert (
            _check(
                project,
                q=_host_query("SELECT customer_id, amount FROM {{ ref('orders') }}"),
            )
            == []
        )

    def test_unresolved_model_warns_for_every_affected_query_never_errors(
        self, tmp_path: Path
    ) -> None:
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", "SELECT * FROM raw")}
        )
        found = _check(
            project,
            a=_host_query("SELECT x FROM {{ ref('orders') }}"),
            b=_host_query("SELECT y FROM {{ ref('orders') }}"),
        )
        assert {(d.code, d.query) for d in found} == {
            ("WARN-DBT-MODEL-COLUMNS-UNRESOLVED", "a"),
            ("WARN-DBT-MODEL-COLUMNS-UNRESOLVED", "b"),
        }

    def test_only_ref_provenance_is_a_claim(self, tmp_path: Path) -> None:
        """A bare `FROM orders` may be a same-named relation elsewhere, and a board
        with no manifest has nothing to claim."""
        project = _project_with_manifest(
            tmp_path,
            {"model.p.orders": _model("orders", "SELECT id AS user_id FROM raw")},
        )
        assert _check(project, q=_host_query("SELECT customer_id FROM orders")) == []
        bare = tmp_path / "bare"
        bare.mkdir()
        (bare / "dbt_charts.yml").write_text("name: p\n")
        assert (
            _check(FilesystemProject(bare), q=_host_query("SELECT a FROM orders")) == []
        )

    @pytest.mark.parametrize(
        "where",
        [
            "WHERE status = {{ status }}",
            "WHERE {{ filter('status', status) }}",
            "WHERE {{ filter_date_range('placed_on', period) }}",
        ],
    )
    def test_a_bound_variable_or_filter_helper_keeps_the_column_check_on(
        self, tmp_path: Path, where: str
    ) -> None:
        project = _project_with_manifest(
            tmp_path,
            {
                "model.p.orders": _model(
                    "orders", "SELECT order_id, status, placed_on, amount FROM raw"
                )
            },
        )
        (error,) = _check(
            project,
            q=_host_query(
                f"SELECT order_id, amont FROM {{{{ ref('orders') }}}} {where}"
            ),
        )
        assert error.code == "ERR-DBT-MODEL-COLUMN-MISSING" and "amont" in error.message

    def test_setup_sql_ref_provenance_is_checked(self, tmp_path: Path) -> None:
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", "SELECT id FROM raw")}
        )
        found = _check(
            project,
            q=_host_query(
                "SELECT wrong_col FROM v",
                setup_sql="CREATE TEMP VIEW v AS SELECT wrong_col FROM {{ ref('orders') }}",
            ),
        )
        assert [d.code for d in found] == ["ERR-DBT-MODEL-COLUMN-MISSING"]

    def test_snowflake_casing_does_not_dodge_the_model_lookup(
        self, tmp_path: Path
    ) -> None:
        _project_with_manifest(
            tmp_path,
            {"model.p.orders": _model("orders", "SELECT id AS user_id FROM raw")},
            adapter_type="snowflake",
        )
        (tmp_path / "dbt_charts.yml").write_text(
            "name: p\nsources:\n  s:\n    type: snowflake\n    account: a\n"
            "    user: u\n    password: \"{{ env_var('P') }}\"\n    database: d\n"
        )
        found = _check(
            FilesystemProject(tmp_path),
            q=_host_query("SELECT customer_id FROM {{ ref('orders') }}", source="s"),
        )
        assert [d.code for d in found] == ["ERR-DBT-MODEL-COLUMN-MISSING"]

    def test_an_indeterminate_dbt_query_warns_and_plain_sql_is_out_of_charter(
        self, tmp_path: Path
    ) -> None:
        project = _project_with_manifest(
            tmp_path, {"model.p.orders": _model("orders", "SELECT id FROM raw")}
        )
        (warning,) = _check(project, q=_host_query("SELECT * FROM {{ ref('orders') }}"))
        assert warning.code == "WARN-DBT-QUERY-COLUMNS-INDETERMINATE"
        assert warning.query == "q" and "*" in warning.message
        assert (
            _check(project, q=_host_query("SELECT * FROM warehouse_native_view")) == []
        )

    def test_columns_derive_from_the_sources_target_path_manifest(
        self, tmp_path: Path
    ) -> None:
        """The default manifest's `orders` lacks customer_id; the prod one has it:
        a source authored with target_path is judged against prod, not drift."""
        _project_with_manifest(
            tmp_path,
            {"model.p.orders": _model("orders", "SELECT id AS user_id FROM r")},
        )
        (tmp_path / "dbt_charts.yml").write_text(
            "name: p\nsources:\n  s:\n    type: dbt_profile\n    profile: p\n"
            "    target_path: target/prod\n"
        )
        (tmp_path / "target" / "prod").mkdir()
        (tmp_path / "target" / "prod" / "manifest.json").write_text(
            json.dumps(
                {
                    "metadata": {"adapter_type": "postgres"},
                    "nodes": {
                        "model.p.orders": _model(
                            "orders", "SELECT id AS customer_id FROM r"
                        )
                    },
                }
            )
        )
        query = _host_query("SELECT customer_id FROM {{ ref('orders') }}", source="s")
        assert _check(FilesystemProject(tmp_path), q=query) == []
        (tmp_path / "dbt_charts.yml").write_text(
            "name: p\nsources:\n  s:\n    type: dbt_profile\n    profile: p\n"
        )
        drifted = _check(FilesystemProject(tmp_path), q=query)
        assert [d.code for d in drifted] == ["ERR-DBT-MODEL-COLUMN-MISSING"]

    def test_an_unusable_default_target_path_is_a_fault_only_for_a_ref_that_reads_it(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        """dbt accepts an absolute DBT_TARGET_PATH: a board that never calls ref(),
        or whose every ref query authors a target_path, has no such manifest to read."""
        monkeypatch.setenv("DBT_TARGET_PATH", "/ci/target")
        (tmp_path / "dbt_charts.yml").write_text("name: p\n")
        project = FilesystemProject(tmp_path)
        assert _check(project, q=_host_query("SELECT 1 AS x")) == []
        found = _check(project, q=_host_query("SELECT 1 AS x FROM {{ ref('orders') }}"))
        assert [d.code for d in found] == ["ERR-DBT-TARGET-PATH-INVALID"]
        _project_with_manifest(tmp_path, {})
        (tmp_path / "dbt_charts.yml").write_text(
            "name: p\nsources:\n  s:\n    type: dbt_profile\n    profile: p\n    target_path: target\n"
        )
        assert (
            _check(
                FilesystemProject(tmp_path),
                q=_host_query("SELECT 1 AS x FROM {{ ref('orders') }}", source="s"),
            )
            == []
        )

    def test_a_corrupt_manifest_is_reported_once_even_without_a_ref(
        self, tmp_path: Path
    ) -> None:
        (tmp_path / "dbt_charts.yml").write_text("name: p\n")
        (tmp_path / "target").mkdir()
        (tmp_path / "target" / "manifest.json").write_text("{not json")
        project = FilesystemProject(tmp_path)
        found = _check(project, q=_host_query("SELECT a FROM plain_table"))
        assert [d.code for d in found] == ["ERR-DBT-MANIFEST-UNREADABLE"]
