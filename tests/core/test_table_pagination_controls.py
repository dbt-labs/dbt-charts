"""Tests for interactive table pagination controls and URL state.

Proves, through a full-board render of a one-table board:
1. The ``<chart>_page`` variable slices data by page number (not just the first).
2. A right-aligned paginator <g> is emitted when data overflows the page_rows or
   the height budget.
3. The paginator uses chevrons + a windowed sequence of page numbers, with
   the active page emphasized and disabled chevrons shown in a muted tone.
4. The chart's page variable name is used in the click handlers.
5. No paginator when all data fits or pagination is disabled.
6. Page number extracted from the variables dict drives which rows render.
"""

from __future__ import annotations

import html
import json
import re
from typing import Any

from dbt_charts.core.render.controls import controls_language, interactive_controls

from ._engine_render import render_chart_svg
from ._pooled_table import visible_svg

_PAGE_VAR = "c_page"
_FLUSH = {"frame": {"margin": 0, "card_padding": 0}}


def _svg(
    chart: dict[str, Any],  # type-state: explicit_any — authored chart YAML
    rows: list[dict[str, Any]],  # type-state: explicit_any — test rows
    *,
    height: int | None = None,
    **kwargs: Any,  # type-state: explicit_any — render_chart_svg keywords
) -> str:
    """`render_chart_svg` with the card filling the board, so the board's `width` is
    the table's own. A table has no `height:`; `height` is the layout row around it,
    the whole slot it paginates into."""
    if height is not None:
        kwargs["board"] = {"rows": [{"height": height, "rows": ["c"]}]}
    return render_chart_svg(chart, rows, style=_FLUSH, **kwargs)


def _paged(page_rows: int, **chart: Any) -> dict[str, Any]:
    """A table chart with pagination on, ``page_rows`` rows to a page."""
    return {
        "type": "table",
        "style": {
            "pagination": {"enabled": True, "mode": "pages", "page_rows": page_rows}
        },
        **chart,
    }


def _chart_viewbox_height(svg: str) -> float:
    """The height of the chart's own ``<svg>`` viewBox: the slot the board gives it."""
    heights = re.findall(
        r'<svg[^>]+viewBox="0 0 [\d.]+ ([\d.]+)"',
        svg[: svg.index('data-chart-id="c"')],
    )
    assert heights, "chart viewBox not found"
    return float(heights[-1])


def _make_data(n: int) -> list[dict[str, str]]:
    """Generate n rows of test data."""
    return [{"name": f"row_{i}", "value": str(i)} for i in range(1, n + 1)]


def _find_paginator_group(svg: str, var_name: str) -> str:
    """Return the inner SVG of the paginator <g> for the given page-var."""
    m = re.search(
        rf'<g class="dbt-paginator" data-paginator="{re.escape(var_name)}">'
        r"(.*?)</g>",
        svg,
        re.DOTALL,
    )
    assert m, f"paginator group for {var_name!r} not found"
    return m.group(1)


def _find_active_page_text(svg: str, var_name: str) -> str:
    """Return the <text> element marked as the current/active page."""
    m = re.search(
        rf'<text[^>]*data-pagination-current="{re.escape(var_name)}"[^>]*>'
        r"[^<]*</text>",
        svg,
    )
    assert m, f"active-page text for {var_name!r} not found"
    return m.group(0)


class TestAutoShrinkOverridesTruncationFooter:
    """When pagination is enabled and the cell can't fit page_rows rows,
    the renderer must auto-shrink and paginate — never fall back to the
    "+N" truncation footer. When pagination is disabled, the
    renderer must use the table's natural height and render all rows instead.
    """

    def test_overflow_in_small_cell_paginates_not_truncates(self) -> None:
        """30 rows, page_rows=20, cell that fits ~10 rows → paginator, no footer."""
        svg = _svg(_paged(20), _make_data(30), width=600, height=300)

        assert "dbt-paginator" in svg, "small-cell overflow should paginate"
        assert "more rows" not in svg, (
            "auto-shrink path must replace the truncation footer when "
            "pagination is enabled"
        )

    def test_pagination_disabled_ignores_height_clamp_and_renders_all_rows(
        self,
    ) -> None:
        """Explicit ``pagination.enabled: false`` means no hidden rows."""
        chart = {
            "type": "table",
            "style": {"pagination": {"enabled": False}},
        }
        svg = _svg(chart, _make_data(30), width=600, height=200)

        assert 'class="dbt-paginator"' not in svg
        assert "more rows" not in svg
        assert "row_30" in svg

    def test_pagination_disabled_five_row_table_does_not_drop_last_row(
        self,
    ) -> None:
        """Regression for #146: a 5-row static table must not render 4 + footer."""
        chart = {
            "type": "table",
            "style": {"pagination": {"enabled": False}},
        }
        svg = _svg(chart, _make_data(5), width=600, height=150)

        assert 'class="dbt-paginator"' not in svg
        assert "more rows" not in svg
        assert "row_5" in svg


