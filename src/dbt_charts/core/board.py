"""Compile + execute + render orchestrator that returns a typed envelope.

`render_dashboard` packages compile errors, chart errors, and warnings into
a `BoardRenderResult` Pydantic model — the shape the CLI render verb, the
MCP tool, and the embedded HTTP server all consume. Callers that want a
raise-on-failure contract instead call `raise_on_dashboard_failure` on the
returned envelope (see `ProjectSession.render_board`).

The agent_api boards module re-exports the public names so callers
reach them via `dbt_charts.agent_api.boards` (the typed-verb surface).
The implementation lives here — top-level under `core` rather than under
`core/render/` — so `core.serve.server` can call it without inverting the
layer stack, and so the `dbt_charts.core.render` function-vs-submodule name
collision doesn't break `mock.patch("dbt_charts.core.X.board.Y")` (a real
CI failure we hit when this module lived at `core/render/dashboard.py`).
"""

from __future__ import annotations

import dataclasses
import functools
import logging
import time
from collections.abc import Callable, Generator
from concurrent.futures import ThreadPoolExecutor, wait
from contextlib import AbstractContextManager, contextmanager, nullcontext
from datetime import datetime
from pathlib import PurePosixPath
from typing import TYPE_CHECKING, Any, Literal, ParamSpec, get_args

_logger = logging.getLogger(__name__)

from pydantic import BaseModel, ConfigDict

from dbt_charts import _engine
from dbt_charts.core.compile import (
    CompileResult,
    compile,
    compile_file,
    focus_on_chart,
)
from dbt_charts.core.compile.config import (
    ProjectSourcesConfig,
    resolve_max_template_output_bytes,
)
from dbt_charts.core.compile.engine import (
    engine_compile_board,
    refusal_diagnostics,
)
from dbt_charts.core.compile.errors import CompilationError
from dbt_charts.core.compile.models.board.normalized import VariableValues
from dbt_charts.core.compile.models.cache import CachePolicy
from dbt_charts.core.compile.parse.source_map import stamp_diagnostics
from dbt_charts.core.compile.template.output_budget import template_output_budget
from dbt_charts.core.diagnostics import (
    ERR_FORMAT_UNSUPPORTED,
    ERR_INPUT_INVALID,
    ERR_INTERNAL,
    Diagnostic,
)
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.chart_data import ChartDataError
from dbt_charts.core.diagnostics.codes_render import ERR_ENGINE_REFUSED
from dbt_charts.core.diagnostics.registry import REGISTRY
from dbt_charts.core.diagnostics.suppression import partition as _partition_warnings
from dbt_charts.core.execute import ExecutionError
from dbt_charts.core.execute.cache_backend import QueryResultCache
from dbt_charts.core.execute.env import ExecEnv
from dbt_charts.core.execute.lookup import (
    Ledger,
    cache_hit_ats,
    query_data_ages,
    replayed_failure_ats,
    warehouse_cache_hit_ats,
)
from dbt_charts.core.execute.plan import ExecContext, make_context, utc_now
from dbt_charts.core.execute.plan_names import document_keys, plan_key
from dbt_charts.core.execute.plan_reader import env_sources
from dbt_charts.core.execute.planned import Planned, plan_board
from dbt_charts.core.execute.query_results import execute
from dbt_charts.core.execute.window import Window, WindowError, WindowRows, slice_rows
from dbt_charts.core.project import (
    CHARTS_SUBDIR,
    BoardFile,
    Project,
    ProjectDirectory,
    ProjectPath,
    board_identity,
    board_slug,
    is_package_relpath,
)

if TYPE_CHECKING:
    from dbt_charts.core.compile.models.board.normalized import Board


from dbt_charts.core.compile.compiler import validate_compiled_queries
from dbt_charts.core.compile.host_facts import sql_host_queries
from dbt_charts.core.compile.image_assets import image_scope
from dbt_charts.core.compile.validate.links import iter_board_links
from dbt_charts.core.dbt_ref_check import check_manifest_refs
from dbt_charts.core.link_targets import check_link_targets
from dbt_charts.core.render import RenderError, render
from dbt_charts.core.render.board_links import LinkContext
from dbt_charts.core.render.dir_context import eager_values, lazy_dir_context
from dbt_charts.core.render.renderer import EVERY_TAB_FORMATS, prefetch_tab_queries
from dbt_charts.core.render.rows_cap import NO_ROW_CAP
from dbt_charts.core.render_format import RenderFormat
from dbt_charts.core.session_time_zone_check import check_session_time_zones

