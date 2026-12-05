"""Tests for spark bar chart rendering.

Tests the spark_bar chart type which renders compact horizontal bars
for profiler column cards and value distribution displays.
"""

import json
import re
from xml.etree import ElementTree

import pytest

from dbt_charts.core.diagnostics import ERR_CHART_COLUMN_NOT_IN_RESULT
from dbt_charts.core.diagnostics.codes_render import ERR_SPARK_BAR_VALUE_NOT_NUMERIC

from ._engine_render import render_chart_result, render_chart_svg
from ._one_chart_board import chart_svg
from ._svg_render import render_board_svg_result


def _rects(svg: str) -> list[dict[str, str]]:
    """The track and fill rects of the spark_bar: the chart's rects of bar height."""
    root = ElementTree.fromstring(svg)
    [chart] = [e for e in root.iter() if e.get("data-chart-type") == "spark_bar"]
    rects = [e.attrib for e in chart.iter() if e.tag.endswith("}rect")]
    bar_height = min(float(r["height"]) for r in rects)
    return [r for r in rects if float(r["height"]) == bar_height]


def _codes(chart: dict[str, object], data: list[dict[str, object]]) -> set[str]:
    return {d.code for d in render_chart_result(chart, data).chart_errors}


class TestSparkBarBasic:
    """Tests for basic spark bar chart rendering."""

    def test_spark_bar_basic(self) -> None:
        """Simple spark bar chart renders correctly."""
        data = [
            {"value": "Category A", "frequency": 100},
            {"value": "Category B", "frequency": 75},
            {"value": "Category C", "frequency": 50},
        ]

        svg = render_chart_svg(
            {"type": "spark_bar", "x": "frequency", "y": "value"}, data
        )

        assert svg.startswith("<svg")
        assert 'xmlns="http://www.w3.org/2000/svg"' in svg
        # Should have bars (rect elements)
        assert "<rect" in svg
        # Should have labels
        assert "Category A" in svg
        assert "Category B" in svg
        assert "Category C" in svg

    def test_spark_bar_with_title(self) -> None:
        """Spark bar chart with title renders title."""
        data = [
            {"label": "A", "count": 100},
            {"label": "B", "count": 50},
        ]

        svg = render_chart_svg(
            {
                "type": "spark_bar",
                "x": "count",
                "y": "label",
                "title": "Value Distribution",
            },
            data,
            width=200,
        )

        assert "Value Distribution" in svg
        # At a narrow width the title uses sans (Inter).
        assert "Inter Variable" in svg

    def test_spark_bar_with_subtitle(self) -> None:
        """Spark bar chart subtitle renders in the body font."""
        data = [
            {"label": "A", "count": 100},
            {"label": "B", "count": 50},
        ]

        svg = render_chart_svg(
            {
                "type": "spark_bar",
                "x": "count",
                "y": "label",
                "title": "Value Distribution",
                "subtitle": "Current quarter only",
            },
            data,
        )

        assert "Current quarter only" in svg
        assert "Inter Variable" in svg

    def test_spark_bar_truncates_long_labels(self) -> None:
        """Long labels are truncated with ellipsis."""
        data = [
            {
                "value": "This is a very long category name that should be truncated",
                "frequency": 100,
            },
        ]

        svg = render_chart_svg(
            {"type": "spark_bar", "x": "frequency", "y": "value"}, data, width=200
        )

        full = "This is a very long category name that should be truncated"
        # The label paints cut; its full text rides only its hover title.
        assert "..." in svg
        assert svg.count(full) == 1
        assert f"<title>{full}</title>" in svg


