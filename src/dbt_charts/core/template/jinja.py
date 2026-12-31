"""Jinja dependency analysis and query-reference expansion.

Stage: COMPILE (Part of Step 3: Normalization)
Purpose: Find the variables a template reads and expand ``{{ queries.X }}``
references in query SQL as text. Board text and SQL render elsewhere
(``parameterized.py`` for SQL, the Rust engine for board text).

Entry Points:
    - extract_variable_dependencies(template: str) -> Set[str]
    - extract_sql_variable_dependencies(sql, setup_sql) -> Set[str]
    - query_dependencies(queries) -> dict[str, list[str]]
    - detect_query_dependencies(queries) -> dict[str, list[str]]
    - dependencies_first(dependencies, names) -> list[str]
    - expand_query_refs(query_name, queries) -> str

Dependencies:
    - jinja2 (Environment, meta)

Errors:
    - JinjaError: circular query references
    - CompilationError: a referenced query name is a SQL reserved word
"""

from __future__ import annotations

import re
from collections.abc import Iterable, Mapping
from typing import Any

from jinja2 import (
    Environment,
    TemplateSyntaxError,
    meta,
    nodes as jinja_nodes,
)

from dbt_charts.core.diagnostics.codes import (
    ERR_QUERY_NAME_RESERVED_WORD,
)
from dbt_charts.core.errors import (
    CompilationError,
    JinjaError,
)
from dbt_charts.core.query.refs import QUERY_EMBED_RE
from dbt_charts.core.template.listings import LISTING_FUNCTIONS

# {{ queries.X.cache }} cache-read ref pattern; the inline `{{ queries.X }}` one is
# `QUERY_EMBED_RE`, shared by dependency detection and inline substitution.
_CACHE_REF_RE = re.compile(r"\{\{\s*queries\.(\w+)\s*\.\s*cache\s*\}\}")
# A referenced query name becomes a SQL table alias (`(<sql>) AS <name>`), so it
# must be a usable identifier on every engine. Reject names that collide with a
# SQL reserved word at compile time — otherwise the alias emits a cryptic parse
# error at execution. (ANSI + common Postgres/DuckDB/BigQuery reserved words.)
_SQL_RESERVED_WORDS: frozenset[str] = frozenset(
    {
        "all",
        "and",
        "any",
        "array",
        "as",
        "asc",
        "between",
        "by",
        "case",
        "cast",
        "check",
        "collate",
        "column",
        "constraint",
        "create",
        "cross",
        "current",
        "default",
        "delete",
        "desc",
        "distinct",
        "drop",
        "else",
        "end",
        "except",
        "exists",
        "false",
        "fetch",
        "for",
        "foreign",
        "from",
        "full",
        "group",
        "having",
        "in",
        "inner",
        "insert",
        "intersect",
        "into",
        "is",
        "join",
        "left",
        "like",
        "limit",
        "natural",
        "not",
        "null",
        "offset",
        "on",
        "or",
        "order",
        "outer",
        "primary",
        "qualify",
        "references",
        "right",
        "select",
        "set",
        "some",
        "table",
        "then",
        "to",
        "true",
        "union",
        "unique",
        "update",
        "using",
        "values",
        "when",
        "where",
        "window",
        "with",
    }
)


def _validate_query_ref_name(name: str) -> None:
    """Reject a referenced query name that can't be a SQL table alias.

    A ``{{ queries.X }}`` / ``{{ queries.X.cache }}`` reference renders as
    ``(<sql>) AS X``, so X has to be a plain, non-reserved SQL identifier.
    """
    if name.lower() in _SQL_RESERVED_WORDS:
        raise CompilationError.from_code(ERR_QUERY_NAME_RESERVED_WORD, name=name)


# dbt charts runtime namespaces/callables — always stripped from dependency analysis.
# These names conflict with dbt charts helper functions injected into the Jinja context
# at render time. Users must not declare variables with these names.
RESERVED_VARIABLE_NAMES: frozenset[str] = frozenset(
    {
        "filter",
        "filter_date_range",
        "queries",
        *LISTING_FUNCTIONS,
    }
)

# dbt SQL Jinja builtins that appear as CALLS in embedded dbt model SQL.
# Stripped from dependency analysis only when the name appears as a function call
# (e.g. {{ source('schema', 'table') }}), NOT when referenced bare ({{ source }}).
# A bare ref means the user declared a variable with that name (e.g. a "source"
# dropdown filter) — that is valid and should flow through to validation.
_DBT_BUILTIN_CALLS: frozenset[str] = frozenset(
    {
        "ref",
        "source",
        "var",
        "env_var",
        "config",
        "is_incremental",
        # Note: 'this' is omitted — in dbt SQL it is always a bare token, never a call.
        # {{ this }} in a dbt charts board query is an undefined user variable reference.
    }
)


