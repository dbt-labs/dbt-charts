"""Semantic SQL on a source with a `metricflow:` bundle compiles in process, no Trino.

The bundle is MetricFlow's v1 fragment format; `metricflow-sql` compiles `AGG()`
and relationship paths to the warehouse dialect, and the source's own driver runs
the result. A query that reads none of the bundle's datasets or constellations is
untouched.
"""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import textwrap
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

import duckdb
import pytest
import sqlglot
import yaml
from pydantic import ValidationError

from dbt_charts.agent_api.query import execute_query
from dbt_charts.agent_api.semantics import describe_semantics, semantic_diagnostics
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.diagnostics.execution import ExecutionError, QueryError
from dbt_charts.core.execute import metricflow
from dbt_charts.core.execute.compose import semantic_layer
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.execute.metricflow import SemanticLayer
from dbt_charts.core.execute.plan import plan
from dbt_charts.core.execute.plan_sources import resolve_query_source
from dbt_charts.core.execute.run import run_query
from dbt_charts.core.execute.semantic_bundle import SemanticDataset
from dbt_charts.core.query.normalized import SqlQuery
from dbt_charts.core.sources.models import (
    CsvSourceConfig,
    DbtProfileSourceConfig,
    DuckDBSourceConfig,
    MetricFlowConfig,
)

from ..._run import Run

FRAGMENT = """\
schema_version: v1
bundle: shop
generation_meta: {}
dialect: duckdb
datasets:
- name: accounts
  source:
    location: warehouse.main.accounts
    columns:
    - {name: id, datatype: VARCHAR}
    - {name: industry, datatype: VARCHAR}
  key: [id]
- name: invoices
  source:
    location: warehouse.main.invoices
    columns:
    - {name: id, datatype: VARCHAR}
    - {name: account_id, datatype: VARCHAR}
    - {name: total, datatype: DOUBLE}
    - {name: created_at, datatype: TIMESTAMP}
  key: [id]
  calculations:
  - {name: invoiced_total, expr: SUM(total)}
  - {name: invoice_count, expr: COUNT(*)}
  relationships:
  - name: account
    target: account
    key: [{name: id, expr: account_id}]
- name: charges
  source:
    location: warehouse.main.charges
    columns:
    - {name: id, datatype: VARCHAR}
    - {name: account_id, datatype: VARCHAR}
    - {name: amount, datatype: DOUBLE}
    - {name: created_at, datatype: TIMESTAMP}
  key: [id]
  calculations:
  - {name: charged_amount, expr: SUM(amount)}
  relationships:
  - name: account
    target: account
    key: [{name: id, expr: account_id}]
entities:
- name: account
  key: [{name: id, datatype: VARCHAR}]
  sources: [{dataset: accounts, on: id = :id}]
  attributes:
  - {name: industry, expr: accounts.industry}
constellations:
- name: billing
  roles:
  - {name: account, datatype: REF(account)}
  - {name: month, datatype: TIMESTAMP}
  metrics:
  - {name: invoiced_total, expr: AGG(invoices.invoiced_total)}
  - {name: charged_amount, expr: AGG(charges.charged_amount)}
  facts:
  - dataset: invoices
    roles:
    - {name: account, expr: account}
    - {name: month, expr: "DATE_TRUNC('month', created_at)"}
  - dataset: charges
    roles:
    - {name: account, expr: account}
    - {name: month, expr: "DATE_TRUNC('month', created_at)"}
"""

_VARIABLES = """\
variables:
  since:
    input: select
    default: '2026-02-01'
    options:
      static: ['2026-01-01', '2026-02-01']
"""


REQUIRED = {"path": "semantics", "required": True}


