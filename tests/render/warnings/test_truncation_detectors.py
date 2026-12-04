"""Text-truncation warnings reach RenderResult.warnings, folded as the engine folds them.

The engine measures each cut where it draws the text; one warning is raised per
cut field of a title, and one per table with a related location per cut column.
The per-surface wiring (KPI, callout, spark, support table) is covered by
``test_text_truncation_e2e.py``.
"""

from __future__ import annotations

from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.render import render

from ..._run import Run
from ..._scripted_env import ScriptedBackend, scripted_env

_QUERY = """
queries:
  q:
    sql: SELECT * FROM t
    source: test_source
"""

_PARAGRAPH = (
    "Customer reported intermittent sync failures across three connectors and "
    "requested a full backfill before the quarter close"
)

_TABLE = (
    "charts:\n"
    "  t3:\n"
    "    query: q\n"
    "    type: table\n"
    "    style:\n"
    "      preferred_width: 800\n"
    "      max_lines: 3\n"
    "      columns:\n"
    "        notes:\n"
    "          width: 90\n"
    "        other:\n"
    "          width: 90\n"
    "rows:\n"
    "  - t3\n"
)

_TITLED_CHART = """
charts:
  c1:
    query: q
    type: bar
    x: month
    y: revenue
    title: "Revenue Performance By Enterprise Segment And Partner Region Over The Last Quarter"
    subtitle: "Revenue Performance By Enterprise Segment And Partner Region Over The Last Quarter"
width: 200
rows:
  - c1
"""


def _warnings(board: str, rows: list[dict[str, object]]) -> list[Diagnostic]:
    run = Run(_QUERY + board, env=scripted_env(ScriptedBackend(rows)))
    return list(render(run.ctx, run.ledger, format="svg").warnings)


def test_table_text_folds_columns_into_one_warning_per_table() -> None:
    """One warning per table; each truncated column is a related location."""
    rows: list[dict[str, object]] = [
        {"ticket": f"T-{i:03d}", "notes": _PARAGRAPH, "other": _PARAGRAPH}
        for i in range(4)
    ]
    (warning,) = [
        w for w in _warnings(_TABLE, rows) if w.code == "WARN-TABLE-TEXT-TRUNCATED"
    ]
    assert warning.chart == "t3"
    assert warning.path == "charts.t3"
    assert "column(s) notes, other:" in warning.message
    assert "8 value(s)" in warning.message
    assert [(r.path, r.message) for r in warning.related] == [
        ("charts.t3.style.columns.notes", "notes: 4 value(s) cut"),
        ("charts.t3.style.columns.other", "other: 4 value(s) cut"),
    ]


def test_table_text_that_fits_is_silent() -> None:
    rows: list[dict[str, object]] = [
        {"ticket": f"T-{i:03d}", "notes": "ok", "other": "ok"} for i in range(4)
    ]
    codes = {w.code for w in _warnings(_TABLE, rows)}
    assert "WARN-TABLE-TEXT-TRUNCATED" not in codes


def test_a_chart_title_and_subtitle_each_get_their_own_warning() -> None:
    warnings = [
        w
        for w in _warnings(_TITLED_CHART, [{"month": "Jan", "revenue": 10}])
        if w.code == "WARN-CHART-TITLE-TRUNCATED"
    ]
    assert sorted(w.path for w in warnings if w.path is not None) == [
        "charts.c1.subtitle",
        "charts.c1.title",
    ]
    assert {w.chart for w in warnings} == {"c1"}
