"""The host-facts wire contract `CompiledBoard.host_facts_json` returns: versioned JSON, read here.

What `dct validate`'s host checks and the render shell read off a compiled board. Not a class the
engine builds: a reader refuses any version but its own.
"""

from __future__ import annotations

import json
from collections.abc import Mapping
from typing import Any, Literal, TypedDict

HOST_FACTS_VERSION = 2


class _QueryFacts(TypedDict):
    label: str
    #: The name `dct exposures` and `dct impact` store the query under.
    name: str
    authored: bool
    source: str | None


class SqlHostQuery(_QueryFacts):
    """A SQL query: `sql`, `setup_sql` and `dialect` as authored, `ref()`/`source()` calls intact."""

    type: Literal["sql"]
    sql: str
    setup_sql: str | None
    dialect: str | None
    #: The query's own `formats:` (column to format), empty when it authors none.
    formats: dict[str, str]


class DataHostQuery(_QueryFacts):
    """A `values` query: it carries no SQL text."""

    type: Literal["values"]


class SchemaHostQuery(_QueryFacts):
    """A `schema` query: the relation it inspects, as authored (both null for a listing)."""

    type: Literal["schema"]
    schema: str | None
    table: str | None


# One query of the board, placed by a chart or not. A query the author wrote is keyed by name (or
# `<file>#<name>`) and `authored`; one the compile hoisted from inline SQL is keyed by its
# position (`@charts.<pos>.query`).
HostQuery = SqlHostQuery | DataHostQuery | SchemaHostQuery


class UnboundChart(TypedDict):
    """A chart that names no channel its family binds by position."""

    chart: str
    type: str
    query: str | None
    # The columns it names for a side use (a sort, a support table, mark labels), by field.
    side_columns: dict[str, list[str]]


class HostRegional(TypedDict):
    """The root board's resolved `regional:`."""

    #: The engine's `NumberLocale` as JSON text: a d3 `formatLocale` definition and the words
    #: its magnitudes print.
    format_locale: str
    #: The d3 `timeFormatLocale` definition of the time locale, as JSON text.
    time_locale: str
    language: str
    #: The first weekday of the time locale, 0 = Sunday.
    week_start: int
    zone: str


class HostVariable(TypedDict):
    """One variable of the board tree, as declared (the compiled `input`, never `auto`)."""

    name: str
    input: str
    #: The authored `label:`.
    label: str | None
    #: What the variable bar shows: the label, else the name humanized under the board's
    #: `style.variables.label.font.case`.
    display_label: str
    notes: str | None
    required: bool
    placeholder: str | None
    #: The stored name of the query the options come from, as `queries[...]["name"]` spells it;
    #: null for static or no options.
    options_query: str | None
    options_column: str | None
    static_options: list[Any]  # type-state: explicit_any — option values as authored
    presets: list[str] | None
    default: Any  # type-state: explicit_any — the default as authored


class HostChart(TypedDict):
    """One chart the layout places, as authored."""

    type: str
    #: The stored name of the chart's own query.
    query: str | None
    #: The authored `link:` (a `{url}` block reads as its URL); null when none is authored.
    link: str | bool | None
    #: The project-relative directory of the file the chart was written in; null for a board
    #: with no project location.
    base_dir: str | None
    #: Where the chart stands for diagnostics (`charts.<id>`).
    source_path: str
    #: Whether a layer has a query of its own or an `x` other than the chart's.
    foreign_layers: bool
    #: The column counts the chart's family binds by position (`"2"`, `"3"`), each with its
    #: channels in column order; empty for another family.
    positional_channels: dict[str, list[str]]


class HostBoard(TypedDict):
    """One board of the layout tree."""

    id: str
    #: The project-relative directory of the file the board was written in; null for a board
    #: with no project location.
    base_dir: str | None
    title: str
    text: str
    #: The variable holding the board's collapsed state, where the item placing it carries `details:`.
    details_variable: str | None
    #: Whether the item placing the board, or one above it, is authored `visible: false`.
    hidden: bool


class HostFacts(TypedDict):
    version: int
    queries: dict[str, HostQuery]
    # Per chart public id: (query, channel label, column), as `chart_column_refs` lists them.
    column_refs: dict[str, list[tuple[str, str, str]]]
    unbound_charts: list[UnboundChart]
    # (field path, link, exempt from anchoring), as `iter_board_links` yields them.
    links: list[tuple[str, str, bool]]
    warnings_ignore: dict[str, list[str]]
    #: `links.auto`: table charts link each row to its table's detail page.
    links_auto: bool
    #: Every format name the board resolves, sorted.
    format_names: list[str]
    regional: HostRegional
    #: Every variable of the board tree: a board's declared ones in order, then the tab and
    #: details variables its layout generates, boards breadth first from the root.
    variables: list[HostVariable]
    #: Per chart public id, each chart the layout places, in layout order.
    charts: dict[str, HostChart]
    #: Every board the layout nests, breadth first, the root first.
    boards: list[HostBoard]
    #: The geo source each map chart names, by public id: its registry key, else its URL.
    geo_sources: dict[str, str]


def parse_host_facts(text: str) -> HostFacts:
    """The facts `host_facts_json` wrote, or an error naming a version this reader does not know."""
    facts: HostFacts = json.loads(text)
    if facts["version"] != HOST_FACTS_VERSION:
        raise ValueError(
            f"host facts version {facts['version']} is not the version "
            f"{HOST_FACTS_VERSION} this reader knows"
        )
    return facts


def sql_texts(queries: Mapping[str, HostQuery]) -> dict[str, SqlHostQuery]:
    return {name: query for name, query in queries.items() if query["type"] == "sql"}
