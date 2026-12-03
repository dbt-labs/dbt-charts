//! Geoshape family (`type: map` / `type: geoshape`): a base map, or a choropleth
//! (`emitters/geo.py` `GeoshapeEmitter`). Production hands Vega-Lite a `geoshape`
//! spec; this draws what Vega draws from it:
//!
//! - a background layer of every feature in the neutral fill, then, for a
//!   choropleth, an overlay joined to the rows (`lookup` on the join key, last
//!   row wins, keys compared as JS strings): a quantitative overlay keeps the
//!   features whose row has a number, a nominal one every feature, the
//!   unmatched stroked with no fill;
//! - the projection fitted to the view the way Vega-Lite assembles it
//!   ([`::layout::families::geo::projection`]);
//! - a gradient legend for a quantitative value, a symbol legend for a nominal one.
//!
//! A choropleth's lookup layers carry no link, so neither layer is wrapped; rows that match no
//! feature leave the overlay empty and a quantitative legend over an empty (`NaN`) domain.
//!
//! `bind` holds what the data decides; `layout` fits it to the cell and returns
//! nodes, which `render` prints between the frame and the title.

use ::bind::formats::locale::active_number_locale;
use ::layout::chrome::font::Font;
use ::layout::chrome::title_style::TitleStyle;
use ::layout::scene_path::scene_path;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use d3rs::geojson::{Feature, FeatureCollection, GeoJson};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::js_cell;
use ::layout::families::geo::projection;
use ::bind::geo_source::{decode, Decoded, GeoSource};
use diagnostic::codes;
use crate::conditional::{MarkKind, MarkPatch};
use crate::common::{category_scale_for, series_color, CategoryColorScale, FieldLabels, ResolvedFormat, ScaleTarget, Stroke};
use crate::contract;
use diagnostic::Diagnostic;
use crate::families::color_scale::ContinuousColor;
use d3rs::js_math::js_number_string;
use crate::families::heatmap::{category_legend_entries, CategoryScale};
use crate::families::color_scale::GradientAt;
use crate::families::legend::{color_channel_title, legend_fit_bounds, legend_origin, legend_slide, legend_title_text, slide_block, symbol_legend, vega_legend, LegendConfig, LegendSymbol, VEGA_LEGEND_SYMBOL_LIMIT};
use ::bind::legend::{fold_symbol_limit};
use ::layout::chrome::frame::ChartFrame;
use crate::frame::{ChartFrameExt, FrameTitle};
use crate::href::LinkOpen;
use crate::layout::{Layout, Rect};
use scene::{Attrs, Node, PathCommand, PathData, Role, Shape};
use print::print;
use measure::FontBook;
use crate::vega_fit::Bounds;
use crate::Payload;

/// The slice of a resolved geoshape chart this family reads.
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
    resolved_channels: HashMap<String, Value>,
    style: Style,
    geo_url: String,
    geo_format_type: String,
    geo_feature: Option<String>,
    geo_property: Option<String>,
    geo_join_key: String,
    geo_projection_type: String,
    geo_projection_params: Option<Map<String, Value>>,
    lookup_field: Option<String>,
    value_field: Option<String>,
    #[serde(default)]
    geo_key_format: String,
    #[serde(default)]
    geo_key_examples: Vec<String>,
    #[serde(default)]
    geo_source_name: String,
}

#[derive(Deserialize)]
struct Style {
    geoshape: FamilyStyle,
    tooltip_format: ResolvedFormat,
    /// The strip key's two values print in the value-label format, not the tooltip's.
    #[serde(default)]
    strip_key_format: Option<ResolvedFormat>,
    #[serde(default)]
    strip_key_is_house: bool,
    title_font: Option<Font>,
}

#[derive(Deserialize)]
struct FamilyStyle {
    color: Option<ColorStyle>,
    marks: Marks,
    /// `style.conditional`: per-column rules restyling a region by its own row.
    #[serde(default)]
    conditional: Option<std::collections::BTreeMap<String, Vec<crate::conditional::MarkRule>>>,
    #[serde(default)]
    tints: Option<Value>,
    #[serde(default)]
    no_data_dash: Option<Vec<f64>>,
    #[serde(default)]
    strip_key: Option<bool>,
}

#[derive(Deserialize)]
struct ColorStyle {
    gradient: Option<ScaleTarget>,
}

#[derive(Deserialize)]
struct Marks {
    geoshape: Option<MarkStyle>,
}

#[derive(Deserialize)]
struct MarkStyle {
    fill: Option<String>,
    stroke: Option<Stroke>,
}

/// How the overlay colors its features and what the legend lists.
enum Coloring {
    /// A nominal value: one fill per distinct string, in first-seen order.
    Categories(CategoryScale),
    /// A quantitative value: the scale over the matched values, and the legend
    /// ends it pins (`None`: Vega's own ticks).
    Gradient { scale: ContinuousColor, legend_ends: Option<Vec<String>> },
}

/// An overlay feature and what it paints; a nominal feature no row matched has no fill.
struct Overlay {
    feature: usize,
    fill: Option<String>,
    label: String,
    /// What `style.conditional` sets on this region beyond its fill (already in `fill`).
    patch: MarkPatch,
}

struct Choropleth {
    coloring: Coloring,
    /// Under `tints`: each step's tint and the `steps + 1` values bounding the steps.
    steps: Option<(Vec<String>, Vec<f64>)>,
    overlay: Vec<Overlay>,
    title: String,
}

