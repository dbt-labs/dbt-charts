"""Tests for Vega-Lite chart generation.

Tests the dbt_charts.core.render.vega_lite module for generating
Vega-Lite specifications from chart definitions and data.

Tooltip-specific tests: see test_vega_lite_tooltips.py
Axis/format tests: see test_vega_lite_axes.py
Arc/pie tests: see test_vega_lite_arc.py
Table/error handling tests: see test_vega_lite_table.py
"""

import pytest
from pydantic import TypeAdapter as _TypeAdapter

from dbt_charts.core.compile.config import get_theme_style
from dbt_charts.core.compile.models.chart.normalized import Chart
from dbt_charts.core.compile.models.primitives import FormatTable
from dbt_charts.core.compile.resolve.style.board import (
    resolve_chart_style_context,
)

_CHART_ADAPTER: _TypeAdapter[Chart] = _TypeAdapter(Chart)
from dbt_charts.core.render.utils import slug_to_text

from ._engine_render import render_chart_svg

_BOARD_CONTEXT = resolve_chart_style_context(get_theme_style())


class TestSlugToText:
    """Tests for slug_to_text helper (tokenization only — no casing)."""

    def test_snake_case(self):
        """Test snake_case: words lowercased (no title casing)."""
        assert slug_to_text("revenue_by_month") == "Revenue by month"

    def test_kebab_case(self):
        """Test kebab-case: words lowercased."""
        assert slug_to_text("revenue-by-month") == "Revenue by month"

    def test_single_word(self):
        """Test single word: lowercase, no casing."""
        assert slug_to_text("revenue") == "Revenue"

    def test_empty_string(self):
        """Test empty string."""
        assert slug_to_text("") == ""

    def test_unit_suffix_usd(self):
        assert slug_to_text("revenue_usd") == "Revenue ($)"

    def test_unit_suffix_pct(self):
        assert slug_to_text("yoy_growth_pct") == "YoY growth (%)"

    def test_count_suffix_cnt(self):
        assert slug_to_text("customer_cnt") == "Customer (Count)"

    def test_count_suffix_num(self):
        assert slug_to_text("employee_num") == "Employee (#)"

    def test_count_suffix_qty(self):
        assert slug_to_text("order_qty") == "Order (Qty)"

    def test_abbreviation_arr(self):
        assert slug_to_text("arr") == "ARR"

    def test_abbreviation_in_middle(self):
        assert slug_to_text("avg_deal_size") == "Avg deal size"

    def test_mixed_abbreviation_and_suffix(self):
        assert slug_to_text("arr_usd") == "ARR ($)"

    def test_single_token_suffix_not_stripped(self):
        """Single-token inputs are not treated as suffixes."""
        assert slug_to_text("usd") == "Usd"

    def test_spaces_in_input(self):
        assert slug_to_text("contribution margin") == "Contribution margin"

    def test_chart_id_with_suffix(self):
        """Field slugs get suffix treatment but not title casing."""
        assert slug_to_text("revenue_usd") == "Revenue ($)"
        assert slug_to_text("customer_cnt") == "Customer (Count)"
        assert slug_to_text("growth_pct") == "Growth (%)"


class TestSingleChartPropertyValidation:
    """Tests for single-chart mark and encoding property validation."""

    def test_bar_chart_errors_on_duplicate_categories(self, make_chart):
        from dbt_charts.core.diagnostics.chart_data import ChartDataError

        chart = make_chart("bar", x="product", y="revenue")
        data = [
            {"product": "Widget A", "revenue": 100},
            {"product": "Widget A", "revenue": 150},
        ]

        with pytest.raises(
            ChartDataError, match="requires pre-aggregated data with at most one row"
        ):
            render_chart_svg(chart, data)

    def test_bar_chart_errors_on_duplicate_category_series(self, make_chart):
        from dbt_charts.core.diagnostics.chart_data import ChartDataError

        chart = make_chart("bar", x="product", y="revenue", color="region")
        data = [
            {"product": "Widget A", "region": "North", "revenue": 100},
            {"product": "Widget A", "region": "North", "revenue": 150},
        ]

        with pytest.raises(
            ChartDataError, match="one row per plotted key \\(product, region\\)"
        ):
            render_chart_svg(chart, data)


