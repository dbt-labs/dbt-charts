"""A board with no width hugs the table's measured column widths, not a flat 800.

The data-aware sizing pass asks each unpinned table how wide its columns need
to be; a chart-local ``style.preferred_width`` pins instead.
"""

from __future__ import annotations

import re

from .._svg_render import render_board_svg_result


def _queries(n_cols: int, text: str = "alpha-bravo-") -> str:
    row = ", ".join(f"c{i}: {text}{i}" for i in range(n_cols))
    return f"""
queries:
  q:
    type: values
    rows:
      - {{{row}}}
      - {{{row}}}
  series:
    type: values
    rows:
      - {{k: a, v: 1}}
      - {{k: b, v: 2}}
"""


_TABLE = "charts:\n  t:\n    query: q\n    type: table\n"
_ONE_ROW = "rows:\n  - t\n"


def _width(yaml: str) -> float:
    result = render_board_svg_result(yaml)
    assert result.board_error is None, result.board_error
    assert isinstance(result.output, str)
    match = re.search(r'<svg[^>]*\swidth="([\d.]+)"', result.output)
    assert match, result.output[:200]
    return float(match.group(1))


def test_wide_table_widens_board() -> None:
    assert 800 < _width(_queries(10) + _TABLE + _ONE_ROW) <= 1300


def test_narrow_table_narrows_board() -> None:
    assert _width(_queries(2) + _TABLE + _ONE_ROW) < 800


def test_chart_local_preferred_width_pins() -> None:
    pinned = (
        _queries(10) + _TABLE + "    style:\n      preferred_width: 500\n" + _ONE_ROW
    )
    assert _width(pinned) < 600


def test_wide_table_above_kpi_row_sets_hug() -> None:
    yaml = (
        _queries(10)
        + _TABLE
        + "  k1:\n    query: series\n    type: kpi\n    value: v\n"
        + "  k2:\n    query: series\n    type: kpi\n    value: v\n"
        + "rows:\n  - t\n  - cols:\n      - k1\n      - k2\n"
    )
    assert _width(yaml) > 800


def test_unbounded_free_text_reaches_max_width() -> None:
    long_text = "word " * 60
    yaml = (
        f"queries:\n  q:\n    type: values\n    rows:\n"
        f'      - {{a: 1, b: "{long_text}"}}\n' + _TABLE + _ONE_ROW
    )
    assert _width(yaml) >= 1200
