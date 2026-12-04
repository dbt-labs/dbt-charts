"""``axis_y.labels.position`` is a value-axis-only field that survives the axis cascade."""

from __future__ import annotations

import re

import pytest

from ._svg_render import render_board_to_svg


def test_a_paper_base_moved_left_by_a_right_layer_ends_on_a_shared_edge() -> None:
    svg = render_board_to_svg(
        """
theme: paper
queries:
  monthly:
    type: values
    columns: [month, revenue, share]
    values:
      - ['2025-01-01', 24000, 12]
      - ['2025-02-01', 31000, 18]
      - ['2025-03-01', 27000, 15]
charts:
  c:
    query: monthly
    type: bar
    x: month
    y: revenue
    layers:
      - type: line
        y: share
        axis_y:
          position: right
rows:
  - c
"""
    )
    # The value labels of the axis that moved left: the y-axis group's numeric texts, whatever their x (the axis group translates them).
    left = [
        (float(x), anchor)
        for axis in re.findall(
            r'data-dct-role="y-axis".*?(?=<g class="mark-group role-axis"|$)', svg, re.S
        )[:1]
        for x, anchor in re.findall(
            r'<text x="(-?[\d.]+)" y="[\d.]+" text-anchor="(\w+)"[^>]*>\s*[\d,]+\s*<',
            axis,
        )
        if float(x) < 100
    ]
    assert len(left) > 1
    assert {anchor for _, anchor in left} == {"end"}
    assert len({x for x, _ in left}) == 1


def test_a_paper_left_axis_keeps_its_house_ruler_and_endpoint_digits() -> None:
    svg = render_board_to_svg(
        """
theme: paper
queries:
  weekly:
    type: values
    columns: [week, series, revenue]
    values:
      - ['2025-01-06', Core, 141000]
      - ['2025-01-13', Core, 152000]
      - ['2025-01-20', Core, 155500]
      - ['2025-01-06', Partner, 160000]
      - ['2025-01-13', Partner, 171000]
      - ['2025-01-20', Partner, 177500]
charts:
  c:
    query: weekly
    type: line
    x: week
    y: revenue
    color: series
    style:
      key:
        direct:
          position: end
      axis_y:
        labels:
          format: currency
rows:
  - c
"""
    )
    texts = [
        re.sub(r"<[^>]*>", "", text).strip()
        for text in re.findall(r"<text[^>]*>.*?</text>", svg, re.S)
    ]
    assert "$180K" in texts
    assert not [text for text in texts if re.fullmatch(r"\$1[4-7]0k", text)]
    assert "$156k Core" in texts


def _scatter_against(y: str, position: str) -> str:
    svg = render_board_to_svg(
        f"""
theme: paper
queries:
  q:
    type: values
    columns: [hours, team, when]
    values:
      - [3, Alpha, '2024-01-01']
      - [5, Beta, '2024-02-01']
      - [8, Gamma, '2024-03-01']
charts:
  c:
    query: q
    type: scatter
    x: hours
    y: {y}
    style:
      axis_y:
        grid:
          visible: true
        labels:
          position: {position}
rows:
  - c
"""
    )
    return re.sub(r'data-rendered-at="[^"]*"', "", svg)


@pytest.mark.parametrize("y", ["team", "when"])
def test_a_nominal_or_date_scatter_y_ignores_above(y: str) -> None:
    assert _scatter_against(y, "above_gridline") == _scatter_against(
        y, "beside_gridline"
    )
