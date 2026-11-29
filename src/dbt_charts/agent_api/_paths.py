"""Shared path helpers for AI tools and CLI render setup."""

from __future__ import annotations

import os
from dataclasses import dataclass
from pathlib import Path, PurePosixPath
from typing import TYPE_CHECKING, Any

# tach-ignore(agent_api->cli: runtime host-type guard in resolve_board_or_error / _relpath_for_fs_location, and direct construction in compile_editor_buffer; the local-filesystem check needs a non-cli signal on Project — deferred; and symlinked_package_path in build_board_render_context, the local: package carve-out)
from dbt_charts.cli.filesystem_project import (
    FilesystemProject,
    symlinked_package_path,
)
from dbt_charts.core.diagnostics import (
    ERR_FILE_NOT_FOUND,
    ERR_INTERNAL,
    ERR_META_SCHEMA,
    ERR_PATH_OUTSIDE_PROJECT,
    ERR_PROJECT_CONFIG_SCHEMA,
    Diagnostic,
)
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.codes_execute import ERR_TOOL_ARGUMENTS_INVALID
from dbt_charts.core.project import (
    BOARD_CANDIDATE_SUFFIXES as BOARD_CANDIDATE_SUFFIXES,
    CHARTS_SUBDIR as CHARTS_SUBDIR,
    META_FILENAMES,
    PROJECT_CONFIG_NAME,
    BoardFile,
    Project,
    ProjectPath,
    assert_relpath,
    board_relpath_candidates,
    board_roots,
)
from dbt_charts.core.project_roots import (
    DCT_ROOT_MARKERS as DCT_ROOT_MARKERS,
    find_dct_root as find_dct_root,
    find_repo_root as find_repo_root,
    resolve_dbt_project_dir as resolve_dbt_project_dir,
)

if TYPE_CHECKING:
    from pydantic import ValidationError as PydanticValidationError

    from dbt_charts.core.compile.config import ProjectSourcesConfig
    from dbt_charts.core.diagnostics.registry import ErrorCode


def is_patch_fragment(resolved: ProjectPath) -> bool:
    """True if *resolved* validates as a BoardPatch fragment (meta.yml or a
    private YAML partial) instead of a standalone board.

    Shared by ``agent_api.validate`` and ``compile_editor_buffer``.
    """
    return resolved.is_meta or (resolved.is_private and resolved.is_yaml)


def _pydantic_diagnostics(
    exc: PydanticValidationError, code: ErrorCode, relpath: str
) -> list[Diagnostic]:
    """One ``pydantic.ValidationError`` -> one ``Diagnostic`` per sub-error,
    dot-joining a multi-segment ``loc``. Shared by both fragment kinds below.
    """
    return [
        DbtChartsError.from_code(
            code,
            message=(
                f"{'.'.join(str(loc) for loc in e['loc'])}: {e['msg']}"
                if e["loc"]
                else e["msg"]
            ),
        ).to_diagnostic(file=relpath)
        for e in exc.errors()
    ]


def _patch_diagnostics(patch_data: dict[str, Any], relpath: str) -> list[Diagnostic]:
    """Validate a parsed meta.yml or private-partial dict as a BoardPatch."""
    from pydantic import ValidationError as PydanticValidationError

    from dbt_charts.core.compile.models.board.patch import BOARD_PATCH_ADAPTER
    from dbt_charts.core.compile.models.factories import AUTHORED_INPUT

    try:
        BOARD_PATCH_ADAPTER.validate_python(patch_data, context=AUTHORED_INPUT)
    except PydanticValidationError as exc:
        return _pydantic_diagnostics(exc, ERR_META_SCHEMA, relpath)
    return []


