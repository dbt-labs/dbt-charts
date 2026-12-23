"""SQL statement-type guard for dbt_charts.core.

Public validators (plus `build_skeleton`, the Jinja skeletonizer they
share with `core/inspect/relations.py`):
  validate_select_only(sql, dialect=None)  — read-only queries only
  validate_setup_sql(sql, dialect=None)    — TEMP CREATE + DuckDB MACRO only
Both read `sql` as a Jinja template. Their `validate_rendered_*` twins take
already-rendered SQL, and also refuse text sqlglot would skip as a comment but
a warehouse would not: `{# ... #}` and MySQL's executable `/*! ... */`.

All raise MutatingSqlError on policy violation, UnparseableSqlError when
the SQL skeleton cannot be statically determined (Jinja shapes we don't model,
or sqlglot parse failure). Callers decide what to do with each error type.

The approach:
1. Build a SQL skeleton from the Jinja AST: TemplateData verbatim, {{ expr }}
   as placeholder identifiers, {% if %}/{% for %}/{% set %} walked structurally
   so both branches of if are included (catching malicious-branch injection).
   Unknown node types raise UnparseableSqlError (default-deny).
2. Strip a leading EXPLAIN / EXPLAIN ANALYZE keyword — sqlglot opaquely wraps
   `EXPLAIN <anything>` as a Command node, so the inner statement is invisible
   to AST allowlist checks. Strip-and-revalidate forces the inner body through
   the same gate, so `EXPLAIN DROP TABLE x` fails like the bare DROP would.
3. sqlglot.parse(skeleton, read=dialect) to get top-level statements.
4. Walk statements against the function's allowlist, then scan descendants for
   mutating-statement types so CTE-laundered DML (`WITH x AS (DELETE …) SELECT
   * FROM x`) is rejected.
"""

from __future__ import annotations

import re
import secrets
from collections.abc import Callable, Iterable, Mapping
from itertools import pairwise
from typing import Any, Final, overload

import jinja2
import jinja2.nodes
import sqlglot
import sqlglot.errors
import sqlglot.expressions as exp
from sqlglot.dialects import DIALECT_MODULE_NAMES
from sqlglot.dialects.dialect import Dialect
from sqlglot.tokens import Tokenizer, TokenType

from dbt_charts.core.config import get_execution_config
from dbt_charts.core.diagnostics.execution import (
    MutatingSqlError,
    SqlErrorPosition,
    UnparseableSqlError,
)
from dbt_charts.core.sources.models import SourceConfig

# The identifier prefix build_skeleton splices in place of `{{ expr }}`.
# Consumers detecting templated identifiers must match on this constant — a
# hand-copied spelling silently disables their guards when this changes.
SKELETON_PLACEHOLDER_PREFIX = "__dct_j"


@overload
def sqlglot_dialect(dialect: str) -> str: ...
@overload
def sqlglot_dialect(dialect: None) -> None: ...
@overload
def sqlglot_dialect(dialect: str | None) -> str | None: ...
def sqlglot_dialect(dialect: str | None) -> str | None:
    """Translate a dbt charts dialect name to the sqlglot equivalent.

    sqlglot knows 'tsql' (not 'sqlserver'/'mssql') and 'mysql' (not 'mariadb').
    Returns None unchanged (sqlglot default dialect).
    """
    if dialect is None:
        return None
    aliases = get_execution_config().dialect_aliases
    return aliases.get(dialect, dialect)


# sqlglot's own `Dialect.classes` imports every dialect module to answer a
# membership question; the module names are the same set, already in memory.
_SQLGLOT_DIALECTS: Final[frozenset[str]] = frozenset(DIALECT_MODULE_NAMES)


def is_sqlglot_dialect(name: str | None) -> bool:
    """Whether *name* (already through `sqlglot_dialect`) is a sqlglot dialect."""
    return name in _SQLGLOT_DIALECTS


def require_sqlglot_dialect(dialect: str | None) -> str | None:
    """`sqlglot_dialect`, raising ValueError for a name sqlglot has no dialect for."""
    resolved = sqlglot_dialect(dialect)
    if resolved is not None and not is_sqlglot_dialect(resolved):
        raise ValueError(
            f"Unknown SQL dialect {dialect!r}. Use a sqlglot dialect name "
            "(duckdb, bigquery, postgres, tsql, ...) or an alias such as sqlserver."
        )
    return resolved


def source_dialect(source_type: str | None) -> str | None:
    """A source's `type` when it names a sqlglot dialect, else None.

    None means "could not establish one" (csv/json/parquet file sources,
    `dbt_profile`, ...).
    """
    if source_type is None or not is_sqlglot_dialect(sqlglot_dialect(source_type)):
        return None
    return source_type


