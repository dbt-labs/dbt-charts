"""Per-adapter warehouse check — validity and column schema without full execution.

Every mechanism composes and runs the query through the plan-keyed entry points
of ``planned``, so it sees
exactly what execution would: dbt refs resolved, ``setup_sql`` on the same
connection, board variables merged and coerced. Checking a hand-rebuilt copy of
the SQL instead would report failures the real render never produces.

| Adapter          | Mechanism     | Result             |
|------------------|---------------|--------------------|
| duckdb           | ``DESCRIBE``  | validity + columns |
| clickhouse       | ``DESCRIBE``  | validity + columns |
| csv/json/parquet | ``DESCRIBE``  | columns only        |
| bigquery         | dry run       | validity + columns |
| sqlserver        | describe DMV  | validity + columns |
| postgres         | ``EXPLAIN``   | validity only      |
| redshift         | ``EXPLAIN``   | validity only      |
| snowflake        | ``EXPLAIN``   | validity only      |
| anything else    | none          | ``unchecked``      |

A file source (csv/json/parquet) resolves to the same ``DESCRIBE`` mechanism
as duckdb — it executes by materializing onto an in-process DuckDB either
way — but it is the one row in this table where DESCRIBE is not free: it must
read and parse the files first. Still far cheaper than executing (DESCRIBE
returns column metadata, not the result set), and it warms the cache for the
rest of the current process — not for a later, separate process, since the
cache is in-memory and dies with it. A DuckDB rejection of the SQL reports
``invalid`` (``FileSourceMaterializer`` classifies it); a materialization fault
such as a missing file carries no query-defect code and stays
``unchecked``.

The last row is the point: an adapter with no primitive that runs without
executing reports ``unchecked``, never ``valid``. "Unchecked" is not a flavor
of valid — nothing looked at that SQL, so the caller must say so. Databricks is
held in that row deliberately even though it has an ``EXPLAIN``: Spark returns
planner errors as plan *text* instead of failing the statement, so an EXPLAIN
branch there would report a broken query valid.

``EXPLAIN`` proves the query parses, binds and plans but returns a plan, not a
result schema — so those rows are ``columns_checked=False`` and the caller
reports the chart-column check as unavailable rather than pretending it ran.

A query authored with a ``dialect:`` other than its source's is translated first,
through the path execution uses (``planned.translate_query``) and the
mechanism checks that translation. A translation failure is ``invalid``:
execution would fail the same way.

A first EXPLAIN tier was cut from PR #7266: its guard inferred fault from
warehouse errors and kept producing false-invalids. The tier exists again only
because the guard was rebuilt the other way round — see the next paragraph.

``DESCRIBE`` and ``EXPLAIN`` are keyword prefixes on SQL this module did not
write, so before one is built the authored statement is parsed and checked
against what a check keyword can legally lead (:func:`_unwrappable_reason`). A
statement it cannot lead is reported ``unchecked`` with nothing sent. That gate
is what makes the classification honest in the other direction: every rejection
of a statement that *was* sent is a rejection of the author's SQL, so no error
has to be read for whose fault it was.
"""

from __future__ import annotations

import dataclasses
import json
import re
from typing import TYPE_CHECKING, Literal, NamedTuple

import sqlglot
import sqlglot.errors
import sqlglot.expressions as exp
from pydantic import BaseModel, ConfigDict

from dbt_charts.core.attribution import attribute, attribution_payload
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.codes_execute import (
    ERR_BINDER_GROUP_BY,
    ERR_BINDER_QUERY_SHAPE,
    ERR_BINDER_TYPE_MISMATCH,
    ERR_BINDER_UNKNOWN_COLUMN,
    ERR_BINDER_UNKNOWN_RELATION,
    ERR_DBT_CALL_UNSUPPORTED,
    ERR_DBT_REF_UNKNOWN_NODE,
    ERR_DBT_SOURCE_UNKNOWN_TABLE,
    ERR_IDENTIFIER_OPTIONS_UNAVAILABLE,
    ERR_IDENTIFIER_VALUE_INVALID,
    ERR_MUTATING_SQL,
    ERR_UNPARSEABLE_SQL,
    ERR_WAREHOUSE_RUNTIME,
)
from dbt_charts.core.diagnostics.execution import ExecutionError, UnparseableSqlError
from dbt_charts.core.dialects.identifier import result_column_name
from dbt_charts.core.execute.plan_reader import (
    board_clock as plan_clock,
    cache_refs,
    resolve_planned_source,
)
from dbt_charts.core.execute.planned import compose_query, translate_query
from dbt_charts.core.execute.query_plan import QueryPlan
from dbt_charts.core.execute.query_result import QueryResult
from dbt_charts.core.execute.run import execute_on_backend, run_planned
from dbt_charts.core.query.sql_guard import (
    as_expressions,
    build_skeleton,
    sqlglot_dialect,
)
from dbt_charts.core.sources.models import AttributedSourceConfig, is_file_source
from dbt_charts.core.template.daterange import board_clock

