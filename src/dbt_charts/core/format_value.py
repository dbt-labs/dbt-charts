"""D3 formatting utilities for value display.

Stage: COMPILE (pure value formulas; render and text templates both import it)
Purpose: Resolve format aliases from the theme cascade and format values
         using D3-style format strings.

The format alias vocabulary lives in theme YAML (style.formats). Callers
pass compiled_style.formats to resolve_format(); unknown keys and raw d3
specs pass through unchanged for d3 to parse.

The d3-format spec parsing and number formatting is delegated to the
``d3_format`` library (``libs/d3-format/``), which implements byte-for-byte
parity with d3.js across the whole grammar. A spec that renders on a chart
axis (real d3, inside vl-convert) therefore renders identically here, which is
what lets compile validate every format slot against one grammar.

dbt charts-specific extensions over d3-format:
- ``analytic`` and ``narrative`` notation: SI ``k/M/G/T`` suffixes mapped to
  the active locale's words (en-US: ``1.5 B`` and ``1.5bn`` for d3's ``1.5G``).
- ``None`` value: rendered as ``NULL_DISPLAY`` (em dash) regardless of spec.

See also:
    - https://d3js.org/d3-format
    - vega_lite.py: Uses these utilities for KPI chart formatting
"""

from __future__ import annotations

from typing import Any

from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.chart_data import ChartDataError
from dbt_charts.core.diagnostics.codes_render import (
    ERR_PERCENT_RANGE,
    ERR_TABLE_FORMAT_KIND_MISMATCH,
)
from dbt_charts.core.format import (
    column_format,
    resolve_format_parts,
    sub_unit_spec_for_value,
)
from dbt_charts.core.models.primitives import AuthoredFormat, FormatTable
from dbt_charts.core.text.format_d3 import (
    NULL_DISPLAY,
    SI_LETTERS,
    SignPlacement,
    _is_si_spec,
    active_format_locale,
    currency_front,
    d3_format,
    format_d3,
    is_time_format,
    split_leading_sign,
)
from dbt_charts.core.text.predefined_formats import (
    PREDEFINED_NATIVE,
    PREDEFINED_TEXT_NAMES,
    SUB_UNIT_NUMBER_SPEC,
)

# Magnitude heuristic: 0-100-shaped data stored at board value lands at 10x+
# (27.6 for a 27.6% rate, 91.5 for a 91.5% share). Setting the threshold at
# 10 catches those gross mistakes without false-positiving on large legitimate
# ratios — +300% growth (3.0), 9× ROI (9.0). Values below 10 (e.g. 3.2
# meaning 3.2%) are below the threshold and will still mis-render silently —
# the heuristic catches large mistakes, not all mistakes. Negative values are
# exempt: a margin of -20.94 is a real loss-making row. The trade-off is that a
# negative percent-point rate (-18.2) mis-renders silently.
_PERCENT_RANGE_THRESHOLD = 10.0


def _check_percent_range(value: int | float, format_spec: str) -> None:
    """Raise if a non-delta percent d3 spec is fed a 0-100-shaped value.

    Guards specs ending in ``%`` that do **not** start with ``+``. The ``+``
    prefix is d3's sign option — it marks a delta/signed format (e.g.
    ``+.1%`` = ``percent_delta``). Deltas legitimately exceed 10.0: +1200%
    growth (12.0) is correct data, not a SQL mistake, so delta specs are
    unconditionally exempt. ``percent`` and ``percent_whole`` are the primary
    targets — they describe shares and rates where >10 is almost always a
    forgotten ÷100 in SQL.

    Negative values never raise: a loss-making margin like -20.94 is a real
    ratio, so a negative percent-point value is not caught.

    Callers are responsible for short-circuiting ``None`` before this call.
    """
    if not format_spec.endswith("%") or format_spec.startswith("+"):
        return
    if float(value) >= _PERCENT_RANGE_THRESHOLD:
        raise DbtChartsError.from_code(
            ERR_PERCENT_RANGE, value=value, format_spec=format_spec
        )


# ============================================================================
# D3 FORMATTING IMPLEMENTATION
# ============================================================================


