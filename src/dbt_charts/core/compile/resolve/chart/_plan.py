"""The cartesian prelude and postlude every family resolver composes explicitly.

``plan_cartesian`` runs the shared setup (channels, axis cascade bake) every
cartesian family needs before its own stack/zero/domain math.
``build_cartesian_axes`` runs the shared teardown (the two
``ResolvedAxisStyle`` builds, the style tail, and the tooltip-format merge)
once each family has finished mutating its own axis pair; the caller passes
its final, post-mutation axes directly, not a ``CartesianPlan``.
Tick/zero/domain resolution stays in each family's own file — this module
only shares what every family assembles identically.
"""

from __future__ import annotations

from collections.abc import Iterable
from dataclasses import dataclass, replace
from typing import Any, Literal, TypedDict

from dbt_charts.core.compile.errors import CompilationError
from dbt_charts.core.compile.models.chart.authored import MultiplesConfig
from dbt_charts.core.compile.models.chart.normalized import (
    AreaChart,
    BarChart,
    LineChart,
    ScatterChart,
)
from dbt_charts.core.compile.models.chart.resolved import ResolvedStyleChannel
from dbt_charts.core.compile.models.primitives import ResolvedFormat
from dbt_charts.core.compile.models.style.authored import AxisXStylePatch
from dbt_charts.core.compile.models.style.context import ChartStyleContext
from dbt_charts.core.compile.models.style.resolved import ResolvedAxisStyle
from dbt_charts.core.compile.models.style.theme import AxisXStyle, AxisYStyle
from dbt_charts.core.compile.resolve.chart._axes import (
    BakedAxis,
    BakedCartesianAxes,
    _bake_cartesian_axes,
    _edge_or_none,
    _extract_axis_overrides,
    settle_axis_edges,
)
from dbt_charts.core.compile.resolve.chart._axis_color import (
    bake_axis_color,
    base_axis_ink,
)
from dbt_charts.core.compile.resolve.chart._channels import (
    _channels_for,
    _classifier_defaults,
    _classify_to_channel_type,
    _column_numeric_values,
)
from dbt_charts.core.compile.resolve.chart._chart_rows import ChartRows
from dbt_charts.core.compile.resolve.chart._domain import (
    _CartesianTickResolution,
    _y_gridline_caps_bottom,
)
from dbt_charts.core.compile.resolve.chart._palette import (
    _cartesian_style_tail,
    _effective_single_series_fill,
    _HasColor,
    _with_color_tokens,
)
from dbt_charts.core.compile.resolve.style.axis_cascade import (
    AxisOverrides,
    _family_axis_slot,
    build_resolved_axis,
)
from dbt_charts.core.compile.resolve.style.chart_context import CartesianFamilyChart
from dbt_charts.core.compile.resolve.style.chart_style import over_board_family_color
from dbt_charts.core.compile.resolve.style.inherit_resolver import merge_unset
from dbt_charts.core.diagnostics.codes_compile import (
    ERR_AXIS_DOMAIN_NOT_NUMBERS,
    ERR_DOMAIN_OPEN_END_UNSUPPORTED,
    ERR_HISTOGRAM_LOG_SCALE_NOT_SUPPORTED,
    ERR_SCALE_TYPE_SCATTER_ONLY,
)

__all__ = [
    "CartesianPlan",
    "build_cartesian_axes",
    "plan_cartesian",
    "quantitative_channel_values",
    "x_channel_type",
]


def x_channel_type(
    normalized: LineChart | BarChart | AreaChart | ScatterChart,
    data: ChartRows,
    chart_style_context: ChartStyleContext,
    chart_type: str,
) -> tuple[str, bool]:
    """The x channel's type: ``nominal`` when the cascade's ``axis_x.type``
    says so, else what the column's values classify as; and whether that type
    is the classifier's default for a column with no non-null value.

    ``axis_x.type`` sits only on the ``axis_x`` slots (the chart's own, its
    family's, ``charts.axis_x``), never on a channel-typed slot, so it is
    read before the channel type that picks those slots is known.
    """
    chart_x = normalized.style.axis_x if normalized.style is not None else None
    family_x = _family_axis_slot(chart_style_context, chart_type, "axis_x")
    assert family_x is None or isinstance(family_x, AxisXStylePatch), family_x
    authored = next(
        (
            layer.type
            for layer in (chart_x, family_x, chart_style_context.axis_x)
            if layer is not None and layer.type is not None
        ),
        None,
    )
    if authored == "nominal":
        return "nominal", False
    return (
        _classify_to_channel_type(normalized.x, data, is_dimension=True),
        _classifier_defaults(normalized.x, data),
    )