# "failed" — no output produced (board_error, or validation_errors from a failed
#   compile).
# "partial" — output produced, but chart_errors is non-empty.
# "ok" — output produced, no chart errors.
# Warnings never affect status: they're advisory, and suppressed_warnings are
# project-accepted by definition.
RenderStatus = Literal["ok", "partial", "failed"]


class BoardRenderResult(BaseModel):
    model_config = ConfigDict(extra="forbid")

    status: RenderStatus
    # bytes for binary formats (png/pdf); str for text-based; dict for json.
    # MCP callers should not request binary formats — `model_dump_json()` /
    # `json.dumps()` in the MCP dispatcher will fail on bytes at the wire
    # boundary, which is correct behavior.
    data: dict[str, Any] | str | bytes | None = None
    validation_errors: list[Diagnostic] = []
    warnings: list[Diagnostic] = []
    suppressed_warnings: list[Diagnostic] = []
    chart_errors: list[Diagnostic] = []
    board_error: Diagnostic | None = None
    # The `dct serve` / MCP preview URL for this render. Populated only when
    # `server_port` is passed to `render_dashboard` (i.e. `dct serve` and
    # `dct mcp serve`) — its precondition. Cloud never passes `server_port`,
    # so this stays `None` there by design: core builds a bare
    # `http://localhost:<port>/...` URL, and Cloud's dashboard addresses are
    # org/project/branch-scoped and access-controlled, which core has no
    # concept of. Cloud resolves agent-facing dashboard URLs through its own
    # router instead (`search_files`).
    url: str | None = None
    # Per-query (name, data_as_of, policy) records populated on success. Consumed
    # by Cloud's snapshot writer to compute expires_at anchored on actual data age.
    board_query_data_ages: list[tuple[str, datetime, CachePolicy]] = []
    # When each cache hit whose data can be stale (its key folds no content
    # version) was written. `dct render` reports it so a re-render that skipped
    # the warehouse says so.
    warehouse_cache_hit_ats: list[datetime] = []
    # When each cached query failure this render replayed was written;
    # `dct render` reports it so a replayed error is not mistaken for a fresh one.
    replayed_failure_ats: list[datetime] = []
    # Wall time of the pre-render query pass and the result-cache hits the
    # render served; set on success.
    query_ms: float | None = None
    cache_hits: int | None = None
    # Queries of the hidden tabs this render left unexecuted; a host
    # runs them after responding with `prefetch_dashboard`.
    prefetch_query_names: list[str] = []


def raise_on_dashboard_failure(result: BoardRenderResult) -> None:
    """Raise ValueError from a failed BoardRenderResult's error fields; no-op on success.

    Shared translation for callers that want render_dashboard's typed envelope
    surfaced as a plain raise-on-failure contract.
    """
    if result.status != "failed":
        return
    if result.validation_errors:
        errors_str = "\n  ".join(e.message for e in result.validation_errors)
        raise ValueError(f"Compilation errors:\n  {errors_str}")
    if result.board_error is not None:
        # Preserve the render domain as RenderError so callers that classify by
        # exception type keep working; execute/other stay ValueError (the
        # markdown integration catches RenderError but not ExecutionError).
        if REGISTRY.get(result.board_error.code).domain == "render":
            raise RenderError(result.board_error.message)
        raise ValueError(result.board_error.message)
    raise ValueError("Render failed")


def _view_url(
    board_path: ProjectPath,
    variables: dict[str, Any] | None = None,
    *,
    port: int | None,
) -> str | None:
    if port is None:
        return None
    from urllib.parse import urlencode

    relpath = board_path.relpath
    if is_package_relpath(relpath):
        url_path = board_slug(relpath)
    else:
        rel = PurePosixPath(relpath).with_suffix("")
        if rel.is_relative_to(CHARTS_SUBDIR):
            rel = rel.relative_to(CHARTS_SUBDIR)
        url_path = rel.as_posix()
    qs = "?" + urlencode(variables) if variables else ""
    return f"http://localhost:{port}/{url_path}{qs}"


