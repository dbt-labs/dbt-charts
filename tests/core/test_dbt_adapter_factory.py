"""Tests for the dbt adapter factory and public connections API.

TDD: these tests are written before implementation to drive the shape.
"""

import sys
from types import SimpleNamespace
from typing import Any
from unittest.mock import MagicMock

import pytest

from dbt_charts.core.execute.query_result import QueryDurationExceeded, RowFetchLimit
from dbt_charts.core.sources.models import DuckDBSourceConfig

LIMIT = RowFetchLimit(limit=10, ceiling_binding=False, max_bytes=10_000_000)


class TestBuildAdapter:
    """Tests for build_adapter(source_config) factory."""

    def test_duckdb_memory_returns_adapter(self) -> None:
        """build_adapter with duckdb :memory: returns a live adapter."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter({"type": "duckdb", "path": ":memory:"})
        with adapter.connection_named("test"):
            _, table = adapter.execute("SELECT 42 AS n", auto_begin=True, fetch=True)
        assert list(table.column_names) == ["n"]
        assert table.rows[0][0] == 42

    def test_unknown_type_raises_value_error(self) -> None:
        """Unknown adapter type raises ValueError immediately."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        with pytest.raises(ValueError, match="Unsupported"):
            build_adapter({"type": "oracle"})

    def test_missing_dbt_package_raises_adapter_not_installed(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        """Missing dbt adapter package raises the coded error naming the extra."""
        import sys

        from dbt_charts.core.diagnostics import ERR_ADAPTER_NOT_INSTALLED
        from dbt_charts.core.execute.backends.dbt_adapter_factory import (
            AdapterNotInstalledError,
            build_adapter,
        )

        monkeypatch.setitem(sys.modules, "dbt.adapters.postgres", None)

        with pytest.raises(AdapterNotInstalledError) as exc_info:
            build_adapter(
                {
                    "type": "postgres",
                    "host": "localhost",
                    "dbname": "testdb",
                    "user": "u",
                    "password": "p",
                    "port": 5432,
                }
            )
        assert exc_info.value.code is ERR_ADAPTER_NOT_INSTALLED
        assert "dbt-charts[postgresql]" in str(exc_info.value)


class TestImportAdapterModule:
    """import_adapter_module: the one place a missing adapter becomes an error."""

    @pytest.mark.parametrize(
        ("adapter_type", "module", "extra_spec"),
        [
            ("snowflake", "dbt.adapters.snowflake", "dbt-charts[snowflake]"),
            ("postgres", "dbt.adapters.postgres", "dbt-charts[postgresql]"),
            ("postgresql", "dbt.adapters.postgres", "dbt-charts[postgresql]"),
            ("BigQuery", "dbt.adapters.bigquery", "dbt-charts[bigquery]"),
        ],
    )
    def test_missing_adapter_names_the_extra(
        self,
        monkeypatch: pytest.MonkeyPatch,
        adapter_type: str,
        module: str,
        extra_spec: str,
    ) -> None:
        import sys

        from dbt_charts._install_hint import install_hint
        from dbt_charts.core.diagnostics import ERR_ADAPTER_NOT_INSTALLED
        from dbt_charts.core.execute.backends.dbt_adapter_factory import (
            AdapterNotInstalledError,
            import_adapter_module,
        )

        monkeypatch.setitem(sys.modules, module, None)
        with pytest.raises(AdapterNotInstalledError) as exc_info:
            import_adapter_module(adapter_type)
        assert exc_info.value.code is ERR_ADAPTER_NOT_INSTALLED
        assert extra_spec in str(exc_info.value)
        extra = extra_spec.removeprefix("dbt-charts[").removesuffix("]")
        assert install_hint(extra) in str(exc_info.value)

    def test_duckdb_names_a_plain_reinstall(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        """dbt-duckdb is a core dependency, so there is no extra to name."""
        import sys

        from dbt_charts._install_hint import install_hint
        from dbt_charts.core.execute.backends.dbt_adapter_factory import (
            AdapterNotInstalledError,
            import_adapter_module,
        )

        monkeypatch.setitem(sys.modules, "dbt.adapters.duckdb", None)
        with pytest.raises(AdapterNotInstalledError) as exc_info:
            import_adapter_module("duckdb")
        assert install_hint() in str(exc_info.value)
        assert "[" not in install_hint()

    def test_unsupported_type_raises_value_error(self) -> None:
        from dbt_charts.core.execute.backends.dbt_adapter_factory import (
            import_adapter_module,
        )

        with pytest.raises(ValueError, match="Unsupported adapter type 'oracle'"):
            import_adapter_module("oracle")

    def test_error_is_both_an_import_error_and_a_dbt_charts_error(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        """Both ImportError handlers and coded-error boundaries must catch it."""
        import sys

        from dbt_charts.core.diagnostics.base import DbtChartsError
        from dbt_charts.core.execute.backends.dbt_adapter_factory import (
            import_adapter_module,
        )

        monkeypatch.setitem(sys.modules, "dbt.adapters.snowflake", None)
        with pytest.raises(ImportError):
            import_adapter_module("snowflake")
        with pytest.raises(DbtChartsError):
            import_adapter_module("snowflake")

    def test_broken_dependency_of_installed_adapter_is_not_relabeled(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        """Installing the extra can't fix a driver that fails inside it."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import (
            AdapterNotInstalledError,
            import_adapter_module,
        )

        def _broken(_name: str) -> object:
            raise ModuleNotFoundError(
                "No module named 'snowflake.connector'", name="snowflake.connector"
            )

        monkeypatch.setattr("importlib.import_module", _broken)
        with pytest.raises(ModuleNotFoundError) as exc_info:
            import_adapter_module("snowflake")
        assert not isinstance(exc_info.value, AdapterNotInstalledError)

    @pytest.mark.parametrize(
        ("missing", "relabeled"),
        [
            ("dbt", True),
            ("dbt.adapters", True),
            ("dbt.adapters.snowflake", True),
            ("dbt.adapters.snow", False),
        ],
    )
    def test_only_the_adapter_or_its_parents_count_as_not_installed(
        self, monkeypatch: pytest.MonkeyPatch, missing: str, relabeled: bool
    ) -> None:
        from dbt_charts.core.execute.backends.dbt_adapter_factory import (
            AdapterNotInstalledError,
            import_adapter_module,
        )

        def _missing(_name: str) -> object:
            raise ModuleNotFoundError(f"No module named {missing!r}", name=missing)

        monkeypatch.setattr("importlib.import_module", _missing)
        with pytest.raises(ImportError) as exc_info:
            import_adapter_module("snowflake")
        assert isinstance(exc_info.value, AdapterNotInstalledError) is relabeled

    def test_every_named_extra_is_a_real_extra(self) -> None:
        """A typo'd extra would hand users an install command that installs nothing."""
        from importlib.metadata import metadata

        from dbt_charts.core.execute.backends.dbt_adapter_factory import (
            _ADAPTER_TYPE_MAP,
        )

        provided = set(metadata("dbt-charts").get_all("Provides-Extra") or [])
        named = {entry[3] for entry in _ADAPTER_TYPE_MAP.values()} - {None}
        assert named <= provided


class TestAthenaAdapter:
    """Athena wires through the generic dbt-athena seam (dbt-athena installed).

    Offline: adapter construction opens no socket — build_adapter with
    register_macros=False constructs the real AthenaAdapter and lets us assert
    on the credentials the factory selected, with no live cluster.
    """

    def test_map_entry_names_dbt_athena(self) -> None:
        from dbt_charts.core.execute.backends.dbt_adapter_factory import (
            _ADAPTER_TYPE_MAP,
        )

        assert _ADAPTER_TYPE_MAP["athena"] == (
            "dbt.adapters.athena",
            "AthenaAdapter",
            "AthenaCredentials",
            "athena",
        )

    def test_build_adapter_constructs_athena_credentials(self) -> None:
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter(
            {
                "type": "athena",
                "s3_staging_dir": "s3://my-bucket/staging/",
                "region_name": "us-east-1",
                "database": "awsdatacatalog",
                "schema": "analytics",
            },
            register_macros=False,
        )
        creds = adapter.config.credentials
        assert type(creds).__name__ == "AthenaCredentials"
        assert creds.type == "athena"
        assert creds.database == "awsdatacatalog"
        assert creds.schema == "analytics"

    def test_catalog_alias_addresses_the_athena_database(self) -> None:
        """`catalog` and `database` both name the Athena Glue catalog (dbt-athena alias)."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter(
            {
                "type": "athena",
                "s3_staging_dir": "s3://my-bucket/staging/",
                "region_name": "us-east-1",
                "catalog": "awsdatacatalog",
                "schema": "analytics",
            },
            register_macros=False,
        )
        assert adapter.config.credentials.database == "awsdatacatalog"


class TestTestConnection:
    """Tests for the public dct.connections.test_connection() API."""

    def test_duckdb_memory_succeeds(self) -> None:
        """test_connection with DuckDBSourceConfig :memory: returns (True, None)."""
        from dbt_charts.core.connections import test_connection

        assert test_connection(DuckDBSourceConfig(type="duckdb", path=":memory:")) == (
            True,
            None,
        )

    def test_bad_path_returns_a_classified_warehouse_probe_error(self) -> None:
        from dbt_charts.core.connections import WarehouseProbeError, test_connection

        success, exc = test_connection(
            DuckDBSourceConfig(
                type="duckdb",
                path="/nonexistent/path/that/cannot/be/created/db.duckdb",
            )
        )
        assert success is False
        assert isinstance(exc, WarehouseProbeError)
        assert str(exc)


class TestBigQueryMethodInference:
    """build_adapter injects the dbt-bigquery method field when absent."""

    def _make_fake_bq_module(self, received: dict):
        from types import SimpleNamespace

        class FakeCreds:
            _ALIASES: dict = {"project": "database", "dataset": "schema"}

            @classmethod
            def translate_aliases(cls, d: dict) -> dict:
                return {cls._ALIASES.get(k, k): v for k, v in d.items()}

            @classmethod
            def from_dict(cls, d: dict) -> "FakeCreds":
                received.update(d)
                return cls()

        class FakeAdapter:
            def __init__(self, cfg, _mp_ctx) -> None:
                self.config = cfg
                # build_adapter attaches the attribution query header here, the
                # same slot a real dbt adapter exposes.
                self.connections = SimpleNamespace()

        return SimpleNamespace(
            BigQueryAdapter=FakeAdapter, BigQueryCredentials=FakeCreds
        )

    def _patch_bq(self, monkeypatch, mod):
        import sys

        from dbt_charts.core.execute.backends import dbt_adapter_factory

        monkeypatch.setitem(sys.modules, "dbt.adapters.bigquery", mod)
        monkeypatch.setitem(
            dbt_adapter_factory._ADAPTER_TYPE_MAP,
            "bigquery",
            ("dbt.adapters.bigquery", "BigQueryAdapter", "BigQueryCredentials", None),
        )
        monkeypatch.setattr(
            dbt_adapter_factory, "_bootstrap_macros", lambda adapter, t: None
        )

    def test_no_keyfile_injects_oauth(self, monkeypatch) -> None:
        """build_adapter injects method='oauth' when no keyfile fields are present."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        received: dict = {}
        self._patch_bq(monkeypatch, self._make_fake_bq_module(received))
        build_adapter({"type": "bigquery", "project": "p", "dataset": "ds"})
        assert received.get("method") == "oauth"

    def test_keyfile_json_injects_service_account_json(self, monkeypatch) -> None:
        """build_adapter injects method='service-account-json' when keyfile_json set."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        received: dict = {}
        self._patch_bq(monkeypatch, self._make_fake_bq_module(received))
        build_adapter(
            {
                "type": "bigquery",
                "project": "p",
                "dataset": "ds",
                "keyfile_json": {"type": "service_account"},
            }
        )
        assert received.get("method") == "service-account-json"

    def test_keyfile_path_injects_service_account(self, monkeypatch) -> None:
        """build_adapter injects method='service-account' when keyfile path set."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        received: dict = {}
        self._patch_bq(monkeypatch, self._make_fake_bq_module(received))
        build_adapter(
            {
                "type": "bigquery",
                "project": "p",
                "dataset": "ds",
                "keyfile": "/creds/key.json",
            }
        )
        assert received.get("method") == "service-account"

    def test_explicit_method_not_overridden(self, monkeypatch) -> None:
        """build_adapter preserves an explicit method already in source_config."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        received: dict = {}
        self._patch_bq(monkeypatch, self._make_fake_bq_module(received))
        build_adapter(
            {"type": "bigquery", "project": "p", "dataset": "ds", "method": "oauth"}
        )
        assert received.get("method") == "oauth"

    def test_unset_execution_project_runs_jobs_in_the_source_project(self) -> None:
        """The compiled source dumps every unset optional as None, and dbt-bigquery
        defaults `execution_project` to `project` only when the key is absent — an
        explicit None ran every job in the ADC default project instead, so
        `dataset.table` resolved against the wrong project."""
        pytest.importorskip("dbt.adapters.bigquery")
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter
        from dbt_charts.core.sources.models import BigQuerySourceConfig

        source = BigQuerySourceConfig(
            type="bigquery", method="oauth", project="data-proj", dataset="ds"
        )
        adapter = build_adapter(source.model_dump(by_alias=True))
        assert adapter.config.credentials.execution_project == "data-proj"


class TestProfileAliases:
    """Profile-style keys are translated to canonical credentials fields."""

    def test_translates_profile_aliases_before_construction(self, monkeypatch) -> None:
        """build_adapter calls translate_aliases then from_dict.

        Credentials classes with _ALIASES (e.g. BigQuery's project→database)
        must be translated before construction; direct __init__ bypasses them.
        """
        import sys
        from types import SimpleNamespace

        from dbt_charts.core.execute.backends import dbt_adapter_factory
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        received: dict = {}

        class FakeCreds:
            _ALIASES: dict = {"project": "database", "dataset": "schema"}

            @classmethod
            def translate_aliases(cls, d: dict) -> dict:
                return {cls._ALIASES.get(k, k): v for k, v in d.items()}

            @classmethod
            def from_dict(cls, d: dict) -> "FakeCreds":
                received.update(d)
                return cls()

        class FakeAdapter:
            def __init__(self, cfg, _mp_ctx) -> None:
                self.config = cfg
                # build_adapter attaches the attribution query header here, the
                # same slot a real dbt adapter exposes.
                self.connections = SimpleNamespace()

        fake_mod = SimpleNamespace(FakeAdapter=FakeAdapter, FakeCreds=FakeCreds)
        monkeypatch.setitem(sys.modules, "dbt.adapters.fakewh", fake_mod)
        monkeypatch.setitem(
            dbt_adapter_factory._ADAPTER_TYPE_MAP,
            "fakewh",
            ("dbt.adapters.fakewh", "FakeAdapter", "FakeCreds", None),
        )
        # FakeAdapter doesn't implement dbt-core's macro API; this test only
        # exercises the credentials-translation path before adapter construction.
        monkeypatch.setattr(
            dbt_adapter_factory, "_bootstrap_macros", lambda adapter, adapter_type: None
        )

        build_adapter({"type": "fakewh", "project": "myproject", "dataset": "myds"})

        assert received.get("database") == "myproject"
        assert received.get("schema") == "myds"
        assert "project" not in received
        assert "dataset" not in received

    def test_tolerates_profile_level_keys_like_threads(self) -> None:
        """build_adapter silently drops profile-level keys (e.g. threads).

        threads is not a credentials field; ExtensibleDbtClassMixin.from_dict
        drops it rather than crashing.
        """
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        # Must not raise TypeError for unexpected keyword argument 'threads'
        build_adapter({"type": "duckdb", "path": ":memory:", "threads": 4})


class TestSchemaDefault:
    """build_adapter injects warehouse-conventional schema defaults when absent.

    dbt's Credentials base class requires both `database` and `schema` as str.
    dbt-charts' source config models define defaults (e.g. "PUBLIC" for Snowflake)
    but the registry stores raw dicts that bypass Pydantic.  build_adapter must
    inject the same defaults so schema-discovery commands work without requiring
    the user to know a schema upfront.
    """

    def _make_fake_snowflake_module(self, received: dict):
        from types import SimpleNamespace

        class FakeCreds:
            _ALIASES: dict = {}

            @classmethod
            def translate_aliases(cls, d: dict) -> dict:
                return dict(d)

            @classmethod
            def from_dict(cls, d: dict) -> "FakeCreds":
                received.update(d)
                return cls()

        class FakeAdapter:
            def __init__(self, cfg, _mp_ctx) -> None:
                self.config = cfg
                # build_adapter attaches the attribution query header here, the
                # same slot a real dbt adapter exposes.
                self.connections = SimpleNamespace()

        return SimpleNamespace(
            SnowflakeAdapter=FakeAdapter, SnowflakeCredentials=FakeCreds
        )

    def _patch_snowflake(self, monkeypatch, mod):
        import sys

        from dbt_charts.core.execute.backends import dbt_adapter_factory

        monkeypatch.setitem(sys.modules, "dbt.adapters.snowflake", mod)
        monkeypatch.setitem(
            dbt_adapter_factory._ADAPTER_TYPE_MAP,
            "snowflake",
            (
                "dbt.adapters.snowflake",
                "SnowflakeAdapter",
                "SnowflakeCredentials",
                None,
            ),
        )
        monkeypatch.setattr(
            dbt_adapter_factory, "_bootstrap_macros", lambda adapter, t: None
        )

    def test_snowflake_without_schema_injects_public(self, monkeypatch) -> None:
        """build_adapter injects schema='PUBLIC' for Snowflake when absent.

        Regression: schema introspection of <source> failed with
        'Field "schema" of type str is missing in SnowflakeCredentials instance'
        when the user's dbt_charts.yml omitted schema (reasonable — they are
        trying to discover what schemas exist).
        """
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        received: dict = {}
        self._patch_snowflake(monkeypatch, self._make_fake_snowflake_module(received))
        build_adapter(
            {
                "type": "snowflake",
                "account": "xy12345",
                "user": "me",
                "database": "MY_DB",
                "warehouse": "MY_WH",
                # schema intentionally absent
            }
        )
        assert received.get("schema") == "PUBLIC"

    def test_snowflake_explicit_schema_not_overridden(self, monkeypatch) -> None:
        """build_adapter preserves an explicit schema in the Snowflake source config."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        received: dict = {}
        self._patch_snowflake(monkeypatch, self._make_fake_snowflake_module(received))
        build_adapter(
            {
                "type": "snowflake",
                "account": "xy12345",
                "user": "me",
                "database": "MY_DB",
                "warehouse": "MY_WH",
                "schema": "ANALYTICS",
            }
        )
        assert received.get("schema") == "ANALYTICS"


class TestTempDirCleanup:
    """Temp target directories are cleaned up when the adapter is GC'd."""

    def test_target_dir_removed_after_gc(self, tmp_path) -> None:
        """build_adapter() temp dir is deleted when the adapter is GC'd.

        Regression: the old WeakKeyDictionary tracking only recorded the path
        but never wired up cleanup — the directory was orphaned on GC.
        """
        import gc
        from pathlib import Path

        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        db_path = str(tmp_path / "cleanup_test.duckdb")
        adapter = build_adapter({"type": "duckdb", "path": db_path})

        # Grab the target_path before we lose the reference
        target_path = Path(adapter.config.target_path)
        assert target_path.exists(), "target_path should exist immediately after build"

        del adapter
        gc.collect()

        assert not target_path.exists(), (
            f"Temp dir {target_path} was not cleaned up after adapter GC. "
            "weakref.finalize must be wired in build_adapter."
        )


class TestFactorySlotIsolation:
    """Two same-type build_adapter calls must not cross-resolve during introspection.

    build_adapter binds each adapter's macro context to the adapter that built it,
    so a second same-type build_adapter cannot clobber the first's schema
    introspection through dbt's type-keyed global FACTORY slot (the gthread
    cross-tenant leak).
    """

    def test_second_adapter_does_not_clobber_first_introspection(
        self, tmp_path
    ) -> None:
        """adapter_a.list_relations must read tenant A's catalog, not tenant B's.

        Two file-backed DuckDBs with distinct tables. Building B second makes B the
        last writer of the type-keyed FACTORY slot, so before the fix adapter_a's
        macro-dispatched introspection (the path ConnectionService.get_schema uses)
        resolves through that shared slot to adapter_b's connection — reading the
        wrong tenant, or crashing on a connection adapter_a never opened.
        """
        import duckdb
        from dbt.adapters.factory import FACTORY

        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        path_a = tmp_path / "a.duckdb"
        path_b = tmp_path / "b.duckdb"
        for path, table in ((path_a, "only_in_a"), (path_b, "only_in_b")):
            setup = duckdb.connect(str(path))
            setup.execute(f"CREATE TABLE {table} (n INTEGER)")
            setup.close()

        adapter_a = build_adapter({"type": "duckdb", "path": str(path_a)})
        adapter_b = build_adapter({"type": "duckdb", "path": str(path_b)})
        try:
            # DuckDB's list_relations filters on catalog name = the file stem.
            with adapter_a.connection_named("introspect_a"):
                rels_a = [r.identifier for r in adapter_a.list_relations("a", "main")]
            with adapter_b.connection_named("introspect_b"):
                rels_b = [r.identifier for r in adapter_b.list_relations("b", "main")]
            assert rels_a == ["only_in_a"]
            assert rels_b == ["only_in_b"]
        finally:
            # Defensive: if the fix regresses to a persistent slot write, drop it
            # so this process-global state does not leak into sibling tests.
            with FACTORY.lock:
                FACTORY.adapters.pop("duckdb", None)


class TestReadOnlyDuckDB:
    """read_only=True opens file-backed DuckDB without an exclusive write lock."""

    def test_read_only_coexists_with_existing_reader(self, tmp_path) -> None:
        """Regression: schema drill-down must not require exclusive lock (2026-05-06)."""
        import duckdb

        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        db_path = tmp_path / "warehouse.duckdb"
        setup = duckdb.connect(str(db_path))
        setup.execute("CREATE TABLE t (id INTEGER)")
        setup.execute("INSERT INTO t VALUES (1)")
        setup.close()

        ro_conn = duckdb.connect(
            str(db_path),
            read_only=True,
            config={"enable_external_access": False},
        )
        try:
            adapter = build_adapter(
                {"type": "duckdb", "path": str(db_path)}, read_only=True
            )
            with adapter.connection_named("dct_schema_list_relations"):
                _, table = adapter.execute(
                    "SELECT id FROM t", auto_begin=True, fetch=True
                )
            assert list(table.column_names) == ["id"]
            assert table.rows[0][0] == 1
        finally:
            ro_conn.close()

    def test_adapter_config_exposes_flags_dict(self) -> None:
        """Regression: Snowflake's list_relations_without_caching macro calls
        adapter.config.flags.get(...). The cfg SimpleNamespace must expose
        a flags dict so the macro can read optional paging config."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter({"type": "duckdb", "path": ":memory:"})
        flags = adapter.config.flags
        assert isinstance(flags, dict)
        # .get() must work and return the default for unknown keys
        assert flags.get("list_relations_per_page", 9999) == 9999
        assert flags.get("list_relations_page_limit", 42) == 42

    def test_duckdb_config_source_field_flows_to_dbt_creds(self, tmp_path) -> None:
        """Regression: LayeredSchemaResolver / dbt-charts-super-schema pass
        dbt-chart-shaped source configs (with `duckdb_config:`) to build_adapter.
        dbt-duckdb's creds class names the same field `config_options`. Without
        the rename, the value is dropped and the patched read-only initialize_db
        opens with the default `enable_external_access=False` — which conflicts
        with a sibling read-only connection opened with `enable_external_access=True`
        on the same file (the playground the dbt backend posture).
        """
        import duckdb

        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        db_path = tmp_path / "warehouse.duckdb"
        setup = duckdb.connect(str(db_path))
        setup.execute("CREATE TABLE t (id INTEGER)")
        setup.execute("INSERT INTO t VALUES (1)")
        setup.close()

        holder = duckdb.connect(
            str(db_path),
            read_only=True,
            config={"enable_external_access": True},
        )
        try:
            adapter = build_adapter(
                {
                    "type": "duckdb",
                    "path": str(db_path),
                    "duckdb_config": {"enable_external_access": True},
                },
                read_only=True,
            )
            with adapter.connection_named("dct_schema_inspect"):
                _, table = adapter.execute(
                    "SELECT id FROM t", auto_begin=True, fetch=True
                )
            assert list(table.column_names) == ["id"]
            assert table.rows[0][0] == 1
        finally:
            holder.close()


class TestQueryHeaderWiring:
    """The seam that makes attribution reach the warehouse at all.

    dbt-bigquery reads labels off `query_header` only when `query_comment.job_label`
    is set, and `_add_query_comment` is a no-op when `query_header` is None — so an
    adapter built without both silently sends unattributed queries.
    """

    def test_job_label_is_enabled(self) -> None:
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter({"type": "duckdb", "path": ":memory:"})
        assert adapter.config.query_comment.job_label is True

    def test_query_header_is_attached(self) -> None:
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter({"type": "duckdb", "path": ":memory:"})
        assert adapter.connections.query_header is not None

    def test_non_bigquery_emits_the_comment(self) -> None:
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter({"type": "duckdb", "path": ":memory:"})
        assert adapter.connections.query_header.add("SELECT 1").startswith("/*")

    def test_bigquery_leaves_the_sql_untouched(self, monkeypatch) -> None:
        """BigQuery takes labels only; a comment would change the query text its
        free result cache keys on."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        bq = TestBigQueryMethodInference()
        bq._patch_bq(monkeypatch, bq._make_fake_bq_module({}))
        adapter = build_adapter({"type": "bigquery", "project": "p", "dataset": "ds"})
        header = adapter.connections.query_header
        assert header.add("SELECT 1") == "SELECT 1"
        assert header.comment.query_comment  # labels still populated

    def test_databricks_keeps_its_header_after_the_manager_swap(self) -> None:
        """build_adapter replaces the Databricks connection manager wholesale, and a
        fresh manager starts with query_header=None — so attaching before the swap
        silently drops attribution for every Databricks query."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter(
            {
                "type": "databricks",
                "host": "tenant.cloud.databricks.com",
                "http_path": "/sql/1.0/warehouses/abc",
                "schema": "analytics",
                "token": "tok",
            },
            register_macros=False,
        )
        assert adapter.connections.query_header is not None


class TestNativeAttributionCredential:
    """The warehouse's own identity field is filled at connect — but never over an
    authored value, which may drive real monitoring or governance rules."""

    def _fake_snowflake(self, received: dict):
        from types import SimpleNamespace

        class FakeCreds:
            @classmethod
            def translate_aliases(cls, d: dict) -> dict:
                return d

            @classmethod
            def from_dict(cls, d: dict) -> "FakeCreds":
                received.update(d)
                return cls()

        class FakeAdapter:
            def __init__(self, cfg, _mp_ctx) -> None:
                self.config = cfg
                self.connections = SimpleNamespace()

        return SimpleNamespace(
            SnowflakeAdapter=FakeAdapter, SnowflakeCredentials=FakeCreds
        )

    def _patch(self, monkeypatch, mod):
        import sys

        from dbt_charts.core.execute.backends import dbt_adapter_factory

        monkeypatch.setitem(sys.modules, "dbt.adapters.snowflake", mod)
        monkeypatch.setitem(
            dbt_adapter_factory._ADAPTER_TYPE_MAP,
            "snowflake",
            (
                "dbt.adapters.snowflake",
                "SnowflakeAdapter",
                "SnowflakeCredentials",
                None,
            ),
        )
        monkeypatch.setattr(
            dbt_adapter_factory, "_bootstrap_macros", lambda adapter, t: None
        )

    def test_fills_an_unset_query_tag(self, monkeypatch) -> None:
        import json

        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        received: dict = {}
        self._patch(monkeypatch, self._fake_snowflake(received))
        build_adapter({"type": "snowflake", "account": "xy"})
        assert json.loads(received["query_tag"])["app"] == "dbt-charts"

    def test_leaves_an_authored_query_tag_alone(self, monkeypatch) -> None:
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        received: dict = {}
        self._patch(monkeypatch, self._fake_snowflake(received))
        build_adapter(
            {"type": "snowflake", "account": "xy", "query_tag": "cost-center-42"}
        )
        assert received["query_tag"] == "cost-center-42"

    def test_treats_an_explicit_none_as_unset(self, monkeypatch) -> None:
        """model_dump emits unset optional fields as None, not as missing keys."""
        import json

        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        received: dict = {}
        self._patch(monkeypatch, self._fake_snowflake(received))
        build_adapter({"type": "snowflake", "account": "xy", "query_tag": None})
        assert json.loads(received["query_tag"])["app"] == "dbt-charts"

    def test_a_compiled_postgres_source_reports_dbt_charts(self, monkeypatch) -> None:
        """The compiled path dumps every field, so application_name arrives as an
        explicit None rather than a missing key — this is the path that decides what
        pg_stat_activity actually shows, and it used to say "dbt"."""
        import sys
        from types import SimpleNamespace

        from dbt_charts.core.execute.backends import dbt_adapter_factory
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter
        from dbt_charts.core.sources.models import PostgresSourceConfig

        received: dict = {}

        class FakeCreds:
            @classmethod
            def translate_aliases(cls, d: dict) -> dict:
                return d

            @classmethod
            def from_dict(cls, d: dict) -> "FakeCreds":
                received.update(d)
                return cls()

        class FakeConnectionManager:
            """Postgres adapters get their connection manager swapped for one that
            opens in autocommit, so the stand-in has to expose the class to derive."""

            def __init__(self, _cfg, _mp_ctx) -> None:
                pass

        class FakeAdapter:
            ConnectionManager = FakeConnectionManager

            def __init__(self, cfg, _mp_ctx) -> None:
                self.config = cfg
                self.connections = SimpleNamespace()

        monkeypatch.setitem(
            sys.modules,
            "dbt.adapters.postgres",
            SimpleNamespace(PostgresAdapter=FakeAdapter, PostgresCredentials=FakeCreds),
        )
        monkeypatch.setattr(
            dbt_adapter_factory, "_bootstrap_macros", lambda adapter, t: None
        )
        source = PostgresSourceConfig(
            type="postgres", host="h", dbname="db", user="u", password="p"
        )
        build_adapter(source.model_dump(by_alias=True))
        assert received["application_name"] == "dbt-charts"

    def test_carries_no_authored_attribution(self, monkeypatch) -> None:
        """A pooled connection is shared by sources with different attribution, so a
        team on the credential would mislabel whichever source did not build it."""
        import json

        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        received: dict = {}
        self._patch(monkeypatch, self._fake_snowflake(received))
        build_adapter(
            {"type": "snowflake", "account": "xy", "attribution": {"team": "finance"}}
        )
        assert "team" not in json.loads(received["query_tag"])


class TestReadsOutsideATransaction:
    """No connection dbt-charts builds may sit in an open transaction between queries.

    psycopg2 opens one on the first statement unless the handle is in autocommit mode,
    and no read path ever commits — so a pooled connection stayed `idle in transaction`
    holding AccessShareLock on every table it had read, blocking the ACCESS EXCLUSIVE
    that a dbt table rebuild needs until the pool was closed.

    These drive the real dbt-postgres classes, not a stand-in for them: the first cut
    of this fix passed an `autocommit` credential, which every dbt-postgres before 1.11
    drops on the floor, and a mocked credentials class reported that as a pass.
    """

    def test_postgres_adapters_read_in_autocommit(self) -> None:
        """The real PostgresAdapter, so a rename of dbt's own connection-manager
        attribute surfaces here rather than at a customer's warehouse."""
        from dbt.adapters.postgres import PostgresAdapter

        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter
        from dbt_charts.core.execute.backends.postgres_connection_manager import (
            autocommit_connections,
        )

        adapter = build_adapter(
            {
                "type": "postgres",
                "host": "h",
                "port": 5432,
                "dbname": "db",
                "user": "u",
                "password": "p",
            },
            register_macros=False,
        )
        assert isinstance(
            adapter.connections,
            autocommit_connections(PostgresAdapter.ConnectionManager),
        )

    def test_opening_a_connection_puts_the_handle_in_autocommit(self) -> None:
        """dbt-postgres < 1.11 has no autocommit credential at all, so the guarantee
        has to hold at the driver handle rather than in the profile we hand dbt."""
        from types import SimpleNamespace

        from dbt_charts.core.execute.backends.postgres_connection_manager import (
            autocommit_connections,
        )

        calls: list[str] = []
        handle = SimpleNamespace(autocommit=False)
        handle.commit = lambda: calls.append("commit")
        handle.rollback = lambda: calls.append("rollback")

        class Base:
            @classmethod
            def open(cls, connection):
                return SimpleNamespace(handle=handle)

        result = autocommit_connections(Base).open(SimpleNamespace())

        assert result.handle.autocommit is True
        # `set role` at connect leaves a transaction psycopg2 will not switch out of,
        # and rolling it back reverts the connection to the login role — verified
        # against a live server, where a rollback here reported current_role as the
        # profile's user instead of its role.
        assert calls == ["commit"]

    def test_redshift_connects_in_autocommit_even_when_a_profile_says_otherwise(
        self,
    ) -> None:
        """Redshift is Postgres's fork and shares its lock model, but it reaches the
        driver through the credential rather than the handle: dbt-redshift only sets
        autocommit `if credentials.autocommit`. An authored `false` would pin
        AccessShareLock exactly the way the Postgres bug did, and on a read-only
        connection that is all it can do."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter(
            {
                "type": "redshift",
                "host": "h",
                "port": 5439,
                "dbname": "db",
                "user": "u",
                "password": "p",
                "autocommit": False,
            },
            register_macros=False,
        )
        assert adapter.config.credentials.autocommit is True

    def test_a_redshift_source_cannot_author_autocommit(self) -> None:
        """`autocommit` isn't in the authored surface at all: extra='forbid' rejects
        it outright rather than accepting a value that `build_adapter` then silently
        overrides. It has no `true` spelling either, since the field can't vary, so
        there is nothing for an author to configure."""
        from pydantic import ValidationError

        from dbt_charts.core.sources.models import RedshiftSourceConfig

        with pytest.raises(ValidationError):
            RedshiftSourceConfig(
                type="redshift",
                host="h",
                dbname="db",
                user="u",
                password="p",
                autocommit=False,
            )

        RedshiftSourceConfig(
            type="redshift", host="h", dbname="db", user="u", password="p"
        )


class TestClickHouseAdapter:
    """ClickHouse wires through the generic dbt-clickhouse seam (dbt-clickhouse installed).

    Offline: adapter construction opens no socket — dbt-clickhouse connects on
    the first connection_named/execute — so build_adapter with
    register_macros=False constructs the real ClickHouseAdapter and lets us
    assert on the credentials the factory selected, with no live server.
    """

    _SOURCE = {
        "type": "clickhouse",
        "host": "clickhouse.example.com",
        "port": 8443,
        "user": "reader",
        "password": "secret",
        "schema": "analytics",
        "secure": True,
    }

    def test_map_entry_names_dbt_clickhouse(self) -> None:
        from dbt_charts.core.execute.backends.dbt_adapter_factory import (
            _ADAPTER_TYPE_MAP,
        )

        assert _ADAPTER_TYPE_MAP["clickhouse"] == (
            "dbt.adapters.clickhouse",
            "ClickHouseAdapter",
            "ClickHouseCredentials",
            "clickhouse",
        )

    def test_build_adapter_selects_clickhouse_credentials(self) -> None:
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter(self._SOURCE, register_macros=False)
        creds = adapter.config.credentials
        assert type(creds).__name__ == "ClickHouseCredentials"
        assert creds.type == "clickhouse"
        assert creds.host == "clickhouse.example.com"
        assert creds.schema == "analytics"
        assert creds.secure is True

    def test_exchange_probe_is_off_by_default(self) -> None:
        """dbt-clickhouse's connect-time EXCHANGE TABLES probe creates and drops
        scratch tables — a write dbt charts never needs and a read-only grant
        refuses. Off unless the author asked for it."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter(self._SOURCE, register_macros=False)
        assert adapter.config.credentials.check_exchange is False

    def test_an_authored_exchange_probe_is_kept(self) -> None:
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter(
            {**self._SOURCE, "check_exchange": True}, register_macros=False
        )
        assert adapter.config.credentials.check_exchange is True

    def test_profile_extras_do_not_break_construction(self) -> None:
        """A dbt_profile target carries threads and the like; from_dict drops them."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter(
            {**self._SOURCE, "threads": 4, "driver": "http"}, register_macros=False
        )
        assert adapter.config.credentials.driver == "http"


class _FakeOdbcCursor:
    """Just enough of a pyodbc cursor for dbt-sqlserver's ``execute``."""

    def __init__(self, handle: "_FakeOdbcHandle") -> None:
        self._handle = handle
        self.description: list[tuple[str, ...]] | None = None
        self.rowcount = -1
        self._described: list[SimpleNamespace] | None = None

    def execute(self, sql: str, *params: str) -> None:
        if sql.startswith("EXEC sp_describe_first_result_set"):
            # The type-describe round trip is not a user query: not counted in
            # ``sent``, answers one hidden-free ``int`` column like ``description``.
            self._described = [SimpleNamespace(system_type_name="int", is_hidden=False)]
            return
        self._handle.sent.append(sql)
        if self._handle.closed:
            raise RuntimeError("Attempt to use a closed connection.")
        if "slow_table" in sql:
            raise sys.modules["pyodbc"].Error(
                "HYT00",
                "[HYT00] [Microsoft][ODBC Driver 18 for SQL Server]Query timeout "
                "expired (0) (SQLExecDirectW)",
            )
        if "no_such_col" in sql:
            raise RuntimeError("[42S22] Invalid column name 'no_such_col'. (207)")
        self.description = [("v", "int")]

    def fetchall(self) -> list[Any]:
        if self._described is not None:
            described, self._described = self._described, None
            return described
        return [(1,)]

    def fetchmany(self, size: int) -> list[tuple[int]]:
        return [(1,)][:size]

    def nextset(self) -> bool:
        return False

    def close(self) -> None:
        pass


class _FakeOdbcHandle:
    def __init__(self, sent: list[str]) -> None:
        self.sent = sent
        self.closed = False

    def cursor(self) -> _FakeOdbcCursor:
        return _FakeOdbcCursor(self)

    def close(self) -> None:
        self.closed = True

    def rollback(self) -> None:
        pass


class TestSQLServerAdapter:
    """SQL Server wires through the generic dbt-sqlserver seam (dbt-sqlserver installed).

    Offline: dbt-sqlserver opens the ODBC connection lazily, so build_adapter with
    register_macros=False constructs the real SQLServerAdapter and lets us assert
    on the credentials the factory selected, with no live server.
    """

    _SOURCE = {
        "type": "sqlserver",
        "host": "sql.example.com",
        "port": 1433,
        "database": "analytics",
        "schema": "dbo",
        "user": "reader",
        "password": "secret",
        "driver": "ODBC Driver 18 for SQL Server",
    }

    def test_map_entry_names_dbt_sqlserver(self) -> None:
        from dbt_charts.core.execute.backends.dbt_adapter_factory import (
            _ADAPTER_TYPE_MAP,
        )

        assert _ADAPTER_TYPE_MAP["sqlserver"] == (
            "dbt.adapters.sqlserver",
            "SQLServerAdapter",
            "SQLServerCredentials",
            "sqlserver",
        )

    def test_build_adapter_selects_sqlserver_credentials(self) -> None:
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter(self._SOURCE, register_macros=False)
        creds = adapter.config.credentials
        assert type(creds).__name__ == "SQLServerCredentials"
        assert creds.type == "sqlserver"
        assert creds.host == "sql.example.com"
        assert creds.database == "analytics"
        assert creds.UID == "reader"

    def test_profile_extras_do_not_break_construction(self) -> None:
        """A dbt_profile target carries threads and the like; from_dict drops them."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter({**self._SOURCE, "threads": 4}, register_macros=False)
        assert adapter.config.credentials.host == "sql.example.com"

    def test_dbt_events_stay_off_stdout(
        self, capfd: pytest.CaptureFixture[str]
    ) -> None:
        """dbt writes its events to stdout, which breaks `dct query --json`."""
        from dbt_common.events.functions import fire_event
        from dbt_common.events.types import Note

        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        build_adapter(self._SOURCE, register_macros=False)
        capfd.readouterr()
        fire_event(Note(msg="dbt-event-probe"))
        captured = capfd.readouterr()
        assert captured.out == ""
        assert "dbt-event-probe" in captured.err

    def test_stderr_routing_leaves_foreign_handlers_alone(self) -> None:
        """Only dbt's own console handler moves to stderr."""
        import io
        import logging

        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        class _ForeignHandler(logging.StreamHandler):
            pass

        # dbt clears this logger's handlers when it is first imported.
        build_adapter(self._SOURCE, register_macros=False)
        stream = io.StringIO()
        foreign = _ForeignHandler(stream)
        dbt_logger = logging.getLogger("stdout_log")
        dbt_logger.addHandler(foreign)
        try:
            build_adapter(self._SOURCE, register_macros=False)
        finally:
            dbt_logger.removeHandler(foreign)
        assert foreign.stream is stream

    def test_a_rejected_query_is_sent_once(self) -> None:
        """dbt-sqlserver releases the connection on any database error. The
        pool must still read the rejection as a rejection, not a dead session."""
        from unittest.mock import patch

        from dbt.adapters.contracts.connection import ConnectionState
        from dbt.adapters.sqlserver.sqlserver_connections import (
            SQLServerConnectionManager,
        )

        from dbt_charts.core.execute.backends.dbt_core import _SourcePool

        sent: list[str] = []

        def _open(cls: type, connection: object) -> object:
            connection.handle = _FakeOdbcHandle(sent)  # type: ignore[attr-defined]
            connection.state = ConnectionState.OPEN  # type: ignore[attr-defined]
            return connection

        with patch.object(SQLServerConnectionManager, "open", classmethod(_open)):
            pool = _SourcePool(self._SOURCE, max_workers=1, timeout_seconds=120)
            with pytest.raises(Exception, match="Invalid column name"):
                pool.execute(
                    "SELECT no_such_col FROM t",
                    setup_sql=None,
                    time_zone="UTC",
                    limit=LIMIT,
                )
            # The rebuilt connection serves the next query.
            table = pool.execute(
                "SELECT 1", setup_sql=None, time_zone="UTC", limit=LIMIT
            )
            pool.close()

        assert sum("no_such_col" in s for s in sent) == 1
        assert table.rows[0][0] == 1

    @pytest.mark.usefixtures("fake_pyodbc")
    def test_the_query_after_a_timeout_runs(self) -> None:
        """A timeout releases the connection too, so the next query on the
        worker must not fail on the closed handle and read as a rejection."""
        from unittest.mock import patch

        from dbt.adapters.contracts.connection import ConnectionState
        from dbt.adapters.sqlserver.sqlserver_connections import (
            SQLServerConnectionManager,
        )

        from dbt_charts.core.execute.backends.dbt_core import (
            _SourcePool,
        )

        sent: list[str] = []

        def _open(cls: type, connection: object) -> object:
            connection.handle = _FakeOdbcHandle(sent)  # type: ignore[attr-defined]
            connection.state = ConnectionState.OPEN  # type: ignore[attr-defined]
            return connection

        with patch.object(SQLServerConnectionManager, "open", classmethod(_open)):
            pool = _SourcePool(self._SOURCE, max_workers=1, timeout_seconds=2)
            with pytest.raises(QueryDurationExceeded):
                pool.execute(
                    "SELECT * FROM slow_table",
                    setup_sql=None,
                    time_zone="UTC",
                    limit=LIMIT,
                )
            table = pool.execute(
                "SELECT 1", setup_sql=None, time_zone="UTC", limit=LIMIT
            )
            pool.close()

        assert sum("slow_table" in s for s in sent) == 1
        assert table.rows[0][0] == 1


class TestDatabricksAdapter:
    """Databricks wires through the generic dbt-databricks seam.

    Offline: adapter construction opens no socket (dbt-databricks connects lazily
    on first use), so build_adapter with register_macros=False constructs the real
    DbtChartsDatabricksAdapter and lets us assert on the credentials the factory
    selected, with no live warehouse.
    """

    _SOURCE = {
        "type": "databricks",
        "host": "tenant.cloud.databricks.com",
        "http_path": "/sql/1.0/warehouses/abc",
        "catalog": "main",
        "schema": "analytics",
        "token": "tok",
    }

    def test_catalog_translates_to_the_database_field(self) -> None:
        """dbt-databricks' _ALIASES maps catalog -> database; DatabricksCredentials
        has no 'catalog' attribute of its own."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter(self._SOURCE, register_macros=False)
        creds = adapter.config.credentials
        assert type(creds).__name__ == "DatabricksCredentials"
        assert creds.database == "main"
        assert creds.host == "tenant.cloud.databricks.com"
        assert creds.http_path == "/sql/1.0/warehouses/abc"
        assert creds.token == "tok"

    _M2M_SOURCE = {
        **_SOURCE,
        "token": None,
        "client_id": "sp-app-id",
        "client_secret": "dose-issued-by-databricks",
    }

    def test_m2m_set_maps_to_dbt_databricks_oauth(self) -> None:
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter(self._M2M_SOURCE, register_macros=False)
        creds = adapter.config.credentials
        assert creds.auth_type == "oauth"
        assert creds.client_id == "sp-app-id"
        assert creds.client_secret == "dose-issued-by-databricks"
        assert creds.token is None

    def test_databricks_issued_secret_authenticates_with_oauth_m2m_first(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        """dbt-databricks tries legacy Azure auth first unless the secret starts with
        `dose`, the prefix Databricks puts on every OAuth secret it issues."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        config_cls = MagicMock()
        monkeypatch.setattr("dbt.adapters.databricks.credentials.Config", config_cls)

        adapter = build_adapter(self._M2M_SOURCE, register_macros=False)
        adapter.config.credentials.authenticate()._ensure_config()

        config_cls.assert_called_once_with(
            host="tenant.cloud.databricks.com",
            client_id="sp-app-id",
            client_secret="dose-issued-by-databricks",
            auth_type="oauth-m2m",
        )

    def test_socket_timeout_folds_into_connection_parameters(self) -> None:
        """dbt charts' own socket_timeout field has no top-level dbt-databricks
        counterpart — it must land under connection_parameters._socket_timeout,
        the field dbt-databricks' driver actually reads."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter(
            {**self._SOURCE, "socket_timeout": 5}, register_macros=False
        )
        params = adapter.config.credentials.connection_parameters
        assert params["_socket_timeout"] == 5
        assert "_retry_stop_after_attempts_duration" not in params

    def test_connect_timeout_bounds_the_session_open_retry_budget(self) -> None:
        """connect_timeout is the budget for a connection attempt that keeps
        retrying while the warehouse starts; it never reaches dbt-databricks,
        where the field means the sleep between retries."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter(
            {**self._SOURCE, "connect_timeout": 15, "socket_timeout": 7},
            register_macros=False,
        )
        creds = adapter.config.credentials
        assert creds.connection_parameters["_retry_stop_after_attempts_duration"] == 15
        assert creds.connection_parameters["_socket_timeout"] == 7
        assert creds.connect_timeout is None

    def test_connect_timeout_leaves_room_for_a_session_open_retry(
        self, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        """A 15s connect budget must fit at least one driver retry wait."""
        from databricks.sql.auth.retry import DatabricksRetryPolicy

        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        params = build_adapter(
            {**self._SOURCE, "connect_timeout": 15}, register_macros=False
        ).config.credentials.connection_parameters
        policy = DatabricksRetryPolicy(
            delay_min=1,
            delay_max=params["_retry_delay_max"],
            stop_after_attempts_count=params["_retry_stop_after_attempts_count"],
            stop_after_attempts_duration=params["_retry_stop_after_attempts_duration"],
            delay_default=5,
            force_dangerous_codes=[],
        )
        monkeypatch.setattr("databricks.sql.auth.retry.time.sleep", lambda _: None)
        policy.start_retry_timer()
        unavailable = MagicMock(status=503)
        unavailable.headers.get.return_value = None

        assert policy.sleep_for_retry(unavailable)

    def test_without_connect_timeout_the_retry_wait_is_dbt_databricks_own(
        self,
    ) -> None:
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        params = build_adapter(
            self._SOURCE, register_macros=False
        ).config.credentials.connection_parameters
        assert params["_retry_delay_max"] == 60

    def test_no_socket_timeout_leaves_driver_default(self) -> None:
        """With no socket_timeout supplied, dbt charts injects nothing; the
        600 seen here is dbt-databricks' own __post_init__ default."""
        from dbt_charts.core.execute.backends.dbt_adapter_factory import build_adapter

        adapter = build_adapter(self._SOURCE, register_macros=False)
        assert (
            adapter.config.credentials.connection_parameters["_socket_timeout"] == 600
        )
