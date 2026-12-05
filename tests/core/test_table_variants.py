"""Tests for P4 table style variants (minimal / bi / classic).

These tests render tables authored with the chart style that mirrors each
preset's table settings. The preset files themselves are validated via
test_style_preset_loading.py elsewhere.
"""

import re
from typing import Any

from ._chart_markup import chart_markup
from ._engine_render import render_chart_svg


def _divider(
    width: float,
) -> dict[str, Any]:  # type-state: explicit_any — authored YAML
    """A divider drawn at *width*; 0 is off (the divider keeps its own width)."""
    return {"visible": width > 0, **({"width": width} if width > 0 else {})}


def _style_with(
    **overrides: Any,
) -> dict[str, Any]:  # type-state: explicit_any — authored YAML
    """The authored chart `style:` for the table settings a preset sets.

    A None override is left unauthored, so the theme's own value applies.
    """
    style: dict[str, Any] = {}  # type-state: explicit_any — authored YAML
    header: dict[str, Any] = {}  # type-state: explicit_any — authored YAML
    row: dict[str, Any] = {}  # type-state: explicit_any — authored YAML
    summary: dict[str, Any] = {}  # type-state: explicit_any — authored YAML
    for key, value in overrides.items():
        if value is None:
            continue
        if key == "font_family":
            style.setdefault("font", {})["family"] = value
        elif key == "header_font_size":
            header.setdefault("font", {})["size"] = value
        elif key == "header_font_weight":
            header.setdefault("font", {})["weight"] = value
        elif key == "header_font_compact":
            header["font_compact"] = {"weight": value}
        elif key == "header_background":
            header["background"] = value
        elif key == "header_color":
            header.setdefault("font", {})["color"] = value
        elif key == "header_rule_width":
            header.setdefault("divider", {}).update(_divider(value))
        elif key == "header_rule_continuous":
            header.setdefault("divider", {})["continuous"] = value
        elif key == "stripe_color":
            row["stripe"] = {"color": value}
        elif key == "row_rule_width":
            row["divider"] = _divider(value)
        elif key == "summary_rule_width":
            summary["divider"] = _divider(value)
        elif key == "summary_font_weight":
            summary["font"] = {"weight": value}
        else:
            style[key] = value
    if header:
        style["header"] = header
    if summary:
        row["roles"] = {"summary": summary}
    if row:
        style["row"] = row
    return style


def _table_svg(
    style: dict[str, Any],  # type-state: explicit_any — authored YAML
    data: list[dict[str, Any]],  # type-state: explicit_any — test rows
    *,
    width: float = 400.0,
    board_style: dict[str, Any]
    | None = None,  # type-state: explicit_any — authored YAML
    **chart: Any,  # type-state: explicit_any — authored chart keys
) -> str:
    return render_chart_svg(
        {"type": "table", "style": style, **chart},
        data,
        width=width,
        style=board_style,
    )


_MINIMAL = {
    "header_font_weight": "400",
    "header_color": "#222222",
    "header_rule_width": 0,
    "row_rule_width": 0,
    "summary_rule_width": 0,
    "summary_font_weight": "400",
    "symbol_mode": "anchors",
}

_BI = {
    "header_font_size": 11,
    "header_font_weight": "600",
    "header_font_compact": "500",
    "header_color": "#222222",
    "header_background": "#EDEFF2",
    "header_rule_width": 1,
    "header_rule_continuous": True,
    "summary_rule_width": 1,
    "symbol_mode": "anchors",
}

_SERIF = "'Source Serif 4', Georgia, 'Times New Roman', serif"

_CLASSIC = {
    "font_family": _SERIF,
    "header_font_weight": "400",
    "header_color": "#222222",
    "header_rule_width": 1,
    "header_rule_continuous": False,
    "row_rule_width": 0,
    "summary_rule_width": 1,
    "summary_font_weight": "400",
    "symbol_mode": "anchors",
}

_RULE_RECT = r'<rect [^>]*shape-rendering="crispEdges"'


