"""Channel binding over collected rows: what execute hands the board before the board-wide passes."""

from __future__ import annotations

from pathlib import Path

from dbt_charts.cli.filesystem_project import FilesystemProject
from dbt_charts.core.compile import compile
from dbt_charts.core.compile.config import ProjectSourcesConfig
from dbt_charts.core.execute.chart_resolution import with_bound_channels
from dbt_charts.core.execute.env import build_exec_env

from ..._run import Run


def test_a_failing_query_leaves_a_shorthand_chart_unbound_for_its_own_error(
    tmp_path: Path,
) -> None:
    """Binding runs before any chart resolves; a query that fails there is that
    chart's own error to report, not the board's."""
    sources = ProjectSourcesConfig(
        sources={"mem": {"type": "duckdb", "path": ":memory:"}}
    )
    result = compile(
        "queries:\n"
        "  broken:\n    type: sql\n    source: mem\n"
        "    sql: SELECT * FROM no_such_table\n"
        "charts:\n  c:\n    type: bar\n    query: broken\n"
        "rows:\n  - c\n",
        project_sources=sources,
    )
    assert result.success, result.errors
    assert result.board is not None
    executor = Run(result.board, env=build_exec_env(FilesystemProject(tmp_path)))
    assert with_bound_channels(executor.board, executor, {}) is executor.board
