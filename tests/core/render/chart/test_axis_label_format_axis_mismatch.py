"""A number format authored on an axis whose field cannot carry it.

``style.axis_x`` addresses the DIMENSION channel on every cartesian family,
whatever the chart's visual orientation. On a horizontal bar that channel is
drawn down the left edge, so an author reading the picture calls the value
axis "the x axis" and writes the currency format there — and d3 formats every
category string as ``$NaN``. The same shape reaches a vertical bar, where the
mistake is less inviting but just as silent.

The house rule is one gate on every surface — axis_x, axis_y, the mirror
ghost, heatmap's y, and a temporal axis of either channel all raise the same
``ERR-LABEL-FORMAT-AXIS-MISMATCH``. Two things deliberately stay legal:

- numeric ticks on a band scale — ``stage_id: 1, 2, 3`` and numeric strings
  alike — format cleanly, so the engine cannot tell an intended format from a
  misaddressed one. Only the author can.
- a *time* spec is a separate grammar with its own date-like-ordinal paths,
  on any channel.

A *temporal* axis gets NO numeric-tick exemption: there is no reading of
``$,.0f`` over dates an author wanted, so any non-time spec there raises
unconditionally. Date-like buckets are the band-scale case worth naming:
``2024-01`` / ``Q1 2024`` are band-scale strings, not numbers, and "revenue
by quarter as a horizontal bar" is routine.
"""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts.core.diagnostics import Diagnostic, ErrorCode
from dbt_charts.core.diagnostics.codes_render import (
    ERR_LABEL_FORMAT_AXIS_MISMATCH,
    ERR_TIME_FORMAT_NOT_TEMPORAL,
)

from ..._engine_render import render_chart_result, render_chart_svg

_STAGES: list[dict[str, Any]] = [
    {"stage": "Prospect", "revenue": 1_200_000.0},
    {"stage": "Qualified", "revenue": 800_000.0},
    {"stage": "Closed", "revenue": 450_000.0},
]


def _x_format(fmt: str) -> dict[str, Any]:
    return {"labels": {"format": fmt}}


def _error(
    chart: dict[str, Any], data: list[dict[str, Any]], code: ErrorCode
) -> Diagnostic:
    errors = render_chart_result(chart, data, width=600).chart_errors
    matching = [e for e in errors if e.code == code.code]
    assert matching, [e.code for e in errors]
    return matching[0]


class TestNumberFormatOnCategoryAxisRaises:
    def test_horizontal_bar_axis_x_currency_names_the_measure_axis(self) -> None:
        """The reported case: the currency belongs on axis_y, and the error
        has to say so — a horizontal bar's axis_x is its categorical axis even
        though the reader sees it drawn vertically."""
        chart = {
            "type": "bar",
            "x": "stage",
            "y": "revenue",
            "style": {"orientation": "horizontal", "axis_x": _x_format("currency")},
        }
        message = _error(chart, _STAGES, ERR_LABEL_FORMAT_AXIS_MISMATCH).message
        assert "axis_y" in message
        assert "orientation" in message

    def test_vertical_bar_axis_x_currency_raises(self) -> None:
        """Same silent NaN without any orientation confusion to excuse it.

        Also the only pin on the DEFAULT remedy — every other raise test here
        traverses a call site that passes its own text."""
        chart = {
            "type": "bar",
            "x": "stage",
            "y": "revenue",
            "style": {"orientation": "vertical", "axis_x": _x_format("currency")},
        }
        error = _error(chart, _STAGES, ERR_LABEL_FORMAT_AXIS_MISMATCH)
        assert "style.axis_y.labels.format" in error.message

    def test_line_axis_x_currency_raises(self) -> None:
        """the engine's x-axis builder is the shared path — pinned on a second
        family so bar's own emitter isn't the only thing holding the gate."""
        chart = {
            "type": "line",
            "x": "stage",
            "y": "revenue",
            "style": {"axis_x": _x_format("currency")},
        }
        _error(chart, _STAGES, ERR_LABEL_FORMAT_AXIS_MISMATCH)

    @pytest.mark.parametrize(
        ("label", "buckets"),
        [
            ("month", ["2024-01", "2024-02", "2024-03"]),
            ("quarter", ["Q1 2024", "Q2 2024", "Q3 2024"]),
            ("fiscal_year", ["FY2024", "FY2025", "FY2026"]),
        ],
    )
    def test_horizontal_bar_date_like_buckets_raise(
        self, label: str, buckets: list[str]
    ) -> None:
        """The reported shape with the categories re-shaped. A date-like bucket
        infers ordinal rather than nominal, but it is still a band-scale string
        and NaNs identically — "revenue by quarter" as a horizontal bar is the
        routine board that lands here."""
        data: list[dict[str, Any]] = [
            {label: b, "revenue": 100.0 * i} for i, b in enumerate(buckets, 1)
        ]
        chart = {
            "type": "bar",
            "x": label,
            "y": "revenue",
            "style": {"orientation": "horizontal", "axis_x": _x_format("currency")},
        }
        _error(chart, data, ERR_LABEL_FORMAT_AXIS_MISMATCH)

    @pytest.mark.parametrize("y", ["m1", ["m1", "m2"]])
    def test_heatmap_axis_x_currency_names_the_color_channel(
        self, y: str | list[str]
    ) -> None:
        """Both heatmap shapes, because they reach the gate by different routes:
        a single measure through the engine's x-axis builder's mark_type branch,
        a list-y through the emitter's own call. Only the second draws no x axis
        dict at all — the band still paints category labels either way.

        A heatmap has no measure axis, so the default remedy (which names
        axis_y) would send the author straight back into NaN. Pinned on both
        routes so dropping either remedy is a test failure, not a silent
        regression.
        """
        data = [
            {"region": r, "m1": float(i), "m2": i * 2.0} for i, r in enumerate("NSE")
        ]
        chart = {
            "type": "heatmap",
            "x": "region",
            "y": y,
            "style": {"axis_x": _x_format("currency")},
        }
        message = _error(chart, data, ERR_LABEL_FORMAT_AXIS_MISMATCH).message
        assert "color" in message
        assert "axis_y" not in message
        # The remedy must not name a field the schema would then reject.
        assert "legend" not in message

    def test_scatter_axis_x_currency_raises(self) -> None:
        """Scatter forks to its own quantitative fast path before the shared
        cartesian encoding, so its categorical branch needs its own pin."""
        chart = {
            "type": "scatter",
            "x": "stage",
            "y": "revenue",
            "style": {"axis_x": _x_format("currency")},
        }
        _error(chart, _STAGES, ERR_LABEL_FORMAT_AXIS_MISMATCH)


