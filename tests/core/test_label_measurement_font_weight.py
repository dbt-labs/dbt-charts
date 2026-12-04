"""Text that sizes layout must be measured at the weight it paints, not a
fixed default weight.

A variable font's glyph advances change with weight — a run painted at 700
is wider than the same run measured at the unweighted default (400).
``font_measure.get_weighted_font_measurer`` exists for exactly this: a
measurer instanced at the weight the caller is about to paint. Each test
below reproduces a call site that painted a label at an authored,
non-default ``font.weight`` but measured it with the plain
``get_font_measurer`` (fixed weight), so the measured width could be
narrower than the painted glyphs — undercounting a rail, a legend row, an
axis label's collision footprint, or an axis title's wrap budget.
"""

from __future__ import annotations


class TestUnparseableWeightFallsBackToDefault:
    """A `FontStyle.weight` authored as a non-numeric, non-CSS-keyword
    string (e.g. ``semibold`` — not one of normal/bold/bolder/lighter and
    not a number) is not a `wght` axis value `css_weight_to_axis` can
    resolve. Vega-Lite itself does not reject such a value at paint time —
    it simply paints at the browser's default weight instead of raising —
    so a board authoring it rendered on ``main``. `get_weighted_font_measurer`
    must match that: fall back to the unweighted default measurer rather
    than let `css_weight_to_axis`'s `ValueError` propagate and break a
    render that used to work."""

    def test_unparseable_weight_does_not_raise_and_matches_default(self) -> None:
        from dbt_charts.core.font_measure import (
            get_font_measurer,
            get_weighted_font_measurer,
        )

        text = "Northeast Territory Revenue"
        size = 14.0
        default_width = get_font_measurer("Inter").measure(text, size)
        fallback_width = get_weighted_font_measurer("Inter", "semibold").measure(
            text, size
        )
        assert fallback_width == default_width
