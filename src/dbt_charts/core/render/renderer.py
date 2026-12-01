"""dbt_charts renderer module.

Stage: RENDER
Purpose: Render compiled boards to various output formats.

Entry Points:
    - render(board, ctx, ledger, format, variables, **options) -> str | bytes
    - render_chart(chart, data, **options) -> str

This is the main rendering orchestration module. It:
1. Takes a Board from compile stage
2. Delegates SVG rendering to boards.py
3. Delegates format conversion to converters/
4. Produces output in requested format

Dependencies:
    - dbt_charts.compile (for Board, Chart)
    - dbt_charts.execute (for ExecContext, Ledger)
    - .boards (for SVG rendering)
    - .charts (for chart rendering)
    - .converters (for format conversion)
"""

from __future__ import annotations

import contextlib
import logging
import time
from collections.abc import Generator
from typing import Any, NamedTuple

from dbt_charts import _engine
from dbt_charts.core.compile.config import (
    get_rendering_config,
    resolve_max_workers,
)
from dbt_charts.core.compile.models.board.normalized import (
    Board,
    Layout,
    TitleShift,
    VariableValues,
)
from dbt_charts.core.compile.models.board.resolved import (
    ResolvedBoard,
    ResolvedLayout,
)
from dbt_charts.core.compile.models.chart.normalized import (
    NON_ASPECT_RATIO_TYPES,
    AreaChart,
    BarChart,
    LineChart,
    ScatterChart,
)
from dbt_charts.core.compile.models.chart.resolved import ResolvedChart
from dbt_charts.core.compile.models.primitives import PieMode
from dbt_charts.core.compile.template.daterange import (
    BoardClock,
    board_clock,
    current_board_clock,
)
from dbt_charts.core.compile.template.variables import (
    check_option_values,
    normalize_render_values,
    parse_variable_json_strings,
    variable_value_is_absent,
)
from dbt_charts.core.diagnostics import ERR_INTERNAL, Diagnostic
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.suppression import partition as _partition_warnings
from dbt_charts.core.execute.category_colors import DefaultView
from dbt_charts.core.execute.collect import (
    collect_layout_chart_query_names,
)
from dbt_charts.core.execute.column_formats import dbt_column_formats
from dbt_charts.core.execute.lookup import Ledger, lookup_names
from dbt_charts.core.execute.plan import ExecContext
from dbt_charts.core.execute.query_results import DrawnResults, collect
from dbt_charts.core.execute.run import Failed, run_misses
from dbt_charts.core.render.board_variables import (
    board_variables,
    context_variables,
    daterange_presets,
    overridden_variables,
    variable_defs,
    variable_options,
)
from dbt_charts.core.render.boards import (
    engine_board_svg,
    legacy_board_svg,
)
from dbt_charts.core.render.chart.automatic_link import with_link_schema
from dbt_charts.core.render.chart.bind_diagnostics import (
    BoundDiagnostics,
    collect_bound_diagnostics,
)
from dbt_charts.core.render.chart.geometry_warnings import (
    GeometryWarnings,
    collect_geometry_warnings,
    record_legend_width_fallbacks,
)
from dbt_charts.core.render.chart.spec_builders import additive_padding
from dbt_charts.core.render.chart.table_align import (
    collect_table_align_no_visible_effects,
    collect_table_numeric_align_lefts,
)
from dbt_charts.core.render.chart.table_overflow import (
    TableOverflow,
    collect_table_overflows,
)
from dbt_charts.core.render.chart.table_page_squeeze import (
    TablePageSqueeze,
    collect_table_page_squeezes,
)
from dbt_charts.core.render.chart.table_text_lines import collect_table_text_lines
from dbt_charts.core.render.chart.vega_lite import render_resolved_chart
from dbt_charts.core.render.controls import (
    interactive_controls,
    page_runtime,
)
from dbt_charts.core.render.converters import to_html, to_pdf, to_png
from dbt_charts.core.render.dir_context import engine_values
from dbt_charts.core.render.engine import engine_draws, query_truncations
from dbt_charts.core.render.engine_cell import (
    EngineBoard,
    engine_board,
    fk_table_links,
)
from dbt_charts.core.render.engine_relay import RelayedWarning, collect_relayed_warnings
from dbt_charts.core.render.errors import (
    FormatError,
    MissingRequiredVariablesError,
    MissingVariable,
    RenderError,
)
from dbt_charts.core.render.font_selection import collect_painted_italic_families
from dbt_charts.core.render.layout_sizing import build_chart_datasets
from dbt_charts.core.render.render_result import RenderResult
from dbt_charts.core.render.rows_cap import NO_ROW_CAP
from dbt_charts.core.render.sizing import resolve_active_tab_index
from dbt_charts.core.render.svg_utils import strip_pagination_chrome
from dbt_charts.core.render.tab_scope import drop_hidden_tabs, scope_tabs
from dbt_charts.core.render.thumbnail import cartoonize
from dbt_charts.core.render.variables_resolve import (
    board_variable_defs,
    linked_variable_options,
    resolve_option_cells,
)
from dbt_charts.core.render.warnings import (
    WarningContext,
    registry as _warnings_registry,
    run_all,
)
from dbt_charts.core.render.warnings.chart_facts import (
    ChartFacts,
    DrawnCharts,
    chart_facts_of,
    collect_drawn_charts,
    drawn_charts_from_resolve,
    with_drawn_charts,
)
from dbt_charts.core.text.format_d3 import regional_scope
from dbt_charts.core.utils import Rows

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


