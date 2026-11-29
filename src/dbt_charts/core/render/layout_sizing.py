"""Data-aware layout sizing for the render pipeline.

Stage: RENDER
Purpose: Calculate layout dimensions using actual query data and rendered chart heights.

This module owns all data-aware sizing logic that requires an executor or vl-convert:
- Render-first Vega sizing (render charts to get true heights, cache SVGs)
- Table sizing from actual row counts
- Cols height alignment (re-render shorter Vega items at max height)

It injects a HeightProvider callback into the pure layout algorithms in
render/sizing.py.

Entry Point:
    - calculate_data_aware_layout(board, results, variables, render_first)
      Called from renderer.py after query pre-execution.
"""

from __future__ import annotations

import logging
from dataclasses import dataclass, field
from types import EllipsisType
from typing import TYPE_CHECKING, Any

from dbt_charts.core.compile.models.board.normalized import (
    NO_TITLE_SHIFT,
    Board,
    Layout,
    LayoutItem,
    TitleShift,
    VariableValues,
)
from dbt_charts.core.compile.models.board.resolved import (
    ChartIdentity,
    ChartResolveFailure,
)
from dbt_charts.core.compile.models.chart.normalized import (
    NON_ASPECT_RATIO_TYPES,
    Chart,
    TableChart,
)
from dbt_charts.core.compile.models.chart.normalized.bar import BarChart
from dbt_charts.core.compile.models.chart.resolved import (
    ResolvedChart,
    ResolvedPieChart,
    ResolvedTableChart,
)
from dbt_charts.core.compile.models.chart.resolved.bar import ResolvedBarChart
from dbt_charts.core.compile.models.style.resolved import effective_padding
from dbt_charts.core.compile.resolve import preferred_chart_width
from dbt_charts.core.compile.resolve.style.typography import own_title_fonts
from dbt_charts.core.compile.sizing import (
    DEFAULT_GRID_COLUMNS,
    ChartWidth,
    IntrinsicWidth,
    board_container_width,
    config_chart_width,
    get_board_gap,
    grid_cells,
    table_width_is_pinned,
)
from dbt_charts.core.diagnostics.base import DbtChartsError
from dbt_charts.core.diagnostics.chart_data import ChartDataError
from dbt_charts.core.diagnostics.codes_render import ERR_LINK_SCHEME_UNSAFE_AT_RENDER
from dbt_charts.core.diagnostics.execution import ExecutionError
from dbt_charts.core.execute.cache_backend import ResultRows
from dbt_charts.core.execute.chart_data_provider import chart_rows
from dbt_charts.core.execute.chart_resolution import resolve_chart_with_runtime_inputs
from dbt_charts.core.render.chart.spec_builders import additive_padding
from dbt_charts.core.render.chart_diagnostics import stamp_chart_diagnostic
from dbt_charts.core.render.conditions import item_is_drawn
from dbt_charts.core.render.engine_cell import measure_in_cell
from dbt_charts.core.render.errors import RenderError
from dbt_charts.core.render.pie_layout import sized_pie_mode
from dbt_charts.core.render.prose import plan_board_prose
from dbt_charts.core.render.sizing import (
    HeightProvider,
    active_layout_items,
    calculate_layout_height,
    calculate_layout_items,
    get_chart_content_height,
    get_item_content_height,
    get_title_height,
    prose_heading_baseline,
    should_use_title_inline_band,
)
from dbt_charts.core.render.title_band import (
    TitleMetrics,
    board_title_metrics,
    chart_title_metrics,
    failed_title_font,
    failed_title_metrics,
    failed_title_text,
    row_title_shifts,
)

if TYPE_CHECKING:
    from dbt_charts.core.compile.models.primitives import PieMode, ResolvedFontStyle
    from dbt_charts.core.compile.models.style.context import ChartStyleContext
    from dbt_charts.core.compile.models.style.resolved import ResolvedStyle
    from dbt_charts.core.compile.resolve import AutomaticLinkCandidate
    from dbt_charts.core.execute.chart_data_provider import (
        ChartDataProvider,
        ResolveDataProvider,
    )

_log = logging.getLogger(__name__)
_FIXED_ASPECT_PIE_TYPES = frozenset({"pie", "donut"})
# A map's height is its theme aspect ratio over the slot width: there is no
# content to measure, so it never renders to size its slot.
_GEO_TYPES = frozenset({"geoshape", "map", "point_map", "bubble_map"})

# Sizing-pass render cache: (chart_id, width, height, title_shift) → (svg_string, actual_height).
# The shift is part of the key because one chart renders differently in rows whose
# titles differ, and a cell the alignment pass never re-renders keeps the entry
# the height provider wrote.
# Populated during the sizing pass; consumed by the render pass to avoid re-calling
# vl-convert for charts already rendered at the correct dimensions.
RenderCache = dict[tuple[str, float, float, TitleShift], tuple[str, float]]
ResolvedChartVariantKey = tuple[str, float, int]
ResolvedChartVariants = dict[ResolvedChartVariantKey, ResolvedChart]
ResolvedChartCanonicalKey = tuple[str, str, str]


def resolved_chart_variant_key(
    chart_id: str, width: float, resolved_style: ResolvedStyle
) -> ResolvedChartVariantKey:
    """Identify one final chart placement by chart, slot width, and board scope.

    The style enters by identity, not by value: ``id(resolved_style)`` is what
    separates one board's placements from another's. Two boards whose styles
    are equal must therefore still hold two objects — hand them one and a
    chart resolved for the first board is served to the second, at the
    first board's width. Unlike ``canonical_resolved_key`` below (title
    typography, which two value-equal board scopes SHOULD share), a
    variant resolve bakes board-specific data beyond style (chart-local
    query results, auto-links) that two boards must never share just
    because their style cascades happen to match.
    """
    return chart_id, width, id(resolved_style)


def canonical_resolved_key(
    chart_id: str, resolved_style: ResolvedStyle, board_canvas: str
) -> ResolvedChartCanonicalKey:
    """Identify "the same placement" for title-typography pinning across widths.

    Keyed by value, not ``id(resolved_style)``: nested boards no longer ever
    share one resolved_style object (``compile_board_resolved_style`` in
    normalize/dispatch.py gives every board scope its own, even an unstyled
    one), so an identity key would treat repeated placements of the same
    chart under equal-but-distinct board scopes -- e.g. the same donut
    repeated in three unstyled ``cols:`` wrappers -- as different
    placements, and each would pick its own width-dependent title
    typography instead of sharing the first one's, as intended.
    ``repr()`` is a value key: it can only collide when every field of
    ``resolved_style`` matches, which is "the same placement" by definition.

    ``board_canvas`` is a separate argument, not read off ``resolved_style``:
    ``ResolvedStyle`` exposes only ``chart_defaults.ink_canvas`` (the CHART
    canvas), never the board canvas beneath it. Two scopes can share that
    chart canvas -- an opaque ``charts.background`` occludes whatever is
    underneath -- while their board canvases genuinely differ, and a chart's
    own translucent ``style.background`` composites over the board canvas
    (``chart_context.py``), not the chart canvas. Without this in the key,
    ``_require_resolved``'s canonical-reuse path would serve one scope's
    cached ``.canvas`` to the other.
    """
    return chart_id, repr(resolved_style), board_canvas


def _canonical_pie_title_font(
    chart: ResolvedChart | EllipsisType,
) -> ResolvedFontStyle | EllipsisType:
    if not isinstance(chart, ResolvedPieChart):
        return ...
    title_font = chart.style.title_font
    assert title_font is not None
    return title_font


