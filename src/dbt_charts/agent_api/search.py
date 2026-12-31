"""Typed search verb for the agent API."""

from __future__ import annotations

import re
from collections.abc import Callable, Collection
from dataclasses import dataclass, field
from typing import TYPE_CHECKING, Final, Literal, NamedTuple

from pydantic import BaseModel, ConfigDict, Field, field_validator, model_validator

from dbt_charts.agent_api.board_units import (
    MAX_LINES,
    BoardReads,
    Card,
    CardKey,
    LineHit,
    board_units,
    build_cards,
    card_keys,
    has_query_sql,
    read_board,
)
from dbt_charts.agent_api.paging import (
    DEFAULT_PAGE_LIMIT,
    MAX_PAGE_LIMIT,
    cursor_offset,
    paginate,
)
from dbt_charts.core.diagnostics import Diagnostic
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.codes import ERR_TOOL_ARGUMENTS_INVALID
from dbt_charts.core.errors import CompilationError

if TYPE_CHECKING:
    from dbt_charts.core.config import ProjectSourcesConfig

from dbt_charts.core.project import (
    ALL_FILES_GLOB,
    CHARTS_SUBDIR,
    PROJECT_CONFIG_NAME,
    BoardLabel,
    Project,
    assert_relpath,
    board_label,
    board_roots,
    board_slug,
    glob_to_regex,
    parse_board_content,
    read_board_content,
    read_board_label,
    read_board_text,
)

# A keyword board search returns this many hits unless `limit` says otherwise,
# and never more than the maximum: each hit carries SQL.
DEFAULT_KEYWORD_HITS = 3
MAX_KEYWORD_HITS = 8

# Boards whose text is parsed, to learn whether they have a SQL card and which.
MAX_PARSED_BOARDS = 25
MAX_CARDS_PER_HIT = 2

# dbt model files a keyword board search also returns, and lines each carries.
MAX_MODEL_HITS = 5
MAX_MODEL_LINES = 3

# Query words too common to tell boards apart: "by" is in every GROUP BY. A query
# made only of these keeps them, so it still searches.
_STOPWORDS: Final = frozenset(
    [
        "a",
        "an",
        "and",
        "are",
        "as",
        "at",
        "by",
        "for",
        "from",
        "how",
        "in",
        "is",
        "many",
        "me",
        "much",
        "of",
        "on",
        "or",
        "per",
        "show",
        "the",
        "to",
        "vs",
        "what",
        "which",
        "with",
    ]
)

# Longest notes a hit carries. A hit is for picking a board, not reading one.
MAX_SUMMARY_CHARS = 140

# Longest matching line a file hit carries; a minified one-liner is not a hit.
MAX_HIT_TEXT_CHARS = 240

# What each non-board kind searches, as project-relative globs. Models are
# dbt's default ``models/`` tree; ``all`` is every file the project holds.
_KIND_GLOBS: dict[str, tuple[str, ...]] = {
    "meta": (f"{CHARTS_SUBDIR}/**/meta.yml", f"{CHARTS_SUBDIR}/**/meta.yaml"),
    "models": ("models/**/*.sql", "models/**/*.yml", "models/**/*.yaml"),
    "config": (PROJECT_CONFIG_NAME, "dbt_project.yml"),
    "all": (ALL_FILES_GLOB,),
}

# A host's access model: the subset of these project-relative files its caller
# may see.
PathVisibility = Callable[[list[str]], Collection[str]]


# Maintainer paths that must not appear in agent-facing search summaries.
_INTERNAL_REF_RE = re.compile(r"\s*;?\s*see\s+ai_notes/\S+", re.IGNORECASE)


def _agent_safe_summary(notes: str) -> str:
    """Strip maintainer-only references from board notes."""
    return _INTERNAL_REF_RE.sub("", notes).strip()


