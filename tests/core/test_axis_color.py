"""One `color` per y axis: it paints that axis's gridlines, tick labels and title.

`auto` takes the axis's series ink, baked at resolve; the engine payload never
carries the keyword. A more specific key (`grid.color`, `labels.font.color`,
`title.font.color`) beats the axis color.
"""

from __future__ import annotations

import re

_BOARD = """
title: T
queries:
  q:
    type: values
    columns: [month, revenue, conversion_pct]
    values:
      - ["2026-01", 42000, 3.1]
      - ["2026-02", 51000, 3.4]
      - ["2026-03", 68000, 4.2]
charts:
  c:
    query: q
    type: line
    x: month
    y: revenue
    style:
      axis_y:
        color: auto
        grid:
          visible: true
    layers:
      - type: line
        y: conversion_pct
        axis_y:
          position: right
          color: auto
          grid:
            visible: true
            dash: [6, 3]
rows:
  - c
"""


def test_an_authored_dash_renders() -> None:
    from ._svg_render import render_board_to_svg

    svg = render_board_to_svg(_BOARD)
    # The fit scales the authored 6,3 dash a hair with the card's width: the 2:1 pattern is what renders.
    dashes = [
        tuple(float(n) for n in found.split(","))
        for found in re.findall(r'stroke-dasharray="([\d.]+,[\d.]+)"', svg)
    ]
    assert any(abs(on / off - 2.0) < 1e-6 and abs(on - 6.0) < 0.2 for on, off in dashes)
