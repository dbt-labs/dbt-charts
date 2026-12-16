"""Parameterized query rendering module.

Stage: COMPILE
Purpose: Render Jinja templates to parameterized SQL for SQL injection prevention.

Instead of interpolating values directly into SQL strings (vulnerable to injection):
    "SELECT * FROM orders WHERE date >= '2024-01-01'"

This module renders to parameterized queries (safe):
    sql = "SELECT * FROM orders WHERE date >= $1"
    params = ["2024-01-01"]

Entry Points:
    - render_parameterized(template, variables, dialect, warehouse) ->
      ParameterizedQuery. `dialect` is the placeholder style; `warehouse` is
      the engine whose SQL the helpers spell, and defaults to `dialect` — the
      two differ only where placeholders are an internal round trip that no
      engine parses (see InlinePlaceholderDialect).
    - make_filter_helper(emit, dialect) / make_filter_date_range_helper(emit,
      dialect) -> the filter() helpers Jinja calls, over a caller-supplied
      value-emission strategy. Both callers pass a collector's add_param; they
      differ in the placeholder style the collector's dialect emits, and in
      whether the result is bound by a driver or flattened to literals for one
      that takes no bindings. The dialect is the warehouse, not necessarily
      the collector's: it spells "compare this column as a date" per engine —
      see SQLDialect.date_expr().

The executor then uses: cursor.execute(sql, params)

Security Notes:
    - Values reach SQL only through the emission strategy, as a collected
      parameter standing behind a placeholder; never by interpolation in this
      module
    - Operator validation uses VALID_OPERATORS allowlist
    - Column/table names are validated to prevent injection via identifiers

Dependencies:
    - jinja2
    - dbt_charts.core.dialects (for parameter placeholder styles)
"""

from __future__ import annotations

import hashlib
import json
import re
from collections.abc import Callable, Iterator, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import date, datetime
from typing import Any, NamedTuple, NoReturn, SupportsIndex

from jinja2 import (
    StrictUndefined,
    TemplateError,
    TemplateSyntaxError,
    UndefinedError,
)

from dbt_charts.core.diagnostics.codes import (
    ERR_FILTER_DATE_RANGE_TIMESTAMP,
    ERR_IDENTIFIER_NOT_A_VARIABLE,
    ERR_IDENTIFIER_OPTIONS_UNAVAILABLE,
    ERR_IDENTIFIER_VALUE_INVALID,
    ERR_VARIABLE_VALUE_NOT_IN_OPTIONS,
)
from dbt_charts.core.diagnostics.execution import ExecutionError
from dbt_charts.core.diagnostics.hints import backticked_list
from dbt_charts.core.dialects import VALID_OPERATORS, SQLDialect, get_dialect
from dbt_charts.core.dialects.identifier import sql_identifier
from dbt_charts.core.errors import (
    CompilationError,
    JinjaError,
    TemplateOutputTooLargeError,
)
from dbt_charts.core.query.sql_guard import require_sqlglot_dialect
from dbt_charts.core.template._helpers import (
    _LenientUndefined,
    _QueryNamespace,
    template_error_location,
    undefined_variable_advice,
)
from dbt_charts.core.template.daterange import (
    current_board_clock,
    parse_daterange_preset,
)
from dbt_charts.core.template.environment import BoardTemplateEnvironment
from dbt_charts.core.template.output_budget import (
    TemplateOutputBudgetExceeded,
    render_with_budget,
)

# Bare identifiers joined by dots, to any depth: `col`, `table.col`, and
# `schema.table.col` for a table outside the connection's default schema.
_VALID_IDENTIFIER_PATTERN = re.compile(
    r"[a-zA-Z_][a-zA-Z0-9_]*(\.[a-zA-Z_][a-zA-Z0-9_]*)*"
)


def _validate_identifier(identifier: str, identifier_type: str = "column") -> None:
    """Validate SQL identifier (column or table.column) to prevent injection.

    Args:
        identifier: The identifier to validate
        identifier_type: Type for error messages ("column", "table", etc.)

    Raises:
        ValueError: If identifier is invalid (empty or contains invalid chars)

    Security:
        Only allows alphanumeric characters, underscores, and dots separating
        them. Every dot-separated part must start with a letter or underscore.

    Limitations:
        - Does not support quoted identifiers ("Column Name")
        - Does not support Unicode identifiers
        For these cases, use raw SQL with manual parameterization.
    """
    if not identifier:
        raise ValueError(f"Invalid {identifier_type} name: cannot be empty")

    if not _VALID_IDENTIFIER_PATTERN.fullmatch(identifier):
        raise ValueError(
            f"Invalid {identifier_type} name: {identifier!r}. "
            f"Must contain only letters, numbers, and underscores, optionally "
            f"qualified with dots (table.column, schema.table.column). Each part "
            f"must start with a letter or underscore."
        )


