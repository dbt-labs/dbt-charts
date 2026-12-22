"""Run stage: execute the lookup's misses and report one outcome per query.

Stage: EXECUTE (run)
Purpose: Take the ``Miss``es a lookup could not answer and return
    ``Mapping[name, Outcome]`` with ``Outcome = Rows | Failed``. How one miss
    executes is the caller's ``execute``; this module owns what surrounds it:
    the worker pool, the ``{{ queries.X.cache }}`` dependency waves, and the
    failure boundary, so no error is raised past ``run``.

    It also owns the observed call a miss makes: every route (a warehouse
    backend, a file source, ``values``, ``schema``) runs through ``run_route``,
    and ``run_query`` runs one ad-hoc query the same way.

Entry Points:
    - run(misses, execute, settle, max_workers) -> dict[str, Outcome]
    - run_route(env, route, query, ...) -> QueryResult
    - run_query(env, query, ...) -> QueryResult
    - run_planned(env, plan, name, ...) -> QueryResult
    - settle(ctx, ledger, miss, outcome) -> None
    - execute_miss(ctx, ledger, miss) -> Outcome
    - run_misses(ctx, ledger, found, max_workers) -> dict[str, Outcome]
"""

from __future__ import annotations

import contextvars
import logging
import re
import time
from collections.abc import Callable, Generator, Mapping, Sequence
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from dataclasses import dataclass, replace
from datetime import UTC, datetime
from graphlib import TopologicalSorter
from typing import TYPE_CHECKING, Literal

from dbt_charts.core.attribution import attribute
from dbt_charts.core.column_types import (
    ColumnType,
    TruncatedReason,
    declared_literal_cells,
)
from dbt_charts.core.diagnostics.base import DbtChartsError, Operation
from dbt_charts.core.diagnostics.codes import (
    ERR_BINDER_UNKNOWN_RELATION,
    ERR_QUERY_DURATION_EXCEEDED,
    ERR_QUERY_FORMAT_COLUMN_MISSING,
    ERR_VARIABLE_OPTIONS_TYPE_CHANGED,
)
from dbt_charts.core.diagnostics.execution import ExecutionError, QueryError
from dbt_charts.core.dialects import SQLDialect, get_dialect
from dbt_charts.core.execute.backends.dbt_adapter_factory import ConnectionSetupFailed
from dbt_charts.core.execute.cache_backend import (
    CacheRows,
    ResultRows,
    TruncationInfo,
)
from dbt_charts.core.execute.compose import (
    ResolvedQuery,
    compose_file_source,
    compose_pydantic,
    compose_sql,
    file_source_dialect_refusal,
)
from dbt_charts.core.execute.incremental import (
    incremental_safety_reason,
    run_incremental_tail,
)
from dbt_charts.core.execute.lookup import (
    Ledger,
    Lookup,
    Miss,
    cache_failure,
    cache_outcome,
    lookup_names,
    memo_key,
)
from dbt_charts.core.execute.observability import WarehouseObserver, notify_observers
from dbt_charts.core.execute.plan import (
    ExecContext,
    QueryRun,
    cache_policy,
    get_query,
    probe_context,
    require_cache_refs,
)
from dbt_charts.core.execute.plan_reader import (
    board_clock as planned_clock,
    compose_fields,
    expanded_sql,
    identifier_options,
    local_name,
    plan_variables,
    reachable,
    replaced_sql,
    typed_plan,
)
from dbt_charts.core.execute.plan_sources import (
    resolve_query_source,
    source_not_named_error,
)
from dbt_charts.core.execute.plan_summary import plan_summary
from dbt_charts.core.execute.query_plan import PlannedQuery, QueryPlan
from dbt_charts.core.execute.query_result import (
    UNKNOWN_RELATION_MANIFEST_NOTE,
    QueryDurationExceeded,
    QueryParams,
    QueryResult,
    ResolvedRelation,
    RowFetchLimit,
    adapter_unavailable,
    classify_warehouse_error,
    connection_failure,
    handle_adapter_error,
    plain_error,
    primary_truncation_reason,
    resolve_effective_row_limit,
    take,
    with_note,
)
from dbt_charts.core.execute.result import rows_to_query_result
from dbt_charts.core.execute.schema_adapter import schema_rows
from dbt_charts.core.execute.source_resolver import AD_HOC_QUERY_NAME, DbtContext
from dbt_charts.core.execute.sql_literals import INLINE_PLACEHOLDERS
from dbt_charts.core.execute.sql_translate import (
    bind_inline_params,
    dialect_differs,
    dialect_unsupported,
    translate_sql,
)
from dbt_charts.core.models.primitives import Regional
from dbt_charts.core.query.column_match import missing_format_columns
from dbt_charts.core.query.normalized import (
    AnyQuery,
    SchemaQuery,
    SqlQuery,
    ValuesQuery,
)
from dbt_charts.core.query.sql_guard import sqlglot_dialect
from dbt_charts.core.sources.models import (
    AttributedSourceConfig,
    CsvSourceConfig,
    DbtTargetSourceConfig,
    JsonSourceConfig,
    ParquetSourceConfig,
    ResolvedSourceConfig,
    is_file_source,
)
from dbt_charts.core.template.daterange import (
    BoardClock,
    board_clock,
    board_clock_in_scope,
)
from dbt_charts.core.template.variables import (
    VariableValues,
    option_member_type,
    option_value_column,
)
from dbt_charts.core.text.time_zones import UTC as UTC_ZONE, TimeZoneName

if TYPE_CHECKING:
    from dbt_charts.core.execute.env import ExecEnv

_logger = logging.getLogger(__name__)

