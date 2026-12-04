"""`y_column` names the y column an annotation reads: the scale the engine draws it on."""

from __future__ import annotations

import re
from typing import Any

import pytest

from .._engine_render import render_chart_svg

REGIONS = ("East", "West", "North", "South")
ROWS: list[dict[str, Any]] = [
    {"region": r, "revenue": rev, "cost": cost, "churn_rate": churn}
    for r, rev, cost, churn in zip(
        REGIONS,
        (10.0, 14.0, 8.0, 12.0),
        (1.0, 2.0, 3.0, 6.0),
        (0.02, 0.10, 0.04, 0.06),
        strict=True,
    )
]
PINNED_LINE = {"type": "line", "y": "churn_rate", "axis_y": {"position": "right"}}


# --- drawing ---------------------------------------------------------------


def _svg(annotations: list[dict[str, Any]]) -> str:
    return render_chart_svg(
        {
            "type": "bar",
            "x": "region",
            "y": "revenue",
            "layers": [PINNED_LINE],
            "annotations": annotations,
        },
        ROWS,
        width=600.0,
    )


def _rule_y(svg: str) -> float:
    marks = re.search(r'<g class="annotations-marks"[^>]*>(.*?)</g></g>', svg)
    assert marks is not None
    [y1] = re.findall(r'<line x1="0" y1="([\d.]+)"', marks.group(1))
    return float(y1)


def test_the_engine_draws_a_layer_rule_on_the_layers_scale() -> None:
    def rule_y(y: float, y_column: str | None = None) -> float:
        rule: dict[str, Any] = {"type": "rule", "y": y}
        if y_column is not None:
            rule["y_column"] = y_column
        return _rule_y(_svg([rule]))

    on_layer = rule_y(0.05, "churn_rate")
    layer_bottom = rule_y(0.0, "churn_rate")
    layer_top = rule_y(0.10, "churn_rate")
    # The layer's 0 to 10% axis puts 5% at mid-height of the plot.
    assert on_layer == pytest.approx((layer_bottom + layer_top) / 2, abs=1.0)
    # On the primary 0 to 14 axis 5% is about a pixel above the baseline.
    assert rule_y(0.05) == pytest.approx(layer_bottom, abs=2.0)


def test_a_layer_rule_past_the_layers_data_widens_the_layers_axis() -> None:
    svg = _svg([{"type": "rule", "y": 0.30, "y_column": "churn_rate"}])
    assert "300m" in re.findall(r"<text[^>]*>([^<]*)</text>", svg)
    assert _rule_y(svg) == pytest.approx(0.0, abs=0.5)
