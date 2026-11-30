"""How the engine's `text` document says a board arranges its items (a board's `layout`): the reader of
`libs/chart-svg/tests/fixtures/wire/board_layout.schema.json`, which `tests/test_wire_contracts.py` holds equal."""

from __future__ import annotations

from typing import Literal, TypedDict


class _LayoutKind(TypedDict):
    kind: Literal["rows", "cols", "grid", "tabs"]


class LayoutText(_LayoutKind, total=False):
    columns: int
    hidden: list[int]
