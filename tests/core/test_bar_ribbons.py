"""Bar ribbons: `style.marks.bar.ribbons.visible` reaches the engine and draws."""

from __future__ import annotations

from ._svg_render import render_board_to_svg

_BOARD = """
title: Ribbons
queries:
  q1:
    type: values
    rows:
      - {{stage: Visit, kind: web, n: 100}}
      - {{stage: Visit, kind: app, n: 60}}
      - {{stage: Signup, kind: web, n: 70}}
      - {{stage: Signup, kind: app, n: 30}}
      - {{stage: Buy, kind: web, n: 20}}
      - {{stage: Buy, kind: app, n: 10}}
charts:
  c1:
    query: q1
    type: bar
    x: stage
    y: n
    color: kind
    style:
      stack: zero
{marks}
rows:
  - c1
"""

_RIBBONS_ON = """      marks:
        bar:
          ribbons:
            visible: true"""


def test_ribbons_draw_when_visible() -> None:
    svg = render_board_to_svg(_BOARD.format(marks=_RIBBONS_ON))
    assert 'data-dct-role="ribbon"' in svg


def test_no_ribbons_by_default() -> None:
    svg = render_board_to_svg(_BOARD.format(marks=""))
    assert 'data-dct-role="ribbon"' not in svg
