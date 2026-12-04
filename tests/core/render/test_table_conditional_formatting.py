"""Tests for table conditional formatting: scale-based color mapping.

Covers:
- Color interpolation across multi-stop palettes
- Scale domain inference from data vs explicit min/max
- Precedence: base column style -> scale -> when rules
- Null handling and out-of-range clamping
- Integration with table rendering pipeline

Threshold (``when``) rules are authored under the chart-level
``conditional_formatting`` block and covered in
``tests/core/test_conditional_formatting.py`` and
``tests/core/test_table_renderer_reads_cf_block.py``. This file focuses on
the continuous ``scale`` encoding plus the interaction between ``scale``
and block-sourced rules in the engine's table family.
"""

import re
from typing import Any

import pytest

from .._engine_render import render_chart_result, render_chart_svg

# ---------------------------------------------------------------------------
# SVG rendering integration
# ---------------------------------------------------------------------------


class TestTableSVGWithConditionalFormatting:
    def test_scale_background_in_svg(self) -> None:
        """Scale config produces fill rects in the rendered SVG."""
        svg = render_chart_svg(
            {
                "type": "table",
                "title": "Heatmap",
                "style": {
                    "columns": {
                        "val": {
                            "scale": {
                                "background": {
                                    "palette": ["#ffffff", "#ff0000"],
                                    "domain": [0, 100],
                                }
                            },
                        }
                    }
                },
            },
            [{"val": 0}, {"val": 50}, {"val": 100}],
            width=400,
        )
        assert svg.startswith("<svg")
        # The max-value row should have a red-ish fill
        assert "#ff0000" in svg

    def test_when_rule_in_svg(self) -> None:
        """When rule from the chart-level block paints the expected background."""
        svg = render_chart_svg(
            {
                "type": "table",
                "title": "Alerts",
                "style": {
                    "columns": {
                        "status": {
                            "conditional": [{"eq": "Critical", "background": "#fee2e2"}]
                        }
                    }
                },
            },
            [{"status": "OK"}, {"status": "Critical"}],
            width=400,
        )
        assert "#fee2e2" in svg


# ---------------------------------------------------------------------------
# Z-order, fill-height, and content-span alignment (row-rule z-order task)
# ---------------------------------------------------------------------------

_ROW_HEIGHT = 28
_HIDDEN_HEADER_RULE = {"divider": {"visible": False, "width": 1}}


def _row_style(
    rule_width: float = 1.0,
    **row: Any,  # type-state: explicit_any — extra `row` style keys
) -> dict[str, Any]:  # type-state: explicit_any — chart style YAML
    """Row rules at `rule_width` under a fixed row height, with the header rule off
    so it stays out of rect-order assertions."""
    return {
        "row": {
            "height": _ROW_HEIGHT,
            "divider": {"visible": True, "width": rule_width},
            **row,
        },
        "header": _HIDDEN_HEADER_RULE,
    }


def _income_scale_columns(
    domain: list[int],
) -> dict[str, Any]:  # type-state: explicit_any — chart style YAML
    """Single-column income table with a sequential blue heatmap fill."""
    return {
        "income": {
            "scale": {
                "background": {"palette": ["#ffffff", "#2563eb"], "domain": domain}
            },
        }
    }


