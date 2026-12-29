"""dbt_charts renderer module.

Stage: RENDER
Purpose: Render compiled boards to various output formats.

Entry Points:
    - render(ctx, ledger, format, variables, **options) -> RenderResult
    - render_chart(chart, data, **options) -> str

This is the main rendering orchestration module. It:
1. Reads the engine's compile of the board and its plan from the context
2. Delegates SVG rendering to boards.py
3. Delegates format conversion to converters/
4. Produces output in requested format

Dependencies:
    - dbt_charts.execute (for ExecContext, Ledger)
    - .boards (for SVG rendering)
    - .charts (for chart rendering)
    - .converters (for format conversion)
"""

from __future__ import annotations

import contextlib
import contextvars
import json
import logging
import time
from collections.abc import Generator
from concurrent.futures import ThreadPoolExecutor
from typing import Any

from dbt_charts import _engine
from dbt_charts.core.config import (
    get_geo_sources,
    get_project_fit_width_max_percent,
    resolve_max_workers,
)
from dbt_charts.core.diagnostics import ERR_INTERNAL, Diagnostic
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.suppression import partition as _partition_warnings
from dbt_charts.core.execute.cache_backend import ResultRows
from dbt_charts.core.execute.column_formats import (
    dbt_column_descriptions,
    dbt_column_formats,
)
from dbt_charts.core.execute.linked_legend import read_linked_legends
from dbt_charts.core.execute.lookup import Ledger, lookup_names
from dbt_charts.core.execute.plan import ExecContext
from dbt_charts.core.execute.plan_reader import (
    board_clock as plan_clock,
    plan_variables,
)
from dbt_charts.core.execute.query_results import QueryResults, collect
from dbt_charts.core.execute.result_refs import result_refs
from dbt_charts.core.execute.rows_wire import JsonDict, dataset_wire, json_default
from dbt_charts.core.execute.run import Failed, run_misses
from dbt_charts.core.render.board_facts import BoardFacts
from dbt_charts.core.render.board_variables import (
    dropped_variables,
)
from dbt_charts.core.render.boards import (
    engine_board_svg,
)
from dbt_charts.core.render.chart.table_text_lines import collect_table_text_lines
from dbt_charts.core.render.controls import (
    interactive_controls,
    page_runtime,
)
from dbt_charts.core.render.converters import export_svg, to_html
from dbt_charts.core.render.dir_context import engine_values
from dbt_charts.core.render.engine import query_truncations
from dbt_charts.core.render.engine_cell import (
    EngineBoard,
    engine_board,
    note_derived_metadata,
    note_format_errors,
)
from dbt_charts.core.render.engine_router import current_run_input, require_plan_under
from dbt_charts.core.render.engine_warnings import collect_engine_warnings
from dbt_charts.core.render.errors import (
    FormatError,
    MissingRequiredVariablesError,
    MissingVariable,
    RenderError,
)
from dbt_charts.core.render.link_facts import with_link_schema
from dbt_charts.core.render.render_result import RenderResult
from dbt_charts.core.render.rows_cap import NO_ROW_CAP
from dbt_charts.core.render.svg_utils import strip_pagination_chrome
from dbt_charts.core.render.thumbnail import cartoonize
from dbt_charts.core.render.variables_resolve import host_option_cells
from dbt_charts.core.template.absent import variable_value_is_absent
from dbt_charts.core.template.daterange import board_clock
from dbt_charts.core.template.variables import (
    VariableValues,
    check_option_values,
    parse_variable_json_strings,
    stale_option_values,
)

_logger = logging.getLogger(__name__)

# Formats whose payload is a layout-tree walk instead of the drawn svg — every
# format still draws the board once (below) so the measurement-warning family
# and ERR-CHART-PAINTED-NO-MARKS are detected the same way regardless of format.
#
# Every one of them prints every tab, not just the one a tabs layout shows.
EVERY_TAB_FORMATS = frozenset({"json", "text", "text-data", "yaml", "data", "terminal"})


#: The formats the engine writes as documents, by the typed request each one is.
_ENGINE_DOCUMENTS = {
    "json": _engine.Format.Json,
    "yaml": _engine.Format.Yaml,
    "data": _engine.Format.Data,
    "text": _engine.Format.Text,
    "text-data": _engine.Format.Text,
    "terminal": _engine.Format.Text,
}


