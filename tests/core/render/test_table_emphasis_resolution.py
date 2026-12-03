"""Tests for the table-surface palette stops and coerce_numeric_cell."""

import pytest

from dbt_charts.core.utils import coerce_numeric_cell


class TestPaletteTableSurface:
    """palette() with surface='table' returns WCAG-safe stops via OKLCH interpolation."""

    def test_sequential_surface_table_returns_list(self) -> None:
        from dbt_charts.core.compile.resolve.style.palette import palette

        result = palette("dbt-seq-blue", surface="table")
        assert isinstance(result, list)
        assert len(result) == 11

    def test_sequential_surface_table_all_stops_wcag_safe(self) -> None:
        from dbt_charts.core.colors import wcag_contrast as _wcag_contrast
        from dbt_charts.core.compile.resolve.style.palette import palette

        result = palette("dbt-seq-blue", surface="table")
        for stop in result:
            ratio = _wcag_contrast("#222222", stop)
            assert ratio >= 4.5, (
                f"Stop {stop} contrast {ratio:.2f} < 4.5 against #222222"
            )

    def test_sequential_surface_table_shorter_than_full_spine(self) -> None:
        from dbt_charts.core.compile.resolve.style.palette import palette

        full = palette("dbt-seq-amber")
        table = palette("dbt-seq-amber", surface="table")
        # The darkest full-spine stop fails WCAG, so the table surface must
        # exclude it and thus the dark endpoint differs.
        assert table[-1] != full[-1], (
            "table surface should not end at the same dark stop as the full spine"
        )

    def test_diverging_surface_table_returns_odd_length(self) -> None:
        from dbt_charts.core.compile.resolve.style.palette import palette

        result = palette("dbt-div-blue-red", surface="table")
        assert isinstance(result, list)
        assert len(result) == 11

    def test_diverging_surface_table_all_stops_wcag_safe(self) -> None:
        from dbt_charts.core.colors import wcag_contrast as _wcag_contrast
        from dbt_charts.core.compile.resolve.style.palette import palette

        result = palette("dbt-div-blue-red", surface="table")
        for stop in result:
            ratio = _wcag_contrast("#222222", stop)
            assert ratio >= 4.5, (
                f"Stop {stop} contrast {ratio:.2f} < 4.5 against #222222"
            )

    def test_categorical_surface_table_raises(self) -> None:
        from dbt_charts.core.compile.resolve.style.palette import (
            SurfaceUnsupportedError,
            palette,
        )

        with pytest.raises(SurfaceUnsupportedError):
            palette("vivid-10", surface="table")

    def test_sequential_surface_table_steps_respected(self) -> None:
        from dbt_charts.core.compile.resolve.style.palette import palette

        result = palette("dbt-seq-blue", surface="table", steps=5)
        assert len(result) == 5

    def test_diverging_surface_table_steps_respected(self) -> None:
        from dbt_charts.core.compile.resolve.style.palette import palette

        result = palette("dbt-div-blue-red", surface="table", steps=7)
        assert len(result) == 7


class TestCoerceNumeric:
    """coerce_numeric_cell must parse clean numeric strings, reject everything else."""

    def test_int_returns_float(self) -> None:
        assert coerce_numeric_cell(10) == 10.0

    def test_float_returns_float(self) -> None:
        assert coerce_numeric_cell(3.14) == pytest.approx(3.14)

    def test_clean_string_int(self) -> None:
        assert coerce_numeric_cell("10") == 10.0

    def test_clean_string_float(self) -> None:
        assert coerce_numeric_cell("193.52") == pytest.approx(193.52)

    def test_clean_string_negative(self) -> None:
        assert coerce_numeric_cell("-42.5") == pytest.approx(-42.5)

    def test_none_returns_none(self) -> None:
        assert coerce_numeric_cell(None) is None

    def test_bool_true_returns_none(self) -> None:
        # bool ⊂ int foot-gun: True must NOT be treated as 1.
        assert coerce_numeric_cell(True) is None

    def test_bool_false_returns_none(self) -> None:
        assert coerce_numeric_cell(False) is None

    def test_unparseable_string_returns_none(self) -> None:
        assert coerce_numeric_cell("abc") is None

    def test_empty_string_returns_none(self) -> None:
        assert coerce_numeric_cell("") is None

    def test_partial_numeric_string_returns_none(self) -> None:
        assert coerce_numeric_cell("3.14abc") is None

    def test_list_returns_none(self) -> None:
        assert coerce_numeric_cell([1, 2]) is None

    def test_dict_returns_none(self) -> None:
        assert coerce_numeric_cell({"a": 1}) is None

    # inf/nan must be treated as non-numeric — they poison scale domains
    def test_string_inf_returns_none(self) -> None:
        assert coerce_numeric_cell("inf") is None

    def test_string_nan_returns_none(self) -> None:
        assert coerce_numeric_cell("nan") is None

    def test_string_infinity_returns_none(self) -> None:
        assert coerce_numeric_cell("Infinity") is None

    def test_string_inf_upper_returns_none(self) -> None:
        assert coerce_numeric_cell("INF") is None

    def test_float_inf_returns_none(self) -> None:
        assert coerce_numeric_cell(float("inf")) is None

    def test_float_nan_returns_none(self) -> None:
        assert coerce_numeric_cell(float("nan")) is None