def quantitative_channel_values(
    data: ChartRows, y: str | list[str] | None
) -> list[float]:
    """Every value a cartesian family's own y measure(s) will paint.

    Feeds the per-chart sub-$1 format vote (resolve_format_parts_for_values) at
    both tooltip-format candidates: the chart-authored one
    (_measure_tooltip_format) and the board-default fallback
    (_cartesian_style_tail). A multi-metric line's list of y fields votes as
    one set, same as the donut's theta-plus-total vote — mirrors bar's own
    "y is always the measure, regardless of orientation" contract, so a
    horizontal bar's category/measure swap never needs a special case here.
    Called by bar/line/area/scatter, whose tooltip formats y (and, for
    scatter, x too — see scatter.py's own vote). Heatmap and histogram never
    call this: their tooltip's own measure is not y (heatmap's color
    channel, histogram's VL-computed count), so each votes independently at
    its own call site instead.
    """
    if y is None:
        return []
    fields = [y] if isinstance(y, str) else y
    values: list[float] = []
    for field in fields:
        values.extend(_column_numeric_values(data, field))
    return values


# The five families plan_cartesian serves (histogram reuses BarChart). Not
# ``Chart`` — that wider union also covers non-cartesian families (kpi,
# table, callout, ...) that inherit BaseModel directly rather than the
# shared _CartesianChartFields base _channels_for requires. Every member
# here declares its own ``style``/``x_label``/``y_label`` field, so plan_cartesian
# reads them straight off ``normalized`` instead of taking them as separate
# parameters.


class _StyleTail(TypedDict):
    """The ``ResolvedXxxStyle`` kwargs every cartesian family splats in verbatim."""

    tooltip_format: ResolvedFormat
    axis_x: ResolvedAxisStyle
    axis_y: ResolvedAxisStyle


@dataclass(frozen=True)
class CartesianPlan:
    """Output of the shared cartesian prelude, before family-specific work.

    ``primary`` stays ``Any``, deliberately not narrowed to
    ``_CartesianChartStyle | None`` (the type ``_extract_axis_overrides``
    already uses for this same value): four shared helpers every family
    calls with ``primary``
    (``_effective_palette``, ``_effective_warned_palette``,
    ``_resolved_series_label``, ``_effective_single_series_fill``) instead
    take ``_HasColor | None``, and pyright's Protocol matching for a mutable
    attribute is invariant — ``_CartesianChartStyle.color: ColorStyle | None``
    does not satisfy ``_HasColor.color: ColorStyle | GradientColorStyle
    | None``, even though every real value trivially would. Narrowing
    ``_HasColor`` would under-type pie/geo's own callers (which need the
    wider union); widening ``_CartesianChartStyle.color`` reverses a
    deliberate, documented narrowing on the theme model itself (see the
    ``color`` field override comment on ``_chart_base.py``'s
    ``_PaintedChartStyleBaseAllOptional`` stub). Both are theme/style-model changes
    outside this struct's one field.
    """

    primary: Any
    channels: dict[str, ResolvedStyleChannel]
    axes: BakedCartesianAxes
    axis_overrides: AxisOverrides