@contextlib.contextmanager
def _draw_captures(format: str, controls: bool) -> Generator[dict[str, list[str]]]:
    """The sinks one draw records into: the lines each table adds to the plain-text rendering."""
    with (
        collect_table_text_lines() as table_text_lines,
        interactive_controls(controls),
        page_runtime(format == "html"),
    ):
        yield table_text_lines


def _collect_default_view(
    ctx: ExecContext,
    default_ctx: ExecContext | None,
    query_names: set[str],
    max_workers: int,
) -> _engine.DefaultView:
    """The rows of the plan's ``default_view`` under the board's variable defaults, as the
    engine ranks category colors from them; ``SameAsRun`` when there is no second view to
    read: no context for it, or the render already runs under the defaults (then the one
    collection is the cached call). A query whose default read fails is left out: its chart
    ranks from the rows it draws."""
    if default_ctx is None:
        return _engine.DefaultView.SameAsRun()
    default_variables = plan_variables(default_ctx.plan)
    if default_variables == plan_variables(ctx.plan):
        return _engine.DefaultView.SameAsRun()
    ledger = Ledger()
    names = query_names & set(default_ctx.plan["queries"])
    found = lookup_names(default_ctx, ledger, names, resume_incremental=False)
    outcomes = run_misses(default_ctx, ledger, found, max_workers)
    collected = collect(default_ctx, ledger, found, outcomes, default_variables)
    rows: dict[str, ResultRows] = {}
    for key in ctx.plan["default_view"]:
        try:
            rows[key] = collected.execute_query_result(key, default_variables)
        except DbtChartsError:
            continue
    if (capture := current_run_input()) is not None:
        capture.record_default_view(rows, result_refs(default_ctx, names))
    return _engine.DefaultView.Rows(
        _engine.Datasets({key: result.engine_rows for key, result in rows.items()})
    )


def prefetch_tab_queries(
    ctx: ExecContext,
    ledger: Ledger,
    names: list[str],
    max_workers: int | None = None,
) -> dict[str, Exception | None]:
    """Run the queries of the hidden tabs that a drawn render left cold.

    A drawn render executes only the tabs it shows; this runs *names*, the
    queries of the rest whose cache policy sets ``prefetch: true`` (the active-tab
    plan's ``prefetch``), so the click that opens one finds its rows in the result
    cache. *ctx* holds a plan of every tab, since the active-tab plan omits them;
    it carries the variables and built-ins the render got, so the queries render
    to the same SQL and land on the same cache keys. Cached queries are skipped, misses run in
    parallel through ``run_misses`` with its per-query guards, and a failure is
    returned in the per-query outcome rather than raised: the click re-runs that
    query and reports it.
    """
    found = lookup_names(ctx, ledger, names, resume_incremental=False)
    outcomes = run_misses(ctx, ledger, found, resolve_max_workers(max_workers))
    errors: dict[str, Exception | None] = {
        name: outcome.error if isinstance(outcome, Failed) else None
        for name, outcome in outcomes.items()
    }
    for name, exc in errors.items():
        if exc is not None:
            _logger.warning("prefetch of query %r failed: %s", name, exc)
    return errors


def render(
    ctx: ExecContext,
    ledger: Ledger,
    format: str = "svg",
    variables: VariableValues | None = None,
    ignore_codes: set[str] | None = None,
    builtin_variables: VariableValues | None = None,
    max_workers: int | None = None,
    warnings_ignore: frozenset[str] = frozenset(),
    max_rows_per_query: int = NO_ROW_CAP,
    strict_variables: bool = True,
    default_view_ctx: ExecContext | None = None,
    dropped: frozenset[str] = frozenset(),
    **options: Any,
) -> RenderResult:
    facts = BoardFacts.of(ctx.compiled)
    with (
        facts.language(),
        dropped_variables(dropped),
        board_clock(plan_clock(ctx.plan)),
    ):
        return _render(
            facts,
            ctx,
            ledger,
            format,
            variables,
            ignore_codes,
            builtin_variables,
            max_workers,
            warnings_ignore,
            max_rows_per_query,
            strict_variables,
            default_view_ctx,
            **options,
        )