def brief(notes: str) -> str:
    """Notes as a hit prints them: maintainer references gone, one short run."""
    notes = _agent_safe_summary(notes)
    if len(notes) <= MAX_SUMMARY_CHARS:
        return notes
    return notes[: MAX_SUMMARY_CHARS - 1].rstrip() + "…"


class SearchFilesArgs(BaseModel):
    """Search the project's files: its boards by default, or its folder defaults (`meta.yml`), dbt models, and config. `kind` picks what is searched: `boards` (the default; YAML and markdown boards), `meta` (every `meta.yml`, the folder defaults and themes), `models` (the dbt project's `.sql` and `.yml` model files, where a table's columns are described), `config` (`dbt_charts.yml` and `dbt_project.yml`), or `all` (every file). For `boards`, `text` is a keyword query and omitting it lists every board you can access in path order. A keyword search is a grep over the boards' text and paths: nothing is compiled or stored. It returns 3 hits by default and never more than 8, whatever `limit` asks. Each board that mentions a query word (stopwords like "by" are dropped) is one hit with `matched_words` and `match_count`; boards with SQL for the words come first. A hit's `cards` are the queries whose SQL the words matched, each with its chart `title` and `notes`, the `query` name, its `sql` as written, `builds_on` (the queries it references through `{{ queries.<name> }}`, each with its `name` and `sql`) and the matching `lines`. When a card's SQL is cut it has `sql_chars`, the full length, and describe_board(query=<name>) returns it whole. A board with no SQL has no cards, only matching `lines`, and `imports_queries: true` when it takes its queries from another file. A board whose cards repeat a better hit's is left out, and its `board_path` goes in that hit's `also_in`. The result also carries `models`: the dbt model files (`models/**/*.sql`, `.yml`) that mention the words, best first, each with `file_path`, `matched_words` and matching `lines`. A board hit has title, notes, and two path forms named for the coordinate system they resolve in: board_path (relative to charts/; a package board's carries a `<pkg>/` namespace prefix) for render_board(path=board_path, chart=<chart id>, ...) and describe_board, and file_path (relative to the project root) for read_file. Reuse the matching field's value unchanged; do not convert between the two. For every other kind, `text` is a case-insensitive substring and the result is the matching lines (`file_path`, `line`, `text`); omit it to list the files. `path` is a glob over project-relative paths (`*` within a folder, `**` across folders) that narrows any kind. All results page with `cursor`/`next`. Use to find existing boards and reuse validated query patterns before creating new ones, and to read a project's conventions with read_file."""

    model_config = ConfigDict(extra="forbid")

    kind: Literal["boards", "meta", "models", "config", "all"] = Field(
        default="boards",
        description=(
            "What to search: boards (default), meta (meta.yml folder defaults), "
            "models (dbt model .sql/.yml files), config (dbt_charts.yml, "
            "dbt_project.yml), or all (every file)."
        ),
    )
    path: str | None = Field(
        default=None,
        description=(
            "Glob over project-relative paths, e.g. 'charts/finance/**'. "
            "Narrows the kind; omit to search all of it."
        ),
    )
    text: str | None = Field(
        default=None,
        description=(
            "boards: keywords to find in the board files. Other kinds: a "
            "case-insensitive substring to find in file contents. Omit (or pass "
            "an empty string) to list instead of searching."
        ),
    )
    tags: list[str] | None = Field(
        default=None,
        description="boards only: filter to boards with ALL of these tags",
    )
    limit: int | None = Field(
        default=None,
        description=(
            f"Maximum results to return (default {DEFAULT_PAGE_LIMIT}, "
            f"max {MAX_PAGE_LIMIT}); a keyword board search defaults to "
            f"{DEFAULT_KEYWORD_HITS} and stops at {MAX_KEYWORD_HITS}"
        ),
    )
    cursor: str | None = Field(
        default=None,
        description=(
            "Pass the previous result's `next` value, unchanged, to get the "
            "following page."
        ),
    )

    @field_validator("cursor")
    @classmethod
    def _cursor_is_a_next_value(cls, cursor: str | None) -> str | None:
        cursor_offset(cursor)
        return cursor

    @field_validator("path")
    @classmethod
    def _path_stays_in_the_project(cls, path: str | None) -> str | None:
        if path is not None:
            assert_relpath(path)
        return path

    @model_validator(mode="after")
    def _tags_belong_to_boards(self) -> SearchFilesArgs:
        if self.tags and self.kind != "boards":
            raise ValueError("tags only apply to kind 'boards'")
        return self


