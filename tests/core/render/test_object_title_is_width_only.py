"""Object titles (chart/table/spark) pick their size by width only.

Object titles map outer card width to an H-slot in ``style.title.sizes``.
Board nesting does not affect the result.

The contract is enforced at the renderer level: chart/table/spark emit
matching titles at matched outer widths. That catches the regression class
where two adjacent objects at the same card position end up in different width
tiers.
"""

from __future__ import annotations

import html
import re

from .._engine_render import render_chart_svg


def _make_chart(chart_type: str, title: str) -> dict[str, str]:
    chart = {"type": chart_type, "title": title}
    if chart_type == "bar":
        chart |= {"x": "month", "y": "revenue"}
    elif chart_type == "spark_bar":
        chart |= {"x": "v", "y": "k"}
    return chart


class TestRendererTitleParityAcrossObjectTypes:
    """Chart, table, and spark titles agree at matched outer widths.

    Renderer-level integration: extract the title element from the rendered
    SVG of each object type and assert size + family match. This is what
    catches the audit's 576-vs-544 regression (where two adjacent objects
    ended up in different width tiers because they each computed their
    title-basis width differently).
    """

    _data = [
        {"month": "Jan", "revenue": 100, "k": "A", "v": 5},
        {"month": "Feb", "revenue": 220, "k": "B", "v": 8},
    ]

    def _extract_title_font(self, svg: str, title_text: str) -> tuple[int, str] | None:
        """Return (font_size, font_family) of the rendered title text, or None.

        Skips chart-wrapper attributes that contain the same text (e.g.,
        ``data-chart-title``, ``aria-label``) by anchoring on text content
        appearing between SVG tags.
        """
        # Search for the title appearing as text content (preceded by ">"
        # and followed by "<"), not as an attribute value.
        match = re.search(rf">([^<]*\b{re.escape(title_text)}\b[^<]*)<", svg)
        if not match:
            return None
        idx = match.start()
        t = svg.rfind("<text", 0, idx)
        if t < 0:
            return None
        excerpt = svg[t:idx]
        fs = re.search(r'font-size="([0-9.]+)(?:px)?"', excerpt)
        ff = re.search(r'font-family="([^"]+)"', excerpt)
        if not (fs and ff):
            return None
        return int(float(fs.group(1))), html.unescape(ff.group(1))

    def test_chart_table_spark_match_at_medium_outer_width(self) -> None:
        """At the same outer card width, all three object renderers emit
        the same title font-size and font-family. Width is medium tier
        (~720px → H2). The 576-vs-544 audit regression would surface here
        as a size mismatch between chart and table.
        """
        outer_width = 720.0
        # Single-token title that is idempotent under Chicago title-case,
        # so search-by-substring works regardless of theme.title.font.case.
        title = "Apex"

        chart_svg, table_svg, spark_svg = (
            render_chart_svg(_make_chart(kind, title), self._data, width=outer_width)
            for kind in ("bar", "table", "spark_bar")
        )

        chart_title = self._extract_title_font(chart_svg, title)
        table_title = self._extract_title_font(table_svg, title)
        spark_title = self._extract_title_font(spark_svg, title)

        assert chart_title is not None, "Chart title not found in rendered SVG"
        assert table_title is not None, "Table title not found in rendered SVG"
        assert spark_title is not None, "Spark title not found in rendered SVG"

        # Same size, same family across all three at matched outer width.
        assert chart_title[0] == table_title[0] == spark_title[0], (
            f"Object title sizes disagree: chart={chart_title[0]} "
            f"table={table_title[0]} spark={spark_title[0]}"
        )
        # Compare the leading family token (each renderer may emit a slightly
        # different fallback chain or "Inter Variable" vs "Inter"; the
        # primary family is what's visible).
        chart_primary = chart_title[1].split(",")[0].strip()
        table_primary = table_title[1].split(",")[0].strip()
        spark_primary = spark_title[1].split(",")[0].strip()
        # A renderer may emit "Inter Variable" where another emits "Inter"; both
        # draw the bundled Inter Variable. Normalize for comparison.
        chart_norm = chart_primary.replace("Inter Variable", "Inter")
        table_norm = table_primary.replace("Inter Variable", "Inter")
        spark_norm = spark_primary.replace("Inter Variable", "Inter")
        assert chart_norm == table_norm == spark_norm, (
            f"Object title families disagree (primary token): "
            f"chart={chart_primary} table={table_primary} spark={spark_primary}"
        )