class TestMinimalVariant:
    """Minimal: no weight variation, no rules, no backgrounds."""

    def test_no_rules(self):
        data = [{"Name": "Alice", "Score": 95}, {"Name": "Bob", "Score": 87}]
        svg = _table_svg(_style_with(**_MINIMAL), data)
        assert 'shape-rendering="crispEdges"' not in svg

    def test_no_weight_variation_on_headers(self):
        data = [{"Name": "Alice", "Score": 95}]
        svg = _table_svg(_style_with(**_MINIMAL), data)
        # Header renders with font-weight 400, not 600
        headers = re.findall(
            r'<text[^>]*font-weight="(\d+)"[^>]*>[^<]*(?:Name|Score)', svg
        )
        if headers:
            assert all(w == "400" for w in headers), (
                f"Expected all headers at 400, got {headers}"
            )


class TestBIVariant:
    """BI (default): small semibold header, gray fill, continuous rule."""

    def test_header_background_present(self):
        svg = _table_svg(_style_with(**_BI), [{"Name": "Alice", "Score": 95}])
        assert "#EDEFF2" in svg

    def test_header_size_11(self):
        svg = _table_svg(_style_with(**_BI), [{"Name": "Alice", "Score": 95}])
        # Header text at font-size 11
        headers = re.findall(
            r'<text[^>]*font-size="(\d+)"[^>]*>[^<]*(?:Name|Score)', svg
        )
        if headers:
            assert "11" in headers

    def test_summary_rule_renders_without_row_rules(self):
        """Core P4 feature: summary rule above without body row rules."""
        data = [
            {"Name": "Alice", "Score": 95, "row_role": "value"},
            {"Name": "Bob", "Score": 87, "row_role": "value"},
            {"Name": "Total", "Score": 182, "row_role": "total"},
        ]
        svg = _table_svg(_style_with(**_BI), data, row_role="row_role")
        rules = re.findall(_RULE_RECT, svg)
        # 1 header rule + 2 double rule rects above total = 3
        # (no body row rules because row_rule_width = 0)
        assert len(rules) == 3, (
            f"Expected 3 rules (header + double above total), got {len(rules)}"
        )

    def test_compact_body_uses_compact_header_weight(self):
        """When body=11, header.font_compact.weight (500) applies instead of 600."""
        style = {**_style_with(**_BI), "font": {"size": 11}}
        svg = _table_svg(style, [{"Name": "Alice", "Score": 95}])
        # Header should render at 500 (compact override), not 600
        headers = re.findall(r'<text[^>]*font-weight="(\d+)"[^>]*>[^<]*Name', svg)
        if headers:
            assert headers[0] == "500", (
                f"Expected header weight 500 at body=11, got {headers[0]}"
            )


class TestClassicVariant:
    """Classic: Source Serif font, no weight variation, per-column header rules."""

    def test_uses_source_serif_font(self):
        svg = _table_svg(_style_with(**_CLASSIC), [{"Name": "Alice", "Score": 95}])
        assert "Source Serif 4" in svg

    def test_per_column_header_rules(self):
        """Classic uses per-column header rules (not continuous)."""
        data = [{"Name": "Alice", "Score": 95}, {"Name": "Bob", "Score": 87}]
        svg = _table_svg(_style_with(**_CLASSIC), data)
        # Two columns → two separate header rule rects (per-column gaps)
        rules = re.findall(_RULE_RECT, svg)
        assert len(rules) >= 2, (
            f"Expected >=2 per-column header rules, got {len(rules)}"
        )

    def test_double_rule_above_total(self):
        data = [
            {"Name": "Alice", "Score": 95, "row_role": "value"},
            {"Name": "Total", "Score": 95, "row_role": "total"},
        ]
        svg = _table_svg(_style_with(**_CLASSIC), data, row_role="row_role")
        rules = re.findall(_RULE_RECT, svg)
        # Per-column header rules (2 cols = 2 rects) + 2 double-rule rects
        # above total = 4 minimum
        assert len(rules) >= 4, f"Expected >=4 rules, got {len(rules)}"

    def test_no_summary_weight_variation(self):
        """Classic summary rows use same weight as body (400), not medium."""
        data = [
            {"Name": "Alice", "Score": 95, "row_role": "value"},
            {"Name": "Total", "Score": 95, "row_role": "total"},
        ]
        svg = _table_svg(_style_with(**_CLASSIC), data, row_role="row_role")
        # Summary row "Total" should render with font-weight 400, not 500
        total_with_weight = re.findall(
            r'<text[^>]*font-weight="(\d+)"[^>]*>[^<]*Total', svg
        )
        for w in total_with_weight:
            assert w == "400", f"Expected Total row weight 400 in Classic, got {w}"