class BoardListing(BaseModel):
    """What a listing prints for a board: enough to pick one."""

    model_config = ConfigDict(frozen=True)

    title: str
    summary: str
    board_path: str = Field(
        description=(
            "Path relative to charts/ for a host board. A package board's "
            "path carries a `<pkg>/` namespace prefix (dbt_packages/pkg_a/"
            'charts/overview.yml -> "pkg_a/overview.yml") since that prefix '
            "is required for render_board(path=...) to resolve a package "
            "board. Pass unchanged to render_board(path=...)."
        )
    )
    file_path: str = Field(
        description=(
            "Path relative to the project root (charts/ prefix kept). Pass "
            "unchanged to read_file/write_file/apply_patch."
        )
    )


class BoardMatch(BoardListing):
    """A keyword hit: a listing entry plus the SQL cards or lines that matched."""

    matched_words: list[str] = Field(
        description="The query words the board's text or path mentions, in query order."
    )
    match_count: int = Field(
        description="How many lines mention a query word; 0 when only the path does."
    )
    cards: list[Card] | None = Field(
        default=None,
        description=f"Up to {MAX_CARDS_PER_HIT} queries with SQL that the words hit.",
    )
    lines: list[LineHit] | None = Field(
        default=None,
        description=f"The first {MAX_LINES} matching lines of a hit without cards.",
    )
    also_in: list[str] | None = Field(
        default=None,
        description="`board_path` of the boards with the same cards, left out.",
    )
    imports_queries: bool | None = Field(
        default=None,
        description="Set on a hit without cards that takes queries from another file.",
    )


class FileEntry(BaseModel):
    """A file a non-board search listed."""

    model_config = ConfigDict(frozen=True)

    file_path: str = Field(
        description="Path relative to the project root. Pass unchanged to read_file."
    )


class FileHit(FileEntry):
    """A line of a file that matched ``text``."""

    line: int = Field(description="1-based line number.")
    text: str = Field(description="The matching line.")


class SourceEntry(BaseModel):
    """A source a query may name: its SQL dialect, or its ``type`` when the
    warehouse is only knowable at execute (file sources, ``dbt_profile``).
    ``default`` marks the one source SQL that names none runs on."""

    model_config = ConfigDict(frozen=True)

    name: str
    dialect: str | None = None
    type: str | None = None
    default: bool | None = None

    @model_validator(mode="after")
    def _one_of_dialect_or_type(self) -> SourceEntry:
        if (self.dialect is None) == (self.type is None):
            raise ValueError("a source entry carries exactly one of dialect or type")
        return self


def source_entries(config: ProjectSourcesConfig) -> list[SourceEntry]:
    # Deferred: naming a dialect reads the execution config, and `dct search`
    # prints no sources.
    from dbt_charts.core.query.sql_guard import dialect_for_source

    entries: list[SourceEntry] = []
    for name in sorted(config.sources):
        dialect = dialect_for_source(name, config.sources)
        entries.append(
            SourceEntry(
                name=name,
                dialect=dialect,
                type=None if dialect is not None else config.sources[name]["type"],
                default=True if name == config.implicit_source else None,
            )
        )
    return entries


class ModelHit(BaseModel):
    """A dbt model file that mentions query words."""

    model_config = ConfigDict(frozen=True)

    file_path: str
    matched_words: list[str]
    lines: list[LineHit]


