"""Row-cap constants and cell predicates the text-shaped render formats share."""

from __future__ import annotations

import sys
from collections.abc import Iterator
from typing import Any

Json = dict[str, Any]  # type-state: explicit_any — a parsed JSON document, read by key

#: "No cap" for ``max_rows_per_query`` — every row is embedded. A named
#: unbounded default keeps the cap a required, always-comparable int instead
#: of an Optional threaded through every layer.
NO_ROW_CAP = sys.maxsize

#: Columns listed by name before collapsing to a "+N more" tail: the text
#: render's audience is agent context, so a wide table must not emit a
#: 1000-byte line.
MAX_TABLE_COLUMNS_SHOWN = 20


def query_rows(item: Json) -> Iterator[tuple[str, list[Json], dict[str, int]]]:
    """Each query a chart item of the board document reads, as (name, rows,
    ``rows_truncated``): the chart's own, then each one a layer reads in its place."""
    if "query" in item["chart"]:
        truncated = item.get(
            "rows_truncated", {}
        )  # type-state: silent_fallback — absent when untruncated
        yield item["chart"]["query"], item["data"], truncated
    layers = item.get(
        "layer_data", {}
    )  # type-state: silent_fallback — absent when no layer has its own query
    for name, query in layers.items():
        truncated = query.get(
            "rows_truncated", {}
        )  # type-state: silent_fallback — absent when untruncated
        yield name, query["rows"], truncated


def kept_rows_phrase(truncated: dict[str, int]) -> str:
    """Phrase a ``rows_truncated`` record: which rows survived, out of how many."""
    if truncated["tail"]:
        return (
            f"first {truncated['head']} and last {truncated['tail']} "
            f"of {truncated['total']} rows"
        )
    return f"first {truncated['head']} of {truncated['total']} rows"
