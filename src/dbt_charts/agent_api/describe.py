"""Typed describe verb — board structure inspection."""

from __future__ import annotations

from datetime import UTC, datetime
from difflib import SequenceMatcher
from pathlib import Path, PurePosixPath
from typing import Any

from pydantic import BaseModel, ConfigDict, Field, JsonValue, model_validator

from dbt_charts import _engine
from dbt_charts.agent_api.project_sources import DeclaredSource, read_project_sources
from dbt_charts.core.diagnostics import (
    ERR_FILE_NOT_FOUND,
    ERR_NO_BOARD_FILES,
    Diagnostic,
)
from dbt_charts.core.diagnostics.codes import (
    ERR_CUSTOM_TEMPLATE,
    ERR_TOOL_ARGUMENTS_INVALID,
)
from dbt_charts.core.engine.compile import engine_compile
from dbt_charts.core.engine.document import (
    DocumentChart,
    DocumentQuery,
    DocumentVariable,
    parse_document,
)
from dbt_charts.core.engine.host_facts import HostQuery
from dbt_charts.core.errors import CompilationError
from dbt_charts.core.inspect.relations import Relation
from dbt_charts.core.project import PROJECT_CONFIG_NAME, Project, ProjectPath
from dbt_charts.core.template.custom_template import (
    TEMPLATE_FILE_SUFFIX,
    TEMPLATES_DIR,
    CustomTemplateError,
    CustomTemplateHeader,
    OptionType,
    parse_template,
)

# ---------------------------------------------------------------------------
# Sub-models
# ---------------------------------------------------------------------------


class QueryDescription(BaseModel):
    model_config = ConfigDict(frozen=True)

    name: str
    type: str
    summary: str
    source: str | None = None
    sql: str | None = None
    sql_chars: int | None = Field(
        default=None, description="Outline only: the length of the query's SQL."
    )
    used_by: list[str] | None = Field(
        default=None, description="Outline only: the charts that read the query."
    )


class ChartDescription(BaseModel):
    model_config = ConfigDict(frozen=True)

    name: str
    type: str
    query: str | None = Field(
        description="The query it reads; absent in an outline when the chart has "
        "no `query:`."
    )
    title: str | None = None
    encoding: dict[str, Any] = Field(
        default_factory=dict, description="Encoding channels keyed by role."
    )
    template: str | None = Field(
        default=None,
        description=(
            "`type: custom` with `template:` only: the template name. Null "
            "for an inline `svg:` chart."
        ),
    )
    inline_template: bool = Field(
        default=False, description="True for a `type: custom` chart with inline `svg:`."
    )
    template_description: str | None = Field(
        default=None,
        description="`type: custom` only: the template header's description.",
    )


class VariableDescription(BaseModel):
    model_config = ConfigDict(frozen=True)

    name: str
    type: str | None = None
    default: Any | None = None
    options: list[str] | None = None


def describe_variables(variables: list[DocumentVariable]) -> list[VariableDescription]:
    """The variables of a board's document, as a caller passes them to a query."""
    return [
        VariableDescription(
            name=v["name"],
            type=v["input"],
            default=v["default"],
            options=[str(o) for o in v["options"]] or None,
        )
        for v in variables
    ]


class TemplateChannelDescription(BaseModel):
    model_config = ConfigDict(frozen=True)

    name: str
    description: str
    required: bool
    multiple: bool


class TemplateOptionDescription(BaseModel):
    model_config = ConfigDict(frozen=True)

    name: str
    type: OptionType
    description: str
    required: bool
    default: JsonValue = None


class TemplateDescription(BaseModel):
    """A custom-chart template's header contract."""

    model_config = ConfigDict(frozen=True)

    name: str = Field(description="The `template:` name, e.g. `sankey`.")
    description: str
    channels: list[TemplateChannelDescription]
    options: list[TemplateOptionDescription]


# ---------------------------------------------------------------------------
# Result models
# ---------------------------------------------------------------------------


