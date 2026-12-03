//! Point map family (`type: point_map` / `type: bubble_map`): circles at
//! longitude/latitude over an optional basemap. The recorded
//! parity references are Vega-Lite's `circle` spec, layered over a `geoshape` basemap
//! when the chart names one; this draws what Vega drew from it:
//!
//! - the projection fitted to the basemap and the points the way Vega-Lite assembles
//!   it ([`::layout::families::geo::projection`]); the circles are clipped to the view;
//! - a `size` measure on a zero-based area scale over `[0, 1000]`, or with `collapse`
//!   the count of rows sharing an exact coordinate, biggest pile drawn first;
//! - a color channel: a nominal one takes the palette in sorted order, a quantitative
//!   one the default ramp;
//! - the description Vega-Lite writes for a mark with a tooltip: each described
//!   channel, then the tooltip list, a title seen once;
//! - a color legend and a size legend, stacked at the right with Vega's own legend
//!   defaults; an authored `legend.values` orders and narrows the color legend.
//!
//! Rows production drops before Vega-Lite sees them (a negative `size`; under
//! `albersUsa`, a coordinate outside its three hand-written boxes) are counted
//! against the rows as they arrived, as the warning detectors do. Vega-Lite itself
//! then filters a row whose size or continuous color is not a finite number from the
//! marks, but not from the projection fit; a null coordinate projects as zero and stays
//! out of the fit, a text that is no number projects as `NaN` and stays out too; a point
//! the projection drops is drawn at the view's origin. Cells are read as Vega reads them
//! after production's `normalize_data_types` ([`super::js_cell`]).
//!
//! `bind` holds what the data decides; `layout` fits it to the cell and returns nodes.

use ::bind::formats::locale::active_number_locale;
use ::layout::chrome::font::Font;
use ::layout::chrome::title_style::TitleStyle;
use ::layout::scene_path::scene_path;
use std::collections::HashMap;

use d3rs::geojson::{Feature, FeatureCollection, GeoJson, Geometry};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use ::bind::geo_source::{decode, GeoSource};
use super::js_cell;
use ::layout::families::geo::projection;
use diagnostic::codes;
use crate::common::{category_scale_for, series_color, CategoryColorScale, FieldLabels, ResolvedFormat};
use crate::contract;
use diagnostic::{warn, Diagnostic};
use crate::families::color_scale::{ContinuousColor, GradientAt};
use crate::families::legend::{color_channel_title, legend_fit_bounds, legend_origin, stack_legends, symbol_legend, vega_default_legend, vega_legend, LegendConfig, LegendEntry, LegendSymbol, SizeLegend, SizePaint, SizeRows, SizeScale, SizeScaleType, VEGA_LEGEND_SYMBOL_LIMIT};
use ::bind::legend::{fold_symbol_limit, legend_order};
use crate::families::heatmap::date_cell_day;
use ::bind::temporal::{infer_vega_type, VegaType};
use ::layout::chrome::frame::ChartFrame;
use crate::frame::{ChartFrameExt, FrameTitle};
use crate::href::LinkOpen;
use crate::layout::{Layout, Rect};
use scene::{Attrs, Node, PathData, Role, Shape};
use print::print;
use measure::FontBook;
use crate::vega_fit::Bounds;
use crate::Payload;

/// (min_lat, min_lon, max_lat, max_lon) of `albersUsa`'s three regions: the boxes
/// production filters rows with (`_ALBERS_USA_REGIONS`), an approximation of the
/// projection's own insets that this port keeps so output matches.
const ALBERS_USA_REGIONS: [(f64, f64, f64, f64); 3] = [
    (24.0, -125.0, 50.0, -66.0),
    (51.0, -180.0, 72.0, -130.0),
    (18.0, -162.0, 23.0, -154.0),
];

/// The tooltip list's length cap (`build_point_tooltip_fields`).
const MAX_TOOLTIP_FIELDS: usize = 6;
/// Vega's default `labelOffset`: a symbol's cell to its label.
const SYMBOL_LABEL_OFFSET: f64 = 4.0;
/// The title Vega-Lite gives a count aggregate that names none, and production's own (`COUNT_TITLE`).
const COUNT_TITLE: &str = "#";
const COUNT_OF_RECORDS: &str = "Count of Records";

/// The slice of a resolved point-map chart this family reads.
#[derive(Deserialize)]
struct Resolved {
    id: String,
    #[serde(default, deserialize_with = "crate::common::de_nonempty_string")]
    title: Option<String>,
    #[serde(default, deserialize_with = "crate::common::de_nonempty_string")]
    subtitle: Option<String>,
    title_style: Option<TitleStyle>,
    background: String,
    /// The chart's opaque composited canvas: halo and knockout ink, where `background` may be `transparent`.
    #[serde(deserialize_with = "crate::common::de_canvas")]
    canvas: String,
    legend: LegendConfig,
    field_labels: FieldLabels,
    #[serde(default)]
    palette: Vec<String>,
    #[serde(default)]
    category_colors: Vec<CategoryColorScale>,
    #[serde(default, deserialize_with = "crate::common::de_nonempty_string")]
    link: Option<String>,
    #[serde(default)]
    link_open: LinkOpen,
    #[serde(default)]
    resolved_channels: HashMap<String, ColorChannel>,
    style: Style,
    latitude: Option<String>,
    longitude: Option<String>,
    size: Option<String>,
    collapse: bool,
    basemap_fill: Option<String>,
    basemap_stroke: Option<String>,
    basemap_geo_url: Option<String>,
    #[serde(default)]
    basemap_source_name: String,
    basemap_geo_format: Option<Map<String, Value>>,
    geo_projection_type: String,
    geo_projection_params: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
struct ColorChannel {
    mode: String,
    data_field: Option<String>,
    #[serde(default)]
    categorical: bool,
}

#[derive(Deserialize)]
struct Style {
    point_mark: PointMark,
    point_map: PointMapSlot,
    single_series_fill: String,
    tooltip_format: ResolvedFormat,
    /// A named point prints its size in this value-label format, not the tooltip's.
    #[serde(default)]
    named_format: Option<ResolvedFormat>,
    #[serde(default)]
    named_is_house: bool,
    title_font: Option<Font>,
}

/// The family style the cascade merged; the chart's `style.conditional` rides on it.
#[derive(Deserialize)]
struct PointMapSlot {
    /// `style.size`: the size channel's mark-area range and scale law.
    size: SizeScale,
    #[serde(default)]
    conditional: Option<std::collections::BTreeMap<String, Vec<crate::point_conditional::PointRule>>>,
    #[serde(default)]
    tints: Option<Value>,
    #[serde(default)]
    named: Option<usize>,
    #[serde(default)]
    size_key: Option<String>,
}

#[derive(Deserialize)]
struct PointMark {
    size: f64,
    opacity: f64,
    #[serde(default)]
    halo: Option<f64>,
}

/// How the color channel paints the circles and what its legend lists.
enum Coloring {
    /// A nominal field: one fill per distinct value, sorted.
    Categories { domain: Vec<String>, fills: Vec<String>, title: String },
    /// A quantitative field: the ramp over the drawn values' extent.
    Gradient { scale: ContinuousColor, title: String },
}

/// The size legend's entries: each labeled value and the circle area it draws.
struct SizeEntries {
    title: String,
    labels: Vec<String>,
    areas: Vec<f64>,
}

/// One circle: where it sits, how big, what paints it and what it says.
struct Point {
    /// Longitude and latitude; `None` for a map with no coordinate fields, drawn at the view's center.
    at: Option<(f64, f64)>,
    area: f64,
    /// The `size:` value (a collapsed pile's count), which a named point prints.
    value: Option<f64>,
    fill: Option<String>,
    label: String,
    href: Option<String>,
    /// What `style.conditional` sets on this circle.
    patch: crate::point_conditional::PointPatch,
}

/// The rows of a collapsed map sharing one coordinate: one circle.
struct Group {
    at: Option<(f64, f64)>,
    /// The longitude and latitude cells' tooltip texts, from the group's first row.
    texts: Option<(String, String)>,
    /// Whether the projection fit sees the group.
    in_fit: bool,
    count: usize,
}

/// The circles and the legends' content.
struct Marks {
    coloring: Option<Coloring>,
    size_entries: Option<SizeEntries>,
    points: Vec<Point>,
    /// Where the projection is fitted: every coordinate production hands Vega-Lite, drawn or not (its
    /// invalid filter drops a row from the marks, not from the fit).
    fit_points: Vec<(f64, f64)>,
}

/// What the data decides: the circles, the basemap and the legends' content.
pub struct Bound {
    resolved: Resolved,
    points: Vec<Point>,
    fit_points: Vec<(f64, f64)>,
    basemap: Option<Vec<GeoJson>>,
    coloring: Option<Coloring>,
    size_entries: Option<SizeEntries>,
    /// The board's muted ink, the size legend's scale footnote.
    secondary_color: Option<String>,
    fit: bool,
    /// The basemap's fill under `style.tints`: the ramp's lightest flat tint.
    basemap_tint: Option<String>,
}

/// A cell as a number; text is none, however it reads.
fn py_float(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

/// `row_in_projection`: `None` where either coordinate is missing or unreadable.
fn in_albers_usa(row: &Map<String, Value>, lat_field: &str, lon_field: &str) -> Option<bool> {
    let lat = py_float(row.get(lat_field)?)?;
    let lon = py_float(row.get(lon_field)?)?;
    Some(ALBERS_USA_REGIONS.iter().any(|&(lat0, lon0, lat1, lon1)| lat0 <= lat && lat <= lat1 && lon0 <= lon && lon <= lon1))
}

/// `row_has_negative_size`.
fn has_negative_size(row: &Map<String, Value>, size_field: &str) -> bool {
    row.get(size_field).and_then(py_float).is_some_and(|v| v < 0.0)
}

/// `+cell` for a cell Vega-Lite keeps (`isValid(x) && isFinite(+x)`): `None` where its invalid filter drops the row.
fn valid_number(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::Bool(b)) => Some(f64::from(u8::from(*b))),
        Some(Value::String(s)) => ::bind::rows::js_string_to_number(s).filter(|n| n.is_finite()),
        _ => None,
    }
}

