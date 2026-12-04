"""Tests for P3 table row typing (value/summary/total roles)."""

import re
from typing import Any

import pytest

from ._engine_render import render_chart_svg


def _table_svg(
    data: list[dict[str, Any]],  # type-state: explicit_any — test rows
    style: dict[str, Any] | None = None,  # type-state: explicit_any — chart style YAML
    **chart_fields: Any,  # type-state: explicit_any — authored chart keys
) -> str:
    chart: dict[str, Any] = {  # type-state: explicit_any — authored chart YAML
        "type": "table",
        **chart_fields,
    }
    if style is not None:
        chart["style"] = style
    return render_chart_svg(chart, data, width=600)


class TestRowTypingRendering:
    """Integration tests for summary/total row styling in a table's render."""

    def _data_with_total(self):
        return [
            {"company": "Apex", "revenue": 1000, "row_role": "value"},
            {"company": "Bright", "revenue": 2000, "row_role": "value"},
            {"company": "Total", "revenue": 3000, "row_role": "total"},
        ]

    def _data_with_summary(self):
        return [
            {"company": "Apex", "revenue": 1000, "row_role": "value"},
            {"company": "Bright", "revenue": 2000, "row_role": "value"},
            {"company": "Average", "revenue": 1500, "row_role": "summary"},
        ]

    def _row_rule_style(self):
        return {
            "row": {
                "divider": {"visible": True, "width": 0.5},
                "roles": {"summary": {"divider": {"visible": True, "width": 0.5}}},
            },
            "header": {"divider": {"visible": False, "width": 1}},
        }

    def test_total_row_renders_double_rule(self):
        """role=total produces TWO rule rects above the total row.

        Row rules below the last data row and below the total row are
        suppressed: the double-rule above the total is the terminal
        visual separator and drawing extras would stack redundantly.
        """
        svg = _table_svg(
            self._data_with_total(), self._row_rule_style(), row_role="row_role"
        )
        rules = re.findall(r'<rect [^>]*shape-rendering="crispEdges"', svg)
        # 1 row rule (after row 0 only; row 1's rule is suppressed because
        # the next row is a total) + 2 double-rule rects above total = 3
        assert len(rules) == 3, (
            f"Expected 3 rules (1 row + 2 double above total), got {len(rules)}"
        )

    def test_summary_row_renders_single_rule(self):
        """role=summary produces ONE rule rect above the summary row.

        Row rule below the last data row is suppressed (the summary rule
        above the summary row IS the separator between body and summary).
        """
        svg = _table_svg(
            self._data_with_summary(), self._row_rule_style(), row_role="row_role"
        )
        rules = re.findall(r'<rect [^>]*shape-rendering="crispEdges"', svg)
        # 1 row rule (after row 0; row 1's rule is suppressed because the
        # next row is a summary) + 1 summary rule above = 2
        assert len(rules) == 2, (
            f"Expected 2 rules (1 row + 1 above summary), got {len(rules)}"
        )

    def test_summary_row_medium(self):
        """Summary rows render with font-weight 500 (medium) by default."""
        svg = _table_svg(
            self._data_with_total(), self._row_rule_style(), row_role="row_role"
        )
        assert 'font-weight="500"' in svg

    def test_no_row_role_config_no_medium(self):
        """When row_role is unset, no data rows get medium styling."""
        svg = _table_svg(self._data_with_total())
        # Header uses 600 by default; data rows should NOT carry font-weight.
        total_texts = re.findall(r'<text[^>]*font-weight="500"[^>]*>[^<]*Total', svg)
        assert len(total_texts) == 0, (
            f"Expected no medium Total cell, got {len(total_texts)}"
        )

    def test_no_row_rule_no_summary_rule(self):
        """When row_rule_width=0, no summary rule drawn even for summary rows."""
        hidden = {"divider": {"visible": False, "width": 1}}
        svg = _table_svg(
            self._data_with_total(),
            {
                "row": {"roles": {"summary": hidden, "total": hidden}},
                "header": hidden,
            },
            row_role="row_role",
        )
        rules = re.findall(r'<rect [^>]*shape-rendering="crispEdges"', svg)
        assert len(rules) == 0, f"Expected 0 rules, got {len(rules)}"
        # Medium still applies (style, not rule-dependent)
        assert 'font-weight="500"' in svg