class TestSparkBarSignedValues:
    """Signed magnitude rows use one shared midpoint."""

    _CHART = {"type": "spark_bar", "x": "frequency", "y": "value"}

    def test_reversed_mixed_sign_rows_render_from_shared_midpoint(self) -> None:
        data = [
            {"value": "Loss", "frequency": -20},
            {"value": "Gain", "frequency": 40},
        ]

        rects = _rects(render_chart_svg(self._CHART, data, width=300))

        assert len(rects) == 4
        negative_track, negative_fill, positive_track, positive_fill = rects
        midpoint = float(negative_track["x"]) + float(negative_track["width"]) / 2
        assert float(negative_fill["width"]) > 0
        assert float(negative_fill["x"]) + float(
            negative_fill["width"]
        ) == pytest.approx(midpoint)
        assert float(positive_fill["x"]) == pytest.approx(midpoint)
        assert negative_track["x"] == positive_track["x"]
        assert negative_track["width"] == positive_track["width"]

    def test_all_negative_rows_render_left_of_shared_midpoint(self) -> None:
        data = [
            {"value": "Small loss", "frequency": -20},
            {"value": "Large loss", "frequency": -40},
        ]

        rects = _rects(render_chart_svg(self._CHART, data, width=300))

        assert len(rects) == 4
        first_track, first_fill, second_track, second_fill = rects
        midpoint = float(first_track["x"]) + float(first_track["width"]) / 2
        for fill in (first_fill, second_fill):
            assert float(fill["width"]) > 0
            assert float(fill["x"]) + float(fill["width"]) == pytest.approx(midpoint)
        assert first_track["x"] == second_track["x"]
        assert first_track["width"] == second_track["width"]

    def test_all_nonnegative_rows_keep_left_edge_geometry(self) -> None:
        data = [
            {"value": "Small gain", "frequency": 20},
            {"value": "Large gain", "frequency": 40},
        ]

        rects = _rects(render_chart_svg(self._CHART, data, width=300))

        assert len(rects) == 4
        first_track, first_fill, second_track, second_fill = rects
        assert float(first_fill["x"]) == pytest.approx(float(first_track["x"]))
        assert float(second_fill["x"]) == pytest.approx(float(second_track["x"]))
        assert float(second_fill["width"]) == pytest.approx(
            float(second_track["width"])
        )


class TestSparkBarDimensions:
    """Tests for spark bar chart dimensions."""

    def test_spark_bar_custom_width(self) -> None:
        """Custom width is applied."""
        svg = render_chart_svg(
            {"type": "spark_bar", "x": "frequency", "y": "value"},
            [{"value": "A", "frequency": 100}],
            width=300,
        )

        assert 'width="300"' in svg

    def test_spark_bar_auto_height(self) -> None:
        """Height auto-calculates based on number of bars."""
        data_3 = [
            {"value": "A", "frequency": 100},
            {"value": "B", "frequency": 75},
            {"value": "C", "frequency": 50},
        ]
        data_5 = data_3 + [
            {"value": "D", "frequency": 25},
            {"value": "E", "frequency": 10},
        ]
        chart = {"type": "spark_bar", "x": "frequency", "y": "value"}

        svg_3 = render_chart_svg(chart, data_3)
        svg_5 = render_chart_svg(chart, data_5)

        # Extract heights from SVG (may be float e.g. "62.0")
        height_3 = float(re.search(r'height="([\d.]+)"', svg_3).group(1))
        height_5 = float(re.search(r'height="([\d.]+)"', svg_5).group(1))

        assert height_5 > height_3


class TestSparkBarMaxBars:
    """Tests for max_bars limiting behavior."""

    def test_spark_bar_max_bars_limit(self) -> None:
        """Data is limited to max_bars (default 10)."""
        # Create 15 data points
        data = [{"value": f"Cat {i}", "frequency": 100 - i * 5} for i in range(15)]

        svg = render_chart_svg(
            {"type": "spark_bar", "x": "frequency", "y": "value"}, data
        )

        # Should show "more" indicator
        assert "+5<" in svg
        # Should not have all categories
        assert "Cat 14" not in svg


class TestSparkBarRenderChart:
    """Tests for render_chart with spark_bar type."""

    def test_a_spark_bar_board_draws_its_bars(self) -> None:
        """A spark_bar draws in the engine's cell, only inside a board render."""
        svg = chart_svg(
            {"type": "spark_bar", "query": "q", "x": "frequency", "y": "value"},
            {
                "q": {
                    "type": "values",
                    "columns": ["value", "frequency"],
                    "values": [["A", 100], ["B", 50]],
                }
            },
        )

        assert svg.startswith("<svg")
        assert 'data-chart-type="spark_bar"' in svg
        assert "<rect" in svg


class TestSparkBarEmpty:
    """Tests for empty/edge case handling."""

    def test_spark_bar_empty_data(self) -> None:
        """Empty data renders without error."""
        svg = render_chart_svg(
            {"type": "spark_bar", "x": "frequency", "y": "value"}, []
        )

        assert svg.startswith("<svg")