def _validate_operator(operator: object) -> str:
    """Validate SQL operator against allowlist to prevent injection.

    Typed ``object`` because the value arrives from Jinja template text — an
    author can pass a list or int here, and the validator is the boundary
    that must reject it with a usable error.

    Args:
        operator: The operator to validate

    Returns:
        The normalized (uppercase) operator

    Raises:
        ValueError: If operator is not a string or is not in the allowlist
    """
    if not isinstance(operator, str):
        raise ValueError(
            f"operator must be a string, got {type(operator).__name__}: {operator!r}. "
            f"Must be one of: {', '.join(sorted(VALID_OPERATORS))}"
        )
    op_upper = operator.upper().strip()
    if op_upper not in VALID_OPERATORS:
        raise ValueError(
            f"Invalid SQL operator: {operator!r}. "
            f"Must be one of: {', '.join(sorted(VALID_OPERATORS))}"
        )
    return operator


class DateRangeFilter(NamedTuple):
    """One non-empty ``filter_date_range()`` call: the column and calendar bounds."""

    column: str
    start: date
    end: date


def _as_date(
    bound: Any,  # type-state: explicit_any — a runtime variable value: date, datetime, or string
) -> date | None:
    """The calendar date of a bound, or None for a string ISO parsing rejects."""
    if isinstance(bound, date):
        return bound
    try:
        return datetime.fromisoformat(str(bound)).date()
    except ValueError:
        return None


@dataclass
class ParameterizedQuery:
    """Result of parameterized SQL rendering.

    Attributes:
        sql: SQL with parameter placeholders (e.g., $1, $2)
        params: List of parameter values in order
        template_hash: Hash of the original template for caching
    """

    sql: str
    params: list[Any] = field(default_factory=list)
    template_hash: str = ""


# How one runtime variable value becomes the SQL text standing for it. The
# filter helpers never write a value into SQL themselves — they call this, and
# the caller's collector decides which placeholder style stands in for the
# value until something downstream binds or inlines it.
Emitter = Callable[[Any], str]  # type-state: explicit_any — a runtime variable value


class _ParameterCollector:
    """Collects parameters during Jinja rendering.

    This class intercepts variable access during Jinja rendering,
    collecting values for parameterization and returning placeholders.
    """

    def __init__(
        self,
        variables: dict[str, Any],
        dialect: SQLDialect,
        exclude_vars: set[str] | None = None,
    ) -> None:
        """Initialize parameter collector.

        Args:
            variables: Original variable values
            dialect: SQL dialect for placeholder generation
            exclude_vars: Variable names to exclude from parameterization
                (e.g., 'queries' namespace, helper functions)
        """
        self.variables = variables
        self.dialect = dialect
        self.exclude_vars = exclude_vars or set()
        self.params: list[Any] = []
        self._param_index = 0
        # Deduplication only works for indexed-placeholder dialects ($1, $2, …) where
        # the same $N can repeat in SQL against a single param entry.  For positional-only
        # placeholders (?, %s) every occurrence needs its own param entry.
        self._deduplicate = dialect.param(1) != dialect.param(2)
        self._seen_params: dict[tuple[Any, ...], int] = {}

    def add_param(
        self,
        value: Any,  # type-state: explicit_any — a runtime variable value; any scalar or list the author bound
    ) -> str:  # type-state: explicit_any — a runtime variable value; any scalar or list the author bound
        """Append one value and return its placeholder.

        No dedup: the caller is the filter helpers, whose values arrive as
        expression results rather than named variables, so there is no name to
        key a repeat on.
        """
        self._param_index += 1
        self.params.append(value)
        return self.dialect.param(self._param_index)

    def get_param(self, name: str, value: Any) -> str:
        """Get parameter placeholder for a variable.

        If the same variable with the same value is used multiple times,
        reuses the same parameter. Different values get new parameters,
        even if they have the same variable name (handles {% set %} reassignment).

        Args:
            name: Variable name
            value: Variable value

        Returns:
            Parameter placeholder string (e.g., '$1')
        """
        # Create a key based on name and value
        # Use id() for mutable objects, value itself for immutable primitives
        try:
            # Try to use the value directly (works for hashable types)
            key = (name, value)
            hash(key)  # Test if hashable
        except TypeError:
            # For unhashable types (lists, dicts), use object identity
            key = (name, id(value))

        # Reuse the same placeholder index only for indexed-placeholder dialects.
        if self._deduplicate and key in self._seen_params:
            return self.dialect.param(self._seen_params[key])

        # Add new parameter
        self._param_index += 1
        self._seen_params[key] = self._param_index
        self.params.append(value)
        return self.dialect.param(self._param_index)


class _NullValue:
    """Marker for NULL values in parameterized context.

    Renders as 'NULL' in SQL and is recognized by filter helpers
    as requiring special handling (returning 1=1 for nullable filters).
    The `_name` lets `identifier()` say which variable is unset.
    """

    def __init__(self, name: str) -> None:
        self._name = name

    def __str__(self) -> str:
        return "NULL"

    def __repr__(self) -> str:
        return "NULL"

    def __bool__(self) -> bool:
        # NULL values are falsy for conditionals
        return False

    def __eq__(self, other: Any) -> bool:
        return isinstance(other, _NullValue) or other is None

    def __ne__(self, other: Any) -> bool:
        return not self.__eq__(other)


