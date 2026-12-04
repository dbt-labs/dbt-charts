"""Variable utilities for dbt charts.

Stage: COMPILE (utilities used by both execute and render)
Purpose: Shared variable processing functions.

This module provides utilities for working with variables that are needed
by both the execute and render stages.
"""

from __future__ import annotations

import json
import math
from collections.abc import Callable, Iterable, Iterator, Mapping, Sequence
from datetime import date, datetime
from decimal import Decimal
from typing import Any

from dbt_charts.core.column_types import ColumnKind
from dbt_charts.core.diagnostics.codes_execute import (
    ERR_VARIABLE_OPTIONS_COLUMN_MISSING,
    ERR_VARIABLE_VALUE_INVALID,
    ERR_VARIABLE_VALUE_NOT_IN_OPTIONS,
)
from dbt_charts.core.diagnostics.execution import ExecutionError, QueryError
from dbt_charts.core.diagnostics.hints import backticked_list
from dbt_charts.core.query.column_match import match_column
from dbt_charts.core.template.absent import variable_value_is_absent

# Resolved variable values: Jinja template resolution takes any Python type.
VariableValues = dict[str, Any]  # type-state: explicit_any — any Jinja value


def variables_from_query_pairs(pairs: Iterable[tuple[str, str]]) -> dict[str, str]:
    """Variable values from a query string's ``(key, value)`` pairs, in order.

    A list-valued variable travels as a repeated key — ``?region=west&region=east``
    — the way an HTML form sends a ``<select multiple>``: a link is hand-writable,
    carries no JSON, and each value is its own param so a member may contain any
    delimiter. ``dict(params)`` kept only the last repeat, so the standard form
    silently dropped every value but one.

    A repeat lands as the JSON list string a list value has always been carried
    as past this boundary (``parse_variable_json_strings`` narrows it), so the
    render key, the session store and every ``dict[str, str]`` downstream see
    exactly what they saw before; only the URL changed. A key that appears once
    is a scalar, and ``?region=`` is an explicit empty, distinct from absent.
    """
    values: dict[str, str] = {}
    members: dict[str, list[str]] = {}
    for key, value in pairs:
        if key in members:
            members[key].append(value)
        elif key in values:
            members[key] = [values[key], value]
        else:
            values[key] = value
    for key, seen in members.items():
        values[key] = json.dumps(seen)
    return values


def parse_variable_json_strings(variables: VariableValues) -> VariableValues:
    """Parse JSON strings in variables (e.g., from URL parameters).

    When variables come from URL query parameters, complex values like
    date ranges are often serialized as JSON strings. This function
    parses them back to their native Python types.

    This function is idempotent - calling it on already-parsed values
    returns them unchanged.

    Args:
        variables: Variable values that may contain JSON strings

    Returns:
        Variables with JSON strings parsed to their actual types

    Example:
        >>> parse_variable_json_strings({"date_range": '["2024-01-01", "2024-01-31"]'})
        {"date_range": ["2024-01-01", "2024-01-31"]}
    """
    parsed: dict[str, Any] = {}
    for key, value in variables.items():
        if isinstance(value, str):
            # Try to parse as JSON (for date ranges, arrays, objects)
            if value.startswith("[") or value.startswith("{"):
                try:
                    parsed[key] = json.loads(value)
                except (json.JSONDecodeError, ValueError):
                    # Not valid JSON, keep as string
                    parsed[key] = value
            else:
                parsed[key] = value
        else:
            parsed[key] = value
    return parsed


_CHOICE_INPUTS = frozenset({"select", "radio"})
_BOOL_TRUE = frozenset({"true", "1", "yes", "on"})
_BOOL_FALSE = frozenset({"false", "0", "no", "off"})