def _charts_meta_default_source(charts_dir: ProjectDirectory) -> str | None:
    """Return the project-level default source declared in ``charts/meta.yml``.

    A pathless in-memory board (``InMemoryBoard(content, path=None)``) compiles
    in isolation, so the on-disk meta.yml cascade never runs. A board that
    inherits its source from ``charts/meta.yml`` (``source: <name>``) would then
    compile as sourceless and fail ``ERR-SOURCE-REQUIRED``. Read that
    project-level default through the ``ProjectDirectory`` abstraction — so it
    works for both the filesystem and a host-injected file plugin (Cloud's git
    backend) — and feed it to the compiler as the host default source.
    """
    from dbt_charts.core.compile.parse.parser import load_yaml_mapping

    for name in ("meta.yml", "meta.yaml"):
        meta_path = charts_dir / name
        if meta_path.exists():
            source = load_yaml_mapping(meta_path.read_text()).get("source")
            return source if isinstance(source, str) else None
    return None


def _check_manifest_refs(result: CompileResult, project: Project) -> None:
    for diagnostic in check_manifest_refs(
        sql_host_queries(result.query_registry), project
    ):
        (result.errors if diagnostic.level == "error" else result.warnings).append(
            diagnostic
        )


def _input_error(message: str) -> BoardRenderResult:
    """Build a BoardRenderResult failure from a plain input-validation message.

    Stamped with ERR-INPUT-INVALID so consumers can distinguish user-supplied
    bad arguments from internal failures.
    """
    return BoardRenderResult(
        status="failed",
        validation_errors=[
            DbtChartsError.from_code(ERR_INPUT_INVALID, message=message).to_diagnostic()
        ],
    )


def _preserved_walk_data(
    output: str | bytes | None, format: str
) -> dict[str, Any] | str | bytes | None:  # type-state: explicit_any — walked payload
    """Convert a data-format walk's raw output into BoardRenderResult.data's shape.

    For a board-level draw failure whose walk still ran (renderer.py's
    board_error branch runs the walk regardless of the draw), ``output`` may
    still hold a payload. ``json.loads`` can fail if that payload was
    truncated by the same fault that set ``board_error``; return ``None``
    rather than raising on top of an already-failed render.
    """
    if output is None:
        return None
    if format in ("json", "data"):
        import json

        try:
            return json.loads(output)
        except ValueError:
            return None
    return output


_RenderDashboardP = ParamSpec("_RenderDashboardP")


def _with_template_output_budget(
    fn: Callable[_RenderDashboardP, BoardRenderResult],
) -> Callable[_RenderDashboardP, BoardRenderResult]:
    """Open template_output_budget() around one call to `fn`.

    A decorator so the ~300-line function body below stays flat: nesting it
    inside an inlined `with` would reindent every line in its span.
    """

    @functools.wraps(fn)
    def wrapper(
        *args: _RenderDashboardP.args, **kwargs: _RenderDashboardP.kwargs
    ) -> BoardRenderResult:
        with template_output_budget(resolve_max_template_output_bytes()):
            return fn(*args, **kwargs)

    return wrapper


def board_warning_codes(board: Board | None) -> dict[str, set[str]]:
    """Each chart's own `warnings_ignore`, by chart id; a failed compile has no *board*."""
    if board is None:
        return {}
    return {
        chart_id: set(chart.warnings_ignore)
        for chart_id, chart in board.charts.items()
        if chart.warnings_ignore
    }


def partition_compile_warnings(
    warnings: list[Diagnostic],
    chart_codes: dict[str, set[str]],
    ignore_codes: set[str] | None,
    project_codes: frozenset[str],
) -> tuple[list[Diagnostic], list[Diagnostic]]:
    """Apply the render-time ignore layers (--ignore-warning, dbt_charts.yml,
    per-chart codes by chart id) to compile warnings."""
    return _partition_warnings(
        warnings,
        cli_codes=ignore_codes or set(),
        project_codes=set(project_codes),
        per_chart_codes=chart_codes,
    )


def _compile_failed(
    result: CompileResult, ignore_codes: set[str] | None, project_codes: frozenset[str]
) -> BoardRenderResult:
    active, suppressed = partition_compile_warnings(
        list(result.warnings),
        board_warning_codes(result.board),
        ignore_codes,
        project_codes,
    )
    return BoardRenderResult(
        status="failed",
        validation_errors=list(result.errors),
        warnings=active,
        suppressed_warnings=[*result.suppressed_warnings, *suppressed],
    )


def _focus(chart: str | None, item: int | None) -> _engine.Focus | None:
    """The one chart or top-level layout item a render draws alone, if either."""
    if chart is not None:
        return _engine.Focus.Chart(chart)
    return None if item is None else _engine.Focus.Item(item)


