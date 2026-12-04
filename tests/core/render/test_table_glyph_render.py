"""Render-level tests for colored glyph tspans in table cells."""

from __future__ import annotations

import re
from typing import Any

from .._engine_render import render_chart_svg


def _table(
    **chart: Any,
) -> dict[str, Any]:  # type-state: explicit_any — authored chart YAML
    return {"type": "table", **chart}


def _glyph_tspan_pattern(glyph: str, color: str) -> re.Pattern[str]:
    return re.compile(
        rf'<tspan[^>]*fill="{re.escape(color)}"[^>]*>{re.escape(glyph)} ?</tspan>'
    )


class TestGlyphRendersInSvg:
    """Glyphs from when-rules render as colored tspans inside table cells."""

    def test_negative_row_emits_red_down_arrow(self) -> None:
        chart = _table(
            title="Growth",
            style={
                "columns": {
                    "company": {},
                    "growth": {
                        "format": ".0%",
                        "conditional": [
                            {
                                "lt": 0,
                                "glyph": "▼",
                                "glyph_color": "#dc2626",
                            },
                            {
                                "gt": 0,
                                "glyph": "▲",
                                "glyph_color": "#16a34a",
                            },
                        ],
                    },
                },
            },
        )
        data = [
            {"company": "Apex", "growth": 0.12},
            {"company": "Beta", "growth": -0.05},
            {"company": "Gamma", "growth": 0.20},
        ]
        svg = render_chart_svg(chart, data, width=600)
        assert _glyph_tspan_pattern("▼", "#dc2626").search(svg), (
            "Expected a red ▼ tspan for the negative growth row"
        )
        assert _glyph_tspan_pattern("▲", "#16a34a").search(svg), (
            "Expected a green ▲ tspan for positive growth rows"
        )

    def test_static_column_glyph_renders_on_every_row(self) -> None:
        chart = _table(
            title="Status",
            style={
                "columns": {
                    "company": {},
                    "growth": {
                        "format": ".0%",
                        "glyph": "●",
                        "glyph_color": "#888888",
                    },
                }
            },
        )
        data = [
            {"company": "Apex", "growth": 0.12},
            {"company": "Beta", "growth": -0.05},
            {"company": "Gamma", "growth": 0.20},
        ]
        svg = render_chart_svg(chart, data, width=600)
        matches = _glyph_tspan_pattern("●", "#888888").findall(svg)
        assert len(matches) >= 3, (
            f"Expected at least 3 ● tspans (one per row), got {len(matches)}"
        )


class TestGlyphOnNonNumericCells:
    """Glyphs on text/null/date cells must render, not silently disappear."""

    def test_static_glyph_on_text_column(self) -> None:
        chart = _table(
            title="Status",
            style={
                "columns": {
                    "status": {
                        "glyph": "●",
                        "glyph_color": "#16a34a",
                    },
                    "company": {},
                }
            },
        )
        data = [
            {"status": "OK", "company": "Apex"},
            {"status": "Stale", "company": "Beta"},
        ]
        svg = render_chart_svg(chart, data, width=600)
        assert _glyph_tspan_pattern("●", "#16a34a").search(svg), (
            "Glyph configured on a text column must still render, not silently drop"
        )

    def test_when_glyph_on_null_value(self) -> None:
        chart = _table(
            title="Missing",
            style={
                "columns": {
                    "company": {},
                    "amount": {
                        "format": "$,.0f",
                        "conditional": [
                            {
                                "is_null": True,
                                "glyph": "—",
                                "glyph_color": "#9ca3af",
                            }
                        ],
                    },
                },
            },
        )
        data = [
            {"company": "Apex", "amount": 100},
            {"company": "Beta", "amount": None},
        ]
        svg = render_chart_svg(chart, data, width=600)
        assert _glyph_tspan_pattern("—", "#9ca3af").search(svg), (
            "is_null + glyph rule must render the glyph for the missing cell"
        )


_CELL_RE = re.compile(
    r'<rect x="(?P<rx>[\d.]+)" y="[\d.]+" width="(?P<rw>[\d.]+)" height="[\d.]+" '
    r'fill="(?P<fill>#[0-9a-fA-F]+)"/>'
    r'(?P<el><text x="(?P<tx>[\d.]+)" .*?</text>)'
)
_FONT_SIZE_RE = re.compile(r'font-size="([\d.]+)"')
_FONT_FAMILY_RE = re.compile(r'font-family="([^"]+)"')
# The lookahead is load-bearing: a wrapped glyph cell's first line nests the
# glyph's own <tspan>, so a plain non-greedy match would stop at that inner
# close and silently drop the rest of the line.
_LINE_TSPAN_RE = re.compile(
    r'<tspan x="[\d.]+" y="[\d.]+">(.*?)</tspan>(?=<tspan x="|$)'
)
_INNER_TAG_RE = re.compile(r"</?tspan[^>]*>")


