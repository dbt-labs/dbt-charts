"""Tests for table cell word-wrap support.

Long text values should wrap to multiple lines (tspan elements) instead of
being silently truncated with an ellipsis. Row heights grow to accommodate
wrapped content.
"""

from __future__ import annotations

import re

from ._engine_render import render_chart_svg
from ._pooled_table import visible_svg

# A long value with distinctive, common English words so we can assert
# individual fragments appear across wrapped tspan lines.
_LONG_TEXT = "Acme Corporation Annual Strategic Opportunity Review Pipeline Deal"
_LONG_TEXT_WORDS = _LONG_TEXT.split()
_SHORT_TEXT = "Acme"


def _make_table(style: dict | None = None) -> dict:
    return {"type": "table", **({"style": style} if style else {})}


def _text_group_tspans(svg: str) -> list[list[str]]:
    """Return, for each <text>…</text> group, the list of tspan inner texts.

    Single-tspan groups (e.g. numeric three-lane rendering) are returned
    as one-element lists; wrapped text cells appear as multi-element lists.
    """
    groups: list[list[str]] = []
    for m in re.finditer(r"<text\b[^>]*>(.*?)</text>", svg, re.DOTALL):
        body = m.group(1)
        tspans = re.findall(r"<tspan\b[^>]*>([^<]*)</tspan>", body)
        groups.append(tspans)
    return groups


def _wrapped_cell_groups(svg: str) -> list[list[str]]:
    """Only <text> groups with 2+ tspans — i.e. wrapped multi-line cells."""
    return [g for g in _text_group_tspans(svg) if len(g) >= 2]


def _table_height(svg: str) -> float:
    m = re.search(r'<svg[^>]+height="([^"]+)"', svg)
    assert m, "Could not find SVG height"
    return float(m.group(1))


def _has_ellipsis(svg: str) -> bool:
    return "…" in svg


def _render(chart, data, width, **kwargs):
    # The card fills the board, so `width` is the table's own width.
    flush = {"frame": {"margin": 0, "card_padding": 0}}
    return render_chart_svg(chart, data, width=width, style=flush, **kwargs)


def _capped(height: int) -> dict:
    """Board keys that cap the chart's slot: a table has no `height:` of its own."""
    return {"board": {"rows": [{"height": height, "rows": ["c"]}]}}


# ---------------------------------------------------------------------------
# Core wrap behavior: wrap produces data-row tspans with text fragments
# ---------------------------------------------------------------------------


class TestCellWrapProducesTspans:
    """Long text values wrap into multiple tspan elements inside one <text>."""

    def test_long_text_splits_across_tspans_in_one_text_group(self):
        """The wrapped cell emits a single <text> with multiple tspan children
        whose concatenation covers the original value."""
        chart = _make_table()
        # Width chosen to force wrap at the current default body font size.
        # If a future density bump shrinks body font further, this width
        # may need to drop again — the assertion below catches that.
        svg = _render(chart, [{"description": _LONG_TEXT}], 300)

        wrapped = _wrapped_cell_groups(svg)
        assert wrapped, "Expected at least one <text> group with multiple tspans"
        # Pick the group that contains fragments of our long text, not a
        # numeric three-lane group.
        match = next(
            (g for g in wrapped if any(w in " ".join(g) for w in _LONG_TEXT_WORDS)),
            None,
        )
        assert match is not None, (
            f"No wrapped group contained fragments of long text; groups={wrapped}"
        )
        assert len(match) >= 2, f"Expected 2+ tspans in wrapped data cell, got {match}"
        joined = " ".join(match).replace("  ", " ").strip()
        # Every word from the original must appear somewhere in the joined
        # tspan text — wrap must not drop content.
        for w in _LONG_TEXT_WORDS:
            assert w in joined, f"Word {w!r} missing from wrapped output: {joined!r}"

    def test_short_text_produces_single_line_cell(self):
        """Short text that fits in the column renders as one tspan (or one
        plain <text>), never a wrapped multi-tspan group."""
        chart = _make_table()
        svg = _render(chart, [{"name": _SHORT_TEXT}], 800)

        # No wrapped <text> group should contain SHORT_TEXT — it should
        # render as a single-line cell.
        wrapped = _wrapped_cell_groups(svg)
        for g in wrapped:
            assert _SHORT_TEXT not in " ".join(g), (
                f"Short text unexpectedly wrapped across tspans: {g}"
            )

    def test_wrap_produces_more_data_row_tspans_than_truncate(self):
        """Controlled comparison: the same long-text data with wrap: all
        produces strictly more tspans than with truncate (which cuts
        to a single line)."""
        data = [{"description": _LONG_TEXT}]
        chart_wrap = _make_table()
        chart_no_wrap = _make_table(style={"max_lines": 1})

        svg_wrap = _render(chart_wrap, data, 300)
        svg_no_wrap = _render(chart_no_wrap, data, 300)

        wrap_count = sum(len(g) for g in _text_group_tspans(svg_wrap))
        no_wrap_count = sum(len(g) for g in _text_group_tspans(svg_no_wrap))
        assert wrap_count > no_wrap_count, (
            f"wrap: all should emit more tspans than 1 "
            f"(got wrap={wrap_count}, no_wrap={no_wrap_count})"
        )


