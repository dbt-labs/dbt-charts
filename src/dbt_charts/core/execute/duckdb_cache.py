"""DuckDB caching layer for persistent query result storage.

Stage: EXECUTE (Cache)
Purpose: Persist query results in DuckDB for fast board loads
and cross-database queries.

Cache Key: (source_hash, query_hash, variables_hash)
  - source_hash  — stable hash of the data source identity
  - query_hash   — SHA-256 of the SQL/query definition
  - variables_hash — SHA-256 of the variable values that affect the result

board_slug and query_name are METADATA only, not key components. This lets two
boards with identical SQL against the same source share one cache entry
(cross-board deduplication).

Dependencies:
    - duckdb (optional at module load; required at TrivialDuckDBCache() construction)

See also:
    - dbt_charts/core/execute/cache_backend.py — QueryResultCache Protocol
    - dbt_charts/core/execute/trivial_local_cache.py — TrivialDuckDBCache (replace-on-write)
"""

from __future__ import annotations

import hashlib
import json
from collections.abc import Collection
from typing import Any

from dbt_charts.core.execute.cache_keys import FingerprintKey, source_identity
from dbt_charts.core.execute.plan_sources import RawSource
from dbt_charts.core.query.normalized import AnyQuery, is_sql_query
from dbt_charts.core.sources.models import SourceConfig
from dbt_charts.core.template.variables import VariableValues
from dbt_charts.core.text.time_zones import UTC, TimeZoneName

# ─────────────────────────────────────────────────────────────────────────────
# Hash helpers (public — imported by executor.py)
# ─────────────────────────────────────────────────────────────────────────────


def compute_query_hash(sql: str) -> str:
    """Compute hash of query SQL."""
    return hashlib.sha256(sql.encode()).hexdigest()[:16]


def compute_variables_hash(variables: dict[str, Any]) -> str:
    """Compute hash of variable values (only the relevant ones for a query)."""
    if not variables:
        return "0" * 16
    serialized = json.dumps(sorted(variables.items()), default=str)
    return hashlib.sha256(serialized.encode()).hexdigest()[:16]


def compute_source_hash(
    source: str | dict[str, Any] | SourceConfig | None,
    board_sources: dict[str, dict[str, Any]] | None = None,
    fingerprint_key: FingerprintKey | None = None,
) -> str:
    """Compute a stable hash for a data source identity.

    The hash covers only the identity fields in
    `cache_keys.SOURCE_IDENTITY_FIELDS`, plus an HMAC fingerprint of any bearer
    credential, so different users of one source name never share an entry and a
    password rotation does not move the key.

    Args:
        source: Source identifier. May be:
          - a connection string / name (str) like "warehouse_prod"
          - a source config dict with arbitrary keys (inline YAML)
          - None → treated as the default/in-process source
        board_sources: Optional resolved-source map (`board.sources`) used
          to expand a string name into its identity-bearing config dict.
          When omitted or the name is absent, falls back to hashing the
          name string as-is.

    Returns:
        16-char hex string that is stable across calls for the same input.
    """
    if isinstance(source, str) and board_sources and source in board_sources:
        source = board_sources[source]

    identity = source_identity(source, fingerprint_key)

    if identity is None:
        # No explicit source — default adapter (in-memory DuckDB, CSV, etc.)
        canonical = "__default__"
    elif isinstance(identity, str):
        canonical = identity.strip()
    else:
        # Dict source config: sort keys for stability
        canonical = json.dumps(sorted(identity.items()), default=str, sort_keys=True)
    return hashlib.sha256(canonical.encode()).hexdigest()[:16]


def compute_relevant_variables(
    query: AnyQuery, variables: VariableValues | None
) -> VariableValues:
    """Filter variables to the subset a query's cache key actually depends on.

    The single filter both `compute_cache_key` hashes and callers that need the
    filtered dict itself (e.g. cache-row audit metadata) reuse.
    """
    return relevant_to(query.variable_dependencies, variables)


