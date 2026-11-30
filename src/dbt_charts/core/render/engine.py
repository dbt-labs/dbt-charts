"""Seam to the in-process Rust render engine (`dbt_charts._engine`).

`build_chart_payload` is the one definition of the engine's chart payload.
`render_native` renders one chart with it and translates the engine's
`{code, params}` diagnostics into what the rest of the pipeline already
consumes: a raised `ChartDataError` for an error, and records in the same
warning sinks the Python renderers write for a warning. An engine refusal
(`ERR-ENGINE-REFUSED`) is an engine gap and raises like any other error.
"""

from __future__ import annotations

import json
from collections.abc import (
    Callable,
    Collection,
    Generator,
    Iterable,
    Mapping,
    Sequence,
)
from contextlib import contextmanager
from contextvars import ContextVar
from dataclasses import asdict
from types import MappingProxyType
from typing import Literal, NamedTuple

from pydantic import JsonValue

from dbt_charts import _engine
from dbt_charts.core.compile.format import (
    format_fields,
    sub_unit_spec,
)
from dbt_charts.core.compile.image_assets import rewrite_markdown_text_images
from dbt_charts.core.compile.models.board.normalized import (
    NO_TITLE_SHIFT,
    TitleShift,
    VariableValues,
)
from dbt_charts.core.compile.models.chart.resolved import (
    ResolvedCalloutChart,
    ResolvedChart,
    ResolvedCustomChart,
    ResolvedGeoshapeChart,
    ResolvedKpiChart,
    ResolvedPieChart,
    ResolvedPointMapChart,
    ResolvedSparkBarChart,
    ResolvedTableChart,
)
from dbt_charts.core.compile.models.primitives import (
    FormatConfig,
    PieMode,
    ResolvedFontStyle,
)
from dbt_charts.core.compile.models.style.resolved import ResolvedStyle
from dbt_charts.core.compile.models.style.resolved.callout import (
    ResolvedCalloutStyle,
    ResolvedErrorTileStyle,
)
from dbt_charts.core.compile.resolve.style.markdown_style import build_mdsvg_style
from dbt_charts.core.compile.template.output_budget import (
    TemplateOutputBudgetExceeded,
    draw_down_template_output,
    remaining_template_output_bytes,
)
from dbt_charts.core.constants.estimates import (
    SPARK_BAR_TITLE_BASELINE_Y_PX,
    SPARK_BAR_TITLE_HEIGHT_PX,
)
from dbt_charts.core.constants.layout import SUPPORT_TABLE_COLUMN_BLOCK_SHARE_WARN_RATIO
from dbt_charts.core.diagnostics import REGISTRY, Diagnostic, display_message
from dbt_charts.core.diagnostics.chart_data import ChartDataError
from dbt_charts.core.diagnostics.codes_render import ERR_CUSTOM_RENDER
from dbt_charts.core.diagnostics.registry import ErrorCode, build_doc_url
from dbt_charts.core.execute.cache_backend import ResultRows, TruncationInfo
from dbt_charts.core.execute.rows_wire import (
    JsonDict,
    encode_cells,
    json_default,
    schema_wire,
)
from dbt_charts.core.fonts import get_fonts_dir
from dbt_charts.core.render.board_links import get_link_context, resolve_href
from dbt_charts.core.render.board_variables import (
    current_board_variables,
    current_variable_defs,
    current_variable_options,
)
from dbt_charts.core.render.chart.annotation_nothing_drawn import (
    record_annotation_nothing_drawn,
)
from dbt_charts.core.render.chart.automatic_link import get_filter_variables_context
from dbt_charts.core.render.chart.axis_label_collision import (
    AxisLabelCollision,
    record_axis_label_collision,
    reset_axis_label_collision,
)
from dbt_charts.core.render.chart.endpoint_label_overflow import (
    EndpointLabelGapOverflow,
    record_endpoint_label_gap_overflow,
)
from dbt_charts.core.render.chart.geometry_warnings import (
    claim_placement,
    record_geometry_warning,
    reset_geometry_warnings,
)
from dbt_charts.core.render.chart.pie_total_overflow import (
    PieTotalOverflow,
    record_pie_total_overflow,
)
from dbt_charts.core.render.chart.plot_width_floor_record import (
    record_plot_width_share_warning,
)
from dbt_charts.core.render.chart.series_label_truncation import (
    record_series_label_truncations,
    reset_series_label_truncations,
)
from dbt_charts.core.render.chart.table_align import (
    record_table_align_no_visible_effect,
    record_table_numeric_align_left,
    reset_table_align,
)
from dbt_charts.core.render.chart.table_overflow import (
    TableOverflow,
    TableOverflowCause,
    record_table_overflow,
)
from dbt_charts.core.render.chart.table_page_squeeze import (
    TablePageSqueeze,
    record_table_page_squeeze,
)
from dbt_charts.core.render.chart.table_static_pagination import (
    StaticPagination,
    record_static_pagination,
)
from dbt_charts.core.render.chart.text_truncation import (
    TruncationSurface,
    record_text_truncation,
    reset_text_truncations,
)
from dbt_charts.core.render.chart.x_domain_paint_order import (
    XDomainPaintOrder,
    record_x_domain_paint_order,
)
from dbt_charts.core.render.contrast_warning import record_engine_contrast
from dbt_charts.core.render.controls import is_flat_export, ships_page_runtime
from dbt_charts.core.render.geo.loader import load_geometry_text
from dbt_charts.core.render.sizing import TABLE_PAGINATION_CONTROL_HEIGHT
from dbt_charts.core.render.svg_utils import css_color
from dbt_charts.core.render.variables_buttons_overflow import (
    record_engine_buttons_overflow,
)
from dbt_charts.core.render.variables_resolve import empty_filters
from dbt_charts.core.text.format_d3 import (
    HouseLocale,
    TimeLocaleDefinition,
    active_format_locale,
    active_language,
    active_stated_week_start,
    active_time_locale,
    active_time_zone,
    active_week_start,
    locale_definition,
)
from dbt_charts.core.text.predefined_formats import (
    PREDEFINED_SPECS,
    PREDEFINED_SUB_UNIT_FALLBACK,
)


