"""The options a linked legend lists, read from the chart's own query.

Stage: EXECUTE (beside the default view)
Purpose: A bar whose link sets a held choice variable from its color lists the
    distinct values of its color field over its own query with that variable
    cleared (``QueryPlan["linked_legends"]``), so a series the other filters leave
    nothing for is not offered. Each answer is rows, more than the cap, or the reason
    there is none; a guessed list is never one of them.
"""

from __future__ import annotations

import json
from dataclasses import dataclass, replace
from enum import StrEnum

from dbt_charts import _engine
from dbt_charts.core.diagnostics import ERR_INTERNAL
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.execution import QueryError
from dbt_charts.core.dialects.identifier import sql_identifier
from dbt_charts.core.execute.cache_backend import ResultRows
from dbt_charts.core.execute.lookup import Ledger, lookup_names
from dbt_charts.core.execute.plan import ExecContext, PlanMemo, semantic_version
from dbt_charts.core.execute.plan_reader import (
    cache_refs,
    cleared_plan,
    expanded_sql,
    plan_variables,
    resolve_planned_source,
    with_derived_query,
)
from dbt_charts.core.execute.query_plan import QueryPlan
from dbt_charts.core.execute.query_result import resolve_effective_row_limit
from dbt_charts.core.execute.query_results import collect
from dbt_charts.core.execute.rows_wire import JsonDict, dumps_rows
from dbt_charts.core.execute.run import run_misses
from dbt_charts.core.execute.sql_translate import engine_dialect
from dbt_charts.core.execute.warehouse_check import subquery_defect
from dbt_charts.core.query.sql_guard import sqlglot_dialect


@dataclass(frozen=True)
class LegendOptions:
    """The distinct values of the color field, at most the cap."""

    rows: ResultRows


@dataclass(frozen=True)
class LegendOverCap:
    cap: int


class LegendRefusal(StrEnum):
    """Why a linked legend was not read, by its wire name; the engine words the warning."""

    NOT_SQL = "not_sql"
    SEMANTIC_LAYER = "semantic_layer"
    COMPOSES_CACHED_ROWS = "composes_cached_rows"
    SOURCE_UNREADABLE = "source_unreadable"
    UNWRAPPABLE = "unwrappable"
    READ_FAILED = "read_failed"


@dataclass(frozen=True)
class LegendRefused:
    """``detail`` is the cause's own text (the source's or warehouse's error, the
    query's shape), None where the refusal says it all."""

    refusal: LegendRefusal
    detail: str | None


LegendAnswer = LegendOptions | LegendOverCap | LegendRefused


class LegendUnwrappable(Exception):
    """A distinct select over a legend's query cannot be built."""

    def __init__(self, refused: LegendRefused) -> None:
        super().__init__(refused.refusal)
        self.refused = refused


def _first_line(error: Exception) -> str:
    return str(error).partition("\n")[0]


def _legend_column(plan: QueryPlan, ctx: ExecContext, query: str, field: str) -> str:
    """*field* quoted for the dialect *query* is written in.

    Raises:
        LegendUnwrappable: A distinct select over *query* cannot be built.
    """
    entry = plan["queries"][query]
    if entry["type"] != "sql":
        raise LegendUnwrappable(LegendRefused(LegendRefusal.NOT_SQL, None))
    if semantic_version(ctx, entry):
        raise LegendUnwrappable(LegendRefused(LegendRefusal.SEMANTIC_LAYER, None))
    if cache_refs(plan, query):
        raise LegendUnwrappable(LegendRefused(LegendRefusal.COMPOSES_CACHED_ROWS, None))
    try:
        source = resolve_planned_source(plan, query, ctx.env)
        dialect = entry["dialect"] or (
            None if source is None else engine_dialect(source.type, source)
        )
    except DbtChartsError as error:
        raise LegendUnwrappable(
            LegendRefused(LegendRefusal.SOURCE_UNREADABLE, _first_line(error))
        ) from error
    if dialect is None:
        raise DbtChartsError.from_code(
            ERR_INTERNAL, message=f"the SQL query {query!r} resolved to no source"
        )
    if defect := subquery_defect(expanded_sql(plan, query), dialect=dialect):
        raise LegendUnwrappable(LegendRefused(LegendRefusal.UNWRAPPABLE, defect))
    return sql_identifier(field, sqlglot_dialect(dialect))