@dataclass
class SizingRenderCtx:
    """Render context threaded through data-aware sizing.

    When present, the data-aware height provider renders Vega-Lite charts via
    vl-convert instead of using aspect-ratio estimates. Results are cached
    in render_cache for reuse by the render pass.
    """

    resolved_style: ResolvedStyle
    chart_style_context: ChartStyleContext
    render_cache: RenderCache = field(default_factory=dict)
    # Pre-resolved charts: chart_id → ResolvedChart.
    # When populated, the sizing pass renders these directly via
    # render_resolved_chart instead of resolving again through _require_resolved.
    pre_resolved: dict[str, ResolvedChart] = field(default_factory=dict)
    # First finalized placement per chart. Repeated pies reuse its title
    # typography while resolving width-dependent presentation independently.
    canonical_resolved: dict[ResolvedChartCanonicalKey, ResolvedChart] = field(
        default_factory=dict
    )
    resolved_variants: ResolvedChartVariants = field(default_factory=dict)
    # Charts whose resolve raised, keyed by chart id. An entry here means the
    # chart has no resolved variant at any width and must be drawn as an error
    # tile instead.
    resolve_errors: dict[str, ChartResolveFailure] = field(default_factory=dict)
    results: ResolveDataProvider | None = None
    variables: dict[str, Any] = field(default_factory=dict)
    # ``variables`` over the board's declared defaults: what ``visible:`` and the
    # active tab are decided against.
    variable_values: VariableValues = field(default_factory=dict)
    # Maps (chart_id, slot_width) → natural rendered height.
    # Populated during the sizing pass; used to deduplicate renders of the same
    # chart at the same width and to drive the close-enough skip in _align_cols_heights.
    natural_heights: dict[tuple[str, float], float] = field(default_factory=dict)


def _style_contexts_by_resolved_style_id(
    board: Board,
) -> dict[int, ChartStyleContext]:
    """Map every board's ``id(resolved_style)`` to its own ``chart_style_context``.

    ``resolved_style``/``chart_style_context`` are always produced together by
    the same cascade pass (``compile_board_resolved_style``) and stored on the
    same ``Board`` — this walks the layout tree once so the height provider can
    look up the chart_style_context matching whichever nested board's
    resolved_style it was handed, instead of always reading the root's.
    """
    contexts = {id(board.resolved_style): board.chart_style_context}
    for item in board.layout.items:
        if item.board is not None:
            contexts.update(_style_contexts_by_resolved_style_id(item.board))
    return contexts


def _nested_render_ctx(
    render_ctx: SizingRenderCtx,
    nested_board: Board,
) -> SizingRenderCtx:
    """Build a SizingRenderCtx for a nested board, inheriting the shared cache."""

    return SizingRenderCtx(
        render_cache=render_ctx.render_cache,
        pre_resolved=render_ctx.pre_resolved,
        canonical_resolved=render_ctx.canonical_resolved,
        resolved_variants=render_ctx.resolved_variants,
        resolve_errors=render_ctx.resolve_errors,
        natural_heights=render_ctx.natural_heights,
        resolved_style=nested_board.resolved_style,
        chart_style_context=nested_board.chart_style_context,
        results=render_ctx.results,
        variables=render_ctx.variables,
        variable_values=render_ctx.variable_values,
    )


def _resolve_with_runtime_inputs(
    chart: Chart,
    results: ResolveDataProvider,
    variables: dict[str, Any],  # type-state: explicit_any — runtime variable values
    width: float,
    chart_style_context: ChartStyleContext,
    pie_title_font: ResolvedFontStyle | EllipsisType = ...,
    title_width: float | None = None,
) -> ResolvedChart:
    """Fetch the chart's data and resolve it at ``width``, touching no cache.

    The data fetch, auto-link and FK-link prep, then
    ``resolve_chart_with_runtime_inputs``. Raises ``DbtChartsError``;
    ``_require_resolved`` records it, and a caller that only measures drops it.
    """
    from dbt_charts.core.compile.resolve import (  # noqa: PLC0415
        automatic_link_excludes_x,
        should_fetch_table_fk_links,
        should_synthesize_automatic_link,
    )
    from dbt_charts.core.render.chart.automatic_link import (  # noqa: PLC0415
        get_filter_variables_context,
        synthesize_automatic_link,
    )

    qn = chart.query_name
    data = results.execute_query(qn, variables) if qn else []

    links = results.board.links
    automatic_link_candidate: AutomaticLinkCandidate = None
    if should_synthesize_automatic_link(chart, data, links.auto):
        synthesized = synthesize_automatic_link(
            chart,
            results.link_schema,
            exclude_x=automatic_link_excludes_x(chart, data),
        )
        if synthesized:
            automatic_link_candidate = synthesized

    table_column_links: dict[str, str] = {}
    table_column_rows: list[dict[str, str]] = []
    if should_fetch_table_fk_links(chart, links.auto):
        assert isinstance(chart, TableChart)
        from dbt_charts.core.render.chart.automatic_link import (  # noqa: PLC0415
            fetch_column_rows_for_link,
            fk_column_links,
        )

        chart_query = chart.query
        assert chart_query is not None
        table_column_links = fk_column_links(chart_query, results.link_schema)
        if table_column_links:
            table_column_rows = fetch_column_rows_for_link(
                results.link_schema, chart_query
            )

    return resolve_chart_with_runtime_inputs(
        chart,
        data,
        chart_style_context,
        width,
        results,
        variables,
        automatic_link_candidate=automatic_link_candidate,
        table_column_links=table_column_links,
        table_column_rows=table_column_rows,
        pie_title_font=pie_title_font,
        filter_variables=get_filter_variables_context(),
        link_open=links.open,
        title_width=title_width,
    )


def _require_resolved(
    render_ctx: SizingRenderCtx,
    chart: Chart,
    results: ResolveDataProvider,
    variables: dict[str, Any],
    width: float,
    resolved_style: ResolvedStyle,
    chart_style_context: ChartStyleContext,
    title_width: float | None = None,
) -> ResolvedChart | None:
    """Return the resolved chart for this exact placement, or None if it failed.

    The first placement resolves chart-wide inputs (text templates, data fetch,
    style cascade, auto-link, FK links, title typography, layout_padding). Each
    distinct pie width gets its own finalized presentation policy while retaining
    that chart-wide title typography.

    A failure in resolution is a per-chart failure, not a board one: a
    ``DbtChartsError``, or any other exception as that chart's ERR-INTERNAL, is
    recorded on ``render_ctx.resolve_errors`` and reported as ``None``.
    This is the single catch for the whole sizing pass — every call site degrades
    on ``None`` rather than naming its own tuple of exception types, which is how
    the per-site guards this replaced had drifted out of sync with each other.

    ``width`` is the actual layout pixel width of the card and is baked into
    placement-dependent resolved state.

    ``resolved_style``/``chart_style_context`` must be the chart's OWN board's
    (the nested board's, if the chart lives inside one) — not the root board's.
    Mark/series colors and layout padding are baked in at resolve time via
    ``chart_style_context``/``build_chart_style_context``, so passing the
    wrong context here bakes the wrong theme's palette into the chart
    permanently.
    """
    chart_id = chart.id
    # Keyed by chart id alone, unlike the variant cache: every resolve-time
    # validation reads the chart's data, none reads its width or style, so a
    # failure at one placement is a failure at all of them. If a check ever
    # becomes width- or style-conditional this is wrong — the first probe to
    # fail would poison placements that would have rendered fine.
    #
    # spark_bar's render-time numeric check (below, in the "spark_bar" branch)
    # writes into this same dict from outside this function and used to be
    # exactly that violation: it read the cascaded style.spark_bar.max_bars
    # to decide which rows to validate, so two placements of the same chart
    # under different max_bars could disagree, and whichever resolved first
    # would poison the other. It now validates the full query result — a
    # property of the data, never of width or style — so the invariant this
    # comment describes holds for it too.
    if chart_id in render_ctx.resolve_errors:
        return None
    variant_key = resolved_chart_variant_key(chart_id, width, resolved_style)
    if variant_key in render_ctx.resolved_variants:
        return render_ctx.resolved_variants[variant_key]
    if chart_id in render_ctx.pre_resolved:
        resolved = render_ctx.pre_resolved[chart_id]
        render_ctx.resolved_variants[variant_key] = resolved
        return resolved
    # Built only past the identity hits: it reprs the whole resolved style.
    canonical_key = canonical_resolved_key(
        chart_id, resolved_style, chart_style_context.board_canvas
    )
    canonical = render_ctx.canonical_resolved.get(canonical_key)
    if canonical is not None and not isinstance(canonical, ResolvedPieChart):
        render_ctx.resolved_variants[variant_key] = canonical
        return canonical

    try:
        resolved = _resolve_with_runtime_inputs(
            chart,
            results,
            variables,
            width,
            chart_style_context,
            _canonical_pie_title_font(canonical if canonical is not None else ...),
            title_width,
        )
    except DbtChartsError as exc:
        _log.debug("Chart %r failed to resolve: %s", chart_id, exc)
        failure: DbtChartsError = exc
    except Exception as exc:  # noqa: BLE001 — a crash is this chart's ERR-INTERNAL, drawn as its error card
        failure = RenderError.from_unexpected(exc)
    else:
        render_ctx.resolved_variants[variant_key] = resolved
        render_ctx.canonical_resolved.setdefault(canonical_key, resolved)
        return resolved
    render_ctx.resolve_errors[chart_id] = ChartResolveFailure(
        diagnostic=stamp_chart_diagnostic(failure, chart_id, chart.source_path),
        identity=ChartIdentity.from_normalized(chart),
        title_fonts=own_title_fonts(chart_style_context, chart),
    )
    return None