def relevant_to(
    dependencies: Collection[str], variables: VariableValues | None
) -> VariableValues:
    """*variables* restricted to the names in *dependencies*."""
    if variables and dependencies:
        return {k: v for k, v in variables.items() if k in dependencies}
    return {}


def compute_cache_key(
    query: AnyQuery,
    variables: dict[str, Any] | None = None,
    board_sources: dict[str, dict[str, Any]] | None = None,
    source_version: str = "",
    *,
    time_zone: TimeZoneName,
    fingerprint_key: FingerprintKey | None = None,
) -> tuple[str, str, str]:
    """The content-addressed cache key ``(source_hash, query_hash, variables_hash)``.

    Single source of truth for query cache identity — every cache read and
    write derives its key here. Keyed by content, never by name:

    - SQL queries hash ``sql`` (plus ``setup_sql``) and the source's identity;
    - other queries hash ``source_description`` against the default source.

    Variables are filtered to the query's declared dependencies before hashing, so
    a change to an unrelated variable does not bust the entry.

    Args:
        query: The normalized query whose cache identity to compute.
        variables: Full variable values; filtered to ``query.variable_dependencies``.
        board_sources: Project source map (``board.sources``) used to expand a named
            source into its identity-bearing config. ``None`` for sources without a
            board context (e.g. registered-view queries).
        source_version: A content-version token folded into the source identity.
            For file sources (CSV/JSON/Parquet) the caller passes the combined
            ``Project.file_version`` of the source's files — without it the source
            hash covers only the config (paths), and an edited data file would
            serve stale rows. Empty string (the default) for non-file sources whose
            identity is fully captured by the config.
        time_zone: The session zone a SQL query runs in: the same SQL buckets
            differently per zone. A query no board owns passes UTC.
        fingerprint_key: The cache's ``fingerprint_key``, read only when the
            source's bearer credential must be fingerprinted into the key.
    """
    relevant = compute_relevant_variables(query, variables)
    if is_sql_query(query):
        return keyed(
            query.sql,
            query.setup_sql,
            query.dialect,
            query.incremental,
            query.source,
            relevant,
            board_sources,
            source_version,
            time_zone,
            fingerprint_key,
        )
    return keyed_other(query.source_description, relevant)


def keyed(
    sql: str,
    setup_sql: str | None,
    dialect: str | None,
    incremental: str | bool | None,
    source: str | None,
    relevant_variables: VariableValues,
    board_sources: dict[str, RawSource] | None,
    source_version: str,
    time_zone: TimeZoneName,
    fingerprint_key: FingerprintKey | None = None,
) -> tuple[str, str, str]:
    """The key of a SQL query's fields: ``compute_cache_key``'s content rules."""
    content = sql
    if setup_sql:
        content += "\n" + setup_sql
    # Fold only when incremental is active (a watermark column name) so a
    # non-incremental query — the common case — hashes exactly as it did
    # before this feature existed. Folding unconditionally would bust
    # every existing cache entry on upgrade. Inactive contributes nothing
    # to the content, so a column literally named "None" can't collide
    # with the inactive state either.
    if isinstance(incremental, str):
        content += f"\n__incremental:{incremental}"
    # Folded only when set so existing entries keep their keys.
    if dialect is not None:
        content += f"\n__dialect:{dialect}"
    # Folded only off UTC so existing entries keep their keys.
    if time_zone != UTC:
        content += f"\n__time_zone:{time_zone}"
    source_hash = compute_source_hash(
        source, board_sources=board_sources, fingerprint_key=fingerprint_key
    )
    if source_version:
        source_hash = compute_query_hash(f"{source_hash}:{source_version}")
    return (
        source_hash,
        compute_query_hash(content),
        compute_variables_hash(relevant_variables),
    )


def keyed_other(
    description: str, relevant_variables: VariableValues
) -> tuple[str, str, str]:
    """The key of a query that is not SQL: its description, against the default source."""
    return (
        compute_source_hash(None),
        compute_query_hash(description),
        compute_variables_hash(relevant_variables),
    )
