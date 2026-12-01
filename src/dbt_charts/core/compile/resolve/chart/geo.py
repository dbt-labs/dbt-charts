"""Geoshape and point-map chart resolvers and geo field detection."""

from __future__ import annotations

import dataclasses
from typing import Any

from pydantic import JsonValue, TypeAdapter, ValidationError

from dbt_charts._docs_site import docs_site_url
from dbt_charts.core.compile.config import get_config
from dbt_charts.core.compile.errors import CompilationError
from dbt_charts.core.compile.format import (
    column_format,
    reject_native,
)
from dbt_charts.core.compile.models.chart.normalized import (
    GeoshapeChart,
    PointMapChart,
)
from dbt_charts.core.compile.models.chart.normalized._base import (
    _GeoChartFields,
)
from dbt_charts.core.compile.models.chart.resolved import (
    ResolvedGeoshapeChart,
    ResolvedPointMapChart,
)
from dbt_charts.core.compile.models.config import ConfigNode
from dbt_charts.core.compile.models.primitives import (
    PatternStyle,
    ResolvedPattern,
    bake_scale_target_stops,
)
from dbt_charts.core.compile.models.style.context import ChartStyleContext
from dbt_charts.core.compile.models.style.resolved import (
    ResolvedGeoshapeChartStyle,
    ResolvedGeoshapeStyle,
    ResolvedGradientColorStyle,
    ResolvedPointMapStyle,
    ResolvedRingedPointMarkStyle,
)
from dbt_charts.core.compile.models.style.theme import GeoshapeChartStyle
from dbt_charts.core.compile.models.vega_lite.contracts import (
    Projection,
    ProjectionType,
)
from dbt_charts.core.compile.resolve.chart._axes import (
    color_legend_entries,
    legend_wrap_columns,
)
from dbt_charts.core.compile.resolve.chart._channels import (
    _channels_for,
    _column_numeric_values,
)
from dbt_charts.core.compile.resolve.chart._conditional import (
    resolve_mark_conditional,
)
from dbt_charts.core.compile.resolve.chart._domain import (
    reject_non_positive_log_size,
)
from dbt_charts.core.compile.resolve.chart._kwargs import (
    AutomaticLinkCandidate,
    _base_kwargs,
    _geo_kwargs,
    board_family_style,
)
from dbt_charts.core.compile.resolve.chart._marks import (
    _resolved_point_mark,
    datum_format,
)
from dbt_charts.core.compile.resolve.chart._palette import (
    _effective_single_series_fill,
    _effective_warned_palette,
    _with_color_tokens,
)
from dbt_charts.core.compile.resolve.chart._pattern import resolve_pattern
from dbt_charts.core.compile.resolve.style.chart_context import (
    build_chart_style_context,
)
from dbt_charts.core.compile.resolve.style.inherit_resolver import merge_unset
from dbt_charts.core.compile.resolve.style.typography import resolve_title_font
from dbt_charts.core.compile.template.display_text import ChartDisplayText
from dbt_charts.core.diagnostics.codes_compile import (
    ERR_GEO_PROJECTION_REQUIRED,
    ERR_GEOSHAPE_SHADING_WITHOUT_LOOKUP,
    ERR_VALIDATION_FIELD,
)

_PROJECTION_ADAPTER: TypeAdapter[ProjectionType | Projection] = TypeAdapter(
    ProjectionType | Projection
)

__all__ = [
    "_geo_source_descriptor",
    "geo_source_entry",
    "_resolve_geo_projection",
    "_resolve_geo_source_fields",
    "_resolve_geoshape",
    "_resolve_point_map",
]


# Lat/lon field name candidates for auto-detection when chart.latitude/longitude is None.
# Baked at resolve time: emitter reads chart.latitude/longitude, never re-derives.
_LAT_CANDIDATES: tuple[str, ...] = ("latitude", "lat", "Latitude", "Lat", "y")


_LON_CANDIDATES: tuple[str, ...] = (
    "longitude",
    "lng",
    "lon",
    "Longitude",
    "Lng",
    "Lon",
    "x",
)


@dataclasses.dataclass(frozen=True)
class _GeoSourceFields:
    """Baked geo-source descriptor fields — output of _resolve_geo_source_fields."""

    geo_url: str
    geo_format_type: str
    geo_feature: str | None
    geo_property: str | None
    geo_join_key: str
    geo_key_format: str
    geo_key_examples: tuple[str, ...]
    # Registry key name (e.g. "world-countries") for user-facing error messages.
    geo_source_name: str


