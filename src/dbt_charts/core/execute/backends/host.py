"""Host backend — runs board queries through a function the host supplies.

Stage: EXECUTE
Purpose: A host that already holds an authenticated warehouse connection hands
    this backend one function. The backend composes the final SQL, passes it in,
    and cuts the rows the function returns; the host never touches placeholder
    inlining, row limits or truncation flags.
"""

from __future__ import annotations

from collections.abc import Callable, Iterable
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any, NamedTuple

from dbt_charts.core.column_types import ColumnType, TypedRows
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.dialects import SQLDialect, get_dialect
from dbt_charts.core.execute.query_result import take
from dbt_charts.core.execute.sql_literals import INLINE_PLACEHOLDERS
from dbt_charts.core.execute.sql_translate import engine_dialect

if TYPE_CHECKING:
    from dbt_charts.core.execute.backends.base import LiveSchemaSource
    from dbt_charts.core.execute.compose import ResolvedQuery
    from dbt_charts.core.project import Project
    from dbt_charts.core.sources.models import ResolvedSourceConfig


@dataclass(frozen=True)
class HostQuery:
    """What the host runs: *setup_sql* statements in order, then *sql*, in one session.

    *sql* has its literals inlined for the source's dialect. *time_zone* is the
    zone the session must run in; its statement is already first in *setup_sql*
    for a dialect that sets it with one. *max_rows* is the most rows worth
    fetching: rows past it are never read.
    """

    sql: str
    setup_sql: tuple[str, ...]
    time_zone: str
    max_rows: int


class HostRows(NamedTuple):
    """A host's result: one declared type per column, rows as tuples.

    *rows* is read after the host function returns and never past the row that
    decides the cut, so a lazy iterable must outlive the call. ``cursor_rows``
    reads a cursor's rows before it returns.
    """

    columns: list[str]
    types: list[ColumnType]
    rows: Iterable[tuple[Any, ...]]  # type-state: explicit_any — host cell values


class HostBackend:
    """Runs a source kind's queries through *run*, the host's own executor.

    The connection belongs to the host, so ``interrupt`` and ``close`` do
    nothing.

    Example:
        >>> routes = {"snowflake": HostBackend(run)}
    """

    param_style: SQLDialect = INLINE_PLACEHOLDERS

    def __init__(self, run: Callable[[HostQuery], HostRows]) -> None:
        self._run = run

    def schema_source(
        self, source: ResolvedSourceConfig, project: Project
    ) -> LiveSchemaSource:
        raise DbtChartsError(
            "A source routed to a host function has no live schema "
            "introspection; the connection belongs to the host."
        )

    def execute(self, source: ResolvedSourceConfig, query: ResolvedQuery) -> TypedRows:
        dialect = engine_dialect(source.type, source)
        zone_sql = get_dialect(dialect).session_time_zone_sql(query.time_zone)
        host_rows = self._run(
            HostQuery(
                sql=query.inline(dialect),
                setup_sql=(*((zone_sql,) if zone_sql else ()), *query.setup_sql),
                time_zone=query.time_zone,
                max_rows=query.limit.fetch_limit,
            )
        )
        if len(host_rows.columns) != len(host_rows.types):
            raise DbtChartsError(
                f"The host returned {len(host_rows.columns)} columns but "
                f"{len(host_rows.types)} types; every column needs its declared type."
            )
        rows, reason = take(host_rows.rows, host_rows.columns, query.limit)
        return TypedRows(host_rows.columns, rows, host_rows.types, reason)

    def interrupt(self) -> None:
        pass

    def close(self) -> None:
        pass
