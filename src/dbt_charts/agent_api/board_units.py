"""A board's queries and charts read from its text, and the cards a search returns.

Nothing here compiles. A unit is one entry of ``queries:`` or ``charts:``, found by
its line span in the YAML source map; every other line belongs to the board header.
A card is a unit's SQL as written, with the queries it builds on.

Only what the board's own file holds is read. A query it takes from another file
(``extends:``, a ``{ref: ...}``, a ``file#name`` or ``file.queries.name`` chart
query) is not here, so it has no SQL, no card and no place in ``builds_on``.
"""

from __future__ import annotations

import bisect
import re
from collections.abc import Iterator
from typing import Literal, NamedTuple

from pydantic import BaseModel, ConfigDict, Field

from dbt_charts.core.parse.board_text import RawYaml
from dbt_charts.core.parse.source_map import build_source_index
from dbt_charts.core.query.refs import QUERY_EMBED_RE

# SQL characters a card carries: its own first, then the queries it builds on.
MAX_CARD_SQL_CHARS = 1500
# Matching lines shown for a card, and for a hit that has none.
MAX_LINES = 2

# The name a chart's own SQL (an inline mapping, or SQL text as its `query:`) answers to.
INLINE_QUERY_PREFIX = "_inline_query_"

# What tells SQL text from a query name in a chart's `query:`.
_SQL_TEXT = re.compile(r"\s*(SELECT|WITH|PRAGMA|INSERT|UPDATE|DELETE|CREATE)\b", re.I)


class LineHit(BaseModel):
    """A line of a board that mentions a query word."""

    model_config = ConfigDict(frozen=True)

    line: int = Field(description="1-based line number.")
    text: str = Field(description="The matching line.")


class BuildsOn(BaseModel):
    """A query a card's SQL references through ``{{ queries.<name> }}``."""

    model_config = ConfigDict(frozen=True)

    name: str
    sql: str | None = Field(
        description="As written, within the card's budget; absent when it did not fit."
    )


class Card(BaseModel):
    """A query with SQL, the chart that reads it, and what it builds on."""

    model_config = ConfigDict(frozen=True)

    chart: str | None = Field(
        description="The id of the first chart that reads the query; absent when none."
    )
    title: str | None = Field(description="The chart's title.")
    notes: str | None = Field(description="The chart's notes.")
    query: str
    sql: str = Field(description="The query's SQL as written, cut at the budget.")
    sql_chars: int | None = Field(
        default=None,
        description="Set when anything was cut: the full length of the SQL and "
        "of what it builds on.",
    )
    note: str | None = Field(
        default=None, description="Set with `sql_chars`: where to get it whole."
    )
    builds_on: list[BuildsOn] | None = Field(
        default=None,
        description="The queries the SQL references, transitively, each once.",
    )
    lines: list[LineHit] = Field(description="Matching lines inside this query.")


class Unit(NamedTuple):
    kind: Literal["query", "chart"]
    name: str
    start_line: int
    end_line: int


class CardKey(NamedTuple):
    """A card chosen but not built: the chart, the query and its SQL, and the
    matching lines inside the unit that earned it."""

    chart: str | None
    query: str
    sql: str
    lines: tuple[LineHit, ...]


class ChartRead(NamedTuple):
    """What a chart's ``query:`` names."""

    #: The board query it reads, or the other file's reference as written; None when
    #: the chart has no ``query:``.
    query: str | None
    local: bool


class BoardReads(NamedTuple):
    """The queries and charts a board's text defines, and how they connect."""

    #: Query name -> its entry: ``queries:`` and each chart's own SQL.
    queries: dict[str, RawYaml]
    charts: dict[str, RawYaml]
    chart_reads: dict[str, ChartRead]
    #: Query name -> the queries its SQL embeds that the board defines.
    references: dict[str, list[str]]
    #: Whether the board takes a query, or more of itself, from another file.
    imports: bool


def section(board: RawYaml, key: str) -> dict[str, RawYaml]:
    """The mapping entries of a top-level section (``charts``, ``variables``, ...)."""
    entries = board.get(key)
    if not isinstance(entries, dict):
        return {}
    return {str(n): e for n, e in entries.items() if isinstance(e, dict)}