if TYPE_CHECKING:
    from dbt_charts.core.diagnostics.registry import ErrorCode
    from dbt_charts.core.execute.env import ExecEnv
    from dbt_charts.core.sources.models import ResolvedSourceConfig

CheckStatus = Literal["valid", "invalid", "unchecked"]

_BIGQUERY_DRY_RUN = "bigquery-dry-run"
_SQLSERVER_DESCRIBE = "sys.dm_exec_describe_first_result_set"

# The describe function's `error_type` values 3-11 (conflicting results, dynamic
# SQL, a temp table, recursion, an unsupported statement, ...) mean it could not
# determine the result, as opposed to 1 (misc) and 2 (syntax), where it bound the
# statement and refused it. The former say nothing about whether the query runs.
_SQLSERVER_DESCRIBE_LIMITS = range(3, 12)


class _PrefixCheck(NamedTuple):
    """One adapter's prefix-check mechanism: the keyword and what its rows are."""

    keyword: str
    # The result columns a row carries the column's name and type under, or
    # None when the rows are a plan and no schema can be read from them.
    # DuckDB spells them ``column_name``/``column_type``, ClickHouse ``name``
    # /``type``. One field so neither invalid pairing is constructable.
    columns: tuple[str, str] | None


# Adapter type → the keyword whose prefix checks a query without executing it,
# paired with whether its result rows are the column schema (DESCRIBE) or a
# plan read by nobody (EXPLAIN — validity-only). Absent means unchecked:
# notably databricks, whose EXPLAIN embeds planner errors in the plan text
# instead of failing (see the module docstring and the dispatch below).
_PREFIX_CHECKS: dict[str, _PrefixCheck] = {
    "duckdb": _PrefixCheck("DESCRIBE", ("column_name", "column_type")),
    # Lake compute's engine is DuckDB, and its rows read the same.
    "lakecompute": _PrefixCheck("DESCRIBE", ("column_name", "column_type")),
    # A bare DESCRIBE prefix leads a SELECT in ClickHouse too, and it binds the
    # query (an unknown column is a rejection, not a plan note), so the row is
    # the result schema exactly as on DuckDB.
    "clickhouse": _PrefixCheck("DESCRIBE", ("name", "type")),
    "postgres": _PrefixCheck("EXPLAIN", None),
    "redshift": _PrefixCheck("EXPLAIN", None),
    "snowflake": _PrefixCheck("EXPLAIN", None),
}


class WarehouseCheckColumn(BaseModel):
    model_config = ConfigDict(frozen=True)

    name: str
    type: str


class WarehouseCheck(BaseModel):
    model_config = ConfigDict(frozen=True)

    status: CheckStatus
    adapter_type: str
    mechanism: str
    columns_checked: bool
    columns: list[WarehouseCheckColumn] = []
    error: str = ""
    # Why the check came back incomplete — nothing looked at the SQL, or
    # something did but read no columns. Phrased to be read by an author: it is
    # the whole content of the warning they get, and "unchecked" without a
    # reason is not actionable.
    reason: str = ""


# `identifier()` over options this check does not run, or a default that is no name: the
# warehouse never saw the query, whichever path composed it.
_IDENTIFIER_UNCHECKED = (
    ERR_IDENTIFIER_OPTIONS_UNAVAILABLE,
    ERR_IDENTIFIER_VALUE_INVALID,
)


def warehouse_check(
    plan: QueryPlan, query_name: str, *, env: ExecEnv
) -> WarehouseCheck:
    """Check one SQL query of *plan* against its warehouse without executing it.

    A query whose `identifier()` this check cannot resolve comes back ``unchecked``.

    Composition, source resolution and the route a statement takes are the
    plan-keyed entry points of ``planned``, the ones a run uses.

    Raises:
        KeyError: The plan holds no query *query_name*.
        DbtChartsError: the query's source cannot be resolved.
    """
    try:
        return _check_query(plan, query_name, env)
    except DbtChartsError as exc:
        if exc.code not in _IDENTIFIER_UNCHECKED:
            raise
        return _identifier_unchecked(str(exc))


