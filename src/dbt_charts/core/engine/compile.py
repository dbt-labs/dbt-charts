"""The Python host of the Rust compile: a project, read through `Project`, handed to
`_engine.compile` with the sqlglot analyzer behind its SQL seam."""

from __future__ import annotations

import json
from collections.abc import Generator, Iterable, Mapping
from contextlib import contextmanager
from contextvars import ContextVar
from dataclasses import dataclass, field
from datetime import date
from string import Formatter
from typing import Any, TypedDict

from dbt_charts import _engine
from dbt_charts._docs_site import DEFAULT_DOCS_SITE_URL, docs_site_url
from dbt_charts.core.config import (
    ProjectSourcesConfig,
    RawSources,
    get_default_theme_name,
    get_project_cache_root,
    html_policy_pin,
)
from dbt_charts.core.diagnostics import (
    ERR_UNRESOLVED_REFERENCE,
    REGISTRY,
    WARN_RESTATED_FORMAT,
    WARN_RESTATED_INFERRED,
    WARN_RESTATED_STYLE,
    Diagnostic,
    SourceRange,
    WarningCode,
)
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.diagnostic import RelatedLocation
from dbt_charts.core.diagnostics.registry import ErrorCode
from dbt_charts.core.engine.document import Document, parse_document
from dbt_charts.core.errors import CompilationError
from dbt_charts.core.models.cache import CachePatch
from dbt_charts.core.models.primitives import HtmlPolicy
from dbt_charts.core.project import CHARTS_SUBDIR, BoardFile, Project, ProjectPath
from dbt_charts.core.query import sql_analysis
from dbt_charts.core.query.sql_analysis import Registry, Wire
from dbt_charts.core.sources.models import (
    authored_time_zone,
    parse_source_config,
    source_cache_layer,
)

HostArguments = dict[str, object]  # type-state: object_annotation — JSON host arguments


@dataclass
class CompileRecord:
    """What `_engine.compile` was given and asked, as the answers it got: everything a host
    that serves the same gives the engine the same compile offline.

    `files` holds the text of each file read; `absent` the paths a read found missing;
    `lists` each directory listing (the directory as the engine names it, the project
    root being `""`) with the paths it returned, in order; `exists` each existence probe.
    `args` are the host arguments of the last compile, in JSON (`path`, `boards_root`,
    `today`, `default_theme`, `html_policy_ceiling`, `sources`, `cache_root`,
    `source_caches`, `implicit_source`, `zones`, `named`, `markdown_metadata_table`,
    `text`, `anchor`), and `sql` each exchange with the SQL analyzer, request with outcome.
    """

    files: dict[str, str] = field(default_factory=dict)
    absent: set[str] = field(default_factory=set)
    lists: dict[str, list[str]] = field(default_factory=dict)
    exists: dict[str, bool] = field(default_factory=dict)
    args: HostArguments = field(default_factory=dict)
    sql: list[dict[str, Wire]] = field(default_factory=list)


_record: ContextVar[CompileRecord | None] = ContextVar("_compile_record", default=None)


@contextmanager
def recording_compile() -> Generator[CompileRecord]:
    """Record every compile the engine makes inside the block, on any thread the block's
    context is copied to."""
    record = CompileRecord()
    token = _record.set(record)
    try:
        yield record
    finally:
        _record.reset(token)


def _raise_unreadable(path: str, error: OSError) -> None:
    raise error


class _Files:
    """`_engine.compile`'s project reader, over a `Project`. A file in `overrides` is served
    from there instead (an unsaved editor buffer).

    `read` answers `None` only for a file that is not there; any other failure (permissions, I/O,
    text that is not UTF-8) raises, and the engine refuses with `ERR-PROJECT-FILE-UNREADABLE`.
    """

    def __init__(self, project: Project, overrides: dict[str, str]) -> None:
        self.project = project
        self.overrides = overrides

    def read(self, path: str) -> str | None:
        text = self._read(path)
        if (reads := _record.get()) is not None:
            if text is None:
                reads.absent.add(path)
            else:
                reads.files[path] = text
        return text

    def _read(self, path: str) -> str | None:
        if path in self.overrides:
            return self.overrides[path]
        try:
            return self.project.read_text(path)
        except FileNotFoundError:
            return None

    def list(self, dir: str) -> list[str]:
        root = dir or "."  # type-state: silent_fallback — the engine names the root ""
        listed = list(
            self.project.iter_files(root, recursive=False, onerror=_raise_unreadable)
        )
        if (reads := _record.get()) is not None:
            reads.lists[dir] = listed
        return listed

    def exists(self, path: str) -> bool:
        found = self.project.exists(path)
        if (reads := _record.get()) is not None:
            reads.exists[path] = found
        return found