/// A cell the filter above kept.
fn number(row: &Map<String, Value>, field: &str, what: &str) -> Result<f64, String> {
    number_of(row.get(field), what)
}

/// A coordinate as the projection reads the cell: JavaScript's `+cell`, so a null is the equator or the
/// prime meridian, a numeric text is its number and any other text is `NaN`. Vega-Lite filters none out.
fn coordinate(row: &Map<String, Value>, field: &str) -> f64 {
    js_cell::number(row.get(field))
}

fn number_of(cell: Option<&Value>, what: &str) -> Result<f64, String> {
    valid_number(cell).ok_or_else(|| diagnostic::refuse!("a point map row with a missing or non-numeric {what} is not supported"))
}

/// The latitude and longitude fields; a point map with neither leaves its marks at the view's center.
/// With one of them Vega's projection reads a field the rows lack. A sized map throws in the scenegraph
/// during the SVG conversion (`ERR-INTERNAL`, whatever the size column holds); an unsized one draws no
/// mark and is production's `ERR-CHART-PAINTED-NO-MARKS`.
fn coordinate_fields<'a>(payload: &Payload, r: &'a Resolved) -> Result<Option<(&'a str, &'a str)>, Diagnostic> {
    match (r.latitude.as_deref(), r.longitude.as_deref()) {
        (Some(lat), Some(lon)) => Ok(Some((lat, lon))),
        (None, None) => Ok(None),
        _ if r.size.is_none() => Err(payload.painted_no_marks()),
        _ => Err(diagnostic::refuse!("production errors too: a sized point map with one of latitude and longitude is not supported").into()),
    }
}

/// The text Vega-Lite's description gives a quantitative cell (`format(x, "")`; a missing one is `null`).
fn quantitative_text(value: Option<&Value>) -> Result<String, String> {
    match value {
        None | Some(Value::Null) => Ok("null".into()),
        Some(Value::Number(n)) => ::bind::formats::locale::d3_format("", n.as_f64().expect("a JSON number is an f64")),
        Some(cell) => ::bind::formats::locale::d3_format("", js_cell::number(Some(cell))),
    }
}

fn field_title(r: &Resolved, field: &str) -> Result<String, String> {
    match r.field_labels.get(field) {
        Some(label) => Ok(label.clone()),
        None => display_text::slug_to_text(field).map_err(|e| e.to_string()),
    }
}

/// A coordinate's tooltip title: the authored label, else the board's word.
fn coordinate_title(r: &Resolved, field: &str, word: &str) -> Result<String, String> {
    match r.field_labels.get(field) {
        Some(label) => Ok(label.clone()),
        None => Ok(display_text::language::tr(word, None, &[])?),
    }
}

/// Vega-Lite's description of a mark: `title: value` rows in order, a title already
/// described skipped (`tooltipData` keys its rows by title).
fn describe(rows: Vec<(String, String)>) -> String {
    let mut seen: Vec<String> = Vec::new();
    let mut parts = Vec::new();
    for (title, value) in rows {
        if !seen.contains(&title) {
            parts.push(format!("{title}: {value}"));
            seen.push(title);
        }
    }
    parts.join("; ")
}

/// The legend ladder of a count: Vega-Lite's `sequence` at a stride that grows with the
/// domain (`COUNT_LEGEND_VALUES_SIGNAL`).
fn count_ladder(max: f64) -> Vec<f64> {
    let stride = match max {
        m if m <= 5.0 => 1.0,
        m if m <= 10.0 => 2.0,
        m if m <= 25.0 => 5.0,
        m if m <= 50.0 => 10.0,
        m if m <= 100.0 => 20.0,
        m if m <= 250.0 => 50.0,
        m if m <= 500.0 => 100.0,
        m if m <= 1000.0 => 200.0,
        _ => 500.0,
    };
    let stop = max.ceil() + 1.0;
    let mut values = Vec::new();
    let mut v = stride;
    while v < stop {
        values.push(v);
        v += stride;
    }
    values
}

/// The size scale's domain: zero to the largest value, as the area is proportional to the
/// value. A `log` scale cannot include zero, so it spans the smallest value to the largest; a
/// collapsed count starts at one.
fn size_domain(scale: SizeScale, values: &[f64], collapse: bool) -> (f64, f64) {
    let max = values.iter().copied().fold(0.0_f64, f64::max);
    match (scale.r#type, collapse) {
        (SizeScaleType::Log, true) => (1.0, max),
        (SizeScaleType::Log, false) => (values.iter().copied().fold(f64::INFINITY, f64::min), max),
        (SizeScaleType::Linear | SizeScaleType::Sqrt, _) => (0.0, max),
    }
}

/// The legend of a size scale over `domain`: the ticks that draw a circle, with their text.
fn size_ladder(scale: SizeScale, domain: (f64, f64), collapse: bool) -> Result<(Vec<f64>, Vec<String>), String> {
    if collapse {
        let values = count_ladder(domain.1);
        let labels = values.iter().map(|&v| ::bind::formats::locale::d3_format("d", v)).collect::<Result<_, _>>()?;
        return Ok((values, labels));
    }
    // A zero tick would draw a circle of no area, unless a zero domain gives every value the middle of the range.
    let drop_zero = domain.1 > 0.0 && scale.area(domain, 0.0) == 0.0;
    crate::families::legend::size_legend_ticks(scale, domain, drop_zero)
}

/// Read the chart's rows into circles. Warns of the rows production drops.
pub fn bind(payload: &Payload) -> Result<Bound, Diagnostic> {
    let r: Resolved = Deserialize::deserialize(&payload.resolved).map_err(|e| format!("point_map payload: {e}"))?;
    let fields = coordinate_fields(payload, &r)?;
    if r.collapse && (r.size.is_some() || r.resolved_channels.contains_key("color")) {
        return Err(diagnostic::refuse!("a collapsed point map with a size or color channel is not supported").into());
    }
    let all = &payload.rows;
    let bounded = fields.filter(|_| r.geo_projection_type == "albersUsa");
    if let Some((lat_field, lon_field)) = bounded {
        let out = all.iter().filter(|row| in_albers_usa(row, lat_field, lon_field) == Some(false)).count();
        if out > 0 {
            warn(Diagnostic::new(
                &codes::WARN_POINT_MAP_OUT_OF_PROJECTION,
                [
                    ("chart_id", json!(r.id)),
                    ("dropped_count", json!(out)),
                    ("projection", json!(r.geo_projection_type)),
                    ("total_count", json!(all.len())),
                ],
            ));
        }
    }
    if let Some(size_field) = r.size.as_deref() {
        let negative = all.iter().filter(|row| has_negative_size(row, size_field)).count();
        if negative > 0 {
            warn(Diagnostic::new(
                &codes::WARN_POINT_MAP_NEGATIVE_SIZE_VALUES,
                [
                    ("chart_id", json!(r.id)),
                    ("dropped_count", json!(negative)),
                    ("size_field", json!(size_field)),
                    ("total_count", json!(all.len())),
                ],
            ));
        }
    }
    let rows: Vec<Map<String, Value>> = all
        .iter()
        .filter(|row| bounded.is_none_or(|(lat_field, lon_field)| in_albers_usa(row, lat_field, lon_field) != Some(false)))
        .filter(|row| r.size.as_deref().is_none_or(|f| !has_negative_size(row, f)))
        .map(js_cell::normalized)
        .collect();

    let Marks { coloring, size_entries, points, fit_points } = bind_marks(payload, &r, &rows)?;
    let basemap = bind_basemap(payload, &r)?;
    let fit = projection::is_fit(r.geo_projection_params.as_ref());
    let basemap_tint = match (&r.style.point_map.tints, &basemap) {
        (None, _) => None,
        (Some(_), None) => return Err("point_map: `tints` color the basemap, and the map has none".into()),
        (Some(_), Some(_)) => {
            let plan = crate::pattern::plan(&payload.resolved)?.tinted();
            plan.refuse_unsequential_tints()?;
            let ink = plan.spec().and_then(|spec| spec.color.clone()).ok_or("point_map: `tints` resolve a pattern ink (resolver required)")?;
            Some(plan.step(0, &ink)?.color().to_string())
        }
    };
    Ok(Bound { resolved: r, points, fit_points, basemap, coloring, size_entries, secondary_color: payload.board_style.as_ref().and_then(|b| b.secondary_color.clone()), fit, basemap_tint })
}