class TestClassicSerifNumerals:
    """Classic variant numeric cells use the table's serif font, not sans."""

    def test_classic_variant_uses_serif_for_numerics(self):
        """Classic variant with a serif ``fonts.numeral``: digits set in the serif."""
        data = [{"Company": "Apex Technologies", "Revenue": 24730000}]
        svg = _table_svg(
            _style_with(**_CLASSIC),
            data,
            board_style={
                "fonts": {"numeral": {"family": "'Source Serif 4', Georgia, serif"}}
            },
        )
        chart = chart_markup(svg)
        assert "Source Serif" in chart, (
            "Expected Source Serif in numeric cell font-family"
        )
        numeral_tags = re.findall(
            r"<text [^>]*font-feature-settings[^>]*>", chart
        )  # a cell painted from the numeral slot carries its features
        assert numeral_tags, "the numeric cell paints the numeral slot's features"
        assert all("Source Serif" in tag for tag in numeral_tags), (
            "Classic numeric cells must not use the sans numeral stack"
        )

    def test_classic_tabular_nums_css_present(self):
        """Classic variant: tabular-nums CSS is still emitted for digit alignment."""
        data = [{"Company": "Apex Technologies", "Revenue": 24730000}]
        svg = _table_svg(_style_with(**_CLASSIC), data)
        assert "font-feature-settings: &apos;tnum&apos; 1" in svg, (
            "the numeral slot's tnum must be emitted so Source Serif digits align in columns"
        )

    def test_default_variant_still_uses_sans_tabular(self):
        """Default (Inter) variant: numeric cells still use the curated sans stack."""
        data = [{"Company": "Apex Technologies", "Revenue": 24730000}]
        svg = _table_svg({}, data)  # default font — Inter
        assert "font-feature-settings: &apos;tnum&apos; 1" in svg, (
            "Default-font numeric cells must paint the numeral slot's tabular figures"
        )

    def test_serif_table_font_leaves_digits_on_the_numeral_font(self):
        """A serif table font sets text cells only; digits follow ``fonts.numeral``."""
        data = [{"Name": "Alice", "Score": 95}]
        svg = _table_svg({"font": {"family": "'Source Serif 4', Georgia, serif"}}, data)
        assert "font-feature-settings: &apos;tnum&apos; 1" in svg, (
            "Numeric cells should use the default numeral stack, not the serif"
        )
        assert "Source Serif 4" in svg

    def test_default_font_still_uses_sans_numeric_stack(self):
        """When font_family is default (Inter), numeric cells paint tabular figures."""
        svg = _table_svg({}, [{"Name": "Alice", "Score": 95}])  # default font
        assert "font-feature-settings: &apos;tnum&apos; 1" in svg


class TestAdjacentPerColumnRuleGap:
    """Per-column rules maintain minimum gap at narrow widths."""

    def _extract_rule_rects(self, svg: str) -> list[dict[str, float]]:
        """Extract crispEdges rect positions from SVG."""
        rects = []
        for m in re.finditer(
            r'<rect x="([\d.]+)" y="([\d.]+)" width="([\d.]+)" '
            r'height="([\d.]+)"[^>]*shape-rendering="crispEdges"',
            svg,
        ):
            x = float(m.group(1))
            w = float(m.group(3))
            rects.append({"x1": x, "x2": x + w})
        return rects

    def test_adjacent_per_column_rules_maintain_min_gap(self):
        """Adjacent numeric column rules must not touch at any tested width.

        Minimum gap between adjacent rules: 4px (2 * _RULE_GAP=2 per side).
        """
        data = [
            {"Revenue": 24730000, "Profit": 8120000, "Margin": 0.328},
            {"Revenue": 31450000, "Profit": 10200000, "Margin": 0.324},
        ]
        style = _style_with(**_CLASSIC)
        # Test at multiple widths including pathologically narrow cases
        for w in (400, 350, 300, 250, 200):
            svg = _table_svg(style, data, width=float(w))
            rects = self._extract_rule_rects(svg)
            if len(rects) < 2:
                continue  # not enough rules at this width to test adjacency
            # Sort by x1 to find adjacent pairs
            rects.sort(key=lambda r: r["x1"])
            for i in range(len(rects) - 1):
                gap = rects[i + 1]["x1"] - rects[i]["x2"]
                assert gap >= 4.0, (
                    f"At width={w}: adjacent rule gap {gap:.1f}px < 4px "
                    f"(rules at x=[{rects[i]['x1']:.1f},{rects[i]['x2']:.1f}] "
                    f"and [{rects[i + 1]['x1']:.1f},{rects[i + 1]['x2']:.1f}])"
                )