def _identifier_unchecked(message: str) -> WarehouseCheck:
    return WarehouseCheck(
        status="unchecked",
        adapter_type="none",
        mechanism="identifier",
        columns_checked=False,
        error=message,
        reason=f"the warehouse gave no verdict on it ({message})",
    )


def _check_query(plan: QueryPlan, query_name: str, env: ExecEnv) -> WarehouseCheck:
    entry = plan["queries"][query_name]
    assert entry["type"] == "sql"

    # {{ queries.X.cache }} composes another query's *cached result*, which the
    # run stage materializes at render time and no warehouse has ever heard of.
    # Sending this SQL anywhere would report a failure about a table the author
    # never wrote.
    if cache_refs(plan, query_name):
        return WarehouseCheck(
            status="unchecked",
            adapter_type="none",
            mechanism="cache-ref",
            columns_checked=False,
            reason=(
                "it composes another query's cached result, which exists only "
                "at render time"
            ),
        )

    try:
        source_config = resolve_planned_source(plan, query_name, env)
    except ExecutionError as exc:
        # A dbt target that cannot be read is this query's problem, not the
        # board's: the other queries still get their check.
        return WarehouseCheck(
            status="unchecked",
            adapter_type="none",
            mechanism="no-source",
            columns_checked=False,
            reason=str(exc),
        )
    assert source_config is not None  # SQL always resolves to a source
    with board_clock(plan_clock(plan)):
        # A `dialect:` query is translated when it runs. A translation failure is a
        # verdict on the query, and the prefix gate reads the translated text.
        translated = None
        if entry["dialect"] is not None:
            translated = translate_query(
                plan,
                query_name,
                source_config=source_config,
                refs=env.dbt_refs,
                project=env.project,
            )
            if isinstance(translated, QueryResult):
                assert translated.error is not None
                if translated.error.code in _IDENTIFIER_UNCHECKED:
                    return _identifier_unchecked(str(translated.error))
                return _failure(
                    str(translated.error),
                    rejected=True,
                    adapter_type=source_config.type,
                    mechanism="translation",
                )

        adapter_type = source_config.type

        if adapter_type == "bigquery":
            # The dry run is sent on a bare client, not the dbt connection that labels
            # execution, so it establishes the same scope the registry does and
            # `_check_bigquery` reads it back.
            scope = {"query": query_name, "board": plan["board_id"]}
            with attribute(
                scope,
                source_config.attribution
                if isinstance(source_config, AttributedSourceConfig)
                else {},
            ):
                return _check_bigquery(
                    plan, query_name, env=env, source_config=source_config
                )
        if adapter_type == "sqlserver":
            return _check_sqlserver(
                plan, query_name, env=env, source_config=source_config
            )
        prefix_check = _PREFIX_CHECKS.get(adapter_type)
        parse_dialect = adapter_type
        if prefix_check is None and is_file_source(source_config):
            # A csv/json/parquet source executes by materializing its files onto
            # an in-process DuckDB (file_source_materializer.py), so DuckDB's own
            # DESCRIBE mechanism answers it too — reusing the duckdb entry rather
            # than adding three near-duplicate rows to _PREFIX_CHECKS. Cost of
            # this path: see the module docstring.
            prefix_check = _PREFIX_CHECKS["duckdb"]
            # "csv"/"json"/"parquet" aren't sqlglot dialects — the SQL is parsed
            # as DuckDB's own, since DuckDB is what actually runs it.
            parse_dialect = "duckdb"
        if prefix_check is not None:
            keyword = prefix_check.keyword
            # A bare keyword prefix rather than a parenthesized wrapper, so a
            # pasted trailing `;`, comment, or `;;` rides along harmlessly —
            # unlike `DESCRIBE (\n{sql}\n)`, which needed a semicolon-strip helper
            # that broke again on each new trailing shape (see the git history of
            # this line for the round-2 regressions). What a bare prefix cannot do
            # is lead every statement, which is what the gate below rules on — and
            # for EXPLAIN the gate's leading-parenthesized-arm refusal also covers
            # Postgres parsing `EXPLAIN (SELECT …)` as EXPLAIN's options list.
            composed = (
                translated
                if translated is not None
                else compose_query(
                    plan,
                    query_name,
                    source_config=source_config,
                    refs=env.dbt_refs,
                    project=env.project,
                )
            )
            if isinstance(composed, QueryResult):
                assert composed.error is not None
                return _failure(
                    str(composed.error),
                    rejected=_is_query_defect(composed.error.code),
                    adapter_type=adapter_type,
                    mechanism=keyword,
                )
            unwrappable = _unwrappable_reason(
                composed.inline(parse_dialect), dialect=parse_dialect, keyword=keyword
            )
            if unwrappable is not None:
                return WarehouseCheck(
                    status="unchecked",
                    adapter_type=adapter_type,
                    mechanism=keyword,
                    columns_checked=False,
                    reason=unwrappable,
                )
            return _check_via_wrap(
                plan,
                query_name,
                adapter_type=adapter_type,
                check=prefix_check,
                env=env,
                source_config=source_config,
            )
        # The remaining adapters are unchecked because dbt charts implements no
        # non-executing check for them — a claim about us, not the warehouse
        # (trino has EXPLAIN too, just no branch here yet). Databricks
        # is the exception with a reason of its own: adding it to the table above
        # would silently shadow this refusal, and the refusal is the point.
        if adapter_type == "databricks":
            reason = (
                "databricks EXPLAIN returns planner errors as plan text "
                "instead of failing the statement, so a broken query would "
                "read as valid — dbt charts implements no check for it"
            )
        else:
            reason = f"dbt charts implements no non-executing check for {adapter_type}"
        return WarehouseCheck(
            status="unchecked",
            adapter_type=adapter_type,
            mechanism="no-validity-primitive",
            columns_checked=False,
            reason=reason,
        )


