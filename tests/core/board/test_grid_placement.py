"""A grid's auto-placed items take the first free cells.

An item with both ``row`` and ``col`` sits there; one with only ``col`` takes
that column at the first free row from the cursor's, one with only ``row`` that
row at the first free column; every other drawn item, in order, takes the first
position from the cursor where all the cells its spans cover are free, wrapping
where its span would pass the last column. A hidden item takes no cell.
"""

from __future__ import annotations

from .._svg_render import authored_boxes, render_board_to_svg

_BOARD = """
queries:
  d:
    columns: [cat, val]
    values:
    - [A, 10]
charts:
{charts}
grid:
  columns: 3
  items:
{items}
"""


def test_two_auto_items_never_overlap_in_a_rendered_board() -> None:
    spec = (
        "  - item: a\n    col_span: 2\n    row_span: 2\n"
        "  - item: b\n  - item: c\n  - item: d\n    col_span: 3\n"
    )
    charts = "\n".join(
        f"  {n}:\n    type: bar\n    query: d\n    x: cat\n    y: val" for n in "abcd"
    )
    svg = render_board_to_svg(_BOARD.format(charts=charts, items=spec))
    boxes = list(authored_boxes(svg, "dbt-box-outer").values())
    assert len(boxes) >= 4
    for n, (x1, y1, w1, h1) in enumerate(boxes):
        for x2, y2, w2, h2 in boxes[n + 1 :]:
            assert (
                x1 + w1 <= x2 + 1e-6
                or x2 + w2 <= x1 + 1e-6
                or (y1 + h1 <= y2 + 1e-6 or y2 + h2 <= y1 + 1e-6)
            )