fn bind_basemap(payload: &Payload, r: &Resolved) -> Result<Option<Vec<GeoJson>>, Diagnostic> {
    let (Some(url), Some(format)) = (r.basemap_geo_url.as_deref(), r.basemap_geo_format.as_ref()) else {
        return Ok(None);
    };
    if r.basemap_fill.is_none() {
        return Err(diagnostic::refuse!("a point map basemap with no fill is not supported").into());
    }
    let geometries = payload.geometries.as_ref().ok_or_else(|| {
        format!("basemap: payload.geometries is absent; basemap_geo_url {url:?} needs its document")
    })?;
    let text = |key: &str| format.get(key).and_then(Value::as_str);
    let source = GeoSource {
        role: "basemap",
        name: &r.basemap_source_name,
        url,
        format_type: text("type").ok_or("basemap: basemap_geo_format names no type")?,
        feature: text("feature"),
        property: text("property"),
    };
    let decoded = decode(&source, geometries)?;
    Ok(Some(decoded.features.iter().cloned().map(GeoJson::Feature).collect()))
}

/// The circles of the rows production draws, and the legends' content.
fn bind_marks(
    payload: &Payload,
    r: &Resolved,
    all_rows: &[Map<String, Value>],
) -> Result<Marks, Diagnostic> {
    // Production attaches `link` to an unlayered map's circles and drops it under a basemap, never reading it.
    let layered = r.basemap_geo_url.is_some() && r.basemap_geo_format.is_some();
    let fields = coordinate_fields(payload, r)?;
    let color_field = match r.resolved_channels.get("color") {
        None => None,
        Some(ch) if ch.mode == "series" => Some(ch.data_field.as_deref().ok_or("point_map: a series color channel names no data_field")?),
        Some(ch) => return Err(diagnostic::refuse!("a point map color channel in {} mode is not supported", ch.mode).into()),
    };
    let color_type = color_field
        .map(|field| {
            Ok::<_, String>(if r.resolved_channels["color"].categorical {
                VegaType::Nominal
            } else {
                infer_vega_type(&payload.schema.rows, all_rows, field)?
            })
        })
        .transpose()?;

    // Vega-Lite filters a row whose size, or continuous color, is not a finite number
    // (`isValid(x) && isFinite(+x)`) before it draws or scales anything.
    let rows: Vec<Map<String, Value>> = all_rows
        .iter()
        .filter(|row| r.size.as_deref().is_none_or(|field| valid_number(row.get(field)).is_some()))
        .filter(|row| match (color_field, color_type) {
            (Some(field), Some(VegaType::Quantitative)) => valid_number(row.get(field)).is_some(),
            (Some(field), Some(VegaType::Temporal)) => row.get(field).and_then(date_cell_day).is_some(),
            _ => true,
        })
        .cloned()
        .collect();
    let rows = &rows[..];

    // The coordinates as the projection reads them, in row order; a point map with no coordinate
    // fields leaves every mark at the center of the view.
    let coords: Vec<Option<(f64, f64)>> = match fields {
        Some((lat_field, lon_field)) => rows.iter().map(|row| Some((coordinate(row, lon_field), coordinate(row, lat_field)))).collect(),
        None => vec![None; rows.len()],
    };

    // Collapse: one circle per group of rows sharing a position, sized by its count, biggest first.
    let mut groups: Vec<Group> = Vec::new();
    if r.collapse {
        let mut index: HashMap<String, usize> = HashMap::new();
        let cell_text = |cell: Option<&Value>| cell.map_or_else(|| "undefined".to_string(), js_cell::string);
        let albers = r.geo_projection_type == "albersUsa";
        for (row, at) in rows.iter().zip(&coords) {
            // Vega groups by the projected position and the two cells (`x|y|lat|lon`, each as `String(cell)`), so
            // `40.7` and the text `"40.7"` are one group. A null and the text `null` are one only where the
            // projection drops both; elsewhere they sit at different positions.
            let key = fields.map_or(String::new(), |(lat_field, lon_field)| {
                let position = match (albers, at) {
                    (false, Some((lon, lat))) => format!("{:?}|{:?}", f64::to_bits(*lon + 0.0), f64::to_bits(if lat.is_nan() { f64::NAN } else { *lat + 0.0 })),
                    _ => String::new(),
                };
                format!("{}|{}|{position}", cell_text(row.get(lon_field)), cell_text(row.get(lat_field)))
            });
            match index.get(&key) {
                Some(&g) => groups[g].count += 1,
                None => {
                    index.insert(key, groups.len());
                    let texts = fields
                        .map(|(lat_field, lon_field)| Ok::<_, String>((quantitative_text(row.get(lon_field))?, quantitative_text(row.get(lat_field))?)))
                        .transpose()?;
                    groups.push(Group { at: *at, texts, in_fit: fits_projection(row, fields), count: 1 });
                }
            }
        }
        // Vega lists a group the projection drops ahead of the groups it ties with.
        groups.sort_by_key(|g| (std::cmp::Reverse(g.count), g.in_fit));
    }

    let size_values: Vec<f64> = match r.size.as_deref() {
        Some(field) => rows.iter().map(|row| number(row, field, "size")).collect::<Result<_, _>>()?,
        None if r.collapse => groups.iter().map(|g| g.count as f64).collect(),
        None => Vec::new(),
    };
    let size_scale = r.style.point_map.size;
    let size_domain = size_domain(size_scale, &size_values, r.collapse);
    let size_entries = if r.size.is_some() || r.collapse {
        let title = match r.size.as_deref() {
            Some(field) => color_channel_title(field, &r.legend, &r.field_labels)?,
            None => COUNT_TITLE.to_string(),
        };
        // No drawn row leaves the scale's domain empty: the legend keeps its title alone.
        let (values, labels) =
            if size_values.is_empty() { (Vec::new(), Vec::new()) } else { size_ladder(size_scale, size_domain, r.collapse)? };
        let areas = values.iter().map(|&v| size_scale.area(size_domain, v)).collect();
        Some(SizeEntries { title, labels, areas })
    } else {
        None
    };

    let (coloring, slots) = match color_field {
        None => (None, Vec::new()),
        Some(field) => {
            let (coloring, slots) = bind_color(payload, r, rows, field, color_type.expect("a color field has a type"))?;
            (Some(coloring), slots)
        }
    };
    let affixed = r.size.is_some() && r.style.tooltip_format.has_affix();
    let color_text = |row: &Map<String, Value>, field: &str| -> Result<String, String> {
        match &coloring {
            Some(Coloring::Gradient { scale, .. }) if scale.is_dated() => {
                let day = row.get(field).and_then(date_cell_day).expect("filtered above");
                if affixed { affixed_date_label(day, scale.is_aware()) } else { ::bind::temporal::date_label(day, scale.is_aware(), true) }
            }
            Some(Coloring::Gradient { .. }) => ::bind::formats::locale::d3_format("", number(row, field, "color")?),
            _ => row.get(field).map(|cell| list_text(cell, affixed)).ok_or_else(|| format!("point_map: a row lacks the field {field:?}")),
        }
    };
    let fills: Vec<Option<String>> = match (&coloring, color_field) {
        (None, _) => vec![Some(r.style.single_series_fill.clone()); rows.len()],
        (Some(Coloring::Categories { fills, .. }), Some(_)) => slots.iter().map(|slot| slot.map(|i| fills[i].clone())).collect(),
        (Some(Coloring::Gradient { scale, .. }), Some(field)) if scale.is_dated() => rows
            .iter()
            .map(|row| Some(scale.fill(row.get(field).and_then(date_cell_day).expect("filtered above"))))
            .collect(),
        (Some(Coloring::Gradient { scale, .. }), Some(field)) => {
            rows.iter().map(|row| Some(scale.fill(number(row, field, "color").expect("filtered above")))).collect()
        }
        (Some(_), None) => unreachable!("a coloring comes from a color field"),
    };

    // Tooltip rows common to every circle (titles), and the per-row cells.
    let lon_title = fields.map(|(_, lon)| coordinate_title(r, lon, "tooltip.longitude")).transpose()?;
    let lat_title = fields.map(|(lat, _)| coordinate_title(r, lat, "tooltip.latitude")).transpose()?;
    let color_title = match color_field {
        Some(f) => Some(color_channel_title(f, &r.legend, &r.field_labels)?),
        None => None,
    };
    let fmt = |v: f64| ::bind::formats::locale::d3_format("", v);
    let default_area = r.style.point_mark.size;
    let mut points = Vec::new();
    if r.collapse {
        for Group { at, texts, count, .. } in &groups {
            let n = fmt(*count as f64)?;
            let mut described = Vec::new();
            if let (Some((lat_field, lon_field)), Some((lon_text, lat_text)), Some(lat_title), Some(lon_title)) =
                (fields, texts, &lat_title, &lon_title)
            {
                described.push((lon_field.to_string(), lon_text.clone()));
                described.push((lat_field.to_string(), lat_text.clone()));
                described.push((COUNT_TITLE.to_string(), n.clone()));
                described.push((COUNT_OF_RECORDS.to_string(), n.clone()));
                described.push((lat_title.clone(), lat_text.clone()));
                described.push((lon_title.clone(), lon_text.clone()));
            } else {
                described.push((COUNT_TITLE.to_string(), n.clone()));
                described.push((COUNT_OF_RECORDS.to_string(), n.clone()));
            }
            described.push((COUNT_TITLE.to_string(), n));
            let href = if layered { None } else { href_of(payload, r, None, None)? };
            points.push(Point {
                at: *at,
                area: size_scale.area(size_domain, *count as f64),
                value: Some(*count as f64),
                fill: Some(r.style.single_series_fill.clone()),
                label: describe(described),
                href,
                patch: Default::default(),
            });
        }
        let fit_points = groups.iter().filter(|g| g.in_fit).filter_map(|g| g.at).collect();
        return Ok(Marks { coloring, size_entries, points, fit_points });
    }

    // Columns that join the tooltip after the described channels: the first row's keys, as
    // `build_point_tooltip_fields` walks them, until the list holds `MAX_TOOLTIP_FIELDS`.
    let named: Vec<&str> = [fields.map(|f| f.0), fields.map(|f| f.1), r.size.as_deref(), color_field].into_iter().flatten().collect();
    let mut others: Vec<&str> = Vec::new();
    // `build_point_tooltip_fields` reads the first row and types over the data before Vega-Lite's filter.
    if let Some(first) = all_rows.first() {
        let mut listed = 2 * usize::from(fields.is_some()) + usize::from(r.size.is_some()) + usize::from(color_field.is_some());
        for field in first.keys() {
            if named.contains(&field.as_str()) {
                continue;
            }
            others.push(field);
            listed += 1;
            if listed >= MAX_TOOLTIP_FIELDS {
                break;
            }
        }
    }
    let other_types: Vec<VegaType> = others.iter().map(|f| infer_vega_type(&payload.schema.rows, all_rows, f)).collect::<Result<_, _>>()?;
    let aware_others: std::collections::HashMap<&str, bool> = others
        .iter()
        .map(|f| Ok((f.as_ref(), crate::families::heatmap::date_column_aware(&payload.schema.rows, rows, f)?)))
        .collect::<Result<_, String>>()?;
    let size_title = match r.size.as_deref() {
        Some(f) => Some(color_channel_title(f, &r.legend, &r.field_labels)?),
        None => None,
    };
    let other_text = |row: &Map<String, Value>, field: &str, kind: VegaType| -> Result<String, String> {
        match kind {
            VegaType::Quantitative => quantitative_text(row.get(field)),
            VegaType::Temporal => match row.get(field) {
                None | Some(Value::Null) => Ok("null".to_string()),
                // A date that does not exist formats as d3 formats an invalid one: an empty month, then `NaN`.
                Some(cell) => match date_cell_day(cell) {
                    None => Ok(" NaN, 0NaN".to_string()),
                    Some(day) if affixed => affixed_date_label(day, aware_others[field]),
                    Some(day) => ::bind::temporal::date_label(day, aware_others[field], true),
                },
            },
            _ => row.get(field).map(|cell| list_text(cell, affixed)).ok_or_else(|| format!("point_map: a row lacks the field {field:?}")),
        }
    };
    let rules = r.style.point_map.conditional.as_ref();
    let patch_of = |row: &Map<String, Value>| crate::point_conditional::patch_of(rules, row, &[]);
    for (i, row) in rows.iter().enumerate() {
        let at = coords[i];
        let coordinate_text = |field: &str| quantitative_text(row.get(field));
        let mut rows_described: Vec<(String, String)> = Vec::new();
        if affixed {
            // `NativeTooltipAffixFeature`: the card is the tooltip list alone, one `title: value` row per entry
            // in list order, a repeated title kept.
            if let (Some((lat_field, lon_field)), Some(lat_title), Some(lon_title)) = (fields, &lat_title, &lon_title) {
                rows_described.push((lat_title.clone(), coordinate_text(lat_field)?));
                rows_described.push((lon_title.clone(), coordinate_text(lon_field)?));
            }
            if let Some(field) = r.size.as_deref() {
                rows_described.push((field_title(r, field)?, r.style.tooltip_format.paint_hover(&active_number_locale(), size_values[i])?));
            }
            if let Some(field) = color_field {
                rows_described.push((field_title(r, field)?, color_text(row, field)?));
            }
            for (field, kind) in others.iter().zip(&other_types) {
                rows_described.push((field_title(r, field)?, other_text(row, field, *kind)?));
            }
            let label = rows_described.into_iter().map(|(title, value)| format!("{title}: {value}")).collect::<Vec<_>>().join("; ");
            let href = if layered { None } else { href_of(payload, r, Some(row), color_field)? };
            let area = if r.size.is_some() { size_scale.area(size_domain, size_values[i]) } else { default_area };
            points.push(Point { at, area, value: r.size.is_some().then(|| size_values[i]), fill: fills[i].clone(), label, href, patch: patch_of(row)? });
            continue;
        }
        // Vega-Lite's description: each described channel, then the tooltip list.
        if let Some((lat_field, lon_field)) = fields {
            rows_described.push((lon_field.to_string(), coordinate_text(lon_field)?));
            rows_described.push((lat_field.to_string(), coordinate_text(lat_field)?));
        }
        if let (Some(field), Some(title)) = (color_field, &color_title) {
            rows_described.push((title.clone(), color_text(row, field)?));
        }
        if let Some(title) = &size_title {
            rows_described.push((title.clone(), fmt(size_values[i])?));
        }
        if let (Some((lat_field, lon_field)), Some(lat_title), Some(lon_title)) = (fields, &lat_title, &lon_title) {
            rows_described.push((lat_title.clone(), coordinate_text(lat_field)?));
            rows_described.push((lon_title.clone(), coordinate_text(lon_field)?));
        }
        if let (Some(field), Some(_)) = (r.size.as_deref(), &size_title) {
            rows_described.push((field_title(r, field)?, r.style.tooltip_format.paint_hover(&active_number_locale(), size_values[i])?));
        }
        if let Some(field) = color_field {
            rows_described.push((field_title(r, field)?, color_text(row, field)?));
        }
        for (field, kind) in others.iter().zip(&other_types) {
            rows_described.push((field_title(r, field)?, other_text(row, field, *kind)?));
        }
        let href = if layered { None } else { href_of(payload, r, Some(row), color_field)? };
        let area = if r.size.is_some() { size_scale.area(size_domain, size_values[i]) } else { default_area };
        points.push(Point { at, area, value: r.size.is_some().then(|| size_values[i]), fill: fills[i].clone(), label: describe(rows_described), href, patch: patch_of(row)? });
    }
    let fit_points = match fields {
        Some((lat_field, lon_field)) => all_rows
            .iter()
            .filter(|row| fits_projection(row, fields))
            .map(|row| (coordinate(row, lon_field), coordinate(row, lat_field)))
            .collect(),
        None => Vec::new(),
    };
    Ok(Marks { coloring, size_entries, points, fit_points })
}