class TestNumberFormatOnCategoryYAxisRaises:
    """The house rule folds in axis_y, the mirror ghost, heatmap's y, and a
    temporal axis of either channel — surfaces 2-5 from the task worksheet,
    each silently dropping or mispainting the format before this change."""

    def test_scatter_categorical_y_currency_raises(self) -> None:
        """Scatter's y (a dot plot) used to pop the format silently where
        axis_x's twin raises — the divergence this task retires."""
        chart = {
            "type": "scatter",
            "x": "hours",
            "y": "team",
            "style": {"axis_y": {"labels": {"format": "currency"}}},
        }
        data = [
            {"team": "Onboarding", "hours": 1.8},
            {"team": "Support", "hours": 2.4},
        ]
        error = _error(chart, data, ERR_LABEL_FORMAT_AXIS_MISMATCH)
        assert "axis_y" in error.message

    def test_heatmap_axis_y_currency_raises(self) -> None:
        """Heatmap's y is always nominal and was never gated — a currency
        format there painted ``$NaN`` row labels with no diagnostic."""
        data = [{"region": r, "m1": float(i)} for i, r in enumerate("NSE")]
        chart = {
            "type": "heatmap",
            "x": "m1",
            "y": "region",
            "style": {"axis_y": {"labels": {"format": "currency"}}},
        }
        message = _error(chart, data, ERR_LABEL_FORMAT_AXIS_MISMATCH).message
        assert "axis_y" in message
        assert "color" in message

    def test_scatter_categorical_y_mirror_format_currency_raises(self) -> None:
        """The mirror ghost re-adds a format the primary axis carries none
        of at all — ``mirror.format`` is authored-only, and it must gate the
        same way instead of painting ``$NaN`` on the opposite edge."""
        chart = {
            "type": "scatter",
            "x": "hours",
            "y": "team",
            "style": {"axis_y": {"mirror": {"format": "currency"}}},
        }
        data = [
            {"team": "Onboarding", "hours": 1.8},
            {"team": "Support", "hours": 2.4},
        ]
        message = _error(chart, data, ERR_LABEL_FORMAT_AXIS_MISMATCH).message
        # The opening clause must name the key the author actually wrote.
        # `axis_y.labels.format` is a different, real setting — pointing at
        # it sends them to edit something they never authored.
        assert message.startswith("style.axis_y.mirror.format")
        # A dot plot IS the shape whose measure is axis_x — its y is the
        # category — the opposite routing from the bar case below.
        assert "style.axis_x.labels.format" in message
        assert "style.axis_y.labels.format" not in message

    def test_heatmap_mirror_format_gets_the_no_measure_axis_remedy(self) -> None:
        """A heatmap has no measure axis at all — both axes are grid
        dimensions and the value is on color — so routing to either
        labels.format would raise again."""
        data = [{"region": r, "m1": float(i)} for i, r in enumerate("NSE")]
        chart = {
            "type": "heatmap",
            "x": "m1",
            "y": "region",
            "style": {"axis_y": {"mirror": {"format": "currency"}}},
        }
        message = _error(chart, data, ERR_LABEL_FORMAT_AXIS_MISMATCH).message
        assert message.startswith("style.axis_y.mirror.format")
        assert "color channel" in message
        assert "style.axis_y.labels.format" not in message
        assert "style.axis_x.labels.format" not in message

    def test_horizontal_bar_mirror_format_relabels_the_value_axis(self) -> None:
        """A horizontal bar's axis_y is its value axis, so the mirror repeats
        the values in the authored format instead of refusing over the
        category names."""
        chart = {
            "type": "bar",
            "x": "month",
            "y": "revenue",
            "style": {"axis_y": {"mirror": {"format": "currency"}}},
        }
        data = [{"month": "Jan", "revenue": 1.0}, {"month": "Feb", "revenue": 2.0}]
        assert ">$" in render_chart_svg(chart, data, width=600)

    def test_multi_measure_heatmap_axis_y_currency_raises(self) -> None:
        """A wide (list) y builds per-measure layer encodings with no axis
        dict and puts no y on the top encoding, so an authored format can
        never reach the axis — it neither took effect nor refused, the one
        surface the house rule missed."""
        data = [{"region": r, "2023": 1.0, "2024": 2.0} for r in "NSE"]
        chart = {
            "type": "heatmap",
            "x": "region",
            # Year columns on purpose: the commonest wide shape, and the one
            # a numeric-tick exemption would wave through. Nothing about the
            # measure names can make an inert format take effect.
            "y": ["2023", "2024"],
            "style": {"axis_y": {"labels": {"format": "currency"}}},
        }
        message = _error(chart, data, ERR_LABEL_FORMAT_AXIS_MISMATCH).message
        assert "axis_y" in message
        assert "color" in message

    def test_line_axis_x_currency_on_temporal_raises(self) -> None:
        """A number spec on a temporal x used to paint the literal text
        across the axis, deliberately carved out of the old gate. Temporal
        folds in: dates get no numeric-tick exemption, so this raises like
        every other axis now, and the remedy points at a time spec or
        ``style.time_format`` instead of a channel swap."""
        data = [
            {"month": f"2024-{m:02d}-01", "revenue": float(m)} for m in range(1, 13)
        ]
        chart = {
            "type": "line",
            "x": "month",
            "y": "revenue",
            "style": {"axis_x": _x_format("currency")},
        }
        error = _error(chart, data, ERR_LABEL_FORMAT_AXIS_MISMATCH)
        assert "time spec" in error.message