class TestPaginationControlsInSvg:
    """A live host's table emits a right-aligned paginator.

    Visual contract: a ``<g class="dbt-paginator" data-paginator="<chart>_page">``
    group containing a leading chevron, a windowed sequence of page numbers
    (with ellipsis placeholders for hidden ranges), and a trailing chevron.
    The active page text element carries ``data-pagination-current``;
    clickable items get an invisible ``<rect>`` naming the page it opens.
    Static exports render a different, JS-toggled contract
    (``TestStaticMultiPagePagination`` below).
    """

    def _render(self, page_rows: int, rows: int, page: str | None = None) -> str:
        return _svg(
            _paged(page_rows),
            _make_data(rows),
            width=600,
            controls=True,
            variables={_PAGE_VAR: page} if page else None,
        )

    def test_paginator_group_present_when_multi_page(self) -> None:
        inner = _find_paginator_group(self._render(5, 20), _PAGE_VAR)
        assert "‹" in inner  # leading chevron
        assert "›" in inner  # trailing chevron
        # No "Page X of Y" prose — bare numbers + chevrons + ellipses only.
        assert "Page " not in inner

    def test_no_pagination_controls_when_single_page(self) -> None:
        svg = self._render(50, 10)

        assert _PAGE_VAR not in svg
        assert 'class="dbt-paginator"' not in svg

    def test_no_pagination_controls_when_disabled(self) -> None:
        svg = _svg(
            {"type": "table", "style": {"pagination": {"enabled": False}}},
            _make_data(100),
            width=600,
            controls=True,
        )

        assert _PAGE_VAR not in svg
        assert 'class="dbt-paginator"' not in svg

    def test_page_from_variables_shows_correct_data(self) -> None:
        svg = visible_svg(self._render(5, 20, "2"))

        assert "row_6" in svg
        assert "row_10" in svg
        # Page 1 rows should NOT be visible (use word boundary to avoid
        # matching row_1 inside row_10/row_11/etc.)
        assert not re.search(r"\brow_1\b", svg)
        assert "row_5" not in svg

    def test_clickable_items_name_a_page_target_and_no_variable(self) -> None:
        inner = _find_paginator_group(self._render(5, 20), _PAGE_VAR)

        rects = re.findall(r"<rect[^>]*/>", inner)
        # A pooled table pages in the page: its buttons name a target for the
        # table runtime and never a variable for the controls runtime. No
        # onclick — code never ships inside a board.
        clickable = [r for r in rects if "data-dbt-page-target" in r]
        assert clickable, "no hit-rects naming a page target in paginator"
        assert not any("data-dbt-page-var" in r for r in rects)
        assert not any("updateVariable" in r for r in rects)
        for rect in clickable:
            assert 'fill="transparent"' in rect
            # The pointer cursor is the host's rule on the class, not an inline style.
            assert 'class="dbt-page-target"' in rect

    def test_first_page_prev_chevron_is_disabled(self) -> None:
        """On page 1 the prev chevron renders in the disabled tone with no
        click handler — disabled state is signaled by color, not opacity."""
        inner = _find_paginator_group(self._render(5, 20), _PAGE_VAR)

        prev = re.search(
            r'<text[^>]*data-paginator-role="prev"[^>]*>[^<]*</text>', inner
        )
        assert prev, "prev chevron <text> not found"
        assert "onclick" not in prev.group(0)
        assert not re.search(rf"updateVariable\('{_PAGE_VAR}', '0'\)", inner), (
            "disabled prev should not emit a click handler"
        )

    def test_last_page_next_chevron_is_disabled(self) -> None:
        svg = self._render(5, 20, "4")

        assert "row_16" in svg
        assert "row_20" in svg
        inner = _find_paginator_group(svg, _PAGE_VAR)
        next_ch = re.search(
            r'<text[^>]*data-paginator-role="next"[^>]*>[^<]*</text>', inner
        )
        assert next_ch, "next chevron <text> not found"
        assert "onclick" not in next_ch.group(0)

    def test_out_of_range_page_previous_targets_last_page_minus_one(self) -> None:
        svg = visible_svg(self._render(5, 20, "9"))

        inner = _find_paginator_group(svg, _PAGE_VAR)
        targets = [int(t) for t in re.findall(r'data-dbt-page-target="(\d+)"', inner)]
        assert targets and max(targets) <= 4
        assert 3 in targets
        assert f'data-pagination-current="{_PAGE_VAR}"' in svg
        assert ">4</text>" in _find_active_page_text(svg, _PAGE_VAR)

    def test_active_page_has_emphasis_weight(self) -> None:
        """Current page renders at the theme's active weight (default 600)
        and is marked with ``data-pagination-current``. Other page numbers
        render at the inactive weight (default 400)."""
        svg = visible_svg(self._render(10, 30, "2"))

        active = _find_active_page_text(svg, _PAGE_VAR)
        assert 'font-weight="600"' in active
        m = re.search(r">(\s*\d+\s*)</text>", active)
        assert m and m.group(1).strip() == "2"

        inner = _find_paginator_group(svg, _PAGE_VAR)
        inactive_texts = [
            t
            for t in re.findall(r"<text[^>]*>[^<]*</text>", inner)
            if "data-pagination-current" not in t
            and re.search(r">\s*[13]\s*</text>", t)
        ]
        assert inactive_texts, "no inactive page-number text elements found"
        for t in inactive_texts:
            assert 'font-weight="400"' in t

    def test_paginator_uses_tabular_figures(self) -> None:
        inner = _find_paginator_group(self._render(5, 20), _PAGE_VAR)
        text_elems = re.findall(r"<text[^>]*>[^<]*</text>", inner)
        assert text_elems
        for t in text_elems:
            assert "tabular-nums" in t

    def test_paginator_right_anchored(self) -> None:
        """The paginator hugs the right edge of the table: its rightmost item
        sits right of every table cell."""
        svg = self._render(5, 20)
        inner = _find_paginator_group(svg, _PAGE_VAR)
        xs = [float(m.group(1)) for m in re.finditer(r'<text x="([\d.]+)"', inner)]
        assert xs, "no paginator text centers found"
        cell_xs = [
            float(m.group(1))
            for m in re.finditer(r'<text x="([\d.]+)"[^>]*>row_\d+</text>', svg)
        ]
        assert cell_xs, "no table cells found"
        assert max(xs) > max(cell_xs)