def _collect_active_layout_charts(
    board: ResolvedBoard, variables: VariableValues
) -> dict[str, tuple[ResolvedChart, float, float, TitleShift, PieMode | None]]:
    """Map chart_id -> (the chart instance, its laid-out width, height and title
    shift, and a pie's sized mode) for the active-tab subtree.

    Reads each ``ResolvedLayoutItem`` directly rather than looking a chart id
    up in ``board.charts`` — the catalog holds one entry per id, but a shared
    chart id can carry several distinct ``ResolvedChart`` instances in the
    layout tree, each resolved at its own item's width
    (``_resolve_layout_item`` keys its variant cache by
    ``(chart_id, width, style)``). Reading the item directly makes
    ``resolution_width == width`` hold by construction for whatever is
    returned here — there is no catalog entry that can belong to a
    different placement than the one being judged.

    A tabs layout descends into only the active tab's item — like
    ``active_layout_items`` — instead of every tab. Zero-width items (an
    inactive tab or a collapsed ``details:`` chart, never laid out) are
    excluded outright; a chart placed twice at different real widths within
    the active subtree keeps its narrowest placement — that is where
    crowding shows.
    """
    charts: dict[
        str, tuple[ResolvedChart, float, float, TitleShift, PieMode | None]
    ] = {}

    def _walk(layout: ResolvedLayout) -> None:
        items = layout.items
        if layout.type == "tabs" and items:
            active = resolve_active_tab_index(
                len(items),
                layout.tab_variable,
                list(layout.tab_slugs),
                variables,
            )
            items = (items[active],)
        for item in items:
            if item.chart is not None and item.width:
                existing = charts.get(item.chart.id)
                if existing is None or item.width < existing[1]:
                    charts[item.chart.id] = (
                        item.chart,
                        item.width,
                        item.height,
                        item.title_shift,
                        item.pie_mode,
                    )
            if item.board is not None:
                _walk(item.board.layout)

    _walk(board.layout)
    return charts


def _tab_variables(layout: Layout) -> set[str]:
    """Every tab variable in ``layout`` and the boards nested in it."""
    names = {layout.tab_variable} if layout.tab_variable else set()
    for item in layout.items:
        if item.board is not None:
            names |= _tab_variables(item.board.layout)
    return names


class _DrawCaptures(NamedTuple):
    """What a draw recorded into its capture sinks."""

    table_overflows: dict[str, TableOverflow]
    table_numeric_align_lefts: dict[str, list[str]]
    table_align_no_visible_effects: dict[str, list[str]]
    table_text_lines: dict[str, list[str]]
    table_page_squeezes: dict[str, TablePageSqueeze]
    engine_relayed: list[RelayedWarning]


def _nothing_captured() -> _DrawCaptures:
    """The captures of a draw that never ran."""
    return _DrawCaptures({}, {}, {}, {}, {}, [])


@contextlib.contextmanager
def _draw_captures(format: str, controls: bool) -> Generator[_DrawCaptures]:
    """The sinks one draw records into: each table's real post-cascade column overflow,
    all text truncations, each table's static-export paging, and any endpoint-label rail
    that couldn't fit its intended gap, so warnings are finalized against what actually
    rendered."""
    with (
        collect_table_overflows() as table_overflows,
        collect_table_numeric_align_lefts() as table_numeric_align_lefts,
        collect_table_align_no_visible_effects() as table_align_no_visible_effects,
        collect_table_text_lines() as table_text_lines,
        collect_table_page_squeezes() as table_page_squeezes,
        collect_relayed_warnings() as engine_relayed,
        collect_painted_italic_families(),
        interactive_controls(controls),
        page_runtime(format == "html"),
    ):
        yield _DrawCaptures(
            table_overflows,
            table_numeric_align_lefts,
            table_align_no_visible_effects,
            table_text_lines,
            table_page_squeezes,
            engine_relayed,
        )