/// The ramp step of `n` over the values `(lo, hi)`; a range of no width takes the ramp's middle step.
fn tint_step(plan: &::layout::pattern::PatternPlan, n: f64, (lo, hi): (f64, f64)) -> Result<usize, String> {
    if lo == hi {
        return plan.spec().and_then(|spec| spec.steps).map(|steps| steps / 2).ok_or_else(|| "geoshape: tints resolve a ramp's step count (resolver required)".to_string());
    }
    plan.step_of(n, lo, hi)
}

/// The edges of `d` no earlier region stroked, joined into runs; every edge it keeps joins `stroked`.
/// Two regions share an edge when it joins the same two points, in either direction, to 0.01 px.
/// A region sharing none keeps its path as drawn, so its closed corner stays joined.
fn owned_edges(d: &PathData, stroked: &mut HashSet<((i64, i64), (i64, i64))>) -> PathData {
    let mut shared = false;
    let key = |(x, y): (f64, f64)| ((x * 100.0).round() as i64, (y * 100.0).round() as i64);
    let (mut owned, mut start, mut at, mut pen) = (PathData::new(), (0.0, 0.0), (0.0, 0.0), None::<(f64, f64)>);
    let mut edge = |owned: PathData, from: (f64, f64), to: (f64, f64), pen: &mut Option<(f64, f64)>, shared: &mut bool| {
        let (a, b) = (key(from), key(to));
        if a == b {
            return owned;
        }
        if !stroked.insert(if a < b { (a, b) } else { (b, a) }) {
            *shared = true;
            *pen = None;
            return owned;
        }
        let owned = if *pen == Some(from) { owned } else { owned.move_to(from.0, from.1) };
        *pen = Some(to);
        owned.line_to(to.0, to.1)
    };
    for command in d.commands() {
        match *command {
            PathCommand::M(x, y) => (start, at, pen) = ((x, y), (x, y), None),
            PathCommand::L(x, y) => {
                owned = edge(owned, at, (x, y), &mut pen, &mut shared);
                at = (x, y);
            }
            PathCommand::Z => {
                owned = edge(owned, at, start, &mut pen, &mut shared);
                at = start;
            }
            PathCommand::C(.., x, y) | PathCommand::A { x, y, .. } => {
                owned = edge(owned, at, (x, y), &mut pen, &mut shared);
                at = (x, y);
            }
        }
    }
    if shared {
        owned
    } else {
        d.clone()
    }
}

/// What the data decides: the features, the join and the colors.
pub struct Bound {
    resolved: Resolved,
    decoded: Arc<Decoded>,
    choropleth: Option<Choropleth>,
    /// The tints' plan and ink, under `style.tints`.
    tints: Option<(::layout::pattern::PatternPlan, String)>,
    /// The base map's link; a choropleth's overlay carries none.
    href: Option<String>,
}

impl Resolved {
    fn mark(&self) -> Result<&MarkStyle, String> {
        self.style.geoshape.marks.geoshape.as_ref().ok_or_else(|| {
            "geoshape: style.geoshape.marks.geoshape absent (theme required)".to_string()
        })
    }

    /// Vega-Lite clips a map whose projection the author placed (`scale` or `translate`);
    /// a fitted one is unclipped and its ink joins the view bounds.
    fn is_fit(&self) -> bool {
        projection::is_fit(self.geo_projection_params.as_ref())
    }

    /// How far the mark stroke grows the paths' bounds (`boundStroke`): its width, Vega's 1 without one.
    fn stroke_reach(&self) -> Result<f64, String> {
        let stroke = self.mark()?.stroke.as_ref();
        Ok(stroke.and_then(|s| Some((s.color.as_deref()?, s.width.unwrap_or(1.0)))).map_or(0.0, |(color, width)| {
            if color == "transparent" {
                0.0
            } else {
                width
            }
        }))
    }
}

/// A member of a datum as Vega's field accessor reads it: an object's key or a list's index.
fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Array(items) => items.get(key.parse::<usize>().ok()?),
        other => other.get(key),
    }
}

/// Each feature's join key text, read by `geo_join_key`'s dotted path from the datum Vega holds: a GeoJSON
/// item as the document spells it, a TopoJSON feature as `topojson.feature` builds it.
fn join_keys(source: &GeoSource, decoded: &Decoded, path: &str) -> Result<Vec<String>, String> {
    let walk = |root: Option<&Value>| -> Result<String, String> {
        let value = path.split('.').try_fold(root, |value, key| Some(member(value?, key)));
        bind::links::js_string(value.flatten()).map_err(String::from)
    };
    let first = path.split('.').next();
    if matches!(first, Some("id" | "properties")) {
        let rest = path.split_once('.').map(|(_, rest)| rest);
        return decoded
            .features
            .iter()
            .map(|feature| {
                let root = if first == Some("id") { feature.id.as_ref() } else { Some(&feature.properties) };
                let value = rest.map_or(Ok(root), |rest| rest.split('.').try_fold(root, |value, key| Ok::<_, String>(value.and_then(|v| member(v, key)))))?;
                bind::links::js_string(value).map_err(String::from)
            })
            .collect();
    }
    if source.format_type == "json" {
        return decoded.items.iter().map(|item| walk(Some(item))).collect();
    }
    decoded
        .features
        .iter()
        .map(|feature| walk(Some(&serde_json::to_value(feature).map_err(|e| e.to_string())?)))
        .collect()
}

