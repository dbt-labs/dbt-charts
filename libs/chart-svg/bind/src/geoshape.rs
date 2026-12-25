//! A geoshape's base map: its decoded features and the neutral fill and stroke they draw with, over
//! the geo source the host sent (`RunResult.geo`). Anything this slice does not model is refused by name.
//!
//! The chart's source is the name its `geo:` (or `geo_source:`) holds; the host sends each one's
//! descriptor and document keyed by it, and a source it did not send is the host's bug, named by its source.

use std::collections::HashMap;

use indexmap::IndexMap;

use board_model::board::Board;
use board_model::style::legend::{LegendEdge, LegendStyleBase};
use board_model::chart::{GeoChartFields, GeoSource, GeoshapeChart};
use board_model::ids::ChartId;
use board_model::primitives::{LinkOpen, PaletteChoice};
use diagnostic::{diag, refuse, Diagnostic};
use model_core::{Engine, Tri};
use serde_json::{Map, Value};

use crate::bound::{Href, Choropleth, Coloring, MapPattern, Failure, Family, GeoStroke, Geoshape, GradientKey, KeyRun, MapKey, PlanePattern, Region, StrokePatch, StripKey, SymbolKey, TintSpan, Tints};
use crate::conditional::matching;
use board_model::style::geoshape::GeoshapeChartStyleConditional;
use crate::legend_position::{decide, Placement};
use crate::legend::{authored_ends, fold_symbol_limit, hides_title, legend_order, runs_vertical, SYMBOL_LIMIT};
use crate::category_colors::{scale_for, series_colors, CategoryColorScale};
use crate::formats::{hover_register, Notation, column_format, AuthoredFormat, Formats, Kind, Tiers};
use crate::color_scale::{ContinuousColor, ScaleTarget};
use crate::geo_join::{check_lookup_key, finite_number, join_keys, join_text, normalized};
use crate::kpi::declared_column_format;
use crate::geo_source::{Decoded, GeoInput};
use crate::pie::field_display_text;
use crate::derived::Placed;
use crate::geo_source::{decode, GeoSource as Reader};
use crate::run::RunResult;
use crate::style::legend::walked_legend_unexpanded;
use crate::style::{Tier, Tiers as StyleTiers};

/// A chart field, style or board fact that changes what the map says and is not modeled.
fn unmodeled(what: &str) -> Diagnostic {
    Diagnostic::refused(refuse!("a geoshape with {what} is not supported"))
}

/// The source a chart's `geo:` or `geo_source:` names, and the `feature` and `key` an inline `geo:` mapping
/// overrides it with (the mapping's `source` wins over `geo_source:`, and its other keys are ignored).
fn source(chart: &GeoshapeChart) -> Result<(&str, Option<&str>, Option<&str>), Diagnostic> {
    match (&chart.geo, &chart.map.geo_source) {
        // `geo_source or geo`: the named `geo_source:` wins over a named `geo:`.
        (Some(GeoSource::Name(_)), Some(name)) | (Some(GeoSource::Name(name)), None) | (None, Some(name)) => Ok((name, None, None)),
        (Some(GeoSource::Inline(mapping)), fallback) => {
            let text = |key: &str| match mapping.get(key) {
                None => Ok(None),
                Some(Value::String(text)) => Ok(Some(text.as_str())),
                Some(_) => Err(diag::err_geoshape_mapping_value_not_text(key)),
            };
            let name = match mapping.get("source") {
                Some(_) => text("source")?,
                None => fallback.as_deref(),
            };
            Ok((name.ok_or_else(|| diag::err_geoshape_source_missing("an inline `geo:` mapping with no `source` and no `geo_source:`"))?, text("feature")?, text("key")?))
        }
        (None, None) => Err(diag::err_geoshape_source_missing("no `geo:` or `geo_source:`")),
    }
}

/// `input` as it bakes once the chart's `feature` and `key` are known: a registry
/// source takes a non-empty `feature` over its own, a raw URL (no `source_name`) any `feature` over its `"features"`,
/// and an authored `key` is the join key as written.
fn with_overrides(input: &GeoInput, feature: Option<&str>, key: Option<&str>) -> GeoInput {
    let mut input = input.clone();
    if let Some(feature) = feature.filter(|f| !f.is_empty() || input.source_name.is_empty()) {
        input.feature = Some(feature.to_string());
    }
    if let Some(key) = key {
        input.join_key = key.to_string();
    }
    input
}

/// A `field_labels` key naming no column of the chart's first row fails the chart; a chart with no
/// query, or a query with no row, names none to check.
pub(crate) fn unknown_field_labels(id: &ChartId, geo: &GeoChartFields, run: &RunResult, placed: &Placed) -> Result<Option<Failure>, Diagnostic> {
    if geo.labels.field_labels.is_empty() {
        return Ok(None);
    }
    let rows: Vec<Map<String, Value>> = run.rows_of(crate::hoisted(geo.shared.base.query.as_ref())?, id)?.rows.as_slice().iter().take(1).map(normalized).collect();
    let Some(first) = rows.first() else { return Ok(None) };
    let mut unknown: Vec<&str> = geo.labels.field_labels.keys().map(String::as_str).filter(|label| !first.contains_key(*label)).collect();
    if unknown.is_empty() {
        return Ok(None);
    }
    unknown.sort_unstable();
    let mut available: Vec<&str> = first.keys().map(String::as_str).collect();
    available.sort_unstable();
    let fields = unknown.iter().map(|field| pyrepr::py_str_repr(field)).collect::<Vec<_>>().join(", ");
    let diagnostic = diag::err_field_labels_field_not_found(fields, available.join(", ")).with_sink_param("chart_id", placed.public_id.into());
    Ok(Some(Failure { chart: id.clone(), diagnostic, table: None }))
}