class SearchResult(BaseModel):
    model_config = ConfigDict(frozen=True)

    success: bool
    errors: list[Diagnostic]
    results: list[BoardMatch | BoardListing | FileHit | FileEntry]
    sources: list[SourceEntry] | None = Field(
        description="The sources this project's SQL may name, for execute_sql; "
        "null when the project's `sources:` failed to load (the reason is in errors) "
        "or the caller did not ask for them."
    )
    next: str | None = Field(
        default=None,
        description="Cursor for the next page; absent on the last page.",
    )
    models: list[ModelHit] | None = Field(
        default=None,
        description="A keyword board search: dbt model files that mention the words.",
    )


def is_keyword_board_search(kind: str, text: str | None) -> bool:
    return kind == "boards" and bool(text and text.strip())


def unsearchable_text_errors(kind: str, text: str | None) -> list[Diagnostic]:
    """The diagnostic for a keyword board search whose text has no searchable word."""
    if not is_keyword_board_search(kind, text) or query_words(text or ""):
        return []
    return [
        DbtChartsError.from_code(
            ERR_TOOL_ARGUMENTS_INVALID,
            message="search_files: text has no searchable words (letters a-z or digits)",
        ).to_diagnostic()
    ]


def search_limit(kind: str, text: str | None, limit: int | None) -> int:
    """Hits one page of this search holds: ``limit`` clamped to what the search
    allows. A keyword board search is capped at ``MAX_KEYWORD_HITS`` and defaults
    to ``DEFAULT_KEYWORD_HITS``; every other search pages normally."""
    if is_keyword_board_search(kind, text):
        wanted = DEFAULT_KEYWORD_HITS if limit is None else limit
        return max(0, min(wanted, MAX_KEYWORD_HITS))
    return max(0, min(DEFAULT_PAGE_LIMIT if limit is None else limit, MAX_PAGE_LIMIT))


def search_files(
    project: Project,
    *,
    kind: str = "boards",
    path: str | None = None,
    text: str | None = None,
    tags: list[str] | None = None,
    limit: int | None = None,
    cursor: str | None = None,
    with_sources: bool = True,
) -> SearchResult:
    """Search a project's boards, or its meta/model/config/other files.

    See ``SearchFilesArgs`` for what each ``kind`` searches. Pages of ``limit``
    (see ``search_limit``) resume at ``cursor``. Hosts with a per-principal access
    model must not truncate before filtering — see ``search_file_hits``.
    ``with_sources`` False leaves ``sources`` null for a caller that prints none.
    """
    limit = search_limit(kind, text, limit)
    errors = unsearchable_text_errors(kind, text)
    sources: list[SourceEntry] | None = None
    if with_sources:
        try:
            sources = source_entries(project.declared_sources)
        except CompilationError as e:
            # Searching never needed the sources, and `kind: config` is how an
            # agent finds the broken file, so report it rather than fail.
            errors.append(e.to_diagnostic(file=PROJECT_CONFIG_NAME))
    if limit == 0:
        return SearchResult(success=True, errors=errors, results=[], sources=sources)
    hits = search_file_hits(
        project,
        kind=kind,
        path=path,
        text=text,
        tags=tags,
        cards_for=cursor_offset(cursor) + limit,
    )
    page, next_cursor = paginate(hits, limit=limit, cursor=cursor)
    return SearchResult(
        success=True,
        errors=errors,
        results=page,
        next=next_cursor,
        sources=sources,
        models=(
            search_models_hits(text or "", project)
            if is_keyword_board_search(kind, text)
            else None
        ),
    )