class _TokenText(str):
    """The placeholder text a parameterized variable renders as.

    A string transform on this text corrupts the placeholder: nothing
    downstream matches it, so the parameter is silently never substituted.
    The overrides below raise at render, naming the variable — the treatment
    `| int` / `| float` get on `_ParameterizedValue` — for the transforms
    Jinja routes through these `str` methods (`| upper`, `| lower`,
    `| capitalize`, `| replace`, and explicit method calls). They are not the
    whole defense: filters that bypass `str` methods are caught by the
    token-presence check after rendering (dropped tokens) or the placeholder
    guard in `inline_params_for_dialect` (mangled tokens). `| trim` with no
    argument cannot change a token (no edge whitespace) and stays allowed.
    """

    __slots__ = ("_var_name",)
    _var_name: str

    def __new__(cls, token: str, var_name: str) -> _TokenText:
        self = super().__new__(cls, token)
        self._var_name = var_name
        return self

    def _refuse(self, transform: str, sql_equivalent: str | None) -> NoReturn:
        """Raise the render-time error for a token-corrupting transform.

        sql_equivalent is a SQL function spelling valid on the supported
        warehouses, or None when there is no single portable spelling — the
        message then stays generic rather than prescribing invalid SQL.
        """
        remedy = (
            f"e.g. {sql_equivalent}('{{{{ {self._var_name} }}}}')"
            if sql_equivalent
            else "with an equivalent SQL expression"
        )
        raise JinjaError(
            f"Variable '{self._var_name}': the '{transform}' string transform "
            f"cannot be applied to a parameterized variable — it would corrupt "
            f"the parameter placeholder and the value would never be bound. "
            f"Apply the transform in SQL instead, {remedy}."
        )

    def upper(self) -> str:
        self._refuse("upper", "upper")

    def lower(self) -> str:
        self._refuse("lower", "lower")

    def title(self) -> str:
        self._refuse("title", None)

    def capitalize(self) -> str:
        self._refuse("capitalize", None)

    def casefold(self) -> str:
        self._refuse("casefold", "lower")

    def swapcase(self) -> str:
        self._refuse("swapcase", None)

    def replace(self, old: str, new: str, count: SupportsIndex = -1, /) -> str:
        self._refuse("replace", None)

    def translate(self, table: Any, /) -> str:
        self._refuse("translate", None)


class _ParameterizedValue:
    """Wrapper for parameterized variable values.

    When rendered by Jinja, returns the parameter placeholder.
    """

    def __init__(
        self,
        name: str,
        value: Any,  # type-state: explicit_any — user-supplied parameter value
        collector: _ParameterCollector,
    ) -> None:
        self._name = name
        self._value = value
        self._collector = collector

    def __str__(self) -> str:
        rendered = self._collector.get_param(self._name, self._value)
        return _TokenText(rendered, self._name)

    def __repr__(self) -> str:
        return self.__str__()

    # Support common operations that might be used in templates
    def __eq__(self, other: Any) -> bool:
        return self._value == other

    def __ne__(self, other: Any) -> bool:
        return self._value != other

    def _refuse_ordering(
        self,
        *_: object,  # type-state: object_annotation — unused dunder operand
    ) -> NoReturn:
        raise JinjaError(
            f"Variable '{self._name}': ordering ('<', '>', '| sort', '| min', "
            f"'| max', '| unique') is not supported on a parameterized variable: "
            f"its value is bound by the warehouse. Compare or sort in SQL instead."
        )

    __lt__ = __le__ = __gt__ = __ge__ = __hash__ = _refuse_ordering

    def __bool__(self) -> bool:
        return bool(self._value)

    # Elements stay wrapped: a raw element would inline viewer input into SQL.
    def __iter__(self) -> Iterator[_ParameterizedValue]:
        self._refuse_text("iteration")
        return (
            _ParameterizedElement(f"{self._name}[{i}]", item, self._collector)
            for i, item in enumerate(self._value)
        )

    def __getitem__(
        self,
        key: Any,  # type-state: explicit_any — Jinja subscript: index, slice or key
    ) -> _ParameterizedValue:
        self._refuse_text("indexing")
        index = (
            ":".join("" if p is None else str(p) for p in (key.start, key.stop))
            if isinstance(key, slice)
            else key
        )
        return _ParameterizedElement(
            f"{self._name}[{index}]", self._value[key], self._collector
        )

    def __contains__(
        self,
        item: Any,  # type-state: explicit_any — Jinja `in` operand of any type
    ) -> bool:
        return item in self._value

    def __len__(self) -> int:
        return len(self._value)

    def _refuse_text(self, operation: str) -> None:
        if isinstance(self._value, str):
            raise JinjaError(
                f"Variable '{self._name}': {operation} of a text value is not "
                f"supported: its pieces would reach SQL unbound. Use the whole "
                f"value, and SQL string functions for parts of it."
            )

    def __int__(self) -> int:
        # Jinja's | int filter calls int(value) and catches TypeError, returning
        # 0 on failure — so without this override the filter silently emits 0.
        # Raising here bypasses that swallowing and surfaces the error.
        raise JinjaError(
            f"Variable '{self._name}': the '| int' filter cannot coerce a parameterized "
            f"variable — it would silently return 0. Use SQL arithmetic on the variable "
            f"directly instead: {{{{ {self._name} }}}} - 1 emits $N - 1 where $N is "
            f"the bound parameter (e.g. INTERVAL -({{{{ {self._name} }}}} - 1) MONTH)."
        )

    def __index__(self) -> int:
        raise JinjaError(
            f"Variable '{self._name}': integer index conversion is not supported "
            f"on parameterized variables. Use SQL arithmetic on the variable "
            f"directly instead: {{{{ {self._name} }}}} - 1 emits the bound parameter "
            f"minus 1."
        )

    def __float__(self) -> float:
        raise JinjaError(
            f"Variable '{self._name}': the '| float' filter cannot coerce a parameterized "
            f"variable — it would silently return 0.0. Use SQL arithmetic on the variable "
            f"directly instead: {{{{ {self._name} }}}} * 1.0 or cast in SQL."
        )


