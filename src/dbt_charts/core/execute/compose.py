"""Compose a planned SQL query into the one thing a backend executes.

Stage: EXECUTE
Purpose: The only place that resolves dbt refs, composes ``{{ queries.X }}``
    references, translates dialect, renders ``setup_sql`` and applies the
    select-only guard. Adapters consume the ``ResolvedQuery`` and re-prepare
    nothing.
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from typing import TYPE_CHECKING

from dbt_charts.core.diagnostics.base import DbtChartsError, Operation
from dbt_charts.core.dialects import SQLDialect, get_dialect
from dbt_charts.core.execute.dbt_jinja import dbt_macro_kind, has_dbt_jinja
from dbt_charts.core.execute.dbt_utils import (
    DbtRefResolver,
    source_target_path,
)
from dbt_charts.core.execute.metricflow import SemanticLayer
from dbt_charts.core.execute.query_result import (
    QueryParams,
    QueryResult,
    ResolvedRelation,
    RowFetchLimit,
    handle_adapter_error,
    plain_error,
    resolve_effective_row_limit,
)
from dbt_charts.core.execute.sql_literals import (
    INLINE_PLACEHOLDERS,
    inline_params_for_dialect,
)
from dbt_charts.core.execute.sql_translate import (
    QueryRegistry,
    dialect_differs,
    dialect_unsupported,
    engine_dialect,
    render_in_dialect,
)
from dbt_charts.core.query.normalized import (
    SqlQuery,
)
from dbt_charts.core.query.sql_guard import (
    validate_rendered_select_only,
    validate_rendered_setup_sql,
)
from dbt_charts.core.sources.models import SemanticSourceConfig, is_file_source
from dbt_charts.core.template.parameterized import (
    render_parameterized,
    render_parameterized_with_queries,
)
from dbt_charts.core.template.variables import VariableValues
from dbt_charts.core.text.time_zones import TimeZoneName

if TYPE_CHECKING:
    from dbt_charts.core.project import Project
    from dbt_charts.core.sources.models import ResolvedSourceConfig


@dataclass(frozen=True)
class ResolvedQuery:
    """A SQL query with everything client-side done, ready for a backend.

    ``params`` are bindings, written in the placeholder style the composing
    caller asked for; a backend that cannot bind inlines them itself. Relations
    are the dbt refs resolved on the way, kept for provenance. ``time_zone`` is
    the session zone the query runs in: the board's, UTC for a query no board
    owns.
    """

    sql: str
    params: tuple[object, ...]  # type-state: object_annotation — DB-API binds
    setup_sql: tuple[str, ...]
    limit: RowFetchLimit
    time_zone: TimeZoneName
    resolved_relations: tuple[ResolvedRelation, ...] = ()

    def inline(self, dialect_name: str) -> str:
        """The SQL with its inline-style bindings flattened to literals escaped
        for *dialect_name*, for a backend whose driver takes only plain SQL."""
        return inline_params_for_dialect(
            self.sql, list(self.params), INLINE_PLACEHOLDERS, get_dialect(dialect_name)
        )


def _file_source_refs_error(sql: str) -> QueryResult:
    return plain_error(
        f"{dbt_macro_kind(sql)} is not available on file sources: a file "
        "source runs in local DuckDB over its files, which has no dbt "
        "relations. Query the file's table name directly."
    )


def compose(
    sql: str,
    *,
    setup_sql: str | None,
    dialect: str | None,
    strict: bool,
    limit: RowFetchLimit,
    queries: QueryRegistry | None,
    time_zone: TimeZoneName,
    variables: VariableValues | None,
    identifier_options: Mapping[str, Sequence[str]],
    params: QueryParams,
    source_config: ResolvedSourceConfig,
    dialect_name: str,
    render_dialect: SQLDialect,
    refs: DbtRefResolver,
    semantic: SemanticLayer | None,
) -> ResolvedQuery | QueryResult:
    """Resolve, compose, translate, render and guard one SQL query.

    Args:
        sql: The query's SQL, ``{{ queries.X }}`` still unexpanded.
        setup_sql: The preamble that runs before it, already chained.
        dialect: The warehouse the SQL is written in, when not the source's.
        strict: Whether an undefined variable raises.
        limit: The row limit the backend fetches to.
        queries: Supplies the ``{{ queries.X }}`` registry (name to an entry with ``sql``).
        time_zone: The session zone the query runs in.
        variables: Variable values the SQL and ``setup_sql`` render with.
        identifier_options: The names ``identifier()`` may write, by variable.
        params: Bindings the caller already rendered the SQL against, or None
            to render here. Pre-rendered SQL cannot be translated.
        source_config: The query's resolved source.
        dialect_name: The warehouse that parses the final SQL.
        render_dialect: Placeholder style of the SQL and params returned.
        refs: Resolves dbt ``ref()`` / ``source()``.
        semantic: The source's MetricFlow bundle, if it declares one.

    Returns:
        The ``ResolvedQuery``, or the ``QueryResult`` error preparation failed
        with, so one error shape propagates whichever step produced it.
    """
    target_path = source_target_path(source_config)
    bound_variables = variables if variables is not None else {}

    translate = semantic is not None and params is None
    if dialect is not None:
        try:
            translate = translate or dialect_differs(dialect, source_config)
        except DbtChartsError as exc:
            return handle_adapter_error("Dialect translation", exc)

    relations: list[ResolvedRelation] = []
    if translate:
        if params is not None:
            return handle_adapter_error(
                "Dialect translation",
                dialect_unsupported(
                    dialect if dialect is not None else source_config.type,
                    source_config.type,
                    "its SQL arrived already rendered with bound parameters",
                ),
            )
        try:
            read = (
                dialect
                if dialect is not None
                else engine_dialect(source_config.type, source_config)
            )
            sql, rendered_params = render_in_dialect(
                sql,
                read,
                engine_dialect(read, source_config),
                bound_variables,
                identifier_options,
                queries,
                strict,
                refs,
                target_path,
                render_dialect,
                semantic,
            )
        except DbtChartsError as exc:
            return handle_adapter_error("Dialect translation", exc)
        except (ValueError, KeyError, TypeError) as exc:
            return plain_error(str(exc))
    else:
        file_source = is_file_source(source_config)
        if file_source and has_dbt_jinja(sql):
            return _file_source_refs_error(sql)
        try:
            sql, relations = (
                (sql, []) if file_source else refs.resolve(sql, target_path)
            )
        except DbtChartsError as exc:
            return handle_adapter_error("dbt ref resolution", exc)
        if params is None:
            try:
                rendered = render_parameterized_with_queries(
                    sql,
                    dict(bound_variables),
                    queries=dict(queries) if queries else None,
                    dialect=render_dialect,
                    strict=strict,
                    warehouse=get_dialect(dialect_name),
                    identifier_options=identifier_options,
                )
            except (ValueError, KeyError, TypeError) as exc:
                return handle_adapter_error("SQL parameterization", exc)
            sql, rendered_params = rendered.sql, list(rendered.params)
            if queries:
                # A composed `{{ queries.X }}` body arrives unresolved.
                if file_source and has_dbt_jinja(sql):
                    return _file_source_refs_error(sql)
                try:
                    sql, composed_relations = (
                        (sql, []) if file_source else refs.resolve(sql, target_path)
                    )
                except DbtChartsError as exc:
                    return handle_adapter_error("dbt ref resolution", exc)
                relations = [*relations, *composed_relations]
        else:
            rendered_params = list(params)

    setup_statements: tuple[str, ...] = ()
    if setup_sql:
        # DDL takes no bind parameters, so values are inlined as escaped
        # literals: a variable is a value here too, never SQL text.
        warehouse = get_dialect(dialect_name)
        try:
            setup = render_parameterized(
                setup_sql,
                dict(bound_variables),
                dialect=INLINE_PLACEHOLDERS,
                strict=strict,
                warehouse=warehouse,
                identifier_options=identifier_options,
            )
            setup_statements = (
                inline_params_for_dialect(
                    setup.sql, list(setup.params), INLINE_PLACEHOLDERS, warehouse
                ),
            )
        except (ValueError, KeyError, TypeError) as exc:
            return handle_adapter_error("setup_sql parameterization", exc)

    resolved = ResolvedQuery(
        sql=sql,
        params=tuple(rendered_params),
        setup_sql=setup_statements,
        limit=limit,
        time_zone=time_zone,
        resolved_relations=tuple(relations),
    )
    try:
        # setup_sql and the main statement have different allowlists, and the
        # guard parses literals: inline-style placeholders are not SQL any
        # engine reads, so they are flattened for the check only.
        for statement in setup_statements:
            validate_rendered_setup_sql(statement, dialect=dialect_name)
        validate_rendered_select_only(
            resolved.inline(dialect_name)
            if render_dialect is INLINE_PLACEHOLDERS
            else sql,
            dialect=dialect_name,
        )
    except Exception as exc:  # noqa: BLE001 — client-side prep boundary
        # The warehouse was never contacted, so this is not a warehouse
        # rejection; DbtChartsError codes from the guards are preserved.
        return handle_adapter_error(f"{dialect_name} query setup", exc)

    return resolved


def semantic_layer(
    project: Project, source_config: ResolvedSourceConfig
) -> (
    SemanticLayer | None
):  # type-state: optional — None is a source that declares no bundle
    """The source's MetricFlow bundle, loaded; None when it declares none.

    Reloaded when the bundle's files change, reused otherwise.

    Raises:
        ExecutionError: the library is not installed, or the bundle is
            invalid.
    """
    if (
        not isinstance(source_config, SemanticSourceConfig)
        or source_config.metricflow is None
    ):
        return None
    return SemanticLayer.load(project, source_config.metricflow)


def compose_sql(
    sql: str,
    *,
    setup_sql: str | None,
    dialect: str | None,
    strict: bool,
    limit: RowFetchLimit,
    queries: QueryRegistry | None,
    time_zone: TimeZoneName,
    variables: VariableValues | None,
    identifier_options: Mapping[str, Sequence[str]],
    params: QueryParams,
    source_config: ResolvedSourceConfig,
    render_dialect: SQLDialect,
    refs: DbtRefResolver,
    project: Project,
) -> ResolvedQuery | QueryResult:
    """``compose`` for the source's own dialect, loading its MetricFlow bundle."""
    try:
        semantic = semantic_layer(project, source_config)
    except DbtChartsError as exc:
        return handle_adapter_error("MetricFlow", exc)
    return compose(
        sql,
        setup_sql=setup_sql,
        dialect=dialect,
        strict=strict,
        limit=limit,
        queries=queries,
        time_zone=time_zone,
        variables=variables,
        identifier_options=identifier_options,
        params=params,
        source_config=source_config,
        dialect_name=source_config.type,
        render_dialect=render_dialect,
        refs=refs,
        semantic=semantic,
    )