def plan_cartesian(
    normalized: CartesianFamilyChart,
    data: ChartRows,
    chart_style_context: ChartStyleContext,
    chart_type: str,
    x_channel_type: str,
    y_channel_type: str,
    multiples: MultiplesConfig | None,
    y: str | list[str] | None,
    *,
    has_quantitative_axis: bool,
    temporal_band_axes: frozenset[Literal["axis_x", "axis_y"]],
    x_type_defaulted: bool,
    y_type_defaulted: bool,
    horizontal: bool | None,
    leave_auto_format: bool = False,
) -> CartesianPlan:
    """Run the shared cartesian prelude: channels, axis bake.

    ``x_channel_type``/``y_channel_type``/``multiples``/``y`` are
    family-supplied rather than read off ``normalized`` here: heatmap
    hardcodes both channel types to "nominal" instead of classifying the
    data, and histogram passes ``multiples=None, y=None`` regardless of what
    its (reused ``BarChart``-typed) ``normalized.multiples``/``.y`` carry, and
    bar passes them as ``None`` too because its mirror default depends on
    orientation, resolved afterward — all are family decisions, not branches
    inside this function.

    ``has_quantitative_axis`` is likewise family-supplied: heatmap passes
    False because both its axes are nominal, so its style patch structurally
    has no ``axis_quantitative`` field to read (see
    ``_QuantitativeAxisChartStyleMixin`` in ``compile/models/style/theme/
    _chart_base.py``). Every other cartesian family keeps the default.

    ``x_type_defaulted``/``y_type_defaulted`` mark a channel type the family
    took from a classifier that found no non-null value; heatmap declares both
    axes nominal, so neither is defaulted.
    """
    primary = _with_color_tokens(
        over_board_family_color(normalized, normalized.style, chart_style_context),
        chart_style_context,
    )
    channels = _channels_for(normalized, data)
    quantitative = (
        primary.axis_quantitative
        if has_quantitative_axis and primary is not None
        else None
    )
    axis_overrides = _extract_axis_overrides(primary, quantitative)
    baked = _bake_cartesian_axes(
        chart_style_context,
        normalized,
        chart_type,
        x_channel_type,
        y_channel_type,
        axis_overrides,
        x_type_defaulted,
        y_type_defaulted,
        multiples=multiples,
        y=y,
        temporal_band_axes=temporal_band_axes,
        leave_auto_format=leave_auto_format,
    )
    _reject_bent_scale_off_scatter(normalized.id, normalized.type, baked)
    _reject_log_scale_on_histogram(normalized.id, normalized.type, baked)
    _reject_unfitted_open_domain(normalized.id, normalized.type, baked)
    _reject_text_scatter_y_domain(normalized.id, normalized.type, baked)
    if horizontal is not None:
        ax, ay, _ = settle_axis_edges(
            baked.x.style, baked.y.style, axis_overrides, horizontal, normalized.id
        )
        baked = replace(
            baked, x=replace(baked.x, style=ax), y=replace(baked.y, style=ay)
        )
    if baked.y.style.color is not None:
        baked = replace(
            baked,
            y=replace(
                baked.y,
                style=bake_axis_color(
                    baked.y.style,
                    axis_overrides.y,
                    _series_axis_ink(
                        normalized, chart_type, chart_style_context, primary
                    ),
                    chart_style_context,
                    normalized.id,
                ),
            ),
        )
    return CartesianPlan(
        primary=primary, channels=channels, axes=baked, axis_overrides=axis_overrides
    )


def _reject_unfitted_open_domain(
    chart_id: str, chart_type: str, baked: BakedCartesianAxes
) -> None:
    """Raise when a domain has a null end on an axis no resolver fits to the data.

    Only the measure y-axis of a line, area, bar or scatter closes a null end.
    """
    axes: list[tuple[str, AxisXStyle | AxisYStyle]] = [("axis_x", baked.x.style)]
    if chart_type in ("heatmap", "histogram"):
        axes.append(("axis_y", baked.y.style))
    for axis, style in axes:
        continuous = style.scale.continuous if style.scale is not None else None
        if (
            continuous is not None
            and continuous.domain is not None
            and None
            in (
                continuous.domain.min,
                continuous.domain.max,
            )
        ):
            raise CompilationError.from_code(
                ERR_DOMAIN_OPEN_END_UNSUPPORTED,
                chart_id=chart_id,
                axis=axis,
                chart_type=chart_type,
            )


def _reject_text_scatter_y_domain(
    chart_id: str, chart_type: str, baked: BakedCartesianAxes
) -> None:
    """Raise when a scatter's continuous y domain has a text end.

    Vega reads a text end as NaN and draws an axis with no range and no points.
    """
    if chart_type != "scatter":
        return
    style = baked.y.style
    continuous = style.scale.continuous if style.scale is not None else None
    if continuous is None or continuous.domain is None:
        return
    ends = (continuous.domain.min, continuous.domain.max)
    if any(isinstance(end, str) for end in ends):
        raise CompilationError.from_code(
            ERR_AXIS_DOMAIN_NOT_NUMBERS,
            chart_id=chart_id,
            field_path="axis_y.scale.continuous.domain",
            domain=f"[{ends[0]}, {ends[1]}]",
        )


_BENT_SCALE_TYPES = frozenset({"pow", "sqrt", "symlog"})


def _reject_bent_scale_off_scatter(
    chart_id: str, chart_type: str, baked: BakedCartesianAxes
) -> None:
    """Raise when a family that draws every axis linear authors a bent scale.

    Only a scatter bends its axes. A line, area, bar or histogram would draw
    linear marks under an axis description naming the type, whichever axis
    carries it and whatever its x resolved to (numeric, time or category).
    ``chart_type`` names the family in the message, so a funnel reads as one.
    """
    if chart_type in ("scatter", "heatmap"):
        return
    for axis, style in (("axis_x", baked.x.style), ("axis_y", baked.y.style)):
        continuous = style.scale.continuous if style.scale is not None else None
        if continuous is not None and continuous.type in _BENT_SCALE_TYPES:
            raise CompilationError.from_code(
                ERR_SCALE_TYPE_SCATTER_ONLY,
                chart_id=chart_id,
                chart_type=chart_type,
                axis=axis,
                scale_type=continuous.type,
            )


