"""A KPI value with no format prints at most two real decimals, never padded."""

import re

import pytest

from ._engine_render import render_chart_svg


@pytest.mark.parametrize(
    ("value", "expected"),
    [(35.6, "35.6"), (35.67, "35.67"), (0.5, "0.5"), (35.678, "35.68"), (35, "35")],
)
def test_unformatted_value_prints_at_most_two_real_decimals(
    value: float, expected: str
) -> None:
    svg = render_chart_svg({"type": "kpi", "value": "v"}, [{"v": value}])
    assert expected in re.findall(r">([^<>]*)</", svg)