class TestAnchorsMode:
    """Tests for symbol_mode=anchors behavior."""

    def test_anchors_with_summary_row_shows_symbols(self):
        """anchors mode: summary rows also show prefix/suffix symbols."""
        data = [
            {"company": "Apex", "revenue": 24730000, "row_role": "value"},
            {"company": "Bright", "revenue": 8460000, "row_role": "value"},
            {"company": "Mid", "revenue": 5000000, "row_role": "value"},
            {"company": "Total", "revenue": 37190000, "row_role": "total"},
        ]
        svg = _table_svg(
            data,
            {
                "symbol_mode": "anchors",
                "columns": {
                    "company": {},
                    "revenue": {"format": {"spec": "$,.2s"}},
                },
            },
            row_role="row_role",
        )
        # Count $ tspans — should be 2 (first row + total row)
        dollar_count = svg.count(">$<")
        assert dollar_count == 2, f"Expected 2 $ tspans, got {dollar_count}"

    @staticmethod
    def _anchors_svg(fmt, revenues, symbol_mode="anchors"):
        data = [
            {"company": name, "revenue": value}
            for name, value in zip("ABC", revenues, strict=True)
        ]
        return _table_svg(
            data,
            {
                "symbol_mode": symbol_mode,
                "columns": {"company": {}, "revenue": {"format": fmt}},
            },
        )

    @pytest.mark.parametrize("unit", ["EUR", "GBP", "USD", "MXN", "PLN"])
    def test_anchors_shows_an_authored_currency_suffix_once(self, unit):
        svg = self._anchors_svg(
            {"spec": ",.0f", "suffix": f" {unit}"}, [1500, 2500, 3500]
        )
        assert svg.count(f"> {unit}<") == 1

    @pytest.mark.parametrize(
        ("symbol_mode", "repeat", "count"),
        [("anchors", "every", 3), ("all", "anchor", 1)],
    )
    def test_format_repeat_overrides_symbol_mode(self, symbol_mode, repeat, count):
        svg = self._anchors_svg(
            {"spec": ",.0f", "prefix": "EUR ", "repeat": repeat},
            [1500, -2500, 3500],
            symbol_mode,
        )
        assert svg.count(">EUR <") == count
        assert ">−2,500<" in svg

    def test_rows_tiers_apart_share_one_unit(self):
        # Rows tiers below the unit print as its floor, never in their own unit.
        svg = self._anchors_svg({"spec": ".3~s"}, [1_500_000, 2_500, 3_500_000_000])
        assert svg.count(">&lt;0.01<") == 2
        assert not any(f">{unit}<" in svg for unit in ("M", "k", "G"))


class TestAllSymbolsMode:
    """Tests for symbol_mode=all — prefix and suffix repeat on every row.

    This is not the default (``stark.yml`` sets ``anchors``),
    but is an explicit opt-in for tables where every row should carry
    full formatting (units spelled out on each cell). Guards against the
    mode silently regressing as ``anchors`` is iterated.
    """

    _REVENUE_COLUMNS = {"company": {}, "revenue": {"format": {"spec": "$,.2s"}}}

    def test_all_mode_shows_prefix_on_every_data_row(self):
        data = [
            {"company": "Apex", "revenue": 24_730_000},
            {"company": "Bright", "revenue": 8_460_000},
            {"company": "Mid", "revenue": 5_000_000},
            {"company": "Lowly", "revenue": 1_200_000},
        ]
        svg = _table_svg(data, {"symbol_mode": "all", "columns": self._REVENUE_COLUMNS})
        # Every one of the 4 data rows should carry a "$" prefix tspan.
        dollar_count = svg.count(">$<")
        assert dollar_count == 4, (
            f"symbol_mode=all must emit $ on every row, got {dollar_count}"
        )
        # And the "M" suffix (magnitude letter) also every row.
        m_count = svg.count(">M</tspan>")
        assert m_count == 4, (
            f"symbol_mode=all must emit suffix on every row, got {m_count}"
        )

    def test_all_mode_with_summary_row_shows_all_symbols(self):
        """With a total/summary row, the 'all' mode keeps symbols on
        every data row AND the total."""
        data = [
            {"company": "Apex", "revenue": 24_730_000, "row_role": "value"},
            {"company": "Bright", "revenue": 8_460_000, "row_role": "value"},
            {"company": "Total", "revenue": 33_190_000, "row_role": "total"},
        ]
        svg = _table_svg(
            data,
            {"symbol_mode": "all", "columns": self._REVENUE_COLUMNS},
            row_role="row_role",
        )
        # 2 data rows + 1 total row = 3 $ prefixes
        dollar_count = svg.count(">$<")
        assert dollar_count == 3, (
            f"symbol_mode=all with total must emit $ on every row "
            f"including total, got {dollar_count}"
        )

    def test_anchors_default_strips_middle_rows(self):
        """Control test: verify the default (anchors) strips symbols from
        middle rows — shows only on first data row and summary/total."""
        data = [
            {"company": "Apex", "revenue": 24_730_000},
            {"company": "Bright", "revenue": 8_460_000},
            {"company": "Mid", "revenue": 5_000_000},
            {"company": "Lowly", "revenue": 1_200_000},
        ]
        # Use the default — do not set symbol_mode explicitly
        svg = _table_svg(data, {"columns": self._REVENUE_COLUMNS})
        # Default "anchors" mode: only first row has $
        dollar_count = svg.count(">$<")
        assert dollar_count == 1, (
            f"Default (anchors) must emit $ only on first row, got {dollar_count}"
        )


class TestScaleDomainExcludesTotalRows:
    """Total/summary rows must not influence the scale gradient domain."""

    def test_total_row_excluded_from_scale_domain(self):
        """Detail rows span the full palette; total row's large value does not crush the gradient."""
        # Detail values span [10, 40]; total=100 must NOT expand the domain.
        data = [
            {"product": "A", "revenue": 10, "_df_row_role": "value"},
            {"product": "B", "revenue": 20, "_df_row_role": "value"},
            {"product": "C", "revenue": 30, "_df_row_role": "value"},
            {"product": "D", "revenue": 40, "_df_row_role": "value"},
            {"product": "Total", "revenue": 100, "_df_row_role": "total"},
        ]
        svg = _table_svg(
            data,
            {
                "columns": {
                    "product": {},
                    "revenue": {
                        "scale": {"background": {"palette": ["#ffffff", "#000000"]}}
                    },
                }
            },
            row_role="_df_row_role",
        )

        # With total excluded from domain: domain=[10,40], revenue=40 maps to #000000.
        # Without the fix: domain=[10,100], revenue=40 → ~33% gray, never reaching #000000.
        assert 'fill="#000000"' in svg, (
            "Max detail row must map to palette maximum — "
            "total row must not expand the scale domain"
        )