def _reject_log_scale_on_histogram(
    chart_id: str, chart_type: str, baked: BakedCartesianAxes
) -> None:
    """Raise when a histogram authors a log axis, which it would draw linear."""
    if chart_type != "histogram":
        return
    for axis, style in (("axis_x", baked.x.style), ("axis_y", baked.y.style)):
        continuous = style.scale.continuous if style.scale is not None else None
        if continuous is not None and continuous.type == "log":
            raise CompilationError.from_code(
                ERR_HISTOGRAM_LOG_SCALE_NOT_SUPPORTED,
                chart_id=chart_id,
                axis=axis,
            )


def _series_axis_ink(
    normalized: CartesianFamilyChart,
    chart_type: str,
    chart_style_context: ChartStyleContext,
    primary: _HasColor | None,
) -> tuple[str | None, str]:
    """The one ink the chart's own y axis holds, with why there is none if not."""
    if not isinstance(normalized, (LineChart, BarChart, AreaChart, ScatterChart)):
        return base_axis_ink(chart_type, False, False, False, "")
    return base_axis_ink(
        chart_type,
        normalized.color is not None,
        isinstance(normalized.y, list),
        bool(normalized.layers)
        and not any(
            layer.axis_y is not None and layer.axis_y.position is not None
            for layer in normalized.layers
        ),
        _authored_base_ink(normalized, chart_style_context)
        or _effective_single_series_fill(
            chart_style_context,
            primary,
            _PRIMARY_MARK_PAINT[type(normalized)],
            rhythm_slot=normalized.rhythm_slot,
            has_layers=bool(normalized.layers),
        ),
    )


_PRIMARY_MARK_PAINT: dict[type, tuple[str, ...]] = {
    BarChart: ("marks", "bar", "color"),
    LineChart: ("marks", "line", "stroke", "color"),
    AreaChart: ("marks", "area", "color"),
    ScatterChart: ("marks", "point", "color"),
}


def _authored_base_ink(
    normalized: LineChart | BarChart | AreaChart | ScatterChart,
    chart_style_context: ChartStyleContext,
) -> str | None:
    """The series color the chart's own marks author: a line's stroke, a
    scatter's point. An area's fill and a bar's come from the palette."""
    if isinstance(normalized, LineChart):
        patch = _with_color_tokens(normalized.style, chart_style_context)
        stroke = merge_unset(
            chart_style_context.line.marks.line,
            patch.marks.line if patch is not None and patch.marks else None,
        ).stroke
        return None if stroke is None else stroke.color
    if isinstance(normalized, ScatterChart):
        patch = _with_color_tokens(normalized.style, chart_style_context)
        return merge_unset(
            chart_style_context.scatter.marks.point,
            patch.marks.point if patch is not None and patch.marks else None,
        ).color
    return None