class _Analyzer:
    def __init__(self, registry: Registry) -> None:
        self.registry = registry

    def analyze_all(self, requests: list[Wire]) -> list[Wire]:
        outcomes = sql_analysis.analyze_all(requests, self.registry)
        if (record := _record.get()) is not None:
            for request, outcome in zip(requests, outcomes, strict=True):
                exchange = {
                    "request": {k: v for k, v in request.items() if v is not None},
                    "outcome": outcome,
                }
                if exchange not in record.sql:
                    record.sql.append(exchange)
        return outcomes


def cache_wire(layer: CachePatch | None) -> _engine.CacheLayer:
    """A cache layer as the engine reads it: what the scope sets, `None` where it sets nothing."""
    if layer is None:
        return (None, None, None)
    return (layer.enabled, layer.ttl, layer.prefetch)


def _source_zones(declared: ProjectSourcesConfig) -> dict[str, tuple[str, str | None]]:
    """Each typed source's `(type, authored time zone)`, for the engine's time-zone warnings.

    The engine decides which types run a session in the board's zone, so a declaration with a
    `type` is listed. Its zone is read from the parsed source (templates rendered); a source
    that does not parse has none, and is reported where it is used.
    """
    zones: dict[str, tuple[str, str | None]] = {}
    for name, authored in declared.sources.items():
        kind = authored.get("type")
        if not isinstance(kind, str):
            continue
        try:
            zone = authored_time_zone(parse_source_config(dict(authored)))
        except ValueError:
            zone = None
        zones[name] = (kind, zone)
    return zones


def engine_compile(
    path: ProjectPath | None,
    named: bool = False,
    content: str | None = None,
    project: Project | None = None,
    synthetic_sources: RawSources | None = None,
    sources: ProjectSourcesConfig | None = None,
    anchor: str | None = None,
    markdown_metadata_table: bool = False,
    focus: _engine.Focus | None = None,
) -> _engine.CompiledBoard:
    """*path*'s board compiled in Rust, against the project's declared sources and cache layers.

    The project's `cache:` block is the root of the cache cascade and each source's `cache:` its
    next scope; the engine resolves each query's policy through them.

    *named* is whether the user named the file (a markdown body with a chart fence is then a board).

    *markdown_metadata_table*: a markdown board's front matter is a table above its body.

    *content* is the board's text when the caller holds one the project does not (an unsaved
    editor buffer): the engine reads it for *path* and everything else from the project. `None`
    means no override: the board is read from the project.

    *path* `None` is a board with no project location (as `BoardFile.path` is None): no
    `meta.yml` cascade and no file name in errors; a relative reference resolves from *anchor*, a
    project directory, and is refused as having no project location when there is none. Its text is *content*, and the *project* (whose sources and cache
    layers it compiles against) is then given too, since no path names it. Either missing is a
    `ValueError`; so is a *project* beside a *path*, which names its own.

    *synthetic_sources* are sources registered at run time that no declaration holds (an inspect
    session's `warehouse`); they compile as declared, so the plan carries them. A name the
    project also declares is a `ValueError`.

    *sources* is the registry to compile against when the caller connects to warehouses and holds
    one with its values rendered (an exec env's); `None` compiles against the project's declared
    sources, which hold no rendered value.

    Raises `_engine.CompileError`, its `.diagnostics` the coded findings.
    """
    if path is None:
        if content is None or project is None:
            raise ValueError(
                "a board with no path needs its text (content) and the project (project) "
                "it compiles against"
            )
    elif project is not None:
        raise ValueError("project is for a board with no path; a path names its own")
    else:
        project = path.project
    declared = project.declared_sources if sources is None else sources
    registry = declared.sources
    if synthetic_sources is not None:
        clash = registry.keys() & synthetic_sources.keys()
        if clash:
            raise ValueError(
                f"synthetic sources {sorted(clash)} are also declared by the project"
            )
        registry = {**synthetic_sources, **registry}
    files = _Files(
        project, {} if path is None or content is None else {path.relpath: content}
    )
    relpath = None if path is None else path.relpath
    cache_root = cache_wire(get_project_cache_root(project))
    source_caches = {
        name: cache_wire(source_cache_layer(registry, name, name)) for name in registry
    }
    zones = _source_zones(declared)
    args = {
        "boards_root": ".",
        "today": date.today().isoformat(),
        "default_theme": get_default_theme_name(),
        "html_policy_ceiling": html_policy_pin(),
        "sources": {
            name: json.dumps(declaration) for name, declaration in registry.items()
        },
        "cache_root": cache_root,
        "source_caches": source_caches,
        "implicit_source": declared.implicit_source,
        "zones": zones,
        "named": named,
        "markdown_metadata_table": markdown_metadata_table,
        "text": content if path is None else None,
        "anchor": anchor if path is None else None,
    }
    if (record := _record.get()) is not None:
        record.args = _context_wire(
            registry,
            declared.implicit_source,
            cache_root,
            source_caches,
            zones,
            today=args["today"],
            default_theme=args["default_theme"],
            html_policy_ceiling=args["html_policy_ceiling"],
            named=named,
            markdown_metadata_table=markdown_metadata_table,
        )
    return _engine.compile(
        files,
        relpath,
        **args,
        sql=_Analyzer(dict(registry)),
        focus=focus,
    )


