"""A table cell under an ``email`` / ``url`` format links its value."""

from __future__ import annotations

import re

from ..._svg_render import render_board_to_svg
from ..._text_format_board import ROWS, chart_error_codes, link_hrefs, text_format_board


def test_email_and_url_columns_link_their_values() -> None:
    found = link_hrefs(render_board_to_svg(text_format_board(ROWS)))
    assert "mailto:ann%2Bx%40example.com" in found
    assert "https://a.example/p?q=1" in found
    assert len(found) == 2


def test_authored_column_link_wins() -> None:
    chart = (
        "    type: table\n    style:\n      columns:\n        email:\n"
        "          link: '/people/{{ name }}'\n"
    )
    found = link_hrefs(render_board_to_svg(text_format_board(ROWS, chart)))
    assert "/people/Ann" in found
    assert not any(h.startswith("mailto:") for h in found)


def test_filter_link_wins() -> None:
    board = text_format_board(ROWS).replace(
        "queries:", "variables:\n  email:\n    input: text\nqueries:", 1
    )
    found = link_hrefs(render_board_to_svg(board))
    assert "?email=ann%2Bx%40example.com" in found
    assert not any(h.startswith("mailto:") for h in found)


def test_email_column_stays_in_the_text_lane() -> None:
    svg = render_board_to_svg(text_format_board(ROWS))
    text = re.search(r"<text[^>]*>[^<]*ann\+x@example\.com", svg)
    assert text is not None
    assert "tabular" not in text.group(0)
    assert 'text-anchor="end"' not in text.group(0)


def test_scheme_less_url_raises() -> None:
    rows = "      - {site: www.example.com}\n"
    assert chart_error_codes(text_format_board(rows, formats="      site: url\n")) == [
        "ERR-URL-VALUE-NOT-ABSOLUTE"
    ]


def test_number_under_email_is_a_kind_error() -> None:
    rows = "      - {email: 42}\n"
    assert chart_error_codes(
        text_format_board(rows, formats="      email: email\n")
    ) == ["ERR-TABLE-FORMAT-KIND-MISMATCH"]