class TestLegalFormatsAreUntouched:
    @pytest.mark.parametrize("family", ["bar", "line"])
    def test_time_format_on_a_category_x_raises_not_invalid_date(
        self, family: str
    ) -> None:
        """A time pattern over team names would paint "Invalid Date"."""
        chart = {
            "type": family,
            "x": "stage",
            "y": "revenue",
            "style": {"axis_x": _x_format("%b %Y")},
        }
        message = _error(chart, _STAGES, ERR_TIME_FORMAT_NOT_TEMPORAL).message
        assert "style.axis_x.labels.format" in message
        assert "'stage'" in message
        assert "%b %Y" in message

    def test_time_format_on_a_quantitative_x_raises(self) -> None:
        data = [{"customers": i * 140.0, "arr": float(i)} for i in range(30)]
        chart = {
            "type": "line",
            "x": "customers",
            "y": "arr",
            "style": {"axis_x": _x_format("%b %Y")},
        }
        _error(chart, data, ERR_TIME_FORMAT_NOT_TEMPORAL)

    def test_scatter_categorical_y_time_format_raises(self) -> None:
        chart = {
            "type": "scatter",
            "x": "hours",
            "y": "team",
            "style": {"axis_y": {"labels": {"format": "%b %Y"}}},
        }
        data = [
            {"team": "Onboarding", "hours": 1.8},
            {"team": "Support", "hours": 2.4},
        ]
        error = _error(chart, data, ERR_TIME_FORMAT_NOT_TEMPORAL)
        assert "style.axis_y.labels.format" in error.message
