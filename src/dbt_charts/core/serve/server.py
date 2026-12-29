"""Unified dbt charts server.

Stage: SERVE
Purpose: Single HTTP server for all dbt charts rendering.

Routes:
- /health - Health check
- /templates - List available inspect templates
- /charts/{path}/?var=value - Any board file (charts/path.yml → /charts/path/)
- /inspect/{template}/?model=X - Inspect templates
- /data/, /inspector/ - Built-in schema browser

A root URL that names a board redirects to its /charts/ URL.

For /inspect/* paths, the server checks charts/inspect/{template}.yml first,
then falls back to built-in templates with Jinja2 pre-processing.

Example URLs:
- /health
- /inspect/model/?model=fct_orders
- /inspect/numeric_column/?model=fct_orders&column=revenue
- /charts/sales/?region=West  (renders charts/sales.yml)
"""

from __future__ import annotations

import asyncio
import functools
import importlib.util
import logging
import os
import threading
from collections import Counter, defaultdict
from collections.abc import AsyncGenerator, Awaitable, Callable, Iterator, Mapping
from contextlib import asynccontextmanager
from datetime import datetime
from importlib.metadata import metadata
from importlib.resources import files
from pathlib import Path, PurePosixPath  # noqa: TID251 — local dev server file serving
from typing import TYPE_CHECKING, Any
from urllib.parse import quote, urlencode

from dbt_charts.core.execute.plan_sources import resolve_source_config

_SUPER_SCHEMA_AVAILABLE: bool = (
    importlib.util.find_spec("dbt_charts_super_schema") is not None
)

from fastapi import BackgroundTasks, FastAPI, HTTPException, Request
from fastapi.responses import (
    HTMLResponse,
    JSONResponse,
    RedirectResponse,
    Response,
    StreamingResponse,
)
from fastapi.staticfiles import StaticFiles
from jinja2 import Environment, Template, select_autoescape

from dbt_charts._docs_site import docs_site_url
from dbt_charts.core.board import (
    BoardRenderResult,
    prefetch_dashboard,
    render_dashboard,
    window_dashboard,
)
from dbt_charts.core.config import (
    get_project_markdown_metadata_table,
    get_project_server_config,
    resolve_cache_boot,
)
from dbt_charts.core.constants.window import WINDOW_MAX_ROWS
from dbt_charts.core.diagnostics import ERR_INTERNAL, Diagnostic
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.registry import ERROR_GUIDE_PATH, REGISTRY
from dbt_charts.core.engine.compile import engine_document
from dbt_charts.core.engine.theme_chrome import theme_chrome
from dbt_charts.core.execute.cache_backend import QueryResultCache
from dbt_charts.core.execute.cache_composition import CompositionError
from dbt_charts.core.execute.env import (
    LOCAL_AUTHORING_ENV_KWARGS,
    ExecEnv,
    build_exec_env,
    close_env,
)
from dbt_charts.core.execute.plan import utc_now
from dbt_charts.core.execute.trivial_local_cache import TrivialDuckDBCache
from dbt_charts.core.execute.window import Window, WindowError
from dbt_charts.core.fonts import get_fonts_dir
from dbt_charts.core.inspect import INSPECT_TEMPLATES
from dbt_charts.core.inspect.renderer import (
    InspectProfileCompileError,
    render_inspect_dashboard,
    resolve_source_name,
    validate_inspect_variables,
)
from dbt_charts.core.project import (
    BOARD_CANDIDATE_SUFFIXES,
    CHARTS_SUBDIR,
    PROJECT_CONFIG_NAME,
    BoardFile,
    InMemoryBoard,
    Project,
    ProjectDirectory,
    ProjectPath,
    board_root_for_relpath,
    board_roots,
    board_slug,
    resolve_directory_url,
)
from dbt_charts.core.template.variables import variables_from_query_pairs
from dbt_charts.core.utils import normalize_data_for_json

if TYPE_CHECKING:
    from dbt_charts.cli.filesystem_project import FilesystemProject
    from dbt_charts.core.render.board_links import LinkContext
from dbt_charts.core.registered_views.loader import load_builtin_registry
from dbt_charts.core.registered_views.router import RouteRouter
from dbt_charts.core.render.controls import livereload_source
from dbt_charts.core.render.dir_context import directory_listing
from dbt_charts.core.render.nav import render_nav_html
from dbt_charts.core.render.template_loader import favicon_href
from dbt_charts.core.serve.alias_index import AliasIndex, board_file_candidates
from dbt_charts.core.serve.watcher import FileWatcher

logger = logging.getLogger(__name__)

# Built-in registered-view router — initialized once at module load from the
# shipped registry.yaml. Route matching is fast for the small built-in set.
_BUILTIN_ROUTER: RouteRouter = RouteRouter(load_builtin_registry())

# A URL carrying a board-file suffix (BOARD_CANDIDATE_SUFFIXES) is redirected to its
# clean (suffix-less) canonical form so a page has one URL, not three (/a, /a/, /a.md).

# /foo.svg, /foo.png, /foo.pdf → serve board in that render format.
# /foo.yaml → serve raw YAML source as text/plain.
# These are checked before the canonical-form redirect so .yaml isn't swallowed
# by it (BOARD_CANDIDATE_SUFFIXES contains .yaml).
_URL_FORMAT_SUFFIXES: dict[str, str] = {".svg": "svg", ".png": "png", ".pdf": "pdf"}

# Boards are served where they are stored, under ``charts/``; the server's own
# routes and the built-in data views keep the root, so no board name can collide
# with them.
_BOARD_ROOT = f"/{CHARTS_SUBDIR}"

# Paths that skip the per-request change check (env / alias-index rebuild) —
# they serve static data and never need a live project state.
_SKIP_REFRESH_PATHS = frozenset({"/health", "/templates", "/__livereload"})

# Shared empty request-variables default (never mutated) — keeps the
# registered-view wrapper's request_variables parameter non-optional.
_NO_REQUEST_VARS: dict[str, str] = {}


class EnvLeases:
    """Keeps a replaced env open until the requests using it finish.

    Renders run on worker threads, so a config reload can swap the env
    while a render still queries the old one.
    """

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._counts: Counter[ExecEnv] = Counter()
        self._retired: set[ExecEnv] = set()
        # None until shutdown begins; then the envs already interrupted.
        self._interrupted: set[ExecEnv] | None = None

    def acquire(self, env: ExecEnv) -> None:
        late = False
        with self._lock:
            self._counts[env] += 1
            interrupted = self._interrupted
            if interrupted is not None and env not in interrupted:
                interrupted.add(env)
                late = True
        if late:
            # Built by a reload after shutdown began.
            env.backends.interrupt()

    def release(self, env: ExecEnv) -> None:
        with self._lock:
            self._counts[env] -= 1
            if self._counts[env]:
                return
            del self._counts[env]
            if env not in self._retired:
                return
            self._retired.remove(env)
        close_env(env)

    def retire(self, env: ExecEnv) -> None:
        """Close `env` now, or once its last lease is released."""
        with self._lock:
            leased = env in self._counts
            if leased:
                self._retired.add(env)
        if not leased:
            close_env(env)

    def interrupt_all(self, current: ExecEnv) -> None:
        """Interrupt `current`, every leased env, and any leased later."""
        with self._lock:
            envs = dict.fromkeys([current, *self._counts])
            self._interrupted = set(envs)
        for env in envs:
            env.backends.interrupt()

    def close_retired(self) -> None:
        """Close retired envs a render still holds; for shutdown."""
        with self._lock:
            retired, self._retired = self._retired, set()
        for env in retired:
            close_env(env)