class _ParameterizedElement(_ParameterizedValue):
    """A part of a variable: binds like one, but `identifier()` takes only whole
    variables."""


def _refuse_json(
    obj: Any,  # type-state: explicit_any — json `default` hook receives any object
) -> NoReturn:
    """`| tojson` hook: a parameterized variable is a bound parameter, not data."""
    if isinstance(obj, _ParameterizedValue):
        raise JinjaError(
            f"Variable '{obj._name}': the 'tojson' filter cannot serialize a "
            f"parameterized variable: its value is bound by the warehouse, not "
            f"inlined. Select the value in SQL instead of printing it as JSON."
        )
    raise TypeError(f"Object of type {type(obj).__name__} is not JSON serializable")


def _compute_template_hash(template: str) -> str:
    """Compute hash of template for caching.

    Args:
        template: SQL template string

    Returns:
        SHA-256 hash of template (first 16 chars)
    """
    return hashlib.sha256(template.encode()).hexdigest()[:16]


def render_parameterized(
    template: str,
    variables: dict[str, Any] | None = None,
    dialect: SQLDialect | None = None,
    profile_type: str = "postgres",
    strict: bool = True,
    warehouse: SQLDialect | None = None,
    range_filters: list[DateRangeFilter] | None = None,
    *,
    identifier_options: Mapping[str, Sequence[str]],
) -> ParameterizedQuery:
    """Render Jinja template to parameterized SQL.

    Converts {{ variable }} expressions to database parameter placeholders.

    For simple variable substitution like:
        "SELECT * FROM orders WHERE region = '{{ region }}'"

    Produces:
        sql = "SELECT * FROM orders WHERE region = $1"
        params = ["North"]

    Complex Jinja expressions (conditionals, loops, filters) are still
    evaluated, but variable values within them become parameters.

    Args:
        template: SQL template with Jinja expressions
        variables: Variable values for substitution
        dialect: SQL dialect instance (overrides profile_type)
        profile_type: Database type string (e.g., 'postgres', 'duckdb')
        strict: If True (default), raises error on undefined variables.
                If False, undefined variables become empty strings (useful for
                chart editor where variables may not all be set).
        warehouse: The engine whose SQL the filter helpers spell (see
            `SQLDialect.date_expr`). Defaults to `dialect`; pass it when
            `dialect` is a placeholder style no engine parses.
        range_filters: Collects each `filter_date_range()` call that emitted a
            range, as column and calendar bounds. A bound ISO parsing rejects is
            not collected.
        identifier_options: Variable name to the names `identifier()` may write
            for it. A variable absent from the map is one this caller ran no
            options query for.

    Returns:
        ParameterizedQuery with SQL, params, and template_hash

    Raises:
        JinjaError: If template syntax is invalid or required variable is missing
            (only in strict mode)
        CompilationError: `identifier()` was not given a board variable.
        ExecutionError: `identifier()` was given a value it cannot write.

    Example:
        >>> result = render_parameterized(
        ...     "SELECT * FROM users WHERE status = '{{ status }}'",
        ...     variables={"status": "active"},
        ...     profile_type="postgres"
        ... )
        >>> result.sql
        'SELECT * FROM users WHERE status = $1'
        >>> result.params
        ['active']
    """
    if not template:
        return ParameterizedQuery(sql="", params=[], template_hash="")

    # Quick check for Jinja syntax - if no Jinja, return as-is
    if "{{" not in template and "{%" not in template:
        return ParameterizedQuery(
            sql=template,
            params=[],
            template_hash=_compute_template_hash(template),
        )

    variables = variables or {}

    # Get dialect
    if dialect is None:
        dialect = get_dialect(profile_type)

    # Create parameter collector
    collector = _ParameterCollector(
        variables=variables,
        dialect=dialect,
        exclude_vars={"queries", "filter", "filter_date_range"},
    )

    # Build context with parameterized wrapper for each variable
    if warehouse is None:
        warehouse = dialect
    # Bound before the variables: a variable named `identifier` wins, as it
    # does for analysis, which drops the name only when it is called.
    context: dict[str, Any] = {}  # type-state: explicit_any — values and helpers
    context["identifier"] = make_identifier_helper(identifier_options, warehouse)

    for name, value in variables.items():
        if name in collector.exclude_vars:
            # Keep special context items as-is
            context[name] = value
        elif value is None:
            # None values should render as NULL and be tracked as None
            # We use a special marker that the filter helpers recognize
            context[name] = _NullValue(name)
        else:
            # Wrap value for parameterization
            context[name] = _ParameterizedValue(name, value, collector)

    context["filter"] = make_filter_helper(collector.add_param, warehouse)
    context["filter_date_range"] = make_filter_date_range_helper(
        collector.add_param, warehouse, range_filters
    )

    # Handle queries namespace if present
    if "queries" in variables:
        context["queries"] = variables["queries"]

    undefined_cls = StrictUndefined if strict else _LenientUndefined
    env = BoardTemplateEnvironment(undefined=undefined_cls)
    env.policies["json.dumps_kwargs"] = {"sort_keys": True, "default": _refuse_json}
    try:
        jinja_template = env.from_string(template)
        rendered_sql = render_with_budget(jinja_template, context)

        # Clean up any surrounding quotes around parameter placeholders
        # e.g., "'$1'" -> "$1" for proper parameterization
        rendered_sql = _clean_parameter_quotes(
            rendered_sql, dialect, len(collector.params)
        )

        _check_placeholders_present(rendered_sql, collector, dialect)

        return ParameterizedQuery(
            sql=rendered_sql,
            params=collector.params,
            template_hash=_compute_template_hash(template),
        )

    except TemplateOutputBudgetExceeded as e:
        raise TemplateOutputTooLargeError(
            emitted_bytes=e.emitted_bytes, ceiling=e.ceiling
        ) from e
    except UndefinedError as e:
        advice = undefined_variable_advice(env, template, context)
        raise JinjaError(
            f"Undefined variable: {e}{template_error_location(template, e)}.{advice}",
            template,
        ) from e
    except TemplateSyntaxError as e:
        raise JinjaError(
            f"Template syntax error: {e}{template_error_location(template, e)}",
            template,
        ) from e
    except TemplateError as e:
        # Catches the sandbox's SecurityError, a TemplateRuntimeError sibling of
        # UndefinedError rather than a subclass. Uncoded it reaches the executor
        # and stamps ERR-INTERNAL, which this repo treats as a bug rather than
        # an author-facing error.
        raise JinjaError(f"{e}{template_error_location(template, e)}", template) from e
    except ValueError as e:
        # Re-raise validation errors (operator, column name) with context
        raise JinjaError(f"Validation error: {e}", template) from e
    except (KeyError, TypeError) as e:
        raise JinjaError(str(e), template) from e