def plan_for_board(
    board: BoardFile,
    project: Project,
    variables: VariableValues | None,
    builtins: VariableValues | None,
    now: datetime,
    strict: bool,
    active_tab_only: bool,
    only_charts: list[str] | None = None,
    all_queries: bool = False,
    sources: ProjectSourcesConfig | None = None,
    markdown_metadata_table: bool = False,
    focus: _engine.Focus | None = None,
) -> Planned:
    """The engine's compile of *board* and its plan under the caller's values.

    *focus* is the one chart or top-level layout item (a markdown fence) the caller draws alone: the engine
    compiles the board narrowed to it (`focus_on_chart`, `focus_on_item`). One the engine cannot narrow to (a
    chart a nested board declares, or reading a variable one declares) is compiled with the whole board, and
    the plan stays restricted to it, which the router sends to the current renderer.

    *sources* is the registry to compile against when the caller connects (``env_sources``); the
    plan carries it.

    Raises ``_engine.CompileError`` when the engine refuses the board and
    ``ExecutionError`` when it refuses the values."""

    def compile_board(narrowed_to: _engine.Focus | None) -> _engine.CompiledBoard:
        return engine_compile_board(
            board,
            project,
            sources=sources,
            markdown_metadata_table=markdown_metadata_table,
            focus=narrowed_to,
        )

    narrowed = focus is not None
    try:
        compiled = compile_board(focus)
    except _engine.CompileError as refusal:
        if not narrowed or any(
            d["code"] != ERR_ENGINE_REFUSED.code for d in refusal.diagnostics
        ):
            raise
        compiled, narrowed = compile_board(None), False
    return Planned(
        compiled,
        plan_board(
            compiled,
            variables,
            builtins=None if builtins is None else eager_values(builtins),
            now=now,
            strict=strict,
            active_tab_only=active_tab_only,
            only_charts=None
            if isinstance(focus, _engine.Focus.Item) and narrowed
            else only_charts,
            all_queries=all_queries,
        ),
        None if narrowed else only_charts,
        focus.index if narrowed and isinstance(focus, _engine.Focus.Item) else None,
    )


@contextmanager
def _compile_alongside(
    python_compile: Callable[[], CompileResult],
    engine_job: Callable[[], Planned],
    release_thread: Callable[[], None],
) -> Generator[tuple[CompileResult, Callable[[], Planned]]]:
    """Python's compile of a board, with the engine's compile and plan running beside it.

    They run concurrently, so a render's wall time is the slower of the two. The
    second value gives the plan, or raises what the engine raised. The engine's
    thread reads the project through the host, so it calls *release_thread* when
    it is done, and leaving the block waits for it however the caller leaves:
    a host must not see project reads after the render returns.
    """

    def job() -> Planned:
        try:
            return engine_job()
        finally:
            release_thread()

    pool = ThreadPoolExecutor(max_workers=1, thread_name_prefix="dct-plan")
    future = pool.submit(job)
    pool.shutdown(wait=False)
    try:
        yield python_compile(), future.result
    finally:
        wait([future])


def prefetch_dashboard(
    board: BoardFile,
    variables: VariableValues,
    *,
    project: Project,
    env: ExecEnv,
    result_cache: QueryResultCache | None,
    max_workers: int | None = None,
    builtin_variables: VariableValues | None = None,
    compile_result: CompileResult | None = None,
    clock: Callable[[], datetime] = utc_now,
) -> dict[str, Exception | None]:
    """Warm the result cache with the tabs a drawn render of ``board`` skipped.

    Plans ``board`` on its active tabs and runs ``prefetch_tab_queries``: the
    queries of every hidden tab (inner tabs of a hidden tab included) whose cache
    policy sets ``prefetch: true``. Pass the ``compile_result`` the render got to
    skip recompiling. Returns each query's outcome (``None`` or its exception).
    Raises ``CompilationError`` when ``board`` no longer compiles.
    """
    with template_output_budget(resolve_max_template_output_bytes()):
        now = clock()

        def plan_job() -> Planned:
            return plan_for_board(
                board,
                project,
                variables,
                builtin_variables,
                now,
                strict=False,
                active_tab_only=True,
                sources=env_sources(env),
            )

        alongside = (
            nullcontext((compile_result, plan_job))
            if compile_result is not None
            else _compile_alongside(
                lambda: compile_file(board), plan_job, env.release_thread
            )
        )
        with alongside as (result, plan_of):
            if not result.success or result.board is None:
                raise CompilationError("; ".join(e.message for e in result.errors))
            hidden = plan_of().plan["prefetch"]
        # The active-tab plan omits the hidden tabs' queries; the plan that warms
        # them covers every tab under the same values and clock.
        every_tab = plan_for_board(
            board,
            project,
            variables,
            builtin_variables,
            now,
            strict=False,
            active_tab_only=False,
            sources=env_sources(env),
        )
        ctx = make_context(
            every_tab,
            env,
            result_cache=result_cache,
            clock=clock,
            board_slug=board_identity(board.path.relpath)
            if board.path is not None
            else None,
        )
        return prefetch_tab_queries(ctx, Ledger(), hidden, max_workers)


