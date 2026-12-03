"""A nested board's variable band is compact: shorter controls.

The root board's band keeps the theme's input height."""

from __future__ import annotations

from dbt_charts.core.compile import compile as compile_board

_BOARD = """
title: T
variables:
  root_pick: {input: select, options: {static: [x, y]}, default: x}
queries:
  q: {type: values, rows: [{k: a, v: 1}]}
charts:
  c1: {query: q, type: bar, x: k, y: v}
rows:
  - title: Nested
    text: Subtitle.
    style:
      variables:
        position: top
    variables:
      nested_pick: {input: select, options: {static: [x, y]}, default: x}
      nested_buttons: {input: radio, options: {static: [p, q]}}
    rows: [c1]
"""


def _boards():
    result = compile_board(_BOARD)
    assert result.success, result.errors
    root = result.board
    return root, root.layout.items[0].board


def test_a_nested_band_uses_the_compact_height_and_the_root_keeps_its_own() -> None:
    root, nested = _boards()
    compact = nested.resolved_style.variables.compact_height

    nested_vars = nested.resolved_style.variables
    assert nested_vars.input.height == compact
    assert nested_vars.container_height == compact
    root_vars = root.resolved_style.variables
    assert root_vars.input.height != compact
    assert root_vars.container_height != compact


def test_a_nested_board_that_authors_its_own_height_keeps_it() -> None:
    authored = _BOARD.replace(
        "        position: top\n",
        "        position: top\n        input:\n          height: 40\n",
    )
    result = compile_board(authored)
    assert result.success, result.errors
    nested = result.board.layout.items[0].board

    nested_vars = nested.resolved_style.variables
    assert nested_vars.input.height == 40
    assert nested_vars.container_height == nested_vars.compact_height