def dumps_layout(layout: JsonDict) -> str:
    """The layout as JSON text; it holds no query cells."""
    return json.dumps(layout, default=json_default, allow_nan=False)


def dumps_payload(payload: JsonDict) -> str:
    """The payload with its rows inline, as the `chart-renderer payload.json`
    CLI reads it."""
    cells = {k: encode_cells(payload[k]) for k in ("rows", "datasets") if k in payload}
    return dumps_layout({**payload, **cells})


def inline_payload(
    layout: JsonDict, result: ResultRows, datasets: dict[str | None, ResultRows]
) -> JsonDict:
    """`layout` with its rows inline: the payload the CLI reads."""
    return {
        **layout,
        "rows": result.rows,
        "datasets": {name: sent.rows for name, sent in datasets.items()},
        "schema": {
            "rows": schema_wire(result.schema),
            "datasets": {
                name: schema_wire(sent.schema) for name, sent in datasets.items()
            },
        },
    }


def board_formats(board_style: ResolvedStyle) -> JsonDict | None:
    """The board's `style.formats` aliases, for the engine to resolve a
    redefined format name (`date_short`, `number`, `currency`). An alias to a
    spec-kind name (`id`, `latitude`) or to another of the board's names
    (`number: currency` beside `currency: latitude`) ships as compile's own
    resolution of it: the engine knows no spec-kind name and follows one hop.
    `raw` ships only when it names a format the engine has its own rules for."""
    formats = board_style.chart_defaults.formats
    if formats is None:
        return None
    wire: JsonDict = {}
    for name, fmt in formats.aliases.items():
        spec = fmt.spec if isinstance(fmt, FormatConfig) else fmt
        chained = spec != name and spec in formats
        if chained or (spec in PREDEFINED_SPECS and PREDEFINED_SPECS[spec].kind):
            fields = format_fields(fmt, formats)
            raw = fields["raw"]
            if raw in PREDEFINED_SPECS and PREDEFINED_SPECS[raw].kind:
                del fields["raw"]
            wire[name] = {k: v for k, v in fields.items() if v is not None}
        else:
            wire[name] = (
                fmt
                if isinstance(fmt, str)
                else fmt.model_dump(mode="json", exclude_none=True)
            )
    return wire


def board_sub_unit_specs(board_style: ResolvedStyle) -> dict[str, str]:
    """Each adaptive format's plain-digit sibling, resolved against the
    board's formats (`sub_unit_spec`)."""
    return {
        raw: sub_unit_spec(raw, board_style.chart_defaults.formats)
        for raw in PREDEFINED_SUB_UNIT_FALLBACK
    }


def format_locale_wire(locale: HouseLocale) -> JsonDict:
    """A `regional.format_locale` as the engine's `NumberLocale` reads it: d3's
    locale definition plus the words its magnitudes print in each register."""
    return {
        **locale_definition(locale),
        "analytic": list(locale.analytic),
        "narrative": list(locale.narrative),
    }


def board_style_envelope(
    board_style: ResolvedStyle,
    format_locale: HouseLocale,
    time_locale: TimeLocaleDefinition,
    time_zone: str,
    week_start: int,
    language: str = "en",
    week_start_stated: int | None = None,
) -> JsonDict:
    """The board-level style tokens every chart payload carries beyond its own
    style slice (KPI support-row tones, the pie attached-table view height, the
    placeholder overlay's board font)."""
    rule = board_style.vega_config.get("rule")
    category_range = board_style.vega_config.get("range")
    palette = (
        list(category_range["category"])
        if category_range is not None and "category" in category_range
        else []
    )
    hover_emphasis = board_style.chart_defaults.hover_emphasis
    return {
        "hover_emphasis": {
            "visible": hover_emphasis.visible,
            "recede_contrast": hover_emphasis.recede_contrast,
        },
        "secondary_color": board_style.secondary_color,
        "canvas_tone": board_style.canvas_tone,
        "numeral_family": board_style.numeral_family,
        "tones": board_style.tones.model_dump(mode="json"),
        "title_case": board_style.title.font.case,
        "continuous_height": board_style.chart_defaults.view.continuous_height,
        "continuous_width": board_style.chart_defaults.view.continuous_width,
        "discrete_width": board_style.chart_defaults.view.discrete_width,
        "palette": palette,
        "rule_stroke_width": None if rule is None else rule.get("strokeWidth"),
        "font": board_style.vega_config.get("font"),
        "font_color": board_style.font.color,
        "ink": board_style.ink,
        "text_mark_font": {
            "family": board_style.chart_defaults.marks.text.font.family,
            "size": board_style.chart_defaults.marks.text.font.size,
        },
        "dark_companion_palette": list(
            board_style.chart_defaults.dark_companion_palette
        ),
        "pagination_control_height": TABLE_PAGINATION_CONTROL_HEIGHT,
        "column_block_share_warn_ratio": SUPPORT_TABLE_COLUMN_BLOCK_SHARE_WARN_RATIO,
        "spark_bar_title": {
            "height": SPARK_BAR_TITLE_HEIGHT_PX,
            "baseline_y": SPARK_BAR_TITLE_BASELINE_Y_PX,
        },
        "placeholder": {
            "opacity": board_style.placeholder.opacity,
            "overlay": {
                "text": board_style.placeholder.overlay.text,
                "background": board_style.placeholder.overlay.background,
                "font": {
                    "family": board_style.font.family,
                    "size": board_style.placeholder.overlay.font.size,
                    "weight": board_style.placeholder.overlay.font.weight,
                    "color": board_style.placeholder.overlay.font.color,
                },
            },
        },
        "sub_unit_specs": board_sub_unit_specs(board_style),
        "formats": board_formats(board_style),
        "format_locale": format_locale_wire(format_locale),
        "time_locale": time_locale,
        "time_zone": time_zone,
        "week_start": week_start,
        "week_start_stated": week_start_stated,
        "language": language,
    }


