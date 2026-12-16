"""A table cell under an ``email`` / ``url`` format links its value."""

from __future__ import annotations

import re

from ..._svg_render import render_board_to_svg
from ..._text_format_board import ROWS, text_format_board


def test_email_column_stays_in_the_text_lane() -> None:
    svg = render_board_to_svg(text_format_board(ROWS))
    text = re.search(r"<text[^>]*>[^<]*ann\+x@example\.com", svg)
    assert text is not None
    assert "tabular" not in text.group(0)
    assert 'text-anchor="end"' not in text.group(0)
