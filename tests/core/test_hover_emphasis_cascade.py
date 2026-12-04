"""The hover-emphasis switch and strength reach the runtime from the theme."""

from __future__ import annotations

import re

import pytest

from dbt_charts.core.config import reset_config


@pytest.fixture(autouse=True)
def _reset() -> None:
    reset_config()


def test_an_authored_switch_reaches_the_rendered_runtime() -> None:
    """Turning it off in a board has to arrive in the script the board ships.

    Asserted on the rendered SVG rather than on the resolver, because every
    stage between the two is a place the value could be stranded, and none of
    them would look wrong: nothing in the rendered SVG depends on the switch,
    so a board whose switch never arrived renders identically to one whose
    switch did.
    """
    from ._svg_render import render_board_to_svg

    on = render_board_to_svg(_BOARD)
    off = render_board_to_svg(_BOARD + _SWITCH_OFF)

    assert _published_hover_emphasis(on)["visible"] is True
    assert _published_hover_emphasis(off)["visible"] is False


_DROP_LINE_OVERRIDE = """
style:
  charts:
    hover_emphasis:
      drop_line_color: "#4b0082"
      drop_line_width: 12.75
"""


def test_an_authored_drop_line_override_reaches_the_rendered_runtime() -> None:
    """A board-level drop-line override reaches the runtime dict verbatim.

    The sentinel color/width below are values no built-in theme owns, so a
    match proves the board's own style was read rather than some fixed source.
    """
    from ._svg_render import render_board_to_svg

    svg = render_board_to_svg(_BOARD + _DROP_LINE_OVERRIDE)

    emphasis = _published_hover_emphasis(svg)
    assert emphasis["dropLineColor"] == "#4b0082"
    assert emphasis["dropLineWidth"] == 12.75


def _published_hover_emphasis(svg: str) -> dict:
    """The hover-emphasis dict as the board root publishes it for the runtime."""
    import html
    import json

    match = re.search(r'data-dbt-hover-emphasis="([^"]*)"', svg)
    assert match, "board root does not publish data-dbt-hover-emphasis"
    return json.loads(html.unescape(match.group(1)))


_BOARD = """
title: T
queries:
  q:
    type: values
    rows:
      - {cat: A, val: 10}
      - {cat: B, val: 4}
charts:
  c:
    query: q
    type: bar
    x: cat
    y: val
rows:
  - c
"""
_SWITCH_OFF = "style:\n  charts:\n    hover_emphasis:\n      visible: false\n"


def _chart_markup(yaml: str) -> str:
    """Rendered SVG without the root's published hover facts.

    Carrying the switch is those facts' whole job; the picture beneath them is
    what must not change. The render helper pins the clock, so the only other
    difference between two renders is the per-process id counters.
    """
    from .._svg_normalize import normalize_same_run_svg
    from ._svg_render import render_board_to_svg

    svg = re.sub(r"<script.*?</script>", "", render_board_to_svg(yaml), flags=re.S)
    svg = re.sub(r' data-dbt-hover-emphasis="[^"]*"', "", svg)
    return normalize_same_run_svg(svg)


def test_the_switch_changes_no_rendered_markup() -> None:
    """Turning hover emphasis off must not re-render the board differently.

    Hover emphasis lives entirely in the runtime; render emits nothing for it.
    If this fails, someone has made static SVG depend on an interaction setting
    static SVG cannot express, and the same board now renders two different
    files.
    """
    assert _chart_markup(_BOARD) == _chart_markup(_BOARD + _SWITCH_OFF)