class TestSparkBarNonNumericValue:
    """spark_bar's x is the magnitude and y is the label — the reverse of every
    other cartesian family. Authoring the cartesian order (x: <text>, y: <number>)
    must raise, not silently render an all-zero-width chart."""

    def test_non_numeric_x_raises_chart_data_error(self) -> None:
        """A text x field (the cartesian-order mistake) is a chart error
        instead of rendering every bar at zero width."""
        result = render_chart_result(
            {"type": "spark_bar", "x": "product", "y": "revenue"},
            [
                {"product": "Widget", "revenue": 100},
                {"product": "Gadget", "revenue": 50},
            ],
        )

        [error] = result.chart_errors
        assert error.code == ERR_SPARK_BAR_VALUE_NOT_NUMERIC.code
        assert "product" in error.message

    def test_numeric_x_with_null_rows_still_renders(self) -> None:
        """A value column mixing real numbers with NULLs is sparse real-world
        data, not a data-shape error — it must still render."""
        data = [
            {"value": "A", "count": 100},
            {"value": "B", "count": None},
            {"value": "C", "count": 50},
        ]

        result = render_chart_result(
            {"type": "spark_bar", "x": "count", "y": "value"}, data
        )

        assert result.chart_errors == []
        assert result.output.startswith("<svg")
        assert "<rect" in result.output

    def test_typoed_x_column_reports_not_found_not_a_swap(self) -> None:
        """A misspelled x column must say the column is absent and list what the
        query returned, NOT tell the author to swap x and y: that is the wrong fix
        for what is really a typo."""
        result = render_chart_result(
            {"type": "spark_bar", "x": "revenu", "y": "category"},
            [
                {"category": "A", "revenue": 100},
                {"category": "B", "revenue": 50},
            ],
        )

        [error] = result.chart_errors
        assert error.code == ERR_CHART_COLUMN_NOT_IN_RESULT.code
        assert "revenu" in error.message
        assert "category" in error.message and "revenue" in error.message
        assert "swap" not in error.message.lower()

    def test_unset_x_with_no_numeric_column_raises_chart_data_error(self) -> None:
        """No authored x and no numeric column anywhere in the data leaves
        auto-detection with no magnitude field — there is no legitimate
        spark_bar with no magnitude field, so this must be an error, not a
        silently painted zero-value bar per row."""
        codes = _codes(
            {"type": "spark_bar"},
            [
                {"product": "Widget", "region": "US"},
                {"product": "Gadget", "region": "EU"},
            ],
        )

        assert ERR_SPARK_BAR_VALUE_NOT_NUMERIC.code in codes


class TestSparkBarFieldAutoDetection:
    """Tests for automatic field detection."""

    def test_spark_bar_auto_detect_fields(self) -> None:
        """Fields are auto-detected when not specified."""
        data = [
            {"category": "A", "count": 100},
            {"category": "B", "count": 50},
        ]

        svg = render_chart_svg({"type": "spark_bar"}, data)

        assert svg.startswith("<svg")
        # Should still render bars
        assert "<rect" in svg


class TestSparkBarCountFormatting:
    """Tests for count/frequency formatting."""

    def test_spark_bar_integer_counts(self) -> None:
        """Integer counts are displayed without decimal."""
        svg = render_chart_svg(
            {"type": "spark_bar", "x": "frequency", "y": "value"},
            [{"value": "A", "frequency": 1000}],
        )

        # Should format with thousands separator
        assert "1,000" in svg

    def test_spark_bar_float_counts(self) -> None:
        """Float counts are displayed with one decimal."""
        svg = render_chart_svg(
            {"type": "spark_bar", "x": "frequency", "y": "value"},
            [{"value": "A", "frequency": 75.5}],
        )

        assert "75.5" in svg


class TestSparkBarDarkTheme:
    """Tests for spark bar dark theme rendering."""

    def test_dark_theme_preserves_bars(self) -> None:
        """Dark theme still renders bars and labels."""
        data = [
            {"label": "X", "count": 100},
            {"label": "Y", "count": 50},
        ]

        svg = render_chart_svg(
            {"type": "spark_bar", "x": "count", "y": "label"},
            data,
            board={"theme": "neon"},
        )

        assert "<rect" in svg
        assert "X" in svg
        assert "Y" in svg