/// A text cell in a hover card: Vega-Lite's description joins a list with spaces, while the card an affixed
/// size format writes concatenates it, which is `String(list)`.
fn list_text(cell: &Value, affixed: bool) -> String {
    if affixed { js_cell::string(cell) } else { js_cell::description(cell) }
}

/// A date in the card an affixed size format writes (`NativeTooltipAffixFeature`): `%b %-d, %Y`, where
/// the Vega-Lite description writes `%b %d, %Y`.
fn affixed_date_label(day: f64, aware: bool) -> Result<String, String> {
    let padded = ::bind::temporal::date_label(day, aware, true)?;
    let (head, year) = padded.rsplit_once(", ").ok_or_else(|| format!("point_map: date label {padded:?} has no year"))?;
    let (month, date) = head.rsplit_once(' ').ok_or_else(|| format!("point_map: date label {padded:?} has no day"))?;
    Ok(format!("{month} {}, {year}", date.trim_start_matches('0')))
}

/// Whether the projection fit sees the row. A null coordinate is projected as zero and a text that is no
/// number as `NaN`, but Vega-Lite leaves both out of the fit.
fn fits_projection(row: &Map<String, Value>, fields: Option<(&str, &str)>) -> bool {
    fields.is_some_and(|(lat_field, lon_field)| {
        [lat_field, lon_field].into_iter().all(|field| !row.get(field).is_some_and(Value::is_null) && !coordinate(row, field).is_nan())
    })
}