def _resolve_geo_format_fields(
    geo_info: ConfigNode | None,
    geo_feature_override: str | None,
) -> tuple[str, str | None, str | None]:
    """Return (geo_format_type, resolved_feature, resolved_property) from geo_info.

    When geo_info is None (raw-URL source), falls back to topojson/"features"/None
    — matching the oracle behavior for unknown sources.
    """
    if geo_info is not None:
        fmt_type: str = str(geo_info.get("format", "topojson"))
        resolved_feature: str | None = geo_feature_override or geo_info.get("feature")
        resolved_property: str | None = geo_info.get("property")
    else:
        fmt_type = "topojson"
        # Unknown source used as raw URL: fall back to "features" (matches oracle).
        resolved_feature = (
            geo_feature_override if geo_feature_override is not None else "features"
        )
        resolved_property = None
    geo_format_type: str = (
        fmt_type if fmt_type in ("topojson", "geojson", "json") else "topojson"
    )
    return geo_format_type, resolved_feature, resolved_property


def _resolve_geo_join_key(explicit_key: str | None, geo_info: ConfigNode | None) -> str:
    """Resolve the geographic join key: explicit override → registry key → "id"."""
    if explicit_key is not None:
        return explicit_key
    if geo_info is not None and geo_info.get("key"):
        return str(geo_info.get("key"))
    return "id"


def _resolve_geo_source_fields(
    geo_info: ConfigNode | None,
    geo_source: str | None,
    geo_feature_override: str | None,
    explicit_key: str | None,
) -> _GeoSourceFields:
    """Resolve URL, format, feature, property, and join-key from a geo source.

    Raises CompilationError when both geo_source and geo_info are absent — a
    geoshape with no URL renders nothing and should fail at compile time.
    """
    if geo_info is not None:
        geo_url: str = str(geo_info["url"])
        # When a registry entry exists, the geo_source key is the friendly name.
        geo_source_name: str = geo_source or ""
    elif geo_source is not None:
        geo_url = geo_source
        # Raw URL source — no friendly name available.
        geo_source_name = ""
    else:
        raise CompilationError(
            "geoshape chart requires a geo_source or geo.source; none provided"
        )

    geo_format_type, resolved_feature, resolved_property = _resolve_geo_format_fields(
        geo_info, geo_feature_override
    )
    geo_key_format: str = (
        str(geo_info["key_format"]) if geo_info and geo_info.get("key_format") else ""
    )
    geo_key_examples: tuple[str, ...] = (
        tuple(str(k) for k in geo_info.get("key_examples", [])) if geo_info else ()
    )
    return _GeoSourceFields(
        geo_url=geo_url,
        geo_format_type=geo_format_type,
        geo_feature=resolved_feature,
        geo_property=resolved_property,
        geo_join_key=_resolve_geo_join_key(explicit_key, geo_info),
        geo_key_format=geo_key_format,
        geo_key_examples=geo_key_examples,
        geo_source_name=geo_source_name,
    )


def _geo_source_descriptor(
    source: str | None, geo_info: ConfigNode | None
) -> dict[str, JsonValue]:
    """The engine's descriptor of `source` (a registry key, else a raw URL) without any
    chart's own `feature` or `key`, which the engine applies. It depends on the source
    alone, as every chart naming the source shares one entry. `projection` is the
    registry's, which a chart that authors none draws with; one that does not validate
    is left out, as a chart that needs it already failed at resolve and a chart with
    its own never reads it."""
    fields = _resolve_geo_source_fields(geo_info, source, None, None)
    registry_projection = None if geo_info is None else geo_info.get("projection")
    if registry_projection is not None:
        plain = (
            registry_projection
            if isinstance(registry_projection, str)
            else registry_projection.to_plain_dict()
        )
        try:
            _PROJECTION_ADAPTER.validate_python(plain)
        except ValidationError:
            registry_projection = None
    return {
        "url": fields.geo_url,
        "format_type": fields.geo_format_type,
        "feature": fields.geo_feature,
        "property": fields.geo_property,
        "join_key": fields.geo_join_key,
        "key_format": fields.geo_key_format,
        "key_examples": list(fields.geo_key_examples),
        "source_name": fields.geo_source_name,
        "projection": registry_projection
        if registry_projection is None or isinstance(registry_projection, str)
        else registry_projection.to_plain_dict(),
    }


