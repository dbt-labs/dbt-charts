"""Table sizing, column config, links, rules and per-chart error handling."""

import html
import re
from typing import Any

from ._chart_markup import chart_element
from ._engine_render import render_chart_result
from ._pooled_table import visible_svg

Authored = dict[str, Any]  # type-state: explicit_any — authored YAML
_NO_RULE: Authored = {"visible": False, "width": 1}


def _table(
    data: list[Authored],
    *,
    width: float,
    style: Authored | None = None,
    board: Authored | None = None,
    controls: bool = False,
    height: float | None = None,
    **chart: object,
) -> str:
    """A table chart over `data` as the SVG of a board `width` wide; `height` is its
    layout slot and `controls` renders it as a live host would."""
    if height is not None:
        board = {
            **(board or {}),
            "rows": [{"height": f"{height}px", "rows": ["c"]}],
            "style": {"frame": {"card_padding": 0}},
        }
    authored: Authored = {"type": "table", **chart}
    if style is not None:
        authored["style"] = style
    output = render_chart_result(
        authored, data, width=width, board=board, controls=controls
    ).output
    assert isinstance(output, str)
    return output


def _chart_anchors(svg: str) -> list[str | None]:
    """The `href` of each `<a>` inside the chart's own group, not the board footer's."""
    return [
        node.get("href")
        for node in chart_element(svg).iter()
        if node.tag.rsplit("}", 1)[-1] == "a"
    ]


class TestTableProportionalSizing:
    """Test that table columns are sized proportionally to content."""

    def test_proportional_sizing_prevents_truncation(self):
        data = [
            {
                "Rep": "Alice",
                "Revenue": 2148000,
                "Quota": 2000000,
                "Attainment": 107.4,
                "Operating Margin": 0.25,
                "Contribution Margin": 0.45,
                "Customer Count": 500,
                "New Logos": 12,
                "Churn Rate": 0.03,
            }
        ]
        svg = _table(data, width=1200)
        assert "Contribution M..." not in svg
        # Auto-wrap may split across tspans; both words should be present
        assert "Contribution" in svg
        assert "Margin" in svg

    def test_table_title_can_use_dbt_oldstyle_tabular_family(self):
        """dbt oldstyle tabular font is used at medium/wide widths (serif tier)."""
        data = [{"Rep": "Alice", "Revenue": 2148000}]
        # width=700 → medium tier → serif (uses title_font_family)
        svg = _table(
            data,
            width=700,
            title="Revenue Table",
            board={
                "style": {
                    "title": {
                        "font": {
                            "family": "'Source Serif 4', Georgia, serif",
                            "features": ["onum", "tnum"],
                        }
                    }
                }
            },
        )

        title = re.search(r"<text[^>]*>\s*<tspan[^>]*>Revenue Table", svg)
        assert title and "&apos;Source Serif 4&apos;" in title[0]
        assert (
            "font-feature-settings: &apos;onum&apos; 1, &apos;tnum&apos; 1" in title[0]
        )

    def test_table_subtitle_uses_body_font(self):
        data = [{"Rep": "Alice", "Revenue": 2148000}]
        svg = _table(
            data, width=400, title="Revenue Table", subtitle="Current quarter only"
        )

        assert "Current quarter only" in svg
        assert "Inter Variable" in svg

    def test_table_title_wrap_two_is_default(self):
        title = (
            "Revenue performance by enterprise segment and partner region "
            "covering all global accounts in fiscal quarter four of 2025"
        )
        data = [{"Rep": "Alice", "Revenue": 2148000}]
        svg = _table(data, width=220, title=title)

        assert "<tspan" in svg
        # Wrap-two at 220px truncates this long title; wrap confirms it is split
        # across tspans and the inner <title> carries the full text for hover access.
        assert "Revenue performance" in svg
        assert "…" in svg, "title should be truncated at this narrow width"
        assert f"<title>{title}</title>" in svg

    def test_table_header_takes_the_themes_two_line_wrap(self):
        data = [
            {
                "Opportunities Subscription Start Date": "2026-01-01",
                "Opportunities Next Steps": "Call customer",
            }
        ]
        svg = _table(data, width=260)

        assert "Subscription" in svg
        # At narrower widths the cascade may shrink headers enough to fit
        # "Start Date" without truncation; at wider widths it truncates.
        assert "Start" in svg
        assert "Next Steps" in svg or "Next" in svg

    def test_table_column_header_wrap_one_line_uses_ellipsis(self):
        data = [{"Opportunities Subscription Start Date": "2026-01-01"}]
        # Width narrow enough that the header cannot fit at 8px (cascade
        # floor) — forces truncate mode to add ellipsis.
        svg = _table(
            data,
            width=130,
            style={
                "columns": {
                    "Opportunities Subscription Start Date": {
                        "header_max_lines": 1,
                        "width": 110,
                    }
                }
            },
        )

        assert "<title>Opportunities Subscription Start Date</title>" in svg
        # Truncate ends with ellipsis; exact char count depends on font size.
        assert "…" in svg
        assert "Opportunities" in svg
        assert "<tspan" not in svg

    def test_table_uses_default_pagination_for_auto_height(self):
        data = [{"name": f"row{i}"} for i in range(25)]
        # Interactive-host contract: a single page renders. A static export
        # instead pre-renders every page into a JS-toggled group — see
        # TestStaticMultiPagePagination in test_table_pagination_controls.py.
        svg = visible_svg(
            _table(
                data, width=400, controls=True, style={"pagination": {"mode": "pages"}}
            )
        )

        assert "row19" in svg
        assert "row20" not in svg
        # Default pagination (page_rows=20) shows the interactive paginator.
        assert "dbt-paginator" in svg

    def test_small_table_does_not_paginate_by_default(self):
        data = [{"name": f"row{i}"} for i in range(5)]
        svg = _table(data, width=400)

        assert "row4" in svg
        assert "dbt-paginator" not in svg
        assert "more rows" not in svg

    def test_table_chart_pagination_override_limits_visible_rows(self):
        data = [{"name": f"row{i}"} for i in range(10)]
        svg = visible_svg(
            _table(
                data,
                width=400,
                controls=True,
                style={
                    "pagination": {"enabled": True, "mode": "pages", "page_rows": 5}
                },
            )
        )

        assert "row4" in svg
        assert "row5" not in svg
        # Pagination active: paginator <g> replaces the static "+N more rows".
        assert "dbt-paginator" in svg
        assert "+ " not in svg or "more rows" not in svg

    def test_table_chart_enabled_pagination_inherits_default_page_rows(self):
        data = [{"name": f"row{i}"} for i in range(25)]
        svg = visible_svg(
            _table(
                data,
                width=400,
                controls=True,
                style={"pagination": {"enabled": True, "mode": "pages"}},
            )
        )

        assert "row19" in svg
        assert "row20" not in svg
        # Paginator <g> shown instead of "+N more rows".
        assert "dbt-paginator" in svg