class DescribeBoardArgs(BaseModel):
    """Describe a board file without executing any query. With no `chart` or `query`, an outline read from the board's text, nothing compiled: title, notes, variables with their defaults as written, a row per query (name, `sql_chars`, `used_by`, the charts that read it) and a row per chart (id, title, query). A chart whose `query:` is SQL written in place has a query of its own, named `_inline_query_<chart id>`. `query=<name>` returns that query's SQL as written, its source, the queries it builds on (transitively, each once, as written) and the charts that read it. `chart=<id>` returns that chart's compiled description: encoding, the queries it reads and its variables. A query a board takes from another file (`extends:`, a meta file, a ref) is not in its text, so the outline and `query=` do not cover it."""

    model_config = ConfigDict(extra="forbid")

    path: Path = Field(description="Path to the board YAML file to describe")
    chart: str | None = Field(
        None,
        description=(
            "Chart id on that board. Narrows the result to that chart, the "
            "queries it reads, and the variables it depends on. Compiled."
        ),
    )
    query: str | None = Field(
        None,
        description=(
            "Query name on that board. Returns that query's SQL as written, its "
            "source, the queries it builds on, and the charts that read it. "
            "Not with `chart`."
        ),
    )

    @model_validator(mode="after")
    def _one_focus(self) -> DescribeBoardArgs:
        if self.chart is not None and self.query is not None:
            raise ValueError("describe_board takes `chart` or `query`, not both")
        return self


class DescribeBoardResult(BaseModel):
    model_config = ConfigDict(frozen=True)

    success: bool
    path: str = Field(description="Project-relative path to the described board.")
    error: str | None = Field(
        default=None,
        description=(
            "Host refusal (e.g. access denied) reported in-band; this model "
            "carries no compile-diagnostic channel."
        ),
    )
    title: str | None = None
    notes: str | None = None
    queries: list[QueryDescription] = Field(
        default_factory=list, description="Queries defined in the board."
    )
    charts: list[ChartDescription] = Field(
        default_factory=list, description="Charts defined in the board."
    )
    variables: list[VariableDescription] = Field(
        default_factory=list, description="Variables defined in the board."
    )
    template: TemplateDescription | None = Field(
        default=None,
        description=(
            "Set when `path` is a `templates/<name>.svg.j2` file rather than a "
            "board; the board fields stay empty."
        ),
    )
    errors: list[Diagnostic] = Field(default_factory=list)
    hint: str | None = Field(
        default=None, description="Outline only: how to narrow the next call."
    )


# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def _template_name(relpath: str) -> str | None:
    """The `template:` name a file answers to, or None outside `templates/`."""
    prefix = TEMPLATES_DIR + "/"
    if relpath.startswith(prefix) and relpath.endswith(TEMPLATE_FILE_SUFFIX):
        return relpath.removeprefix(prefix).removesuffix(TEMPLATE_FILE_SUFFIX)
    return None


def _describe_template(resolved: ProjectPath) -> DescribeBoardResult:
    """Describe a template file's header: channels and options."""
    from dbt_charts.core.diagnostics.base import DbtChartsError

    name = _template_name(resolved.relpath)
    if name is None:
        return DescribeBoardResult(
            success=False,
            path=resolved.relpath,
            errors=[
                DbtChartsError.from_code(
                    ERR_CUSTOM_TEMPLATE,
                    chart_id=resolved.relpath,
                    reason=(
                        f"not under {TEMPLATES_DIR}/; `template:` reads only "
                        f"{TEMPLATES_DIR}/<name>{TEMPLATE_FILE_SUFFIX}"
                    ),
                ).to_diagnostic()
            ],
        )
    try:
        header = parse_template(resolved.read_text())
    except CustomTemplateError as exc:
        return DescribeBoardResult(
            success=False,
            path=resolved.relpath,
            errors=[
                DbtChartsError.from_code(
                    ERR_CUSTOM_TEMPLATE, chart_id=resolved.relpath, reason=str(exc)
                ).to_diagnostic()
            ],
        )
    return DescribeBoardResult(
        success=True,
        path=resolved.relpath,
        template=_template_description(name, header),
    )


