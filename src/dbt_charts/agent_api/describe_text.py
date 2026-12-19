"""describe_board read from a board file's text, without compiling it.

A query from another file (``extends:``, a meta file, a ref) is not in the text, so
it is unknown here.
"""

from __future__ import annotations

from pathlib import PurePosixPath

from dbt_charts.agent_api.board_units import (
    BoardReads,
    built_on,
    query_sql,
    read_board,
    section,
    text_field,
    used_by,
)
from dbt_charts.agent_api.describe import (
    ChartDescription,
    DescribeBoardResult,
    QueryDescription,
    VariableDescription,
)
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.codes import (
    ERR_BOARD_QUERY_NOT_FOUND,
    ERR_YAML_SYNTAX,
)
from dbt_charts.core.parse.board_text import RawYaml, parse_board_text
from dbt_charts.core.project import ProjectPath

# Query names an unknown-query error lists before it says how many more there are.
MAX_LISTED_QUERY_NAMES = 30

OUTLINE_HINT = (
    "Call describe_board again with query=<name> for one query's SQL, or "
    "chart=<id> for one chart."
)


def _query_row(
    name: str,
    entry: RawYaml,
    *,
    sql: str | None = None,
    readers: list[str] | None = None,
) -> QueryDescription:
    """A row for query *name*: with its *sql* for a query read whole, with its
    length and *readers* for an outline."""
    written = text_field(entry, "sql")
    source = text_field(entry, "source")
    kind = text_field(entry, "type") or "sql"
    if "ref" in entry:
        kind, summary = "ref", f"Query of another file: {entry['ref']}"
    elif written is not None:
        summary = "SQL query" + (f" against `{source}`" if source else "")
    elif kind == "sql":
        summary = "SQL query with no `sql:` text"
    else:
        summary = f"{kind} query: no SQL"
    return QueryDescription(
        name=name,
        type=kind,
        summary=summary,
        source=source,
        sql=sql,
        sql_chars=len(written) if sql is None and written is not None else None,
        used_by=readers,
    )


def _chart_row(name: str, entry: RawYaml, reads: BoardReads) -> ChartDescription:
    return ChartDescription(
        name=name,
        type=text_field(entry, "type") or "",
        query=reads.chart_reads[name].query,
        title=text_field(entry, "title"),
    )


def _failure(path: str, error: DbtChartsError) -> DescribeBoardResult:
    return DescribeBoardResult(
        success=False, path=path, errors=[error.to_diagnostic(file=path)]
    )


def describe_from_text(resolved: ProjectPath, query: str | None) -> DescribeBoardResult:
    """The outline of a board, or with *query* that query, the queries it builds
    on and the charts that read it."""
    path = resolved.relpath
    text = parse_board_text(
        PurePosixPath(path).stem, resolved.read_text(), is_markdown=resolved.is_markdown
    )
    if not text.parsed_ok and not resolved.is_markdown:
        return _failure(
            path,
            DbtChartsError.from_code(
                ERR_YAML_SYNTAX,
                source=path,
                where="",
                problem="the file is not a YAML mapping",
                quoted_line="",
            ),
        )
    reads = read_board(text.board)
    readers = used_by(reads)

    if query is not None:
        if query not in reads.queries:
            names = sorted(reads.queries)
            listed = names[:MAX_LISTED_QUERY_NAMES]
            more = len(names) - len(listed)
            return _failure(
                path,
                DbtChartsError.from_code(
                    ERR_BOARD_QUERY_NOT_FOUND,
                    path=path,
                    query_name=query,
                    available=[*listed, f"and {more} more"] if more else listed,
                ),
            )
        return DescribeBoardResult(
            success=True,
            path=path,
            title=text.title,
            queries=[
                _query_row(name, reads.queries[name], sql=query_sql(reads, name))
                for name in [query, *built_on(reads, query)]
            ],
            charts=[_chart_row(c, reads.charts[c], reads) for c in readers[query]],
        )

    return DescribeBoardResult(
        success=True,
        path=path,
        title=text.title,
        notes=text.notes or None,
        queries=[
            _query_row(name, entry, readers=readers[name])
            for name, entry in reads.queries.items()
        ],
        charts=[_chart_row(c, entry, reads) for c, entry in reads.charts.items()],
        variables=[
            VariableDescription(
                name=name,
                type=text_field(entry, "input"),
                default=entry.get("default"),
            )
            for name, entry in section(text.board, "variables").items()
        ],
        hint=OUTLINE_HINT,
    )
