"""A pie drawn in the box it was sized in never trips the sized-mode guard."""

from __future__ import annotations

from typing import Any

from dbt_charts.core.board import render_dashboard
from dbt_charts.core.compile.models.source import (
    DuckDBSourceConfig,
)
from dbt_charts.core.execute.env import ExecEnv
from dbt_charts.core.project import InMemoryBoard

from .._scripted_env import ScriptedBackend, scripted_env

ROWS = [
    {"segment": "North America", "sessions": 40},
    {"segment": "Europe", "sessions": 25},
    {"segment": "Asia Pacific", "sessions": 20},
    {"segment": "Latin America", "sessions": 12},
    {"segment": "Other", "sessions": 3},
]


def _registry(rows: list[dict[str, Any]]) -> ExecEnv:
    return scripted_env(
        ScriptedBackend(rows),
        named_sources={
            "examples_db": DuckDBSourceConfig(type="duckdb", path=":memory:")
        },
    )


GUARD_BOARD = """
source: examples_db
queries:
  q: SELECT segment, sessions FROM t
charts:
  mix:
    query: q
    type: pie
    theta: sessions
    color: segment
    title: "Session mix"
rows:
{rows}
"""


def _guard_warnings(rows: str, tmp_path, local_project) -> list[Any]:
    from dbt_charts.core.diagnostics import WARN_PIE_SIZED_MODE_MISSES_GUARD

    project = local_project(tmp_path)
    result = render_dashboard(
        board=InMemoryBoard(
            GUARD_BOARD.format(rows=rows), path=project.path("charts/_t.yml")
        ),
        env=_registry(ROWS),
        format="svg",
        project=project,
        result_cache=None,
    )
    return [
        w for w in result.warnings if w.code == WARN_PIE_SIZED_MODE_MISSES_GUARD.code
    ]


def test_a_pie_drawn_in_its_sized_box_never_warns_about_the_guard(
    tmp_path, local_project
) -> None:
    assert _guard_warnings("  - mix", tmp_path, local_project) == []


def test_a_pie_pinned_into_a_smaller_box_than_it_was_sized_in_warns(
    tmp_path, local_project
) -> None:
    pinned = "  - height: 150\n    rows:\n      - mix"
    (warning,) = _guard_warnings(pinned, tmp_path, local_project)
    assert warning.chart == "mix"


_SIZED_PIE = """
charts:
  mix:
    query: q
    type: pie
    theta: sessions
    color: segment
  bars:
    query: q
    type: bar
    x: segment
    y: sessions
queries:
  q:
    sql: SELECT segment, sessions FROM t
    source: test_source
"""


_MANY_SLICES = [{"segment": f"Segment {i}", "sessions": 10 + i} for i in range(13)]


def test_a_grid_pie_with_an_authored_height_reports_its_legend_edge_fallback(
    tmp_path, local_project
) -> None:
    """A narrow grid cell moves the table off the authored left edge; the
    warning reads the mode the size stage recorded for that cell."""
    from dbt_charts.core.diagnostics import WARN_LEGEND_POSITION_WIDTH_FALLBACK

    yaml = """
source: examples_db
style:
  frame:
    width: 900
queries:
  q: SELECT segment, sessions FROM t
charts:
  mix:
    query: q
    type: pie
    theta: sessions
    color: segment
    style:
      legend:
        position:
          edge: left
  bars:
    query: q
    type: bar
    x: segment
    y: sessions
grid:
  columns: 12
  items:
    - item:
        height: 300
        rows:
          - mix
      width: 4
    - item: bars
      width: 8
"""
    project = local_project(tmp_path)
    result = render_dashboard(
        board=InMemoryBoard(yaml, path=project.path("charts/_t.yml")),
        env=_registry(_MANY_SLICES),
        format="svg",
        project=project,
        result_cache=None,
    )
    fallbacks = [
        w for w in result.warnings if w.code == WARN_LEGEND_POSITION_WIDTH_FALLBACK.code
    ]
    assert [w.chart for w in fallbacks] == ["mix"], result.warnings
