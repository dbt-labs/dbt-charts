"""BoardRenderResult.warnings is the single unified channel.

Pre-merge: BoardRenderResult had `warnings: list[str]` (compile-time) and a
separate render-time warning list (render-time) side by side. After the
unification this task ships, there is one `warnings: list[Diagnostic]`
field that carries every producer's output.
"""

from __future__ import annotations

from collections.abc import Callable

from dbt_charts.core.board import BoardRenderResult
from dbt_charts.core.diagnostics import (
    WARN_AXIS_TITLE_TRUNCATED,
    WARN_TABLE_COLUMNS_OVERFLOW,
    WARN_UNREFERENCED_CHART,
    Diagnostic,
)
from dbt_charts.core.project import Project
from dbt_charts.core.sources.models import (
    DuckDBSourceConfig,
    ResolvedSourceConfig,
)

from ..._scripted_env import ScriptedBackend, scripted_env

_EXAMPLES_DB: dict[str, ResolvedSourceConfig] = {
    "examples_db": DuckDBSourceConfig(type="duckdb", path=":memory:")
}

_ORPHAN_YAML = """
source: examples_db
queries:
  q: SELECT 1 AS x, 2 AS y
charts:
  used:
    query: q
    type: bar
    x: x
    y: y
  unused:
    query: q
    type: bar
    x: x
    y: y
rows:
  - used
"""


_LONG_TITLE_YAML = """
source: examples_db
queries:
  q: SELECT month, revenue FROM t
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    y_label: "Connections Timeline Count Connections Observed Across All Categories Over The Past Twelve Months"
    width: 400
    style:
      orientation: vertical
rows:
  - c
"""


class TestBoardRenderResultUnifiedWarnings:
    def test_warnings_field_holds_diagnostic_objects(self) -> None:
        rd = BoardRenderResult(
            status="ok",
            warnings=[Diagnostic.from_code(WARN_TABLE_COLUMNS_OVERFLOW, message="m")],
        )
        assert len(rd.warnings) == 1
        assert isinstance(rd.warnings[0], Diagnostic)

    def test_compile_warnings_flow_into_unified_field(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """A compile-time orphan-chart warning lands on BoardRenderResult.warnings."""
        from dbt_charts.core.board import render_dashboard
        from dbt_charts.core.project import InMemoryBoard

        # Set up a project-less exec env mock.
        registry = scripted_env(
            ScriptedBackend([{"x": 1, "y": 2}]), named_sources=_EXAMPLES_DB
        )

        project = local_project(tmp_path)
        result = render_dashboard(
            board=InMemoryBoard(_ORPHAN_YAML, path=project.path("charts/_t.yml")),
            env=registry,
            format="json",
            project=project,
            result_cache=None,
        )
        # An unused chart triggers compile-side UNREFERENCED_CHART.
        assert result.warnings, "expected at least one compile-side warning"
        codes = {w.code for w in result.warnings}
        assert WARN_UNREFERENCED_CHART.code in codes

    def test_render_warnings_flow_into_unified_field(
        self, tmp_path, local_project: Callable[..., Project]
    ) -> None:
        """A render-side warning from the engine lands on BoardRenderResult.warnings."""
        from dbt_charts.core.board import render_dashboard
        from dbt_charts.core.project import InMemoryBoard

        registry = scripted_env(
            ScriptedBackend([{"month": "Jan", "revenue": 5}]),
            named_sources=_EXAMPLES_DB,
        )
        project = local_project(tmp_path)
        result = render_dashboard(
            board=InMemoryBoard(_LONG_TITLE_YAML, path=project.path("charts/_t.yml")),
            env=registry,
            format="json",
            project=project,
            result_cache=None,
        )
        codes = {w.code for w in result.warnings}
        assert WARN_AXIS_TITLE_TRUNCATED.code in codes
