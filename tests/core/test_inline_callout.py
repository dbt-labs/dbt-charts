"""A callout written inline in rows/cols compiles like any inline chart."""

from __future__ import annotations

from ._svg_render import render_board_to_svg

BOARD = """
title: T
rows:
  - type: callout
    title: Heads up
    message: Static message.
"""


def test_inline_callout_renders_its_message() -> None:
    assert "Static message." in render_board_to_svg(BOARD)
