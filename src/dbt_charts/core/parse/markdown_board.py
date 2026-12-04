"""A markdown board as the engine reads it: its board mapping, the frontmatter's other keys
and where each chart fence sits."""

from __future__ import annotations

from typing import Any, NamedTuple

import yaml

from dbt_charts import _engine


class ChartFence(NamedTuple):
    """A chart fence: its lines in the file (0-based, inclusive) and its index in the board's
    ``rows:``."""

    first_line: int
    last_line: int
    row: int


class MarkdownRead(NamedTuple):
    board: dict[str, Any]  # type-state: explicit_any — authored board YAML
    #: Every frontmatter key but ``board:``, never read as board configuration.
    metadata: dict[str, Any]  # type-state: explicit_any — free-form document metadata
    fences: list[ChartFence]


def read_markdown_board(text: str) -> MarkdownRead:
    """Raises ``ValueError`` for a frontmatter or fence the engine cannot read."""
    board, metadata, fences = _engine.read_markdown_board(text)
    return MarkdownRead(board, metadata, [ChartFence(*fence) for fence in fences])


def markdown_board_yaml(text: str) -> str:
    """The YAML text a markdown board compiles from: its board mapping, dumped."""
    return yaml.dump(
        read_markdown_board(text).board,
        default_flow_style=False,
        allow_unicode=True,
        sort_keys=False,
    )
