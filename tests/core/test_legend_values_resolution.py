"""End-to-end coverage for ``style.legend.values``: engine display order is
pinned by ``apply_legend_entry_order``, the ONE
writer of ``encoding.color.legend.values``; an authored list is resolved
against the real domain and wins outright instead of being clobbered.

Families: stacked bar, wide bar, multi-series line, ``color:`` area, and a
field-colored overlay. An unresolvable entry never silently disappears,
but it never fails the render either: it is always dropped, and the
engine's ``WARN-LEGEND-VALUES-UNRESOLVED`` is what surfaces it to the
author.
"""

from __future__ import annotations

from ._svg_render import (
    legend_label_order,
    render_board_to_svg,
)


class TestOtherFamiliesResolveToo:
    """Wide/overlay/bar-color aren't the only families with a legend --
    scatter, heatmap and grouped (stack: none) bar must resolve an
    authored `legend.values` too, not write it through `legend_to_vl`
    verbatim (a grouped-bar author entry matching no real series must not
    paint a phantom swatch)."""

    def test_geoshape_nominal_choropleth_resolves(self):
        # "SOUTH"/"WEST" (uppercase, against the data order) fold to the real domain entries
        # "south"/"west" in the authored order.
        board = """
queries:
  q:
    type: values
    rows:
      - {state_code: "6", tier: west}
      - {state_code: "48", tier: south}
charts:
  c:
    query: q
    type: map
    geo:
      source: us-states
    lookup: state_code
    value: tier
    style:
      key:
        legend:
          values:
            - SOUTH
            - WEST
rows:
  - c
"""
        assert legend_label_order(render_board_to_svg(board)) == ["south", "west"]


class TestEmptyPaletteDoesNotSkipResolution:
    """Resolution must run at the five sites covered here (bar
    histogram/stacked-vertical/stacked-horizontal, line, area) even when
    `style.color.categorical.palette: []` is authored (legal YAML --
    CategoricalColorStyle has no non-empty validator) -- an empty
    palette governs only the color scale's RANGE, never the legend's own
    entry set. Authors lowercase spellings against an UPPERCASE real
    domain so a raw, unresolved pass-through (apply_color_legend copies
    `legend.values` verbatim) is distinguishable from the real,
    fold-resolved series spelling."""

    _EMPTY_PALETTE = {"color": {"categorical": {"palette": []}}}
