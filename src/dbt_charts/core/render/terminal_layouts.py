"""Terminal layouts: how a board's items are arranged in characters.

Stage: RENDER
Purpose: Lay out the engine's board document (`rows`, `cols`, `grid`, `tabs`) as terminal text.

A layout never draws an item: it asks `render_item` for the text of each one and arranges the
text. An item the board's `visible:` hides renders as nothing.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

from dbt_charts.core.render.layout_text import LayoutText
from dbt_charts.core.render.terminal_text import (
    pad_visible,
    truncate_visible,
    visible_len,
)

Json = dict[str, Any]  # type-state: explicit_any — a parsed JSON document, read by key
RenderItem = Callable[[Json, int, int], str]

#: Lines between stacked items, characters between side-by-side ones.
GAP = 1

#: A columns layout narrower than this per column stacks its items instead.
MIN_COLUMN_WIDTH = 50


def render_layout(board: Json, width: int, height: int, render_item: RenderItem) -> str:
    """The text of `board`'s items arranged as its `layout` says."""
    layout: LayoutText = board["layout"]
    hidden = set(layout["hidden"]) if "hidden" in layout else set()
    items = [{**item, "hidden": at in hidden} for at, item in enumerate(board["items"])]
    kind = layout["kind"]
    if kind == "cols":
        return _cols(items, width, height, render_item)
    if kind == "grid":
        if "columns" not in layout:
            raise ValueError("the text document's grid layout names no `columns`")
        return _grid(items, width, height, layout["columns"], render_item)
    if kind == "tabs":
        return _tabs(items, width, height, render_item)
    return _rows(items, width, height, render_item)


def _item(item: Json, width: int, height: int, render_item: RenderItem) -> str:
    return "" if item["hidden"] else render_item(item, width, height)


def _stacks(items: list[Json], column_width: int) -> bool:
    if column_width < MIN_COLUMN_WIDTH:
        return True
    return any(
        item["type"] == "chart"
        and "error" not in item
        and item["text"]["chart_type"] == "table"
        for item in items
    )


def _rows(items: list[Json], width: int, height: int, render_item: RenderItem) -> str:
    rendered: list[str] = []
    for item in items:
        if output := _item(item, width, height, render_item):
            rendered.append(output)
            rendered.append("")
    return "\n".join(rendered)


def _side_by_side(outputs: list[str], column_width: int) -> str:
    """Join item texts line by line, each padded or cut to `column_width`."""
    texts = [output.split("\n") for output in outputs]
    lines: list[str] = []
    for at in range(max(len(text) for text in texts)):
        parts = []
        for text in texts:
            if at >= len(text):
                parts.append(" " * column_width)
                continue
            line = text[at]
            if visible_len(line) > column_width:
                line = truncate_visible(line, column_width)
            parts.append(pad_visible(line, column_width))
        lines.append((" " * GAP).join(parts))
    return "\n".join(lines)


def _cols(items: list[Json], width: int, height: int, render_item: RenderItem) -> str:
    if not items:
        return ""
    column_width = (width - GAP * (len(items) - 1)) // len(items)
    if _stacks(items, column_width):
        return _rows(items, width, height, render_item)
    return _side_by_side(
        [_item(item, column_width, height, render_item) for item in items],
        column_width,
    )


def _grid(
    items: list[Json],
    width: int,
    height: int,
    columns: int,
    render_item: RenderItem,
) -> str:
    if not items:
        return ""
    cell_width = (width - GAP * (columns - 1)) // columns
    rendered: list[str] = []
    for start in range(0, len(items), columns):
        row = items[start : start + columns]
        rendered.append(
            _side_by_side(
                [_item(item, cell_width, height, render_item) for item in row],
                cell_width,
            )
        )
        rendered.append("")
    return "\n".join(rendered)


def _tabs(items: list[Json], width: int, height: int, render_item: RenderItem) -> str:
    """Every tab in turn under its header: a terminal has no interactive tabs."""
    lines: list[str] = []
    for item in items:
        if item["hidden"]:
            continue
        title = item["tab"]
        lines.append(f"┌─ {title} {'─' * (width - len(title) - 5)}┐")
        for line in render_item(item, width - 4, height).split("\n"):
            lines.append(f"│ {line.ljust(width - 4)} │")
        lines.append(f"└{'─' * (width - 2)}┘")
        lines.append("")
    return "\n".join(lines)
