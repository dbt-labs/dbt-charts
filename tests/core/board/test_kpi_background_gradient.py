"""A KPI `style.background: {column, scale}` paints a color derived from the scale."""

from __future__ import annotations

import re

from .._engine_render import render_chart_svg


def _hex_colors(svg: str) -> set[str]:
    return set(re.findall(r"#[0-9a-fA-F]{6}\b", svg))


class TestKpiBackgroundGradientRender:
    def test_background_gradient_renders_a_scale_derived_color(self) -> None:
        """A KPI with background: {column, scale} paints a color the same KPI without
        the background never draws."""
        data = [{"revenue": 500_000}]
        plain = _hex_colors(render_chart_svg({"type": "kpi", "value": "revenue"}, data))
        graded = _hex_colors(
            render_chart_svg(
                {
                    "type": "kpi",
                    "value": "revenue",
                    "style": {
                        "background": {
                            "column": "revenue",
                            "scale": {"palette": ["#ffffff", "#3366cc"]},
                        }
                    },
                },
                data,
            )
        )
        assert graded - plain

    def test_background_gradient_varies_with_value_across_explicit_bounds(self) -> None:
        """Gradient color must vary between a low and a high value on an explicit
        [0, 1_000_000] domain — proving value-position is actually used, not a
        single degenerate midpoint."""
        chart = {
            "type": "kpi",
            "value": "revenue",
            "style": {
                "background": {
                    "column": "revenue",
                    "scale": {
                        "palette": ["#ffffff", "#3366cc"],
                        "domain": [0, 1_000_000],
                    },
                }
            },
        }
        low = _hex_colors(render_chart_svg(chart, [{"revenue": 0}]))
        high = _hex_colors(render_chart_svg(chart, [{"revenue": 1_000_000}]))
        assert low != high