def interrupt_queries(state: Any) -> None:  # type-state: explicit_any — starlette State
    state.env_leases.interrupt_all(state.env)


def _board_dir_mtime(scan_root: Path) -> float:
    """Max mtime of board files under scan_root; returns 0.0 when scan_root doesn't exist.

    TODO: this is a filesystem-only mtime poll for hot-reload. A git-blob
    backend has no mtimes; Cloud must drive reload off commit identity instead
    of this scan rather than route it through the Project file-access seam.
    """
    if not scan_root.exists():
        return 0.0
    return max(
        (
            f.stat().st_mtime
            for f in scan_root.rglob("*")
            if f.suffix in BOARD_CANDIDATE_SUFFIXES
        ),
        default=0.0,
    )


def _all_board_roots_mtime(project: FilesystemProject) -> tuple[float, frozenset[str]]:
    """Invalidation signature for the alias index / exec env watch:
    max board mtime across every board root (the host charts/ plus every
    installed package's charts/), paired with the SET of package charts/
    directories currently present.

    The max-mtime alone misses a package add or remove whose own files don't
    hold the newest mtime -- e.g. a `dbt deps` reinstall that preserves a
    package's original file mtimes, or removing a package that never held
    the max. Pairing the mtime with the root set catches those cases too.
    """
    package_dirs = project.package_charts_dirs()
    mtime = max(
        (_board_dir_mtime(d) for d in (project.charts_dir, *package_dirs)),
        default=0.0,
    )
    return mtime, frozenset(str(d) for d in package_dirs)


def _config_mtime(root: Path) -> float:
    """Mtime of the project config file (dbt_charts.yml); 0.0 when absent.

    Probes the filesystem directly rather than a cached ``config_file`` so a
    freshly-created config is detected. A change here rebuilds the adapter
    env so edited sources take effect without a restart.
    """
    candidate = root / PROJECT_CONFIG_NAME
    return candidate.stat().st_mtime if candidate.exists() else 0.0


def _build_link_context(board: ProjectPath) -> LinkContext:
    """Build board-link rewrite context for a served board."""
    try:
        slug = board_slug(board.relpath)
    except ValueError:
        # A board outside every board root (an ad-hoc `dct render some.yml`)
        # has no root-relative slug — fall back to its own stem-path so
        # link rewriting still has a stable, if non-canonical, identity.
        slug = str(PurePosixPath(board.relpath).with_suffix(""))
    return _link_context(slug)


def _link_context(slug: str) -> LinkContext:
    from dbt_charts.core.render.board_links import LinkContext

    return LinkContext(root=_BOARD_ROOT, current_board_slug=slug)


def _with_query(url: str, query: str) -> str:
    return f"{url}?{query}" if query else url


def _root_destination(path: str, alias_index: AliasIndex) -> str | None:
    """Where the built-in view or alias named *path* lives, or ``None`` when *path*
    is neither."""
    url = f"/{path}/" if path else "/"
    canonical = alias_index.lookup(url)
    if canonical is not None:
        return _BOARD_ROOT + canonical
    if _BUILTIN_ROUTER.match(url) is not None or path.startswith("inspect/"):
        return url
    return None


def _names_a_board(project: Project, clean_path: str) -> bool:
    """True iff the root URL *clean_path* names a board or folder, with or without
    a render-format or board-file suffix."""
    base = next(
        (
            clean_path.removesuffix(suffix)
            for suffix in (*_URL_FORMAT_SUFFIXES, *BOARD_CANDIDATE_SUFFIXES)
            if clean_path.endswith(suffix)
        ),
        clean_path,
    )
    resolved = resolve_directory_url(project, base)
    return (
        isinstance(resolved, ProjectPath)
        or bool(resolved)
        or _resolve_board_file_path(project, base).exists()
    )


def _resolve_board_file_path(project: Project, clean_path: str) -> ProjectPath:
    """Resolve the request path to a board file handle.

    Uses the canonical board_file_candidates list so that candidate order is
    shared with the alias-index collision checker and never drifts. A ``..``
    segment is rejected outright (403): a board URL never legitimately contains
    one, and allowing it is unsafe when charts/ holds an intentional symlink.
    """
    if ".." in clean_path.split("/"):
        raise HTTPException(status_code=403, detail="Path outside project directory")
    file_path: ProjectPath | None = None
    first_yml_candidate: ProjectPath | None = None
    for candidate in board_file_candidates(project, clean_path):
        is_board = candidate.relpath.endswith(BOARD_CANDIDATE_SUFFIXES)
        if candidate.exists():
            if is_board:
                file_path = candidate
                break
        elif candidate.relpath.endswith(".yml") and first_yml_candidate is None:
            first_yml_candidate = candidate

    if file_path is not None:
        return file_path
    return first_yml_candidate or (
        project.directory(CHARTS_SUBDIR) / f"{clean_path}.yml"
    )


def _doc_url_for_code(code: str) -> str:
    return REGISTRY.get(code).doc_url


def _title_for_code(code: str) -> str:
    return REGISTRY.get(code).title


@functools.cache
def _issues_url() -> str:
    project_urls = metadata("dbt-charts").get_all("Project-URL")
    if project_urls is None:
        raise RuntimeError("dbt-charts package metadata has no Project-URL entries")
    return dict(url.split(", ", 1) for url in project_urls)["Issues"]


@functools.cache
def _serve_template(name: str) -> Template:
    """Load a Jinja2 page template shipped under ``serve/templates`` (cached)."""
    raw = (
        files("dbt_charts.core.serve.templates")
        .joinpath(name)
        .read_text(encoding="utf-8")
    )
    env = Environment(autoescape=select_autoescape(["html", "j2"]))
    env.globals["favicon_href"] = favicon_href()
    env.globals["doc_url"] = _doc_url_for_code
    env.globals["code_title"] = _title_for_code
    return env.from_string(raw)


def _error_palette_for_theme(theme_name: str | None = None) -> dict[str, str]:
    """Structured-error page CSS values; an error card inverts the theme's page
    colors."""
    chrome = theme_chrome(theme_name)
    return {
        "page_bg": chrome["background"],
        "font_family": chrome["font_family"],
        "card_bg": chrome["font_color"],
        "card_text": chrome["background"],
        "card_radius": f"{chrome['tooltip_radius']:g}px",
    }


def _board_theme_name(board: BoardFile, project: Project) -> str | None:
    """Return a board's resolved ``theme:``, or None when the engine refuses the board.

    Both the error page's palette and its nav chrome need this, so it returns the
    theme rather than a finished palette — a nav themed differently from the page
    it sits on is worse than an unthemed one. A refused board draws as an error
    page, so its theme is the default.

    Compiles without the markdown_metadata_table flag: the metadata header table
    does not affect a board's theme.
    """
    document = engine_document(board, project)
    return None if document is None else document["theme"]


