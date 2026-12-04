"""`style.key.direct.overlay_x`: a line or area names each series at an x of its own."""

from __future__ import annotations

import json
import re
from datetime import date
from typing import Any

from .._svg_render import render_board_svg_result

MONTHS = [date(2024, m, 1) for m in range(1, 7)]

ROWS: list[dict[str, Any]] = [
    {"month": m, "region": region, "revenue": float(i + 1) * scale}
    for i, m in enumerate(MONTHS)
    for region, scale in (("EMEA", 1.0), ("APAC", 2.0))
    if not (region == "APAC" and i == 5)
]


def test_the_engine_sets_a_name_at_its_authored_x() -> None:
    def name_x(at: str) -> float:
        board = f"""
queries:
  q:
    type: values
    rows: {json.dumps(ROWS, default=str)}
charts:
  c:
    type: line
    query: q
    x: month
    y: revenue
    color: region
    style:
      marks:
        point:
          size: 0
      key:
        type: direct
        direct:
          position: overlay
          overlay_x:
            EMEA: {at}
rows:
  - c
"""
        svg = render_board_svg_result(board).output
        # A name along its line is a tspan per glyph; its first glyph's x reads like a
        # straight name's.
        tag = next(
            t
            for t in re.findall(r"<text[^>]*data-dbt-series.*?</text>", svg, re.S)
            if re.sub(r"<[^>]+>", "", t) == "EMEA"
        )
        return float(re.search(r' x="([\d.]+)', tag).group(1))

    assert name_x("2024-05-01") - name_x("2024-02-01") > 100