def check_callout_css(style: ResolvedCalloutStyle) -> None:
    """Reject a CSS-breaking style value the engine would write into its CSS.

    The engine builds one mdsvg `Style` per callout block from these values;
    `build_mdsvg_style` is the guard that raises `ERR-STYLE-CSS-VALUE-INVALID`
    for them, so it runs on the same inputs here.
    """
    for font in (style.title.font, style.message.font):
        weight = int(font.weight) if isinstance(font.weight, float) else font.weight
        build_mdsvg_style(
            font_family=font.family,
            base_font_size=font.size,
            font_weight=None if str(weight).lower() in {"400", "normal"} else weight,
            bold_font_weight=style.bold_font_weight,
            text_color=font.color,
            heading_color=font.color,
            link_color=style.title.font.color,
            code_color=font.color,
        )


def check_table_link_colors(chart: ResolvedTableChart) -> None:
    """Reject a linked column's `font.color` that is not exactly one CSS color.

    It becomes a live `style="color: ..."` declaration on the cell's anchor;
    `css_color` is the one validation law (`ERR-CSS-COLOR-INVALID-AT-RENDER`).
    """
    if chart.columns is None:
        return
    for column in chart.columns.values():
        if column.link and column.font and column.font.color:
            css_color(column.font.color)


def chart_geometries(chart: ResolvedChart) -> dict[str, str] | None:
    """The geo documents' JSON text a chart draws from, keyed by the source URL
    the engine looks them up by; `None` for a chart that draws no map.

    Raises:
        ChartDataError: ERR-GEO-SOURCE-UNAVAILABLE when a source cannot be loaded.
    """
    if isinstance(chart, ResolvedGeoshapeChart):
        url = chart.geo_url
    elif isinstance(chart, ResolvedPointMapChart) and chart.basemap_geo_url:
        url = chart.basemap_geo_url
    else:
        return None
    return {url: load_geometry_text(url)}


def geo_wire(
    charts: Mapping[str, ResolvedChart], failed: Collection[str]
) -> tuple[str, dict[str, ChartDataError]]:
    """The geo sources `charts` (by id) draw, as `_engine.RunFacts`' `geo` text: each
    source's baked descriptor and its document, under the name a chart authors for it
    (its registry key, else its URL). A chart in `failed` already has its error and
    loads nothing. A source that cannot be loaded is left out and fails each chart
    that names it with ERR-GEO-SOURCE-UNAVAILABLE."""
    sources: dict[str, JsonValue] = {}
    unavailable: dict[str, ChartDataError] = {}
    failures: dict[str, ChartDataError] = {}
    for chart_id, chart in charts.items():
        if chart_id in failed:
            continue
        if isinstance(chart, ResolvedGeoshapeChart):
            name = chart.geo_source_name or chart.geo_url
            descriptor = chart.engine_geo_source
        elif (
            isinstance(chart, ResolvedPointMapChart)
            and chart.basemap_engine_source is not None
        ):
            descriptor = chart.basemap_engine_source
            name = chart.basemap_source_name or str(descriptor["url"])
        else:
            continue
        if name not in sources and name not in unavailable:
            try:
                document = load_geometry_text(str(descriptor["url"]))
            except ChartDataError as error:
                unavailable[name] = error
            else:
                sources[name] = {**descriptor, "document": document}
        if name in unavailable:
            failures[chart_id] = unavailable[name]
    return json.dumps(sources), failures


def engine_datasets(
    chart: ResolvedChart, datasets: dict[str | None, ResultRows]
) -> dict[str | None, ResultRows]:
    """`datasets` as the engine draws from them. A spark_bar's label prints
    `str(cell)`, and a datetime's differs from the ISO form every other cell
    travels in, so its datetimes are text."""
    if not isinstance(chart, ResolvedSparkBarChart):
        return datasets
    return {name: result.datetimes_as_text for name, result in datasets.items()}


_QUERY_TRUNCATIONS: ContextVar[Mapping[str, TruncationInfo]] = ContextVar(
    "dct_query_truncations", default=MappingProxyType({})
)


@contextmanager
def query_truncations(truncations: Mapping[str, TruncationInfo]) -> Generator[None]:
    """Scope the queries the row or byte limit cut, for one render: a chart drawn
    from one says so on the page. Outside a render nothing is cut."""
    token = _QUERY_TRUNCATIONS.set(MappingProxyType(dict(truncations)))
    try:
        yield
    finally:
        _QUERY_TRUNCATIONS.reset(token)


def chart_truncation(chart: ResolvedChart) -> JsonDict | None:
    """The cut of the chart's own query, as the engine payload carries it."""
    cut = _QUERY_TRUNCATIONS.get().get(chart.query_name) if chart.query_name else None
    if cut is None:
        return None
    return {"reason": cut.reason}


def query_cuts(plan_keys: Iterable[str]) -> dict[str, _engine.QueryCut]:
    """Each query of the plan a limit cut, by plan key, as the engine takes it: it warns for
    the chart that reads one, and for one no chart reads."""
    cuts = _QUERY_TRUNCATIONS.get()
    return {
        key: _engine.QueryCut(
            query_name=cut.query_name,
            reason=cut.reason,
            kept_row_count=cut.kept_row_count,
            upstreams=list(cut.upstreams),
        )
        for key in plan_keys
        if (cut := cuts.get(key)) is not None
    }