/// Binds `chart`, a base map with no data encoding, at the placement `placed`.
pub fn bind_geoshape(id: &ChartId, chart: &GeoshapeChart, board: &Board, run: &RunResult, placed: &Placed, scales: &[CategoryColorScale]) -> Result<Result<Family, Failure>, Diagnostic> {
    let context = placed.context;
    let style = &placed.style.charts.geoshape;
    let geo = &chart.map;
    if let Some(failure) = unknown_field_labels(id, &chart.map, run, placed)? {
        return Ok(Err(failure));
    }
    let (name, feature, key) = source(chart)?;
    let sent = run
        .geo
        .get(name)
        .ok_or_else(|| diag::err_internal(format!("the host sent no geo source {name:?} for the geoshape")))?;
    let input = &with_overrides(sent, feature, key);
    // The registry's projection is read only for a chart that authors none.
    // A chart with neither never compiles there (`ERR-GEO-PROJECTION-REQUIRED`), so the
    // host's input leaving it with none is the host's bug.
    let projection = match &geo.projection {
        Some(projection) => projection.clone(),
        None => match input.registry_projection() {
            Ok(Some(projection)) => projection,
            // A registered projection the grammar rejects reads as none, as the engine's resolve read it.
            Ok(None) | Err(_) => return Ok(Err(crate::point_map::projection_required(id, "geoshape", placed))),
        },
    };
    let reader = Reader { role: "geoshape", name: &input.source_name, url: &input.url, format_type: &input.format_type, feature: input.feature.as_deref(), property: input.property.as_deref() };
    let documents = crate::geo_source::Geometries::from([(input.url.clone(), input.document.clone())]);
    let decoded = decode(&reader, &documents)?;
    let mark = &style.marks.geoshape;
    // An `auto` color is unset (`StrokeStyle`'s `AutoUnset`) and draws no stroke whatever the width; an `auto` width draws none.
    let stroke = match mark.stroke.as_ref().map(|s| (&s.color, &s.width)) {
        Some((Engine::Value(color), width)) => Some(GeoStroke { color: color.as_str().to_string(), width: match width { Engine::Value(width) => Some(width.get()), Engine::Rule(_) => None } }),
        _ => None,
    };
    let scope = placed.scope();
    let canvas = placed.canvas(&style.geo.base.background.clone().map_or(Tri::Unset, Tri::Value), scope)?;
    let tints = match bind_tints(id, chart, run, placed, &canvas) {
        Ok(tints) => tints,
        Err(error) if crate::pattern::is_raised(&error) => return Ok(Err(Failure { chart: id.clone(), diagnostic: error.with_sink_param("chart_id", placed.public_id.into()), table: None })),
        Err(error) => return Err(error),
    };
    let background = style.geo.base.background.as_ref().map_or(placed.style.charts.background.as_str(), |c| c.as_str()).to_string();
    let title = placed.chart_text(context, id, geo.shared.title.as_ref(), run)?;
    let subtitle = placed.chart_text(context, id, geo.shared.subtitle.as_ref(), run)?;
    let conditional = check_conditional(id, chart, run, &style.conditional)?;
    let choropleth = match bind_choropleth(id, chart, board, run, placed, scales, input, &decoded, stroke.as_ref(), &conditional, tints.as_ref(), &canvas)? {
        Ok(choropleth) => choropleth,
        Err(failure) => return Ok(Err(failure)),
    };
    // The strip steps the tints of a numeric value: a map with none (a base map, a categorical value) has nothing to key, which
    // is the map's error when the author set the strip; a theme's stays off.
    if style.strip_key == Some(true) && placed.authored("strip_key") && !choropleth.as_ref().is_some_and(|choropleth| choropleth.tint.is_some()) {
        return Err(diag::err_geo_option_conflict("geoshape: a `strip_key` steps the `tints` of a numeric value, and the map has none"));
    }
    if style.canvas_borders == Some(true) && placed.authored("canvas_borders") && !choropleth.as_ref().is_some_and(|choropleth| choropleth.pattern.is_some()) {
        return Err(diag::err_geo_option_conflict("geoshape: `canvas_borders` parts the solid regions of a patterned category map, and the map draws no pattern"));
    }
    let magnitude_colored = magnitude_colored(id, chart, run)?;
    let (href, link_open) = base_link(chart, board, run, placed, choropleth.is_some())?;
    Ok(Ok(Family::Geoshape(Box::new(Geoshape {
        canvas,
        background,
        title,
        subtitle,
        fill: mark.fill.as_str().to_string(),
        stroke,
        features: decoded,
        projection,
        choropleth,
        magnitude_colored,
        href,
        link_open,
        tints,
        xray: crate::families::cartesian::xray(&placed.style.charts, run.env.page_runtime),
    }))))
}