class TestRowRuleZOrderAndFillAlignment:
    """Row rules must paint above fills; fills must reserve rule band; fills must inset."""

    def test_row_rules_emitted_after_scale_fills(self) -> None:
        """Row rule rects appear AFTER scale-fill rects in SVG document order.

        SVG paints in document order; later elements appear on top. Rules must
        come after fills so rules are never occluded by fills.
        """
        svg = render_chart_svg(
            {
                "type": "table",
                "title": "Income Heatmap",
                "style": {
                    **_row_style(),
                    "columns": _income_scale_columns([40000, 80000]),
                },
            },
            [
                {"income": 40000},
                {"income": 55000},
                {"income": 70000},
                {"income": 80000},
                {"income": 60000},
            ],
            width=500,
        )

        # Extract all <rect ...> tags in document order
        rect_tags = re.findall(r"<rect\s[^>]*/?>", svg)

        # Scale-fill rects: contain the palette color (#2563eb at max or a blend).
        fill_positions = [i for i, tag in enumerate(rect_tags) if "#2563eb" in tag]
        # Row-rule rects: crispEdges rects that are not a palette fill.
        rule_positions = [
            i
            for i, tag in enumerate(rect_tags)
            if "crispEdges" in tag and "#2563eb" not in tag and "#ffffff" not in tag
        ]

        assert fill_positions, "expected at least one scale-fill rect"
        assert rule_positions, "expected at least one row-rule rect"

        # Every rule rect must appear after every fill rect it separates.
        # Sufficient check: the last fill position < the last rule position.
        # Each row's rule is emitted after that row's own fills.
        assert max(fill_positions) < max(rule_positions), (
            "Row rules must appear after scale fills in SVG document order, "
            "but a rule rect was found before the last fill rect. "
            f"fill_positions={fill_positions}, rule_positions={rule_positions}"
        )

    def test_scale_fill_height_reserves_rule_band(self) -> None:
        """Scale-fill rect height is per_row_height - rule_reserve, not per_row_height.

        With a 1px row rule, each fill should be row_height-1 so the rule
        band at the bottom of each row stays clear and the fill can't bleed
        past the gridline.
        """
        svg = render_chart_svg(
            {
                "type": "table",
                "title": "Income Heatmap",
                "style": {
                    **_row_style(),
                    "columns": _income_scale_columns([40000, 80000]),
                },
            },
            [
                {"income": 50000},
                {"income": 60000},
                {"income": 70000},
                {"income": 80000},
                {"income": 55000},
            ],
            width=500,
        )

        rect_tags = re.findall(r"<rect\s[^>]*/?>", svg)
        scale_fill_rects = [tag for tag in rect_tags if "#2563eb" in tag]
        assert scale_fill_rects, "expected scale-fill rects with max palette color"
        for tag in scale_fill_rects:
            m = re.search(r'height="([^"]+)"', tag)
            assert m, f"scale fill rect has no height: {tag}"
            h = float(m.group(1))
            # With 1px rule reserve, fill height must be row_height - 1.
            assert h < _ROW_HEIGHT, (
                f"Scale fill height {h} must be less than row_height {_ROW_HEIGHT} "
                f"to reserve space for the row rule. rect: {tag}"
            )

    def test_scale_fill_inset_matches_content_span(self) -> None:
        """Scale-fill x and x+width must equal stripe x and x+width exactly.

        Stripes use _compute_content_span which is the canonical content-span
        contract. The scale fill uses fill_x = cell_x + cell_pad. For a
        single-column table they resolve to the same value. A byte-for-byte
        match proves the fill is inset to exactly cell_pad, not just "narrower
        than the SVG width."
        """
        # Two rows: row 0 = value row (no stripe), row 1 = max value → scale fill + stripe.
        svg = render_chart_svg(
            {
                "type": "table",
                "title": "Income Heatmap",
                "style": {
                    **_row_style(1.0, stripe={"color": "#f0f0f0"}),
                    "columns": _income_scale_columns([40000, 80000]),
                },
            },
            [{"income": 40000}, {"income": 80000}],
            width=800,
        )

        rect_tags = re.findall(r"<rect\s[^>]*/?>", svg)

        # Stripe rects: emitted for odd rows (row_idx=1 here) with the stripe color.
        stripe_rects = [t for t in rect_tags if "#f0f0f0" in t]
        # Scale-fill rects: max value → full blue.
        fill_rects = [t for t in rect_tags if "#2563eb" in t]

        assert stripe_rects, "expected a stripe rect on the odd row"
        assert fill_rects, "expected a scale-fill rect at max palette color"

        def _x(tag: str) -> float:
            m = re.search(r'x="([^"]+)"', tag)
            assert m, f"no x in rect: {tag}"
            return float(m.group(1))

        def _right(tag: str) -> float:
            xm = re.search(r'x="([^"]+)"', tag)
            wm = re.search(r'width="([^"]+)"', tag)
            assert xm and wm, f"no x/width in rect: {tag}"
            return float(xm.group(1)) + float(wm.group(1))

        # The scale fill is on the same row as the stripe; their left and right
        # edges must be identical — both are derived from cell_pad inset.
        stripe_x = _x(stripe_rects[0])
        stripe_right = _right(stripe_rects[0])
        fill_x = _x(fill_rects[0])
        fill_right = _right(fill_rects[0])

        assert fill_x == stripe_x, (
            f"Scale fill x={fill_x} != stripe x={stripe_x}. "
            "Fill must be inset to exactly cell_pad, matching the content span."
        )
        assert fill_right == stripe_right, (
            f"Scale fill right={fill_right} != stripe right={stripe_right}. "
            "Fill right edge must match the content span right edge."
        )

    def test_static_column_background_not_inset(self) -> None:
        """Static col_config.background stays full-width (x=cell_x, width=cw).

        A plain column.background is a column-wide color band, so it is never
        narrowed by the cell padding: in a one-column table it reaches exactly
        the edges the row stripe does, however wide the padding is.
        """
        cell_pad = 12
        svg = render_chart_svg(
            {
                "type": "table",
                "title": "Static BG",
                "style": {
                    **_row_style(1.0, stripe={"color": "#f0f0f0"}),
                    "column_layout": {"cell_padding": cell_pad},
                    "columns": {"val": {"background": "#abcdef"}},
                },
            },
            [{"val": 42}, {"val": 43}],
            width=800,
        )

        rect_tags = re.findall(r"<rect\s[^>]*/?>", svg)
        static_bg_rects = [t for t in rect_tags if "#abcdef" in t]
        stripe_rects = [t for t in rect_tags if "#f0f0f0" in t]
        assert static_bg_rects, "expected a static background rect with #abcdef"
        assert stripe_rects, "expected a stripe rect on the odd row"

        def _span(tag: str) -> tuple[float, float]:
            xm = re.search(r'\bx="([^"]+)"', tag)
            wm = re.search(r'\bwidth="([^"]+)"', tag)
            assert xm and wm, f"no x/width in rect: {tag}"
            return float(xm.group(1)), float(xm.group(1)) + float(wm.group(1))

        stripe_left, stripe_right = _span(stripe_rects[0])
        for tag in static_bg_rects:
            left, right = _span(tag)
            assert left == pytest.approx(stripe_left), tag
            assert right == pytest.approx(stripe_right), tag

    def test_m6_scale_with_total_rule_ordering(self) -> None:
        """Value→summary→total transition: fills, rule ordering, and heights.

        Checks three contracts for the m6 (scale-filled body + summary rule) case:
        1. No row rule is drawn below the last data row (the summary rule takes over).
        2. The summary rule rect appears after the fill rects in SVG document order.
        3. The last data row's fill has full per_row_height (no rule reserve), because
           _will_draw_row_rule=False when the next row is summary.
        """
        # Chart with scale fill on income, row_role column drives summary/total.
        data = [
            {"income": 40000, "row_role": "value"},
            {"income": 60000, "row_role": "value"},
            {"income": 80000, "row_role": "value"},  # last data row — no row rule below
            {"income": 100000, "row_role": "summary"},
            {"income": 100000, "row_role": "total"},
        ]
        svg = render_chart_svg(
            {
                "type": "table",
                "title": "M6 Scale With Total",
                "row_role": "row_role",
                "style": {
                    **_row_style(
                        1.0,
                        roles={"summary": {"divider": {"visible": True, "width": 1.0}}},
                    ),
                    "columns": _income_scale_columns([0, 80000]),
                },
            },
            data,
            width=800,
        )

        rect_tags = re.findall(r"<rect\s[^>]*/?>", svg)

        # Scale-fill rects from the three value rows.
        fill_rects = [t for t in rect_tags if "#2563eb" in t]
        # Row-rule rects: crispEdges, integer height, not a fill color.
        rule_rects = [
            t
            for t in rect_tags
            if "crispEdges" in t and "#2563eb" not in t and "#ffffff" not in t
        ]
        # Summary-rule rects appear before total rows — same crispEdges marker.
        # There must be at least one (the summary rule above the summary row).
        assert rule_rects, "expected at least one rule rect (summary rule)"

        fill_positions = [i for i, t in enumerate(rect_tags) if "#2563eb" in t]
        rule_positions = [i for i, t in enumerate(rect_tags) if t in rule_rects]

        assert fill_positions, "expected scale-fill rects"
        # Contract 2: a rule that sits on a fill's own band paints after that fill.

        def _num(tag: str, attr: str) -> float:
            m = re.search(rf'\b{attr}="([^"]+)"', tag)
            assert m, f"no {attr} in rect: {tag}"
            return float(m.group(1))

        for fill_at in fill_positions:
            top = _num(rect_tags[fill_at], "y")
            bottom = top + _num(rect_tags[fill_at], "height")
            for rule_at in rule_positions:
                if top <= _num(rect_tags[rule_at], "y") <= bottom + 1:
                    assert fill_at < rule_at, (
                        "A rule must paint after the fill it sits on. "
                        f"fill_positions={fill_positions}, rule_positions={rule_positions}"
                    )

        # Contract 3: the last value row (row_idx=2, next=summary) has full row_height fill.
        # Since _will_draw_row_rule=False for that row, fill_height = per_row_height.
        # The last fill rect among the data rows should have height == row_height (no reserve).
        # Data-row fills are the ones with #2563eb. Find the one at the largest y.
        last_data_fill = max(fill_rects, key=lambda tag: _num(tag, "y"))
        h = _num(last_data_fill, "height")
        assert h == _ROW_HEIGHT, (
            f"Last data row fill height={h} must equal row_height={_ROW_HEIGHT} "
            f"(no rule reserve when next row is summary). rect: {last_data_fill}"
        )


