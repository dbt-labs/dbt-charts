"""Editorial-10's in-place meaning changes, seen at compile.

Numeric, bracket, and named-alias spellings stay valid across the refresh, so schema
recognition cannot tell a board authored against the previous colors from one authored
against the current family: the unchanged spellings must still compile to concrete colors,
the numeric and bracket spellings of one slot agreeing.
"""

from __future__ import annotations

import json
import re

from ._compile_board import compile_board

_BOARD = """
extends: clarity
title: Palette migration witness
style:
  background: editorial-10.3
  border:
    color: category[3]
  font:
    color: category.sage
text: unchanged spellings remain accepted
"""


def test_unchanged_editorial_tokens_compile_to_refreshed_meanings() -> None:
    result = compile_board(_BOARD)

    assert not result.errors
    assert result.board is not None
    style = json.loads(result.board.style_json())
    background, border, font = (
        style["background"],
        style["border"]["color"],
        style["font"]["color"],
    )
    assert re.fullmatch(r"#[0-9a-f]{6}", background)
    assert re.fullmatch(r"#[0-9a-f]{6}", font)
    assert background == border
    assert font != background
