"""Tests: decouple label density from tick/grid density on temporal axes.

``style.axis_x.scale.values`` pins ticks, gridlines, AND labels to one list.
Sparse editorial labels (first + last + every-5) then force unevenly-spaced
gridlines. ``style.axis_x.labels.values`` is the new primitive: it filters
which ticks show LABEL TEXT (via a Vega labelExpr membership test), while
tick/grid density stays governed by ``axis_x.scale.values`` (or the auto-fill
default) exactly as before — fully decoupled.

Mechanism: ticks/gridlines are left at their natural (dense) rhythm; a
labelExpr blanks any tick whose date isn't in the authored ``labels.values``
list. Verified empirically against real Vega (vl_convert) before this file
was written — see ai_notes probes under the task's scratch directory.
"""

from __future__ import annotations

from typing import Any

from ._engine_render import render_chart_result


def _error_message(
    chart: dict[str, Any],  # type-state: explicit_any — authored chart YAML
    data: list[dict[str, Any]],  # type-state: explicit_any — test rows
) -> str:
    [error] = render_chart_result(chart, data, width=600).chart_errors
    return error.message


def _annual_data(start: int = 2008, end: int = 2025) -> list[dict]:
    """18 annual points, 2008-01-01 .. 2025-01-01 — mirrors the audit repro board."""
    return [
        {"launch_year": f"{y}-01-01", "launches": 100 + i * 7}
        for i, y in enumerate(range(start, end + 1))
    ]


class TestValidation:
    """No magic — label.values on a non-temporal axis errors loudly."""

    def test_label_values_on_nominal_x_axis_raises(self):
        # A line never auto-swaps orientation (unlike bar, which routes a
        # nominal category axis to horizontal/VL-y when data isn't temporal)
        # so its x-encoding reliably exercises the engine's x-axis builder.
        chart = {
            "type": "line",
            "x": "category",
            "y": "count",
            "style": {"axis_x": {"labels": {"values": ["foo", "bar"]}}},
        }
        data = [
            {"category": "foo", "count": 1},
            {"category": "bar", "count": 2},
            {"category": "baz", "count": 3},
        ]
        assert "labels.values" in _error_message(chart, data)

    def test_label_values_on_bar_auto_orient_horizontal_raises(self):
        # Bar auto-orients horizontal whenever x is nominal (non-temporal) —
        # the common path. A horizontal bar's categorical axis bypasses the
        # x-axis builder (and therefore its labels.values guard) entirely —
        # regression for the silent no-op this test pins.
        chart = {
            "type": "bar",
            "x": "category",
            "y": "count",
            "style": {"axis_x": {"labels": {"values": ["foo"]}}},
        }
        data = [
            {"category": "foo", "count": 1},
            {"category": "bar", "count": 2},
            {"category": "baz", "count": 3},
        ]
        assert "labels.values" in _error_message(chart, data)

    def test_label_values_on_forced_horizontal_bar_raises_even_with_iso_x(self):
        # An authored orientation: horizontal (not auto-inferred) with x data
        # that IS a valid ISO date is still rejected: a horizontal bar's
        # categorical axis is unconditionally nominal, so there is no
        # date-aware label path to honor labels.values on regardless of
        # whether the values are ISO-shaped. Pins that the guard's
        # cause/remedy name the orientation, not a false ISO-format
        # complaint, on this reachable path.
        chart = {
            "type": "bar",
            "x": "month",
            "y": "v",
            "style": {
                "orientation": "horizontal",
                "axis_x": {"labels": {"values": ["2024-01-01", "2024-07-01"]}},
            },
        }
        data = [{"month": f"2024-{i:02d}-01", "v": i * 10} for i in range(1, 13)]
        assert "never honors it" in _error_message(chart, data)

    def test_label_values_on_quantitative_x_axis_raises(self):
        chart = {
            "type": "line",
            "x": "x",
            "y": "y",
            "style": {"axis_x": {"labels": {"values": [1, 2, 3]}}},
        }
        data = [{"x": 1, "y": 1}, {"x": 2, "y": 4}, {"x": 3, "y": 9}]
        assert "labels.values" in _error_message(chart, data)

    def test_non_iso_label_value_raises_clear_error(self):
        chart = {
            "type": "bar",
            "x": "launch_year",
            "y": "launches",
            "style": {"axis_x": {"labels": {"values": ["not-a-date"]}}},
        }
        assert "ISO" in _error_message(chart, _annual_data())


class TestBucketStringDomains:
    """Bucket-string x data reaching the encoder unnormalized (bar path).

    ISO-shaped bucket strings (YYYY-MM) are UTC-safe under Vega's
    toDate(datum.value) so the membership filter works — allowed. Non-ISO
    bucket labels (Q1 2024) parse local/NaN in JS, which would silently
    blank every label — rejected with the coded error instead.
    """

    def test_non_iso_bucket_strings_rejected(self):
        # "Qn YYYY" is normalized to ISO on the bar x path too, so use a shape that's temporal
        # enough to keep bar's orientation vertical (_is_temporal_value
        # matches dash-separated MM-DD-YYYY) but isn't a recognized bucket
        # family (only slash-separated MM/DD/YYYY normalizes) to pin the
        # non-ISO rejection.
        chart = {
            "type": "bar",
            "x": "m",
            "y": "v",
            "style": {"axis_x": {"labels": {"values": ["2024-01-01"]}}},
        }
        data = [{"m": f"0{i}-15-2024", "v": i * 10} for i in range(1, 5)]
        assert "labels.values" in _error_message(chart, data)

    def test_subdaily_timestamps_on_forced_ordinal_axis_rejected(self):
        """Sub-daily timestamps skip bucket normalization; on an authored
        ordinal axis the raw '...T13:30:00' strings would parse LOCAL in JS
        and silently blank every label — must raise loudly instead."""
        chart = {
            "type": "line",
            "x": "m",
            "y": "v",
            "style": {
                "axis_x": {"type": "ordinal", "labels": {"values": ["2024-01-15"]}}
            },
        }
        data = [{"m": f"2024-01-15T{h:02d}:30:00", "v": h} for h in range(6)]
        assert "labels.values" in _error_message(chart, data)
