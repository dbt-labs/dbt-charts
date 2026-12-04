"""0.9.0 -> 0.10.0: style `null` is a value only on fields where None means none.

Elsewhere it is rejected, so a board that wrote it is recognized as 0.9.0 and migrated: it means
what the board means without the key.
"""

from __future__ import annotations

import re

import pytest

from .._svg_render import render_board_to_svg
from ._compile_board import compile_board

_BOARD = (
    "queries:\n  q:\n    type: values\n    rows:\n      - {{x: a, y: 1}}\n      - {{x: b, y: 2}}\n"
    "charts:\n  c:\n    query: q\n    type: pie\n    theta: y\n    color: x\n{chart_style}"
    "rows: [c]\n"
)
# (null as written, what the board means now)
NULLS = {
    "pie.inner_radius": (
        "charts:\n  pie:\n    inner_radius: null\n",
        "charts:\n  pie: {}\n",
    ),
    "bar.aspect_ratio": (
        "charts:\n  bar:\n    aspect_ratio: null\n",
        "charts:\n  bar: {}\n",
    ),
    "legend.title.visible": (
        "charts:\n  legend:\n    title:\n      visible: null\n",
        "charts:\n  legend:\n    title:\n      visible: auto\n",
    ),
}


def _indented(style: str, spaces: int) -> str:
    return "".join(" " * spaces + line + "\n" for line in style.splitlines())


def _svg(source: str) -> str:
    return re.sub(r"clip\d+-", "clip-", render_board_to_svg(source))


@pytest.mark.parametrize("field", NULLS)
def test_null_rewrites_to_current_effect_on_the_board(field: str) -> None:
    written, meant = NULLS[field]
    board = _BOARD.format(chart_style="")

    before = f"style:\n{_indented(written, 2)}{board}"
    after = f"style:\n{_indented(meant, 2)}{board}"

    assert _svg(before) == _svg(after)


def test_null_rewrites_to_current_effect_on_a_chart() -> None:
    before = _BOARD.format(chart_style="    style:\n      inner_radius: null\n")
    after = _BOARD.format(chart_style="    style: {}\n")

    assert _svg(before) == _svg(after)


_LINE = (
    "queries:\n  q:\n    columns: [x, y]\n    values:\n      - [a, 1]\n      - [b, 2]\n"
    "charts:\n  c:\n    query: q\n    type: line\n    x: x\n    y: y\n"
    "    style:\n{chart_style}"
    "rows: [c]\n{board_style}"
)


def test_a_null_that_means_none_survives_beside_one_that_is_dropped() -> None:
    board = _LINE.format(
        board_style=(
            "style:\n  charts:\n    line:\n      marks:\n        line:\n"
            "          stroke:\n            dasharray: 4 2\n"
        ),
        chart_style=(
            "      aspect_ratio: null\n      marks:\n        line:\n"
            "          stroke:\n            dasharray: null\n"
        ),
    )
    dashed = board.replace("aspect_ratio: null", "aspect_ratio: 1").replace(
        "dasharray: null", "dasharray: 4 2"
    )

    assert "stroke-dasharray" in render_board_to_svg(dashed)
    assert "stroke-dasharray" not in render_board_to_svg(board)


def test_a_rejected_null_under_a_shorter_rule_is_dropped() -> None:
    board = (
        "title: T\nstyle:\n  charts:\n    tooltip:\n      border:\n"
        "        width: null\n"
    )

    assert compile_board(board).success


_SERIES = """queries:
  q:
    type: values
    rows:
      - {{x: a, y: 1, g: p}}
      - {{x: a, y: 2, g: q}}
      - {{x: b, y: 2, g: p}}
      - {{x: b, y: 3, g: q}}
charts:
  c:
    query: q
    type: bar
    x: x
    y: y
    color: g
rows: [c]
style:
  charts:
    legend:
      title:
        visible: {visible}
"""


def test_legend_title_null_means_auto() -> None:
    def svg(visible: str) -> str:
        return _svg(_SERIES.format(visible=visible))

    assert svg("null") == svg("auto")
    assert svg("auto") != svg("true")


ITEM_POSITIONS = {
    "rows": "rows:\n  - style:\n      charts:\n        pie:\n          inner_radius: null\n    text: x\n",
    "cols": "cols:\n  - style:\n      charts:\n        pie:\n          inner_radius: null\n    text: x\n",
    "grid": "grid:\n  columns: 1\n  items:\n    - item:\n        style:\n          charts:\n            pie:\n              inner_radius: null\n        text: x\n",
    "two levels deep": "rows:\n  - rows:\n      - style:\n          charts:\n            pie:\n              inner_radius: null\n        text: x\n",
    "three levels deep": "rows:\n  - cols:\n      - rows:\n          - style:\n              charts:\n                pie:\n                  inner_radius: null\n            text: x\n",
    "chart in a nested board": "queries:\n  q:\n    type: values\n    rows:\n      - {x: a, y: 1}\ncharts:\n  c:\n    query: q\n    type: pie\n    theta: y\n    color: x\n    style:\n      inner_radius: null\nrows:\n  - rows:\n      - c\n",
    "inline chart in a nested board": "queries:\n  q:\n    type: values\n    rows:\n      - {x: a, y: 1}\nrows:\n  - rows:\n      - query: q\n        type: pie\n        theta: y\n        color: x\n        style:\n          inner_radius: null\n",
}


@pytest.mark.parametrize("position", ITEM_POSITIONS)
def test_null_in_an_inline_layout_item_style_is_dropped(position: str) -> None:
    result = compile_board(ITEM_POSITIONS[position])

    assert result.errors == []