# The sentinel `{{ queries.X.cache }}` renders to in a composing query's SQL.
_CACHE_REF_RE: re.Pattern[str] = re.compile(r"__dct_cache_ref__(\w+)__")

# Names the threads of the per-render query pool. A host that opens a
# thread-local resource per query (e.g. a per-thread DB connection) can key its
# cleanup on this prefix, so it reaps only pool workers and never the
# request/task thread that runs the synchronous cache-hit pre-pass.
RENDER_POOL_THREAD_PREFIX = "dct-render"


@dataclass(frozen=True)
class Rows:
    """A miss that ran and produced rows."""

    result: ResultRows
    # None when the rows extend a stored set whose age the lookup already recorded.
    data_as_of: datetime | None
    relations: Sequence[ResolvedRelation] = ()
    # Set when the ceilings (or the adapter) cut the rows.
    truncation: TruncationInfo | None = None


@dataclass(frozen=True)
class Failed:
    """A miss that raised. ``record`` is the failure as the store should keep it
    and the data ages count it: set for the query's own failures, None for a
    failure of the machinery around the query (an incremental tail, a cache-ref
    upstream), which is neither stored nor counted."""

    error: Exception
    record: Exception | None


Outcome = Rows | Failed


def settle(ctx: ExecContext, ledger: Ledger, miss: Miss, outcome: Outcome) -> None:
    """The one place an outcome reaches the memo, the persistent store and the
    data ages. Nothing in the execute path writes any of them.

    The memo is unconditional (the render's identity guarantee); the store is
    written only under the plan's ``use_store``: a disabled policy or a
    call-level ``use_cache=False`` writes nothing (no-store, not
    store-and-ignore).
    """
    name, entry = miss.name, miss.entry
    use_store = miss.planned.use_store
    if isinstance(outcome, Rows):
        ledger.memo[memo_key(entry, miss.cache_key)] = outcome.result
        if outcome.relations:
            ledger.provenance[name] = list(outcome.relations)
        if outcome.truncation is not None:
            ledger.truncations[name] = outcome.truncation
        if use_store:
            truncation = ledger.truncations.get(name)
            cache_outcome(
                ctx,
                name,
                entry,
                outcome.result,
                miss.cache_key,
                truncated_reason=truncation.reason if truncation else None,
            )
        if outcome.data_as_of is not None:
            ledger.ages.append((name, outcome.data_as_of, cache_policy(entry), False))
    else:
        # A composing query in a later wave reads its upstream's failure here.
        ledger.errors[name] = outcome.error
        if outcome.record is not None:
            if use_store:
                cache_failure(ctx, name, entry, miss.cache_key, outcome.record)
            ledger.ages.append((name, ctx.clock(), cache_policy(entry), False))


def _waves(misses: Sequence[Miss]) -> list[list[Miss]]:
    """Layer *misses* so a ``{{ queries.X.cache }}`` upstream runs and settles
    before its consumer. Upstreams that are not misses (served by lookup) gate
    nothing."""
    by_name = {miss.name: miss for miss in misses}
    graph: dict[str, set[str]] = {
        miss.name: {name for name in miss.planned.upstreams if name in by_name}
        for miss in misses
    }
    sorter = TopologicalSorter(graph)
    sorter.prepare()
    waves: list[list[Miss]] = []
    while sorter.is_active():
        ready = sorter.get_ready()
        waves.append([by_name[name] for name in ready])
        sorter.done(*ready)
    return waves


def run(
    misses: Sequence[Miss],
    execute: Callable[[Miss], Outcome],
    settle: Callable[[Miss, Outcome], None],
    max_workers: int | None = None,
) -> dict[str, Outcome]:
    """Execute *misses*; every one lands in the result as ``Rows`` or ``Failed``.

    ``execute`` runs one miss; whatever it raises becomes an uncacheable
    ``Failed``. ``settle`` is called once per miss, on the thread that ran it,
    as soon as its outcome is known, so a later wave (and the ledger's memo)
    sees an upstream's rows. With ``max_workers=None`` everything runs on the
    calling thread; otherwise each wave fans across a pool of that width.
    """
    outcomes: dict[str, Outcome] = {}

    def run_one(miss: Miss) -> None:
        try:
            outcome = execute(miss)
        except Exception as exc:  # noqa: BLE001 — a backend may raise anything
            outcome = Failed(exc, None)
        outcomes[miss.name] = outcome
        try:
            settle(miss, outcome)
        except Exception as exc:  # noqa: BLE001 — a store write may raise anything
            # The rows are already in hand and memoized; the store only saves a
            # later render the query, so its failure must not fail this one.
            _logger.warning("could not store query %r: %s", miss.name, exc)

    if not misses:
        return outcomes
    if max_workers is None:
        for wave in _waves(misses):
            for miss in wave:
                run_one(miss)
        return outcomes
    with ThreadPoolExecutor(
        max_workers=max_workers, thread_name_prefix=RENDER_POOL_THREAD_PREFIX
    ) as pool:
        for wave in _waves(misses):
            # `ContextVar` does not cross `submit` on its own — a copy per task,
            # so `attribute()`'s scope reaches every worker without the workers
            # stepping on each other's Context via concurrent `.run()`.
            futures = [
                pool.submit(contextvars.copy_context().run, run_one, miss)
                for miss in wave
            ]
            for future in futures:
                future.result()
    return outcomes


def check_formats(ctx: ExecContext, name: str, result: ResultRows) -> None:
    """Raise when the query's ``formats:`` names a column the rows lack."""
    if result.rows:
        for column in missing_format_columns(
            name, get_query(ctx, name)["formats"], result.rows[0]
        ):
            raise QueryError.from_code(
                ERR_QUERY_FORMAT_COLUMN_MISSING,
                query=name,
                column=column,
                columns=", ".join(sorted(result.rows[0])),
            )


