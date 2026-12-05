"""The table schema and foreign keys the automatic-link pass reads.

Stage: EXECUTE (planned beside the render's queries)
Purpose: Render never asks the warehouse a question. Before it resolves anything,
    the render gathers the link facts against a ``LinkProbe``, which runs each
    lookup (a ``SchemaQuery`` through ``run_query``, uncached, and the foreign
    keys from the dbt manifest and super-schema) once and remembers the answer or
    the ``DbtChartsError`` it raised.

Spelling: relations (schema, table) are in the catalog's spelling, columns are
board names (``dialects.identifier.result_column_name``), so the link pass
compares them against bound chart columns as they are.

Entry Points:
    - LinkProbe(ctx).columns_of(loc) / fk_edges_of(source, table) / dialect_of(source)
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any, Protocol, TypeVar

from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.dialects.identifier import result_column_name
from dbt_charts.core.execute.plan import ExecContext
from dbt_charts.core.execute.run import run_query
from dbt_charts.core.execute.schema_adapter import fetch_fk_edges
from dbt_charts.core.execute.sql_translate import engine_dialect
from dbt_charts.core.query.normalized import SchemaQuery
from dbt_charts.core.query.sql_guard import sqlglot_dialect

Loc = tuple[str, str, str]
"""``(source, schema, table)`` of the base table a link query reads."""

ColumnRows = list[dict[str, Any]]  # type-state: explicit_any — schema envelope rows
FkEdges = list[dict[str, str]]
FkKey = tuple[str, str]
"""``(source, table)`` whose outbound foreign keys a link reads."""

_K = TypeVar("_K", Loc, FkKey, str)
_V = TypeVar("_V")


class LinkSchemaReader(Protocol):
    def columns_of(self, loc: Loc) -> ColumnRows:
        """Column rows of the table at *loc*; raises when the schema query failed."""
        ...

    def fk_edges_of(self, source: str, table: str) -> FkEdges:
        """Outbound foreign-key edges of *source*'s bare table name *table*."""
        ...

    def dialect_of(self, source: str) -> str | None:
        """The sqlglot dialect *source* runs on; None when the dbt fallback picks
        the connection."""
        ...


class LinkProbe:
    """Answers each lookup by running it once, remembering the answer or the
    ``DbtChartsError`` it raised (re-raised to every later asker)."""

    def __init__(self, ctx: ExecContext) -> None:
        self._ctx = ctx
        self._columns: dict[Loc, ColumnRows] = {}
        self._fk_edges: dict[FkKey, FkEdges] = {}
        self._dialects: dict[str, str | None] = {}
        self._errors: dict[Loc | FkKey | str, DbtChartsError] = {}

    def _answer(self, answers: dict[_K, _V], key: _K, ask: Callable[[], _V]) -> _V:
        if key in self._errors:
            raise self._errors[key]
        if key not in answers:
            try:
                answers[key] = ask()
            except DbtChartsError as exc:
                self._errors[key] = exc
                raise
        return answers[key]

    def columns_of(self, loc: Loc) -> ColumnRows:
        def ask() -> ColumnRows:
            source, schema, table = loc
            result = run_query(
                self._ctx.env,
                SchemaQuery(source=source, schema=schema, table=table),
                plan=self._ctx.plan,
            )
            if result.error:
                raise result.error
            dialect = self.dialect_of(source)
            return [
                {**row, "name": result_column_name(row["name"], dialect)}
                for row in result.data
            ]

        return self._answer(self._columns, loc, ask)

    def fk_edges_of(self, source: str, table: str) -> FkEdges:
        return self._answer(
            self._fk_edges,
            (source, table),
            lambda: fetch_fk_edges(self._ctx.env, table, self.dialect_of(source)),
        )

    def dialect_of(self, source: str) -> str | None:
        def ask() -> str | None:
            env = self._ctx.env
            # Resolved as execution resolves it, so a dbt profile source gets its
            # target's dialect.
            resolved = env.resolver.resolve(
                authored=source,
                board_sources=self._ctx.plan["sources"]["inline"],
                project_sources=env.sources.runtime_config(),
                dbt_context=env.dbt_context,
            )
            if resolved is None:
                return None
            return sqlglot_dialect(engine_dialect(resolved.type, resolved))

        return self._answer(self._dialects, source, ask)