def _render_structured_errors_html(
    result: BoardRenderResult,
    request_path: str,
    status_override: int | None = None,
    error_palette: Mapping[str, str] | None = None,
    chrome: str = "",
    chart_errors_status: int = 200,
    livereload: bool = False,
) -> HTMLResponse:
    """Render a BoardRenderResult error result as a structured HTML page.

    ``chart_errors_status`` is the status of a page whose board rendered but
    some charts failed. Board routes pass 500, so a status check does not read
    the board as healthy; the inspector's pages keep 200 and their partial view.

    ``chrome`` is the nav fragment from ``_error_nav`` — empty for the error
    sites with no directory to anchor a nav on (``/inspect/*``, the app-wide
    handler), so those pages render exactly as before.

    ``livereload`` makes the page reload itself when a watched file changes, so
    a board broken on first load recovers once it is fixed.
    """

    if status_override is not None:
        status = status_override
    elif result.board_error is not None:
        status = (
            500 if REGISTRY.get(result.board_error.code).domain == "unknown" else 422
        )
    elif result.validation_errors:
        status = 422
    elif result.chart_errors:
        status = chart_errors_status
    else:
        status = 200

    if (
        result.board_error is None
        and not result.validation_errors
        and result.chart_errors
        and result.data
    ):
        # The board drew, its failed charts as error cards, and it is already
        # a whole page with its own nav.
        data = result.data
        board_html = data.decode("utf-8") if isinstance(data, bytes) else str(data)
        return HTMLResponse(content=board_html, status_code=status)

    html = _serve_template("error.html.j2").render(
        result=result,
        request_path=request_path,
        palette=error_palette or _error_palette_for_theme(),
        error_guide_url=f"{docs_site_url()}/{ERROR_GUIDE_PATH}/",
        issues_url=_issues_url(),
        internal_code=ERR_INTERNAL.code,
        chrome=chrome,
        livereload_script=livereload_source() if livereload else "",
    )
    return HTMLResponse(content=html, status_code=status)


def _synthetic_error(message: str) -> BoardRenderResult:
    """Build a BoardRenderResult with a synthetic ERR-INTERNAL board_error."""
    return BoardRenderResult(
        status="failed",
        board_error=Diagnostic.from_code(ERR_INTERNAL, message=message),
    )


def _url_mount_dir(relpath: str, project: FilesystemProject) -> str:
    """The board root's own relpath, so lazy_dir_context yields serve-router-
    relative URLs.

    The host charts/ is always mounted at /; a package root
    (dbt_packages/<pkg>/charts) mounts at /<pkg>/ — ``_strip_mount_prefix``
    resolves the namespace rewrite from this value via
    ``board_namespace_for_root``. A path outside every board root mounts at
    the project root (empty string, a no-op for ``_strip_mount_prefix``).
    """
    root = board_root_for_relpath(relpath, board_roots(project))
    return root.relpath if root is not None else ""


def _error_nav(
    nav_dir: ProjectDirectory,
    url_mount_dir: str,
    current_label: str,
    include_nav: bool,
    board_theme: str | None = None,
) -> str:
    """Nav chrome for an error page, so a failed board is never a dead end.

    No download menu — a board that did not render has nothing to export, and
    every format would land back on this same page — which is why a caller holding
    a success-path fragment builds a second one here rather than reusing it. The
    directory listing's ``except`` branch has no fragment to reuse at all: it is
    reachable before one is ever built.
    """
    if not include_nav:
        return ""
    return render_nav_html(
        nav_dir=nav_dir,
        url_mount_dir=url_mount_dir,
        url_root=_BOARD_ROOT,
        current_label=current_label,
        board_theme=board_theme,
        content_left="",
        show_download=False,
        show_actions=True,
        show_sidebar=False,
    )


_WINDOW_KEYS = frozenset(
    {"_window", "_search", "_search_in", "_order", "_offset", "_limit"}
)
_WINDOW_EQUALS = "_equals."


def _is_window_key(key: str) -> bool:
    return key in _WINDOW_KEYS or key.startswith(_WINDOW_EQUALS)


def _int_param(params: defaultdict[str, list[str]], key: str, default: int) -> int:
    values = params[key]
    if not values:
        return default
    try:
        return int(values[-1])
    except ValueError:
        raise WindowError(
            f"{key} must be a whole number, got {values[-1]!r}."
        ) from None


def _parse_window(pairs: list[tuple[str, str]]) -> Window:
    """The window a board URL's ``_``-prefixed parameters ask for.

    ``_search`` / ``_search_in`` (repeatable): the needle and the columns it
    looks in. ``_order`` (repeatable): a column, ``-column`` for descending.
    ``_equals.<column>`` (repeatable): exact values. ``_offset`` defaults to 0
    and ``_limit`` to the largest window, ``WINDOW_MAX_ROWS``.
    """
    params: defaultdict[str, list[str]] = defaultdict(list)
    for key, value in pairs:
        params[key].append(value)
    order = tuple(
        (o[1:], "desc") if o.startswith("-") else (o, "asc") for o in params["_order"]
    )
    equals = tuple(
        (key.removeprefix(_WINDOW_EQUALS), tuple(values))
        for key, values in params.items()
        if key.startswith(_WINDOW_EQUALS)
    )
    return Window(
        params["_search"][-1] if params["_search"] else "",
        tuple(params["_search_in"]),
        equals,
        order,
        _int_param(params, "_offset", 0),
        _int_param(params, "_limit", WINDOW_MAX_ROWS),
    )


def _window_response(
    file_path: ProjectPath,
    pairs: list[tuple[str, str]],
    variables: dict[str, str],
    project: FilesystemProject,
    env: ExecEnv,
    clock: Callable[[], datetime],
    result_cache: QueryResultCache | None,
) -> Response:
    """JSON for a window of one board query: ``columns``, ``rows`` (one list
    per row), the matching ``total``, whether ``more`` follow, and whether the
    result was ``truncated`` at a fetch cap before it was searched. A failure is
    JSON too, ``{"error": ...}``: a bad window is a 400, a board that does not
    compile or a query that fails a 422, a failed slice a 500."""
    if not file_path.exists():
        raise HTTPException(
            status_code=404, detail=f"Board file not found: {file_path.relpath}"
        )
    window_pairs = [(k, v) for k, v in pairs if _is_window_key(k)]
    query_name = dict(window_pairs)["_window"]
    try:
        window = _parse_window(window_pairs)
        found = window_dashboard(
            file_path.read_board(),
            query_name,
            {k: v for k, v in variables.items() if not _is_window_key(k)},
            window,
            project=project,
            env=env,
            result_cache=result_cache,
            url_mount_dir=_url_mount_dir(file_path.relpath, project),
            clock=clock,
        )
    except WindowError as exc:
        return JSONResponse({"error": str(exc)}, status_code=400)
    except DbtChartsError as exc:
        return JSONResponse({"error": str(exc)}, status_code=422)
    except CompositionError as exc:
        return JSONResponse({"error": str(exc)}, status_code=500)
    columns = list(found.schema)
    rows = normalize_data_for_json(found.rows)
    return JSONResponse(
        {
            "columns": columns,
            "rows": [[row[c] for c in columns] for row in rows],
            "total": found.total,
            "more": found.more,
            "truncated": found.truncated,
        }
    )