def registered_source_type(
    source: str | None,
    sources: Mapping[str, Any],  # type-state: explicit_any — raw or validated registry
) -> str | None:
    """The `type` of the registry entry named `source`, or None when there is none."""
    if source is None:
        return None
    config = sources.get(source)
    # The registry holds either a raw dict or a validated config, depending on
    # how far normalization has gotten — `source_cache_layer` reads it the same
    # two ways. Handling only the dict would silently stop warning for the
    # other caller rather than fail.
    if isinstance(config, dict):
        source_type = config.get("type")
    elif isinstance(config, SourceConfig):
        source_type = config.type
    else:
        return None
    return source_type if isinstance(source_type, str) else None


def dialect_for_source(
    source: str | None,
    sources: Mapping[str, Any],  # type-state: explicit_any — raw or validated registry
) -> str | None:
    """The sqlglot dialect for a query's source, or None when unresolvable.

    A source's `type` is its dialect when the type names one ("duckdb",
    "bigquery", "sqlserver" via the alias table). Plenty don't: `csv` /
    `json` / `parquet` are file sources, and `dbt_profile`'s real dialect
    lives in the profile and isn't knowable without reading it. sqlglot's own
    registry is the arbiter — asking it for an unknown name raises rather
    than degrading, and `dialects.get_dialect` can't stand in here because
    it names warehouse types, not every sqlglot dialect.

    This never reads a profile: the compile-time callers must stay free of
    I/O. None means "could not establish one", and they must treat it as "do
    not report parse findings" rather than falling back to the default
    dialect: parsing BigQuery SQL as generic SQL is how a parse warning ends
    up firing on ~40% of real boards. Callers that lint SQL the user asked to
    check (`agent_api.query.source_sql_dialect`) read the profile themselves.
    """
    return source_dialect(registered_source_type(source, sources))


# Top-level statements allowed by validate_select_only. exp.Select is further
# narrowed by an INTO-anywhere descendant scan below.
_ALLOWED_QUERY_NODES: frozenset[type[exp.Expression]] = frozenset(
    {
        exp.Select,
        exp.Subquery,
        exp.Union,
        exp.Intersect,
        exp.Except,
        exp.Describe,
        exp.Show,
        # DuckDB's PIVOT / UNPIVOT statement forms (`UNPIVOT t ON a, b`) are
        # SELECT sugar; the descendant scan still bans any write inside them.
        exp.Pivot,
    }
)

# Mutating statement types that must not appear anywhere in a SELECT-family
# tree — including inside CTEs, subqueries, and UNION arms. The CTE-laundered
# bypass shape `WITH x AS (DELETE … RETURNING *) SELECT * FROM x` parses as a
# top-level Select with the DML buried as a descendant; descendant-scan closes
# the gap. Top-level type-allowlist would otherwise admit the outer Select.
_DISALLOWED_DESCENDANT_NODES: tuple[type[exp.Expression], ...] = (
    exp.Insert,
    exp.Update,
    exp.Delete,
    exp.Merge,
    exp.Drop,
    exp.Alter,
    exp.TruncateTable,
    exp.Create,
    exp.Pragma,
    exp.Grant,
    exp.Attach,
    exp.Detach,
    # sqlglot has no exp.Revoke as of 26.x; REVOKE parses as a Command at the
    # top level and is caught there. If a future sqlglot adds Revoke as a
    # dedicated node, add it here so a buried REVOKE inside a CTE is caught.
)

_ALLOWED_SETUP_NODES: frozenset[type[exp.Expression]] = frozenset({exp.Create})


# sqlglot models `EXPLAIN <stmt>` as an opaque Command — the inner statement
# is invisible to the AST. Strip the EXPLAIN keyword (and common modifiers)
# from the skeleton so the body re-parses through the normal allowlist and
# `EXPLAIN DROP TABLE x` fails like the bare DROP would. Only the leading
# EXPLAIN is stripped — a mid-stream `…; EXPLAIN …` parses as Command and
# is rejected by the allowlist (acceptable fail-closed for an uncommon shape).
_EXPLAIN_PREFIX_RE = re.compile(
    r"^\s*EXPLAIN"
    r"(?:\s+(?:ANALYZE|VERBOSE|QUERY\s+PLAN))*"
    r"(?:\s*\([^)]*\))?"
    r"\s+",
    re.IGNORECASE,
)


def _strip_explain_prefix(skeleton: str) -> str:
    return _EXPLAIN_PREFIX_RE.sub("", skeleton, count=1)


# Databricks Delta Lake adds DETAIL / HISTORY variants to DESCRIBE that
# sqlglot does not model — `DESCRIBE DETAIL my_table` fails to parse. Both
# variants are read-only metadata reads (mirrors of Delta-log inspection).
# Strip the variant keyword so the body re-parses as a standard exp.Describe.
_DESCRIBE_VARIANT_PREFIX_RE = re.compile(
    r"^\s*DESCRIBE\s+(?:DETAIL|HISTORY)\s+",
    re.IGNORECASE,
)