def format_checked(ctx: ExecContext, name: str, outcome: Outcome) -> Outcome:
    if isinstance(outcome, Failed):
        return outcome
    try:
        check_formats(ctx, name, outcome.result)
    except QueryError as exc:
        return Failed(exc, None)
    return outcome


def require_translated_path(
    entry: PlannedQuery,
    source_config: ResolvedSourceConfig | None,
    query_name: str,
) -> None:
    """Refuse an incremental `dialect:` query that differs from the warehouse."""
    if not (
        entry["type"] == "sql"
        and entry["dialect"] is not None
        and isinstance(entry["incremental"], str)
    ):
        return
    try:
        if source_config is not None and not dialect_differs(
            entry["dialect"], source_config
        ):
            return
        err = dialect_unsupported(
            entry["dialect"],
            "the source's warehouse",
            "incremental refresh wraps the SQL in warehouse SQL, so write it "
            "in the source's dialect",
        )
    except ExecutionError as exc:
        err = exc
    raise QueryError(str(err), query_name, code=err.code)


def execute_miss(ctx: ExecContext, ledger: Ledger, miss: Miss) -> Outcome:
    """Execute one miss: cache-ref composition, or a warehouse run (an
    incremental tail when the store held prior rows), else a failure. Writes
    no cache; ``settle`` does."""
    planned = miss.planned
    query_name, entry = planned.name, planned.entry
    resolve_source = planned.source

    def failed(error: Exception) -> Failed:
        if isinstance(error, QueryError):
            return Failed(error, error)
        wrapped = QueryError(
            str(error),
            query_name,
            code=error.code if isinstance(error, DbtChartsError) else None,
        )
        wrapped.__cause__ = error
        return Failed(wrapped, error)

    # An options query's failure propagates: run() records it uncached, as
    # that query's failure, not this one's.
    member_types, probed = _option_probes(ctx, ledger, planned)
    try:
        query_plan = typed_plan(ctx.plan, member_types)
    except DbtChartsError as e:
        return failed(e)

    # Cache-ref composition ({{ queries.X.cache }}, also inside an inlined
    # {{ queries.Y }}) is decided by the plan's upstreams. The composing query runs
    # over the upstream rows in an isolated in-process DuckDB — never
    # string-interpolated onto the source adapter or an application-database
    # connection. It is incompatible with an incremental tail: the whole
    # composing query reruns over the cached upstream rows, so no watermark
    # predicate can be appended.
    if planned.upstreams:
        assert entry["type"] == "sql"
        composed, reason = _execute_cache_ref_query(
            ctx, ledger, entry, planned.upstreams, query_name, query_plan, probed
        )
        for upstream in planned.upstreams:
            if (cut := ledger.truncations.get(upstream)) is not None:
                reason = primary_truncation_reason(reason, cut.reason)
        truncation = (
            None
            if reason is None
            else TruncationInfo(
                query_name, len(composed.rows), reason, tuple(planned.upstreams)
            )
        )
        return Rows(composed, ctx.clock(), truncation=truncation)

    try:
        source_config = resolve_source()
        require_translated_path(entry, source_config, query_name)
    except Exception as e:  # noqa: BLE001 — a resolver may raise anything (SSRF guard, DNS)
        return failed(e)

    tail = miss.tail
    if tail is not None and tail.watermark is not None:
        # The lookup built a tail only for an SQL query.
        assert entry["type"] == "sql"
        key_column = entry["incremental"]
        assert key_column is not None
        # The dialect the adapter will actually execute against — the safety
        # predicate and the tail SQL must agree with it, or a
        # dialect-specific LIMIT spelling (T-SQL TOP) slips the safety guard
        # and a non-ANSI identifier quote gets silently misread.
        dialect = None if source_config is None else sqlglot_dialect(source_config.type)
        sql = expanded_sql(ctx.plan, query_name)
        reason = incremental_safety_reason(sql, dialect)
        if reason is None:
            limited, truncation = run_incremental_tail(
                query_name,
                sql,
                key_column,
                tail,
                dialect,
                lambda tail_sql: run_planned(
                    ctx.env,
                    replaced_sql(query_plan, query_name, tail_sql),
                    query_name,
                    source_config=source_config,
                    row_limit=ctx.row_limit,
                    probed=probed,
                ),
            )
            return Rows(limited, None, truncation=truncation)
        _logger.debug(
            "%s: SQL contains %s — ineligible for incremental tail; full refresh",
            query_name,
            reason,
        )

    try:
        result = run_planned(
            ctx.env,
            query_plan,
            query_name,
            source_config=source_config,
            row_limit=ctx.row_limit,
            probed=probed,
        )
    except Exception as e:  # noqa: BLE001 — an adapter may raise anything
        return failed(e)
    if not result.is_success:
        assert result.error is not None
        result.error.fields.setdefault("query_name", query_name)
        return Failed(result.error, result.error)

    truncation = (
        None
        if result.truncated_reason is None
        else TruncationInfo(query_name, len(result.data), result.truncated_reason)
    )
    return Rows(
        ResultRows(result.data, result.schema),
        ctx.clock(),
        result.resolved_relations,
        truncation,
    )