/// The circle's link: `link` with its `{{ color }}` placeholder, and any other `{{ name }}` that
/// is no channel, read from the row.
fn href_of(
    payload: &Payload,
    r: &Resolved,
    row: Option<&Map<String, Value>>,
    color_field: Option<&str>,
) -> Result<Option<String>, Diagnostic> {
    let Some(template) = r.link.as_deref() else { return Ok(None) };
    if row.is_none() {
        crate::href::refuse_row_columns(template, "a counted point")?;
    }
    let href = bind::links::expand_channels(template, |channel| {
        let value = match (channel, row, color_field) {
            ("color", Some(row), Some(field)) => row.get(field),
            (column, Some(row), _) if !::bind::links::MARK_CHANNELS.contains(&column) => {
                return bind::links::row_column(row, column)
            }
            _ => {
                return Err(Diagnostic::refused(format!(
                    "link template references channel '{{{{ {channel} }}}}' but chart has no '{channel}' encoding assigned"
                )))
            }
        };
        bind::links::js_string(value)
    })?;
    let href = match &payload.link_context {
        Some(ctx) => ctx.resolve(&href),
        None => href,
    };
    bind::links::checked_href(&href).map_err(|refusal| refusal.to_string())?;
    Ok(Some(href))
}

/// The color channel over `rows`, which hold only the cells Vega-Lite draws (`kind` types the field), and the
/// domain entry each row's fill is read from (`None` where the scale gives the cell none).
fn bind_color(
    payload: &Payload,
    r: &Resolved,
    rows: &[Map<String, Value>],
    field: &str,
    kind: VegaType,
) -> Result<(Coloring, Vec<Option<usize>>), Diagnostic> {
    let title = color_channel_title(field, &r.legend, &r.field_labels)?;
    // With no drawn value Vega's domain is empty and its ends are `NaN`.
    let extent = |values: &[f64]| {
        (values.iter().copied().reduce(f64::min).unwrap_or(f64::NAN), values.iter().copied().reduce(f64::max).unwrap_or(f64::NAN))
    };
    match kind {
        VegaType::Quantitative => {
            let values = rows.iter().map(|row| number(row, field, "color")).collect::<Result<Vec<_>, _>>()?;
            let (lo, hi) = extent(&values);
            Ok((Coloring::Gradient { scale: ContinuousColor::blues(lo, hi), title }, Vec::new()))
        }
        VegaType::Temporal => {
            let days: Vec<f64> = rows.iter().map(|row| row.get(field).and_then(date_cell_day).expect("filtered in bind_marks")).collect();
            let (lo, hi) = extent(&days);
            let aware = crate::families::heatmap::date_column_aware(&payload.schema.rows, rows, field)?;
            Ok((Coloring::Gradient { scale: ContinuousColor::dates(&d3rs::vega_schemes::BLUES, lo, hi, aware), title }, Vec::new()))
        }
        VegaType::Nominal | VegaType::Ordinal => {
            // Vega's domain holds the first cell of each distinct `String(cell)`, sorted; a scale finds a cell by
            // value, so a text `null` does not find the entry of a null.
            let mut domain: Vec<Value> = Vec::new();
            let mut keys: Vec<String> = Vec::new();
            for row in rows {
                let cell = row.get(field).ok_or_else(|| format!("point_map: a row lacks the color field {field:?}"))?;
                if cell.is_array() {
                    return Err(diagnostic::refuse!("a point map color value that is a list is not supported").into());
                }
                let key = js_cell::string(cell);
                if !keys.contains(&key) {
                    keys.push(key);
                    domain.push(cell.clone());
                }
            }
            js_cell::sort_domain(&mut domain)?;
            let labels: Vec<String> = domain.iter().map(js_cell::string).collect();
            let fills = if kind == VegaType::Ordinal {
                (0..labels.len())
                    .map(|i| d3rs::color::rgb_text(d3rs::color::quantize_sample(&d3rs::vega_schemes::BLUES, labels.len(), i)))
                    .collect()
            } else {
                let palette = payload.series_palette(&r.palette);
                // The board's slots apply only to a chart that carries its own palette.
                let scale = if r.palette.is_empty() { None } else { category_scale_for(&r.category_colors, field) };
                labels.iter().map(|v| series_color(v, &labels, &palette, scale, &::layout::pattern::PatternPlan::default()).map(::layout::pattern::Paint::into_color)).collect::<Result<Vec<_>, _>>()?
            };
            let slots = rows.iter().map(|row| domain.iter().position(|d| js_cell::same_value(d, &row[field]))).collect();
            Ok((Coloring::Categories { domain: labels, fills, title }, slots))
        }
    }
}

/// The circle at `area` (Vega's `size`), as Vega's `circle` symbol draws it.
fn circle_glyph(area: f64) -> PathData {
    crate::families::scatter_shape::glyph(d3rs::vega_symbol::VegaSymbol::Circle, crate::common::symbol_radius(area))
}

