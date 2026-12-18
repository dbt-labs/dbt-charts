//! A point map's marks: its circles, the basemap under them and the legends its channels draw, over
//! the geo source the host sent (`RunResult.geo`). An inline source or anything else this slice does not model is refused by name.
//!
//! The engine hands Vega-Lite the circles of the rows it keeps: a negative `size`, and under `albersUsa` a
//! coordinate outside its three boxes, are dropped (and warned of, counted over the rows as they arrived), and
//! Vega-Lite's own invalid filter drops a row whose size or continuous color is no finite number from the marks,
//! though not from the projection fit. Cells are read as Vega reads them after `normalize_data_types`.
//!
//! The legends are Vega's own: its font family and title case alone come from the legend the family and chart tiers
//! patch, and an authored `legend.values` orders and narrows the color legend.

use crate::context::Context;
use std::collections::HashMap;

use board_model::board::Board;
use board_model::chart::projection::ProjectionChoice;
use board_model::chart::PointMapChart;
use board_model::facet::{Color, FontWeightValue};
use board_model::primitives::SizeScaleType;
use board_model::ids::ChartId;
use board_model::rule::Auto;
use board_model::style::font::{FontSlant, TextDecoration};
use board_model::style::legend::{LegendStyleBase};
use board_model::style::point_map::PointMapChartStyleConditional;
use diagnostic::{codes, diag, refuse, Diagnostic};
use indexmap::IndexMap;
use model_core::{Engine, Tri};
use serde_json::{json, Map, Value};

use d3rs::vega_symbol::VegaSymbol;
use crate::conditional::matching;
use crate::legend_position::Placement;
use crate::bound::{Basemap, CategoryExcess, Empty, EmptyCard, Failure, Family, GradientKey, Href, KeyRun, Look, MapKey, Point, PointMap, SizeFootnote, SizeKey, SizePaint, SizeScale, SymbolKey};
use crate::category_colors::{scale_for, series_colors, CategoryColorScale};
use crate::color_scale::{ContinuousColor, ScaleTarget};
use crate::derived::Placed;
use crate::formats::{column_format, AuthoredFormat, Formats, Kind, Tiers};
use crate::geo_join::{description, js_cell_string, js_number, normalized};
use crate::geo_source::{decode, GeoSource as Reader, Geometries};
use crate::kpi::declared_column_format;
use crate::legend::{fold_symbol_limit, legend_order, unresolved_warning, SYMBOL_LIMIT};
use crate::pie::field_display_text;
use crate::run::RunResult;
use crate::temporal::{infer_vega_type, VegaType};

/// (min_lat, min_lon, max_lat, max_lon) of `albersUsa`'s three regions: the boxes the engine filters rows with,
/// an approximation of the projection's own insets that this port keeps so output matches.
const ALBERS_USA_REGIONS: [(f64, f64, f64, f64); 3] = [(24.0, -125.0, 50.0, -66.0), (51.0, -180.0, 72.0, -130.0), (18.0, -162.0, 23.0, -154.0)];
/// The tooltip list's length cap (`build_point_tooltip_fields`).
const MAX_TOOLTIP_FIELDS: usize = 6;
/// The title Vega-Lite gives a count aggregate that names none, and the engine's own (`COUNT_TITLE`).
const COUNT_TITLE: &str = "#";
const COUNT_OF_RECORDS: &str = "Count of Records";
/// Vega's default `labelOffset`: a symbol's cell to its label; a color bar's labels sit 2 off it.
const SYMBOL_LABEL_OFFSET: f64 = 4.0;
const GRADIENT_LABEL_OFFSET: f64 = 2.0;

/// A chart field, style or board fact that changes what the map says and is not modeled.
fn unmodeled(what: &str) -> Diagnostic {
    Diagnostic::refused(refuse!("a point map with {what} is not supported"))
}

/// A point map's `conditional`, checked and its aggregates computed as the engine's resolve does. A collapsed circle
/// stands for many rows, so no row's rule can restyle it.
fn check_conditional(id: &ChartId, chart: &PointMapChart, run: &RunResult, conditional: &IndexMap<String, Vec<PointMapChartStyleConditional>>) -> Result<IndexMap<String, Vec<PointMapChartStyleConditional>>, Diagnostic> {
    let properties = |rule: &PointMapChartStyleConditional| match rule.marks.point.as_ref().map(|ringed| &ringed.point) {
        Some(point) => vec![
            ("color", point.color.is_some()),
            ("fill", point.fill.is_some()),
            ("filled", point.filled.is_some()),
            ("size", point.size.is_some()),
            ("shape", point.shape.is_some()),
            ("opacity", point.opacity.is_some()),
            ("stroke_width", point.stroke_width.is_some()),
        ],
        None => Vec::new(),
    };
    crate::conditional::check_mark_rules(id, chart.map.shared.base.query.as_ref(), run, conditional, |rule| &mut rule.predicate, properties, unmodeled)
}

/// The paint, area and look of the circle drawn for `row`: what the rules it matches set over the circle's own `ink`,
/// `area` and the point `mark`. An unfilled circle moves its ink to the ring and fills the interior.
fn restyle(conditional: &IndexMap<String, Vec<PointMapChartStyleConditional>>, row: &Map<String, Value>, ink: Option<String>, area: f64, mark: &Mark) -> Result<(Option<String>, f64, Look), Diagnostic> {
    let mut look = Look::plain(mark.opacity);
    let (mut color, mut interior, mut filled, mut size, mut width) = (None, None, None, None, None);
    for (column, rules) in conditional {
        for rule in matching(rules, |rule| &rule.predicate, column, row.get(column), "point_map")? {
            let Some(point) = rule.marks.point.as_ref().map(|ringed| &ringed.point) else { continue };
            color = point.color.as_ref().map(|c| c.as_str().to_string()).or(color);
            interior = point.fill.as_ref().map(|c| c.as_str().to_string()).or(interior);
            filled = point.filled.or(filled);
            size = point.size.or(size);
            if let Some(shape) = point.shape {
                look.shape = VegaSymbol::from_name(shape.as_str()).ok_or_else(|| diag::err_internal(format!("the point shape {:?} is no Vega symbol", shape.as_str())))?;
            }
            look.opacity = point.opacity.unwrap_or(look.opacity);
            width = point.stroke_width.or(width);
        }
    }
    let ink = color.or(ink);
    let filled = filled.unwrap_or(mark.filled);
    if let Some(width) = width.or((!filled).then_some(mark.stroke_width)) {
        look.stroke_width = width;
    }
    let paint = if filled {
        ink
    } else {
        let Some(interior) = interior.or_else(|| (!mark.filled).then(|| mark.interior.clone())) else { return Err(diag::err_geo_option_conflict("point_map: a conditional rule that sets `filled: false` needs a `fill` for the point's interior")) };
        look.stroke = ink;
        Some(interior)
    };
    Ok((paint, size.unwrap_or(area), look))
}