def _option_probes(
    ctx: ExecContext, ledger: Ledger, planned: QueryRun
) -> tuple[dict[str, str], dict[str, list[str]]]:
    """What each untyped choice variable *planned* binds reads off its type probe, as the
    probe declares it: the member type its options column types the value as (a text column
    types nothing), and the column's text values, the names ``identifier()`` may write."""
    member_types: dict[str, str] = {}
    texts: dict[str, list[str]] = {}
    for variable, options in planned.option_types.items():
        result = _probe_rows(ledger, options)
        column = option_value_column(
            list(result.schema),
            options.name,
            variable,
            ctx.plan["variable_queries"][variable]["options_column"],
        )
        member_type = option_member_type(result.schema[column].kind)
        if member_type is not None:
            member_types[variable] = member_type
        texts[variable] = [
            cell for row in result.rows if isinstance(cell := row[column], str)
        ]
    return member_types, texts


def run_and_settle(
    ctx: ExecContext,
    ledger: Ledger,
    misses: Sequence[Miss],
    max_workers: int | None,
) -> dict[str, Outcome]:
    """Run *misses* and settle each outcome. A miss carries the plan that keyed
    it, so its source is resolved once and its key is the one lookup read."""

    def execute(miss: Miss) -> Outcome:
        with board_clock(planned_clock(ctx.plan)):
            return _type_checked(ctx, ledger, miss, execute_miss(ctx, ledger, miss))

    return run(
        misses,
        execute,
        lambda miss, outcome: settle(ctx, ledger, miss, outcome),
        max_workers,
    )


def run_misses(
    ctx: ExecContext, ledger: Ledger, found: Lookup, max_workers: int | None
) -> dict[str, Outcome]:
    """Run what *found* could not answer, in a pool (on the calling thread when
    *max_workers* is None).

    Every miss runs, and every failure is replayed: both land in the error
    memo, so a later read raises the stored error instead of re-executing. A
    failure never blocks its siblings.

    Returns:
        One outcome per missed or failed query: ``Rows``, or ``Failed`` for a
        replayed failure, a failed run or a ``formats:`` column the rows lack.
    """
    replayed = {
        name: Failed(failure.error, None) for name, failure in found.failures.items()
    }
    ledger.errors.update({name: failed.error for name, failed in replayed.items()})
    results: dict[str, Outcome] = {**replayed}
    probes = {
        probe.name: probe
        for miss in found.misses
        for probe in miss.planned.option_types.values()
    }
    probed = _run_type_probes(ctx, ledger, probes, max_workers) if probes else {}
    # A miss with the same key as a probe that ran (every variable it reads is
    # unset) settles from the probe's outcome instead of running twice. The
    # probe's own upstreams ran too, but are no probes; a probe the store
    # answered ran nothing.
    reused = {
        miss.name
        for miss in found.misses
        if miss.name in probes
        and miss.name in probed
        and miss.cache_key == probes[miss.name].cache_key
    }
    for miss in found.misses:
        if miss.name in reused:
            # The probe run already wrote the store; settle only the ledger.
            unstored = replace(miss, planned=replace(miss.planned, use_store=False))
            settle(ctx, ledger, unstored, probed[miss.name])
            results[miss.name] = probed[miss.name]
    misses = [miss for miss in found.misses if miss.name not in reused]
    for name, outcome in run_and_settle(ctx, ledger, misses, max_workers).items():
        results[name] = format_checked(ctx, name, outcome)
    for name, outcome in results.items():
        if isinstance(outcome, Failed):
            _logger.debug(
                "Parallel execution of query '%s' failed: %s", name, outcome.error
            )
            ledger.errors[name] = outcome.error
    return results


def _run_type_probes(
    ctx: ExecContext,
    ledger: Ledger,
    probes: Mapping[str, QueryRun],
    max_workers: int | None,
) -> dict[str, Outcome]:
    """Run *probes* under ``probe_context`` before any wave, so no consumer
    waits on another dropdown's options query. They share the render's memo, and
    keep their failures in ``ledger.probe_errors``, apart from the real runs'."""
    probe_ctx = probe_context(ctx)
    probe_ledger = Ledger(memo=ledger.memo)
    found = lookup_names(probe_ctx, probe_ledger, probes, resume_incremental=False)
    outcomes = run_misses(probe_ctx, probe_ledger, found, max_workers)
    ledger.type_probes.update(probes)
    ledger.probe_errors.update(probe_ledger.errors)
    return outcomes


def _probe_rows(ledger: Ledger, probe: QueryRun) -> ResultRows:
    """The rows a type probe left in the memo; raises its error instead."""
    rows = ledger.memo.get(memo_key(probe.entry, probe.cache_key))
    if rows is not None:
        return rows
    if probe.name not in ledger.probe_errors:
        raise ExecutionError(
            f"Type probe '{probe.name}' was not run before its consumer"
        )
    raise ledger.probe_errors[probe.name]


def _type_checked(
    ctx: ExecContext, ledger: Ledger, miss: Miss, outcome: Outcome
) -> Outcome:
    """*outcome*, or a failure when its rows give a choice value another type
    than the type probe that typed it."""
    probe = ledger.type_probes.get(miss.name)
    if (
        not isinstance(outcome, Rows)
        or probe is None
        or probe.cache_key == miss.cache_key
    ):
        return outcome
    probed = ledger.memo.get(memo_key(probe.entry, probe.cache_key))
    if probed is None:
        return outcome
    actual = outcome.result.schema
    for variable, queries in ctx.plan["variable_queries"].items():
        if queries["options"] != miss.name or not queries["untyped_choice"]:
            continue
        column = option_value_column(
            list(probed.schema), miss.name, variable, queries["options_column"]
        )
        # A column the real run lacks fails where the control reads its options.
        if column not in actual:
            continue
        before, after = probed.schema[column].kind, actual[column].kind
        if option_member_type(before) != option_member_type(after):
            error = QueryError.from_code(
                ERR_VARIABLE_OPTIONS_TYPE_CHANGED,
                query=miss.name,
                variable=variable,
                column=column,
                probed=before,
                actual=after,
            )
            return Failed(error, error)
    return outcome


