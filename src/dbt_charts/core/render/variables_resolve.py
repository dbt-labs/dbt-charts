"""What the host reads off variable definitions: a variable's option cells."""

from __future__ import annotations

from typing import TYPE_CHECKING, Any

from dbt_charts.core.diagnostics.codes_execute import ERR_VARIABLE_OPTIONS_FAILED
from dbt_charts.core.diagnostics.execution import QueryError
from dbt_charts.core.template.variables import option_value_column

if TYPE_CHECKING:
    from collections.abc import Sequence

    from dbt_charts.core.engine.host_facts import HostVariable
    from dbt_charts.core.execute.cache_backend import CacheRows
    from dbt_charts.core.execute.chart_data_provider import ChartDataProvider
    from dbt_charts.core.template.variables import VariableValues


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