def _get_table_height_from_data(
    chart: TableChart,
    resolved: ResolvedTableChart,
    results: ResolveDataProvider,
    variables: VariableValues,
    card_padding: float,
    board_style: ResolvedStyle,
    width: float | None = None,
) -> float | None:
    """Slot height for a table: the height the engine draws it at, unbounded.

    ``width`` is the outer slot width (``None``: the table-family preferred
    width); the table is measured inside the same padding the main pass
    renders it in. ``None`` for a table the engine cannot draw: the caller
    sizes it as any chart the main pass will draw an error card for.
    """
    from dbt_charts.core.render.chart.spec_builders import additive_padding
    from dbt_charts.core.render.engine import render_native

    effective_width = (
        width if width is not None else resolved.style.table.preferred_width
    )
    padding = additive_padding(card_padding, resolved.layout_padding)
    try:
        data = chart_rows(chart, results, variables)
        _, natural_height = render_native(
            resolved,
            data,
            width=max(effective_width - padding["left"] - padding["right"], 0.0),
            height=0.0,
            # The paint's padding, so the paint at this height is this draw.
            padding=padding,
            board_style=board_style,
            record_warnings=False,
        )
    except Exception as exc:  # noqa: BLE001 — the main pass draws any table failure as an error card
        _log.warning("Table height estimation failed for chart %r: %s", chart.id, exc)
        return None
    assert natural_height is not None, "the engine measures every table"
    return natural_height


def _make_chart_width_measurer(
    render_ctx: SizingRenderCtx,
    results: ResolveDataProvider,
    variables: dict[str, Any],  # type-state: explicit_any — runtime variable values
) -> ChartWidth:
    """A ``ChartWidth`` that answers an unpinned table's measured column width.

    Any other chart, and any table that cannot be measured (pinned, nothing to
    hug, failed fetch or resolve), answers its config width. A failed table is
    not recorded here: the main pass's ``_require_resolved`` records it once
    and draws the error card.

    The resolve is uncached so its width-dependent title tier never becomes the
    chart's canonical resolution, and uses the owning board's style context so
    a nested theme measures with its own fonts.
    """
    from dbt_charts.core.render.chart.spec_builders import additive_padding
    from dbt_charts.core.render.engine import measure_table_natural_width

    def chart_width(
        chart: Chart, resolved_style: ResolvedStyle, ctx: ChartStyleContext
    ) -> IntrinsicWidth:
        configured = config_chart_width(chart, resolved_style, ctx)
        if not isinstance(chart, TableChart) or table_width_is_pinned(chart):
            return configured
        estimate = preferred_chart_width(chart, ctx)
        try:
            resolved = render_ctx.pre_resolved.get(chart.id)
            if resolved is None:
                resolved = _resolve_with_runtime_inputs(
                    chart, results, variables, estimate, ctx
                )
            assert isinstance(resolved, ResolvedTableChart)
            natural = measure_table_natural_width(
                resolved, chart_rows(chart, results, variables), resolved_style
            )
        except DbtChartsError as exc:
            _log.debug("Table width measurement failed for %r: %s", chart.id, exc)
            return configured
        if natural is None:
            return configured
        padding = additive_padding(
            float(resolved_style.frame.card_padding), resolved.layout_padding
        )
        return IntrinsicWidth(None, natural + padding["left"] + padding["right"])

    return chart_width


def build_chart_datasets(
    resolved: ResolvedChart, results: ChartDataProvider, variables: VariableValues
) -> dict[str | None, ResultRows]:
    """Execute every query this chart references and map query_name -> rows and
    their declared column types.

    Always includes the base chart's own query (``resolved.query_name``,
    when set) — every chart, not just layered ones, resolves its rows from
    this one map. Cartesian
    families additionally get each typed overlay layer's own ``query:``
    override (the target-vs-actuals idiom: the base and an overlay read
    different tables) — layers with no override share the base chart's own
    ``query_name`` (baked at resolve time, see ``_resolve_one_layer``), so
    every layer key is already present via the base entry; the loop below
    only adds genuinely distinct override queries. The results provider already ran
    every one of these during the board's pre-execution pass
    (``collect_all_query_names``), so every lookup here is a cache hit, never
    a new query execution.
    """
    from dbt_charts.core.compile.models.chart.resolved._layer import (
        LayeredResolvedChart,
    )

    datasets: dict[str | None, ResultRows] = {
        resolved.query_name: (
            results.execute_query_result(resolved.query_name, variables)
            if resolved.query_name is not None
            else ResultRows([], {})
        )
    }
    # Only families that carry chart.layers (`.layers` is declared per-family,
    # not on the shared cartesian base — heatmap has no overlay concept) can
    # have per-layer query overrides.
    if not isinstance(resolved, LayeredResolvedChart) or not resolved.layers:
        return datasets
    for layer in resolved.layers:
        if layer.query_name is not None and layer.query_name not in datasets:
            datasets[layer.query_name] = results.execute_query_result(
                layer.query_name, variables
            )
    return datasets


def _reset_pie_modes(layout: Layout) -> None:
    """Forget every pie's mode: like the other sizing fields it belongs to one
    pass, so a board sized twice decides its pies twice."""
    for item in layout.items:
        item.pie_mode = None
        if item.board is not None:
            _reset_pie_modes(item.board.layout)


def stored_pie_mode(
    item: LayoutItem,
    resolved: ResolvedChart,
    result: ResultRows,
    resolved_style: ResolvedStyle,
) -> PieMode | None:
    """The mode of a pie placed in ``item``: decided on the first ask of a sizing
    pass and kept on the item for every later reader. None for any other chart.
    Raises ``ChartDataError`` for a pie the engine cannot fit.
    """
    if not isinstance(resolved, ResolvedPieChart):
        return None
    if item.pie_mode is None:
        item.pie_mode = sized_pie_mode(resolved, result, resolved_style)
    return item.pie_mode


