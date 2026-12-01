"""Tests for the text-truncation detector modules.

One detector per surface: chart_title, kpi_inline_fallback,
table_header, table_cell, callout_text, spark_label.  Each test builds a
WarningContext with the engine's warnings for the relevant surface and
asserts the detector fires.
"""

from __future__ import annotations

from typing import Any

from dbt_charts.core.diagnostics import (
    WARN_CALLOUT_TEXT_TRUNCATED,
    WARN_CHART_TITLE_TRUNCATED,
    WARN_KPI_ALIGN_OVERFLOW,
    WARN_KPI_INLINE_VARIANT_FALLBACK_TO_STACKED,
    WARN_KPI_LABEL_TRUNCATED,
    WARN_KPI_SUPPORT_TRUNCATED,
    WARN_PIE_SIZED_MODE_MISSES_GUARD,
    WARN_SPARK_LABEL_TRUNCATED,
    WARN_SUPPORT_TABLE_CELL_OVERFLOW,
    WARN_TABLE_TEXT_TRUNCATED,
)
from dbt_charts.core.render.warnings import (
    callout_text_truncated,
    chart_title_truncated,
    kpi_align_overflow,
    kpi_inline_fallback,
    kpi_label_truncated,
    kpi_support_truncated,
    pie_sized_mode_misses_guard,
    spark_label_truncated,
    support_table_cell_overflow,
    table_text_truncated,
)
from dbt_charts.core.render.warnings.base import WarningContext

from ...core._board_utils import make_test_resolved_board, make_test_resolved_chart


def _ctx(chart_id: str, rows: list[dict[str, Any]] | None = None) -> WarningContext:
    from dbt_charts.core.compile.models.chart.normalized import BarChart

    chart = BarChart(id=chart_id, type="bar", query_name="q", x="x", y="y")
    chart_rows = rows or [{"x": "a", "y": 1}]
    resolved = make_test_resolved_chart(chart, chart_rows)
    board = make_test_resolved_board(charts={resolved.id: resolved})
    return WarningContext(
        board_spec=board,
        chart_results={chart_id: chart_rows},
        geometry_warnings={},
        bound_diagnostics=[],
    )


# ── chart_title ────────────────────────────────────────────────────────────────


def _chart_title_ctx(*found: dict[str, Any]) -> WarningContext:
    from dbt_charts.core.compile.models.chart.normalized import BarChart

    chart = BarChart(id="c1", type="bar", query_name="q", x="x", y="y")
    rows: list[dict[str, Any]] = [{"x": "a", "y": 1}]
    resolved = make_test_resolved_chart(chart, rows)
    board = make_test_resolved_board(charts={resolved.id: resolved})
    return WarningContext(
        board_spec=board,
        chart_results={"c1": rows},
        geometry_warnings={"c1": {WARN_CHART_TITLE_TRUNCATED.code: list(found)}},
    )


def test_chart_title_detector_words_each_cut_the_engine_reports() -> None:
    ctx = _chart_title_ctx(
        {"chart_id": "c1", "authored_field": "title", "authored_text": "A Long Title"},
        {"chart_id": "c1", "authored_field": "subtitle", "authored_text": "A Subtitle"},
    )
    title, subtitle = chart_title_truncated.detect(ctx)
    assert title.code == WARN_CHART_TITLE_TRUNCATED.code
    assert title.chart == "c1"
    assert "A Long Title" in title.message
    assert title.path == "charts.c1.title"
    assert subtitle.path == "charts.c1.subtitle"
    assert "A Subtitle" in subtitle.message


def test_chart_title_detector_silent_when_the_engine_reports_no_cut() -> None:
    assert chart_title_truncated.detect(_chart_title_ctx()) == []


# ── kpi_label ─────────────────────────────────────────────────────────────────


def _engine_ctx(chart_id: str, code: Any, params: dict[str, Any]) -> WarningContext:
    ctx = _ctx(chart_id)
    ctx.geometry_warnings = {chart_id: {code.code: [{"chart_id": chart_id, **params}]}}
    return ctx