def _settled_rows(ledger: Ledger, upstream: QueryRun) -> ResultRows:
    """The rows an upstream's wave left in the memo; raises its error instead."""
    rows = ledger.memo.get(memo_key(upstream.entry, upstream.cache_key))
    if rows is not None:
        return rows
    if upstream.name not in ledger.errors:
        raise ExecutionError(
            f"Upstream query '{upstream.name}' was not run before its composing query"
        )
    raise ledger.errors[upstream.name]


def _execute_cache_ref_query(
    ctx: ExecContext,
    ledger: Ledger,
    entry: PlannedQuery,
    upstreams: Mapping[str, QueryRun],
    query_name: str,
    query_plan: QueryPlan,
    probed: Mapping[str, Sequence[str]],
) -> tuple[ResultRows, TruncatedReason | None]:
    """Execute a ``{{ queries.X.cache }}`` composing query in an isolated engine.

    For each referenced upstream query NAME:
      1. Validate it exists and is cacheable.
      2. Read its rows. The plan carries every upstream and a wave runs them
         first, so their rows (or their failure) are already in the ledger.
    Then render the composing SQL — inline ``{{ queries.X }}`` refs resolved,
    runtime variables **parameterized** (not string-interpolated) — and run
    it over the upstream rows in a fresh in-process DuckDB whose namespace
    contains ONLY those rows (no application tables, no other tenant's cache,
    nothing on a shared/application connection). The composing SQL's own
    fetch is bounded the same way the four adapters bound theirs — a
    driver-level ``fetchmany()``, not a rewrite of the composing SQL — so a
    join across two upstream tables each near the row ceiling can't blow up
    memory during composition, before any post-fetch check runs.

    Args:
        entry: The composing query's plan entry.
        upstreams: The run of each referenced X.
        query_name: Name of the composing query (for error messages).
        query_plan: The plan whose variable values it binds.
        probed: The text values of each variable's options query, for ``identifier()``.

    Returns:
        The isolated composition engine's rows with their declared schema, cut
        to the context's row limit (:func:`take`), and the reason it cut, if
        it did.

    Raises:
        ExecutionError: No result cache is attached, or it cannot serve refs.
    """
    require_cache_refs(ctx, query_name)
    assert entry["type"] == "sql"
    # Expanded first, so a cache ref inside an inlined query renders to its
    # sentinel like one written here.
    sql = expanded_sql(ctx.plan, query_name)

    # name → upstream rows, registered as isolated-DuckDB tables below; the
    # declared schema beside them, so an upstream with no row still gets a
    # table of the right columns.
    named_rows: dict[str, CacheRows] = {}
    schemas: dict[str, dict[str, ColumnType]] = {}

    for ref_name, upstream_run in upstreams.items():
        upstream = _settled_rows(ledger, upstream_run)
        check_formats(ctx, ref_name, upstream)
        named_rows[ref_name] = upstream.rows
        schemas[ref_name] = upstream.schema

    # Render inline {{ queries.X }} refs and parameterize {{ variable }}
    # values ($1/$2/…). {{ queries.X.cache }} renders to its sentinel via
    # the query namespace; we then swap each sentinel for the bare upstream
    # name so it resolves against the registered rows (matching the inline
    # `(sql) AS name` shape).
    from dbt_charts.core.execute.cache_composition import compose_over_named_rows
    from dbt_charts.core.template.parameterized import (
        render_parameterized_with_queries,
    )

    # An unset `dialect:` is SQL written for the engine that runs it.
    read = "duckdb" if entry["dialect"] is None else entry["dialect"]
    rendered = render_parameterized_with_queries(
        sql,
        plan_variables(query_plan),
        queries=reachable(ctx.plan, query_name),
        dialect=INLINE_PLACEHOLDERS,
        warehouse=get_dialect(read),
        identifier_options=identifier_options(ctx.plan, probed),
    )
    try:
        translated = translate_sql(rendered.sql, read, "duckdb")
    except ExecutionError as exc:
        raise QueryError(str(exc), query_name, code=exc.code) from exc
    composed_sql, params = bind_inline_params(
        _CACHE_REF_RE.sub(lambda m: m.group(1), translated),
        rendered.params,
        get_dialect("duckdb"),
    )

    # Bounds the composition engine's own fetch (fetchmany()) — composed_sql
    # runs unmodified, so an author's own inline LIMIT in the composing SQL
    # behaves exactly as it would without this ceiling.
    row_limit = (
        resolve_effective_row_limit(None) if ctx.row_limit is None else ctx.row_limit
    )
    rows, schema = compose_over_named_rows(
        composed_sql,
        named_rows,
        params,
        limit=row_limit.fetch_limit,
        schemas=schemas,
        time_zone=TimeZoneName(ctx.plan["time_zone"]),
    )
    rows, truncated_reason = take(rows, list(schema), row_limit)
    return ResultRows(rows, schema), truncated_reason


class Unresolved:
    """Type of ``UNRESOLVED``: ``None`` is a valid resolved source, so it cannot
    also mean "not resolved yet"."""


UNRESOLVED = Unresolved()


def ad_hoc_board_clock(instant: datetime) -> BoardClock:
    """The clock of a query that belongs to no board: UTC, with the default
    theme's fiscal year and the default locale's week."""
    regional = Regional()
    return BoardClock(
        regional.today(instant),
        regional.fiscal_year_start_month,
        regional.week_start,
        regional.time_zone,
    )


