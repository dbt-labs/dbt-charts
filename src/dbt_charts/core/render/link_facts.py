"""The facts the engine's automatic links read, gathered where only the host can.

On a ``links.auto`` board the engine decides each chart's link: which charts take one, the row
or mark identity it carries, its template, and the foreign-key drill of a table's columns. What
it cannot know is this module's to report, as plain facts per chart:

  - where a query's rows come from (the single base table the SQL proves, through sqlglot),
  - that table's columns and the foreign keys the manifest declares on it,
  - for a table, what each base column is called in the query's output.

Grain and lineage reasoning (does the SQL prove a row-grain single base entity, and what
output name does a base column end up under) is the sibling ``chart.sql_grain`` module's. A
lookup that fails is the chart error it raised, which the engine raises only for a chart that
takes a link.

``with_link_schema(results, ctx, facts, variables)`` runs the lookups before render, so render
never asks the warehouse, and returns the results holding the facts.
"""

from __future__ import annotations

from dataclasses import dataclass, replace
from functools import partial
from typing import TYPE_CHECKING

from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.link_keys import is_identity_keyable
from dbt_charts.core.render.chart.sql_grain import (
    build_col_output_alias_map,
    parse_sql,
    resolve_cte_spine,
    resolve_join_spine,
)
from dbt_charts.core.render.engine_cell import bind_failure_wire

if TYPE_CHECKING:
    from dbt_charts.core.engine.host_facts import HostQuery
    from dbt_charts.core.execute.link_schema import LinkSchemaReader
    from dbt_charts.core.execute.plan import ExecContext
    from dbt_charts.core.execute.query_results import QueryResults
    from dbt_charts.core.execute.rows_wire import JsonDict
    from dbt_charts.core.render.board_facts import BoardFacts
    from dbt_charts.core.template.variables import VariableValues

# Sentinel used by private helpers to signal "bail — no link possible".
# Callers check `if not result` to detect it.
_BAIL: tuple[()] = ()


def _extract_single_base_table(
    sql: str,
    dialect: str | None,
    require_row_grain: bool = True,
) -> tuple[str, str] | tuple[()]:
    """Extract (schema, table) from SQL with exactly one base table, or _BAIL.

    Bails on subqueries, catalog-qualified 3-part names, missing schema prefix,
    or parse error.

    When ``require_row_grain=True`` (default, table row-grain path):
    - CTE-wrapped queries are resolved via ``resolve_cte_spine`` (in
      ``sql_grain``) when the CTE body is a clean row-grain SELECT over a
      single schema-qualified table.
    - JOIN queries always bail here; callers with a ``LinkSchemaReader`` use
      ``_loc_for_query`` for FK-proven JOIN resolution.
    - Plain aggregated queries (GROUP BY / DISTINCT / aggregate functions) bail
      because the rows are not row-grain and a per-row detail link would be wrong.

    When ``require_row_grain=False`` (chart mark path), CTEs and JOINs still bail
    unconditionally — the chart mark auto-link path is unchanged.  Aggregation is
    allowed for chart bars identified by their dimension channel values.

    Catalog-qualified names are always rejected — the catalog would be silently
    dropped from the URL, producing an ambiguous path.

    Args:
        sql: Raw SQL string (Jinja tokens are stripped before parsing).
        dialect: The sqlglot dialect of the query's source.
        require_row_grain: When True, enforce row-grain; CTEs may resolve.
    """
    from sqlglot import exp

    tree = parse_sql(sql, dialect)
    if tree is None:
        return _BAIL

    has_ctes = bool(list(tree.find_all(exp.CTE)))
    has_joins = bool(list(tree.find_all(exp.Join)))

    if has_ctes:
        # Chart mark path: CTE bail is unchanged.
        if not require_row_grain:
            return _BAIL
        return resolve_cte_spine(tree)

    if has_joins:
        # FK-proven JOIN resolution needs the FK edges; callers use _loc_for_query.
        return _BAIL

    if list(tree.find_all(exp.Subquery)):
        return _BAIL
    if require_row_grain:
        # Aggregation collapses grain — link would point at a wrong detail page.
        if list(tree.find_all(exp.Group)):
            return _BAIL
        if list(tree.find_all(exp.Distinct)):
            return _BAIL
        if list(tree.find_all(exp.AggFunc)):
            return _BAIL

    tables = list(tree.find_all(exp.Table))
    if len(tables) != 1:
        return _BAIL

    t = tables[0]
    table_name = t.name
    schema_name = t.db  # sqlglot calls the schema qualifier `.db`
    catalog_name = t.catalog  # non-empty for mydb.schema.table 3-part names

    if not table_name or not schema_name:
        return _BAIL
    # Bail on catalog-qualified names — the catalog would be silently dropped
    # from the URL, producing an ambiguous path.
    if catalog_name:
        return _BAIL

    return schema_name, table_name


