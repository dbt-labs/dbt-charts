"""A table past the scroll row cap warns once per board render."""

from __future__ import annotations

from typing import Any

from dbt_charts.core.board import render_dashboard
from dbt_charts.core.compile.models.source import (
    DuckDBSourceConfig,
    ResolvedSourceConfig,
)
from dbt_charts.core.execute.env import ExecEnv
from dbt_charts.core.project import InMemoryBoard

from .._scripted_env import ScriptedBackend, scripted_env

_EXAMPLES_DB: dict[str, ResolvedSourceConfig] = {
    "examples_db": DuckDBSourceConfig(type="duckdb", path=":memory:")
}

BOARD = """
source: examples_db
queries:
  q: SELECT id, name FROM t
charts:
  t:
    query: q
    type: table
rows:
  - t
"""


def test_a_table_cut_by_the_scroll_row_cap_records_its_warning_once(
    tmp_path: Any, local_project: Any
) -> None:
    rows = [{"id": i, "name": f"row {i}"} for i in range(3001)]
    project = local_project(tmp_path)
    env: ExecEnv = scripted_env(ScriptedBackend(rows), named_sources=_EXAMPLES_DB)
    result = render_dashboard(
        board=InMemoryBoard(BOARD, path=project.path("charts/_t.yml")),
        env=env,
        format="svg",
        project=project,
        result_cache=None,
    )
    codes = [w.code for w in result.warnings]
    assert codes.count("WARN-TABLE-SCROLL-ROWS-CAPPED") == 1, codes