def _strip_describe_variant_prefix(skeleton: str) -> str:
    return _DESCRIBE_VARIANT_PREFIX_RE.sub("DESCRIBE ", skeleton, count=1)


# Read-only commands sqlglot falls back to `Command` for on dialects that
# lack a dedicated node (postgres / bigquery / redshift / databricks / default
# all parse `SHOW TABLES` as `Command(name="SHOW")`). Terminal commands —
# no inner statement to revalidate.
_ALLOWED_TOP_LEVEL_COMMAND_KEYWORDS: frozenset[str] = frozenset({"SHOW"})


def _is_allowed_top_level_command(stmt: exp.Expression) -> bool:
    return (
        isinstance(stmt, exp.Command)
        and (stmt.name or "").upper() in _ALLOWED_TOP_LEVEL_COMMAND_KEYWORDS
    )


def _ends_mid_statement(sql: str) -> bool:
    try:
        tokens = Tokenizer().tokenize(sql)
    except sqlglot.errors.TokenError:
        return False
    return bool(tokens) and tokens[-1].token_type != TokenType.SEMICOLON


def _walk_jinja(
    node: jinja2.nodes.Node,
    out: list[str],
    counter: list[int],
    all_branches: bool = True,
    marker: str = "",
    value_names: frozenset[str] = frozenset(),
) -> None:
    """Walk a jinja2 AST, appending SQL fragments to *out*.

    counter is a one-element list used as a mutable int for placeholder naming.
    Raises UnparseableSqlError for any node type outside the explicit table —
    default-deny so AssignBlock / Macro / Include / extension nodes never
    silently swallow embedded SQL.

    ``all_branches`` is the mutation guard's posture: every branch of an
    ``{% if %}`` reaches the parser, joined by ``;`` so each reads as its own
    statement. Pass False for the primary branch alone — see
    ``_branch_join_is_the_artifact``.

    A bare ``{{ name }}`` in ``value_names`` is marked for ``build_skeleton``
    to settle once the text around it is known.

    A non-empty ``marker`` tags the join of an ``{% if %}`` that opens mid
    statement with a ``/*marker*/`` comment: there the branches can only
    continue that statement, never start one of their own.
    """
    if isinstance(node, jinja2.nodes.Template):
        for child in node.body:
            _walk_jinja(child, out, counter, all_branches, marker, value_names)

    elif isinstance(node, jinja2.nodes.TemplateData):
        out.append(node.data)

    elif isinstance(node, jinja2.nodes.Output):
        # Output interleaves TemplateData (literal SQL) and expression nodes
        # ({{ ref('orders') }}, {{ var }}, …). Literals pass through; each
        # expression becomes a placeholder identifier.
        for child in node.nodes:
            if isinstance(child, jinja2.nodes.TemplateData):
                out.append(child.data)
            elif isinstance(child, jinja2.nodes.Name) and child.name in value_names:
                out.append(f"\x00{counter[0]}\x00")
                counter[0] += 1
            else:
                out.append(f"{SKELETON_PLACEHOLDER_PREFIX}{counter[0]}__")
                counter[0] += 1

    elif isinstance(node, jinja2.nodes.If):
        # jinja2 represents elif_ as a flat list of If nodes (each with empty
        # elif_), not a linked-list chain. Iterate every element so DROPs
        # buried in the 2nd / 3rd elif slot are walked, not just the first.
        separator = (
            f" ; /*{marker}*/ "
            if marker and _ends_mid_statement("".join(out))
            else " ; "
        )
        for child in node.body:
            _walk_jinja(child, out, counter, all_branches, marker, value_names)
        if not all_branches:
            return
        for elif_node in node.elif_:
            out.append(separator)
            for child in elif_node.body:
                _walk_jinja(child, out, counter, all_branches, marker, value_names)
        if node.else_:
            out.append(separator)
            for child in node.else_:
                _walk_jinja(child, out, counter, all_branches, marker, value_names)

    elif isinstance(node, jinja2.nodes.For):
        # Walk body once and the `else_` clause if present — jinja2 runs the
        # else clause when the iterable is empty. Same branch-coverage posture
        # as If: SQL hiding in the else branch must reach the skeleton.
        for child in node.body:
            _walk_jinja(child, out, counter, all_branches, marker, value_names)
        if node.else_ and all_branches:
            out.append(" ; ")
            for child in node.else_:
                _walk_jinja(child, out, counter, all_branches, marker, value_names)

    elif isinstance(node, jinja2.nodes.Assign):
        # {% set x = ... %} — emits nothing.
        pass

    else:
        # AssignBlock ({% set sql %}...{% endset %}), Macro, Include, Import,
        # FromImport, Extends, Block, FilterBlock, CallBlock, future jinja2
        # additions — all default-deny. If AssignBlock fell through, the body's
        # SQL would never reach the parser.
        raise UnparseableSqlError(f"unsupported_jinja_node:{type(node).__name__}")