/// The pattern a map's `style.tints` draws over `field`'s values: a numeric field's flat ramp tints, or with `by_series` the
/// category patterns a theme binding `palettes.fill_category` gives the field. A `field` of none steps a ramp: a point map with
/// no `size:` tints only its basemap, in the ramp's first step. Tints with no ink to draw in fail the chart as the engine's
/// resolve does.
pub(crate) fn tint_pattern(id: &ChartId, run: &RunResult, placed: &Placed, query: Option<&board_model::ids::QueryId>, tints: &board_model::primitives::PatternStyle, (field, by_series): (Option<&str>, bool), canvas: &str) -> Result<PlanePattern, Diagnostic> {
    if tints.color.is_none() {
        return Err(Diagnostic::raised_by_resolve("ValueError: style.tints.color names the ink the tints are drawn in."));
    }
    let scale = match field {
        Some(field) => {
            let dataset = run.rows_of(query, id)?;
            crate::pattern::pattern_scale(crate::column_kind::field_kind(&dataset.schema, &dataset.rows, field)?, field)?
        }
        None => crate::pattern::PatternScale::Ramp,
    };
    let input = crate::pattern::PatternInput { board_ink: placed.ink(), by_series, ..crate::pattern::PatternInput::of(field.unwrap_or_default(), None, tints, None, "") };
    let resolved = crate::pattern::resolve(&input, scale, &crate::pattern::roles(placed.style))?;
    Ok(PlanePattern { resolved, canvas: canvas.to_string(), rows: Vec::new() })
}

/// `no_data_dash` as a `stroke-dasharray`.
fn dasharray(dash: Option<&[f64]>) -> Option<String> {
    dash.map(|dash| dash.iter().map(|d| d3rs::js_math::js_number_string(*d)).collect::<Vec<_>>().join(" "))
}

/// A geoshape's tints and the dash of the outline `no_data_dash` gives a region with no value. A `no_data_dash` without `tints`
/// has no ink to draw in.
fn bind_tints(id: &ChartId, chart: &GeoshapeChart, run: &RunResult, placed: &Placed, canvas: &str) -> Result<Option<Tints>, Diagnostic> {
    let style = &placed.style.charts.geoshape;
    let Some(tints) = &style.tints else {
        if style.no_data_dash.is_some() {
            return Err(diag::err_geo_option_conflict("geoshape: `no_data_dash` draws in the `tints` ink, and `tints` is unset"));
        }
        return Ok(None);
    };
    let query = crate::hoisted(chart.map.shared.base.query.as_ref())?;
    // A theme's tints step a numeric value, and stay off on a map that shades none: a base map, or one whose value is a category.
    if !placed.authored("tints") {
        let Some(field) = shading_column(chart) else { return Ok(None) };
        let dataset = run.rows_of(query, id)?;
        if crate::pattern::pattern_scale(crate::column_kind::field_kind(&dataset.schema, &dataset.rows, field)?, field)? == crate::pattern::PatternScale::Category {
            return Ok(None);
        }
    }
    let field = shading_column(chart).ok_or_else(|| diag::err_geo_option_conflict("geoshape: `tints` shade a numeric field's values, and the map sets no `value:`"))?;
    let pattern = tint_pattern(id, run, placed, query, tints, (Some(field), false), canvas)?;
    let no_data_dash = dasharray(style.no_data_dash.as_deref());
    Ok(Some(Tints { pattern, no_data_dash }))
}

/// `datum_format` over `field`'s `rows`: the format a value-label prints a cell of the column in. The column's declared format
/// first, then the type default its cells read as, then the board's.
pub(crate) fn datum_label_format(board: &Board, query: Option<&board_model::ids::QueryId>, placed: &Placed, field: &str, rows: &[Map<String, Value>], text: &[column_types::CellRow]) -> Result<crate::formats::ResolvedFormat, Diagnostic> {
    let context = placed.context;
    let aliases = crate::formats::aliases(&placed.style.formats);
    let formats = Formats::new(&context.number_locale, Some(&aliases));
    let declared = declared_column_format(board, query, &[field], formats, false)?;
    let cells: Vec<Option<&serde_json::Number>> = rows.iter().map(|row| row.get(field).and_then(Value::as_number)).collect();
    let values: Vec<f64> = cells.iter().flatten().filter_map(|cell| cell.as_f64()).collect();
    let tiers = Tiers { column: declared.as_ref(), inferred: crate::formats::inferred_number_format(field, &cells), ..Tiers::default() };
    Ok(column_format(Kind::Number, tiers, formats, None, Some(Notation::Narrative), &values)?.recorded(crate::rows::recorded_places(text, &[field])))
}

/// The format a map's color bar or size key prints `field` in ([`crate::legend_numerals::column_key_format`]).
pub(crate) fn column_legend_format(board: &Board, query: Option<&board_model::ids::QueryId>, placed: &Placed, field: &str) -> Result<crate::formats::ResolvedFormat, Diagnostic> {
    let aliases = crate::formats::aliases(&placed.style.formats);
    crate::legend_numerals::column_key_format(board, query, field, Formats::new(&placed.context.number_locale, Some(&aliases)))
}

/// The chart's link as the base map's layer carries it. The engine builds it for either map but a choropleth's lookup layers drop
/// it, still raising on a template channel the chart lacks: a geoshape fills only `color`, and only a choropleth with a `color:` column has it.
fn base_link(chart: &GeoshapeChart, board: &Board, run: &RunResult, placed: &Placed, choropleth: bool) -> Result<(Option<Href>, LinkOpen), Diagnostic> {
    let Some((template, open)) = crate::links::chart_link(chart.map.shared.base.link.as_ref(), crate::links::automatic(run, placed.public_id), board)? else { return Ok((None, LinkOpen::Page)) };
    let raw = crate::links::expand_channels(template, |channel| match channel {
        "color" if choropleth && chart.map.color.is_some() => Ok(String::new()),
        "color" => Err(diag::err_link_channel_not_encoded(placed.public_id, channel)),
        _ => Err(diag::err_geoshape_link_placeholder(placed.public_id, channel)),
    })?;
    let href = if choropleth { None } else { Some(crate::links::resolve(&raw, run)?) };
    Ok((href, open))
}