def run_query(
    env: ExecEnv,
    query: AnyQuery,
    variables: VariableValues | None = None,
    params: QueryParams = None,
    *,
    plan: QueryPlan | None = None,
    dbt_context: DbtContext | None = None,
    query_name: str = AD_HOC_QUERY_NAME,
    source_config: ResolvedSourceConfig | None | Unresolved = UNRESOLVED,
) -> QueryResult:
    """Run one query that no render planned: resolve its source, pick its route
    and run it, observed.

    A render scopes the board clock a preset literal in the SQL dates on;
    called outside one, this scopes the board's clock, or for an ad-hoc query
    the UTC date with the default theme's fiscal year and week.

    Args:
        query: The query.
        variables: Variable values for query resolution.
        params: Pre-computed bindings, used as they are instead of rendering the
            SQL's variables again.
        plan: The plan of the board the query belongs to; supplies its inline
            sources, the ``{{ queries.X }}`` registry, the time zone and clock,
            and the board named in the attribution.
        dbt_context: Explicit dbt context override. None: the linked dbt project.
        query_name: Author-facing name of the query, for the source resolver's
            ERR-SOURCE-NOT-FOUND / ERR-SOURCE-INLINE-FORBIDDEN messages. A
            synthetic query (bulk profiling, ad-hoc SQL) has none to give; the
            default documents that explicitly.
        source_config: The query's already-resolved source (None is a
            legitimate resolution: a source-less non-SQL query). UNRESOLVED
            resolves it here.
    """
    if isinstance(source_config, Unresolved):
        try:
            source_config = resolve_query_source(
                query,
                sources=env.sources,
                resolver=env.resolver,
                dbt_context=(
                    dbt_context if dbt_context is not None else env.dbt_context
                ),
                board_sources=plan["sources"]["inline"] if plan is not None else {},
                query_name=query_name,
            )
        except DbtChartsError as exc:
            # handle_adapter_error keeps the resolver's typed identity, so
            # ERR-SOURCE-NOT-FOUND et al. don't flatten to ERR-INTERNAL.
            return handle_adapter_error("Source resolution", exc)
    route = route_for(query.query_type, source_config)
    if board_clock_in_scope():
        return run_route(
            env, route, query, variables, params, plan, query_name, source_config
        )
    clock = (
        planned_clock(plan)
        if plan is not None
        else ad_hoc_board_clock(datetime.now(UTC))
    )
    with board_clock(clock):
        return run_route(
            env, route, query, variables, params, plan, query_name, source_config
        )


@dataclass(frozen=True)
class FileSource:
    """A csv/json/parquet source, read through the file materializer."""


@dataclass(frozen=True)
class Values:
    """A ``values`` query: its rows are in the query."""


@dataclass(frozen=True)
class Schema:
    """A ``schema`` query: answered in process from the source's metadata."""


@dataclass(frozen=True)
class Warehouse:
    """Everything else: the source's own backend runs the SQL."""


Route = FileSource | Values | Schema | Warehouse


def route_for(
    query_type: Literal["sql", "values", "schema"],
    source_config: ResolvedSourceConfig | None,
) -> Route:
    """The route of a query that composes no cached upstream, by its resolved source."""
    if query_type == "values":
        return Values()
    if query_type == "schema":
        return Schema()
    if source_config is not None and is_file_source(source_config):
        return FileSource()
    return Warehouse()


@contextmanager
def attributed(
    source_config: ResolvedSourceConfig | None,
    query_name: str,
    board_id: str | None,
) -> Generator[None]:
    """The attribution scope of the board and query that caused a warehouse call.

    Established here rather than authored, so it cannot drift when a board or
    query is renamed. The surface is set further out, by whichever root opened
    the session. The source's own attribution rides this per-call scope, not
    the pooled adapter: pools are shared by connection identity, so two sources
    on one warehouse would otherwise both get whichever one built the pool.
    """
    scope = {"query": query_name}
    if board_id is not None:
        scope["board"] = board_id
    authored = (
        source_config.attribution
        if isinstance(source_config, AttributedSourceConfig)
        else {}
    )
    with attribute(scope, authored):
        yield


def run_route(
    env: ExecEnv,
    route: Route,
    query: AnyQuery,
    variables: VariableValues | None,
    params: QueryParams,
    plan: QueryPlan | None,
    query_name: str,
    source_config: ResolvedSourceConfig | None,
) -> QueryResult:
    """Run a query down its route, in the attribution scope of its board, query
    and source."""
    queries = (
        {local_name(key): entry for key, entry in plan["queries"].items()}
        if plan is not None
        else None
    )
    time_zone = TimeZoneName(plan["time_zone"]) if plan is not None else UTC_ZONE
    with attributed(source_config, query_name, plan["board_id"] if plan else None):
        match route:
            case Values():
                assert isinstance(query, ValuesQuery)
                return observed(env.observers, None, lambda: run_values(query))
            case Schema():
                assert isinstance(query, SchemaQuery)
                if source_config is not None and is_file_source(source_config):
                    # Schema introspection of a file source (the /data explorer,
                    # or an authored `type: schema` query) is not supported yet.
                    return plain_error(
                        f"Source {query.source!r} is a {source_config.type} file "
                        "source. Schema introspection (the /data explorer, or "
                        "an authored `type: schema` query) is not yet "
                        "supported for file sources."
                    )
                return observed(env.observers, None, lambda: schema_rows(env, query))
            case FileSource() | Warehouse():
                assert isinstance(query, SqlQuery)
                if source_config is None:
                    return handle_adapter_error(
                        "Source resolution", source_not_named_error(env.sources)
                    )
                limit = resolve_effective_row_limit(query.limit)
                if isinstance(route, FileSource):
                    return run_file_source(
                        env,
                        source_config,
                        query.source,
                        query.dialect,
                        not query.lenient_variables,
                        limit,
                        variables,
                        lambda: compose_file_source(
                            query.sql,
                            setup_sql=query.setup_sql,
                            dialect=query.dialect,
                            strict=not query.lenient_variables,
                            limit=limit,
                            queries=queries,
                            time_zone=time_zone,
                            variables=variables,
                            identifier_options={},
                            params=params,
                            source_config=source_config,
                            render_dialect=get_dialect("duckdb"),
                            refs=env.dbt_refs,
                        ),
                    )
                return execute_on_backend(
                    env,
                    source_config,
                    query.source,
                    lambda style: compose_pydantic(
                        query,
                        variables,
                        params,
                        queries,
                        time_zone,
                        source_config,
                        style,
                        refs=env.dbt_refs,
                        project=env.project,
                    ),
                )