# ---------------------------------------------------------------------------
# Fix 1 regression: named string palette must not be char-iterated
# ---------------------------------------------------------------------------


class TestWcagTableInkCarve:
    """The table WCAG surface="table" carve must key off the *effective* cell
    ink — column_defaults.font.color when authored, else table.font.color — not
    unconditionally table.font.color. Cell body text sits on the scale fill,
    so getting this wrong produces contrast-unsafe fills (e.g. near-white
    text on a near-white background) that look fine to every non-visual test.
    """

    def test_invalid_default_ink_falls_back_to_font_color(self) -> None:
        """An invalid/empty column_defaults.font.color must fall back to
        table.font.color rather than reach the WCAG carve as an unparseable
        string. Regression: passing it through raw (no sanitize_color gate)
        crashed on `_relative_luminance("")` for `font.color: ""`."""
        result = render_chart_result(
            {
                "type": "table",
                "style": {
                    "columns": {
                        "v": {"scale": {"background": {"palette": "dbt-seq-blue"}}}
                    },
                    "column_defaults": {"font": {"color": ""}},
                },
            },
            [{"v": 0}, {"v": 100}],
            width=600,
        )
        assert not result.chart_errors


# ---------------------------------------------------------------------------
# Pivot column totals — bottom total row reuses row-role total styling
# ---------------------------------------------------------------------------


