"""A y axis title's style follows the theme and never depends on whether its text
came from `y_label` or the column name, on a single or a dual axis."""

from __future__ import annotations

import re
from collections.abc import Iterator

import pytest

from dbt_charts.core.render.engine_router import EngineMode, set_engine_mode

from ._svg_render import render_board_to_svg

_DUAL = "\n    layers:\n      - type: line\n        y: basket\n        axis_y:\n          position: right"


def _board(y_label: str | None, dual: bool) -> str:
    label = f"\n    y_label: {y_label}" if y_label else ""
    return f"""
queries:
  q:
    type: values
    rows:
      - {{month: Jan, orders: 10, basket: 3}}
      - {{month: Feb, orders: 14, basket: 4}}
      - {{month: Mar, orders: 12, basket: 5}}
charts:
  c:
    query: q
    type: bar
    x: month
    y: orders{label}{_DUAL if dual else ""}
rows:
  - c
"""


def _left_title_style(svg: str) -> tuple[str, str, str]:
    tag = next(m.group(0) for m in re.finditer(r"<text[^>]*rotate\(-90[^>]*>", svg))

    def attr(name: str) -> str:
        found = re.search(rf'{name}="([^"]*)"', tag)
        return found.group(1) if found else ""

    return attr("font-weight"), attr("fill"), attr("font-size")


@pytest.fixture(params=[EngineMode.AUTO, EngineMode.LEGACY])
def engine_mode(request: pytest.FixtureRequest) -> Iterator[EngineMode]:
    set_engine_mode(request.param)
    yield request.param
    set_engine_mode(EngineMode.AUTO)


@pytest.mark.usefixtures("engine_mode")
def test_a_single_axis_title_the_theme_hides_stays_hidden_without_a_label() -> None:
    assert not re.search(r"rotate\(-90", render_board_to_svg(_board(None, False)))
    assert "Orders placed" in render_board_to_svg(_board("Orders placed", False))


@pytest.mark.usefixtures("engine_mode")
def test_a_dual_axis_left_title_style_ignores_where_its_text_came_from() -> None:
    plain = _left_title_style(render_board_to_svg(_board(None, True)))
    labeled = _left_title_style(render_board_to_svg(_board("Orders placed", True)))
    assert plain == labeled