def _template_description(
    name: str, header: CustomTemplateHeader
) -> TemplateDescription:
    return TemplateDescription(
        name=name,
        description=header.description,
        channels=[
            TemplateChannelDescription(name=n, **spec.model_dump())
            for n, spec in header.channels.items()
        ],
        options=[
            TemplateOptionDescription(name=n, **spec.model_dump())
            for n, spec in header.options.items()
        ],
    )


# ---------------------------------------------------------------------------
# Public API
# ---------------------------------------------------------------------------


def describe_board(
    path: Path,
    *,
    project: Project,
    chart: str | None = None,
    query: str | None = None,
) -> DescribeBoardResult:
    """Describe the structure of a board: queries, charts and variables.

    With ``chart``, describe only that chart and the board context it needs,
    compiled. With ``query``, or with neither, read the board's text and compile
    nothing (``describe_text``). *path* is never read as a title: a host gates access on the path it passes
    here, so this must reach that board or none.
    """
    from dbt_charts.agent_api._paths import (
        resolution_error_diagnostic,
        resolve_board_path,
    )

    try:
        resolved = resolve_board_path(path, project)
    except ValueError as exc:
        # resolve_board_path failed — path never became a ProjectPath, so there
        # is no root to relativize against via posix_relpath. Echo the raw
        # input POSIX-normalized (not a project identity, just consistent
        # display for an input that never resolved).
        return DescribeBoardResult(
            success=False,
            path=path.as_posix(),
            errors=[resolution_error_diagnostic(exc)],
        )

    return _describe_resolved(resolved, chart, query)


def _query_description(query: DocumentQuery) -> QueryDescription:
    """Map a document query onto a typed description."""
    match query["type"]:
        case "sql":
            return QueryDescription(
                name=query["name"],
                type="sql",
                summary=f"SQL query against `{query['source']}`",
                source=query["source"],
                sql=query["sql"] or None,
            )
        case "values":
            return QueryDescription(
                name=query["name"], type="values", summary="Inline values"
            )
        case kind:
            return QueryDescription(
                name=query["name"], type=kind, summary=f"{kind} query"
            )


def _chart_description(chart: DocumentChart) -> ChartDescription:
    template = chart["template"]
    named = template is not None and template["name"] is not None
    return ChartDescription(
        name=chart["id"],
        # The Python board normalizes a donut to a pie, and describe has always said so.
        type="pie" if chart["type"] == "donut" else chart["type"],
        query=chart["query"] or chart["id"],
        title=chart["title"],
        encoding=chart["encoding"],
        template=template["name"] if template is not None else None,
        template_description=(
            template["description"] if template is not None and named else None
        ),
        inline_template=template is not None and not named,
    )


def _describe_resolved(
    resolved: ProjectPath, chart: str | None = None, query: str | None = None
) -> DescribeBoardResult:
    """Describe an already-resolved board or template path — no re-resolution."""
    from dbt_charts.core.diagnostics.base import DbtChartsError
    from dbt_charts.core.engine.compile import refusal_diagnostics
    from dbt_charts.core.execute.planned import plan_board

    if not resolved.exists():
        return DescribeBoardResult(
            success=False,
            path=resolved.relpath,
            errors=[
                DbtChartsError.from_code(
                    ERR_FILE_NOT_FOUND,
                    path=resolved.relpath,
                ).to_diagnostic()
            ],
        )

    if chart is not None and query is not None:
        raise ValueError("describe_board takes `chart` or `query`, not both")

    if resolved.relpath.endswith(TEMPLATE_FILE_SUFFIX):
        if chart is None and query is None:
            return _describe_template(resolved)
        return DescribeBoardResult(
            success=False,
            path=resolved.relpath,
            errors=[
                DbtChartsError.from_code(
                    ERR_TOOL_ARGUMENTS_INVALID,
                    message=(
                        "describe_board: `chart` and `query` describe a board, "
                        "not a template file"
                    ),
                ).to_diagnostic()
            ],
        )

    if chart is None:
        from dbt_charts.agent_api.describe_text import describe_from_text

        return describe_from_text(resolved, query)

    try:
        compiled = engine_compile(resolved, True, focus=_engine.Focus.Chart(chart))
    except _engine.CompileError as refusal:
        return DescribeBoardResult(
            success=False,
            path=resolved.relpath,
            errors=refusal_diagnostics(refusal),
        )
    except CompilationError as exc:
        return DescribeBoardResult(
            success=False,
            path=resolved.relpath,
            errors=[exc.to_diagnostic(file=PROJECT_CONFIG_NAME)],
        )

    document = parse_document(compiled.document_json())
    charts = [c for c in document["charts"] if c["id"] == chart]
    scoped = plan_board(
        compiled,
        None,
        builtins=None,
        now=datetime.now(UTC),
        strict=False,
        active_tab_only=False,
        only_charts=[chart],
    )
    queries = [q for q in document["queries"] if q["key"] in scoped["queries"]]
    variables = [
        v for v in document["variables"] if v["name"] in scoped["variables"]["render"]
    ]

    return DescribeBoardResult(
        success=True,
        path=resolved.relpath,
        title=document["title"],
        notes=document["notes"],
        queries=[_query_description(q) for q in queries],
        charts=[_chart_description(c) for c in charts],
        variables=describe_variables(variables),
    )