def format_value(
    value: int | float | None,
    format_input: AuthoredFormat
    | dict[str, Any]  # type-state: explicit_any — validator/JSON boundary input
    | None,
    formats: FormatTable | None = None,
) -> str:
    """Format a value using the given format configuration.

    A spec-less affix takes the theme's ``number`` (SI) spec.

    Args:
        value: Numeric value to format
        format_input: Format specification (string, FormatConfig, dict, or None)
        formats: Theme format alias dict from compiled_style.formats

    Returns:
        Formatted string
    """
    parts = (
        resolve_format_parts(None)
        if format_input is None
        else column_format("number", formats, format_input)
    )
    format_spec = parts.spec
    prefix, suffix = parts.prefix, parts.suffix
    if format_spec in PREDEFINED_NATIVE:
        number, unit = PREDEFINED_NATIVE[format_spec].python(value)
        return f"{prefix}{number}{unit}{suffix}"
    if value is not None:
        format_spec = sub_unit_spec_for_value(parts.raw, format_spec, value, formats)
        _check_percent_range(value, format_spec)
    effective_notation = (
        parts.notation
        if parts.notation is not None
        else ("analytic" if parts.is_house else None)
    )
    return format_d3(
        value,
        format_spec,
        prefix,
        suffix,
        notation=effective_notation,
        sign_placement=parts.placement,
    )


def _sign_into_prefix(
    explicit_prefix: str,
    d3_prefix: str,
    number: str,
    sign_placement: SignPlacement,
) -> tuple[str, str, str]:
    """Place ``number``'s sign ahead of both prefixes, or (``after_prefix``)
    between the authored prefix and d3's ``$``, which joins the number lane."""
    if not (explicit_prefix or d3_prefix):
        return explicit_prefix, d3_prefix, number
    sign, digits = split_leading_sign(number)
    if explicit_prefix and sign_placement == "after_prefix":
        return explicit_prefix, "", sign + d3_prefix + digits
    return sign + explicit_prefix, d3_prefix, digits


