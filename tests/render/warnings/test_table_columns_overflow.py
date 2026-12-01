"""Tests for the TABLE_COLUMNS_OVERFLOW render-warning detector.

Fires when a table needs more width than the slot it was given — its columns'
minimum readable widths sum past the tile, so the table overflows its slot and
columns clip or collide.

The detector words the overflow the engine reported
(``WarningContext.geometry_warnings``), one warning per table.
There is no magnitude threshold — the renderer's own widen boundary is the line.
Capturing that state from a real render is covered by
``test_table_overflow_capture.py``.
"""

from __future__ import annotations

from dbt_charts.core.compile.config import get_theme_style
from dbt_charts.core.compile.models.chart.normalized import TableChart
from dbt_charts.core.compile.models.query.normalized import SqlQuery
from dbt_charts.core.compile.resolve import resolve
from dbt_charts.core.compile.resolve.style.board import resolve_chart_style_context
from dbt_charts.core.diagnostics import WARN_TABLE_COLUMNS_OVERFLOW
from dbt_charts.core.render.warnings import (
    WarningContext,
    table_columns_overflow as detector,
)

from ...core._board_utils import make_test_resolved_board

_BOARD = resolve_chart_style_context(get_theme_style())


def _table_board() -> tuple[str, WarningContext]:
    chart = resolve(
        TableChart(
            id="orgs",
            title="Weekly Skip Rate, by Org",
            query=SqlQuery(sql="SELECT 1", source="test"),
            query_name="q",
            type="table",
        ),
        [{"org_id": "act_x", "skips": 1}],
        chart_style_context=_BOARD,
    )
    board = make_test_resolved_board(charts={chart.id: chart})
    return chart.id, WarningContext(
        board_spec=board,
        chart_results={chart.id: []},
        geometry_warnings={},
        bound_diagnostics=[],
    )


def _overflow(
    chart_id: str,
    needed: float,
    available: float,
    cause: dict[str, object] | None = None,
) -> dict[str, object]:
    return {
        "chart_id": chart_id,
        "needed_width": needed,
        "available_width": available,
        "cause": cause,
    }


def _overflowing(
    ctx: WarningContext, by_chart: dict[str, dict[str, object]]
) -> WarningContext:
    return ctx.model_copy(
        update={
            "geometry_warnings": {
                chart_id: {WARN_TABLE_COLUMNS_OVERFLOW.code: [params]}
                for chart_id, params in by_chart.items()
            }
        }
    )


def test_fires_when_table_overflows_slot() -> None:
    """A recorded overflow produces one warning naming the table and both widths."""
    chart_id, ctx = _table_board()
    ctx = _overflowing(ctx, {chart_id: _overflow(chart_id, 479.0, 220.0)})
    warnings = detector.detect(ctx)
    assert len(warnings) == 1
    w = warnings[0]
    assert w.code == WARN_TABLE_COLUMNS_OVERFLOW.code
    assert w.chart == chart_id
    assert "479" in w.message and "220" in w.message
    assert w.fix is not None


def test_no_overflow_no_warning() -> None:
    """Empty capture (table fit its slot) yields nothing."""
    _chart_id, ctx = _table_board()
    assert detector.detect(ctx) == []


def test_one_warning_per_table() -> None:
    """Two overflowing tables produce two warnings, each keyed to its chart."""
    chart_id, ctx = _table_board()
    ctx = _overflowing(
        ctx,
        {
            chart_id: _overflow(chart_id, 479.0, 220.0),
            "other": _overflow("other", 300.0, 150.0),
        },
    )
    warnings = detector.detect(ctx)
    assert {w.chart for w in warnings} == {chart_id, "other"}


def _overflow_message(cause: dict[str, object] | None) -> str:
    chart_id, ctx = _table_board()
    ctx = _overflowing(ctx, {chart_id: _overflow(chart_id, 479.0, 220.0, cause)})
    (warning,) = detector.detect(ctx)
    return warning.message


def test_a_header_word_floor_is_named_with_its_word() -> None:
    message = _overflow_message(
        {
            "column": "org_id",
            "word_width": 131.4,
            "header_word": "Incomprehensibilities",
        }
    )
    assert message.endswith(
        " The 'org_id' column cannot go below 131px: "
        "the word 'Incomprehensibilities' in its header cannot be broken."
    )


def test_a_cell_word_floor_names_the_column_and_never_a_value() -> None:
    message = _overflow_message(
        {"column": "org_id", "word_width": 131.4, "header_word": None}
    )
    assert message.endswith(
        " The 'org_id' column cannot go below 131px: "
        "a word in its cells cannot be broken."
    )


def test_no_cause_adds_nothing() -> None:
    assert _overflow_message(None).endswith("220px available.")