class _GlyphCell:
    """One rendered cell: its fill rect and the text lines painted over it.

    Handles both cell shapes the renderer emits — a single `<text>` run and
    the wrapped form whose lines are positioned `<tspan>`s — so a test can
    assert containment without caring which one it got.
    """

    def __init__(self, match: re.Match[str]) -> None:
        from dbt_charts.core.font_measure import get_font_measurer

        el = match.group("el")
        self.fill = match.group("fill")
        self.fill_right = float(match.group("rx")) + float(match.group("rw"))
        self.x = float(match.group("tx"))
        font_size = _FONT_SIZE_RE.search(el)
        font_family = _FONT_FAMILY_RE.search(el)
        assert font_size and font_family, f"cell markup lost its font: {el}"
        self.font_size = float(font_size.group(1))
        self.measurer = get_font_measurer(font_family.group(1))
        body = el[el.index(">") + 1 : -len("</text>")]
        raw_lines = _LINE_TSPAN_RE.findall(body) or [body]
        self.lines = [_INNER_TAG_RE.sub("", line) for line in raw_lines]

    @property
    def has_glyph(self) -> bool:
        return bool(self.lines) and self.lines[0][:1] in {"●", "○", "▲", "▼", "⚠", "—"}

    @property
    def text_right(self) -> float:
        return self.x + max(
            self.measurer.measure(line, self.font_size) for line in self.lines
        )


def _glyph_cells(svg: str) -> list[_GlyphCell]:
    cells = [_GlyphCell(m) for m in _CELL_RE.finditer(svg)]
    return [c for c in cells if c.has_glyph]


class TestGlyphWidthIsReserved:
    """A glyph is painted before the value, so the column must be sized for it.

    Without the reservation the column is sized to the bare value and every
    widest cell spills past its own background fill into the next column.
    """

    def test_glyph_cell_text_fits_inside_its_background(self) -> None:
        chart = _table(
            title="Motion health",
            style={
                "columns": {
                    "region": {},
                    "motion": {},
                    "overall": {
                        "conditional": [
                            {
                                "eq": "INSUFFICIENT",
                                "glyph": "○",
                                "glyph_color": "#888888",
                                "background": "#eeeeec",
                            },
                            {
                                "eq": "INVESTIGATE",
                                "glyph": "●",
                                "glyph_color": "#8a6d1f",
                                "background": "#f7f0dd",
                            },
                        ]
                    },
                    "signal": {},
                },
            },
        )
        data = [
            {
                "region": "AMER",
                "motion": "NB Enterprise",
                "overall": "INSUFFICIENT",
                "signal": "Close 104%; generation pending for this motion",
            },
            {
                "region": "EMEA",
                "motion": "Commercial Expansion",
                "overall": "INVESTIGATE",
                "signal": "MQLs -63%, stage 1 dollars -14%; close 84%",
            },
        ]
        svg = render_chart_svg(chart, data, width=700)

        cells = _glyph_cells(svg)
        assert len(cells) == 2, f"Expected 2 glyph cells to check, found {len(cells)}"
        for cell in cells:
            assert len(cell.lines) == 1, (
                f"{cell.lines} wrapped — a status word must stay whole"
            )
            assert cell.text_right <= cell.fill_right, (
                f"{cell.lines[0]!r} ends at {cell.text_right:.1f} but its "
                f"{cell.fill} fill ends at {cell.fill_right:.1f} — the glyph run "
                "was not reserved when the column was measured"
            )

    def test_a_column_too_narrow_for_the_glyph_is_cut_not_spilled(self) -> None:
        """Under `fit`, a column squeezed under its widest word is cut on one line.

        It never wraps mid-word, and it never paints the whole value as one
        untruncated line spilling across its neighbors. The glyph alone is
        wider than a column this narrow, so the guarantee is the cut, not
        containment.
        """
        columns = [f"c{i}" for i in range(22)]
        chart = _table(
            title="Narrow",
            style={
                "max_lines": "all",
                "column_layout": {"overflow": "fit"},
                "columns": {
                    **dict.fromkeys(columns, {}),
                    "c0": {
                        "conditional": [
                            {
                                "eq": "ACT NOW",
                                "glyph": "●",
                                "background": "#f7f0dd",
                            }
                        ]
                    },
                },
            },
        )
        data = [dict.fromkeys(columns, "ACT NOW")]
        svg = render_chart_svg(chart, data, width=300)

        cells = _glyph_cells(svg)
        assert len(cells) == 1, f"Expected one glyph cell, found {len(cells)}"
        cell = cells[0]
        assert len(cell.lines) == 1, f"{cell.lines} wrapped mid-word"
        assert "ACT NOW" not in cell.lines[0], f"{cell.lines[0]!r} was not cut"

    def test_truncation_reserves_the_glyph_run(self) -> None:
        """With wrap off, the ellipsis budget is what the glyph leaves behind."""
        chart = _table(
            title="Status",
            style={
                "max_lines": 1,
                "columns": {
                    "overall": {
                        "width": 70,
                        "conditional": [
                            {
                                "eq": "INSUFFICIENT",
                                "glyph": "○",
                                "glyph_color": "#888888",
                                "background": "#eeeeec",
                            }
                        ],
                    },
                    "signal": {},
                },
            },
        )
        data = [{"overall": "INSUFFICIENT", "signal": "Close 104%; generation pending"}]
        svg = render_chart_svg(chart, data, width=400)

        cells = _glyph_cells(svg)
        assert len(cells) == 1, f"Expected one glyph cell, found {len(cells)}"
        cell = cells[0]
        assert cell.lines[0].endswith("…"), (
            "A 70px column cannot hold '○ INSUFFICIENT'; the value must be "
            f"ellipsized, got {cell.lines!r}"
        )
        assert cell.text_right <= cell.fill_right, (
            f"{cell.lines[0]!r} ends at {cell.text_right:.1f}, past its fill at "
            f"{cell.fill_right:.1f} — truncation measured against the full "
            "content area rather than what the glyph leaves"
        )
