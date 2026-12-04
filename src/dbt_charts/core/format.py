"""Format resolution and finalization — a compile-layer concern.

Resolving a format spec to a concrete d3 string is part of the style cascade,
so it lives in the compile layer where the cascade is baked. The render layer's
d3 formatters (format_value.py) import ``resolve_format`` from here.

Three-way resolution contract (see predefined_formats.py's module docstring):

| source         | behavior                                               |
|----------------|---------------------------------------------------------|
| enum member    | house rules: engine spec + round-aware trim             |
| style.formats  | native d3: literal spec, no trim, no post-process       |
| inline d3      | native d3: literal spec, no trim, no post-process       |

House glyphs (MINUS, NULL_DISPLAY) are typography, not format semantics, and
remain universal regardless of resolution path.
"""

from __future__ import annotations

from collections.abc import Callable, Collection, Iterable, Mapping, Sequence
from typing import Any, Literal

from dbt_charts.core.diagnostics.codes_compile import (
    ERR_FORMAT_GRAIN_NAME_NOT_REDEFINED,
)
from dbt_charts.core.errors import CompilationError
from dbt_charts.core.models.primitives import (
    AuthoredFormat,
    FormatConfig,
    FormatTable,
    Notation,
    ResolvedFormat,
)
from dbt_charts.core.text.currencies import CURRENCIES
from dbt_charts.core.text.format_d3 import (
    is_time_format,
    round_aware_spec,
)
from dbt_charts.core.text.numeral_scale import (
    SUB_UNIT_SCIENTIFIC_FLOOR,
    sub_unit_digit_format,
    sub_unit_scientific_format,
)
from dbt_charts.core.text.predefined_formats import (
    ALL_PREDEFINED_NAMES,
    GRAIN_NAMES,
    GRAIN_STRFTIME,
    PREDEFINED_NUMBER_NAMES,
    PREDEFINED_SPECS,
    PREDEFINED_SUB_UNIT_FALLBACK,
    PREDEFINED_TEXT_NAMES,
    PREDEFINED_TIME_NAMES,
    PREDEFINED_TIME_SPECS,
    SUB_UNIT_FLOOR,
    SUB_UNIT_NUMBER_SPEC,
    PredefinedNumberFormat,
    PredefinedTimeFormat,
    is_money_format,
)


def _format_raw_str(
    format_input: AuthoredFormat
    | dict[str, Any]  # type-state: explicit_any — validator/JSON boundary input
    | None,
) -> str | None:
    """The authored spec, before name/alias resolution; None for an affix-only input."""
    if format_input is None:
        return None
    if isinstance(format_input, FormatConfig):
        return format_input.spec or None
    if isinstance(format_input, dict):
        return format_input.get("spec") or None
    return str(format_input)


def resolve_format(
    format_input: AuthoredFormat
    | dict[str, Any]  # type-state: explicit_any — validator/JSON boundary input
    | None,
    formats: FormatTable | None = None,
) -> str:
    """Convert format input to a d3 format string.

    Resolution order (three-way contract):
    1. style.formats name — its preset, resolved as in 2, else its literal
       target spec, no trim. A board redefining an engine name lands here,
       so the author's spec replaces the engine's.
    2. Predefined enum member — engine-owned spec with round-aware trim.
    3. Inline d3 passthrough — literal spec, no trim.

    This function itself never validates the passthrough case — compile-time
    validation (``compile/validate/formats.py``) rejects specs that are none
    of these three, before this function's caller would raise deep inside
    rendering.

    Args:
        format_input: Format specification (string, FormatConfig, dict, or None)
        formats: The resolved format alias dict (compiled_style.formats).
                 None = no user aliases defined.

    Returns:
        D3 format string, or "" for null/empty input.
    """
    _raw = _format_raw_str(format_input)
    format_str = _raw or ""  # type-state: silent_fallback — "" sentinel for None

    if not format_str:
        return ""

    preset = _alias_preset(format_str, formats)
    if preset is not None and preset != format_str:
        # Through the board's own table, so `revenue: currency` prints what the
        # board made of `currency`. A name aliased to itself is the engine's own.
        return resolve_format(preset, formats)
    if preset is None and formats is not None and format_str in formats:
        aliased = formats[format_str]
        if isinstance(aliased, FormatConfig):
            return aliased.spec or ""  # type-state: silent_fallback — no spec authored
        return aliased

    # Path 2: predefined enum member — house rules, engine-owned spec + trim.
    # Native predefined formatters (PREDEFINED_NATIVE) are not d3 specs; they
    # pass through as-is so format_value / format_kpi_parts can detect them.
    if format_str in PREDEFINED_NUMBER_NAMES:
        if format_str not in PREDEFINED_SPECS:
            return format_str  # native formatter — pass through
        return round_aware_spec(_engine_spec(format_str, formats))
    if format_str in GRAIN_NAMES:
        raise CompilationError.from_code(
            ERR_FORMAT_GRAIN_NAME_NOT_REDEFINED,
            spec=format_str,
            replacement=GRAIN_STRFTIME[format_str],
            field_path="a format",
        )
    if format_str in PREDEFINED_TIME_NAMES:
        return PREDEFINED_TIME_SPECS[format_str]

    # Path 3: inline d3 string — native d3, no trim.
    return format_str