def _check_placeholders_present(
    sql: str, collector: _ParameterCollector, dialect: SQLDialect
) -> None:
    """Every collected parameter's placeholder must survive rendering verbatim.

    A Jinja filter can rewrite or remove a placeholder after the value was
    collected (`| urlencode` and `| tojson` escape the token's NUL bytes;
    `| trim` with a chars argument strips them) — the value would then never
    be bound. Catching it here names the variable; the guards further down
    can only see a mangled token, not a vanished one.

    On dialects whose placeholder is the same for every index (`?`, `%s`) a
    later occurrence stands in for a missing earlier one — those styles are
    driver-bound, and the driver's own arity check owns that mismatch.
    """
    index_names = {idx: key[0] for key, idx in collector._seen_params.items()}
    for idx in range(1, len(collector.params) + 1):
        placeholder = dialect.param(idx)
        if placeholder not in sql:
            # Positional styles overwrite repeated keys in _seen_params, so an
            # early index may have no recorded name — degrade to a bare label.
            name = index_names.get(idx)
            label = f"Variable '{name}'" if name else "A variable"
            raise JinjaError(
                f"{label}: its parameter placeholder is missing from "
                f"the rendered SQL — a Jinja filter transformed or removed it, "
                f"so the value would never be bound. Apply the transform in "
                f"SQL instead."
            )


def _clean_parameter_quotes(sql: str, dialect: SQLDialect, param_count: int) -> str:
    """Remove quotes around parameter placeholders.

    SQL like "WHERE name = '$1'" should become "WHERE name = $1"
    because the database driver handles string quoting for parameters.

    The placeholder shapes come from ``dialect.param`` rather than a chain of
    dialect names, so a dialect cannot be silently omitted: leaving the author's
    quotes on inlines a *quoted* literal inside them, and an empty value then
    yields ``''''`` — which BigQuery's tokenizer reads as a triple-quoted string
    opener and scans to EOF on.

    Uses regex patterns to avoid incorrectly matching placeholders that appear
    inside SQL string literals or comments.

    Args:
        sql: Rendered SQL string
        dialect: SQL dialect
        param_count: Number of parameters

    Returns:
        SQL with quotes removed from around parameter placeholders
    """
    if param_count == 0:
        return sql

    result = sql
    # Deduped: ?-style and %s-style dialects return one placeholder for every index.
    for placeholder in dict.fromkeys(dialect.params(param_count)):
        pattern = re.escape(placeholder)
        result = re.sub(rf"'({pattern})'", r"\1", result)
        result = re.sub(rf'"({pattern})"', r"\1", result)

    return result


