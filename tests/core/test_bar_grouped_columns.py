"""Tests for grouped column chart default behavior.

When a bar chart has a color field and stack is not authored (None), the
renderer defaults to side-by-side grouped columns via xOffset (vertical) or
yOffset (horizontal) instead of a stacked default.
"""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts.core.diagnostics import Diagnostic

from ._engine_render import render_chart_result


def _errors(
    data: list[dict[str, Any]],  # type-state: explicit_any — test rows
    *,
    overlap: Any = None,  # type-state: explicit_any — authored overlap
    stack: str | None = None,
    **chart: Any,  # type-state: explicit_any — authored chart keys
) -> list[Diagnostic]:
    spec: dict[str, Any] = {  # type-state: explicit_any — authored chart YAML
        "type": "bar",
        "x": "category",
        "y": "revenue",
        "color": "region",
        "style": {"orientation": "vertical"},
        **chart,
    }
    if overlap is not None:
        spec["style"]["overlap"] = overlap
    if stack is not None:
        spec["style"]["stack"] = stack
    authored = {key: value for key, value in spec.items() if value is not None}
    return render_chart_result(authored, data).chart_errors


MULTI_SERIES_DATA = [
    {"category": "Alpha", "revenue": 100, "region": "North"},
    {"category": "Alpha", "revenue": 80, "region": "South"},
    {"category": "Beta", "revenue": 120, "region": "North"},
    {"category": "Beta", "revenue": 90, "region": "South"},
]

THREE_SERIES_DATA = [
    {"category": "Alpha", "revenue": 100, "region": "North"},
    {"category": "Alpha", "revenue": 80, "region": "South"},
    {"category": "Alpha", "revenue": 60, "region": "West"},
    {"category": "Beta", "revenue": 120, "region": "North"},
    {"category": "Beta", "revenue": 90, "region": "South"},
    {"category": "Beta", "revenue": 70, "region": "West"},
]


class TestGroupedBarOverlap:
    """style.bar.overlap controls within-group bar spacing.

    Gap/touch (fraction ≤ 0) and vertical overlap emit a band-relative bar width;
    horizontal overlap emits a ``bandwidth('yOffset')`` size expression (the engine
    clamps height band > 1, so the band shorthand can't overlap horizontal
    bars — the expression form isn't clamped and needs no panel dimensions).
    Positive overlap is restricted to exactly 2 series.
    """

    def test_wide_by_dimension_counts_composites(self):
        """``y: [a, b]`` + ``color:`` with two values is four series, not
        two: positive overlap is refused, as it is for any four-series group."""
        data = [dict(row, cost=row["revenue"] // 2) for row in MULTI_SERIES_DATA]
        [error] = _errors(data, y=["revenue", "cost"], stack="none", overlap=0.5)
        assert error.code == "ERR-BAR-OVERLAP-SERIES-COUNT"
        assert "exactly 2 series (got 4)" in error.message

    @pytest.mark.parametrize("overlap", ["full", 1.0, 1.5])
    def test_full_overlap_over_a_non_unique_color_raises(self, overlap):
        """A full overlap would stack the series end to end past the axis."""
        [error] = _errors(MULTI_SERIES_DATA, overlap=overlap)
        assert error.code == "ERR-BAR-OVERLAP-FULL-NON-UNIQUE-COLOR"
        assert "'region'" in error.message

    def test_full_overlap_over_wide_measures_names_the_measures(self):
        data = [
            {"category": "Alpha", "revenue": 10, "cost": 4},
            {"category": "Beta", "revenue": 12, "cost": 6},
        ]
        [error] = _errors(
            data, y=["revenue", "cost"], color=None, stack="none", overlap="full"
        )
        assert "revenue, cost" in error.message

    def test_three_series_positive_overlap_raises(self):
        [error] = _errors(THREE_SERIES_DATA, overlap="partial")
        assert error.code == "ERR-BAR-OVERLAP-SERIES-COUNT"
        assert "2 series" in error.message