def _engine_spec(name: str, formats: FormatTable | None) -> str:
    """The engine's spec for ``name``; a currency with no minor unit prints
    ``currency_full`` as whole units."""
    if (
        name == PredefinedNumberFormat.currency_full
        and formats is not None
        and formats.currency is not None
        and not CURRENCIES[formats.currency].digits
    ):
        name = PredefinedNumberFormat.currency_whole
    return PREDEFINED_SPECS[name].d3


def _alias_preset(name: str | None, formats: FormatTable | None) -> str | None:
    """The preset an alias names, if its target is one."""
    if formats is None or name is None or name not in formats:
        return None
    target = formats[name]
    spec = target.spec if isinstance(target, FormatConfig) else target
    return spec if spec in ALL_PREDEFINED_NAMES else None


def _resolved_raw(raw: str | None, formats: FormatTable | None) -> str | None:
    """The identity downstream rules key on: the preset a name resolves to, the
    author's literal spec when a board redefined an engine name (so the engine's
    rules for that name stop applying), else the name itself."""
    if (preset := _alias_preset(raw, formats)) is not None:
        # An alias of a name the board redefined follows the redefinition; a name
        # aliased to itself is the engine's own.
        return preset if preset == raw else _resolved_raw(preset, formats)
    if raw in ALL_PREDEFINED_NAMES and formats is not None and raw in formats:
        target = formats[raw]
        return (target.spec if isinstance(target, FormatConfig) else target) or None
    return raw


def sub_unit_spec(raw: str, formats: FormatTable | None) -> str:
    """The plain-digit spec an engine SI member swaps to below 1: the board's own
    spec for the ``_full`` sibling if it redefined it, else the engine's."""
    sibling = PREDEFINED_SUB_UNIT_FALLBACK[raw]
    if formats is not None and sibling in formats:
        return resolve_format(sibling, formats)
    if sibling == PredefinedNumberFormat.number_full:
        return SUB_UNIT_NUMBER_SPEC
    return _engine_spec(sibling, formats)


def sub_unit_spec_for_value(
    raw: str | None, spec: str, value: float, formats: FormatTable | None
) -> str:
    """The spec a per-value surface paints ``value`` with: an engine SI member
    never prints an SI prefix below 1 (zero keeps ``spec``)."""
    magnitude = abs(value)
    if raw not in PREDEFINED_SUB_UNIT_FALLBACK or magnitude == 0 or magnitude >= 1:
        return spec
    if _in_sub_unit_band(value):
        return sub_unit_spec(raw, formats)
    if magnitude < SUB_UNIT_SCIENTIFIC_FLOOR:
        return sub_unit_scientific_format(spec)
    return sub_unit_digit_format(spec)


def _in_sub_unit_band(value: float) -> bool:
    return SUB_UNIT_FLOOR <= abs(value) < 1.0


def _alias_target(spec: str | None, formats: FormatTable | None) -> FormatConfig | None:
    """The ``FormatConfig`` alias target of ``spec``, if any."""
    if formats is not None and spec is not None and spec in formats:
        aliased = formats[spec]
        if isinstance(aliased, FormatConfig):
            return aliased
    return None


def _alias_prefix_suffix(
    spec: str | None, formats: FormatTable | None
) -> tuple[str, str]:
    """The alias target's prefix/suffix, empty when it has none."""
    aliased = _alias_target(spec, formats)
    if aliased is None:
        return "", ""
    prefix = aliased.prefix or ""  # type-state: silent_fallback — no prefix
    suffix = aliased.suffix or ""  # type-state: silent_fallback — no suffix
    return prefix, suffix