def _record_pie_modes_in_tree(
    layout: Layout, render_ctx: SizingRenderCtx, results: ResolveDataProvider
) -> None:
    """Record the mode of every placed pie the measuring passes did not ask about.

    The height provider decides a pie's mode as it measures it, but a slot whose
    height is authored, or a second placement that hits the first one's cached
    measurement, is never measured. Every placed pie leaves sizing with its mode,
    or, when the engine cannot lay it out at all, as a chart that failed to render
    (its error tile), never with neither.
    """
    for item in active_layout_items(layout, render_ctx.variable_values):
        if item.board is not None:
            _record_pie_modes_in_tree(
                item.board.layout, _nested_render_ctx(render_ctx, item.board), results
            )
            continue
        if item.chart is None or item.pie_mode is not None or item.width <= 0:
            continue
        resolved = _require_resolved(
            render_ctx,
            item.chart,
            results,
            render_ctx.variables,
            item.width,
            render_ctx.resolved_style,
            render_ctx.chart_style_context,
        )
        if not isinstance(resolved, ResolvedPieChart):
            continue
        try:
            stored_pie_mode(
                item,
                resolved,
                build_chart_datasets(resolved, results, render_ctx.variables)[
                    resolved.query_name
                ],
                render_ctx.resolved_style,
            )
        except ChartDataError as exc:
            render_ctx.resolve_errors[item.chart.id] = ChartResolveFailure(
                diagnostic=stamp_chart_diagnostic(
                    exc, item.chart.id, item.chart.source_path
                ),
                identity=ChartIdentity.from_normalized(item.chart),
                title_fonts=own_title_fonts(render_ctx.chart_style_context, item.chart),
            )


def _render_chart_to_svg(
    resolved: ResolvedChart,
    results: ResolveDataProvider,
    variables: dict[str, Any],
    width: float,
    *,
    height: float | None = None,
    resolved_style: ResolvedStyle,
    padding: dict[str, int | float] | None = None,
    title_shift: TitleShift = NO_TITLE_SHIFT,
    measuring: bool = False,
    item: LayoutItem | None = None,
) -> tuple[str, float, float]:
    """Render a pre-resolved chart to SVG, returning (svg, width, height).

    Uses the single already-resolved ResolvedChart — no re-resolution.
    The results's query cache makes data fetch free (no re-execution).
    ``item`` is the layout item the chart is placed in; a pie reads (or, on
    first ask, records) its sized mode there.
    """
    from dbt_charts.core.render.chart.vega_lite import render_resolved_chart
    from dbt_charts.core.render.converters.chart import render_chart_artifact
    from dbt_charts.core.render.svg_utils import extract_svg_dimensions

    datasets = build_chart_datasets(resolved, results, variables)
    data = datasets[resolved.query_name]
    artifact = render_resolved_chart(
        resolved,
        data,
        resolved_style,
        width=width,
        height=height,
        padding=padding,
        datasets=datasets,
        title_shift=title_shift,
        measuring=measuring,
        pie_mode=(
            None
            if item is None
            else stored_pie_mode(item, resolved, data, resolved_style)
        ),
    )
    svg = render_chart_artifact(artifact, "svg")
    dims = extract_svg_dimensions(svg)
    return svg, dims.width, dims.height


def _torn_band(resolved_chart: ResolvedChart, chart: Chart) -> float:
    """The share a vertical torn bar chart grows by: its cap band sits on top of the plot
    a chart of its width would have, past ``max_height``, unless the author set the
    height. A horizontal chart's band sits in its width."""
    if (
        not isinstance(resolved_chart, ResolvedBarChart)
        or not isinstance(chart, BarChart)
        or resolved_chart.torn_break is None
        or resolved_chart.style.outliers.variant != "torn_with_cap"
        or resolved_chart.orientation == "horizontal"
        or chart.height is not None
    ):
        return 0.0
    return resolved_chart.style.outliers.cap.band


