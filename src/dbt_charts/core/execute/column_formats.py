"""The formats a query's columns print in: its own ``formats:`` over dbt lineage."""

from __future__ import annotations

from collections.abc import Container, Mapping
from typing import TYPE_CHECKING

from dbt_charts.core.column_lineage import lineage_column_formats
from dbt_charts.core.compile.host_facts import SqlHostQuery, parse_host_facts, sql_texts
from dbt_charts.core.compile.models.board.normalized import Board, VariableValues
from dbt_charts.core.compile.models.chart.normalized import Chart
from dbt_charts.core.compile.models.chart.normalized._base import _BaseChartFields
from dbt_charts.core.compile.models.query.normalized import SqlQuery
from dbt_charts.core.compile.sql_guard import dialect_for_source, sqlglot_dialect
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.execute.chart_data_provider import ResolveDataProvider
from dbt_charts.core.execute.dbt_jinja import has_dbt_jinja
from dbt_charts.core.execute.query_results import QueryResults

if TYPE_CHECKING:
    from dbt_charts import _engine
    from dbt_charts.core.execute.query_plan import JsonValue, QueryPlan


def reads_dbt_node(sql: str, setup_sql: str | None) -> bool:
    """Only a dbt node carries a format, and one reaches SQL through ref()/source()."""
    return has_dbt_jinja(sql) or (setup_sql is not None and has_dbt_jinja(setup_sql))


def dbt_column_formats(
    compiled: _engine.CompiledBoard,
    plan: QueryPlan,
    results: QueryResults,
    variables: VariableValues,
) -> dict[str, dict[str, str]]:
    """The formats lineage derives for each dbt-reading query a drawn chart reads that the
    query's own ``formats:`` does not set, by plan key.

    Lineage runs once per query, before anything resolves, against the format names the
    board resolves (the root's ``style.formats`` and the engine's; nested boards inherit them):
    a name outside those fails the query's charts in every placement.
    """
    facts = parse_host_facts(compiled.host_facts_json())
    known = frozenset(facts["format_names"])
    sources = {**plan["sources"]["project"], **plan["sources"]["inline"]}
    queries = sql_texts(facts["queries"])
    derived: dict[str, dict[str, str] | None] = {}
    gained: dict[str, dict[str, str]] = {}
    for reads in plan["chart_queries"].values():
        key = reads["query"]
        if key is None or key in derived or key not in queries:
            continue
        query = queries[key]
        if not reads_dbt_node(query["sql"], query["setup_sql"]):
            continue
        found = derived[key] = _derive(key, query, sources, results, variables, known)
        usable = (
            {}
            if found is None
            else {col: fmt for col, fmt in found.items() if col not in query["formats"]}
        )
        if usable:
            gained[key] = usable
    return gained


def with_derived_formats(
    board: Board, gained: Mapping[str, dict[str, str]], results: ResolveDataProvider
) -> Board:
    """The board with each query in *gained* (``dbt_column_formats``) widened by its formats."""

    def widen(node: Board) -> Board:
        items = []
        for item in node.layout.items:
            if item.board is not None:
                nested = widen(item.board)
                if nested is not item.board:
                    item = item.model_copy(update={"board": nested})
            chart = item.chart
            if (
                isinstance(chart, _BaseChartFields)
                and isinstance(chart.query, SqlQuery)
                and chart.query_name is not None
                and (key := results.key_of(chart.query_name)) in gained
            ):
                authored = {} if chart.query.formats is None else chart.query.formats
                query = chart.query.model_copy(
                    update={"formats": {**gained[key], **authored}}
                )
                item = item.model_copy(
                    update={"chart": chart.model_copy(update={"query": query})}
                )
            items.append(item)
        # Sizing mutates the layout in place; an untouched board stays the caller's.
        if all(new is old for new, old in zip(items, node.layout.items, strict=True)):
            return node
        return node.model_copy(
            update={"layout": node.layout.model_copy(update={"items": items})}
        )

    return widen(board)


def raise_column_format_error(chart: Chart, results: ResolveDataProvider) -> None:
    """Raise the lineage failure recorded for the chart's query, if any.

    Called where a chart resolves, so a bad ``meta.format`` fails the charts
    that read the column and no others.
    """
    if (
        isinstance(chart, _BaseChartFields)
        and isinstance(chart.query, SqlQuery)
        and reads_dbt_node(chart.query.sql, chart.query.setup_sql)
        and chart.query_name is not None
        and results.key_of(chart.query_name) in results.column_format_errors
    ):
        raise results.column_format_errors[results.key_of(chart.query_name)]


def _derive(
    query_name: str,
    query: SqlHostQuery,
    sources: Mapping[str, dict[str, JsonValue]],
    results: QueryResults,
    variables: VariableValues,
    known: Container[str],
) -> dict[str, str] | None:
    """Column -> format lineage derives for the query, keyed as its result names
    them (``result_column_name``). The query's own ``formats:`` columns are never
    derived, so a bad ``meta.format`` under one cannot fail. None, with the
    failure recorded, when lineage fails."""
    authored = query["formats"]
    try:
        base_formats = results.base_column_formats(query["source"])
        if not base_formats:
            return {}
        dialect = sqlglot_dialect(query["dialect"]) or sqlglot_dialect(
            dialect_for_source(query["source"], sources)
        )
        found = lineage_column_formats(
            query["sql"],
            dialect=dialect,
            setup_sql=query["setup_sql"],
            base_formats=base_formats,
            known=known,
            exclude={col.lower() for col in authored},
        )
    except DbtChartsError as exc:
        results.column_format_errors[query_name] = exc
        return None
    try:
        rows = results.execute_query(query_name, variables)
    except DbtChartsError:
        # The chart reports its own failed query when it resolves.
        return found
    if not rows:
        return found
    exact = set(rows[0])
    lowered = {col.lower(): col for col in reversed(list(rows[0]))}
    decided: dict[str, str] = {}
    for col, fmt in found.items():
        if col in exact:
            decided[col] = fmt
        elif col.lower() in lowered:
            decided[lowered[col.lower()]] = fmt
    return decided
