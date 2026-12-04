"""Table header text is measured in the font it is painted in.

The header paints in its own family. Column demands, word floors and the
one-line wrap check measuring it in the cell font would size columns for text
that is not the text drawn. Inter cells and a Source Serif 4 header give two
fonts whose widths differ (Source Serif 4 is the wider).
"""

from __future__ import annotations

import re

from dbt_charts.core.config import reset_config
from dbt_charts.core.font_measure import get_font_measurer

_CELL_FONT = get_font_measurer("Inter Variable")
_HEADER_FONT = get_font_measurer("Source Serif 4")
_HEADER = "quarterly"
_SIZE = 11.0

_BOARD = """\
width: {width}
style:
  charts:
    table:
      column_layout:
        overflow: fit
queries:
  rev:
    type: values
    rows:
      - {{quarterly: Al, fulfillment: Eng, department: Sales}}
      - {{quarterly: Bo, fulfillment: Ops, department: Ops}}
charts:
  tbl:
    query: rev
    type: table
{chart_style}rows:
  - tbl
"""
_SERIF_HEADER = (
    "    style:\n      header:\n        font:\n          family: Source Serif 4\n"
)
_QUARTERLY_HEADER = re.compile(r'font-weight="600"[^>]*>(<tspan[^>]*>)?Quarterl')


def setup_function() -> None:
    reset_config()


def teardown_function() -> None:
    reset_config()


def test_the_fonts_differ() -> None:
    """The tests below mean nothing if the two fonts measure the same."""
    assert _HEADER_FONT.measure(_HEADER, _SIZE) > _CELL_FONT.measure(_HEADER, _SIZE)
