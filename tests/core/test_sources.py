"""Tests for source configuration and defaults.

Tests the dbt_charts.core.sources.models module and source propagation
in the normalizer.
"""

import os
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest
from pydantic import ValidationError

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.config import (
    ProjectSourcesConfig,
    load_declared_sources,
    load_project_sources,
    validate_project_config_data,
)
from dbt_charts.core.diagnostics.codes import ERR_SOURCE_CREDENTIAL_LITERAL
from dbt_charts.core.errors import CompilationError
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.execute.run import run_query
from dbt_charts.core.project import PROJECT_CONFIG_NAME
from dbt_charts.core.sources.dbt_jinja import render_dbt_jinja_in_dict
from dbt_charts.core.sources.models import (
    VALID_SOURCE_TYPES,
    BigQuerySourceConfig,
    CsvSourceConfig,
    DatabricksSourceConfig,
    DuckDBSourceConfig,
    PostgresSourceConfig,
    SnowflakeSourceConfig,
    TrinoSourceConfig,
    is_file_source,
    parse_source_config,
)


class TestSourceTypes:
    """Tests for source configuration types."""

    @pytest.mark.parametrize(
        ("data", "expected_type"),
        [
            (
                {
                    "type": "postgres",
                    "host": "localhost",
                    "dbname": "analytics",
                    "user": "user",
                    "password": "pass",
                },
                PostgresSourceConfig,
            ),
            (
                {
                    "type": "snowflake",
                    "account": "my_account",
                    "user": "user",
                    "database": "ANALYTICS",
                    "warehouse": "COMPUTE_WH",
                },
                SnowflakeSourceConfig,
            ),
            (
                {
                    "type": "trino",
                    "host": "trino.example.com",
                    "user": "analyst",
                    "database": "hive",
                    "schema": "analytics",
                },
                TrinoSourceConfig,
            ),
            (
                {"type": "duckdb", "path": "./data/analytics.duckdb"},
                DuckDBSourceConfig,
            ),
            (
                {"type": "csv", "files": {"sales": "data/sales.csv"}},
                CsvSourceConfig,
            ),
        ],
    )
    def test_parse_source_config_type_dispatch(self, data, expected_type):
        """parse_source_config dispatches to the correct typed config class."""
        config = parse_source_config(data)
        assert isinstance(config, expected_type)
        assert config.type == data["type"]

    def test_trino_catalog_alias_populates_database(self):
        """`catalog` and `database` both address the Trino catalog at the model layer."""
        via_catalog = parse_source_config(
            {
                "type": "trino",
                "host": "trino.example.com",
                "user": "analyst",
                "catalog": "hive",
                "schema": "analytics",
            }
        )
        assert isinstance(via_catalog, TrinoSourceConfig)
        assert via_catalog.database == "hive"

    def test_trino_auth_fields_are_typed(self):
        """Multi-auth fields are explicit on the Trino source model."""
        config = TrinoSourceConfig(
            type="trino",
            host="trino.example.com",
            user="analyst",
            database="hive",
            schema="analytics",
            method="ldap",
            password="secret",
            http_scheme="https",
        )
        assert config.method == "ldap"
        assert config.http_scheme == "https"

    def test_snowflake_source_config_no_password(self):
        """Regression: password must be optional — OAuth users don't supply one."""
        config = SnowflakeSourceConfig(
            type="snowflake",
            account="xy12345.us-east-1",
            user="svc_user",
            database="ANALYTICS",
            warehouse="COMPUTE_WH",
        )
        assert config.password is None

    def test_snowflake_source_config_oauth_authenticator(self):
        """OAuth authenticator is an explicit Snowflake source field."""
        config = SnowflakeSourceConfig(
            type="snowflake",
            account="xy12345.us-east-1",
            user="svc_user",
            database="ANALYTICS",
            warehouse="COMPUTE_WH",
            authenticator="externalbrowser",
        )
        assert config.authenticator == "externalbrowser"

    def test_csv_source_requires_nonempty_files(self):
        """CSV source requires a non-empty files mapping."""
        with pytest.raises(ValueError, match="Dictionary should have at least 1 item"):
            CsvSourceConfig(type="csv", files={})

    def test_lookml_no_longer_a_source_type(self):
        """'lookml' is not a valid source type — the LookML surface was removed."""
        assert "lookml" not in VALID_SOURCE_TYPES
        with pytest.raises(ValueError, match="Unknown source type"):
            parse_source_config({"type": "lookml", "path": "lkml"})

    def test_bigquery_source_config_resolves_env_vars(self, monkeypatch):
        """A rendered env_var source parses to a resolved BigQuerySourceConfig."""
        monkeypatch.setenv("TEST_BQ_PROJECT", "my-gcp-project")
        monkeypatch.setenv("TEST_BQ_DATASET", "transforms_bi")

        config = parse_source_config(
            render_dbt_jinja_in_dict(
                {
                    "type": "bigquery",
                    "project": "{{ env_var('TEST_BQ_PROJECT') }}",
                    "dataset": "{{ env_var('TEST_BQ_DATASET') }}",
                    "location": "US",
                },
                env=os.environ,
            )
        )

        assert isinstance(config, BigQuerySourceConfig)
        assert config.project == "my-gcp-project"
        assert config.dataset == "transforms_bi"
        assert config.location == "US"
        assert config.keyfile is None

    def test_bigquery_keyfile_json_accepted(self):
        """keyfile_json (inline dict) is a valid credential shape."""
        config = parse_source_config(
            {
                "type": "bigquery",
                "project": "my-project",
                "dataset": "ds",
                "keyfile_json": {"type": "service_account", "project_id": "my-project"},
            }
        )
        assert isinstance(config, BigQuerySourceConfig)
        assert config.keyfile_json == {
            "type": "service_account",
            "project_id": "my-project",
        }
        assert config.keyfile is None

    def test_bigquery_keyfile_path_accepted(self):
        """keyfile (path string) is a valid credential shape."""
        config = parse_source_config(
            {
                "type": "bigquery",
                "project": "my-project",
                "dataset": "ds",
                "keyfile": "/path/to/key.json",
            }
        )
        assert isinstance(config, BigQuerySourceConfig)
        assert config.keyfile == "/path/to/key.json"
        assert config.keyfile_json is None

    def test_bigquery_both_keyfile_and_keyfile_json_raises(self):
        """Providing both keyfile and keyfile_json must raise ValueError."""
        with pytest.raises(ValueError, match="keyfile"):
            parse_source_config(
                {
                    "type": "bigquery",
                    "project": "my-project",
                    "dataset": "ds",
                    "keyfile": "/path/to/key.json",
                    "keyfile_json": {"type": "service_account"},
                }
            )

    def test_bigquery_no_keyfile_infers_oauth_method(self):
        """BigQuerySourceConfig with no keyfile infers method='oauth' (ADC)."""
        config = parse_source_config(
            {"type": "bigquery", "project": "p", "dataset": "ds"}
        )
        assert isinstance(config, BigQuerySourceConfig)
        assert config.method == "oauth"

    def test_bigquery_keyfile_json_infers_service_account_json_method(self):
        """BigQuerySourceConfig with keyfile_json infers method='service-account-json'."""
        config = parse_source_config(
            {
                "type": "bigquery",
                "project": "p",
                "dataset": "ds",
                "keyfile_json": {"type": "service_account"},
            }
        )
        assert isinstance(config, BigQuerySourceConfig)
        assert config.method == "service-account-json"

    def test_bigquery_keyfile_path_infers_service_account_method(self):
        """BigQuerySourceConfig with keyfile infers method='service-account'."""
        config = parse_source_config(
            {
                "type": "bigquery",
                "project": "p",
                "dataset": "ds",
                "keyfile": "/creds/key.json",
            }
        )
        assert isinstance(config, BigQuerySourceConfig)
        assert config.method == "service-account"

    def test_bigquery_explicit_method_preserved(self):
        """Explicit method is kept as-is, not overridden by inference."""
        config = parse_source_config(
            {"type": "bigquery", "project": "p", "dataset": "ds", "method": "oauth"}
        )
        assert isinstance(config, BigQuerySourceConfig)
        assert config.method == "oauth"

    def test_bigquery_method_in_model_dump(self):
        """model_dump includes method so build_adapter receives it."""
        config = parse_source_config(
            {"type": "bigquery", "project": "p", "dataset": "ds"}
        )
        assert isinstance(config, BigQuerySourceConfig)
        d = config.model_dump(by_alias=True)
        assert d["method"] == "oauth"

    def test_parse_source_config_unknown_type(self):
        """Test parsing unknown source type fails."""
        with pytest.raises(ValueError, match="Unknown source type"):
            parse_source_config({"type": "unknown"})

    def test_parse_source_config_missing_type(self):
        """Test parsing without type fails."""
        with pytest.raises(ValueError, match="must have a 'type' field"):
            parse_source_config({"host": "localhost"})


