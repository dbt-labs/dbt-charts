"""Tests for source-identity cache keying.

Security regression: cache keys must NOT include passwords or other secrets,
and MUST distinguish two users connecting to the same source name with
different credentials.
"""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path
from typing import get_args

import pytest

from dbt_charts.core.diagnostics.execution import ExecutionError
from dbt_charts.core.execute.cache_keys import (
    BEARER_FIELDS,
    SOURCE_IDENTITY_FIELDS,
    source_identity,
)
from dbt_charts.core.execute.duckdb_cache import (
    compute_cache_key,
    compute_query_hash,
    compute_relevant_variables,
    compute_source_hash,
    compute_variables_hash,
)
from dbt_charts.core.execute.trivial_local_cache import TrivialDuckDBCache
from dbt_charts.core.query.normalized import SqlQuery
from dbt_charts.core.sources.models import SourceConfig
from dbt_charts.core.text.time_zones import UTC, TimeZoneName

SECRETS = (
    "password",
    "private_key",
    "private_key_passphrase",
    "token",
    "refresh_token",
    "access_token",
    "sslkey",
    "client_secret",
    "api_key",
)

# Fields that tune a connection or the engine without changing who or what it
# reaches; deliberately outside every allowlist.
NON_IDENTITY_FIELDS = {
    *("attribution", "cache", "metricflow", "max_query_duration_seconds"),
    *("application_name", "connect_timeout", "keepalives_idle", "retries"),
    *("sslmode", "sslrootcert", "client_session_keep_alive", "connect_retries"),
    *("insecure_mode", "platform_detection_timeout_seconds", "port", "protocol"),
    *("proxy_host", "proxy_port", "query_tag", "retry_all", "reuse_connections"),
    *("retry_on_database_errors", "s3_stage_vpce_dns_name", "compute_region"),
    *("workload_identity_entra_resource", "dataproc_batch", "gcs_bucket"),
    *("dataproc_cluster_name", "job_creation_timeout_seconds", "scopes"),
    *("job_execution_timeout_seconds", "job_retries", "maximum_bytes_billed"),
    *("job_retry_deadline_seconds", "priority", "submission_method", "token_uri"),
    *("token_endpoint", "allow_concurrent_drops", "autocreate", "datasharing"),
    *("drop_without_cascade", "idc_client_display_name", "idc_region", "query_group"),
    *("idp_listen_port", "idp_response_timeout", "ra3_node", "tcp_keepalive"),
    *("tcp_keepalive_count", "tcp_keepalive_idle", "tcp_keepalive_interval"),
    *("socket_timeout", "disable_transactions", "duckdb_config", "keep_open"),
    *("secrets", "settings", "cert", "client_tags", "delegate", "force_preemptive"),
    *("hostname_override", "keytab", "krb5_config", "mutual_authentication"),
    *("prepared_statements_enabled", "restrict_to_host", "service_name"),
    *("sanitize_mutual_error_response", "session_properties", "timezone"),
    *("suppress_cert_warning", "reservation"),
}

SECRETS = (
    *SECRETS,
    *("oauth_client_secret", "secret_access_key", "fivetran_credential", "jwt_token"),
    *("client_private_key", "http_headers"),
)

# One identity field per adapter type: changing it must change the key.
IDENTITY_FIELD = {
    "postgres": "host",
    "redshift": "user",
    "snowflake": "account",
    "databricks": "http_path",
    "bigquery": "project",
    "trino": "user",
    "duckdb": "path",
    "sqlite": "path",
    "csv": "files",
    "parquet": "files",
    "json": "files",
    "dbt_profile": "profile",
    "lakecompute": "base_url",
}