# ---------------------------------------------------------------------------
# wrap bounds how far a body cell wraps
# ---------------------------------------------------------------------------

_VERY_LONG_TEXT = " ".join([_LONG_TEXT] * 8)


class TestTableWrapBounds:
    def _render(self, style):
        chart = _make_table(style)
        return _render(chart, [{"description": _VERY_LONG_TEXT}], 300)

    def _lines(self, style):
        svg = self._render(style)
        cell = next(
            g for g in _text_group_tspans(svg) if _LONG_TEXT_WORDS[0] in " ".join(g)
        )
        return cell, svg

    def test_default_trims_an_outlier_to_the_lines_the_column_needs(self):
        data = [{"description": _SHORT_TEXT}] * 4 + [{"description": _VERY_LONG_TEXT}]
        svg = _render(_make_table(), data, 300)
        assert not _wrapped_cell_groups(svg)
        assert _has_ellipsis(svg)
        assert f'data-dbt-full="{_VERY_LONG_TEXT}"' in svg

    def test_default_cuts_nothing_when_every_cell_is_as_long(self):
        lines, svg = self._lines(None)
        assert len(lines) > 3
        assert "data-dbt-full" not in svg

    def test_p100_keeps_the_longest_cell_whole(self):
        data = [{"description": _SHORT_TEXT}] * 4 + [{"description": _VERY_LONG_TEXT}]
        chart = _make_table(style={"max_lines": "p100"})
        svg = _render(chart, data, 300)
        assert "data-dbt-full" not in svg
        assert _wrapped_cell_groups(svg)

    def test_all_draws_every_line(self):
        lines, svg = self._lines({"max_lines": "all"})
        assert len(lines) > 3
        assert "data-dbt-full" not in svg

    def test_a_line_count_is_the_limit(self):
        lines, svg = self._lines({"max_lines": 2})
        assert len(lines) == 2
        assert lines[-1].endswith("…")

    def test_square_lets_a_wide_column_pass_three_lines(self):
        lines, svg = self._lines({"max_lines": "square"})
        assert len(lines) > 3

    def test_one_is_one_line(self):
        svg = self._render({"max_lines": 1, "column_layout": {"overflow": "fit"}})
        assert not _wrapped_cell_groups(svg)
        assert _has_ellipsis(svg)
        assert f'data-dbt-full="{_VERY_LONG_TEXT}"' in svg


# ---------------------------------------------------------------------------
# Row height grows with wrapping
# ---------------------------------------------------------------------------


class TestRowHeightGrowsWithWrapping:
    """When cells wrap, the table SVG is taller than an equivalent single-line table."""

    def test_wrapped_table_strictly_taller_than_single_line(self):
        chart = _make_table()

        svg_long = _render(chart, [{"description": _LONG_TEXT}], 300)
        svg_short = _render(chart, [{"description": _SHORT_TEXT}], 300)

        height_long = _table_height(svg_long)
        height_short = _table_height(svg_short)

        assert height_long > height_short, (
            f"Wrapped table height ({height_long}) must exceed "
            f"single-line height ({height_short})"
        )

    def test_multi_row_heights_accumulate(self):
        """Three wrapped rows should be strictly taller than three single-line rows."""
        chart = _make_table()

        svg_long = _render(chart, [{"description": _LONG_TEXT}] * 3, 300)
        svg_short = _render(chart, [{"description": _SHORT_TEXT}] * 3, 300)

        assert _table_height(svg_long) > _table_height(svg_short)