/// A geoshape's `conditional`, checked and its aggregates computed by the engine's resolve.
fn check_conditional(id: &ChartId, chart: &GeoshapeChart, run: &RunResult, conditional: &IndexMap<String, Vec<GeoshapeChartStyleConditional>>) -> Result<IndexMap<String, Vec<GeoshapeChartStyleConditional>>, Diagnostic> {
    let properties = |rule: &GeoshapeChartStyleConditional| match &rule.marks.geoshape {
        Some(mark) => {
            let stroke = mark.stroke.as_ref();
            vec![("fill", mark.fill.is_some()), ("stroke.color", stroke.is_some_and(|s| s.color.is_some())), ("stroke.width", stroke.is_some_and(|s| s.width.is_some())), ("stroke.dasharray", stroke.is_some_and(|s| s.dasharray.is_some()))]
        }
        None => Vec::new(),
    };
    crate::conditional::check_mark_rules(id, chart.map.shared.base.query.as_ref(), run, conditional, |rule| &mut rule.predicate, properties, unmodeled)
}

/// What `style.conditional` sets on the region drawn for `row`: its fill, and its stroke where a rule sets one. A region
/// no row matched keeps the static style.
struct RegionPatch {
    fill: Option<String>,
    stroke: StrokePatch,
}

fn region_patch(conditional: &IndexMap<String, Vec<GeoshapeChartStyleConditional>>, row: Option<&Map<String, Value>>, stroke: Option<&GeoStroke>) -> Result<RegionPatch, Diagnostic> {
    let (mut fill, mut color, mut width) = (None, None, None);
    for (column, rules) in conditional {
        let Some(row) = row else { break };
        for rule in matching(rules, |rule| &rule.predicate, column, row.get(column), "geoshape")? {
            let Some(mark) = &rule.marks.geoshape else { continue };
            fill = mark.fill.as_ref().map(|c| c.as_str().to_string()).or(fill);
            if let Some(set) = &mark.stroke {
                color = set.color.as_ref().map(|c| c.as_str().to_string()).or(color);
                width = set.width.as_ref().map(|w| w.get()).or(width);
            }
        }
    }
    if color.is_none() && width.is_some() && stroke.is_none() {
        return Err(diag::err_geo_option_conflict("geoshape: a conditional stroke width needs a stroke color"));
    }
    Ok(RegionPatch { fill, stroke: StrokePatch { color, width } })
}

/// The column that shades the map (`shading_column`) is quantitative. The engine never applies
/// `style.color.gradient` to a geo chart's channels (`normalize_chart_channels`), so only the column's type decides.
fn magnitude_colored(id: &ChartId, chart: &GeoshapeChart, run: &RunResult) -> Result<bool, Diagnostic> {
    let Some(color) = shading_column(chart) else { return Ok(false) };
    let dataset = run.rows_of(crate::hoisted(chart.map.shared.base.query.as_ref())?, id)?;
    // `vega_infers_quantitative` over no rows is False: no rows paint no magnitude.
    if dataset.rows.is_empty() {
        return Ok(false);
    }
    let rows: Vec<Map<String, Value>> = dataset.rows.as_slice().iter().map(normalized).collect();
    Ok(crate::temporal::infer_vega_type(&dataset.schema, &rows, color).map_err(diag::err_internal)? == crate::temporal::VegaType::Quantitative)
}

/// The scope's categorical palette, which a geoshape (whose own style has no categorical arm) paints its categories from.
pub(crate) fn palette(scope: &board_model::style::style::Style) -> Result<Vec<String>, Diagnostic> {
    let categorical = scope.charts.color.categorical.as_ref().ok_or_else(|| diag::err_internal("the total style holds `charts.color.categorical`"))?;
    match &categorical.palette {
        PaletteChoice::Colors(colors) | PaletteChoice::Grayed(colors, _) if !colors.is_empty() => Ok(colors.iter().map(|c| c.as_str().to_string()).collect()),
        PaletteChoice::Colors(_) | PaletteChoice::Grayed(..) => Err(diag::err_internal("the board palette names no color")),
        PaletteChoice::Name(name) => Err(diag::err_internal(format!("a palette name {name:?} reaches bind unresolved"))),
    }
}

/// The column that shades a choropleth: its `value:`, else its `color:`.
fn shading_column(chart: &GeoshapeChart) -> Option<&str> {
    chart.value.as_ref().map(|value| value.as_str()).or_else(|| chart.map.color.as_ref().map(|color| color.as_str()))
}

/// A categorical choropleth's color domain: the text cells of `value_field` in first-seen order. The engine's domain holds the
/// text cells alone: a cell of any other kind keeps no fill.
fn text_domain(rows: &[Map<String, Value>], value_field: &str) -> Vec<String> {
    let mut domain: Vec<String> = Vec::new();
    for row in rows {
        if let Some(Value::String(text)) = row.get(value_field) {
            if !domain.contains(text) {
                domain.push(text.clone());
            }
        }
    }
    domain
}

