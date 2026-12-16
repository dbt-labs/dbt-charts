"""Callout SVG tests.

Verifies a board of one callout renders valid, non-empty SVG for a range of callout
configurations, and that callouts sharing a board never bleed styles into each other.
"""

from __future__ import annotations

import re
from typing import Any

import yaml

from ..._one_chart_board import chart_svg
from ..._svg_render import render_board_to_svg


def _chart_def(
    message: str, title: str | None = None, style: dict[str, Any] | None = None
) -> dict[str, Any]:
    chart_def: dict[str, Any] = {"type": "callout", "message": message}
    if title is not None:
        chart_def["title"] = title
    if style is not None:
        chart_def["style"] = style
    return chart_def


def _v2_svg(
    message: str, title: str | None = None, style: dict[str, Any] | None = None
) -> str:
    return chart_svg(_chart_def(message, title, style))


def _callouts_svg(*charts: dict[str, Any]) -> str:
    """One board with each callout in its own row."""
    names = [f"c{i}" for i in range(len(charts))]
    return render_board_to_svg(
        yaml.safe_dump(
            {"charts": dict(zip(names, charts, strict=True)), "rows": names},
            sort_keys=False,
        )
    )


def test_v2_callout_message_only_produces_svg() -> None:
    message = "This dashboard is under construction."
    svg = _v2_svg(message)
    assert "<svg" in svg
    assert message in svg


def test_v2_callout_message_and_title_produces_svg() -> None:
    message = "This chart requires review."
    title = "Heads up"
    svg = _v2_svg(message, title)
    assert "<svg" in svg
    assert message in svg
    assert title in svg


def test_v2_callout_with_chart_local_style_override_produces_svg() -> None:
    message = "Some data may be incomplete."
    style = {
        "tone": "warning",
        "padding": {"left": 12, "right": 12, "top": 8, "bottom": 8},
        "border": {"width": 2, "color": "#ff0000", "radius": 4},
    }
    svg = _v2_svg(message, style=style)
    assert "<svg" in svg
    assert message in svg


def test_v2_callout_border_dash_array_emits_svg_dasharray() -> None:
    message = "Dashed callout border."
    style = {
        "border": {
            "width": 2,
            "color": "#ff0000",
            "radius": 4,
            "dash_array": [4, 4],
            "line_cap": "round",
        },
    }
    svg = _v2_svg(message, style=style)
    # The authored 4,4 is stretched a hair so the outline closes on a dash.
    assert re.search(r'stroke-dasharray="([\d.]+),\1"', svg)
    assert 'stroke-linecap="round"' in svg


def test_callout_never_emits_a_bare_md_class_selector() -> None:
    """No callout CSS rule is ever a bare `.md-x` selector -- `<style>` in SVG
    is document-scoped, not limited to the nested `<svg>`/`<g>` it sits
    inside, so a bare rule would repaint any other markdown-rendered text
    sharing the document. The markdown renderer's own class scoping (`scoped_class`
    in `libs/chart-svg/mdsvg/src/renderer.rs`) is what prevents this today; this pins that the callout engine does not do anything
    that would defeat it."""
    svg = _v2_svg("Body copy", "Card title", {"tone": "positive"})
    # `[a-z]+` alone would also match the hex-letter run inside a real
    # `md-<hash>-text` selector (e.g. "abcdef") right up to its own trailing
    # `-text`; requiring the selector to end at `{` excludes that false match.
    assert re.search(r"^\s*\.md-[a-z]+\s*\{", svg, re.MULTILINE) is None


def test_every_class_used_on_an_element_has_a_matching_rule() -> None:
    """Every `class="..."` token an element actually carries resolves to some
    rule somewhere in the same SVG."""
    svg = _v2_svg(
        "Details in the [docs](https://example.com).", "Note", {"tone": "info"}
    )
    used = {
        cls
        for m in re.finditer(r'class="([^"]*)"', svg)
        for cls in m.group(1).split()
        if cls.startswith("md-")
    }
    defined = set(re.findall(r"\.(md-[0-9a-f]+-[a-z]+)\s*\{", svg))
    assert used, "test setup should exercise at least one markdown class"
    assert used <= defined, f"classes used with no matching rule: {used - defined}"