def window_dashboard(
    board: BoardFile,
    query_name: str,
    variables: VariableValues,
    window: Window,
    *,
    project: Project,
    env: ExecEnv,
    result_cache: QueryResultCache | None,
    url_mount_dir: str,
    clock: Callable[[], datetime] = utc_now,
) -> WindowRows:
    """A window of one of ``board``'s query results, under ``variables``.

    The board is planned under the values and built-ins a render of it gets, so
    the query lands on the cache entry that render wrote and the window slices
    its rows without re-running the query.

    Raises:
        CompilationError: ``board`` no longer compiles.
        WindowError: ``board``'s plan holds no query ``query_name`` (a name it
            does not define, or a query without SQL that nothing reads), or
            ``window`` is invalid for its result.
    """
    with template_output_budget(resolve_max_template_output_bytes()):
        result = compile_file(board)
        if not result.success or result.board is None:
            raise CompilationError("; ".join(e.message for e in result.errors))
        compiled = result.board
        try:
            planned = plan_for_board(
                board,
                project,
                variables,
                lazy_dir_context(board.path.parent, url_mount_dir=url_mount_dir)
                if board.path is not None
                else None,
                clock(),
                strict=False,
                active_tab_only=False,
                all_queries=True,
                sources=env_sources(env),
            )
        except _engine.CompileError as refusal:
            raise CompilationError(
                "; ".join(d.message for d in refusal_diagnostics(refusal))
            ) from refusal
        key = plan_key(planned.plan, document_keys(planned.compiled), query_name)
        if key is None:
            raise WindowError(
                f"No query {query_name!r} in this board's plan "
                f"(queries: {sorted(planned.plan['queries'])})."
            )
        ctx = make_context(
            planned,
            env,
            result_cache=result_cache,
            clock=clock,
            board_slug=board_identity(board.path.relpath)
            if board.path is not None
            else None,
        )
        ledger = Ledger()
        rows = execute(ctx, [key], variables, ledger=ledger).execute_query_result(
            key, variables
        )
    return slice_rows(
        rows,
        window,
        compiled.regional.time_zone,
        truncated=key in ledger.truncations,
    )


