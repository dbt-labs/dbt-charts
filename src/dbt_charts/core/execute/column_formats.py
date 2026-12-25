"""Derive query column formats and descriptions from dbt metadata lineage."""

from __future__ import annotations

from collections.abc import Container, Mapping
from typing import TYPE_CHECKING

from dbt_charts.core.column_lineage import (
    lineage_column_descriptions,
    lineage_column_formats,
)
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.engine.host_facts import SqlHostQuery, sql_texts
from dbt_charts.core.execute.dbt_jinja import has_dbt_jinja
from dbt_charts.core.execute.query_results import QueryResults
from dbt_charts.core.query.sql_guard import dialect_for_source, sqlglot_dialect
from dbt_charts.core.template.variables import VariableValues

if TYPE_CHECKING:
    from dbt_charts.core.execute.query_plan import JsonValue


def reads_dbt_node(sql: str, setup_sql: str | None) -> bool:
    """Only a dbt node carries a format, and one reaches SQL through ref()/source()."""
    return has_dbt_jinja(sql) or (setup_sql is not None and has_dbt_jinja(setup_sql))


def dbt_column_formats(
    results: QueryResults, variables: VariableValues
) -> dict[str, dict[str, str]]:
    """The formats lineage derives for each dbt-reading query a drawn chart reads that the
    query's own ``formats:`` does not set, by plan key.

    Lineage runs once per query, before anything resolves, against the format names the
    board resolves (the root's ``style.formats`` and the engine's; nested boards inherit them):
    a name outside those fails the query's charts in every placement.
    """
    plan = results.plan
    facts = results.facts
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
    return _result_column_names(found, results, query_name, variables)


def _result_column_names(
    found: dict[str, str],
    results: QueryResults,
    query_name: str,
    variables: VariableValues,
) -> dict[str, str]:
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


def dbt_column_descriptions(
    results: QueryResults, variables: VariableValues
) -> dict[str, dict[str, str]]:
    """Identity-derived dbt descriptions for the queries drawn charts read, by plan key."""
    plan = results.plan
    sources = {**plan["sources"]["project"], **plan["sources"]["inline"]}
    queries = sql_texts(results.facts["queries"])
    derived: dict[str, dict[str, str]] = {}
    for reads in plan["chart_queries"].values():
        key = reads["query"]
        if key is None or key in derived or key not in queries:
            continue
        derived[key] = {}
        query = queries[key]
        if not reads_dbt_node(query["sql"], query["setup_sql"]):
            continue
        base = results.base_column_descriptions(query["source"])
        if not base:
            continue
        dialect = sqlglot_dialect(query["dialect"]) or sqlglot_dialect(
            dialect_for_source(query["source"], sources)
        )
        found = lineage_column_descriptions(
            query["sql"], dialect, query["setup_sql"], base
        )
        derived[key] = _result_column_names(found, results, key, variables)
    return {key: columns for key, columns in derived.items() if columns}
