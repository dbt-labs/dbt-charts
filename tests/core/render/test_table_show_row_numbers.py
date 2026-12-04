"""Tests for style.table.row_numbers — leading index column.

Covers:
- Default rendering: no row_numbers config -> no extra column appears.
- visible=True renders a leading column with 1, 2, 3, ... for N data rows.
- header customizes the column header text (default "#").
- align customizes numeric alignment (default "right").
- Pagination continuity: page 2 shows N+1.. (NEVER resets to 1).
- Column width auto-scales against TOTAL row count (not per-page count).
- Summary/total rows render blank in the row-number cell.
- CF rules indexed by column name never target the row-number column
  (no column: "#" match inside the when_rules dict).
"""

from __future__ import annotations

import re
from typing import Any

from dbt_charts.core.render.render_result import RenderResult

from .._engine_render import render_chart_result
from .._pooled_table import visible_svg

# ---------------------------------------------------------------------------
# Renderer integration helpers
# ---------------------------------------------------------------------------


def _table_result(
    data: list[dict[str, Any]],  # type-state: explicit_any — test rows
    *,
    row_numbers: dict[str, Any] | None = None,  # type-state: explicit_any — YAML
    pagination: dict[str, Any] | None = None,  # type-state: explicit_any — YAML
    width: float = 600,
    variables: dict[str, Any] | None = None,  # type-state: explicit_any — run values
    controls: bool = False,
    **chart: Any,  # type-state: explicit_any — authored chart keys
) -> RenderResult:
    """A board of one table over `data`; pagination is off unless given."""
    style: dict[str, Any] = {  # type-state: explicit_any — authored chart style
        "pagination": pagination or {"enabled": False}
    }
    if row_numbers is not None:
        style["row_numbers"] = row_numbers
    return render_chart_result(
        {"type": "table", **chart, "style": style},
        data,
        width=width,
        variables=variables,
        controls=controls,
    )


def _table_svg(data: list[dict[str, Any]], **options: Any) -> str:
    result = _table_result(data, **options)
    assert not result.chart_errors, result.chart_errors
    assert isinstance(result.output, str)
    return result.output


def _row_number_text_values(svg: str) -> list[str]:
    """Return the rendered text of leaf ``<text>..</text>`` nodes.

    Row-number cells render as direct ``<text>N</text>``; numeric data cells
    render their digits inside ``<tspan>`` children. Scanning only ``<text>``
    leaf content captures the row-number column (and text columns) while
    excluding compact-formatted numeric cells, whose SI tokens (e.g. ``2000``→
    ``"2"``) would otherwise collide with row indices.

    Strips out the paginator <g> first — its page-number text elements
    overlap with row-number digits and would poison the scan.
    """
    body = re.sub(r'<g class="dbt-paginator"[^>]*>.*?</g>', "", svg, flags=re.DOTALL)
    texts = re.findall(r"<text[^>]*>([^<]*)</text>", body)
    return [t for t in texts if t]


_PAGES_OF_TEN = {"enabled": True, "mode": "pages", "page_rows": 10}


# ---------------------------------------------------------------------------
# Default off
# ---------------------------------------------------------------------------


class TestDefaultOff:
    def test_default_render_has_no_row_number_column(self) -> None:
        """Without row_numbers config, no leading '#' header appears."""
        data = [
            {"company": "Apex", "revenue": 500},
            {"company": "Bright", "revenue": 600},
            {"company": "Cedar", "revenue": 700},
        ]
        svg = _table_svg(data)
        # No '#' header should appear next to the "Company" column.
        assert ">#<" not in svg
        # No standalone cell text of "1", "2", "3" (the synthetic index values).
        rendered = _row_number_text_values(svg)
        assert "1" not in rendered
        assert "2" not in rendered
        assert "3" not in rendered


# ---------------------------------------------------------------------------
# visible=True renders the leading index column
# ---------------------------------------------------------------------------


class TestShowTrue:
    def test_show_renders_indices_one_two_three(self) -> None:
        data = [
            {"company": "Apex", "revenue": 1000},
            {"company": "Bright", "revenue": 2000},
            {"company": "Cedar", "revenue": 3000},
        ]
        rendered = _row_number_text_values(
            _table_svg(data, row_numbers={"visible": True})
        )
        # Each index appears as a standalone cell text.
        assert "1" in rendered
        assert "2" in rendered
        assert "3" in rendered

    def test_default_header_is_hash(self) -> None:
        data = [{"company": "Apex", "revenue": 1000}]
        rendered = _row_number_text_values(
            _table_svg(data, row_numbers={"visible": True})
        )
        assert "#" in rendered

    def test_custom_header_text(self) -> None:
        data = [{"company": "Apex", "revenue": 1000}]
        rendered = _row_number_text_values(
            _table_svg(data, row_numbers={"visible": True, "header": "Row"})
        )
        assert "Row" in rendered
        assert "#" not in rendered

    def test_default_align_is_right(self) -> None:
        """Default align=right -> the index cell uses text-anchor 'end'."""
        data = [{"company": "Apex", "revenue": 1000}]
        svg = _table_svg(data, row_numbers={"visible": True})
        # Look for the index "1" emitted with text-anchor="end".
        # Pattern: <text ... text-anchor="end" ...>1</text>
        assert re.search(r'<text[^>]*text-anchor="end"[^>]*>1</text>', svg) is not None

    def test_align_left_uses_start_anchor(self) -> None:
        """align=left -> text-anchor 'start'."""
        data = [{"company": "Apex", "revenue": 1000}]
        svg = _table_svg(data, row_numbers={"visible": True, "align": "left"})
        assert (
            re.search(r'<text[^>]*text-anchor="start"[^>]*>1</text>', svg) is not None
        )


