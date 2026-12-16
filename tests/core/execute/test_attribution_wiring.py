"""The execute boundary establishes attribution for each query it runs.

`test_attribution.py` covers the module in isolation; this pins the seam where it
meets the engine — the scope `ExecEnv.execute` opens around the backend call,
including the case the pool-sharing design depends on: two sources with identical
connection identity but different `attribution:` must each get their own labels.
"""

from __future__ import annotations

from typing import Any, Never

import nanoarrow as na
import pyarrow as pa

from dbt_charts.core.attribution import current_attribution
from dbt_charts.core.config import ProjectSourcesConfig
from dbt_charts.core.dialects import SQLDialect
from dbt_charts.core.execute.backends.base import BackendRegistry
from dbt_charts.core.execute.compose import ResolvedQuery
from dbt_charts.core.execute.env import ExecEnv, make_exec_env
from dbt_charts.core.execute.run import run_query
from dbt_charts.core.execute.sql_literals import INLINE_PLACEHOLDERS
from dbt_charts.core.project import Project
from dbt_charts.core.query.normalized import SqlQuery


class _RecordingBackend:
    """Captures the attribution in effect at the moment a query is dispatched."""

    param_style: SQLDialect = INLINE_PLACEHOLDERS

    def __init__(self) -> None:
        self.seen: dict[str, str] = {}

    def execute(self, source: Any, query: ResolvedQuery) -> na.Array:
        self.seen = current_attribution()
        return na.Array(pa.table({"n": pa.array([], pa.int64())}))

    def schema_source(self, source: object, project: object) -> Never:
        raise NotImplementedError

    def interrupt(self) -> None:
        pass

    def close(self) -> None:
        pass


def _registry(
    project: Project, sources: dict[str, dict[str, Any]]
) -> tuple[ExecEnv, _RecordingBackend]:
    backend = _RecordingBackend()
    registry = make_exec_env(
        project=project,
        project_sources=ProjectSourcesConfig(sources=sources),
        backends=BackendRegistry({"postgres": backend}),
    )
    return registry, backend


_PG: dict[str, Any] = {
    "type": "postgres",
    "host": "warehouse.internal",
    "dbname": "analytics",
    "user": "u",
    "password": "p",
}


def test_query_name_reaches_the_payload(local_project: Any, tmp_path: Any) -> None:
    registry, adapter = _registry(local_project(tmp_path), {"wh": _PG})
    run_query(
        registry, SqlQuery(sql="SELECT 1", source="wh"), query_name="revenue_by_month"
    )
    assert adapter.seen["dbt_charts_query"] == "revenue_by_month"


def test_authored_attribution_reaches_the_payload(
    local_project: Any, tmp_path: Any
) -> None:
    registry, adapter = _registry(
        local_project(tmp_path), {"wh": {**_PG, "attribution": {"team": "finance"}}}
    )
    run_query(registry, SqlQuery(sql="SELECT 1", source="wh"), query_name="q")
    assert adapter.seen["team"] == "finance"


def test_two_sources_sharing_a_connection_keep_their_own_labels(
    local_project: Any, tmp_path: Any
) -> None:
    """The pool is keyed on connection identity, so these two share one pool. Each
    query must still carry its own source's team — a value captured on the pooled
    adapter would label both with whichever source ran first."""
    registry, adapter = _registry(
        local_project(tmp_path),
        {
            "marketing": {**_PG, "attribution": {"team": "marketing"}},
            "finance": {**_PG, "attribution": {"team": "finance"}},
        },
    )
    run_query(registry, SqlQuery(sql="SELECT 1", source="marketing"), query_name="q")
    first = adapter.seen["team"]
    run_query(registry, SqlQuery(sql="SELECT 1", source="finance"), query_name="q")
    second = adapter.seen["team"]
    assert (first, second) == ("marketing", "finance")


def test_scope_unwinds_after_the_query(local_project: Any, tmp_path: Any) -> None:
    registry, _ = _registry(
        local_project(tmp_path), {"wh": {**_PG, "attribution": {"team": "finance"}}}
    )
    run_query(registry, SqlQuery(sql="SELECT 1", source="wh"), query_name="q")
    assert "team" not in current_attribution()