# The statement types a ``DESCRIBE`` prefix can lead. Everything else —
# an authored DESCRIBE/SHOW/EXPLAIN, DDL, an opaque Command — turns into a
# doubled or nonsensical statement under the prefix, which says nothing about
# the query the author wrote.
_WRAPPABLE_STATEMENTS = (exp.Select, exp.Union, exp.Intersect, exp.Except)


def _statement_label(stmt: exp.Expression) -> str:
    """The keyword an author would recognize this parsed statement by.

    A ``Command`` is sqlglot's opaque node for a statement it does not model
    (an authored ``DESCRIBE`` or ``EXPLAIN``), and it holds the leading
    keyword — which is exactly the word the author typed and the one this
    tier has to name.
    """
    if isinstance(stmt, exp.Command):
        return stmt.name.upper()
    return type(stmt).__name__.upper()


def parsed_statements(sql: str, *, dialect: str) -> list[exp.Expression] | None:
    """The statements of the author's *sql* as written (jinja skeleton, primary branch),
    or None when it has no determinable shape.

    Primary branch only. An `{% if %}` in *expression* position is a statement node in
    jinja's AST, so the mutation guard's all-branches walk joins its branches with `;`
    and the skeleton fails to parse for SQL that renders fine (sql_guard's
    `_branch_join_is_the_artifact` documents the same shape). Shape is all a caller
    needs, so it takes the branch that parses.
    """
    try:
        parsed = sqlglot.parse(
            build_skeleton(sql, all_branches=False), read=sqlglot_dialect(dialect)
        )
    except (UnparseableSqlError, sqlglot.errors.ParseError, sqlglot.errors.TokenError):
        return None
    # as_expressions raises the same UnparseableSqlError sql_guard._parse does
    # on a non-Expression node (an invariant of sqlglot's own class
    # hierarchy, not something this SQL can trigger) — stamped, so it also
    # passes core/execute's raise ratchet against bare RuntimeError.
    return [s for s in as_expressions(parsed) if not isinstance(s, exp.Semicolon)]


def subquery_defect(sql: str, *, dialect: str) -> str | None:
    """Why *sql* cannot stand as a `FROM (...)` subquery, or None."""
    statements = parsed_statements(sql, dialect=dialect)
    if statements is None:
        return "its SQL has no determinable shape"
    if len(statements) != 1:
        return "it is a multi-statement script"
    if not isinstance(statements[0], _WRAPPABLE_STATEMENTS):
        return f"it is a {_statement_label(statements[0])} statement"
    return None