class TestPaginationViewBoxContainment:
    """Pagination controls must render within the chart's drawn extent.

    Regression: when the caller passes an explicit height that doesn't
    account for pagination, the renderer previously skipped reserving
    pagination_control_height and drew pagination below the viewBox, so
    the board layout clipped the control text. The renderer must always
    reserve space when pagination will fire — height-limited or
    page_rows-limited — and shrink visible rows accordingly.
    """

    def _pagination_text_y(self, svg: str, var_name: str) -> float:
        """Return the y-baseline of the active page text element, or NaN."""
        import math

        m = re.search(
            rf'<text x="[^"]+" y="([\d.]+)"[^>]*data-pagination-current="'
            rf'{re.escape(var_name)}"',
            svg,
        )
        return float(m.group(1)) if m else math.nan

    def test_height_limited_pagination_fits_in_viewbox(self) -> None:
        """Height forces pagination (data > max_rows, data <= page_rows).

        Leaderboard-shaped case: 12 rows, page_rows=20 (default), but the
        allotted height only fits 11 rows + pagination. Pagination must
        appear and stay within viewBox.
        """
        # Use a height tight enough to force pagination regardless of the
        # current default row height (densification shrinks row.height
        # over time). 200px leaves room for only a few rows after
        # title/subtitle/header — well below 12.
        chart = {
            "type": "table",
            "title": "Most Visited Museums",
            "subtitle": "C1 — Auto-sized, no column config",
            "style": {"pagination": {"mode": "pages"}},
        }
        svg = _svg(chart, _make_data(12), width=544, height=200)

        # Confirm pagination actually fired (otherwise test is vacuous).
        # The paginator group is only emitted when there's >1 page, so its
        # presence is enough — we don't have to extract the page count.
        assert "dbt-paginator" in svg, "pagination expected for 12 rows in 200px"

        y = self._pagination_text_y(svg, _PAGE_VAR)
        vb_h = _chart_viewbox_height(svg)
        # Pagination text baseline + descender headroom (~3px for 11px font)
        # must fit within the viewBox. A small margin (1px) guards against
        # sub-pixel drift from font metrics.
        assert y + 3 <= vb_h, (
            f"pagination text baseline y={y} + descender 3 exceeds viewBox "
            f"height {vb_h}; controls are clipped"
        )

    def test_pagesize_limited_pagination_fits_in_viewbox(self) -> None:
        """Page_size forces pagination (data > page_rows) — the case the old
        code handled. This guard prevents regression."""
        svg = _svg(_paged(5), _make_data(20), width=544, height=400)

        assert "dbt-paginator" in svg
        y = self._pagination_text_y(svg, _PAGE_VAR)
        vb_h = _chart_viewbox_height(svg)
        assert y + 3 <= vb_h