def _make_data_aware_height_provider(
    render_ctx: SizingRenderCtx,
    results: ResolveDataProvider,
    variables: dict[str, Any],
    card_padding: float,
    style_contexts: dict[int, ChartStyleContext],
) -> HeightProvider:
    """Create a HeightProvider that uses render-first sizing for Vega charts.

    For Vega-Lite charts: renders via vl-convert, caches SVG, returns actual height.
    For tables: uses actual row counts from results.
    For everything else: delegates to the static compile-time calculator.

    ``style_contexts`` maps ``id(resolved_style)`` to the chart_style_context
    from the SAME cascade pass — the ``HeightProvider`` protocol (``render/
    sizing.py``) threads each nested board's own ``resolved_style`` through the
    ``resolved_style`` parameter below, but this closure is built once over the
    root's ``render_ctx``. Looking up by identity keeps a chart nested under a
    ``theme:``-overridden board resolving against its own chart_style_context
    instead of silently baking the root board's.

    Render-first Vega sizing (vl-convert renders) only fires when
    render_ctx.results is not None. When render_ctx.results is None
    (render_first=False), the provider falls back to static aspect-ratio
    estimates for Vega charts while still sizing tables from row counts.
    """

    def _vertical_inset(resolved: ResolvedChart) -> float:
        """card_pad on top+bottom plus any chart-local style.<family>.padding.

        Reads the padding baked onto the resolved chart at construction time —
        keeps the sizing pass aligned with the render path's
        additive_padding(card_pad, chart_padding) so SVG-family slot heights
        carry the chart-local override (otherwise authoring
        style.table.padding.bottom = 40 short-changes natural_heights and
        cross-column alignment drifts).
        """
        padding = resolved.layout_padding
        return 2 * card_padding + padding.top + padding.bottom

    def _unresolved_height(
        chart: Chart, width: float, resolved_style: ResolvedStyle
    ) -> float:
        """Slot height for a chart whose resolve failed.

        The counterpart to ``_vertical_inset``, reading the board's chart
        padding instead of the chart's own: the chart-local override is baked
        onto the resolved chart, which is exactly what is missing here.
        """
        board_padding = resolved_style.chart_defaults.padding
        return (
            get_chart_content_height(chart, width=width, resolved_style=resolved_style)
            + 2 * card_padding
            + board_padding.top
            + board_padding.bottom
        )

    def _sizing_render_failed(
        chart: Chart,
        exc: DbtChartsError,
        width: float,
        resolved_style: ResolvedStyle,
    ) -> float:
        _log.warning("Chart %r failed to render during sizing: %s", chart.id, exc)
        render_ctx.resolve_errors[chart.id] = ChartResolveFailure(
            diagnostic=stamp_chart_diagnostic(exc, chart.id, chart.source_path),
            identity=ChartIdentity.from_normalized(chart),
            title_fonts=own_title_fonts(render_ctx.chart_style_context, chart),
        )
        return _unresolved_height(chart, width, resolved_style)

    def provider(
        item: LayoutItem,
        card_gap: float,
        gap: float,
        width: float,
        variable_values: dict[str, Any] | None,
        resolved_style: ResolvedStyle,
    ) -> float:
        if item.type == "chart" and item.chart:
            card_pad = card_padding

            # Resolve the table for this exact placement, then use actual row
            # counts for the height.
            if isinstance(item.chart, TableChart):
                resolved_table = _require_resolved(
                    render_ctx,
                    item.chart,
                    results,
                    render_ctx.variables,
                    width,
                    resolved_style,
                    style_contexts[id(resolved_style)],
                )
                # Row-count sizing structurally needs the resolved table; with
                # no resolution there is no row count to read, so the slot gets
                # the same board-padding estimate every other unresolved chart
                # gets and the error tile is drawn into it.
                if resolved_table is None:
                    return _unresolved_height(item.chart, width, resolved_style)
                assert isinstance(resolved_table, ResolvedTableChart)
                table_height = _get_table_height_from_data(
                    item.chart,
                    resolved_table,
                    results,
                    variables,
                    card_padding=card_pad,
                    board_style=resolved_style,
                    width=width,
                )
                if table_height is None:
                    return _unresolved_height(item.chart, width, resolved_style)
                return table_height + _vertical_inset(resolved_table)

            # callout and spark_bar draw to measure themselves, and either can
            # fail doing so (a callout's image ref, spark_bar's data shape). A
            # failure is that one chart's error tile: escaping to renderer.py's
            # board-level handler would blank every chart.
            if item.chart.type == "callout":
                resolved_callout = _require_resolved(
                    render_ctx,
                    item.chart,
                    results,
                    render_ctx.variables,
                    width,
                    resolved_style,
                    style_contexts[id(resolved_style)],
                )
                if resolved_callout is None:
                    return _unresolved_height(item.chart, width, resolved_style)
                # The board's render draws each placement in the engine's cell: no
                # SVG of the measure is kept.
                try:
                    actual_height = measure_in_cell(
                        resolved_callout, resolved_style, width, None
                    )
                except DbtChartsError as exc:
                    return _sizing_render_failed(item.chart, exc, width, resolved_style)
                render_ctx.natural_heights[(item.chart.id, width)] = actual_height
                return actual_height

            # spark_bar: the engine's cell draws it inside the padding the slot is shrunk
            # by, at its natural height; the slot adds that padding back.
            if item.chart.type == "spark_bar":
                resolved_spark_bar = _require_resolved(
                    render_ctx,
                    item.chart,
                    results,
                    render_ctx.variables,
                    width,
                    resolved_style,
                    style_contexts[id(resolved_style)],
                )
                if resolved_spark_bar is None:
                    return _unresolved_height(item.chart, width, resolved_style)
                padding = additive_padding(
                    card_padding, resolved_spark_bar.layout_padding
                )
                inner_width = max(width - padding["left"] - padding["right"], 0.0)
                # A spark_bar's rows are checked when the engine binds them, which
                # the resolver never reaches: a failure is that chart's error card.
                try:
                    actual_height = measure_in_cell(
                        resolved_spark_bar, resolved_style, inner_width, padding
                    )
                except DbtChartsError as exc:
                    return _sizing_render_failed(item.chart, exc, width, resolved_style)
                return actual_height + _vertical_inset(resolved_spark_bar)

            # custom: sized from its aspect-ratio box; it has no natural
            # height to measure, so a template failure shows at the main pass.
            if item.chart.type == "custom":
                resolved_custom = _require_resolved(
                    render_ctx,
                    item.chart,
                    results,
                    render_ctx.variables,
                    width,
                    resolved_style,
                    style_contexts[id(resolved_style)],
                )
                if resolved_custom is None:
                    return _unresolved_height(item.chart, width, resolved_style)
                inner_width = (
                    width
                    - 2 * card_pad
                    - resolved_custom.layout_padding.left
                    - resolved_custom.layout_padding.right
                )
                return get_chart_content_height(
                    item.chart, width=inner_width, resolved_style=resolved_style
                ) + _vertical_inset(resolved_custom)

            # Render-first Vega sizing.
            # Vega charts now render at full item width with card_pad as internal
            # Vega padding, so the returned SVG height already includes the inset.
            # Do NOT add 2*card_pad here — it would double-count the padding.
            if (
                render_ctx.results is not None
                and item.chart.type not in NON_ASPECT_RATIO_TYPES
                and item.chart.type not in _GEO_TYPES
            ):
                render_inner_width = width
                # A chart that failed to resolve falls through to the
                # static-estimate branch below, which sizes the slot its error
                # tile will be drawn into. _require_resolved has already
                # recorded the diagnostic.
                resolved_chart = _require_resolved(
                    render_ctx,
                    item.chart,
                    results,
                    render_ctx.variables,
                    render_inner_width,
                    resolved_style,
                    style_contexts[id(resolved_style)],
                )
                if resolved_chart is not None:
                    # The same cached ResolvedChart the render call below
                    # reuses, so its baked layout_padding is the single source
                    # of truth for this placement's chart-local padding (no
                    # separate cascade re-run).
                    chart_padding = resolved_chart.layout_padding
                    # static_estimate: the slot's content height, marks + chart padding
                    # (additive: card_pad + chart-local top/bottom).
                    static_estimate = (
                        get_chart_content_height(
                            item.chart,
                            width=render_inner_width,
                            resolved_style=resolved_style,
                        )
                        * (1 + _torn_band(resolved_chart, item.chart))
                        + 2 * card_pad
                        + chart_padding.top
                        + chart_padding.bottom
                    )
                    # Use item.height when it has been pre-set (future: cols alignment
                    # pre-pass). In the normal sizing flow item.height is 0 here because
                    # _calculate_rows_dimensions fires the provider in its first pass before
                    # the second pass sets item.height.  _fix_slot_heights_in_tree runs after
                    # calculate_layout_items to re-render at the final slot height when the
                    # two values diverge (e.g. a 600px wrapper around an 800px estimate).
                    slot_height = item.height if item.height > 0 else static_estimate

                    # Use cached result if already rendered at this width. Pie/arc
                    # charts have a fixed natural height (see the undershoot note
                    # below) — return the cached value as-is. Other chart types
                    # still floor to static_estimate, matching the non-cached path.
                    if (
                        item.chart.id,
                        render_inner_width,
                    ) in render_ctx.natural_heights:
                        cached_height = render_ctx.natural_heights[
                            (item.chart.id, render_inner_width)
                        ]
                        if item.chart.type in _FIXED_ASPECT_PIE_TYPES:
                            return cached_height
                        return max(cached_height, static_estimate)

                    try:
                        chart_svg, _, actual_height = _render_chart_to_svg(
                            resolved_chart,
                            render_ctx.results,
                            render_ctx.variables,
                            render_inner_width,
                            height=slot_height,
                            resolved_style=resolved_style,
                            padding=additive_padding(card_pad, chart_padding),
                            measuring=item.chart.type not in _FIXED_ASPECT_PIE_TYPES,
                            item=item,
                        )
                    except (ExecutionError, ChartDataError) as exc:
                        # Migrate-or-fail: only ExecutionError (query failed) and
                        # ChartDataError (vega-lite spec rejected) are expected
                        # data-side failures we estimate around. KeyError/ValueError/
                        # OSError/RuntimeError/LookupError are bug-class exceptions
                        # — let them surface loudly, do not silently render an
                        # aspect-ratio fallback that masks the bug.
                        _log.warning(
                            "Render-first sizing failed for chart %r "
                            "(will use aspect-ratio estimate): %s",
                            item.chart.id,
                            exc,
                        )
                    except RenderError as exc:
                        # The only RenderError this probe can hit from a chart's
                        # own authored content is an unsafe link scheme — estimate
                        # around it too.
                        if exc.code is not ERR_LINK_SCHEME_UNSAFE_AT_RENDER:
                            raise
                        _log.warning(
                            "Render-first sizing failed for chart %r "
                            "(will use aspect-ratio estimate): %s",
                            item.chart.id,
                            exc,
                        )
                    else:
                        if item.chart.type in _FIXED_ASPECT_PIE_TYPES:
                            # Pie/donut charts have a fixed natural height — direct-label
                            # aspect-ratio, or an arc-attached-table composition (e.g.
                            # "right" placement composes a short/wide SVG well below
                            # the generic aspect-ratio static_estimate). Only clamp a
                            # tiny rounding overshoot; trust a real undershoot as-is so
                            # the layout slot matches the actual composed content
                            # instead of reserving dead space below it.
                            if 0.0 <= actual_height - static_estimate <= 2.0:
                                actual_height = static_estimate
                        else:
                            # Clamp: tiny overshoot (≤2px above static_estimate) →
                            # static_estimate. Two-pass height correction (endpoint-label
                            # hconcat) can return actual_height = static_estimate + ε due
                            # to fractional-pixel rounding. Without the clamp,
                            # natural_heights differs by ε between endpoint_labels ON and
                            # OFF, causing row_height drift. Other undershoots are floored
                            # to static_estimate (aligns Vega chart heights within rows).
                            if actual_height - static_estimate <= 2.0:
                                actual_height = static_estimate

                        # A probe is not the slot's render (the engine corrects
                        # a support_table chart's height only there), so only a
                        # pie reuses it.
                        if item.chart.type in _FIXED_ASPECT_PIE_TYPES:
                            render_ctx.render_cache[
                                (
                                    item.chart.id,
                                    render_inner_width,
                                    actual_height,
                                    NO_TITLE_SHIFT,
                                )
                            ] = (chart_svg, actual_height)
                        render_ctx.natural_heights[
                            (item.chart.id, render_inner_width)
                        ] = actual_height
                        return actual_height

            # Fallback: static aspect-ratio estimate (marks + Vega padding).
            # Resolve any chart that didn't go through the render-first path
            # (e.g. kpi, which is in NON_ASPECT_RATIO_TYPES) so it lands in
            # pre_resolved for _build_resolved_layout.
            resolved_fallback = _require_resolved(
                render_ctx,
                item.chart,
                results,
                render_ctx.variables,
                width,
                resolved_style,
                style_contexts[id(resolved_style)],
            )
            if resolved_fallback is None:
                return _unresolved_height(item.chart, width, resolved_style)
            return get_chart_content_height(
                item.chart,
                width=width,
                resolved_style=resolved_style,
            ) + _vertical_inset(resolved_fallback)

        if item.type == "board" and item.board:
            data_aware = get_item_content_height(
                item,
                card_gap,
                gap,
                width,
                variable_values,
                height_provider=provider,
                resolved_style=resolved_style,
            )
            return max(data_aware, item.height)

        # Fallback for any other item types
        return get_item_content_height(
            item,
            card_gap,
            gap,
            width,
            variable_values,
            height_provider=provider,
            resolved_style=resolved_style,
        )

    return provider


