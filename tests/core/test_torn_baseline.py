"""`grid.torn_baseline`: rendered wave."""

from __future__ import annotations

from collections.abc import Iterator
from typing import Any

import pytest

from dbt_charts.core.config import reset_config

from ._engine_render import render_chart_svg


@pytest.fixture(autouse=True)
def _reset() -> Iterator[None]:
    reset_config()
    yield
    reset_config()


def _line_svg(torn_enabled: bool) -> str:
    chart: dict[str, Any] = {
        "type": "line",
        "x": "month",
        "y": "price",
        "style": {
            "axis_y": {
                "grid": {"visible": True, "torn_baseline": {"enabled": torn_enabled}}
            }
        },
    }
    data = [{"month": f"2026-{m:02d}-01", "price": 52.0 + m} for m in range(1, 7)]
    return render_chart_svg(chart, data)


def test_enabled_torn_baseline_draws_the_wave() -> None:
    assert 'class="torn-baseline"' in _line_svg(True)
    assert 'class="torn-baseline"' not in _line_svg(False)


def _scatter_svg(style: dict[str, Any]) -> str:
    chart: dict[str, Any] = {
        "type": "scatter",
        "x": "spend",
        "y": "price",
        "style": {
            **style,
            "axis_y": {
                **style.get("axis_y", {}),
                "scale": {"continuous": {"zero": False}},
            },
        },
    }
    data = [{"spend": 10.0 + m, "price": 52.0 + 3 * m} for m in range(6)]
    return render_chart_svg(chart, data)


def test_scatter_tears_only_when_its_chart_asks() -> None:
    assert 'class="torn-baseline"' not in _scatter_svg({})
    chart_wide = {"axis": {"grid": {"torn_baseline": {"enabled": True}}}}
    assert 'class="torn-baseline"' in _scatter_svg(chart_wide)
    one_axis = {"axis_y": {"grid": {"torn_baseline": {"enabled": True}}}}
    assert _scatter_svg(one_axis).count('class="torn-baseline"') == 1