def describe_paths(
    paths: list[Path],
    *,
    project: Project,
    chart: str | None = None,
    query: str | None = None,
) -> list[DescribeBoardResult]:
    """Describe N board files / directories, each narrowed to *chart* or *query* if given.

    Each argv path expands like the single-path verb: a file describes directly,
    a directory walks recursively (skipping ``_*.yml`` partials and ejected
    inspect-template directories) and also describes the custom chart
    templates under it that ``template:`` can name (``templates/**/*.svg.j2``). Results are concatenated in argv order.
    A path no file has may name a board by its title (``_resolve_path_or_title``).
    """
    out: list[DescribeBoardResult] = []
    for p in paths:
        results = _describe_one_path(p, project, chart, query)
        if len(results) == 1 and not results[0].success:
            _hint_closest_boards(results[0], p, project)
        out.extend(results)
    return out


def _hint_closest_boards(
    result: DescribeBoardResult, path: Path, project: Project
) -> None:
    """Name the nearest boards on a miss; never describe one in its place."""
    if [e.code for e in result.errors] not in (
        [ERR_FILE_NOT_FOUND.code],
        [ERR_NO_BOARD_FILES.code],
    ):
        return
    (error,) = result.errors
    if closest := _closest_boards(path, project):
        error.hint = f"Did you mean {', '.join(closest)}? Pass the path."


def _describe_one_path(
    path: Path,
    project: Project,
    chart: str | None,
    query: str | None,
) -> list[DescribeBoardResult]:
    """Per-argv expansion: file → [one], dir → walk."""
    from dbt_charts.agent_api._paths import (
        iter_expanded_board_files,
        resolution_error_diagnostic,
    )
    from dbt_charts.core.diagnostics.base import DbtChartsError

    try:
        resolved = _resolve_path_or_title(path, project)
    except ValueError as exc:
        # Unusable path or a shared title — path never became a ProjectPath, so
        # there is no root to relativize against via posix_relpath. Echo the raw
        # input POSIX-normalized (not a project identity, just consistent
        # display for an input that never resolved).
        return [
            DescribeBoardResult(
                success=False,
                path=path.as_posix(),
                errors=[resolution_error_diagnostic(exc)],
            )
        ]

    if resolved.is_yaml or resolved.relpath.endswith(TEMPLATE_FILE_SUFFIX):
        return [_describe_resolved(resolved, chart, query)]

    boards = iter_expanded_board_files(project, resolved.relpath)
    # Templates are described only under `templates/` itself: a board walk,
    # the project root included, keeps the shape it had before templates
    # existed.
    under_templates = resolved.relpath == TEMPLATES_DIR or resolved.relpath.startswith(
        f"{TEMPLATES_DIR}/"
    )
    templates = (
        [
            project.path(relpath)
            for relpath in project.iter_files(resolved.relpath, recursive=True)
            if _template_name(relpath) is not None
        ]
        if under_templates
        else []
    )
    if not boards and not templates:
        return [
            DescribeBoardResult(
                success=False,
                path=resolved.relpath,
                errors=[
                    DbtChartsError.from_code(
                        ERR_NO_BOARD_FILES, path=resolved.relpath
                    ).to_diagnostic()
                ],
            )
        ]
    return [_describe_resolved(pf, chart, query) for pf in [*boards, *templates]]


