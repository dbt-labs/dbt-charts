"""Regression tests for decimal-point alignment under text-anchor:end.

PR #7185 made every house-format quantitative axis text-anchor:end and removed
the old per-character digit-field padding. That left fractional-tail trimming
(trim=True in d3 format) as the only misalignment source: a ladder of
1/1.5/2/2.5 formats as "1"/"1.5"/"2"/"2.5" (different lengths), so "2"'s
digit lands under the "5" of "2.5", not its "2".

This file pins the fix: decimal_reservation_pad + compose_decimal_units compose
measured padding units, and both the axis (quantitative_tick_labels) and table
(_compute_lane_positions + row render) apply them so every value in a
trimmed-decimal column has equal rendered advance.
"""

from __future__ import annotations

# ---------------------------------------------------------------------------
# decimal_reservation_pad unit tests
# ---------------------------------------------------------------------------


# ---------------------------------------------------------------------------
# compose_decimal_units tests
# ---------------------------------------------------------------------------


# ---------------------------------------------------------------------------
# Axis side: quantitative_tick_labels decimal alignment
# ---------------------------------------------------------------------------


class TestAxisDecimalAlignment:
    """quantitative_tick_labels must return visually equal-width label strings
    when the ladder mixes whole and decimal values under a trim=True spec.

    The RESERVATION_GUARD (U+200B zero-width space) is always appended by
    compose_suffix_reservation, so character counts CANNOT be compared for
    equality -- the padding uses measured Unicode spaces whose combined advance
    matches the original character's advance, not whose character count matches.
    All assertions here use measured visual widths.
    """

    # Sub-pixel tolerance for measured-width equality assertions.
    # Matches _SUBPIXEL_RESIDUAL_TOLERANCE_EM from font_measure.py (0.05em at
    # 12px = 0.6px) -- a looser bound for composite compositions.
    _TOLERANCE_PX = 0.6

    def _measure(self, labels: list[str], size: float = 12.0) -> list[float]:
        # The decimal units are composed from dbt Sans Tabular (via
        # compose_decimal_units), so we must measure with the same font
        # to verify alignment. numeric=True resolves to dbt Sans Tabular.
        from dbt_charts.core.font_measure import get_font_measurer
        from dbt_charts.core.fonts import DBT_SANS_TABULAR_FONT_FAMILY

        measurer = get_font_measurer(DBT_SANS_TABULAR_FONT_FAMILY, numeric=True)
        return [measurer.measure(label, size) for label in labels]


# ---------------------------------------------------------------------------
# Table side: decimal_pad_table_for and _with_resolved_scale_stops
# ---------------------------------------------------------------------------


class TestTableDecimalAlignment:
    """_compute_lane_positions and the row render must pad from decimal_pad_table
    so lane width matches the painted text.
    """

    def test_table_paint_appends_decimal_pad_to_whole_number_cell(self) -> None:
        """A table render appends decimal pad to number_str for whole-number
        rows so they visually align with fractional rows.

        Dropping the decimal pad leaves this test red: the whole-number
        "1,000" tspan is rendered without padding and is shorter than the
        padded string.
        """
        import re

        from d3_format import format as d3_fmt

        from ._engine_render import render_chart_svg

        svg = render_chart_svg(
            {
                "type": "table",
                "style": {"columns": {"amount": {"format": ",.1~f"}}},
            },
            [{"amount": 1000.0}, {"amount": 0.5}],
            width=400,
        )
        bare_whole = d3_fmt(",.1~f", 1000.0)  # "1,000"
        # Find end-anchored tspan contents that contain the whole-number string.
        tspan_contents = re.findall(
            r'<tspan[^>]*text-anchor="end">([^<]*)</tspan>', svg
        )
        padded_strs = [c for c in tspan_contents if bare_whole in c]
        assert padded_strs, (
            f"no tspan with '{bare_whole}' found; check column format resolved correctly"
        )
        # Padding extends the string beyond the bare d3-formatted value.
        assert any(len(c) > len(bare_whole) for c in padded_strs), (
            f"whole-number cell must be padded beyond bare '{bare_whole}'; "
            f"tspan contents: {padded_strs!r}"
        )


# ---------------------------------------------------------------------------
# Vega labelExpr side: _decimal_pad_vega_expr with non-empty pad table
# ---------------------------------------------------------------------------