def search_file_hits(
    project: Project,
    *,
    kind: str = "boards",
    path: str | None = None,
    text: str | None = None,
    tags: list[str] | None = None,
    visible: PathVisibility | None = None,
    cards_for: int = MAX_PARSED_BOARDS,
    extra_board_root: str | None = None,
) -> list[BoardMatch | BoardListing | FileHit | FileEntry]:
    """Every hit for the search, in result order, unlimited.

    ``visible`` is the host's access model, applied to the candidate files
    before any cut, so a caller who cannot see the top hits still gets the next
    ones rather than a false empty result. ``cards_for`` is how many leading board
    hits get their cards built: the caller's page end. ``extra_board_root`` is
    ``search_boards_hits``'s, for ``kind`` ``boards`` only.
    """
    if path is not None:
        in_scope = glob_to_regex(path)
        host_visible = visible

        def visible_in_scope(paths: list[str]) -> Collection[str]:
            scoped = [p for p in paths if in_scope.match(p)]
            return scoped if host_visible is None else host_visible(scoped)

        visible = visible_in_scope

    if kind == "boards":
        return list(
            search_boards_hits(
                text or "",
                project,
                tags=tags,
                visible=visible,
                cards_for=cards_for,
                extra_root=extra_board_root,
            )
        )
    if kind not in _KIND_GLOBS:
        raise ValueError(
            f"unknown kind {kind!r}: one of boards, {', '.join(_KIND_GLOBS)}"
        )
    globs = _KIND_GLOBS[kind]
    if text is None or not text.strip():
        listed = sorted({pf.relpath for g in globs for pf in project.files.glob(g)})
        kept = _keep_visible(listed, visible)
        return [FileEntry(file_path=p) for p in listed if p in kept]
    lines = [
        hit for g in globs for hit in project.files.grep(text, glob=g, ignore_case=True)
    ]
    kept = _keep_visible(sorted({hit.relpath for hit in lines}), visible)
    return [
        FileHit(file_path=hit.relpath, line=hit.line_number, text=_clip(hit.line))
        for hit in sorted(lines, key=lambda h: (h.relpath, h.line_number))
        if hit.relpath in kept
    ]


def _clip(line: str) -> str:
    line = line.rstrip()
    if len(line) <= MAX_HIT_TEXT_CHARS:
        return line
    return line[: MAX_HIT_TEXT_CHARS - 1].rstrip() + "…"


def tokenize(text: str) -> list[str]:
    """The distinct lowercase words of *text*, in the order they first appear."""
    return list(dict.fromkeys(re.findall(r"[a-z0-9]+", text.lower())))


def query_words(query: str) -> list[str]:
    """The words a keyword search greps for: the query's distinct tokens without
    stopwords (all of them when it is only stopwords)."""
    tokens = tokenize(query)
    return [w for w in tokens if w not in _STOPWORDS] or tokens


def phrase_patterns(query: str) -> list[re.Pattern[str]]:
    """One pattern per adjacent pair of words in *query* as typed, neither a
    stopword: the pair joined by a space, underscore or hyphen."""
    tokens = re.findall(r"[a-z0-9]+", query.lower())
    return [
        re.compile(f"{re.escape(a)}[ _-]{re.escape(b)}")
        for a, b in zip(tokens, tokens[1:], strict=False)
        if a not in _STOPWORDS and b not in _STOPWORDS
    ]


def search_models_hits(
    query: str, project: Project, visible: PathVisibility | None = None
) -> list[ModelHit]:
    """The dbt model files mentioning the query words, best first (distinct words,
    then matching lines): one multi-term grep over the models tree."""
    words = query_words(query)
    lines_of: dict[str, dict[int, str]] = {}
    words_of: dict[str, set[str]] = {}
    for g in _KIND_GLOBS["models"]:
        for hit in project.files.grep_terms(words, glob=g, ignore_case=True):
            lines_of.setdefault(hit.relpath, {})[hit.line_number] = hit.line
            words_of.setdefault(hit.relpath, set()).update(hit.terms)
    kept = _keep_visible(sorted(lines_of), visible)
    ranked = sorted(kept, key=lambda f: (-len(words_of[f]), -len(lines_of[f]), f))
    return [
        ModelHit(
            file_path=relpath,
            matched_words=[w for w in words if w in words_of[relpath]],
            lines=[
                LineHit(line=n, text=_clip(t))
                for n, t in sorted(lines_of[relpath].items())[:MAX_MODEL_LINES]
            ],
        )
        for relpath in ranked[:MAX_MODEL_HITS]
    ]