def format_kpi_parts(
    value: int | float | None,
    format_input: AuthoredFormat
    | dict[str, Any]  # type-state: explicit_any — validator/JSON boundary input
    | None,
    formats: FormatTable | None = None,
    default_number: bool = False,
    native: bool = False,
    keep_affix_gaps: bool = False,
    sign_in_prefix: bool = False,
    anchored: bool = False,
) -> tuple[str, str, str]:
    """Format a KPI value into (prefix, number, suffix) parts.

    Separates prefix symbols ($), magnitude suffixes (M, K, bn), and unit
    suffixes (%, USD) from the formatted number so they can be rendered or
    positioned independently. An authored prefix/suffix rides in its lane
    beside the unit (``percent_number`` + ``" YoY"`` is ``("", "12.3", "% YoY")``).

    Args:
        value: Numeric value to format
        format_input: Format specification
        formats: Theme format alias dict from compiled_style.formats
        default_number: when ``format_input`` resolves to no spec, apply the
            theme's ``number`` (SI) instead of the exact-digit fallback.
            Table cells pass True; KPI callers leave it False to keep their
            below-threshold exact-digit contract.
        keep_affix_gaps: keep an authored affix's whitespace against the number
            (``"EUR "``); off, lanes are edge-stripped because the painter
            kerns between them.
        sign_in_prefix: place the sign per ``sign_placement`` (a KPI, whose
            prefix lane always paints). Off, it stays in the number lane, which
            ``anchors`` mode keeps when it clears the prefix.
        anchored: the column declares its unit once, so a `$` currency leads
            the digits whatever the locale's placement.
    """
    if value is None:
        return "", NULL_DISPLAY, ""

    parts = (
        column_format("number", formats, format_input)
        if default_number
        else resolve_format_parts(format_input, formats)
    )
    explicit_prefix, explicit_suffix = parts.prefix, parts.suffix
    # parts.raw keeps the predefined identity the sub-unit-floor guard keys on,
    # through the spec-less default substitution.
    _raw = parts.raw
    _is_house = parts.is_house
    format_spec = parts.spec
    raise_if_format_cannot_print_number(format_spec)
    format_spec = sub_unit_spec_for_value(_raw, format_spec, value, formats)

    # Predefined native formatters bypass D3 and know their own unit; the
    # authored affix rides around number-and-unit.
    if format_spec in PREDEFINED_NATIVE:
        number, unit = PREDEFINED_NATIVE[format_spec].python(value)
        if sign_in_prefix:
            explicit_prefix, _, number = _sign_into_prefix(
                explicit_prefix, "", number, parts.placement
            )
        native_prefix = (
            explicit_prefix.lstrip() if keep_affix_gaps else explicit_prefix.strip()
        )
        return native_prefix, number, unit + explicit_suffix.rstrip()
    _check_percent_range(value, format_spec)

    d3_prefix = ""
    d3_suffix = ""
    magnitude_suffix = ""

    locale = active_format_locale()
    if format_spec:
        if "$" in format_spec:
            d3_prefix, d3_suffix = (
                (currency_front(locale), "") if anchored else locale.currency
            )
            format_spec_clean = format_spec.replace("$", "")
        else:
            format_spec_clean = format_spec

        # House notation applies only to predefined enum members; inline d3
        # and user aliases are native-d3 and get no post-process.
        effective_notation = (
            parts.notation
            if parts.notation is not None
            else ("analytic" if _is_house else None)
        )

        # SI/compact: split magnitude suffix into its own field. format_spec
        # already carries the round-aware trim (baked once by resolve_format/
        # default_number_format, above) -- no re-injection needed here.
        if _is_si_spec(format_spec_clean):
            # Format via the lib (without notation post-process), then split suffix
            raw = d3_format(format_spec_clean)(float(value))
            number_str = raw
            # The suffix gets its own field even with no notation (native=True,
            # or the inline-d3 / user-alias path) so anchors-mode can suppress
            # it on non-first rows. Bare: the lane split carries the gap as
            # geometry (the KPI card's dx="2"), not a string character.
            suffixes = (
                dict(zip(SI_LETTERS, SI_LETTERS, strict=True))
                if native or effective_notation is None
                else locale.magnitudes(effective_notation)
            )
            for d3_sfx, word in suffixes.items():
                if raw.endswith(d3_sfx):
                    number_str = raw[: -len(d3_sfx)]
                    magnitude_suffix = word.strip()
                    break
        else:
            number_str = format_d3(
                value, format_spec_clean, notation=effective_notation
            )

        # Pull trailing % that format_d3 appended
        if "%" in format_spec and number_str.endswith(locale.percent):
            d3_suffix = locale.percent
            number_str = number_str.removesuffix(locale.percent)
    else:
        # No spec and no default supplied (KPI below-threshold contract):
        # render exact digits — integers plain, floats at up to 2 decimals,
        # never padded. d3_format supplies the house minus glyph, same as every
        # other branch above.
        v = float(value)
        if v == int(v) and abs(v) < 1e15:
            number_str = d3_format(",d")(int(v))
        else:
            number_str = d3_format(SUB_UNIT_NUMBER_SPEC)(v)

    number_str = number_str.strip()
    if sign_in_prefix:
        explicit_prefix, d3_prefix, number_str = _sign_into_prefix(
            explicit_prefix, d3_prefix, number_str, parts.placement
        )
    if keep_affix_gaps:
        prefix = (explicit_prefix + d3_prefix).lstrip()
        suffix = (magnitude_suffix + d3_suffix + explicit_suffix).rstrip()
    else:
        prefix = (explicit_prefix + d3_prefix).strip()
        suffix = (magnitude_suffix + d3_suffix + explicit_suffix).strip()
        # The locale's own gap between digits and its currency or percent
        # sign (``1.234 €``, ``18,4 %``) stays; the painter kerns the rest.
        if d3_prefix.strip():
            prefix += d3_prefix[len(d3_prefix.rstrip()) :]
        if d3_suffix.strip() and not magnitude_suffix.strip():
            suffix = d3_suffix[: len(d3_suffix) - len(d3_suffix.lstrip())] + suffix
    return prefix, number_str, suffix


def raise_if_format_cannot_print_number(resolved: str) -> None:
    """Raise ``ChartDataError`` when a resolved format cannot print a number.

    A strftime spec or a text name (``email``, ``url``) has no meaning against
    a numeric value; without this check, ``format_value``/``format_d3``
    forwards it straight into the d3-format parser, which raises an opaque,
    uncoded parse error.
    """
    if resolved in PREDEFINED_TEXT_NAMES:
        raise ChartDataError.from_code(
            ERR_TABLE_FORMAT_KIND_MISMATCH,
            fmt=resolved,
            remedy=f"`{resolved}` formats text, but this column holds numbers.",
        )
    if is_time_format(resolved):
        raise ChartDataError.from_code(
            ERR_TABLE_FORMAT_KIND_MISMATCH,
            fmt=resolved,
            remedy=(
                "use a d3-format numeric spec (e.g. '.1f') or remove format: "
                "to use the theme default"
            ),
        )
