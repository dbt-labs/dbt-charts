"""WARN_AXIS_TITLE_TRUNCATED reaches the board render result.

The engine fires it when an axis title is pre-wrapped to two lines and the text
still had to be cut with an ellipsis — either because the authored title ran past
two wrapped lines at the given extent, or because a single word was wider than
the budget.

The warning path references the AUTHORED field name ("x_label" / "y_label") so
the squiggle lands on the YAML line the author actually wrote — a horizontal bar
swaps the drawn axes, but the warning still names "y_label".
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import WARN_AXIS_TITLE_TRUNCATED
from dbt_charts.core.sources.models import (
    DuckDBSourceConfig,
    ResolvedSourceConfig,
)

from ..._scripted_env import ScriptedBackend, scripted_env

_EXAMPLES_DB: dict[str, ResolvedSourceConfig] = {
    "examples_db": DuckDBSourceConfig(type="duckdb", path=":memory:")
}


def test_render_dashboard_fires_warning_for_truncated_axis_title(
    tmp_path, local_project
) -> None:
    """A board with an over-long y_label → WARN_AXIS_TITLE_TRUNCATED in
    result.warnings, anchored on the authored key; a short y_label → none."""

    from dbt_charts.core.board import render_dashboard
    from dbt_charts.core.project import InMemoryBoard

    registry = scripted_env(
        ScriptedBackend([{"month": "Jan", "revenue": 5}]), named_sources=_EXAMPLES_DB
    )

    project = local_project(tmp_path)
    long_label = (
        "Connections Timeline Count Connections Observed Across All Categories "
        "Over The Past Twelve Months"
    )
    truncated_board = InMemoryBoard(
        f"""
source: examples_db
queries:
  q: SELECT month, revenue FROM t
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    y_label: "{long_label}"
    width: 400
    style: {{orientation: vertical}}
rows:
  - c
""",
        path=project.path("charts/_t.yml"),
    )
    result = render_dashboard(
        board=truncated_board,
        env=registry,
        format="json",
        project=project,
        result_cache=None,
    )
    codes = {w.code for w in result.warnings}
    assert WARN_AXIS_TITLE_TRUNCATED.code in codes, (
        f"Expected WARN_AXIS_TITLE_TRUNCATED in warnings, got: {codes}"
    )
    vertical = [w for w in result.warnings if w.code == WARN_AXIS_TITLE_TRUNCATED.code]
    assert {w.path for w in vertical} == {"charts.c.y_label"}

    # A horizontal bar draws the authored y_label on the horizontal axis; the
    # warning must still point at the authored key, not at charts.c.x_label.
    horizontal_board = InMemoryBoard(
        f"""
source: examples_db
queries:
  q: SELECT month, revenue FROM t
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    y_label: "{long_label}"
    width: 200
    style: {{orientation: horizontal}}
rows:
  - c
""",
        path=project.path("charts/_t.yml"),
    )
    horizontal_result = render_dashboard(
        board=horizontal_board,
        env=registry,
        format="json",
        project=project,
        result_cache=None,
    )
    horizontal_warnings = [
        w
        for w in horizontal_result.warnings
        if w.code == WARN_AXIS_TITLE_TRUNCATED.code
    ]
    assert horizontal_warnings, (
        "Expected WARN_AXIS_TITLE_TRUNCATED for the horizontal bar, got: "
        f"{ {w.code for w in horizontal_result.warnings} }"
    )
    assert {w.path for w in horizontal_warnings} == {"charts.c.y_label"}

    # A short label must NOT trigger the warning.
    clean_board = InMemoryBoard(
        """
source: examples_db
queries:
  q: SELECT month, revenue FROM t
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    y_label: Revenue
    width: 400
    height: 220
rows:
  - c
""",
        path=project.path("charts/_t.yml"),
    )
    clean_result = render_dashboard(
        board=clean_board,
        env=registry,
        format="json",
        project=project,
        result_cache=None,
    )
    clean_codes = {w.code for w in clean_result.warnings}
    assert WARN_AXIS_TITLE_TRUNCATED.code not in clean_codes


def test_truncated_titles_warn_once_per_chart_and_field(
    tmp_path, local_project
) -> None:
    """A chart is measured more than once; each cut field still warns once."""

    from dbt_charts.core.board import render_dashboard
    from dbt_charts.core.diagnostics import WARN_CHART_TITLE_TRUNCATED
    from dbt_charts.core.project import InMemoryBoard

    registry = scripted_env(
        ScriptedBackend([{"month": "Jan", "revenue": 5}]), named_sources=_EXAMPLES_DB
    )

    project = local_project(tmp_path)
    long_text = (
        "Connections Timeline Count Connections Observed Across All Categories "
        "Over The Past Twelve Months"
    )
    board = InMemoryBoard(
        f"""
source: examples_db
queries:
  q: SELECT month, revenue FROM t
charts:
  c:
    query: q
    type: bar
    x: month
    y: revenue
    title: "{long_text}"
    y_label: "{long_text}"
    width: 200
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
    paths = sorted(
        str(w.path)
        for w in result.warnings
        if w.code in {WARN_AXIS_TITLE_TRUNCATED.code, WARN_CHART_TITLE_TRUNCATED.code}
    )
    assert paths == ["charts.c.title", "charts.c.y_label"]
