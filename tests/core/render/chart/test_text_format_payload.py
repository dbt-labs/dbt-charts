"""The engine owns the ``email`` / ``url`` formats: cells render as authored."""

from __future__ import annotations

from ..._svg_render import render_board_to_svg
from ..._text_format_board import ROWS, link_hrefs, text_format_board


def test_table_keeps_the_text_format_and_blank_cells() -> None:
    svg = render_board_to_svg(text_format_board(ROWS))
    assert link_hrefs(svg) == [
        "mailto:ann%2Bx%40example.com",
        "https://a.example/p?q=1",
    ]
    assert "ann+x@example.com" in svg
    assert "—" in svg
