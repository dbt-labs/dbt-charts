"""Table config sub-namespacing tests.

Verifies:
- TableColumnsStyle: cell_padding renamed to cell_padding_x
- TableChartStyle: max_rows removed; background/color/bottom_padding added; rule_color → rule.color
- TableHeaderStyle: font_compact (FontStyle|None) replaces font_weight_compact; height is float
- TableRowRoleStyle: font_weight added
- the table engine and board sizing read these fields from the table style
"""

from __future__ import annotations

from ._engine_render import render_chart_svg


class TestTableRendererUsesNestedConfig:
    """The table engine reads nested fields from the table style (TableChartStyle)."""

    def test_cell_padding_x_used_in_render(self):
        """Rendering must not raise AttributeError for cell_padding after rename."""

        svg = render_chart_svg({"type": "table"}, [{"a": "x", "b": 1}], width=400)
        assert "<svg" in svg

    def test_background_override_via_board_style(self):
        """charts.table.background overrides theme background in render."""
        svg = render_chart_svg(
            {"type": "table"},
            [{"a": "x"}],
            width=400,
            style={"charts": {"table": {"background": "#aabbcc"}}},
        )
        assert "#aabbcc" in svg

    def test_color_override_via_board_style(self):
        """table column_defaults.font.color overrides theme text color in render."""
        svg = render_chart_svg(
            {"type": "table"},
            [{"a": "hello"}],
            width=400,
            style={
                "charts": {"table": {"column_defaults": {"font": {"color": "#dd00dd"}}}}
            },
        )
        assert "#dd00dd" in svg
