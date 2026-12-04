"""A board with no authored width never hugs narrower than the chrome it carries.

The table hug may shrink a board far below 800, so each element that needs a
minimum (title on one line, footer row) lifts the floor only when it is present;
an authored ``width:`` still wins.
"""

from __future__ import annotations

import re

from .._svg_render import render_board_to_svg

_QUERY = """
queries:
  q:
    type: values
    rows:
      - {a: x, b: 1}
      - {a: y, b: 2}
"""
_TABLE = "charts:\n  t:\n    query: q\n    type: table\nrows:\n  - t\n"
_TITLE = "title: A rather long board title that outgrows its tiny table\n"
_QUIET = "style:\n  footer:\n    visible: false\n  timestamp:\n    visible: false\n"


def _width(board: str) -> float:
    svg = render_board_to_svg(board)
    match = re.search(r'<svg[^>]* width="([\d.]+)"', svg)
    assert match, svg[:200]
    return float(match.group(1))


def test_a_title_lifts_the_floor_over_a_tiny_table() -> None:
    bare = _width(_QUIET + _QUERY + _TABLE)
    titled = _width(_TITLE + _QUIET + _QUERY + _TABLE)

    assert titled > bare


def test_an_authored_width_beats_the_title_floor() -> None:
    assert _width("width: 200\n" + _TITLE + _QUIET + _QUERY + _TABLE) == 200


def test_focusing_a_chart_drops_the_board_title_width_floor() -> None:
    bare = _width(_QUIET + _QUERY + _TABLE)
    focused = _width("chart_focus: t\n" + _TITLE + _QUIET + _QUERY + _TABLE)

    assert focused == bare


def test_a_visible_footer_and_timestamp_lift_the_floor_over_a_tiny_table() -> None:
    quiet = _width(_QUIET + _QUERY + _TABLE)
    chrome = _width(_QUERY + _TABLE)

    assert chrome > quiet
