from __future__ import annotations

import re

from dbt_charts.core.compile.config import get_theme_style
from dbt_charts.core.compile.resolve.style.board import resolve_chart_style_context
from dbt_charts.core.compile.resolve.style.palette import mark_ink

from .._svg_render import render_board_to_svg

_BOARD = """
queries:
  q:
    type: values
    rows:
      - {year: 2020, source: Coal, twh: 30}
      - {year: 2020, source: Solar, twh: 10}
      - {year: 2021, source: Coal, twh: 25}
      - {year: 2021, source: Solar, twh: 15}
charts:
  stream:
    query: q
    type: area
    x: year
    y: twh
    color: source
    style:
      stack: center
      key:
        type: direct
        direct:
          position: end
      color:
        categorical:
          palette: ["#2a4d8f", "#3d8f5a"]
rows:
  - stream
style:
  charts:
    category_colors:
      source:
        values:
          Coal: "#4a4a4a"
"""


def _label_ink(svg: str, series: str) -> str:
    match = re.search(
        rf'<text[^>]*\sfill="(#[0-9a-f]{{6}})"[^>]*aria-label="source: {series}"', svg
    )
    assert match, f"no endpoint label for {series}"
    return match.group(1)


def test_pin_outside_the_palette_gets_the_companion_ink_of_the_pinned_color() -> None:
    canvas = resolve_chart_style_context(get_theme_style()).board_canvas
    ink = _label_ink(render_board_to_svg(_BOARD), "Coal")
    assert ink == mark_ink("#4a4a4a", canvas, None)
    assert ink != "#4a4a4a"
    assert ink != mark_ink("#2a4d8f", canvas, None)


_NESTED_BOARD = """
queries:
  q:
    type: values
    rows:
      - {year: 2020, source: Coal, twh: 30}
      - {year: 2020, source: Solar, twh: 10}
      - {year: 2021, source: Coal, twh: 25}
      - {year: 2021, source: Solar, twh: 15}
charts:
  stream:
    query: q
    type: area
    x: year
    y: twh
    color: source
    style:
      stack: center
      key:
        type: direct
        direct:
          position: end
      color:
        categorical:
          palette: ["#2a4d8f", "#3d8f5a"]
  other:
    query: q
    type: area
    x: year
    y: twh
    color: source
{root_style}
rows:
  - stream
  - style:
      charts:
        category_colors:
          source:
            values:
              Coal: "#aa0000"
    rows:
      - other
"""


def test_pin_authored_only_on_a_nested_board_still_gets_a_companion() -> None:
    svg = render_board_to_svg(_NESTED_BOARD.replace("{root_style}", ""))
    assert _label_ink(svg, "Coal")


def test_root_and_nested_pins_for_one_field_both_get_companions() -> None:
    root_style = """style:
  charts:
    category_colors:
      source:
        values:
          Coal: "#4a4a4a"
"""
    svg = render_board_to_svg(_NESTED_BOARD.replace("{root_style}", root_style))
    assert _label_ink(svg, "Coal")