def _kind_of(
    value: Any,  # type-state: explicit_any — a rejected user-supplied value
) -> str:
    if isinstance(value, bool):
        return "a bool"
    if isinstance(value, int | float):
        return "a number"
    if isinstance(value, date | datetime):
        return "a date"
    return f"a {type(value).__name__}"


def _not_text_problem(
    value: Any,  # type-state: explicit_any — a rejected user-supplied value
) -> str:
    if value is None:
        return "got no value: the variable is unset"
    if isinstance(value, list | tuple):
        return "got a list; it writes one name"
    return f"got {_kind_of(value)} {value!r}; it writes a name, which is text"


def make_identifier_helper(
    options: Mapping[str, Sequence[str]], warehouse: SQLDialect
) -> Callable[..., str]:
    """Create the identifier() helper: write a variable's value as a quoted name.

    `{{ identifier(table_choice) }}` is the only way a value becomes SQL text, so
    it writes one only when the value is one of the names the caller vouches for
    (`options`, from the variable's own options). Everything else raises.

    Args:
        options: Variable name to its allowed names; absent means the caller ran
            no options query for it.
        warehouse: The engine the SQL is authored for, which spells the quoting.

    Returns:
        The helper Jinja calls.
    """

    def identifier(*args: Any) -> str:  # type-state: explicit_any — template argument
        """Write a variable's value as a quoted SQL name, only if it is one of its options.

        Args:
            variable: The board variable, passed by name. It must be a select or radio
                over text options (a static list, or an `options.query` with no
                `data_type`), so only a name its own options list reaches SQL.
        """
        if len(args) != 1:
            count = "no argument" if not args else f"{len(args)} arguments"
            raise CompilationError.from_code(
                ERR_IDENTIFIER_NOT_A_VARIABLE, where="", argument=count
            )
        (arg,) = args
        if isinstance(arg, _ParameterizedElement):
            raise CompilationError.from_code(
                ERR_IDENTIFIER_NOT_A_VARIABLE,
                where="",
                argument=f"the element {arg._name}",
            )
        if not isinstance(arg, _ParameterizedValue | _NullValue):
            raise CompilationError.from_code(
                ERR_IDENTIFIER_NOT_A_VARIABLE,
                where="",
                argument=f"a literal {arg!r}",
            )
        name = arg._name
        value = None if isinstance(arg, _NullValue) else arg._value
        if not isinstance(value, str):
            raise ExecutionError.from_code(
                ERR_IDENTIFIER_VALUE_INVALID,
                variable=name,
                problem=_not_text_problem(value),
            )
        if name not in options:
            raise ExecutionError.from_code(
                ERR_IDENTIFIER_OPTIONS_UNAVAILABLE, variable=name
            )
        allowed = options[name]
        if value not in allowed:
            raise ExecutionError.from_code(
                ERR_VARIABLE_VALUE_NOT_IN_OPTIONS,
                variable=name,
                value=value,
                options=backticked_list(list(allowed)) if allowed else "none",
            )
        try:
            return sql_identifier(value, require_sqlglot_dialect(warehouse.name))
        except ValueError:
            raise ExecutionError.from_code(
                ERR_IDENTIFIER_VALUE_INVALID,
                variable=name,
                problem=(
                    f"got {value!r}, which is not a valid SQL identifier: quote "
                    "characters, backslashes, brackets, braces and control "
                    "characters are not allowed"
                ),
            ) from None

    return identifier