# The scalar runtime domain a single-value coercer may receive. Spelled out (not
# `Any`/`object`) so the coercers stay typed for pyright without tripping the
# dbt_charts/core type-state gate, which blocks both; broad enough that every
# isinstance below is meaningful and the trailing type-error raise stays reachable.
# Container inputs (daterange lists) are dispatched inline in the loop, not
# through these helpers.
_Coercible = str | int | float | bool | date

# What a multiselect value can arrive as, once unset has been mapped to an empty
# sequence by the caller. Spelled out for the same reason `_Coercible` is: the
# core type-state gate counts explicit `Any` and `| None` nodes, and a public
# coercer should not be the one exception to the rule this module follows.
_MultiselectRaw = _Coercible | list[_Coercible] | tuple[_Coercible, ...]

# Unset, in the shape `coerce_multiselect` accepts. Callers map `None` and a
# missing key onto this rather than the coercer widening its own domain.
UNSET_MULTISELECT: tuple[_Coercible, ...] = ()

# A choice option as authored or queried: a query's cells keep their declared
# type, so a BOOL column's options are booleans and a NUMERIC one's decimals.
OptionCell = _Coercible | Decimal


def parse_iso_date(value: str) -> date:
    """Parse an ISO ``YYYY-MM-DD`` string to a ``date``, raising ``ValueError``.

    The shared date parser for both boundaries: the compile-time default check
    (wraps ValueError as CompilationError) and runtime coercion (wraps it as
    ExecutionError). Keeping one parser means both agree on what a date is.
    """
    return date.fromisoformat(value.strip())


def _is_option(value: _Coercible, options: Sequence[OptionCell]) -> bool:
    """Whether ``value`` is one of ``options``, read as each option's type:
    ``"true"`` selects the boolean ``True``, and ``--var n=1.0`` the number ``1``."""
    text = str(value)
    number = _float_or_none(text)
    for option in options:
        if isinstance(option, bool):
            if _bool_or_none(value) is option:
                return True
        elif str(option) == text or (
            number is not None and _float_or_none(str(option)) == number
        ):
            return True
    return False


def _float_or_none(text: str) -> float | None:
    try:
        return float(text)
    except ValueError:
        return None


def _bool_or_none(value: _Coercible) -> bool | None:
    if isinstance(value, bool):
        return value
    if isinstance(value, str):
        text = value.strip().lower()
        if text in _BOOL_TRUE:
            return True
        if text in _BOOL_FALSE:
            return False
    return None


def check_option_values(
    inputs: Mapping[str, str],
    overrides: VariableValues,
    options_of: Callable[[str], Sequence[OptionCell]],
) -> None:
    """Reject a choice-input value outside the variable's options.

    A value outside a select's options filters every dependent query to
    nothing, which looks like a healthy empty result. ``options_of`` returns
    the options the caller can vouch for; an empty sequence means they are
    unknown and the value is not checked. Unset values (``None``, blank, ``[]``)
    are legal, and names the registry lacks belong to
    ``check_variable_overrides``.
    """
    for name, input_type, value in _choice_overrides(inputs, overrides):
        if input_type == "multiselect":
            _require_parsed_list(name, value)
        else:
            _require_single_value(name, input_type, value)
        options = options_of(name)
        outside = _members_outside(input_type, value, options)
        if outside:
            raise ExecutionError.from_code(
                ERR_VARIABLE_VALUE_NOT_IN_OPTIONS,
                variable=name,
                value=outside[0],
                options=backticked_list(
                    list(dict.fromkeys(str(option) for option in options))
                ),
            )


def stale_option_values(
    inputs: Mapping[str, str],
    overrides: VariableValues,
    options_of: Callable[[str], Sequence[OptionCell]],
) -> list[str]:
    """The choice inputs whose value has left their options, in declaration order.

    A live host's dependent select keeps the value its URL carries after the
    parent it depends on changes, and the refreshed options may no longer hold
    it. The host drops such a value so the variable takes its ``default:``.
    ``options_of`` is ``check_option_values``'s.
    """
    stale = {
        name
        for name, input_type, value in _choice_overrides(inputs, overrides)
        if _members_outside(input_type, value, options_of(name))
    }
    return [name for name in inputs if name in stale]