def _resolve_path_or_title(path: Path, project: Project) -> ProjectPath:
    """Resolve a board path, or the name of one board when no file has that path.

    A path that exists always wins. Otherwise a board whose title equals
    *path*, ignoring case and surrounding whitespace, or whose file stem equals
    a bare *path*, in any board root, is the board meant. Several boards
    sharing the name raise ``ValueError`` naming them. With no match the
    unresolved path comes back for the caller to report as missing.
    """
    from dbt_charts.agent_api._paths import resolve_board_path

    resolved = resolve_board_path(path, project)
    if resolved.exists() or path.is_absolute():
        return resolved
    name = _board_name(path)
    matches = sorted(
        {
            label.file_path
            for label in project.board_labels()
            if label.title.strip().casefold() == name.casefold()
            or ("/" not in name and PurePosixPath(label.file_path).stem == name)
        }
    )
    if len(matches) > 1:
        raise ValueError(
            f"{len(matches)} boards are named {name!r} ({', '.join(matches)})"
        )
    return project.path(matches[0]) if matches else resolved


def _board_name(path: Path) -> str:
    return path.as_posix().strip()


def _closest_boards(path: Path, project: Project) -> list[str]:
    """Paths of up to three boards whose title or stem nearly matches *path*.

    A suggestion only: the caller reports it, never resolves it.
    """
    name = _board_name(path).casefold()
    suffix = PurePosixPath(name).suffix
    if suffix in {".yml", ".yaml", ".md"}:
        name = name.removesuffix(suffix)
    scored: list[tuple[float, str]] = []
    for label in project.board_labels():
        names = [
            label.title.strip().casefold(),
            PurePosixPath(label.file_path).stem.casefold(),
        ]
        best = max(
            1.0
            if min(len(name), len(n)) >= 4 and (name in n or n in name)
            else SequenceMatcher(None, name, n).ratio()
            for n in names
        )
        if best >= 0.7:
            scored.append((-best, label.file_path))
    return [file_path for _, file_path in sorted(scored)[:3]]


# ---------------------------------------------------------------------------
# Project overview (`dct describe` with no board)
# ---------------------------------------------------------------------------


class ChartOverview(BaseModel):
    model_config = ConfigDict(frozen=True)

    name: str
    type: str
    title: str | None = None
    query: str | None = Field(
        default=None, description="Named query; null for inline or query-less charts."
    )
    inline: bool = Field(default=False, description="The query is written inline.")


class BoardOverview(BaseModel):
    model_config = ConfigDict(frozen=True)

    path: str
    url: str = Field(description="Where `dct serve` serves the board.")
    title: str | None = Field(
        default=None, description="Null when the board does not compile."
    )
    charts: list[ChartOverview] = Field(
        default_factory=list, description="Filled only with `include_charts`."
    )


class TableRead(BaseModel):
    model_config = ConfigDict(frozen=True)

    table: str = Field(description="Relation as the queries wrote it.")
    boards: list[str] = Field(description="Paths of the boards that read it.")


class IncompleteBoard(BaseModel):
    model_config = ConfigDict(frozen=True)

    board: str
    reason: str


class ProjectOverview(BaseModel):
    """What a project holds: sources, boards, and the tables the boards read."""

    model_config = ConfigDict(frozen=True)

    project: str
    config_file: str | None = Field(
        default=None, description="Null when the project has no config file."
    )
    configured_sources: list[DeclaredSource]
    sources_error: str | None = Field(
        default=None, description="Why `configured_sources` could not be read."
    )
    data_files: list[str] = Field(
        description="`source:` values that name a data file directly."
    )
    database_files: dict[str, str] = Field(
        description="Database file -> the `sources:` entry that declares it."
    )
    boards: list[BoardOverview]
    tables: list[TableRead]
    incomplete: list[IncompleteBoard] = Field(
        description="Boards `tables` may miss reads from; empty when it is complete."
    )