def make_filter_helper(emit: Emitter, dialect: SQLDialect) -> Callable[..., str]:
    """Create the filter() helper Jinja calls, over a value-emission strategy.

    Returns a function that generates filter clauses:
        {{ filter('column', value) }} -> "column = <emitted>"
        {{ filter('column', value, '!=') }} -> "column != <emitted>"
        {{ filter('column', [a, b]) }} -> "column IN (<emitted>, <emitted>)"
        {{ filter('column', a_date, '>=') }}
            -> "<dialect.date_expr('column')> >= <emitted>"

    A calendar date compares the column as a date, whatever the column's own
    type: a TIMESTAMP column compared bare against a DATE value is a type
    error on BigQuery and a silent midnight comparison everywhere else (`=`
    never matches a row with a time of day). A datetime value carries a time
    of day and leaves the column alone.

    Security:
        - Column names are validated against SQL injection
        - Operators are validated against VALID_OPERATORS allowlist
        - Values only ever reach SQL through `emit`, never interpolated here

    Args:
        emit: The value-emission strategy, and the only route a value takes
            into the statement. Both callers pass a `_ParameterCollector`'s
            `add_param`; the collector's dialect decides the placeholder style,
            and what resolves it — a driver binding the parameter, or the
            inline pass flattening it to an escaped literal for dbt's
            adapter.execute(), which takes no bindings.
        dialect: The warehouse the SQL runs on — its `date_expr()` spells
            "compare this column as a date".

    Returns:
        Filter helper function
    """

    def filter_helper(
        column: str,
        value: Any,
        operator: str = "=",
        *,
        unset: str = "allow",
    ) -> str:
        """Filter clause `{{ filter('col', var) }}`; when the variable is All or unset it is no constraint, so never wrap it in `{% if %}`. A date value compares the column by its calendar date, so pass a timestamp column bare (no DATE() or wrapping subquery).

        Args:
            column: Column name (must be valid SQL identifier, not user input)
            value: Filter value (will be parameterized)
            operator: SQL operator (validated against allowlist)
            unset: Fallback when value is null/empty/_NullValue. 'allow' (default)
                returns '1=1' (no constraint, show all rows). 'deny' returns
                '1=0' (zero rows).

        Returns:
            SQL clause with parameter placeholder, '1=1' (allow all) on missing
            value, or '1=0' (deny all) on missing value when unset='deny'.

        Raises:
            ValueError: If column name, operator, or `unset` is invalid.
        """
        if unset not in ("allow", "deny"):
            raise ValueError(f"unset= must be 'allow' or 'deny', got {unset!r}")

        # Validate column name to prevent SQL injection
        _validate_identifier(column, "column")

        # Handle None/empty/NullValue - return fallback per `unset` kwarg
        if value is None or value == "" or isinstance(value, _NullValue):
            return "1=0" if unset == "deny" else "1=1"

        # Unwrap if it's already a ParameterizedValue
        actual_value = value._value if isinstance(value, _ParameterizedValue) else value

        _validate_operator(operator)

        if isinstance(actual_value, list):
            # Refused before the emptiness check so a malformed board fails
            # whether or not the viewer selected anything.
            op = operator.upper().strip()
            if op in ("=", "IN"):
                membership = "IN"
            elif op in ("!=", "<>", "NOT IN"):
                membership = "NOT IN"
            else:
                raise ValueError(
                    f"filter(): operator {operator!r} cannot apply to a list "
                    f"value; use 'IN' (default) or 'NOT IN'"
                )
            items = [
                item._value if isinstance(item, _ParameterizedValue) else item
                for item in actual_value
            ]
            if not items:
                return "1=0" if unset == "deny" else "1=1"
            if any(item is None or isinstance(item, _NullValue) for item in items):
                raise ValueError(
                    f"filter(): a list value cannot contain NULL ({items!r}); "
                    f"IN never matches NULL and NOT IN matches nothing"
                )
            dated = [_is_calendar_date(item) for item in items]
            if all(dated):
                column = dialect.date_expr(column)
            elif any(dated):
                raise ValueError(
                    f"filter(): a list mixes dates with other values "
                    f"({items!r}); the column can only be compared one way"
                )
            emitted = ", ".join(emit(item) for item in items)
            return f"{column} {membership} ({emitted})"

        if _is_calendar_date(actual_value):
            column = dialect.date_expr(column)
        return f"{column} {operator} {emit(actual_value)}"

    return filter_helper


def _is_calendar_date(
    value: object,  # type-state: object_annotation — a runtime variable value, any scalar the author bound
) -> bool:
    """A date without a time of day — `datetime` is a `date` subclass."""
    return isinstance(value, date) and not isinstance(value, datetime)