def build_skeleton(
    template_str: str,
    all_branches: bool = True,
    marker: str = "",
    variables_bind: bool = False,
) -> str:
    """Return a SQL skeleton by walking the jinja2 AST.

    TemplateData becomes literal SQL; `{{ expr }}` becomes a placeholder
    identifier; `{% if %}` recurses all branches. Unknown jinja nodes raise
    UnparseableSqlError so no SQL can hide inside them.

    ``variables_bind`` is for a board query's body, where every board variable
    renders as a bound parameter: a bare ``{{ name }}`` the template does not
    assign itself is then a value, and becomes ``NULL`` where it stands as a
    token of its own. Spliced into a name (``events_{{ env }}``,
    ``schema.{{ tbl }}``) or quoted as an identifier, it stays a placeholder.
    """
    if "{{" not in template_str and "{%" not in template_str:
        return template_str

    env = jinja2.Environment()
    try:
        ast = env.parse(template_str)
    except jinja2.TemplateSyntaxError as exc:
        raise UnparseableSqlError(exc) from exc

    value_names: frozenset[str] = frozenset()
    if variables_bind:
        names = list(ast.find_all(jinja2.nodes.Name))
        assigned = {n.name for n in names if n.ctx != "load"}
        value_names = frozenset(n.name for n in names if n.name not in assigned)
        _inline_filter_predicates(ast, assigned)
    out: list[str] = []
    counter = [0]
    _walk_jinja(ast, out, counter, all_branches, marker, value_names)
    return _BOUND_VALUE_MARK_RE.sub(_settle_bound_value, "".join(out))


_FILTER_HELPERS = frozenset({"filter", "filter_date_range"})
_COLUMN_NAME_RE = re.compile(r"[A-Za-z_]\w*(\.[A-Za-z_]\w*)*")


def _inline_filter_predicates(ast: jinja2.nodes.Template, assigned: set[str]) -> None:
    """Read ``{{ filter('col', value) }}`` as the predicate it renders on ``col``.

    The helpers render one condition on the column their first argument names,
    with the value bound as a parameter, so a literal column is as readable as
    ``col = {{ value }}``. A column the call computes, or a template that
    rebinds the helper's name, stays a placeholder.
    """
    for output in ast.find_all(jinja2.nodes.Output):
        for i, child in enumerate(output.nodes):
            if (
                isinstance(child, jinja2.nodes.Call)
                and isinstance(child.node, jinja2.nodes.Name)
                and child.node.name in _FILTER_HELPERS - assigned
                and child.args
                and isinstance(child.args[0], jinja2.nodes.Const)
                and isinstance(child.args[0].value, str)
                and _COLUMN_NAME_RE.fullmatch(child.args[0].value)
            ):
                output.nodes[i] = jinja2.nodes.TemplateData(
                    f"{child.args[0].value} = NULL"
                )


_BOUND_VALUE_MARK_RE = re.compile(r"\x00(\d+)\x00")
# Text that joins a neighbor into one name: a word, a dotted part, a quoted
# identifier, another expression.
_NAME_JOINERS = frozenset('$."`[]\x00')


def _settle_bound_value(match: re.Match[str]) -> str:
    text, start, end = match.string, match.start(), match.end()
    neighbors = [text[start - 1] if start else "", text[end] if end < len(text) else ""]
    if any(c.isalnum() or c == "_" or c in _NAME_JOINERS for c in neighbors):
        return f"{SKELETON_PLACEHOLDER_PREFIX}{match.group(1)}__"
    return "NULL"


def _sqlglot_error_position(
    exc: sqlglot.errors.ParseError, sql: str
) -> SqlErrorPosition | None:
    """SQL-local position for the first entry in exc.errors, or None.

    sqlglot's own `col` is the 1-based position of the LAST character of the
    offending token (`highlight`) — confirmed empirically against
    sqlglot.parser.Parser.raise_error, which builds `col`/`highlight` from the
    same failing token. Walking back by the token's length recovers its
    start; a missing/empty highlight still marks one character at `col`
    rather than reporting no position at all. Returns None when sqlglot
    supplies no line/col, or when the line it names isn't in `sql` (never
    fabricates one).

    `sql` is the exact string sqlglot parsed, so the captured `line_text` is
    the text those columns were measured against — see SqlErrorPosition.
    """
    if not exc.errors:
        return None
    err = exc.errors[0]
    line, col = err.get("line"), err.get("col")
    if line is None or col is None:
        return None
    sql_lines = sql.splitlines()
    if not 1 <= line <= len(sql_lines):
        return None
    highlight = err.get("highlight")
    token_len = len(highlight) if highlight else 1
    return SqlErrorPosition(
        line=line,
        start_col=col - token_len + 1,
        end_col=col + 1,
        line_text=sql_lines[line - 1],
    )


