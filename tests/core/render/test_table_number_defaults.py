"""Default numeric formatting for table cells lacking an explicit ``format:``.

A numeric cell with no column format prints as the engine's predefined ``number``
(``.3~s``): big numbers read as SI (``452 M``), fractions as plain digits
(``0.67``), instead of full float or full-precision-string output. A board that
redefines the name replaces the default; an explicit column format always wins.
"""

from __future__ import annotations

import re

from .._engine_render import render_chart_svg


def _cells(value: float) -> list[str]:
    svg = render_chart_svg({"type": "table"}, [{"v": value}])
    return re.findall(r"<tspan[^>]*>([^<]*)</tspan>", svg)


def test_a_large_number_reads_as_si() -> None:
    cells = _cells(452342060.8737367)
    assert "452" in cells
    assert "M" in cells


def test_an_integer_prints_its_digits() -> None:
    assert "849" in _cells(849)