def _unwrappable_reason(sql: str, *, dialect: str, keyword: str) -> str | None:
    """Why prefixing this statement with *keyword* would not check it, or None.

    Decided from the author's own parsed statement, before anything is built or
    sent. Deciding it here rather than reading it back out of a warehouse error
    is the whole design: an error code carries what went wrong, never whose
    fault it was, and three rounds of inferring the latter from the former each
    mis-sorted a different quadrant.

    A statement that parses clean and is wrappable stays wrappable once the
    keyword is prepended — ``DESCRIBE`` or ``EXPLAIN`` of a single
    select-family statement parses for the guard and for the engine alike — so
    every rejection of what does get sent is a rejection of the author's SQL.
    """
    statements = parsed_statements(sql, dialect=dialect)
    if statements is None:
        # SQL with no determinable shape has no *collision* to rule out either,
        # and the wrapped form fails the execute path's own guard on the same
        # SQL — which is the author's defect, and is reported as one.
        return None

    if len(statements) != 1:
        return (
            f"this tier checks a query by prefixing it with {keyword}, which "
            "reaches only the first statement of a multi-statement script"
        )
    stmt = statements[0]
    if not isinstance(stmt, _WRAPPABLE_STATEMENTS):
        return (
            f"this tier checks a query by prefixing it with {keyword}, and a "
            f"{_statement_label(stmt)} statement cannot be led by it"
        )
    # A leading parenthesized arm — `(SELECT …) UNION ALL (SELECT …)` — binds
    # to the prefix as its whole target, leaving the remaining arms dangling.
    leftmost: exp.Expression = stmt
    while isinstance(leftmost, (exp.Union, exp.Intersect, exp.Except)):
        leftmost = leftmost.this
    if isinstance(leftmost, exp.Subquery):
        return (
            f"this tier checks a query by prefixing it with {keyword}, which "
            "would bind to this query's own leading parenthesized statement "
            "rather than to the whole compound"
        )
    return None


def _check_via_wrap(
    plan: QueryPlan,
    query_name: str,
    *,
    adapter_type: str,
    check: _PrefixCheck,
    env: ExecEnv,
    source_config: ResolvedSourceConfig,
) -> WarehouseCheck:
    """Run a keyword-wrapped statement through the route a run takes.

    The wrap rewrites the composed SQL right before it is sent; source,
    ``setup_sql`` and the variable bindings ride along, so the adapter resolves
    refs and variables exactly as it would for the real run.

    ``check.columns`` says what those rows are: DESCRIBE's are the result
    column schema and are read into ``columns``; EXPLAIN's are a plan nobody
    reads, so the check is validity-only, ``columns_checked`` stays False, and
    ``reason`` carries why — it is the whole detail a caller that wanted
    columns has to show.

    Callers must have cleared :func:`_unwrappable_reason` first — that is what
    entitles this to read a failure of the wrapped statement as a verdict on
    the authored one.
    """
    result = run_planned(
        env,
        plan,
        query_name,
        source_config=source_config,
        rewrite=lambda sql: f"{check.keyword} {sql}",
        probed={},
    )
    if result.error:
        return _failure(
            str(result.error),
            rejected=_is_query_defect(result.error.code),
            adapter_type=adapter_type,
            mechanism=check.keyword,
        )
    if check.columns is None:
        return WarehouseCheck(
            status="valid",
            adapter_type=adapter_type,
            mechanism=check.keyword,
            columns_checked=False,
            reason=(
                f"{check.keyword} validated the query but returns no result schema"
            ),
        )
    name_column, type_column = check.columns
    return WarehouseCheck(
        status="valid",
        adapter_type=adapter_type,
        mechanism=check.keyword,
        columns_checked=True,
        columns=[
            WarehouseCheckColumn(name=row[name_column], type=row[type_column])
            for row in result.data
        ],
    )


def _failure(
    error: str,
    *,
    rejected: bool,
    adapter_type: str,
    mechanism: str,
) -> WarehouseCheck:
    """Build the verdict for a failed check.

    ``rejected`` is the whole decision: True means a warehouse looked at this
    SQL and refused it, False means nothing ever ruled on it. Calling the second
    case "your query is invalid" asserts a cause that is false — one typo'd
    hostname would condemn every query in the project.
    """
    return WarehouseCheck(
        status="invalid" if rejected else "unchecked",
        adapter_type=adapter_type,
        mechanism=mechanism,
        columns_checked=False,
        error=error,
        reason="" if rejected else f"the warehouse gave no verdict on it ({error})",
    )