def patch_file_diagnostics(resolved: ProjectPath) -> list[Diagnostic]:
    """Validate *resolved* off disk as a BoardPatch fragment (meta.yml or a
    private ``_``-prefixed partial). Returns ``[]`` on success.

    Used by ``agent_api.validate``, validating the file as saved. See
    ``patch_content_diagnostics`` for the unsaved-editor-buffer counterpart,
    used by ``compile_editor_buffer``.
    """
    from dbt_charts.core.compile.errors import CompilationError
    from dbt_charts.core.compile.parse.meta import load_meta_file

    relpath = resolved.relpath
    try:
        patch_data, _ = load_meta_file(resolved)
    except CompilationError as exc:
        return [
            DbtChartsError.from_code(ERR_META_SCHEMA, message=str(exc)).to_diagnostic(
                file=relpath
            )
        ]
    return _patch_diagnostics(patch_data, relpath)


def patch_content_diagnostics(content: str, relpath: str) -> list[Diagnostic]:
    """Validate unsaved editor-buffer *content* as a BoardPatch fragment -
    the live-text counterpart to ``patch_file_diagnostics``, for the file
    currently open in the editor rather than what is on disk.
    """
    from dbt_charts.core.compile.errors import CompilationError
    from dbt_charts.core.compile.parse.meta import parse_meta_content

    try:
        patch_data, _ = parse_meta_content(content, relpath)
    except CompilationError as exc:
        return [
            DbtChartsError.from_code(ERR_META_SCHEMA, message=str(exc)).to_diagnostic(
                file=relpath
            )
        ]
    return _patch_diagnostics(patch_data, relpath)


def _project_config_diagnostics_for_data(data: Any, relpath: str) -> list[Diagnostic]:
    """Validate already-parsed dbt_charts.yml content via the shared
    non-global schema check. Returns ``[]`` on success.

    ``data`` is `Any`: raw YAML output (a caller-supplied editor buffer or
    disk file), not yet known to be a mapping: the same boundary shape
    ``_as_mapping`` inside ``validate_project_config_data`` type-checks.
    """
    from pydantic import ValidationError as PydanticValidationError

    from dbt_charts.core.compile.config import validate_project_config_data
    from dbt_charts.core.compile.errors import CompilationError

    try:
        validate_project_config_data(data, filename=relpath)
    except CompilationError as exc:
        # Already carries its own registered code (e.g.
        # ERR-SOURCE-CREDENTIAL-LITERAL, ERR-SOURCE-CONFIG-INVALID) when
        # raised via `.from_code`: preserve it rather than masking it.
        return [exc.to_diagnostic(file=relpath)]
    except PydanticValidationError as exc:
        # Must be caught before the broader (TypeError, ValueError,
        # RecursionError) clause below: pydantic.ValidationError subclasses
        # ValueError, so this arm is dead code (every schema fault collapses
        # into one opaque str(exc) blob) if it sits after that one.
        return _pydantic_diagnostics(exc, ERR_PROJECT_CONFIG_SCHEMA, relpath)
    except (TypeError, ValueError, RecursionError) as exc:
        # `sources.default` and other project-config type mismatches raise a
        # plain TypeError; a `{{ env_var(...) }}` a source's `path`/`file`
        # references but leaves unset raises ValueError out of the dbt Jinja
        # renderer (render_dbt_jinja_in_dict's documented contract): both run
        # before _validate_source_registry gets a chance to wrap them into a
        # coded CompilationError. A YAML anchor cycle in the project config
        # raises RecursionError out of Config.model_validate itself, before
        # sources: is ever extracted. None of the three has a registered
        # code of its own.
        return [
            DbtChartsError.from_code(
                ERR_PROJECT_CONFIG_SCHEMA, message=str(exc)
            ).to_diagnostic(file=relpath)
        ]
    return []


