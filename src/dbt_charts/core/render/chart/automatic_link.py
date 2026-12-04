"""Auto-link resolver for charts: filter cell links, FK-dimension drill, and the
unified column-set resolver used by both table rows and non-table chart marks.

Row-grain table detail:
  When a table chart has no explicit ``link:`` and the board has
  ``links.auto: true``, synthesize the canonical row-level link:
    ``/data/<source>/<schema>/<table>/detail/?<key>={{ key }}``
  The table renderer carries it as the chart-root link, which renders as a
  whole-row clickable band — not a per-cell link.

Filter cell links:
  When a board declares variables (typically via ``plan_variables`` in the
  /data table-index template), dimension cells whose column name matches a
  declared variable emit a ``?<col>=<percent-encoded-value>`` link so clicking
  them re-filters the current page in place. The client-side variable
  interceptor in variables.js handles the click.

FK-dimension drill:
  For columns that are declared FK references (from dbt ``relationships:`` tests),
  synthesize per-column drill links:
    ``/data/<source>/<schema>/<ref_table>/detail/?<right_col>={{ fk_col | urlencode }}``
  These are injected as per-column ``link:`` overrides in the chart's resolved
  column configs.

Per-column link precedence (table cells):
  1. Explicit authored ``link:`` on a column config
  2. FK-drill link — on declared-FK dimension columns
  3. Per-column filter link — column is a declared board variable
  4. Text-format link — column formatted `email` (mailto:) or `url`
  A column with none of these is not a cell link. The chart-root link
  (``links.auto`` detail URL) is separate: the renderer paints it as a whole-row
  band beneath the cells, and a cell link — when present — wins the click.

This is render/serve-time (not compile-time) because it needs schema metadata
(column types from the query result) to select URL-safe keys, and FK relationship
metadata (from the dbt manifest) to identify FK columns.

Grain/lineage reasoning (does the SQL prove a row-grain single base entity,
and what output name does a base column end up under) lives in the sibling
``sql_grain`` module — this file consumes ``resolve_cte_spine``,
``resolve_join_spine``, and ``build_col_output_alias_map`` from there.

Entry points:
  - ``resolve_column_set_link(channel_cols, loc, fk_edges, automatic_link, row_detail)``
    — the unified resolver for both table rows and chart marks.  Table callers
    pass ``row_detail=True``; chart marks leave it ``False`` (default).
    The caller resolves location via ``source_schema_table`` first and passes
    the resulting ``loc=(source, schema, table)`` directly.
  - ``source_schema_table(query, schema, require_row_grain)`` — extract (source,
    schema, table) from a query (CTE/plain only), or an empty tuple on bail. Internal
    callers that hold a ``LinkSchemaReader`` use the private
    ``_loc_for_query`` instead, which additionally attempts FK-proven JOIN
    resolution.
  - ``resolve_fk_column_links(source, schema, table, fk_edges)`` — pure resolver
    for per-column FK drill links, callable from tests without the context.
  - ``fetch_column_rows_for_link(schema, query)`` — the planned column metadata
    rows for key selection.
  - ``fk_column_links(query, schema)`` — the planned FK edges as per-column link
    templates.
  - ``with_link_schema(results, ctx, facts, variables)`` — the results plus the
    schema and foreign keys the tables' drill links read, run before render.
  - ``resolve_filter_cell_link(column, value, filter_variables)`` — pure helper
    that returns ``?col=percent-encoded-value`` or ``None``.
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence, Set as AbstractSet
from dataclasses import dataclass, replace
from functools import partial
from typing import TYPE_CHECKING, Any
from urllib.parse import urlencode

from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.engine.document import parse_document
from dbt_charts.core.engine.host_facts import parse_host_facts
from dbt_charts.core.query.column_match import match_column
from dbt_charts.core.render.board_facts import BoardFacts
from dbt_charts.core.render.chart.sql_grain import (
    build_col_output_alias_map,
    parse_sql,
    resolve_cte_spine,
    resolve_join_spine,
)

if TYPE_CHECKING:
    from dbt_charts import _engine
    from dbt_charts.core.engine.host_facts import HostQuery
    from dbt_charts.core.execute.chart_data_provider import ResolveDataProvider
    from dbt_charts.core.execute.link_schema import LinkSchemaReader
    from dbt_charts.core.execute.plan import ExecContext
    from dbt_charts.core.execute.query_plan import QueryPlan
    from dbt_charts.core.execute.query_results import QueryResults
    from dbt_charts.core.query.normalized import AnyQuery
    from dbt_charts.core.template.variables import VariableValues

# Sentinel used by private helpers to signal "bail — no link possible".
# Callers check `if not result` to detect it.
_BAIL: tuple[()] = ()


def resolve_filter_cell_link(
    column: str,
    value: Any,
    filter_variables: AbstractSet[str],
) -> str | None:
    """Return a ``?col=percent-encoded-value`` filter link, or ``None``.

    Returns ``None`` when:
    - ``column`` is not in ``filter_variables``
    - ``value`` is ``None``
    - ``filter_variables`` is empty

    Uses ``urllib.parse.urlencode`` so spaces become ``+`` (application/x-www-
    form-urlencoded) and special chars like ``&``, ``=``, ``/`` are percent-escaped.
    This matches what the client-side variable interceptor in ``variables.js``
    reads back via ``URLSearchParams``.

    Args:
        column: Column name to use as the query-param key.
        value: Raw cell value (any type — converted to str for encoding).
        filter_variables: Set of declared board variable names for this render pass.

    Returns:
        ``?col=encoded-value`` string, or ``None`` when no link should be emitted.
    """
    if not filter_variables or column not in filter_variables or value is None:
        return None
    return "?" + urlencode({column: str(value)})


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


def link_query(query: AnyQuery | LinkQuery) -> LinkQuery | None:
    """*query* as the lookups read it; None for a query that is neither SQL nor schema."""
    from dbt_charts.core.query.normalized import (  # noqa: PLC0415
        is_schema_query,
        is_sql_query,
    )

    if isinstance(query, LinkQuery):
        return query
    if is_sql_query(query):
        return LinkQuery(query.source, sql=query.sql)
    if is_schema_query(query):
        return LinkQuery(query.source, schema_name=query.schema_name, table=query.table)
    return None


def host_link_query(query: HostQuery) -> LinkQuery:
    """A query the compile's host facts describe, as the lookups read it."""
    if query["type"] == "sql":
        return LinkQuery(query["source"], sql=query["sql"])
    if query["type"] == "schema":
        return LinkQuery(
            query["source"], schema_name=query["schema"], table=query["table"]
        )
    return LinkQuery(query["source"])


