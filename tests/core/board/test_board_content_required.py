"""A board that declares only a title still renders."""

from __future__ import annotations

from .._svg_render import render_board_to_svg


def test_title_only_board_renders() -> None:
    assert "Hello" in render_board_to_svg("title: Hello\n")