def text_field(entry: RawYaml, key: str) -> str | None:
    value = entry.get(key)
    return value if isinstance(value, str) else None


def _chart_read(name: str, entry: RawYaml) -> tuple[ChartRead, RawYaml | None]:
    """What chart *name*'s ``query:`` reads, and the query it owns when it is SQL
    written in place (a mapping, or SQL text), under the name the engine gives it."""
    query = entry.get("query")
    inline = f"{INLINE_QUERY_PREFIX}{name}"
    if isinstance(query, dict):
        if "ref" in query:
            return ChartRead(str(query["ref"]), local=False), None
        return ChartRead(inline, local=True), {str(k): v for k, v in query.items()}
    if not isinstance(query, str):
        return ChartRead(None, local=False), None
    if _SQL_TEXT.match(query):
        return ChartRead(inline, local=True), {"sql": query}
    if "#" in query or ".queries." in query:
        return ChartRead(query, local=False), None
    return ChartRead(query.removeprefix("queries."), local=True), None


def read_board(board: RawYaml) -> BoardReads:
    """The queries, charts and references of a parsed YAML board."""
    queries: dict[str, RawYaml] = {}
    imports = "extends" in board
    declared = board.get("queries")
    for name, entry in declared.items() if isinstance(declared, dict) else []:
        if isinstance(entry, dict):
            queries[str(name)] = entry
            imports = imports or "ref" in entry
        elif isinstance(entry, str):
            queries[str(name)] = {"ref": entry}
            imports = True
    charts = section(board, "charts")
    chart_reads: dict[str, ChartRead] = {}
    for name, entry in charts.items():
        read, owned = _chart_read(name, entry)
        chart_reads[name] = read
        if owned is not None and read.query is not None:
            queries[read.query] = owned
    for read in chart_reads.values():
        imports = imports or (read.query is not None and not read.local)
        imports = imports or (read.local and read.query not in queries)
    references: dict[str, list[str]] = {}
    for name, entry in queries.items():
        embedded = dict.fromkeys(QUERY_EMBED_RE.findall(text_field(entry, "sql") or ""))
        references[name] = [n for n in embedded if n in queries]
        imports = imports or len(references[name]) < len(embedded)
    return BoardReads(queries, charts, chart_reads, references, imports)


def has_query_sql(reads: BoardReads) -> bool:
    return any(text_field(entry, "sql") is not None for entry in reads.queries.values())


def query_sql(reads: BoardReads, name: str) -> str | None:
    """The SQL of query *name* exactly as the board writes it."""
    return text_field(reads.queries[name], "sql")


def built_on(reads: BoardReads, query: str) -> list[str]:
    """The queries *query* references, transitively, each once, in the order a
    depth-first read of its SQL meets them."""
    seen = {query}
    found: list[str] = []
    pending = list(reversed(reads.references[query]))
    while pending:
        name = pending.pop()
        if name not in seen:
            seen.add(name)
            found.append(name)
            pending.extend(reversed(reads.references[name]))
    return found


def used_by(reads: BoardReads) -> dict[str, list[str]]:
    """Query name -> the ids of the charts that read it, directly or through a
    query built on it, in board order."""
    readers: dict[str, list[str]] = {name: [] for name in reads.queries}
    for chart, read in reads.chart_reads.items():
        if read.query is None or not read.local or read.query not in readers:
            continue
        for name in (read.query, *built_on(reads, read.query)):
            readers[name].append(chart)
    return readers


def clip_sql(sql: str, limit: int) -> str:
    """*sql* cut to *limit* characters, ending in an ellipsis."""
    if len(sql) <= limit:
        return sql
    return sql[: limit - 1].rstrip() + "…"


class Units:
    """The units of a board by line: ``at`` finds the one enclosing a line."""

    def __init__(self, units: list[Unit]) -> None:
        self._units = sorted(units, key=lambda u: u.start_line)
        self._starts = [u.start_line for u in self._units]

    def __iter__(self) -> Iterator[Unit]:
        return iter(self._units)

    def at(self, line: int) -> Unit | None:
        """The unit enclosing *line*; None for a line of the board header."""
        i = bisect.bisect_right(self._starts, line) - 1
        if i >= 0 and self._units[i].end_line >= line:
            return self._units[i]
        return None