class TestSparkBarProfilerStates:
    """Tests for profiler-specific data states: normal, skewed, missing-heavy."""

    _CHART = {"type": "spark_bar", "x": "frequency", "y": "value"}

    def test_normal_distribution(self) -> None:
        """Normal distribution renders balanced bars."""
        data = [
            {"value": "A", "frequency": 100},
            {"value": "B", "frequency": 90},
            {"value": "C", "frequency": 80},
            {"value": "D", "frequency": 70},
            {"value": "E", "frequency": 60},
        ]

        svg = render_chart_svg(self._CHART, data)

        assert svg.startswith("<svg")
        # All labels present
        for label in ("A", "B", "C", "D", "E"):
            assert label in svg
        # All bars rendered (bg rect + fill rect per bar = 10 rects)
        assert len(_rects(svg)) == 10  # 5 bg + 5 fill

    def test_skewed_distribution(self) -> None:
        """Skewed distribution: one dominant value, rest tiny."""
        data = [
            {"value": "dominant", "frequency": 10000},
            {"value": "rare_a", "frequency": 5},
            {"value": "rare_b", "frequency": 2},
            {"value": "rare_c", "frequency": 1},
        ]

        svg = render_chart_svg(self._CHART, data)

        assert svg.startswith("<svg")
        assert "dominant" in svg
        assert "10,000" in svg
        # Small bars should still render (even if very narrow)
        assert "rare_a" in svg
        assert "rare_c" in svg

    def test_missing_heavy_data(self) -> None:
        """Missing-heavy: column with high null percentage shows in spark bar."""
        data = [
            {"value": "(null)", "count": 950},
            {"value": "valid_a", "count": 30},
            {"value": "valid_b", "count": 20},
        ]

        svg = render_chart_svg({"type": "spark_bar", "x": "count", "y": "value"}, data)

        assert svg.startswith("<svg")
        assert "(null)" in svg
        assert "950" in svg
        assert "valid_a" in svg

    def test_single_category(self) -> None:
        """Single category renders one bar correctly."""
        svg = render_chart_svg(
            {"type": "spark_bar", "x": "count", "y": "value"},
            [{"value": "only_value", "count": 500}],
        )

        assert svg.startswith("<svg")
        assert "only_value" in svg
        assert "500" in svg

    def test_settings_override_no_labels(self) -> None:
        """Style can hide labels for ultra-compact mode."""
        data = [
            {"value": "A", "count": 100},
            {"value": "B", "count": 50},
        ]

        svg = render_chart_svg(
            {
                "type": "spark_bar",
                "x": "count",
                "y": "value",
                "style": {"label": {"visible": False}, "count": {"visible": False}},
            },
            data,
        )

        assert svg.startswith("<svg")
        # Labels should not appear as text elements (only in data)
        assert ">A<" not in svg
        assert ">B<" not in svg

    def test_settings_override_bar_color(self) -> None:
        """Custom bar color via style."""
        svg = render_chart_svg(
            {
                "type": "spark_bar",
                "x": "count",
                "y": "value",
                "style": {"bar": {"color": "#ef4444"}},
            },
            [{"value": "A", "count": 100}],
        )

        assert "#ef4444" in svg


def test_spark_bar_subtitle_font_size_reads_directly_from_theme() -> None:
    """subtitle.font.size propagates into SparkBar SVG verbatim — no delta/floor math."""
    distinctive_size = 19.0

    svg = render_chart_svg(
        {
            "type": "spark_bar",
            "x": "count",
            "y": "label",
            "title": "Distribution",
            "subtitle": "Test subtitle",
            "style": {"subtitle": {"font": {"size": distinctive_size}}},
        },
        [{"label": "A", "count": 100}],
    )

    assert f'font-size="{distinctive_size:g}"' in svg, (
        f"Expected subtitle font-size={distinctive_size} verbatim in SparkBar SVG"
    )


class TestSparkBarOnABoard:
    """A spark bar finds the columns it does not name, so a board naming one
    channel or none draws it."""

    @pytest.mark.parametrize(
        ("channels", "columns", "values", "label"),
        [
            ("    y: month_label\n", ["month_label", "revenue"], [["Jan", 3]], "Jan"),
            ("", ["revenue"], [[3], [5]], "Item 1"),
            ("", ["month_label", "revenue", "orders"], [["Jan", 3, 4]], "Jan"),
        ],
        ids=["y-only", "one-column", "three-columns"],
    )
    def test_a_spark_bar_naming_part_of_its_channels_draws(
        self, channels: str, columns: list[str], values: list[list[object]], label: str
    ) -> None:
        board = (
            "queries:\n"
            f"  q:\n    columns: {json.dumps(columns)}\n"
            f"    values: {json.dumps(values)}\n"
            "charts:\n"
            f"  s:\n    type: spark_bar\n    query: q\n{channels}"
            "rows:\n  - s\n"
        )
        result = render_board_svg_result(board)
        assert result.chart_errors == []
        assert label in result.output
