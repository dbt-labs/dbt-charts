"""Regression tests: table columns wired onto the shared-scale ruler machinery.

An SI/compact-formatted table column (`number`, or any inline `~s`
spec) picks a single shared magnitude across its rows -- like an axis
ruler's tick ladder -- instead of each row picking its own suffix
independently. See
tasks/workstreams/graph-library/tasks/wire-table-columns-onto-the-shared-scale-ruler-machinery-for-si-compact-formats.md.
"""

from __future__ import annotations

from dbt_charts.core.format_value import format_kpi_parts

from ._engine_render import render_chart_svg


class TestFormatKpiParts:
    def test_si_split_for_millions(self) -> None:
        prefix, number_str, suffix = format_kpi_parts(
            3_500_000, ".3~s", default_number=True
        )
        assert (prefix, number_str, suffix) == ("", "3.5", "M")


class TestSharedScaleAnchorsRender:
    """Full render-path regression: under `symbol_mode: anchors` only the
    currency/prefix symbol anchors; a shared_scale column prints its magnitude
    suffix on every nonzero row, since a missing `K` changes the value a
    thousandfold.
    """

    def test_anchor_mode_shared_scale_repeats_suffix_on_every_row(self) -> None:
        # Three million-range rows sharing tier M (ANCHOR mode: extreme
        # 12,000,000 / 1e6 = 12.0, only 2 integer digits).
        data = [
            {"revenue": 3_500_000.0},
            {"revenue": 4_200_000.0},
            {"revenue": 12_000_000.0},
        ]
        svg = render_chart_svg(
            {"type": "table", "style": {"symbol_mode": "anchors"}}, data, width=400
        )

        assert svg.count(">M</tspan>") == 3, (
            "Every row keeps its magnitude suffix under anchors + a "
            f"resolved ANCHOR-mode shared_scale; got: {svg}"
        )
        # The numbers themselves must be the correctly-scaled digits, not
        # truncated by the precision-inversion bug (3.5 would render "4").
        # Substring, not an exact tspan boundary: decimal_pad_table appends
        # invisible figure-space padding after the visible digits so mixed
        # decimal depths still align.
        assert "3.5" in svg
        assert "4.2" in svg
        assert ">12" in svg

    def test_unformatted_column_that_outgrew_its_tier_falls_back_to_exact_digits(
        self,
    ) -> None:
        data = [
            {"revenue": 3_500_000.0},
            {"revenue": 4_200_000.0},
            {"revenue": 1_234_000_000.0},
        ]
        svg = render_chart_svg(
            {"type": "table", "style": {"symbol_mode": "anchors"}}, data, width=400
        )

        # No shared "m" scale: an unformatted column whose rows would print
        # mixed units falls back to exact digits.
        assert ">m</tspan>" not in svg
        assert ">1,234,000,000<" in svg

    def test_symbol_mode_all_keeps_suffix_on_every_row_even_in_anchor_mode(
        self,
    ) -> None:
        """`symbol_mode: all` predates shared_scale and means "show the full
        formatted value on every row" -- an ANCHOR-mode shared_scale must not
        suppress the magnitude suffix under `all` the way it does under
        `anchors`, or `all` would silently stop meaning "every row" for a
        column that happens to share a magnitude.
        """
        data = [
            {"revenue": 3_500_000.0},
            {"revenue": 4_200_000.0},
            {"revenue": 12_000_000.0},
        ]
        svg = render_chart_svg(
            {"type": "table", "style": {"symbol_mode": "all"}}, data, width=400
        )

        assert svg.count(">M</tspan>") == 3, (
            "Every row should keep its magnitude suffix under symbol_mode: "
            f"all, even for an ANCHOR-mode shared_scale; got: {svg}"
        )

    def test_zero_first_row_carries_no_magnitude_but_the_rest_do(self) -> None:
        """A zero never carries a magnitude suffix; every nonzero row does."""
        data = [
            {"revenue": 0},
            {"revenue": 3_500_000.0},
            {"revenue": 4_200_000.0},
            {"revenue": 12_000_000.0},
        ]
        svg = render_chart_svg(
            {"type": "table", "style": {"symbol_mode": "anchors"}}, data, width=400
        )

        assert svg.count(">M</tspan>") == 3, (
            f"Every nonzero row carries the magnitude suffix; got: {svg}"
        )