def _choice_overrides(
    inputs: Mapping[str, str], overrides: VariableValues
) -> Iterator[tuple[str, str, _MultiselectRaw]]:
    """Each set value of a choice input the board declares."""
    for name, value in parse_variable_json_strings(overrides).items():
        input_type = inputs.get(name)
        if (
            input_type is not None
            and input_type in (*_CHOICE_INPUTS, "multiselect")
            and not variable_value_is_absent(value)
        ):
            yield name, input_type, value


def _members_outside(
    input_type: str, value: _MultiselectRaw, options: Sequence[OptionCell]
) -> list[_Coercible]:
    """The members of ``value`` that are not ``options``; none when the options
    are unknown (empty)."""
    if not options:
        return []
    if input_type == "multiselect":
        members = coerce_multiselect(value)
    elif isinstance(value, (list, tuple)):
        # A select's one value never is a list, whatever its members.
        return list(value)
    else:
        members = [value]
    return [member for member in members if not _is_option(member, options)]


def _invalid_value(name: str, problem: str) -> ExecutionError:
    return ExecutionError.from_code(
        ERR_VARIABLE_VALUE_INVALID, variable=name, problem=problem
    )


def _require_parsed_list(name: str, value: _MultiselectRaw) -> None:
    """Refuse a bracketed string for a multiselect.

    ``parse_variable_json_strings`` leaves a string it could not parse as it
    was, which would otherwise filter on one bogus member.
    """
    if isinstance(value, str) and value.lstrip().startswith("["):
        raise _invalid_value(
            name,
            f"{value!r} starts with '[' but is not a JSON list. A multiselect "
            'takes a JSON list such as ["a", "b"], or its name repeated once '
            "per member; to select this text as one member, write "
            f"{json.dumps([value], ensure_ascii=False)}",
        )


def _require_single_value(name: str, kind: str, value: _MultiselectRaw) -> None:
    """Refuse a list for a select or radio, which takes one value."""
    if isinstance(value, (list, tuple)) and value:
        given = json.dumps(list(value), ensure_ascii=False, default=str)
        raise _invalid_value(
            name,
            f"a {kind} takes one value, got the list {given}; "
            "pass one of its options as plain text",
        )


class MultiselectValue(list[Any]):  # type-state: explicit_any — members keep types
    """A multiselect's selection at render; text prints it as a natural list."""


class DaterangeValue(list[str]):
    """A daterange's ``[start, end]`` at render; text refuses to print it whole."""


def coerce_multiselect(value: _MultiselectRaw) -> list[_Coercible]:
    """Narrow any runtime shape of a `multiselect` value to `list[str]`.

    One declared input type used to reach templates as three shapes — `list`
    from a `default:`, `str` after an interaction (the control degrades to a
    single value and the runtime writes it back as a string), `None` with no
    default — so every author had to guard `join` by hand, and an unguarded one
    took down a whole board. This is the single place that shape is decided.

    Unset is `[]`, never `None`: an empty selection means "no filter", and a
    list is the only shape that makes `{{ v | join(', ') }}` safe unconditionally.
    Callers map an absent or `None` value onto `UNSET_MULTISELECT` before calling
    in.

    Members keep their own types. The shape being fixed here is the *container*,
    not the element: re-typing an integer option to a string would bind a varchar
    where the column is numeric, which is the silent-stringification failure the
    surrounding coercers exist to prevent. Display sites stringify for display;
    the SQL path must not.
    """
    if isinstance(value, (list, tuple)):
        return list(value)
    if isinstance(value, str) and not value.strip():
        return []
    return [value]


def option_member_type(kind: ColumnKind) -> str | None:
    """The member type a choice value takes from its options column's declared
    `kind`; None keeps the value as sent."""
    if kind == "boolean":
        return "boolean"
    if kind in ("integer", "float", "decimal"):
        return "number"
    if kind == "date":
        return "date"
    return None


