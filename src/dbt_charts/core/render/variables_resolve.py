"""What the host reads off variable definitions: option cells, empty-chart
filters, and the text a control displays for a committed value."""

from __future__ import annotations

import datetime
from typing import TYPE_CHECKING, Any

from dbt_charts.core.diagnostics.codes_execute import ERR_VARIABLE_OPTIONS_FAILED
from dbt_charts.core.diagnostics.execution import QueryError
from dbt_charts.core.render.board_variables import current_daterange_presets
from dbt_charts.core.template.absent import variable_value_is_absent
from dbt_charts.core.template.variables import (
    UNSET_MULTISELECT,
    coerce_multiselect,
    option_value_column,
)
from dbt_charts.core.text.format_d3 import active_time_locale, board_word

if TYPE_CHECKING:
    from collections.abc import Collection, Mapping, Sequence

    from dbt_charts.core.engine.host_facts import HostVariable
    from dbt_charts.core.execute.cache_backend import CacheRows
    from dbt_charts.core.execute.chart_data_provider import ChartDataProvider
    from dbt_charts.core.template.variables import VariableValues


UNSET_SELECT_MESSAGE = "controls.all"
UNSET_DATERANGE_MESSAGE = "controls.all_dates"
UNSET_DATE_MESSAGE = "controls.any_date"


def host_option_cells(
    name: str,
    variable: HostVariable,
    results: ChartDataProvider | None,
    current_values: VariableValues,
) -> list[Any]:  # type-state: explicit_any — raw option cells
    """A variable's option values, read off the engine's host facts."""
    return option_cells(
        name,
        variable["options_query"],
        variable["options_column"],
        variable["static_options"],
        results,
        current_values,
    )


def option_cells(
    name: str,
    query: str | None,
    column: str | None,
    static: Sequence[Any],  # type-state: explicit_any — option values as authored
    results: ChartDataProvider | None,
    current_values: VariableValues,
) -> list[Any]:  # type-state: explicit_any — raw option cells
    """A variable's option values: its options query's rows when it has one and a
    provider reads them, else its static list."""
    if query is not None and results is not None:
        return query_option_cells(name, query, column, results, dict(current_values))
    return list(static)


def empty_filters(
    dependencies: Collection[str],
    variables: Mapping[str, HostVariable],
    values: VariableValues,
) -> list[tuple[str, str]]:
    """The filters a chart with nothing to show names: each variable its query
    reads that holds a value other than its default, as the variable bar's
    label and the text it would display. An unset variable is no filter."""
    filters: list[tuple[str, str]] = []
    for name, variable in variables.items():
        if name not in dependencies:
            continue
        default = variable["default"]
        current = values.get(
            name, default
        )  # type-state: silent_fallback — the variable's own default
        if variable["input"] == "multiselect":
            chosen = coerce_multiselect(
                UNSET_MULTISELECT if current is None else current
            )
            at_default = coerce_multiselect(
                UNSET_MULTISELECT if default is None else default
            )
            if not chosen or chosen == at_default:
                continue
            text = ", ".join(str(value) for value in chosen)
        else:
            if variable["input"] == "daterange":
                # Render narrows a preset default to ISO dates; the committed
                # preset id is what still says it is the default.
                committed = current_daterange_presets().get(name)
                unset = _daterange_is_unset(current) or (
                    committed is not None and committed == default
                )
            else:
                unset = current in (None, "")
            if unset or current == default:
                continue
            text = display_text(variable["placeholder"], variable["input"], current)
        filters.append((variable["display_label"], text))
    return filters


def query_option_cells(
    name: str,
    query_ref: str,
    column: str | None,
    results: ChartDataProvider,
    variables: VariableValues,
) -> list[Any]:  # type-state: explicit_any — raw query cells
    """Resolve variable `name`'s select options from a named query, as queried.

    See ``query_option_rows`` for the failure contract.
    """
    return _option_cells(
        query_option_rows(name, query_ref, results, variables), query_ref, name, column
    )


def query_option_rows(
    name: str,
    query_ref: str,
    results: ChartDataProvider,
    variables: VariableValues,
) -> CacheRows:
    """Run variable `name`'s options query and return its rows.

    A failed options query raises rather than drawing an empty dropdown: an
    empty list is indistinguishable from a table with no rows, so a missing
    table would otherwise ship as a control that silently filters nothing.

    Args:
        name: The variable whose options these are, named in the error.
        query_ref: Query name reference (e.g., "queries.city_options" or "city_options")
        results: rows by query name
        variables: Current variable values for query execution

    Raises:
        QueryError: ERR-VARIABLE-OPTIONS-FAILED when the options query fails.
    """
    query_name = query_ref.replace("queries.", "")
    try:
        return results.execute_query(query_name, variables)
    except QueryError as e:
        raise QueryError.from_code(
            ERR_VARIABLE_OPTIONS_FAILED,
            variable=name,
            query_name=query_name,
            cause=str(e),
        ) from e


def _option_cells(
    rows: CacheRows,
    query: str,
    name: str,
    column: str | None,
) -> list[Any]:  # type-state: explicit_any — raw query cells
    if not rows:
        return []
    value_key = option_value_column(list(rows[0]), query, name, column)
    return [row[value_key] for row in rows if row.get(value_key) is not None]