@dataclass(frozen=True)
class LinkQuery:
    """What the link lookups read of a query: its source and, for a SQL query, its text, or for a
    schema query the relation it inspects. A host fact builds one without a compiled query."""

    source: str | None
    sql: str | None = None
    schema_name: str | None = None
    table: str | None = None


def host_link_query(query: HostQuery) -> LinkQuery:
    """A query the compile's host facts describe, as the lookups read it."""
    if query["type"] == "sql":
        return LinkQuery(query["source"], sql=query["sql"])
    if query["type"] == "schema":
        return LinkQuery(
            query["source"], schema_name=query["schema"], table=query["table"]
        )
    return LinkQuery(query["source"])


def _loc_for_query(
    query: LinkQuery,
    schema: LinkSchemaReader,
) -> tuple[str, str, str] | tuple[()]:
    """Combined location resolver: CTE/plain then FK-proven JOIN.

    Callers that hold a ``LinkSchemaReader`` use this instead of calling
    ``source_schema_table`` directly — always the row-grain table path (the
    chart-mark path, ``require_row_grain=False``, calls ``source_schema_table``
    directly instead; JOINs stay bail-closed there and this combined resolver
    doesn't apply).

    Tries ``source_schema_table`` first (CTE and plain queries); when that
    bails, attempts FK-proven JOIN resolution.

    Args:
        query: The compiled query to inspect.
        schema: The planned schema, for the FK edges JOIN resolution proves with.
    """
    loc = source_schema_table(query, schema, require_row_grain=True)
    if loc:
        return loc
    target = query
    if target.sql is None or not target.source:
        return _BAIL
    tree = parse_sql(target.sql, schema.dialect_of(target.source))
    if tree is None:
        return _BAIL
    result = resolve_join_spine(tree, partial(schema.fk_edges_of, target.source))
    if not result:
        return _BAIL
    schema_name, table = result
    return target.source, schema_name, table


def source_schema_table(
    query: LinkQuery,
    schema: LinkSchemaReader,
    require_row_grain: bool = True,
) -> tuple[str, str, str] | tuple[()]:
    """Extract (source, schema, table) from a query, or an empty tuple on bail.

    Handles schema queries and SQL queries over a single base table or a
    single-CTE wrapper over a single base table.  JOIN queries always bail here;
    callers with a ``LinkSchemaReader`` use ``_loc_for_query`` to also attempt
    FK-proven JOIN resolution.

    When ``require_row_grain=False``, aggregated SQL queries are allowed (chart
    mark path) but CTEs and JOINs still bail unconditionally.

    Args:
        query: The compiled query to inspect.
        schema: The planned schema, which names the source's dialect.
        require_row_grain: Enforce row-grain; enables CTE resolution.
    """
    target = query
    if target.sql is None:
        if not target.source or not target.schema_name or not target.table:
            return _BAIL
        return target.source, target.schema_name, target.table

    if not target.source:
        return _BAIL
    result = _extract_single_base_table(
        target.sql,
        schema.dialect_of(target.source),
        require_row_grain=require_row_grain,
    )
    if not result:
        return _BAIL
    schema_name, table = result
    return target.source, schema_name, table


def fetch_column_rows_for_link(
    schema: LinkSchemaReader,
    query: LinkQuery,
) -> list[dict[str, str]]:
    """Return column metadata rows for auto-link key selection, or [] on bail.

    Reads the planned schema query (source + schema + table) — the same stable
    metadata path used by the /data/ table-index template's ``queries.columns``
    block. This is stable across cache hits and misses because schema metadata
    comes from the LayeredSchemaResolver, not from the ephemeral per-request
    query cursor.

    Returns rows with ``name`` and ``actual_type`` keys (the shape the schema
    envelope carries), or an empty list when the query doesn't map
    to a resolvable base table (non-SQL/schema queries, tables without schema
    prefix, unresolvable CTEs/JOINs, or resolver errors).

    Args:
        schema: The planned schema, which answers the column lookup.
        query: The chart's resolved query. Only ``SchemaQuery`` and
            ``SqlQuery`` over a single base table are handled.
    """
    loc = _loc_for_query(query, schema)
    if not loc:
        return []
    return [
        {"name": row["name"], "actual_type": row["actual_type"]}
        for row in schema.columns_of(loc)
        if "name" in row and "actual_type" in row
    ]


def _location(loc: tuple[str, str, str]) -> JsonDict:
    source, schema, table = loc
    return {"source": source, "schema": schema, "table": table}