# The codes that mean a warehouse read this SQL and refused it. Held as the
# registered objects, not string literals: a literal that drifts (or never
# existed) is a silent no-match, and here that means a broken query passes.
#
# A connect-time or credentials fault (which reaches ``handle_adapter_error``
# / ``connection_failure`` before a warehouse has read any SQL), a duration
# cap, or a source that would not resolve says nothing about the SQL, so
# those report "unchecked". The test is the code and only the code: warehouse
# errors quote the offending identifier, so scanning the message for words
# like "credentials" or "timed out" reads a column name as a connection
# failure and passes a broken query.
#
# ERR_WAREHOUSE_RUNTIME is a deliberate exception to "the code means a
# defect": ``_classify_duckdb_error`` has no finer code for a raw
# duckdb.ParserException (what a malformed ORDER BY or an empty ``IN ()``
# raises), and on the dbt-adapter path it is the catch-all for every mid-query
# fault *and* the only code a genuine binding rejection carries — so excluding
# it would report real defects as "unchecked". The cost, wider since the
# EXPLAIN tier: an *unrecognized mid-flight* fault — a dropped connection while
# DESCRIBE runs, a Snowflake warehouse suspended or a grant revoked mid-EXPLAIN,
# a quota refusal — also falls through to this code and is reported "invalid"
# rather than "unchecked", now across three managed warehouses rather than a
# local DuckDB file. Pinned as a decision, not an accident.
_QUERY_DEFECT_CODES = frozenset(
    {
        ERR_BINDER_GROUP_BY.code,
        ERR_BINDER_QUERY_SHAPE.code,
        ERR_BINDER_TYPE_MISMATCH.code,
        ERR_BINDER_UNKNOWN_COLUMN.code,
        ERR_BINDER_UNKNOWN_RELATION.code,
        ERR_DBT_CALL_UNSUPPORTED.code,
        ERR_DBT_REF_UNKNOWN_NODE.code,
        ERR_DBT_SOURCE_UNKNOWN_TABLE.code,
        ERR_MUTATING_SQL.code,
        ERR_UNPARSEABLE_SQL.code,
        ERR_WAREHOUSE_RUNTIME.code,
    }
)


def _is_query_defect(error_code: ErrorCode | None) -> bool:
    return error_code is not None and error_code.code in _QUERY_DEFECT_CODES


# BigQuery's dry run gets no session to hold setup_sql across two statements
# (see _check_bigquery below), so the two are joined into one script with an
# explicit `;\n` separator. If setup_sql itself already ends with a `;` — or a
# comment that would swallow the appended `;` — the join produces `;;` or eats
# the separator; this is the only remaining place in the module that needs a
# semicolon strip, since DESCRIBE wraps in nothing a trailing artifact
# could land inside of. Repeated because a pasted `;;` is as common as a single
# one and leaving the second one produces the same rejected script. A loop, not
# one regex: the regex form backtracks quadratically on long `;`/space runs.
_SEMICOLON_COMMENT_RE = re.compile(r";[ \t]*--[^\n]*\Z")


def _strip_trailing_semicolon_for_script_join(sql: str) -> str:
    text = sql.rstrip()
    end = len(text)
    while True:
        last = end
        while last and text[last - 1].isspace():
            last -= 1
        if last and text[last - 1] == ";":
            end = last - 1
            continue
        line_start = text.rfind("\n", 0, last) + 1
        comment = _SEMICOLON_COMMENT_RE.search(text, line_start, last)
        if comment is None:
            return text[:end]
        end = comment.start()


