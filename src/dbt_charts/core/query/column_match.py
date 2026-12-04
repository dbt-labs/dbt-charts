"""How a board's column reference picks a query result column.

A warehouse spells a result column its own way: an unquoted Snowflake alias
comes back upper-cased, a BigQuery alias as written. A board spells it however
its author did. The column spelled exactly as written wins; else the one column
equal to it ignoring case; several such columns raise, never a guess.
"""

from __future__ import annotations

from collections.abc import Collection, Mapping

from dbt_charts.core.diagnostics.codes_compile import ERR_COLUMN_REF_AMBIGUOUS
from dbt_charts.core.errors import CompilationError


def match_column(ref: str, columns: Collection[str], where: str) -> str | None:
    """The result column ``ref`` names; None when it names none.

    ``where`` says which reference this is, for the ambiguity error.
    """
    if ref in columns:
        return ref
    folded = ref.casefold()
    matches = [column for column in columns if column.casefold() == folded]
    if len(matches) > 1:
        raise CompilationError.from_code(
            ERR_COLUMN_REF_AMBIGUOUS,
            where=where,
            ref=ref,
            matches=", ".join(repr(m) for m in matches),
        )
    return matches[0] if matches else None


def missing_format_columns(
    query_name: str, declared: Mapping[str, str] | None, returned: Collection[str]
) -> list[str]:
    """The ``formats:`` keys naming no column of the query's result, in authored
    order. A key names a column ignoring letter case (``match_column``)."""
    if not declared:
        return []
    where = f"query {query_name!r} formats"
    return [c for c in declared if match_column(c, returned, where) is None]