def _foreign_keys(edges: list[dict[str, str]]) -> list[JsonDict]:
    return [
        {
            name: edge[name]
            for name in ("from_table", "from_column", "to_table", "to_column")
        }
        for edge in edges
    ]


def _row_grain(query: LinkQuery, schema: LinkSchemaReader) -> JsonDict | None:
    """Where a table's rows come from and what its base columns are called in its output,
    or None when the SQL proves no single row-grain base table."""
    loc = _loc_for_query(query, schema)
    if not loc:
        return None
    outputs, unlisted_kept = (
        build_col_output_alias_map(query.sql, schema.dialect_of(loc[0]))
        if query.sql is not None
        else ({}, True)
    )
    return {
        "location": _location(loc),
        "columns": [
            {
                "name": column["name"],
                "identity_keyable": is_identity_keyable(column["actual_type"]),
            }
            for column in fetch_column_rows_for_link(schema, query)
        ],
        "outputs": outputs,
        "unlisted_kept": unlisted_kept,
    }


def _drill(query: LinkQuery, schema: LinkSchemaReader) -> JsonDict | None:
    """The single plain table a table's SQL reads, with its foreign keys: none for a CTE or a
    JOIN, whose output names the base table's do not prove."""
    if query.sql is not None:
        from sqlglot import exp  # noqa: PLC0415

        tree = parse_sql(query.sql, None)
        if tree is not None and list(tree.find_all(exp.CTE)):
            return None
    loc = source_schema_table(query, schema)
    if not loc:
        return None
    return {
        "location": _location(loc),
        "foreign_keys": _foreign_keys(schema.fk_edges_of(loc[0], loc[2])),
    }


def _mark_table(query: LinkQuery, schema: LinkSchemaReader) -> JsonDict | None:
    """The base table a chart's marks are rows of (aggregation allowed), with its columns and
    foreign keys."""
    loc = source_schema_table(query, schema, require_row_grain=False)
    if not loc:
        return None
    return {
        "location": _location(loc),
        "columns": [row["name"] for row in schema.columns_of(loc) if "name" in row],
        "foreign_keys": _foreign_keys(schema.fk_edges_of(loc[0], loc[2])),
    }


def _table_facts(query: LinkQuery, schema: LinkSchemaReader, linked: bool) -> JsonDict:
    facts: JsonDict = {}
    drill = _drill(query, schema)
    if drill is not None:
        facts["drill"] = drill
    if linked or (drill is not None and drill["foreign_keys"]):
        row = _row_grain(query, schema)
        if row is not None:
            facts["row"] = row
    return facts


def _names_a_dimension(chart_id: str, facts: BoardFacts) -> bool:
    encoding = facts.document_charts[chart_id]["encoding"]
    return (
        bool(encoding.get("x"))
        or bool(encoding.get("color"))
        or any(u["chart"] == chart_id for u in facts.host["unbound_charts"])
    )


def with_link_schema(
    results: QueryResults,
    ctx: ExecContext,
    facts: BoardFacts,
    variables: VariableValues,
) -> QueryResults:
    """*results* plus, for each chart the board's automatic links may reach, the facts the
    engine decides its link from, gathered now so render never asks the warehouse.

    A chart whose rows cannot be read fails in the draw before it reaches the link pass, so it
    needs nothing planned. A lookup that raises ``DbtChartsError`` is that chart's `error`
    fact: the engine raises it for a chart that takes a link.
    """
    from dbt_charts.core.execute.link_schema import LinkProbe  # noqa: PLC0415

    if not facts.host["links_auto"]:
        return results
    probe = LinkProbe(ctx)
    gathered: dict[str, JsonDict] = {}
    for chart_id, chart in facts.charts.items():
        name = chart["query"]
        if (
            chart_id not in ctx.plan["chart_queries"]
            or name is None
            or chart["type"] == "callout"
        ):
            continue
        is_table = chart["type"] == "table"
        unauthored = chart["link"] is None
        if not is_table and not (unauthored and _names_a_dimension(chart_id, facts)):
            continue
        try:
            results.execute_query(name, variables)
        except Exception:  # noqa: BLE001 — a backend may raise anything; the draw reports that chart's failure
            continue
        query = host_link_query(facts.queries_by_name[name])
        try:
            if is_table:
                gathered[chart_id] = _table_facts(query, probe, unauthored)
            elif (mark := _mark_table(query, probe)) is not None:
                gathered[chart_id] = {"mark": mark}
        except DbtChartsError as error:
            gathered[chart_id] = {"error": bind_failure_wire(None, error)}
    return replace(results, link_facts=gathered)
