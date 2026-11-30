"""The one place a name a board's callers give a query becomes a plan key.

Stage: EXECUTE (collect)
Purpose: A chart or variable that reads a query written inline has no authored
    name: callers know it by the name the engine's board document stores it under
    (``_inline_query_<chart>``, ``_var_options_*``, ``<file>#<name>``), the plan keys
    it by position. The document names every query with its key, so a name read
    here goes through that map; no name is synthesized. A named query is a key of
    the plan under its own name.
"""

from __future__ import annotations

from collections.abc import Mapping

from dbt_charts import _engine
from dbt_charts.core.compile.compiler import cross_board_query_key
from dbt_charts.core.compile.document import parse_document
from dbt_charts.core.execute.query_plan import QueryPlan


def document_keys(compiled: _engine.CompiledBoard) -> dict[str, str]:
    """The plan key of each query of *compiled* by the name its document stores it under."""
    return {
        query["name"]: query["key"]
        for query in parse_document(compiled.document_json())["queries"]
    }


def plan_key(plan: QueryPlan, keys: Mapping[str, str], name: str) -> str | None:
    """The key of the plan's query that *name* names, or None when the plan holds no query
    by that name. *keys* is ``document_keys`` of the compile the plan was made from."""
    if name in plan["queries"]:
        return name
    key = keys.get(name)
    if key in plan["queries"]:
        return key
    # A query an imported chart's display text reads: the board's own name for it is the key
    # its file and name make, and the plan keys it `file#name`.
    for key in plan["queries"]:
        file, separator, local = key.rpartition("#")
        if separator and cross_board_query_key(file, local) == name:
            return key
    return None
