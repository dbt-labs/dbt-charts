"""WARN_SERIES_LABEL_TRUNCATED reaches the board render result.

The engine fires it when the endpoint-label feature capped the rail on a layout
that honors that width, so the recorded names are ellipsized. It carries every
input the message needs and names the authored key the labels came from.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_SERIES_LABEL_TRUNCATED, Diagnostic
from dbt_charts.core.sources.models import (
    DuckDBSourceConfig,
    ResolvedSourceConfig,
)

from ..._scripted_env import ScriptedBackend, scripted_env

_EXAMPLES_DB: dict[str, ResolvedSourceConfig] = {
    "examples_db": DuckDBSourceConfig(type="duckdb", path=":memory:")
}

_LONG = "Enterprise Cloud Data Integration Platform — North America West"


def test_render_dashboard_fires_the_warning_for_a_long_color_column(
    tmp_path, local_project
) -> None:
    """A long color value is cut in the rail → the warning anchors on `color` and
    quotes the full value; a short one is silent."""

    from dbt_charts.core.board import render_dashboard
    from dbt_charts.core.project import InMemoryBoard

    def _warnings(segment: str) -> list[Diagnostic]:
        registry = scripted_env(
            ScriptedBackend(
                [
                    {"month": month, "revenue": value, "segment": segment}
                    for month, value in (("2024-01-01", 10), ("2024-02-01", 20))
                ]
            ),
            named_sources=_EXAMPLES_DB,
        )
        project = local_project(tmp_path)
        board = InMemoryBoard(
            """
source: examples_db
queries:
  q: SELECT month, revenue, segment FROM t
charts:
  c:
    query: q
    type: line
    x: month
    y: revenue
    color: segment
    width: 400
rows:
  - c
""",
            path=project.path("charts/_t.yml"),
        )
        result = render_dashboard(
            board=board,
            env=registry,
            format="json",
            project=project,
            result_cache=None,
        )
        return [
            w for w in result.warnings if w.code == WARN_SERIES_LABEL_TRUNCATED.code
        ]

    (warning,) = _warnings(_LONG)
    assert warning.chart == "c"
    assert warning.path == "charts.c.color"
    assert _LONG in warning.message
    assert warning.fix is not None
    assert "style.key.type: legend" in warning.fix
    assert _warnings("Retail") == []
