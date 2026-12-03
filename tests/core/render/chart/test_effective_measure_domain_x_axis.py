"""Pins what resolve bakes for an unauthored x-axis.

Unlike y, resolve never bakes ``domain_min``/``domain_max`` for x, and bakes a
zero anchor only for a percent-formatted x (``test_scatter_x_zero_anchor.py``).
The engine therefore fits an unpinned non-percent x to its data extent. A
future x-side headroom bake that starts populating ``domain_min``/``domain_max``
for x would change that, and these tests catch it because they resolve a real
scatter chart through ``resolve()`` rather than constructing the axis by hand.
"""

from __future__ import annotations

from typing import Any

from dbt_charts.core.compile.config import get_theme_style, reset_config
from dbt_charts.core.compile.models.chart.normalized import ScatterChart
from dbt_charts.core.compile.resolve import resolve
from dbt_charts.core.compile.resolve.style.board import resolve_chart_style_context
from dbt_charts.core.render.chart.type_inference import is_zero_anchored

_ROWS: list[dict[str, Any]] = [
    {"x": 10.0, "y": 1.0},
    {"x": 480.0, "y": 2.0},
]


def _resolved_axis_x():
    reset_config()
    ctx = resolve_chart_style_context(get_theme_style())
    chart = ScatterChart(id="t", type="scatter", x="x", y="y")
    resolved = resolve(chart, _ROWS, chart_style_context=ctx)
    return resolved.style.axis_x


def test_unauthored_x_axis_bakes_no_domain_edges() -> None:
    """resolve never bakes domain_min/domain_max for x -- both None."""
    ax = _resolved_axis_x()
    assert ax.domain_min is None
    assert ax.domain_max is None


def test_unauthored_x_axis_is_never_zero_anchored() -> None:
    """The smart-zero heuristic only runs against y -- an unauthored x-axis's
    scale is never anchored, so is_zero_anchored is always False there."""
    ax = _resolved_axis_x()
    assert is_zero_anchored(ax.scale) is False
