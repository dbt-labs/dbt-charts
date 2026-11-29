"""`y_label` titles the value axis only: a layered chart's base series keeps its
column name in the legend (renamed only by `style.key.legend.values`)."""

from __future__ import annotations

import pytest

from dbt_charts.core.render.engine_router import EngineMode, set_engine_mode

from ._svg_render import legend_label_order, render_board_to_svg

_BASES = {
    "bar": ("type: bar\n    x: month\n    y: orders", ""),
    "bar-horizontal": (
        "type: bar\n    x: month\n    y: orders",
        "      orientation: horizontal\n",
    ),
    "bar-numeric-x": ("type: bar\n    x: n\n    y: orders", ""),
    "bar-temporal": ("type: bar\n    x: day\n    y: orders", ""),
    "line": ("type: line\n    x: month\n    y: orders", ""),
    "scatter": ("type: scatter\n    x: n\n    y: orders", ""),
}


def _board(family: str, y_label: str | None) -> str:
    base, style = _BASES[family]
    label = f"\n    y_label: {y_label}" if y_label else ""
    return f"""
queries:
  q:
    type: values
    rows:
      - {{month: Jan, n: 1, day: 2026-01-01, orders: 10, basket: 3}}
      - {{month: Feb, n: 2, day: 2026-02-01, orders: 14, basket: 4}}
      - {{month: Mar, n: 3, day: 2026-03-01, orders: 12, basket: 5}}
charts:
  c:
    query: q
    {base}{label}
    layers:
      - type: line
        y: basket
    style:
{style}      legend:
        position: top
rows:
  - c
"""


@pytest.fixture(params=[EngineMode.AUTO, EngineMode.LEGACY])
def engine_mode(request: pytest.FixtureRequest):  # type: ignore[no-untyped-def]
    """The bind/layout engine, then the chart-renderer path a refused board falls back to."""
    set_engine_mode(request.param)
    yield request.param
    set_engine_mode(EngineMode.AUTO)


@pytest.mark.usefixtures("engine_mode")
@pytest.mark.parametrize("family", _BASES)
def test_y_label_leaves_the_base_legend_entry_on_its_column_name(family: str) -> None:
    plain = render_board_to_svg(_board(family, None))
    labeled = render_board_to_svg(_board(family, "Orders placed per month"))
    assert legend_label_order(plain) == ["Orders", "Basket"]
    assert legend_label_order(labeled) == ["Orders", "Basket"]
    assert "Orders placed per month" in labeled