class TestHeaderSizeLinkingGroupDecision:
    """Header font size is a GROUP DECISION with body font size.

    When a style sets the header font size equal to the body font size,
    header and body scale together through the fit cascade — one shared size
    at every step. Only a style that sets a different header font size (e.g.
    BI at 11px with body at 14px) opts into the independent apparatus-tier
    behavior.

    This guards against the bug where BI's header size of 11 leaks into
    Minimal/Classic via preset inheritance and produces body=14 with
    header=11 — a visual regression the author never asked for.
    """

    _BODY = 14

    def _sizes(self, board_svg: str) -> tuple[set[int], set[int]]:
        # Headers always carry explicit font-weight AND text-anchor on the
        # outer <text> element.  The chart-title <text> carries font-weight
        # but NOT text-anchor; body cells carry text-anchor but NOT
        # font-weight (no conditional formatting in these test datasets).
        # Use lookahead to match both attributes regardless of order. The board's
        # own footer texts are not the table's.
        svg = chart_markup(board_svg)
        header_sizes = {
            int(m.group(1))
            for m in re.finditer(
                r'<text(?=[^>]*\bfont-weight=")(?=[^>]*\btext-anchor=")[^>]*\bfont-size="(\d+)"',
                svg,
            )
        }
        body_sizes = {
            int(m.group(1))
            for m in re.finditer(
                r'<text[^>]*y="[\d.]+"[^>]*font-size="(\d+)"[^>]*>[^<]',
                svg,
            )
        }
        return header_sizes, body_sizes

    def _linked(
        self, style: dict[str, Any]
    ) -> dict[str, Any]:  # type-state: explicit_any — authored YAML
        """`style` with the header and the body authored at one size."""
        return {
            **style,
            "font": {**style.get("font", {}), "size": self._BODY},
            "header": {
                **style["header"],
                "font": {**style["header"]["font"], "size": self._BODY},
            },
        }

    def _minimal_style(self):
        """Minimal-style config. Header authored at the body size so it tracks body."""
        return self._linked(
            _style_with(
                header_font_weight="400",
                header_color="#222222",
                header_background="transparent",
                stripe_color="transparent",
                header_rule_width=0,
                row_rule_width=0,
                summary_rule_width=0,
                summary_font_weight="400",
                symbol_mode="anchors",
            )
        )

    def _classic_style(self):
        """Classic-style config. Header authored at the body size so it tracks body."""
        return self._linked(
            _style_with(
                font_family="'Source Serif 4', Georgia, serif",
                header_font_weight="400",
                header_background="transparent",
                stripe_color="transparent",
                header_rule_width=1,
                header_rule_continuous=False,
                row_rule_width=0,
                summary_rule_width=1,
                summary_font_weight="400",
            )
        )

    def _bi_style(self):
        """BI-style config. EXPLICITLY sets header_font_size=11 to opt
        into apparatus-tier behavior."""
        return _style_with(
            header_font_size=11,
            header_font_weight="600",
            header_background="#EDEFF2",
            header_rule_width=1,
            header_rule_continuous=True,
        )

    def test_minimal_header_body_linked_at_wide_width(self):
        """Minimal: when content fits at the default body size, header must
        track body — not stay at the BI-inherited 11px apparatus tier.

        This is the exact user-reported bug: Minimal specimens were
        rendering with body=13 and header=11 at comfortable widths.
        """
        # Wider data values so columns get enough room that body stays at 14
        data = [
            {"Description": "Acme Corporation", "Value": 849123456},
            {"Description": "Beta LLC", "Value": 102345678},
        ]
        for w in (1200, 1000, 800):
            svg = _table_svg(self._minimal_style(), data, width=float(w))
            hs, bs = self._sizes(svg)
            assert hs == bs, (
                f"Minimal at w={w}: header sizes {hs} must equal body "
                f"sizes {bs} — header must track body, not stay at 11."
            )

    def test_minimal_header_body_linked_at_narrow_width(self):
        """Minimal: header and body stay linked through the cascade."""
        data = [
            {
                "Company": "Acme Corp",
                "Revenue": 849000000,
                "Growth": 0.23,
                "Margin": 0.28,
            },
            {
                "Company": "Beta Inc",
                "Revenue": 456000000,
                "Growth": -0.08,
                "Margin": 0.22,
            },
        ]
        for w in (600, 500, 400, 300, 250):
            svg = _table_svg(self._minimal_style(), data, width=float(w))
            hs, bs = self._sizes(svg)
            assert hs == bs, f"Minimal at w={w}: header {hs} must equal body {bs}"
            assert len(hs) == 1, (
                f"Minimal at w={w}: expected single header size, got {hs}"
            )

    def test_classic_header_body_linked_at_wide_width(self):
        """Classic (same bug surface as Minimal): header must track body."""
        data = [
            {"Description": "Acme Corporation", "Value": 849123456},
            {"Description": "Beta LLC", "Value": 102345678},
        ]
        for w in (1200, 1000, 800):
            svg = _table_svg(self._classic_style(), data, width=float(w))
            hs, bs = self._sizes(svg)
            assert hs == bs, f"Classic at w={w}: header {hs} must equal body {bs}"

    def test_classic_header_body_linked_at_narrow_width(self):
        """Classic: header and body stay linked through cascade."""
        data = [
            {
                "Company": "Acme Corp",
                "Revenue": 849000000,
                "Growth": 0.23,
                "Margin": 0.28,
            },
            {
                "Company": "Beta Inc",
                "Revenue": 456000000,
                "Growth": -0.08,
                "Margin": 0.22,
            },
        ]
        for w in (600, 500, 400, 300, 250):
            svg = _table_svg(self._classic_style(), data, width=float(w))
            hs, bs = self._sizes(svg)
            assert hs == bs, f"Classic at w={w}: header {hs} must equal body {bs}"


