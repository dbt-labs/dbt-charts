"""Ratchet: raw raise ValueError/TypeError/KeyError/RuntimeError in execute/ must be
stamped with an ERR-* code (e.g. QueryError.from_code(...)) or explicitly allowlisted.

Unstamped raises surface to users as ERR-INTERNAL, losing the structured code/fields
the diagnostic registry exists to provide. This test doesn't require every raise to
be migrated today — it prevents NEW ones from landing unstamped, and forces the
allowlist to shrink as raises are migrated (see test_allowlist_has_no_stale_entries).

Seeded at the 26 raw raises found in core/execute/ as of the initial ratchet
(complete-the-diagnostic-channel-and-ratchet-core-execute). Walker implementation
lives in tests/core/_raise_ratchet.py, shared with
tests/core/render/test_error_stamping.py — one AST walker, two roots.
"""

from __future__ import annotations

from ..._paths import DBT_CHARTS_PKG_DIR
from .._raise_ratchet import (
    assert_allowlist_has_no_stale_entries,
    assert_no_new_unstamped_raises,
)

_EXECUTE_ROOT = DBT_CHARTS_PKG_DIR / "core" / "execute"

# Keyed by (path relative to execute/, dotted qualname of enclosing function/method,
# or "<module>" for module-level raises). One entry covers every raise in that
# function — lineno-independent, so refactoring the function body doesn't require
# touching this list. Shrinks only.
ALLOWLIST: frozenset[tuple[str, str]] = frozenset(
    {
        # query_result.py — an adapter returning a malformed result is an
        # implementer contract breach; no authored input reaches this raise.
        ("query_result.py", "QueryResult.__init__"),
        # query_plan.py — a QueryPlan version the reader does not know is an
        # implementer contract breach (engine and reader out of step): no board
        # YAML, CLI flag, or variable value can produce it.
        ("query_plan.py", "parse_query_plan"),
        # planned.py — the engine refusing with a code the registry does not
        # hold as an error is the same breach: engine and registry out of step.
        ("planned.py", "plan_board_text"),
        # plan_reader.py — the run-time name of an ad hoc query is chosen by the
        # calling code, never authored; a name the plan already holds is a caller bug.
        ("plan_reader.py", "with_adhoc_query"),
        # plan_reader.py: a derived query's name and base are chosen by the calling
        # code, never authored; a held name or a non-SQL base is a caller bug.
        ("plan_reader.py", "with_derived_query"),
        # env.py — routes with extra_routes is a host's wiring mistake, chosen by
        # the calling code, never authored.
        ("env.py", "build_exec_env"),
        # backends/databricks_connection_manager.py
        (
            "backends/databricks_connection_manager.py",
            "_assert_vendored_methods_unchanged",
        ),
        # backends/dbt_profile.py
        ("backends/dbt_profile.py", "_read_lakecompute_target"),
        ("backends/dbt_profile.py", "_read_profiles_yml"),
        ("backends/dbt_profile.py", "read_target_dict"),
        ("backends/dbt_profile.py", "_read_trino_target"),
        # backends/dbt_adapter_factory.py
        ("backends/dbt_adapter_factory.py", "build_adapter"),
        ("backends/dbt_adapter_factory.py", "import_adapter_module"),
        # cache_backend.py — a naive timestamp from a backend is an implementer
        # contract breach, not an authoring mistake: no board YAML, CLI flag, or
        # variable value can produce it, so there is no author-facing diagnostic
        # to stamp it with. The message names the field and the contract.
        ("cache_backend.py", "_require_aware"),
        # cache_backend.py — an unknown truncated_reason is the same contract breach
        ("cache_backend.py", "CacheHit.__post_init__"),
        # cache_keys.py — hashing a bearer source with no fingerprint key is a caller bug
        ("cache_keys.py", "source_identity"),
        # drivers/_driver_index.py — an implementer contract breach, not an
        # authoring mistake: a pin table that does not hold exactly one version
        # per driver. No board YAML, CLI flag, or variable value can reach it.
        ("drivers/_driver_index.py", "pinned_version"),
        # drivers/trino.py — `_set` narrows a field the source model's
        # constraints already require, so no authored input reaches its raise.
        # The unmapped column type is raised while a statement runs and is
        # classified with the warehouse's own errors by the caller.
        ("drivers/trino.py", "_set"),
        ("drivers/trino.py", "arrow_column_type"),
        # drivers/_trino_client.py — refusals raise inside the client's request;
        # the caller classifies them with the client's errors.
        ("drivers/_trino_client.py", "SourceHostSession.send"),
        ("drivers/_trino_client.py", "_DirectRequest.process"),
        # backends/duckdb_local.py
        ("backends/duckdb_local.py", "DuckDBBackend._connect"),
        # duckdb_config.py
        ("duckdb_config.py", "normalize_duckdb_config"),
        # arrow_ingest.py: TypeError/ValueError are the row-to-Arrow contract;
        # composition wraps them, and the cache's rows are pre-coerced to fit.
        ("arrow_ingest.py", "_kind"),
        ("arrow_ingest.py", "_decimal_shape"),
        ("arrow_ingest.py", "infer_type"),
        ("arrow_ingest.py", "_unscaled"),
        # file_source_materializer.py
        ("file_source_materializer.py", "TableLoad.raise_empty"),
        ("file_source_materializer.py", "_parse_json"),
        ("file_source_materializer.py", "_parse_ndjson"),
        # result.py: an unnamed Arrow column is a driver bug, not authoring.
        ("result.py", "_name"),
        # sql_literals.py
        ("sql_literals.py", "_to_sql_literal"),
        ("sql_literals.py", "inline_percent_params"),
        ("sql_literals.py", "inline_qmark_params"),
        # The NUL guard is a backstop behind the render-time JinjaError on
        # string filters — the common author-reachable spellings already fail
        # there with a variable-naming message; a survivor here is a transform
        # the render guard missed, and the message says what to do.
        ("sql_literals.py", "inline_params_for_dialect"),
    }
)


def test_no_new_unstamped_raises_in_execute() -> None:
    """Every raw raise ValueError/TypeError/KeyError/RuntimeError in execute/ must be
    either migrated to a coded error or explicitly allowlisted."""
    assert_no_new_unstamped_raises(_EXECUTE_ROOT, ALLOWLIST, "execute")


def test_allowlist_has_no_stale_entries() -> None:
    """Allowlist entries must correspond to a real raise — forces cleanup on migration."""
    assert_allowlist_has_no_stale_entries(_EXECUTE_ROOT, ALLOWLIST)