/// `ERR-GEO-PROJECTION-REQUIRED`: a map names no projection and has no source to take one from; the engine's compile raises it for the chart.
pub(crate) fn projection_required(id: &ChartId, chart_type: &str, placed: &Placed) -> Failure {
    let maps_docs_url = format!("{}/charts/maps/", crate::failed::DEFAULT_DOCS_SITE);
    let diagnostic = diag::err_geo_projection_required(placed.public_id, chart_type, format!("charts.{}.projection", placed.public_id), maps_docs_url).with_sink_param("chart_id", placed.public_id.into());
    Failure { chart: id.clone(), diagnostic, table: None }
}

/// Binds `chart` at the placement `placed`.
pub fn bind_point_map(id: &ChartId, chart: &PointMapChart, board: &Board, run: &RunResult, placed: &Placed, scales: &[CategoryColorScale]) -> Result<Result<Family, Failure>, Diagnostic> {
    let context = placed.context;
    let style = &placed.style.charts.point_map;
    let geo = &chart.map;
    // A collapsed circle stands for many rows, so no single row's rule can restyle it: the engine's resolve raises.
    if chart.collapse && !style.conditional.is_empty() {
        let diagnostic = Diagnostic::raised_by_resolve("ValueError: style.conditional cannot be combined with collapse: a collapsed mark stands for many rows, so no single row decides its style").with_sink_param("chart_id", placed.public_id.into());
        return Ok(Err(Failure { chart: id.clone(), diagnostic, table: None }));
    }
    let conditional = check_conditional(id, chart, run, &style.conditional)?;
    if let Some(failure) = crate::geoshape::unknown_field_labels(id, geo, run, placed)? {
        return Ok(Err(failure));
    }
    let query = crate::hoisted(geo.shared.base.query.as_ref())?;
    let dataset = run.rows_of(query, id)?;
    let raw = dataset.rows.as_slice();

    // The background layer: `geo_source`, which the host sent under that name.
    let source = geo.geo_source.as_deref();
    let input = source
        .map(|name| {
            run.geo
                .get(name)
                .ok_or_else(|| diag::err_internal(format!("the host sent no geo source {name:?} for the point map")))
        })
        .transpose()?;
    let projection = match (&geo.projection, input) {
        (Some(projection), _) => projection.clone(),
        (None, Some(input)) => match input.registry_projection() {
            Ok(Some(projection)) => projection,
            // A registered projection the grammar rejects reads as none, as the engine's resolve read it.
            Ok(None) | Err(_) => return Ok(Err(projection_required(id, "point_map", placed))),
        },
        (None, None) => return Ok(Err(projection_required(id, "point_map", placed))),
    };
    let projection_type = match &projection {
        ProjectionChoice::Name(name) => name.as_str(),
        ProjectionChoice::Block(block) => block.r#type.ok_or_else(|| diag::err_internal("a projection block names its type"))?.as_str(),
    };

    let canvas = placed.canvas(&style.geo.base.background.clone().map_or(Tri::Unset, Tri::Value), placed.scope())?;
    let background = style.geo.base.background.as_ref().map_or(placed.style.charts.background.as_str(), |c| c.as_str()).to_string();
    let title = placed.chart_text(context, id, geo.shared.title.as_ref(), run)?;
    let subtitle = placed.chart_text(context, id, geo.shared.subtitle.as_ref(), run)?;
    let tints = match style.tints.as_ref().map(|tints| crate::geoshape::tint_pattern(id, run, placed, query, tints, (chart.size.as_ref().map(|size| size.as_str()), "size", false), &canvas)).transpose() {
        Ok(tints) => tints,
        Err(error) if crate::pattern::is_raised(&error) => return Ok(Err(Failure { chart: id.clone(), diagnostic: error.with_sink_param("chart_id", placed.public_id.into()), table: None })),
        Err(error) => return Err(error),
    };
    let (halo, named) = (style.marks.point.halo, style.named.unwrap_or(0) as usize);
    let baseline_key = style.size_key.is_some().then(|| single_series_fill(placed)).transpose()?;
    let key_visible = placed.key_visible()?;
    // `no_results::nothing_to_plot`: a query with no row draws the card's "No results" in place of the map.
    if raw.is_empty() {
        let empty = EmptyCard { empty: Empty { filters: run.empty_filters_line(placed.public_id) }, headline: placed.style.charts.key.legend.base.label.element.font.clone() };
        return Ok(Ok(Family::PointMap(Box::new(PointMap {
            canvas,
            background,
            title,
            subtitle,
            projection,
            basemap: None,
            fit_points: Vec::new(),
            points: Vec::new(),
            opacity: 1.0,
            link_open: board_model::primitives::LinkOpen::Page,
            color_key: None,
            size_key: None,
            baseline_key,
            key_visible,
            halo,
            named,
            named_asked: placed.asks_labels,
            tints,
            diagnostics: Vec::new(),
            magnitude_colored: false,
            empty: Some(empty),
            no_marks: None,
            excess_categories: None,
        }))));
    }

    // Lat/lon: authored, else the first of the common names the data holds.
    let candidate = |authored: Option<&str>, names: &[&'static str]| {
        authored.map(str::to_string).or_else(|| raw.first().and_then(|row| names.iter().find(|name| row.contains_key(**name)).map(|name| name.to_string())))
    };
    let lat_field = candidate(chart.latitude.as_ref().map(|c| c.as_str()), &["latitude", "lat", "Latitude", "Lat", "y"]);
    let lon_field = candidate(chart.longitude.as_ref().map(|c| c.as_str()), &["longitude", "lng", "lon", "Longitude", "Lng", "Lon", "x"]);
    let size_field = chart.size.as_ref().map(|c| c.as_str());
    // A point map with neither leaves its marks at the view's center; with one Vega's projection reads a field the rows lack.
    let mut no_marks = None;
    let fields = match (lat_field.as_deref(), lon_field.as_deref()) {
        (Some(lat), Some(lon)) => Some((lat, lon)),
        (None, None) => None,
        // The engine draws no mark: the card's width, known at layout, completes `ERR-CHART-PAINTED-NO-MARKS`.
        _ if size_field.is_none() => {
            no_marks = Some(raw.len());
            None
        }
        _ => return Err(diag::err_geo_option_conflict("point_map: `size:` needs both `latitude:` and `longitude:`, and the map has only one")),
    };

    // `refuse_text_measures`: a `size` column declared as text is the chart's error at render.
    if let Some(field) = size_field {
        if matches!(dataset.schema.get(field).map_err(Diagnostic::refused)?, column_types::ColumnType::String) {
            let diagnostic = diag::err_chart_measure_is_text(field).with_sink_param("source_path", json!(format!("charts.{}", placed.public_id))).with_sink_param("chart_id", json!(placed.public_id));
            return Ok(Err(Failure { chart: id.clone(), diagnostic, table: None }));
        }
    }
    if let (Some(field), SizeScaleType::Log) = (size_field, style.size.r#type) {
        let sizes: Vec<f64> = raw.iter().filter_map(|row| row.get(field).and_then(py_float)).collect();
        if let Err(diagnostic) = crate::plot::domain::require_positive_size(placed.public_id, field, &sizes) {
            return Ok(Err(Failure { chart: id.clone(), diagnostic: diagnostic.with_sink_param("chart_id", json!(placed.public_id)), table: None }));
        }
    }
    let mut diagnostics = Vec::new();
    let public = placed.public_id;
    if let Some((lat_field, lon_field)) = fields.filter(|_| projection_type == "albersUsa") {
        let out = raw.iter().filter(|row| in_albers_usa(row, lat_field, lon_field) == Some(false)).count();
        if out > 0 {
            diagnostics.push(Diagnostic::new(
                &codes::WARN_POINT_MAP_OUT_OF_PROJECTION,
                [("chart_id", json!(public)), ("dropped_count", json!(out)), ("projection", json!(projection_type)), ("total_count", json!(raw.len()))],
            ));
        }
    }
    if let Some(size_field) = size_field {
        let negative = raw.iter().filter(|row| has_negative_size(row, size_field)).count();
        if negative > 0 {
            diagnostics.push(Diagnostic::new(
                &codes::WARN_POINT_MAP_NEGATIVE_SIZE_VALUES,
                [("chart_id", json!(public)), ("dropped_count", json!(negative)), ("size_field", json!(size_field)), ("total_count", json!(raw.len()))],
            ));
        }
    }
    let bounded = fields.filter(|_| projection_type == "albersUsa");
    let all_rows: Vec<Map<String, Value>> = raw
        .iter()
        .filter(|row| bounded.is_none_or(|(lat_field, lon_field)| in_albers_usa(row, lat_field, lon_field) != Some(false)))
        .filter(|row| size_field.is_none_or(|field| !has_negative_size(row, field)))
        .map(normalized)
        .collect();

    let basemap = match input {
        Some(input) => {
            let reader = Reader { role: "basemap", name: &input.source_name, url: &input.url, format_type: &input.format_type, feature: input.feature.as_deref(), property: input.property.as_deref() };
            let documents = Geometries::from([(input.url.clone(), input.document.clone())]);
            let features = decode(&reader, &documents)?;
            let fill = style.basemap.fill.as_str().to_string();
            let stroke = style.basemap.stroke.as_ref().map(|stroke| stroke.as_str().to_string());
            Some(Basemap { features, fill, stroke })
        }
        None => None,
    };
    let layered = basemap.is_some();

    // An unlayered map's circles carry the chart's link; a basemap drops it, never reading it.
    let link = crate::links::chart_link(geo.shared.base.link.as_ref(), crate::links::automatic(run, public), board)?.filter(|_| !layered);
    // Only a query yields a row, and a chart with no row returned above.
    let query = query.ok_or_else(|| diag::err_internal(format!("chart {id} bound a row with no query")))?;
    let named_format = match (named, size_field) {
        (1.., Some(size)) => Some(crate::geoshape::datum_label_format(board, Some(query), placed, size, raw)?),
        _ => None,
    };
    let color_field = geo.color.as_ref().map(|c| c.as_str()).filter(|f| !f.is_empty());
    let magnitude_colored = crate::channels::magnitude_colored(placed.chart, placed.own, dataset, color_field)?;
    let marks = Marks { board, run, placed, scales, query, schema: &dataset.schema, fields, size_field, collapse: chart.collapse, conditional: &conditional, labels: &geo.labels.field_labels, color_field, albers: projection_type == "albersUsa", named: (named, named_format), link, raw };
    let Drawn { points, fit_points, color_key, size_key, excess_categories, legend_warning } = marks.bind(context, &all_rows)?;
    diagnostics.extend(legend_warning);
    // `named` names points by their `size:`, and a map with none has nothing to rank; a `size_key` keys that field's scale.
    if named > 0 && points.iter().all(|point| point.name.is_none()) {
        return Err(diag::err_geo_option_conflict("point_map: `named` names points by `size:`, and the map has none"));
    }
    if baseline_key.is_some() && size_key.is_none() {
        return Err(diag::err_geo_option_conflict("point_map: `size_key: baseline` keys a `size:` field, and the map has none"));
    }

    if tints.is_some() && basemap.is_none() {
        return Err(diag::err_geo_option_conflict("point_map: `tints` color the basemap, and the map has none"));
    }
    let link_open = link.map_or(board_model::primitives::LinkOpen::Page, |(_, open)| open);
    Ok(Ok(Family::PointMap(Box::new(PointMap {
        canvas,
        background,
        title,
        subtitle,
        projection,
        basemap,
        fit_points,
        points,
        opacity: point_style(placed)?.opacity,
        link_open,
        color_key,
        size_key,
        baseline_key,
        key_visible,
        halo,
        named,
        named_asked: placed.asks_labels,
        tints,
        diagnostics,
        magnitude_colored,
        empty: None,
        no_marks,
        excess_categories,
    }))))
}

