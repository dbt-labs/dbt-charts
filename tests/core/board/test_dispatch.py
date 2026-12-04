"""A nested board paints no second copy of its parent's translucent background.

``style.background`` is not inherited: a nested board that authors no
background of its own paints nothing of its own.
"""

from __future__ import annotations

from .._svg_render import render_board_to_svg

_TINT = 'fill="rgba(0, 0, 0, 0.5)"'

# The root legitimately paints its own tint twice: the page rect and the
# layout's own "under items" card. A third occurrence would be the child
# re-painting the same tint.
_ROOT_TINT_COUNT = 2


def test_unauthored_nested_board_paints_no_second_tint() -> None:
    svg = render_board_to_svg(
        """\
title: Root
style:
  background: "rgba(0, 0, 0, 0.5)"
rows:
  - title: Child
    text: "hello"
"""
    )
    assert svg.count(_TINT) == _ROOT_TINT_COUNT


def test_nested_board_authoring_an_unrelated_key_paints_no_second_tint() -> None:
    svg = render_board_to_svg(
        """\
title: Root
style:
  background: "rgba(0, 0, 0, 0.5)"
rows:
  - title: Child
    style:
      gap: 12
    text: "hello"
"""
    )
    assert svg.count(_TINT) == _ROOT_TINT_COUNT