class _MapFiles:
    """`_engine.compile`'s project reader over files held in memory."""

    def __init__(self, files: Mapping[str, str]) -> None:
        self.files = files

    def read(self, path: str, /) -> str | None:
        return self.files.get(path)

    def list(self, dir: str, /) -> list[str]:
        prefix = f"{dir}/" if dir else ""
        return [
            path
            for path in self.files
            if path.startswith(prefix) and "/" not in path.removeprefix(prefix)
        ]

    def exists(self, path: str, /) -> bool:
        return path in self.files


def _standalone_args() -> dict[
    str,
    Any,  # type-state: explicit_any — keyword arguments forwarded to `_engine.compile`
]:
    return {
        "boards_root": ".",
        "today": date.today().isoformat(),
        "default_theme": get_default_theme_name(),
        "html_policy_ceiling": None,
        "sources": {},
        "cache_root": (False, None, False),
        "source_caches": {},
        "implicit_source": None,
        "zones": {},
        "sql": _Analyzer({}),
    }


def engine_compile_standalone(text: str) -> _engine.CompiledBoard:
    """*text* compiled in Rust with no project: no `meta.yml`, no file to resolve, no source or
    cache layer declared (the cache is off), and SQL analyzed with no source's dialect. What a
    host asks of a fragment it builds (a theme under a style, a variable alone), never of a
    board a project owns.

    Raises `_engine.CompileError`, its `.diagnostics` the coded findings.
    """
    return _engine.compile(
        _MapFiles({}), None, text=text, anchor=CHARTS_SUBDIR, **_standalone_args()
    )


def engine_compile_layered(
    path: str, text: str, layers: Mapping[str, str]
) -> _engine.CompiledBoard:
    """*text* compiled in Rust as the board at *path*, standing in for the project's file
    there: its `extends:` chain resolves through *layers* (project path to text), the only other
    files it can read, so no `meta.yml` applies. Declared nothing else, as
    `engine_compile_standalone`.

    Raises `_engine.CompileError`, its `.diagnostics` the coded findings.
    """
    return _engine.compile(
        _MapFiles({**layers, path: text}), path, **_standalone_args()
    )


def engine_check_fragment(
    path: ProjectPath, text: str
) -> list[_engine.CompileDiagnostic]:
    """The engine's findings of *text* read on its own as the board patch at *path* (a
    `meta.yml` or a private partial): its `extends:` chain resolved through the project, as a
    board built over it resolves it."""
    return _engine.check_fragment(
        _Files(path.project, {path.relpath: text}),
        path.relpath,
        text,
        path.is_meta,
        boards_root=".",
        today=date.today().isoformat(),
        default_theme=get_default_theme_name(),
    )


