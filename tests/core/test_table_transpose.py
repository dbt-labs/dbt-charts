"""Tests for style.table.transpose — (label, value) row pivot for N-measure tables.

When transpose=True, a table pivots a single wide data row into N
(label, value) rows — one per column. Raises ChartDataError when data has
more than one row.
"""

from __future__ import annotations

from ._engine_render import render_chart_result, render_chart_svg

_TRANSPOSED = {"type": "table", "style": {"transpose": True}}


class TestTableTransposeRender:
    """A transposed table pivots a single row to N (label, value) rows."""

    def test_transpose_renders_n_data_rows(self):
        """3-column single-row query renders as 3 (label, value) rows.

        The pivoted table always has "Metric" and "Value" column headers —
        these are only present when transpose fires, not in a normal 1-row render.
        """
        data = [{"col_a": 10, "col_b": 20, "col_c": 30}]
        svg = render_chart_svg(_TRANSPOSED, data, width=400.0)
        # Transposed output: header row shows "Metric" / "Value" (not the original
        # column keys). A normal 1-row render would show col_a/col_b/col_c headers.
        assert "Metric" in svg, (
            f"Transposed SVG must have 'Metric' header; got: {svg[:400]}"
        )
        assert "Value" in svg, (
            f"Transposed SVG must have 'Value' header; got: {svg[:400]}"
        )
        # slug_to_text("col_a") → "Col a". In the transposed output these appear as
        # __metric__ data-cell values; in a normal render they would be column headers.
        # The "Metric"/"Value" header combo uniquely identifies the transposed shape.
        assert "Col a" in svg and "Col b" in svg and "Col c" in svg, (
            f"Expected slug labels as metric-column data cells, got: {svg[:400]}"
        )

    def test_transpose_renders_label_column_from_column_config(self):
        """Columns with style.columns.<col>.label use the label, not the column key."""
        data = [{"dollars_used": 1500.0, "dollars_balance": 3000}]
        chart = {
            "type": "table",
            "style": {
                "transpose": True,
                "columns": {
                    "dollars_used": {"label": "Dollars Used"},
                    "dollars_balance": {"label": "Dollars Balance"},
                },
            },
        }
        svg = render_chart_svg(chart, data, width=400.0)
        assert "Dollars Used" in svg, "Expected label 'Dollars Used' in SVG"
        assert "Dollars Balance" in svg, "Expected label 'Dollars Balance' in SVG"

    def test_transpose_with_column_defaults_styles_output_columns(self):
        """column_defaults' presentation fields (background here)
        reach the two synthetic __metric__/__value__ output columns too —
        the engine applies column_defaults to them directly, since they are its
        own render-native key space."""
        chart = {
            "type": "table",
            "style": {
                "transpose": True,
                "column_defaults": {"background": "#ff00ff"},
            },
        }
        svg = render_chart_svg(chart, [{"a": 1, "b": 2}], width=400.0)
        assert "#ff00ff" in svg
        assert "Metric" in svg and "Value" in svg

    def test_transpose_multirow_raises_chart_data_error(self):
        """transpose=True with >1 data rows is a chart error."""
        data = [
            {"col_a": 10, "col_b": 20},
            {"col_a": 11, "col_b": 21},
        ]
        result = render_chart_result(_TRANSPOSED, data, width=400.0)
        assert any("transpose" in e.message for e in result.chart_errors)

    def test_transpose_column_count_matches_row_count(self):
        """10-column single-row query renders exactly 10 (label, value) rows.

        The pivoted SVG must emit 10 metric-label cells in the __metric__ column.
        We count occurrences of "Dollars Used", "Dollars Balance", etc. as a proxy
        for row count — each slug label appears exactly once in the pivoted output.
        The "Metric"/"Value" headers are also present because transpose fired.
        """
        import re

        data = [
            {
                "dollars_used": 1500.0,
                "dollars_balance": 3000.0,
                "credits_used": 50,
                "credits_balance": 200,
                "storage_used": 100,
                "storage_balance": 400,
                "compute_hours": 12,
                "active_users": 25,
                "api_calls": 900,
                "subscription_months": 6,
            }
        ]
        svg = render_chart_svg(_TRANSPOSED, data, width=400.0)
        # Transposed output: "Metric" / "Value" header labels distinguish it from a
        # normal 1-row render that would show the 10 original column keys as headers.
        assert "Metric" in svg, (
            f"Transposed SVG must have 'Metric' header; got: {svg[:300]}"
        )
        assert "Value" in svg, (
            f"Transposed SVG must have 'Value' header; got: {svg[:300]}"
        )

        # Each original column becomes one metric row. Count slug-label occurrences;
        # each should appear exactly once in the __metric__ column cells.
        # slug_to_text is sentence case: "Dollars used", not "Dollars Used".
        expected_labels = [
            "Dollars used",
            "Dollars balance",
            "Credits used",
            "Credits balance",
            "Storage used",
            "Storage balance",
            "Compute hours",
            "Active users",
            "API calls",
            "Subscription months",
        ]
        for lbl in expected_labels:
            count = len(re.findall(re.escape(lbl), svg))
            assert count == 1, (
                f"Expected label {lbl!r} exactly once in transposed SVG, got {count}"
            )

        # Values use the theme SI default: 1500 -> "1.5K", 3000 -> "3K".
        assert "1.5K" in svg, f"Expected '1.5K' in SVG but got: {svg[:300]}"
        assert "3K" in svg, f"Expected '3K' in SVG but got: {svg[:300]}"
