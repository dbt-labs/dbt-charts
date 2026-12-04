"""End-to-end pipeline tests for chart.support_table.

Goes board → engine plan → render and asserts the engine's output.
Confirms the support-table primitive threads through the public renderer.
"""

from __future__ import annotations

from typing import Any

from ._engine_render import render_chart_result, render_chart_svg


def _bar_with_support_table(entries: list[dict[str, Any]]) -> dict[str, Any]:
    """A vertical-bar chart with a support_table block.

    Orientation is pinned to vertical so the strip renders as rows above/below
    the plot (see _compiled_bar_horizontal_with_support_table for the
    column-block counterpart); "month" is a categorical string x that would
    otherwise auto-resolve to horizontal.
    """
    return {
        "type": "bar",
        "x": "month",
        "y": "revenue",
        "support_table": {"entries": entries},
        "style": {"orientation": "vertical"},
    }


def _bar_horizontal_with_support_table(
    entries: list[dict[str, Any]], style: dict[str, Any] | None = None
) -> dict[str, Any]:
    """A horizontal-bar chart with a support_table block.

    Horizontal bars swap the category axis onto y — support_table then
    renders as value columns beside the plot instead of rows above/below it.
    """
    return {
        "type": "bar",
        "x": "region",
        "y": "revenue",
        "support_table": {"entries": entries},
        "style": {"orientation": "horizontal", **(style or {})},
    }


_HBAR_DATA = [
    {"region": "East", "revenue": 100.0},
    {"region": "West", "revenue": 200.0},
    {"region": "North", "revenue": 150.0},
]


_SAMPLE_DATA = [
    {"month": "Jan", "revenue": 100.0},
    {"month": "Feb", "revenue": 200.0},
    {"month": "Mar", "revenue": 150.0},
]

_TEMPORAL_DATA = [
    {"date": "2024-01-01", "revenue": 100.0},
    {"date": "2024-02-01", "revenue": 200.0},
    {"date": "2024-03-01", "revenue": 150.0},
]


def _temporal_with_support_table(
    chart_type: str, entries: list[dict[str, Any]]
) -> dict[str, Any]:
    return {
        "type": chart_type,
        "x": "date",
        "y": "revenue",
        "support_table": {"entries": entries},
    }


def _position_refusal(chart: dict[str, Any], rows: list[dict[str, Any]]) -> str:
    result = render_chart_result(chart, rows, width=600)
    assert result.chart_errors, "the render raised nothing"
    return " ".join(error.message for error in result.chart_errors)


def test_render_bar_with_support_table_produces_svg_with_row_labels():
    # HIGH 2: pipeline test must go all the way to SVG and assert the
    # strip's text actually renders.
    chart = _bar_with_support_table(
        [{"source": "revenue", "format": "$.0f", "label": "REV"}]
    )
    svg = render_chart_svg(chart, _SAMPLE_DATA, width=600)
    # Label text must appear in the SVG output (left-stub by default).
    assert "REV" in svg
    # At least one per-x formatted cell value renders (raw value or format
    # output — both match the format-string contract).
    assert "$100" in svg or ">100<" in svg


def test_render_bar_support_table_missing_cell_and_default_label_in_svg():
    chart = _bar_with_support_table([{"source": "sample_size", "format": ",d"}])
    data = [
        {"month": "Jan", "revenue": 100.0, "sample_size": 10},
        {"month": "Feb", "revenue": 120.0, "sample_size": None},
    ]
    svg = render_chart_svg(chart, data, width=600)
    assert "Sample size" in svg
    assert ">-</text>" in svg
    assert ">NaN<" not in svg
    assert ">null<" not in svg


# =============================================================================
# REGRESSION: line/area + temporal x — strip must inherit parent x type
# =============================================================================


def test_line_temporal_x_support_table_no_crash():
    chart = _temporal_with_support_table(
        "line", [{"source": "revenue", "format": "$.0f"}]
    )
    # Must not raise
    svg = render_chart_svg(chart, _TEMPORAL_DATA, width=600)
    assert svg  # non-empty SVG means the engine drew it


def test_area_temporal_x_support_table_no_crash():
    chart = _temporal_with_support_table(
        "area", [{"source": "revenue", "format": "$.0f"}]
    )
    svg = render_chart_svg(chart, _TEMPORAL_DATA, width=600)
    assert svg


# =============================================================================
# TEMPORAL/DATE-LIKE ORDINAL SAMPLING — over-40-row bypass
# =============================================================================


# ── per_series row order regression tests ────────────────────────────────
#
# These tests drive the engine's stack-vs-non-stack support-table branch
# end-to-end (compile → render).


# ── per_series COLUMN order regression tests ──
#
# Column order reads left to right in the chart's own stack order, on both
# placements. _column_edges lists every column in authored/series_order
# order, left to right on screen, regardless of whether the block sits at
# position "left" or "right" -- a reader maps visual column N to the chart's
# own segment N by screen position, the same way the source/aggregate columns
# already read left to right in authored order. Series order is never
# reversed to chase which screen edge is "closest to the plot".


# =============================================================================
# CADENCE DOWNSAMPLING — band cadence finer than label cadence
# =============================================================================


# ---------------------------------------------------------------------------
# Grouped-by-default bars: strip rows must be alphabetical (not reverse).
# Regression for the is_stacked_bar predicate that was not guarded against
# the new stack=None + color → grouped default.
# ---------------------------------------------------------------------------


# ---------------------------------------------------------------------------
# Period filter must NOT fire when bands are wide enough to show all cells.
# Regression: for weekly ISO-date data over a short range, the ordinal
# bucketed-time path set axis.values to 2 monthly openers and the period
# filter restricted strip cells to those 2 positions — making the data
# table look like scattered numbers instead of a proper cell-per-band table.
# ---------------------------------------------------------------------------


# =============================================================================
# by_measure multi-y support_table pipeline tests
# =============================================================================


# =============================================================================
# Continuous-axis tick density: period_filter supersedes sampling
# =============================================================================
#
# When a chart has a finer-grained x-axis than its label cadence (e.g. 365
# daily rows displayed with monthly labels), the engine applies a
# label_period_filter_expr to keep one cell per label period. A sampling
# transform must NOT also be injected: sampling is computed from raw data row
# count (365 > 40 → step=10), but with the period filter already restricting
# output to 12 cells, sampling would further thin to 2 cells — an incorrect
# result. When period_filter is in effect, sampling must be suppressed.


# ---------------------------------------------------------------------------
# V2 renderer parity: support_table strip thinning
# ---------------------------------------------------------------------------


# =============================================================================
# BOARD RENDER PATH — render_resolved_chart is called directly by
# rendering.py's board pipeline (no chart.support_table available, only
# resolved.support_table). generate_vega_lite_spec / render_chart apply the
# post-pass themselves and don't exercise this path.
# =============================================================================


# =============================================================================
# GROUPED VS STACKED: per_series LAYS OUT THE WAY THE CHART LAYS OUT ITS SERIES
# =============================================================================


# ---------------------------------------------------------------------------
# A bottom strip clears whatever tilt the x labels were drawn at
# ---------------------------------------------------------------------------