/// Whether a scale keyed by `a` finds `b`: the same kind of value and equal (a text `7` is not a number 7).
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (a, b) => a == b,
    }
}

/// The operand of a relational comparison after `ToPrimitive`: a list is its string.
fn primitive(cell: &Value) -> Result<Value, Diagnostic> {
    if cell.is_array() { js_cell_string(cell).map(Value::String) } else { Ok(cell.clone()) }
}

/// JavaScript's `a < b` for primitives: two strings compare by UTF-16 code unit, anything else as numbers.
fn less(a: &Value, b: &Value) -> Result<bool, Diagnostic> {
    match (a, b) {
        (Value::String(a), Value::String(b)) => Ok(a.encode_utf16().lt(b.encode_utf16())),
        (a, b) => Ok(js_number(Some(a))? < js_number(Some(b))?),
    }
}

/// vega-util's `ascending`: a null sorts first, and two values JavaScript cannot order (a text against a number it does
/// not read as) are equal.
fn ascending(u: &Value, v: &Value) -> Result<i8, Diagnostic> {
    let (u, v) = (primitive(u)?, primitive(v)?);
    Ok(if (less(&u, &v)? || u.is_null()) && !v.is_null() {
        -1
    } else if (less(&v, &u)? || v.is_null()) && !u.is_null() {
        1
    } else {
        0
    })
}

/// `domain` in the order Vega's `sort: true` leaves it. `Array.prototype.sort` is V8's TimSort, and on values `ascending` does not order
/// consistently (text beside numbers) the order is the algorithm's, so it is replayed.
fn sort_domain(domain: &mut [Value]) -> Result<(), Diagnostic> {
    crate::v8_sort::sort(domain, &mut ascending)
}

/// The point mark: the area of a circle where no `size:` channel scales it, and the look every circle draws with before a
/// rule restyles it. An unfilled circle is a ring of `stroke_width` over `interior`; an `auto` width draws no ring, as
/// scatter's does.
struct Mark {
    area: f64,
    opacity: f64,
    stroke_width: f64,
    filled: bool,
    interior: String,
}

/// The point mark. An `auto` size is the theme leaving the point mark unsized.
fn point_style(placed: &Placed) -> Result<Mark, Diagnostic> {
    let point = &placed.style.charts.point_map.marks.point.point;
    match point.size {
        Engine::Value(area) => Ok(Mark {
            area,
            opacity: point.opacity,
            stroke_width: crate::families::cartesian::ring_width(&point.stroke_width),
            filled: point.filled,
            interior: point.fill.as_str().to_string(),
        }),
        Engine::Rule(_) => Err(diag::err_geo_option_conflict("point_map: the point mark's `size` is `auto` and the map has no `size:` channel to scale it, so set a number under `style.charts.point_map.marks.point.size` or add `size:`")),
    }
}

