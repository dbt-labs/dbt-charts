"""The one resolver for authored relative file refs, and the reader of what a
cross-file ref points at.

Every call site passes the directory its ref is anchored at; this module owns
the escape rule, the existence check, the per-kind suffix rule, and the error.
"""

from __future__ import annotations

from collections.abc import Sequence
from pathlib import PurePosixPath
from typing import TYPE_CHECKING, Literal

from dbt_charts.core.diagnostics.codes_compile import (
    ERR_FILE_SOURCE_AMBIGUOUS,
    ERR_QUERY_REF_INVALID,
)
from dbt_charts.core.errors import CompilationError, ReferenceError
from dbt_charts.core.utils import IMAGE_SUFFIXES

if TYPE_CHECKING:
    from dbt_charts.core.project import ProjectDirectory, ProjectPath


# Inline `source: data/x.csv` suffix → file-source type.
INLINE_FILE_SOURCE_SUFFIXES: dict[str, str] = {
    ".csv": "csv",
    ".json": "json",
    ".parquet": "parquet",
}
# Database files are `sources:` entries, never inline file sources.
_DATABASE_FILE_SOURCE_TYPES: dict[str, str] = {
    ".duckdb": "duckdb",
    ".db": "sqlite",
    ".sqlite": "sqlite",
    ".sqlite3": "sqlite",
}


def _anchor(
    ref: str, anchor: ProjectDirectory | None, ref_path: Sequence[str]
) -> ProjectDirectory:
    if anchor is None:
        raise ReferenceError(ref, "a board with no project location", ref_path)
    return anchor


def _join(
    ref: str, file_ref: str, anchor: ProjectDirectory, ref_path: Sequence[str]
) -> ProjectPath:
    try:
        return anchor / file_ref
    except ValueError as e:
        raise ReferenceError(ref, f"{anchor.relpath!r} — {e}", ref_path) from e


def split_external_query_ref(query_ref: str) -> tuple[str, str]:
    """`path/to/file.yml#query_name` → `("path/to/file.yml", "query_name")`.

    The grammar only — which directory the file part is anchored at is the
    caller's business, and the two resolvers deliberately disagree about it
    (`resolve_external_query` in `normalize/queries.py` anchors at the compiling board's
    `base_dir`; the cross-board chart-import walk in `compiler.py` anchors at
    the *source* board's own directory). The parse itself must not diverge with
    them, or the same authored string resolves for a local chart and errors
    for an imported one.
    """
    file_part, _, query_name = query_ref.partition("#")
    if not file_part or not query_name:
        raise CompilationError.from_code(ERR_QUERY_REF_INVALID, ref=query_ref)
    return file_part, query_name


RefKind = Literal["file", "query_file", "queries", "charts", "variables"]


def resolve_ref(
    ref: str,
    anchor: ProjectDirectory | None,
    kind: RefKind,
    *,
    ref_path: Sequence[str] = (),
) -> ProjectPath:
    """Resolve an authored file ref against *anchor*; the file must exist.

    ``"file"`` (layout import, ``extends:`` path) is used as written.
    ``"query_file"`` is a ``file.yml#q`` ref: the file part precedes ``#``. A
    section kind is a dotted ``x.<section>.<name>`` ref: the file part precedes
    the last ``.<section>.``, with ``.yml`` appended when unsuffixed. *ref_path*
    gives the ``ReferenceError`` a diagnostic range.
    """
    directory = _anchor(ref, anchor, ref_path)
    file_ref = ref
    if kind == "query_file":
        file_ref = split_external_query_ref(ref)[0]
    elif kind != "file":
        file_ref = ref.rsplit(f".{kind}.", 1)[0]
        if not file_ref.endswith((".yml", ".yaml")):
            file_ref = f"{file_ref}.yml"
    path = _join(ref, file_ref, directory, ref_path)
    if not path.exists():
        raise ReferenceError(
            ref, f"{directory.relpath!r} — {path.relpath!r} does not exist", ref_path
        )
    return path