def read_linked_legends(ctx: ExecContext, max_workers: int) -> dict[str, LegendAnswer]:
    """The answer of each linked legend the plan holds, by public chart id."""
    groups: dict[tuple[str, int], dict[tuple[str, str], list[str]]] = {}
    for chart, legend in ctx.plan["linked_legends"].items():
        key = (legend["variable"], legend["cap"])
        groups.setdefault(key, {}).setdefault(
            (legend["query"], legend["field"]), []
        ).append(chart)
    answers: dict[str, LegendAnswer] = {}
    for (variable, cap), reads in groups.items():
        plan = cleared_plan(ctx.plan, variable)
        legend_ctx = replace(
            ctx,
            plan=plan,
            memo=PlanMemo(
                source_versions=ctx.memo.source_versions,
                semantic_versions=ctx.memo.semantic_versions,
                manifest_versions=ctx.memo.manifest_versions,
                query_keys=ctx.memo.query_keys,
            ),
            row_limit=resolve_effective_row_limit(cap + 1),
        )
        derived: dict[str, list[str]] = {}
        for index, ((query, field), charts) in enumerate(reads.items()):
            try:
                column = _legend_column(plan, legend_ctx, query, field)
            except LegendUnwrappable as error:
                answers.update(dict.fromkeys(charts, error.refused))
                continue
            name = f"__legend__{variable}__{index}"
            plan = with_derived_query(
                plan,
                name,
                query,
                lambda inner, column=column: (
                    f"SELECT DISTINCT q.{column} FROM (\n"
                    f"{inner.rstrip().rstrip(';')}\n) AS q"
                ),
            )
            derived[name] = charts
        if not derived:
            continue
        legend_ctx = replace(legend_ctx, plan=plan)
        ledger = Ledger()
        found = lookup_names(legend_ctx, ledger, derived, resume_incremental=False)
        outcomes = run_misses(legend_ctx, ledger, found, max_workers)
        variables = plan_variables(plan)
        collected = collect(legend_ctx, ledger, found, outcomes, variables)
        for name, charts in derived.items():
            try:
                rows = collected.execute_query_result(name, variables)
            except QueryError as error:
                answer: LegendAnswer = LegendRefused(
                    LegendRefusal.READ_FAILED, _first_line(error)
                )
            else:
                answer = (
                    LegendOverCap(cap)
                    if name in collected.truncations or len(rows.rows) > cap
                    else LegendOptions(rows)
                )
            answers.update(dict.fromkeys(charts, answer))
    return answers


def legend_wire(answers: dict[str, LegendAnswer]) -> dict[str, JsonDict]:
    """*answers* as the run document's `linked_legends`."""
    wire: dict[str, JsonDict] = {}
    for chart, answer in answers.items():
        match answer:
            case LegendOptions(rows):
                wire[chart] = {
                    "kind": "rows",
                    "rows": json.loads(dumps_rows(rows.rows, rows.schema)),
                }
            case LegendOverCap(cap):
                wire[chart] = {"kind": "over_cap", "cap": cap}
            case LegendRefused(refusal, detail):
                wire[chart] = {"kind": "refused", "refusal": refusal, "detail": detail}
    return wire


def legend_engine(answer: LegendAnswer) -> _engine.LinkedLegend:
    match answer:
        case LegendOptions(rows):
            return _engine.LinkedLegend.Rows(_engine.LinkedRows(rows.engine_rows))
        case LegendOverCap(cap):
            return _engine.LinkedLegend.OverCap(cap)
        case LegendRefused(refusal, detail):
            return _engine.LinkedLegend.Refused(refusal, detail)