/// `validate_map_lookup_key_contract`: a numeric-keyed source needs a lookup
/// column with at least one integer-like value.
fn check_lookup_key(r: &Resolved, lookup: &str, rows: &[Map<String, Value>]) -> Result<(), Diagnostic> {
    if r.geo_key_format != "numeric" {
        return Ok(());
    }
    let mut samples: Vec<String> = Vec::new();
    for value in rows.iter().filter_map(|row| row.get(lookup)).filter(|v| !v.is_null()) {
        let text = python_str(value);
        if !samples.contains(&text) {
            samples.push(text);
        }
        if samples.len() == 5 {
            break;
        }
    }
    if samples.is_empty() || rows.iter().filter_map(|row| row.get(lookup)).any(is_integer_key) {
        return Ok(());
    }
    let source = [r.geo_source_name.as_str(), r.geo_url.as_str()].into_iter().find(|s| !s.is_empty()).unwrap_or("custom");
    Err(Diagnostic::new(
        &codes::ERR_MAP_LOOKUP_KEY_MISMATCH,
        [
            ("chart_id", json!(r.id)),
            ("geo_source", json!(source)),
            ("geo_key", json!(r.geo_join_key)),
            ("lookup_field", json!(lookup)),
            ("expected_format", json!("numeric")),
            ("expected_samples", json!(r.geo_key_examples)),
            ("query_samples", json!(samples)),
        ],
    ))
}

/// Python's `str(value)` of a JSON cell.
fn python_str(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Value::Number(n) if n.is_f64() => d3rs::py_float::float_repr(n.as_f64().expect("is_f64")),
        other => other.to_string(),
    }
}

/// `utils.is_integer_key_value`.
fn is_integer_key(value: &Value) -> bool {
    match value {
        Value::Number(n) => n.is_i64() || n.is_u64() || n.as_f64().is_some_and(|f| f.fract() == 0.0 && f.is_finite()),
        Value::String(s) => {
            let stripped = s.trim();
            !stripped.is_empty()
                && (stripped.chars().all(|c| c.is_ascii_digit())
                    || stripped.parse::<f64>().is_ok_and(|f| f.is_finite() && f.fract() == 0.0))
        }
        _ => false,
    }
}

/// `+value` as Vega-Lite's quantitative filter reads it (`isValid(x) && isFinite(+x)`).
fn finite_number(value: Option<&Value>) -> Option<f64> {
    match value {
        None | Some(Value::Null) => None,
        cell => Some(js_cell::number(cell)).filter(|n| n.is_finite()),
    }
}

/// Vega-Lite's description of a mark: the color row, then the lookup column.
fn native_label(color: (&str, String), lookup: Option<(&str, String)>) -> String {
    let mut rows = vec![(color.0, color.1)];
    rows.extend(lookup);
    contract::native_label(&rows)
}

/// The card a measure format with an affix writes (`NativeTooltipAffixFeature`): the tooltip list
/// alone, the lookup row then the value row, one `title: value` each, a repeated title kept.
fn affixed_label(value: Option<(&str, String)>, lookup: Option<(&str, String)>) -> String {
    let rows = lookup.into_iter().chain(value);
    rows.map(|(title, text)| format!("{title}: {text}")).collect::<Vec<_>>().join("; ")
}