def _strip_read_prefixes(sql: str) -> str:
    return _strip_describe_variant_prefix(_strip_explain_prefix(sql))


def _select_skeleton(sql: str, all_branches: bool = True, marker: str = "") -> str:
    return _strip_read_prefixes(build_skeleton(sql, all_branches, marker))


def _branch_join_is_the_artifact(
    rebuild_single_branch: Callable[[], str], dialect: str | None
) -> bool:
    """True when the skeleton only failed to parse because branches were joined.

    An ``{% if %}`` used in *expression* position — ``HAVING x >= {% if a %}1{%
    else %}0{% endif %}`` — is a statement node in jinja's AST, so the walk
    joins its branches with ``;`` and the parser sees a dangling second
    statement. The SQL is fine; the skeleton is not. Rebuilding with the
    primary branch alone tells the two apart: if that parses, the failure is
    ours, and the caller must not report a position (and so must not warn).

    Deliberately not fixed by making the walk smarter — jinja gives no way to
    tell statement position from expression position, and narrowing the walk
    would blind the mutation guard to SQL hiding in an else branch. Detecting
    the artifact after the fact keeps that coverage intact.
    """
    try:
        sqlglot.parse(rebuild_single_branch(), read=sqlglot_dialect(dialect))
    except (sqlglot.errors.ParseError, sqlglot.errors.TokenError):
        return False
    return True


def as_expression(node: exp.Expr) -> exp.Expression | None:
    """Narrow a sqlglot node to an ``Expression``, or ``None`` if it is not one.

    sqlglot's generic tree-walk methods (``walk``, ``find_all``, ...) and the
    trait bases some node types share (``Query``, ``DDL``, ``AggFunc``) are
    typed against ``Expr``, the abstract base. Every concrete node the parser
    can actually produce multiply-inherits ``Expression``, so this narrows
    back to what the rest of dbt_charts assumes.
    """
    return node if isinstance(node, exp.Expression) else None


def as_expressions(nodes: Iterable[exp.Expr | None]) -> list[exp.Expression]:
    """Narrow every node in *nodes* to ``Expression``, dropping bare ``None``\\s
    (sqlglot's own empty-statement/separator artifact).

    Every concrete statement sqlglot's parser can produce multiply-inherits
    ``Expression`` — an invariant of sqlglot's own class hierarchy, not a
    shape the caller's SQL can trigger. Raises (not ``assert``, so this
    default-deny guard survives ``python -O``) rather than silently dropping
    a node from a mutation-guard's allowlist scan.
    """
    result: list[exp.Expression] = []
    for node in nodes:
        if node is None:
            continue
        expr = as_expression(node)
        if expr is None:
            raise UnparseableSqlError(f"non_expression_node:{type(node).__name__}")
        result.append(expr)
    return result


# A `{{ queries.x }}` reference inlines as `(...) AS x`, which is only valid in
# FROM/JOIN position. Each misuse leaves its own trace in the inlined SQL.
_DOUBLE_ALIAS_RE = re.compile(r"\)\s+AS\s+(\w+)\s+AS\s+(\w+)", re.IGNORECASE)
_REFERENCE_AS_CTE_RE = re.compile(r"\)\s+AS\s+(\w+)\s+SELECT\b", re.IGNORECASE)
_REFERENCE_IN_CTE_PARENS_RE = re.compile(
    r"(\w+)\s+AS\s*\(\s*\(.*\)\s+AS\s+(\w+)\s*\)", re.IGNORECASE | re.DOTALL
)


def reference_alias_advice(
    sql: str,
) -> str | None:  # type-state: optional — no recognized shape, no advice
    """The fix for a ``{{ queries.x }}`` used where its ``(...) AS x`` is invalid.

    Covers an alias written after the reference (``) AS x AS g``) and the
    reference as a CTE body, bare (``WITH x AS (...) AS x SELECT``) or inside
    the CTE's own parentheses (``WITH x AS ((...) AS x)``). Meant for SQL that
    already failed; it only recognizes the shapes, it does not validate.
    """
    if (match := _DOUBLE_ALIAS_RE.search(sql)) is not None:
        return (
            "A `{{ queries.x }}` reference already carries its alias: delete the "
            f"`AS {match[2]}` you wrote after it; to alias it, wrap it: "
            f"(SELECT * FROM {{{{ queries.{match[1]} }}}}) AS {match[2]}"
        )
    if (match := _REFERENCE_AS_CTE_RE.search(sql)) is not None:
        cte, reference = match[1], match[1]
    elif (match := _REFERENCE_IN_CTE_PARENS_RE.search(sql)) is not None:
        cte, reference = match[1], match[2]
    else:
        return None
    return (
        "A `{{ queries.x }}` reference is not a CTE body: delete the "
        f"`WITH {cte} AS` and write `FROM {{{{ queries.{reference} }}}}`."
    )