def get_format_prefix_suffix(
    format_input: AuthoredFormat
    | dict[str, Any]  # type-state: explicit_any — validator/JSON boundary input
    | None,
    formats: FormatTable | None = None,
) -> tuple[str, str]:
    """The prefix/suffix of ``format_input``; an explicit affix wins over its alias's."""
    if format_input is None:
        return "", ""
    if isinstance(format_input, FormatConfig):
        prefix = format_input.prefix or ""  # type-state: silent_fallback — no prefix
        suffix = format_input.suffix or ""  # type-state: silent_fallback — no suffix
        if prefix or suffix:
            return prefix, suffix
        return _alias_prefix_suffix(format_input.spec, formats)
    if isinstance(format_input, dict):
        prefix = format_input.get("prefix", "")  # type-state: silent_fallback — unset
        suffix = format_input.get("suffix", "")  # type-state: silent_fallback — unset
        if prefix or suffix:
            return prefix, suffix
        return _alias_prefix_suffix(format_input.get("spec"), formats)
    return _alias_prefix_suffix(format_input, formats)


_OPTIONS: tuple[str, ...] = ("notation", "sign_placement", "repeat")
# What a spec-less format takes from its default beside the spec: a redefined
# default carries its own affix and options.
_FILLED_FROM_DEFAULT = ("prefix", "suffix", *_OPTIONS)


def _format_options(
    format_input: AuthoredFormat
    | dict[str, Any]  # type-state: explicit_any — validator/JSON boundary input
    | None,
    formats: FormatTable | None,
) -> dict[str, Any]:  # type-state: explicit_any — ResolvedFormat constructor kwargs
    """The authored ``_OPTIONS``; an unset one follows the alias the spec names."""
    if isinstance(format_input, FormatConfig):
        own = {k: getattr(format_input, k) for k in _OPTIONS}
        spec = format_input.spec
    elif isinstance(format_input, dict):
        own = {k: format_input.get(k) for k in _OPTIONS}
        spec = format_input.get("spec")
    else:
        own = dict.fromkeys(_OPTIONS)
        spec = format_input
    inherited = _named_options(spec, formats, frozenset())
    return {k: inherited[k] if v is None else v for k, v in own.items()}


# Engine names that carry options beyond their spec: the definition of the name
# itself, so every alias of it inherits them and a board's redefinition (a plain
# string, a FormatConfig) replaces them along with the spec.
_ENGINE_FORMATS: dict[str, FormatConfig] = {
    name: FormatConfig(spec=PREDEFINED_SPECS[name].d3, notation="analytic")
    for name in (
        PredefinedNumberFormat.compact,
        PredefinedNumberFormat.currency_compact,
    )
}


def _named_options(
    name: str | None, formats: FormatTable | None, seen: frozenset[str]
) -> dict[str, Any]:  # type-state: explicit_any — ResolvedFormat constructor kwargs
    """The ``_OPTIONS`` the format named ``name`` carries: its own, else those of
    what it names in turn. A board's entry wins over the engine's; a name aliased
    to itself fills what it leaves unset from the engine's definition."""
    none = dict.fromkeys(_OPTIONS)
    if name is None or name in seen:
        return none
    target = formats[name] if formats is not None and name in formats else None
    own = (
        {k: getattr(target, k) for k in _OPTIONS}
        if isinstance(target, FormatConfig)
        else none
    )
    inner = target.spec if isinstance(target, FormatConfig) else target
    if target is None or inner == name:
        engine = _ENGINE_FORMATS.get(name)
        followed = none if engine is None else {k: getattr(engine, k) for k in _OPTIONS}
    else:
        followed = _named_options(inner, formats, seen | {name})
    return {k: followed[k] if v is None else v for k, v in own.items()}


