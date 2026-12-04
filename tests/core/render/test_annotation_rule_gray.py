"""Sweep of the rule gray: the light themes against the mark colors a rule can cross.

Each case renders a real board through the engine and reads the rule's stroke
and its label out of the SVG. Light themes draw rung 8 of the dbt-grays ladder,
a rung louder than the axis baseline.
"""

from __future__ import annotations

import re

import pytest

from .._palette_library import palette_stops, scaffold_step
from .._svg_render import render_board_to_svg

RUNG_8 = scaffold_step("dbt-grays", 8)

SLOTS = palette_stops("vivid-10")[:10]
# The rule at 120 crosses the 150 bar; at 400 it floats above both.
CROSSES, CLEAR = 120, 400


def _board(theme: str, fill: str, rule_y: int) -> str:
    return f"""
theme: {theme}
queries:
  q1:
    type: values
    rows:
      - {{month: Jan, revenue: 100}}
      - {{month: Feb, revenue: 150}}
charts:
  c1:
    query: q1
    type: bar
    x: month
    y: revenue
    style:
      color:
        categorical:
          single_series_palette: ['{fill}']
    annotations:
      - type: rule
        y: {rule_y}
        text: Goal
rows:
  - c1
"""


def _rule_ink(theme: str, fill: str, rule_y: int) -> tuple[str, str]:
    """The rule's stroke and its label's fill."""
    svg = render_board_to_svg(_board(theme, fill, rule_y))
    stroke = re.search(r'class="annotations-marks".*?<line[^>]*stroke="(#\w+)"', svg)
    label = re.search(r'aria-label="Goal".*?fill="(#\w+)"', svg)
    assert stroke and label
    return stroke.group(1).upper(), label.group(1).upper()


@pytest.mark.parametrize("theme", ["clarity", "vivid"])
@pytest.mark.parametrize("rule_y", [CROSSES, CLEAR])
def test_a_light_theme_draws_every_rule_in_rung_eight(theme: str, rule_y: int) -> None:
    for fill in SLOTS:
        assert _rule_ink(theme, fill, rule_y) == (RUNG_8, RUNG_8), fill


@pytest.mark.parametrize("theme", ["paper", "stark"])
def test_paper_and_stark_keep_their_own_rule_ink(theme: str) -> None:
    inks = {_rule_ink(theme, fill, CROSSES) for fill in SLOTS}

    assert len(inks) == 1, inks
    [(stroke, label)] = inks
    assert stroke == label
    assert stroke != RUNG_8


@pytest.mark.parametrize("rule_y", [CROSSES, CLEAR])
def test_neon_picks_a_gray_off_the_end_rungs_that_follows_the_mark(
    rule_y: int,
) -> None:
    eligible = {scaffold_step("dbt-grays", n).upper() for n in range(3, 11)}
    picks = set()
    for fill in SLOTS:
        stroke, label = _rule_ink("neon", fill, rule_y)
        assert label == stroke, fill
        assert stroke in eligible, f"{fill}: {stroke} is an end rung"
        picks.add(stroke)
    assert len(picks) > 1 or rule_y == CLEAR, picks