def _render(
    facts: BoardFacts,
    ctx: ExecContext,
    ledger: Ledger,
    format: str,
    variables: VariableValues | None,
    ignore_codes: set[str] | None,
    builtin_variables: VariableValues | None,
    max_workers: int | None,
    warnings_ignore: frozenset[str],
    max_rows_per_query: int,
    strict_variables: bool,
    default_view_ctx: ExecContext | None,
    **options: Any,  # type-state: explicit_any — render()'s own pass-through options
) -> RenderResult:
    """Render a compiled board.

    Stage: RENDER (Main Entry Point)

    This is the main rendering function. It walks the layout structure,
    renders each chart (triggering lazy query execution), and produces
    output in the requested format.

    Args:
        facts: What the render reads of the compiled board
        ctx: The render's context: its board, registry, result cache and clock
        ledger: What the render's queries accumulate (memo, errors, data ages)
        format: Output format (svg, html, png, pdf, thumbnail, terminal, json, text, text-data, yaml, data)
        variables: Variable values for queries
        ignore_codes: Caller-supplied set of warning codes to suppress (CLI seam).
        builtin_variables: Pre-computed built-in variables (e.g. dir-navigation
            context from ``lazy_dir_context``) injected UNDER user variables so
            user-declared variables take precedence.  Computed by callers that
            have a real board file location (render_dashboard); omit for in-memory
            boards or inspect renders.
        default_view_ctx: The context of this board planned under its variables'
            defaults. When the render's variables differ from them, the queries of
            the drawn charts also run under the defaults, and category colors rank
            on those rows, so a filter never reshuffles them. None ranks colors on
            the rows drawn.
        warnings_ignore: Project-level warning codes to suppress. Callers resolve
            these before calling render() — typically via ``ProjectSession.warnings_ignore``
            or get_project_warnings_ignore(). Defaults to frozenset() (no suppression).
        max_rows_per_query: Cap on rows embedded per chart in the data-bearing
            formats (json/text/yaml); each truncation is declared in the output
            (``rows_truncated`` record / comment header). Defaults to
            ``NO_ROW_CAP`` (embed all rows). Other formats ignore it.
        **options: Format-specific options
            - background: Background color
            - scale: Scale factor (for png)
            - grid: Show grid overlay (for debugging)
            - controls: Host can re-run queries, so ship the control runtime
            - standalone: Output will be opened with no host, so carry the font
              bytes inline instead of naming /static/fonts/ (html and svg only)

    Returns:
        RenderResult with:
            - output: rendered content (str or bytes)
            - chart_errors: per-chart runtime failures (board still rendered)
            - board_error: post-validation fatal (None when render succeeded)
            - warnings: active (non-suppressed) warnings
            - suppressed_warnings: warnings dropped by any ignore layer

    Raises:
        RenderError: If a board-level invariant is violated before rendering starts
        FormatError: If format is unknown
    """
    # Compile warns on orphans; render hard-fails the empty-layout-with-charts
    # case so the dashboard never silently renders with nothing visible.
    if facts.document["charts"] and not facts.document["layout"]["items"]:
        from dbt_charts.core.diagnostics import ERR_NO_LAYOUT

        chart_list = ", ".join(sorted(facts.document_charts))
        raise RenderError.from_code(ERR_NO_LAYOUT, charts=chart_list)

    variable_registry = facts.variables
    parsed_variables = parse_variable_json_strings(variables or {})
    # What the plan bound for every declared variable, beside the caller's values the
    # board does not declare (a viewer's URL parameter, a chart's legend view).
    merged_variables: VariableValues = {
        **parsed_variables,
        **plan_variables(ctx.plan),
    }

    # Board-level precondition: required variables must have a value before any query runs.
    missing = [
        MissingVariable(
            key=name,
            label=var["label"],
            notes=var["notes"],
            input_type=var["input"],
        )
        for name, var in variable_registry.items()
        if var["required"] and variable_value_is_absent(merged_variables.get(name))
    ]
    if missing:
        raise MissingRequiredVariablesError(missing)

    # Resolve max_workers: explicit param → DCT_MAX_WORKERS env var → config default.
    resolved_max_workers = resolve_max_workers(max_workers)

    # Pre-render query execution — authoritative, not a fallback.
    # Queries run BEFORE the engine draws, which reads the collected results
    # from ``QueryResults`` without executing.
    # Cache-hit pre-pass: queries already in cache are resolved synchronously
    # so they never occupy a worker thread or wait behind slow warehouse misses.
    # Only misses go to the ThreadPoolExecutor.
    # A failed query is collected as its error, so reading it during the render
    # walk raises that error instead of re-executing.  The render walk never
    # retries a failed query.
    #
    # The plan holds the queries of the tabs the render draws: a drawn format
    # shows one tab per tabs layout, and the formats that print every tab plan
    # them all. A selection naming no tab is refused by the plan, and the engine
    # leaves a hidden tab out of its strip.
    prefetch_query_names = frozenset(ctx.plan["prefetch"])
    query_names = set(ctx.plan["reads"])
    tab_variables = facts.tab_variables
    # A variable on a hidden tab is absent from the plan with its options query,
    # so its value is checked once its tab is open.
    choice_registry = {
        name: var
        for name, var in variable_registry.items()
        if name not in tab_variables and name in ctx.plan["variable_queries"]
    }
    # An override of a variable is checked against its options, so the
    # query behind them is collected too.
    query_names |= {
        option_query
        for name, var in choice_registry.items()
        if name in parsed_variables and (option_query := var["options_query"])
    }
    query_started = time.perf_counter()

    # Partition: hits are served from the memo or store, only misses go to the
    # pool, and a cached failure is replayed per chart. collect then folds
    # all three into the QueryResults render reads.
    found = lookup_names(ctx, ledger, query_names, resume_incremental=False)
    if (capture := current_run_input()) is not None:
        capture.refs = result_refs(ctx, query_names)
    outcomes = run_misses(ctx, ledger, found, resolved_max_workers)
    results = collect(ctx, ledger, found, outcomes, merged_variables)
    if not strict_variables:
        # A live host's dependent select keeps its value when the parent
        # changes. The caller drops the last one its refreshed options no longer
        # hold and renders again, so an earlier select wins over a later one.
        try:
            stale = stale_option_values(
                {name: var["input"] for name, var in choice_registry.items()},
                parsed_variables,
                lambda name: host_option_cells(
                    name, choice_registry[name], results, merged_variables
                ),
            )
        except DbtChartsError as e:
            return RenderResult(output=None, board_error=e.to_diagnostic())
        if stale:
            return RenderResult(stale_variable=stale[-1])
    results = with_link_schema(results, ctx, facts, merged_variables)
    # Neither read needs the other's rows, so they share one round trip.
    with ThreadPoolExecutor(max_workers=1) as pool:
        legends = pool.submit(
            contextvars.copy_context().run,
            read_linked_legends,
            ctx,
            resolved_max_workers,
        )
        default_view = _collect_default_view(
            ctx, default_view_ctx, query_names, resolved_max_workers
        )
        linked_legends = legends.result()
    query_ms = (time.perf_counter() - query_started) * 1000
    # Option queries have run for the board's own controls, so their rows cost
    # nothing more to check a query-backed select against. A tab
    # variable's options are its tabs: an unknown tab is ERR-TAB-UNKNOWN, raised
    # by the plan with the slugs.
    if strict_variables:
        check_option_values(
            {name: var["input"] for name, var in choice_registry.items()},
            parsed_variables,
            lambda name: host_option_cells(
                name, choice_registry[name], results, merged_variables
            ),
        )

    render_sinks = contextlib.ExitStack()
    engine = EngineBoard(
        _expression_compile(ctx, merged_variables, results),
        ctx.plan,
        results.results,
        results.errors,
        frozenset(parsed_variables),
        {}
        if builtin_variables is None
        else engine_values(
            builtin_variables,
            lambda: json.dumps([facts.document, facts.host["queries"]]),
        ),
        ctx.rendered_at,
        options.get("link_context"),
        get_geo_sources(ctx.env.project),
        only_charts=ctx.only_charts,
        item_focus=ctx.item_focus,
        routing_key=ctx.routing_key,
        default_view=default_view,
        linked_legends=linked_legends,
    )
    if format in ("text", "text-data", "terminal"):
        engine.formats = [_ENGINE_DOCUMENTS[format](max_rows_per_query)]
    render_sinks.enter_context(engine_board(engine))
    render_sinks.enter_context(query_truncations(results.truncations))

    # Per-chart error collector: single append site in render_chart_item.
    # All formats share this collector so callers get chart_errors regardless of format.
    error_collector: list[Diagnostic] = []

    # The engine's finished warnings for the draw, once the engine has drawn.
    engine_warnings = render_sinks.enter_context(collect_engine_warnings())

    def _reset_contexts() -> None:
        render_sinks.close()

    # Interactivity is opt-in and only meaningful on a host that can re-run the queries
    # behind a control (`dct serve`, Cloud, Playground). This switches on the payload a
    # runtime needs and an artifact cannot use, and draws the filter strip as the grid
    # the runtime overlays; an export draws it as one line of read-out.
    controls = options.get(
        "controls", False
    )  # type-state: silent_fallback — opt-in host flag, absent means off

    def _failed_before_draw(error: Diagnostic) -> RenderResult:
        # No draw ran, so there is nothing to detect warnings against.
        _reset_contexts()
        return RenderResult(
            query_ms=query_ms,
            prefetch_query_names=prefetch_query_names,
            output=None,
            chart_errors=error_collector,
            payload_errors=error_collector,
            board_error=error,
            warnings=[],
            suppressed_warnings=[],
        )

    # The derived column formats every drawing path reads.
    try:
        note_derived_metadata(
            dbt_column_formats(results, merged_variables),
            dbt_column_descriptions(results, merged_variables),
        )
        note_format_errors(results.column_format_errors)
    except DbtChartsError as e:
        return _failed_before_draw(e.to_diagnostic())
    except Exception as e:  # noqa: BLE001 — any crash is this board's ERR-INTERNAL, not a server error
        return _failed_before_draw(RenderError.from_unexpected(e).to_diagnostic())

    _per_chart_codes: dict[str, set[str]] = {
        chart_id: set(codes)
        for chart_id, codes in facts.host["warnings_ignore"].items()
    }

    def _finalize_warnings() -> tuple[list[Diagnostic], list[Diagnostic]]:
        if engine_warnings.found is None:
            raise RenderError.from_code(
                ERR_INTERNAL,
                message="no route recorded the engine's warnings for this render",
            )
        return _partition_warnings(
            engine_warnings.found,
            cli_codes=ignore_codes or set(),
            project_codes=set(warnings_ignore),
            per_chart_codes=_per_chart_codes,
        )

    # SVG canvas background: the API override wins, else the board's own, which the engine
    # reads off the compiled board (the theme default or the authored override, merged).
    override = options.get("background")
    if override is None:
        background: str | None = "own"
    else:
        background = None if override == "transparent" else override
    grid_enabled = options.get(
        "grid", False
    )  # type-state: silent_fallback — debug overlay flag, absent means off
    margins_enabled = options.get(
        "margins", False
    )  # type-state: silent_fallback — debug overlay flag, absent means off
    spacing_enabled = options.get(
        "spacing", False
    )  # type-state: silent_fallback — debug overlay flag, absent means off
    # An artifact nobody serves has to carry its own fonts: `/static/fonts/…` is
    # root-relative and resolves only while a server is running, so a file on disk, in
    # a mailbox or in a bucket paints in fallback type at wrap points measured for a
    # font it isn't using. `standalone` is the caller saying the output will be opened
    # without a host — `dct render` writing files sets it; a live host does not. `svg`
    # is included because it is what `dct render` writes by default, and a `.svg`
    # opened from disk needs its fonts exactly as much as an HTML page does. The visual
    # goldens render through `format="svg"` too but never set the flag, so they stay
    # on URLs and the golden tree carries no payloads.
    #
    # png/pdf are excluded whatever the flag says: they go through resvg, which binds
    # fonts from the registered font directory and never reads @font-face, so base64
    # in the SVG it rasterizes would be bytes nothing reads.
    embed_fonts = format in ("html", "svg") and bool(options.get("standalone"))

    # Draw the board once; output formats only wrap or convert it. It is drawn by the
    # engine from the compiled model. The formats that walk every tab write their payload as a separate
    # document below; the draw fills the capture sinks and the error collector.
    #
    # A board-level failure in the draw does NOT return immediately: a data format's
    # walk below is independent of the draw, so it may still produce a real payload.
    # board_error is recorded and the walk still runs; only the SVG-family formats,
    # which have no other source of output, return early on it, further down.
    svg_content: str | None = None
    board_error: Diagnostic | None = None
    table_text_lines: dict[str, list[str]] = {}
    try:
        with _draw_captures(format, controls) as table_text_lines:
            require_plan_under(engine, facts, parsed_variables)
            svg_content = engine_board_svg(
                facts,
                results,
                merged_variables,
                background,
                grid_enabled,
                margins_enabled,
                spacing_enabled,
                embed_fonts,
                error_collector,
            )
    except DbtChartsError as e:
        # Board-level fatal: a render-domain code escaped chart isolation (e.g.
        # ERR_NO_LAYOUT, MissingRequiredVariablesError). Surface as board_error so
        # callers see the structured code unwrapped.
        board_error = e.to_diagnostic()
    except Exception as e:  # noqa: BLE001 — any crash is this board's ERR-INTERNAL, not a server error
        board_error = RenderError.from_unexpected(e).to_diagnostic()
    finally:
        _reset_contexts()

    if board_error is not None and engine_warnings.found is None:
        # The draw failed before the engine raised anything: a board that failed has nothing to relay.
        engine_warnings.found = []
    render_warnings, suppressed_warnings = _finalize_warnings()

    if format in EVERY_TAB_FORMATS:
        # svg_content above ran purely to populate the capture sinks and
        # error_collector; the actual payload is this separate, lightweight
        # walk of the normalized layout tree, which fails per chart into its
        # own list (also embedded inline in the payload, by the engine). The two streams are merged by chart rather than
        # concatenated: they read the same collected error by different
        # doors — the draw keyed by query name, the walk by chart id (and
        # resolving runtime inputs on the way) — so a broken chart normally
        # fails in both and concatenating would report it twice. A chart that
        # fails only in the walk (a resolve failure) still has to reach
        # `chart_errors`: it is what `board.py` reads to call a render
        # "partial", so dropping it would return status "ok" for a payload
        # that carries an error inline.
        #
        # The walk runs even when the draw above failed board-level
        # (board_error is set): it takes no input from the draw, so a draw
        # failure doesn't imply a walk failure. An exception escaping the
        # walk itself (e.g. a payload holding a value its serializer can't
        # handle) is caught here rather than left to propagate — a draw's
        # board_error, if one is already set, takes priority over a fresh one
        # from the walk, since the draw's failure is the more fundamental one.
        _data_format_errors: list[Diagnostic] = []
        output: str | None = None
        try:
            # json, yaml, data, text and terminal are the engine's documents; yaml,
            # text and terminal are laid out by the host ('text-data' is 'text' with
            # its queries' rows appended; terminal reads the text document).
            if format in _ENGINE_DOCUMENTS:
                document = engine.document(
                    engine.formats[0]
                    if engine.formats
                    else _ENGINE_DOCUMENTS[format](max_rows_per_query)
                )
                if format == "yaml":
                    from dbt_charts.core.render.yaml_format import board_yaml

                    output = board_yaml(document)
                elif format == "terminal":
                    from dbt_charts.core.render.terminal import board_terminal

                    output = board_terminal(
                        document,
                        facts.host["regional"]["format_locale"],
                        options.get("width"),
                        options.get("height"),
                    )
                elif format in ("text", "text-data"):
                    from dbt_charts.core.render.engine_router import (
                        engine_error,
                        failure_diagnostic,
                    )
                    from dbt_charts.core.render.text_format import (
                        board_text,
                        text_chart_errors,
                    )

                    output = board_text(
                        document,
                        include_data=(format == "text-data"),
                        table_text_lines=table_text_lines,
                    )
                    for chart_id, code, fields in text_chart_errors(document):
                        failed = failure_diagnostic(
                            facts, engine, chart_id, engine_error(code, fields)
                        )
                        if failed is None:
                            raise RenderError.from_code(
                                ERR_INTERNAL,
                                message=(
                                    f"the text names an error for chart {chart_id!r}, "
                                    "which the board does not hold"
                                ),
                            )
                        _data_format_errors.append(failed)
                else:
                    output = document
        except DbtChartsError as e:
            if board_error is None:
                board_error = e.to_diagnostic()
        except Exception as e:  # noqa: BLE001 — any crash is this board's ERR-INTERNAL, not a server error
            if board_error is None:
                board_error = RenderError.from_unexpected(e).to_diagnostic()
        if format in ("text", "text-data") and output is not None:
            # Warnings live in render_warnings (computed above, outside this
            # format-specific walk) — appended here rather than threaded into
            # board_text.
            from dbt_charts.core.render.text_format import render_warnings_section

            output += render_warnings_section(render_warnings)
        # Keyed on (fields["chart_id"], code) — chart_id is the identity
        # channel both streams stamp (chart_diagnostics.stamp_chart_diagnostic;
        # `Diagnostic.chart` is not set on either side of this merge), but a
        # chart id is unique only within one board, not across a nested-board
        # tree, so two *different* charts sharing an id would collide on
        # chart_id alone.
        _drawn_errors = {(d.fields.get("chart_id"), d.code) for d in error_collector}
        error_collector.extend(
            d
            for d in _data_format_errors
            if (d.fields.get("chart_id"), d.code) not in _drawn_errors
        )
        return RenderResult(
            query_ms=query_ms,
            prefetch_query_names=prefetch_query_names,
            output=output,
            chart_errors=error_collector,
            payload_errors=_data_format_errors,
            board_error=board_error,
            warnings=render_warnings,
            suppressed_warnings=suppressed_warnings,
        )

    if board_error is not None:
        # No fallback payload for the SVG-family formats (svg/html/png/pdf) —
        # the payload IS the drawing this pass failed to produce.
        return RenderResult(
            query_ms=query_ms,
            prefetch_query_names=prefetch_query_names,
            output=None,
            chart_errors=error_collector,
            payload_errors=error_collector,
            board_error=board_error,
            warnings=render_warnings,
            suppressed_warnings=suppressed_warnings,
        )
    if svg_content is None:
        raise AssertionError("board_error is None only when the draw succeeded")

    # Convert to requested format. svg/html/png/pdf: the payload IS the
    # drawing (svg_content), so payload_errors always equals chart_errors.
    if format == "svg":
        return RenderResult(
            query_ms=query_ms,
            prefetch_query_names=prefetch_query_names,
            output=svg_content,
            chart_errors=error_collector,
            payload_errors=error_collector,
            warnings=render_warnings,
            suppressed_warnings=suppressed_warnings,
        )

    elif format == "html":
        # 'background' is an SVG canvas override callers pass through
        # options, not a to_html() option — to_html() reads the HTML page
        # background separately, off the rendered SVG's own
        # data-dbt-page-background attribute, unaffected by this override.
        html_options = {k: v for k, v in options.items() if k != "background"}
        html_output = to_html(
            svg_content,
            fit_width_max_percent=get_project_fit_width_max_percent(ctx.env.project),
            **html_options,
        )
        return RenderResult(
            query_ms=query_ms,
            prefetch_query_names=prefetch_query_names,
            output=html_output,
            chart_errors=error_collector,
            payload_errors=error_collector,
            warnings=render_warnings,
            suppressed_warnings=suppressed_warnings,
        )

    elif format == "png":
        return RenderResult(
            query_ms=query_ms,
            prefetch_query_names=prefetch_query_names,
            output=export_svg(svg_content, "png", options.get("scale")),
            chart_errors=error_collector,
            payload_errors=error_collector,
            warnings=render_warnings,
            suppressed_warnings=suppressed_warnings,
        )

    elif format == "pdf":
        return RenderResult(
            query_ms=query_ms,
            prefetch_query_names=prefetch_query_names,
            output=export_svg(svg_content, "pdf"),
            chart_errors=error_collector,
            payload_errors=error_collector,
            warnings=render_warnings,
            suppressed_warnings=suppressed_warnings,
        )

    elif format == "thumbnail":
        return RenderResult(
            query_ms=query_ms,
            prefetch_query_names=prefetch_query_names,
            output=cartoonize(strip_pagination_chrome(svg_content)),
            chart_errors=error_collector,
            payload_errors=error_collector,
            warnings=render_warnings,
            suppressed_warnings=suppressed_warnings,
        )

    else:
        from dbt_charts.core.diagnostics import ERR_FORMAT_UNSUPPORTED

        raise FormatError.from_code(ERR_FORMAT_UNSUPPORTED, format=format)


__all__ = [
    "render",
]


def _expression_compile(
    ctx: ExecContext, variables: VariableValues, results: QueryResults
) -> _engine.CompiledBoard:
    """The board's compile with its style expressions read over this run's variable values and
    query rows; a board with none draws from the compile its plan came from."""
    expressions = ctx.plan["expressions"]
    if expressions is None:
        return ctx.compiled
    if ctx.recompile is None:
        raise RenderError.from_code(
            ERR_INTERNAL,
            message="the board's style expressions need a compile this host cannot make",
        )
    queries: JsonDict = {}
    for name in expressions["queries"]:
        result = results.execute_query_result(name, variables)
        queries[name] = dataset_wire(result.rows, result.schema)
    return ctx.recompile(
        json.dumps(
            {"variables": dict(variables), "queries": queries},
            default=json_default,
            allow_nan=False,
        )
    )