def project_config_diagnostics(resolved: ProjectPath) -> list[Diagnostic]:
    """Validate *resolved* (``dbt_charts.yml``) off disk through the existing
    project-config loading path. Returns ``[]`` on success. Never compiled
    as a board.

    Used by ``agent_api.validate``. See ``project_config_content_diagnostics``
    for the unsaved-editor-buffer counterpart.
    """
    import yaml

    relpath = resolved.relpath
    try:
        data = resolved.read_yaml()
    except (yaml.YAMLError, OSError) as exc:
        # OSError: mirrors load_meta_file's disk-read peer (parse/meta.py) -
        # an existing-but-unreadable file (permissions, vanished mid-read)
        # is a diagnostic, not an unhandled traceback.
        return [
            DbtChartsError.from_code(
                ERR_PROJECT_CONFIG_SCHEMA, message=f"Failed to parse {relpath}: {exc}"
            ).to_diagnostic(file=relpath)
        ]
    return _project_config_diagnostics_for_data(data, relpath)


def project_config_content_diagnostics(content: str, relpath: str) -> list[Diagnostic]:
    """Validate unsaved editor-buffer *content* as dbt_charts.yml: the
    live-text counterpart to ``project_config_diagnostics``.
    """
    import yaml

    from dbt_charts.core.utils import UniqueKeyLoader

    try:
        data = yaml.load(content, Loader=UniqueKeyLoader)
    except yaml.YAMLError as exc:
        return [
            DbtChartsError.from_code(
                ERR_PROJECT_CONFIG_SCHEMA, message=f"Failed to parse {relpath}: {exc}"
            ).to_diagnostic(file=relpath)
        ]
    return _project_config_diagnostics_for_data(data, relpath)


def iter_expanded_board_files(
    project: Project, under: str | None, *, include_markdown: bool = False
) -> list[ProjectPath]:
    """Board files under ``under``, sorted — the shared directory-walk filter.

    ``under`` ``None`` scans every board root (see ``Project.iter_boards``);
    ``validate_paths`` uses this for its no-argument, whole-project default.

    Excludes private (leading-underscore) files, ``meta.yml``/``meta.yaml``
    cascade fragments, and inspect-manifest-owned directories: none of these
    are standalone boards. Shared by ``validate_paths`` and ``describe_paths``
    so the two verbs' expansion can't drift out of sync again.
    """

    # WHY: dbt_charts.core.inspect.manifest_utils triggers the inspect package
    # __init__, which eagerly imports TableInspector + grain/quality/semantic
    # detectors. Keep this lazy so `dct --help` doesn't pay that startup cost.
    from dbt_charts.core.inspect.manifest_utils import INSPECT_TEMPLATE_MANIFEST

    return sorted(
        pf
        for pf in project.iter_boards(under=under, recursive=True)
        if (pf.is_yaml or (include_markdown and pf.is_markdown))
        and not pf.is_private
        and not pf.is_meta
        and not (pf.parent / INSPECT_TEMPLATE_MANIFEST).exists()
    )


def partition_defaults_files(paths: list[Path]) -> tuple[list[Path], list[Path]]:
    """Split argv-supplied paths into real boards and meta.yml/meta.yaml defaults files.

    A shell glob (``charts/*.yml``) hands every YAML in the directory to a verb
    like ``render`` — including the ``meta.yml`` ``dct init`` scaffolds to hold
    directory-wide cascade defaults. That file is cascade input, never a
    standalone board (the same ``META_FILENAMES`` check ``iter_expanded_board_files``
    already applies during directory expansion), so a caller iterating argv
    paths one at a time needs the same split before treating each as a board.
    Order is preserved within each returned list.
    """
    boards = [p for p in paths if p.name not in META_FILENAMES]
    defaults_files = [p for p in paths if p.name in META_FILENAMES]
    return boards, defaults_files


def defaults_file_skip_diagnostics(paths: list[Path]) -> list[Diagnostic]:
    """Build a WARN-DEFAULTS-FILE-GIVEN-AS-BOARD Diagnostic per skipped path."""
    from dbt_charts.core.diagnostics.codes_compile import (
        WARN_DEFAULTS_FILE_GIVEN_AS_BOARD,
    )

    return [
        Diagnostic.from_code(
            WARN_DEFAULTS_FILE_GIVEN_AS_BOARD,
            message=WARN_DEFAULTS_FILE_GIVEN_AS_BOARD.message_template.format(
                path=str(p)
            ),
            fix=WARN_DEFAULTS_FILE_GIVEN_AS_BOARD.fix_template,
            path=str(p),
        )
        for p in paths
    ]