def observed(
    observers: list[WarehouseObserver],
    warehouse_type: str | None,
    call: Callable[[], QueryResult],
) -> QueryResult:
    """*call*, reported to the observers with its status and duration."""
    status = "error"
    start = time.perf_counter()
    try:
        result = call()
        status = "success" if result.error is None else "error"
        return result
    finally:
        notify_observers(observers, warehouse_type, status, time.perf_counter() - start)


def run_values(query: ValuesQuery) -> QueryResult:
    return values_result(query, query.declared_schema())


def values_result(query: ValuesQuery, schema: dict[str, ColumnType]) -> QueryResult:
    """*query*'s rows as *schema* declares them."""
    return QueryResult(
        data=query.apply_limit(declared_literal_cells(query.rows, schema)),
        columns=list(schema),
        schema=schema,
    )


def _cut_to_ceiling(result: QueryResult) -> QueryResult:
    """Cut a values or schema result, which no fetch cut, to the ceiling and
    byte budget only: a caller's sample limit must not shrink what the shared
    cache stores for it."""
    result.data, result.truncated_reason = take(
        result.data, result.columns, resolve_effective_row_limit(None)
    )
    return result


def _source_origin(env: ExecEnv, source_config: ResolvedSourceConfig) -> str:
    """What a source is, for the agent repairing its connection: the warehouse
    type, plus the dbt project when it expanded from a dbt profile.

    The dbt target is not named: the resolver picks it from the source, then the
    run's ``--target``, then the profile's default, and the expanded config does
    not record which one won, so any name given here could be the wrong one.
    """
    if not isinstance(source_config, DbtTargetSourceConfig):
        return source_config.type
    dbt = env.dbt_context
    if dbt is not None and dbt.dbt_project_path is not None:
        return (
            f"{source_config.type}, from a dbt profile: project {dbt.dbt_project_path}"
        )
    return f"{source_config.type}, from a dbt profile"


def execute_on_backend(
    env: ExecEnv,
    source_config: ResolvedSourceConfig,
    source_name: str | None,
    prepare: Callable[[SQLDialect], ResolvedQuery | QueryResult],
    rewrite: Callable[[str], str] | None = None,
) -> QueryResult:
    """Run a SQL query on its source's backend, observed from lookup to rows.

    *prepare* composes the query in the placeholder style the backend binds; it
    is called inside the observed call so a composition failure is the query's
    error result. *rewrite*, when given, is applied to the composed SQL right
    before it is sent. Every failure becomes the query's error result, a
    backend's classified by :func:`classify_warehouse_error`.
    """
    dialect_name = source_config.type
    source_name = source_name or dialect_name
    resolved: ResolvedQuery | None = None

    def call() -> QueryResult:
        nonlocal resolved
        try:
            backend = env.backends.for_source(source_config)
        except DbtChartsError as exc:
            return handle_adapter_error(f"{dialect_name} query setup", exc)
        composed = prepare(backend.param_style)
        if isinstance(composed, QueryResult):
            return composed
        resolved = (
            composed
            if rewrite is None
            else replace(composed, sql=rewrite(composed.sql))
        )
        try:
            table = backend.execute(source_config, resolved)
        except QueryDurationExceeded as exc:
            timeout = QueryError.from_code(
                ERR_QUERY_DURATION_EXCEEDED,
                seconds=exc.seconds,
                source=source_name or dialect_name,
            )
            if (summary := plan_summary(backend, source_config, resolved)) is not None:
                timeout = with_note(timeout, summary)
            return QueryResult(data=[], error=timeout)
        except QueryError as exc:
            return QueryResult(data=[], error=exc)
        except DbtChartsError as exc:
            return handle_adapter_error(f"{dialect_name} query setup", exc)
        except ConnectionSetupFailed as exc:
            return connection_failure(
                dialect_name,
                exc.cause,
                source=source_name,
                origin=_source_origin(env, source_config),
            )
        except Exception as exc:  # noqa: BLE001 — the warehouse's verdict on the statement
            return classify_warehouse_error(
                f"{dialect_name} SQL execution",
                exc,
                dialect_name,
                source=source_name,
            )
        return rows_to_query_result(
            table, resolved.limit, list(resolved.resolved_relations) or None
        )

    def call_noting_stale_manifest() -> QueryResult:
        result = call()
        error = result.error
        # `resolved` is set by call() before any backend runs; a ref()/source()
        # that resolved ran against the manifest, so a missing relation may mean
        # the manifest predates the profile's schema. Every backend funnels here,
        # including the ones that never reach classify_warehouse_error.
        if (
            error is None
            or error.code is not ERR_BINDER_UNKNOWN_RELATION
            or resolved is None
            or not resolved.resolved_relations
        ):
            return result
        noted = QueryError(f"{error} {UNKNOWN_RELATION_MANIFEST_NOTE}", code=error.code)
        noted.detail = error.detail
        result.error = noted
        return result

    return observed(env.observers, dialect_name, call_noting_stale_manifest)


