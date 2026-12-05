"""Cache key helpers — produce identity payloads for source-aware hashing.

Stage: EXECUTE (Cache)
Purpose: Reduce a source reference to its cache identity: an allowlist of fields.

Raw secrets are NEVER included in cache hash inputs; a bearer token that alone
names its principal enters only as an HMAC fingerprint. Two users connecting to the
same source name as different users must produce different hashes (so they
don't share cache entries when their DB-side row-level access differs); but
rotating a secret that has a `user` beside it must NOT invalidate the cache.

`source_identity(source)` is the single transformation. `compute_source_hash` calls
it after resolving named source references
through the project's `board.sources` map.

See also:
    - dbt_charts/core/execute/duckdb_cache.py — `compute_source_hash` consumer
"""

from __future__ import annotations

import functools
import hashlib
import hmac
import secrets
from collections.abc import Callable
from typing import Any

from dbt_charts.core.diagnostics.codes_execute import ERR_CACHE_SOURCE_TYPE_UNKNOWN
from dbt_charts.core.diagnostics.execution import ExecutionError
from dbt_charts.core.sources.models import BaseSourceConfig

# Folded into the key the result-cache stores (``stored_query_hash``), never into
# ``compute_cache_key``: recordings are keyed by the latter and must survive a
# bump. Bump it when the cells a query returns change shape for unchanged SQL, so
# every cache holding the old shape (local and Cloud) misses instead of serving it.
RESULT_FORMAT_VERSION = 3

FingerprintKey = Callable[[], bytes]


def stored_query_hash(query_hash: str) -> str:
    """The ``query_hash`` a result-cache backend stores and looks up under.

    Re-hashed with ``RESULT_FORMAT_VERSION`` (same 16-hex width), so a bump makes
    every existing entry a miss. Applied inside the cache backends only.
    """
    return hashlib.sha256(f"{query_hash}:{RESULT_FORMAT_VERSION}".encode()).hexdigest()[
        :16
    ]


# The only fields cache keys hash, per source type. A new field that names an
# identity must be added here. List a dbt alias under each spelling (`schema` /
# `schema_`, `dbname` / `database`): inline YAML dicts carry the authored name,
# `model_dump()` the field name.
_PG_LIKE = ("host", "port", "dbname", "database", "schema", "schema_", "user", "role")
SOURCE_IDENTITY_FIELDS: dict[str, frozenset[str]] = {
    t: frozenset(f)
    for t, f in {
        "postgres": (*_PG_LIKE, "search_path", "sslcert"),
        "redshift": (
            *_PG_LIKE,
            "method",
            "cluster_id",
            "iam_profile",
            "region",
            "db_groups",
            "is_serverless",
            "serverless_work_group",
            "serverless_acct_id",
            "access_key_id",
            "issuer_url",
        ),
        "snowflake": (
            "account",
            "host",
            "user",
            "database",
            "warehouse",
            "schema",
            "schema_",
            "role",
            "authenticator",
            "private_key_path",
            "oauth_client_id",
            "workload_identity_provider",
        ),
        "databricks": (
            "host",
            "http_path",
            "catalog",
            "schema",
            "schema_",
            "client_id",
        ),
        "bigquery": (
            "project",
            "dataset",
            "keyfile",
            "location",
            "method",
            "execution_project",
            "quota_project",
            "impersonate_service_account",
            "client_id",
            "api_endpoint",
            "service_account_impersonation_url",
            "workload_pool_provider_path",
            "keyfile_json",
        ),
        "trino": (
            "host",
            "port",
            "database",
            "catalog",
            "schema",
            "schema_",
            "user",
            "method",
            "impersonation_user",
            "roles",
            "http_scheme",
            "principal",
            "client_certificate",
        ),
        "duckdb": (
            "path",
            "schema",
            "schema_",
            "attach",
            "extensions",
            "external_root",
            "module_paths",
            "is_ducklake",
        ),
        "sqlite": ("path",),
        "csv": ("files", "delimiter", "encoding"),
        "parquet": ("files",),
        "json": ("files", "union_by_name"),
        "dbt_profile": ("profile", "target", "profiles_dir", "target_path"),
        "lakecompute": (
            "base_url",
            "catalog_bundle",
            "method",
            "okta_auth_url",
            "okta_token_url",
            "okta_client_id",
            "fivetran_auth_url",
        ),
    }.items()
}

# Bearer credentials that alone name their principal (no `user` beside them).
# They enter keys only as an HMAC fingerprint, never the value.
BEARER_FIELDS: dict[str, tuple[str, ...]] = dict.fromkeys(
    SOURCE_IDENTITY_FIELDS, ()
) | {
    "databricks": ("token",),
    "bigquery": ("token", "refresh_token"),
    "snowflake": ("token",),
    "trino": ("jwt_token",),
    "lakecompute": ("token", "api_key", "fivetran_credential"),
}


@functools.cache
def ephemeral_fingerprint_key() -> bytes:
    """A per-process key, for a cache nothing else shares: in memory, or none."""
    return secrets.token_bytes(32)


def source_identity(
    source: str | dict[str, Any] | BaseSourceConfig | None,
    fingerprint_key: FingerprintKey | None = None,
) -> str | dict[str, Any] | None:
    """Reduce a source reference to its identity for cache hashing.

    String names and ``None`` pass through unchanged. A dict config keeps only
    the fields ``SOURCE_IDENTITY_FIELDS`` lists for its ``type``, so no secret,
    cache policy or cost attribution ever reaches a key: two credentials for the
    same identity share entries, a different host, user or project does not. A
    bearer credential that alone names the principal (``BEARER_FIELDS``) enters
    as an HMAC fingerprint under *fingerprint_key*.

    Raises:
        ExecutionError: ERR-CACHE-SOURCE-TYPE-UNKNOWN when the config's ``type``
            is missing or has no allowlist.
        ValueError: a bearer credential is set and *fingerprint_key* is None.
    """
    if source is None or isinstance(source, str):
        return source
    source_dict = (
        source.model_dump() if isinstance(source, BaseSourceConfig) else source
    )
    source_type = source_dict.get("type")
    if not isinstance(source_type, str) or source_type not in SOURCE_IDENTITY_FIELDS:
        raise ExecutionError.from_code(
            ERR_CACHE_SOURCE_TYPE_UNKNOWN, source_type=source_type
        )
    allowed = SOURCE_IDENTITY_FIELDS[source_type]
    identity = {k: v for k, v in source_dict.items() if k == "type" or k in allowed}
    keyfile_json = identity.get("keyfile_json")
    if isinstance(keyfile_json, dict):
        identity["keyfile_json"] = {"client_email": keyfile_json.get("client_email")}
    for field in BEARER_FIELDS[source_type]:
        value = source_dict.get(field)
        if not value:
            continue
        if fingerprint_key is None:
            raise ValueError(
                f"fingerprint_key is required to hash a source that sets {field!r}"
            )
        mac = hmac.new(
            fingerprint_key(), f"{source_type}:{field}:{value}".encode(), "sha256"
        )
        identity[f"{field}_fingerprint"] = mac.hexdigest()
    return identity