def _reserved_word_advice(
    exc: sqlglot.errors.ParseError,
    dialect: str | None,  # type-state: optional — parser's default dialect
) -> str | None:  # type-state: optional — the parser stopped at no keyword
    """Name the keyword the parser stopped at, when it stopped at one."""
    word = exc.errors[0].get("highlight") if exc.errors else None
    if not word or not word.isidentifier():
        return None
    tokens = sqlglot.tokenize(word, read=sqlglot_dialect(dialect))
    if len(tokens) != 1 or tokens[0].token_type == TokenType.VAR:
        return None
    return f"`{word}` is a reserved word here: rename it or double-quote it."


def _parse_failure_advice(skeleton: str, dialect: str | None) -> str | None:
    """The authoring slip behind a parse failure, when one is recognizable.

    sqlglot reports an unclosed parenthesis or a missing comma between CTEs at
    the first token it cannot place, often far from the cause. Counting tokens,
    not characters, keeps parentheses inside strings and comments out of it.
    """
    try:
        tokens = sqlglot.tokenize(skeleton, read=sqlglot_dialect(dialect))
    except sqlglot.errors.TokenError:
        return None
    if (advice := reference_alias_advice(skeleton)) is not None:
        return advice
    opens = sum(token.token_type == TokenType.L_PAREN for token in tokens)
    closes = sum(token.token_type == TokenType.R_PAREN for token in tokens)
    if opens != closes:
        fix = (
            "a CTE or subquery is missing its closing ')'"
            if opens > closes
            else "there is an extra ')'"
        )
        return f"The SQL has {opens} '(' but {closes} ')': {fix}."
    depth = 0
    for i, token in enumerate(tokens):
        depth += token.token_type == TokenType.L_PAREN
        depth -= token.token_type == TokenType.R_PAREN
        if (
            depth == 0
            and token.token_type == TokenType.R_PAREN
            and [t.token_type for t in tokens[i + 2 : i + 4]]
            == [TokenType.ALIAS, TokenType.L_PAREN]
        ):
            return "A WITH clause needs a comma between CTEs: `), name AS (`."
    return None


def _parse(
    skeleton: str, dialect: str | None, rebuild_single_branch: Callable[[], str]
) -> list[exp.Expr | None]:
    try:
        parsed = sqlglot.parse(skeleton, read=sqlglot_dialect(dialect))
    except sqlglot.errors.TokenError as exc:
        # Sibling of ParseError, not a subclass, so it needs its own clause or it
        # escapes uncoded. It carries no `.errors`: the tokenizer failed before a
        # token existed, so there is nothing to locate and no position to report.
        raise UnparseableSqlError(exc, sql_position=None) from exc
    except sqlglot.errors.ParseError as exc:
        position = (
            None
            if _branch_join_is_the_artifact(rebuild_single_branch, dialect)
            else _sqlglot_error_position(exc, skeleton)
        )
        raise UnparseableSqlError(
            exc,
            sql_position=position,
            advice=_parse_failure_advice(skeleton, dialect)
            or _reserved_word_advice(exc, dialect),
        ) from exc
    return parsed


def _reject_mutating_descendants(
    stmt: exp.Expression, allowlist_label: str = "query"
) -> None:
    """Scan stmt for mutating-statement descendants and raise on first hit.

    Catches CTE-laundered DML (`WITH x AS (DELETE …) SELECT *`), DML inside
    subqueries, DML inside UNION arms, and `SELECT … INTO` at any depth —
    all of which would otherwise pass a top-level type-only check. Used by
    both validate_select_only and validate_setup_sql; the latter passes
    allowlist_label="setup" so the error message names the right policy.

    sqlglot's find_all includes the calling node, so the outer Create on the
    setup path would re-match itself — skip self explicitly. Nested CREATEs
    inside `CREATE TEMP TABLE t AS (CREATE …)` still get rejected.
    """
    for desc in stmt.find_all(*_DISALLOWED_DESCENDANT_NODES):
        if desc is stmt:
            continue
        raise MutatingSqlError(
            rejected_node_kind=type(desc).__name__,
            fragment_preview=desc.sql()[:60],
            allowlist_label=allowlist_label,
        )
    for select in stmt.find_all(exp.Select):
        if select.args.get("into") is not None:
            raise MutatingSqlError(
                rejected_node_kind="Select(into)",
                fragment_preview=stmt.sql()[:60],
                allowlist_label=allowlist_label,
            )