@_with_template_output_budget
def render_dashboard(
    board: BoardFile | None = None,
    variables: dict[str, Any] | None = None,
    *,
    chart: str | None = None,
    only_charts: list[str] | None = None,
    item: int | None = None,
    project: Project,
    env: ExecEnv | None = None,
    format: str = "json",
    server_port: int | None = None,
    use_cache: bool = True,
    scale: float | None = None,
    as_link: bool = False,
    link_context: LinkContext | None = None,
    result_cache: QueryResultCache | None,
    ignore_codes: set[str] | None = None,
    url_mount_dir: str = "",
    max_workers: int | None = None,
    compile_result: CompileResult | None = None,
    builtin_variables: VariableValues | None = None,
    max_rows_per_query: int = NO_ROW_CAP,
    clock: Callable[[], datetime] = utc_now,
    strict_variables: bool = True,
    markdown_metadata_table: bool = False,
    **render_options: Any,
) -> BoardRenderResult:
    """Validate, compile, and render a dbt charts dashboard.

    Pass ``compile_result`` to skip the compile step when the caller has already
    compiled (e.g. the serve layer compiles once to read the board's theme for
    the nav strip, then renders without recompiling). ``board`` is still used for
    error-file stamping, dir-navigation variables, and the preview URL even when
    ``compile_result`` is supplied — pass both when the caller has a real board
    location alongside a pre-compiled result.

    ``board`` binds the content to compile to its project location (the
    ``charts/meta.yml`` cascade anchor, relative-ref base, and error/link path);
    it does not need to exist on the store (an unsaved buffer compiles fine). A
    ``board.path`` of ``None`` compiles with no cascade and contributes no file
    identity (no preview URL, unstamped errors, no dir-navigation variables).
    ``builtin_variables`` overrides the dir-navigation variables ``render_dashboard``
    otherwise derives from ``board.path`` — pass it when the caller's anchor has its
    own directory-listing semantics.
    ``clock`` is the render's time source, handed to its context.
    ``markdown_metadata_table`` puts a markdown board's front matter above its body, for
    the compile this call makes and for the engine's; a caller that passes its own
    ``compile_result`` passes the same value it compiled that with.
    ``only_charts`` plans only those charts and what they read, for a caller that
    drew a focused board (``compile_result`` narrowed to them); ``chart`` is the
    one-chart case of it.
    ``strict_variables`` rejects a variable the board does not declare, and a
    choice value outside its static options, instead of running the queries as
    if it were never set. A host whose variables are a browser's query string,
    where unrelated parameters are normal, passes ``False``.
    """
    _warnings_ignore = project.warnings_ignore

    # Only a located board contributes a file identity to error stamps and
    # preview URLs; a pathless in-memory board stays unstamped here so its
    # buffer never leaks a fabricated leaf — the cascade still uses board.path.
    file_path: ProjectPath | None = board.path if board is not None else None

    # as_link=True: compile-only path that returns a preview URL without
    # executing queries — the cheap counterpart to a full render. Requires
    # `board` (the URL points at the saved board on disk).
    if as_link:
        if chart is not None:
            # Preview URLs address whole saved boards; a link that silently
            # ignored the focus would be worse than refusing.
            return _input_error("'chart' cannot be combined with as_link=True")
        if board is None or board.path is None:
            # The preview URL points at a saved board on the store; pathless
            # in-memory content has no addressable URL.
            return _input_error("as_link=True requires a located board")
        result = compile_file(board)
        if not result.success:
            return _compile_failed(result, ignore_codes, _warnings_ignore)
        validate_compiled_queries(result)
        _check_manifest_refs(result, project)
        check_session_time_zones(result, project)
        if result.board is not None:
            result.warnings += check_link_targets(
                iter_board_links(result.board), project, board.path.relpath
            )
        if result.errors:
            # Ref/source errors land here: this arm has no execution layer to
            # catch them per chart, and a board that cannot execute must not
            # come back "ok" with a preview URL.
            return _compile_failed(result, ignore_codes, _warnings_ignore)
        active, suppressed = partition_compile_warnings(
            list(result.warnings),
            board_warning_codes(result.board),
            ignore_codes,
            _warnings_ignore,
        )
        return BoardRenderResult(
            status="ok",
            warnings=active,
            suppressed_warnings=[*result.suppressed_warnings, *suppressed],
            url=_view_url(board.path, variables, port=server_port),
        )

    if env is None:
        return _input_error(
            "env is required for full render "
            "(or pass as_link=True with a board for link-only)"
        )

    allowed_formats = frozenset(get_args(RenderFormat))
    if format not in allowed_formats:
        return BoardRenderResult(
            status="failed",
            validation_errors=[
                DbtChartsError.from_code(
                    ERR_FORMAT_UNSUPPORTED, format=format
                ).to_diagnostic()
            ],
        )
    if board is None:
        return _input_error("Must provide 'board': the engine compiles it for the plan")

    _t_start = time.perf_counter()
    if builtin_variables is not None:
        _builtin_variables: VariableValues | None = builtin_variables
    else:
        _board_dir = file_path.parent if file_path is not None else None
        _builtin_variables = (
            lazy_dir_context(_board_dir, url_mount_dir=url_mount_dir)
            if _board_dir is not None
            else None
        )

    def plan_job() -> Planned:
        return plan_for_board(
            board,
            project,
            variables,
            _builtin_variables,
            clock(),
            strict_variables,
            format not in EVERY_TAB_FORMATS,
            only_charts=[chart] if chart is not None else only_charts,
            sources=env_sources(env),
            markdown_metadata_table=markdown_metadata_table,
            focus=_focus(chart, item),
        )

    alongside: AbstractContextManager[tuple[CompileResult, Callable[[], Planned]]]
    if compile_result is not None:
        # validate_compiled_queries/check_manifest_refs below append to
        # errors/warnings/suppressed_warnings/diagnostics in place. A caller
        # that renders the same compile_result more than once (one compile
        # authorizing several renders off it) must get the same answer every
        # time, so this copies the four mutable lists rather than working on
        # the caller's object directly -- board/query_registry/source_map
        # etc. are frozen data every call reads, never appends to.
        result = dataclasses.replace(
            compile_result,
            errors=list(compile_result.errors),
            warnings=list(compile_result.warnings),
            suppressed_warnings=list(compile_result.suppressed_warnings),
            diagnostics=list(compile_result.diagnostics),
        )
        alongside = nullcontext((result, plan_job))
    else:

        def python_compile() -> CompileResult:
            if board.path is not None:
                return compile_file(
                    board, markdown_metadata_table=markdown_metadata_table
                )
            # Pathless in-memory content: no meta.yml cascade to run, so
            # compile the string directly.
            return compile(
                board.content,
                base_dir=project.directory(CHARTS_SUBDIR),
                project_sources=project.sources,
                project_cache=project.cache,
                host_default_source=_charts_meta_default_source(
                    project.directory(CHARTS_SUBDIR)
                ),
            )

        alongside = _compile_alongside(python_compile, plan_job, env.release_thread)
    with alongside as (result, plan_of):
        _t_compile = time.perf_counter()

        if not result.success:
            return _compile_failed(result, ignore_codes, _warnings_ignore)

        validate_compiled_queries(result)
        # Errors this appends are re-derived per chart by DbtRefResolver during
        # execution, which contains them to the failing chart instead of failing the
        # whole board; only WARN-DBT-MANIFEST-MISSING needs the board-level call.
        _check_manifest_refs(result, project)
        check_session_time_zones(result, project)
        if file_path is not None:
            if result.board is not None:
                result.warnings += check_link_targets(
                    iter_board_links(result.board), project, file_path.relpath
                )
        compiled_board = result.board
        if compiled_board is not None and chart is not None:
            # Reuse-by-reference: render one existing chart (with its dependent
            # variables) instead of the whole board. Unknown ids fail loudly with
            # the available chart ids — never fall back to the full dashboard.
            try:
                compiled_board = focus_on_chart(compiled_board, chart)
            except DbtChartsError as exc:
                return BoardRenderResult(
                    status="failed", validation_errors=[exc.to_diagnostic()]
                )
        if compiled_board is None:
            return BoardRenderResult(
                status="failed",
                board_error=DbtChartsError.from_code(
                    ERR_INTERNAL,
                    message="Compilation did not produce a board",
                ).to_diagnostic(
                    file=file_path.relpath if file_path is not None else None
                ),
            )

        # `result.suppressed_warnings` matched a compile-time layer (query-level
        # `ignore:` or meta.yml lint config); `compile_suppressed` matched a
        # render-time layer. Both belong in the result.
    compile_active, compile_suppressed = partition_compile_warnings(
        list(result.warnings),
        board_warning_codes(compiled_board),
        ignore_codes,
        _warnings_ignore,
    )

    from dbt_charts.core.render.render_result import RenderResult as _RenderResult

    render_result: _RenderResult
    ledger = Ledger()
    try:
        try:
            planned = plan_of()
        except _engine.CompileError as refusal:
            return BoardRenderResult(
                status="failed",
                validation_errors=refusal_diagnostics(
                    refusal, None if file_path is None else file_path.relpath
                ),
            )
        # A stored board's file slug goes on every cache entry it writes.
        ctx = make_context(
            planned,
            env,
            use_cache=use_cache,
            result_cache=result_cache,
            clock=clock,
            board_slug=board_identity(file_path.relpath)
            if file_path is not None
            else None,
        )
        # Category colors rank on the board's default view, so a filtered render
        # needs its plan under the defaults too.
        default_view_ctx: ExecContext | None = None
        if variables:
            default_planned = plan_for_board(
                board,
                project,
                None,
                _builtin_variables,
                clock(),
                strict_variables,
                False,
                only_charts=[chart] if chart is not None else only_charts,
                sources=env_sources(env),
                markdown_metadata_table=markdown_metadata_table,
                focus=_focus(chart, item),
            )
            default_view_ctx = dataclasses.replace(
                ctx, plan=default_planned.plan, compiled=default_planned.compiled
            )
        if scale is not None:
            render_options["scale"] = scale
        if link_context is not None:
            render_options["link_context"] = link_context
        _t_execute_start = time.perf_counter()
        with image_scope(project):
            render_result = render(
                compiled_board,
                ctx,
                ledger,
                format=format,
                variables=variables
                or {},  # type-state: silent_fallback — no values is an empty mapping, not masked bad input
                ignore_codes=ignore_codes,
                builtin_variables=_builtin_variables,
                max_workers=max_workers,
                warnings_ignore=_warnings_ignore,
                max_rows_per_query=max_rows_per_query,
                strict_variables=strict_variables,
                default_view_ctx=default_view_ctx,
                **render_options,
            )
        _t_done = time.perf_counter()
        # Render-side diagnostics (a chart runtime error's authored_path, a
        # from-query warning's queries.<name> path, ...) are stamped against
        # the compile-time source map here: render never re-parses the
        # authored text, it reuses the map compile already built.
        stamp_diagnostics(
            render_result.chart_errors,
            result.source_map,
            result.sql_blocks,
            result.container_paths,
        )
        stamp_diagnostics(
            render_result.warnings,
            result.source_map,
            result.sql_blocks,
            result.container_paths,
        )
        stamp_diagnostics(
            render_result.suppressed_warnings,
            result.source_map,
            result.sql_blocks,
            result.container_paths,
        )
        if render_result.board_error is not None:
            stamp_diagnostics(
                [render_result.board_error],
                result.source_map,
                result.sql_blocks,
                result.container_paths,
            )
        _logger.debug(
            "render_dashboard %s compile=%.0fms execute+render=%.0fms total=%.0fms cache=%s",
            format,
            (_t_compile - _t_start) * 1000,
            (_t_done - _t_execute_start) * 1000,
            (_t_done - _t_start) * 1000,
            "on" if result_cache is not None else "off",
        )
        if render_result.board_error is not None:
            return BoardRenderResult(
                status="failed",
                board_error=render_result.board_error,
                data=_preserved_walk_data(render_result.output, format),
                chart_errors=render_result.chart_errors,
                warnings=[*compile_active, *render_result.warnings],
                suppressed_warnings=[
                    *result.suppressed_warnings,
                    *compile_suppressed,
                    *render_result.suppressed_warnings,
                ],
            )
        rendered_output = render_result.output
        if rendered_output is None:
            # board_error guard above returns early; this is unreachable in practice.
            return BoardRenderResult(
                status="failed",
                board_error=DbtChartsError.from_code(
                    ERR_INTERNAL, message="Render produced no output"
                ).to_diagnostic(),
            )
        if format in ("json", "data"):
            import json

            data: dict[str, Any] | str | bytes = json.loads(rendered_output)
        elif isinstance(rendered_output, bytes):
            # Binary formats (png, pdf) — pass bytes through unchanged.
            data = rendered_output
        else:
            data = rendered_output
    except (ExecutionError, RenderError, ChartDataError) as e:
        # What reaches here is what never entered the sizing pass: context
        # construction, and MissingRequiredVariablesError (a RenderError
        # subclass) raised before build_resolved_board is called. Both are
        # board-level fatals with nothing to isolate. A chart's own resolve
        # failure does not reach here — _require_resolved records it and the
        # tile renders as an error.
        fatal_diagnostic = e.to_diagnostic(
            file=file_path.relpath if file_path is not None else None
        )
        stamp_diagnostics(
            [fatal_diagnostic],
            result.source_map,
            result.sql_blocks,
            result.container_paths,
        )
        return BoardRenderResult(
            status="failed",
            board_error=fatal_diagnostic,
            warnings=compile_active,
            suppressed_warnings=[*result.suppressed_warnings, *compile_suppressed],
        )

    url = (
        _view_url(file_path, variables, port=server_port)
        if file_path is not None
        else None
    )
    return BoardRenderResult(
        status="partial" if render_result.chart_errors else "ok",
        data=data,
        chart_errors=render_result.chart_errors,
        warnings=[*compile_active, *render_result.warnings],
        suppressed_warnings=[
            *result.suppressed_warnings,
            *compile_suppressed,
            *render_result.suppressed_warnings,
        ],
        url=url,
        board_query_data_ages=query_data_ages(ledger),
        warehouse_cache_hit_ats=warehouse_cache_hit_ats(ledger),
        replayed_failure_ats=replayed_failure_ats(ledger),
        query_ms=render_result.query_ms,
        cache_hits=len(cache_hit_ats(ledger)),
        prefetch_query_names=sorted(render_result.prefetch_query_names),
    )