def compose_file_source(
    sql: str,
    *,
    setup_sql: str | None,
    dialect: str | None,
    strict: bool,
    limit: RowFetchLimit,
    queries: QueryRegistry | None,
    time_zone: TimeZoneName,
    variables: VariableValues | None,
    identifier_options: Mapping[str, Sequence[str]],
    params: QueryParams,
    source_config: ResolvedSourceConfig,
    render_dialect: SQLDialect,
    refs: DbtRefResolver,
) -> ResolvedQuery | QueryResult:
    """``compose`` for a file source, whose SQL is DuckDB's: *render_dialect* is the placeholder
    style, DuckDB's for the materializer (what ``materialize_and_run``'s own render would
    have used) or the inline style for a caller that only wants the text."""
    try:
        return compose(
            sql,
            setup_sql=setup_sql,
            dialect=dialect,
            strict=strict,
            limit=limit,
            queries=queries,
            time_zone=time_zone,
            variables=variables,
            identifier_options=identifier_options,
            params=params,
            source_config=source_config,
            dialect_name="duckdb",
            render_dialect=render_dialect,
            refs=refs,
            semantic=None,
        )
    except DbtChartsError as exc:
        return handle_adapter_error(Operation.FILE_SOURCE, exc)


def compose_pydantic(
    query: SqlQuery,
    variables: VariableValues | None,
    params: QueryParams,
    queries: QueryRegistry | None,
    time_zone: TimeZoneName,
    source_config: ResolvedSourceConfig,
    render_dialect: SQLDialect,
    *,
    refs: DbtRefResolver,
    project: Project,
) -> ResolvedQuery | QueryResult:
    """``compose_sql`` over a compiled ``SqlQuery``."""
    return compose_sql(
        query.sql,
        setup_sql=query.setup_sql,
        dialect=query.dialect,
        strict=not query.lenient_variables,
        limit=resolve_effective_row_limit(query.limit),
        queries=queries,
        time_zone=time_zone,
        variables=variables,
        identifier_options={},
        params=params,
        source_config=source_config,
        render_dialect=render_dialect,
        refs=refs,
        project=project,
    )


def file_source_dialect_refusal(dialect: str) -> QueryResult:
    return handle_adapter_error(
        Operation.FILE_SOURCE,
        dialect_unsupported(
            dialect,
            "duckdb",
            "queries on a file source are not translated, so write the SQL in duckdb",
        ),
    )