def _keep_visible(paths: list[str], visible: PathVisibility | None) -> set[str]:
    return set(paths) if visible is None else set(visible(paths))


def board_rank(
    title: str, file_path: str, matched: int, match_count: int, words: list[str]
) -> tuple[int, int, int]:
    """Sort key of a hit, best first, from what the grep and the labels hold:
    distinct query words mentioned (*matched*), then words in its title or slug,
    then matching lines. Callers put what else they know ahead of it."""
    named = set(tokenize(f"{title} {board_slug(file_path)}"))
    return (-matched, -sum(word in named for word in words), -match_count)


@dataclass
class _Found:
    """What the grep and the path test found in one board file."""

    #: Line number -> the line and the query words it holds.
    lines: dict[int, tuple[str, set[str]]] = field(default_factory=dict)
    mentioned: set[str] = field(default_factory=set)


class _Board(NamedTuple):
    """A board the grep matched, before any of its text is parsed."""

    label: BoardLabel
    found: _Found
    phrased: frozenset[int]


def search_boards_hits(
    query: str,
    project: Project,
    *,
    tags: list[str] | None = None,
    visible: PathVisibility | None = None,
    cards_for: int = MAX_PARSED_BOARDS,
    extra_root: str | None = None,
) -> list[BoardMatch | BoardListing]:
    """Every board matching ``query``, best first, unlimited; an empty ``query`` lists
    every board in path order. Cards are built for the first ``cards_for`` hits only.

    A host with an access model passes ``visible``, which narrows the boards before
    any hit is built, so truncating to a page afterward never under-fills it.

    ``extra_root`` is a folder under a board root that a host keeps out of the
    project's own board walk, which this search takes in as well. Its boards are
    labeled from their text.
    """
    query_stripped = query.strip()
    words = query_words(query_stripped)
    if query_stripped and not words:
        return []
    required_tags = {t.lower() for t in tags or []}
    labels = project.board_labels()
    labeled = {label.file_path for label in labels}
    extra_files = (
        []
        if extra_root is None
        else [
            pf.relpath
            for pf in project.iter_boards(under=extra_root)
            if not pf.is_meta and pf.relpath not in labeled
        ]
    )

    if not query_stripped:
        kept = _keep_visible(
            [*(label.file_path for label in labels), *extra_files], visible
        )
        labels = sorted(
            [
                *labels,
                *(read_board_label(project.path(p)) for p in extra_files if p in kept),
            ],
            key=lambda label: label.file_path,
        )
        return [
            BoardListing(
                title=label.title,
                summary=brief(label.notes),
                board_path=label.board_path,
                file_path=label.file_path,
            )
            for label in labels
            if label.file_path in kept and required_tags.issubset(label.tags)
        ]

    board_files = _keep_visible(
        [
            *(pf.relpath for pf in project.iter_boards() if not pf.is_meta),
            *extra_files,
        ],
        visible,
    )
    found: dict[str, _Found] = {}
    extra = set(extra_files)
    roots = [root.relpath for root in board_roots(project)]
    for root in roots if extra_root is None else [*roots, extra_root]:
        for hit in project.files.grep_terms(
            words, glob=f"{root}/**/*", ignore_case=True
        ):
            # An extra board's lines come from the extra root's grep alone: a
            # project root's walk can hold another copy of the file.
            if hit.relpath in board_files and not (
                hit.relpath in extra and root != extra_root
            ):
                board_found = found.setdefault(hit.relpath, _Found())
                board_found.lines[hit.line_number] = (hit.line, set(hit.terms))
                board_found.mentioned.update(hit.terms)
    for word in words:
        for relpath in board_files:
            if word in board_slug(relpath).lower():
                found.setdefault(relpath, _Found()).mentioned.add(word)

    # A host that stores labels may hold only some boards' (those under `charts/`);
    # a matched board it lacks is labeled from its text.
    label_of = {label.file_path: label for label in labels}
    phrases = phrase_patterns(query_stripped)
    matched: dict[str, _Board] = {}
    for relpath, board_found in found.items():
        label = label_of.get(relpath)
        if label is None:
            board_file = project.path(relpath)
            label = board_label(board_file, read_board_text(board_file))
        if required_tags.issubset(label.tags):
            phrased = frozenset(
                n
                for n, (line, _held) in board_found.lines.items()
                if any(p.search(line.lower()) for p in phrases)
            )
            matched[relpath] = _Board(label, board_found, phrased)

    def rank(relpath: str) -> tuple[int, int, int, int, str]:
        board = matched[relpath]
        return (
            -len(board.phrased),
            *board_rank(
                board.label.title,
                relpath,
                len(board.found.mentioned),
                len(board.found.lines),
                words,
            ),
            relpath,
        )

    def board_hit(
        relpath: str,
        *,
        cards: list[Card] | None = None,
        lines: list[LineHit] | None = None,
        also_in: list[str] | None = None,
        imports_queries: bool | None = None,
    ) -> BoardMatch:
        board = matched[relpath]
        return BoardMatch(
            title=board.label.title,
            summary=brief(board.label.notes),
            board_path=board.label.board_path,
            file_path=relpath,
            matched_words=[w for w in words if w in board.found.mentioned],
            match_count=len(board.found.lines),
            cards=cards,
            lines=lines,
            also_in=also_in,
            imports_queries=imports_queries,
        )

    def first_lines(relpath: str) -> list[LineHit]:
        shown = sorted(matched[relpath].found.lines.items())[:MAX_LINES]
        return [LineHit(line=n, text=_clip(line)) for n, (line, _held) in shown]

    ordered = sorted(matched, key=rank)
    # The boards with a SQL card, best first, each with its card keys and reads and
    # the boards whose cards repeat its own; then the parsed boards without one.
    with_cards: list[tuple[str, list[CardKey], BoardReads, list[str]]] = []
    without_cards: list[BoardMatch] = []
    seen: dict[tuple[bool, frozenset[tuple[str, str]]], int] = {}
    for relpath in ordered[:MAX_PARSED_BOARDS]:
        board_file = project.path(relpath)
        content = read_board_content(board_file)
        reads = read_board(parse_board_content(board_file, content).board)
        keys = (
            card_keys(
                reads,
                board_units(reads, content),
                matched[relpath].found.lines,
                matched[relpath].phrased,
                max_cards=MAX_CARDS_PER_HIT,
            )
            if has_query_sql(reads) and not board_file.is_markdown
            else []
        )
        if not keys:
            without_cards.append(
                board_hit(
                    relpath,
                    lines=first_lines(relpath),
                    imports_queries=reads.imports or None,
                )
            )
            continue
        # An extra board and a project board never fold into one another.
        signature = (relpath in extra, frozenset((k.query, k.sql) for k in keys))
        if signature in seen:
            with_cards[seen[signature]][3].append(matched[relpath].label.board_path)
        else:
            seen[signature] = len(with_cards)
            with_cards.append((relpath, keys, reads, []))

    carded = [
        board_hit(
            relpath,
            cards=build_cards(reads, keys),
            also_in=also_in or None,
        )
        if index < cards_for
        else board_hit(relpath, lines=first_lines(relpath))
        for index, (relpath, keys, reads, also_in) in enumerate(with_cards)
    ]
    unparsed = [board_hit(r, lines=first_lines(r)) for r in ordered[MAX_PARSED_BOARDS:]]
    return [*carded, *without_cards, *unparsed]