def _relation_label(relation: Relation) -> str:
    return ".".join(
        part for part in (relation.database, relation.schema, relation.name) if part
    )


def _is_inline(chart: DocumentChart, origins: dict[str, str]) -> bool:
    return chart["query"] is not None and origins[chart["query"]] == "chart"


def describe_project(
    project: Project, *, include_charts: bool = False
) -> ProjectOverview:
    """One-call orientation: config, sources, boards, and the tables they read.

    Compiles every board but executes nothing and opens no connection. Table
    reads come from ``relations_read_by_facts``; a board that does not compile, or
    whose SQL it cannot read, is named in ``incomplete`` rather than dropped.
    """
    from dbt_charts.agent_api._paths import iter_expanded_board_files
    from dbt_charts.core.engine.compile import refusal_diagnostics
    from dbt_charts.core.engine.host_facts import parse_host_facts
    from dbt_charts.core.inspect.relations import relations_read_by_facts
    from dbt_charts.core.project_data_files import data_file_refs, database_entries
    from dbt_charts.core.serve.alias_index import url_for_file

    config = project.config_document()
    declared = read_project_sources(project)
    source_types: dict[str | None, str | None] = {
        source.name: source.type for source in declared.sources
    }

    boards: list[BoardOverview] = []
    incomplete: list[IncompleteBoard] = []
    readers: dict[str, set[str]] = {}
    for board_path in iter_expanded_board_files(project, None, include_markdown=True):
        url = url_for_file(board_path.relpath)
        try:
            compiled = engine_compile(board_path)
        except _engine.CompileError as refusal:
            boards.append(BoardOverview(path=board_path.relpath, url=url))
            incomplete.append(
                IncompleteBoard(
                    board=board_path.relpath,
                    reason="; ".join(d.message for d in refusal_diagnostics(refusal)),
                )
            )
            continue
        except CompilationError as exc:
            boards.append(BoardOverview(path=board_path.relpath, url=url))
            incomplete.append(
                IncompleteBoard(board=board_path.relpath, reason=str(exc))
            )
            continue
        document = parse_document(compiled.document_json())
        origins = {q["name"]: q["origin"] for q in document["queries"]}
        boards.append(
            BoardOverview(
                path=board_path.relpath,
                url=url,
                title=document["title"] or None,
                charts=(
                    [
                        ChartOverview(
                            name=c["id"],
                            type=c["type"],
                            title=c["title"] or None,
                            query=None if _is_inline(c, origins) else c["query"],
                            inline=_is_inline(c, origins),
                        )
                        for c in document["charts"]
                    ]
                    if include_charts
                    else []
                ),
            )
        )
        queries_by_type: dict[str | None, dict[str, HostQuery]] = {}
        for query in parse_host_facts(compiled.host_facts_json())["queries"].values():
            source_type = source_types.get(query["source"])
            queries_by_type.setdefault(source_type, {})[query["name"]] = query
        reads = [
            relations_read_by_facts(queries, source_type)
            for source_type, queries in queries_by_type.items()
        ]
        undetermined = sorted(name for read in reads for name in read.undetermined)
        if undetermined:
            incomplete.append(
                IncompleteBoard(
                    board=board_path.relpath,
                    reason="cannot determine tables read by query "
                    + ", ".join(undetermined),
                )
            )
        for relation in (r for read in reads for r in read.relations):
            readers.setdefault(_relation_label(relation), set()).add(board_path.relpath)

    return ProjectOverview(
        project=project.name,
        config_file=None if config is None else config[0],
        configured_sources=declared.sources,
        sources_error=declared.error,
        data_files=data_file_refs(project),
        database_files=database_entries(project),
        boards=boards,
        tables=[
            TableRead(table=t, boards=sorted(b)) for t, b in sorted(readers.items())
        ],
        incomplete=incomplete,
    )
