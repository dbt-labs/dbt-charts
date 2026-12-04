"""The ruler's composition decision is baked at resolve, not render.

``build_resolved_axis`` folds three resolve-time facts into one
``ResolvedAxisStyle.ruler`` field: does the baked tick ladder compact
(``shared_scale_for_ladder``, ``dbt_charts.core.text.numeral_scale``), is the
axis's format SI-shaped (a plain format is a deliberate opt-out), and is
``label.expr`` unauthored (the documented full opt-out). ``None`` means
"paint exactly as the resolved format/labelExpr already specify — no
magnitude producer runs, in paint, in the gutter measurement, or in the
mirror ghost". It also enforces the tabular guarantee: a column-forming axis
that will actually ship the suffix-field reservation must resolve to a
tabular-guaranteed label font, else the engine refuses at resolve rather
than shipping a misaligned column. The reservation itself is composed from
measured Unicode space characters to match the suffix's advance
(``font_measure.compose_suffix_reservation``) — the tabular guarantee holds
the column together because every digit shares one advance, not because the
padding is figure-spaces. See "ruler" in
``ai_notes/charts/jul26-02-numeral-system-design.md``.
"""

from __future__ import annotations

import pytest


@pytest.mark.parametrize("headroom", [None, 0])
@pytest.mark.parametrize("top", [15e6, 3e6])
def test_negative_heavy_bar_axis_paints_its_unit(top: float, headroom: float | None):
    import re

    from .._svg_render import render_board_to_svg

    scale = (
        ""
        if headroom is None
        else f"""
      axis_y:
        scale:
          headroom: {headroom}"""
    )
    svg = render_board_to_svg(
        f"""
title: t
queries:
  q:
    columns: [k, v]
    values:
      - [a, -38000000]
      - [b, {top}]
charts:
  c:
    query: q
    type: bar
    x: k
    y: v
    style:{scale}
      number_format:
        spec: ".3~s"
        prefix: "US "
        repeat: anchor
rows:
  - c
"""
    )
    labels = re.findall(r"<text[^>]*>([^<]*)</text>", svg)
    assert any(label.startswith("US ") for label in labels), labels


@pytest.mark.parametrize("chart_type", ["bar", "line"])
@pytest.mark.parametrize(
    ("low", "high", "spec", "prefix", "expected"),
    [
        # 15M tops out below the 20M rung: no positive rung is drawn, so the
        # unit sits on the lowest drawn tick (a line's zoomed floor is the
        # data minimum, so its -40M rung is not drawn) rather than vanishing
        # on the 0.
        (
            -38_000_000,
            15_000_000,
            ".3~s",
            "US ",
            {"bar": "US \u221240", "line": "US \u221220"},
        ),
        (-38_000_000, 20_000_000, ".3~s", "US ", {"bar": "US 20", "line": "US 20"}),
        (-380, 150, ",.0f", "EUR ", {"bar": "EUR \u2212400", "line": "EUR \u2212200"}),
        (-380, 200, ",.0f", "EUR ", {"bar": "EUR 200", "line": "EUR 200"}),
    ],
)
def test_headroom_zero_unit_sits_on_a_drawn_tick(
    chart_type: str,
    low: float,
    high: float,
    spec: str,
    prefix: str,
    expected: dict[str, str],
):
    """The top edge is pinned at the data max, so the unit anchors on the largest
    drawn positive tick, else the lowest drawn tick."""
    import re

    from .._svg_render import render_board_to_svg

    svg = render_board_to_svg(
        f"""
title: t
queries:
  q:
    columns: [k, v]
    values:
      - [a, {low}]
      - [b, {high}]
charts:
  c:
    query: q
    type: {chart_type}
    x: k
    y: v
    style:
      axis_y:
        scale:
          headroom: 0
      number_format:
        spec: "{spec}"
        prefix: "{prefix}"
        repeat: anchor
rows:
  - c
"""
    )
    labels = [
        t for t in re.findall(r"<text[^>]*>([^<]*)</text>", svg) if t.startswith(prefix)
    ]
    assert len(labels) == 1 and labels[0].startswith(expected[chart_type]), labels
