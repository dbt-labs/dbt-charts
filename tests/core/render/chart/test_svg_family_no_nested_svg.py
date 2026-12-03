"""Tests: a board's chart wrapper owns sizing, metadata and accessibility.

The shared chart wrapper (<g class="dbt-chart">) holds kpi, spark_bar, table and
callout content directly, with no redundant standalone <svg> viewport; the same
holds for a failed chart's error card.
"""

from __future__ import annotations

import re
from typing import Any

import pytest

from ..._kpi_board import kpi_svg
from ..._one_chart_board import chart_svg, render_chart_board

_SVG_OPEN_TAG = re.compile(r"<svg\b")
_DBT_CHART_CLASS = re.compile(r'class="[^"]*\bdbt-chart\b[^"]*"')
_SCORES = {"q": {"type": "values", "rows": [{"name": "Alice", "score": 95}]}}


def _table_svg(title: str, subtitle: str | None = None, **style: Any) -> str:
    chart: dict[str, Any] = {"type": "table", "query": "q", "title": title}
    if subtitle:
        chart["subtitle"] = subtitle
    return chart_svg(chart, _SCORES)


_INTERNAL_CASES = [
    ("kpi", {"value": "revenue"}, [{"revenue": 42000}]),
    ("spark_bar", {"x": "count", "y": "label"}, [{"label": "A", "count": 10}]),
    ("table", {}, [{"name": "Alice", "score": 95}]),
    ("callout", {"message": "Something went wrong"}, []),
]


@pytest.mark.parametrize(("chart_type", "kwargs", "data"), _INTERNAL_CASES)
def test_internal_renderer_has_no_nested_svg(
    chart_type: str, kwargs: dict[str, Any], data: list[dict[str, Any]]
) -> None:
    """KPI, spark_bar, table, callout: no redundant nested <svg>, wrapper present."""
    chart: dict[str, Any] = {"type": chart_type, **kwargs}
    queries = None
    if chart_type != "callout":
        chart["query"] = "q"
        queries = {"q": {"type": "values", "rows": data}}
    svg = chart_svg(chart, queries)
    assert len(_SVG_OPEN_TAG.findall(svg)) == 1
    assert _DBT_CHART_CLASS.search(svg)
    assert 'data-chart-width="' in svg


def test_callout_wrapper_carries_callout_class_and_id() -> None:
    svg = chart_svg({"type": "callout", "message": "Something went wrong"})
    assert "dbt-chart-callout" in svg
    assert 'id="chart-c"' in svg


def test_chart_error_fallback_has_no_nested_svg() -> None:
    rendered = render_chart_board(
        {"type": "line", "query": "q", "x": "x", "y": "missing", "title": "Errors"},
        {"q": {"type": "values", "rows": [{"x": 1, "y": 2}]}},
    )
    svg = rendered.output
    assert isinstance(svg, str)
    assert rendered.chart_errors
    assert len(_SVG_OPEN_TAG.findall(svg)) == 1
    assert "dbt-chart-callout" in svg


# ---------------------------------------------------------------------------
# Accessibility: aria-label, no native-tooltip <title> on wrappers
# ---------------------------------------------------------------------------


def test_kpi_render_chart_item_uses_aria_label_not_title() -> None:
    svg = kpi_svg({"value": "revenue", "label": "Total Revenue"}, [{"revenue": 42000}])
    # aria-label on the wrapper <g> carries the accessible label.
    # The wrapper must NOT emit a <title> as its first child (triggers browser native tooltip).
    assert 'aria-label="Total Revenue"' in svg
    assert 'aria-label="Total Revenue"><title>' not in svg


def test_render_chart_item_describes_the_chart_with_its_subtitle() -> None:
    svg = _table_svg("Revenue", "Last 30 days")
    assert 'role="group" aria-roledescription="chart"' in svg
    assert "<desc>Last 30 days</desc>" in svg


