"""Terminal rendering module.

Stage: RENDER
Purpose: Draw the engine's board document as terminal output.

This module draws with:
- Plotext for charts
- Rich for tables and text formatting
- Custom layout rendering for terminal constraints

The board is read from the engine's `text` document alone: its titles are filled, each board
says how it arranges its items, and each chart carries the rows it reads.

Entry Point:
    - board_terminal(document, number_locale, width, height) -> str
"""

from __future__ import annotations

import json
import shutil
from functools import partial
from typing import Any

from dbt_charts.core.render.terminal_charts import render_chart_terminal
from dbt_charts.core.render.terminal_layouts import render_layout

Json = dict[str, Any]  # type-state: explicit_any — a parsed JSON document, read by key


def board_terminal(
    document: str,
    number_locale: str,
    width: int | None = None,
    height: int | None = None,
) -> str:
    """The engine's text document as terminal output.

    Args:
        document: The engine's `text` document.
        number_locale: The board's number locale wire JSON, which table cells print in.
        width: Terminal width in characters (the terminal's own if None)
        height: Terminal height in characters (the terminal's own if None)

    Returns:
        Terminal-formatted board string
    """
    size = shutil.get_terminal_size()
    board_width = (width or size.columns) - 4  # Account for padding
    board_height = (height or size.lines) - 4

    board = json.loads(document)
    title_lines: list[str] = []
    if board["title"]:
        title_lines = [
            "=" * board_width,
            f" {board['title']}",
            "=" * board_width,
            "",
        ]
    layout = render_layout(
        board,
        board_width,
        board_height - len(title_lines),
        partial(_item_terminal, number_locale),
    )
    return "\n".join(title_lines + [layout])


def _item_terminal(number_locale: str, item: Json, width: int, height: int) -> str:
    """One layout item, a chart or a nested board, as terminal text."""
    if item["type"] == "board":
        return _nested_board_terminal(number_locale, item["board"], width, height)
    if "error" in item:
        return f"[Error rendering {item['id']}: {item['error']['message'][:200]}]"
    try:
        return render_chart_terminal(item, number_locale, width, height)
    except ValueError as e:
        # The terminal is a preview surface: an inline error line beside the rest of the board
        # beats a crash that takes the whole board with it.
        return f"[Error rendering {item['id']}: {str(e)[:200]}]"


def _nested_board_terminal(
    number_locale: str, board: Json, width: int, height: int
) -> str:
    """A nested board: its title, then its items as it arranges them."""
    title_lines: list[str] = []
    if board["title"]:
        title_lines = [f"─ {board['title']} ─", ""]
    layout = render_layout(
        board, width, height - len(title_lines), partial(_item_terminal, number_locale)
    )
    return "\n".join(title_lines + [layout])