# ---------------------------------------------------------------------------
# Paginated / height-constrained tables respect per-row heights
# ---------------------------------------------------------------------------


_PAGES_OF_TEN = {"pagination": {"enabled": True, "mode": "pages", "page_rows": 10}}


class TestPaginatedAndHeightConstrained:
    """Wrap must participate in pagination slicing and fixed-height row counts,
    otherwise tables inside sized containers overflow their box."""

    def _long_text_tspan_ys(self, svg: str) -> list[float]:
        ys: list[float] = []
        for m in re.finditer(r"<text\b[^>]*>(.*?)</text>", svg, re.DOTALL):
            body = m.group(1)
            if not any(w in body for w in _LONG_TEXT_WORDS):
                continue
            ys.extend(float(y) for y in re.findall(r'<tspan[^>]*y="([0-9.]+)"', body))
        return ys

    def _paginator_pages(self, svg: str) -> list[int] | None:
        """The page numbers the paginator shows, or None without a paginator."""
        paginator_m = re.search(
            r'<g class="dbt-paginator"[^>]*>(.*?)</g>', svg, re.DOTALL
        )
        if not paginator_m:
            return None
        return [
            int(t)
            for t in re.findall(
                r'<text[^>]*data-paginator-role="page"[^>]*>\s*(\d+)\s*</text>',
                paginator_m.group(1),
            )
        ]

    def test_fixed_height_with_wrap_does_not_overflow(self):
        """With a fixed height, wrapping must not push data rows below the box.
        Row heights must drive how many rows fit, not the uniform row_height."""
        # Wrap forces each row to take 3+ lines; 10 wrapped rows would need
        # far more than 200px. Per-row heights must cap the slice.
        data = [{"description": _LONG_TEXT} for _ in range(10)]
        chart = _make_table(style={"pagination": {"mode": "pages"}})
        svg = _render(chart, data, 300, **_capped(200))

        # Data-row tspan y-coords (inside wrapped <text> groups whose content
        # includes long-text fragments) must fit inside the 200px box.
        # Pre-fix, the uniform row_height / available arithmetic picked
        # ~6 wrapped rows whose tspans landed well below 200.
        data_tspan_ys = self._long_text_tspan_ys(svg)
        assert data_tspan_ys, "Expected at least one wrapped data-row tspan"
        assert max(data_tspan_ys) <= 200, (
            f"Wrapped data rows extend past fixed height=200 "
            f"(max y={max(data_tspan_ys)}) — per-row height slicing failed"
        )

    def test_fixed_height_pagination_handles_mixed_row_heights(self):
        """With fixed height + pagination and mixed short/long rows, *every*
        page must fit in the box. The pre-fix probe-leading-rows bug picked
        an ``effective`` page size that fit page 1 (all short) but overflowed
        later pages once the long rows kicked in.

        The static export draws every page: at least one must hold a
        long-wrapped row, and none may overflow the 300px height.
        """
        # First 10 rows short, next 10 long — a naive leading-rows probe
        # overestimates ``effective``.
        data = [{"description": _SHORT_TEXT} for _ in range(10)] + [
            {"description": _LONG_TEXT} for _ in range(10)
        ]
        chart = _make_table(style=_PAGES_OF_TEN)

        svg = _render(chart, data, 300, **_capped(300))

        # A static export draws every page, each sized to the slot; the live
        # page keeps `page_rows` and scrolls what the slot cannot hold.
        pages = {int(n) for n in re.findall(r'data-dbt-page-target="(\d+)"', svg)}
        assert len(pages) >= 2, f"Expected a multi-page table; saw pages {pages}"
        long_ys = self._long_text_tspan_ys(svg)
        assert long_ys, "No page rendered a long-wrapped row"
        assert max(long_ys) <= 300, (
            f"Wrapped data rows overflowed 300px (max y={max(long_ys)}) — "
            f"pagination probe unsafe"
        )

    def test_fixed_height_pagination_indicator_y_stable_across_pages(self):
        """In a fixed-height paginated wrap table the pagination indicator
        must sit at the same y-coordinate on every page, even when rows per
        page have wildly different heights. Otherwise controls wobble as the
        user clicks prev/next."""
        data = [{"description": _SHORT_TEXT} for _ in range(10)] + [
            {"description": _LONG_TEXT} for _ in range(10)
        ]
        chart = _make_table(style=_PAGES_OF_TEN)

        indicator_ys: set[float] = set()
        for page in range(1, 30):
            svg = visible_svg(
                _render(
                    chart,
                    data,
                    300,
                    variables={"c_page": page},
                    controls=True,
                    **_capped(400),
                )
            )
            page_nums = self._paginator_pages(svg)
            if not page_nums or page > max(page_nums):
                break
            # The active page text is the stable per-page anchor for y stability.
            ind_m = re.search(
                r'<text[^>]*\sy="([0-9.]+)"[^>]*data-pagination-current', svg
            )
            assert ind_m, f"Expected active-page <text> on page {page}"
            indicator_ys.add(float(ind_m.group(1)))

        assert len(indicator_ys) == 1, (
            f"Pagination indicator y wobbled across pages: saw {sorted(indicator_ys)}"
        )

    def test_paginated_table_height_reflects_wrapped_rows(self):
        """A paginated table with wrapping should size its height from the
        tallest page, not page_rows * uniform row_height."""
        data_wrap = [{"description": _LONG_TEXT} for _ in range(20)]
        data_plain = [{"description": _SHORT_TEXT} for _ in range(20)]

        chart = _make_table(
            style={"pagination": {"enabled": True, "mode": "pages", "page_rows": 5}}
        )

        svg_wrap = _render(chart, data_wrap, 300)
        svg_plain = _render(chart, data_plain, 300)

        assert _table_height(svg_wrap) > _table_height(svg_plain), (
            "Paginated table with wrapped rows must be taller than one with "
            "short rows — table_height must derive from per-row heights"
        )


