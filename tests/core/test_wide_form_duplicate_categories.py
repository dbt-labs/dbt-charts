"""Wide-form series (``y: [a, b]``) over duplicated category rows raise.

A wide-form line, area, or bar has one row per category; two rows for the same
category would silently overlap or sum, so the chart reports an error instead.
"""

from __future__ import annotations

import pytest

from ._engine_render import render_chart_result


@pytest.mark.parametrize("chart_type", ["bar", "line", "area"])
def test_wide_form_duplicate_categories_raise(chart_type: str) -> None:
    duplicated = [
        {"month": "Jan", "revenue": 10, "expenses": 30},
        {"month": "Jan", "revenue": 20, "expenses": 40},
    ]
    result = render_chart_result(
        {"type": chart_type, "x": "month", "y": ["revenue", "expenses"]},
        duplicated,
        width=400,
    )
    assert any("duplicate" in d.message.lower() for d in result.chart_errors)