def make_filter_date_range_helper(
    emit: Emitter,
    dialect: SQLDialect,
    range_filters: list[DateRangeFilter] | None = None,
) -> Callable[..., str]:
    """Create the filter_date_range() helper, over the same emission strategy.

    Returns a function that generates BETWEEN clauses:
        {{ filter_date_range('date', date_range) }}
        -> "<dialect.date_expr('date')> BETWEEN <emitted> AND <emitted>"

    Security:
        - Column names are validated against SQL injection
        - Date values only ever reach SQL through `emit`

    Args:
        emit: Value-emission strategy — see `make_filter_helper`.
        dialect: Target SQL dialect — its `date_expr()` spells the
            "compare this column as a date" comparison, which differs on
            SQLite (no native DATE type).
        range_filters: See `render_parameterized`.

    Returns:
        Date range filter helper function
    """

    def filter_date_range_helper(
        column: str,
        date_range: Any,
        is_naive_utc: bool = False,
        **retired: object,  # type-state: object_annotation — only checked by name
    ) -> str:
        """Date range filter `{{ filter_date_range('col', range_var) }}`. The column may be a date or a timestamp and compares by its calendar date, so pass it bare (no DATE(), CAST or wrapping subquery). The range may be a preset name literal such as 'last_30_days'. Pass `is_naive_utc=true` only for a naive timestamp column that stores UTC, to compare by its date in the board's `regional.time_zone`.

        Args:
            column: Date or timestamp column name (must be valid SQL identifier)
            date_range: `[start, end]` dates, or a preset name
            is_naive_utc: The column is a naive timestamp storing UTC: compare
                its calendar date in the board clock's time zone. Columns with
                a zone and DATE columns must not pass it.

        Returns:
            SQL BETWEEN clause, or a one-sided >= / <= clause when one end is
            empty, with parameter placeholders; 1=1 when both ends are empty

        Raises:
            ValueError: If column name is invalid
            CompilationError: If the retired `timestamp=` is passed
        """
        if "timestamp" in retired:
            raise CompilationError.from_code(ERR_FILTER_DATE_RANGE_TIMESTAMP)
        if retired:
            raise TypeError(
                f"filter_date_range() got unexpected arguments {sorted(retired)}"
            )
        # Validate column name to prevent SQL injection
        _validate_identifier(column, "column")

        if not date_range or isinstance(date_range, _NullValue):
            return "1=1"

        def date_of_column() -> str:
            if not is_naive_utc:
                return dialect.date_expr(column)
            zone = current_board_clock().time_zone
            if zone == "UTC":
                return dialect.date_expr(column)
            return dialect.zoned_date_expr(column, zone)

        # Unwrap if it's a ParameterizedValue
        actual_value = (
            date_range._value
            if isinstance(date_range, _ParameterizedValue)
            else date_range
        )

        # A string is a JSON `[start, end]` or a preset name, dated on the board clock.
        if isinstance(actual_value, str):
            if actual_value.lstrip().startswith("["):
                try:
                    actual_value = json.loads(actual_value)
                except json.JSONDecodeError as e:
                    raise ValueError(
                        f"Invalid date_range JSON: {actual_value!r}"
                    ) from e
            else:
                preset = parse_daterange_preset(actual_value.strip())
                actual_value = preset.window(current_board_clock())

        if not isinstance(actual_value, (list, tuple)):
            raise ValueError(
                f"date_range must be a list/tuple [start, end], got {type(actual_value).__name__}"
            )

        if len(actual_value) != 2:
            raise ValueError(
                f"date_range must have exactly 2 elements [start, end], got {len(actual_value)}"
            )

        start, end = actual_value
        if not start and not end:
            return "1=1"  # Empty dates = no filter (intentional)

        if is_naive_utc and any(isinstance(bound, datetime) for bound in (start, end)):
            raise ValueError(
                f"filter_date_range(is_naive_utc=true) dates the column in the board "
                f"time zone, but the bounds carry a time of day ({start!r}, "
                f"{end!r}) and compare the column as is; drop is_naive_utc=true or "
                f"pass dates"
            )

        # A date range is inclusive of the whole end day, so the column is
        # compared as a date; bounds carrying a time of day are compared raw.
        if not start or not end:
            bound, op = (start, ">=") if start else (end, "<=")
            col = column if isinstance(bound, datetime) else date_of_column()
            return f"{col} {op} {emit(bound)}"
        timed = (isinstance(start, datetime), isinstance(end, datetime))
        if any(timed) and not all(timed):
            raise ValueError(
                f"date_range mixes a date with a datetime ({start!r}, {end!r}); "
                f"the column can only be compared one way"
            )
        compared = column if all(timed) else date_of_column()
        sql = f"{compared} BETWEEN {emit(start)} AND {emit(end)}"
        if (
            range_filters is not None
            and not any(timed)  # its excluded hours would read as empty days
            and (start_date := _as_date(start))
            and (end_date := _as_date(end))
        ):
            range_filters.append(DateRangeFilter(column, start_date, end_date))
        return sql

    return filter_date_range_helper


def render_parameterized_with_queries(
    template: str,
    variables: dict[str, Any] | None = None,
    queries: dict[str, Any] | None = None,
    dialect: SQLDialect | None = None,
    profile_type: str = "postgres",
    strict: bool = True,
    warehouse: SQLDialect | None = None,
    range_filters: list[DateRangeFilter] | None = None,
    *,
    identifier_options: Mapping[str, Sequence[str]],
) -> ParameterizedQuery:
    """Render parameterized SQL with query reference support.

    Like render_parameterized but also handles {{ queries.* }} references. Every execution path composes through it, so
    composition cannot be silently omitted.

    Args:
        template: SQL template with Jinja expressions
        variables: Variable values for substitution
        queries: Query registry for {{ queries.* }} resolution
        dialect: SQL dialect instance
        profile_type: Database type string
        strict: If True (default), raises on undefined variables.
        warehouse: The engine whose SQL the filter helpers spell; see
            `render_parameterized`.
        range_filters: See `render_parameterized`.
        identifier_options: See `render_parameterized`.

    Returns:
        ParameterizedQuery with SQL, params, and template_hash
    """
    variables_with_queries: dict[str, Any] | None
    if queries:
        # Include queries in variables for resolution
        variables_with_queries = dict(variables or {})
        variables_with_queries["queries"] = _QueryNamespace(queries)
    else:
        variables_with_queries = variables

    return render_parameterized(
        template=template,
        variables=variables_with_queries,
        dialect=dialect,
        profile_type=profile_type,
        strict=strict,
        warehouse=warehouse,
        range_filters=range_filters,
        identifier_options=identifier_options,
    )