class TestSourceIdentityAllowlist:
    """source_identity keeps only listed identity fields, per adapter type."""

    @pytest.mark.parametrize("source_type", sorted(SOURCE_IDENTITY_FIELDS))
    def test_secrets_never_change_the_hash_and_identity_does(self, source_type):
        field = IDENTITY_FIELD[source_type]
        base = {"type": source_type, field: "one"}
        assert compute_source_hash({**base, field: "two"}) != compute_source_hash(base)
        for secret in set(SECRETS) - set(BEARER_FIELDS.get(source_type, ())):
            assert compute_source_hash({**base, secret: "x"}) == compute_source_hash(
                base
            ), secret
            assert secret not in source_identity({**base, secret: "x"})

    def test_every_allowlisted_type_has_an_identity_field_under_test(self):
        assert set(SOURCE_IDENTITY_FIELDS) == set(IDENTITY_FIELD)

    def test_every_model_field_is_identity_or_deliberately_excluded(self):
        left = set()
        for model in get_args(SourceConfig):
            allowed = SOURCE_IDENTITY_FIELDS[
                get_args(model.model_fields["type"].annotation)[0]
            ]
            left |= {
                n
                for n, f in model.model_fields.items()
                if n not in allowed and (f.alias or n) not in allowed
            }
        unclassified = left - NON_IDENTITY_FIELDS - set(SECRETS) - {"type"}
        assert not unclassified, "classify: identity (allowlist) or not (NON_IDENTITY)"

    def test_an_identity_field_is_listed_under_every_spelling(self):
        missing = set()
        for model in get_args(SourceConfig):
            source_type = get_args(model.model_fields["type"].annotation)[0]
            allowed = SOURCE_IDENTITY_FIELDS[source_type]
            for name, field in model.model_fields.items():
                aliases = getattr(field.validation_alias, "choices", ())
                spellings = {name, field.alias, *aliases} - {None}
                if spellings & allowed:
                    missing |= {(source_type, s) for s in spellings - allowed}
        assert not missing

    def test_keyfile_json_contributes_only_its_service_account(self):
        base = {"type": "bigquery", "project": "p", "dataset": "d"}
        a = {"client_email": "a@x", "private_key": "k1"}
        assert compute_source_hash({**base, "keyfile_json": a}) == compute_source_hash(
            {**base, "keyfile_json": {**a, "private_key": "k2"}}
        )
        assert compute_source_hash({**base, "keyfile_json": a}) != compute_source_hash(
            {**base, "keyfile_json": {**a, "client_email": "b@x"}}
        )

    def test_unknown_type_raises(self):
        with pytest.raises(ExecutionError, match="mysql"):
            source_identity({"type": "mysql", "host": "h"})

    def test_missing_type_raises(self):
        with pytest.raises(ExecutionError):
            source_identity({"host": "h"})

    def test_string_passes_through(self):
        assert source_identity("warehouse_prod") == "warehouse_prod"

    def test_none_passes_through(self):
        assert source_identity(None) is None


KEY = lambda: b"k" * 32  # noqa: E731


class TestBearerCredentialsAreFingerprinted:
    """A bearer token that alone names the principal keys users apart."""

    @pytest.mark.parametrize(
        ("source_type", "field"),
        [(t, f) for t, fields in BEARER_FIELDS.items() for f in fields],
    )
    def test_two_users_differing_only_in_bearer_get_different_keys(
        self, source_type, field
    ):
        base = {"type": source_type, "host": "h"}
        a = compute_source_hash({**base, field: "alice"}, fingerprint_key=KEY)
        b = compute_source_hash({**base, field: "bob"}, fingerprint_key=KEY)
        assert a != b
        assert a == compute_source_hash({**base, field: "alice"}, fingerprint_key=KEY)
        assert "alice" not in json.dumps(source_identity({**base, field: "alice"}, KEY))

    def test_a_different_key_gives_a_different_fingerprint(self):
        cfg = {"type": "databricks", "token": "t"}
        assert compute_source_hash(cfg, fingerprint_key=KEY) != compute_source_hash(
            cfg, fingerprint_key=lambda: b"z" * 32
        )

    def test_bearer_without_a_key_raises(self):
        with pytest.raises(ValueError, match="fingerprint_key"):
            source_identity({"type": "trino", "jwt_token": "t"})

    def test_key_is_not_read_when_no_bearer_is_set(self):
        def boom() -> bytes:
            raise AssertionError("key read")

        source_identity({"type": "databricks", "host": "h"}, boom)


def _local_cache_key(db: Path) -> bytes:
    return TrivialDuckDBCache(db).fingerprint_key()


