"""Row-cap constants and cell predicates the text-shaped render formats share."""

from __future__ import annotations

import sys

#: "No cap" for ``max_rows_per_query`` — every row is embedded. A named
#: unbounded default keeps the cap a required, always-comparable int instead
#: of an Optional threaded through every layer.
NO_ROW_CAP = sys.maxsize

#: Columns listed by name before collapsing to a "+N more" tail: the text
#: render's audience is agent context, so a wide table must not emit a
#: 1000-byte line.
MAX_TABLE_COLUMNS_SHOWN = 20


def kept_rows_phrase(truncated: dict[str, int]) -> str:
    """Phrase a ``rows_truncated`` record: which rows survived, out of how many."""
    if truncated["tail"]:
        return (
            f"first {truncated['head']} and last {truncated['tail']} "
            f"of {truncated['total']} rows"
        )
    return f"first {truncated['head']} of {truncated['total']} rows"