def test_kpi_label_detector_words_the_engine_warning() -> None:
    ctx = _engine_ctx(
        "k1", WARN_KPI_LABEL_TRUNCATED, {"authored_text": "A Very Long KPI Label"}
    )
    warnings = kpi_label_truncated.detect(ctx)
    assert len(warnings) == 1
    w = warnings[0]
    assert w.code == WARN_KPI_LABEL_TRUNCATED.code
    assert w.chart == "k1"
    assert "A Very Long KPI Label" in w.message
    assert w.path == "charts.k1.label"


def test_kpi_label_detector_is_silent_without_an_engine_warning() -> None:
    assert kpi_label_truncated.detect(_ctx("k2")) == []


def test_kpi_support_detector_words_the_engine_warning() -> None:
    ctx = _engine_ctx(
        "k1", WARN_KPI_SUPPORT_TRUNCATED, {"authored_text": "a long explainer"}
    )
    warnings = kpi_support_truncated.detect(ctx)
    assert len(warnings) == 1
    w = warnings[0]
    assert w.code == WARN_KPI_SUPPORT_TRUNCATED.code
    assert w.chart == "k1"
    assert "a long explainer" in w.message
    assert w.path == "charts.k1.support.label"


def test_kpi_support_detector_is_silent_without_an_engine_warning() -> None:
    assert kpi_support_truncated.detect(_ctx("k2")) == []


# ── kpi_inline_fallback ───────────────────────────────────────────────────────


def test_kpi_inline_fallback_detector_words_the_engine_warning() -> None:
    ctx = _engine_ctx(
        "k3", WARN_KPI_INLINE_VARIANT_FALLBACK_TO_STACKED, {"authored_text": "inline"}
    )
    warnings = kpi_inline_fallback.detect(ctx)
    assert len(warnings) == 1
    w = warnings[0]
    assert w.code == WARN_KPI_INLINE_VARIANT_FALLBACK_TO_STACKED.code
    assert w.chart == "k3"
    assert "k3" in w.message
    assert w.path == "charts.k3.style.variant"


def test_kpi_inline_fallback_detector_is_silent_without_an_engine_warning() -> None:
    assert kpi_inline_fallback.detect(_ctx("k4")) == []


# ── table_text ────────────────────────────────────────────────────────────────


def test_table_text_detector_fires_on_cell_truncation() -> None:
    ctx = _engine_ctx(
        "t2",
        WARN_TABLE_TEXT_TRUNCATED,
        {"authored_field": "description", "truncation_count": 1},
    )
    warnings = table_text_truncated.detect(ctx)
    assert len(warnings) == 1
    w = warnings[0]
    assert w.code == WARN_TABLE_TEXT_TRUNCATED.code
    assert "description" in w.message


def test_table_text_detector_folds_columns_into_one_warning_per_table() -> None:
    """One warning per table; each truncated column is a related location."""
    ctx = _ctx("t3")
    ctx.geometry_warnings = {
        "t3": {
            WARN_TABLE_TEXT_TRUNCATED.code: [
                {"chart_id": "t3", "authored_field": "notes", "truncation_count": 2},
                {"chart_id": "t3", "authored_field": "other", "truncation_count": 1},
            ]
        }
    }
    warnings = table_text_truncated.detect(ctx)
    assert len(warnings) == 1
    w = warnings[0]
    assert w.path == "charts.t3"
    assert "column(s) notes, other:" in w.message
    assert "3 value(s)" in w.message
    assert [(r.path, r.message) for r in w.related] == [
        ("charts.t3.style.columns.notes", "notes: 2 value(s) cut"),
        ("charts.t3.style.columns.other", "other: 1 value(s) cut"),
    ]


def test_table_text_detector_is_silent_without_an_engine_warning() -> None:
    assert table_text_truncated.detect(_ctx("t4")) == []


# ── callout_text ──────────────────────────────────────────────────────────────