class TestFitCascadeFloor:
    """Fit cascade stops at 11px — truncation handles remaining overflow."""

    def test_narrow_table_stops_at_11px(self):
        """At very narrow widths, cascade stops at 11px; no sub-11 fonts."""
        # Many columns in a narrow space to force cascade to engage fully
        data = [
            {
                "A": "Alpha",
                "B": 12345,
                "C": 67890,
                "D": 11111,
                "E": 22222,
                "F": 33333,
            }
        ]
        # One line per cell: text overflow drives the cascade (wrapping would
        # wrap "Alpha" instead of truncating, so the cascade wouldn't fire).
        svg = _table_svg({"max_lines": 1}, data, width=200.0)
        assert 'font-size="8"' not in svg, (
            "Cascade should stop at 11px — 8px text found at narrow width."
        )
        assert 'font-size="11"' in svg, (
            "Expected cascade to engage and set font-size to 11px."
        )


class TestAnchorsKeepsMagnitudeSuffix:
    """`symbol_mode: anchors` strips a repeated currency prefix / unit suffix on
    non-anchor rows, but must keep the SI magnitude suffix (K/M/B): it varies
    per row and carries the value, so dropping it renders 3000 as a bare "3".
    Regression for the default-SI-format interaction with anchors.
    """

    def test_magnitude_suffix_present_on_every_kilo_row(self):
        # Two kilo-range rows with no explicit format → SI default (.3~s):
        # 1500 -> "1.5" + "K", 3000 -> "3" + "K".
        data = [{"revenue": 1500.0}, {"revenue": 3000.0}]
        svg = _table_svg(_style_with(symbol_mode="anchors"), data)

        # Both rows keep their "K" suffix tspan — the anchor row AND the middle
        # row. Without the fix the middle row's "K" is stripped (count == 1).
        assert svg.count(">K</tspan>") == 2, (
            "Every kilo-range row must keep its magnitude suffix under anchors; "
            f"got {svg.count('>K</tspan>')} K-suffixes in: {svg}"
        )