@dataclass(frozen=True)
class LinkChart:
    """What automatic-link synthesis reads of a chart: its family, its query and the columns
    its `x` and `color` channels are bound to."""

    type: str
    query: LinkQuery | None
    x: str | None
    color: str | None


@dataclass(frozen=True)
class LinkInputs:
    chart: LinkChart
    exclude_x: bool


def _bound_channel(
    reference: object,  # type-state: object_annotation — a channel as authored
    columns: Sequence[str],
    chart_id: str,
) -> str | None:
    """A channel's column as the result spells it; as authored where it names none."""
    if not isinstance(reference, str) or not reference:
        return None
    return match_column(reference, columns, f"chart {chart_id!r}") or reference


def link_chart(chart_id: str, facts: BoardFacts, columns: Sequence[str]) -> LinkChart:
    """The chart with its channels bound to its query's *columns* the way the engine binds them:
    a chart naming none of its channels reads the result's shape, any other names the columns as
    the result spells them. A zero-row result binds nothing."""
    chart = facts.charts[chart_id]
    encoding = facts.document_charts[chart_id]["encoding"]
    query = None if chart["query"] is None else facts.queries_by_name[chart["query"]]
    unbound = any(u["chart"] == chart_id for u in facts.host["unbound_charts"])
    if unbound and columns:
        order = chart["positional_channels"].get(str(len(columns)))
        bound = {} if order is None else dict(zip(order, columns, strict=True))
        x, color = bound.get("x"), bound.get("color")
    else:
        x = _bound_channel(encoding.get("x"), columns, chart_id)
        color = _bound_channel(encoding.get("color"), columns, chart_id)
    return LinkChart(
        chart["type"], None if query is None else host_link_query(query), x, color
    )