# ---------------------------------------------------------------------------
# wrap: 1 keeps one line
# ---------------------------------------------------------------------------


class TestTruncateKeepsOneLine:
    """`style.table.max_lines: 1` cuts a long cell to one line."""

    def test_truncate_emits_ellipsis(self):
        # `fit`: a slot-squeezed single line truncates; `scroll` would widen it.
        chart = _make_table(
            style={"max_lines": 1, "column_layout": {"overflow": "fit"}},
        )
        svg = _render(chart, [{"description": _LONG_TEXT}], 300)
        assert _has_ellipsis(svg), "truncate must cut long text with an ellipsis"

    def test_wrap_three_does_not_cut_text_that_fits_in_three_lines(self):
        chart = _make_table()
        svg = _render(chart, [{"description": _LONG_TEXT}], 480)
        assert not _has_ellipsis(svg), (
            "a value that fits in three lines must wrap whole, not be cut"
        )

    def test_truncate_strictly_shorter_than_wrap_for_wrappable_text(self):
        data = [{"description": _LONG_TEXT}]
        chart_wrap = _make_table()
        chart_no_wrap = _make_table(style={"max_lines": 1})

        svg_wrap = _render(chart_wrap, data, 300)
        svg_no_wrap = _render(chart_no_wrap, data, 300)

        assert _table_height(svg_no_wrap) < _table_height(svg_wrap), (
            f"truncate should not grow the row; "
            f"one line={_table_height(svg_no_wrap)}, default={_table_height(svg_wrap)}"
        )


# ---------------------------------------------------------------------------
# Numeric cells stay in three-lane layout, not wrapped
# ---------------------------------------------------------------------------


class TestNumericCellsNotWrapped:
    """Numeric cells use the three-lane layout, never word-wrap."""

    def test_numeric_cell_renders_as_single_value(self):
        """A numeric value should appear verbatim (comma-formatted) in the
        SVG — never split by wrapping across tspans."""
        chart = _make_table()
        svg = _render(chart, [{"amount": 1234567890.0}], 200)

        # The formatted number renders as a single contiguous value tspan (the
        # theme SI default: 1234567890 -> "1.23" + "B"). Wrapping would split
        # the digits character-by-character across lines instead.
        assert ">1.23</tspan>" in svg, (
            "Numeric cell must render as a single value (SI-formatted), "
            "not split by wrap"
        )
        assert ">B</tspan>" in svg