def _is_bq_temp_function_create(stmt: exp.Expression) -> bool:
    """Return True iff stmt is a BigQuery-style CREATE TEMP FUNCTION.

    Used by validate_select_only to permit the BigQuery scripting pattern
    `CREATE TEMP FUNCTION ... ; SELECT ...`. Only FUNCTION kind is accepted;
    CREATE TEMP TABLE and CREATE TEMP VIEW belong in validate_setup_sql, not
    inline query scripts.
    """
    if not isinstance(stmt, exp.Create):
        return False
    kind = (stmt.args.get("kind") or "").upper()
    if kind != "FUNCTION":
        return False
    props = stmt.args.get("properties")
    return props is not None and any(
        isinstance(p, exp.TemporaryProperty) for p in props.expressions
    )


def validate_select_only(sql: str, dialect: str | None = None) -> None:
    """Raise MutatingSqlError on non-read-only SQL; UnparseableSqlError when undetermined.

    Accepts: SELECT (no INTO), WITH, UNION, INTERSECT, EXCEPT, DESCRIBE, SHOW,
    EXPLAIN of an allowed inner statement.
    On BigQuery only: also accepts a script of one or more CREATE TEMP FUNCTION
    statements followed by a final SELECT-family statement (inline scalar UDF
    pattern from Looker-migrated dashboards).
    Rejects: DROP, DELETE, INSERT, UPDATE, ALTER, GRANT, REVOKE, TRUNCATE,
             ATTACH, LOAD, CALL, PRAGMA, CREATE, and any other mutating
             statement — including DML hidden inside a CTE or subquery.

    Args:
        sql: Raw SQL string, possibly containing Jinja expressions.
        dialect: sqlglot dialect name (e.g. "duckdb", "postgres"). None = default.
    """
    marker = secrets.token_hex(8)
    parsed = _parse(
        _select_skeleton(sql, True, marker),
        dialect,
        lambda: _select_skeleton(sql, False),
    )
    continues_statement = {
        id(stmt)
        for before, stmt in pairwise(parsed)
        if isinstance(before, exp.Semicolon)
        and before.comments is not None
        and marker in before.comments
    }
    _check_select_only(parsed, continues_statement, dialect)


# sqlglot strips the delimiters from a comment, so MySQL / MariaDB executable
# comments (`/*! ... */`, `/*!50000 ... */`, `/*M! ... */`) are recognized by
# how their text starts.
_EXECUTABLE_COMMENT_PREFIXES: Final = ("!", "M!")


def _rendered_tokenizer_class(base: type[Tokenizer]) -> type[Tokenizer]:
    class Rendered(base):
        COMMANDS = set()

    Rendered._COMMENTS = {k: v for k, v in base._COMMENTS.items() if k != "{#"}
    return Rendered


def _rendered_tokenizer(dialect: str | None) -> Tokenizer:
    """The dialect's tokenizer, reading comments and commands as a warehouse does.

    Every sqlglot tokenizer skips `{# ... #}` so that templates tokenize; no
    warehouse does, so `{` stays an L_BRACE. `COMMANDS` is emptied because
    sqlglot swallows the rest of an `EXPLAIN` or `SHOW` as one string, hiding
    its comments. Athena delegates to inner tokenizers, so they get the same.
    """
    base = Dialect.get_or_raise(dialect).tokenizer_class
    tokenizer = _rendered_tokenizer_class(base)(dialect)
    for name, inner in list(vars(tokenizer).items()):
        if isinstance(inner, Tokenizer):
            rendered = _rendered_tokenizer_class(type(inner))(inner.dialect)
            setattr(tokenizer, name, rendered)
    return tokenizer


def _reject_comments_a_warehouse_reads(
    sql: str, dialect: str | None, allowlist_label: str = "query"
) -> None:
    """Refuse rendered SQL whose comments, to sqlglot, are SQL to a warehouse.

    Works on tokens, so `{#` or `/*!` inside a string literal, a quoted
    identifier or an ordinary comment is left alone. Executable comments are
    refused on every dialect, because a MySQL-family source's dialect is not
    always known.
    """
    try:
        # The trailing `;` gives comment-only SQL a token to hang comments on.
        tokens = _rendered_tokenizer(sqlglot_dialect(dialect)).tokenize(sql + "\n;")
    except sqlglot.errors.TokenError as exc:
        raise UnparseableSqlError(exc, sql_position=None) from exc
    for token in tokens:
        if token.token_type == TokenType.L_BRACE and sql.startswith("#", token.end + 1):
            raise UnparseableSqlError(
                f"`{{#` at line {token.line}: the read-only check skips "
                "`{# ... #}` as a comment, but a warehouse does not. Remove it, "
                "or put it inside a `/* ... */` comment."
            )
        for comment in token.comments:
            # `--! x` and `#! x` leave the same text behind as `/*! x */`, so
            # confirm against the SQL that this one opened with `/*`.
            if (
                comment.startswith(_EXECUTABLE_COMMENT_PREFIXES)
                and f"/*{comment}" in sql
            ):
                raise MutatingSqlError(
                    rejected_node_kind="ExecutableComment",
                    fragment_preview=f"/*{comment}*/"[:60],
                    allowlist_label=allowlist_label,
                )


