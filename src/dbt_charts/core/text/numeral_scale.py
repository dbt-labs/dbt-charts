"""Shared-scale resolver: does a set of numbers compact, and at what magnitude.

Pure — no font, no I/O, no compile/render import. Every label formats itself
alone today, so nothing in the engine can answer "does this group of values
compact, and if so at what scale".

A set compacts only when it must: when some SI tier at or above thousands
divides its step (whole multiples, plus a half-step), and when the extreme
value written out in plain digits reaches six integer digits. A ruler
therefore writes its ticks out in full up to the hundred-thousands.

Two entry points over one core, because the inputs genuinely differ. A ladder
is ordered and regular and chosen by the engine itself;
a column is arbitrary data.
Ruler magnitude comes from the tick step and never from a majority vote,
because voting over ticks we selected ourselves would be circular.
"""

from __future__ import annotations

import dataclasses

from d3_format import parse as _d3_parse

# Decimal places a step is rounded to before its own depth is read off, and
# therefore the deepest fixed-point precision this module can derive. A step
# finer than one unit of that grid has no fixed-point spec at all — see
# `_fixed_point_reaches`.
_MAX_STEP_PRECISION = 10


def with_symbol(digit_spec: str, symbol: str) -> str:
    """Reinsert a currency symbol into a digit-only d3 spec.

    Inverts the symbol-removal done by ``ruler_digit_format`` /
    ``non_compacting_tick_format`` so d3-format's own sign-before-symbol
    placement applies:
    ``format("$,.0f")(-500)`` → ``"-$500"``, not ``"$" + format(",.0f")(-500)``
    → ``"$-500"``.  Call only on a tick that carries the symbol (the anchor
    tick, or every non-zero tick in repeat mode); a tick that doesn't is
    already correct without it.
    """
    return str(dataclasses.replace(_d3_parse(digit_spec), symbol=symbol))


def sub_unit_digit_format(format_spec: str) -> str:
    """The spec a ladder-less axis's sub-1 ticks paint with -- ``non_compacting_
    tick_format``'s sibling for the one case it cannot reach (see its
    docstring): with no tick ladder, there is no step to derive a fixed-point
    precision from, only the axis's own SI spec.

    Swaps the SI ('s') type for 'r' (rounds to significant digits, no
    magnitude suffix) at the same precision, keeping every other spec detail
    (symbol, comma, sign) the author's own. ``~r`` and ``~s`` agree on every
    digit printed for a value below 1 -- the only difference is the suffix
    ``s`` would otherwise add (d3's own milli/micro/nano/pico prefixes, which
    read as the house's magnitude suffixes above thousands). Always trims,
    same as ``_digit_spec``, so a value that needs fewer than the full
    precision doesn't pad trailing zeros.

    Unlike ``non_compacting_tick_format``/``ruler_digit_format``, the symbol
    is left in the spec rather than split into a separate prefix: those two
    exist to anchor a currency symbol on one tick in a column of many
    (``anchor_at_start``), but a sub-1 value carries no such shared-scale
    decision to anchor -- each tick already stands on its own, so it can
    just carry its own symbol.

    Has its own scientific-register sibling, ``sub_unit_scientific_format``,
    for a tick too small for this register to reach without an excessive run
    of leading zeros -- see that function and ``SUB_UNIT_SCIENTIFIC_FLOOR``.
    """
    parsed = _d3_parse(format_spec)
    precision = parsed.precision if parsed.precision is not None else 6
    return str(dataclasses.replace(parsed, type="r", precision=precision, trim=True))


# The magnitude below which `sub_unit_digit_format`'s significant-digit
# register needs `sub_unit_scientific_format`'s exponential one instead.
# Unlike `_fixed_point_reaches`'s own boundary (`non_compacting_tick_format`'s
# fixed-point/scientific split for a real ladder step), the `r` type does not
# collapse neighboring ticks by magnitude the way a fixed-point spec does --
# it stays precise at any depth, just at the cost of an excessive run of
# leading zeros. This reuses `_MAX_STEP_PRECISION` anyway, for parity with
# that split rather than a second, independently-chosen legibility floor: one
# number governing "how many leading zeros is too many" across both
# registers.
SUB_UNIT_SCIENTIFIC_FLOOR: float = 10.0**-_MAX_STEP_PRECISION


def sub_unit_scientific_format(format_spec: str) -> str:
    """The scientific-register sibling of ``sub_unit_digit_format``, for a
    ladder-less axis's tick too small for significant digits to reach
    without an excessive run of leading zeros -- mirrors
    ``non_compacting_tick_format``'s own fixed-point/scientific split
    (``_fixed_point_reaches``), applied to a tick's own magnitude directly
    since there is no ladder step here to check it against instead.
    ``inject_axis_numeral_expr`` selects between the two registers at
    ``SUB_UNIT_SCIENTIFIC_FLOOR``.

    Drops comma grouping (meaningless in exponential notation -- d3 itself
    ignores it for the ``e`` type) but otherwise keeps the same spec details
    ``sub_unit_digit_format`` does, including the currency symbol, for the
    same reason: each tick paints alone, with no anchor tick to split it
    onto.
    """
    parsed = _d3_parse(format_spec)
    precision = parsed.precision if parsed.precision is not None else 6
    return str(
        dataclasses.replace(
            parsed, type="e", precision=precision, trim=True, comma=False
        )
    )