/// The single-series fill for a geo chart: the point mark's own color, else the first stop of the board's
/// single-series palette (a geo family takes no rhythm slot).
fn single_series_fill(placed: &Placed) -> Result<String, Diagnostic> {
    if let Engine::Value(color) = &placed.style.charts.point_map.marks.point.point.color {
        return Ok(color.as_str().to_string());
    }
    let categorical = placed.scope().charts.color.categorical.as_ref().ok_or_else(|| diag::err_internal("the total style holds `charts.color.categorical`"))?;
    match &categorical.single_series_palette {
        board_model::primitives::PaletteChoice::Colors(colors) | board_model::primitives::PaletteChoice::Grayed(colors, _) => colors.first().map(|c| c.as_str().to_string()).ok_or_else(|| diag::err_internal("the board's single-series palette is empty")),
        board_model::primitives::PaletteChoice::Name(name) => Err(diag::err_internal(format!("a palette name {name:?} reaches bind unresolved"))),
    }
}

/// The legend the point map's tiers leave: `charts.key.legend` with the family's and the chart's patch walked over it, each
/// `extends` font expanded first, as the engine's `merge_legend` resolves it. Only its font family and title case reach
/// what the map draws.
fn themed_legend(placed: &Placed) -> Result<LegendStyleBase, Diagnostic> {
    Ok(placed.legend()?.base)
}

/// Vega's own legend faces over the theme's font family: `charts.key.legend` with every leaf the engine's `vega_default_legend`
/// replaces (10 px black labels, 11 px bold black title, no symbol limit, no authored values) and the label offset.
fn vega_faces(placed: &Placed, label_offset: f64) -> Result<LegendStyleBase, Diagnostic> {
    let themed = themed_legend(placed)?;
    let mut base = placed.style.charts.key.legend.base.clone();
    base.label.element.font.family = themed.label.element.font.family;
    base.title.element.font.family = themed.title.element.font.family;
    base.direction = Engine::Rule(Auto::Auto);
    base.columns = 0;
    base.limit = None;
    base.values = None;
    base.symbol.shape = Engine::Rule(Auto::Auto);
    base.symbol.fill = Engine::Rule(Auto::Auto);
    base.title.visible = Engine::Rule(Auto::Auto);
    base.label.max_width = None;
    base.label.element.padding = label_offset;
    let ink = Color::try_from("#000").map_err(diag::err_internal)?;
    for (element, size, weight) in [(&mut base.label.element, 10.0, 400.0), (&mut base.title.element, 11.0, 700.0)] {
        element.font.color = ink.clone();
        element.font.size = size;
        element.font.weight = FontWeightValue::Number(weight);
        element.font.style = FontSlant::Normal;
        element.font.decoration = TextDecoration::None;
    }
    Ok(base)
}

/// `row_in_projection`: `None` where either coordinate is missing or unreadable.
fn in_albers_usa(row: &Map<String, Value>, lat_field: &str, lon_field: &str) -> Option<bool> {
    let lat = py_float(row.get(lat_field)?)?;
    let lon = py_float(row.get(lon_field)?)?;
    Some(ALBERS_USA_REGIONS.iter().any(|&(lat0, lon0, lat1, lon1)| lat0 <= lat && lat <= lat1 && lon0 <= lon && lon <= lon1))
}

/// A cell as a number; text is none, however it reads.
fn py_float(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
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
        Some(Value::String(s)) => crate::rows::js_string_to_number(s).filter(|n| n.is_finite()),
        _ => None,
    }
}

/// A cell `valid_number` kept.
fn kept(row: &Map<String, Value>, field: &str) -> Result<f64, Diagnostic> {
    valid_number(row.get(field)).ok_or_else(|| diag::err_internal(format!("the row's {field:?} was kept by the invalid filter")))
}

fn kept_day(row: &Map<String, Value>, field: &str) -> Result<f64, Diagnostic> {
    row.get(field).and_then(crate::temporal::date_cell_day).ok_or_else(|| diag::err_internal(format!("the row's {field:?} was kept by the invalid filter")))
}

/// A coordinate as the projection reads the cell: JavaScript's `+cell`, so a null is the equator or the prime meridian.
fn coordinate(row: &Map<String, Value>, field: &str) -> Result<f64, Diagnostic> {
    js_number(row.get(field))
}

/// The text Vega-Lite's description gives a quantitative cell (`format(x, "")`; a missing one is `null`).
fn quantitative_text(context: &Context, value: Option<&Value>) -> Result<String, Diagnostic> {
    let number = match value {
        None | Some(Value::Null) => return Ok("null".into()),
        Some(cell) => js_number(Some(cell))?,
    };
    crate::formats::locale::d3_format(&context.number_locale, "", number).map_err(diag::err_internal)
}