def _render_board_file(
    file_path: ProjectPath,
    variables: dict[str, str],
    project: FilesystemProject,
    env: ExecEnv,
    clock: Callable[[], datetime],
    max_workers: int | None = None,
    result_cache: QueryResultCache | None = None,
    download_format: str | None = None,
    include_nav: bool = True,
    stream: bool = False,
) -> Response:
    """Render a board file to HTML (or, when download_format is set, as a download).

    ``stream`` sends the nav and a loading state before any query runs, then the
    rendered page in the same response.
    Direct and cross-origin browser visits ask for it: a streamed page is a 200
    before its render can fail, and other clients keep the page's real status.
    """
    if not file_path.exists():
        raise HTTPException(
            status_code=404, detail=f"Board file not found: {file_path.relpath}"
        )

    # Any board surface (root index, folder index, or a direct board) supports
    # ?format=<svg|png|pdf> downloads — the nav's download menu hits this.
    if download_format is not None and download_format in _DOWNLOAD_FORMATS:
        return _render_board_download(
            file_path,
            fmt=download_format,
            variables=variables,
            project=project,
            env=env,
            max_workers=max_workers,
            result_cache=result_cache,
            include_nav=include_nav,
            clock=clock,
        )

    link_context = _build_link_context(file_path)

    board_name = PurePosixPath(file_path.relpath)
    url_mount_dir = _url_mount_dir(file_path.relpath, project)

    board = file_path.read_board()
    board_theme = _board_theme_name(board, project)

    nav_fragment = (
        render_nav_html(
            nav_dir=file_path.parent,
            url_mount_dir=url_mount_dir,
            url_root=_BOARD_ROOT,
            current_label=board_name.stem,
            board_theme=board_theme,
            content_left="0",
            show_download=True,
            show_actions=True,
            show_sidebar=True,
        )
        if include_nav
        else ""
    )

    def page(
        chrome: str, error_chrome: str, background: BackgroundTasks
    ) -> HTMLResponse:
        result = render_dashboard(
            board=board,
            variables=variables,
            strict_variables=False,
            project=project,
            env=env,
            format="html",
            link_context=link_context,
            url_mount_dir=url_mount_dir,
            result_cache=result_cache,
            max_workers=max_workers,
            markdown_metadata_table=get_project_markdown_metadata_table(project),
            chrome=chrome,
            livereload=True,
            # A served board can re-run its queries, so it gets live controls.
            controls=True,
            clock=clock,
        )

        if result.status == "ok":
            data = result.data
            html = data.decode("utf-8") if isinstance(data, bytes) else str(data)
            # Runs after the response is sent.
            if result.prefetch_query_names and result_cache is not None:
                background.add_task(
                    prefetch_dashboard,
                    board,
                    variables,
                    project=project,
                    env=env,
                    result_cache=result_cache,
                    max_workers=max_workers,
                    clock=clock,
                )
            return HTMLResponse(content=html, background=background)

        # Structured board errors and validation/chart errors all share the same
        # served error page.
        return _render_structured_errors_html(
            result,
            request_path=board_name.name,
            error_palette=_error_palette_for_theme(board_theme),
            chrome=error_chrome,
            chart_errors_status=500,
            livereload=True,
        )

    if not stream:
        return page(
            nav_fragment,
            _error_nav(
                file_path.parent,
                url_mount_dir,
                board_name.stem,
                include_nav,
                board_theme,
            ),
            BackgroundTasks(),
        )

    # The streamed page's response is built before page() runs, so page() adds
    # its after-response work to this one collection.
    background = BackgroundTasks()

    def streamed() -> Iterator[str]:
        yield _serve_template("loading.html.j2").render(chrome=nav_fragment)
        # The 200 is already on the wire, so a failure from here on can only be
        # reported in the page: the error page takes the loading state's place.
        try:
            response = page("", "", background)
        except DbtChartsError as exc:
            logger.exception("Error rendering %s", file_path.relpath)
            response = _render_structured_errors_html(
                BoardRenderResult(status="failed", board_error=exc.to_diagnostic()),
                request_path=board_name.name,
                livereload=True,
            )
        except Exception as exc:  # noqa: BLE001 — HTTP boundary: a raise after the first chunk would leave the page loading forever
            logger.exception("Error rendering %s", file_path.relpath)
            response = _render_structured_errors_html(
                _synthetic_error(str(exc)),
                request_path=board_name.name,
                livereload=True,
            )
        yield _serve_template("loaded.html.j2").render()
        yield bytes(response.body).decode("utf-8")

    return StreamingResponse(streamed(), media_type="text/html", background=background)


_DOWNLOAD_FORMATS: frozenset[str] = frozenset({"svg", "png", "pdf"})

_DOWNLOAD_MEDIA_TYPE: dict[str, str] = {
    "svg": "image/svg+xml",
    "png": "image/png",
    "pdf": "application/pdf",
}


def _render_board_download(
    file_path: ProjectPath,
    fmt: str,
    variables: dict[str, str],
    project: FilesystemProject,
    env: ExecEnv,
    clock: Callable[[], datetime],
    max_workers: int | None = None,
    result_cache: QueryResultCache | None = None,
    include_nav: bool = True,
) -> Response:
    """Render a board in the requested binary/text format and return as attachment.

    ``fmt`` must be in ``_DOWNLOAD_FORMATS``; this is checked by the caller.
    Returns a Response with Content-Disposition: attachment and the correct
    media type for the format. Caller guarantees ``file_path`` exists via the
    project existence check in ``_render_board_file``.
    """
    result = render_dashboard(
        board=file_path.read_board(),
        variables=variables,
        strict_variables=False,
        project=project,
        env=env,
        format=fmt,
        result_cache=result_cache,
        max_workers=max_workers,
        clock=clock,
    )

    board_name = PurePosixPath(file_path.relpath)
    url_mount_dir = _url_mount_dir(file_path.relpath, project)
    if result.status == "failed" or not result.data:
        board_theme = _board_theme_name(file_path.read_board(), project)
        return _render_structured_errors_html(
            result,
            request_path=board_name.name,
            error_palette=_error_palette_for_theme(board_theme),
            chrome=_error_nav(
                file_path.parent,
                url_mount_dir,
                board_name.stem,
                include_nav,
                board_theme,
            ),
        )

    filename = f"{board_name.stem}.{fmt}"
    raw = result.data
    if isinstance(raw, bytes):
        body = raw
    elif isinstance(raw, str):
        body = raw.encode("utf-8")
    else:
        # dict output (json format) is not a download format — shouldn't happen,
        # but raise rather than silently return garbage.
        raise ValueError(
            f"Unexpected data type for download format {fmt!r}: {type(raw)}"
        )
    return Response(
        content=body,
        media_type=_DOWNLOAD_MEDIA_TYPE[fmt],
        headers={"Content-Disposition": f'attachment; filename="{filename}"'},
    )


def _build_inspect_env(project: FilesystemProject) -> ExecEnv:
    """Build the read-only exec env shared by both /inspect/* routes.

    The inspect HTML server is always DuckDB — dialect is not a parameter.
    Resolves against the project's configured `sources:` only; a project
    with none renders with an empty source_name and the schema/SQL queries
    raise ERR-SOURCE-NOT-FOUND-EMPTY at execute time.
    """
    return build_exec_env(
        project,
        read_only=True,
        profile_type="duckdb",
    )


def _resolve_inspect_source_config(
    env: ExecEnv,
) -> dict[str, Any]:  # type-state: explicit_any — raw source config dict
    """Resolve the source_config the /inspect/profile/ and /inspect/exists/
    routes should target. Raises when the project has no configured source —
    no connection-URL fallback, no ``:memory:`` default.
    """
    return resolve_source_config(
        env.sources,
        env.project,
        resolve_source_name(env) or None,
    )