def build_chart_layout(
    chart: ResolvedChart,
    *,
    width: float,
    height: float,
    padding: dict[str, float] | None,
    board_style: ResolvedStyle,
    variables: VariableValues,
    title_shift: TitleShift,
    is_placeholder: bool,
    measuring: bool = False,
    authored_height: float | None = None,
    pie_mode: PieMode | None = None,
    placement: int = 0,
) -> JsonDict:
    """The engine payload for one chart, without its rows: `resolved`, the box
    and the board's envelope. The rows go beside it as `ResultRows.engine_rows`.

    `placement` numbers this draw among the chart's placements on the board (0 for
    the first, and for a chart drawn alone), so a later placement mints ids of its own.

    `pie_mode` is a pie's sized mode; absent, the engine decides from the box
    the payload carries. `variables` are the board's variable values (a table
    reads `{chart_id}_page`). `measuring` marks a sizing probe;
    `authored_height` is the literal slot height an ancestor authored.
    """
    link_context = get_link_context()
    resolved = chart.model_dump(mode="json")
    if isinstance(chart, ResolvedKpiChart) and chart.link:
        context = get_link_context()
        resolved["link"] = resolve_href(chart.link, context) if context else chart.link
    elif isinstance(chart, ResolvedSparkBarChart):
        # A spark_bar has never drawn a link, authored or auto-linked, so the
        # engine never receives one.
        resolved["link"] = None
    if isinstance(chart, ResolvedTableChart):
        check_table_link_colors(chart)
        if is_flat_export():
            column_layout = resolved["style"]["table"]["column_layout"]
            column_layout["overflow"] = "fit"
            column_layout["freeze"] = 0
    if isinstance(chart, ResolvedCalloutChart):
        check_callout_css(chart.style)
        # The engine reads no project files: it gets every image already resolved.
        resolved["message"] = rewrite_markdown_text_images(
            chart.message, chart.base_dir
        )
        if chart.title:
            resolved["title"] = rewrite_markdown_text_images(
                chart.title, chart.base_dir
            )
    return {
        "resolved": resolved,
        "geometries": chart_geometries(chart),
        "variables": variables,
        "variable_options": dict(current_variable_options()),
        "title_shift": title_shift.model_dump(mode="json"),
        "filter_variables": sorted(get_filter_variables_context()),
        "empty_filters": empty_filters(
            chart, current_variable_defs(), variables, board_style.variables
        ),
        "interactive_controls": ships_page_runtime(),
        "link_context": None if link_context is None else asdict(link_context),
        "width": width,
        "height": height,
        "background": board_style.background,
        "fonts_dir": str(get_fonts_dir()),
        "padding": padding,
        "board_style": board_style_envelope(
            board_style,
            active_format_locale(),
            active_time_locale(),
            active_time_zone().key,
            active_week_start(),
            active_language(),
            active_stated_week_start(),
        ),
        "is_placeholder": is_placeholder,
        "pie_mode": pie_mode,
        "measuring": measuring,
        "authored_height": authored_height,
        "placement": placement,
        "truncation": chart_truncation(chart),
        # A custom chart's template draws on the board's one output budget:
        # the engine gets what is left, and the render charges what it emits.
        "max_template_output_bytes": (
            remaining_template_output_bytes()
            if isinstance(chart, ResolvedCustomChart)
            else None
        ),
    }


def engine_inputs(
    chart: ResolvedChart,
    datasets: dict[str | None, ResultRows],
    *,
    width: float,
    height: float,
    padding: dict[str, float] | None,
    board_style: ResolvedStyle,
    variables: VariableValues,
    title_shift: TitleShift,
    is_placeholder: bool,
    measuring: bool = False,
    authored_height: float | None = None,
    pie_mode: PieMode | None = None,
    placement: int = 0,
) -> tuple[JsonDict, dict[str | None, ResultRows]]:
    """The layout and the results the engine draws `chart` from. `datasets` is
    `layout_sizing.build_chart_datasets`'s full result: `rows` is
    `datasets[chart.query_name]` and a layer with its own `query_name` reads its
    rows from the map."""
    layout = build_chart_layout(
        chart,
        width=width,
        height=height,
        padding=padding,
        board_style=board_style,
        variables=variables,
        title_shift=title_shift,
        is_placeholder=is_placeholder,
        measuring=measuring,
        authored_height=authored_height,
        pie_mode=pie_mode,
        placement=placement,
    )
    return layout, engine_datasets(chart, datasets)


def build_chart_payload(
    chart: ResolvedChart,
    datasets: dict[str | None, ResultRows],
    *,
    width: float,
    height: float,
    padding: dict[str, float] | None,
    board_style: ResolvedStyle,
    variables: VariableValues,
    title_shift: TitleShift,
    is_placeholder: bool,
    measuring: bool = False,
    authored_height: float | None = None,
    pie_mode: PieMode | None = None,
) -> JsonDict:
    """The chart's layout with its rows inline: the payload the
    `chart-renderer payload.json` CLI reads."""
    layout, sent = engine_inputs(
        chart,
        datasets,
        width=width,
        height=height,
        padding=padding,
        board_style=board_style,
        variables=variables,
        title_shift=title_shift,
        is_placeholder=is_placeholder,
        measuring=measuring,
        authored_height=authored_height,
        pie_mode=pie_mode,
    )
    return inline_payload(layout, sent[chart.query_name], sent)


def _dataset_handles(
    datasets: dict[str | None, ResultRows],
) -> dict[str, _engine.Rows]:
    """The engine's handle for each named result; a chart with no query has an
    unnamed placeholder entry no layer can read."""
    return {
        name: result.engine_rows
        for name, result in datasets.items()
        if name is not None
    }


def chart_data_error(exc: _engine.RenderDiagnosticError) -> ChartDataError:
    registered = REGISTRY.get(exc.code)
    if not isinstance(registered, ErrorCode):
        raise TypeError(
            f"engine raised {exc.code}, which is not an error code"
        ) from exc
    if exc.cause_params is None:
        return ChartDataError.from_code(registered, **exc.params)
    # A re-keyed error (a pie's attached table) reads as its cause does, on the chart that holds it.
    error = ChartDataError.from_code(registered, **exc.cause_params)
    error.fields["chart_id"] = exc.params["chart_id"]
    return error