def _placement_natural(
    item: LayoutItem, chart: Chart, render_ctx: SizingRenderCtx
) -> float | None:
    """A chart's natural height at this placement.

    A chart can sit in several rows at one width, and natural_heights holds only the
    last of them, so this placement's own slot render comes first.
    """
    slot_render = render_ctx.render_cache.get(
        (chart.id, item.width, item.height, NO_TITLE_SHIFT)
    )
    if slot_render is not None:
        return slot_render[1]
    return render_ctx.natural_heights.get((chart.id, item.width))


def _col_chart_body_target(
    items: list[LayoutItem], render_ctx: SizingRenderCtx
) -> float:
    """Max natural chart body height across the direct charts in a cols row.

    A nested board already filled its cell in the sizing pass, so it adds nothing.
    Non-aspect-ratio types (table, kpi, spark_bar) are excluded.
    Returns 0.0 if no Vega charts are found.
    """
    max_h = 0.0
    for item in items:
        if item.chart is not None and item.chart.type not in NON_ASPECT_RATIO_TYPES:
            h = _placement_natural(item, item.chart, render_ctx)
            if h is not None:
                max_h = max(max_h, h)
    return max_h


def _effective_alignment_target_for_chart(
    item: LayoutItem,
    chart: Chart,
    target_height: float,
    render_ctx: SizingRenderCtx,
) -> float:
    """Return the per-chart alignment target, capping pie/donut growth."""
    natural_h = _placement_natural(item, chart, render_ctx)
    if (
        chart.type in _FIXED_ASPECT_PIE_TYPES
        and natural_h is not None
        and target_height > natural_h
    ):
        return natural_h
    return target_height


def _align_cols_heights(
    items: list[LayoutItem], target_height: float, render_ctx: SizingRenderCtx
) -> None:
    """Re-render shorter Vega cols items at target_height; update their cache entries.

    Non-Vega items (table, KPI) are not re-rendered — their container gets the max
    height but their content stays at its natural height.
    """
    card_pad = float(render_ctx.resolved_style.frame.card_padding)

    if render_ctx.results is None:
        return

    results = render_ctx.results

    for item in items:
        if item.chart is None or item.chart.type in NON_ASPECT_RATIO_TYPES:
            continue
        chart_id = item.chart.id
        natural_h = render_ctx.natural_heights.get((chart_id, item.width))
        effective_target = _effective_alignment_target_for_chart(
            item,
            item.chart,
            target_height,
            render_ctx,
        )
        if natural_h is None or (
            abs(natural_h - effective_target) < 1.0 and item.title_shift.is_zero
        ):
            continue

        slot_width = item.width
        # A chart that failed to resolve has no alignment to do — it will be
        # drawn as an error tile at the height already assigned to its slot.
        resolved_chart = _require_resolved(
            render_ctx,
            item.chart,
            results,
            render_ctx.variables,
            slot_width,
            render_ctx.resolved_style,
            render_ctx.chart_style_context,
        )
        if resolved_chart is None:
            continue
        # Per-family padding, baked onto the resolved chart at construction time.
        chart_padding = resolved_chart.layout_padding
        try:
            chart_svg, _, actual_height = _render_chart_to_svg(
                resolved_chart,
                results,
                render_ctx.variables,
                slot_width,
                height=effective_target,
                resolved_style=render_ctx.resolved_style,
                padding=additive_padding(card_pad, chart_padding),
                title_shift=item.title_shift,
                item=item,
            )
        except ChartDataError as exc:
            # Migrate-or-fail: only ChartDataError (vega-lite rejected the spec)
            # is an expected per-chart render failure we keep going through.
            # Other exception types are bug-class — let them surface loudly.
            _log.warning(
                "Cols alignment re-render failed for chart %r; "
                "keeping original height: %s",
                chart_id,
                exc,
            )
            continue

        render_ctx.render_cache[
            (chart_id, item.width, effective_target, item.title_shift)
        ] = (
            chart_svg,
            actual_height,
        )


def _align_grid_rows(layout: Layout, render_ctx: SizingRenderCtx) -> None:
    """Align Vega chart heights within each row of a grid layout.

    Groups the drawn items by (placed row, height). Items with the same row
    and row_span share the same height and form one visual row band to align.
    """
    drawn = active_layout_items(layout, render_ctx.variable_values)
    columns = layout.columns if layout.columns is not None else DEFAULT_GRID_COLUMNS
    row_groups: dict[tuple[int, float], list[LayoutItem]] = {}
    for item, (row, _) in zip(drawn, grid_cells(drawn, columns), strict=True):
        row_groups.setdefault((row, item.height), []).append(item)
    for (_, row_height), row_items in row_groups.items():
        if len(row_items) > 1:
            _align_cols_heights(row_items, row_height, render_ctx)


def _fix_slot_heights_in_tree(layout: Layout, render_ctx: SizingRenderCtx) -> None:
    """Render every chart the sizing pass left without a render at its settled slot.

    Called after calculate_layout_items has set all item.height values. The
    sizing probe measures; it is not the slot's render, and a wrapper's explicit
    height can differ from the estimate the provider rendered at. This pass
    renders at item.height and caches it under the render pass's lookup key
    (chart_id, width, item.height, NO_TITLE_SHIFT), so the render pass makes no
    fresh engine call. It renders unshifted, as the natural-height lookups read
    it; cols alignment re-renders a shifted chart under its own shift.
    """
    if render_ctx.results is None:
        return

    card_pad = float(render_ctx.resolved_style.frame.card_padding)

    for item in active_layout_items(layout, render_ctx.variable_values):
        if item.board is not None:
            nested_ctx = _nested_render_ctx(render_ctx, item.board)
            _fix_slot_heights_in_tree(item.board.layout, nested_ctx)
            continue

        if item.chart is None or item.chart.type in NON_ASPECT_RATIO_TYPES:
            continue
        if item.height <= 0:
            continue

        chart_id = item.chart.id
        slot_key = (chart_id, item.width, item.height, NO_TITLE_SHIFT)
        if (
            render_ctx.natural_heights.get((chart_id, item.width)) is None
            or slot_key in render_ctx.render_cache
        ):
            continue

        # No render at the settled slot yet (a probe measures, it is not the slot's
        # render) — render at item.height so the render pass hits the cache.
        slot_width = item.width
        # A chart that failed to resolve has nothing to re-render — its slot
        # already holds the height its error tile will be drawn at.
        resolved_chart = _require_resolved(
            render_ctx,
            item.chart,
            render_ctx.results,
            render_ctx.variables,
            slot_width,
            render_ctx.resolved_style,
            render_ctx.chart_style_context,
        )
        if resolved_chart is None:
            continue
        # Per-family padding, baked onto the resolved chart at construction time.
        chart_padding = resolved_chart.layout_padding
        try:
            chart_svg, _, actual_height = _render_chart_to_svg(
                resolved_chart,
                render_ctx.results,
                render_ctx.variables,
                slot_width,
                height=item.height,
                resolved_style=render_ctx.resolved_style,
                padding=additive_padding(card_pad, chart_padding),
                title_shift=NO_TITLE_SHIFT,
                item=item,
            )
        except (ExecutionError, ChartDataError) as exc:
            _log.warning(
                "Slot-height re-render failed for chart %r "
                "(keeping aspect-ratio render): %s",
                chart_id,
                exc,
            )
            continue

        render_ctx.render_cache[slot_key] = (chart_svg, actual_height)
        render_ctx.natural_heights[(chart_id, item.width)] = actual_height