def test_callout_text_detector_fires_on_hint_truncation() -> None:
    ctx = _engine_ctx(
        "cl1",
        WARN_CALLOUT_TEXT_TRUNCATED,
        {"authored_field": "hint", "authored_text": "A very long hint text"},
    )
    warnings = callout_text_truncated.detect(ctx)
    assert len(warnings) == 1
    w = warnings[0]
    assert w.code == WARN_CALLOUT_TEXT_TRUNCATED.code
    assert w.chart == "cl1"
    assert "hint" in w.message
    assert w.path == "charts.cl1.hint"


# ── spark_label ───────────────────────────────────────────────────────────────


def test_spark_label_detector_fires_on_label_truncation() -> None:
    ctx = _engine_ctx("s1", WARN_SPARK_LABEL_TRUNCATED, {"truncation_count": 2})
    warnings = spark_label_truncated.detect(ctx)
    assert len(warnings) == 1
    w = warnings[0]
    assert w.code == WARN_SPARK_LABEL_TRUNCATED.code
    assert w.chart == "s1"
    assert "2" in w.message  # truncation_count
    assert w.path == "charts.s1.y"


def test_kpi_align_overflow_detector_words_the_engine_warning() -> None:
    ctx = _engine_ctx("k9", WARN_KPI_ALIGN_OVERFLOW, {})
    warnings = kpi_align_overflow.detect(ctx)
    assert len(warnings) == 1
    w = warnings[0]
    assert w.code == WARN_KPI_ALIGN_OVERFLOW.code
    assert w.chart == "k9"
    assert "k9" in w.message
    assert w.path == "charts.k9.style.align"


def test_kpi_align_overflow_detector_is_silent_without_an_engine_warning() -> None:
    assert kpi_align_overflow.detect(_ctx("k10")) == []


def test_support_table_cell_overflow_detector_fires_once_per_chart() -> None:
    ctx = _ctx("s1")
    assert ctx.geometry_warnings is not None
    ctx.geometry_warnings["s1"] = {
        WARN_SUPPORT_TABLE_CELL_OVERFLOW.code: [
            {"chart_id": "s1", "detail": "46px needed, 22px per band"}
        ]
    }
    warnings = support_table_cell_overflow.detect(ctx)
    assert len(warnings) == 1
    w = warnings[0]
    assert w.code == WARN_SUPPORT_TABLE_CELL_OVERFLOW.code
    assert w.chart == "s1"
    assert "46px needed, 22px per band" in w.message
    assert w.path == "charts.s1.support_table"


def test_support_table_cell_overflow_detector_is_silent_without_an_engine_warning() -> (
    None
):
    assert support_table_cell_overflow.detect(_ctx("s2")) == []


# ── pie sized mode ──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────


def test_pie_sized_mode_detector_reports_the_mode_and_ratio() -> None:
    ctx = WarningContext(
        board_spec=make_test_resolved_board(charts={}),
        chart_results={},
        geometry_warnings={
            "p1": {
                WARN_PIE_SIZED_MODE_MISSES_GUARD.code: [
                    {"chart_id": "p1", "mode": "direct", "ratio": 0.41, "floor": 0.6}
                ]
            }
        },
    )
    (w,) = pie_sized_mode_misses_guard.detect(ctx)
    assert w.code == WARN_PIE_SIZED_MODE_MISSES_GUARD.code
    assert w.chart == "p1"
    assert w.path == "charts.p1.height"
    assert "direct labels" in w.message
    assert "41%" in w.message
    assert "60%" in w.message


def test_pie_sized_mode_engine_warning_reaches_its_detector() -> None:
    from dbt_charts.core.render.chart.geometry_warnings import collect_geometry_warnings
    from dbt_charts.core.render.engine import _WARNING_SINKS

    with collect_geometry_warnings() as found:
        _WARNING_SINKS["WARN-PIE-SIZED-MODE-MISSES-GUARD"](
            {"chart_id": "p2", "mode": "hybrid", "ratio": 0.5, "floor": 0.6}
        )
    ctx = WarningContext(
        board_spec=make_test_resolved_board(charts={}),
        chart_results={},
        geometry_warnings=found,
    )
    (w,) = pie_sized_mode_misses_guard.detect(ctx)
    assert w.chart == "p2"
    assert "hybrid" in w.message