def _excludes_x(
    x: str | None,
    rows: Sequence[Mapping[str, object]],  # type-state: object_annotation — query cells
) -> bool:
    """Whether x is a measure rather than an automatic-link identity: a bar's x is always the
    category or time channel, so this is not gated on orientation."""
    return (
        x is not None
        and bool(rows)
        and all(isinstance(row.get(x), float) for row in rows[:10])
    )


def link_inputs(
    chart_id: str,
    facts: BoardFacts,
    rows: Sequence[Mapping[str, object]],  # type-state: object_annotation — query cells
) -> LinkInputs | None:
    """What synthesis reads for the chart when the board's `links.auto` gives it an automatic
    link over *rows*: a chart with a query and no `link:` of its own, a table, or any chart
    keyed by a `color` or by an `x` that is no measure. None otherwise."""
    chart = facts.charts[chart_id]
    if (
        not facts.host["links_auto"]
        or chart["query"] is None
        or chart["link"] is not None
    ):
        return None
    bound = link_chart(chart_id, facts, list(rows[0]) if rows else [])
    exclude_x = _excludes_x(bound.x, rows)
    if chart["type"] != "table" and not (bound.color or (bound.x and not exclude_x)):
        return None
    return LinkInputs(bound, exclude_x)


def table_fk_targets(
    plan: QueryPlan, compiled: _engine.CompiledBoard
) -> list[tuple[str, str, LinkQuery]]:
    """Each drawn table chart that takes foreign-key drill links, as (chart id, its query's
    name, its query): none unless the board sets `links.auto`. The plan's charts are the drawn
    ones: a hidden tab or item is not in it."""
    facts = parse_host_facts(compiled.host_facts_json())
    if not facts["links_auto"]:
        return []
    families = {
        c["id"]: c["type"] for c in parse_document(compiled.document_json())["charts"]
    }
    targets = []
    for chart, reads in plan["chart_queries"].items():
        if families[chart] != "table" or reads["query"] is None:
            continue
        query = facts["queries"][reads["query"]]
        targets.append((chart, query["name"], host_link_query(query)))
    return targets