def test_chart_notes_not_in_aria_label() -> None:
    """Note must not appear in aria-label on the chart wrapper <g>.

    Browsers (Firefox) render aria-label on SVG <g> elements as a native hover
    tooltip. The accessible label carries only the chart title; the note is
    stored solely in data-chart-notes for programmatic access.
    """
    svg = kpi_svg(
        {"value": "revenue", "label": "Revenue", "notes": "some text"},
        [{"revenue": 42000}],
    )
    # aria-label carries the title only — no notes.
    assert 'aria-label="Revenue"' in svg
    aria_labels = re.findall(r'aria-label="([^"]*)"', svg)
    assert not any("some text" in lbl for lbl in aria_labels), (
        f"Note leaked into aria-label: {[lbl for lbl in aria_labels if 'some text' in lbl]}"
    )
    # No <title> tooltip either.
    assert "<title>Revenue — some text</title>" not in svg
    assert "<title>some text</title>" not in svg


def test_layout_item_notes_no_tooltip() -> None:
    """Layout-item notes must be stored in data-layout-notes only.

    aria-label on a bare SVG <g> causes Firefox to render a native hover tooltip.
    The layout-item wrapper must NOT carry aria-label or <title> when notes
    is set — those both trigger the browser tooltip. data-layout-notes is
    the right carrier for programmatic access.
    """
    from ..._svg_render import render_board_to_svg

    svg = render_board_to_svg(
        """
queries:
  q:
    type: values
    rows:
      - {name: Alice, score: 95}
charts:
  c:
    type: table
    query: q
    title: Revenue
tabs:
  Revenue:
    notes: Quarterly revenue KPI
    rows:
      - c
"""
    )
    assert 'data-layout-notes="Quarterly revenue KPI"' in svg
    assert "<title>Quarterly revenue KPI</title>" not in svg
    aria_labels = re.findall(r'aria-label="([^"]*)"', svg)
    assert not any("Quarterly revenue KPI" in lbl for lbl in aria_labels), (
        f"Layout item notes leaked into aria-label: "
        f"{[lbl for lbl in aria_labels if 'Quarterly revenue KPI' in lbl]}"
    )


# ---------------------------------------------------------------------------
# KPI and table inner <text><title> elements — no native tooltip triggers
# ---------------------------------------------------------------------------


def test_kpi_title_block_no_inner_title_when_not_truncated() -> None:
    """Short KPI title that fits without truncation must not emit an inner <title>."""
    svg = kpi_svg({"value": "revenue", "label": "Total Revenue"}, [{"revenue": 42000}])
    assert "<title>Total Revenue</title>" not in svg


def test_kpi_title_block_emits_inner_title_when_truncated() -> None:
    """Long KPI title truncated to '…' must emit <title> with the full text so
    users can hover to see the complete title."""
    long_title = "Total Revenue for Enterprise Segment by Partner Region Q4 2025"
    svg = kpi_svg(
        {"value": "revenue", "label": long_title, "style": {"label": {"max_lines": 1}}},
        [{"revenue": 42000}],
    )
    assert "…" in svg, "title should be truncated at one line"
    assert f"<title>{long_title}</title>" in svg


def test_table_column_header_has_no_inner_title_element() -> None:
    """Table column header <text> elements must not contain <title> children.

    Column headers render via <tspan> children (single or wrapped lines).
    The full display_name is always shown — no '...' truncation — so <title>
    is redundant and triggers the native browser tooltip.
    """
    svg = _table_svg("")
    assert "<title>Name</title>" not in svg
    assert "<title>Score</title>" not in svg


def test_table_title_block_no_inner_title_when_not_truncated() -> None:
    """Short table title that fits without truncation must not emit an inner <title>."""
    svg = _table_svg("Sales Data")
    assert "<title>Sales Data</title>" not in svg


def test_table_one_line_title_emits_inner_title_when_cut() -> None:
    """Table with title.max_lines=1 must emit inner <title> when text is cut."""
    from ..._svg_render import render_board_to_svg

    long_title = "Revenue performance by enterprise segment and partner region Q4 2025"
    svg = render_board_to_svg(
        f"""
queries:
  q:
    type: values
    rows:
      - {{name: Alice, score: 95}}
charts:
  c:
    type: table
    query: q
    title: {long_title}
    style:
      title:
        max_lines: 1
rows:
  - width: 220
    rows:
      - c
"""
    )
    assert "…" in svg, "a cut line ends in an ellipsis"
    assert f"<title>{long_title}</title>" in svg, (
        "a cut title must emit inner <title> so users can hover to read full title"
    )