class TestFingerprintKeySources:
    def test_file_key_is_created_0600_and_reused(self, tmp_path):
        key = _local_cache_key(tmp_path / "c.duckdb")
        assert len(key) == 32
        key_file = tmp_path / "c.duckdb.fingerprint-key"
        assert key_file.stat().st_mode & 0o777 == 0o600
        assert _local_cache_key(tmp_path / "c.duckdb") == key
        assert _local_cache_key(tmp_path / "other.duckdb") != key
        assert not list(tmp_path.glob("*.fingerprint-key.*"))

    def test_file_key_is_the_same_in_another_process(self, tmp_path):
        code = (
            "import sys;from pathlib import Path;"
            "from dbt_charts.core.execute.trivial_local_cache import TrivialDuckDBCache;"
            "sys.stdout.write(TrivialDuckDBCache(Path(sys.argv[1])).fingerprint_key().hex())"
        )
        db = tmp_path / "c.duckdb"
        outs = {
            subprocess.run(
                [sys.executable, "-c", code, str(db)],
                capture_output=True,
                text=True,
                check=True,
            ).stdout
            for _ in range(2)
        }
        assert outs == {_local_cache_key(db).hex()}

    def test_local_cache_key_is_stable_across_instances(self, tmp_path):
        db = tmp_path / "c.duckdb"
        assert (
            TrivialDuckDBCache(db).fingerprint_key()
            == TrivialDuckDBCache(db).fingerprint_key()
        )
        assert (
            TrivialDuckDBCache(None).fingerprint_key()
            == TrivialDuckDBCache(None).fingerprint_key()
        )


class TestSourceIdentityPreservesIdentity:
    """source_identity must keep host/user/project/keyfile etc."""

    def test_postgres_keeps_user_host_dbname(self):
        cfg = {
            "type": "postgres",
            "host": "db.example",
            "port": 5432,
            "dbname": "app",
            "user": "alice",
            "password": "x",
        }
        result = source_identity(cfg)
        assert result["user"] == "alice"
        assert result["host"] == "db.example"
        assert result["dbname"] == "app"
        assert result["port"] == 5432

    def test_bigquery_keeps_project_dataset_keyfile(self):
        cfg = {
            "type": "bigquery",
            "project": "p1",
            "dataset": "d1",
            "keyfile": "/path/to/sa.json",
        }
        assert source_identity(cfg) == cfg


class TestComputeSourceHashUserAware:
    """compute_source_hash must distinguish identities, ignore secrets."""

    def test_password_does_not_change_hash(self):
        cfg_a = {"type": "postgres", "user": "alice", "password": "p1"}
        cfg_b = {"type": "postgres", "user": "alice", "password": "p2"}
        assert compute_source_hash(cfg_a) == compute_source_hash(cfg_b)

    def test_different_user_different_hash(self):
        cfg_a = {"type": "postgres", "host": "db", "user": "alice"}
        cfg_b = {"type": "postgres", "host": "db", "user": "bob"}
        assert compute_source_hash(cfg_a) != compute_source_hash(cfg_b)

    def test_different_keyfile_different_hash(self):
        cfg_a = {"type": "bigquery", "project": "p", "keyfile": "/a.json"}
        cfg_b = {"type": "bigquery", "project": "p", "keyfile": "/b.json"}
        assert compute_source_hash(cfg_a) != compute_source_hash(cfg_b)


class TestComputeSourceHashResolvesNamedSource:
    """When board_sources is provided, named string references resolve to configs."""

    def test_resolved_name_matches_direct_dict(self):
        cfg = {"type": "postgres", "user": "alice", "host": "db"}
        board_sources = {"warehouse": cfg}
        assert compute_source_hash(
            "warehouse", board_sources=board_sources
        ) == compute_source_hash(cfg)

    def test_two_users_same_name_different_creds_get_different_hashes(self):
        # Same source NAME, two different resolved configs (the cross-user
        # leak this task fixes). Without resolution, both would hash to the
        # name "warehouse" and share a cache entry.
        board_sources_a = {"warehouse": {"type": "postgres", "user": "alice"}}
        board_sources_b = {"warehouse": {"type": "postgres", "user": "bob"}}
        h_a = compute_source_hash("warehouse", board_sources=board_sources_a)
        h_b = compute_source_hash("warehouse", board_sources=board_sources_b)
        assert h_a != h_b

    def test_password_difference_alone_does_not_split_hash(self):
        # Two users with the SAME identity but different passwords (e.g.,
        # rotated credential) must hit the same cache entry.
        board_sources_a = {
            "warehouse": {"type": "postgres", "user": "alice", "password": "p1"}
        }
        board_sources_b = {
            "warehouse": {"type": "postgres", "user": "alice", "password": "p2"}
        }
        assert compute_source_hash(
            "warehouse", board_sources=board_sources_a
        ) == compute_source_hash("warehouse", board_sources=board_sources_b)

    def test_unresolvable_name_falls_back_to_name_string(self):
        # No board_sources provided, or name absent from map: existing
        # behavior preserved (hash by name string).
        h_no_map = compute_source_hash("warehouse")
        h_empty_map = compute_source_hash("warehouse", board_sources={})
        h_other_map = compute_source_hash("warehouse", board_sources={"other": {}})
        assert h_no_map == h_empty_map == h_other_map