def _layer_wire(layer: _engine.CacheLayer) -> dict[str, bool | str]:
    enabled, ttl, prefetch = layer
    return {
        name: value
        for name, value in (("enabled", enabled), ("ttl", ttl), ("prefetch", prefetch))
        if value is not None
    }


def _context_wire(
    registry: Registry,
    implicit_source: str | None,
    cache_root: _engine.CacheLayer,
    source_caches: dict[str, _engine.CacheLayer],
    zones: dict[str, tuple[str, str | None]],
    *,
    today: str,
    default_theme: str,
    html_policy_ceiling: HtmlPolicy | None,
    named: bool,
    markdown_metadata_table: bool,
) -> HostArguments:
    """What the engine's compile was given, as its `CompileContext` document: a layer the
    scope does not author, a zone without a time zone and an unset ceiling or implicit
    source are missing keys, never null, and each source is its declaration."""
    context: HostArguments = {
        "boards_root": ".",
        "today": today,
        "default_theme": default_theme,
        "sources": json.loads(json.dumps(registry)),
        "cache_root": _layer_wire(cache_root),
        "source_caches": {
            name: _layer_wire(layer) for name, layer in source_caches.items()
        },
        "zones": {
            name: {"adapter_type": kind, **({} if zone is None else {"authored": zone})}
            for name, (kind, zone) in zones.items()
        },
        "named": named,
        "markdown_metadata_table": markdown_metadata_table,
    }
    if html_policy_ceiling is not None:
        context["html_policy_ceiling"] = html_policy_ceiling
    if implicit_source is not None:
        context["implicit_source"] = implicit_source
    return json.loads(json.dumps(context))


_RESTATED_CODES = (WARN_RESTATED_STYLE, WARN_RESTATED_INFERRED, WARN_RESTATED_FORMAT)


def engine_compile_board(
    board: BoardFile,
    project: Project,
    *,
    sources: ProjectSourcesConfig | None = None,
    markdown_metadata_table: bool = False,
    focus: _engine.Focus | None = None,
) -> _engine.CompiledBoard:
    """The engine's compile of *board*, the one every plan and board document is read from.

    Raises ``_engine.CompileError`` when the engine refuses the board."""
    return engine_compile(
        board.path,
        board.named,
        board.content,
        # A board with no location names no project: the caller's is the one it compiles against.
        project if board.path is None else None,
        sources=sources,
        # Where a pathless board's relative references resolve, as the Python compile anchored
        # them: at the boards directory.
        anchor=CHARTS_SUBDIR,
        markdown_metadata_table=markdown_metadata_table,
        focus=focus,
    )


def locate_diagnostics(
    compiled: _engine.CompiledBoard, diagnostics: Iterable[Diagnostic]
) -> None:
    """Fill ``range`` in place on each diagnostic, and each related place, that names a
    ``path`` and has none yet. A path that resolves nowhere leaves it ``None``."""
    for d in diagnostics:
        for target, query, fields in (
            (d, d.query, d.fields),
            *((rel, None, {}) for rel in d.related),
        ):
            if target.range is None and target.path is not None:
                wire = compiled.locate(target.path, query, fields)
                if wire is not None:
                    target.range = SourceRange.model_validate(wire)


def engine_document(board: BoardFile, project: Project) -> Document | None:
    """The board document of *board*, or None when the engine refuses the board.

    For a host drawing chrome around a board whose own render reports the refusal:
    a refused board draws as an error page, so its chrome is the default's."""
    try:
        compiled = engine_compile_board(board, project)
    except _engine.CompileError:
        return None
    return parse_document(compiled.document_json())