class TestGenerateLineChart:
    """Tests for line chart generation."""

    def test_line_chart_errors_on_duplicate_x_without_series(self, make_chart):
        from dbt_charts.core.diagnostics.chart_data import ChartDataError

        chart = make_chart("line", x="date", y="revenue")
        data = [
            {"date": "2024-01-01", "revenue": 10},
            {"date": "2024-01-01", "revenue": 20},
        ]

        with pytest.raises(
            ChartDataError, match="Line chart 'test_line' requires pre-aggregated data"
        ):
            render_chart_svg(chart, data)


class TestGenerateScatterChart:
    """Tests for scatter chart generation."""


class TestGenerateAreaChart:
    """Tests for area chart generation."""


class TestGenerateBarChart:
    """Tests for bar chart generation."""


class TestGenerateTableChart:
    """Tests for table chart generation."""


class TestDataTypeNormalization:
    """Tests for data type normalization."""


class TestChartWithTitle:
    """Tests for chart titles."""


class TestFormatKpiParts:
    """Tests for format_kpi_parts — decomposing formatted KPI values."""

    _FORMATS = FormatTable(
        aliases={"money": "$,.2f", "pct": ".1%", "tilde": ",.2s"}, currency="USD"
    )

    def test_currency_format(self):
        from dbt_charts.core.compile.format_value import format_kpi_parts

        prefix, number, suffix = format_kpi_parts(
            1234567.89, "currency_full", self._FORMATS
        )
        assert prefix == "$"
        assert number == "1,234,567.89"
        assert suffix == ""

    def test_percent_format(self):
        from dbt_charts.core.compile.format_value import format_kpi_parts

        prefix, number, suffix = format_kpi_parts(0.123, "percent", self._FORMATS)
        assert prefix == ""
        assert number == "12.3"
        assert suffix == "%"

    def test_compact_format(self):
        from dbt_charts.core.compile.format_value import format_kpi_parts

        prefix, number, suffix = format_kpi_parts(1500000, "number", self._FORMATS)
        assert prefix == ""
        assert number == "1.5"
        assert suffix == "M"

    def test_format_config_prefix_suffix(self):
        from dbt_charts.core.compile.format_value import format_kpi_parts
        from dbt_charts.core.compile.models.primitives import FormatConfig

        prefix, number, suffix = format_kpi_parts(
            1234, FormatConfig(spec=",.0f", prefix="$", suffix=" USD")
        )
        assert prefix == "$"
        assert number == "1,234"
        assert suffix == "USD"

    def test_no_format(self):
        # KPI path (no default_format): below-threshold exact-digit fallback.
        from dbt_charts.core.compile.format_value import format_kpi_parts

        prefix, number, suffix = format_kpi_parts(42000, None)
        assert prefix == ""
        assert number == "42,000"
        assert suffix == ""

    def test_none_value(self):
        from dbt_charts.core.compile.format_value import format_kpi_parts

        prefix, number, suffix = format_kpi_parts(None, "currency", self._FORMATS)
        assert number == "\u2014"

    def test_percent_number_format(self):
        # percent_number: value is already the whole-number percent (no \u00d7100)
        from dbt_charts.core.compile.format_value import format_kpi_parts, format_value

        prefix, number, suffix = format_kpi_parts(12.8, "percent_number")
        assert prefix == ""
        assert number == "12.8"
        assert suffix == "%"
        # format_value round-trip
        assert format_value(12.8, "percent_number") == "12.8%"
        assert format_value(0.128, "percent_number") == "0.1%"  # NOT "12.8%"

    def test_percent_number_delta_format(self):
        from dbt_charts.core.compile.format_value import format_value

        assert format_value(3.2, "percent_number_delta") == "+3.2%"
        # PREDEFINED_NATIVE bypasses d3_format, so its own lambda is
        # responsible for the house minus glyph (U+2212).
        assert format_value(-1.4, "percent_number_delta") == "−1.4%"

    def test_percent_number_none(self):
        from dbt_charts.core.compile.format_value import format_kpi_parts, format_value

        assert format_value(None, "percent_number") == "\u2014"
        _, number, _ = format_kpi_parts(None, "percent_number")
        assert number == "\u2014"