def _geoshape_source(
    normalized: GeoshapeChart,
) -> tuple[str | None, str | None, str | None]:
    """A geoshape's authored geo source and its own `feature` and `key` overrides."""
    geo = normalized.geo
    geo_source = normalized.geo_source
    geo_feature_override: str | None = None
    explicit_key: str | None = None
    if isinstance(geo, str):
        # String form of geo IS the source name (model: "Named geographic data source").
        geo_source = geo_source or geo
    elif isinstance(geo, dict):
        if "source" in geo:
            geo_source = geo["source"]
        geo_feature_override = geo.get("feature")
        explicit_key = geo.get("key")
    return geo_source, geo_feature_override, explicit_key


def _basemap_source(normalized: PointMapChart) -> str | None:
    """The source a point map draws its basemap from: its basemap's, else its geo source."""
    basemap = normalized.basemap
    if basemap is not None and basemap.source is not None:
        return basemap.source
    return normalized.geo_source


def geo_source_entry(
    chart: GeoshapeChart | PointMapChart,
) -> tuple[str, dict[str, JsonValue]] | None:
    """The geo source a chart draws from, as the engine takes it: the name the chart authors
    for it (its registry key, else its URL) and its descriptor. None for a point map with no
    basemap. The one place the engine's geo sources are read off a chart; the resolved
    charts bake the same descriptor."""
    registry = get_config().geo_sources
    if isinstance(chart, GeoshapeChart):
        source = _geoshape_source(chart)[0]
    else:
        source = _basemap_source(chart)
        if source is None:
            return None
    info = registry.get(source) if source else None
    descriptor = _geo_source_descriptor(source, info)
    name = source if info is not None and source else str(descriptor["url"])
    return name, descriptor


def _resolve_geo_projection(
    normalized: GeoshapeChart | PointMapChart,
    geo_source: str | None,
    geo_info: ConfigNode | None,
) -> tuple[ProjectionType, dict[str, JsonValue] | None]:
    """Resolve (proj_type, proj_params) for a geo chart.

    Precedence: the chart's own ``projection`` > the geo source's registry
    projection. A chart with neither is an error; no projection is guessed.
    """
    projection = normalized.projection
    if projection is None:
        registry_projection = None if geo_info is None else geo_info.get("projection")
        if registry_projection is None:
            raise CompilationError.from_code(
                ERR_GEO_PROJECTION_REQUIRED,
                field_path=f"charts.{normalized.id}.projection",
                chart_id=normalized.id,
                chart_type=normalized.type,
                maps_docs_url=f"{docs_site_url()}/charts/maps/",
            )
        try:
            projection = _PROJECTION_ADAPTER.validate_python(
                registry_projection
                if isinstance(registry_projection, str)
                else registry_projection.to_plain_dict()
            )
        except ValidationError as error:
            raise CompilationError.from_code(
                ERR_VALIDATION_FIELD,
                field_path=f"geo_sources.{geo_source}.projection",
                pydantic_msg=error.errors()[0]["msg"],
            ) from error
    if isinstance(projection, str):
        return projection, None
    params = projection.model_dump(mode="json", exclude={"type"}, exclude_none=True)
    return projection.type, params or None


def _resolve_choropleth_value_field(
    normalized: _GeoChartFields, channels: dict[str, Any]
) -> str | None:
    """Choropleth value field: explicit value → channel-resolved color.

    Replicates the oracle's effective_color_field: a literal-mode color channel
    (e.g. a CSS color string) does not count as a value field.
    """
    color_ch = channels.get("color")
    color_field = (
        color_ch.data_field
        if color_ch is not None and color_ch.mode != "literal"
        else None
    )
    return normalized.value or color_field