def _project(
    tmp_path: Path, metricflow: str | dict[str, Any] | None = "semantics"
) -> FilesystemProject:
    con = duckdb.connect(str(tmp_path / "warehouse.duckdb"))
    con.execute("CREATE TABLE accounts (id VARCHAR, industry VARCHAR)")
    con.execute("INSERT INTO accounts VALUES ('a1', 'retail'), ('a2', 'media')")
    con.execute(
        "CREATE TABLE invoices "
        "(id VARCHAR, account_id VARCHAR, total DOUBLE, created_at TIMESTAMP)"
    )
    con.execute(
        "INSERT INTO invoices VALUES ('i1', 'a1', 100, '2026-01-05'), "
        "('i2', 'a1', 50, '2026-02-05'), ('i3', 'a2', 10, '2026-02-10')"
    )
    con.execute(
        "CREATE TABLE charges "
        "(id VARCHAR, account_id VARCHAR, amount DOUBLE, created_at TIMESTAMP)"
    )
    con.execute(
        "INSERT INTO charges VALUES ('c1', 'a1', 120, '2026-01-06'), "
        "('c2', 'a2', 5, '2026-02-11')"
    )
    con.execute("CREATE TABLE raw_events (id INTEGER)")
    con.execute("INSERT INTO raw_events VALUES (1), (2), (3)")
    con.close()
    (tmp_path / "semantics").mkdir()
    (tmp_path / "semantics" / "fragment.yaml").write_text(FRAGMENT)
    (tmp_path / "empty").mkdir()
    source: dict[str, Any] = {"type": "duckdb", "path": "warehouse.duckdb"}
    if metricflow is not None:
        source["metricflow"] = metricflow
    (tmp_path / "dbt_charts.yml").write_text(
        yaml.safe_dump({"sources": {"db": source}})
    )
    return FilesystemProject(tmp_path)


def _board(sql: str) -> str:
    """A board whose one query, `q`, is `sql`."""
    return _VARIABLES + (
        "queries:\n  q:\n    type: sql\n    source: db\n    sql: |\n"
        f"{textwrap.indent(sql, '      ')}\n"
        "charts:\n  c:\n    type: table\n    query: q\nrows:\n  - c\n"
    )


def _run(
    project: FilesystemProject, sql: str, variables: dict[str, Any] | None = None
) -> list[dict[str, Any]]:
    """Run `sql` as a board query named `q`."""
    run = Run(_board(sql), env=build_exec_env(project), variables=variables)
    return run.execute_query("q", variables)


def _failure(
    project: FilesystemProject, sql: str, variables: dict[str, Any] | None = None
) -> QueryError:
    with pytest.raises(QueryError) as raised:
        _run(project, sql, variables)
    return raised.value


def _table(rows: list[dict[str, Any]]) -> list[tuple[Any, ...]]:
    return sorted((tuple(row.values()) for row in rows), key=repr)


def _rows(result: Any) -> list[tuple[Any, ...]]:
    assert result.error is None, result.error
    return sorted((tuple(row.values()) for row in result.data), key=repr)


needs_metricflow = pytest.mark.skipif(
    importlib.util.find_spec("metricflow_sql") is None,
    reason="metricflow-sql is not installed",
)


@needs_metricflow
def test_dataset_query_compiles_and_runs(tmp_path: Path) -> None:
    rows = _table(
        _run(
            _project(tmp_path),
            "SELECT account.industry AS industry, AGG(invoiced_total) AS total\n"
            "FROM invoices GROUP BY 1",
        )
    )
    assert rows == [("media", 10.0), ("retail", 150.0)]


@needs_metricflow
def test_scalar_subquery_keeps_a_sibling_cte_used_by_the_outer_join(
    tmp_path: Path,
) -> None:
    rows = _run(
        _project(tmp_path, metricflow=REQUIRED),
        """
        WITH bounds AS (
            SELECT MIN(total) AS minimum FROM invoices
        ), repeat_buyers AS (
            SELECT account_id FROM invoices GROUP BY 1 HAVING COUNT(*) > 1
        )
        SELECT COUNT(*) AS accounts,
               (SELECT COUNT(*) FROM invoices, bounds
                WHERE total >= bounds.minimum) AS invoices,
               COUNT(repeat_buyers.account_id) AS repeat_accounts
        FROM accounts
        LEFT JOIN repeat_buyers ON repeat_buyers.account_id = accounts.id
        """,
    )
    assert rows == [{"accounts": 2, "invoices": 3, "repeat_accounts": 1}]


