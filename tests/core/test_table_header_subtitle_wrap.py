"""Regression tests: table headers and subtitles must wrap, not truncate.

Three independent defects compounded on the same table — a long subtitle over
eight columns, one text and seven narrow numerics with long labels:

* The table subtitle was emitted as one unbounded ``<text>`` — no width limit,
  no wrap, no reserved height — so long subtitles ran off the card edge.
* Column headers fell through to the board ``title.overflow`` (``truncate``)
  instead of the theme's ``charts.table.header.overflow`` (``wrap-two``), so
  multi-word labels rendered as ``Recent…`` in a narrow column.
* Column allocation spent surplus width in proportion to *cell* content, so the
  one text column swelled well past what it needed while every numeric column
  landed below the width of its own header label.
"""

from __future__ import annotations

import re
from typing import Any

from dbt_charts.core.font_measure import get_font_measurer

from ._engine_render import render_chart_svg

# Eight narrow numeric columns squeeze every header below its single-line
# width, which is exactly the shape that exposed the truncate default.
_NARROW_ROW = {
    "metric": "MQL to Stage 0 within 7 days",
    "recent_eligible": 644,
    "recent_converted": 61,
    "recent_rate": 0.095,
    "prior_eligible": 2671,
    "prior_converted": 144,
    "prior_rate": 0.054,
    "change": 0.041,
}
_LABELS = {
    "metric": "Conversion measure",
    "recent_eligible": "Recent mature MQLs",
    "recent_converted": "Converted in 7d",
    "recent_rate": "Jun 29–Jul 26",
    "prior_eligible": "Prior mature MQLs",
    "prior_converted": "Converted in 7d",
    "prior_rate": "Jun 1–Jun 28",
    "change": "Change",
}
_LONG_SUBTITLE = (
    "61 of 644 mature MQLs converted (9.5%) versus 144 of 2,671 (5.4%): "
    "+4.1 points, approximate 95% interval +1.7 to +6.5 points, measured "
    "across the trailing 28-day window ending Jul 26 against the prior period"
)
_TITLE = "Seven-Day MQL Conversion"
_WIDTH = 836
# Below the table's natural width (~836px): headers wrap only when the table is
# short on room — a table with room for every column keeps headers on one line.
_SHORT_WIDTH = 700


def _render(*, subtitle: str | None = None, width: float = _WIDTH) -> str:
    chart: dict[str, Any] = {  # type-state: explicit_any — authored chart YAML
        "type": "table",
        "title": _TITLE,
        "style": {
            # Header wrapping is what a slot imposes under `fit`.
            "column_layout": {"overflow": "fit"},
            "columns": {col: {"label": label} for col, label in _LABELS.items()},
        },
    }
    if subtitle is not None:
        chart["subtitle"] = subtitle
    # The card fills the board, so `width` is the table's own width.
    flush = {"frame": {"margin": 0, "card_padding": 0}}
    return render_chart_svg(chart, [_NARROW_ROW], width=width, style=flush)


def _text_elements(svg: str) -> list[str]:
    return re.findall(r"<text\b[^>]*>.*?</text>", svg, re.DOTALL)


def _header_elements(svg: str) -> list[str]:
    """Every <text> element in the header band, selected structurally.

    The renderer emits title, then subtitle, then the header row, then the data
    rows, so the header band is everything between the last title-block element
    and the first cell of row one. Selecting by position rather than by a themed
    font weight keeps the assertions live if the theme is retuned — and catches
    a header abbreviated past its first word (``Con…``), which a label-substring
    filter would miss entirely.
    """
    elements = _text_elements(svg)
    first_cell = next(i for i, el in enumerate(elements) if _NARROW_ROW["metric"] in el)
    title_block = [
        i
        for i, el in enumerate(elements[:first_cell])
        if _TITLE in el or "mature MQLs converted" in el
    ]
    headers = elements[max(title_block) + 1 : first_cell]
    assert headers, f"No header elements found between title and first row: {svg}"
    assert len(headers) == len(_LABELS), (
        f"Expected {len(_LABELS)} header elements, found {len(headers)}. "
        "The header band selector is out of step with the renderer."
    )
    return headers