# `identifier(variable)` is a helper only in a query's `sql`; every other template reads the
# name as an ordinary variable.
_SQL_HELPER_CALLS: frozenset[str] = _DBT_BUILTIN_CALLS | {"identifier"}


def extract_variable_dependencies(template_str: str) -> set[str]:
    """Extract variable names referenced in a Jinja template.

    Uses Jinja's AST parser to find all undeclared variables in the template.
    Filters out known helper functions and namespaces.

    This is used during normalization to track which variables a query,
    chart title, or other template depends on.

    Args:
        template_str: String potentially containing Jinja expressions

    Returns:
        Set of variable names referenced in the template

    Example:
        >>> extract_variable_dependencies(
        ...     "SELECT * FROM orders WHERE region = '{{ region }}'"
        ... )
        {'region'}

        >>> extract_variable_dependencies(
        ...     "SELECT * WHERE {{ filter('region', region) }}"
        ... )
        {'region'}
    """
    return _variable_dependencies(template_str, sql_helpers=False)


def _variable_dependencies(template_str: str, *, sql_helpers: bool) -> set[str]:
    """`extract_variable_dependencies`; `sql_helpers` also reads a called `identifier`
    as the query-SQL helper rather than a variable."""
    if not template_str:
        return set()

    # Quick check - no Jinja syntax
    if "{{" not in template_str and "{%" not in template_str:
        return set()

    try:
        env = Environment()
        ast = env.parse(template_str)
        undeclared = meta.find_undeclared_variables(ast)

        # Always strip dbt charts runtime helpers — never user variables.
        result = undeclared - RESERVED_VARIABLE_NAMES

        # Strip dbt builtins only when they appear as FUNCTION CALLS, not bare refs.
        # {{ source('schema','table') }} → call → strip.
        # {{ source }} → bare Name node → keep (user declared variable named 'source').
        #
        # Strategy: collect the object IDs of Name nodes used as call targets, then
        # find all Name nodes — those whose id is NOT in call_target_ids are bare refs.
        # Names that appear bare are NOT subtracted even if they are dbt builtins.
        call_target_ids = {
            id(node.node)
            for node in ast.find_all(jinja_nodes.Call)
            if isinstance(node.node, jinja_nodes.Name)
        }
        bare_names = {
            node.name
            for node in ast.find_all(jinja_nodes.Name)
            if id(node) not in call_target_ids
        }
        # Subtract only the dbt builtins that are NOT referenced bare.
        builtins = _SQL_HELPER_CALLS if sql_helpers else _DBT_BUILTIN_CALLS
        result -= builtins - bare_names

        return result
    except TemplateSyntaxError:
        # Jinja syntax errors are expected here for invalid templates.
        # Return empty set - the actual render will catch and report the syntax error
        # with proper context. This is intentionally silent because this function
        # is only used for dependency detection, not validation.
        return set()


def extract_sql_variable_dependencies(sql: str, setup_sql: str | None) -> set[str]:
    """Variables named by a SQL query's own `sql` and `setup_sql`."""
    deps = _variable_dependencies(sql, sql_helpers=True)
    if setup_sql:
        deps |= extract_variable_dependencies(setup_sql)
    return deps


_Queries = Mapping[str, Any]  # type-state: explicit_any — a query model or its dict


def query_dependencies(queries: _Queries) -> dict[str, list[str]]:
    """Each query's dependencies: the names its SQL reads as ``{{ queries.NAME }}``
    or ``{{ queries.NAME.cache }}``. Checks nothing: a name may be missing from
    *queries*, and the graph may hold a cycle."""
    dependencies: dict[str, list[str]] = {}

    for name, query in queries.items():
        deps: list[str] = []

        # Get SQL content
        sql = None
        if hasattr(query, "sql"):
            sql = query.sql
        elif isinstance(query, dict):
            sql = query.get("sql")

        if sql:
            # Find {{ queries.NAME }} inline refs
            matches = QUERY_EMBED_RE.findall(sql)
            deps.extend(matches)
            # Find {{ queries.NAME.cache }} cache-read refs — same dependency
            # semantics: NAME must exist and must be executed before the composer.
            cache_matches = _CACHE_REF_RE.findall(sql)
            deps.extend(cache_matches)
        dependencies[name] = deps

    return dependencies


def detect_query_dependencies(queries: _Queries) -> dict[str, list[str]]:
    """Detect dependencies between queries for circular reference detection.

    Scans query SQL for {{ queries.* }} references and builds a dependency graph.
    Raises an error if circular dependencies are detected.

    Args:
        queries: Dictionary of query definitions

    Returns:
        Dictionary mapping query name to list of dependencies

    Raises:
        JinjaError: If circular dependencies detected
        CompilationError: If a referenced query name is a reserved SQL word
    """
    dependencies = query_dependencies(queries)
    # Every referenced name becomes a SQL table alias — fail fast on
    # reserved-word names before they reach the database.
    for deps in dependencies.values():
        for ref_name in deps:
            _validate_query_ref_name(ref_name)
    _detect_circular(dependencies)
    return dependencies