/// Whether the projection fit sees the row. A null coordinate is projected as zero and a text that is no number as `NaN`,
/// but Vega-Lite leaves both out of the fit.
fn fits_projection(row: &Map<String, Value>, fields: Option<(&str, &str)>) -> Result<bool, Diagnostic> {
    let Some((lat_field, lon_field)) = fields else { return Ok(false) };
    for field in [lat_field, lon_field] {
        if row.get(field).is_some_and(Value::is_null) || coordinate(row, field)?.is_nan() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Vega-Lite's description of a mark: `title: value` rows in order, a title already described skipped.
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

/// The legend ladder of a count: Vega-Lite's `sequence` at a stride that grows with the domain.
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

/// The legend of a size scale: the ticks over its domain that draw a circle, with their text.
fn size_ladder(context: &Context, scale: &SizeScale, collapse: bool) -> Result<(Vec<f64>, Vec<String>), Diagnostic> {
    let format = |spec: &str, v: f64| crate::formats::locale::d3_format(&context.number_locale, spec, v).map_err(diag::err_internal);
    if collapse {
        let values = count_ladder(scale.domain.1);
        let labels = values.iter().map(|&v| format("d", v)).collect::<Result<_, _>>()?;
        return Ok((values, labels));
    }
    // A tick that would draw a circle of no area is left out, unless a zero domain gives every value the middle of the range.
    let (ticks, spec) = crate::bound::size_ticks(scale.domain);
    let values: Vec<f64> = ticks.into_iter().filter(|&v| scale.area(v) > 0.0).collect();
    let labels = values.iter().map(|&v| format(&spec, v)).collect::<Result<_, _>>()?;
    Ok((values, labels))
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

/// How the color channel paints the circles.
enum Coloring {
    Categories { fills: Vec<String>, slots: Vec<Option<usize>> },
    Gradient { scale: ContinuousColor },
}

struct Drawn {
    excess_categories: Option<CategoryExcess>,
    points: Vec<Point>,
    fit_points: Vec<(f64, f64)>,
    color_key: Option<MapKey>,
    size_key: Option<SizeKey>,
    legend_warning: Option<Diagnostic>,
}

/// What the rows of one point map read.
struct Marks<'a> {
    board: &'a Board,
    run: &'a RunResult,
    placed: &'a Placed<'a>,
    scales: &'a [CategoryColorScale],
    query: &'a board_model::ids::QueryId,
    schema: &'a column_types::ColumnTypes,
    fields: Option<(&'a str, &'a str)>,
    size_field: Option<&'a str>,
    collapse: bool,
    conditional: &'a IndexMap<String, Vec<PointMapChartStyleConditional>>,
    labels: &'a IndexMap<String, String>,
    color_field: Option<&'a str>,
    albers: bool,
    /// How many of the largest circles name their size, and the format that prints it (`named_format`: none without a `size:`).
    named: (usize, Option<crate::formats::ResolvedFormat>),
    link: Option<(&'a str, board_model::primitives::LinkOpen)>,
    /// Every row the query returned, as the engine's warning detectors read them.
    raw: &'a [Map<String, Value>],
}

impl Marks<'_> {
    /// The circles of the rows the engine draws and the legends' content.
    fn bind(&self, context: &Context, all_rows: &[Map<String, Value>]) -> Result<Drawn, Diagnostic> {
        let (placed, fields, size_field, color_field) = (self.placed, self.fields, self.size_field, self.color_field);
        let themed = themed_legend(placed)?;
        let case = themed.title.element.font.case.as_str();
        let labels = self.labels;
        let channel_title = |field: &str| field_display_text(field, labels, case);
        let palette = crate::geoshape::palette(placed.style)?;
        // An authored gradient paints the channel as a continuous scale whatever its type; a text column is refused, as scatter's is.
        let authored_gradient = crate::channels::style_gradient(placed.chart, placed.own).is_some();
        let color_type = color_field
            .map(|field| {
                if authored_gradient {
                    crate::column_kind::field_channel(self.schema, all_rows, field, crate::column_kind::Role::Measure)?;
                    Ok(VegaType::Quantitative)
                } else if scale_for(self.scales, field, &palette).is_some() {
                    Ok(VegaType::Nominal)
                } else {
                    infer_vega_type(self.schema, all_rows, field).map_err(diag::err_internal)
                }
            })
            .transpose()?;
        // Vega-Lite filters a row whose size, or continuous color, is not a finite number before it draws or scales anything.
        let rows: Vec<&Map<String, Value>> = all_rows
            .iter()
            .filter(|row| size_field.is_none_or(|field| valid_number(row.get(field)).is_some()))
            .filter(|row| match (color_field, color_type) {
                (Some(field), Some(VegaType::Quantitative)) => valid_number(row.get(field)).is_some(),
                (Some(field), Some(VegaType::Temporal)) => row.get(field).and_then(crate::temporal::date_cell_day).is_some(),
                _ => true,
            })
            .collect();
        let coords: Vec<Option<(f64, f64)>> = match fields {
            Some((lat_field, lon_field)) => rows.iter().map(|row| Ok(Some((coordinate(row, lon_field)?, coordinate(row, lat_field)?)))).collect::<Result<_, Diagnostic>>()?,
            None => vec![None; rows.len()],
        };

        let mut groups: Vec<Group> = Vec::new();
        if self.collapse {
            let mut index: HashMap<String, usize> = HashMap::new();
            let cell_text = |cell: Option<&Value>| cell.map_or_else(|| Ok("undefined".to_string()), js_cell_string);
            for (row, at) in rows.iter().zip(&coords) {
                // Vega groups by the projected position and the two cells (`x|y|lat|lon`, each as `String(cell)`), so `40.7`
                // and the text `"40.7"` are one group. A null and the text `null` are one only where the projection drops both.
                let key = match fields {
                    None => String::new(),
                    Some((lat_field, lon_field)) => {
                        let position = match (self.albers, at) {
                            (false, Some((lon, lat))) => format!("{:?}|{:?}", f64::to_bits(*lon + 0.0), f64::to_bits(if lat.is_nan() { f64::NAN } else { *lat + 0.0 })),
                            _ => String::new(),
                        };
                        format!("{}|{}|{position}", cell_text(row.get(lon_field))?, cell_text(row.get(lat_field))?)
                    }
                };
                match index.get(&key) {
                    Some(&g) => groups[g].count += 1,
                    None => {
                        index.insert(key, groups.len());
                        let texts = fields.map(|(lat_field, lon_field)| Ok::<_, Diagnostic>((quantitative_text(context, row.get(lon_field))?, quantitative_text(context, row.get(lat_field))?))).transpose()?;
                        groups.push(Group { at: *at, texts, in_fit: fits_projection(row, fields)?, count: 1 });
                    }
                }
            }
            // Vega lists a group the projection drops ahead of the groups it ties with.
            groups.sort_by_key(|g| (std::cmp::Reverse(g.count), g.in_fit));
        }

        let size_values: Vec<f64> = match size_field {
            Some(field) => rows.iter().map(|row| kept(row, field)).collect::<Result<_, _>>()?,
            None if self.collapse => groups.iter().map(|g| g.count as f64).collect(),
            None => Vec::new(),
        };
        let size_style = &self.placed.style.charts.point_map.size;
        let domain = match size_style.r#type {
            SizeScaleType::Log => size_values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &v| (lo.min(v), hi.max(v))),
            SizeScaleType::Linear | SizeScaleType::Sqrt => (0.0, size_values.iter().copied().fold(0.0_f64, f64::max)),
        };
        let title = match size_field {
            Some(field) => channel_title(field)?,
            None => COUNT_TITLE.to_string(),
        };
        let size_scale = SizeScale { title, domain, style: size_style.clone(), by_row: Default::default(), footnote: SizeFootnote::of(size_style.r#type, self.placed.style)? };
        let single_fill = single_series_fill(placed)?;
        let mark = point_style(placed)?;
        let size_key = if size_field.is_some() || self.collapse {
            // No drawn row leaves the scale's domain empty: the legend keeps its title alone.
            let (values, labels) = if size_values.is_empty() { (Vec::new(), Vec::new()) } else { size_ladder(context, &size_scale, self.collapse)? };
            let areas = values.iter().map(|&v| size_scale.area(v)).collect();
            let paint = match (mark.filled, color_field.is_some()) {
                (true, true) => SizePaint::Black,
                (true, false) => SizePaint::Fill(single_fill.clone()),
                (false, colored) => SizePaint::Ring { interior: mark.interior.clone(), stroke: if colored { "black".to_string() } else { single_fill.clone() } },
            };
            Some(SizeKey { title: size_scale.title.clone(), labels, areas, base: vega_faces(placed, SYMBOL_LABEL_OFFSET)?, paint, footnote: size_scale.footnote.clone() })
        } else {
            None
        };

        let (coloring, color_key, legend_warning) = match color_field {
            None => (None, None, None),
            Some(field) => {
                let (coloring, key, warning) = self.bind_color(&rows, field, color_type.ok_or_else(|| diag::err_internal("a color field has a type"))?, &channel_title(field)?)?;
                (Some(coloring), Some(key), warning)
            }
        };

        // The formats a size's tooltip row wears (`style.tooltip.format`, the query's own `formats:` over it).
        let aliases = crate::formats::aliases(&placed.style.formats);
        let formats = Formats::new(&context.number_locale, Some(&aliases));
        let declared = size_field.map(|field| declared_column_format(self.board, Some(self.query), &[field], formats, false)).transpose()?.flatten();
        let board_tooltip = AuthoredFormat::named(placed.style.charts.tooltip.format.as_str());
        // The numeric `size` cells of the query's own rows, kept at `v >= 0`: the vote sees the rows albersUsa drops.
        let measured: Vec<f64> = size_field
            .map(|field| {
                self.raw
                    .iter()
                    .filter_map(|row| row.get(field))
                    .filter_map(|cell| cell.as_f64())
                    .filter(|v| *v >= 0.0)
                    .collect()
            })
            .unwrap_or_default();
        let tooltip = crate::support_table::reject_native(
            column_format(
                Kind::Number,
                Tiers {
                    column: declared.as_ref(),
                    board: Some(&board_tooltip),
                    ..Tiers::default()
                },
                formats,
                None,
                None,
                &measured,
            )?,
            "style.tooltip.format",
        )?;
        let locale = &context.number_locale;
        let affixed = size_field.is_some() && tooltip.has_affix();
        let fmt = |v: f64| crate::formats::locale::d3_format(&context.number_locale, "", v).map_err(diag::err_internal);
        let field_title = |field: &str| match labels.get(field) {
            Some(label) => Ok(label.clone()),
            None => display_text::slug_to_text(field).map_err(diag::err_internal),
        };
        let coordinate_title = |field: &str, word: &str| match labels.get(field) {
            Some(label) => Ok(label.clone()),
            None => display_text::language::tr(word, None, &[]).map_err(|e| diag::err_internal(format!("{field}: {e}"))),
        };
        let href_of = |row: Option<&Map<String, Value>>| -> Result<Option<Href>, Diagnostic> {
            let Some((template, _)) = self.link else { return Ok(None) };
            let fields = crate::links::LinkFields { color: row.and(color_field).map(crate::links::LinkField::raw), ..Default::default() };
            crate::links::require_encoded(template, fields.encoded(), placed.public_id)?;
            let raw = crate::links::row_link(template, &fields, row.unwrap_or(&Map::new()))?;
            crate::links::resolve(&raw, self.run).map(Some)
        };
        // A named circle prints its size in the value-label format, not the tooltip's.
        let name_of = |value: Option<f64>| -> Result<Option<String>, Diagnostic> {
            let (1.., Some(value)) = (self.named.0, value) else { return Ok(None) };
            let format = self.named.1.as_ref().ok_or_else(|| Diagnostic::refused("point_map: `named` labels values in `named_format` (resolver required)".to_string()))?;
            crate::value_labels::format_mark_label(context, Some(format), value, format.is_house_si()).map(Some).map_err(diag::err_internal)
        };
        let lon_title = fields.map(|(_, lon)| coordinate_title(lon, "tooltip.longitude")).transpose()?;
        let lat_title = fields.map(|(lat, _)| coordinate_title(lat, "tooltip.latitude")).transpose()?;

        let mut points = Vec::new();
        if self.collapse {
            for Group { at, texts, count, .. } in &groups {
                let n = fmt(*count as f64)?;
                let mut described = Vec::new();
                if let (Some((lat_field, lon_field)), Some((lon_text, lat_text)), Some(lat_title), Some(lon_title)) = (fields, texts, &lat_title, &lon_title) {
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
                let value = Some(*count as f64);
                let (fill, area, look) = restyle(&IndexMap::new(), &Map::new(), Some(single_fill.clone()), size_scale.area(*count as f64), &mark)?;
                points.push(Point { at: *at, area, fill, label: describe(described), href: href_of(None)?, look, value, name: name_of(value)? });
            }
            let fit_points = groups.iter().filter(|g| g.in_fit).filter_map(|g| g.at).collect();
            return Ok(Drawn { points, fit_points, color_key, size_key, excess_categories: None, legend_warning });
        }

        // Columns that join the tooltip after the described channels: the first row's keys until the list holds `MAX_TOOLTIP_FIELDS`.
        let named: Vec<&str> = [fields.map(|f| f.0), fields.map(|f| f.1), size_field, color_field].into_iter().flatten().collect();
        let mut others: Vec<&str> = Vec::new();
        if let Some(first) = all_rows.first() {
            let mut listed = 2 * usize::from(fields.is_some()) + usize::from(size_field.is_some()) + usize::from(color_field.is_some());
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
        let other_types: Vec<VegaType> = others.iter().map(|f| infer_vega_type(self.schema, all_rows, f).map_err(diag::err_internal)).collect::<Result<_, _>>()?;
        let aware_others: HashMap<&str, bool> = others
            .iter()
            .zip(&other_types)
            .filter(|(_, kind)| **kind == VegaType::Temporal)
            .map(|(field, _)| Ok((*field, crate::temporal::date_column_aware(self.schema, &rows, field).map_err(diag::err_internal)?)))
            .collect::<Result<_, Diagnostic>>()?;
        let list_text = |cell: &Value| if affixed { js_cell_string(cell) } else { description(cell) };
        let missing = |field: &str| diag::err_internal(format!("a row lacks the field {field:?}"));
        let color_text = |row: &Map<String, Value>, field: &str| -> Result<String, Diagnostic> {
            match &coloring {
                Some(Coloring::Gradient { scale }) if scale.is_dated() => crate::temporal::date_label(context, kept_day(row, field)?, scale.is_aware(), !affixed).map_err(diag::err_internal),
                Some(Coloring::Gradient { .. }) => fmt(kept(row, field)?),
                _ => row.get(field).ok_or_else(|| missing(field)).and_then(list_text),
            }
        };
        let other_text = |row: &Map<String, Value>, field: &str, kind: VegaType| -> Result<String, Diagnostic> {
            match kind {
                VegaType::Quantitative => quantitative_text(context, row.get(field)),
                VegaType::Temporal => match row.get(field) {
                    None | Some(Value::Null) => Ok("null".to_string()),
                    // A date that does not exist formats as d3 formats an invalid one: an empty month, then `NaN`.
                    Some(cell) => match crate::temporal::date_cell_day(cell) {
                        None => Ok(" NaN, 0NaN".to_string()),
                        Some(day) => crate::temporal::date_label(context, day, aware_others[field], !affixed).map_err(diag::err_internal),
                    },
                },
                _ => row.get(field).ok_or_else(|| missing(field)).and_then(list_text),
            }
        };
        let size_title = size_field.map(&channel_title).transpose()?;
        let color_title = color_field.map(&channel_title).transpose()?;
        for (i, row) in rows.iter().enumerate() {
            let at = coords[i];
            let coordinate_text = |field: &str| quantitative_text(context, row.get(field));
            let painted = |value: f64| tooltip.paint_hover(locale, value);
            let mut described: Vec<(String, String)> = Vec::new();
            if affixed {
                // `NativeTooltipAffixFeature`: the card is the tooltip list alone, one `title: value` row per entry in list order, a repeated title kept.
                if let (Some((lat_field, lon_field)), Some(lat_title), Some(lon_title)) = (fields, &lat_title, &lon_title) {
                    described.push((lat_title.clone(), coordinate_text(lat_field)?));
                    described.push((lon_title.clone(), coordinate_text(lon_field)?));
                }
                if let Some(field) = size_field {
                    described.push((field_title(field)?, painted(size_values[i])?));
                }
                if let Some(field) = color_field {
                    described.push((field_title(field)?, color_text(row, field)?));
                }
                for (field, kind) in others.iter().zip(&other_types) {
                    described.push((field_title(field)?, other_text(row, field, *kind)?));
                }
                let label = described.into_iter().map(|(title, value)| format!("{title}: {value}")).collect::<Vec<_>>().join("; ");
                let channel_area = if size_field.is_some() { size_scale.area(size_values[i]) } else { mark.area };
                let (fill, area, look) = restyle(self.conditional, row, self.fill(&coloring, i, &single_fill, row)?, channel_area, &mark)?;
                let value = size_field.map(|_| size_values[i]);
                points.push(Point { at, area, fill, label, href: href_of(Some(row))?, look, value, name: name_of(value)? });
                continue;
            }
            // Vega-Lite's description: each described channel, then the tooltip list.
            if let Some((lat_field, lon_field)) = fields {
                described.push((lon_field.to_string(), coordinate_text(lon_field)?));
                described.push((lat_field.to_string(), coordinate_text(lat_field)?));
            }
            if let (Some(field), Some(title)) = (color_field, &color_title) {
                described.push((title.clone(), color_text(row, field)?));
            }
            if let Some(title) = &size_title {
                described.push((title.clone(), fmt(size_values[i])?));
            }
            if let (Some((lat_field, lon_field)), Some(lat_title), Some(lon_title)) = (fields, &lat_title, &lon_title) {
                described.push((lat_title.clone(), coordinate_text(lat_field)?));
                described.push((lon_title.clone(), coordinate_text(lon_field)?));
            }
            if let Some(field) = size_field {
                described.push((field_title(field)?, painted(size_values[i])?));
            }
            if let Some(field) = color_field {
                described.push((field_title(field)?, color_text(row, field)?));
            }
            for (field, kind) in others.iter().zip(&other_types) {
                described.push((field_title(field)?, other_text(row, field, *kind)?));
            }
            let channel_area = if size_field.is_some() { size_scale.area(size_values[i]) } else { mark.area };
            let (fill, area, look) = restyle(self.conditional, row, self.fill(&coloring, i, &single_fill, row)?, channel_area, &mark)?;
            let value = size_field.map(|_| size_values[i]);
            points.push(Point { at, area, fill, label: describe(described), href: href_of(Some(row))?, look, value, name: name_of(value)? });
        }
        let fit_points = match fields {
            Some((lat_field, lon_field)) => {
                let mut fit = Vec::new();
                for row in all_rows {
                    if fits_projection(row, fields)? {
                        fit.push((coordinate(row, lon_field)?, coordinate(row, lat_field)?));
                    }
                }
                fit
            }
            None => Vec::new(),
        };
        let excess_categories = match (&coloring, color_field) {
            (Some(Coloring::Categories { .. }), Some(field)) => {
                let distinct = self.raw.iter().filter_map(|row| row.get(field)).map(Value::to_string).collect::<std::collections::BTreeSet<_>>().len();
                CategoryExcess::over(field, distinct, crate::geoshape::palette(placed.style)?.len())
            }
            _ => None,
        };
        Ok(Drawn { points, fit_points, color_key, size_key, excess_categories, legend_warning })
    }

    /// The fill of row `i`: its color scale's, none where the scale gives the cell none, else the single-series ink.
    fn fill(&self, coloring: &Option<Coloring>, i: usize, single: &str, row: &Map<String, Value>) -> Result<Option<String>, Diagnostic> {
        Ok(match (coloring, self.color_field) {
            (None, _) => Some(single.to_string()),
            (Some(Coloring::Categories { fills, slots, .. }), _) => slots[i].map(|slot| fills[slot].clone()),
            (Some(Coloring::Gradient { scale }), Some(field)) if scale.is_dated() => Some(scale.fill(kept_day(row, field)?)),
            (Some(Coloring::Gradient { scale }), Some(field)) => Some(scale.fill(kept(row, field)?)),
            (Some(_), None) => return Err(diag::err_internal("a coloring comes from a color field")),
        })
    }

    /// The color channel over `rows`, which hold only the cells Vega-Lite draws (`kind` types the field), and its legend.
    fn bind_color(&self, rows: &[&Map<String, Value>], field: &str, kind: VegaType, title: &str) -> Result<(Coloring, MapKey, Option<Diagnostic>), Diagnostic> {
        let placed = self.placed;
        let legend_title = (!title.is_empty()).then(|| title.to_string());
        match kind {
            VegaType::Quantitative => {
                let values = rows.iter().map(|row| kept(row, field)).collect::<Result<Vec<_>, _>>()?;
                // With no drawn value Vega's domain is empty and its ends are `NaN`.
                let lo = values.iter().copied().reduce(f64::min).unwrap_or(f64::NAN);
                let hi = values.iter().copied().reduce(f64::max).unwrap_or(f64::NAN);
                let scale = match crate::channels::style_gradient(placed.chart, placed.own) {
                    Some(gradient) => ContinuousColor::gradient(&ScaleTarget::of(gradient), (lo.is_finite() && hi.is_finite()).then_some((lo, hi)), (lo, hi), placed.key_visible()?).map_err(Diagnostic::refused)?,
                    None => ContinuousColor::sequence(placed.style, lo, hi)?,
                };
                let key = MapKey::Gradient(GradientKey { scale: scale.clone(), ends: None, title: legend_title, base: vega_faces(placed, GRADIENT_LABEL_OFFSET)?, placement: Placement::RIGHT, plain: true, format: None });
                Ok((Coloring::Gradient { scale }, key, None))
            }
            VegaType::Temporal => {
                let days = rows.iter().map(|row| kept_day(row, field)).collect::<Result<Vec<_>, _>>()?;
                let lo = days.iter().copied().reduce(f64::min).unwrap_or(f64::NAN);
                let hi = days.iter().copied().reduce(f64::max).unwrap_or(f64::NAN);
                let aware = crate::temporal::date_column_aware(self.schema, rows, field).map_err(diag::err_internal)?;
                let scale = ContinuousColor::dates(&d3rs::vega_schemes::BLUES, lo, hi, aware);
                let key = MapKey::Gradient(GradientKey { scale: scale.clone(), ends: None, title: legend_title, base: vega_faces(placed, GRADIENT_LABEL_OFFSET)?, placement: Placement::RIGHT, plain: true, format: None });
                Ok((Coloring::Gradient { scale }, key, None))
            }
            VegaType::Nominal | VegaType::Ordinal => {
                // Vega's domain holds the first cell of each distinct `String(cell)`, sorted; a scale finds a cell by value,
                // so a text `null` does not find the entry of a null.
                let mut domain: Vec<Value> = Vec::new();
                let mut keys: Vec<String> = Vec::new();
                for row in rows {
                    let cell = row.get(field).ok_or_else(|| diag::err_internal(format!("a row lacks the color field {field:?}")))?;
                    if cell.is_array() {
                        return Err(diag::err_point_map_color_list(field));
                    }
                    let key = js_cell_string(cell)?;
                    if !keys.contains(&key) {
                        keys.push(key);
                        domain.push(cell.clone());
                    }
                }
                sort_domain(&mut domain)?;
                let labels = domain.iter().map(js_cell_string).collect::<Result<Vec<_>, _>>()?;
                let fills = if kind == VegaType::Ordinal {
                    (0..labels.len()).map(|i| d3rs::color::rgb_text(d3rs::color::quantize_sample(&d3rs::vega_schemes::BLUES, labels.len(), i))).collect()
                } else {
                    let palette = crate::geoshape::palette(placed.style)?;
                    series_colors(&labels, &palette, scale_for(self.scales, field, &palette))?
                };
                let slots = rows.iter().map(|row| domain.iter().position(|d| same_value(d, &row[field]))).collect();
                // An authored `legend.values` picks and orders the entries, each keeping the fill its place in the domain gave it.
                let names: Vec<&str> = labels.iter().map(String::as_str).collect();
                let authored = placed.legend()?.base.values;
                let order = legend_order(authored.as_deref(), &names, None);
                let warning = unresolved_warning(placed.public_id, authored.as_deref(), &names, None, Some(field));
                let fold = fold_symbol_limit(order.len(), SYMBOL_LIMIT);
                let kept_entries = fold.as_ref().map_or(order.len(), |(kept, _)| kept + 1);
                let mut entries: Vec<(String, String)> = order.iter().take(kept_entries).map(|&slot| (labels[slot].clone(), fills[slot].clone())).collect();
                let folded: Vec<(String, String)> = fold.as_ref().map_or_else(Vec::new, |(kept, _)| order.iter().skip(*kept).map(|&slot| (labels[slot].clone(), fills[slot].clone())).collect());
                // The note takes the first folded entry's slot and its fill, which it never paints.
                if let (Some((_, note)), Some(last)) = (&fold, entries.last_mut()) {
                    last.0 = note.clone();
                }
                let key = MapKey::Symbols(SymbolKey { entries, folded, title: legend_title, base: vega_faces(placed, SYMBOL_LABEL_OFFSET)?, stroke: None, placement: Placement::RIGHT, run: KeyRun::Column, plain: true });
                Ok((Coloring::Categories { fills, slots }, key, warning))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use board_model::primitives::{AreaRange, SizeScaleStyle};

    fn row(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn the_count_ladder_strides_with_the_domain_and_never_passes_it() {
        assert_eq!(count_ladder(3.0), vec![1.0, 2.0, 3.0]);
        assert_eq!(count_ladder(7.0), vec![2.0, 4.0, 6.0]);
        assert_eq!(count_ladder(11.0), vec![5.0, 10.0]);
        assert_eq!(count_ladder(60.0), vec![20.0, 40.0, 60.0]);
        assert_eq!(count_ladder(1700.0), vec![500.0, 1000.0, 1500.0]);
    }

    #[test]
    fn a_size_ladder_skips_the_zero_tick_and_groups_thousands() {
    let context = &Context::default();
        let linear = |max: f64| SizeScale { title: String::new(), domain: (0.0, max), style: SizeScaleStyle { range: AreaRange { low: 0.0, high: 1000.0 }, r#type: SizeScaleType::Linear }, by_row: Default::default(), footnote: None };
        let (values, labels) = size_ladder(context, &linear(35.0), false).unwrap();
        assert_eq!(values, vec![5.0, 10.0, 15.0, 20.0, 25.0, 30.0, 35.0]);
        assert_eq!(labels.last().unwrap(), "35");
        let (_, labels) = size_ladder(context, &linear(4_500_000.0), false).unwrap();
        assert_eq!(labels, vec!["1,000,000", "2,000,000", "3,000,000", "4,000,000"]);
        let (_, counts) = size_ladder(context, &linear(1200.0), true).unwrap();
        assert_eq!(counts, vec!["500", "1000"]);
    }

    #[test]
    fn a_description_lists_a_title_once_at_its_first_place() {
        let rows = vec![("lat".to_string(), "1".to_string()), ("Size".to_string(), "5".to_string()), ("Latitude".to_string(), "1".to_string()), ("Size".to_string(), "5".to_string())];
        assert_eq!(describe(rows), "lat: 1; Size: 5; Latitude: 1");
    }

    #[test]
    fn the_albers_usa_boxes_include_their_edges_and_leave_unreadable_rows_undecided() {
        let inside = |lat: Value, lon: Value| in_albers_usa(&row(json!({"a": lat, "o": lon})), "a", "o");
        assert_eq!(inside(json!(24.0), json!(-125.0)), Some(true));
        assert_eq!(inside(json!(61.2), json!(-149.9)), Some(true));
        assert_eq!(inside(json!(23.5), json!(-157.8)), Some(false));
        assert_eq!(inside(json!("40.7"), json!("-74")), None);
        assert_eq!(inside(Value::Null, json!(-74.0)), None);
    }

    #[test]
    fn only_a_readable_negative_size_is_negative() {
        let negative = |v: Value| has_negative_size(&row(json!({"s": v})), "s");
        assert!(negative(json!(-0.5)) && !negative(json!("-2")));
        assert!(!negative(json!(0)) && !negative(Value::Null) && !negative(json!("many")));
    }

    #[test]
    fn a_numeric_column_cell_prints_as_a_number_or_null() {
    let context = &Context::default();
        assert_eq!(quantitative_text(context, Some(&json!(2.5))).unwrap(), "2.5");
        assert_eq!(quantitative_text(context, None).unwrap(), "null");
        assert_eq!(quantitative_text(context, Some(&json!("34.0"))).unwrap(), "34");
        assert_eq!(quantitative_text(context, Some(&json!("x"))).unwrap(), "NaN");
    }

    #[test]
    fn a_domain_sorts_as_v8_leaves_values_it_cannot_order() {
        let mut mixed = vec![json!("B"), json!("A"), json!(7), json!(3), json!(10), json!("C")];
        sort_domain(&mut mixed).unwrap();
        assert_eq!(mixed, vec![json!("A"), json!("B"), json!(3), json!(7), json!(10), json!("C")]);
        let mut with_null = vec![json!("b"), json!(null), json!("a")];
        sort_domain(&mut with_null).unwrap();
        assert_eq!(with_null, vec![json!(null), json!("a"), json!("b")]);
        let mut texts: Vec<Value> = (0..64).rev().map(|i| json!(format!("t{i:02}"))).collect();
        sort_domain(&mut texts).unwrap();
        assert_eq!(texts[0], json!("t00"));
    }

    /// V8's own order over lists of every length, 64 and more included, where runs merge by galloping: recorded from node
    /// (`tests/oracle/v8_sort_oracle.mjs`), text, numbers and null in one list.
    #[test]
    fn a_domain_of_any_length_sorts_as_v8_recorded_it() {
        let cases: Vec<Value> = serde_json::from_str(include_str!("../tests/oracle/v8_sort.json")).unwrap();
        assert!(cases.iter().any(|case| case["input"].as_array().is_some_and(|input| input.len() >= 64)));
        for case in cases {
            let mut input: Vec<Value> = serde_json::from_value(case["input"].clone()).unwrap();
            let want: Vec<Value> = serde_json::from_value(case["output"].clone()).unwrap();
            let n = input.len();
            sort_domain(&mut input).unwrap();
            assert_eq!(input, want, "{n} values");
        }
    }
}
