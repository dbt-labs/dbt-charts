"""``y: [a, b]`` + ``color: dim`` on bar/area/line — the wide fold's synthetic
series key widens to a ``<dimension> - <measure>`` composite, so a pivoted
result (N measures as columns, grouped by a dimension) draws N × k series.
"""

from __future__ import annotations

from typing import Any

import pytest

from dbt_charts.core.diagnostics import (
    ERR_BAR_DUPLICATE_ROWS,
    ERR_MULTI_Y_COLOR_CONFLICT,
)
from dbt_charts.core.diagnostics.codes_render import (
    ERR_COLOR_NULL_SERIES,
    ERR_ENGINE_REFUSED,
    ERR_GAP_FILL_BUCKET_COLLISION,
)
from dbt_charts.core.render.render_result import RenderResult

from ..._engine_render import render_chart_result

# Two measures × two lists: the shape every semantic-layer / pivoted result has.
_DATA: list[dict[str, Any]] = [
    {"date": "2024-01-01", "list": "bugs", "messages": 312, "fixes": 128},
    {"date": "2024-01-01", "list": "hackers", "messages": 2306, "fixes": 903},
    {"date": "2024-02-01", "list": "bugs", "messages": 300, "fixes": 100},
    {"date": "2024-02-01", "list": "hackers", "messages": 2400, "fixes": 950},
]


def _render(chart: dict[str, Any], data: list[dict[str, Any]]) -> RenderResult:
    return render_chart_result(chart, data, width=480, board={"theme": "stark"})


def _codes(result: RenderResult) -> set[str]:
    return {d.code for d in result.chart_errors}


class TestCompositeSeries:
    @pytest.mark.parametrize("chart_type", ["line", "area", "bar"])
    def test_dimension_in_data_no_longer_trips_duplicate_rows(self, chart_type):
        """Two rows per x (one per list) is the right grain once color: names
        the list — the uniqueness key is (x, dim), not bare x.

        Scatter is deliberately excluded: two points sharing one x is not
        a duplicate for scatter the way it is for bar/line/area (no
        stack/line-continuity to corrupt), so it never runs
        ERR_BAR_DUPLICATE_ROWS's check at all.
        """
        chart = {
            "type": chart_type,
            "x": "date",
            "y": ["messages", "fixes"],
            "color": "list",
        }
        assert _codes(_render(chart, _DATA)) == set()
        without_color = {k: v for k, v in chart.items() if k != "color"}
        # A bar over dates buckets its x before it checks for duplicates, so two
        # rows in one bucket are the bucket collision there.
        refused = (
            ERR_GAP_FILL_BUCKET_COLLISION
            if chart_type == "bar"
            else ERR_BAR_DUPLICATE_ROWS
        )
        assert refused.code in _codes(_render(without_color, _DATA))

    def test_single_measure_list_still_crosses_the_dimension(self):
        """``y: [a]`` is wide (the emitters branch on shape, not length), so
        one measure by two lists is two composite series."""
        chart = {"type": "line", "x": "date", "y": ["messages"], "color": "list"}
        svg = _render(chart, _DATA).output
        assert "bugs - Messages" in svg
        assert "hackers - Messages" in svg

    def test_null_dimension_is_rejected_whatever_its_dtype(self):
        """A null dimension names no series in Python but VL's fold still
        paints it — so it is refused up front, even on a numeric column that
        the ordinary series-color null check would wave through as continuous."""
        data = [dict(r, list=(1 if r["list"] == "bugs" else None)) for r in _DATA]
        chart = {
            "type": "line",
            "x": "date",
            "y": ["messages", "fixes"],
            "color": "list",
        }
        assert ERR_COLOR_NULL_SERIES.code in _codes(_render(chart, data))

    def test_gradient_color_still_conflicts(self):
        """A gradient binds color to a numeric scale; it names no series to
        cross the measures with, so the fold still refuses it."""
        chart = {
            "type": "line",
            "x": "date",
            "y": ["messages", "fixes"],
            "color": "messages",
            "style": {"color": {"gradient": {"palette": ["#ffffff", "#0000ff"]}}},
        }
        assert ERR_MULTI_Y_COLOR_CONFLICT.code in _codes(_render(chart, _DATA))

    def test_measure_name_containing_separator_rejected_with_no_data(self):
        """A measure column whose own name contains the ``<value> - <measure>``
        composite separator can't be split back apart -- this must be caught
        from the authored y: list alone, with EMPTY rows. The engine's failure
        names no chart, so the host refuses the board."""
        chart = {
            "type": "line",
            "x": "date",
            "y": ["messages", "gross - net"],
            "color": "list",
        }
        no_rows = {
            "q": {
                "type": "values",
                "columns": ["date", "list", "messages", "gross - net"],
                "values": [],
            }
        }
        result = render_chart_result(
            chart, [], width=480, board={"theme": "stark", "queries": no_rows}
        )
        assert result.chart_errors == []
        assert result.board_error is not None
        assert result.board_error.code == ERR_ENGINE_REFUSED.code