def measure_table_natural_width(
    chart: ResolvedChart, result: ResultRows, board_style: ResolvedStyle
) -> float | None:
    """The width a table needs to show every column (columns and outer
    padding), or `None` with nothing to hug. Raises `ChartDataError` for a
    table the engine cannot measure."""
    layout = {
        "resolved": chart.model_dump(mode="json"),
        "fonts_dir": str(get_fonts_dir()),
        "numeral_family": board_style.numeral_family,
        "format_locale": format_locale_wire(active_format_locale()),
        "time_locale": active_time_locale(),
        "time_zone": active_time_zone().key,
        "language": active_language(),
        "sub_unit_specs": board_sub_unit_specs(board_style),
        "formats": board_formats(board_style),
    }
    try:
        return _engine.measure_table_natural_width(
            result.engine_rows, dumps_layout(layout)
        )
    except _engine.RenderDiagnosticError as exc:
        raise chart_data_error(exc) from exc


def table_title_geometry(
    chart: ResolvedChart, slot_width: float
) -> tuple[float, float]:
    """A table's title band as the engine lays it out: the first baseline's
    distance below the card's inset top, and the height from that baseline down
    to the header. Raises `ChartDataError` for a table the engine cannot lay
    out."""
    layout = {
        "resolved": chart.model_dump(mode="json"),
        "width": slot_width,
        "fonts_dir": str(get_fonts_dir()),
        "language": active_language(),
    }
    try:
        return _engine.table_title_geometry(dumps_layout(layout))
    except _engine.RenderDiagnosticError as exc:
        raise chart_data_error(exc) from exc


def _truncations(
    surface: TruncationSurface, field: str, count: int, chart_id: str
) -> None:
    # The truncation detectors count records and read the field; the cut text
    # is not in the engine's params.
    for _ in range(count):
        record_text_truncation(chart_id, surface, "", field)


def _endpoint_rail_degraded(
    p: JsonDict,
    cause: Literal["gap_did_not_fit", "no_slope", "rail_overflow"],
    dropped_series: tuple[str, ...] = (),
) -> None:
    record_endpoint_label_gap_overflow(
        p["chart_id"],
        EndpointLabelGapOverflow(
            series_count=p["series_count"],
            gap_px=p["gap_px"],
            cause=cause,
            dropped_series=dropped_series,
        ),
    )


_RAIL_WARNINGS = frozenset(
    {
        "WARN-ENDPOINT-LABEL-GAP-OVERFLOW",
        "WARN-ENDPOINT-LABEL-RAIL-OVERFLOW",
        "WARN-ENDPOINT-LABEL-RAIL-TIED",
    }
)

_GEOMETRY_WARNINGS = (
    "WARN-ANNOTATION-NOTE-MOVED",
    "WARN-ANNOTATION-RULE-LABELS-NUMBERED",
    "WARN-TITLE-UNIT-MISMATCH",
    "WARN-BAR-BAND-WIDTH-TOO-NARROW",
    "WARN-BAR-GROUPED-SERIES-COINCIDE",
    "WARN-CHART-HEIGHT-BELOW-CATEGORY-FLOOR",
    "WARN-DIRECT-OVERLAY-COLLIDES",
    "WARN-FACET-PANEL-WIDTH-BELOW-MINIMUM",
    "WARN-LAYOUT-MIN-EXCEEDS-HEIGHT",
    "WARN-LAYER-DATA-OUTSIDE-DOMAIN",
    "WARN-LAYERED-CHART-SHARED-Y-AXIS-SCALE-MISMATCH",
    "WARN-LEGEND-OVERLAY-COVERS-MARKS",
    "WARN-OUTLIERS-TORN-UNSUPPORTED",
    "WARN-PATTERN-FALLBACK-FLAT",
    "WARN-POINT-MAP-NEGATIVE-SIZE-VALUES",
    "WARN-POINT-MAP-OUT-OF-PROJECTION",
    "WARN-TABLE-CONTENT-TALLER-THAN-WIDE",
    "WARN-TABLE-HEADER-EXTRA-WRAP",
    "WARN-TABLE-SCROLL-ROWS-CAPPED",
    "WARN-VALUE-LABELS-CROWD-WIDTH",
    "WARN-VALUE-LABELS-NO-MARKERS",
    "WARN-VALUE-LABELS-THINNED",
)

# Cuts that every painted placement records anew, so only the claiming render's
# stand; a sizing probe is never shown, and what it cuts is not the author's to fix.
_TRUNCATION_WARNINGS = (
    "WARN-AXIS-TITLE-TRUNCATED",
    "WARN-CHART-TITLE-TRUNCATED",
    "WARN-CALLOUT-TEXT-TRUNCATED",
    "WARN-SUPPORT-TABLE-CELL-OVERFLOW",
    "WARN-KPI-ALIGN-OVERFLOW",
    "WARN-KPI-INLINE-VARIANT-FALLBACK-TO-STACKED",
    "WARN-KPI-LABEL-TRUNCATED",
    "WARN-KPI-SUPPORT-TRUNCATED",
    "WARN-SPARK-LABEL-TRUNCATED",
    "WARN-TABLE-TEXT-TRUNCATED",
)

_PLACEMENT_WARNINGS = frozenset(
    {
        *_GEOMETRY_WARNINGS,
        *_TRUNCATION_WARNINGS,
        "WARN-AXIS-LABEL-COLLISION",
        "WARN-SERIES-LABEL-TRUNCATED",
        "WARN-RAIL-VALUE-DROPPED",
    }
)