@needs_metricflow
def test_plain_query_on_a_semantic_source_is_untouched(tmp_path: Path) -> None:
    rows = _table(_run(_project(tmp_path), "SELECT COUNT(*) AS n FROM raw_events"))
    assert rows == [(3,)]


@needs_metricflow
def test_variables_bind_once_per_branch_of_a_constellation(tmp_path: Path) -> None:
    """A constellation copies the WHERE into every dataset branch; each copy binds."""
    rows = _table(
        _run(
            _project(tmp_path),
            "SELECT account.industry AS industry, AGG(invoiced_total) AS invoiced,\n"
            "  AGG(charged_amount) AS charged\n"
            "FROM billing WHERE month >= '{{ since }}' GROUP BY 1",
            {"since": "2026-02-01"},
        )
    )
    assert rows == [("media", 10.0, 5.0), ("retail", 50.0, None)]


@needs_metricflow
def test_variable_in_a_dataset_query_binds(tmp_path: Path) -> None:
    rows = _table(
        _run(
            _project(tmp_path),
            "SELECT AGG(invoice_count) AS n FROM invoices WHERE created_at >= '{{ since }}'",
            {"since": "2026-02-01"},
        )
    )
    assert rows == [(2,)]


@needs_metricflow
def test_ad_hoc_sql_without_a_board_compiles(tmp_path: Path) -> None:
    registry = build_exec_env(_project(tmp_path))
    result = run_query(
        registry,
        SqlQuery(sql="SELECT AGG(invoiced_total) AS total FROM invoices", source="db"),
    )
    assert _rows(result) == [(160.0,)]


@needs_metricflow
def test_unknown_attribute_is_a_named_error(tmp_path: Path) -> None:
    error = _failure(
        _project(tmp_path),
        "SELECT account.region, AGG(invoiced_total) FROM invoices GROUP BY 1",
    )
    assert error.code.code == "ERR-METRICFLOW-COMPILE-FAILED"
    assert "region" in str(error)


@needs_metricflow
def test_a_table_outside_the_bundle_beside_a_dataset_fails_loudly(
    tmp_path: Path,
) -> None:
    error = _failure(
        _project(tmp_path),
        "SELECT AGG(invoiced_total) FROM invoices JOIN raw_events ON TRUE",
    )
    assert error.code.code == "ERR-METRICFLOW-COMPILE-FAILED"
    assert "raw_events" in str(error)


@needs_metricflow
def test_bundle_without_fragments_is_a_named_error(tmp_path: Path) -> None:
    error = _failure(
        _project(tmp_path, metricflow="empty"),
        "SELECT AGG(invoiced_total) FROM invoices",
    )
    assert error.code.code == "ERR-METRICFLOW-BUNDLE-INVALID"
    assert "empty" in str(error)


def test_a_bundle_path_outside_the_project_is_a_named_error(tmp_path: Path) -> None:
    (tmp_path / "elsewhere").mkdir()
    (tmp_path / "elsewhere" / "fragment.yaml").write_text(FRAGMENT)
    project = _project(tmp_path)
    (tmp_path / "dbt_charts.yml").write_text(
        yaml.safe_dump(
            {
                "sources": {
                    "db": {
                        "type": "duckdb",
                        "path": "warehouse.duckdb",
                        "metricflow": "../elsewhere",
                    }
                }
            }
        )
    )
    error = _failure(project, "SELECT AGG(invoiced_total) FROM invoices")
    assert error.code.code == "ERR-METRICFLOW-BUNDLE-INVALID"
    assert "../elsewhere" in str(error)