class TestStaticMultiPagePagination:
    """A static export (no interactive host — the default, matching ``dct
    render``) must ship pagination controls that actually work: every page's
    rows are pre-rendered into a toggle group and a small inline script
    (table_pagination.js) flips visibility on click, instead of an
    ``onclick=updateVariable(...)`` handler with no runtime present to answer
    it (ERR: ReferenceError when the exported HTML/SVG is opened standalone).
    """

    def _render(self, rows: int, page_rows: int = 5, **kwargs: Any) -> str:
        return _svg(_paged(page_rows), _make_data(rows), width=600, **kwargs)

    def test_no_update_variable_onclick_in_static_export(self) -> None:
        svg = self._render(20)

        assert "updateVariable" not in svg, (
            "a static export must never emit a call to a runtime "
            "(variables.js) it does not ship"
        )
        assert 'data-dbt-page-target="2"' in svg

    def test_every_page_rows_present_toggled_by_display(self) -> None:
        """All 4 pages' rows are in the DOM; only the current page is visible."""
        svg = self._render(20)  # 4 pages of 5

        for row_name in ("row_1", "row_10", "row_15", "row_20"):
            assert row_name in svg, f"{row_name} missing — not every page was rendered"

        groups = re.findall(
            r'<g class="dbt-table-page" data-dbt-table-page="c" '
            r'data-page="(\d)" style="display:([^"]*)">',
            svg,
        )
        assert [p for p, _ in groups] == ["1", "2", "3", "4"]
        displays = dict(groups)
        assert displays["1"] == ""
        assert displays["2"] == "none"
        assert displays["3"] == "none"
        assert displays["4"] == "none"

    def test_variables_page_selects_initially_visible_group(self) -> None:
        """A variables-supplied page still picks which pre-rendered group starts visible."""
        svg = self._render(20, variables={_PAGE_VAR: "3"})

        groups = dict(
            re.findall(
                r'data-dbt-table-page="c" data-page="(\d)" style="display:([^"]*)"',
                svg,
            )
        )
        assert groups["3"] == ""
        assert groups["1"] == "none"

    def test_pagination_script_embedded_when_multi_page(self) -> None:
        svg = self._render(20)

        assert "<script" in svg
        assert "data-dbt-page-target" in svg
        assert "data-dbt-table-page" in svg

    def test_no_script_when_single_page(self) -> None:
        """A table that fits on one page ships no pagination script at all."""
        svg = self._render(10, page_rows=50)

        assert "<script" not in svg
        assert "dbt-table-page" not in svg

    def test_pre_rendered_pages_capped_regardless_of_total_rows(self) -> None:
        """Export size must not scale with total row count.

        A table whose real page count exceeds the static-export cap only
        pre-renders up to the cap; rows past it are never drawn, and the
        paginator itself never links to an unrendered page — clicking a
        capped-out target would otherwise blank the table (JS finds no
        matching toggle group)."""
        max_pages = 20

        n_rows = (max_pages + 5) * 5
        svg = self._render(n_rows)

        groups = re.findall(r'data-dbt-table-page="c" data-page="(\d+)"', svg)
        assert [int(p) for p in groups] == list(range(1, max_pages + 1))
        assert f"row_{n_rows}" not in svg, "rows past the cap must never render"

        targets = {int(t) for t in re.findall(r'data-dbt-page-target="(\d+)"', svg)}
        assert max(targets) <= max_pages, (
            "paginator must never link to a page beyond what was pre-rendered"
        )
        assert ">25</text>" in svg, "the pager keeps the true last page"
        assert "Showing pages" not in svg, "no generated English cap note"

    def test_explicit_height_is_not_grown_past_when_capped(self) -> None:
        """An explicit height:, once past sizing, is an invariant the renderer
        must not silently exceed -- a grid: layout places siblings at a
        precomputed pixel_y that a table's actual height never corrects
        (unlike rows:/cols:, which read it back), so growing past an
        explicit height paints into whatever the grid placed below.
        """
        n_rows = (20 + 5) * 5

        for explicit_height in (300, 400):
            svg = self._render(n_rows, height=explicit_height)
            assert _chart_viewbox_height(svg) <= explicit_height, (
                f"explicit height={explicit_height} must not be exceeded "
                f"even when the table is static-export-capped"
            )

    def test_no_cap_note_when_total_pages_within_cap(self) -> None:
        """A table whose real page count fits the cap has no disabled pages."""
        svg = self._render(20)  # 4 pages — well under the cap

        assert "static export" not in svg.lower()