/// The features a lookup column matches and how each is painted.
fn bind_choropleth(
    types: &column_types::ColumnTypes,
    r: &Resolved,
    tints: Option<&(::layout::pattern::PatternPlan, String)>,
    features: &[Feature],
    keys: &[String],
    rows: &[Map<String, Value>],
    (lookup, value_field): (&str, &str),
) -> Result<Choropleth, Diagnostic> {
    check_lookup_key(r, lookup, rows)?;
    // Vega's lookup index is a JS object: keys are their string coercion (a null key is `"null"`,
    // so a null row joins a feature whose key is null) and the last row of a key wins.
    let mut index: HashMap<String, &Map<String, Value>> = HashMap::new();
    for row in rows {
        index.insert(bind::links::js_string(row.get(lookup))?, row);
    }
    let row_of = |i: usize| index.get(&keys[i]).copied();
    let title = color_channel_title(value_field, &r.legend, &r.field_labels)?;
    let lookup_title = display_text::slug_to_text(lookup).map(|t| r.field_labels.get(lookup).cloned().unwrap_or(t))?;
    let in_data = rows.first().is_some_and(|row| row.contains_key(lookup));
    // Vega-Lite describes the lookup column after the color; an unmatched feature has it null.
    let lookup_row = |row: Option<&Map<String, Value>>| -> Result<Option<(&str, String)>, String> {
        if !in_data || value_field == lookup {
            return Ok(None);
        }
        let text = row.map_or(Ok("null".to_string()), |row| bind::links::js_string(row.get(lookup)))?;
        Ok(Some((lookup_title.as_str(), text)))
    };
    // The tooltip list drops the value row when the value is the lookup column itself.
    let value_title = (value_field != lookup)
        .then(|| display_text::slug_to_text(value_field).map(|t| r.field_labels.get(value_field).cloned().unwrap_or(t)))
        .transpose()?;
    let affixed = r.style.tooltip_format.has_affix();
    // A region's rules read its own joined row; a region no row matched keeps the static style.
    let patch_of = |row: Option<&Map<String, Value>>| -> Result<MarkPatch, String> {
        let patch = match row {
            Some(row) => MarkPatch::of(r.style.geoshape.conditional.as_ref(), row, MarkKind::Geoshape)
                .map_err(|e| format!("geoshape: {e}"))?,
            None => MarkPatch::default(),
        };
        let static_color = r.mark()?.stroke.as_ref().and_then(|s| s.color.as_ref());
        if patch.stroke_w.is_some() && patch.stroke.is_none() && static_color.is_none() {
            return Err("geoshape: a conditional stroke width needs a stroke color".to_string());
        }
        Ok(patch)
    };
    let own_type = ::bind::temporal::infer_vega_type(types, rows, value_field)?;
    let mut overlay = Vec::new();
    let coloring = if own_type == ::bind::temporal::VegaType::Quantitative {
        let gradient = r
            .style
            .geoshape
            .color
            .as_ref()
            .and_then(|c| c.gradient.as_ref())
            .ok_or("geoshape: style.geoshape.color.gradient absent (theme required)")?;
        let mut drawn: Vec<(usize, f64, &Map<String, Value>)> = Vec::new();
        for i in 0..features.len() {
            let Some(row) = row_of(i) else { continue };
            if let Some(n) = finite_number(row.get(value_field)) {
                drawn.push((i, n, row));
            }
        }
        // With no drawn value Vega's color domain is empty: its ends are NaN.
        let (lo, hi) = drawn
            .iter()
            .fold((f64::NAN, f64::NAN), |(lo, hi), &(_, n, _)| (if lo.is_nan() { n } else { lo.min(n) }, if hi.is_nan() { n } else { hi.max(n) }));
        // The python seam derives the same domain from the rows that joined a feature, so the
        // widened ends agree with the baked Vega-Lite scale; no drawn value leaves it empty.
        let extent = (lo.is_finite() && hi.is_finite()).then_some((lo, hi));
        let scale = ContinuousColor::gradient(gradient, extent, (lo, hi), r.legend.visible)?;
        for (feature, n, row) in drawn {
            let label = if affixed {
                let value = value_title.as_deref().map(|t| r.style.tooltip_format.paint_hover(&active_number_locale(), n).map(|text| (t, text))).transpose()?;
                affixed_label(value, lookup_row(Some(row))?)
            } else {
                native_label((&title, ::bind::formats::locale::d3_format("", n)?), lookup_row(Some(row))?)
            };
            let patch = patch_of(Some(row))?;
            let tint = tints.map(|(plan, ink)| plan.step(tint_step(plan, n, (lo, hi))?, ink).map(|paint| paint.color().to_string())).transpose()?;
            let fill = patch.fill.clone().or(tint).unwrap_or_else(|| scale.fill(n));
            overlay.push(Overlay { feature, fill: Some(fill), label, patch });
        }
        // Tints read as steps: the key lists each step's tint from its lower bound.
        if let Some((plan, ink)) = tints {
            // With no drawn value every region is no data and there is nothing to key.
            if !lo.is_finite() || !hi.is_finite() {
                let coloring = Coloring::Categories(CategoryScale::plain(Vec::new(), Vec::new()));
                return Ok(Choropleth { coloring, steps: Some((Vec::new(), Vec::new())), overlay, title });
            }
            // One value is one step, the ramp's middle, and the key names the value once.
            if lo == hi {
                let fill = plan.step(tint_step(plan, lo, (lo, hi))?, ink)?.color().to_string();
                let label = r.style.tooltip_format.paint(&active_number_locale(), lo)?;
                let coloring = Coloring::Categories(CategoryScale::plain(vec![label], vec![fill.clone()]));
                return Ok(Choropleth { coloring, steps: Some((vec![fill], vec![lo, hi])), overlay, title });
            }
            let steps = plan.spec().and_then(|spec| spec.steps).ok_or("geoshape: tints resolve a ramp's step count (resolver required)")?;
            let bounds: Vec<f64> = (0..=steps).map(|i| lo + (hi - lo) * i as f64 / steps as f64).collect();
            let fills = (0..steps).map(|i| plan.step(i, ink).map(|paint| paint.color().to_string())).collect::<Result<Vec<_>, _>>()?;
            let labels = bounds[..steps].iter().map(|&from| r.style.tooltip_format.paint(&active_number_locale(), from)).collect::<Result<Vec<_>, _>>()?;
            let coloring = Coloring::Categories(CategoryScale::plain(labels, fills.clone()));
            return Ok(Choropleth { coloring, steps: Some((fills, bounds)), overlay, title });
        }
        // Both bounds authored, or `nice: false`: the legend labels the scale's ends
        // (`apply_geo_choropleth_legend_endpoint_labels`); a nice scale keeps Vega's ticks.
        let legend_ends = (r.legend.values.is_none()
            && (gradient.domain.is_some_and(|d| d.min.is_some() && d.max.is_some()) || gradient.nice == Some(false) || (gradient.nice.is_none() && !r.legend.visible)))
            .then(|| vec![js_number_string(scale.lo), js_number_string(scale.hi)]);
        Coloring::Gradient { scale, legend_ends }
    } else {
        let mut domain: Vec<String> = Vec::new();
        // Production's domain holds the text cells alone: a cell of any other kind keeps no fill.
        for row in rows {
            if let Some(Value::String(s)) = row.get(value_field) {
                if !domain.contains(s) {
                    domain.push(s.clone());
                }
            }
        }
        let scale = category_scale_for(&r.category_colors, value_field);
        let fills = domain.iter().map(|v| series_color(v, &domain, &r.palette, scale, &::layout::pattern::PatternPlan::default()).map(::layout::pattern::Paint::into_color)).collect::<Result<Vec<_>, _>>()?;
        for i in 0..features.len() {
            let (fill, value, row) = match row_of(i) {
                Some(row) => match row.get(value_field) {
                    Some(Value::String(value)) => {
                        let slot = domain.iter().position(|d| d == value).expect("the domain holds every text cell");
                        (Some(fills[slot].clone()), value.clone(), Some(row))
                    }
                    Some(other) => (None, js_cell::description(other), Some(row)),
                    None => (None, "undefined".to_string(), Some(row)),
                },
                None => (None, "null".to_string(), None),
            };
            let label = if affixed {
                let value = value_title.as_deref().map(|t| (t, value));
                affixed_label(value, lookup_row(row)?)
            } else {
                native_label((&title, value), lookup_row(row)?)
            };
            let patch = patch_of(row)?;
            let fill = patch.fill.clone().or(fill);
            overlay.push(Overlay { feature: i, fill, label, patch });
        }
        Coloring::Categories(CategoryScale::plain(domain, fills))
    };
    Ok(Choropleth { coloring, steps: None, overlay, title: legend_title_text(value_field, &r.legend, &r.field_labels)? })
}

