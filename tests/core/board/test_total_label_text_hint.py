"""Tests for the actionable error hint on ``style.total.label``.

Both spellings of "set the donut center caption text" — a bare string, and a
``text:`` key — must name ``total.label:``, at chart-local and board-tier
positions, and must not fire on ``style.total.value`` (a different model:
the value slot carries a real ``format`` field, no text redirect).
"""

from __future__ import annotations

from ._compile_board import compile_board

_QUERY = "\nqueries:\n  q:\n    source: db\n    sql: SELECT 1 AS val, 'A' AS cat\n"


def _board(style_block: str, board_style: str = "") -> str:
    return f"\ntitle: T\n{_QUERY}\n{board_style}charts:\n  c:\n    type: pie\n    query: q\n    theta: val\n    color: cat\n    style:\n{style_block}\nrows:\n  - c\n"


def _hints(yaml_text: str) -> str:
    result = compile_board(yaml_text)
    assert not result.success
    return " ".join(e.hint or "" for e in result.errors)


def test_total_label_text_key_names_the_authored_label_key() -> None:
    """The other spelling: a `text:` key inside the typography block."""
    hint = _hints(_board("      total:\n        label:\n          text: Sessions"))
    assert "authored on the chart" in hint
    assert "total.label" in hint


def test_total_value_typo_does_not_get_the_label_hint() -> None:
    """A typo under `value:` (a different model, with its own `font`/`format`
    keys) must not be redirected to the label's text hint."""
    hint = _hints(_board("      total:\n        value:\n          formats: currency"))
    assert "authored on the chart" not in hint
    assert "Did you mean 'format'?" in hint


def test_typo_under_total_label_explains_the_font_mapping() -> None:
    """`fonts:` is a plain typo for `font:`, not an attempt to set text."""
    hint = _hints(_board("      total:\n        label:\n          fonts: {size: 9}"))
    assert "authored on the chart" not in hint
    assert "`font` is a mapping" in hint
