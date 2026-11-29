"""A grid's auto-placed items take the first free cells, as its sizing does.

An item with both ``row`` and ``col`` sits there; one with only ``col`` takes
that column at the first free row from the cursor's, one with only ``row`` that
row at the first free column; every other drawn item, in order, takes the first
position from the cursor where all the cells its spans cover are free, wrapping
where its span would pass the last column. A hidden item takes no cell.
"""

from __future__ import annotations

from dbt_charts.core.compile import compile
from dbt_charts.core.compile.models.board.normalized import LayoutItem
from dbt_charts.core.compile.sizing import grid_cells

from ..._board_utils import apply_static_layout
from ..._svg_render import authored_boxes, render_board_to_svg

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


def _item(spec: str, ids: str) -> list[LayoutItem]:
    charts = "\n".join(
        f"  {name}:\n    type: bar\n    query: d\n    x: cat\n    y: val"
        for name in ids
    )
    result = compile(_BOARD.format(charts=charts, items=spec))
    assert result.success, result.errors
    assert result.board is not None
    board = apply_static_layout(result.board)
    return board.layout.items


def _cells(spec: str, ids: str) -> dict[str, tuple[int, int]]:
    """Each chart's (row, col) as the sizing pass drew it."""
    items = _item(spec, ids)
    xs = sorted({item.x for item in items})
    ys = sorted({item.y for item in items})
    return {
        item.chart.id: (ys.index(item.y), xs.index(item.x))
        for item in items
        if item.chart is not None
    }


def test_an_auto_item_skips_the_cells_a_row_span_covers() -> None:
    spec = "  - item: a\n    col_span: 2\n    row_span: 2\n  - item: b\n  - item: c\n"
    assert _cells(spec, "abc") == {"a": (0, 0), "b": (0, 1), "c": (1, 1)}
    items = _item(spec, "abc")
    assert grid_cells(items, 3) == [(0, 0), (0, 2), (1, 2)]


def test_an_auto_item_skips_a_pinned_item() -> None:
    spec = "  - item: x\n    row: 0\n    col: 0\n  - item: y\n"
    assert grid_cells(_item(spec, "xy"), 3) == [(0, 0), (0, 1)]


def test_an_item_with_only_a_col_takes_that_column_at_the_first_free_row() -> None:
    spec = "  - item: x\n    row: 0\n    col: 0\n  - item: y\n    col: 0\n  - item: z\n"
    assert grid_cells(_item(spec, "xyz"), 3) == [(0, 0), (1, 0), (0, 1)]
    assert _cells(spec, "xyz") == {"x": (0, 0), "y": (1, 0), "z": (0, 1)}


def test_an_item_with_only_a_row_takes_that_row_at_the_first_free_column() -> None:
    spec = (
        "  - item: x\n    row: 1\n    col: 0\n"
        "  - item: y\n    row: 1\n    col_span: 2\n"
        "  - item: z\n"
    )
    assert grid_cells(_item(spec, "xyz"), 3) == [(1, 0), (1, 1), (0, 0)]
    assert _cells(spec, "xyz") == {"x": (1, 0), "y": (1, 1), "z": (0, 0)}


def test_normalize_keeps_only_authored_positions() -> None:
    spec = "  - item: x\n    row: 1\n    col: 2\n  - item: y\n"
    items = _item(spec, "xy")
    assert [(i.row, i.col) for i in items] == [(1, 2), (None, None)]


def test_a_hidden_item_takes_no_cell() -> None:
    hidden = "      type: bar\n      query: d\n      x: cat\n      y: val\n      visible: false\n"
    spec = f"  - item: a\n  - item:\n{hidden}  - item: c\n"
    items = _item(spec, "ac")
    drawn = [item for item in items if item.visible is not False]
    assert len(items) == 3 and len(drawn) == 2
    assert grid_cells(drawn, 3) == [(0, 0), (0, 1)]
    assert [(i.x, i.y) for i in drawn] == [(drawn[0].x, 0.0), (drawn[1].x, 0.0)]
    assert drawn[1].x > drawn[0].x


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


def test_a_span_wider_than_the_grid_is_placed_at_the_first_column() -> None:
    spec = "  - item: a\n    col_span: 5\n  - item: b\n"
    assert grid_cells(_item(spec, "ab"), 3) == [(0, 0), (1, 0)]
