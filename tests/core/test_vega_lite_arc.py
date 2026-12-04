"""Tests for Vega-Lite arc/pie chart behavior.

Split from test_vega_lite.py — arc chart aggregation tests.
"""

import re

import pytest

from ._engine_render import render_chart_svg

_PIE = {"type": "pie", "color": "category", "theta": "value"}
_DONUT = {**_PIE, "style": {"inner_radius": 0.5}}


def _wedges(svg: str) -> list[str]:
    return re.findall(r'<path d="([^"]+)"[^>]*aria-roledescription="arc mark"', svg)


class TestArcChartNoHiddenAggregation:
    """Arc/pie charts should NOT silently aggregate data."""

    def test_donut_draws_one_wedge_per_row(self):
        """A donut draws every row as its own wedge; a repeated category is
        never summed."""
        data = [
            {"category": "A", "value": 30},
            {"category": "A", "value": 20},
            {"category": "B", "value": 70},
        ]
        assert len(_wedges(render_chart_svg(_DONUT, data))) == 3

    def test_pie_draws_one_wedge_per_row(self):
        data = [
            {"category": "A", "value": 30},
            {"category": "A", "value": 20},
            {"category": "B", "value": 70},
        ]
        assert len(_wedges(render_chart_svg(_PIE, data))) == 3


class TestArcChartSpacing:
    """The wheel's radius fits the plot's shorter side."""

    @pytest.mark.parametrize(("width", "height"), [(300, 300), (600, 200), (200, 600)])
    def test_pie_radius_fits_the_short_axis(self, width, height):
        data = [{"category": "A", "value": 30}, {"category": "B", "value": 70}]
        svg = render_chart_svg({**_PIE, "height": height}, data, width=width)
        outer = max(float(r) for r in re.findall(r"A([\d.]+),\1,", svg))
        assert outer <= min(width, height) / 2

    def test_donut_hole_scales_with_the_wheel(self):
        data = [{"category": "A", "value": 30}, {"category": "B", "value": 70}]
        for size in (300, 500):
            svg = render_chart_svg({**_DONUT, "height": size}, data, width=size)
            wedge = _wedges(svg)[0]
            radii = sorted({float(r) for r in re.findall(r"A([\d.]+),\1,", wedge)})
            assert radii[-2] / radii[-1] == pytest.approx(0.5, abs=1e-3)
