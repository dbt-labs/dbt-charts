"""`type: funnel` is a bar drawn by the theme's funnel recipe.

The recipe is `style.charts.funnel`, applied over `charts.bar` the way
`charts.donut` applies over `charts.pie`; the author's own style wins over both.
"""

from __future__ import annotations

import re

import pytest

from .._svg_render import render_board_to_svg

_BOARD = """
title: Funnel
queries:
  q1:
    type: values
    rows:
      - {{stage: Visit, n: 1000}}
      - {{stage: Signup, n: 600}}
      - {{stage: Buy, n: 200}}
charts:
  c1:
    query: q1
    type: funnel
    x: stage
    y: n
{style}
rows:
  - c1
"""


def test_a_funnel_draws_ribbons() -> None:
    svg = render_board_to_svg(_BOARD.format(style=""))
    assert 'data-dct-role="ribbon"' in svg


def test_a_funnel_labels_its_ribbons_by_percent_lost() -> None:
    svg = render_board_to_svg(_BOARD.format(style=""))
    assert 'class="role-ribbon-label"' in svg
    assert "\u221240%" in svg
    assert "\u221267%" in svg


_COLORED = """
title: Funnel
queries:
  q1:
    type: values
    rows:
      - {stage: Visit, seg: a, n: 1000}
      - {stage: Visit, seg: b, n: 800}
      - {stage: Signup, seg: a, n: 600}
      - {stage: Signup, seg: b, n: 300}
      - {stage: Buy, seg: a, n: 200}
      - {stage: Buy, seg: b, n: 100}
charts:
  c1:
    query: q1
    type: funnel
    x: stage
    y: n
    color: seg
rows:
  - c1
"""


def test_a_default_colored_funnel_renders() -> None:
    svg = render_board_to_svg(_COLORED)
    assert 'data-dct-role="ribbon"' in svg
    assert "role-ribbon-label" in svg
    assert "\u221240%" in svg, "the first series loses 40% at its second stage"


_TABLE = "    support_table:\n      entries:\n        - source: n\n"


def _fill_of(svg: str, text: str) -> str:
    match = re.search(rf'fill="(#[0-9A-Fa-f]+)"[^>]*>{re.escape(text)}<', svg)
    assert match, f"no text {text!r} in the render"
    return match.group(1).lower()


@pytest.mark.parametrize("theme", ["clarity", "paper", "stark", "vivid", "neon"])
def test_a_funnels_stage_values_wear_its_stage_names_ink(theme: str) -> None:
    board = _BOARD.format(style=_TABLE).replace("title: Funnel", f"extends: {theme}")
    svg = render_board_to_svg(board)
    assert _fill_of(svg, "600") == _fill_of(svg, "Signup")