def nothing_to_render_diagnostic() -> Diagnostic:
    """Build the ERR-NOTHING-TO-RENDER Diagnostic for an all-defaults-files argv."""
    from dbt_charts.core.diagnostics.codes_compile import ERR_NOTHING_TO_RENDER

    return DbtChartsError.from_code(ERR_NOTHING_TO_RENDER).to_diagnostic()


def empty_stdin_diagnostic() -> Diagnostic:
    from dbt_charts.core.diagnostics.codes_compile import ERR_EMPTY_YAML_DOCUMENT

    return DbtChartsError.from_code(
        ERR_EMPTY_YAML_DOCUMENT, path="stdin"
    ).to_diagnostic()


def ignore_code_diagnostics(ignore_codes: set[str]) -> list[Diagnostic]:
    """Diagnostics for ``--ignore-warning`` codes that aren't live WARN-* codes.

    A retired code yields a warning (it suppresses nothing but the render
    proceeds, as in authored YAML); any other unregistered code yields an error.
    """
    from dbt_charts.core.diagnostics import REGISTRY
    from dbt_charts.core.diagnostics.codes_compile import (
        ERR_IGNORE_ERROR_CODE,
        ERR_UNKNOWN_WARNING_CODE,
        WARN_RETIRED_IGNORE_CODE,
    )
    from dbt_charts.core.diagnostics.codes_retired import RETIRED_WARNING_CODES

    warning_codes = REGISTRY.codes(level="warning")
    error_codes = REGISTRY.codes(level="error")
    diagnostics: list[Diagnostic] = []
    for code in sorted(ignore_codes - warning_codes):
        if code in RETIRED_WARNING_CODES:
            diagnostics.append(
                Diagnostic.from_code(
                    WARN_RETIRED_IGNORE_CODE,
                    message=WARN_RETIRED_IGNORE_CODE.message_template.format(
                        source="--ignore-warning", code=code
                    ),
                    fix=WARN_RETIRED_IGNORE_CODE.fix_template,
                )
            )
        else:
            diagnostics.append(
                DbtChartsError.from_code(
                    ERR_IGNORE_ERROR_CODE
                    if code in error_codes
                    else ERR_UNKNOWN_WARNING_CODE,
                    code=code,
                ).to_diagnostic()
            )
    return diagnostics


def render_crash_diagnostic(board_path: Path, exc: Exception) -> Diagnostic:
    crash = DbtChartsError.from_unexpected(exc)
    return DbtChartsError.from_code(
        ERR_INTERNAL,
        message=f"Error rendering {board_path}: {crash}",
        detail=crash.detail,
    ).to_diagnostic()


def resolve_board_relpath(relpath: PurePosixPath, project: Project) -> ProjectPath:
    """Project-relative board identity -> ProjectPath, with the boards-first retry.

    The relpath-native counterpart to ``resolve_board_path``: for callers that
    already hold a project-relative board identity (Cloud's context strings,
    or a bare author-facing slug like ``pkg_a/overview``) rather than a real
    filesystem path, this is the single owner of the board-relative vs
    root-relative reconciliation. Tries *relpath* as an exact existing file
    first (no rewrite when the caller already supplies the full
    ``charts/looker/x.yaml`` or ``dbt_packages/pkg_a/charts/overview.yml``),
    then retries it as a slug across every board root (``board_roots``) —
    resolving an extensionless name, a nested slug under any root, or a
    package-namespaced slug (``pkg_a/overview``) alike.

    Existence is checked via ``project.exists(...)`` so it works for all
    ``Project`` implementations (FilesystemProject, CloudManagedProject
    git-blob store, etc.) — not just the local filesystem. Paths that exist
    at root resolve from root — non-board paths like ``models/schema.sql``
    are not rewritten under charts/. ``str`` is used only at the identity seam
    (``project.path`` / ``project.exists``); everything else is real
    ``PurePosixPath`` operations.
    """
    relpath_str = str(relpath)
    assert_relpath(relpath_str)
    if project.exists(relpath_str):
        return project.path(relpath_str)
    for candidate in board_relpath_candidates(relpath_str, board_roots(project)):
        if project.exists(candidate):
            return project.path(candidate)
    return project.path(relpath_str)  # caller reports not-found