/// `legend_values_unresolved` for a choropleth the engine refuses to draw, whose bind therefore built no legend: the categorical
/// `value:` column's text cells against the authored `legend.values`, from the builder the drawn bind raises it through.
pub(crate) fn refused_legend_values(placed: &Placed, chart: &GeoshapeChart, dataset: &column_types::Dataset) -> Result<Option<Diagnostic>, Diagnostic> {
    let (Some(_), Some(value_field)) = (&chart.lookup, shading_column(chart)) else { return Ok(None) };
    let rows: Vec<Map<String, Value>> = dataset.rows.as_slice().iter().map(normalized).collect();
    if rows.is_empty() || crate::temporal::infer_vega_type(&dataset.schema, &rows, value_field).map_err(diag::err_internal)? == crate::temporal::VegaType::Quantitative || !placed.key_visible()? {
        return Ok(None);
    }
    let domain = text_domain(&rows, value_field);
    let names: Vec<&str> = domain.iter().map(String::as_str).collect();
    Ok(crate::legend::unresolved_warning(placed.public_id, geoshape_legend(placed)?.values.as_deref(), &names, None, Some(value_field)))
}

/// The features a `lookup:` column's rows match and what each is painted
/// `families/geo/geoshape.rs`, for a categorical or quantitative `value:` or `color:`). A chart with a `lookup:` and no shading column, or a
/// query with no row, is a base map. A shading column with no `lookup:` never compiles in the engine
/// (`ERR-GEOSHAPE-SHADING-WITHOUT-LOOKUP`), so it is the host's bug.
#[allow(clippy::too_many_arguments)]
fn bind_choropleth(id: &ChartId, chart: &GeoshapeChart, board: &Board, run: &RunResult, placed: &Placed, scales: &[CategoryColorScale], input: &GeoInput, decoded: &Decoded, stroke: Option<&GeoStroke>, conditional: &IndexMap<String, Vec<GeoshapeChartStyleConditional>>, tints: Option<&Tints>, canvas: &str) -> Result<Result<Option<Choropleth>, Failure>, Diagnostic> {
    let context = placed.context;
    let geo = &chart.map;
    // The `value:` column shades the regions, else the `color:` column.
    let (lookup, value_field) = match (&chart.lookup, shading_column(chart)) {
        (Some(lookup), Some(value)) => (lookup.as_str(), value),
        (_, None) => return Ok(Ok(None)),
        (None, Some(value)) => {
            let diagnostic = diag::err_geoshape_shading_without_lookup(value, format!("charts.{}.lookup", placed.public_id), input.join_key.as_str()).with_sink_param("chart_id", placed.public_id.into());
            return Ok(Err(Failure { chart: id.clone(), diagnostic, table: None }));
        }
    };
    let query = crate::hoisted(geo.shared.base.query.as_ref())?;
    let dataset = run.rows_of(query, id)?;
    // The engine hands Vega-Lite the rows after `normalize_data_types`: a mapping cell is Python's `str(value)`.
    let normalized: Vec<Map<String, Value>> = dataset.rows.as_slice().iter().map(normalized).collect();
    let rows = normalized.as_slice();
    // With no row there is nothing to shade: the base map draws.
    if rows.is_empty() {
        return Ok(Ok(None));
    }
    if let Err(diagnostic) = check_lookup_key(placed.public_id, input, lookup, rows) {
        let diagnostic = diagnostic.with_sink_param("source_path", serde_json::json!(format!("charts.{}", placed.public_id)));
        return Ok(Err(Failure { chart: id.clone(), diagnostic, table: None }));
    }
    let quantitative = crate::temporal::infer_vega_type(&dataset.schema, rows, value_field).map_err(diag::err_internal)? == crate::temporal::VegaType::Quantitative;
    let keys = join_keys(input, decoded, &input.join_key)?;
    // Vega's lookup index is a JS object: keys are their string coercion (a null key is `"null"`, so a null row joins a
    // feature whose key is null). A key two rows share has no row to pick, so the chart fails.
    let mut index: HashMap<String, &Map<String, Value>> = HashMap::new();
    let mut duplicates: Vec<String> = Vec::new();
    for row in rows {
        let key = join_text(input, row.get(lookup))?;
        if index.insert(key.clone(), row).is_some() && !duplicates.contains(&key) {
            duplicates.push(key);
        }
    }
    if !duplicates.is_empty() {
        let samples = duplicates.iter().take(3).map(String::as_str).collect::<Vec<_>>();
        let diagnostic = diag::err_map_lookup_key_duplicate(placed.public_id, lookup, samples.join(", ")).with_sink_param("source_path", serde_json::json!(format!("charts.{}", placed.public_id)));
        return Ok(Err(Failure { chart: id.clone(), diagnostic, table: None }));
    }
    let row_of = |feature: usize| index.get(&keys[feature]).copied();
    let case = placed.style.charts.key.legend.base.title.element.font.case.as_str();
    let labels = &geo.labels.field_labels;
    let value_title = field_display_text(value_field, labels, case)?;
    // A base map has no legend. A choropleth's is the board's `charts.key.legend` with the geoshape family's patch walked over
    // it (the engine's `merge_legend`).
    let legend = geoshape_legend(placed)?;
    // The tooltip's own titles carry the label but not the legend title's case.
    let labeled = |field: &str| match labels.get(field) {
        Some(label) => Ok(label.clone()),
        None => display_text::slug_to_text(field).map_err(diag::err_internal),
    };
    let affixed_title = labeled(value_field)?;
    let aliases = crate::formats::aliases(&placed.style.formats);
    let formats = Formats::new(&context.number_locale, Some(&aliases));
    let declared = declared_column_format(board, query, &[value_field], formats, false)?;
    let board_tooltip = AuthoredFormat::named(placed.style.charts.tooltip.format.as_str());
    let tooltip_over = |values: &[f64]| column_format(Kind::Number, Tiers { column: declared.as_ref(), board: Some(&board_tooltip), ..Tiers::default() }, formats, None, Some(hover_register(1)), values);
    // A region's hover names its value, never the lookup column: that is the join's key. The hover is titled by the feature's
    // own `name` (a bundled state's or country's, from its code table), else by its key when the source keys by name (a
    // neighborhood's); a numeric key (a FIPS id) names nothing.
    let names = keys
        .iter()
        .enumerate()
        .map(|(feature, key)| {
            let own = decoded.features.get(feature).and_then(|f| f.properties.get("name")).and_then(Value::as_str);
            own.or((input.key_format == "string").then_some(key.as_str()))
                .map(|name| crate::tooltip::escape_semicolons(name, "a map region's name"))
                .transpose()
        })
        .collect::<Result<Vec<_>, _>>()?;
    let describe = |feature: usize, affixed: bool, value: String| {
        let row = format!("{}: {value}", if affixed { &affixed_title } else { &value_title });
        match &names[feature] {
            Some(name) => format!("{}{name}; {row}", crate::bound::ROLE_HEADER),
            None => row,
        }
    };
    if quantitative {
        let gradient = placed.style.charts.geoshape.geo.color.gradient.as_ref().ok_or_else(|| diag::err_internal("style.charts.geoshape.color.gradient is absent"))?;
        let mut drawn: Vec<(usize, f64, &Map<String, Value>)> = Vec::new();
        for feature in 0..keys.len() {
            let Some(row) = row_of(feature) else { continue };
            if let Some(n) = finite_number(row.get(value_field))? {
                drawn.push((feature, n, row));
            }
        }
        // With no drawn value Vega's color domain is empty: its ends are NaN.
        let (lo, hi) = drawn.iter().fold((f64::NAN, f64::NAN), |(lo, hi), &(_, n, _)| (if lo.is_nan() { n } else { lo.min(n) }, if hi.is_nan() { n } else { hi.max(n) }));
        // The widened ends agree with the baked Vega-Lite scale: it derives its domain from the rows that joined a feature.
        let extent = (lo.is_finite() && hi.is_finite()).then_some((lo, hi));
        // `auto` shows a map's legend: only an authored `false` hides it.
        let legend_visible = placed.key_visible()?;
        let target = ScaleTarget::of(gradient);
        let scale = ContinuousColor::gradient(&target, extent, (lo, hi), legend_visible)
            .map_err(Diagnostic::refused)?;
        let tooltip = crate::support_table::reject_native(
            tooltip_over(&drawn.iter().map(|&(_, n, _)| n).collect::<Vec<_>>())?,
            "style.tooltip.format",
        )?;
        // A region's own value keeps the places its column records; the key's steps are a scale's.
        let written = crate::rows::recorded_places(&dataset.cell_text, &[value_field]);
        let hover = placed.recorded_hover(tooltip.clone(), written);
        let format = column_legend_format(board, query, placed, value_field)?;
        let locale = &context.number_locale;
        let mut regions = Vec::with_capacity(drawn.len());
        for (feature, n, row) in drawn {
            let value = hover.paint_hover(locale, n)?;
            let patch = region_patch(conditional, Some(row), stroke)?;
            // A tinted region paints its ramp step unless a rule sets its fill.
            let (fill, tint) = match (tints, patch.fill) {
                (None, fill) => (Some(fill.unwrap_or_else(|| scale.fill(n))), None),
                (Some(_), Some(fill)) => (Some(fill), None),
                (Some(_), None) => (None, Some(n)),
            };
            // The x-ray prints the region's value in its labels' register, where the map draws one.
            let printed = placed.style.charts.hover_emphasis.details.visible.then(|| hover.paint_label(locale, n)).transpose()?;
            regions.push(Region { feature, fill, tint, category: None, label: describe(feature, hover.has_affix(), value), stroke: patch.stroke, value: printed });
        }
        if let Some(tints) = tints {
            // The key lists each step's tint from its lower bound; one value is one step, the ramp's middle, named once. Its fills
            // are the steps' indexes, which layout paints from the plan.
            let steps = tints.pattern.resolved.steps.ok_or_else(|| diag::err_internal("geoshape: tints resolve a ramp's step count (resolver required)"))?;
            let locale = &context.number_locale;
            let (labels, fills): (Vec<String>, Vec<String>) = match extent {
                None => (Vec::new(), Vec::new()),
                Some((lo, hi)) if lo == hi => (vec![tooltip.paint(locale, lo)?], vec![(steps / 2).to_string()]),
                Some((lo, hi)) => {
                    let labels = (0..steps).map(|step| tooltip.paint(locale, lo + (hi - lo) * step as f64 / steps as f64)).collect::<Result<Vec<_>, _>>()?;
                    (labels, (0..steps).map(|step| step.to_string()).collect())
                }
            };
            let strip = match extent.filter(|_| placed.style.charts.geoshape.strip_key == Some(true)) {
                Some((lo, hi)) => {
                    // The strip is a scale along a row: its ends in the color bar's format, spelled as a horizontal axis spells them.
                    let [low, high] = <[_; 2]>::try_from(crate::legend_numerals::legend_numerals(context, &format, &[lo, hi], false)?).map_err(|_| diag::err_internal("a numeral per end"))?;
                    Some(StripKey { ends: [low.as_ref().to_string(), high.as_ref().to_string()], title: value_title.clone(), base: legend.clone() })
                }
                None => None,
            };
            let (key, unresolved) = if placed.style.charts.geoshape.strip_key == Some(true) { (None, None) } else { map_key(placed, legend, &value_title, &labels, &fills, value_field)? };
            let tint = TintSpan { extent, strip };
            return Ok(Ok(Some(Choropleth { tint: Some(tint), regions, coloring: Coloring::Categories { domain: labels, fills }, key, pattern: None, unresolved, excess_categories: None })));
        }
        let key = gradient_key(placed, legend, &value_title, &scale, &target, format)?;
        return Ok(Ok(Some(Choropleth { tint: None, regions, coloring: Coloring::Gradient { scale }, key, pattern: None, unresolved: None, excess_categories: None })));
    }
    let affixed = tooltip_over(&[])?.has_affix();
    let domain = text_domain(rows, value_field);
    // A field the board's plan seats (shared by charts, or pinned) paints each category its board slot (`category_scale_for`).
    // The plan seats a choropleth's `color:` channel; one with a `value:` fills from that measure, so it takes palette positions.
    // A theme that binds `palettes.fill_category` patterns a category value (`identity_series`), as a bar's: one ink tells categories apart
    // only by motif. A map has no `pattern:` style of its own, so its one-ink look, `tints`, styles them.
    let pattern = match crate::pattern::identity_series(placed.style.palettes.contains_key(crate::pattern::FILL_CATEGORY), None, Some(value_field), &[], false, 0) {
        Some(series) => {
            let tints = placed.style.charts.geoshape.tints.as_ref().ok_or_else(|| diag::err_geo_option_conflict("geoshape: a theme that patterns a category map styles the patterns with `tints`, and `tints` is unset"))?;
            // A category scale has no steps.
            let style = board_model::primitives::PatternStyle { steps: None, ..tints.clone() };
            match tint_pattern(id, run, placed, query, &style, (Some(series), true), canvas) {
                Ok(plane) => Some(plane),
                Err(error) if crate::pattern::is_raised(&error) => return Ok(Err(Failure { chart: id.clone(), diagnostic: error.with_sink_param("chart_id", placed.public_id.into()), table: None })),
                Err(error) => return Err(error),
            }
        }
        None => None,
    };
    let palette = crate::pattern::inked_palette(palette(placed.style)?, pattern.as_ref().map(|plane| &plane.resolved));
    let scale = if chart.value.is_none() { scale_for(scales, value_field, &palette) } else { None };
    let fills = series_colors(&domain, &palette, scale)?;
    // A pattern tells the categories apart by its motifs; with none, one color for every category tells none apart.
    if let (None, Some(diagnostic)) = (&pattern, crate::category_colors::indistinct(placed.public_id, value_field, &fills, "give the board's `style.charts.color.categorical.palette` more than one color")) {
        return Ok(Err(Failure { chart: id.clone(), diagnostic, table: None }));
    }
    let slots = domain.iter().enumerate().map(|(position, value)| match scale {
        Some(scale) => crate::category_colors::slot_for(scale, value, palette.len()).map_err(diag::err_internal),
        None => Ok(position),
    }).collect::<Result<Vec<_>, Diagnostic>>()?;
    let mut regions = Vec::with_capacity(keys.len());
    for feature in 0..keys.len() {
        let row = row_of(feature);
        let (fill, category, value) = match row.map(|row| row.get(value_field)) {
            Some(Some(Value::String(text))) => {
                let at = domain.iter().position(|d| d == text).ok_or_else(|| diag::err_internal("the domain holds every text cell"))?;
                (Some(fills[at].clone()), Some(at), text.clone())
            }
            Some(Some(other)) => (None, None, crate::geo_join::description(other)?),
            Some(None) => (None, None, "undefined".to_string()),
            None => (None, None, "null".to_string()),
        };
        let patch = region_patch(conditional, row, stroke)?;
        let category = category.filter(|_| pattern.is_some() && patch.fill.is_none());
        regions.push(Region { feature, fill: patch.fill.or(fill), tint: None, category, label: describe(feature, affixed, value), stroke: patch.stroke, value: None });
    }
    // A patterned key's fills are the domain's indexes, which layout paints from the plan.
    let key_fills = if pattern.is_some() { (0..domain.len()).map(|at| at.to_string()).collect() } else { fills.clone() };
    let (key, unresolved) = map_key(placed, legend, &value_title, &domain, &key_fills, value_field)?;
    let style = &placed.style.charts.geoshape;
    let pattern = pattern.map(|plane| MapPattern {
        plane,
        slots,
        no_data_dash: dasharray(style.no_data_dash.as_deref()),
        canvas_borders: style.canvas_borders == Some(true),
    });
    let key_name = if chart.value.is_some() { "value" } else { "color" };
    let excess_categories = crate::bound::CategoryExcess::over(value_field, domain.len(), palette.len())
        .map(|excess| crate::checks::excess_warning(placed.public_id, key_name, value_field, excess.count, excess.max_categories));
    Ok(Ok(Some(Choropleth { tint: None, regions, coloring: Coloring::Categories { domain, fills }, key, pattern, unresolved, excess_categories })))
}