def _ensure_resolved_variants_in_tree(
    layout: Layout,
    render_ctx: SizingRenderCtx,
    results: ResolveDataProvider,
) -> None:
    """Resolve every final layout placement at its assigned slot width.

    Every layout item ends this pass with either a resolved variant or an entry
    in `render_ctx.resolve_errors` — the two branches `_resolve_layout_item`
    chooses between. Nothing to do with the return value here: a failure has
    already recorded itself, and the item becomes an error tile.
    """
    for item in active_layout_items(layout, render_ctx.variable_values):
        if item.board is not None:
            nested_ctx = _nested_render_ctx(render_ctx, item.board)
            _ensure_resolved_variants_in_tree(item.board.layout, nested_ctx, results)
        elif item.chart is not None:
            _require_resolved(
                render_ctx,
                item.chart,
                results,
                render_ctx.variables,
                item.width,
                render_ctx.resolved_style,
                render_ctx.chart_style_context,
            )


def _title_band_targets(
    item: LayoutItem,
    render_ctx: SizingRenderCtx,
    results: ResolveDataProvider,
    variable_values: VariableValues,
) -> list[tuple[LayoutItem, TitleMetrics]]:
    """The layout items that draw a cols cell's titles, with their title geometry.

    A cell that is a titled chart or a titled nested board draws its own title.
    An untitled board that only wraps a stack (the way a ``width:`` is authored)
    draws its first item's title, and an untitled board that only wraps a
    ``cols:`` draws one title per item, so those are the items to shift. Empty
    means the cell has no title this row can align.
    """
    # A details section draws its summary bar at its top edge, not a title.
    if item.details_variable:
        return []
    if item.chart is not None:
        resolved = _require_resolved(
            render_ctx,
            item.chart,
            results,
            render_ctx.variables,
            item.width,
            render_ctx.resolved_style,
            render_ctx.chart_style_context,
        )
        card_pad = float(render_ctx.resolved_style.frame.card_padding)
        if resolved is None:
            # A chart that failed to resolve still draws its authored title
            # above its error tile.
            failure = render_ctx.resolve_errors[item.chart.id]
            if (
                failed_title_text(
                    failure.identity.title,
                    render_ctx.variables,
                    render_ctx.resolved_style,
                )
                is None
            ):
                return []
            return [
                (
                    item,
                    failed_title_metrics(
                        failed_title_font(failure.title_fonts, item.width), card_pad
                    ),
                )
            ]
        padding = additive_padding(card_pad, resolved.layout_padding)
        # A pie's title band follows its sized mode; a pie the engine cannot fit
        # draws its error tile, outside any band.
        try:
            pie_mode = stored_pie_mode(
                item,
                resolved,
                build_chart_datasets(resolved, results, render_ctx.variables)[
                    resolved.query_name
                ],
                render_ctx.resolved_style,
            )
        except ChartDataError:
            return []
        metrics = chart_title_metrics(
            resolved,
            card_pad,
            item.width - padding["left"] - padding["right"],
            pie_mode,
        )
        return [] if metrics is None else [(item, metrics)]
    if item.board is None:
        return []
    board = item.board
    style = board.resolved_style
    card_pad = float(style.frame.card_padding)
    if not board.title:
        if board.text and not board.visible_variables and not board.layout.items:
            baseline = prose_heading_baseline(
                board,
                max(board.layout.content_width - 2 * card_pad, 1.0),
                variable_values,
            )
            if baseline is None:
                return []
            margin_top = style.margin.top if style.margin else 0.0
            return [
                (
                    item,
                    TitleMetrics(
                        ascent=margin_top
                        + effective_padding(style).top
                        + card_pad
                        + baseline,
                        tail=0.0,
                    ),
                )
            ]
        if (
            board.text
            or board.visible_variables
            or board.layout.type not in ("rows", "cols")
        ):
            return []
        drawn = active_layout_items(board.layout, variable_values)
        wrapped = drawn if board.layout.type == "cols" else drawn[:1]
        nested_ctx = _nested_render_ctx(render_ctx, board)
        wrapper_top = (style.margin.top if style.margin else 0.0) + (
            effective_padding(style).top
        )
        return [
            (target, TitleMetrics(metrics.ascent + wrapper_top, metrics.tail))
            for inner in wrapped
            for target, metrics in _title_band_targets(
                inner, nested_ctx, results, variable_values
            )
        ]
    inline_band = should_use_title_inline_band(
        board.title,
        board.visible_variables,
        board.layout.content_width,
        style,
        card_pad,
        variable_values,
        board.level,
        board.base_dir,
        root=False,
    )
    metrics = board_title_metrics(
        board,
        variable_values=variable_values,
        inline_band=inline_band,
    )
    return [] if metrics is None else [(item, metrics)]


def _assign_title_shifts_in_tree(
    layout: Layout,
    render_ctx: SizingRenderCtx,
    results: ResolveDataProvider,
    variable_values: VariableValues,
) -> None:
    """Give every cols row's titled cells a shared first baseline and body top.

    Runs whether or not the sizing pass rendered anything: the shifts come from
    the resolved titles alone, and the render pass reads them off the layout items.
    Inner rows go first: a row an untitled ``cols:`` wraps shares its parent's
    band, so the parent's shift is the one that stands.
    """
    for item in active_layout_items(layout, render_ctx.variable_values):
        if item.board is not None:
            _assign_title_shifts_in_tree(
                item.board.layout,
                _nested_render_ctx(render_ctx, item.board),
                results,
                variable_values,
            )
    if layout.type == "cols":
        cells = [
            cell
            for item in active_layout_items(layout, variable_values)
            for cell in _title_band_targets(item, render_ctx, results, variable_values)
        ]
        shifts = row_title_shifts([metrics for _, metrics in cells])
        for (target, _), shift in zip(cells, shifts, strict=True):
            target.title_shift = shift


def _shifts_a_board(layout: Layout, variable_values: VariableValues) -> bool:
    """Whether the title band moved any nested board's title or text down."""
    return any(
        item.board is not None
        and (
            not item.title_shift.is_zero
            or _shifts_a_board(item.board.layout, variable_values)
        )
        for item in active_layout_items(layout, variable_values)
    )


def _align_all_cols_in_tree(layout: Layout, render_ctx: SizingRenderCtx) -> None:
    """Walk the layout tree depth-first and align cols/grid heights where needed."""
    if render_ctx.render_cache and layout.items:
        if layout.type == "cols":
            chart_target = _col_chart_body_target(layout.items, render_ctx)
            if chart_target > 0:
                for item in layout.items:
                    if (
                        item.chart is not None
                        and item.chart.type not in NON_ASPECT_RATIO_TYPES
                    ):
                        item.height = _effective_alignment_target_for_chart(
                            item,
                            item.chart,
                            chart_target,
                            render_ctx,
                        )
                _align_cols_heights(layout.items, chart_target, render_ctx)
        elif layout.type == "grid":
            _align_grid_rows(layout, render_ctx)

    # Nested layouts are always modeled as nested boards in the Board tree;
    # board-only recursion is correct and complete.
    for item in active_layout_items(layout, render_ctx.variable_values):
        if item.board is not None and item.board.layout.items:
            nested_ctx = _nested_render_ctx(render_ctx, item.board)
            _align_all_cols_in_tree(item.board.layout, nested_ctx)