class TestHeaderLink:
    """Test that header_link produces clickable SVG <a> tags."""

    def test_header_link_produces_anchor_tag(self):
        svg = _table(
            [{"name": "Alice"}],
            width=400,
            style={
                "columns": {
                    "name": {"header_link": "/inspect/string_column/?column=name"}
                }
            },
        )
        assert '<a href="/inspect/string_column/?column=name">' in svg
        assert "</a>" in svg

    def test_no_header_link_produces_no_anchor(self):
        svg = _table([{"name": "Alice"}], width=400)
        assert _chart_anchors(svg) == []

    def test_header_link_escapes_special_chars(self):
        svg = _table(
            [{"name": "Alice"}],
            width=400,
            style={
                "columns": {"name": {"header_link": '/inspect/col/?x=1&y="2"'}},
            },
        )
        assert "&amp;" in svg
        assert '"2"' in html.unescape(svg)


class TestTableColumnConfig:
    """Test implementation-backed table column configuration behavior."""

    def test_column_format_applies_to_numeric_cells(self):
        svg = _table(
            [{"revenue": 1234.5}],
            width=400,
            style={"columns": {"revenue": {"format": "currency_full"}}},
        )

        # Three-lane rendering splits prefix ($) and number into separate tspans
        assert "$</tspan>" in svg
        assert "1,234.50</tspan>" in svg

    def test_column_align_overrides_default_alignment(self):
        svg = _table(
            [{"name": "Alice"}],
            width=400,
            style={"columns": {"name": {"align": "right"}}},
        )
        assert 'text-anchor="end"' in svg
        assert ">Alice</text>" in svg

    def test_column_width_hint_changes_following_column_position(self):
        data = [{"name": "Alice", "city": "Seattle"}]
        default_svg = _table(data, width=400)
        wide_svg = _table(
            data,
            width=400,
            style={"columns": {"name": {"width": 220}, "city": {}}},
        )

        default_match = re.search(
            r'<text x="([^"]+)" y="[^"]+" [^>]*>City</text>',
            default_svg,
        )
        wide_match = re.search(
            r'<text x="([^"]+)" y="[^"]+" [^>]*>City</text>',
            wide_svg,
        )

        assert default_match is not None
        assert wide_match is not None
        assert float(wide_match.group(1)) > float(default_match.group(1))

    def test_dynamic_table_style_columns_apply_and_hide_helper_columns(self):
        data = [
            {
                "orders_region": "East",
                "orders_total_revenue": 125,
                "_df_table_background_orders_total_revenue": "#4FBC89",
                "_df_table_color_orders_total_revenue": "#14532d",
                "_df_table_font_weight_orders_total_revenue": "bold",
            }
        ]

        svg = _table(
            data,
            width=500,
            style={
                "columns": {
                    "orders_region": {},
                    "orders_total_revenue": {
                        "background": "_df_table_background_orders_total_revenue",
                        "font": {
                            "color": "_df_table_color_orders_total_revenue",
                            "weight": "_df_table_font_weight_orders_total_revenue",
                        },
                    },
                }
            },
        )

        assert "_df_table_background_orders_total_revenue" not in svg
        assert "_df_table_color_orders_total_revenue" not in svg
        assert "_df_table_font_weight_orders_total_revenue" not in svg
        assert 'fill="#4FBC89"' in svg
        assert 'fill="#14532d"' in svg
        assert 'font-weight="bold"' in svg


