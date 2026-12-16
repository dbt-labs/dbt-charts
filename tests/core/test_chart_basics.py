"""Chart basics: slug titles, single-chart property validation and duplicate-key refusals."""

import re

from dbt_charts.core.render.utils import slug_to_text

from ._engine_render import render_chart_result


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

    def test_bar_chart_errors_on_duplicate_categories(self):
        data = [
            {"product": "Widget A", "revenue": 100},
            {"product": "Widget A", "revenue": 150},
        ]

        result = render_chart_result(
            {"type": "bar", "x": "product", "y": "revenue"}, data
        )

        (error,) = result.chart_errors
        assert "requires pre-aggregated data with at most one row" in error.message

    def test_bar_chart_errors_on_duplicate_category_series(self):
        data = [
            {"product": "Widget A", "region": "North", "revenue": 100},
            {"product": "Widget A", "region": "North", "revenue": 150},
        ]

        result = render_chart_result(
            {"type": "bar", "x": "product", "y": "revenue", "color": "region"}, data
        )

        (error,) = result.chart_errors
        assert re.search(r"one row per plotted key \(product, region\)", error.message)


class TestGenerateLineChart:
    """Tests for line chart generation."""

    def test_line_chart_errors_on_duplicate_x_without_series(self):
        data = [
            {"date": "2024-01-01", "revenue": 10},
            {"date": "2024-01-01", "revenue": 20},
        ]

        result = render_chart_result(
            {"type": "line", "x": "date", "y": "revenue"}, data
        )

        (error,) = result.chart_errors
        assert "Line chart 'c' requires pre-aggregated data" in error.message