_WARNING_SINKS: dict[str, Callable[[JsonDict], None]] = {
    "WARN-LOW-TEXT-CONTRAST": record_engine_contrast,
    "WARN-VARIABLE-BUTTONS-OVERFLOW": record_engine_buttons_overflow,
    "WARN-ANNOTATION-NOTHING-DRAWN": lambda p: record_annotation_nothing_drawn(
        p["chart_id"], p["index"], p["reason"]
    ),
    **{
        code: lambda p, code=code: record_geometry_warning(code, p)
        for code in _GEOMETRY_WARNINGS
    },
    "WARN-AXIS-LABEL-COLLISION": lambda p: record_axis_label_collision(
        p["chart_id"],
        AxisLabelCollision(field=p["field"], label_count=p["label_count"]),
    ),
    "WARN-ENDPOINT-LABEL-GAP-OVERFLOW": lambda p: _endpoint_rail_degraded(
        p, "gap_did_not_fit"
    ),
    "WARN-ENDPOINT-LABEL-RAIL-OVERFLOW": lambda p: _endpoint_rail_degraded(
        p, "rail_overflow", tuple(p["dropped_series"])
    ),
    "WARN-ENDPOINT-LABEL-RAIL-TIED": lambda p: _endpoint_rail_degraded(p, "no_slope"),
    "WARN-AXIS-TITLE-TRUNCATED": lambda p: record_text_truncation(
        p["chart_id"], "axis_title", p["authored_text"], p["authored_field"]
    ),
    "WARN-CHART-TITLE-TRUNCATED": lambda p: record_text_truncation(
        p["chart_id"], "chart_title", p["authored_text"], p["authored_field"]
    ),
    "WARN-CALLOUT-TEXT-TRUNCATED": lambda p: record_text_truncation(
        p["chart_id"], "callout_text", p["authored_text"], p["authored_field"]
    ),
    "WARN-LAYER-X-DOMAIN-PAINT-ORDER": lambda p: record_x_domain_paint_order(
        p["chart_id"],
        XDomainPaintOrder(x_field=p["x_field"], layer_only=tuple(p["layer_only"])),
    ),
    "WARN-SUPPORT-TABLE-CELL-OVERFLOW": lambda p: record_text_truncation(
        p["chart_id"], "support_table_cell_overflow", p["detail"], "support_table"
    ),
    "WARN-PLOT-WIDTH-BELOW-MINIMUM": lambda p: record_plot_width_share_warning(
        p["chart_id"],
        column_block_width_px=p["block_width"],
        plot_width_px=p["plot_width"],
        card_width_px=p["card_width"],
    ),
    "WARN-SERIES-LABEL-TRUNCATED": lambda p: record_series_label_truncations(
        p["chart_id"], p["authored_field"], p["series_names"], "truncated"
    ),
    "WARN-RAIL-VALUE-DROPPED": lambda p: record_series_label_truncations(
        p["chart_id"], p["authored_field"], p["series_names"], "value_dropped"
    ),
    "WARN-PIE-SIZED-MODE-MISSES-GUARD": lambda p: record_text_truncation(
        p["chart_id"],
        "pie_wheel_starved",
        f"{p['mode']}|{p['ratio']}|{p['floor']}",
        "style.slice_mark.labels",
    ),
    "WARN-KPI-ALIGN-OVERFLOW": lambda p: record_text_truncation(
        p["chart_id"], "kpi_align_overflow", "", "style.align"
    ),
    "WARN-KPI-INLINE-VARIANT-FALLBACK-TO-STACKED": lambda p: record_text_truncation(
        p["chart_id"], "kpi_inline_fallback", p["authored_text"], "style.variant"
    ),
    "WARN-KPI-LABEL-TRUNCATED": lambda p: record_text_truncation(
        p["chart_id"], "kpi_label", p["authored_text"], "label"
    ),
    "WARN-KPI-SUPPORT-TRUNCATED": lambda p: record_text_truncation(
        p["chart_id"], "kpi_support", p["authored_text"], "support.label"
    ),
    "WARN-SPARK-LABEL-TRUNCATED": lambda p: _truncations(
        "spark_label", "y", p["truncation_count"], p["chart_id"]
    ),
    "WARN-TABLE-TEXT-TRUNCATED": lambda p: _truncations(
        "table_cell", p["authored_field"], p["truncation_count"], p["chart_id"]
    ),
    # Reported for every static multi-page table; only a dropped cap note is a
    # user warning (see the detector), the rest feed the text format's counts.
    "WARN-STATIC-PAGINATION-CAPPED": lambda p: record_static_pagination(
        p["chart_id"],
        StaticPagination(
            page_rows=p["page_rows"],
            total_rows=p["total_rows"],
            rendered_pages=p["rendered_pages"],
            total_pages=p["total_pages"],
            cap_note_dropped=p["cap_note_dropped"],
        ),
    ),
    "WARN-PIE-TOTAL-EXCEEDS-INNER-RADIUS": lambda p: record_pie_total_overflow(
        p["chart_id"],
        PieTotalOverflow(
            formatted_value=p["formatted_value"],
            text_width=p["text_width"],
            hole_diameter=p["hole_diameter"],
            slot_width=p["slot_width"],
            slot_height=p["slot_height"],
        ),
    ),
    "WARN-TABLE-COLUMNS-OVERFLOW": lambda p: record_table_overflow(
        p["chart_id"],
        TableOverflow(
            required_width=p["needed_width"],
            available_width=p["available_width"],
            cause=None if p["cause"] is None else TableOverflowCause(**p["cause"]),
        ),
    ),
    "WARN-TABLE-PAGE-SQUEEZED": lambda p: record_table_page_squeeze(
        p["chart_id"],
        TablePageSqueeze(
            drawn_rows=p["drawn_rows"],
            page_rows=p["page_rows"],
            total_rows=p["total_rows"],
        ),
    ),
    "WARN-TABLE-NUMERIC-ALIGN-LEFT": lambda p: record_table_numeric_align_left(
        p["chart_id"], p["column"]
    ),
    "WARN-TABLE-ALIGN-NO-VISIBLE-EFFECT": lambda p: (
        record_table_align_no_visible_effect(p["chart_id"], p["column"])
    ),
}