class PathOutsideProjectError(DbtChartsError, ValueError):
    """A board path that resolves outside the project root: user input, not a bug."""


def resolution_error_diagnostic(exc: ValueError) -> Diagnostic:
    """Diagnostic for a ``ValueError`` out of ``resolve_board_path``.

    An escaping path is ``ERR-PATH-OUTSIDE-PROJECT``. Any other ``ValueError``
    is a path this project cannot take (absolute or ``..`` on a hosted project,
    an empty path, a backslash): the caller's argument, not an engine fault.
    """
    if isinstance(exc, PathOutsideProjectError):
        return exc.to_diagnostic()
    return DbtChartsError.from_code(
        ERR_TOOL_ARGUMENTS_INVALID,
        message=(
            f"Board path cannot be used here: {exc}. Pass a project-relative "
            "path such as charts/orders.yml."
        ),
    ).to_diagnostic()


def _relpath_for_fs_location(path: Path, project: Project) -> str | None:
    """Relativize an absolute, on-disk board location against a local project root.

    Absolute and ``..``-leading board paths are explicit filesystem locations —
    the one place this boundary genuinely needs a real ``Path`` op. Only
    ``FilesystemProject`` ever receives them: Cloud/MCP always supply
    project-relative identity strings, never a real filesystem path, so any
    other ``Project`` implementation here is a caller bug, not a store to
    fall back through.

    Two-try containment check (mirrors the pre-refactor behavior): ``resolve()``
    follows symlinks (handles e.g. ``/var`` -> ``/private/var`` on macOS); a
    symlink-blind ``normpath`` fallback accepts paths through intentional
    project-internal symlinks (e.g. ``charts/tasks/`` -> ``../../tasks/``).
    Returns ``None`` if neither check places *path* inside the root; raises
    ``ValueError`` if *project* is not a local filesystem project, which
    ``resolution_error_diagnostic`` reports as the caller's argument.
    """
    if not isinstance(project, FilesystemProject):
        raise ValueError(
            "absolute or '..'-relative board paths need a local filesystem project"
        )
    try:
        return project.path_for_fspath(path).relpath
    except ValueError:
        return None


def resolve_board_path(path: Path, project: Project) -> ProjectPath:
    """User/agent-supplied filesystem-shaped board path -> ProjectPath.

    Absolute and ``..``-leading paths are explicit locations: they relativize
    against a concrete ``FilesystemProject`` root (``_relpath_for_fs_location``,
    a leading ``..`` resolving against cwd for CLI shell-nav feel) and are
    returned as-is — no ``charts/`` retry, even when the exact path doesn't
    exist. A bare relative name (no explicit location) delegates to
    ``resolve_board_relpath`` for the boards-first retry, which works against
    any ``Project`` implementation.
    """
    if path.is_absolute():
        relpath = _relpath_for_fs_location(path, project)
    elif ".." in path.parts:
        relpath = _relpath_for_fs_location(
            Path(os.path.normpath(Path.cwd() / path)), project
        )
    else:
        return resolve_board_relpath(PurePosixPath(path), project)
    if relpath is None:
        raise PathOutsideProjectError.from_code(
            ERR_PATH_OUTSIDE_PROJECT, path=path.as_posix()
        )
    return project.path(relpath)