class TestCellLink:
    """Test that column-level `link` produces clickable cell <a> tags."""

    def test_static_link_wraps_cell_in_anchor(self):
        svg = _table(
            [{"name": "Alice"}],
            width=400,
            style={"columns": {"name": {"link": "https://example.com/details"}}},
        )
        assert '<a href="https://example.com/details">' in svg
        assert ">Alice</text>" in svg

    def test_column_id_link_uses_row_value(self):
        """When link equals a column ID, use that column's per-row value as the URL."""
        data = [
            {"name": "Alice", "profile_url": "https://example.com/alice"},
            {"name": "Bob", "profile_url": "https://example.com/bob"},
        ]
        svg = _table(
            data,
            width=400,
            style={
                "columns": {
                    "name": {"link": "profile_url"},
                    "profile_url": {"visible": False},
                }
            },
        )
        assert '<a href="https://example.com/alice">' in svg
        assert '<a href="https://example.com/bob">' in svg

    def test_template_link_substitutes_column_values(self):
        """Link templates with {{ col }} placeholders get per-row substitution."""
        svg = _table(
            [{"name": "Alice", "user_id": "42"}],
            width=400,
            style={
                "columns": {
                    "name": {"link": "https://app.example/u/{{ user_id }}"},
                    "user_id": {"visible": False},
                }
            },
        )
        assert '<a href="https://app.example/u/42">' in svg

    def test_template_with_none_placeholder_renders_plain_text(self):
        """When a template placeholder resolves to None, render plain text (no link)."""
        svg = _table(
            [{"name": "Alice", "user_id": None}, {"name": "Bob", "user_id": "7"}],
            width=400,
            style={
                "columns": {
                    "name": {"link": "https://app.example/u/{{ user_id }}"},
                    "user_id": {"visible": False},
                }
            },
        )
        assert _chart_anchors(svg) == ["https://app.example/u/7"]
        assert ">Alice</text>" in svg

    def test_null_link_value_renders_plain_text(self):
        """When column-ID link resolves to None/null, render plain text (no anchor)."""
        svg = _table(
            [
                {"name": "Alice", "profile_url": None},
                {"name": "Bob", "profile_url": "https://example.com/bob"},
            ],
            width=400,
            style={
                "columns": {
                    "name": {"link": "profile_url"},
                    "profile_url": {"visible": False},
                }
            },
        )
        assert ">Alice</text>" in svg
        assert _chart_anchors(svg) == ["https://example.com/bob"]

    def test_link_escapes_special_chars(self):
        svg = _table(
            [{"name": "Alice"}],
            width=400,
            style={"columns": {"name": {"link": 'https://example.com/?a=1&b="2"'}}},
        )
        assert "&amp;" in svg

    def test_no_link_produces_no_cell_anchor(self):
        svg = _table([{"name": "Alice"}], width=400)
        assert _chart_anchors(svg) == []