def _header_lines(element: str) -> list[str]:
    tspans = re.findall(r"<tspan\b[^>]*>([^<]*)</tspan>", element)
    return tspans or [re.sub(r"<[^>]+>", "", element)]


class TestHeaderWrap:
    def test_headers_are_never_abbreviated(self):
        """No header label is cut short with an ellipsis at this width.

        The theme ships ``charts.table.header.wrap: 2``; the renderer
        must honor it rather than inheriting the board title's ``truncate``.
        """
        svg = _render(width=_SHORT_WIDTH)
        truncated = [el for el in _header_elements(svg) if "…" in el]
        assert not truncated, (
            f"Header labels truncated instead of wrapping: {truncated}"
        )

    def test_wrapped_header_emits_one_tspan_per_line(self):
        """A header too wide for its column splits across stacked tspans."""
        svg = _render(width=_SHORT_WIDTH)
        multiline = [
            el for el in _header_elements(svg) if len(re.findall(r"<tspan\b", el)) >= 2
        ]
        assert multiline, (
            "Expected at least one header wrapped across 2+ tspans; "
            f"headers={_header_elements(svg)}"
        )

    def test_headers_never_break_mid_word(self):
        """Column widths honor the min-word floor, so no line ends mid-token.

        Without the floor a narrow numeric column renders ``Conver`` / ``ted in…``
        — a break no overflow mode can undo, unlike a word-boundary wrap.
        """
        vocabulary = {
            word.lower() for label in _LABELS.values() for word in label.split()
        }
        for element in _header_elements(svg := _render(width=_SHORT_WIDTH)):
            for line in _header_lines(element):
                for token in line.rstrip("…").split():
                    assert token.lower() in vocabulary, (
                        f"Header line broke mid-word: {token!r} in {line!r}\n{svg}"
                    )

    def test_wrapped_headers_keep_every_word(self):
        """Wrapping must not drop content the way truncation does."""
        svg = _render(width=_SHORT_WIDTH)
        # Headers are title-cased by the theme, so compare case-insensitively.
        rendered = " ".join(_header_elements(svg)).lower()
        for word in ("recent", "mature", "mqls", "prior", "converted"):
            assert word in rendered, f"Header word {word!r} missing from {rendered!r}"


class TestSubtitleWrap:
    def test_long_subtitle_wraps_across_lines(self):
        svg = _render(subtitle=_LONG_SUBTITLE)
        subtitle_els = [
            el for el in _text_elements(svg) if "mature MQLs converted" in el
        ]
        assert len(subtitle_els) == 1, (
            f"Expected one subtitle <text>, got {subtitle_els}"
        )
        lines = re.findall(r"<tspan\b[^>]*>([^<]*)</tspan>", subtitle_els[0])
        assert len(lines) >= 2, f"Subtitle did not wrap: {subtitle_els[0]!r}"

    def test_every_subtitle_line_fits_the_card(self):
        """No line may measure wider than the board."""
        svg = _render(subtitle=_LONG_SUBTITLE)
        subtitle_el = next(
            el for el in _text_elements(svg) if "mature MQLs converted" in el
        )
        font_size = float(re.search(r'font-size="([\d.]+)"', subtitle_el).group(1))
        family = re.search(r'font-family="([^"]+)"', subtitle_el).group(1)
        measurer = get_font_measurer(family)
        lines = re.findall(r"<tspan\b[^>]*>([^<]*)</tspan>", subtitle_el) or [
            re.sub(r"<[^>]+>", "", subtitle_el)
        ]
        for line in lines:
            assert measurer.measure(line, font_size) <= _WIDTH, (
                f"Subtitle line overflows the {_WIDTH}px board: {line!r}"
            )

    def test_subtitle_lines_cover_the_authored_text(self):
        svg = _render(subtitle=_LONG_SUBTITLE)
        subtitle_el = next(
            el for el in _text_elements(svg) if "mature MQLs converted" in el
        )
        joined = " ".join(re.findall(r"<tspan\b[^>]*>([^<]*)</tspan>", subtitle_el))
        assert "+6.5 points" in joined, f"Subtitle tail dropped: {joined!r}"
