"""Tests for tooltip box style cascade resolution and Python→JS injection.

TDD anchors:
- All built-in production themes resolve tooltip box fields.
- The board root publishes a parseable data-dbt-tooltip-style JSON blob.
"""

from __future__ import annotations

import json
import re

# ---------------------------------------------------------------------------
# Published on the board root: data-dbt-tooltip-style is the JSON the runtime reads
# ---------------------------------------------------------------------------


def test_board_still_authoring_max_rows_migrates_and_group_limit_reaches_the_blob():
    """A board authoring the retired `style.charts.tooltip.max_rows` renders; the
    key is dropped and `group_limit` reaches the published blob."""
    import html

    from ._svg_render import render_board_to_svg

    svg = render_board_to_svg(
        """
title: Cutoffs
style:
  charts:
    tooltip:
      max_rows: 3
      group_limit: 30
queries:
  q:
    type: values
    rows:
      - {month: Jan, region: North, revenue: 100}
      - {month: Jan, region: South, revenue: 40}
charts:
  a: {query: q, type: bar, x: month, y: revenue, color: region}
rows: [a]
"""
    )
    match = re.search(r'data-dbt-tooltip-style="([^"]*)"', svg)
    assert match
    blob = json.loads(html.unescape(match.group(1)))
    assert blob["groupLimit"] == 30
    assert "maxRows" not in blob