class TestDatabricksSourceConfig:
    """Exactly one credential set — a token, or an OAuth M2M client_id plus
    client_secret; extra="forbid" rejects the unvalidated passthrough fields."""

    _BASE = {
        "type": "databricks",
        "host": "h.cloud.databricks.com",
        "http_path": "/sql/1.0/warehouses/abc",
        "catalog": "main",
    }

    def test_token_is_non_empty(self):
        with pytest.raises(ValidationError, match="token"):
            DatabricksSourceConfig(**self._BASE, token="")

    def test_accepts_an_oauth_m2m_service_principal(self):
        cfg = DatabricksSourceConfig(**self._BASE, client_id="cid", client_secret="sec")
        assert (cfg.client_id, cfg.client_secret, cfg.token) == ("cid", "sec", None)

    @pytest.mark.parametrize(
        ("credentials", "message"),
        [
            ({}, "token or client_id and client_secret"),
            (
                {"token": "tok", "client_id": "cid", "client_secret": "sec"},
                "not both",
            ),
            ({"token": "tok", "client_id": "cid"}, "not both"),
            ({"client_id": "cid"}, "client_secret"),
            ({"client_secret": "sec"}, "client_id"),
        ],
        ids=["neither", "both", "token-and-partial", "id-only", "secret-only"],
    )
    def test_rejects_anything_but_exactly_one_complete_credential_set(
        self, credentials, message
    ):
        with pytest.raises(ValidationError, match=message):
            DatabricksSourceConfig(**self._BASE, **credentials)

    @pytest.mark.parametrize("field", ["auth_type", "session_properties"])
    def test_rejects_passthrough_fields(self, field):
        """Passthrough fields are unvalidated and unsupported; extra="forbid"
        must reject them."""
        with pytest.raises(ValidationError, match="extra"):
            DatabricksSourceConfig(**self._BASE, token="tok", **{field: "x"})

    def test_rejects_connection_parameters_passthrough(self):
        """connection_parameters would let an authored value silently collide
        with build_adapter's own _socket_timeout /
        _retry_stop_after_attempts_duration fold."""
        with pytest.raises(ValidationError, match="extra"):
            DatabricksSourceConfig(
                type="databricks",
                host="h.cloud.databricks.com",
                http_path="/sql/1.0/warehouses/abc",
                token="tok",
                connection_parameters={"_socket_timeout": 600},
            )

    def test_catalog_is_required(self):
        """dbt's own __post_init__ silently defaults an unset catalog to
        hive_metastore."""
        with pytest.raises(ValidationError, match="catalog"):
            DatabricksSourceConfig(
                type="databricks",
                host="h.cloud.databricks.com",
                http_path="/sql/1.0/warehouses/abc",
                token="tok",
            )

    @pytest.mark.parametrize(
        "http_path",
        [
            "/sql/1.0/warehouses/abc123",
            "sql/1.0/warehouses/abc123",
            "/sql/1.0/endpoints/abc123",
            "sql/1.0/endpoints/abc123",
        ],
    )
    def test_accepts_warehouse_and_legacy_endpoint_paths(self, http_path):
        """`endpoints` is the pre-rename SQL-Endpoints spelling a workspace
        provisioned before Databricks' SQL-Endpoints -> SQL-Warehouses rename
        still carries in profiles.yml — both name SQL-warehouse compute
        (databricks-sql-connector's client.py and sea/backend.py accept
        either), so rejecting `endpoints` would break a working dbt project."""
        cfg = DatabricksSourceConfig(
            type="databricks",
            host="h.cloud.databricks.com",
            http_path=http_path,
            token="tok",
            catalog="main",
        )
        assert cfg.http_path == http_path

    @pytest.mark.parametrize(
        "http_path",
        [
            "/sql/protocolv1/o/123456789/0101-abcdef-cluster1",
            "sql/protocolv1/o/123456789/0101-abcdef-cluster1",
        ],
    )
    def test_rejects_cluster_http_paths(self, http_path):
        """A cluster path gets the cluster-specific message, pinning that
        branch distinctly from the generic one below."""
        with pytest.raises(ValidationError, match="names an all-purpose cluster"):
            DatabricksSourceConfig(
                type="databricks",
                host="h.cloud.databricks.com",
                http_path=http_path,
                token="tok",
                catalog="main",
            )

    def test_rejects_other_non_warehouse_http_paths(self):
        """A path matching neither the cluster nor the warehouse shape falls
        through to the generic message."""
        with pytest.raises(ValidationError, match="must be a SQL warehouse path"):
            DatabricksSourceConfig(
                type="databricks",
                host="h.cloud.databricks.com",
                http_path="/api/2.0/anything",
                token="tok",
                catalog="main",
            )