def board_units(reads: BoardReads, text: str) -> Units:
    """Every query and chart of a parsed YAML board, with its 1-based line span."""
    spans = build_source_index(text, "").source_map
    units: list[Unit] = []
    sections: tuple[tuple[Literal["query", "chart"], str, dict[str, RawYaml]], ...] = (
        ("query", "queries", reads.queries),
        ("chart", "charts", reads.charts),
    )
    for kind, key, entries in sections:
        for name in entries:
            span = spans.get(f"{key}.{name}")
            if span is not None:
                units.append(Unit(kind, name, span.start_line, span.end_line))
    return Units(units)


def card_keys(
    reads: BoardReads,
    units: Units,
    found: dict[int, tuple[str, set[str]]],
    phrase_lines: frozenset[int],
    *,
    max_cards: int,
) -> list[CardKey]:
    """The cards of a board, best first: units with SQL, by phrase lines, distinct
    words, then matching lines. *found* maps matching line numbers to the line and
    the query words it holds; with none, the units come in board order."""
    lines: dict[Unit, int] = {}
    words: dict[Unit, set[str]] = {}
    phrased: set[Unit] = set()
    inside: dict[Unit, list[LineHit]] = {}
    for number, (text, held) in sorted(found.items()):
        unit = units.at(number)
        if unit is None:
            continue
        lines[unit] = lines.get(unit, 0) + 1
        words.setdefault(unit, set()).update(held)
        if number in phrase_lines:
            phrased.add(unit)
        shown = inside.setdefault(unit, [])
        if len(shown) < MAX_LINES:
            shown.append(LineHit(line=number, text=text))

    first_reader: dict[str, str] = {}
    for chart, read in reads.chart_reads.items():
        if read.local and read.query is not None:
            first_reader.setdefault(read.query, chart)

    def order(unit: Unit) -> tuple[bool, int, int, int]:
        return (unit not in phrased, -len(words[unit]), -lines[unit], unit.start_line)

    ranked = sorted(lines, key=order) if found else list(units)
    keys: dict[tuple[str | None, str], CardKey] = {}
    for unit in ranked:
        if unit.kind == "chart":
            read = reads.chart_reads[unit.name]
            chart, query = unit.name, read.query if read.local else None
        else:
            chart, query = first_reader.get(unit.name), unit.name
        if query not in reads.queries or (chart, query) in keys:
            continue  # an inherited query is in another file
        sql = query_sql(reads, query)
        if sql is None:
            continue
        keys[chart, query] = CardKey(chart, query, sql, tuple(inside.get(unit, [])))
        if len(keys) == max_cards:
            break
    return list(keys.values())


def build_cards(reads: BoardReads, keys: list[CardKey]) -> list[Card]:
    """The cards for *keys*. A card's SQL and what it builds on share
    ``MAX_CARD_SQL_CHARS``, the card's own SQL first; anything cut is said."""
    cards: list[Card] = []
    for key in keys:
        entry = reads.charts[key.chart] if key.chart is not None else {}
        budget = max(MAX_CARD_SQL_CHARS - len(key.sql), 0)
        full_length = len(key.sql)
        cut = len(key.sql) > MAX_CARD_SQL_CHARS
        shown: list[BuildsOn] = []
        for name in built_on(reads, key.query):
            dep_sql = query_sql(reads, name)
            if dep_sql is None:
                continue
            full_length += len(dep_sql)
            kept = clip_sql(dep_sql, budget) if budget > 1 else None
            cut = cut or kept != dep_sql
            budget -= len(kept) if kept is not None else 0
            shown.append(BuildsOn(name=name, sql=kept))
        cards.append(
            Card(
                chart=key.chart,
                title=text_field(entry, "title"),
                notes=text_field(entry, "notes"),
                query=key.query,
                sql=clip_sql(key.sql, MAX_CARD_SQL_CHARS),
                sql_chars=full_length if cut else None,
                note=(
                    f"SQL cut; describe_board(query={key.query!r}) returns it whole."
                    if cut
                    else None
                ),
                builds_on=shown or None,
                lines=list(key.lines),
            )
        )
    return cards