def render_native(
    chart: ResolvedChart,
    data: ResultRows,
    *,
    width: float,
    height: float,
    padding: dict[str, float] | None,
    board_style: ResolvedStyle,
    variables: VariableValues | None = None,
    title_shift: TitleShift = NO_TITLE_SHIFT,
    is_placeholder: bool = False,
    record_warnings: bool = True,
    datasets: dict[str | None, ResultRows] | None = None,
    measuring: bool = False,
    authored_height: float | None = None,
    pie_mode: PieMode | None = None,
    placement: int = 0,
) -> tuple[str, float | None]:
    """Render one chart in the engine; return `(svg, natural_height)`.

    `datasets` carries a layered chart's per-layer queries (default: `data`
    alone). `placement` numbers the draw among the chart's placements on the
    board. A `measuring` render is a sizing probe: its `natural_height` is the
    box the layout sizes the slot from.

    `variables` defaults to the board's current values
    (`board_variables`); outside a board scope there are none. Warnings are
    recorded into the open sinks. Placement warnings (geometry, axis collision,
    series labels, text truncations) come only from painted renders, never a `measuring` probe, and a
    chart placed more than once keeps the narrowest painted placement's set. A caller whose
    render is never shown (a table's height estimate) passes `record_warnings=False`.
    Raises `ChartDataError` for any engine error, including an `ERR-ENGINE-REFUSED` gap.
    """
    if variables is None:
        scoped = current_board_variables()
        variables = {} if scoped is None else scoped
    layout, sent = engine_inputs(
        chart,
        {chart.query_name: data} if datasets is None else datasets,
        width=width,
        height=height,
        padding=padding,
        board_style=board_style,
        variables=variables,
        title_shift=title_shift,
        is_placeholder=is_placeholder,
        measuring=measuring,
        authored_height=authored_height,
        pie_mode=pie_mode,
        placement=placement,
    )
    svg, natural_height = _render_payload(
        layout,
        sent[chart.query_name],
        sent,
        authored_texts(chart),
        record_warnings=record_warnings,
        measuring=measuring,
    )
    if isinstance(chart, ResolvedCustomChart):
        # The engine refused the template's own output past the budget; the
        # title, card and link framing it adds can still cross it here.
        try:
            draw_down_template_output(len(svg.encode("utf-8")))
        except TemplateOutputBudgetExceeded as exc:
            raise ChartDataError.from_code(
                ERR_CUSTOM_RENDER, chart_id=chart.id, reason=str(exc)
            ) from exc
    return svg, natural_height


_PIE_MODES: dict[str, PieMode] = {
    "direct": "direct",
    "hybrid": "hybrid",
    "full_table": "full_table",
}


def decide_pie_mode(
    chart: ResolvedPieChart,
    data: ResultRows,
    *,
    width: float,
    height: float,
    padding: dict[str, float],
    board_style: ResolvedStyle,
) -> PieMode:
    """How much of a pie the box `(width, height)` inside `padding` lets it
    draw: `direct`, `hybrid` or `full_table`, decided by the engine's solve
    (`pie_layout`), the same one the render draws with. Raises
    `ChartDataError` for a pie the engine cannot fit even bare."""
    scoped = current_board_variables()
    layout = build_chart_layout(
        chart,
        width=width,
        height=height,
        padding=padding,
        board_style=board_style,
        variables={} if scoped is None else scoped,
        title_shift=NO_TITLE_SHIFT,
        is_placeholder=False,
    )
    try:
        mode, _radius, _free_radius, _min_radius = _engine.pie_layout(
            data.engine_rows,
            _dataset_handles({chart.query_name: data}),
            dumps_layout(layout),
        )
    except _engine.RenderDiagnosticError as exc:
        raise chart_data_error(exc) from exc
    return _PIE_MODES[mode]


def _render_payload(
    layout: JsonDict,
    result: ResultRows,
    datasets: dict[str | None, ResultRows],
    authored: dict[str, str | None] | None = None,
    *,
    record_warnings: bool = True,
    measuring: bool = False,
) -> tuple[str, float | None]:
    """Render `layout` over `result` and `datasets`; `authored` maps a callout
    field to its text as written, which a truncation warning reports in place of
    the resolved image URLs."""
    drawn = _drawn(layout, result, datasets, measuring=measuring)
    record_engine_warnings(
        layout["resolved"]["id"],
        layout["width"],
        drawn.warnings,
        authored,
        record_warnings=record_warnings,
        measuring=measuring,
    )
    return drawn.svg, drawn.natural_height


class _Drawn(NamedTuple):
    svg: str
    warnings: list[_engine.RenderDiagnostic]
    natural_height: float | None
    # Held so no `id()` in the memo's keys is reused while the memo lives.
    inputs: tuple[ResultRows, dict[str | None, ResultRows]]


_DrawKey = tuple[str, int, tuple[tuple[str | None, int], ...]]
_draws: ContextVar[dict[_DrawKey, _Drawn] | None] = ContextVar("_draws", default=None)


@contextmanager
def engine_draws() -> Generator[None]:
    """For the rest of a board render, identical engine requests draw once, and a
    table painted at the natural height its sizing probe measured is that probe."""
    token = _draws.set({})
    try:
        yield
    finally:
        _draws.reset(token)


def _draw_key(
    layout: JsonDict, result: ResultRows, datasets: dict[str | None, ResultRows]
) -> _DrawKey:
    return (
        dumps_layout(layout),
        id(result),
        tuple((name, id(rows)) for name, rows in datasets.items()),
    )


def _drawn(
    layout: JsonDict,
    result: ResultRows,
    datasets: dict[str | None, ResultRows],
    *,
    measuring: bool,
) -> _Drawn:
    draws = _draws.get()
    key = _draw_key(layout, result, datasets)
    if draws is not None:
        if key in draws:
            return draws[key]
        # A table painted at its natural height draws what its height-0 probe drew
        # (`test_table_rendered_once.py` pins it for a paged table, whose bounded
        # and unbounded layouts are separate engine paths).
        if layout["resolved"]["chart_type"] == "table" and layout["height"] > 0:
            probe = draws.get(_draw_key({**layout, "height": 0.0}, result, datasets))
            if probe is not None and probe.natural_height == layout["height"]:
                return probe
    try:
        svg, warnings, natural_height = _engine.render_chart(
            result.engine_rows, _dataset_handles(datasets), key[0]
        )
    except _engine.RenderDiagnosticError as exc:
        raise chart_data_error(exc) from exc
    drawn = _Drawn(svg, warnings, natural_height, (result, datasets))
    # A `measuring` probe never matches a paint; holding it only costs memory.
    if draws is not None and not measuring:
        draws[key] = drawn
    return drawn