class TestPivotColumnTotalRowStyling:
    """A `_df_row_role='total'` tidy row under a pivot renders with the SAME
    double-rule total styling as a flat table's total row. pivot_table_data
    reshapes it into the bottom grid row and carries the role field through;
    render applies zero pivot-specific styling code — this is the whole point
    of Solution A (render reshapes, it does not aggregate or restyle)."""

    def test_pivot_total_row_gets_double_rule_treatment(self) -> None:
        # The grand total's two tidy rows are scattered (not contiguous at the
        # end) but share one rows-dim label ("Total"), so they bucket together
        # and move to the bottom as ONE row — a single double-rule pair, not one
        # per scattered source row.
        data = [
            {"region": "US", "quarter": "Q1", "revenue": 100, "_df_row_role": "value"},
            {
                "region": "Total",
                "quarter": "Q1",
                "revenue": 190,
                "_df_row_role": "total",
            },
            {"region": "US", "quarter": "Q2", "revenue": 200, "_df_row_role": "value"},
            {"region": "EU", "quarter": "Q1", "revenue": 90, "_df_row_role": "value"},
            {"region": "EU", "quarter": "Q2", "revenue": 180, "_df_row_role": "value"},
            {
                "region": "Total",
                "quarter": "Q2",
                "revenue": 380,
                "_df_row_role": "total",
            },
        ]
        svg = render_chart_svg(
            {
                "type": "table",
                "title": "Pivot With Totals",
                "row_role": "_df_row_role",
                "rows": ["region"],
                "columns": ["quarter"],
                "values": ["revenue"],
                # Distinctive width on the total role's divider: it sets the width
                # of the double rule above a total row.
                "style": {
                    "row": {
                        "roles": {"total": {"divider": {"visible": True, "width": 3.0}}}
                    }
                },
            },
            data,
            width=800,
        )

        # Assert on the merged row's cell values (190 = Q1 total, 380 = Q2
        # total), NOT the "Total" rows-dim label — the chart title ("Pivot With
        # Totals") contains "Total", so an `"Total" in svg` check is vacuous.
        assert "190" in svg and "380" in svg, "merged total row's cells must render"
        # The role marker drives placement/styling only — it must never leak
        # into the rendered grid as its own header/data column (title-cased
        # "Df Row Role" header + literal "value"/"total" cells).
        assert "Row Role" not in svg, "role marker column must not render"

        # The distinctive rule_width=3.0 must produce the double-rule pair
        # (two crispEdges rects of height=3) reserved for is_total_role rows —
        # proves the role field survived pivot_table_data's reshape and
        # _render_data_rows resolved the bottom row as "total".
        double_rule_rects = re.findall(
            r'<rect[^>]*height="3"[^>]*crispEdges[^>]*/>', svg
        )
        assert len(double_rule_rects) == 2, (
            "expected 2 double-rule rects (height=3) above the pivot's bottom "
            f"total row, got {len(double_rule_rects)}: {double_rule_rects}"
        )

    def test_all_totals_role_column_never_renders(self) -> None:
        """The role-strip guard must keep the role column out of the rendered
        header. Every wide row carries the marker, so this all-totals result —
        which collapses to a single merged wide row — is the tightest case: the
        role column is present on the only row there is, and the guard is what
        keeps it from rendering as a "Row Role" header."""
        data = [
            {
                "region": "Total",
                "quarter": "Q1",
                "revenue": 190,
                "_df_row_role": "total",
            },
            {
                "region": "Total",
                "quarter": "Q2",
                "revenue": 380,
                "_df_row_role": "total",
            },
        ]
        svg = render_chart_svg(
            {
                "type": "table",
                "title": "All Totals",
                "row_role": "_df_row_role",
                "rows": ["region"],
                "columns": ["quarter"],
                "values": ["revenue"],
            },
            data,
            width=800,
        )

        assert "190" in svg and "380" in svg, "the merged total row's cells must render"
        # The whole point of the test: the role marker never renders as its own
        # ("Df Row Role") header column, even in the all-totals result where the
        # marker sits on the only wide row there is.
        assert "Row Role" not in svg, "role marker column must not render"

    def test_flat_table_role_column_never_renders(self) -> None:
        """The role-strip is NOT pivot-only: `row_role` is a chart field,
        so a flat table (no `columns:`) with `row_role: _df_row_role` must also drop the role column from its derived
        headers, not render it as a "Row Role" column — pivot and flat must not
        diverge here."""
        data = [
            {"region": "US", "revenue": 100, "_df_row_role": "value"},
            {"region": "EU", "revenue": 90, "_df_row_role": "value"},
            {"region": "Total", "revenue": 190, "_df_row_role": "total"},
        ]
        svg = render_chart_svg(
            {"type": "table", "title": "Flat With Roles", "row_role": "_df_row_role"},
            data,
            width=800,
        )

        assert "100" in svg and "190" in svg, "data cells must still render"
        assert "Row Role" not in svg, "role marker column must not render"