def _anchored_file(
    ref: str, directory: ProjectDirectory, query_name: str
) -> ProjectPath:
    """The file *ref* names from *directory* or the project root.

    Both existing is ``ERR-FILE-SOURCE-AMBIGUOUS``, never a silent pick; neither
    returns the *directory* candidate.
    """
    # Keyed by relpath: from the root both anchors are one candidate. An anchor
    # the ref escapes is absent; only both failing is the author's error.
    candidates: dict[str, tuple[str, ProjectPath]] = {}
    escape: ReferenceError | None = None
    for label, candidate_dir in (
        ("board directory", directory),
        ("project root", directory.project.directory()),
    ):
        try:
            candidate = _join(ref, ref, candidate_dir, ())
        except ReferenceError as e:
            escape = e
            continue
        candidates.setdefault(candidate.relpath, (label, candidate))
    if escape is not None and not candidates:
        raise escape
    existing = [(label, p) for label, p in candidates.values() if p.exists()]
    if len(existing) > 1:
        found = " and ".join(f"{p.relpath!r} ({label})" for label, p in existing)
        raise CompilationError.from_code(
            ERR_FILE_SOURCE_AMBIGUOUS, query_name=query_name, ref=ref, candidates=found
        )
    return existing[0][1] if existing else next(iter(candidates.values()))[1]


def resolve_file_source(
    ref: str,
    anchor: ProjectDirectory | None,  # type-state: optional — a board with no project
    query_name: str,
) -> tuple[ProjectPath, str]:
    """Resolve an inline ``source: data/x.csv`` to its file and source type.

    Tried against *anchor* and the project root, so ``data/x.csv`` works from
    any depth while ``../data/x.csv`` keeps working. A missing file returns the
    *anchor* candidate, for execute to report per chart.
    """
    directory = _anchor(ref, anchor, ())
    suffix = PurePosixPath(ref).suffix.lower()
    file_type = INLINE_FILE_SOURCE_SUFFIXES.get(suffix)
    if file_type is None:
        if (kind := _DATABASE_FILE_SOURCE_TYPES.get(suffix)) is not None:
            name = PurePosixPath(ref).stem
            path = _anchored_file(ref, directory, query_name).relpath
            raise ReferenceError(
                ref,
                f"query {query_name!r} — {ref} is a database file, not a file "
                f"source: declare it under `sources:` in dbt_charts.yml "
                f"({name}: {{type: {kind}, path: {path}}}) "
                f"and write `{name}` as the source",
            )
        raise ReferenceError(
            ref,
            f"query {query_name!r} — an inline file source needs one of "
            f"{sorted(INLINE_FILE_SOURCE_SUFFIXES)}",
        )
    return _anchored_file(ref, directory, query_name), file_type


# "//host/a.png" names a remote origin even though it carries no scheme.
_NOT_PROJECT_IMAGES = ("http://", "https://", "//", "data:")


def is_local_image(ref: str) -> bool:
    """Whether image destination *ref* names a project file, rather than a
    remote URL (``http(s)://``, ``//host``) or an inline ``data:`` URI."""
    return not ref.lower().startswith(_NOT_PROJECT_IMAGES)


def _charts_directory(directory: ProjectDirectory) -> ProjectDirectory:
    from dbt_charts.core.project import CHARTS_SUBDIR

    return directory.project.directory(CHARTS_SUBDIR)


def image_path(ref: str, written_in: ProjectDirectory | None) -> ProjectPath:
    """The file a markdown image path (``![](img/x.png)``) names, whether or not
    it exists; the path must carry an ``IMAGE_SUFFIXES`` suffix.

    A relative path resolves against *written_in*; a leading ``/`` roots it at
    ``charts/``, the directory every host serves.
    """
    directory = _anchor(ref, written_in, ())
    if PurePosixPath(ref).suffix.lower() not in IMAGE_SUFFIXES:
        raise ReferenceError(
            ref,
            f"{directory.relpath!r} — unsupported image suffix; use one of "
            f"{sorted(IMAGE_SUFFIXES)}",
        )
    if ref.startswith("/"):
        return _join(ref, ref[1:], _charts_directory(directory), ())
    return _join(ref, ref, directory, ())


def resolve_image(ref: str, written_in: ProjectDirectory | None) -> ProjectPath:
    """``image_path``, which must exist.

    A relative path that only exists under ``charts/`` is not taken from
    there: the error names the ``/`` spelling instead.
    """
    path = image_path(ref, written_in)
    if path.exists():
        return path
    directory = _anchor(ref, written_in, ())
    hint = ""
    if not ref.startswith("/"):
        try:
            served = _charts_directory(directory) / ref
        except ValueError:  # the ref climbs out of charts/: no such spelling
            served = None
        if served is not None and served.relpath != path.relpath and served.exists():
            hint = f"; {served.relpath!r} does — write '/{ref}' to use it"
    raise ReferenceError(
        ref, f"{directory.relpath!r} — {path.relpath!r} does not exist{hint}"
    )
