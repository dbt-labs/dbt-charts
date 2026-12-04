"""The default slice label writes the tooltip format into a Jinja template.

Anything it cannot write safely is a chart-scoped error, not a template syntax
error blamed on a template the author never wrote.
"""

from __future__ import annotations

import pytest

from ._svg_render import render_board_svg_result

_BOARD = """\
style:
  formats:
    x:
      spec: ",.0f"
      {affix}: "{{"
  charts:
    tooltip:
      format: x
queries:
  q: {{type: values, rows: [{{cat: A, v: 1}}, {{cat: B, v: 2}}]}}
charts:
  p: {{query: q, type: pie, theta: v, color: cat}}
rows: [p]
"""


@pytest.mark.parametrize("affix", ["prefix", "suffix"])
def test_a_brace_in_a_slice_format_affix_is_a_chart_error(affix: str) -> None:
    rendered = render_board_svg_result(_BOARD.format(affix=affix))

    assert any(
        "Pie chart 'p'" in str(error) and "contains '{'" in str(error)
        for error in rendered.chart_errors
    ), rendered.chart_errors