class TestColumnIdStyleResolution:
    """`background`/`font.color`/`font.weight` resolve column-ID-first, like `link`.

    ``TestTableColumnConfig::test_dynamic_table_style_columns_apply_and_hide_helper_columns``
    already pins the single-row mechanism for all three fields at once. This
    test covers the increment that a single-row fixture can't: two rows
    resolving to *different* per-row values, with assertions scoped to the
    SVG element each field actually paints (``background`` on the cell
    ``<rect>``, ``font.color`` on the cell ``<text>``) so a background/color
    swap in the renderer would be caught.
    """

    def test_column_id_style_varies_per_row_by_element(self):
        data = [
            {
                "name": "Alice",
                "row_bg": "#166534",
                "row_fg": "#f0fdf4",
                "row_weight": "bold",
            },
            {
                "name": "Bob",
                "row_bg": "#991b1b",
                "row_fg": "#fef2f2",
                "row_weight": "normal",
            },
        ]
        svg = _table(
            data,
            width=400,
            style={
                "columns": {
                    "name": {
                        "background": "row_bg",
                        "font": {"color": "row_fg", "weight": "row_weight"},
                    },
                }
            },
        )

        # background -> the cell <rect>, per row.
        assert re.search(r'<rect[^>]*fill="#166534"', svg)
        assert re.search(r'<rect[^>]*fill="#991b1b"', svg)
        # font.color -> the cell <text>, per row.
        assert re.search(r'<text[^>]*fill="#f0fdf4"', svg)
        assert re.search(r'<text[^>]*fill="#fef2f2"', svg)
        # font.weight -> per row, both resolved values present.
        assert 'font-weight="bold"' in svg
        assert 'font-weight="normal"' in svg


class TestFitCascade:
    """Test that the fit cascade reduces padding and font size when content overflows."""

    def test_narrow_table_reduces_font_size(self):
        """When columns are too narrow for content, font size should step down."""
        data = [
            {
                "Company": "Apex Technologies International",
                "Revenue": 24730000,
                "Growth Rate": 12.5,
                "Operating Margin": 38.2,
            }
        ]
        # Very narrow width forces overflow → cascade should kick in.
        # May reach 11px or go further to 8px depending on content width.
        svg = _table(data, width=300)
        # Font should be below the default 13px
        assert 'font-size="13"' not in svg


class TestTableRules:
    """Test table rule configuration (header rules, row rules)."""

    def test_minimal_preset_has_no_rules(self):
        """Minimal preset renders with no rules at all — whitespace only."""
        data = [
            {"Name": "Alice", "Score": 95},
            {"Name": "Bob", "Score": 87},
            {"Name": "Carol", "Score": 92},
        ]
        # Explicit no-rules style (simulates minimal variant after preset)
        svg = _table(
            data,
            width=400,
            style={
                "header": {"divider": _NO_RULE},
                "row": {
                    "divider": _NO_RULE,
                    "roles": {"summary": {"divider": _NO_RULE}},
                },
            },
        )
        assert 'shape-rendering="crispEdges"' not in svg

    def test_row_rules_when_configured(self):
        """When row_rule_width is set, row rules should render between rows."""
        data = [
            {"Name": "Alice", "Score": 95},
            {"Name": "Bob", "Score": 87},
            {"Name": "Carol", "Score": 92},
        ]
        row_rule = {"visible": True, "width": 0.5}
        svg = _table(
            data,
            width=400,
            style={
                "header": {"divider": _NO_RULE},
                "row": {
                    "divider": row_rule,
                    "roles": {"summary": {"divider": row_rule}},
                },
            },
        )

        rules = re.findall(r'<rect [^>]*shape-rendering="crispEdges"', svg)
        # 2 row rules (after rows 0, 1; row 2's rule is suppressed because
        # it is the last row — nothing follows to separate from).
        assert len(rules) == 2, f"Expected 2 row rules, got {len(rules)}"
        # Sub-pixel rule widths (e.g. 0.5) are promoted to 1px so they remain
        # visible. A 0.5px rect is invisible on every display we ship to.
        for rule in rules:
            assert 'height="1"' in rule, (
                f"Row rule must have height='1' (sub-pixel widths promoted to 1px). "
                f"got: {rule}"
            )


class TestPerChartErrorHandling:
    """Test that ChartDataError renders inline error SVG instead of crashing."""

    def test_kpi_multi_row_renders_callout_svg(self):
        result = render_chart_result(
            {"type": "kpi", "value": "revenue"},
            [{"revenue": 1}, {"revenue": 2}],
            width=400,
        )
        svg = result.output
        assert isinstance(svg, str)
        assert [e.code for e in result.chart_errors]
        assert "expects exactly 1 row" in html.unescape(svg)
        assert "dbt-chart-callout" in svg
