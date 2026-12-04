"""Tests for the shared-scale resolver: does a set of numbers compact, and at
what magnitude.

Ladders come from ``nice_tick_values(lo, hi, 6)``, the ``editorial`` tick cap,
so cases build ticks the way the engine does rather than hand-listing them.
See ``ai_notes/charts/jul26-02-numeral-system-design.md`` ("ruler" under Form policy
per destination, "When to compact") and
``ai_notes/charts/jul26-02-phase-1-plan.md`` for the design this pins.
"""

from __future__ import annotations

from d3_format import format as _d3_format
from dbt_charts.core.text.numeral_scale import (
    sub_unit_digit_format,
    sub_unit_scientific_format,
)


def _si(*values: float) -> list[tuple[float, str]]:
    """(value, printed-text) pairs at a 3-significant-figure SI spec --
    ``column_shares_one_printed_unit``'s real input shape, built from the
    actual formatter rather than hand-typed strings.
    """
    return [(v, _d3_format(".3~s", v)) for v in values]


def test_sub_unit_digit_format_swaps_si_type_for_significant_digits():
    """No ladder means no step to derive a fixed-point spec from (that is
    ``non_compacting_tick_format``'s job) -- this keeps the format's own
    significant-figure count but drops the 's' type that would otherwise
    print a milli/micro prefix below 1.
    """
    assert sub_unit_digit_format(".3~s") == ".3~r"


def test_sub_unit_digit_format_keeps_the_currency_symbol():
    # Unlike non_compacting_tick_format/ruler_digit_format, there is no
    # anchor tick here to carry a split-out prefix -- every sub-1 tick paints
    # on its own, so the symbol stays in the spec.
    assert sub_unit_digit_format("$.3~s") == "$.3~r"


def test_sub_unit_digit_format_keeps_comma_grouping():
    assert sub_unit_digit_format(",.3~s") == ",.3~r"


def test_sub_unit_digit_format_defaults_precision_to_six():
    # A bare "s" carries no explicit precision; d3's own default for both
    # 's' and 'r' is 6 significant digits.
    assert sub_unit_digit_format("s") == ".6~r"


def test_sub_unit_scientific_format_swaps_si_type_for_exponential():
    """`sub_unit_digit_format`'s own significant-digit register still
    collapses into a long run of leading zeros far enough below 1 (a pico
    tick at 3 sig figs would print "0.00000000001", not "1e-11") -- this is
    the scientific sibling `inject_axis_numeral_expr` falls to below
    `SUB_UNIT_SCIENTIFIC_FLOOR`, mirroring `non_compacting_tick_format`'s own
    fixed-point/scientific split for a real ladder.
    """
    assert sub_unit_scientific_format(".3~s") == ".3~e"


def test_sub_unit_scientific_format_keeps_the_currency_symbol():
    assert sub_unit_scientific_format("$.3~s") == "$.3~e"


def test_sub_unit_scientific_format_drops_comma_grouping():
    # Comma grouping is meaningless in exponential notation -- d3 itself
    # ignores it for the 'e' type, so drop it explicitly rather than carry a
    # dead flag.
    assert sub_unit_scientific_format(",.3~s") == ".3~e"