def wire_diagnostic(wire: _engine.CompileDiagnostic) -> Diagnostic:
    """An engine finding as the `Diagnostic` `ValidateResult` carries.

    The engine ships `code`, `params` and where the finding sits; the registered template
    words it. An error keeps its `params` as `fields`, bar the foreign `detail` text (what
    `DbtChartsError` does); a warning keeps the params its message does not print.
    """
    code = REGISTRY.get(wire["code"])  # raises KeyError for an unregistered code
    params = wire["params"]
    hint = wire.get("hint")
    if hint is not None:
        # The engine reads no environment, so its docs link is the shipped default.
        hint = hint.replace(DEFAULT_DOCS_SITE_URL, docs_site_url())
    elif code.hint_generator is not None:
        hint = code.hint_generator(**params)
    located = {
        "path": wire.get("path"),
        "range": SourceRange.model_validate(wire["range"]) if "range" in wire else None,
        "related": tuple(RelatedLocation.model_validate(r) for r in wire["related"]),
        "hint": hint,
        "field": wire.get("field"),
    }
    if isinstance(code, ErrorCode):
        # `detail` is foreign text: it rides `Diagnostic.detail`, never `fields`.
        detail = params.get("detail")
        fields = {k: v for k, v in params.items() if k != "detail"}
        error = DbtChartsError.from_code(code, detail=detail, **fields)
        # A code built with a `field_path` param, not located by the engine, still names it.
        located["path"] = located["path"] or error.field_path or None
        if code is ERR_UNRESOLVED_REFERENCE and "context" in fields:
            # `fields` holds the bare place; only the message's `{context}` carries " in ".
            fields["context"] = fields["context"].removeprefix(" in ")
        return Diagnostic.from_code(
            code,
            message=str(error),
            fix=code.fix_template,
            query=fields.get("query_name"),
            fields=fields,
            detail=detail,
            **located,
        )
    if not isinstance(code, WarningCode):
        raise TypeError(
            f"engine reported a code that is neither error nor warning: {wire['code']}"
        )
    # A warning's `fields` are the params its message does not print, except a restated-key
    # warning, whose `value`, `source` and `why` the CLI prints from them.
    printed = {
        name for _, name, _, _ in Formatter().parse(code.message_template) if name
    }
    restated = code in _RESTATED_CODES
    return Diagnostic.from_code(
        code,
        message=code.message_template.format(**params),
        fix=code.fix_template.format(**params),
        query=params.get("query_name"),
        # The chart a per-chart `warnings_ignore` is matched against.
        chart=params.get("chart_id"),
        fields={
            k: v
            for k, v in params.items()
            if (k not in printed or (restated and k != "path"))
        },
        **located,
    )


def refusal_diagnostics(
    refusal: _engine.CompileError, relpath: str | None = None
) -> list[Diagnostic]:
    """The engine's coded refusals as diagnostics (never empty: an uncoded one is a bug),
    located in the board *relpath* when given."""
    if not refusal.diagnostics:
        raise ValueError(f"engine refused without a coded diagnostic: {refusal}")
    found = [wire_diagnostic(wire) for wire in refusal.diagnostics]
    if relpath is None:
        return found
    return [diagnostic.model_copy(update={"file": relpath}) for diagnostic in found]


class QueryFact(TypedDict):
    name: str
    sql: str | None


class ChartFact(TypedDict):
    id: str
    #: Empty when the chart has no `title:`.
    title: str
    query: str | None


class EngineIndex(TypedDict):
    """`CompiledBoard.index_json()`: the wire shape of the engine's board index."""

    version: int
    public_ids: dict[str, str]
    declared_below: list[str]
    title: str | None
    notes: str | None
    tags: list[str]
    queries: list[QueryFact]
    charts: list[ChartFact]
    #: Every file the compile read, the board's own among them.
    files: list[str]


_INDEX_VERSION = 1


def engine_index(path: ProjectPath) -> EngineIndex | None:
    """The board's index, or None when the engine does not read it: a markdown board
    (the engine reads YAML), a board that does not fold, or a project whose
    `dbt_charts.yml` sources do not load (listing and search report that file's
    error themselves and still name every board).

    The index stops before the SQL seam, the style and the lints, so a board whose SQL
    does not parse is indexed; `engine_compile` is what refuses it.
    """
    if path.is_markdown:
        return None
    project = path.project
    try:
        declared = project.declared_sources
    except CompilationError:
        return None
    try:
        raw = _engine.index(
            _Files(project, {}),
            path.relpath,
            boards_root=".",
            today=date.today().isoformat(),
            sources=list(declared.sources),
            implicit_source=declared.implicit_source,
        )
    except _engine.CompileError:
        return None
    index: EngineIndex = json.loads(raw)
    if index["version"] != _INDEX_VERSION:
        raise ValueError(
            f"engine index version {index['version']} is not {_INDEX_VERSION}"
        )
    return index