def _snapshot_authored_slot_heights(
    layout: Layout,
    inherited_authored: bool,
    out: dict[str, float],
    variable_values: VariableValues,
) -> None:
    """Record chart_id -> item.height for every chart under an authored ancestor.

    Must run after ``calculate_layout_items`` (and ``_fix_slot_heights_in_tree``)
    have assigned real slot heights, but before ``_align_all_cols_in_tree`` — the
    cols-alignment step re-expands a `cols:`-wrapped chart's ``item.height`` to
    its natural/unconstrained size to keep siblings visually aligned, discarding
    the authored cap this snapshot exists to preserve.

    Reads ``item.height`` directly rather than re-deriving a budget from
    ``item.layout_height`` (the raw authored string): the sizing pass has
    already done that arithmetic correctly for every layout shape, including
    splitting a `rows:` wrapper's height across its children and resolving a
    percentage-authored height against real available space. Re-deriving it a
    second time here would just grow a second cascade that can drift from the
    first — which is exactly how round 2 of this detector went wrong for
    `rows:` wrappers with more than one child.

    ``inherited_authored`` tracks only whether *some* ancestor (or the item
    itself) declared a literal ``layout_height`` — the gate for "was this
    chart's height ever a deliberate authoring choice" — separately from the
    pixel value, which always comes from ``item.height``.
    """
    for item in active_layout_items(layout, variable_values):
        authored = bool(item.layout_height) or inherited_authored
        if item.chart is not None and authored and item.height > 0:
            out[item.chart.id] = item.height
        if item.board is not None:
            _snapshot_authored_slot_heights(
                item.board.layout, authored, out, variable_values
            )


def calculate_data_aware_layout(
    board: Board,
    results: ResolveDataProvider,
    variables: dict[str, Any] | None = None,
    render_first: bool = True,
    *,
    pre_resolved: dict[str, ResolvedChart] = {},  # noqa: B006 — read-only sentinel
    resolved_variants: ResolvedChartVariants | EllipsisType = ...,
    resolve_errors: dict[str, ChartResolveFailure] | EllipsisType = ...,
    authored_slot_heights: dict[str, float] | EllipsisType = ...,
    hug_board: Board | EllipsisType = ...,
) -> tuple[Board, RenderCache]:
    """Calculate layout dimensions using actual query data for table sizing.

    Uses the results to get actual row counts for table charts and renders
    Vega-Lite charts to get true heights.

    Must be called after query results are cached on the results.

    Args:
        board: Board with layout structure
        results: ResolveDataProvider with cached query results
        variables: Variable values for query execution
        render_first: When True, Vega-Lite charts are rendered during sizing to
            get actual heights (render-first sizing). Set False for non-SVG
            formats (yaml/json/text) to avoid unnecessary chart rendering.
        pre_resolved: Already-resolved charts (chart_id → ResolvedChart).
            When provided, the sizing pass renders these directly, avoiding a
            second resolution per chart. Always pass from build_resolved_board.
        resolve_errors: When given, populated in place with chart_id -> the
            failure recorded for every chart whose resolution raised. Charts
            listed here have no entry in ``resolved_variants``.
        authored_slot_heights: When given, populated in place with
            chart_id -> the real px slot height assigned to every chart under
            an authored ancestor, captured before cols-alignment can overwrite
            it. See ``_snapshot_authored_slot_heights``.
        hug_board: The board whose items the container width hugs, when that
            is more than ``board``: a render that emptied its hidden tabs
            (``tab_scope.scope_tabs``) passes the whole board, so the hidden
            tabs still count. Tabs layouts are measured without data
            (``layout_intrinsic_width``), so this reads no hidden query.

    Returns:
        (Board with calculated dimensions, render_cache mapping chart_id
        to (svg_string, actual_height) for Vega charts rendered during sizing)
    """
    frame = board.resolved_style.frame
    _reset_pie_modes(board.layout)

    # variables=None means "no variable overrides" — normalize to {} here so
    # downstream code (SizingRenderCtx, height provider) always works with a dict.
    effective_vars = variables if variables is not None else {}
    # What the sizing pass measures against. The charts already render at the
    # committed values; a title interpolating one, and a variable control
    # displaying one, have to be measured at them too, or this pass reserves
    # space for a board the render never draws. Layered over the defaults
    # because a request names only the variables it changed. This also
    # covers the tabs layout, which resolves its active tab against this same
    # merged state (e.g. a URL param) — sizing must measure the same tab the
    # renderer emits. Merge here rather than trust the caller to pre-merge:
    # renderer.py's merged_variables already is this superset, so the merge
    # is a no-op for production, but a caller that passes only its own
    # overrides (e.g. `{}` for "no overrides") still gets the declared
    # defaults for everything else this pass measures.
    variable_values = {**board.variable_defaults, **effective_vars}
    # render_ctx.results=None disables render-first Vega sizing.
    render_ctx = SizingRenderCtx(
        resolved_style=board.resolved_style,
        chart_style_context=board.chart_style_context,
        results=results if render_first else None,
        variables=effective_vars,
        variable_values=variable_values,
        pre_resolved=pre_resolved,
        resolved_variants=(resolved_variants if resolved_variants is not ... else {}),
        resolve_errors=(resolve_errors if resolve_errors is not ... else {}),
    )
    container_width = board_container_width(
        board if hug_board is ... else hug_board,
        variable_values,
        _make_chart_width_measurer(render_ctx, results, effective_vars),
        item_is_drawn,
    )
    content_width = max(container_width - 2 * float(frame.margin), 0.0)
    min_height = float(frame.min_height)
    card_padding = float(frame.card_padding)

    card_gap = float(frame.card_gap) if board.card_gap else 0.0
    gap = get_board_gap(board)

    plan_board_prose(board, variable_values, content_width)
    # Build a data-aware height provider
    height_provider = _make_data_aware_height_provider(
        render_ctx,
        results,
        effective_vars,
        card_padding=card_padding,
        style_contexts=_style_contexts_by_resolved_style_id(board),
    )

    def size_layout() -> None:
        container_height = calculate_layout_height(
            board.layout,
            card_gap,
            gap,
            min_height,
            available_width=content_width,
            variable_values=variable_values,
            height_provider=height_provider,
            resolved_style=board.resolved_style,
        )

        if board.title:
            title_measure_width = max(content_width - 2 * card_padding, 0.0)
            board_title_height = get_title_height(
                board.title,
                title_measure_width,
                variable_values,
                level=board.level,
                root=True,
                resolved_style=board.resolved_style,
                base_dir=board.base_dir,
            )
            container_height += board_title_height + gap + card_gap

        board.layout.width = container_width
        board.layout.height = container_height
        board.layout.content_width = content_width
        board.layout.content_height = container_height

        calculate_layout_items(
            board.layout,
            content_width,
            container_height,
            card_gap,
            gap,
            variable_values,
            height_provider,
            resolved_style=board.resolved_style,
        )
        _record_pie_modes_in_tree(board.layout, render_ctx, results)
        _assign_title_shifts_in_tree(board.layout, render_ctx, results, variable_values)

    size_layout()
    # A nested board's title shift drops its layout, which the first pass sized
    # without it: size again so the drop comes out of the board's own cell.
    if _shifts_a_board(board.layout, variable_values):
        size_layout()

    # Slot-height fix: render each measured chart at its assigned slot height
    # (the sizing provider ran before item.height was set, and measures rather
    # than renders).
    if render_ctx.natural_heights:
        _fix_slot_heights_in_tree(board.layout, render_ctx)

    # Capture the real, per-chart assigned slot height before cols-alignment
    # can overwrite it — see _snapshot_authored_slot_heights.
    _snapshot_authored_slot_heights(
        board.layout,
        False,
        authored_slot_heights if authored_slot_heights is not ... else {},
        variable_values,
    )

    # Cols alignment: walk tree, re-render shorter Vega items at aligned height
    if render_ctx.render_cache:
        _align_all_cols_in_tree(board.layout, render_ctx)

    _ensure_resolved_variants_in_tree(board.layout, render_ctx, results)

    return board, render_ctx.render_cache