def format_fields(
    format_input: AuthoredFormat
    | dict[str, Any]  # type-state: explicit_any — validator/JSON boundary input
    | None,
    formats: FormatTable | None,
) -> dict[str, Any]:  # type-state: explicit_any — ResolvedFormat constructor kwargs
    if isinstance(format_input, ResolvedFormat):
        fields = dict(format_input)
    else:
        prefix, suffix = get_format_prefix_suffix(format_input, formats)
        raw = _format_raw_str(format_input)
        options = _format_options(format_input, formats)
        resolved_raw = _resolved_raw(raw, formats)
        if not (prefix or suffix) and resolved_raw in PREDEFINED_SPECS:
            # An authored affix replaces the engine's own unit (`°`).
            suffix = PREDEFINED_SPECS[resolved_raw].suffix
        fields = {
            "spec": resolve_format(format_input, formats),
            "prefix": prefix,
            "suffix": suffix,
            **options,
            "raw": resolved_raw,
        }
    return fields


_Fields = dict[str, Any]  # type-state: explicit_any — ResolvedFormat constructor kwargs


_AnyFormat = dict[str, Any]  # type-state: explicit_any — validator/JSON boundary input

_DEFAULT_NAME = {
    "number": PredefinedNumberFormat.number,
    "time": PredefinedTimeFormat.date_short,
}


def _is_other_kind(fields: _Fields, kind: Literal["number", "time"]) -> bool:
    """Whether ``fields`` spells a look of the other kind: a number look has
    nothing to say about a date, and a date look nothing about a number. A text
    name belongs to neither, so it is never the other kind."""
    spec = fields["spec"]
    return (
        bool(spec)
        and spec not in PREDEFINED_TEXT_NAMES
        and is_time_format(spec) != (kind == "time")
    )


def _merge_tiers(
    kind: Literal["number", "time"],
    formats: FormatTable | None,
    tiers: Sequence[AuthoredFormat | _AnyFormat | None],
    engine_default: Callable[[], str] | None,
    inferred: str | None = None,
) -> tuple[_Fields, bool]:
    """The one merge rule: each field comes from the strongest tier that sets it.

    ``tiers`` runs strongest first. The first is a slot's own format and keeps
    whatever kind it is; the rest are defaults for a column with none of its own,
    and one that spells the other kind contributes nothing, affix included. The default for the kind joins as the
    weakest tier only when no tier sets a spec, so a tier that names its own spec
    never inherits the default's affix. Returns the fields and whether the spec
    came from that default.
    """
    resolved = [
        fields
        for i, tier in enumerate(tiers)
        if tier is not None
        for fields in [format_fields(tier, formats)]
        if i == 0 or not _is_other_kind(fields, kind)
    ]
    from_default = not any(tier["spec"] for tier in resolved)
    if from_default:
        # A board that redefined the default prints it as written, whatever the type.
        if formats is not None and _DEFAULT_NAME[kind] in formats:
            inferred = None
        name = inferred or _DEFAULT_NAME[kind]
        default = format_fields(name, formats)
        if engine_default is not None and inferred is None and default["raw"] == name:
            # The destination's name resolves through the board like any other,
            # so a board that redefined it (affix included) prints it whole.
            instead = format_fields(engine_default(), formats)
            default = (
                instead
                | {"raw": instead["raw"] or None}
                | {k: default[k] for k in _FILLED_FROM_DEFAULT if not instead[k]}
            )
        resolved.append(default)
    spec_tier = next(tier for tier in resolved if tier["spec"] or tier is resolved[-1])
    fields = {k: spec_tier[k] for k in ("spec", "raw")} | {
        k: next((tier[k] for tier in resolved if tier[k]), resolved[-1][k])
        for k in _FILLED_FROM_DEFAULT
    }
    return fields, from_default