def run_file_source(
    env: ExecEnv,
    source_config: ResolvedSourceConfig,
    source_name: str | None,
    dialect: str | None,
    strict: bool,
    row_limit: RowFetchLimit,
    variables: VariableValues | None,
    prepare: Callable[[], ResolvedQuery | QueryResult],
    rewrite: Callable[[str], str] | None = None,
) -> QueryResult:
    """Run a SQL query on a csv/json/parquet source through the materializer.

    ``materialize_and_run`` returns every row the materialized cache holds;
    this cuts them to ``row_limit`` (:func:`take`).

    *prepare* composes the query exactly as every backend gets it:
    ``{{ queries.X }}`` refs expand and variables render before the
    materializer ever sees the SQL.
    """
    assert isinstance(
        source_config, CsvSourceConfig | JsonSourceConfig | ParquetSourceConfig
    )
    assert source_name is not None  # a file source is reached through its name
    if dialect is not None and dialect_differs(dialect, source_config):
        return file_source_dialect_refusal(dialect)
    materializer = env.materializer.get()
    if materializer is None:
        return adapter_unavailable(
            f"Source {source_name!r} is a {source_config.type} "
            "file source, and this session has no file-source "
            "materializer."
        )
    composed = prepare()
    if isinstance(composed, QueryResult):
        return composed
    sql = composed.sql if rewrite is None else rewrite(composed.sql)
    # No bindings is a valid state, not a caller bug.
    bound_variables = variables or {}  # type-state: silent_fallback — see above

    def call() -> QueryResult:
        try:
            rows, schema = materializer.materialize_and_run(
                source_config,
                sql,
                bound_variables,
                source_name,
                composed.time_zone,
                params=list(composed.params),
                strict=strict,
            )
        except (DbtChartsError, RuntimeError, OSError, ValueError) as exc:
            return handle_adapter_error(Operation.FILE_SOURCE, exc)
        rows, truncated_reason = take(rows, list(schema), row_limit)
        return QueryResult(
            data=rows,
            columns=list(schema),
            schema=schema,
            truncated_reason=truncated_reason,
        )

    return observed(env.observers, source_config.type, call)


def run_planned(
    env: ExecEnv,
    plan: QueryPlan,
    name: str,
    *,
    source_config: ResolvedSourceConfig | None,
    rewrite: Callable[[str], str] | None = None,
    lenient_variables: bool = False,
    row_limit: RowFetchLimit | None = None,
    probed: Mapping[str, Sequence[str]],
) -> QueryResult:
    """Run the query *name* of *plan*, observed, down the route its source decides.

    A csv, json or parquet source runs through the file-source materializer,
    any other SQL source on its backend, a ``values`` query in process and a
    ``schema`` query from the source's metadata. *rewrite* is applied to the
    composed SQL right before it is sent, on either SQL route (a ``DESCRIBE``
    or ``EXPLAIN`` wrap); the params stay aligned. *source_config* is the
    resolved source (``resolve_planned_source``). Runs under the caller's board
    clock. *probed* holds the text values of each variable's options query that the
    caller ran, empty when it ran none: the names ``identifier()`` may write beside the
    plan's static ones.

    Raises:
        KeyError: The plan holds no query *name*.
    """
    entry = plan["queries"][name]
    with attributed(source_config, name, plan["board_id"]):
        if entry["type"] == "values":
            values = ValuesQuery.model_validate(entry["spec"])
            schema = {
                column: ColumnType.model_validate(declared)
                for column, declared in entry["schema"].items()
            }
            return observed(
                env.observers,
                None,
                lambda: _cut_to_ceiling(values_result(values, schema)),
            )
        if entry["type"] == "schema":
            schema = SchemaQuery.model_validate(entry["spec"])
            if source_config is not None and is_file_source(source_config):
                return plain_error(
                    f"Source {schema.source!r} is a {source_config.type} file "
                    "source. Schema introspection (the /data explorer, or "
                    "an authored `type: schema` query) is not yet "
                    "supported for file sources."
                )
            return observed(
                env.observers, None, lambda: _cut_to_ceiling(schema_rows(env, schema))
            )
        assert entry["type"] == "sql"
        if source_config is None:
            return handle_adapter_error(
                "Source resolution", source_not_named_error(env.sources)
            )
        limit = resolve_effective_row_limit(None) if row_limit is None else row_limit
        fields = compose_fields(
            plan,
            name,
            entry,
            strict=not lenient_variables,
            limit=limit,
            probed=probed,
        )
        if is_file_source(source_config):
            return run_file_source(
                env,
                source_config,
                entry["source"],
                entry["dialect"],
                not lenient_variables,
                limit,
                fields["variables"],
                lambda: compose_file_source(
                    params=None,
                    source_config=source_config,
                    render_dialect=get_dialect("duckdb"),
                    refs=env.dbt_refs,
                    **fields,
                ),
                rewrite,
            )
        return execute_on_backend(
            env,
            source_config,
            entry["source"],
            lambda style: compose_sql(
                params=None,
                source_config=source_config,
                render_dialect=style,
                refs=env.dbt_refs,
                project=env.project,
                **fields,
            ),
            rewrite,
        )