def _geoshape_kwargs(
    normalized: GeoshapeChart,
    channels: dict[str, Any],
    display_text: ChartDisplayText,
    chart_style_context: ChartStyleContext,
) -> dict[str, Any]:
    """Bake all geoshape geo-descriptor fields at resolve time.

    Performs the single config lookup here (compile layer) so the render layer
    needs no compile.config reach-back.
    """
    # --- Extract geo_source / geo_feature / explicit_key from normalized.geo ---
    geo_source, geo_feature_override, explicit_key = _geoshape_source(normalized)

    geo_sources = get_config().geo_sources
    geo_info = geo_sources.get(geo_source) if geo_source else None
    fields = _resolve_geo_source_fields(
        geo_info, geo_source, geo_feature_override, explicit_key
    )
    proj_type, proj_params = _resolve_geo_projection(normalized, geo_source, geo_info)

    # --- Choropleth fields ---
    lookup_field = normalized.lookup
    value_field = _resolve_choropleth_value_field(normalized, channels)
    if value_field is not None and lookup_field is None:
        raise CompilationError.from_code(
            ERR_GEOSHAPE_SHADING_WITHOUT_LOOKUP,
            field_path=f"charts.{normalized.id}.lookup",
            value_field=value_field,
            geo_join_key=fields.geo_join_key,
        )

    return {
        **_geo_kwargs(normalized, chart_style_context, display_text),
        "geo_url": fields.geo_url,
        "geo_format_type": fields.geo_format_type,
        "geo_feature": fields.geo_feature,
        "geo_property": fields.geo_property,
        "geo_join_key": fields.geo_join_key,
        "geo_projection_type": proj_type,
        "geo_projection_params": proj_params,
        "lookup_field": lookup_field,
        "value_field": value_field,
        "geo_key_format": fields.geo_key_format,
        "geo_key_examples": list(fields.geo_key_examples),
        "geo_source_name": fields.geo_source_name,
        "engine_geo_source": _geo_source_descriptor(geo_source, geo_info),
    }


def _with_baked_color_gradient(
    geoshape: GeoshapeChartStyle,
) -> ResolvedGeoshapeChartStyle:
    """Construct a ResolvedGeoshapeChartStyle with the gradient baked.

    Threads the resolved subtype down the existing nesting so the baked
    gradient's resolved_stops survive pydantic serialization. The engine reads
    `chart.style.geoshape.color.gradient` from the same path — the access is unchanged, now provably resolved.
    """
    if geoshape.color is None or geoshape.color.gradient is None:
        return ResolvedGeoshapeChartStyle.model_validate(
            geoshape.model_dump(exclude_none=True)
        )
    baked = bake_scale_target_stops(geoshape.color.gradient)
    resolved_color = ResolvedGradientColorStyle.model_validate(
        {
            **geoshape.color.model_dump(exclude_none=True),
            "gradient": baked.model_dump(exclude_unset=True),
        }
    )
    return ResolvedGeoshapeChartStyle.model_validate(
        {
            **geoshape.model_dump(exclude_none=True),
            "color": resolved_color.model_dump(exclude_unset=True),
        }
    )


def _tint_ramp(
    tints: PatternStyle | None,
    field: str | None,
    key: str,
    data: list[dict[str, Any]],  # type-state: explicit_any — query-row boundary values
    chart_style_context: ChartStyleContext,
) -> ResolvedPattern | None:
    """The pattern ramp a map's `tints` draw the flat tints of, over `field`'s values."""
    if tints is None:
        return None
    if tints.color is None:
        raise ValueError("style.tints.color names the ink the tints are drawn in.")
    if field is None:
        raise ValueError(f"style.tints spans a numeric field's values: set `{key}:`.")
    return resolve_pattern(
        field, None, data, chart_style_context, tints, None, None, None
    )


