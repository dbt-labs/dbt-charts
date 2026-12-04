"""Two layout keys on one board, tab or nested board are an authoring error, not a crash."""

from __future__ import annotations

import pytest

from ._compile_board import compile_board

_CHARTS = "charts:\n  a: {type: kpi, query: {columns: [v], values: [[1]]}, value: v}\n"
_TAB = "tabs:\n  T:\n    {}\n"
_BOARDS = {
    "root": ("rows: [a]\ncols: [a]\n", "", "`rows`, `cols`"),
    "tab-rows-cols": (
        _TAB.format("rows: [a]\n    cols: [a]"),
        "tabs.T",
        "`rows`, `cols`",
    ),
    "tab-rows-grid": (
        _TAB.format("rows: [a]\n    grid: {columns: 2, items: [{item: a}]}"),
        "tabs.T",
        "`rows`, `grid`",
    ),
    "tab-cols-grid": (
        _TAB.format("cols: [a]\n    grid: {columns: 2, items: [{item: a}]}"),
        "tabs.T",
        "`cols`, `grid`",
    ),
    "nested": ("rows:\n  - rows: [a]\n    cols: [a]\n", "rows.0", "`rows`, `cols`"),
}


@pytest.mark.parametrize("name", list(_BOARDS))
def test_two_layout_keys_are_a_validation_error_at_their_own_position(
    name: str,
) -> None:
    layout, path, keys = _BOARDS[name]

    result = compile_board(_CHARTS + layout)

    (diagnostic,) = result.errors
    assert diagnostic.code == "ERR-VALIDATION-FIELD"
    assert f"Only one of {keys} may be set" in diagnostic.message
    assert (diagnostic.path or "") == path