def _loc_for_query(
    query: AnyQuery | LinkQuery,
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
    target = link_query(query)
    if target is None or target.sql is None or not target.source:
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
    query: AnyQuery | LinkQuery,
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
    target = link_query(query)
    if target is None:
        return _BAIL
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
    query: AnyQuery | LinkQuery,
) -> list[dict[str, str]]:
    """Return column metadata rows for auto-link key selection, or [] on bail.

    Reads the planned schema query (source + schema + table) — the same stable
    metadata path used by the /data/ table-index template's ``queries.columns``
    block. This is stable across cache hits and misses because schema metadata
    comes from the LayeredSchemaResolver, not from the ephemeral per-request
    query cursor.

    Returns rows with ``name`` and ``actual_type`` keys (matching the format
    ``plan_link_keys`` expects), or an empty list when the query doesn't map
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


def resolve_fk_column_links(
    source: str,
    schema: str,
    table: str,
    fk_edges: list[dict[str, str]],
) -> dict[str, str]:
    """Return per-column FK-drill link templates for declared FK columns.

    For each FK edge where ``from_table == table``, produces a link template:
      ``/data/<source>/<schema>/<to_table>/detail/?<to_column>={{ fk_col | urlencode }}``

    Only declared FK relationships (from dbt ``relationships:`` tests) are used.
    All such edges have confidence=1.0 and are unconditionally recommended.

    **Scope limitation — same source/schema assumed for referenced table.**
    The dbt manifest's ``relationships:`` tests record only the referenced table
    name, not its schema or source.  This function reuses the *queried* table's
    ``source`` and ``schema`` for the referenced table.  This is correct for the
    common single-schema project layout (all models in one schema under one
    source), but will produce dead links when FK targets live in a different
    schema or source.  Fixing this properly requires resolving the referenced
    model's full identifier from the manifest — tracked as a follow-up.

    Args:
        source: The data source name (used in the /data/ URL path).
        schema: The schema name (used in the /data/ URL path).
        table: The queried table name. Only FK edges originating from this table
               are considered; edges for other tables are ignored.
        fk_edges: FK relationship dicts as returned by
                  ``extract_all_relationships(manifest)``; each dict has keys
                  ``from_table``, ``from_column``, ``to_table``, ``to_column``.

    Returns:
        A dict mapping FK column name → drill link template string.
        Empty when the table has no declared FK edges.
    """
    links: dict[str, str] = {}
    for edge in fk_edges:
        if edge["from_table"] != table:
            continue
        from_col = edge["from_column"]
        to_table = edge["to_table"]
        to_col = edge["to_column"]
        links[from_col] = (
            f"/data/{source}/{schema}/{to_table}/detail/"
            f"?{to_col}={{{{ {from_col} | urlencode }}}}"
        )
    return links


def resolve_column_set_link(
    channel_cols: dict[str, str],
    loc: tuple[str, str, str],
    fk_edges: list[dict[str, str]],
    automatic_link: bool = False,
    row_detail: bool = False,
) -> str:
    """Synthesize a link template for a set of (channel → column_name) pairs.

    This is the unified resolver for both table rows and chart marks.  A mark /
    row is identified by its dimension values; the resolver returns the best
    link for that identity set.

    The caller resolves the query location first (``source_schema_table`` or,
    for callers holding a ``LinkSchemaReader``, ``_loc_for_query``) — this
    function is pure given those inputs (no SQL parsing here).

    **Precedence:**
    1. ``automatic_link=False`` → empty string (no link)
    2. ``channel_cols`` empty → empty string (no qualifying dims)
    3. Single dimension that is a recommended FK → referenced-entity detail link:
       ``/data/<src>/<schema>/<ref_table>/detail/?<ref_col>={{ <channel> | urlencode }}``
       (for table rows ``row_detail=True``) or without urlencode (chart marks).
    4. ``row_detail=True`` (table key path): all dims → same-table detail link:
       ``/data/<src>/<schema>/<table>/detail/?k={{ k | urlencode }}[&k2=...]``
    5. All other cases (chart path, single plain dim, multiple dims) →
       filter-by-dims link:
       ``/data/<src>/<schema>/<table>/?col1={{ ch1 }}&col2={{ ch2 }}``

    The caller is responsible for the explicit ``link:`` check — this function
    is only called when no authored link exists.

    Chart link templates use channel-name placeholders (``{{ x }}``,
    ``{{ color }}``) rather than column names, because Vega's
    ``_build_href_calc_expr`` maps channel names to actual datum fields at
    render time and applies percent-encoding via a chained replace() ladder.
    There is no ``| urlencode`` in Vega calculate expressions — the replace()
    chain in ``_build_href_calc_expr`` covers the ASCII delimiter set instead.

    Table callers pass channel-name == column-name (``{"id": "id"}``) *unless*
    the row-detail path traced the sought key to a different output alias
    (``{"ticket_id": "id"}`` for a query that does ``id AS ticket_id``) — the
    channel is always the *output* column name (row-detail URLs read the row's
    actual data at render time to fill ``{{ channel }}``), while for
    ``row_detail=True`` the column name is always the *base table's* column
    name (the URL param — the detail view's own variable planner declares its
    ``variables:`` from the base table's schema, so an output alias as the
    param would never match anything it recognizes). They also pass
    ``row_detail=True`` so key columns produce a same-table detail URL with
    ``| urlencode``, not a filter URL.

    Args:
        channel_cols: Ordered mapping of channel name → data column name for
                      the non-measure dimension channels present on this chart/row.
                      e.g. ``{"x": "owner_id"}`` or ``{"x": "region", "color": "plan"}``.
                      For table rows with no aliasing, channel name == column
                      name: ``{"id": "id"}``; with row-grain aliasing, channel
                      is the output name and column name is the base name:
                      ``{"ticket_id": "id"}``.
        loc: Pre-resolved ``(source, schema, table)`` from ``source_schema_table``.
             The caller owns location resolution (and its grain check) so this
             function stays pure.
        fk_edges: Recommended FK edges for the queried table, as returned by
                  ``fetch_fk_edges`` / ``resolve_fk_column_links``.  Only edges
                  where ``from_column`` is in ``channel_cols.values()`` are used.
        automatic_link: Whether auto-linking is enabled for this render pass.
        row_detail: When ``True`` (table path), non-FK key dims produce a
                    same-table detail URL (``/data/.../detail/?k={{ k | urlencode }}``)
                    instead of a filter URL.  Chart marks leave this ``False``.

    Returns:
        A link template string, or ``""`` when no link should be emitted.
        Chart paths use ``{{ channel }}`` placeholders; table paths use
        ``{{ col | urlencode }}`` in detail URLs.
    """
    if not automatic_link or not channel_cols:
        return ""

    source, schema, table = loc

    # Single dimension with a recommended FK → referenced-entity detail link.
    if len(channel_cols) == 1:
        (channel, col_name) = next(iter(channel_cols.items()))
        for edge in fk_edges:
            if edge["from_column"] == col_name:
                to_table = edge["to_table"]
                to_col = edge["to_column"]
                if row_detail:
                    # Table path: urlencode for FK string values.
                    return (
                        f"/data/{source}/{schema}/{to_table}/detail/"
                        f"?{to_col}={{{{ {channel} | urlencode }}}}"
                    )
                # Chart path: _build_href_calc_expr applies the replace() encoding.
                return (
                    f"/data/{source}/{schema}/{to_table}/detail/"
                    f"?{to_col}={{{{ {channel} }}}}"
                )

    if row_detail:
        # Table key path: same-table detail URL with urlencode for all key params.
        # Param key = column name (== channel for table rows).
        params = "&".join(
            f"{col_name}={{{{ {channel} | urlencode }}}}"
            for channel, col_name in channel_cols.items()
        )
        return f"/data/{source}/{schema}/{table}/detail/?{params}"

    # Chart filter-by-all-dimensions: one param per channel.
    # _build_href_calc_expr percent-encodes the values at render time.
    # Param key = column name (human-readable), value = {{ channel }}.
    params = "&".join(
        f"{col_name}={{{{ {channel} }}}}" for channel, col_name in channel_cols.items()
    )
    return f"/data/{source}/{schema}/{table}/?{params}"


def _table_row_detail_link(
    chart_query: AnyQuery | LinkQuery, schema: LinkSchemaReader
) -> str:
    """Synthesize a table's own-row detail link, or ``""`` if none can be
    safely resolved.

    ``_loc_for_query`` bails on aggregated queries — linking aggregate rows
    to a detail page is wrong. FK edges are intentionally not passed to
    ``resolve_column_set_link``: per-column FK-drill links are injected
    separately so the table root link stays own-table only.
    """
    _loc = _loc_for_query(chart_query, schema)
    if not _loc:
        return ""
    column_rows_for_link = fetch_column_rows_for_link(schema, chart_query)
    from dbt_charts.core.link_keys import (  # noqa: PLC0415
        plan_link_keys,
    )

    keys = plan_link_keys(column_rows_for_link)
    target = link_query(chart_query)
    # channel_cols maps { output_alias (the Jinja placeholder, evaluated
    # against the query's actual row data at render time) -> base_column
    # (the URL param name — the detail view at /data/.../detail/ declares
    # its `variables:` from the *base table's* own schema, via
    # plan_key_variables, so the param must be a base-table column name
    # regardless of what the query renamed it to for display). These are
    # two different roles that happen to coincide when nothing is aliased.
    alias_map, identity_safe_for_unlisted = (
        build_col_output_alias_map(target.sql, schema.dialect_of(_loc[0]))
        if target is not None and target.sql is not None
        else ({}, True)
    )
    # FK edges not passed — per-column FK-drill owns those overrides.
    # `keys` may be a composite identity (e.g. two FK columns standing in for
    # a missing single id) — the columns are only a key *together*, so this
    # is all-or-nothing: if any one can't be traced to the output, or two
    # distinct keys collapse onto the same output name, emit no link at all
    # rather than a partial/non-unique one.
    channel_cols: dict[str, str] = {}
    for k in keys:
        col_name = str(k["name"])
        if col_name in alias_map:
            resolved = alias_map[col_name]
        elif identity_safe_for_unlisted:
            resolved = col_name
        else:
            # Proven absent from the output (an explicit projection at some
            # layer never selected this base column) — don't guess.
            return ""
        channel_cols[resolved] = col_name
    if len(channel_cols) != len(keys):
        return ""  # two distinct keys collapsed onto the same output name
    return resolve_column_set_link(
        channel_cols=channel_cols,
        loc=_loc,
        fk_edges=[],
        automatic_link=True,
        row_detail=True,
    )


def synthesize_automatic_link(
    chart: LinkChart,
    schema: LinkSchemaReader,
    exclude_x: bool = False,
) -> str:
    """Synthesize an auto-link template for a chart mark or table row.

    Called only when the board sets ``links.auto`` and the chart has no explicit
    ``link:``.  Returns a Jinja template string when a link can be synthesized,
    or ``""`` when no link should be set.

    **Table path** (``row_detail=True``):
      ``_loc_for_query`` bails on aggregated queries — linking aggregate rows
      to a detail page is wrong. FK edges are intentionally *not* passed
      here: per-column FK-drill links are injected separately so the table
      root link stays own-table only.

    **Chart path** (``row_detail=False``):
      Non-measure dimension channels (``x``, ``color``) are the mark's
      identity.  FK edges are fetched and forwarded so a bar keyed by an FK
      column links directly to the referenced entity's detail page.
      When ``exclude_x=True`` (caller detected a measure on x), ``x`` is
      omitted from the channel set — linking by a continuous measure is wrong.
    """
    _chart_query = chart.query
    if _chart_query is None:
        return ""

    if chart.type == "table":
        return _table_row_detail_link(_chart_query, schema)

    # Non-table chart: non-measure dimension channels are the mark's identity.
    # x and color are family-specific fields not present on all Chart members.
    _x = getattr(chart, "x", None)
    _color = getattr(chart, "color", None)
    dim_cols: dict[str, str] = {}
    if _x and not exclude_x:
        dim_cols["x"] = _x
    if _color:
        dim_cols["color"] = _color
    if not dim_cols:
        return ""

    _loc = source_schema_table(_chart_query, schema, require_row_grain=False)
    if not _loc:
        return ""

    _actual_cols = {r["name"] for r in schema.columns_of(_loc) if "name" in r}

    dim_cols = {ch: col for ch, col in dim_cols.items() if col in _actual_cols}
    if not dim_cols:
        return ""

    _fk_edges = schema.fk_edges_of(_loc[0], _loc[2])

    return resolve_column_set_link(
        channel_cols=dim_cols,
        loc=_loc,
        fk_edges=_fk_edges,
        automatic_link=True,
    )


def fk_column_links(
    query: AnyQuery | LinkQuery,
    schema: LinkSchemaReader,
) -> dict[str, str]:
    """The planned FK edges (dbt manifest + super-schema) as per-column links.

    Reads ``LinkSchemaReader.fk_edges_of`` and ``resolve_fk_column_links``
    after extracting the table location from ``query``.  Both declared dbt
    relationship edges and super-schema recommended heuristic edges are included.

    Deliberately bails on both CTE and JOIN queries: the returned links are
    keyed by the *base table's* FK column name and matched against actual
    *output* column names by callers (`render/layout_sizing.py`). Widening
    to CTE/JOIN queries without the same alias-tracing rigor
    ``build_col_output_alias_map`` applies to the row-detail path risks
    matching an unrelated output column that happens to share a base FK
    column's name after independent aliasing — this function has no such
    tracing, so it stays on plain single-table queries only, where the base
    name is always the output name.

    Returns an empty dict when:
    - The query type is not SchemaQuery or SqlQuery.
    - The SQL has joins, a CTE, or no schema prefix.
    - The project has no dbt manifest or no declared/heuristic FK edges.

    Args:
        query: The chart's resolved query.
        schema: The planned schema, which answers the FK-edge lookup.

    Returns:
        A dict mapping FK column name → FK drill link template string.
    """
    target = link_query(query)
    if target is not None and target.sql is not None:
        from sqlglot import exp  # noqa: PLC0415

        tree = parse_sql(target.sql, None)
        # Only the CTE case needs an explicit check here: source_schema_table
        # (called below, require_row_grain=True) resolves some CTE shapes via
        # resolve_cte_spine, which is exactly the widening this function must
        # not inherit (see docstring). JOIN queries need no matching check —
        # source_schema_table already bails unconditionally on any JOIN.
        if tree is not None and list(tree.find_all(exp.CTE)):
            return {}

    loc = source_schema_table(query, schema)
    if not loc:
        return {}
    src, schema_name, table = loc
    return resolve_fk_column_links(
        src, schema_name, table, schema.fk_edges_of(src, table)
    )


def automatic_link_candidate(
    chart_id: str,
    facts: BoardFacts,
    rows: Sequence[Mapping[str, object]],  # type-state: object_annotation — query cells
    results: ResolveDataProvider,
) -> str | None:
    """The auto-link template the board's `links.auto` gives the chart over *rows*, or None.

    The chart's own `link:` is not read here: an authored one (or `false`) wins over this.
    """
    found = link_inputs(chart_id, facts, rows)
    if found is None:
        return None
    return (
        synthesize_automatic_link(
            found.chart, results.link_schema, exclude_x=found.exclude_x
        )
        or None
    )


def with_link_schema(
    results: QueryResults,
    ctx: ExecContext,
    facts: BoardFacts,
    variables: VariableValues,
) -> QueryResults:
    """*results* plus the schema and foreign keys the board's automatic links read, run now
    so render never asks the warehouse.

    A chart whose rows cannot be read fails in the draw before it reaches the link pass, so it
    needs nothing planned. A lookup that raises ``DbtChartsError`` is recorded on the schema and
    skips only that chart; the draw fails the chart that reads it.
    """
    from dbt_charts.core.execute.link_schema import LinkProbe  # noqa: PLC0415

    if not facts.host["links_auto"]:
        return results
    probe = LinkProbe(ctx)
    for chart_id, chart in facts.charts.items():
        if chart_id not in ctx.plan["chart_queries"]:
            continue
        qn = chart["query"]
        try:
            rows = results.execute_query(qn, variables) if qn else []
        except Exception:  # noqa: BLE001 — a backend may raise anything; the draw reports that chart's failure
            continue
        try:
            found = link_inputs(chart_id, facts, rows)
            if found is not None:
                synthesize_automatic_link(found.chart, probe, exclude_x=found.exclude_x)
        except DbtChartsError:
            continue
    for _, name, query in table_fk_targets(ctx.plan, ctx.compiled):
        try:
            results.execute_query(name, variables)
        except Exception:  # noqa: BLE001 — a backend may raise anything; resolve reports that chart's failure
            continue
        try:
            if fk_column_links(query, probe):
                fetch_column_rows_for_link(probe, query)
        except DbtChartsError:
            continue
    return replace(results, planned_links=probe.freeze())