# ---------------------------------------------------------------------------
# Pagination continuity
# ---------------------------------------------------------------------------


class TestPaginationContinuity:
    """Which page's row numbers are visible — the interactive-host contract
    (a single page renders per requested ``variables``). A static export
    instead pre-renders every page into a toggled group; that contract is
    covered by ``TestStaticMultiPagePagination`` in
    test_table_pagination_controls.py.
    """

    def _fifty_row_data(self) -> list[dict[str, Any]]:
        return [{"company": f"C{i:02d}", "revenue": i * 100} for i in range(1, 51)]

    def _page_rows(self, page: int) -> list[str]:
        svg = _table_svg(
            self._fifty_row_data(),
            row_numbers={"visible": True},
            pagination=_PAGES_OF_TEN,
            variables={"c_page": page},
            controls=True,
        )
        return _row_number_text_values(visible_svg(svg))

    def test_page_two_starts_at_eleven(self) -> None:
        """50 rows, page_rows=10: page 2 shows 11..20, never 1..10 again."""
        rendered = self._page_rows(2)
        # Page 2 indices: 11..20
        for idx in range(11, 21):
            assert str(idx) in rendered, (
                f"expected index {idx} on page 2; got {rendered}"
            )
        # And NOT 1..10 as standalone cells.
        for idx in range(1, 11):
            assert str(idx) not in rendered, (
                f"page 2 wrongly shows index {idx}; got {rendered}"
            )

    def test_page_five_last_page(self) -> None:
        """Page 5 of 50/10 shows 41..50."""
        rendered = self._page_rows(5)
        for idx in range(41, 51):
            assert str(idx) in rendered, (
                f"expected index {idx} on page 5; got {rendered}"
            )
        for idx in range(1, 41):
            assert str(idx) not in rendered, (
                f"page 5 wrongly shows index {idx}; got {rendered}"
            )

    def test_width_sized_to_total_row_count_not_per_page(self) -> None:
        """A 200-row table with page_rows=10 sizes the row-number column
        against 200 (3 digits) not 10 (2 digits). On any page the column
        should be wide enough for "200" not just "10".
        """
        data_big = [{"company": f"C{i:03d}", "revenue": i} for i in range(1, 201)]
        data_small = [{"company": f"C{i:03d}", "revenue": i} for i in range(1, 11)]
        svg_big = _table_svg(
            data_big, row_numbers={"visible": True}, pagination=_PAGES_OF_TEN
        )
        svg_small = _table_svg(
            data_small, row_numbers={"visible": True}, pagination=_PAGES_OF_TEN
        )

        # The x-offset of the SECOND column (company) should be greater in
        # the 200-row table because the row-number column is wider.
        def _company_header_x(svg: str) -> float:
            m = re.search(
                r'<text[^>]*x="([0-9.]+)"[^>]*>(?:<title>[^<]*</title>)?Company</text>',
                svg,
            )
            assert m is not None, f"no Company header found in {svg[:500]}"
            return float(m.group(1))

        x_big = _company_header_x(svg_big)
        x_small = _company_header_x(svg_small)
        assert x_big > x_small, (
            f"Company column x should grow with row count ({x_big=} {x_small=})"
        )


# ---------------------------------------------------------------------------
# Summary / total rows render blank in row-number cell
# ---------------------------------------------------------------------------


class TestSummaryRowsBlank:
    def test_summary_row_shows_blank_row_number(self) -> None:
        data = [
            {"company": "Apex", "revenue": 1000, "kind": "value"},
            {"company": "Bright", "revenue": 2000, "kind": "value"},
            {"company": "Subtotal", "revenue": 3000, "kind": "summary"},
            {"company": "Total", "revenue": 3000, "kind": "total"},
        ]
        svg = _table_svg(data, row_numbers={"visible": True}, row_role="kind")
        rendered = _row_number_text_values(svg)
        # The two value rows should be numbered 1 and 2.
        assert "1" in rendered
        assert "2" in rendered
        # Summary/total must NOT extend the sequence to 3 or 4.
        assert "3" not in rendered
        assert "4" not in rendered


# ---------------------------------------------------------------------------
# Width budgeting
# ---------------------------------------------------------------------------


class TestWidthBudgeting:
    """Row-number width must come out of the data columns' budget — not the
    table growing wider and overflowing its board cell."""

    def test_row_numbers_do_not_overflow_a_table_that_fit_without_them(self) -> None:
        """Auto-sized columns at a tight width: adding row_numbers must not
        newly overflow the card — elastic columns compress to absorb the gutter."""
        data = [{"a": 1.0, "b": 2.0, "c": 3.0, "d": 4.0, "e": 5.0}] * 5

        def codes(row_numbers: dict[str, Any] | None) -> set[str]:
            result = _table_result(data, row_numbers=row_numbers, width=300)
            return {w.code for w in result.warnings}

        assert "WARN-TABLE-COLUMNS-OVERFLOW" not in (
            codes({"visible": True}) - codes(None)
        )