def _check_sqlserver(
    plan: QueryPlan,
    query_name: str,
    *,
    env: ExecEnv,
    source_config: ResolvedSourceConfig,
) -> WarehouseCheck:
    """Bind the query without running it, through ``sys.dm_exec_describe_first_result_set``.

    The function takes the query as a string and returns one row per result
    column, or a single row carrying the server's error when it does not bind.

    The query goes in as a string literal, so it is wrapped *after* rendering
    (a rendered value's quotes would otherwise close the literal): the wire SQL
    from :func:`~dbt_charts.core.execute.planned.compose_query`, whose select-only guard has
    already run, is wrapped and sent through
    :func:`~dbt_charts.core.execute.run.execute_on_backend`.
    """
    from dbt_charts.core.dialects import get_dialect
    from dbt_charts.core.execute.sql_literals import sql_string_literal

    composed = compose_query(
        plan,
        query_name,
        source_config=source_config,
        refs=env.dbt_refs,
        project=env.project,
    )
    if isinstance(composed, QueryResult):
        if composed.error:
            return _failure(
                str(composed.error),
                rejected=_is_query_defect(composed.error.code),
                adapter_type="sqlserver",
                mechanism=_SQLSERVER_DESCRIBE,
            )
        return WarehouseCheck(
            status="unchecked",
            adapter_type="sqlserver",
            mechanism=_SQLSERVER_DESCRIBE,
            columns_checked=False,
            reason="the query could not be prepared for a describe",
        )
    unwrappable = _unwrappable_reason(
        composed.inline("sqlserver"), dialect="sqlserver", keyword=_SQLSERVER_DESCRIBE
    )
    if unwrappable is not None:
        return WarehouseCheck(
            status="unchecked",
            adapter_type="sqlserver",
            mechanism=_SQLSERVER_DESCRIBE,
            columns_checked=False,
            reason=unwrappable,
        )
    if composed.setup_sql:
        # The function binds the statement in a scope of its own, so it cannot
        # see the temp objects a setup_sql created in the batch around it.
        return WarehouseCheck(
            status="unchecked",
            adapter_type="sqlserver",
            mechanism=_SQLSERVER_DESCRIBE,
            columns_checked=False,
            reason=(
                "it relies on a setup_sql, and the describe binds the query "
                "without the temp objects that setup creates"
            ),
        )
    literal = "N" + sql_string_literal(
        composed.inline("sqlserver"), get_dialect("sqlserver")
    )
    wrapped = dataclasses.replace(
        composed,
        sql=(
            "SELECT name, system_type_name, error_number, error_type, "
            f"error_message FROM sys.dm_exec_describe_first_result_set({literal}, "
            "NULL, 0) ORDER BY column_ordinal"
        ),
        params=(),
    )
    result = execute_on_backend(
        env, source_config, plan["queries"][query_name]["source"], lambda _: wrapped
    )
    if result.error:
        return _failure(
            str(result.error),
            rejected=_is_query_defect(result.error.code),
            adapter_type="sqlserver",
            mechanism=_SQLSERVER_DESCRIBE,
        )
    for row in result.data:
        number = row["error_number"]
        if number is not None:
            return _failure(
                f"{row['error_message']} (SQL Server error {number})",
                rejected=row["error_type"] not in _SQLSERVER_DESCRIBE_LIMITS,
                adapter_type="sqlserver",
                mechanism=_SQLSERVER_DESCRIBE,
            )
    return WarehouseCheck(
        status="valid",
        adapter_type="sqlserver",
        mechanism=_SQLSERVER_DESCRIBE,
        columns_checked=True,
        # Spelled as `DbtBackend` names result columns before a chart sees
        # them. An expression with no alias has no name (NULL), and the empty
        # string is how the driver spells that.
        columns=[
            WarehouseCheckColumn(
                name=result_column_name(
                    row[
                        "name"
                    ]  # type-state: silent_fallback — NULL is how SQL Server reports an unaliased column; "" is the driver's own spelling
                    or "",
                    "tsql",
                ),
                type=row["system_type_name"],
            )
            for row in result.data
        ],
    )