/// Fit the bound map to the frame: the plot rect, the basemap, the circles, the legends.
pub fn layout(bound: &Bound, frame: &ChartFrame, title: &FrameTitle, fonts: &FontBook) -> Result<Layout, Diagnostic> {
    let r = &bound.resolved;
    let fit = bound.fit;
    let legend_cfg = vega_default_legend(&r.legend, &r.canvas);
    // A gradient legend's labels sit Vega's `gradientLabelOffset` (2) off the bar, not a symbol legend's 4.
    let mut gradient_cfg = vega_default_legend(&r.legend, &r.canvas);
    gradient_cfg.label.padding = Some(2.0);
    let basemap = bound.basemap.as_ref().map(|features| {
        GeoJson::FeatureCollection(FeatureCollection {
            features: features
                .iter()
                .map(|f| match f {
                    GeoJson::Feature(feature) => feature.clone(),
                    _ => unreachable!("bind holds features only"),
                })
                .collect(),
        })
    });
    let point_data = GeoJson::FeatureCollection(FeatureCollection {
        features: bound
            .fit_points
            .iter()
            .map(|&(lon, lat)| Feature {
                id: None,
                bbox: None,
                properties: Value::Null,
                geometry: Some(Geometry::Point { coordinates: vec![lon, lat] }),
            })
            .collect(),
    });
    // Vega-Lite fits the layers in order: the basemap, then the points.
    let has_basemap = basemap.is_some();
    let fit_layers: Vec<GeoJson> = basemap.into_iter().chain((!bound.fit_points.is_empty()).then_some(point_data)).collect();
    let has_layers = !fit_layers.is_empty();
    let fitter = projection::Fitter::new(&r.geo_projection_type, r.geo_projection_params.as_ref(), fit_layers);

    let grad_id = format!("geo_grad-{}", contract::scoped_id(&r.id));
    let (folded_label, folded_entries);
    let symbol_entries: Vec<LegendEntry> = match &bound.coloring {
        Some(Coloring::Categories { domain, fills, .. }) => {
            let names: Vec<&str> = domain.iter().map(String::as_str).collect();
            let mut entries: Vec<LegendEntry> = legend_order(r.legend.values.as_deref(), &names, None)
                .into_iter()
                .map(|i| LegendEntry { label: &domain[i], fill: &fills[i], symbol: Some(LegendSymbol::FilledCircle), series_key: None, recede: None, action: None })
                .collect();
            if let Some((kept, label)) = fold_symbol_limit(entries.len(), VEGA_LEGEND_SYMBOL_LIMIT as usize) {
                folded_label = label;
                folded_entries = entries.split_off(kept);
                entries.push(LegendEntry { label: &folded_label, symbol: Some(LegendSymbol::Overflow(&folded_entries)), ..folded_entries[0] });
            }
            entries
        }
        _ => Vec::new(),
    };
    let symbol_legend_layout = match &bound.coloring {
        Some(Coloring::Categories { title, .. }) => Some(vega_legend(&symbol_entries, false, title, &legend_cfg, fonts)?),
        _ => None,
    };
    let baseline_key = match r.style.point_map.size_key.as_deref() {
        None => None,
        Some("baseline") => Some(baseline_key(bound.size_entries.as_ref().ok_or("point_map: `size_key: baseline` keys a `size:` field")?, &legend_cfg.label.font, fonts)?.fits(frame.avail_w())?),
        Some(other) => return Err(format!("point_map: unknown size_key {other:?} (resolver required)").into()),
    };
    let size_legend = bound
        .size_entries
        .as_ref()
        .filter(|_| baseline_key.is_none())
        .map(|s| -> Result<SizeLegend, String> {
            let label_ws = crate::families::legend::size_label_widths(&s.labels, &legend_cfg, fonts)?;
            let glyphs = s
                .areas
                .iter()
                .map(|&area| circle_glyph(area))
                .collect();
            let rows = SizeRows { labels: s.labels.clone(), glyphs, areas: s.areas.clone(), label_ws };
            let glyph = crate::families::scatter_shape::half_extents("circle", 1.0);
            SizeLegend::new(&s.title, rows, (SYMBOL_LABEL_OFFSET, false), glyph, r.style.point_map.size.r#type.footnote_inked(bound.secondary_color.as_deref())?, &legend_cfg, fonts)
        })
        .transpose()?;
    let gradient_at = |pw: f64, ph: f64| -> Result<Option<GradientAt>, String> {
        match &bound.coloring {
            Some(Coloring::Gradient { scale, .. }) => GradientAt::new(&gradient_cfg, None, scale, (pw, ph)).map(Some),
            _ => Ok(None),
        }
    };
    // The legends' boxes at plot size `(pw, ph)`, color first.
    let blocks_at = |pw: f64, ph: f64| -> Result<Vec<(f64, f64)>, String> {
        let mut blocks = Vec::new();
        if let Some(legend) = &symbol_legend_layout {
            blocks.push((legend.box_w, legend.box_h()));
        }
        if let (Some(at), Some(Coloring::Gradient { scale, title })) = (gradient_at(pw, ph)?, &bound.coloring) {
            let legend = at.legend(&gradient_cfg, scale, &grad_id, title, fonts)?;
            blocks.push((legend.box_width(at.length), legend.height(at.length)));
        }
        if let Some(legend) = &size_legend {
            blocks.push((legend.w, legend.h));
        }
        Ok(blocks)
    };

    let stroke_reach = if r.basemap_stroke.is_some() { 1.0 } else { 0.0 };
    let mut stack_xy = (0.0, 0.0);
    let mut failure: Option<Diagnostic> = None;
    let key_h = baseline_key.as_ref().map_or(0.0, |key| key.height);
    let mut ink = |pw: f64, ph: f64, b: &mut Bounds| -> Result<(), Diagnostic> {
        b.union(&Bounds::new(0.0, -key_h, 0.0, 0.0));
        if fit && has_basemap {
            let [[x0, y0], [x1, y1]] = fitter.layer_bounds((pw, ph))?;
            b.union(&Bounds::new(x0, y0, x1, y1).expand(stroke_reach));
        }
        let blocks = blocks_at(pw, ph)?;
        if !blocks.is_empty() {
            let (_, size) = stack_legends(&blocks, false);
            stack_xy = legend_origin(&legend_cfg.position, (0.0, pw), (0.0, ph), (pw, ph), size);
            if let Some(extent) = legend_fit_bounds(&legend_cfg.position, stack_xy, size) {
                b.union(&extent);
            }
        }
        Ok(())
    };
    let m = frame.fit(title, |pw, ph, b| {
        if failure.is_none() {
            failure = ink(pw, ph, b).err();
        }
    });
    if let Some(error) = failure {
        return Err(error);
    }
    let (plot_left, plot_top) = frame.origin(&m);
    let (plot_w, plot_h) = (m.plot_w, m.plot_h);
    // With nothing to fit (no basemap, no coordinates) no mark needs the projection.
    let fitted = if has_layers { Some(fitter.at((plot_w, plot_h))?) } else { None };
    let placed: Vec<[f64; 2]> = bound
        .points
        .iter()
        .map(|p| match p.at {
            // No coordinate fields: the mark sits at the view's center.
            None => Ok([plot_w / 2.0, plot_h / 2.0]),
            // A point the projection drops (`albersUsa` outside its insets) has no position, and Vega
            // draws that mark at the view's origin.
            // With every coordinate null nothing is fitted and Vega draws the mark at the origin too.
            Some((lon, lat)) => match fitted.as_ref().and_then(|f| f.forward([lon, lat])) {
                None => Ok([0.0, 0.0]),
                // Vega writes the position as `x || 0`: a `NaN` becomes 0, an infinity stays.
                Some(xy) => Ok(xy.map(|c| if c.is_nan() { 0.0 } else { c })),
            },
        })
        .collect::<Result<_, String>>()?;
    let basemap_paths: Vec<Option<PathData>> = match &bound.basemap {
        Some(features) => {
            let path = fitter.at((plot_w, plot_h))?.into_path((!fit).then_some((plot_w, plot_h)));
            features.iter().map(|f| path.path(f).map(|d| d.map(|d| scene_path(&d)))).collect::<Result<_, _>>()?
        }
        None => Vec::new(),
    };

    let safe = contract::scoped_id(&r.id);
    let layered = bound.basemap.is_some();
    let clip_ids = ["geo-clip-0", "geo-clip-1"].map(|id| format!("{id}-{safe}"));
    let group = |name: &str, kind: &str, clip: Option<&str>, role: &str, children: Vec<Node>| -> Result<Node, Diagnostic> {
        let mut attrs = Attrs::new().set("class", format!("mark-{kind} role-mark {name}"));
        if let Some(id) = clip {
            attrs = attrs.set("clip-path", format!("url(#{id})"));
        }
        let container = display_text::language::tr(&format!("aria.container_{kind}"), None, &[])?;
        Ok(Node::group(Role::Chrome, attrs.set("role", role).set("aria-roledescription", container), children))
    };

    let mut layers = Vec::new();
    if layered {
        let shapes = basemap_paths
            .iter()
            .enumerate()
            .filter_map(|(i, d)| d.as_ref().map(|d| (i, d)))
            .map(|(i, d)| {
                let fill = bound.basemap_tint.as_deref().or(r.basemap_fill.as_deref()).expect("checked in bind");
                let mut attrs = Attrs::new().set("fill", fill);
                if let Some(stroke) = &r.basemap_stroke {
                    attrs = attrs.set("stroke", stroke.as_str());
                }
                Node::path(Role::Mark { layer: 0, series: None, datum: Some(i) }, d.clone(), attrs).translate(0.0, 0.0)
            })
            .collect();
        // Vega-Lite clips a basemap whose projection the author placed.
        layers.push(group("layer_0_marks", "shape", (!fit).then_some(clip_ids[0].as_str()), "graphics-symbol", shapes)?);
    }
    let halo = r.style.point_mark.halo;
    // Ringed circles draw largest first, so a small one sits on top with its whole ring showing.
    let mut order: Vec<usize> = (0..bound.points.len()).collect();
    if halo.is_some() {
        order.sort_by(|&a, &b| bound.points[b].area.total_cmp(&bound.points[a].area));
    }
    let mut circles = Vec::new();
    let mut names = Vec::new();
    let named = r.style.point_map.named.unwrap_or(0);
    let mut ranked: Vec<usize> = (0..bound.points.len()).filter(|&i| bound.points[i].value.is_some()).collect();
    ranked.sort_by(|&a, &b| bound.points[b].area.total_cmp(&bound.points[a].area));
    if named > 0 && ranked.is_empty() {
        return Err("point_map: `named` names points by `size:`, and the map has none".into());
    }
    ranked.truncate(named);
    for i in order {
        let (p, xy) = (&bound.points[i], &placed[i]);
        // A pole projects to an infinite position, which Vega writes as `translate(x,Infinity)` and draws
        // nowhere; a coordinate cannot print it, so that circle is left out.
        if !xy.iter().all(|c| c.is_finite()) {
            continue;
        }
        let attrs = Attrs::new()
            .set("aria-label", p.label.as_str())
            .set("role", "graphics-symbol")
            .set("aria-roledescription", "circle");
        let patch = &p.patch;
        // A cell the color scale does not know gets no fill attribute.
        let ink = patch.color.as_ref().or(p.fill.as_ref());
        let attrs = if patch.filled == Some(false) {
            let interior = patch.fill.as_deref().ok_or("point_map: a conditional rule that unfills a point needs a fill")?;
            let attrs = attrs.set("fill", interior);
            match ink {
                Some(stroke) => attrs.set("stroke", stroke.as_str()),
                None => attrs,
            }
        } else {
            match ink {
                Some(fill) => attrs.set("fill", fill.as_str()),
                None => attrs,
            }
        };
        let attrs = attrs
            .num("stroke-width", patch.stroke_width.unwrap_or(2.0))
            .num("opacity", patch.opacity.unwrap_or(r.style.point_mark.opacity));
        let role = Role::Mark { layer: usize::from(layered), series: None, datum: Some(i) };
        let area = patch.size.unwrap_or(p.area);
        let glyph = match patch.shape.as_deref() {
            Some(symbol) => crate::families::scatter_shape::path(symbol, crate::common::symbol_radius(area))?,
            None => circle_glyph(area),
        };
        // The points draw under a clip of the plot, so a glyph wholly past it paints nothing; left in, one
        // far off the view widens the layer past what resvg draws (see `projection::CLIP_BLEED`).
        let stroke = patch.stroke_width.unwrap_or(2.0);
        let reach = glyph.bounds().map(|b| (b.x1 + xy[0] - stroke, b.y1 + xy[1] - stroke, b.x2 + xy[0] + stroke, b.y2 + xy[1] + stroke));
        if reach.is_some_and(|(x1, y1, x2, y2)| x2 < 0.0 || y2 < 0.0 || x1 > plot_w || y1 > plot_h) {
            continue;
        }
        if let Some(halo) = halo {
            let ring = Attrs::new().set("fill", r.canvas.as_str()).set("stroke", r.canvas.as_str()).num("stroke-width", 2.0 * halo).set("pointer-events", "none");
            circles.push(Node::path(Role::Chrome, glyph.clone(), ring).translate(xy[0], xy[1]));
        }
        let path = Node::path(role, glyph, attrs).translate(xy[0], xy[1]);
        circles.push(match &p.href {
            Some(url) => {
                let attrs = Attrs::new().set("href", url.as_str());
                let attrs = r.link_open.open_attr().map_or(attrs.clone(), |open| attrs.set("data-dbt-link-open", open));
                let attrs = r.link_open.target().map_or(attrs.clone(), |target| attrs.set("target", target));
                Node::new(Role::Chrome, attrs, Shape::Link(vec![path]))
            }
            _ => path,
        });
    }
    // Each named label sits right of its dot, else left; a spot past the card or on another dot or
    // label is taken. When neither side is free the label is dropped, as an auto value label is.
    let font = &legend_cfg.label.font;
    let size = font.size_or(11.0);
    let dot_at = |i: usize| (plot_left + placed[i][0], plot_top + placed[i][1], crate::common::symbol_radius(bound.points[i].patch.size.unwrap_or(bound.points[i].area)));
    let drawn: Vec<usize> = (0..bound.points.len()).filter(|&i| placed[i].iter().all(|c| c.is_finite())).collect();
    let mut taken: Vec<Bounds> = Vec::new();
    let named_points: Vec<usize> = ranked.iter().copied().filter(|i| drawn.contains(i)).collect();
    let mut dropped = 0;
    for &i in &named_points {
        let value = bound.points[i].value.expect("ranked points carry a value");
        let format = r.style.named_format.as_ref().ok_or("point_map: `named` labels values in `named_format` (resolver required)")?;
        let text = crate::common::format_mark_label(Some(format), value, r.style.named_is_house)?;
        let width = font.measure_weighted(fonts, &text, size)?;
        let (cx, cy, radius) = dot_at(i);
        let baseline = cy + size * 0.35;
        let spots = [(cx + radius + NAME_GAP, false), (cx - radius - NAME_GAP, true)].map(|(edge, to_the_left)| {
            let (x0, x1) = if to_the_left { (edge - width, edge) } else { (edge, edge + width) };
            (edge, to_the_left, Bounds::new(x0, baseline - size * 0.8, x1, baseline + size * 0.25))
        });
        let in_card = |b: &Bounds| b.x1 >= 0.0 && b.x2 <= frame.w;
        if !spots.iter().any(|(_, _, b)| in_card(b)) {
            return Err(diagnostic::refuse!("a named point's label past its card ({width:.0} px of {:.0}) is not supported", frame.w).into());
        }
        let on_a_dot = |b: &Bounds| {
            drawn.iter().filter(|&&j| j != i).any(|&j| {
                let (x, y, dot) = dot_at(j);
                (x - x.clamp(b.x1, b.x2)).hypot(y - y.clamp(b.y1, b.y2)) < dot + ::layout::plot::placement::LABEL_PAD
            })
        };
        let free = spots.iter().find(|(_, _, b)| in_card(b) && !on_a_dot(b) && taken.iter().all(|o| ::layout::plot::annotation::intersection(b, o) == 0.0));
        if let Some((edge, to_the_left, b)) = free {
            names.push(name_node((*edge, baseline), font, &text, *to_the_left));
            taken.push(b.expand(::layout::plot::placement::LABEL_GAP));
        } else {
            dropped += 1;
        }
    }
    ::layout::plot::placement::warn_value_labels_thinned(&r.id, dropped, named_points.len());
    let points_clip = &clip_ids[usize::from(layered)];
    layers.push(group(
        if layered { "layer_1_marks" } else { "marks" },
        "symbol",
        Some(points_clip),
        "graphics-object",
        circles,
    )?);
    let mut nodes = vec![Node::group(Role::Chrome, Attrs::new(), layers).translate(plot_left, plot_top)];
    nodes.extend(names);
    if let Some(key) = &baseline_key {
        nodes.extend(key.nodes((frame.pad.0, plot_top - key_h + key.height - KEY_GAP), r.style.single_series_fill.as_str(), &legend_cfg.label.font));
    }

    // Legends: color, then size, stacked a margin apart at the right.
    let blocks = blocks_at(plot_w, plot_h)?;
    let (offsets, _) = stack_legends(&blocks, false);
    let mut offsets = offsets.into_iter();
    let (leg_x, leg_y) = (plot_left + stack_xy.0, plot_top + stack_xy.1);
    match &bound.coloring {
        Some(Coloring::Categories { .. }) => {
            let legend = symbol_legend_layout.as_ref().expect("built with the categories");
            let off = offsets.next().expect("one block per legend");
            nodes.push(symbol_legend(&symbol_entries, legend, &legend_cfg, LegendSymbol::FilledCircle, leg_x, leg_y + off, false, r.canvas.as_str()));
        }
        Some(Coloring::Gradient { scale, title }) => {
            let at = gradient_at(plot_w, plot_h)?.expect("a gradient coloring");
            let legend = at.legend(&gradient_cfg, scale, &grad_id, title, fonts)?;
            let off = offsets.next().expect("one block per legend");
            nodes.extend(legend.nodes(leg_x, leg_y + off, at.length, r.canvas.as_str()));
        }
        None => {}
    }
    if let Some(legend) = &size_legend {
        let off = offsets.next().expect("one block per legend");
        let opacity = r.style.point_mark.opacity;
        let paint = if bound.coloring.is_some() {
            SizePaint::Black { opacity: r.style.point_mark.opacity }
        } else {
            SizePaint::Static { fill: &r.style.single_series_fill, opacity }
        };
        nodes.extend(legend.nodes(&legend_cfg, paint, leg_x, leg_y + off, r.canvas.as_str()));
    }

    let clip = |id: &String| {
        let area = Node::rect(Role::Chrome, (0.0, 0.0, plot_w, plot_h), Attrs::new());
        Node::new(Role::Chrome, Attrs::new().set("id", id.as_str()), Shape::ClipPath(vec![area]))
    };
    let mut defs = Vec::new();
    if layered && !fit {
        defs.push(clip(&clip_ids[0]));
    }
    defs.push(clip(points_clip));
    nodes.push(Node::new(Role::Chrome, Attrs::new(), Shape::Defs(defs)));

    let data_box = Rect { x: plot_left, y: plot_top, width: plot_w, height: plot_h };
    let cell = Rect { x: 0.0, y: 0.0, width: frame.view_w, height: frame.h };
    Ok(Layout { insets: cell.insets_of(&data_box), data_box, nodes, diagnostics: title.truncations(&r.id), title_pos: m.title_pos })
}

pub fn render(payload: &Payload, fonts: &FontBook) -> Result<String, Diagnostic> {
    let bound = bind(payload)?;
    let r = &bound.resolved;
    let frame = ChartFrame::of(payload, &r.background);
    let title = FrameTitle::new(
        r.title.as_deref(),
        r.subtitle.as_deref(),
        r.style.title_font.as_ref(),
        r.title_style.as_ref(),
        frame.avail_w(),
        fonts,
    )?;
    let laid = layout(&bound, &frame, &title, fonts)?;
    for diagnostic in laid.diagnostics {
        diagnostic::warn(diagnostic);
    }
    let mut svg = String::new();
    frame.open(&mut svg);
    svg.push_str(&print(&title.nodes(laid.title_pos, (laid.data_box.x, laid.data_box.y))));
    svg.push_str(&print(&laid.nodes));
    svg.push_str("</svg>");
    Ok(svg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn the_count_ladder_strides_with_the_domain_and_never_passes_it() {
        assert_eq!(count_ladder(3.0), vec![1.0, 2.0, 3.0]);
        assert_eq!(count_ladder(7.0), vec![2.0, 4.0, 6.0]);
        assert_eq!(count_ladder(11.0), vec![5.0, 10.0]);
        assert_eq!(count_ladder(40.0), vec![10.0, 20.0, 30.0, 40.0]);
        assert_eq!(count_ladder(60.0), vec![20.0, 40.0, 60.0]);
        assert_eq!(count_ladder(200.0), vec![50.0, 100.0, 150.0, 200.0]);
        assert_eq!(count_ladder(400.0), vec![100.0, 200.0, 300.0, 400.0]);
        assert_eq!(count_ladder(900.0), vec![200.0, 400.0, 600.0, 800.0]);
        assert_eq!(count_ladder(1700.0), vec![500.0, 1000.0, 1500.0]);
    }

    const DEFAULT_SCALE: SizeScale = SizeScale { range: (0.0, 1000.0), r#type: SizeScaleType::Linear };

    #[test]
    fn a_size_ladder_skips_the_zero_tick_and_groups_thousands() {
        let size_ladder = |max: f64, collapse: bool| size_ladder(DEFAULT_SCALE, (0.0, max), collapse);
        let (values, labels) = size_ladder(35.0, false).unwrap();
        assert_eq!(values, vec![5.0, 10.0, 15.0, 20.0, 25.0, 30.0, 35.0]);
        assert_eq!(labels.last().unwrap(), "35");
        let (_, labels) = size_ladder(4_500_000.0, false).unwrap();
        assert_eq!(labels, vec!["1,000,000", "2,000,000", "3,000,000", "4,000,000"]);
        let (_, labels) = size_ladder(1.0, false).unwrap();
        assert_eq!(labels, vec!["0.2", "0.4", "0.6", "0.8", "1.0"]);
        let (_, counts) = size_ladder(1200.0, true).unwrap();
        assert_eq!(counts, vec!["500", "1000"]);
    }

    #[test]
    fn area_is_proportional_to_the_value() {
        let area_of = |v: f64| DEFAULT_SCALE.area((0.0, 8.0), v);
        assert_eq!(area_of(0.0), 0.0);
        assert_eq!(area_of(4.0), 500.0);
        assert_eq!(area_of(8.0), 1000.0);
    }

    #[test]
    fn the_domain_is_zero_anchored_except_under_log() {
        let sqrt = SizeScale { range: (0.0, 1000.0), r#type: SizeScaleType::Sqrt };
        let log = SizeScale { range: (16.0, 1600.0), r#type: SizeScaleType::Log };
        assert_eq!(size_domain(DEFAULT_SCALE, &[3.0, 8.0], false), (0.0, 8.0));
        assert_eq!(size_domain(sqrt, &[3.0, 8.0], false), (0.0, 8.0));
        assert_eq!(size_domain(log, &[3.0, 8.0], false), (3.0, 8.0));
        assert_eq!(size_domain(log, &[3.0, 8.0], true), (1.0, 8.0));
    }

    #[test]
    fn a_range_that_starts_above_zero_keeps_the_zero_tick() {
        let raised = SizeScale { range: (9.0, 1000.0), r#type: SizeScaleType::Linear };
        let (values, _) = size_ladder(raised, (0.0, 35.0), false).unwrap();
        assert_eq!(values[0], 0.0);
        let (values, _) = size_ladder(DEFAULT_SCALE, (0.0, 35.0), false).unwrap();
        assert_eq!(values[0], 5.0);
    }

    #[test]
    fn a_zero_area_circle_is_an_empty_path() {
        assert_eq!(print::path_d(&circle_glyph(0.0)), "M0,0");
        assert_eq!(print::path_d(&circle_glyph(60.0)), "M3.87,0A3.87,3.87,0,1,1,-3.87,0A3.87,3.87,0,1,1,3.87,0");
    }

    #[test]
    fn a_description_lists_a_title_once_at_its_first_place() {
        let rows = vec![
            ("lat".to_string(), "1".to_string()),
            ("Size".to_string(), "5".to_string()),
            ("Latitude".to_string(), "1".to_string()),
            ("Size".to_string(), "5".to_string()),
        ];
        assert_eq!(describe(rows), "lat: 1; Size: 5; Latitude: 1");
    }

    #[test]
    fn the_albers_usa_boxes_include_their_edges_and_leave_unreadable_rows_undecided() {
        let inside = |lat: Value, lon: Value| in_albers_usa(&row(json!({"a": lat, "o": lon})), "a", "o");
        assert_eq!(inside(json!(24.0), json!(-125.0)), Some(true));
        assert_eq!(inside(json!(61.2), json!(-149.9)), Some(true));
        assert_eq!(inside(json!(21.3), json!(-157.8)), Some(true));
        assert_eq!(inside(json!(23.5), json!(-157.8)), Some(false));
        assert_eq!(inside(json!("40.7"), json!("-74")), None);
        assert_eq!(inside(json!(true), json!(false)), Some(false));
        assert_eq!(inside(Value::Null, json!(-74.0)), None);
        assert_eq!(inside(json!("north"), json!(-74.0)), None);
        assert_eq!(inside(json!([1]), json!(-74.0)), None);
    }

    #[test]
    fn only_a_readable_negative_size_is_negative() {
        let negative = |v: Value| has_negative_size(&row(json!({"s": v})), "s");
        assert!(negative(json!(-0.5)) && !negative(json!("-2")));
        assert!(!negative(json!(0)) && !negative(Value::Null) && !negative(json!("many")));
        assert!(!has_negative_size(&row(json!({})), "s"));
    }

    #[test]
    fn a_numeric_column_cell_prints_as_a_number_or_null() {
        assert_eq!(quantitative_text(Some(&json!(2.5))).unwrap(), "2.5");
        assert_eq!(quantitative_text(None).unwrap(), "null");
        assert_eq!(quantitative_text(Some(&Value::Null)).unwrap(), "null");
        assert_eq!(quantitative_text(Some(&json!("34.0"))).unwrap(), "34");
        assert_eq!(quantitative_text(Some(&json!("x"))).unwrap(), "NaN");
        assert_eq!(quantitative_text(Some(&json!([1]))).unwrap(), "1");
        assert_eq!(quantitative_text(Some(&json!([1, 2]))).unwrap(), "NaN");
    }
}

/// The gap between a named point's dot and its name, and between a baseline key and the map.
const NAME_GAP: f64 = 4.0;
const KEY_GAP: f64 = 8.0;
/// The space after a baseline key entry's label before the next circle.
const KEY_ENTRY_GAP: f64 = 16.0;

fn name_node(at: (f64, f64), font: &Font, body: &str, end_anchored: bool) -> Node {
    let attrs = Attrs::new()
        .vega("font-family", font.family_or("sans-serif"))
        .num("font-size", font.size_or(11.0))
        .set("font-weight", font.weight_str())
        .set("fill", font.color.as_deref().unwrap_or("#000"));
    let attrs = if end_anchored { attrs.set("text-anchor", "end") } else { attrs };
    Node::text(Role::Label, at, attrs, body)
}

/// The size key as open circles standing on one baseline: the smallest, middle and largest rungs
/// of the size ladder, each labeled to its right.
struct BaselineKey {
    entries: Vec<(f64, String, f64)>,
    width: f64,
    height: f64,
}

fn baseline_key(sizes: &SizeEntries, font: &Font, fonts: &FontBook) -> Result<BaselineKey, String> {
    let n = sizes.areas.len();
    if n == 0 {
        return Err("point_map: a baseline size key needs a size ladder".into());
    }
    let mut picks = vec![0, n / 2, n - 1];
    picks.dedup();
    let entries = picks
        .into_iter()
        .map(|i| Ok((crate::common::symbol_radius(sizes.areas[i]), sizes.labels[i].clone(), font.measure_weighted(fonts, &sizes.labels[i], font.size_or(11.0))?)))
        .collect::<Result<Vec<_>, String>>()?;
    let tallest = entries.iter().map(|(r, ..)| 2.0 * r).fold(font.size_or(11.0), f64::max);
    let width = entries.iter().map(|(r, _, w)| 2.0 * r + NAME_GAP + w).sum::<f64>() + KEY_ENTRY_GAP * (entries.len() - 1) as f64;
    Ok(BaselineKey { entries, width, height: tallest + KEY_GAP })
}

impl BaselineKey {
    /// Refuses a key wider than the `avail` px its card gives it.
    fn fits(self, avail: f64) -> Result<Self, String> {
        if self.width > avail {
            return Err(diagnostic::refuse!("a baseline size key wider than its card ({:.0} px of {avail:.0}) is not supported", self.width));
        }
        Ok(self)
    }

    /// The key with its baseline at `y` and its left edge at `x`: circles in `ink`, open.
    fn nodes(&self, (x, y): (f64, f64), ink: &str, font: &Font) -> Vec<Node> {
        let mut at = x;
        let mut nodes = Vec::new();
        for (r, label, w) in &self.entries {
            let ring = Attrs::new().set("fill", "none").set("stroke", ink).num("stroke-width", 1.0);
            nodes.push(Node::circle(Role::Legend, (at + r, y - r), *r, ring));
            nodes.push(name_node((at + 2.0 * r + NAME_GAP, y), font, label, false));
            at += 2.0 * r + NAME_GAP + w + KEY_ENTRY_GAP;
        }
        nodes
    }
}
