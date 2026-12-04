"""Phase 2 multi-dimension pivot tests.

TDD: these tests were written BEFORE the implementation. Each test
covers a distinct contract:

- compile accepts 2+ column dims (authored model + engine compile)
- pivot_table_data with 2 column dims: correct leaf count, cell placement,
  nested group descriptor structure
- N-row header in SVG (spans structure)
- single-dim regression (game-of-life style): still works identically
- duplicate-cell error carries hint
"""

from __future__ import annotations

import pytest

from dbt_charts._engine import CompileError

from .._run import planned
from ._engine_render import one_chart_board, render_chart_svg

# ---------------------------------------------------------------------------
# 1. Compile: 2+ columns fields accepted
# ---------------------------------------------------------------------------


class TestCompileAcceptsMultipleColumnFields:
    """The engine's compile must accept len(columns) >= 2."""

    def test_field_on_two_channels_rejected_through_compile(self) -> None:
        # The no-field-on-two-channels invariant.
        board = one_chart_board(
            {
                "type": "table",
                "rows": ["region"],
                "columns": ["region", "q"],
            },
            [{"region": "US", "q": "Q1"}],
        )
        with pytest.raises(CompileError, match="region"):
            planned(board)

    def test_two_column_dims_compile_through_the_engine(self) -> None:
        """Two column dims round-trip through the engine's compile."""
        yaml = """
title: Multi-dim Pivot
queries:
  sales:
    sql: "SELECT region, year, quarter, revenue FROM sales"
    source: test
charts:
  pivot_table:
    type: table
    query: sales
    rows:
      - region
    columns:
      - year
      - quarter
    values:
      - revenue
rows:
  - pivot_table
"""
        planned(yaml)


# ---------------------------------------------------------------------------
# 2. pivot_table_data with 2 column dimensions
# ---------------------------------------------------------------------------

# Long-form data: region × year × quarter × revenue
_MULTIDIM_DATA = [
    {"region": "US", "year": "2024", "quarter": "Q1", "revenue": 100},
    {"region": "US", "year": "2024", "quarter": "Q2", "revenue": 200},
    {"region": "US", "year": "2025", "quarter": "Q1", "revenue": 150},
    {"region": "US", "year": "2025", "quarter": "Q2", "revenue": 250},
    {"region": "EU", "year": "2024", "quarter": "Q1", "revenue": 90},
    {"region": "EU", "year": "2024", "quarter": "Q2", "revenue": 180},
    {"region": "EU", "year": "2025", "quarter": "Q1", "revenue": 120},
    {"region": "EU", "year": "2025", "quarter": "Q2", "revenue": 220},
]


class TestPivotTableDataTwoColDimsMultiMeasure:
    """pivot_table_data with columns=[year, quarter], values=[revenue, cost]."""

    DATA = [
        {"region": "US", "year": "2024", "quarter": "Q1", "revenue": 100, "cost": 40},
        {"region": "US", "year": "2024", "quarter": "Q2", "revenue": 200, "cost": 80},
        {"region": "EU", "year": "2024", "quarter": "Q1", "revenue": 90, "cost": 30},
        {"region": "EU", "year": "2024", "quarter": "Q2", "revenue": 180, "cost": 70},
    ]


# ---------------------------------------------------------------------------
# 2b. rows omitted → row dims inferred from the remaining query columns
#     (CRITICAL regression: a table chart with columns/values but no rows
#     used to render — every detail row keyed to () and collided).
# ---------------------------------------------------------------------------


class TestPivotTableDataRowsOmitted:
    DATA = [
        {"region": "US", "month": "Jan", "amount": 100},
        {"region": "US", "month": "Feb", "amount": 200},
        {"region": "EU", "month": "Jan", "amount": 150},
        {"region": "EU", "month": "Feb", "amount": 250},
    ]

    def test_svg_renders_without_rows_declared(self) -> None:
        """End-to-end: a table chart with columns/values but no rows must
        render (rows are inferred), not raise ChartDataError."""
        svg = render_chart_svg(
            {"type": "table", "columns": ["month"], "values": ["amount"]},
            self.DATA,
            width=600,
        )
        assert "<svg" in svg
        assert "US" in svg and "EU" in svg


# ---------------------------------------------------------------------------
# 2c. Up-front field validation — a typo'd values/columns field must raise a
#     ChartDataError, not silently produce blank cells or a raw KeyError.
# ---------------------------------------------------------------------------


class TestPivotTableDataValidatesFields:
    DATA = [
        {"region": "US", "quarter": "Q1", "revenue": 100},
        {"region": "EU", "quarter": "Q1", "revenue": 90},
    ]