class TestStripPaginationChrome:
    """PNG/PDF (and any other rasterizer) must not show dead pagination controls.

    They rasterize the same board SVG the static-multi-page path draws, but
    can never run ``table_pagination.js`` — the visible page's paginator
    would look clickable and do nothing. ``strip_pagination_chrome`` removes
    that one ``<g>`` before the SVG is handed to a rasterizer; the rows stay.
    """

    def test_removes_paginator_group_keeps_rows(self) -> None:
        from dbt_charts.core.render.svg_utils import strip_pagination_chrome

        svg = _svg(_paged(5), _make_data(20), width=600)
        assert "dbt-paginator" in svg  # sanity: chrome is present pre-strip

        stripped = strip_pagination_chrome(svg)

        # The visible, clickable-looking markup is gone. The pagination
        # script's own inert source text (never executed by a rasterizer)
        # is left alone, same as chart_interactivity.js always is — a
        # <script> element paints no pixels, so it isn't the dead-looking
        # affordance this guards against.
        assert 'class="dbt-paginator"' not in stripped
        assert "row_1" in stripped, "page-1 rows must survive stripping"
        # The row-range label is content ("how much am I not seeing?"), not
        # clickable-looking chrome -- it must survive even though it used to
        # live inside the stripped <g class="dbt-paginator"> group.
        assert "1–5 / 20" in stripped

    def test_no_op_on_single_page_table(self) -> None:
        from dbt_charts.core.render.svg_utils import strip_pagination_chrome

        svg = _svg(_paged(50), _make_data(10), width=600)

        assert strip_pagination_chrome(svg) == svg


class TestPaginatorRowRangeLabel:
    """The paginator states what it pages: "N–M / T" left of the chevrons.

    An unlabeled ``‹ 1 2 … 37 ›`` reads as "37 pages of dashboards I
    apparently created", not "this table has 37 pages of rows".
    """

    def _render(self, page_rows: int, rows: int, page: str, width: float) -> str:
        return _svg(
            _paged(page_rows),
            _make_data(rows),
            width=width,
            controls=True,
            variables={_PAGE_VAR: page},
        )

    def test_middle_page_shows_its_own_row_range(self) -> None:
        assert "21–30 / 50" in self._render(10, 50, "3", 600)

    def test_short_last_page_reports_its_real_end_not_page_times_page_rows(
        self,
    ) -> None:
        """41 rows at 20/page: page 3 is a 1-row tail — its end is the real
        last row (41), never ``page * page_rows`` (60).
        """
        assert "41–41 / 41" in self._render(20, 41, "3", 600)

    def test_absent_when_table_is_not_paginated(self) -> None:
        svg = _svg({"type": "table"}, _make_data(5), width=600, controls=True)

        assert re.search(r"\d+–\d+ / \d+", svg) is None

    def test_label_dropped_when_it_would_collide_with_the_pager(self) -> None:
        """The label's guard (padding + label_w <= cursor_left) is new
        behavior with its own branch -- delete the guard and every other
        test in this class still passes at width=600, where there is
        always room. A realistic narrow card (a 4-6 column grid) is where
        the branch actually flips.
        """
        svg = visible_svg(self._render(10, 50, "3", 160))

        assert re.search(r"\d+–\d+ / \d+", svg) is None
        # Dropping the label must not drop the pager itself.
        assert "dbt-paginator" in svg

    def test_label_kept_when_it_fits(self) -> None:
        """Same chart/page as the collision test above, at a width where
        the label and the right-anchored pager both fit -- proves the
        collision test's absence is the guard firing, not the label being
        broken at this chart's geometry generally.
        """
        assert "21–30 / 50" in self._render(10, 50, "3", 320)