def _resolve_geoshape(
    normalized: GeoshapeChart,
    data: list[dict[str, Any]],
    chart_style_context: ChartStyleContext,
    width: float,
    automatic_link_candidate: AutomaticLinkCandidate,
    display_text: ChartDisplayText = None,
) -> ResolvedGeoshapeChart:
    chart_local_style_context = build_chart_style_context(
        chart_style_context, normalized
    )
    primary = _with_color_tokens(normalized.style, chart_style_context)
    geoshape = merge_unset(board_family_style(chart_style_context, normalized), primary)
    geoshape = geoshape.model_copy(
        update={"conditional": resolve_mark_conditional(geoshape.conditional, data)}
    )
    channels = _channels_for(normalized, data)
    _tf = resolve_title_font(chart_local_style_context, width)
    # The tooltip formats chart.value_field (the choropleth tooltip), which
    # is normalized.value when authored, else the color channel
    # (_resolve_choropleth_value_field) -- vote on that same field, not the
    # color channel directly, or an authored `value:` silently outvotes it.
    value_field = _resolve_choropleth_value_field(normalized, channels)
    tooltip_format_values = _column_numeric_values(data, value_field)
    strip_key_format, strip_key_is_house = (
        datum_format(
            None,
            chart_style_context.formats,
            normalized.query.formats if normalized.query else None,
            value_field,
            data,
        )
        if geoshape.strip_key and value_field
        else (None, False)
    )
    return ResolvedGeoshapeChart(
        pattern=_tint_ramp(
            geoshape.tints,
            value_field,
            "value",
            data,
            chart_style_context,
        ),
        **_base_kwargs(
            normalized,
            chart_style_context,
            channels,
            chart_local_style_context,
            warned_palette=_effective_warned_palette(chart_style_context, primary),
            automatic_link_candidate=automatic_link_candidate,
            layout_padding=geoshape.padding,
            wrap_columns=legend_wrap_columns(
                color_legend_entries(
                    channels,
                    data,
                    value_field,
                ),
                width,
                chart_local_style_context.legend,
            ),
        ),
        **_geoshape_kwargs(
            normalized, channels, display_text, chart_local_style_context
        ),
        chart_type="geoshape",
        style=ResolvedGeoshapeStyle(
            geoshape=_with_baked_color_gradient(geoshape),
            scatter=chart_style_context.scatter,
            strip_key_format=strip_key_format,
            strip_key_is_house=strip_key_is_house,
            tooltip_format=reject_native(
                column_format(
                    "number",
                    chart_style_context.formats,
                    board=chart_style_context.tooltip.format,
                    query_formats=normalized.query.formats
                    if normalized.query
                    else None,
                    columns=value_field,
                    values=tooltip_format_values,
                ),
                "style.tooltip.format",
            ),
            title_font=_tf,
        ),
    )