def _collect_render_warnings(
    board: ResolvedBoard | None,
    compiled_board: Board,
    authored_chart_heights: dict[str, float],
    results: DrawnResults,
    variables: VariableValues,
    captured: _DrawCaptures,
    geometry_warnings: GeometryWarnings,
    charts: dict[str, ChartFacts],
    charts_failed: dict[str, str],
    drawn: DrawnCharts,
    bound: BoundDiagnostics,
) -> list[Diagnostic]:
    """Build WarningContext from cached query results and run all detectors.

    Called after queries have been collected into ``results``, so the warning
    detectors read rows and errors from it and run no query.

    This is warning diagnostics only, not the board render path — but a
    *geometry* detector must judge a chart against the width it actually
    renders at, so each chart's real layout width (from the already-computed
    ``board.layout`` tree) is passed through rather than falling back to the
    unrelated theme-family default; a *data* detector runs off the query
    result alone and does not care whether the chart has a width at all. See
    ``render/warnings/registry.py``'s module docstring for the split.

    ``authored_chart_heights`` is the snapshot ``build_resolved_board`` took of
    each chart's real assigned slot height, for charts under an authored
    ancestor, captured before cols-alignment could overwrite it — see
    ``layout_sizing._snapshot_authored_slot_heights``.
    """
    # Fast path: skip all spec/query work when no detectors are registered.
    # Avoids double-building vega specs on every SVG render for zero benefit.
    if not _warnings_registry.DETECTORS:
        return []

    # Restrict to charts the layout actually renders — same set that
    # the pre-render pass executed.
    # Base-chart queries only: this walk never sees a layer's own `query:`, so
    # it is not a usable gate for one (see the layer_results loop below).
    pre_executed_query_names = collect_layout_chart_query_names(compiled_board)

    # A tabs layout's inactive-tab charts reach here only when the format walks
    # every tab (a drawn format empties them, `scope_tabs`). Then they are
    # data-resolved (ResolvedBoard.charts must agree with the query's rows)
    # but never laid out — the render-first vl-convert measurement the active
    # tab gets is exactly the cost this skips, so these items (and a collapsed `details:` chart, sized
    # the same unmeasured way) keep width=height=0.0.
    #
    # That absence of a real width only invalidates GEOMETRY detectors —
    # truncation, band width, panel width — which judge
    # something that was never painted at any width. It says nothing about
    # DATA detectors (WARN-QUERY-RETURNED-ZERO-ROWS, formatter/currency
    # nudges, pie share/segment checks, …): the query still executed and
    # a genuine defect in its result is real regardless of whether the chart
    # is on-screen right now. See registry.py's module docstring for the
    # detector-kind split this gate exists to preserve. The engine route draws from the
    # compiled model and has no resolved layout to read.
    active_charts = (
        {} if board is None else _collect_active_layout_charts(board, variables)
    )

    chart_results: dict[str, Rows] = {}
    for chart_id, chart in compiled_board.charts.items():
        if chart.query_name not in pre_executed_query_names:
            continue
        # Unconditional on width: chart_results feeds data detectors, which
        # must run whether or not this chart is currently on-screen.
        # Omit failed charts so detectors can distinguish failure from genuine
        # zero rows: absent from chart_results = failed execute.
        with contextlib.suppress(Exception):  # noqa: BLE001 — query failure already recorded elsewhere
            if chart.query_name:
                # Read the collected rows; nothing is re-executed.
                chart_results[chart_id] = results.execute_query(
                    chart.query_name, variables
                )

    # What each chart was drawn with: the engine's export when it drew the board, else the
    # resolve the fallback drew with. An engine draw that raised drew nothing.
    if drawn.charts is not None:
        drawn_charts = drawn.charts
    elif board is None:
        drawn_charts = {}
    else:
        drawn_charts = drawn_charts_from_resolve(
            board,
            {chart_id: chart for chart_id, (chart, *_) in active_charts.items()},
            chart_results,
        )
    charts = with_drawn_charts(charts, drawn_charts)
    if board is not None:
        # The fallback's resolve isolates a chart it cannot resolve as that chart's error; no detector judges it.
        unresolved = charts.keys() - board.charts.keys()
        charts_failed = charts_failed | dict.fromkeys(
            unresolved, "the fallback's resolve failed this chart"
        )
        charts = {
            chart_id: facts
            for chart_id, facts in charts.items()
            if chart_id not in unresolved
        }

    # chart id → layer query name → rows, for typed overlay layers whose own
    # `query:` differs from the base chart's (the shape the deterministic
    # migrator emits: one query per layer). chart_results holds only the base
    # query's rows, so a detector comparing series across layers has nowhere
    # else to read them. Every read here is of collected rows — the
    # pre-execution pass runs the plan's queries, which include
    # layers, so every layout-reachable layer query has already run.
    layer_results: dict[str, dict[str, Rows]] = {}
    for chart_id in chart_results:
        chart = compiled_board.charts[chart_id]
        if not isinstance(chart, (AreaChart, BarChart, LineChart, ScatterChart)):
            continue
        for layer in chart.layers:
            query_name = layer.query
            if query_name is None or query_name == chart.query_name:
                continue
            with contextlib.suppress(Exception):  # noqa: BLE001 — query failure already recorded elsewhere
                layer_results.setdefault(chart_id, {})[query_name] = (
                    results.execute_query(query_name, variables)
                )

    # chart id → truncation record, for every chart whose query was cut by
    # execution.max_rows/max_result_bytes this render; the zero-rows detector reads it.
    truncations_by_query = results.truncations
    chart_truncations = {
        chart_id: truncations_by_query[chart.query_name]
        for chart_id, chart in compiled_board.charts.items()
        if chart.query_name is not None and chart.query_name in truncations_by_query
    }

    if board is not None:
        _record_fallback_geometry(
            board,
            authored_chart_heights,
            results,
            variables,
            chart_results,
            active_charts,
            geometry_warnings,
        )

    if bound.found is None:
        raise RenderError.from_code(
            ERR_INTERNAL,
            message="no route recorded the engine's bind diagnostics for this render",
        )
    ctx = WarningContext(
        board_spec=board,
        charts=charts,
        charts_failed=charts_failed,
        bound_diagnostics=bound.found,
        chart_results=chart_results,
        layer_results=layer_results,
        geometry_warnings=geometry_warnings,
        table_overflows=captured.table_overflows,
        table_numeric_align_lefts=captured.table_numeric_align_lefts,
        table_align_no_visible_effects=captured.table_align_no_visible_effects,
        table_page_squeezes=captured.table_page_squeezes,
        engine_relayed=captured.engine_relayed,
        authored_chart_heights=authored_chart_heights,
        layout_charts={
            chart_id: chart for chart_id, (chart, *_) in active_charts.items()
        },
        chart_truncations=chart_truncations,
        pie_modes={
            chart_id: mode
            for chart_id, (*_, mode) in active_charts.items()
            if mode is not None
        },
    )
    return run_all(ctx)