class TestSecretsNeverInHashInput:
    """Belt-and-suspenders: passwords must not appear in the canonical input.

    This guards against the table-name leaking-into-logs failure mode.
    """

    def test_password_not_in_canonical_input(self):
        cfg = {"type": "postgres", "user": "alice", "password": "SUPER_SECRET_VALUE"}
        identity = source_identity(cfg)
        canonical = json.dumps(sorted(identity.items()), default=str, sort_keys=True)
        assert "SUPER_SECRET_VALUE" not in canonical


class TestSourceIdentityExcludesIncidentalFields:
    """Editing a source's authored cache: block or cost attribution must not
    change compute_source_hash — those fields describe caching policy and cost
    attribution, not connection identity, so touching them should never
    cold-restart the whole source's cache."""

    def test_cache_block_does_not_change_hash(self):
        base = {"type": "postgres", "user": "alice", "host": "db"}
        with_cache = {**base, "cache": {"ttl": "1h"}}
        assert compute_source_hash(base) == compute_source_hash(with_cache)

    def test_cache_disabled_does_not_change_hash(self):
        base = {"type": "postgres", "user": "alice", "host": "db"}
        with_cache = {**base, "cache": {"enabled": False}}
        assert compute_source_hash(base) == compute_source_hash(with_cache)

    def test_attribution_does_not_change_hash(self):
        base = {"type": "postgres", "user": "alice", "host": "db"}
        with_attribution = {**base, "attribution": {"team": "analytics"}}
        assert compute_source_hash(base) == compute_source_hash(with_attribution)

    def test_editing_attribution_does_not_change_hash(self):
        cfg_a = {"type": "postgres", "user": "alice", "attribution": {"team": "a"}}
        cfg_b = {"type": "postgres", "user": "alice", "attribution": {"team": "b"}}
        assert compute_source_hash(cfg_a) == compute_source_hash(cfg_b)