def _resolve_point_map(
    normalized: PointMapChart,
    data: list[dict[str, Any]],
    chart_style_context: ChartStyleContext,
    width: float,
    automatic_link_candidate: AutomaticLinkCandidate,
    display_text: ChartDisplayText = None,
) -> ResolvedPointMapChart:
    chart_local_style_context = build_chart_style_context(
        chart_style_context, normalized
    )
    primary = _with_color_tokens(normalized.style, chart_style_context)
    point_map = merge_unset(
        board_family_style(chart_style_context, normalized), primary
    )
    if point_map.conditional and normalized.collapse:
        raise ValueError(
            "style.conditional cannot be combined with collapse: a collapsed mark "
            "stands for many rows, so no single row decides its style"
        )
    point_map = point_map.model_copy(
        update={"conditional": resolve_mark_conditional(point_map.conditional, data)}
    )
    reject_non_positive_log_size(normalized.id, normalized.size, point_map.size, data)
    channels = _channels_for(normalized, data)
    # The point tooltip formats only size_field with tooltip_format -- the
    # color entry gets no format at all, so voting on color would drag an
    # unformatted column's register onto size. A negative size row never
    # paints either (the engine drops it before drawing, mark AREA
    # cannot be negative), so it must
    # not vote.
    tooltip_format_values = [
        v for v in _column_numeric_values(data, normalized.size) if v >= 0
    ]

    # Lat/lon: authored value takes precedence; auto-detect from data column names as fallback.
    # Baked here so the emitter reads chart.latitude/longitude without re-deriving.
    lat_field: str | None = normalized.latitude or (
        next((f for f in _LAT_CANDIDATES if data and f in data[0]), None)
        if data
        else None
    )
    lon_field: str | None = normalized.longitude or (
        next((f for f in _LON_CANDIDATES if data and f in data[0]), None)
        if data
        else None
    )

    # Resolve background geo layer (geo_source or basemap.source).
    geo_sources = get_config().geo_sources
    basemap = normalized.basemap
    bg_source = _basemap_source(normalized)
    bg_geo_info = geo_sources.get(bg_source) if bg_source else None
    basemap_geo_url: str | None = None
    basemap_geo_format: dict[str, Any] | None = None
    basemap_engine_source: dict[str, JsonValue] | None = None
    # The registry key the author wrote; empty for a raw URL.
    basemap_source_name = bg_source if bg_geo_info is not None and bg_source else ""
    if bg_source is not None:
        bg_url: str = str(bg_geo_info["url"]) if bg_geo_info else bg_source
        basemap_geo_url = bg_url
        bg_fmt_type, bg_feature, bg_property = _resolve_geo_format_fields(
            bg_geo_info, None
        )
        bg_fmt: dict[str, Any] = {"type": bg_fmt_type}
        if bg_feature is not None:
            bg_fmt["feature"] = bg_feature
        if bg_property is not None:
            bg_fmt["property"] = bg_property
        basemap_geo_format = bg_fmt
        basemap_engine_source = _geo_source_descriptor(bg_source, bg_geo_info)

    # Bake basemap fill/stroke from the authored basemap (source already folded into basemap_geo_url).
    # Only the two color slots resolve as colors: `source` is a registry key
    # that may itself be dotted.
    basemap_fill: str | None = _with_color_tokens(
        basemap.fill if basemap is not None else None, chart_style_context
    )
    basemap_stroke: str | None = _with_color_tokens(
        basemap.stroke if basemap is not None else None, chart_style_context
    )
    # Fall back to the theme's neutral geoshape fill when a background layer is
    # present but no explicit fill was authored; without this VL defaults to its
    # own fill (#4c78a8) which is never the intent for a geographic basemap.
    if basemap_fill is None and basemap_geo_url is not None:
        basemap_fill = chart_style_context.marks.geoshape.fill

    proj_type, proj_params = _resolve_geo_projection(normalized, bg_source, bg_geo_info)

    geo_kw = _geo_kwargs(normalized, chart_local_style_context, display_text)

    _tf = resolve_title_font(chart_local_style_context, width)
    named_format, named_is_house = (
        datum_format(
            None,
            chart_style_context.formats,
            normalized.query.formats if normalized.query else None,
            normalized.size,
            data,
        )
        if point_map.named and normalized.size
        else (None, False)
    )
    return ResolvedPointMapChart(
        pattern=_tint_ramp(
            point_map.tints, normalized.size, "size", data, chart_style_context
        ),
        **_base_kwargs(
            normalized,
            chart_style_context,
            channels,
            chart_local_style_context,
            warned_palette=_effective_warned_palette(chart_style_context, primary),
            automatic_link_candidate=automatic_link_candidate,
            layout_padding=point_map.padding,
            wrap_columns=legend_wrap_columns(
                color_legend_entries(channels, data),
                width,
                chart_local_style_context.legend,
            ),
        ),
        **geo_kw,
        chart_type="point_map",
        latitude=lat_field,
        longitude=lon_field,
        size=normalized.size,
        collapse=normalized.collapse,
        geo_source=normalized.geo_source,
        basemap_fill=basemap_fill,
        basemap_stroke=basemap_stroke,
        basemap_geo_url=basemap_geo_url,
        basemap_geo_format=basemap_geo_format,
        basemap_engine_source=basemap_engine_source,
        basemap_source_name=basemap_source_name,
        geo_projection_type=proj_type,
        geo_projection_params=proj_params,
        style=ResolvedPointMapStyle(
            point_map=point_map,
            # point_map's own marks.point slot (not scatter's) — it cascades
            # from the same Style.charts.marks global default but also picks
            # up point_map-family and chart-local overrides, which the
            # scatter family's unmerged slot does not.
            point_mark=_resolved_point_mark(
                point_map.marks.point,
                chart_style_context.formats,
                ResolvedRingedPointMarkStyle,
            ),
            # Geo families are not slot-eligible in single_series_allocation
            # (that walk is cartesian-only), so they always take the first
            # single-series stop rather than a rhythm slot.
            single_series_fill=_effective_single_series_fill(
                chart_style_context, point_map, ("marks", "point", "color")
            ),
            tooltip_format=reject_native(
                column_format(
                    "number",
                    chart_style_context.formats,
                    board=chart_style_context.tooltip.format,
                    query_formats=normalized.query.formats
                    if normalized.query
                    else None,
                    columns=normalized.size,
                    values=tooltip_format_values,
                ),
                "style.tooltip.format",
            ),
            named_format=named_format,
            named_is_house=named_is_house,
            title_font=_tf,
        ),
    )