class TestSourceTypeGuards:
    """Tests for source type guard functions."""

    def test_is_file_source(self):
        """Test file source detection."""
        csv = CsvSourceConfig(type="csv", files={"data": "data.csv"})
        postgres = PostgresSourceConfig(
            type="postgres", host="localhost", dbname="test", user="u", password="p"
        )

        assert is_file_source(csv) is True
        assert is_file_source(postgres) is False


class TestProjectSources:
    """Tests for project-level sources configuration."""

    def test_load_project_sources_reads_fresh_per_call(
        self, tmp_path, local_project: Callable[..., FilesystemProject]
    ):
        """Edits to dbt_charts.yml must be visible on the next call.

        load_project_sources does not cache; each call re-reads disk.
        """
        dbt_charts_yml = tmp_path / "dbt_charts.yml"
        dbt_charts_yml.write_text(
            "sources:\n  first:\n    type: duckdb\n    path: first.duckdb\n"
        )

        first = load_project_sources(local_project(tmp_path))
        assert "first" in first.sources

        # Edit the file in place — no invalidation call.
        dbt_charts_yml.write_text(
            "sources:\n  second:\n    type: duckdb\n    path: second.duckdb\n"
        )

        second = load_project_sources(local_project(tmp_path))
        assert "second" in second.sources
        assert "first" not in second.sources, (
            "load_project_sources returned stale cached data; requires fresh read"
        )

    def test_load_project_sources_requires_project(self):
        """project is required — no cwd fallback."""
        with pytest.raises(TypeError):
            load_project_sources()  # type: ignore[call-arg]

    def test_pre_rename_config_names_are_no_longer_read(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        """Pre-rename config spellings are not a recognized project config.

        A project carrying only a legacy config filename loads zero sources
        rather than silently reviving a filename dct no longer authors.
        """
        (tmp_path / "legacy_config.yml").write_text(
            "sources:\n  legacy:\n    type: duckdb\n    path: l.duckdb\n"
        )

        loaded = load_project_sources(local_project(tmp_path))

        assert "legacy" not in loaded.sources

    def test_project_config_name(self) -> None:
        assert PROJECT_CONFIG_NAME == "dbt_charts.yml"

    @pytest.mark.parametrize(
        ("entry", "offending"),
        [
            # An unquoted YAML key parses as a number, and would otherwise reach
            # the model as a bad keyword argument (TypeError, not ValueError).
            (
                "    type: csv\n    files:\n      rows: data/r.csv\n    2024: x\n",
                "2024",
            ),
            # A list `type:` is unhashable, so even the type lookup raises.
            ("    type: [csv]\n", "csv"),
        ],
    )
    def test_malformed_source_entry_is_stamped_not_crashed(
        self,
        tmp_path: Path,
        local_project: Callable[..., FilesystemProject],
        entry: str,
        offending: str,
    ) -> None:
        """A shape nobody validated still fails as ERR-SOURCE-CONFIG-INVALID.

        ``parse_source_config`` promises ValueError, so it rejects these itself
        rather than letting a TypeError out and making every caller catch a type
        the contract never named.
        """
        (tmp_path / PROJECT_CONFIG_NAME).write_text(f"sources:\n  marts:\n{entry}")

        with pytest.raises(CompilationError) as exc:
            load_project_sources(local_project(tmp_path))

        assert exc.value.code is not None
        assert exc.value.code.code == "ERR-SOURCE-CONFIG-INVALID"
        assert "marts" in str(exc.value)
        assert offending in str(exc.value)

    def test_load_sources_from_file(
        self, tmp_path, local_project: Callable[..., FilesystemProject]
    ):
        """Test loading sources from dbt_charts.yml."""
        (tmp_path / "dbt_charts.yml").write_text(
            "sources:\n"
            "  analytics:\n"
            "    type: postgres\n"
            "    host: localhost\n"
            "    dbname: analytics\n"
            "    user: user\n"
            "    password: \"{{ env_var('PW') }}\"\n"
        )

        sources = load_project_sources(local_project(tmp_path))
        assert "analytics" in sources.sources

    def test_load_project_sources_is_scoped_per_project_dir(
        self, tmp_path, local_project: Callable[..., FilesystemProject]
    ):
        """Sources loaded for different project roots must not bleed across calls."""
        first_project = tmp_path / "first"
        second_project = tmp_path / "second"
        first_project.mkdir()
        second_project.mkdir()

        (first_project / "dbt_charts.yml").write_text(
            "sources:\n  first_db:\n    type: duckdb\n    path: first.duckdb\n"
        )
        (second_project / "dbt_charts.yml").write_text(
            "sources:\n  second_db:\n    type: duckdb\n    path: second.duckdb\n"
        )

        first_sources = load_project_sources(local_project(first_project))
        second_sources = load_project_sources(local_project(second_project))

        assert "first_db" in first_sources.sources
        assert "second_db" in second_sources.sources
        assert "first_db" not in second_sources.sources
        assert "second_db" not in first_sources.sources

    def test_load_config_does_not_leak_sources_into_another_project(
        self, tmp_path, local_project: Callable[..., FilesystemProject]
    ):
        """A served project's registry must not become another project's registry.

        ``load_config`` installs its argument's dbt_charts.yml into the
        process-global ``_config``. One Cloud worker serves many orgs and one
        pytest process runs many packages' suites, so a later project reading
        its own registry must see only its own ``sources:`` — never the last
        project ``load_config`` happened to be called with.
        """
        from dbt_charts.core.config import load_config, reset_config

        served = tmp_path / "served"
        other = tmp_path / "other"
        served.mkdir()
        other.mkdir()

        (served / "dbt_charts.yml").write_text(
            "sources:\n  served_db:\n    type: duckdb\n    path: served.duckdb\n"
        )
        (other / "dbt_charts.yml").write_text(
            "sources:\n  other_db:\n    type: duckdb\n    path: other.duckdb\n"
        )

        try:
            load_config(local_project(served))
            sources = load_project_sources(local_project(other)).sources
        finally:
            reset_config()

        assert set(sources) == {"other_db"}

    def test_load_project_sources_resolves_env_vars(
        self, tmp_path, monkeypatch, local_project: Callable[..., FilesystemProject]
    ):
        """Project sources should resolve env_var() expressions before runtime use."""
        (tmp_path / "dbt_charts.yml").write_text(
            "sources:\n"
            "  analytics_bq:\n"
            "    type: bigquery\n"
            "    project: \"{{ env_var('TEST_BQ_PROJECT') }}\"\n"
            "    dataset: \"{{ env_var('TEST_BQ_DATASET') }}\"\n"
        )
        monkeypatch.setenv("TEST_BQ_PROJECT", "demo-project")
        monkeypatch.setenv("TEST_BQ_DATASET", "analytics")

        sources = load_project_sources(local_project(tmp_path))

        assert sources.sources["analytics_bq"]["project"] == "demo-project"
        assert sources.sources["analytics_bq"]["dataset"] == "analytics"


class TestValidateProjectConfigData:
    """validate_project_config_data validates already-parsed dbt_charts.yml
    content without touching process-global config state: the entry point
    a caller that doesn't own the process (an editor buffer, a multi-tenant
    worker) uses instead of load_config()/load_project_sources()."""

    def test_valid_data_raises_nothing(self) -> None:
        validate_project_config_data(
            {
                "sources": {"local": {"type": "duckdb", "path": "x.duckdb"}},
                "execution": {"max_workers": 4},
            },
            filename="dbt_charts.yml",
        )

    def test_empty_data_raises_nothing(self) -> None:
        validate_project_config_data({}, filename="dbt_charts.yml")

    def test_none_data_raises_nothing(self) -> None:
        """An empty dbt_charts.yml parses to None, not {}: excused the same
        way _load_dbt_charts_yml excuses it, not silently swallowed alongside
        other falsy non-mapping values."""
        validate_project_config_data(None, filename="dbt_charts.yml")

    def test_non_mapping_data_raises_type_error(self) -> None:
        """A falsy non-mapping document (e.g. `false`, `0`) is a real schema
        fault, not an empty file: must not be excused the same way None is."""
        with pytest.raises(TypeError):
            validate_project_config_data(False, filename="dbt_charts.yml")

    def test_unknown_top_level_key_raises_pydantic_validation_error(self) -> None:
        from pydantic import ValidationError

        with pytest.raises(ValidationError):
            validate_project_config_data(
                {"not_a_real_key": 123}, filename="dbt_charts.yml"
            )

    def test_sources_default_raises_type_error(self) -> None:
        with pytest.raises(TypeError, match="sources.default is no longer supported"):
            validate_project_config_data(
                {"sources": {"default": "analytics", "analytics": {"type": "duckdb"}}},
                filename="dbt_charts.yml",
            )

    def test_invalid_source_entry_raises_compilation_error(self) -> None:
        with pytest.raises(CompilationError):
            validate_project_config_data(
                {"sources": {"bad": {"type": "not-a-type"}}},
                filename="dbt_charts.yml",
            )

    def test_does_not_touch_process_global_config(self) -> None:
        """Calling this with content that WOULD change the global (a real,
        valid, distinguishing execution.max_workers) must not rebind
        get_config()'s state: unlike load_config(), which is a process entry
        point, not something a speculative validator (an unsaved buffer)
        should be allowed to do."""
        from dbt_charts.core.config import get_config, reset_config

        reset_config()
        before_max_workers = get_config().execution.max_workers
        distinguishing_value = before_max_workers + 41
        validate_project_config_data(
            {"execution": {"max_workers": distinguishing_value}},
            filename="dbt_charts.yml",
        )
        assert get_config().execution.max_workers == before_max_workers


_TWO_ANCHOR_BOARD_YAML = """
title: Test

queries:
  sales:
    source: {ref}
    sql: SELECT * FROM orders

charts:
  c:
    query: sales
    type: kpi
    value: total

rows:
  - c
"""


class TestRegistryCredentialLiterals:
    """The root registry rejects raw secret literals; env_var references pass.

    dbt_charts.yml is committed to git, so a literal secret leaks the moment it is
    pushed. The registry accepts a secret only as an env_var()/Jinja reference or
    via a `type: dbt_profile` source that delegates to an out-of-repo profiles.yml.
    """

    def test_literal_password_rejected(
        self, tmp_path, local_project: Callable[..., FilesystemProject]
    ):
        (tmp_path / "dbt_charts.yml").write_text(
            "sources:\n"
            "  wh:\n"
            "    type: postgres\n"
            "    host: localhost\n"
            "    dbname: analytics\n"
            "    user: user\n"
            "    password: hunter2\n"
        )
        with pytest.raises(CompilationError) as exc:
            load_project_sources(local_project(tmp_path))
        assert exc.value.code is ERR_SOURCE_CREDENTIAL_LITERAL
        assert "password" in str(exc.value)
        assert "wh" in str(exc.value)

    @pytest.mark.parametrize(
        "field",
        [
            "password",
            "private_key",
            "keyfile_json",
            "token",
            "secret",
            "client_secret",
            "motherduck_token",
        ],
    )
    def test_every_known_secret_field_rejected_as_literal(
        self, tmp_path, field, local_project: Callable[..., FilesystemProject]
    ):
        """Every field in the known-secret set is rejected when authored literally.

        Uses Snowflake because its typed credential fields include several
        secret-bearing authentication options. The raw literal is caught before
        Pydantic parsing regardless.
        """
        (tmp_path / "dbt_charts.yml").write_text(
            "sources:\n"
            "  wh:\n"
            "    type: snowflake\n"
            "    account: acct\n"
            "    user: user\n"
            "    database: DB\n"
            "    warehouse: WH\n"
            f"    {field}: literal-secret-value\n"
        )
        with pytest.raises(CompilationError) as exc:
            load_project_sources(local_project(tmp_path))
        assert exc.value.code is ERR_SOURCE_CREDENTIAL_LITERAL
        assert field in str(exc.value)

    def test_inlined_jinja_constant_rejected(
        self, tmp_path, local_project: Callable[..., FilesystemProject]
    ):
        """A Jinja expression that inlines the secret (no env_var) is still a leak."""
        (tmp_path / "dbt_charts.yml").write_text(
            "sources:\n"
            "  wh:\n"
            "    type: postgres\n"
            "    host: localhost\n"
            "    dbname: analytics\n"
            "    user: user\n"
            "    password: \"{{ 'hunter2' }}\"\n"
        )
        with pytest.raises(CompilationError) as exc:
            load_project_sources(local_project(tmp_path))
        assert exc.value.code is ERR_SOURCE_CREDENTIAL_LITERAL

    def test_null_optional_secret_is_not_a_literal(
        self, tmp_path, local_project: Callable[..., FilesystemProject]
    ):
        """An explicit-null optional secret (Snowflake OAuth) is 'not provided'."""
        (tmp_path / "dbt_charts.yml").write_text(
            "sources:\n"
            "  wh:\n"
            "    type: snowflake\n"
            "    account: acct\n"
            "    user: user\n"
            "    database: DB\n"
            "    warehouse: WH\n"
            "    password: null\n"
        )
        sources = load_project_sources(local_project(tmp_path))
        assert "wh" in sources.sources

    def test_env_var_password_reference_allowed(
        self, tmp_path, local_project: Callable[..., FilesystemProject]
    ):
        (tmp_path / "dbt_charts.yml").write_text(
            "sources:\n"
            "  wh:\n"
            "    type: postgres\n"
            "    host: localhost\n"
            "    dbname: analytics\n"
            "    user: user\n"
            "    password: \"{{ env_var('WH_PW') }}\"\n"
        )
        sources = load_project_sources(local_project(tmp_path))
        assert "wh" in sources.sources

    def test_dbt_profile_source_has_no_inline_secret(
        self, tmp_path, local_project: Callable[..., FilesystemProject]
    ):
        (tmp_path / "dbt_charts.yml").write_text(
            "sources:\n  wh:\n    type: dbt_profile\n    profile: analytics\n"
        )
        sources = load_project_sources(local_project(tmp_path))
        assert "wh" in sources.sources

    def test_literal_secret_on_declared_field_rejected(
        self, tmp_path, local_project: Callable[..., FilesystemProject]
    ):
        """Declared DB credential fields cannot carry raw secret literals."""
        (tmp_path / "dbt_charts.yml").write_text(
            "sources:\n"
            "  wh:\n"
            "    type: snowflake\n"
            "    account: acct\n"
            "    user: user\n"
            "    database: DB\n"
            "    warehouse: WH\n"
            "    token: sk-abc123\n"
        )
        with pytest.raises(CompilationError) as exc:
            load_project_sources(local_project(tmp_path))
        assert exc.value.code is ERR_SOURCE_CREDENTIAL_LITERAL
        assert "token" in str(exc.value)

    def test_inline_keyfile_json_dict_rejected(
        self, tmp_path, local_project: Callable[..., FilesystemProject]
    ):
        (tmp_path / "dbt_charts.yml").write_text(
            "sources:\n"
            "  bq:\n"
            "    type: bigquery\n"
            "    project: demo\n"
            "    dataset: analytics\n"
            "    keyfile_json:\n"
            "      private_key: abc\n"
            "      client_email: sa@demo.iam.gserviceaccount.com\n"
        )
        with pytest.raises(CompilationError) as exc:
            load_project_sources(local_project(tmp_path))
        assert exc.value.code is ERR_SOURCE_CREDENTIAL_LITERAL
        assert "keyfile_json" in str(exc.value)

    def test_keyfile_path_is_not_a_secret(
        self, tmp_path, local_project: Callable[..., FilesystemProject]
    ):
        """A path that POINTS at a secret is not itself secret material."""
        (tmp_path / "dbt_charts.yml").write_text(
            "sources:\n"
            "  bq:\n"
            "    type: bigquery\n"
            "    project: demo\n"
            "    dataset: analytics\n"
            "    keyfile: secrets/key.json\n"
        )
        sources = load_project_sources(local_project(tmp_path))
        assert "bq" in sources.sources


class TestRegistryTypedAtLoad:
    """Registry entries are parsed through SourceConfig at load — not lazily."""

    def test_unknown_source_type_errors_at_load(
        self, tmp_path, local_project: Callable[..., FilesystemProject]
    ):
        (tmp_path / "dbt_charts.yml").write_text(
            "sources:\n  wh:\n    type: not_a_real_type\n"
        )
        with pytest.raises(CompilationError) as exc:
            load_project_sources(local_project(tmp_path))
        assert "wh" in str(exc.value)

    def test_missing_required_field_errors_at_load(
        self, tmp_path, local_project: Callable[..., FilesystemProject]
    ):
        """A postgres entry missing dbname fails at load, not lazily at resolve."""
        (tmp_path / "dbt_charts.yml").write_text(
            "sources:\n"
            "  wh:\n"
            "    type: postgres\n"
            "    host: localhost\n"
            "    user: user\n"
            "    password: \"{{ env_var('PW') }}\"\n"
        )
        with pytest.raises(CompilationError) as exc:
            load_project_sources(local_project(tmp_path))
        assert "wh" in str(exc.value)


class TestRenderEnv:
    """``env`` is the environment a source's ``env_var()`` renders against: a
    sealed caller (Cloud, reading a tenant's committed YAML) passes ``{}`` and the
    process environment is unreachable."""

    def test_sealed_render_cannot_read_the_process_environment(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setenv("SEALED_SECRET", "data/from_env.csv")
        data = {"type": "csv", "files": {"t": "{{ env_var('SEALED_SECRET') }}"}}

        live = parse_source_config(render_dbt_jinja_in_dict(data, env=os.environ))
        assert live.model_dump(by_alias=True)["files"]["t"] == "data/from_env.csv"
        with pytest.raises(ValueError, match="SEALED_SECRET"):
            render_dbt_jinja_in_dict(data, env={})
        supplied = parse_source_config(
            render_dbt_jinja_in_dict(data, env={"SEALED_SECRET": "data/given.csv"})
        )
        assert supplied.model_dump(by_alias=True)["files"]["t"] == "data/given.csv"


def test_unknown_source_suggests_the_data_file_with_that_stem(
    tmp_path: Path, local_project: Callable[..., FilesystemProject]
) -> None:
    from dbt_charts.core.diagnostics.base import DbtChartsError
    from dbt_charts.core.execute.source_resolver import DefaultSourceResolver

    (tmp_path / "cars.csv").write_text("a\n1\n")
    (tmp_path / "cars.duckdb").write_bytes(b"")
    (tmp_path / "data").mkdir()
    (tmp_path / "data" / "other.csv").write_text("a\n1\n")

    with pytest.raises(DbtChartsError) as exc:
        DefaultSourceResolver(local_project(tmp_path)).resolve(
            "cars", {}, ProjectSourcesConfig(sources={}), None
        )

    message = str(exc.value)
    assert "Did you mean `source: ./cars.csv`?" in message
    assert "./cars.csv, ./data/other.csv" in message
    assert "Did you mean the database file `cars.duckdb`?" in message
    assert "sources:\n  cars:\n    type: duckdb\n    path: cars.duckdb" in message


class TestLoadDeclaredSources:
    """The registry a verb that never connects reads: authored, not rendered."""

    @staticmethod
    def _project(tmp_path: Path, config: str) -> FilesystemProject:
        (tmp_path / "dbt_charts.yml").write_text(config)
        return FilesystemProject(tmp_path)

    def test_leaves_out_what_needs_the_environment(self, tmp_path: Path) -> None:
        project = self._project(
            tmp_path,
            """
sources:
  warehouse:
    type: bigquery
    project: "{{ env_var('DCT_TEST_NEVER_SET') }}"
    dataset: analytics
    cache:
      ttl: "{{ env_var('DCT_TEST_NEVER_SET', '1h') }}"
""",
        )
        assert load_declared_sources(project).sources["warehouse"] == {
            "type": "bigquery",
            "dataset": "analytics",
        }

    def test_renders_what_a_static_check_depends_on(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setenv("DCT_TEST_TARGET_PATH", "custom_target")
        project = self._project(
            tmp_path,
            """
sources:
  warehouse:
    type: "{{ 'dbt_profile' }}"
    target_path: "{{ env_var('DCT_TEST_TARGET_PATH') }}"
""",
        )
        assert load_declared_sources(project).sources["warehouse"] == {
            "type": "dbt_profile",
            "target_path": "custom_target",
        }

    def test_an_unset_target_path_fails_instead_of_guessing(
        self, tmp_path: Path
    ) -> None:
        project = self._project(
            tmp_path,
            """
sources:
  warehouse:
    type: dbt_profile
    target_path: "{{ env_var('DCT_TEST_NEVER_SET') }}"
""",
        )
        with pytest.raises(CompilationError, match="DCT_TEST_NEVER_SET"):
            load_declared_sources(project)

    def test_a_templated_entry_still_needs_a_known_type(self, tmp_path: Path) -> None:
        project = self._project(
            tmp_path,
            """
sources:
  warehouse:
    type: not_a_warehouse
    project: "{{ env_var('DCT_TEST_NEVER_SET') }}"
""",
        )
        with pytest.raises(CompilationError, match="not_a_warehouse"):
            load_declared_sources(project)

    @pytest.mark.parametrize("source_type", ["[a]", "{a: 1}", "5"])
    def test_a_templated_entry_with_a_malformed_type_is_reported(
        self, tmp_path: Path, source_type: str
    ) -> None:
        project = self._project(
            tmp_path,
            f"""
sources:
  warehouse:
    type: {source_type}
    project: "{{{{ env_var('DCT_TEST_NEVER_SET') }}}}"
""",
        )
        with pytest.raises(CompilationError, match="warehouse"):
            load_declared_sources(project)

    @pytest.mark.parametrize("bad_field", ["bogus_field: 1", "target_path: 5"])
    def test_a_malformed_dbt_profile_entry_is_reported(
        self, tmp_path: Path, bad_field: str
    ) -> None:
        project = self._project(
            tmp_path,
            f"""
sources:
  warehouse:
    type: dbt_profile
    profile: "{{{{ env_var('DCT_TEST_NEVER_SET') }}}}"
    {bad_field}
""",
        )
        with pytest.raises(CompilationError, match="warehouse"):
            load_declared_sources(project)

    def test_validates_an_entry_with_nothing_to_render(self, tmp_path: Path) -> None:
        project = self._project(
            tmp_path,
            """
sources:
  warehouse:
    type: not_a_warehouse
""",
        )
        with pytest.raises(CompilationError, match="warehouse"):
            load_declared_sources(project)

    def test_a_templated_entry_still_needs_a_type(self, tmp_path: Path) -> None:
        project = self._project(
            tmp_path,
            """
sources:
  warehouse:
    project: "{{ env_var('DCT_TEST_NEVER_SET') }}"
""",
        )
        with pytest.raises(CompilationError, match="warehouse"):
            load_declared_sources(project)

    def test_rejects_a_credential_literal_in_a_templated_entry(
        self, tmp_path: Path
    ) -> None:
        project = self._project(
            tmp_path,
            """
sources:
  warehouse:
    type: postgres
    host: "{{ env_var('DCT_TEST_NEVER_SET') }}"
    password: hunter2
""",
        )
        with pytest.raises(CompilationError):
            load_declared_sources(project)

    def test_a_dbt_project_gets_its_implicit_source(self, tmp_path: Path) -> None:
        (tmp_path / "dbt_project.yml").write_text("name: shop\nprofile: shop\n")
        declared = load_declared_sources(FilesystemProject(tmp_path))
        assert declared.implicit_source == "shop"
        assert declared.sources == {"shop": {"type": "dbt_profile"}}

    def test_the_implicit_source_takes_the_linked_dbt_projects_profile(
        self, tmp_path: Path
    ) -> None:
        package = tmp_path / "package"
        linked = package / "integration_tests"
        linked.mkdir(parents=True)
        (package / "dbt_project.yml").write_text("name: zendesk\n")
        (linked / "dbt_project.yml").write_text(
            "name: zendesk_integration_tests\nprofile: integration_tests\n"
        )
        project = FilesystemProject(package, dbt_root=linked)
        for declared in (load_declared_sources(project), load_project_sources(project)):
            assert declared.implicit_source == "integration_tests"
            assert declared.sources == {"integration_tests": {"type": "dbt_profile"}}


class TestSourcesDefaultRemoved:
    def test_sources_default_in_dbt_charts_yml_raises_error(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        """Step 1: sources.default in dbt_charts.yml raises a clear error, not silently honored."""
        (tmp_path / "dbt_charts.yml").write_text(
            "sources:\n"
            "  default: analytics\n"
            "  analytics:\n"
            "    type: duckdb\n"
            "    path: analytics.duckdb\n"
        )
        with pytest.raises(TypeError, match="sources.default is no longer supported"):
            load_project_sources(local_project(tmp_path))

    def test_sources_only_in_dbt_charts_yml_loads(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        """Step 3: sources authored in dbt_charts.yml load correctly with no _sources.yaml."""
        (tmp_path / "dbt_charts.yml").write_text(
            "sources:\n  analytics:\n    type: duckdb\n    path: analytics.duckdb\n"
        )
        sources = load_project_sources(local_project(tmp_path))
        assert "analytics" in sources.sources

    def test_sources_yaml_file_is_ignored(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        """Step 3: _sources.yaml is no longer loaded; only dbt_charts.yml sources are used."""
        (tmp_path / "_sources.yaml").write_text(
            "sources:\n  yaml_only_source:\n    type: duckdb\n    path: yaml.duckdb\n"
        )
        sources = load_project_sources(local_project(tmp_path))
        assert "yaml_only_source" not in sources.sources, (
            "_sources.yaml must not be loaded after removal of _sources.yaml support"
        )


class TestExecuteTimeSourceCodePropagation:
    def test_allowlisted_not_found_diagnostic_keeps_code_and_hints(
        self, local_project: Callable[..., FilesystemProject]
    ) -> None:
        """The Cloud-shaped path: AllowlistedSourceResolver raises
        ERR-SOURCE-NOT-FOUND with structured fields; handle_adapter_error must
        carry both onto the classified QueryError so its Diagnostic keeps the
        code AND its hint_generator gets the `source` field it requires.
        Forwarding the code without the fields made the hint call raise
        ``TypeError: suggest_close_source() missing 1 required positional
        argument: 'source'`` — extra fields are absorbed by its ``**_kwargs``,
        missing ones are not — failing the whole board render.
        """
        from dbt_charts.core.execute.env import build_exec_env
        from dbt_charts.core.execute.source_resolver import (
            AllowlistedSourceResolver,
        )
        from dbt_charts.core.query.normalized import SqlQuery

        registry = build_exec_env(
            local_project(Path.cwd()), resolver=AllowlistedSourceResolver()
        )
        result = run_query(
            registry,
            SqlQuery(sql="SELECT 1", source="warehouse_prod", limit=None),
            query_name="q",
        )
        assert not result.is_success
        assert result.error is not None
        assert result.error.code is not None
        assert result.error.code.code == "ERR-SOURCE-NOT-FOUND"
        assert result.error.fields["source"] == "warehouse_prod"

        # Mirrors Executor's own raise sites: stamp query_name onto the
        # already-built error, then build the Diagnostic from it.
        result.error.fields.setdefault("query_name", "q")
        diagnostic = result.error.to_diagnostic()
        assert diagnostic.code == "ERR-SOURCE-NOT-FOUND"
        assert "warehouse_prod" in diagnostic.message
        # Query attribution rides structurally, not as a message suffix:
        # from_code skips ExecutionError's " (query: q)" decoration, and
        # display_message() re-appends it from this field for CLI/SVG output.
        assert diagnostic.query == "q"


class TestExecutorResolvesProjectSources:
    """A query naming a source runs on the project's declared source of that name."""

    @staticmethod
    def _run(
        tmp_path: Path,
        local_project: Callable[..., FilesystemProject],
        source: str,
        board: str,
    ) -> Any:  # type-state: explicit_any — the executor under test
        from .._run import Run

        (tmp_path / "dbt_charts.yml").write_text(
            f"sources:\n  {source}:\n    type: duckdb\n    path: ':memory:'\n"
        )
        return Run(board, env=build_exec_env(local_project(tmp_path)))

    def test_a_string_source_resolves_to_the_declared_config(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        run = self._run(
            tmp_path,
            local_project,
            "test_db",
            "queries:\n  get_answer:\n    source: test_db\n    sql: SELECT 42 AS answer\n"
            "charts:\n  c:\n    query: get_answer\n    type: kpi\n    value: answer\n"
            "rows:\n  - c\n",
        )

        assert run.execute_query("get_answer") == [{"answer": 42}]

    def test_a_cte_query_runs_and_keeps_its_order(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        sql = (
            "      WITH p AS (\n        SELECT 'col1' AS name, 10 AS null_pct\n"
            "        UNION ALL\n        SELECT 'col2' AS name, 50 AS null_pct\n      )\n"
            "      SELECT * FROM p ORDER BY null_pct DESC\n"
        )
        run = self._run(
            tmp_path,
            local_project,
            "profiles",
            f"queries:\n  stats:\n    source: profiles\n    sql: |\n{sql}"
            "charts:\n  c:\n    query: stats\n    type: bar\n    x: name\n    y: null_pct\n"
            "rows:\n  - c\n",
        )

        assert run.execute_query("stats") == [
            {"name": "col2", "null_pct": 50},
            {"name": "col1", "null_pct": 10},
        ]

    def test_several_queries_share_one_source(
        self, tmp_path: Path, local_project: Callable[..., FilesystemProject]
    ) -> None:
        run = self._run(
            tmp_path,
            local_project,
            "db",
            "queries:\n  users:\n    source: db\n    sql: SELECT 1 AS id, 'Alice' AS name\n"
            "  orders:\n    source: db\n    sql: SELECT 1 AS user_id, 100 AS amount\n"
            "charts:\n  u:\n    query: users\n    type: table\n"
            "  o:\n    query: orders\n    type: table\nrows:\n  - u\n  - o\n",
        )

        assert run.execute_query("users") == [{"id": 1, "name": "Alice"}]
        assert run.execute_query("orders") == [{"user_id": 1, "amount": 100}]