class TestComputeCacheKey:
    """compute_cache_key is the single source of truth for the duckdb cache
    key triple (source_hash, query_hash, variables_hash)."""

    def test_sql_query_matches_primitive_recipe(self):
        q = SqlQuery(sql="SELECT 1", source="dw")
        source_hash, query_hash, variables_hash = compute_cache_key(q, time_zone=UTC)
        assert source_hash == compute_source_hash("dw", board_sources=None)
        assert query_hash == compute_query_hash("SELECT 1")
        assert variables_hash == compute_variables_hash({})

    def test_setup_sql_folded_into_query_hash(self):
        q = SqlQuery(sql="SELECT 1", setup_sql="SET x = 1", source="warehouse")
        assert compute_cache_key(q, time_zone=UTC)[1] == compute_query_hash(
            "SELECT 1\nSET x = 1"
        )

    def test_incremental_inactive_matches_non_incremental_key(self):
        """A query most people don't use incremental on must hash exactly as
        before the feature existed, so upgrading never busts every cache entry."""
        inactive = SqlQuery(sql="SELECT 1", source="dw")
        assert inactive.incremental is None
        assert compute_cache_key(inactive, time_zone=UTC)[1] == compute_query_hash(
            "SELECT 1"
        )

    def test_incremental_active_differs_from_inactive(self):
        active = SqlQuery(sql="SELECT 1", source="dw", incremental="updated_at")
        inactive = SqlQuery(sql="SELECT 1", source="dw")
        assert (
            compute_cache_key(active, time_zone=UTC)[1]
            != compute_cache_key(inactive, time_zone=UTC)[1]
        )

    def test_incremental_distinct_columns_distinct_keys(self):
        a = SqlQuery(sql="SELECT 1", source="dw", incremental="updated_at")
        b = SqlQuery(sql="SELECT 1", source="dw", incremental="created_at")
        assert (
            compute_cache_key(a, time_zone=UTC)[1]
            != compute_cache_key(b, time_zone=UTC)[1]
        )

    def test_incremental_column_named_false_differs_from_inactive(self):
        """A column literally named 'False' must not collide with the
        inactive (None) state — the fold format must be unambiguous."""
        named_false = SqlQuery(sql="SELECT 1", source="dw", incremental="False")
        inactive = SqlQuery(sql="SELECT 1", source="dw")
        assert (
            compute_cache_key(named_false, time_zone=UTC)[1]
            != compute_cache_key(inactive, time_zone=UTC)[1]
        )

    def test_dialect_changes_the_key_only_when_set(self):
        """The same text means different SQL in another dialect, but a query
        with no dialect hashes exactly as before."""
        plain = SqlQuery(sql="SELECT 1", source="dw")
        bigquery = SqlQuery(sql="SELECT 1", source="dw", dialect="bigquery")
        snowflake = SqlQuery(sql="SELECT 1", source="dw", dialect="snowflake")
        assert compute_cache_key(plain, time_zone=UTC)[1] == compute_query_hash(
            "SELECT 1"
        )
        assert (
            len(
                {
                    compute_cache_key(q, time_zone=UTC)[1]
                    for q in (plain, bigquery, snowflake)
                }
            )
            == 3
        )

    def test_time_zone_changes_the_key_only_off_utc(self):
        """The same SQL buckets differently per zone, but a UTC query hashes
        exactly as before."""
        q = SqlQuery(sql="SELECT 1", source="dw")
        assert compute_cache_key(q, time_zone=UTC)[1] == compute_query_hash("SELECT 1")
        assert (
            compute_cache_key(q, time_zone=TimeZoneName("America/New_York"))[1]
            != compute_cache_key(q, time_zone=TimeZoneName("Europe/Berlin"))[1]
        )

    def test_distinct_sql_distinct_key(self):
        assert compute_cache_key(
            SqlQuery(sql="SELECT 1", source="warehouse"), time_zone=UTC
        ) != compute_cache_key(
            SqlQuery(sql="SELECT 2", source="warehouse"), time_zone=UTC
        )

    def test_distinct_source_same_sql_differs_only_in_source_hash(self):
        a = compute_cache_key(SqlQuery(sql="SELECT 1", source="dw1"), time_zone=UTC)
        b = compute_cache_key(SqlQuery(sql="SELECT 1", source="dw2"), time_zone=UTC)
        assert a[0] != b[0]  # source_hash differs
        assert a[1] == b[1]  # query_hash identical

    def test_variables_filtered_to_declared_dependencies(self):
        q = SqlQuery(
            sql="SELECT {{ year }}", variable_dependencies={"year"}, source="warehouse"
        )
        # An unrelated variable must not change the key.
        assert compute_cache_key(
            q, {"year": 2024, "other": "a"}, time_zone=UTC
        ) == compute_cache_key(q, {"year": 2024, "other": "b"}, time_zone=UTC)
        # A dependency change must.
        assert compute_cache_key(q, {"year": 2024}, time_zone=UTC) != compute_cache_key(
            q, {"year": 2025}, time_zone=UTC
        )

    def test_board_sources_resolves_named_source(self):
        # A named source must hash through board_sources resolution — the path that
        # keeps two users' same-named sources from colliding.
        cfg = {"type": "postgres", "user": "alice", "host": "db"}
        q = SqlQuery(sql="SELECT 1", source="warehouse")
        source_hash, _, _ = compute_cache_key(
            q, board_sources={"warehouse": cfg}, time_zone=UTC
        )
        assert source_hash == compute_source_hash(
            "warehouse", board_sources={"warehouse": cfg}
        )
        # Different resolved identity → different source_hash for the same SQL + name.
        other = {"type": "postgres", "user": "bob", "host": "db"}
        other_hash, _, _ = compute_cache_key(
            q, board_sources={"warehouse": other}, time_zone=UTC
        )
        assert source_hash != other_hash


class TestComputeRelevantVariables:
    """compute_relevant_variables is the single filter compute_cache_key hashes
    and that callers needing the filtered dict itself (e.g. cache-row audit
    metadata) reuse — never a second hand-rolled copy of the filter."""

    def test_filters_to_declared_dependencies(self):
        q = SqlQuery(
            sql="SELECT {{ year }}", variable_dependencies={"year"}, source="warehouse"
        )
        assert compute_relevant_variables(q, {"year": 2024, "other": "a"}) == {
            "year": 2024
        }

    def test_no_dependencies_or_no_variables_yields_empty_dict(self):
        q = SqlQuery(sql="SELECT 1", source="warehouse")
        assert compute_relevant_variables(q, {"year": 2024}) == {}
        q2 = SqlQuery(
            sql="SELECT {{ year }}", variable_dependencies={"year"}, source="warehouse"
        )
        assert compute_relevant_variables(q2, None) == {}
