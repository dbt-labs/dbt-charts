"""The board document wire contract `CompiledBoard.document_json` returns: versioned JSON, read here.

What `describe`, `get_board` and the playground's compile read of a compiled board: its title,
notes and tags, its queries under their stored names, its charts as authored, its variables and
the layout tree. It holds no resolved style. Not a class the engine builds: a reader refuses any
version but its own.
"""

from __future__ import annotations

import json
from typing import Any, Literal

# pydantic reads these on Python 3.11, which accepts only typing_extensions' TypedDict.
from typing_extensions import TypedDict

DOCUMENT_VERSION = 1

# The columns a chart's channels name, as authored: a name, a list or a mapping.
Channels = dict[str, Any]  # type-state: explicit_any — channel values as authored


class DocumentQuery(TypedDict):
    #: The key the plan holds it under.
    key: str
    #: The name `dct exposures` and `dct impact` store the query under.
    name: str
    type: Literal["sql", "values", "schema"]
    source: str | None
    sql: str | None
    #: What search reads: what the query answers. Never run.
    notes: str | None
    #: `board`: the board's own `queries:` or a variable's options; `chart`: written in a chart
    #: in place; `file`: another file's query, named `<file>#<name>`; `nested`: a nested board's own.
    origin: Literal["board", "chart", "file", "nested"]


class DocumentTemplate(TypedDict):
    #: `None` for an inline `svg:`.
    name: str | None
    description: str | None


class DocumentChart(TypedDict):
    id: str
    type: str
    title: str | None
    #: The stored name of the chart's own query.
    query: str | None
    #: The columns its channels name, as authored.
    encoding: Channels
    #: `type: custom` only.
    template: DocumentTemplate | None


class DocumentVariable(TypedDict):
    name: str
    input: str
    default: Any  # type-state: explicit_any — the default as authored
    #: The static option values; empty when it declares none.
    options: list[Any]  # type-state: explicit_any — option values as authored


class DocumentChartItem(TypedDict):
    kind: Literal["chart"]
    #: The chart's public id.
    id: str


class DocumentBoardItem(TypedDict):
    """A nested board or a tab pane, with the layout of its own (empty for a board with none)."""

    kind: Literal["board"]
    id: str
    layout: DocumentLayout


DocumentItem = DocumentChartItem | DocumentBoardItem


class DocumentLayout(TypedDict):
    primitive: Literal["rows", "cols", "grid", "tabs"]
    items: list[DocumentItem]


class Document(TypedDict):
    version: int
    title: str | None
    notes: str | None
    tags: list[str]
    #: The source a query naming none runs on: the board's own `source:`, else the project's
    #: implicit one.
    default_source: str | None
    queries: list[DocumentQuery]
    charts: list[DocumentChart]
    variables: list[DocumentVariable]
    layout: DocumentLayout


def parse_document(text: str) -> Document:
    """The document `document_json` wrote, or an error naming a version this reader does not know."""
    document: Document = json.loads(text)
    if document["version"] != DOCUMENT_VERSION:
        raise ValueError(
            f"board document version {document['version']} is not the version "
            f"{DOCUMENT_VERSION} this reader knows"
        )
    return document