def _record_fallback_geometry(
    board: ResolvedBoard,
    authored_chart_heights: dict[str, float],
    results: DrawnResults,
    variables: VariableValues,
    chart_results: dict[str, Rows],
    active_charts: dict[
        str, tuple[ResolvedChart, float, float, TitleShift, PieMode | None]
    ],
    geometry_warnings: GeometryWarnings,
) -> None:
    """The geometry the current renderer's charts are judged on that its draw does not
    record. A warning judged against an ancestor's authored height needs that height,
    which the sizing and painted renders do not carry: those charts render once more,
    with it, and that render replaces the chart's record from the earlier ones. The
    engine draws each chart with its authored height and raises the legend-width
    fallback itself."""
    card_padding = float(board.style.frame.card_padding)
    rerendered: list[str] = []
    with collect_geometry_warnings() as rerendered_geometry:
        for chart_id, authored_height in authored_chart_heights.items():
            if chart_id not in chart_results or chart_id not in active_charts:
                continue
            chart, layout_width, layout_height, title_shift, pie_mode = active_charts[
                chart_id
            ]
            if chart.chart_type in NON_ASPECT_RATIO_TYPES:
                continue
            # A render failure must not block the render: the main pass reports it.
            with contextlib.suppress(Exception):  # noqa: BLE001 — render failure is reported by the main pass
                chart_datasets = build_chart_datasets(chart, results, variables)
                render_resolved_chart(
                    chart,
                    chart_datasets[chart.query_name],
                    board.style,
                    width=layout_width,
                    height=layout_height,
                    padding=additive_padding(card_padding, chart.layout_padding),
                    datasets=chart_datasets,
                    title_shift=title_shift,
                    authored_height=authored_height,
                    pie_mode=pie_mode,
                )
                rerendered.append(chart_id)
    for chart_id in rerendered:
        geometry_warnings.pop(chart_id, None)
    geometry_warnings.update(rerendered_geometry)
    record_legend_width_fallbacks(
        geometry_warnings,
        {
            chart_id: (chart, pie_mode)
            for chart_id, (chart, *_, pie_mode) in active_charts.items()
        },
    )