class TestPooledPagerStaysUnderPageOneRows:
    """A board sizes a pooled table's card for page 1, the pager under its rows
    (the sizing pass reads no page variable); a taller page the browser opens
    scrolls inside that body and leaves the pager where it is.
    """

    def test_pager_stays_put_when_a_taller_page_opens(self) -> None:
        chart = _paged(5)
        chart["style"]["columns"] = {"note": {"width": 60, "visible": True}}
        # page 1 (rows 1-5) is uniform height; row_7, on page 2 (rows 6-10),
        # wraps its narrow "note" column into many lines and makes page 2
        # much taller.
        long_value = "x" * 200
        data = [
            {"name": f"row_{i}", "note": long_value if i == 7 else "ok"}
            for i in range(1, 16)
        ]

        def _render(page: int) -> str:
            return visible_svg(
                _svg(
                    chart,
                    data,
                    width=600,
                    controls=True,
                    variables={_PAGE_VAR: str(page)},
                )
            )

        def _prev_text_y(svg: str) -> float:
            # The "prev" chevron glyph always renders (disabled on page 1,
            # live from page 2 on) -- a reliable y-anchor on every page.
            m = re.search(
                r'<text x="[\d.]+" y="([\d.]+)"[^>]*data-paginator-role="prev"',
                svg,
            )
            assert m, svg
            return float(m.group(1))

        def _table_height(svg: str) -> float:
            m = re.search(r'<svg[^>]+width="[\d.]+" height="([\d.]+)"', svg)
            assert m, svg
            return float(m.group(1))

        def _rows_end(svg: str) -> float:
            m = re.search(r'data-dbt-rows-end="([\d.]+)"', svg)
            assert m, svg
            return float(m.group(1))

        svg_page1 = _render(1)
        svg_page2 = _render(2)

        assert _rows_end(svg_page1) == _rows_end(svg_page2)
        assert _prev_text_y(svg_page1) == _prev_text_y(svg_page2)
        assert _table_height(svg_page1) == _table_height(svg_page2), (
            "the card is sized for page 1 whichever page opens"
        )
        assert "data-dbt-page-overflow" in svg_page1, (
            "page 1's body scrolls the taller page 2"
        )
        assert "data-dbt-page-overflow" in svg_page2


def test_a_live_paginator_over_the_row_pool_cap_publishes_its_variable() -> None:
    """Code never ships inside a board. A table too large to pool still pages
    through its variable: the button names the variable it drives and the
    runtime commits it."""
    svg = _svg(_paged(5), _make_data(3001), width=600, controls=True)

    assert "onclick=" not in svg
    assert "data-dbt-table=" not in svg
    assert f'data-dbt-page-var="{_PAGE_VAR}"' in svg
    assert 'data-dbt-page-target="2"' in svg


def test_a_pooled_table_carries_the_board_languages_menu_words() -> None:
    """The engine's slice is the shipped controls slice: the words a live page
    reads off the table root are the ones a stored render gets in English."""
    from dbt_charts.core.text.board_text import language_scope

    with language_scope("de"), interactive_controls(True):
        svg = _svg(
            _paged(5),
            _make_data(12),
            width=600,
            controls=True,
            board={"regional": {"language": "de"}},
        )
        slice_ = controls_language()
    raw = re.search(r'data-dbt-table="c"[^>]*data-dbt-language="([^"]*)"', svg)
    assert raw is not None, svg
    words = json.loads(html.unescape(raw.group(1)))
    assert words == {word: slice_[word] for word in words}
    assert words["clear_sort"] == "Sortierung aufheben"
    assert words["page_range"] == "{first}–{last} / {total}"
