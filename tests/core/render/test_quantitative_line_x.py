"""A numeric x on a line is a linear scale: the step picker's ladder over its domain, not one tick per value."""

from __future__ import annotations

import re

from .._svg_render import render_board_to_svg


def test_a_numeric_line_x_ticks_by_step_over_its_domain() -> None:
    svg = render_board_to_svg("""
title: T
queries:
  q:
    type: values
    rows:
      - {step: 0.3, value: 12}
      - {step: 1.7, value: 48}
      - {step: 2.6, value: 90}
      - {step: 4.1, value: 150}
charts:
  c:
    query: q
    type: line
    x: step
    y: value
rows:
  - c
""")
    axis = re.search(r'data-dct-role="x-axis"[^>]*>(.*?)</g>\s*</g>', svg, flags=re.S)
    assert axis is not None
    texts = re.findall(r">([^<>]+)</text>", axis.group(1))
    assert texts[:5] == ["0", "1", "2", "3", "4"], texts