def column_format(
    kind: Literal["number", "time"],
    formats: FormatTable | None,
    fmt: AuthoredFormat | _AnyFormat | None = None,
    *,
    board: AuthoredFormat | _AnyFormat | None = None,
    query_formats: Mapping[str, str] | None = None,
    columns: str | Collection[str] | None = None,
    text: bool = False,
    engine_default: Callable[[], str] | None = None,
    values: Iterable[float | None] | None = None,
    notation: Notation | None = None,
    inferred: str | None = None,
) -> ResolvedFormat:
    """The format a value of ``kind`` gets in one slot.

    Each layer is its own input, strongest first: ``fmt`` is the chart's own slot
    format; the query layer is the format ``query_formats`` (a query's
    ``formats:``) declares for ``columns``, looked up here so no slot can skip
    it (``text`` admits a text name such as ``email``); ``board`` is the board-
    or theme-level slot format. Below them sits the board's default for the kind, ``number`` or
    ``date_short`` through ``formats``, so a name the board redefined supplies
    spec, affix and notation together. Callers never pre-merge layers: every
    field (spec, affix, notation, options) comes from the strongest layer that
    sets it, so an affix-only layer keeps its affix and takes its spec from below.

    ``engine_default`` is a destination's policy for the engine's own default,
    returning the format name or spec to print instead (a KPI compacts it with
    ``.2~s``, ``""`` leaves digits exact; a donut total says ``integer``). It
    never replaces a board's redefinition of the default, which prints as
    written; the name it returns resolves through ``formats`` whole, and the
    default's own affix fills only what that name leaves unset.

    ``values`` is what a chart-painted slot will paint: a chart bakes one spec per
    slot, so any value inside the sub-unit band pulls an engine SI member to its
    plain-digit sibling. ``notation`` is the destination's register when the
    format sets none. ``inferred`` is the column's type-default name
    (``inferred_number_format``): it replaces the kind's default as the weakest
    layer, so an integer column prints whole instead of compact.
    """
    column = declared_column_format(
        query_formats, columns, formats, time=kind == "time", text=text
    )
    fields, _ = _merge_tiers(
        kind, formats, (fmt, column, board), engine_default, inferred
    )
    return ResolvedFormat(**_finished(fields, formats, values, notation))


def _finished(
    fields: _Fields,
    formats: FormatTable | None,
    values: Iterable[float | None] | None,
    notation: Notation | None,
) -> _Fields:
    """``fields`` with the destination's notation and the sub-unit vote applied.

    Money only: a chart-painted ``number`` slot already paints its sub-1 values
    per value (the guarded digit register), so a slot-wide swap would strip SI
    compaction from the slot's larger values for nothing."""
    if notation is not None and fields["notation"] is None:
        fields = fields | {"notation": notation}
    if (
        values is not None
        and fields["raw"] in PREDEFINED_SUB_UNIT_FALLBACK
        and is_money_format(fields["spec"], fields["prefix"], fields["suffix"])
        and any(v is not None and _in_sub_unit_band(v) for v in values)
    ):
        fields = fields | {"spec": sub_unit_spec(fields["raw"], formats)}
    return fields


def resolve_format_parts(
    format_input: AuthoredFormat
    | dict[str, Any]  # type-state: explicit_any — validator/JSON boundary input
    | None,
    formats: FormatTable | None = None,
    *,
    spec: str | None = None,
    notation: Notation | None = None,
) -> ResolvedFormat:
    """Resolve spec, prefix, suffix and notation; idempotent on a ``ResolvedFormat``.

    Resolves what was authored and nothing more: a slot's default comes from
    ``column_format``. ``spec``, when given, replaces the resolved digits (a
    baked tick spec); ``notation`` is the destination's register when none is set.
    """
    fields = _finished(format_fields(format_input, formats), formats, None, notation)
    if spec is not None:
        fields["spec"] = spec
    return ResolvedFormat(**fields)


def declared_format(
    declared: Mapping[str, str] | None, columns: str | Collection[str] | None
) -> str | None:
    """The format name a query's ``formats:`` gives every one of ``columns``.

    None when any column has no entry or the entries differ: a destination
    painting several columns with one format has no single column to speak for
    them, so it keeps its own default rather than guess.
    """
    if not declared or columns is None:
        return None
    names = {columns} if isinstance(columns, str) else set(columns)
    entries = {declared.get(name) for name in names}
    return entries.pop() if len(entries) == 1 else None


def declared_column_format(
    query_formats: Mapping[str, str] | None,
    columns: str | Collection[str] | None,
    formats: FormatTable | None,
    *,
    time: bool,
    text: bool = False,
) -> str | None:
    """The format name a query's ``formats:`` declares for ``columns``, when it is
    of the asked kind (a time format for ``time``, else a number format).

    A text name (``email``, ``url``) is of no numeric or date kind: it comes
    back only for a destination that links text (``text=True``, the KPI, a table
    column), and is no format at all to an axis or label. A number format on a
    date axis would paint garbage, and a time format has nothing to say about a
    number, so the other kind is no format at all.
    """
    name = declared_format(query_formats, columns)
    if name is None:
        return None
    resolved = resolve_format(name, formats)
    if resolved in PREDEFINED_TEXT_NAMES:
        return name if text else None
    return None if is_time_format(resolved) != time else name
