"""Tests for chart type mappings and special chart handling.

Tests the dbt_charts.core.render.vega_lite module for generating
Vega-Lite specifications for all supported chart types.
"""

import pytest

from dbt_charts._engine import CompileError

from .._run import planned
from ._engine_render import render_chart_svg


def _chart_board(chart_type: str) -> str:
    return f"""\
queries:
  q:
    type: values
    rows:
      - {{x_field: 1, y_field: 2}}
charts:
  c1:
    type: {chart_type}
    query: q
    x: x_field
    y: y_field
rows:
  - c1
"""


class TestChartTypeMappings:
    """Tests that chart types map to correct Vega-Lite marks."""

    @pytest.mark.parametrize(
        "chart_type",
        [
            # Raw VL mark types — not in AuthoredChart union
            "circle",
            "square",
            "tick",
            "rule",
            "trail",
            "rect",
            "arc",
            # Composite VL marks — not in AuthoredChart union
            "boxplot",
            "errorbar",
            "errorband",
        ],
    )
    def test_non_authorable_types_rejected_at_compile(self, chart_type: str) -> None:
        """Non-authorable VL mark types are rejected at the compile boundary.

        These raw/composite VL marks are not in the AuthoredChart union, so the
        engine's compile refuses them before any render code runs — the guarantee lives
        at the compile boundary, not a render-time guard.
        """
        with pytest.raises(
            CompileError, match=rf"charts\.c1\.type.*got: '{chart_type}'"
        ):
            planned(_chart_board(chart_type))


class TestRemovedTextChartType:
    """Regression: type: text is not a supported chart type at any level."""

    def test_type_text_raises_compile_error(self) -> None:
        with pytest.raises(CompileError, match=r"charts\.c1\.type.*got: 'text'"):
            planned(_chart_board("text"))


class TestTableChart:
    """Tests for table chart SVG generation."""

    def test_table_renders_svg(self) -> None:
        data = [
            {"name": "Alice", "score": 95},
            {"name": "Bob", "score": 87},
            {"name": "Charlie", "score": 92},
        ]
        svg = render_chart_svg(
            {"type": "table", "title": "Test Table"}, data, width=600
        )

        assert svg.startswith("<svg")
        assert 'xmlns="http://www.w3.org/2000/svg"' in svg
        assert "Test Table" in svg
        assert "Alice" in svg
        assert "95" in svg

    def test_table_with_empty_data(self) -> None:
        svg = render_chart_svg(
            {"type": "table", "title": "Empty Table"},
            [],
            width=400,
            board={
                "queries": {
                    "q": {"type": "values", "columns": ["name", "score"], "values": []}
                }
            },
        )
        assert svg.startswith("<svg")
        assert ">No results<" in svg

    def test_table_number_formatting(self) -> None:
        data = [{"count": 1234567, "amount": 9876.54}]
        svg = render_chart_svg({"type": "table"}, data, width=400)
        # An integer column prints whole; other numerics with no explicit
        # format use the theme SI default (.3~s): 9876.54 -> "9.88" + "K".
        assert "1,234,567" in svg
        assert ">9.88</tspan>" in svg

    def test_table_scrolls_rows_by_default(self) -> None:
        data = [{"id": i, "value": i * 10} for i in range(50)]
        svg = render_chart_svg({"type": "table"}, data, width=400)
        # The default scrolls every row under a pinned header: a pager whose pages are viewports.
        assert "dbt-table-scroll" in svg
        assert 'data-dbt-scroll-range="50"' in svg
        assert 'data-dbt-scroll-pager="1"' in svg
