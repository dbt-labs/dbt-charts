"""End-to-end board SVG: frame margin, nested-board borders."""

from __future__ import annotations

import re

from ._svg_render import cumulative_ink_x, render_board_to_svg


def _margin_board(width: int, margin: int) -> str:
    return f"""
title: Margin Test
width: {width}
style:
  frame:
    margin: {margin}
    card_padding: 5
text: Hello
"""


def test_board_margin_is_the_outer_page_padding() -> None:
    """style.frame.margin is the sole source of the board's outer padding.

    Every host renders it, so what an author writes is what Cloud, dct serve, and exports show.
    Content then starts at margin + card_padding.
    """
    svg = render_board_to_svg(_margin_board(120, 10))

    assert cumulative_ink_x(svg, "text", until="style") == 15.0


def test_board_margin_grows_the_outer_height() -> None:
    """The total height carries both page margins on top of the content.

    Differential: both cases hold content width fixed at 100 (width - 2 * margin) so the text
    wraps identically and the only moving term is the padding. The width is the board width.
    """

    def viewbox(width: int, margin: int) -> tuple[float, float]:
        box = re.search(
            r'viewBox="0 0 ([\d.]+) ([\d.]+)"',
            render_board_to_svg(_margin_board(width, margin)),
        )
        assert box is not None
        return float(box.group(1)), float(box.group(2))

    narrow_w, narrow_h = viewbox(120, 10)
    wide_w, wide_h = viewbox(160, 30)

    assert wide_h - narrow_h == 40.0, "each extra margin px adds 2px of height"
    assert (narrow_w, wide_w) == (120.0, 160.0)


def test_nested_board_border_dash_array_emits_svg_dasharray() -> None:
    """A nested board's own style.border.dash_array reaches its stroked border rect."""
    svg = render_board_to_svg(
        """
title: Root
queries:
  q:
    type: values
    rows: [{cat: A, val: 10}]
charts:
  bar1:
    type: bar
    x: cat
    y: val
    query: q
rows:
  - style:
      border:
        width: 2
        color: "#333333"
        radius: 0
        dash_array: [4, 4]
        line_cap: round
    rows:
      - bar1
"""
    )

    assert 'stroke-dasharray="4,4"' in svg
    assert 'stroke-linecap="round"' in svg