/// Decode the chart's geometry, join its rows and assign colors.
pub fn bind(payload: &Payload) -> Result<Bound, Diagnostic> {
    let resolved: Resolved =
        Deserialize::deserialize(&payload.resolved).map_err(|e| format!("geoshape payload: {e}"))?;
    let geometries = payload.geometries.as_ref().ok_or_else(|| {
        format!("geoshape: payload.geometries is absent; geo_url {:?} needs its document", resolved.geo_url)
    })?;
    let source = GeoSource {
        role: "geoshape",
        url: &resolved.geo_url,
        format_type: &resolved.geo_format_type,
        feature: resolved.geo_feature.as_deref(),
        property: resolved.geo_property.as_deref(),
        name: &resolved.geo_source_name,
    };
    if source.format_type == "json" && source.property.is_none() {
        // Vega reads the whole document as one datum and draws nothing; production turns an empty chart that
        // shows a value into an error and otherwise ships the blank chart.
        if resolved.value_field.as_deref().is_none_or(|f| payload.rows.iter().any(|row| js_cell::has_ink(row.get(f)))) {
            return Err(payload.painted_no_marks());
        }
        return Err(diagnostic::refuse!("a json geo source with no geo_property and no value ink draws a blank chart that is not supported").into());
    }
    let decoded = decode(&source, geometries)?;
    resolved.mark()?;
    let tints = match (&resolved.style.geoshape.tints, &resolved.style.geoshape.no_data_dash) {
        (None, None) => None,
        (None, Some(_)) => return Err("geoshape: `no_data_dash` draws in the `tints` ink, and `tints` is unset".into()),
        (Some(_), _) => {
            let plan = crate::pattern::plan(&payload.resolved)?.tinted();
            plan.refuse_unsequential_tints()?;
            let ink = plan.spec().and_then(|spec| spec.color.clone()).ok_or("geoshape: `tints` resolve a pattern ink (resolver required)")?;
            Some((plan, ink))
        }
    };
    let rows: Vec<Map<String, Value>> = payload.rows.iter().map(js_cell::normalized).collect();
    let rows = &rows[..];
    let has_color_channel = resolved.resolved_channels.contains_key("color");
    let choropleth = match (&resolved.lookup_field, &resolved.value_field) {
        (Some(lookup), value) if !rows.is_empty() && (value.is_some() || has_color_channel) => {
            let value = value.as_deref().ok_or("geoshape: value_field absent (resolver required)")?;
            let keys = join_keys(&source, &decoded, &resolved.geo_join_key)?;
            Some(bind_choropleth(&payload.schema.rows, &resolved, tints.as_ref(), &decoded.features, &keys, rows, (lookup, value))?)
        }
        _ => None,
    };
    // Production builds the link for either map, but only a base map's layer carries it: a
    // choropleth's lookup layers drop it. The template is still checked, so a channel the chart
    // lacks raises as it does there.
    let color_field = resolved.resolved_channels.get("color").and_then(|c| c.get("data_field")).and_then(Value::as_str);
    let href = match &resolved.link {
        Some(template) => {
            crate::href::refuse_row_columns(template, "a geoshape's link")?;
            let href = bind::links::expand_channels(template, |channel| match (channel, color_field) {
                ("color", Some(_)) if choropleth.is_some() => Ok(String::new()),
                _ => Err(Diagnostic::refused(format!("link template references channel '{{{{ {channel} }}}}' but a geoshape has no '{channel}' encoding"))),
            })?;
            if choropleth.is_some() {
                None
            } else {
                let href = match &payload.link_context {
                    Some(ctx) => ctx.resolve(&href),
                    None => href,
                };
                bind::links::checked_href(&href).map_err(|refusal| refusal.to_string())?;
                Some(href)
            }
        }
        None => None,
    };
    Ok(Bound { resolved, decoded, choropleth, tints, href })
}

/// The legend a layout draws.
enum LegendPlan<'a> {
    Symbols { entries: Vec<crate::families::legend::LegendEntry<'a>>, legend: crate::families::legend::VegaLegend },
    Gradient { scale: &'a ContinuousColor, ends: Option<&'a [String]> },
}