def option_value_column(
    columns: Sequence[str], query: str, variable: str, column: str | None
) -> str:
    """The column an options query's values come from: ``options.column`` when
    set, else 'value', 'label', 'name' or 'id' if it has one (``match_column``),
    else the first column.

    Raises:
        QueryError: ERR-VARIABLE-OPTIONS-COLUMN-MISSING when the query does not
            return ``column``.
    """
    if column is not None:
        declared = match_column(column, columns, f"variable {variable!r}")
        if declared is None:
            raise QueryError.from_code(
                ERR_VARIABLE_OPTIONS_COLUMN_MISSING,
                variable=variable,
                column=column,
                query_name=query.removeprefix("queries."),
                columns=", ".join(columns),
            )
        return declared
    return next(
        (
            found
            for key in ("value", "label", "name", "id")
            if (found := match_column(key, columns, f"options query {query!r}"))
            is not None
        ),
        columns[0],
    )


def coerce_choice_member(
    name: str, value: _Coercible, member_type: str | None
) -> _Coercible:
    if member_type == "number":
        return _coerce_number(name, value)
    if member_type == "date":
        return _coerce_date(name, value)
    if member_type == "boolean":
        return _coerce_bool(name, value)
    return value


def _coerce_date(name: str, value: _Coercible) -> date:
    """Narrow one date/datepicker (or daterange endpoint) value to a ``date``.

    Accepts what the runtime boundary produces — an ISO string or a native
    ``date`` (from a compile default) — and rejects everything else, notably a
    ``datetime``: it is a ``date`` subclass, so ``_to_sql_literal`` would emit
    ``TIMESTAMP`` for it, the exact varchar↔date mismatch this coercion prevents.
    Callers handle the empty-string-is-unset case before reaching here.
    """
    if isinstance(value, datetime):
        raise _invalid_value(
            name,
            f"date value must be a calendar date, not a "
            f"datetime with a time component, got {value!r}",
        )
    if isinstance(value, date):
        return value
    if isinstance(value, str):
        try:
            return parse_iso_date(value)
        except ValueError:
            raise _invalid_value(
                name, f"date value must be an ISO date (YYYY-MM-DD), got {value!r}"
            ) from None
    raise _invalid_value(
        name, f"date value must be a string, got {type(value).__name__}"
    )


def _coerce_number(name: str, value: _Coercible) -> int | float:
    if isinstance(value, bool):
        raise _invalid_value(name, "number value must be numeric, got a boolean")
    if isinstance(value, int):
        return value
    if isinstance(value, float):
        return _require_finite(name, value)
    if isinstance(value, str):
        return _parse_number(name, value.strip())
    raise _invalid_value(
        name, f"number value must be numeric, got {type(value).__name__}"
    )


def _parse_number(name: str, text: str) -> int | float:
    try:
        return int(text)
    except ValueError:
        pass
    try:
        parsed = float(text)
    except ValueError:
        raise _invalid_value(
            name, f"number value must be numeric, got {text!r}"
        ) from None
    return _require_finite(name, parsed)


def _require_finite(name: str, value: float) -> float:
    if not math.isfinite(value):
        raise _invalid_value(name, f"number value must be finite, got {value!r}")
    return value


def _coerce_bool(name: str, value: _Coercible) -> bool:
    parsed = _bool_or_none(value)
    if parsed is not None:
        return parsed
    raise _invalid_value(name, f"checkbox value must be a boolean, got {value!r}")


__all__ = [
    "check_option_values",
    "stale_option_values",
    "UNSET_MULTISELECT",
    "coerce_choice_member",
    "option_member_type",
    "option_value_column",
    "OptionCell",
    "coerce_multiselect",
    "variables_from_query_pairs",
    "parse_iso_date",
    "parse_variable_json_strings",
]
