"""PNG export paints every numeric ``font-weight`` from the variable fonts' wght axis.

Ink strictly increases with weight, so a weight that collapses onto a neighbor (450
onto 400, bold onto regular) fails here.
"""

from __future__ import annotations

import io

import pytest

from dbt_charts.core.render.converters.png import to_png

FONT_STACKS = {
    "Source Serif 4": "'Source Serif 4', Georgia, 'Times New Roman', serif",
    "Inter Variable": "'Inter Variable', Inter, system-ui, sans-serif",
}
WEIGHTS = [300, 400, 450, 500, 600, 700]


def _ink(svg: str) -> int:
    image = pytest.importorskip("PIL.Image").open(io.BytesIO(to_png(svg, scale=2.0)))
    return sum(1 for pixel in image.convert("L").getdata() if pixel < 200)


def _text_svg(family: str, body: str) -> str:
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" width="240" height="160">'
        f"<style>.t {{ font-family: {FONT_STACKS[family].replace(chr(39), '&#x27;')}; }}</style>"
        '<rect width="240" height="160" fill="white"/>'
        f'<text class="t" x="5" y="96" font-size="80" fill="black">{body}</text></svg>'
    )


@pytest.mark.parametrize("family", FONT_STACKS)
def test_ink_strictly_increases_with_font_weight_attribute(family: str) -> None:
    inks = [
        _ink(_text_svg(family, f'<tspan font-weight="{w}">40</tspan>')) for w in WEIGHTS
    ]
    assert inks == sorted(set(inks)), (
        f"{family} ink by weight {dict(zip(WEIGHTS, inks, strict=True))}"
    )


@pytest.mark.parametrize("family", FONT_STACKS)
def test_ink_strictly_increases_with_inline_style_weight(family: str) -> None:
    """The markdown renderer paints bold as ``<tspan style="font-weight: W">`` inside a text whose
    family comes from a ``<style>`` class rule."""
    inks = [
        _ink(_text_svg(family, f'<tspan style="font-weight: {w}">40</tspan>'))
        for w in WEIGHTS
    ]
    assert inks == sorted(set(inks)), (
        f"{family} ink by weight {dict(zip(WEIGHTS, inks, strict=True))}"
    )


@pytest.mark.parametrize("family", FONT_STACKS)
def test_bold_keyword_matches_weight_700(family: str) -> None:
    bold = _ink(_text_svg(family, '<tspan font-weight="bold">40</tspan>'))
    assert bold == _ink(_text_svg(family, '<tspan font-weight="700">40</tspan>'))