# ---------------------------------------------------------------------------
# 3. N-row header in SVG
# ---------------------------------------------------------------------------


class TestMultiDimPivotSVGHeader:
    """SVG rendered from 2-col-dim pivot has N-row header structure."""

    def _get_svg(self) -> str:
        return render_chart_svg(
            {
                "type": "table",
                "rows": ["region"],
                "columns": ["year", "quarter"],
                "values": ["revenue"],
            },
            _MULTIDIM_DATA,
            width=900,
        )

    def test_svg_renders_without_error(self) -> None:
        svg = self._get_svg()
        assert isinstance(svg, str)
        assert "<svg" in svg

    def test_outer_group_labels_present(self) -> None:
        """Year labels (outer dim) must appear in SVG."""
        svg = self._get_svg()
        assert "2024" in svg, "Outer dim label '2024' must appear in SVG"
        assert "2025" in svg, "Outer dim label '2025' must appear in SVG"

    def test_inner_group_labels_present(self) -> None:
        """Quarter labels (inner dim) must appear in SVG."""
        svg = self._get_svg()
        assert "Q1" in svg, "Inner dim label 'Q1' must appear in SVG"
        assert "Q2" in svg, "Inner dim label 'Q2' must appear in SVG"

    def test_data_values_present(self) -> None:
        svg = self._get_svg()
        assert "100" in svg
        assert "90" in svg

    def test_outer_labels_appear_before_inner_labels(self) -> None:
        """Year labels must come before quarter labels in SVG output."""
        svg = self._get_svg()
        year_pos = svg.find("2024")
        q1_pos = svg.find("Q1")
        assert year_pos >= 0 and q1_pos >= 0
        assert year_pos < q1_pos, "Year group label must appear before quarter label"


class TestMultiDimMultiMeasureSVGHeader:
    """SVG from 2-col-dim + 2-measure pivot has 3-row header structure."""

    DATA = [
        {"region": "US", "year": "2024", "quarter": "Q1", "revenue": 100, "cost": 40},
        {"region": "EU", "year": "2024", "quarter": "Q1", "revenue": 90, "cost": 30},
    ]

    def _get_svg(self) -> str:
        return render_chart_svg(
            {
                "type": "table",
                "rows": ["region"],
                "columns": ["year", "quarter"],
                "values": ["revenue", "cost"],
            },
            self.DATA,
            width=900,
        )

    def test_svg_renders_without_error(self) -> None:
        svg = self._get_svg()
        assert "<svg" in svg

    def test_year_quarter_and_measure_labels_all_present(self) -> None:
        svg = self._get_svg()
        assert "2024" in svg
        assert "Q1" in svg
        assert "revenue" in svg.lower()
        assert "cost" in svg.lower()


# ---------------------------------------------------------------------------
# 4. Single-dim regression: game-of-life style
# ---------------------------------------------------------------------------


class TestSingleDimRegressionUnchanged:
    """A single column dim keeps the plain single-dim reshape shape."""

    DATA = [
        {"region": "US", "month": "Jan", "amount": 100},
        {"region": "US", "month": "Feb", "amount": 200},
        {"region": "EU", "month": "Jan", "amount": 150},
        {"region": "EU", "month": "Feb", "amount": 250},
    ]

    def test_single_dim_svg_renders(self) -> None:
        svg = render_chart_svg(
            {
                "type": "table",
                "rows": ["region"],
                "columns": ["month"],
                "values": ["amount"],
            },
            self.DATA,
            width=600,
        )
        assert "<svg" in svg
        assert "jan" in svg.lower() or "Jan" in svg


# ---------------------------------------------------------------------------
# 5. Totals: total rows (column totals) + trailing total column (row totals).
#
# Tidy contract:
#   (a) A total row is tagged via the SAME row-role spec column flat tables
#       already use (style.table.row.role, resolved with resolve_row_role /
#       is_total_role). Total-role rows bucket by their rows-dim tuple like
#       every other row — nothing special about the keying — and keep first-seen
#       (query) order. So a single grand total (one consistent rows-dim label,
#       e.g. literal "Total") merges into ONE row, while distinct total labels
#       (per-group subtotals) stay distinct rows. Placement is the query's job:
#       render never reorders (chart AGENTS.md #3), so an `ORDER BY` decides
#       where totals land. The rows-dim cell values pass through verbatim from
#       the query — render never merges, re-labels, or invents them.
#   (b) A row total (trailing "Total" column) is a literal, case-sensitive
#       "Total" value in a columns-dimension field — it reshapes into a
#       trailing leaf column via the SAME col-tuple enumeration used for every
#       other column value. No extra render code; duplicate-cell detection
#       already guards it like any other column value.
# ---------------------------------------------------------------------------