def resolve_board_or_error(path: Path, project: Project) -> BoardFile | Diagnostic:
    """Boards-first resolve a path to a stored ``BoardFile``, or a structured error.

    The one agent_api seam turning a user-supplied path into the compiler's
    located input — shared by the CLI render verb and the AI render tool so the
    boards-first retry and the ``ERR-FILE-NOT-FOUND`` envelope never drift
    between surfaces. Returns a ``Diagnostic`` for an escaping path
    (``ERR-PATH-OUTSIDE-PROJECT``), a path the project cannot take
    (``ERR-TOOL-ARGUMENTS-INVALID``) or a missing board (``ERR-FILE-NOT-FOUND``).
    """
    try:
        resolved = resolve_board_path(path, project)
    except ValueError as exc:
        return resolution_error_diagnostic(exc)
    if not resolved.exists():
        return DbtChartsError.from_code(
            ERR_FILE_NOT_FOUND,
            path=resolved.relpath,
        ).to_diagnostic(file=resolved.relpath)
    if (
        isinstance(project, FilesystemProject)
        and not project.data_path(resolved.relpath).is_file()
    ):
        # A directory (or other non-file) resolves + exists on disk but read_board
        # would raise past the structured envelope. This is a filesystem-only
        # concern — a non-filesystem store's `exists()` already gates real boards.
        return DbtChartsError.from_code(
            ERR_INTERNAL, message=f"Not a file: {resolved.relpath}"
        ).to_diagnostic(file=resolved.relpath)
    return resolved.read_board(named=True)


@dataclass(frozen=True)
class BoardRenderContext:
    """Path resolution result from a board path + project root.

    Exec env is built by `ProjectSession.open`, not by the context — call sites
    open a `ProjectSession` with `project_root` and read the registry off
    `project.env`.
    """

    board_file: Path
    scoped_path: Path
    scoped_base: Path
    project_root: Path
    output_dir: Path


def build_board_render_context(
    board_path: Path,
    project_dir: Path,
) -> BoardRenderContext:
    """Resolve a board path against the given project root.

    ``project_dir`` is authoritative. Callers must resolve their project dir first
    (e.g. via ``resolve_project_dir(raw_dir)`` at the CLI boundary).
    """
    if board_path.is_absolute():
        candidate = board_path
    elif ".." in board_path.parts:
        candidate = Path.cwd() / board_path
    else:
        candidate = project_dir / board_path

    project_root = project_dir

    board_file = candidate.resolve()
    try:
        scoped_path: Path = board_file.relative_to(project_root)
    except ValueError:
        # A `local:` package is a symlink outside the root; keep its logical path.
        logical = symlinked_package_path(project_root, candidate)
        if logical is None:
            raise ValueError(
                f"Board file {board_file} is outside project_dir {project_root}. "
                f"Pass an explicit --project-dir that contains the board file."
            ) from None
        board_file = logical
        scoped_path = board_file.relative_to(project_root)

    return BoardRenderContext(
        board_file=board_file,
        scoped_path=scoped_path,
        scoped_base=project_root,
        project_root=project_root,
        output_dir=project_root,
    )


@dataclass(frozen=True)
class YamlRenderContext:
    """Path resolution result for rendering inline YAML against a project root.

    Exec env is built by `ProjectSession.open`, not by the context.
    """

    project_root: Path
    output_dir: Path


def build_yaml_render_context(
    project_dir: Path,
) -> YamlRenderContext:
    """Resolve the project root for rendering inline YAML.

    ``project_dir`` is authoritative. Callers must resolve their project dir
    first (e.g. via ``resolve_project_dir(raw_dir)`` at the CLI boundary).
    """
    project_root = project_dir.resolve()
    return YamlRenderContext(
        project_root=project_root,
        output_dir=project_root,
    )


@dataclass(frozen=True)
class EditorFindings:
    """The errors and warnings of an editor buffer's compile."""

    errors: list[Diagnostic]
    warnings: list[Diagnostic]