/// Where a choropleth's legend stands and which way its entries run.
struct Strip {
    placement: Placement,
    vertical: bool,
}

/// Where a choropleth's legend sits and which way its entries run, none when the author hid it. A color bar sits at the
/// start of its edge (`legend_origin`), upright on the left or right strip or across any strip; a symbol legend takes any edge
/// and slides along it, and either floats at its corner when the placement overlays.
fn draws_legend(placed: &Placed, base: &LegendStyleBase) -> Result<Option<Strip>, Diagnostic> {
    if !placed.key_visible()? {
        return Ok(None);
    }
    let position = placed.legend()?.position;
    let placement = decide(&position.edge, &position.leaves, false, false);
    Ok(Some(Strip { placement, vertical: runs_vertical(base, placement.edge) }))
}

/// The cased field name a legend titles itself with, none when the style hides the title.
fn legend_title(base: &LegendStyleBase, edge: LegendEdge, vertical: bool, title: &str) -> Option<String> {
    (!hides_title(base, edge, vertical) && !title.is_empty()).then(|| title.to_string())
}

/// A categorical map's legend: Vega's symbol legend over the whole domain, the first `symbolLimit - 1` entries then one
/// "+N more" note.
fn map_key(placed: &Placed, base: LegendStyleBase, title: &str, domain: &[String], fills: &[String], value_field: &str) -> Result<(Option<MapKey>, Option<Diagnostic>), Diagnostic> {
    let Some(Strip { placement, vertical }) = draws_legend(placed, &base)? else { return Ok((None, None)) };
    // An authored `legend.values` picks and orders the entries, each keeping the palette slot its place in the domain gave it
    // (`category_legend_entries`). An entry naming no legend entry is dropped and reported (`legend_values_unresolved`).
    // An empty list draws the title alone.
    let names: Vec<&str> = domain.iter().map(String::as_str).collect();
    let order = legend_order(base.values.as_deref(), &names, None);
    let warning = crate::legend::unresolved_warning(placed.public_id, base.values.as_deref(), &names, None, Some(value_field));
    let fold = fold_symbol_limit(order.len(), base.limit.map_or(SYMBOL_LIMIT, |limit| limit as usize));
    let kept = fold.as_ref().map_or(order.len(), |(kept, _)| kept + 1);
    let mut entries: Vec<(String, String)> = order.iter().take(kept).map(|&slot| (domain[slot].clone(), fills[slot].clone())).collect();
    let folded: Vec<(String, String)> = fold.as_ref().map_or_else(Vec::new, |(kept, _)| order.iter().skip(*kept).map(|&slot| (domain[slot].clone(), fills[slot].clone())).collect());
    // The note takes the first folded entry's slot and its fill, which it never paints.
    if let (Some((_, note)), Some(last)) = (&fold, entries.last_mut()) {
        last.0 = note.clone();
    }
    let stroke = match placed.style.charts.geoshape.marks.geoshape.stroke.as_ref().map(|stroke| &stroke.color) {
        Some(Engine::Value(color)) => Some(color.as_str().to_string()),
        _ => None,
    };
    let run = if vertical { KeyRun::Column } else { KeyRun::Row { domain: domain.to_vec() } };
    let key = MapKey::Symbols(Box::new(SymbolKey { entries, folded, title: legend_title(&base, placement.edge, vertical, title), base, placement, run, stroke, plain: false }));
    Ok((Some(key), warning))
}

