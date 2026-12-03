"""TDD tests for dynamic endpoint label width (task: estimate-endpoint-label-width).

These tests must FAIL before the `label_width` field is dropped and replaced with
font-measurement-based width estimation.

Distinctive-value-plus-propagation pattern — no pixel value pinning.
"""

from __future__ import annotations

import pytest

from dbt_charts.core.compile.config import get_theme_style
from dbt_charts.core.compile.resolve import resolve
from dbt_charts.core.compile.resolve.style.board import (
    resolve_chart_style_context,
    resolve_style_and_context,
)
from dbt_charts.core.render.chart.geometry_warnings import collect_geometry_warnings
from dbt_charts.core.render.engine import render_native

from ...._results import rows_result

_BOARD_STYLE, _BOARD_CTX = resolve_style_and_context(get_theme_style())


@pytest.fixture
def make_resolved_chart(make_chart, model_copy_at):
    """Build a resolved line chart with endpoint_labels enabled and given series names."""

    def _build(series_names: list[str], chart_width: int = 400):
        chart = make_chart("line", x="date", y="value", color="series")

        data = []
        for name in series_names:
            data += [
                {"date": "2024-01-01", "value": 100, "series": name},
                {"date": "2024-02-01", "value": 120, "series": name},
                {"date": "2024-03-01", "value": 140, "series": name},
            ]

        seed = model_copy_at(get_theme_style(), "charts.key.direct.offset", 5.0)
        seed = model_copy_at(seed, "charts.key.type", "direct")
        board_style = resolve_chart_style_context(seed)

        resolved = resolve(chart, data, chart_style_context=board_style)
        return resolved, data

    return _build


def test_truncating_labels_records_the_full_series_names(make_resolved_chart):
    """The engine's warning names every series the cap cut, with full text."""
    long_name = "Enterprise Cloud Data Platform " + "x" * 69
    resolved, data = make_resolved_chart([long_name, "B"])

    with collect_geometry_warnings() as warnings:
        render_native(
            resolved,
            rows_result(data),
            width=600,
            height=300.0,
            padding=None,
            board_style=_BOARD_STYLE,
        )

    # An unbreakable name is cut even without its value, so the values stay.
    [warning] = warnings[resolved.id]["WARN-SERIES-LABEL-TRUNCATED"]
    assert (warning["authored_field"], warning["count"]) == ("color", 1)
    assert repr(long_name) in warning["labels"]


def test_labels_within_the_cap_record_nothing(make_resolved_chart):
    """Series names that fit are not reported as truncated."""
    resolved, data = make_resolved_chart(["Revenue", "Costs"])

    with collect_geometry_warnings() as warnings:
        render_native(
            resolved,
            rows_result(data),
            width=600,
            height=300.0,
            padding=None,
            board_style=_BOARD_STYLE,
        )

    assert "WARN-SERIES-LABEL-TRUNCATED" not in warnings.get(resolved.id, {})
