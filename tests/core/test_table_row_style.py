"""Tests for style.table.row — nested row presentation model."""

import re
from typing import Any

from ._engine_render import render_chart_result, render_chart_svg

# ---------------------------------------------------------------------------
# Renderer integration tests
# ---------------------------------------------------------------------------


def _data_with_roles() -> list[dict[str, Any]]:  # type-state: explicit_any — test rows
    return [
        {"company": "Apex", "revenue": 1000, "kind": "value"},
        {"company": "Bright", "revenue": 2000, "kind": "value"},
        {"company": "Subtotal", "revenue": 3000, "kind": "summary"},
        {"company": "Total", "revenue": 3000, "kind": "total"},
    ]


def _row_table(
    rule: dict[str, Any]
    | None = None,  # type-state: explicit_any — authored divider YAML
    roles: dict[str, Any]
    | None = None,  # type-state: explicit_any — authored roles YAML
    **row: Any,  # type-state: explicit_any — authored row style YAML
) -> dict[str, Any]:  # type-state: explicit_any — authored chart YAML
    """A table with `row_role: kind` and the given row style; the header divider is
    off and the summary role carries a visible divider, to isolate each test."""
    row_style: dict[str, Any] = dict(
        row
    )  # type-state: explicit_any — authored row style YAML
    if rule is not None:
        row_style["divider"] = {"visible": True, **rule}
    roles = roles or {}
    row_style["roles"] = {
        **roles,
        "summary": {
            "divider": {"visible": True, "width": 0.5},
            **roles.get("summary", {}),
        },
    }
    return {
        "type": "table",
        "row_role": "kind",
        "style": {
            "row": row_style,
            "header": {"divider": {"visible": False, "width": 1}},
        },
    }


class TestTableRowStyleRendering:
    """Integration tests: nested row style fields affect SVG output."""

    def test_nested_role_resolves_in_renderer(self):
        """row.role column is used for role resolution — summary/total rows get medium weight."""
        svg = render_chart_svg(_row_table(), _data_with_roles(), width=600)
        # Summary and total rows should get font-weight="500" (default medium).
        # Find text elements with font-weight="500" that contain "Subtotal" or "Total".
        summary_texts = re.findall(
            r'<text[^>]*font-weight="500"[^>]*>[^<]*(?:Subtotal|Total)', svg
        )
        assert len(summary_texts) >= 1, f"Expected summary/total weight, got {svg}"

    def test_roles_total_font_weight(self):
        """roles.total.font.weight overrides default summary weight for total rows."""
        chart = _row_table(
            roles={
                "summary": {"font": {"weight": "500"}},
                "total": {"font": {"weight": "700"}},
            },
        )
        svg = render_chart_svg(chart, _data_with_roles(), width=600)
        # Total row cells should have font-weight="700"
        assert 'font-weight="700"' in svg
        # Summary row cells should have font-weight="500"
        assert 'font-weight="500"' in svg

    def test_roles_total_background(self):
        """roles.total.background renders a fill rect behind the total row."""
        chart = _row_table(roles={"total": {"background": "#F0F0F0"}})
        svg = render_chart_svg(chart, _data_with_roles(), width=600)
        assert "#F0F0F0" in svg

    def test_roles_summary_background(self):
        """roles.summary.background renders a fill rect behind summary rows."""
        chart = _row_table(roles={"summary": {"background": "#E0E0FF"}})
        svg = render_chart_svg(chart, _data_with_roles(), width=600)
        assert "#E0E0FF" in svg

    def test_no_row_style_no_change(self):
        """When row is omitted, rendering behaves identically to before."""
        data = [
            {"company": "Apex", "revenue": 1000},
            {"company": "Bright", "revenue": 2000},
        ]
        # Should not crash; no role-based styling applied
        svg = render_chart_svg({"type": "table"}, data, width=600)
        assert "<svg" in svg

    def test_row_rule_from_nested_style(self):
        """row.divider.width and row.divider.color are used for body row dividers."""
        chart = _row_table(rule={"width": 1, "color": "#FF0000"})
        data = [
            {"company": "Apex", "revenue": 1000, "kind": "value"},
            {"company": "Bright", "revenue": 2000, "kind": "value"},
            {"company": "Cedar", "revenue": 3000, "kind": "value"},
        ]
        svg = render_chart_svg(chart, data, width=600)
        # Row rules should use the specified color
        assert "#FF0000" in svg

    def test_invalid_role_background_is_a_chart_error(self) -> None:
        """Invalid (non-hex) role background fails the chart with ERR-COLOR-TOKEN, not silently dropped."""
        chart = _row_table(roles={"total": {"background": "not-a-color"}})
        result = render_chart_result(chart, _data_with_roles(), width=600)

        [error] = result.chart_errors
        assert error.code == "ERR-COLOR-TOKEN"
        assert "'not-a-color' is not a CSS color name" in error.message

    def test_invalid_role_font_weight_falls_back(self):
        """Invalid font.weight in roles falls back to default 500."""
        chart = _row_table(roles={"total": {"font": {"weight": "bold-invalid"}}})
        svg = render_chart_svg(chart, _data_with_roles(), width=600)
        # Should fall through to default "500", not interpolate "bold-invalid"
        assert "bold-invalid" not in svg
        assert 'font-weight="500"' in svg


# ---------------------------------------------------------------------------
# Merge precedence tests — both flat and nested set, nested wins
# ---------------------------------------------------------------------------


class TestMergePrecedence:
    """When both flat and nested fields are set, nested wins in SVG output."""

    def test_row_role_drives_role_resolution(self):
        """The chart-root row_role is the sole role selector."""
        data = [
            {"company": "Apex", "revenue": 1000, "kind": "value"},
            {"company": "Total", "revenue": 1000, "kind": "total"},
        ]
        svg = render_chart_svg(_row_table(), data, width=600)
        # Total row should get font-weight="500"
        total_weighted = re.findall(r'<text[^>]*font-weight="500"[^>]*>[^<]*Total', svg)
        assert len(total_weighted) >= 1, "row_role should drive role resolution"

    def test_nested_height_wins_over_flat_row_height(self):
        """row.height is the sole height source in TableChartStyle."""
        # nested: height=20, opt into stripes so row_height visible as rect height
        chart = {
            "type": "table",
            "style": {"row": {"height": 20, "stripe": {"color": "#eeeeee"}}},
        }
        data = [
            {"company": "Apex", "revenue": 1000},
            {"company": "Bright", "revenue": 2000},
        ]
        svg = render_chart_svg(chart, data, width=600)
        # Stripe rects use row_height. With nested=20, stripe height should be 20.
        stripe_heights = [
            float(h)
            for h in re.findall(
                r'<rect x="[\d.]+" y="[\d.]+" width="[\d.]+" height="([\d.]+)"'
                r'[^/]*?fill="#eeeeee"',
                svg,
            )
        ]
        assert stripe_heights, "Expected at least one stripe rect"
        assert set(stripe_heights) == {20.0}, (
            f"Expected stripe height 20 from nested style, got: {stripe_heights}"
        )