def test_missing_library_is_a_named_error(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setitem(sys.modules, "metricflow_sql", None)
    error = _failure(_project(tmp_path), "SELECT AGG(invoiced_total) FROM invoices")
    assert error.code.code == "ERR-METRICFLOW-NOT-INSTALLED"
    assert "metricflow-sql" in str(error)


def test_source_without_a_bundle_never_loads_the_library(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setitem(sys.modules, "metricflow_sql", None)
    rows = _table(
        _run(
            _project(tmp_path, metricflow=None), "SELECT COUNT(*) AS n FROM raw_events"
        )
    )
    assert rows == [(3,)]


@pytest.fixture
def registry_builds(monkeypatch: pytest.MonkeyPatch) -> list[Any]:
    """Every MetricFlow registry built while the test runs."""
    from metricflow_sql.registry import memory

    built: list[Any] = []

    class CountingRegistry(memory.InMemoryRegistry):
        def __init__(self, *args: Any, **kwargs: Any) -> None:
            super().__init__(*args, **kwargs)
            built.append(self)

    monkeypatch.setattr(memory, "InMemoryRegistry", CountingRegistry)
    return built


def _edit_bundle(tmp_path: Path, version: int) -> None:
    (tmp_path / "semantics" / "fragment.yaml").write_text(
        FRAGMENT.replace("name: invoice_count", f"name: invoice_rows_{version}")
    )


@needs_metricflow
def test_the_layer_is_reused_while_the_bundle_is_unchanged(
    tmp_path: Path, registry_builds: list[Any]
) -> None:
    project = _project(tmp_path)

    def layer() -> Any:
        registry = build_exec_env(project)
        source = resolve_query_source(
            SqlQuery(sql="SELECT 1", source="db"),
            sources=registry.sources,
            resolver=registry.resolver,
            dbt_context=registry.dbt_context,
            board_sources={},
        )
        assert source is not None
        return semantic_layer(registry.project, source)

    first = layer()
    assert layer() is first
    assert len(registry_builds) == 1
    _edit_bundle(tmp_path, 1)
    assert layer() is not first
    assert len(registry_builds) == 2


@needs_metricflow
def test_every_agent_call_shares_one_load_of_an_unchanged_bundle(
    tmp_path: Path, registry_builds: list[Any]
) -> None:
    project = _project(tmp_path)

    describe_semantics(project, "db")
    describe_semantics(project, "db")
    semantic_diagnostics(project, "SELECT 1", "db", None)

    assert len(registry_builds) == 1


@needs_metricflow
def test_an_edit_to_the_bundle_reaches_the_next_describe(tmp_path: Path) -> None:
    project = _project(tmp_path)

    def calculations() -> set[str]:
        invoices = describe_semantics(project, "db", name="invoices")
        assert isinstance(invoices, SemanticDataset)
        return {c.name for c in invoices.calculations}

    assert "invoice_count" in calculations()
    _edit_bundle(tmp_path, 1)
    assert "invoice_rows_1" in calculations()
    assert "invoice_count" not in calculations()


@needs_metricflow
def test_the_same_files_in_another_project_share_the_layer(
    tmp_path: Path, registry_builds: list[Any]
) -> None:
    first_root, second_root = tmp_path / "first", tmp_path / "second"
    first_root.mkdir()
    second_root.mkdir()
    declared = MetricFlowConfig(path="semantics")

    first = SemanticLayer.load(_project(first_root), declared)
    second = SemanticLayer.load(_project(second_root), declared)

    assert second is first
    assert len(registry_builds) == 1


@needs_metricflow
def test_shared_files_keep_the_required_flag_each_declaration_sets(
    tmp_path: Path,
) -> None:
    project = _project(tmp_path)

    optional = SemanticLayer.load(project, MetricFlowConfig(path="semantics"))
    required = SemanticLayer.load(
        project, MetricFlowConfig(path="semantics", required=True)
    )

    assert (optional.required, required.required) == (False, True)


@needs_metricflow
def test_only_the_most_recently_used_layers_are_kept(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(metricflow, "_LAYER_CACHE_SIZE", 2)
    project = _project(tmp_path)
    declared = MetricFlowConfig(path="semantics")

    def load(version: int) -> SemanticLayer:
        _edit_bundle(tmp_path, version)
        return SemanticLayer.load(project, declared)

    oldest, middle, newest = load(1), load(2), load(3)

    assert load(3) is newest
    assert load(2) is middle
    assert load(1) is not oldest


@pytest.fixture
def decode_overlaps(monkeypatch: pytest.MonkeyPatch) -> list[int]:
    """Concurrent bundle decodes seen while the test runs: one entry per decode,
    the number of decodes in flight when it began."""

    from metricflow_sql.schemas import bundle

    inflight = 0
    guard = threading.Lock()
    seen: list[int] = []
    real = bundle.bundle_dialect

    def slow_decode(*args: Any, **kwargs: Any) -> Any:
        nonlocal inflight
        with guard:
            inflight += 1
            seen.append(inflight)
        try:
            time.sleep(0.05)
            return real(*args, **kwargs)
        finally:
            with guard:
                inflight -= 1

    monkeypatch.setattr(bundle, "bundle_dialect", slow_decode)
    return seen


def _load_together(
    project: FilesystemProject, declared: list[MetricFlowConfig]
) -> list[SemanticLayer]:
    barrier = threading.Barrier(len(declared))

    def load(config: MetricFlowConfig) -> SemanticLayer:
        barrier.wait()
        return SemanticLayer.load(project, config)

    with ThreadPoolExecutor(len(declared)) as pool:
        return list(pool.map(load, declared))


@needs_metricflow
def test_concurrent_loads_of_one_bundle_build_it_once(
    tmp_path: Path, registry_builds: list[Any], decode_overlaps: list[int]
) -> None:
    project = _project(tmp_path)

    layers = _load_together(project, [MetricFlowConfig(path="semantics")] * 4)

    assert len(registry_builds) == 1
    assert max(decode_overlaps) == 1
    assert all(layer is layers[0] for layer in layers)


@needs_metricflow
def test_concurrent_loads_of_different_bundles_never_decode_together(
    tmp_path: Path, decode_overlaps: list[int]
) -> None:
    project = _project(tmp_path)
    other = tmp_path / "other"
    other.mkdir()
    (other / "fragment.yaml").write_text(
        FRAGMENT.replace("bundle: shop", "bundle: shop2")
    )

    layers = _load_together(
        project, [MetricFlowConfig(path="semantics"), MetricFlowConfig(path="other")]
    )

    assert layers[0] is not layers[1]
    assert max(decode_overlaps) == 1


def test_a_changed_bundle_changes_the_cache_key(tmp_path: Path) -> None:
    """Cached rows, or a cached error, from the old bundle must not be replayed.

    One render memoizes the version per source, so the next render is what sees
    the edit.
    """
    project = _project(tmp_path)
    board = _board("SELECT AGG(invoiced_total) AS total FROM invoices")

    def key() -> tuple[str, str, str]:
        executor = Run(board, env=build_exec_env(project))
        return plan(executor.ctx, ["q"])[0].cache_key

    before = key()
    assert before == key()
    (tmp_path / "semantics" / "fragment.yaml").write_text(
        FRAGMENT.replace("expr: SUM(total)", "expr: SUM(total) * 2")
    )
    assert key() != before


def test_metricflow_is_accepted_on_warehouse_sources_only() -> None:
    duck = DuckDBSourceConfig(type="duckdb", path="w.duckdb", metricflow="semantics")
    assert duck.metricflow is not None and duck.metricflow.path == "semantics"
    dbt = DbtProfileSourceConfig(type="dbt_profile", metricflow="target/metricflow")
    assert dbt.metricflow is not None and dbt.metricflow.path == "target/metricflow"
    with pytest.raises(ValidationError, match="metricflow"):
        CsvSourceConfig(type="csv", files={"t": "t.csv"}, metricflow="semantics")


def test_metricflow_short_form_is_the_mapping_form_without_required() -> None:
    short = DuckDBSourceConfig(type="duckdb", path="w.duckdb", metricflow="semantics")
    assert short.metricflow == MetricFlowConfig(path="semantics", required=False)
    long = DuckDBSourceConfig(type="duckdb", path="w.duckdb", metricflow=REQUIRED)
    assert long.metricflow == MetricFlowConfig(path="semantics", required=True)
    with pytest.raises(ValidationError, match="path"):
        DuckDBSourceConfig(
            type="duckdb", path="w.duckdb", metricflow={"required": True}
        )
    with pytest.raises(ValidationError, match="strict"):
        DuckDBSourceConfig(
            type="duckdb", path="w.duckdb", metricflow={"path": "s", "strict": True}
        )


@needs_metricflow
def test_required_source_compiles_semantic_queries(tmp_path: Path) -> None:
    rows = _table(
        _run(
            _project(tmp_path, metricflow=REQUIRED),
            "SELECT account.industry AS industry, AGG(invoiced_total) AS total\n"
            "FROM invoices GROUP BY 1",
        )
    )
    assert rows == [("media", 10.0), ("retail", 150.0)]


@needs_metricflow
def test_required_source_refuses_a_board_query_outside_the_bundle(
    tmp_path: Path,
) -> None:
    error = _failure(
        _project(tmp_path, metricflow=REQUIRED), "SELECT COUNT(*) AS n FROM raw_events"
    )
    assert error.code.code == "ERR-METRICFLOW-OUTSIDE-BUNDLE"
    assert "raw_events" in str(error)
    assert "requires" in str(error)


@needs_metricflow
def test_required_source_refuses_the_agent_execute_sql_path(tmp_path: Path) -> None:
    registry = build_exec_env(_project(tmp_path, metricflow=REQUIRED))
    result = execute_query(
        "SELECT COUNT(*) AS n FROM raw_events", source="db", env=registry
    )
    assert not result.success
    assert result.error_code == "ERR-METRICFLOW-OUTSIDE-BUNDLE"
    assert "raw_events" in result.errors[0]
    ok = execute_query(
        "SELECT AGG(invoiced_total) AS total FROM invoices",
        source="db",
        env=registry,
    )
    assert ok.success, ok.errors
    assert ok.data == [{"total": 160.0}]


@needs_metricflow
def test_required_source_names_a_foreign_table_joined_to_a_dataset(
    tmp_path: Path,
) -> None:
    error = _failure(
        _project(tmp_path, metricflow=REQUIRED),
        "SELECT AGG(invoiced_total) FROM invoices JOIN main.raw_events ON TRUE",
    )
    assert error.code.code == "ERR-METRICFLOW-OUTSIDE-BUNDLE"
    assert "reads `main.raw_events`, which" in str(error)


@needs_metricflow
def test_required_source_does_not_mistake_a_cte_for_a_warehouse_table(
    tmp_path: Path,
) -> None:
    rows = _table(
        _run(
            _project(tmp_path, metricflow=REQUIRED),
            "WITH totals AS (SELECT AGG(invoiced_total) AS total FROM invoices)\n"
            "SELECT total FROM totals",
        )
    )
    assert rows == [(160.0,)]


@needs_metricflow
def test_optional_source_still_passes_a_plain_query_through(tmp_path: Path) -> None:
    rows = _table(
        _run(
            _project(tmp_path, metricflow={"path": "semantics", "required": False}),
            "SELECT COUNT(*) AS n FROM raw_events",
        )
    )
    assert rows == [(3,)]


def test_a_changed_required_flag_changes_the_cache_key(tmp_path: Path) -> None:
    """Rows a plain query produced while the bundle was optional must not be
    replayed once every query has to go through it."""
    project = _project(tmp_path)

    def key(project: FilesystemProject) -> tuple[str, str, str]:
        board = _board("SELECT COUNT(*) AS n FROM raw_events")
        executor = Run(board, env=build_exec_env(project))
        return plan(executor.ctx, ["q"])[0].cache_key

    before = key(project)
    (tmp_path / "dbt_charts.yml").write_text(
        yaml.safe_dump(
            {
                "sources": {
                    "db": {
                        "type": "duckdb",
                        "path": "warehouse.duckdb",
                        "metricflow": REQUIRED,
                    }
                }
            }
        )
    )
    assert key(FilesystemProject(tmp_path)) != before


_LEGACY_MANIFEST = {
    "semantic_models": [
        {
            "name": "invoices",
            "node_relation": {
                "alias": "invoices",
                "schema_name": "main",
                "database": "warehouse",
                "relation_name": '"warehouse"."main"."invoices"',
            },
            "defaults": {"agg_time_dimension": "created_at"},
            "entities": [
                {"name": "invoice", "type": "primary", "expr": "id"},
                {"name": "account", "type": "foreign", "expr": "account_id"},
            ],
            "measures": [{"name": "invoiced", "agg": "sum", "expr": "total"}],
            "dimensions": [
                {
                    "name": "created_at",
                    "type": "time",
                    "type_params": {"time_granularity": "day"},
                }
            ],
        },
        {
            "name": "accounts",
            "node_relation": {
                "alias": "accounts",
                "schema_name": "main",
                "database": "warehouse",
                "relation_name": '"warehouse"."main"."accounts"',
            },
            "entities": [{"name": "account", "type": "primary", "expr": "id"}],
            "measures": [],
            "dimensions": [{"name": "industry", "type": "categorical"}],
        },
    ],
    "metrics": [
        {
            "name": "revenue",
            "type": "simple",
            "type_params": {
                "measure": {"name": "invoiced"},
                "input_measures": [{"name": "invoiced"}],
            },
        }
    ],
    "project_configuration": {"time_spine_table_configurations": []},
    "saved_queries": [],
}


@needs_metricflow
def test_a_converted_legacy_semantic_manifest_is_queryable(tmp_path: Path) -> None:
    """The documented path: `metricflow-serve convert-legacy`, then `metricflow:`."""
    project = _project(tmp_path)
    (tmp_path / "semantics" / "fragment.yaml").unlink()
    manifest = tmp_path / "semantic_manifest.json"
    manifest.write_text(json.dumps(_LEGACY_MANIFEST))
    subprocess.run(
        [
            sys.executable,
            "-m",
            "metricflow_sql.server.serve",
            "convert-legacy",
            str(manifest),
            str(tmp_path / "semantics" / "fragment.json"),
            "--bundle",
            "shop",
            "--dialect",
            "duckdb",
        ],
        check=True,
    )
    rows = _table(
        _run(
            project,
            "SELECT account.industry AS industry, AGG(revenue) AS revenue\n"
            "FROM legacy.metrics GROUP BY 1",
        )
    )
    assert rows == [("media", 10.0), ("retail", 150.0)]


@needs_metricflow
def test_a_bundle_in_a_dialect_that_uppercases_names_compiles(tmp_path: Path) -> None:
    """Snowflake folds unquoted names to upper case, the bundle's own name included."""
    project = _project(tmp_path)
    (tmp_path / "semantics" / "fragment.yaml").write_text(
        FRAGMENT.replace("dialect: duckdb", "dialect: snowflake")
    )
    layer = SemanticLayer.load(project, MetricFlowConfig(path="semantics"))
    compiled = layer.compile(
        "SELECT account.industry AS industry, AGG(invoiced_total) AS total\n"
        "FROM invoices GROUP BY 1",
        "snowflake",
        "snowflake",
    )
    assert "SUM(" in compiled


@needs_metricflow
def test_redshift_output_has_no_aggregate_filter_clause(tmp_path: Path) -> None:
    """Redshift has no `FILTER (WHERE ...)`; a filtered metric becomes a CASE."""
    project = _project(tmp_path)
    fragment = FRAGMENT.replace(
        "expr: SUM(total)", "expr: SUM(total) FILTER (WHERE total > 20)"
    )
    assert fragment != FRAGMENT
    (tmp_path / "semantics" / "fragment.yaml").write_text(fragment)
    layer = SemanticLayer.load(project, MetricFlowConfig(path="semantics"))
    compiled = layer.compile(
        "SELECT AGG(invoiced_total) AS total FROM invoices", "redshift", "redshift"
    )
    assert "FILTER" not in compiled
    assert "CASE WHEN" in compiled


@pytest.mark.parametrize(
    "query",
    [
        "SELECT a.x, b.y FROM (SELECT 1 AS x WHERE FALSE) a FULL OUTER JOIN (SELECT 2 AS y) b ON TRUE",
        "SELECT a.x, b.y FROM (SELECT COUNT(*) AS x HAVING FALSE) a FULL OUTER JOIN (SELECT COUNT(*) AS y) b ON TRUE",
        "WITH a AS (SELECT 1 AS x WHERE FALSE), b AS (SELECT COUNT(*) AS y) SELECT a.x, b.y FROM a FULL OUTER JOIN b ON TRUE",
        "SELECT a.x, c.z FROM (SELECT COUNT(*) AS x) a INNER JOIN (SELECT COUNT(*) AS y) b ON FALSE FULL OUTER JOIN (SELECT COUNT(*) AS z) c ON TRUE",
    ],
)
def test_redshift_does_not_lose_the_nonempty_side_of_an_unproven_full_join(
    query: str,
) -> None:
    with duckdb.connect() as connection:
        assert connection.execute(query).fetchall()
    with pytest.raises(ExecutionError, match="guaranteed scalar totals") as raised:
        metricflow._for_redshift(query)
    assert raised.value.code.code == "ERR-METRICFLOW-COMPILE-FAILED"


@pytest.mark.parametrize(
    "aggregate",
    [
        "COUNT(*)",
        "COUNT()",
        "COUNT(DISTINCT x)",
        "SUM(x)",
        "AVG(x)",
        "LISTAGG(label, '|') WITHIN GROUP (ORDER BY label)",
        "PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY x)",
    ],
)
@pytest.mark.parametrize("empty", [False, True])
def test_redshift_filtered_aggregates_preserve_values_and_empty_input(
    aggregate: str, empty: bool
) -> None:
    sql = f"""WITH t AS (
        SELECT 1 AS x, 'a' AS label, TRUE AS keep_row
        UNION ALL SELECT 2, 'excluded', FALSE
        UNION ALL SELECT 1, 'b', TRUE
        UNION ALL SELECT NULL, 'null', TRUE
    ) SELECT {aggregate} FILTER (WHERE keep_row) AS result FROM t"""
    if empty:
        sql += " WHERE FALSE"
    expected_sql = sqlglot.parse_one(sql, read="redshift").sql(dialect="duckdb")
    rewritten = metricflow._for_redshift(sql)
    assert "FILTER" not in rewritten
    actual_sql = sqlglot.parse_one(rewritten, read="redshift").sql(dialect="duckdb")
    with duckdb.connect() as connection:
        assert (
            connection.execute(actual_sql).fetchall()
            == connection.execute(expected_sql).fetchall()
        )


@pytest.mark.parametrize(
    "aggregate",
    ["COUNT(DISTINCT x, y)", "ROW_NUMBER()", "unknown_aggregate(x, y)", "ARRAY_AGG(x)"],
)
def test_redshift_refuses_filtered_aggregates_it_cannot_rewrite_safely(
    aggregate: str,
) -> None:
    with pytest.raises(ExecutionError, match="FILTER") as raised:
        metricflow._for_redshift(f"SELECT {aggregate} FILTER (WHERE keep_row) FROM t")
    assert raised.value.code.code == "ERR-METRICFLOW-COMPILE-FAILED"


@needs_metricflow
@pytest.mark.parametrize(
    "empty_tables", [(), ("invoices",), ("charges",), ("invoices", "charges")]
)
def test_redshift_constellation_total_joins_its_single_rows_without_a_full_join(
    tmp_path: Path,
    empty_tables: tuple[str, ...],
) -> None:
    """Redshift cannot plan `FULL OUTER JOIN ... ON TRUE`, which a total compiles to."""
    layer = SemanticLayer.load(_project(tmp_path), MetricFlowConfig(path="semantics"))
    query = "SELECT AGG(invoiced_total) AS invoiced, AGG(charged_amount) AS charged FROM billing"
    assert "FULL OUTER JOIN" in layer.compile(query, "duckdb", "duckdb")
    compiled = layer.compile(query, "redshift", "redshift")
    assert "FULL OUTER JOIN" not in compiled
    assert "CROSS JOIN" in compiled
    with duckdb.connect(str(tmp_path / "warehouse.duckdb")) as connection:
        for table in empty_tables:
            connection.execute(f"DELETE FROM {table}")
        expected = connection.execute(
            layer.compile(query, "duckdb", "duckdb")
        ).fetchall()
        assert connection.execute(compiled).fetchall() == expected