def _render_variables(
    board: Board,
    parsed_variables: VariableValues,
    builtin_variables: VariableValues | None,
    clock: BoardClock,
) -> VariableValues:
    """The variable values a render runs every query and template with."""
    variable_registry = (
        board.variable_registry  # type-state: silent_fallback — a board without variables has an empty registry
        or {}
    )

    # Merge variables: start with None for all vars, then defaults, then user values
    all_variables: VariableValues = dict.fromkeys(variable_registry)
    all_variables.update(board.variable_defaults)  # Pre-computed by normalizer
    merged_variables = {**all_variables, **parsed_variables}

    # Inject caller-supplied built-in variables (e.g. dir-navigation context
    # computed by render_dashboard).  Builtins sit UNDER user-declared
    # variables so merged_variables can shadow any name.
    if builtin_variables is not None:
        merged_variables = {**builtin_variables, **merged_variables}

    # A multiselect is a list on every path. The seed above is `None` for any
    # variable without a default, and markdown/title Jinja reads this dict
    # directly — so without this, `{{ v | join(', ') }}` on an unset multiselect
    # raises and the whole board renders as an error. Queries get the same
    # narrowing from coerce_variable_values; this is the render half.
    return normalize_render_values(merged_variables, variable_registry, clock)


def _collect_default_view(
    board: Board,
    default_ctx: ExecContext | None,
    merged_variables: VariableValues,
    builtin_variables: VariableValues | None,
    query_names: set[str],
    max_workers: int,
) -> DefaultView | None:
    """The drawn queries' rows under the board's variable defaults, or None when
    there is no second view to read: no context for it, or the render already
    runs under the defaults (then the one collection is the cached call)."""
    if default_ctx is None:
        return None
    default_variables = _render_variables(
        board, {}, builtin_variables, current_board_clock()
    )
    if default_variables == merged_variables:
        return None
    ledger = Ledger()
    names = query_names & set(default_ctx.plan["queries"])
    found = lookup_names(default_ctx, ledger, names, resume_incremental=False)
    outcomes = run_misses(default_ctx, ledger, found, max_workers)
    return DefaultView(
        DrawnResults.of(
            collect(default_ctx, ledger, found, outcomes, default_variables), board
        ),
        default_variables,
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
    board: Board,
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
    **options: Any,
) -> RenderResult:
    overrides = variables or {}  # type-state: silent_fallback — None: no overrides
    registry = board.variable_registry or {}  # type-state: silent_fallback — none
    injected_context = (
        frozenset() if builtin_variables is None else frozenset(builtin_variables)
    )
    with (
        regional_scope(
            board.regional.format_locale,
            board.regional.time_locale,
            board.regional.week_start,
            board.regional.zone,
            language=board.regional.resolved_language,
            stated_week_start=board.regional.stated_week_start,
        ),
        daterange_presets(ctx.plan["variables"]["presets"]),
        overridden_variables(frozenset(overrides)),
        context_variables(injected_context - registry.keys()),
        board_clock(board.clock(ctx.rendered_at)),
    ):
        return _render(
            board,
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
    board: Board,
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
        board: Compiled board to render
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
    if board.charts and not board.layout.items:
        from dbt_charts.core.diagnostics import ERR_NO_LAYOUT

        chart_list = ", ".join(sorted(board.charts.keys()))
        raise RenderError.from_code(ERR_NO_LAYOUT, charts=chart_list)

    # Trust the normalizer - use pre-computed variable_defaults
    variable_registry = board.variable_registry or {}
    parsed_variables = parse_variable_json_strings(variables or {})
    merged_variables = _render_variables(
        board, parsed_variables, builtin_variables, current_board_clock()
    )

    # Board-level precondition: required variables must have a value before any query runs.
    if variable_registry:
        missing = [
            MissingVariable(
                key=key,
                label=var.label,
                notes=var.notes,
                input_type=var.input,
            )
            for key, var in variable_registry.items()
            if var.required is True
            and variable_value_is_absent(merged_variables.get(key))
        ]
        if missing:
            raise MissingRequiredVariablesError(missing)

    # Resolve max_workers: explicit param → DCT_MAX_WORKERS env var → config default.
    resolved_max_workers = resolve_max_workers(max_workers)

    # Pre-render query execution — authoritative, not a fallback.
    # Queries run BEFORE calculate_data_aware_layout so the sizing pass can
    # use collected results (render-first sizing reads query data from
    # ``QueryResults`` without executing).
    # Cache-hit pre-pass: queries already in cache are resolved synchronously
    # so they never occupy a worker thread or wait behind slow warehouse misses.
    # Only misses go to the ThreadPoolExecutor.
    # A failed query is collected as its error, so reading it during the render
    # walk raises that error instead of re-executing.  The render walk never
    # retries a failed query.
    #
    # A tab whose `visible:` is falsy is dropped for every format
    # (`drop_hidden_tabs`), once the queries have run: the tab bar reads a
    # `{query, column}` probe, so the plan collects it whichever tab is open.
    # A drawn format shows one tab per tabs layout, so it resolves and checks
    # only those (`scope_tabs`); the board is rebound so nothing below can reach
    # another tab's query. The formats that print every tab keep the whole
    # board. The width still hugs the whole board, so it never depends on which
    # tab is open.
    prefetch_query_names = frozenset(ctx.plan["prefetch"])
    if format not in EVERY_TAB_FORMATS:
        try:
            # A selection naming no tab is refused before any query runs.
            scope_tabs(board, merged_variables)
        except DbtChartsError as e:
            return RenderResult(output=None, board_error=e.to_diagnostic())
    query_names = set(ctx.plan["reads"])
    tab_variables = _tab_variables(board.layout)
    if strict_variables:
        # scope_tabs empties hidden tabs, but the registry still holds their
        # variables: an override of one is checked against its options, so the
        # query behind them is collected too.
        query_names |= {
            option_query
            for name, var in variable_registry.items()
            if name in parsed_variables
            and name not in tab_variables
            and (option_query := var.get_option_query())
        }
    query_started = time.perf_counter()

    # Partition: hits are served from the memo or store, only misses go to the
    # pool, and a cached failure is replayed per chart. collect then folds
    # all three into the QueryResults render reads.
    found = lookup_names(ctx, ledger, query_names, resume_incremental=False)
    outcomes = run_misses(ctx, ledger, found, resolved_max_workers)
    results = DrawnResults.of(
        collect(ctx, ledger, found, outcomes, merged_variables), board
    )
    try:
        board, selected = drop_hidden_tabs(
            board,
            merged_variables,
            results,
            every_tab=format in EVERY_TAB_FORMATS,
        )
    except DbtChartsError as e:
        return RenderResult(output=None, board_error=e.to_diagnostic())
    except ValueError as e:
        # A tab `visible:` that reads as no bool, as a layout item's does.
        return RenderResult(
            output=None,
            board_error=RenderError.from_unexpected(e).to_diagnostic(),
        )
    if selected != merged_variables:
        # A hidden default moved its tab selection: the rows are the same, read
        # under the variables the render now draws with.
        merged_variables = selected
        results = DrawnResults.of(
            collect(ctx, ledger, found, outcomes, merged_variables), board
        )
    whole_board = board
    if format not in EVERY_TAB_FORMATS:
        try:
            board = scope_tabs(board, merged_variables)
        except DbtChartsError as e:
            return RenderResult(
                output=None,
                board_error=e.to_diagnostic(),
            )
    results = with_link_schema(results, ctx, board, merged_variables)
    default_view = _collect_default_view(
        board,
        default_view_ctx,
        merged_variables,
        builtin_variables,
        query_names,
        resolved_max_workers,
    )
    query_ms = (time.perf_counter() - query_started) * 1000
    # Option queries have run for the board's own controls, so their rows cost
    # nothing more to check a query-backed select against. A tab
    # variable's options are its tabs: an unknown tab is ERR-TAB-UNKNOWN, raised
    # by the tabs layout with the slugs.
    if strict_variables:
        check_option_values(
            {
                name: var
                for name, var in variable_registry.items()
                if name not in tab_variables
            },
            parsed_variables,
            lambda name, var: resolve_option_cells(
                name, var, results, merged_variables
            ),
        )

    # board.resolved_style is trusted here. Compile populated it; if a caller
    # mutated board.theme they must have gone through Board.set_theme(), which
    # re-cascades synchronously. Direct writes to board.theme are not supported.

    # Set auto-link context BEFORE calculate_data_aware_layout because the
    # render-first sizing pass resolves charts (layout_sizing._require_resolved),
    # which needs the context active to synthesize links.  The sizing-pass SVG
    # is cached and reused in the main render pass, so the context must be set here.
    from dbt_charts.core.render.board_links import (
        set_link_context as _set_link_context,  # noqa: PLC0415
    )
    from dbt_charts.core.render.chart.automatic_link import (  # noqa: PLC0415
        set_filter_variables_context as _set_filter_variables_context,
    )

    _link_context = options.get("link_context")
    _set_link_context(_link_context)
    render_sinks = contextlib.ExitStack()
    render_sinks.enter_context(engine_draws())
    fk_column_links, fk_errors = fk_table_links(
        ctx.plan, ctx.compiled, results, merged_variables
    )
    engine = EngineBoard(
        ctx.compiled,
        ctx.plan,
        results.results,
        results.errors,
        frozenset(parsed_variables),
        {}
        if builtin_variables is None
        else engine_values(builtin_variables, board.model_dump_json),
        ctx.rendered_at,
        _link_context,
        only_charts=ctx.only_charts,
        item_focus=ctx.item_focus,
        fk_column_links=fk_column_links,
        fk_errors=fk_errors,
        default_view=default_view,
    )
    if format in ("text", "text-data", "terminal"):
        engine.formats = [_ENGINE_DOCUMENTS[format](max_rows_per_query)]
    render_sinks.enter_context(engine_board(engine))
    render_sinks.enter_context(query_truncations(results.truncations))
    _filter_var_names = (
        frozenset(variable_registry) if variable_registry else frozenset()
    )
    _set_filter_variables_context(_filter_var_names)

    # Per-chart error collector: single append site in render_chart_item.
    # All formats share this collector so callers get chart_errors regardless of format.
    error_collector: list[Diagnostic] = []
    authored_chart_heights: dict[str, float] = {}

    # Every painted render of a chart records into these; the narrowest placement's set
    # is kept and sizing probes record none (see `claim_placement`).
    geometry_warnings = render_sinks.enter_context(collect_geometry_warnings())
    drawn_charts = render_sinks.enter_context(collect_drawn_charts())
    bound = render_sinks.enter_context(collect_bound_diagnostics())

    def _reset_contexts() -> None:
        _set_link_context(None)
        _set_filter_variables_context(frozenset())
        render_sinks.close()

    from dbt_charts.core.render.board_resolve import (
        prepare_board,
        resolve_prepared_board,
    )

    # Interactivity is opt-in and only meaningful on a host that can re-run the queries
    # behind a control (`dct serve`, Cloud, Playground). The controls are drawn either
    # way, which keeps an export and a live board the same picture; this switches on the
    # payload a runtime needs and an artifact cannot use.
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

    # The cheap, sizing-free prelude every path draws from: bound channels, the board's
    # category-color plan and the derived column formats.
    try:
        with (
            board_variables(merged_variables),
            variable_options(linked_variable_options(board, results, merged_variables)),
            variable_defs(board_variable_defs(board)),
        ):
            prepared = prepare_board(
                board,
                results,
                merged_variables,
                default_view,
                dbt_column_formats(ctx.compiled, ctx.plan, results, merged_variables),
            )
    except DbtChartsError as e:
        return _failed_before_draw(e.to_diagnostic())
    except Exception as e:  # noqa: BLE001 — any crash is this board's ERR-INTERNAL, not a server error
        return _failed_before_draw(RenderError.from_unexpected(e).to_diagnostic())

    chart_facts_by_id, charts_failed = chart_facts_of(
        ctx.compiled, prepared, merged_variables
    )
    _per_chart_codes: dict[str, set[str]] = {
        chart_id: set(chart.warnings_ignore)
        for chart_id, chart in board.charts.items()
        if chart.warnings_ignore
    }
    # Set only when the engine refuses the board.
    resolved_board: ResolvedBoard | None = None

    def _finalize_warnings(
        captured: _DrawCaptures,
    ) -> tuple[list[Diagnostic], list[Diagnostic]]:
        all_warnings = _collect_render_warnings(
            resolved_board,
            prepared,
            authored_chart_heights,
            results,
            merged_variables,
            captured,
            geometry_warnings,
            chart_facts_by_id,
            charts_failed,
            drawn_charts,
            bound,
        )
        return _partition_warnings(
            all_warnings,
            cli_codes=ignore_codes or set(),
            project_codes=set(warnings_ignore),
            per_chart_codes=_per_chart_codes,
        )

    # SVG canvas background: the API override wins, else the cascaded board background
    # (the theme default or the authored override, already merged).
    override = options.get("background")
    if override is not None:
        background = None if override == "transparent" else override
    else:
        board_background = prepared.resolved_style.background
        background = None if board_background == "transparent" else board_background
    grid_enabled = options.get(
        "grid", False
    )  # type-state: silent_fallback — debug overlay flag, absent means off
    margins_enabled = options.get(
        "margins", False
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
    # engine from the compiled model, and the board is resolved only when the engine
    # refuses it. The formats that walk every tab write their payload as a separate
    # document below; the draw fills the capture sinks and the error collector.
    #
    # A board-level failure in the draw does NOT return immediately: a data format's
    # walk below is independent of the draw, so it may still produce a real payload.
    # board_error is recorded and the walk still runs; only the SVG-family formats,
    # which have no other source of output, return early on it, further down.
    svg_content: str | None = None
    board_error: Diagnostic | None = None
    captured = _nothing_captured()
    try:
        with _draw_captures(format, controls) as captured:
            svg_content = engine_board_svg(
                prepared,
                results,
                merged_variables,
                background,
                grid_enabled,
                margins_enabled,
                embed_fonts,
                error_collector,
            )
        if svg_content is None:
            # Open the sizing-pass sinks before the resolve so that chart title
            # truncations detected during render-first sizing are captured. KPI,
            # callout, table and spark_bar draw again in the draw below and are caught
            # by its own sinks. Each chart is resolved once and the sizing pass reuses
            # that resolution: table heights use actual row counts, and charts are
            # rendered to get true heights (render-first sizing, unconditional: a
            # data-bearing format's own layout walk never computes real heights). A
            # chart's own resolve failure is recorded per chart and the tile renders
            # as an error; only a failure that is not chart-scoped lands here.
            try:
                with (
                    board_variables(merged_variables),
                    # A pooled table draws its tallest rows per page, so the sizer must
                    # measure it pooled too or the slot it reserves is too short.
                    interactive_controls(controls),
                    page_runtime(format == "html"),
                    variable_options(
                        linked_variable_options(prepared, results, merged_variables)
                    ),
                    variable_defs(board_variable_defs(prepared)),
                ):
                    resolved_board, render_cache = resolve_prepared_board(
                        prepared,
                        results,
                        merged_variables,
                        render_first=True,
                        authored_slot_heights=authored_chart_heights,
                        hug_board=whole_board,
                    )
            except DbtChartsError as e:
                return _failed_before_draw(e.to_diagnostic())
            except Exception as e:  # noqa: BLE001 — any crash is this board's ERR-INTERNAL, not a server error
                return _failed_before_draw(
                    RenderError.from_unexpected(e).to_diagnostic()
                )
            with _draw_captures(format, controls) as captured:
                # The engine refused it above.
                svg_content = legacy_board_svg(
                    resolved_board,
                    results,
                    merged_variables,
                    background,
                    grid_enabled,
                    render_cache=render_cache,
                    margins=margins_enabled,
                    error_collector=error_collector,
                    embed_fonts=embed_fonts,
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

    if board_error is not None:
        # The draw failed before it captured anything: detector warnings still surface
        # alongside the board error. A board that failed has bound nothing to relay.
        if bound.found is None:
            bound.found = []
        render_warnings, suppressed_warnings = _finalize_warnings(_nothing_captured())
    else:
        # Finalize against what the draw captured. All SVG-family outputs below derive
        # from this same svg_content, so they share this capture.
        render_warnings, suppressed_warnings = _finalize_warnings(captured)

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
                        document, options.get("width"), options.get("height")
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
                        table_text_lines=captured.table_text_lines,
                    )
                    for chart_id, code, fields in text_chart_errors(document):
                        failed = failure_diagnostic(
                            board, engine, chart_id, engine_error(code, fields)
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
        png_scale = options.get("scale")
        if png_scale is None:
            png_scale = get_rendering_config().png.scale
        return RenderResult(
            query_ms=query_ms,
            prefetch_query_names=prefetch_query_names,
            output=to_png(strip_pagination_chrome(svg_content), png_scale),
            chart_errors=error_collector,
            payload_errors=error_collector,
            warnings=render_warnings,
            suppressed_warnings=suppressed_warnings,
        )

    elif format == "pdf":
        return RenderResult(
            query_ms=query_ms,
            prefetch_query_names=prefetch_query_names,
            output=to_pdf(strip_pagination_chrome(svg_content)),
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