def _detect_circular(dependencies: dict[str, list[str]]) -> None:
    """Detect circular dependencies using DFS.

    Args:
        dependencies: Dependency graph

    Raises:
        JinjaError: If circular dependency found
    """
    visited: set[str] = set()
    rec_stack: set[str] = set()

    def dfs(node: str, path: list[str]) -> None:
        if node in rec_stack:
            cycle = path[path.index(node) :] + [node]
            raise JinjaError(
                f"Circular query dependency detected: {' -> '.join(cycle)}"
            )

        if node in visited:
            return

        visited.add(node)
        rec_stack.add(node)

        for dep in dependencies.get(node, []):
            if dep in dependencies:  # Only follow known queries
                dfs(dep, path + [node])

        rec_stack.remove(node)

    for query_name in dependencies:
        dfs(query_name, [])


def dependencies_first(
    dependencies: Mapping[str, list[str]], names: Iterable[str]
) -> list[str]:
    """*names* and everything they depend on, each after its dependencies.

    Args:
        dependencies: Dependency graph from query_dependencies()
        names: The queries to order

    Returns:
        List of query names with leaf nodes first. In a cycle no such order
        exists: one of its queries comes before a dependency of its own.
    """
    visited: set[str] = set()
    order: list[str] = []

    def visit(name: str) -> None:
        if name in visited:
            return
        visited.add(name)
        for dep in dependencies.get(name, []):
            if dep in dependencies:
                visit(dep)
        order.append(name)

    for name in names:
        visit(name)

    return order


def _get_query_sql(query: Any) -> str:
    """Extract a query's raw SQL body (before any subquery wrapping)."""
    if hasattr(query, "sql"):
        sql = query.sql
        return sql if isinstance(sql, str) else ""
    elif isinstance(query, dict):
        sql = query.get("sql", "")
        return sql if isinstance(sql, str) else ""
    return str(query)


def _substitute_query_refs(sql: str, resolved: dict[str, str]) -> str:
    """Replace {{ queries.X }} tokens with X's resolved SQL as an aliased subquery.

    Each reference expands to ``(<resolved sql>) AS X`` — parenthesized so it is a
    valid subquery and aliased to the query name so the same authored SQL runs on
    both the DuckDB cache engine and Cloud Postgres (which requires the alias).
    This matches _QueryProxy.__str__. Because the expansion carries an alias, a
    reference is only valid in **FROM/JOIN (table) position** — using it as a CTE
    body (``WITH t AS ({{ queries.X }})``) or a scalar subquery emits invalid SQL.
    Uses regex substitution so that only query references are expanded; variable
    expressions ({{ var }}) and other Jinja constructs are left untouched for the
    single parameterized render on the way to the warehouse.
    """

    def _replacer(m: re.Match[str]) -> str:
        name = m.group(1)
        if name in resolved:
            return f"({resolved[name]}) AS {name}"
        return m.group(0)  # leave unresolved if not in map

    return QUERY_EMBED_RE.sub(_replacer, sql)


def expand_query_refs(query_name: str, queries: dict[str, Any]) -> str:
    """Expand a query's {{ queries.* }} references, recursively, as text.

    Each reference is replaced by its target's own already-expanded SQL, in
    topological order, so a query composed of a query composed of a query
    resolves all the way down. Nothing else is touched: ``{{ variable }}``,
    ``{{ filter(...) }}`` and every other Jinja construct come out exactly as the
    author wrote them.

    Leaving them is the point. The SQL returned here still goes through the
    parameterized render on its way to the warehouse, and that render must be the
    only one — a variable value substituted here would be sitting in template
    position when the next pass read it, and values come from URL query
    parameters. Expanding references is the one thing that render cannot do for
    itself, because the query namespace it resolves against inlines a query's raw
    SQL without recursing.

    Args:
        query_name: The target query to expand
        queries: Full query registry (name -> query object or dict)

    Returns:
        The target query's SQL with every query reference expanded

    Raises:
        JinjaError: If circular dependencies are detected.
        CompilationError: If a referenced query name is a SQL reserved word
            (both via detect_query_dependencies).
    """
    # Build dependency graph (validates no cycles), then walk leaves-first so
    # each query expands against dependencies that are themselves expanded.
    deps = detect_query_dependencies(queries)

    expanded: dict[str, str] = {}
    for name in dependencies_first(deps, deps):
        if name not in queries:
            continue
        raw_sql = _get_query_sql(queries[name])
        if raw_sql and ("{{ queries." in raw_sql or "{{queries." in raw_sql):
            expanded[name] = _substitute_query_refs(raw_sql, expanded)
        else:
            expanded[name] = raw_sql

    return expanded.get(query_name, _get_query_sql(queries.get(query_name, "")))
