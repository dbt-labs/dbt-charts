"""Tests for the table renderer consuming effective chart style: it reads colors
from the chart's own `style` block."""

from __future__ import annotations

from typing import Any

from ._engine_render import render_chart_result, render_chart_svg


def _table_svg(
    style: dict[str, Any],  # type-state: explicit_any — authored table style YAML
    data: list[dict[str, Any]],  # type-state: explicit_any — test rows
) -> str:
    return render_chart_svg({"type": "table", "style": style}, data, width=400.0)


class TestTableRendererStyleConsumption:
    """The table renderer reads colors from the chart's resolved style."""

    def test_table_uses_style_header_background(self):
        data = [{"col_a": "hello", "col_b": 42}]
        svg = _table_svg({"header": {"background": "#aa0000"}}, data)
        assert "#aa0000" in svg

    def test_table_uses_style_divider_color(self):
        divider = {"visible": True, "width": 1.0, "color": "#00bb00"}
        data = [{"col_a": "hello", "col_b": 42}, {"col_a": "world", "col_b": 7}]
        svg = _table_svg({"row": {"divider": divider}}, data)
        assert "#00bb00" in svg

    def test_table_uses_style_stripe_color(self):
        data = [{"a": "x", "b": 1}, {"a": "y", "b": 2}]
        svg = _table_svg({"row": {"stripe": {"color": "#0000cc"}}}, data)
        assert "#0000cc" in svg

    def test_table_uses_style_text_color(self):
        data = [{"a": "hello"}]
        svg = _table_svg({"column_defaults": {"font": {"color": "#dd00dd"}}}, data)
        assert "#dd00dd" in svg

    def test_table_uses_style_header_color(self):
        data = [{"a": "hello"}]
        svg = _table_svg({"header": {"font": {"color": "#ee00ee"}}}, data)
        assert "#ee00ee" in svg

    def test_table_without_style_override_uses_theme_colors(self):
        """Table with default resolved_style renders without error."""
        svg = _table_svg({}, [{"a": "hello"}])
        assert "<svg" in svg

    def test_table_rejects_invalid_color(self):
        """Unreadable authored color values raise ERR-CSS-COLOR-INVALID-AT-RENDER, not silently sanitize."""
        result = render_chart_result(
            {"type": "table", "style": {"header": {"background": "currentColor"}}},
            [{"a": "hello"}],
            width=400.0,
        )
        [error] = [
            e
            for e in result.chart_errors
            if e.code == "ERR-CSS-COLOR-INVALID-AT-RENDER"
        ]
        assert "not a valid CSS color" in error.message
