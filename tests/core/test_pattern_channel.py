"""The `pattern:` channel and `style.pattern` block: rendered series text ink."""

from __future__ import annotations

import re

import pytest

from ._svg_render import render_board_svg_result


def _series_text_fills(chart: str) -> set[str]:
    rows = "".join(
        f"      - {{x: m{m}, s: S{s}, v: {10 + s + m}}}\n"
        for m in range(1 if "pie" in chart else 3)
        for s in range(1, 7)
    )
    board = (
        f"title: T\nqueries:\n  q:\n    type: values\n    rows:\n{rows}"
        f"charts:\n  c:\n    query: q\n{chart}\nrows:\n  - c\n"
    )
    result = render_board_svg_result(board)
    assert not result.chart_errors
    return set(
        re.findall(
            r'<text[^>]*?\bfill="(#[0-9a-fA-F]{6})"[^>]*data-dct-role="text"',
            result.output,
        )
    )


@pytest.mark.parametrize(
    "chart",
    [
        "    type: pie\n    theta: v\n    pattern: s\n    width: 400",
        "    type: bar\n    x: x\n    y: v\n    pattern: s\n    style:\n"
        "      stack: zero\n",
        "    type: area\n    x: x\n    y: v\n    pattern: s",
    ],
)
def test_single_color_pattern_series_text_takes_one_color(chart: str) -> None:
    assert len(_series_text_fills(chart)) == 1