def authored_texts(chart: ResolvedChart) -> dict[str, str | None] | None:
    """Each field a truncation warning of ``chart`` names, as its author wrote it: the
    engine cuts a callout's text after its images resolve, but the warning reports the
    text as written."""
    if not isinstance(chart, ResolvedCalloutChart):
        return None
    return {"title": chart.title, "message": chart.message}


# Warnings the engine also draws a chart with that Python's detectors
# (`core/render/warnings/`) report from the resolved board: the engine's copy is dropped.
REPORTED_BY_DETECTORS = frozenset(
    {
        "WARN-AREA-UNSTACKED-READS-AS-STACKED",
        "WARN-BAR-CATEGORY-TICKS",
        "WARN-BAR-CENTERED-NO-BASELINE",
        "WARN-DUAL-AXIS-COMPETING-SCALES",
        "WARN-LEGEND-VALUES-UNRESOLVED",
        "WARN-NORMALIZE-PERCENT-FORMAT-READS-RAW-VALUE",
        "WARN-PALETTE-UNSUPPORTED",
        "WARN-PIE-DOMINANT-SEGMENT",
        "WARN-QUERY-RESULT-TRUNCATED",
        "WARN-QUERY-RETURNED-ZERO-ROWS",
        "WARN-REDUNDANT-ENCODING",
        "WARN-TEMPORAL-SINGLE-POINT",
        "WARN-TOO-MANY-COLOR-CATEGORIES",
        "WARN-TOO-MANY-X-CATEGORIES",
    }
)


def is_board_warning(warning: _engine.RenderDiagnostic) -> bool:
    """A warning of the board itself, naming no chart: its ink, or a text block's heading or
    body ink, misses its canvas, or a variable's button row is wider than its slot."""
    return warning["code"] in (
        "WARN-VARIABLE-BUTTONS-OVERFLOW",
        "WARN-LOW-TEXT-CONTRAST",
    )


def record_board_warning(warning: _engine.RenderDiagnostic) -> None:
    """The engine's warning of the board itself, into the sink its code has."""
    _WARNING_SINKS[warning["code"]](warning["params"])


def has_warning_sink(code: str) -> bool:
    """Whether a warning the engine draws a chart with has a sink to be recorded in."""
    return code in _WARNING_SINKS


def record_engine_warnings(
    chart_id: str,
    width: float,
    warnings: Sequence[_engine.RenderDiagnostic],
    authored: dict[str, str | None] | None,
    *,
    record_warnings: bool,
    measuring: bool,
) -> None:
    """Record the warnings the engine drew `chart_id` with, at `width`, into the open
    sinks; `authored` maps a field to its text as written, which a truncation warning
    reports. A warning Python's detectors report from the resolved board is dropped;
    `ValueError` for any other no sink takes."""
    # Placement warnings come from painted renders only, at the chart's narrowest
    # placement; a sizing probe's geometry was never painted.
    speaks_for_placement = False
    if record_warnings:
        speaks_for_placement = not measuring and claim_placement(chart_id, width)
        if speaks_for_placement:
            reset_geometry_warnings(chart_id)
            reset_axis_label_collision(chart_id)
            reset_series_label_truncations(chart_id)
            reset_text_truncations(chart_id)
        # The sink holds the most recent render's verdict: a render that fits clears an
        # earlier cramped trial of the same chart.
        if not any(w["code"] in _RAIL_WARNINGS for w in warnings):
            record_endpoint_label_gap_overflow(chart_id, None)
        reset_table_align(chart_id)
    for warning in warnings:
        if warning["code"] in REPORTED_BY_DETECTORS:
            continue
        if warning["code"] not in _WARNING_SINKS:
            raise ValueError(f"engine emitted unmapped warning {warning['code']}")
        if not record_warnings:
            continue
        if warning["code"] in _PLACEMENT_WARNINGS and not speaks_for_placement:
            continue
        # A whole-board render names a nested chart in its params by board position
        # (`@rows[0].rows[0]`); the sinks key on the public id the warning is filed under.
        params = {**warning["params"], "chart_id": chart_id}
        if authored is not None and "authored_field" in params:
            params = {**params, "authored_text": authored[params["authored_field"]]}
        _WARNING_SINKS[warning["code"]](params)


def render_callout_card(
    *,
    chart_id: str,
    title: str | None = None,
    message: str,
    style: ResolvedCalloutStyle,
    width: float,
    height: float = 0.0,
    placard: JsonDict | None = None,
) -> str:
    """A callout card with no chart behind it: the engine draws `message` (and
    `title`) as markdown, or as plain text when `placard` marks it an error tile.
    `height` 0 draws at the card's natural height."""
    check_callout_css(style)
    svg, _ = _render_payload(
        {
            "resolved": {
                "chart_type": "callout",
                "id": chart_id,
                "title": title,
                "message": message,
                "style": style.model_dump(mode="json"),
                "placard": placard,
            },
            "width": width,
            "height": height,
            "background": None,
            "fonts_dir": str(get_fonts_dir()),
            "padding": None,
            "language": active_language(),
        },
        ResultRows([], {}),
        {},
    )
    return svg


def render_error_placard(
    diagnostic: Diagnostic,
    *,
    chart_id: str,
    chart_title: str | None,
    title_font: ResolvedFontStyle,
    title_baseline: float,
    tile_top: float,
    content_left: float,
    width: float,
    height: float,
    style: ResolvedErrorTileStyle,
) -> str:
    """The tile core paints into the slot of every chart that failed.

    The chart's own title, when it has one, stays above the tile in its title
    font; the tile's text block leads with the error code and ends on a link to
    that code's entry on the error reference page."""
    return render_callout_card(
        chart_id=chart_id,
        message=display_message(diagnostic),
        style=style,
        width=width,
        height=height,
        placard={
            "code": diagnostic.code,
            "code_url": build_doc_url(diagnostic.code),
            "hint": diagnostic.hint,
            "chart_title": chart_title,
            "chart_title_font": title_font.model_dump(mode="json"),
            "chart_title_baseline": title_baseline,
            "tile_top": tile_top,
            "content_left": content_left,
        },
    )