@dataclass(frozen=True)
class EditorCompileResult:
    """Result of `compile_editor_buffer`.

    `result` holds the findings (the language server reads `errors` and `warnings` off it, and is
    versioned apart from this package, so the field stays). `own_file` is the project-relative
    path the compile stamped, the value a `Diagnostic`'s `range.file` equals for a finding on
    *this* buffer. A cascade merges other project files (`charts/meta.yml`, `extends` targets)
    into the same compile, and a finding in one of those carries that file's own `range.file`
    instead: the caller compares against `own_file` to attribute a foreign-origin finding to the
    file that actually has the problem, rather than squiggling it onto an unrelated line of this
    buffer.
    """

    result: EditorFindings
    own_file: str
    config_error: str | None = None


def _engine_findings(
    path: ProjectPath, content: str, sources: ProjectSourcesConfig | None
) -> tuple[list[Diagnostic], list[Diagnostic]]:
    """The errors and warnings of the engine's compile of *path* with *content* as its text."""
    from dbt_charts import _engine
    from dbt_charts.core.compile.engine import (
        engine_compile,
        refusal_diagnostics,
        wire_diagnostic,
    )

    try:
        compiled = engine_compile(path, True, content, sources=sources)
    except _engine.CompileError as refusal:
        return (
            refusal_diagnostics(refusal),
            [wire_diagnostic(w) for w in refusal.warnings],
        )
    found = [wire_diagnostic(w) for w in compiled.diagnostics()]
    return (
        [d for d in found if d.level == "error"],
        [d for d in found if d.level == "warning"],
    )


def compile_editor_buffer(content: str, file: Path) -> EditorCompileResult:
    """Compile editor buffer text, applying the meta.yml cascade when ``file``
    sits inside a project.

    Resolves a `Project` from `file`'s ancestry, the same "does a project
    exist here" check the CLI uses (`find_dct_root`), so an editor buffer
    compiles under the same cascade `dct validate`/`dct render` would apply.
    A file outside any project compiles as a project of its own directory,
    with no sources: the SQL dialect is unknown and compile stays silent about
    SQL syntax rather than guessing one.

    `EditorCompileResult.config_error` is an optional config-load-error
    message for the caller to surface as a *separate* diagnostic — folding a
    broken `dbt_charts.yml` into the compile result would replace every real
    finding on the board with one line-1 error blaming the wrong document.
    """
    from dbt_charts.core.compile.config import ProjectSourcesConfig

    no_sources = ProjectSourcesConfig(sources={})
    root = find_dct_root(file.parent)
    config_error: str | None = None
    sources: ProjectSourcesConfig | None = None
    if root is None:
        project = FilesystemProject(file.parent)
        sources = no_sources
    else:
        project = FilesystemProject(root)
    try:
        board_path = project.path_for_fspath(file)
    except ValueError:
        config_error = (
            f"{file} is outside project root {root}; folder meta.yml "
            "defaults were not applied"
        )
        project = FilesystemProject(file.parent)
        board_path = project.path_for_fspath(file)
        sources = no_sources

    # dbt_charts.yml and a `_`-prefixed private YAML partial are never
    # boards: compiling either as one misapplies the board schema. Neither
    # needs project.sources/cache loaded below, and both validate the live
    # buffer text, not what is on disk, matching every other branch of this
    # function. Same dispatch as agent_api.validate._validate_resolved.
    if board_path.relpath == PROJECT_CONFIG_NAME:
        errors = project_config_content_diagnostics(content, board_path.relpath)
        return EditorCompileResult(EditorFindings(errors, []), board_path.relpath)
    if is_patch_fragment(board_path):
        errors = patch_content_diagnostics(content, board_path.relpath)
        return EditorCompileResult(EditorFindings(errors, []), board_path.relpath)

    if sources is None:
        try:
            _ = project.sources
            _ = project.cache
        except Exception as exc:  # noqa: BLE001 — attributed below, not swallowed
            config_error = f"Project dbt_charts.yml could not be loaded: {exc}"
            project = FilesystemProject(file.parent)
            board_path = project.path_for_fspath(file)
            sources = no_sources
    errors, warnings = _engine_findings(board_path, content, sources)
    return EditorCompileResult(
        EditorFindings(errors, warnings), board_path.relpath, config_error
    )
