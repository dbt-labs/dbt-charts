"""Semantic SQL on a source with a `metricflow:` bundle compiles in process, no Trino.

The bundle is MetricFlow's v1 fragment format; `metricflow-sql` compiles `AGG()`
and relationship paths to the warehouse dialect, and the source's own driver runs
the result. A query that reads none of the bundle's datasets or constellations is
untouched.
"""

from __future__ import annotations

import importlib.util
import sys
import textwrap
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

import duckdb
import pytest
import yaml
from pydantic import ValidationError

from dbt_charts.agent_api.query import execute_query
from dbt_charts.agent_api.semantics import describe_semantics, semantic_diagnostics
from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile
from dbt_charts.core.compile.models.query.normalized import SqlQuery
from dbt_charts.core.compile.models.source import (
    CsvSourceConfig,
    DbtProfileSourceConfig,
    DuckDBSourceConfig,
    MetricFlowConfig,
)
from dbt_charts.core.execute import metricflow
from dbt_charts.core.execute.compose import semantic_layer
from dbt_charts.core.execute.env import build_exec_env
from dbt_charts.core.execute.metricflow import SemanticLayer
from dbt_charts.core.execute.plan import plan
from dbt_charts.core.execute.plan_sources import resolve_query_source
from dbt_charts.core.execute.run import run_query
from dbt_charts.core.execute.semantic_bundle import SemanticDataset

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


def _board(project: FilesystemProject, sql: str) -> Any:
    """A compiled board whose one query, `q`, is `sql`."""
    board_yaml = _VARIABLES + (
        "queries:\n  q:\n    type: sql\n    source: db\n    sql: |\n"
        f"{textwrap.indent(sql, '      ')}\n"
        "charts:\n  c:\n    type: table\n    query: q\nrows:\n  - c\n"
    )
    result = compile(board_yaml, project_sources=project.sources)
    assert result.success, result.errors
    assert result.board is not None
    return result


def _run(
    project: FilesystemProject, sql: str, variables: dict[str, Any] | None = None
) -> Any:
    """Run `sql` as a board query named `q`; the QueryResult."""
    result = _board(project, sql)
    registry = build_exec_env(project)
    return run_query(
        registry,
        result.board.queries["q"],
        variables or {},
        query_name="q",
    )


def _rows(result: Any) -> list[tuple[Any, ...]]:
    assert result.error is None, result.error
    return sorted((tuple(row.values()) for row in result.data), key=repr)


needs_metricflow = pytest.mark.skipif(
    importlib.util.find_spec("metricflow_sql") is None,
    reason="metricflow-sql is not installed",
)


@needs_metricflow
def test_dataset_query_compiles_and_runs(tmp_path: Path) -> None:
    rows = _rows(
        _run(
            _project(tmp_path),
            "SELECT account.industry AS industry, AGG(invoiced_total) AS total\n"
            "FROM invoices GROUP BY 1",
        )
    )
    assert rows == [("media", 10.0), ("retail", 150.0)]


@needs_metricflow
def test_plain_query_on_a_semantic_source_is_untouched(tmp_path: Path) -> None:
    rows = _rows(_run(_project(tmp_path), "SELECT COUNT(*) AS n FROM raw_events"))
    assert rows == [(3,)]


@needs_metricflow
def test_variables_bind_once_per_branch_of_a_constellation(tmp_path: Path) -> None:
    """A constellation copies the WHERE into every dataset branch; each copy binds."""
    rows = _rows(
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
    rows = _rows(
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
    result = _run(
        _project(tmp_path),
        "SELECT account.region, AGG(invoiced_total) FROM invoices GROUP BY 1",
    )
    assert result.error is not None
    assert result.error.code.code == "ERR-METRICFLOW-COMPILE-FAILED"
    assert "region" in str(result.error)


@needs_metricflow
def test_a_table_outside_the_bundle_beside_a_dataset_fails_loudly(
    tmp_path: Path,
) -> None:
    result = _run(
        _project(tmp_path),
        "SELECT AGG(invoiced_total) FROM invoices JOIN raw_events ON TRUE",
    )
    assert result.error is not None
    assert result.error.code.code == "ERR-METRICFLOW-COMPILE-FAILED"
    assert "raw_events" in str(result.error)


@needs_metricflow
def test_bundle_without_fragments_is_a_named_error(tmp_path: Path) -> None:
    result = _run(
        _project(tmp_path, metricflow="empty"),
        "SELECT AGG(invoiced_total) FROM invoices",
    )
    assert result.error is not None
    assert result.error.code.code == "ERR-METRICFLOW-BUNDLE-INVALID"
    assert "empty" in str(result.error)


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
    result = _run(project, "SELECT AGG(invoiced_total) FROM invoices")
    assert result.error is not None
    assert result.error.code.code == "ERR-METRICFLOW-BUNDLE-INVALID"
    assert "../elsewhere" in str(result.error)


def test_missing_library_is_a_named_error(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setitem(sys.modules, "metricflow_sql", None)
    result = _run(_project(tmp_path), "SELECT AGG(invoiced_total) FROM invoices")
    assert result.error is not None
    assert result.error.code.code == "ERR-METRICFLOW-NOT-INSTALLED"
    assert "metricflow-sql" in str(result.error)


def test_source_without_a_bundle_never_loads_the_library(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setitem(sys.modules, "metricflow_sql", None)
    rows = _rows(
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
    result = _board(project, "SELECT AGG(invoiced_total) AS total FROM invoices")

    def key() -> tuple[str, str, str]:
        executor = Run(
            result.board,
            env=build_exec_env(project),
        )
        return plan(executor.ctx, ["q"], {})[0].cache_key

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
    rows = _rows(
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
    result = _run(
        _project(tmp_path, metricflow=REQUIRED), "SELECT COUNT(*) AS n FROM raw_events"
    )
    assert result.error is not None
    assert result.error.code.code == "ERR-METRICFLOW-OUTSIDE-BUNDLE"
    assert "raw_events" in str(result.error)
    assert "requires" in str(result.error)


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
    result = _run(
        _project(tmp_path, metricflow=REQUIRED),
        "SELECT AGG(invoiced_total) FROM invoices JOIN main.raw_events ON TRUE",
    )
    assert result.error is not None
    assert result.error.code.code == "ERR-METRICFLOW-OUTSIDE-BUNDLE"
    assert "reads `main.raw_events`, which" in str(result.error)


@needs_metricflow
def test_required_source_does_not_mistake_a_cte_for_a_warehouse_table(
    tmp_path: Path,
) -> None:
    rows = _rows(
        _run(
            _project(tmp_path, metricflow=REQUIRED),
            "WITH totals AS (SELECT AGG(invoiced_total) AS total FROM invoices)\n"
            "SELECT total FROM totals",
        )
    )
    assert rows == [(160.0,)]


@needs_metricflow
def test_optional_source_still_passes_a_plain_query_through(tmp_path: Path) -> None:
    rows = _rows(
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
        result = _board(project, "SELECT COUNT(*) AS n FROM raw_events")
        executor = Run(
            result.board,
            env=build_exec_env(project),
        )
        return plan(executor.ctx, ["q"], {})[0].cache_key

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
