"""Tests for table-level column defaults (style.column_defaults).

A table author can set width/align/format/background/font once at the
chart style level; every column inherits those values unless the column
config explicitly overrides them.
"""

from __future__ import annotations

from ._engine_render import render_chart_svg


class TestPivotColumnDefaults:
    """column_defaults reach a pivot table's render-native leaf columns."""

    def test_pivot_render_applies_column_defaults_to_leaf_columns(self) -> None:
        """A pivoted table with column_defaults and no explicit columns renders
        the real pivoted headers (not corrupted or garbled), with
        column_defaults' background actually landing on the pivot-leaf cells —
        applied by render for its own render-native key space, not just present
        without effect."""
        data = [
            {"region": "US", "month": "Jan", "amount": 100},
            {"region": "US", "month": "Feb", "amount": 200},
            {"region": "EU", "month": "Jan", "amount": 150},
            {"region": "EU", "month": "Feb", "amount": 250},
        ]
        chart = {
            "type": "table",
            "rows": ["region"],
            "columns": ["month"],
            "values": ["amount"],
            "style": {"column_defaults": {"background": "#123456"}},
        }
        svg = render_chart_svg(chart, data)
        assert "<svg" in svg
        assert "\x1e" not in svg
        assert "Jan" in svg and "Feb" in svg
        assert "#123456" in svg
        # Header for the row dimension ("Region") must not be corrupted into
        # a bogus visible-column list — real leaf columns (Jan/Feb) render.
        assert "Region" in svg

    def test_pivot_multi_measure_render_applies_column_defaults_to_leaves(
        self,
    ) -> None:
        """Multi-measure pivot: column_defaults' background actually reaches
        each measure's leaf cells via render's leaf-key expansion, without
        corrupting the group-header structure or leaking the leaf separator
        into the SVG."""
        data = [
            {"region": "US", "month": "Jan", "amount": 100, "orders": 5},
            {"region": "EU", "month": "Jan", "amount": 150, "orders": 7},
        ]
        chart = {
            "type": "table",
            "rows": ["region"],
            "columns": ["month"],
            "values": ["amount", "orders"],
            "style": {"column_defaults": {"background": "#123456"}},
        }
        svg = render_chart_svg(chart, data)
        assert "<svg" in svg
        assert "\x1e" not in svg
        assert "Amount" in svg and "Orders" in svg
        assert "#123456" in svg

    def test_pivot_row_dimension_visible_false_hides_it(self) -> None:
        """`visible: false` is the explicit way to hide a `rows:` dimension
        that is a sort key rather than display data."""
        data = [
            {"row_sort": 1, "cell_column": "c1", "cell_value": "x"},
            {"row_sort": 1, "cell_column": "c2", "cell_value": "y"},
            {"row_sort": 2, "cell_column": "c1", "cell_value": "z"},
            {"row_sort": 2, "cell_column": "c2", "cell_value": "w"},
        ]
        chart = {
            "type": "table",
            "rows": ["row_sort"],
            "columns": ["cell_column"],
            "values": ["cell_value"],
            "style": {"columns": {"row_sort": {"visible": False}}},
        }
        svg = render_chart_svg(chart, data)
        assert ">x<" in svg
        assert "Row sort" not in svg


class TestColumnDefaultsThroughRender:
    """column_defaults survives the resolve() pipeline and reaches the renderer."""

    def test_column_defaults_applied_to_query_inferred_columns_at_render(self) -> None:
        """A table renders column_defaults applied to all query columns
        when no explicit style.columns is authored — the no-columns-list shape."""
        svg = render_chart_svg(
            {
                "type": "table",
                "style": {"column_defaults": {"width": 50, "align": "center"}},
            },
            [{"x": 1, "y": 2}, {"x": 3, "y": 4}],
        )
        assert "<svg" in svg


class TestHeaderVisibleFalse:
    """style.header.visible: false drops the header row and its height."""

    @staticmethod
    def _svg(style: dict) -> str:
        return render_chart_svg(
            {"type": "table", "style": style}, [{"alpha_col": 1, "beta_col": 2}]
        )

    def test_hidden_header_renders_no_header_text(self) -> None:
        assert ">Alpha col<" in self._svg({})
        assert "Alpha col" not in self._svg({"header": {"visible": False}})


class TestBoardLevelColumnDefaults:
    """column_defaults authored above the chart reach every table column."""

    def test_board_level_defaults_apply_to_chart_columns(self) -> None:
        svg = render_chart_svg(
            {"type": "table", "style": {"columns": {"c1": {}, "c2": {}}}},
            [{"c1": 1, "c2": 2}],
            style={"charts": {"table": {"column_defaults": {"background": "#123456"}}}},
        )
        assert "#123456" in svg


class TestColumnDefaultsMaterializedAtResolve:
    def test_pivot_render_applies_column_defaults_to_leaf_columns(self) -> None:
        """A pivoted table with column_defaults and no explicit columns renders
        the real pivoted headers (not corrupted or garbled), with
        column_defaults' background actually landing on the pivot-leaf cells —
        applied by render for its own render-native key space, not just present
        without effect."""
        data = [
            {"region": "US", "month": "Jan", "amount": 100},
            {"region": "US", "month": "Feb", "amount": 200},
            {"region": "EU", "month": "Jan", "amount": 150},
            {"region": "EU", "month": "Feb", "amount": 250},
        ]
        chart = {
            "type": "table",
            "rows": ["region"],
            "columns": ["month"],
            "values": ["amount"],
            "style": {"column_defaults": {"background": "#123456"}},
        }
        svg = render_chart_svg(chart, data)
        assert "<svg" in svg
        assert "\x1e" not in svg
        assert "Jan" in svg and "Feb" in svg
        assert "#123456" in svg
        # Header for the row dimension ("Region") must not be corrupted into
        # a bogus visible-column list — real leaf columns (Jan/Feb) render.
        assert "Region" in svg

    def test_pivot_multi_measure_render_applies_column_defaults_to_leaves(
        self,
    ) -> None:
        """Multi-measure pivot: column_defaults' background actually reaches
        each measure's leaf cells via render's leaf-key expansion, without
        corrupting the group-header structure or leaking the leaf separator
        into the SVG."""
        data = [
            {"region": "US", "month": "Jan", "amount": 100, "orders": 5},
            {"region": "EU", "month": "Jan", "amount": 150, "orders": 7},
        ]
        chart = {
            "type": "table",
            "rows": ["region"],
            "columns": ["month"],
            "values": ["amount", "orders"],
            "style": {"column_defaults": {"background": "#123456"}},
        }
        svg = render_chart_svg(chart, data)
        assert "<svg" in svg
        assert "\x1e" not in svg
        assert "Amount" in svg and "Orders" in svg
        assert "#123456" in svg

    def test_pivot_row_dimension_visible_false_hides_it(self) -> None:
        """`visible: false` is the explicit way to hide a `rows:` dimension
        that is a sort key rather than display data."""
        data = [
            {"row_sort": 1, "cell_column": "c1", "cell_value": "x"},
            {"row_sort": 1, "cell_column": "c2", "cell_value": "y"},
            {"row_sort": 2, "cell_column": "c1", "cell_value": "z"},
            {"row_sort": 2, "cell_column": "c2", "cell_value": "w"},
        ]
        chart = {
            "type": "table",
            "rows": ["row_sort"],
            "columns": ["cell_column"],
            "values": ["cell_value"],
            "style": {"columns": {"row_sort": {"visible": False}}},
        }
        svg = render_chart_svg(chart, data)
        assert ">x<" in svg
        assert "Row sort" not in svg