def _handle_inspect_route(
    template_name: str,
    variables: dict[str, str],
    project: FilesystemProject,
) -> Response:
    """Handle /inspect/* routes with custom template fallback.

    The inspect HTML server is DuckDB-only and builds its own fixed-config
    (read-only DuckDB) env, so the render-path knobs (target/read_only)
    do not apply here. Project templates under ``charts/inspect/`` use the same
    Jinja-then-compile pipeline as the built-in copies (``dct init`` ejects
    Jinja-heavy YAML).

    Args:
        template_name: Name of the inspect template (e.g., "model" or "model.yml")
        variables: Variables from query params
        project: The local filesystem project for custom template lookup

    Returns:
        Rendered HTML response
    """
    template_name = template_name.strip().strip("/")
    if template_name.endswith((".yml", ".yaml")):
        template_name = template_name[: template_name.rindex(".")]

    custom_relpath = f"{CHARTS_SUBDIR}/inspect/{template_name}.yml"
    try:
        has_custom = project.exists(custom_relpath)
    except ValueError:
        # template_name escapes the project root — treat as not-found, not 500.
        has_custom = False

    if not has_custom and template_name not in INSPECT_TEMPLATES:
        return _render_structured_errors_html(
            _synthetic_error(
                f"Inspect template '{template_name}' not found. "
                f"Available: {INSPECT_TEMPLATES}"
            ),
            request_path=f"/inspect/{template_name}/",
            status_override=404,
        )

    try:
        variables = validate_inspect_variables(variables)
    except ValueError as e:
        return _render_structured_errors_html(
            BoardRenderResult(
                status="failed",
                validation_errors=[Diagnostic.from_code(ERR_INTERNAL, message=str(e))],
            ),
            request_path=f"/inspect/{template_name}/",
        )

    template_file = f"{template_name}.yml"
    if has_custom:
        try:
            template_yaml = project.read_text(custom_relpath)
        except FileNotFoundError:
            return _render_structured_errors_html(
                _synthetic_error(f"Inspect template file not found: {template_file}"),
                request_path=f"/inspect/{template_name}/",
                status_override=404,
            )
    else:
        template_path = files("dbt_charts.core.inspect.templates").joinpath(
            template_file
        )
        try:
            template_yaml = template_path.read_text(encoding="utf-8")
        except FileNotFoundError:
            return _render_structured_errors_html(
                _synthetic_error(f"Template file '{template_file}' not found"),
                request_path=f"/inspect/{template_name}/",
                status_override=404,
            )

    env = _build_inspect_env(project)

    try:
        return HTMLResponse(
            content=render_inspect_dashboard(
                template_yaml,
                variables,
                project=project,
                env=env,
            )
        )
    except InspectProfileCompileError as e:
        return _render_structured_errors_html(
            BoardRenderResult(
                status="failed",
                validation_errors=e.result.validation_errors,
                board_error=e.result.board_error,
                warnings=e.result.warnings,
                suppressed_warnings=e.result.suppressed_warnings,
            ),
            request_path=f"/inspect/{template_name}/",
        )
    except (DbtChartsError, ValueError) as e:
        error_msg = str(e)
        # Surface table-not-found errors as 404 for better UX
        if "does not exist" in error_msg:
            return _render_structured_errors_html(
                _synthetic_error(error_msg),
                request_path=f"/inspect/{template_name}/",
                status_override=404,
            )
        log_label = "custom" if has_custom else "built-in"
        logger.exception("Error rendering %s inspect template", log_label)
        err: BoardRenderResult
        if isinstance(e, DbtChartsError):
            err = BoardRenderResult(status="failed", board_error=e.to_diagnostic())
        else:
            err = _synthetic_error(error_msg)
        return _render_structured_errors_html(
            err, request_path=f"/inspect/{template_name}/"
        )


def _render_directory_listing(
    dir_handles: list[ProjectDirectory],
    url_path: str,
    project: Project,
    url_mount_dir: str,
    clock: Callable[[], datetime],
    result_cache: QueryResultCache | None = None,
    include_nav: bool = True,
) -> HTMLResponse:
    """Render a directory listing through a built-in board.

    *dir_handles* are every directory the URL names (host first); entries merge
    per URL, the first directory's entry winning, so a host board shadows the
    package board with the same slug.
    """
    dir_handle = dir_handles[0]

    if not url_path and all(pf.is_meta for pf in project.iter_boards()):
        return HTMLResponse(
            _serve_template("intro.html.j2").render(
                style=theme_chrome(None),
                docs_url=docs_site_url(),
            )
        )

    # The root directory has an empty name; "/" is how the nav trigger labels it.
    nav_label = dir_handle.name or "/"  # type-state: silent_fallback — root's label

    board_text, listing_variables = directory_listing(dir_handles, url_path)

    try:
        nav_fragment = (
            render_nav_html(
                nav_dir=dir_handle,
                url_mount_dir=url_mount_dir,
                url_root=_BOARD_ROOT,
                current_label=nav_label,
                board_theme=None,
                content_left="0",
                show_download=False,
                show_actions=True,
                show_sidebar=True,
            )
            if include_nav
            else ""
        )
        from dbt_charts.core.execute.env import make_exec_env  # noqa: PLC0415

        result = render_dashboard(
            board=InMemoryBoard(board_text, path=None),
            project=project,
            env=make_exec_env(project=project),
            format="html",
            result_cache=result_cache,
            chrome=nav_fragment,
            controls=True,
            link_context=_link_context(""),
            builtin_variables=listing_variables,
            clock=clock,
        )
        if result.status == "ok":
            data = result.data
            html = data.decode("utf-8") if isinstance(data, bytes) else str(data)
            return HTMLResponse(content=html)
        return _render_structured_errors_html(
            result, request_path=url_path, chrome=nav_fragment
        )
    except (DbtChartsError, ValueError, FileNotFoundError) as e:
        if logger.isEnabledFor(logging.DEBUG):
            raise
        logger.exception("Error rendering directory listing for %s", dir_handle.relpath)
        if isinstance(e, DbtChartsError):
            err = BoardRenderResult(status="failed", board_error=e.to_diagnostic())
        else:
            err = _synthetic_error(str(e))
        return _render_structured_errors_html(
            err,
            request_path=url_path,
            chrome=_error_nav(
                dir_handle,
                url_mount_dir,
                nav_label,
                include_nav,
            ),
        )


def _render_registered_view_response(
    request_path: str,
    project: Project,
    env: ExecEnv,
    result_cache: QueryResultCache | None,
    max_workers: int | None = None,
    request_variables: dict[str, str] = _NO_REQUEST_VARS,
) -> Response | None:
    """Try to serve request_path as a built-in registered view.

    Thin HTTP wrapper around the core ``render_registered_view`` pipeline.
    Returns ``None`` when no registered view matches (caller falls through to
    regular file-based routing). Returns ``HTMLResponse`` when a route matches.

    ``request_variables`` carries the URL query params so interactive views
    (details/expander toggles, tabs) can read their state from the URL.
    """
    from dbt_charts.core.registered_views.render_pipeline import (  # noqa: PLC0415
        RenderError as PipelineRenderError,
        RenderSuccess,
        render_registered_view,
    )

    result = render_registered_view(
        request_path=request_path,
        project=project,
        env=env,
        result_cache=result_cache,
        max_workers=max_workers,
        request_variables=request_variables,
    )
    if result is None:
        return None
    if isinstance(result, RenderSuccess):
        return HTMLResponse(content=result.output)
    # PipelineRenderError: map BoardRenderResult to an error page response.
    assert isinstance(result, PipelineRenderError)
    return _render_structured_errors_html(result.dashboard, request_path=request_path)