/// Fit the bound map to the frame: the plot rect, the paths, the legend.
pub fn layout(bound: &Bound, frame: &ChartFrame, title: &FrameTitle, fonts: &FontBook) -> Result<Layout, Diagnostic> {
    let r = &bound.resolved;
    let mark = r.mark()?;
    let reach = r.stroke_reach()?;
    let fit = r.is_fit();
    // The overlay's features are the background's, so fitting the background fits both.
    let fitter = projection::Fitter::new(
        &r.geo_projection_type,
        r.geo_projection_params.as_ref(),
        vec![GeoJson::FeatureCollection(FeatureCollection { features: bound.decoded.features.clone() })],
    );

    let grad_id = format!("geo_grad-{}", contract::scoped_id(&r.id));
    let strip_on = r.style.geoshape.strip_key == Some(true);
    let legend_visible = r.legend.visible && !strip_on;
    let strip = if strip_on {
        let (fills, bounds) = bound
            .choropleth
            .as_ref()
            .and_then(|c| c.steps.as_ref())
            .ok_or("geoshape: a `strip_key` steps the `tints` of a numeric value, and the map has none")?;
        let format = r.style.strip_key_format.as_ref().ok_or("geoshape: a strip key labels values in `strip_key_format` (resolver required)")?;
        let end = |v: f64| crate::common::format_mark_label(Some(format), v, r.style.strip_key_is_house);
        let title = bound.choropleth.as_ref().map_or("", |c| c.title.as_str());
        match (bounds.first(), bounds.last()) {
            (Some(lo), Some(hi)) => Some(::layout::plot::strip_key::StripKey::in_font(fills, [end(*lo)?, end(*hi)?], title, &r.legend.label.font, fonts)?.fits(frame.avail_w())?),
            _ => None,
        }
    } else {
        None
    };
    let strip_h = strip.as_ref().map_or(0.0, |s| s.height);
    // An authored `symbol.shape` takes the mark's stroke; a mark with none draws the shape fill-only.
    let default_symbol = match (r.legend.symbol.shape.as_deref(), mark.stroke.as_ref().and_then(|s| s.color.as_deref())) {
        (None, None) => LegendSymbol::FilledCircle,
        (_, Some(stroke)) => LegendSymbol::BorderedCircle(stroke),
        (Some(_), None) => LegendSymbol::FilledShape,
    };
    let symbol_entries;
    let (folded_label, folded_entries);
    let plan = match bound.choropleth.as_ref().filter(|_| legend_visible) {
        Some(Choropleth { coloring: Coloring::Categories(scale), title, .. }) => {
            symbol_entries = category_legend_entries(scale, r.legend.values.as_deref());
            let mut entries: Vec<_> = symbol_entries
                .iter()
                .map(|e| crate::families::legend::LegendEntry { symbol: Some(default_symbol), ..*e })
                .collect();
            if let Some((kept, label)) =
                fold_symbol_limit(entries.len(), r.legend.limit.unwrap_or(VEGA_LEGEND_SYMBOL_LIMIT) as usize)
            {
                folded_label = label;
                folded_entries = entries.split_off(kept);
                entries.push(crate::families::legend::LegendEntry { label: &folded_label, symbol: Some(LegendSymbol::Overflow(&folded_entries)), ..folded_entries[0] });
            }
            let legend = vega_legend(&entries, false, title, &r.legend, fonts)?;
            Some(LegendPlan::Symbols { entries, legend })
        }
        Some(Choropleth { coloring: Coloring::Gradient { scale, legend_ends }, .. }) => {
            Some(LegendPlan::Gradient { scale, ends: legend_ends.as_deref() })
        }
        None => None,
    };
    let legend_title = bound.choropleth.as_ref().map_or("", |c| c.title.as_str());

    // The legend's box at plot size `(pw, ph)`.
    let legend_size = |pw: f64, ph: f64| -> Result<Option<(f64, f64)>, Diagnostic> {
        Ok(match &plan {
            None => None,
            Some(LegendPlan::Symbols { legend, .. }) => Some((legend.box_w, legend.box_h())),
            Some(LegendPlan::Gradient { scale, ends }) => {
                let at = GradientAt::with_ends(&r.legend, None, scale, (pw, ph), *ends)?;
                let legend = at.legend(&r.legend, scale, &grad_id, legend_title, fonts)?;
                Some((legend.box_width(at.length), legend.height(at.length)))
            }
        })
    };

    let mut legend_xy = (0.0, 0.0);
    let mut failure: Option<Diagnostic> = None;
    let mut ink = |pw: f64, ph: f64, b: &mut Bounds| -> Result<(), Diagnostic> {
        if fit {
            let [[x0, y0], [x1, y1]] = fitter.layer_bounds((pw, ph))?;
            b.union(&Bounds::new(x0, y0, x1, y1).expand(reach));
        }
        if let Some(size) = legend_size(pw, ph)? {
            legend_xy = legend_origin(&r.legend.position, (0.0, pw), (0.0, ph), (pw, ph), size);
            if let Some(extent) = legend_fit_bounds(&r.legend.position, legend_xy, size) {
                b.union(&extent);
            }
        }
        Ok(())
    };
    let m = frame.fit(title, |pw, ph, b| {
        b.union(&Bounds::new(0.0, -strip_h, 0.0, 0.0));
        if failure.is_none() {
            failure = ink(pw, ph, b).err();
        }
    });
    if let Some(error) = failure {
        return Err(error);
    }
    let (plot_left, plot_top) = frame.origin(&m);
    let (plot_w, plot_h) = (m.plot_w, m.plot_h);
    let strip_nodes = strip.as_ref().map(|s| s.nodes((frame.pad.0, plot_top - strip_h))).unwrap_or_default();
    let path = fitter.at((plot_w, plot_h))?.into_path((!fit).then_some((plot_w, plot_h)));
    let paths: Vec<Option<PathData>> =
        bound.decoded.features.iter().map(|f| path.path(&GeoJson::Feature(f.clone())).map(|d| d.map(|d| scene_path(&d)))).collect::<Result<_, _>>()?;

    let clip_ids = ["geo-clip-0", "geo-clip-1"].map(|id| format!("{id}-{}", contract::scoped_id(&r.id)));
    let link_attrs = bound.href.as_deref().map(|url| {
        let attrs = Attrs::new().set("href", url);
        let attrs = r.link_open.open_attr().map_or(attrs.clone(), |open| attrs.set("data-dbt-link-open", open));
        r.link_open.target().map_or(attrs.clone(), |target| attrs.set("target", target))
    });
    // A feature the projection draws nothing of (an `albersUsa` territory outside its insets) has no
    // mark: a path with no geometry is invalid output.
    let item_role = display_text::language::tr("aria.role_geoshape", None, &[])?;
    let no_patch = MarkPatch::default();
    let shape = |layer: usize, feature: usize, d: &PathData, label: Option<&str>, fill: Option<&str>, patch: &MarkPatch| {
        let mut attrs = Attrs::new();
        if let Some(label) = label {
            attrs = attrs
                .set("aria-label", label)
                .set("role", "graphics-symbol")
                .set("aria-roledescription", item_role.as_str());
        }
        if let Some(fill) = fill {
            attrs = attrs.set("fill", fill);
        }
        let stroke_color = patch.stroke.as_deref().or(mark.stroke.as_ref().and_then(|s| s.color.as_deref()));
        if let Some(color) = stroke_color {
            attrs = attrs.set("stroke", color);
            if let Some(width) = patch.stroke_w.or(mark.stroke.as_ref().and_then(|s| s.width)) {
                attrs = attrs.num("stroke-width", width);
            }
        }
        let role = Role::Mark { layer, series: None, datum: Some(feature) };
        let path = Node::path(role, d.clone(), attrs).translate(0.0, 0.0);
        match &link_attrs {
            Some(attrs) => Node::new(Role::Chrome, attrs.clone(), Shape::Link(vec![path])),
            None => path,
        }
    };
    let layered = bound.choropleth.is_some();
    let group = |layer: usize, name: &str, clip: Option<&str>, described: bool, children: Vec<Node>| -> Result<Node, Diagnostic> {
        // Regions sit on the canvas, so only the mask matters: the undercoat has nothing to cut.
        let knocked = crate::knockout::knock_out(
            children,
            &r.canvas,
            &format!("ko{layer}"),
            &contract::scoped_id(&r.id),
            (0.0, 0.0, plot_w, plot_h),
        );
        let mut attrs = Attrs::new().set("class", format!("mark-shape role-mark {name}"));
        let mut marks = knocked.marks;
        if let Some(id) = clip.filter(|_| !fit) {
            let url = format!("url(#{id})");
            // A masked layer carries the clip on its masked group (`knockout::clip`).
            if marks.iter().any(|node| node.attrs.get("mask").is_some()) {
                marks = crate::knockout::clip(marks, &url);
            } else {
                attrs = attrs.set("clip-path", url);
            }
        }
        let role = if described { "graphics-object" } else { "graphics-symbol" };
        let container = display_text::language::tr("aria.container_shape", None, &[])?;
        Ok(Node::group(Role::Chrome, attrs.set("role", role).set("aria-roledescription", container), marks))
    };
    let valued: std::collections::HashSet<usize> =
        bound.choropleth.iter().flat_map(|c| c.overlay.iter().filter(|o| o.fill.is_some()).map(|o| o.feature)).collect();
    let no_data_dash = r.style.geoshape.no_data_dash.as_ref().map(|dash| dash.iter().map(|d| js_number_string(*d)).collect::<Vec<_>>().join(" "));
    let no_data = no_data_dash.as_ref().zip(bound.tints.as_ref().map(|(_, ink)| ink));
    // A region with no value is its outline alone, dashed in the tints ink. It paints after every
    // fill and border, or a neighbor's fill and canvas gap cover it.
    let (mut outlines, mut background) = (Vec::new(), Vec::new());
    let mut stroked = HashSet::new();
    for (i, d) in paths.iter().enumerate() {
        let Some(d) = d else { continue };
        match no_data.filter(|_| !valued.contains(&i)) {
            Some((dash, ink)) => {
                // A border two regions share is stroked once, by the first, or the dashes of the two overlap.
                let owned = owned_edges(d, &mut stroked);
                if owned.commands().is_empty() {
                    continue;
                }
                let attrs = Attrs::new().set("fill", "none").set("stroke", ink).num("stroke-width", 1.0).set("stroke-dasharray", dash.as_str());
                outlines.push(Node::path(Role::Mark { layer: 0, series: None, datum: Some(i) }, owned, attrs).translate(0.0, 0.0));
            }
            None => background.push(shape(0, i, d, None, mark.fill.as_deref(), &no_patch)),
        }
    }
    let mut layers = Vec::new();
    if let Some(choropleth) = &bound.choropleth {
        layers.push(group(0, if layered { "layer_0_marks" } else { "marks" }, Some(&clip_ids[0]), false, background)?);
        let overlay: Vec<Node> = choropleth
            .overlay
            .iter()
            .filter_map(|o| {
                paths[o.feature].as_ref().map(|d| shape(1, o.feature, d, Some(&o.label), o.fill.as_deref(), &o.patch))
            })
            .collect();
        layers.push(group(1, "layer_1_marks", Some(&clip_ids[1]), true, overlay)?);
        if !outlines.is_empty() {
            // Outside the knockout mask, which would cut the outlines along every shared border.
            let mut attrs = Attrs::new().set("class", "mark-shape role-mark layer_2_marks");
            if !fit {
                attrs = attrs.set("clip-path", format!("url(#{})", clip_ids[1]));
            }
            layers.push(Node::group(Role::Chrome, attrs, outlines));
        }
    } else {
        background.append(&mut outlines);
        layers.push(group(0, if layered { "layer_0_marks" } else { "marks" }, Some(&clip_ids[0]), false, background)?);
    }
    let mut nodes = vec![Node::group(Role::Chrome, Attrs::new(), layers).translate(plot_left, plot_top)];
    nodes.extend(strip_nodes);

    let (leg_x, leg_y) = (plot_left + legend_xy.0, plot_top + legend_xy.1);
    let slide = |size: (f64, f64)| slide_block(&r.id, &r.legend.position, size, (plot_w, plot_h));
    match &plan {
        Some(LegendPlan::Symbols { entries, legend }) => {
            let (dx, dy) = legend_slide(&r.id, &r.legend.position, legend, (plot_w, plot_h))?;
            nodes.push(symbol_legend(entries, legend, &r.legend, default_symbol, leg_x + dx, leg_y + dy, false, r.canvas.as_str()));
        }
        Some(LegendPlan::Gradient { scale, ends }) => {
            let at = GradientAt::with_ends(&r.legend, None, scale, (plot_w, plot_h), *ends)?;
            let legend = at.legend(&r.legend, scale, &grad_id, legend_title, fonts)?;
            let (dx, dy) = slide((legend.box_width(at.length), legend.height(at.length)))?;
            nodes.extend(legend.nodes(leg_x + dx, leg_y + dy, at.length, r.canvas.as_str()));
        }
        None => {}
    }
    if !fit {
        let clip = |id: &String| {
            let area = Node::rect(Role::Chrome, (0.0, 0.0, plot_w, plot_h), Attrs::new());
            Node::new(Role::Chrome, Attrs::new().set("id", id.as_str()), Shape::ClipPath(vec![area]))
        };
        let used = if layered { &clip_ids[..] } else { &clip_ids[..1] };
        nodes.push(Node::new(Role::Chrome, Attrs::new(), Shape::Defs(used.iter().map(clip).collect())));
    }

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

    #[test]
    fn an_integer_key_is_a_whole_number_in_any_spelling() {
        for yes in [json!(6), json!(6.0), json!("6"), json!(" 06 "), json!("6.0"), json!("1e3")] {
            assert!(is_integer_key(&yes), "{yes}");
        }
        for no in [json!(6.5), json!("CA"), json!(""), json!(" "), json!("nan"), json!("inf"), json!(true), json!(null)] {
            assert!(!is_integer_key(&no), "{no}");
        }
    }

    #[test]
    fn a_join_key_is_the_text_javascript_indexes_by() {
        let key = |v: Option<Value>| bind::links::js_string(v.as_ref());
        assert_eq!(key(Some(json!(9))).unwrap(), "9");
        assert_eq!(key(Some(json!(9.0))).unwrap(), "9");
        assert_eq!(key(Some(json!("09"))).unwrap(), "09");
        assert_eq!(key(Some(json!(null))).unwrap(), "null");
        assert_eq!(key(None).unwrap(), "undefined");
        assert!(key(Some(json!([1]))).unwrap_err().contains("not a scalar"));
    }

    #[test]
    fn a_quantitative_value_is_valid_when_plus_x_is_finite() {
        let number = |v: Value| finite_number(Some(&v));
        assert_eq!(number(json!(2.5)), Some(2.5));
        assert_eq!(number(json!("12")), Some(12.0));
        assert_eq!(number(json!("")), Some(0.0));
        assert_eq!(number(json!(true)), Some(1.0));
        assert_eq!(number(json!("abc")), None);
        assert_eq!(number(json!(null)), None);
        assert_eq!(finite_number(None), None);
        assert_eq!(finite_number(Some(&json!([5]))), Some(5.0));
        assert_eq!(finite_number(Some(&json!([1, 2]))), None);
    }

    #[test]
    fn python_prints_a_cell_the_way_str_does() {
        assert_eq!(python_str(&json!(6)), "6");
        assert_eq!(python_str(&json!(6.0)), "6.0");
        assert_eq!(python_str(&json!(true)), "True");
        assert_eq!(python_str(&json!("CA")), "CA");
    }

    #[test]
    fn a_description_lists_the_color_then_the_lookup_column() {
        assert_eq!(native_label(("Rate", "4.1".into()), Some(("State", "9".into()))), "Rate: 4.1; State: 9");
        assert_eq!(native_label(("Rate", "4.1".into()), None), "Rate: 4.1");
        assert_eq!(affixed_label(Some(("Rate", "4.1 %".into())), Some(("State", "9".into()))), "State: 9; Rate: 4.1 %");
        assert_eq!(affixed_label(None, Some(("State", "9".into()))), "State: 9");
    }
}
