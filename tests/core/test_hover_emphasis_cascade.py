"""The hover-emphasis switch and strength reach the runtime from the theme."""

from __future__ import annotations

import re

import pytest

from dbt_charts.core.compile.config import (
    get_theme_style,
    list_built_in_themes,
    reset_config,
)
from dbt_charts.core.compile.resolve.style.board import resolve_style
from dbt_charts.core.render.chart_interactivity import (
    _build_hover_emphasis_dict,
    hover_runtime_attributes,
    hover_runtime_source,
)

_PRODUCTION_THEMES = [
    name for name in list_built_in_themes() if not name.startswith("diagnostics-")
]


@pytest.fixture(autouse=True)
def _reset() -> None:
    reset_config()


def test_theme_provides_the_switch_board_wide() -> None:
    """Every theme answers the question; the answer itself is the theme's business."""
    resolved = resolve_style(get_theme_style("stark"))
    assert isinstance(resolved.chart_defaults.hover_emphasis.visible, bool)


@pytest.mark.parametrize("theme", _PRODUCTION_THEMES)
def test_theme_resolves_two_distinct_comment_tints(theme: str) -> None:
    """Both highlight tints are palette tokens every theme resolves to a color;
    which colors is the theme's business."""
    from dbt_charts.core.colors import is_sanitizable_color

    comments = resolve_style(get_theme_style(theme)).comments
    assert is_sanitizable_color(comments.highlight)
    assert is_sanitizable_color(comments.highlight_new)
    assert comments.highlight != comments.highlight_new


def test_every_theme_recedes_to_the_same_contrast_target() -> None:
    targets = {
        get_theme_style(theme).charts.hover_emphasis.recede_contrast
        for theme in _PRODUCTION_THEMES
    }
    assert len(targets) == 1


def test_runtime_dict_carries_the_switch_and_the_strength() -> None:
    resolved = resolve_style(get_theme_style("stark"))
    blob = _build_hover_emphasis_dict(resolved)

    assert blob == {
        "visible": resolved.chart_defaults.hover_emphasis.visible,
        "recedeContrast": resolved.chart_defaults.hover_emphasis.recede_contrast,
        "dropLineColor": resolved.chart_defaults.hover_emphasis.drop_line_color,
        "dropLineWidth": resolved.chart_defaults.hover_emphasis.drop_line_width,
        "textInk": resolved.font.color,
        "dropLineDash": resolved.chart_defaults.hover_emphasis.drop_line_dash,
    }


@pytest.mark.parametrize("theme", _PRODUCTION_THEMES)
def test_runtime_dict_carries_each_themes_own_drop_line_color_and_width(
    theme: str,
) -> None:
    """Each theme's own resolved drop-line paint reaches the runtime dict.

    Structural, not value-pinned (dbt-charts/AGENTS.md: don't pin theme
    literals) -- this guards the plumbing, not the designer's color/width
    picks. It compares the builder's output against the same ``resolved``
    object the builder was given, so it does not by itself prove the
    argument is what gets read rather than some other fixed source --
    ``test_an_authored_drop_line_override_reaches_the_rendered_runtime``
    below is the one that proves that, with a value no theme owns.
    """
    resolved = resolve_style(get_theme_style(theme))
    blob = _build_hover_emphasis_dict(resolved)

    assert (
        blob["dropLineColor"] == resolved.chart_defaults.hover_emphasis.drop_line_color
    )
    assert (
        blob["dropLineWidth"] == resolved.chart_defaults.hover_emphasis.drop_line_width
    )
    assert blob["dropLineDash"] == resolved.chart_defaults.hover_emphasis.drop_line_dash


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
    match proves ``_build_hover_emphasis_dict`` read the ``resolved_style``
    it was actually given rather than some other fixed source -- which the
    theme-parametrized tests above cannot rule out, since they compare the
    builder's output to the same object they handed it.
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


def test_the_runtime_reads_hover_emphasis_off_the_board_root() -> None:
    """No theme value is templated into the script: the board root publishes
    it and the one static runtime reads it at mount."""
    attrs = hover_runtime_attributes(resolve_style(get_theme_style("stark")))
    source = hover_runtime_source()

    assert "data-dbt-hover-emphasis=" in attrs
    assert "__DCT_HOVER_EMPHASIS__" not in source
    assert "dbtHoverEmphasis" in source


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