def _unset_label(placeholder: str | None, default_id: str) -> str:
    return placeholder or board_word(default_id)


def _select_value_is_unset(value: Any) -> bool:
    return value is None or value == ""


def _daterange_is_unset(value: Any) -> bool:
    if variable_value_is_absent(value):
        return True
    if not isinstance(value, (list, tuple)):
        return False
    if len(value) != 2:
        return False
    return value[0] in (None, "") and value[1] in (None, "")


def display_text(
    placeholder: str | None,
    input_type: str,
    value: Any,  # type-state: explicit_any — the committed value, whatever shape its widget commits
) -> str:
    """The text a control of *input_type* shows for *value*; *placeholder* stands for an unset one."""
    if input_type in ("select", "radio"):
        if _select_value_is_unset(value):
            return _unset_label(placeholder, UNSET_SELECT_MESSAGE)
        if isinstance(value, (list, tuple)):
            # Runtime-boundary input: a JSON-array URL param (the shape
            # multiselect/daterange legitimately carry) landing on a scalar
            # input. Reject rather than stringify — str(["a", "b"]) round-trips
            # a Python repr through data-value and back through
            # updateVariable as a single malformed value.
            raise ValueError(
                f"{input_type} variable expects a scalar value, got a list: {value!r}"
            )
        return str(value)

    if input_type == "multiselect":
        # Through the same narrowing the query path uses, so the display and the
        # queries state one selection rather than two readings of it. There is
        # no invalid shape left to reject.
        selected = coerce_multiselect(UNSET_MULTISELECT if value is None else value)
        if not selected:
            return _unset_label(placeholder, UNSET_SELECT_MESSAGE)
        # A summary, not the list: the field holds one width, and the menu's
        # "Show only selected" is where the whole selection is read.
        if len(selected) == 1:
            return str(selected[0])
        return board_word(
            "controls.selection_summary",
            first=str(selected[0]),
            n=str(len(selected)),
        )

    if input_type == "daterange":
        if _daterange_is_unset(value):
            return _unset_label(placeholder, UNSET_DATERANGE_MESSAGE)
        if not isinstance(value, (list, tuple)):
            raise ValueError(
                f"daterange variable expects a 2-element list, got {type(value).__name__}"
            )
        if len(value) != 2:
            raise ValueError(
                f"daterange variable expects exactly 2 elements, got {len(value)}"
            )
        # One open end filters on the other alone, so the label names that end.
        start, end = value[0], value[1]
        if start in (None, ""):
            return board_word("controls.until", date=format_date_label(str(end)))
        if end in (None, ""):
            return board_word("controls.from", date=format_date_label(str(start)))
        return format_daterange_label(str(start), str(end))

    if input_type == "checkbox":
        if isinstance(value, str):
            checked = value.lower().strip() in ("true", "yes", "1")
        else:
            checked = bool(value)
        return board_word("controls.yes" if checked else "controls.no")

    if input_type in ("date", "datepicker"):
        # Captioned like select and daterange rather than left blank. A date has
        # no glyph of its own in a static export — the calendar is an affordance
        # the bound board reveals — so an empty one would draw a label and
        # nothing else, and a reader could not tell it from a control that
        # failed to render.
        if value is None or value == "":
            return _unset_label(placeholder, UNSET_DATE_MESSAGE)
        return format_date_label(str(value))

    if input_type in (
        "text",
        "input",
        "textarea",
        "number",
        "slider",
    ):
        if value is None or value == "":
            return "" if placeholder is None else placeholder
        return str(value)

    raise ValueError(
        "variable display requires a resolved input type, not 'auto'"
        if input_type == "auto"
        else f"no display text for the variable input {input_type!r}"
    )


def _month(d: datetime.date) -> str:
    return active_time_locale()["shortMonths"][d.month - 1]


def _format_date(d: datetime.date) -> str:
    return board_word(
        "controls.date", day=str(d.day), month=_month(d), year=str(d.year)
    )


def format_date_label(iso: str) -> str:
    """Human-readable single-date label from an ISO date string.

    Falls back to the raw ISO string on parse error.
    """
    try:
        d = datetime.date.fromisoformat(iso)
    except ValueError:
        return iso
    return _format_date(d)


def format_daterange_label(start_iso: str, end_iso: str) -> str:
    """Human-readable chip label from ISO date strings.

    Falls back to raw ISO on parse error.
    """
    try:
        s = datetime.date.fromisoformat(start_iso)
        e = datetime.date.fromisoformat(end_iso)
    except ValueError:
        return board_word("controls.range", start=start_iso, end=end_iso)

    def fmt_no_yr(d: datetime.date) -> str:
        return board_word("controls.date_no_year", day=str(d.day), month=_month(d))

    if s == e:
        return _format_date(s)
    if s.year == e.year and s.month == e.month:
        return board_word(
            "controls.range_same_month",
            start_day=str(s.day),
            end_day=str(e.day),
            month=_month(s),
            year=str(s.year),
        )
    if s.year == e.year:
        return board_word("controls.range", start=fmt_no_yr(s), end=_format_date(e))
    return board_word("controls.range", start=_format_date(s), end=_format_date(e))