_DuckDBConfig = dict[str, Any]  # type-state: explicit_any — passthrough


def build_serve_env(
    project: FilesystemProject,
    *,
    dialect: str,
    target: str | None,
    max_workers: int | None,
    read_only: bool = True,
    allow_external_access_in_readonly: bool = False,
    duckdb_config: _DuckDBConfig | None = None,
) -> ExecEnv:
    """The exec env a served board renders with.

    The one construction both ``create_server`` and the ``--detach`` check use,
    so the check cannot run under different settings than the server.
    """
    return build_exec_env(
        project,
        read_only=read_only,
        allow_external_access_in_readonly=allow_external_access_in_readonly,
        duckdb_config=duckdb_config,
        profile_type=dialect,
        target=target,
        max_workers=max_workers,
    )


def create_server(
    project: FilesystemProject,
    dialect: str = "duckdb",
    target: str | None = None,
    read_only: bool = True,
    allow_external_access_in_readonly: bool = False,
    duckdb_config: dict[str, Any] | None = None,
    max_workers: int | None = None,
    no_cache: bool = False,
    cache_path: Path | None = None,
    clock: Callable[[], datetime] = utc_now,
) -> FastAPI:
    """Create unified dbt charts server.

    Args:
        project: The dbt charts project — resolved before this call by the CLI edge.
        dialect: SQL dialect for board rendering (duckdb, postgres, etc.).
            The /inspect/* HTML path is always DuckDB — dialect is not forwarded there.
        target: dbt target name override for the env's dbt project
        read_only: DuckDB read-only driver flag for board rendering (default True).
        allow_external_access_in_readonly: Allow author SQL to reach the filesystem
            or network through DuckDB (read_csv/read_json_auto, httpfs, ATTACH).
            Default False: serve is strict read-only, matching Cloud. File sources
            (csv/json/parquet) do not need this: the file source materializer
            reads them on a private connection, out of band from author SQL.
        duckdb_config: DuckDB config dict; defaults to enable_external_access when
            allow_external_access_in_readonly is True.
        no_cache: Skip the query-result cache entirely (queries run uncached).
            Explicit override — wins over the project's dbt_charts.yml cache: block.
        cache_path: Persist the query-result cache to this DuckDB file (created
            if absent). Explicit override — wins over dbt_charts.yml. None (the
            default) falls through to the project's cache: block (path: null
            there means the per-user file). Ignored when
            no_cache=True.
        clock: Every render's time source, handed to its render context.

    Returns:
        Configured FastAPI application
    """
    if duckdb_config is None and allow_external_access_in_readonly:
        duckdb_config = LOCAL_AUTHORING_ENV_KWARGS["duckdb_config"]

    # Permanent handle to the served project: file reads hit disk fresh on every
    # call, so board and data-file edits are picked up with no rebuild.
    core_project = project
    server_config = get_project_server_config(core_project)
    # Resolved once, up front: FileWatcher (below) needs boot.path to exclude
    # the on-disk cache file from the live-reload watch, and _lifespan reuses
    # this same value rather than resolving it a second time at startup.
    boot = resolve_cache_boot(core_project, no_cache=no_cache, cache_path=cache_path)

    def _build_env(project: FilesystemProject) -> ExecEnv:
        return build_serve_env(
            project,
            dialect=dialect,
            target=target,
            max_workers=max_workers,
            read_only=read_only,
            allow_external_access_in_readonly=allow_external_access_in_readonly,
            duckdb_config=duckdb_config,
        )

    @asynccontextmanager
    async def _lifespan(_app: FastAPI) -> AsyncGenerator[None, None]:
        # Boot owns the result-cache lifecycle: resolve_cache_boot (resolved
        # once, above) applies flag (no_cache/cache_path) > project
        # dbt_charts.yml cache: block precedence; core/ cannot import
        # agent_api (layering), so the cache is constructed directly here.
        # The cache is process-lifetime: it survives the per-change env
        # rebuilds below (file_version keys invalidate stale entries). The
        # env is built eagerly here (not lazily on first request), so a
        # malformed dbt_charts.yml surfaces at startup rather than on the
        # first page load.
        cache = (
            TrivialDuckDBCache(db_path=boot.path, max_age=boot.max_age)
            if boot.enabled
            else None
        )
        try:
            _app.state.result_cache = cache
            _app.state.env = _build_env(core_project)
            _app.state.config_mtime = _config_mtime(core_project.root)
            _app.state.alias_index_mtime = _all_board_roots_mtime(core_project)
            _app.state.alias_index = AliasIndex.build(core_project)
            await _app.state.watcher.start()
            yield
        finally:
            # The env closes must not strand the cache close.
            env = getattr(
                _app.state, "env", None
            )  # type-state: silent_fallback — a failed startup never built the env, and teardown must still close the cache
            try:
                _app.state.env_leases.close_retired()
                if env is not None:
                    close_env(env)
            finally:
                if cache is not None:
                    cache.close()
            # Last: must stay below the warehouse closes, so a raise here
            # cannot skip them.
            await _app.state.watcher.stop()

    app = FastAPI(
        title="dbt charts Server",
        description="Unified server for dbt charts rendering",
        version="0.1.0",
        debug=server_config.debug,
        lifespan=_lifespan,
    )

    app.state.project = core_project
    app.state.max_workers = max_workers
    app.state.read_only = read_only
    app.state.server_nav = server_config.nav
    app.state.allow_external_access_in_readonly = allow_external_access_in_readonly
    app.state.duckdb_config = duckdb_config
    # Fallbacks until the lifespan sets the real signatures on startup.
    app.state.alias_index_mtime = (0.0, frozenset())
    app.state.alias_index = AliasIndex()
    app.state.config_mtime = 0.0
    # Built here so shutdown.py can take it before the app runs. Watches the
    # root, not charts_dir, which lives under it and need not exist yet.
    app.state.watcher = FileWatcher(str(core_project.root), cache_path=boot.path)
    app.state.env_leases = EnvLeases()
    # Serializes concurrent env / alias-index rebuilds.
    _refresh_lock = asyncio.Lock()

    @app.exception_handler(DbtChartsError)
    async def _dbt_charts_error_handler(
        request: Request, exc: DbtChartsError
    ) -> Response:
        logger.error(
            "Unhandled DbtChartsError serving %s",
            request.url.path,
            exc_info=(type(exc), exc, exc.__traceback__),
        )
        return _render_structured_errors_html(
            BoardRenderResult(status="failed", board_error=exc.to_diagnostic()),
            request_path=request.url.path,
        )

    @app.middleware("http")
    async def _reload_on_change(
        request: Request,
        call_next: Callable[[Request], Awaitable[StreamingResponse]],
    ) -> Response:
        path = request.url.path
        if path.startswith("/static/fonts/") or path in _SKIP_REFRESH_PATHS:
            return await call_next(request)
        state = request.app.state
        project: FilesystemProject = state.project
        leases: EnvLeases = state.env_leases
        async with _refresh_lock:
            # dbt_charts.yml edit → rebuild the env from fresh sources and close
            # the old one (releasing its DuckDB handles). The project is a permanent
            # handle; only its cached config needs busting so the rebuild sees the edit.
            config_mtime = _config_mtime(project.root)
            if config_mtime != state.config_mtime:
                for key in (
                    "config_file",
                    "boards_dir",
                    "charts_dir",
                    "sources",
                    "warnings_ignore",
                    "locked_schema_version",
                ):
                    vars(project).pop(key, None)
                old_env = state.env
                state.env = _build_env(project)
                leases.retire(old_env)
                state.config_mtime = config_mtime
            # Board add/edit/remove → rebuild the alias index.
            charts_mtime = _all_board_roots_mtime(project)
            if charts_mtime != state.alias_index_mtime:
                state.alias_index = AliasIndex.build(project)
                state.alias_index_mtime = charts_mtime
            # Leased under the lock, so a reload cannot close it before the route
            # reads it from request.state.
            env: ExecEnv = state.env
            leases.acquire(env)
        request.state.env = env
        try:
            response = await call_next(request)
        except BaseException:
            leases.release(env)
            raise
        # call_next returns once the headers are ready; a streamed page renders
        # while its body is sent, so the lease lasts until the last chunk.
        body = response.body_iterator

        async def _leased_body() -> AsyncGenerator[str | bytes | memoryview, None]:
            try:
                async for chunk in body:
                    yield chunk
            finally:
                leases.release(env)

        response.body_iterator = _leased_body()
        return response

    # Mount the bundled webfonts at /static/fonts so the @font-face URLs
    # injected into rendered HTML/SVG (Inter Variable, Source Serif 4,
    # Noto Emoji) resolve in the browser. Register before the
    # `/{path:path}` catch-all — Starlette matches routes in insertion order.
    app.mount(
        "/static/fonts",
        StaticFiles(directory=get_fonts_dir()),
        name="fonts_static",
    )

    @app.get("/health")
    async def health() -> dict[str, str | int]:
        """Health check; names the process and project so `dct serve --detach`
        can tell its own server from any other listener on the port."""
        return {
            "status": "ok",
            "service": "dbt-charts-server",
            "pid": os.getpid(),
            "project": str(project.root),
        }

    @app.get("/templates")
    async def list_templates() -> dict[str, list[str]]:
        """List available inspect templates."""
        return {"inspect_templates": INSPECT_TEMPLATES}

    @app.get("/__livereload")
    async def livereload(request: Request) -> StreamingResponse:
        """SSE endpoint: emits a reload event when watched files change.

        Browser tabs opened via ``dct serve`` connect here via EventSource.
        When a board file or dbt_charts.yml changes, the server pushes
        ``data: reload`` and the tab repaints its board in place. The stream
        ends when the server closes the watch, which is how CTRL-C reaches it.
        """

        watcher: FileWatcher = request.app.state.watcher

        async def _event_stream() -> AsyncGenerator[str, None]:
            async for _ in watcher.changes():
                yield "data: reload\n\n"

        return StreamingResponse(
            _event_stream(),
            media_type="text/event-stream",
            headers={"Cache-Control": "no-cache", "X-Accel-Buffering": "no"},
        )

    @app.post("/inspect/profile/", response_class=HTMLResponse)
    def profile_table(request: Request) -> str:
        """Run table profiling, save results, and render the dashboard.

        Requires ``dbt-charts-super-schema`` to be installed. Without the private
        package, this endpoint returns 503 with an install hint.

        Uses POST to avoid accidental invocation by prefetchers/crawlers.
        """
        if not _SUPER_SCHEMA_AVAILABLE:
            raise HTTPException(
                status_code=503,
                detail=(
                    "Table profiling requires the dbt-charts-super-schema package. "
                    "Install it from the monorepo or your private registry."
                ),
            )
        from dbt_charts_super_schema.inspect.inspector import (  # noqa: PLC0415
            TableInspector,
        )
        from dbt_charts_super_schema.inspect.storage import (  # noqa: PLC0415
            InspectionStorage,
        )

        variables = dict(request.query_params)
        model_name = variables.get("model", "")
        if not model_name:
            raise HTTPException(status_code=400, detail="model parameter required")

        try:
            variables = validate_inspect_variables(variables)
        except ValueError as e:
            raise HTTPException(status_code=400, detail=str(e)) from e

        inspect_project: FilesystemProject = app.state.project
        env = _build_inspect_env(inspect_project)
        super_schema_path = inspect_project.root / InspectionStorage.DEFAULT_PATH
        storage = InspectionStorage(output_path=super_schema_path)

        try:
            source_config = _resolve_inspect_source_config(env)
            with TableInspector(source_config) as inspector:
                profile = inspector.inspect_table(model_name)
            storage.save_inspection(profile)
        except Exception as e:
            logger.exception("Profile failed for %s", model_name)
            raise HTTPException(
                status_code=500,
                detail="Profiling failed. Check server logs for details.",
            ) from e

        template_path = files("dbt_charts.core.inspect.templates").joinpath("model.yml")
        return render_inspect_dashboard(
            template_path.read_text(encoding="utf-8"),
            variables,
            project=inspect_project,
            env=env,
        )

    @app.get("/inspect/exists/")
    def table_exists(model: str) -> Response:
        """Check if a table exists in the warehouse without reading profile data.

        Requires ``dbt-charts-super-schema`` to be installed.
        Returns 200 {"exists": true} when found, 404 when not found.
        Returns 500 if the check itself fails (caller falls through to generic error UI).
        """
        if not _SUPER_SCHEMA_AVAILABLE:
            raise HTTPException(
                status_code=503,
                detail=(
                    "Table existence check requires the dbt-charts-super-schema package."
                ),
            )
        from dbt_charts_super_schema.inspect.connection import (  # noqa: PLC0415
            InspectConnection,
        )

        try:
            validate_inspect_variables({"model": model})
        except ValueError as e:
            raise HTTPException(status_code=422, detail=str(e)) from e

        env = _build_inspect_env(app.state.project)
        try:
            source_config = _resolve_inspect_source_config(env)
            with InspectConnection(source_config, read_only=True) as conn:
                rows = conn.execute(
                    "SELECT 1 FROM information_schema.tables WHERE table_name = ? LIMIT 1",
                    [model],
                ).fetchall()
        except Exception as e:  # noqa: BLE001 — HTTP boundary: any DB error must surface as 500, not crash server
            logger.warning("inspect/exists check failed for %r: %s", model, e)
            raise HTTPException(
                status_code=500, detail="Warehouse existence check failed"
            ) from e
        if rows:
            return JSONResponse({"exists": True})
        raise HTTPException(
            status_code=404, detail=f"Table '{model}' not found in warehouse"
        )

    def _board_response(board_path: str, request: Request) -> Response:
        """Serve the board, folder or download at ``/charts/<board_path>``."""
        project: FilesystemProject = app.state.project
        alias_index: AliasIndex = app.state.alias_index

        # /foo.svg, /foo.png, /foo.pdf — render and serve in that format.
        for url_suffix, fmt in _URL_FORMAT_SUFFIXES.items():
            if board_path.endswith(url_suffix):
                base = board_path[: -len(url_suffix)]
                resolved = resolve_directory_url(project, base)
                if isinstance(resolved, list) and resolved:
                    raise HTTPException(
                        status_code=404,
                        detail=f"No board at /{base}/" if base else "No board at /",
                    )
                file_path = (
                    resolved
                    if isinstance(resolved, ProjectPath)
                    else _resolve_board_file_path(project, base)
                )
                raw_variables = variables_from_query_pairs(
                    request.query_params.multi_items()
                )
                return _render_board_file(
                    file_path,
                    raw_variables,
                    project,
                    env=request.state.env,
                    max_workers=app.state.max_workers,
                    clock=clock,
                    result_cache=app.state.result_cache,
                    download_format=fmt,
                    include_nav=app.state.server_nav,
                )

        # /foo.yaml — serve raw YAML source as plain text.
        # Must come before the canonical-form redirect (BOARD_CANDIDATE_SUFFIXES
        # contains .yaml) so it isn't redirected to the HTML render.
        if board_path.endswith(".yaml"):
            base = board_path[: -len(".yaml")]
            raw_file = _resolve_board_file_path(project, base)
            if not raw_file.exists():
                raise HTTPException(
                    status_code=404, detail=f"Board file not found: {raw_file.relpath}"
                )
            return Response(
                content=raw_file.read_text(),
                media_type="text/plain; charset=utf-8",
            )

        # Canonicalize board-file suffixes to the clean URL. The #fragment is
        # client-side, so /a.md#section redirects to /a and the browser re-applies
        # #section against it — fixing anchored markdown links for free.
        for suffix in BOARD_CANDIDATE_SUFFIXES:
            if board_path.endswith(suffix):
                target = f"{_BOARD_ROOT}/{board_path[: -len(suffix)]}"
                return RedirectResponse(
                    url=_with_query(target, request.url.query), status_code=301
                )

        raw_params = variables_from_query_pairs(request.query_params.multi_items())
        download_format = raw_params.pop("format", None)
        # ?_embed renders the board without nav chrome, for a host's modal iframe.
        embed = raw_params.pop("_embed", None) is not None
        variables = raw_params
        # Same-origin navigation can retain its current page until rendering
        # finishes. Direct and external visits need the early loading shell.
        navigation = (
            request.headers.get("sec-fetch-dest") == "document"
            and request.headers.get("sec-fetch-site") != "same-origin"
        )

        resolved = resolve_directory_url(project, board_path)

        def serve_board(file_path: ProjectPath) -> Response:
            alias_errors = alias_index.errors.get(file_path.relpath)
            if alias_errors:
                name = PurePosixPath(file_path.relpath)
                return _render_structured_errors_html(
                    BoardRenderResult(status="failed", validation_errors=alias_errors),
                    request_path=name.name,
                    chrome=_error_nav(
                        file_path.parent,
                        _url_mount_dir(file_path.relpath, project),
                        name.stem,
                        app.state.server_nav and not embed,
                    ),
                    livereload=True,
                )
            if "_window" in request.query_params:
                return _window_response(
                    file_path,
                    request.query_params.multi_items(),
                    variables,
                    project,
                    env=request.state.env,
                    clock=clock,
                    result_cache=app.state.result_cache,
                )
            return _render_board_file(
                file_path,
                variables,
                project,
                env=request.state.env,
                max_workers=app.state.max_workers,
                clock=clock,
                result_cache=app.state.result_cache,
                download_format=download_format,
                include_nav=app.state.server_nav and not embed,
                stream=navigation,
            )

        if isinstance(resolved, ProjectPath):
            return serve_board(resolved)
        if resolved:
            return _render_directory_listing(
                resolved,
                board_path,
                project=project,
                url_mount_dir=_url_mount_dir(resolved[0].relpath, project),
                clock=clock,
                result_cache=app.state.result_cache,
                include_nav=app.state.server_nav,
            )
        file_path = _resolve_board_file_path(project, board_path)
        if not file_path.exists():
            # Board links are written against the board root, so a link to a
            # built-in view or an alias arrives here under /charts/.
            moved = _root_destination(board_path, alias_index)
            if moved is not None:
                return RedirectResponse(
                    url=_with_query(moved, request.url.query), status_code=302
                )
        return serve_board(file_path)

    def _root_response(clean_path: str, request: Request) -> Response:
        """Serve a URL outside ``/charts/``: an alias, a built-in view, or a
        board's name at the root, which redirects to its ``/charts/`` URL."""
        project: FilesystemProject = app.state.project
        alias_index: AliasIndex = app.state.alias_index
        query = request.url.query
        request_url = "/" + clean_path + ("/" if clean_path else "")

        # An alias is checked before any board lookup, so a redirect also wins
        # over a built-in view. 302 (temporary) is the v1 default: browsers
        # don't cache it, so renaming a board later is safe. Per-alias
        # `redirect: 301` for permanent SEO-safe moves is a documented
        # follow-up; it requires a richer alias shape (object with `url` +
        # `redirect` keys) rather than the current plain list[str].
        canonical_url = alias_index.lookup(request_url)
        if canonical_url is not None:
            return RedirectResponse(
                url=_with_query(_BOARD_ROOT + canonical_url, query), status_code=302
            )

        # Built-in registered views (data/inspector routes).
        if _BUILTIN_ROUTER.match(request_url) is not None:
            registered_response = _render_registered_view_response(
                request_path=request_url,
                project=project,
                env=request.state.env,
                result_cache=app.state.result_cache,
                max_workers=app.state.max_workers,
                request_variables=variables_from_query_pairs(
                    request.query_params.multi_items()
                ),
            )
            if registered_response is not None:
                return registered_response

        # /inspect/* paths use built-in template fallback (DuckDB-only).
        if clean_path.startswith("inspect/"):
            variables = variables_from_query_pairs(request.query_params.multi_items())
            variables.pop("format", None)
            variables.pop("_embed", None)
            return _handle_inspect_route(
                clean_path.removeprefix("inspect/"), variables, project
            )

        if _names_a_board(project, clean_path):
            return RedirectResponse(
                url=_with_query(quote(_BOARD_ROOT + request.url.path, safe="/"), query),
                status_code=301,
            )

        # Parameterized alias: only when nothing real is at the URL. A pattern
        # like /milestones/<name> redirects to the board's canonical URL with
        # the captured segment as a query param (?name=...), which the board
        # reads as its variable.
        for canonical, captured in alias_index.match_patterns(request_url):
            # The capture wins over a colliding query param, as it always has:
            # the alias names the board's variable, and a stray `?name=` in the
            # link must not ride along beside it as a second value.
            merged = [
                (key, value)
                for key, value in request.query_params.multi_items()
                if key not in captured
            ] + list(captured.items())
            return RedirectResponse(
                url=_BOARD_ROOT
                + canonical
                + ("?" + urlencode(merged) if merged else ""),
                status_code=302,
            )
        raise HTTPException(status_code=404, detail="Not found")

    @app.get("/{path:path}", response_class=HTMLResponse)
    def get_board(path: str, request: Request) -> Response:
        """Serve boards under ``/charts/``, with query params as variables.

        URL path maps to file path:
            /charts/sales/ → charts/sales.yml
            /charts/reports/q1/ → charts/reports/q1.yml

        Directories show a listing of renderable files and subdirectories.

        Any other path is an alias, a built-in view (``/data/``,
        ``/inspector/``, ``/inspect/<template>/``), or a board's name at the
        root, which redirects to its ``/charts/`` URL.

        Query params become variables:
            /charts/sales/?region=West → variables["region"] = "West"
        """
        clean_path = path.strip("/")
        if ".." in clean_path.split("/"):
            raise HTTPException(
                status_code=403, detail="Path outside project directory"
            )
        if clean_path == CHARTS_SUBDIR or clean_path.startswith(f"{CHARTS_SUBDIR}/"):
            return _board_response(
                clean_path.removeprefix(CHARTS_SUBDIR).strip("/"), request
            )
        return _root_response(clean_path, request)

    return app
