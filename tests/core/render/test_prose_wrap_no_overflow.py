"""Wide prose must stay inside the board it is drawn into.

Whether a given line overflows depends on where the last word boundary happens to
fall, so a single width proves almost nothing: measure every emitted ``<text>`` with
the font the browser will actually paint, across a sweep of board widths, and assert
none of them runs past the board's right edge.
"""

from __future__ import annotations

import re
import xml.etree.ElementTree as ET
from functools import cache
from pathlib import Path

import pytest
from fontTools.ttLib import TTFont

from dbt_charts._engine import FontMeasurer
from dbt_charts.core.fonts import SOURCE_SERIF_4_FONT_FAMILY, get_face, get_fonts_dir

from .._svg_render import render_board_to_svg

_PROSE = (
    "The quick brown fox jumps over the lazy dog and keeps on running well past the "
    "point where a sentence would ordinarily stop, so it may run to eighty characters "
    "and keep going after that as well, which is the condition under which a wrapped "
    "line lands hard against the right edge. Antidisestablishmentarianism "
    "notwithstanding, internationalization remains a mouthful."
)

# Serif themes are where the defect showed; sans themes guard against a fix that
# trades one family's correctness for another's.
_THEMES = ("clarity", "paper", "stark")
_WIDTHS = tuple(range(360, 1300, 53))

_FONT_FAMILY = re.compile(r"font-family:\s*&#x27;([^&]+)&#x27;")


@cache
def _painted_measurer(font_family: str, scratch: Path) -> FontMeasurer:
    """A measurer over the file the browser will actually paint for this family.

    The engine reads sfnt files, not WOFF2, so the painted file is unpacked into
    ``scratch`` first; the unpacked outlines and advances are the browser's.

    Deliberately resolved from ``web_file`` rather than from the measurement path:
    asking the measurement path to check itself is how this bug went unnoticed for
    four months. Once the two agree, it is the same font either way.
    """
    board = get_face(
        SOURCE_SERIF_4_FONT_FAMILY
        if font_family.startswith("Source Serif")
        else font_family
    )
    painted = board.web_file or board.measure_file
    font = TTFont(get_fonts_dir() / painted)
    font.flavor = None
    unpacked = scratch / f"{Path(painted).stem}.ttf"
    font.save(unpacked)
    return FontMeasurer(str(unpacked))


def _text_lines(svg: str) -> list[tuple[float, str, float]]:
    """``(right-edge origin x, text, font size)`` of every prose ``<text>``.

    Sums every ``translate`` on the way down, so a line is placed where it is painted.
    """
    out: list[tuple[float, str, float]] = []

    def walk(el: ET.Element, tx: float) -> None:
        match = re.match(r"translate\(([-\d.]+)", el.get("transform", ""))
        if match:
            tx += float(match.group(1))
        if (
            el.tag.rsplit("}", 1)[-1] == "text"
            and el.get("x") is not None
            and el.get("font-size") is not None
            and "md-" in el.get("class", "")
        ):
            out.append(
                (
                    tx + float(el.get("x", 0)),
                    "".join(el.itertext()),
                    float(el.get("font-size", 0)),
                )
            )
        for child in el:
            walk(child, tx)

    walk(ET.fromstring(svg), 0.0)
    return out


@pytest.mark.parametrize("theme", _THEMES)
def test_prose_never_paints_past_the_board_edge(
    theme: str, tmp_path_factory: pytest.TempPathFactory
) -> None:
    """No painted line runs past the board's right edge, at any width.

    Regression test for prose whose last word was sliced at the right edge: measurement
    read a narrower cut of Source Serif than the browser painted, so more fitted onto
    each line than would actually fit.
    """
    scratch = tmp_path_factory.mktemp("painted_fonts")
    overflowing: list[str] = []
    lines_checked = 0
    for width in _WIDTHS:
        svg = render_board_to_svg(
            f"theme: {theme}\nwidth: {width}\nstyle:\n  footer:\n    visible: false\n"
            f"  timestamp:\n    visible: false\ntext: {_PROSE!r}\n"
        )
        family = _FONT_FAMILY.search(svg[svg.index(".md-") :])
        assert family, f"no prose font-family in the block at width {width}"
        measurer = _painted_measurer(family.group(1), scratch)
        for x_abs, raw, font_size in _text_lines(svg):
            text = raw.replace("&amp;", "&").replace("&#39;", "'")
            if not text.strip():
                continue
            lines_checked += 1
            right_edge = x_abs + measurer.measure(text, font_size)
            if right_edge > width:
                overflowing.append(
                    f"{width}px board: {text[-45:]!r} reaches {right_edge:.1f}px"
                )

    # Guards against the sweep silently measuring nothing (a regex that stops matching
    # would otherwise turn this into a test that always passes).
    assert lines_checked >= 3 * len(_WIDTHS), (
        f"sweep laid out only {lines_checked} lines across {len(_WIDTHS)} widths"
    )
    assert not overflowing, (
        f"{len(overflowing)} of {lines_checked} lines paint past the board edge. "
        f"First five: " + "; ".join(overflowing[:5])
    )
