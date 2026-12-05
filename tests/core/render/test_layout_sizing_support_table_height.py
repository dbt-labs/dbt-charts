"""support_table strip height: a strip never inflates a chart past its slot.

Covers a titled top strip leaving `cols:` siblings the same rendered height, and
a bottom strip adding no second x-label band.
"""

from __future__ import annotations

import re

from .._svg_render import render_board_to_svg

# =============================================================================
# A titled position:top support_table strip
# =============================================================================


def test_titled_support_table_cols_card_heights_equal() -> None:
    """Both cols: siblings have equal rendered SVG height with a support_table strip.

    A titled position:top support_table chart must still land on the row
    target, so both siblings produce the same outer height (within 2px).
    """
    _YAML = """
title: Height Equality Test
queries:
  q:
    columns: [month, revenue]
    values:
      - [Jan, 100.0]
      - [Feb, 200.0]
charts:
  dt_chart:
    query: q
    type: bar
    x: month
    y: revenue
    title: Revenue With SupportTable
    style:
      orientation: vertical
    support_table:
      - source: revenue
  plain_chart:
    query: q
    type: bar
    x: month
    y: revenue
    title: Revenue Plain
    style:
      orientation: vertical
cols:
  - dt_chart
  - plain_chart
"""

    svg = render_board_to_svg(_YAML)

    def _chart_svg_height(chart_id: str) -> float:
        """Return the rendered SVG height for a chart section in the board SVG."""
        m = re.search(rf'data-authored-path="charts\.{re.escape(chart_id)}"', svg)
        assert m is not None, f"chart {chart_id!r} not found in board SVG"
        next_chart = re.search(r'data-authored-path="charts\.[^"]+"', svg[m.end() :])
        end = m.end() + next_chart.start() if next_chart else len(svg)
        section = svg[m.start() : end]
        vb = re.search(r'viewBox="0 0 [0-9.]+ ([0-9.]+)"', section)
        assert vb is not None, f"no viewBox found in {chart_id!r} section"
        return float(vb.group(1))

    dt_h = _chart_svg_height("dt_chart")
    plain_h = _chart_svg_height("plain_chart")

    assert abs(dt_h - plain_h) < 2.0, (
        f"cols: row heights differ by {abs(dt_h - plain_h):.1f}px "
        f"(dt_chart={dt_h:.1f}px, plain_chart={plain_h:.1f}px). "
        "After support_table height correction, both siblings must match."
    )


def test_bottom_strip_board_is_no_taller_than_top_strip_board() -> None:
    """A bottom strip sits below the x labels it clears, so it adds no second label band.

    The canvas below the plot is the further reach of the label band or the strip
    (the gap that clears the labels, plus the strip), never their sum.
    """
    template = """
title: Strip position
queries:
  q:
    columns: [month, amount, orders]
    values:
      - ["2026-01-01", 120, 30]
      - ["2026-02-01", 150, 41]
      - ["2026-03-01", 90, 22]
charts:
  q:
    query: q
    type: bar
    x: month
    y: amount
    height: 220
    support_table:
      - source: orders
        label: Orders
    style:
      support_table:
        position: POSITION
rows:
  - q
"""

    def board_height(position: str) -> float:
        svg = render_board_to_svg(template.replace("POSITION", position))
        vb = re.search(r'viewBox="0 0 [0-9.]+ ([0-9.]+)"', svg)
        assert vb is not None
        return float(vb.group(1))

    top, bottom = board_height("top"), board_height("bottom")
    assert bottom <= top + 2.0, f"bottom strip board {bottom}px vs top {top}px"