def validate_rendered_select_only(sql: str, dialect: str | None = None) -> None:
    """`validate_select_only` for rendered SQL, parsed as SQL text, never as Jinja.

    Also refuses SQL with no statement: an empty parse is also what a statement
    the parser skipped looks like.
    """
    _reject_comments_a_warehouse_reads(sql, dialect)
    skeleton = _strip_read_prefixes(sql)
    parsed = _parse(skeleton, dialect, lambda: skeleton)
    if all(stmt is None or isinstance(stmt, exp.Semicolon) for stmt in parsed):
        raise UnparseableSqlError("the SQL has no statement.")
    _check_select_only(parsed, set(), dialect)


def _check_select_only(
    parsed: list[exp.Expr | None], continues_statement: set[int], dialect: str | None
) -> None:
    statements = [s for s in as_expressions(parsed) if not isinstance(s, exp.Semicolon)]

    # BigQuery inline-UDF scripting pattern: one or more CREATE TEMP FUNCTION
    # statements followed by a SELECT-family statement. This is a read-only
    # pattern — the TEMP FUNCTIONs are ephemeral UDFs, not persistent DDL.
    # Only allowed on the bigquery dialect; other dialects keep the full ban.
    if dialect == "bigquery" and statements:
        leading_temp_fns = [
            s for s in statements[:-1] if _is_bq_temp_function_create(s)
        ]
        if leading_temp_fns and len(leading_temp_fns) == len(statements) - 1:
            final = statements[-1]
            # Validate the TEMP FUNCTION creates for buried DML.
            for fn_stmt in leading_temp_fns:
                _reject_mutating_descendants(fn_stmt)
            # Validate the trailing statement as a normal query.
            if type(final) in _ALLOWED_QUERY_NODES:
                _reject_mutating_descendants(final)
                return
            if _is_allowed_top_level_command(final):
                return
            # Trailing statement is not a SELECT-family — fall through to
            # per-statement validation which will reject it.

    for stmt in statements:
        if type(stmt) in _ALLOWED_QUERY_NODES:
            _reject_mutating_descendants(stmt)
            continue
        if _is_allowed_top_level_command(stmt):
            continue
        if isinstance(stmt, exp.Condition) and id(stmt) in continues_statement:
            _reject_mutating_descendants(stmt)
            continue
        raise MutatingSqlError(
            rejected_node_kind=type(stmt).__name__,
            fragment_preview=stmt.sql()[:60],
        )


def validate_setup_sql(sql: str, dialect: str | None = None) -> None:
    """Raise MutatingSqlError on non-setup SQL; UnparseableSqlError when undetermined.

    Accepts:
      - CREATE TEMP FUNCTION/TABLE/VIEW (any dialect)
      - CREATE [OR REPLACE] MACRO (DuckDB; no TEMP form exists)

    Rejects everything else, including non-TEMP CREATE, DROP, INSERT, etc.
    """
    _check_setup(
        _parse(build_skeleton(sql), dialect, lambda: build_skeleton(sql, False))
    )


def validate_rendered_setup_sql(sql: str, dialect: str | None = None) -> None:
    """`validate_setup_sql` for rendered SQL, parsed as SQL text, never as Jinja.

    Empty or comment-only SQL passes: a `setup_sql` whose `{% if %}` rendered
    nothing has nothing to run.
    """
    _reject_comments_a_warehouse_reads(sql, dialect, allowlist_label="setup")
    _check_setup(_parse(sql, dialect, lambda: sql))


def _check_setup(parsed: list[exp.Expr | None]) -> None:
    for stmt in as_expressions(parsed):
        if isinstance(stmt, exp.Semicolon):
            continue
        if type(stmt) not in _ALLOWED_SETUP_NODES:
            raise MutatingSqlError(
                rejected_node_kind=type(stmt).__name__,
                fragment_preview=stmt.sql()[:60],
                allowlist_label="setup",
            )
        kind = (stmt.args.get("kind") or "").upper()
        # sqlglot represents TEMP via TemporaryProperty in the properties list,
        # not as args["temporary"] = True (that field is always None in practice).
        props = stmt.args.get("properties")
        is_temp = props is not None and any(
            isinstance(p, exp.TemporaryProperty) for p in props.expressions
        )
        is_macro = kind == "MACRO"
        is_allowed_temp_kind = kind in {"FUNCTION", "TABLE", "VIEW"}

        if not (is_macro or (is_temp and is_allowed_temp_kind)):
            raise MutatingSqlError(
                rejected_node_kind=f"Create(kind={kind}, temporary={is_temp})",
                fragment_preview=stmt.sql()[:60],
                allowlist_label="setup",
            )
        # CTAS bodies can smuggle DML through CTEs or SELECT … INTO. Scan
        # descendants the same way validate_select_only does.
        _reject_mutating_descendants(stmt, allowlist_label="setup")
