"""Regression tests for theme-aware chart title typography.

Chart and table titles must take their family from the board's own theme, not
from the default theme: a non-default theme's editorial title family has to
reach both the chart path (where the narrow tier demotes to the body family) and
the table path (where a wide title keeps the title-slot family).

These tests exercise the paper theme end-to-end. They fail before
the fix and pass after it.
"""

from __future__ import annotations

from xml.etree import ElementTree as ET

from ._engine_render import render_chart_svg


class TestTableTitleEditorialCream:
    """Emitted table SVG carries the right title font under cream."""

    _data = [{"col_a": "x", "col_b": 1}]

    def _title_family(self, width: float) -> str:
        """The font family in force on the table title's ``<text>`` element, the
        card filling the board so the board's width is the chart's own tier."""
        svg = render_chart_svg(
            {"type": "table", "title": "Accounts"},
            self._data,
            width=width,
            style={"frame": {"margin": 0, "card_padding": 0}},
            board={"theme": "paper"},
        )
        root = ET.fromstring(svg)
        parents = {child: parent for parent in root.iter() for child in parent}
        [title] = [
            e
            for e in root.iter()
            if e.tag.endswith("}text") and "".join(e.itertext()).strip() == "Accounts"
        ]
        node: ET.Element | None = title
        while node is not None:
            if "font-family" in node.attrib:
                return node.attrib["font-family"]
            node = parents.get(node)
        raise AssertionError("table title carries no font-family")

    def test_wide_editorial_table_title_is_serif(self):
        """Wide cream table title renders Source Serif 4.

        Pre-fix: the table path got back Inter (default theme's title family)
        and has no overlay step, so the wrong family ended up in the SVG.
        """
        family = self._title_family(1392.0)
        assert "Source Serif" in family, (
            "wide cream table title must render in Source Serif 4 "
            f"(title-slot family), got {family!r}"
        )

    def test_narrow_editorial_table_title_is_sans(self):
        """Narrow cream table title renders Inter (body family).

        The assertion reads the family of the title ``<text>`` element itself:
        the table SVG embeds Inter elsewhere (cells, headers) under cream
        because the root body font stays Inter, so an SVG-wide substring check
        would pass even if the title wrongly rendered serif.
        """
        family = self._title_family(390.0)
        assert "Inter" in family, (
            f"narrow cream table title must use Inter (body family "
            f"at narrow widths); got family={family!r}"
        )
        assert "Source Serif" not in family, (
            f"narrow cream table title must NOT use Source Serif 4 "
            f"(the title-slot family is reserved for medium/wide widths); "
            f"got family={family!r}"
        )
