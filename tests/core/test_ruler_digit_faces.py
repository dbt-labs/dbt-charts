"""Value rulers paint in the face their orientation calls for.

Tabular figures exist so a column of values scans; a vertical value ruler's ticks
stack into a column, a horizontal one's do not (numeral system design, "Axis
orientation"). Category labels never take the numeral face.
"""

from __future__ import annotations

import re

from ._svg_render import render_board_to_svg


def _tick_label_faces(
    orientation: str,
    chart_style: str = "",
    *,
    x: str = "name",
    board_style: str = "",
) -> dict[str, tuple[str, bool]]:
    """Each label's text mapped to its family and whether it paints `tnum`."""
    yaml = f"""
title: T
{board_style}
queries:
  q1:
    type: values
    rows:
      - {{name: Alpha, num: 10, revenue: 1000}}
      - {{name: Beta, num: 20, revenue: 1500}}
charts:
  c1:
    query: q1
    type: bar
    x: {x}
    y: revenue
    style:
      orientation: {orientation}
{chart_style}
rows:
  - c1
"""
    svg = render_board_to_svg(yaml)
    tags = re.findall(r'<text ([^>]*font-family="[^"]*"[^>]*)>([^<]*)</text>', svg)
    faces = {}
    for attrs, text in tags:
        family = re.search(r'font-family="([^"]*)"', attrs)
        assert family is not None
        faces[text] = (family.group(1), "&apos;tnum&apos;" in attrs)
    return faces


def test_horizontal_bar_value_ruler_is_proportional() -> None:
    labels = _tick_label_faces("horizontal")
    assert labels["500"] == labels["Alpha"]
    assert not labels["500"][1]


def test_vertical_bar_value_ruler_stays_tabular() -> None:
    labels = _tick_label_faces("vertical")
    assert labels["500"][1]


def test_horizontal_bar_numeric_category_stays_tabular() -> None:
    """Numeric categories stack in a column down the side."""
    labels = _tick_label_faces("horizontal", x="num")
    assert labels["10"][1]
    assert not labels["1,000"][1]


def test_horizontal_bar_authored_ruler_font_beats_the_orientation_rule() -> None:
    labels = _tick_label_faces(
        "horizontal",
        "      axis_y:\n        labels:\n          font:\n            family: Inter Variable\n            features: [tnum]\n",
    )
    assert labels["500"][1]


def test_board_level_quantitative_font_beats_the_orientation_rule() -> None:
    labels = _tick_label_faces(
        "horizontal",
        board_style="style:\n  charts:\n    axis_quantitative:\n      labels:\n        font:\n          family: Georgia\n",
    )
    assert "Georgia" in labels["500"][0]