/// A gradient map's legend: Vega's color bar on the scale. A `symbol_limit` limits symbols, which a bar has none of: the engine
/// draws the same bar under any limit.
fn gradient_key(placed: &Placed, base: LegendStyleBase, title: &str, scale: &ContinuousColor, target: &ScaleTarget, format: crate::formats::ResolvedFormat) -> Result<Option<MapKey>, Diagnostic> {
    let Some(Strip { placement, vertical }) = draws_legend(placed, &base)? else { return Ok(None) };
    // An authored `legend.values` replaces the ladder, each token read as the number d3's scale coerces it to (`NaN` when it is
    // none). Else both bounds authored, or `nice: false`: the legend labels the scale's ends
    // (`apply_geo_choropleth_legend_endpoint_labels`); a nice scale keeps Vega's ticks. (The engine's third case, `nice` unset
    // under a hidden legend, draws no legend.)
    let ends = authored_ends(&base).or_else(|| ((target.min.is_some() && target.max.is_some()) || target.nice == Some(false)).then(|| vec![scale.lo, scale.hi]));
    Ok(Some(MapKey::Gradient(Box::new(GradientKey { scale: scale.clone(), ends, title: legend_title(&base, placement.edge, vertical, title), base, placement, plain: false, format: Some(format), tick: crate::legend::KeyTick::of(placed.style) }))))
}

/// The geoshape's legend: the board's `charts.key.legend` with the family's patch walked over it (the engine's `merge_legend`).
fn geoshape_legend(placed: &Placed) -> Result<LegendStyleBase, Diagnostic> {
    let style = &placed.style.charts.geoshape;
    let tiers = StyleTiers { own: Tier::default(), family: Tier { legend: Some(&style.geo.keyed.key.legend.base), ..Tier::default() }, charts: &placed.style.charts };
    walked_legend_unexpanded(&tiers).ok_or_else(|| diag::err_internal("the board's total legend ends the legend walk"))
}