def build_cartesian_axes(
    chart_id: str,
    chart_type: str,
    chart_style_context: ChartStyleContext,
    x: BakedAxis[AxisXStyle],
    y: BakedAxis[AxisYStyle],
    ax_edge: Literal["left", "right"] | None,
    ticks: _CartesianTickResolution,
    column_forming: bool,
    measure_tooltip_format: ResolvedFormat | None,
    tooltip_format_values: Iterable[float | None],
    zero_anchor: bool,
    endpoint_rail_may_discard_domain: bool,
    ax_is_quantitative: bool,
    ay_is_quantitative: bool,
    ay_quantitative_for_alignment: bool | None = None,
    *,
    ay_floors_tick_step: bool,
) -> tuple[ResolvedAxisStyle, _StyleTail]:
    """Run the shared cartesian postlude: the resolved y-axis + the style tail.

    ``ax`` (the resolved x-axis) is not returned: it only ever feeds
    ``style_tail["axis_x"]`` below, and every call site already reads that
    off the tail rather than the axis object directly.

    ``x``/``y`` are the plan's baked axes (``replace(plan.axes.y, style=...)``
    after a y-style mutation); heatmap and histogram pass ``as_literal()`` axes.

    ``measure_tooltip_format`` folds the two spellings every family used to
    apply separately (a conditional override in bar/line/area, an
    unconditional override with a fallback in scatter) into the one formula
    below — verified to already produce the same value either way, since
    ``_cartesian_style_tail`` bakes that same fallback as its own default.

    ``tooltip_format_values`` is every value the chart's own quantitative
    measure(s) will paint (empty for heatmap/histogram, whose y is nominal
    or has no real column) — passed to ``_cartesian_style_tail`` so its
    fallback tooltip format floors sub-$1 money the same way the
    chart-authored candidate does.

    This is the one place both axes of a cartesian pair are known at once,
    which is why it — not ``build_resolved_axis`` itself — computes
    ``y_gridline_caps_bottom`` for ``ax``: resolving ``axis_x.ticks.visible:
    "auto"`` needs the y-axis's own baked ladder/domain, which a single-axis
    builder structurally can't see.

    ``zero_anchor`` is the same bool each family already computed to call
    ``_resolve_cartesian_ticks`` with (bar's ``bar_zero``, line's
    ``zero_anchored_line``, ...) — passed again here rather than re-derived,
    because ``y.style.scale.continuous.zero`` does not always carry it: a
    single-metric line/area/bar anchors at zero via the engine's
    render-time ``datum: 0`` rule, not a resolve-time bake, so the scale
    field alone would under-detect the zero-anchored case.

    ``endpoint_rail_may_discard_domain`` says whether this axis's baked
    ``domain_min`` might be silently dropped at render time by the
    endpoint-label rail's shared-scale composition (see
    ``_y_domain_floor``'s own docstring) — only area's multi-series,
    non-stacked path can be True; every other family/shape passes False.

    ``ax_is_quantitative``/``ay_is_quantitative`` are the real channel-type
    fact for each axis — is the field it draws numeric or categorical —
    published verbatim onto ``ResolvedAxisStyle.is_quantitative``. Every
    family must state both explicitly: heatmap's are both False (nominal
    x and y), a plain bar/line/area/histogram's y is always True (the
    measure field, regardless of bar's ``orientation``), and scatter's
    mirror its own per-axis channel classification.

    ``ay_quantitative_for_alignment`` overrides ``ay_is_quantitative`` for
    the digit-alignment gate only (``build_resolved_axis``'s
    ``_force_right``) — needed exactly once, by a horizontal bar: its
    measure axis is quantitative by channel type (``ay_is_quantitative=
    True``) but renders on VL's x channel rather than the column-forming
    axis the alignment gate is about, so bar passes the orientation-derived
    bool here instead. Every other family leaves this ``None`` — the two
    questions coincide there, so ``ay_is_quantitative`` alone answers both.

    ``ay_floors_tick_step`` says whether the axis's own resolved format is the
    one that paints its ticks, so a fixed-decimal format may floor Vega-Lite's
    tick step (``build_resolved_axis``'s ``floor_tick_step``). False where the
    paint format is overridden -- a ``stack: normalize`` axis always paints
    percent -- or the y axis is not a measure. Required, never defaulted.
    """
    measure_values = tuple(tooltip_format_values)
    ax = build_resolved_axis(
        x.style,
        band_position=x.band_position,
        edge=ax_edge,
        format=x.format,
        is_quantitative=ax_is_quantitative,
        column_forming=False,
        chart_id=chart_id,
        y_gridline_caps_bottom=_y_gridline_caps_bottom(
            y.style, ticks, zero_anchor, endpoint_rail_may_discard_domain
        ),
        formats=chart_style_context.formats,
    )
    ay = build_resolved_axis(
        y.style,
        band_position=y.band_position,
        edge=_edge_or_none(y.style.position),
        tick_values=ticks.ticks,
        format=y.format,
        is_quantitative=ay_is_quantitative,
        quantitative_for_alignment=ay_quantitative_for_alignment,
        zero_anchored=zero_anchor,
        chart_id=chart_id,
        column_forming=column_forming,
        domain_max=ticks.domain_max if ticks.domain_max is not None else ...,
        domain_min=ticks.domain_min if ticks.domain_min is not None else ...,
        # The tick-stub geometry rule resolves only on the x-axis (see the
        # `ax` build above) -- axis_y's own `ticks.visible` is never "auto".
        y_gridline_caps_bottom=None,
        formats=chart_style_context.formats,
        floor_tick_step=ay_floors_tick_step,
        measure_values=[v for v in measure_values if v is not None],
    )
    tail = _cartesian_style_tail(chart_style_context, ax, ay, measure_values)
    final_tooltip_format = measure_tooltip_format or tail["tooltip_format"]
    style_tail: _StyleTail = {
        "tooltip_format": final_tooltip_format,
        "axis_x": tail["axis_x"],
        "axis_y": tail["axis_y"],
    }
    return ay, style_tail