def _check_bigquery(
    plan: QueryPlan,
    query_name: str,
    *,
    env: ExecEnv,
    source_config: ResolvedSourceConfig,
) -> WarehouseCheck:
    """Dry-run through the native BigQuery client — validity + schema, unbilled.

    BigQuery has no SQL-level check (no EXPLAIN, and an outer ``WHERE FALSE``
    still scans), so this is the one mechanism that cannot ride the execute
    path. It takes its SQL from ``compose_query`` — the same composition execute
    runs — rather than re-rendering, so refs, variables, and cross-query
    composition match the real run exactly.

    ``source_config`` is typed as the whole resolved union, not
    ``BigQuerySourceConfig``: a source reachable only through a dbt profile
    resolves to ``DbtTargetSourceConfig`` (``extra="allow"``, dbt owns the
    schema), which carries no BigQuery attributes to access directly — hence
    ``model_dump()`` below rather than attribute access, mirroring
    ``bigquery_default_dataset``'s own dict-based read.
    """
    from dbt_charts.core.connections import build_bigquery_client, import_bigquery
    from dbt_charts.core.execute.backends.dbt_core import bigquery_default_dataset
    from dbt_charts.core.execute.query_result import BIGQUERY_UNKNOWN_REF_SUBSTRINGS

    # Through the same helper the rest of the BigQuery surface uses, so a
    # missing extra names itself instead of surfacing a bare ModuleNotFoundError.
    bigquery = import_bigquery("google.cloud.bigquery")
    QueryJobConfig = bigquery.QueryJobConfig
    BadRequest = import_bigquery("google.api_core.exceptions").BadRequest

    composed = compose_query(
        plan,
        query_name,
        source_config=source_config,
        refs=env.dbt_refs,
        project=env.project,
    )
    if isinstance(composed, QueryResult):
        if composed.error:
            return _failure(
                str(composed.error),
                rejected=_is_query_defect(composed.error.code),
                adapter_type="bigquery",
                mechanism=_BIGQUERY_DRY_RUN,
            )
        # A result with neither wire SQL nor an error leaves nothing to send.
        return WarehouseCheck(
            status="unchecked",
            adapter_type="bigquery",
            mechanism=_BIGQUERY_DRY_RUN,
            columns_checked=False,
            reason="the query could not be prepared for a dry run",
        )

    # A dry run gets no session to hold `setup_sql` across two statements, but
    # it does validate a whole multi-statement script in one call — so send both
    # together rather than dropping the definitions the query calls into.
    sql = composed.inline(source_config.type)
    wire_sql = (
        f"{_strip_trailing_semicolon_for_script_join(composed.setup_sql[0])};\n{sql}"
        if composed.setup_sql
        else sql
    )
    config = source_config.model_dump()
    # Read the same key `bigquery_default_dataset` reads, and read it outside
    # the SDK boundary below. A target reached through a dbt profile can
    # legitimately carry no project — `method: oauth` with a dataset alone is a
    # valid credential set, and dbt takes the project from ADC at connect time.
    # Execution gets that resolution for free; a dry run has to name the
    # project it is sent to, so an absent one is reported as the missing
    # setting it is rather than as a KeyError swallowed into a bare "'project'".
    project = config.get("project")
    if not project:
        return WarehouseCheck(
            status="unchecked",
            adapter_type="bigquery",
            mechanism=_BIGQUERY_DRY_RUN,
            columns_checked=False,
            reason=(
                "its BigQuery source names no `project`, and a dry run has to "
                "be sent to one"
            ),
        )
    try:
        # Construction is inside the try along with the query itself: with no
        # keyfile/keyfile_json (the documented default), the client calls
        # google.auth.default() and raises DefaultCredentialsError on a machine
        # without ADC — a credentials fault exactly like one raised mid-query,
        # and one that says nothing about this SQL either.
        client = build_bigquery_client(
            project=project,
            keyfile_json=config.get("keyfile_json"),
            keyfile=config.get("keyfile"),
        )
        query_job = client.query(
            wire_sql,
            job_config=QueryJobConfig(
                dry_run=True,
                labels=json.loads(attribution_payload()),
                use_query_cache=False,
                # Execution binds this to the connection, so without it a bare
                # `FROM orders` — the normal spelling once the source names the
                # dataset — dry-runs as "missing dataset" on a healthy board.
                default_dataset=bigquery_default_dataset(config),
                connection_properties=[
                    bigquery.ConnectionProperty("time_zone", composed.time_zone)
                ],
            ),
            # A dataset outside the default region is invisible without it.
            location=config.get("location"),
        )
    except Exception as exc:  # noqa: BLE001 — BigQuery SDK boundary
        # BadRequest is the SDK's "this SQL is wrong". An unresolvable relation
        # arrives as NotFound instead — a sibling of BadRequest, not a subclass
        # — so it is matched on the same substrings the execute-path classifier
        # uses (`base.BIGQUERY_UNKNOWN_REF_SUBSTRINGS`), and a dropped table
        # gets one verdict whether it is executed or checked. Everything else
        # (Forbidden, transport, credentials — including a client that never
        # constructed) never ruled on the query.
        message = str(exc)
        return _failure(
            message,
            rejected=isinstance(exc, BadRequest)
            or any(sub in message for sub in BIGQUERY_UNKNOWN_REF_SUBSTRINGS),
            adapter_type="bigquery",
            mechanism=_BIGQUERY_DRY_RUN,
        )
    schema = query_job.schema
    if schema is None:
        # BigQuery reports no schema for a script — validity, without columns.
        return WarehouseCheck(
            status="valid",
            adapter_type="bigquery",
            mechanism=_BIGQUERY_DRY_RUN,
            columns_checked=False,
            reason="BigQuery reports no result schema for a multi-statement dry run",
        )
    return WarehouseCheck(
        status="valid",
        adapter_type="bigquery",
        mechanism=_BIGQUERY_DRY_RUN,
        columns_checked=True,
        # Spelled as `DbtBackend` names result columns before a chart sees them.
        columns=[
            WarehouseCheckColumn(
                name=result_column_name(field.name, "bigquery"),
                type=str(field.field_type),
            )
            for field in schema
        ],
    )
