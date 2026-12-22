//! A layer's own value axis (`axis_y`), shared by every base a layer stands on
//! `YSides`, `ScaledLayer::axis`, `DualAxisTitles`).
//!
//! Once any layer pins `axis_y.position`, every layer owns a scale and an axis (`resolve.scale.y: independent`): a pinned one on
//! its side, the rest on the free side (left unless every pin is left), and the base's axis on the right only when every layer's
//! resolved side is left. A layer's scale is computed once from its own marks, never the negotiated plot size: the zero-anchored
//! extent niced at d3's count of 10 (or the authored `scale.domain`, verbatim), its rungs at the layer's own `ticks.count`, else the
//! base axis's, labeled by the layer's own `labels.format` (else the format its query declares for its `y:`) or else the base's. The axis itself is the base's template: its title is
//! the layer's own (else the layer's name), its grid and text colors the layer's own `color:`.
//!
//! A house SI `labels.format` prints each rung by its own magnitude (`ladderless_tick_label`); a descending authored domain stays
//! descending (its ladder starts at the authored first end).

use crate::context::Context;
use board_model::board::Board;
use board_model::chart::{ChartQuery, LayerQuery};
use column_types::Dataset;
use board_model::ids::QueryId;
use board_model::rule::Auto;
use board_model::style::axis::YAxisPosition;
use diagnostic::{diag, Diagnostic};
use pyrepr::py_str_repr;
use model_core::{Engine, Tri};

use crate::bound::{Authored, Extent, AxisStyle, AxisStyles, Line, Scale, Side as Edge, Ladder, Title, ValueDomain, ValueScale, Zero};
use crate::plot::domain::effective_domain;
use crate::derived::Placed;
use crate::families::cartesian::{self, Prelude};
use crate::formats::{Notation, authored_over, column_format, AuthoredFormat, Formats, Kind, ResolvedFormat, Tiers};
use crate::kpi::declared_column_format;
use crate::layers::{self, Layer};
use crate::plot::domain::{self, Count};
use crate::plot::zero;

/// One layer as its axis reads it: its authored `axis_y`, its name and the reach of its marks on its own scale (its values, or its
/// bar and area piles' ends).
pub struct Own<'a> {
    pub layer: Layer<'a>,
    pub name: &'a str,
    pub values: Vec<f64>,
    /// The layer's one ink, which an `axis_y.color: auto` takes; none for a layer colored by a field.
    pub ink: Option<&'a str>,
    /// The format its query declares for its `y:` column ([`declared`]).
    pub declared: Option<&'a AuthoredFormat>,
}

/// The authored `scale.domain` of a layer's own axis, as its sorted ends.
fn domain_of(own: &Own<'_>) -> Option<(f64, f64)> {
    let pair = own.layer.base().axis_y.as_ref()?.scale.as_ref()?.domain.as_ref()?;
    let (lo, hi) = (pair.min.get(), pair.max.get());
    Some((lo.min(hi), lo.max(hi)))
}

/// Whether a value of the layer leaves its own authored domain (`LayerAxis::cut` other than `Within`).
pub fn leaves(own: &Own<'_>) -> bool {
    domain_of(own).is_some_and(|(lo, hi)| own.values.iter().any(|value| !(lo..=hi).contains(value)))
}

/// Whether the layer's marks are cut off at the plot edge where they leave its domain (`DomainCut::Clip`): a layer whose scale clips.
/// A layer that lets its marks run past the plot (`clip: false`) draws them there unclipped, and its ink joins the plot's fit.
pub fn clips(own: &Own<'_>) -> bool {
    leaves(own) && own.layer.base().axis_y.as_ref().and_then(|axis| axis.scale.as_ref()).is_some_and(|scale| scale.clip)
}

/// A domain end as its author wrote it: a whole number prints without a fraction, as Python prints an authored int.
fn authored_end(value: f64) -> serde_json::Value {
    if value.fract() == 0.0 && value.abs() < 1e15 { serde_json::Value::from(value as i64) } else { serde_json::Value::from(value) }
}

/// `WARN-LAYER-DATA-OUTSIDE-DOMAIN` for the series `column` whose values span `data` over the pinned y pair `domain`: anchored on the layer's own
/// `axis_y.scale.domain` when `layer` is its index, else on the chart's `style.axis_y.scale.continuous.domain`.
pub fn cut_warning(chart_id: &str, column: &str, data: (f64, f64), domain: (f64, f64), layer: Option<usize>) -> Diagnostic {
    let (lo, hi) = (domain.0.min(domain.1), domain.0.max(domain.1));
    let path = match layer {
        Some(at) => ["charts", chart_id, "layers", &at.to_string(), "axis_y", "scale", "domain"].map(String::from).to_vec(),
        None => ["charts", chart_id, "style", "axis_y", "scale", "continuous", "domain"].map(String::from).to_vec(),
    };
    diag::warn_layer_data_outside_domain(chart_id, column, data.0, data.1, authored_end(lo), authored_end(hi)).at_path(diagnostic::ModelPath(path)).with_field(column)
}

/// `WARN-DATA-OUTSIDE-X-DOMAIN` for the base column whose `values` leave the authored x pair `domain`, `None` when all lie inside it.
/// A time x's values and pair are days, which the warning prints as ISO dates.
pub fn x_cut_warning(chart_id: &str, column: &str, values: impl IntoIterator<Item = f64>, domain: (f64, f64), dated: bool) -> Result<Option<Diagnostic>, Diagnostic> {
    let (lo, hi) = (domain.0.min(domain.1), domain.0.max(domain.1));
    let (min, max) = values.into_iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
    if min.is_infinite() || (lo <= min && max <= hi) {
        return Ok(None);
    }
    // An end left open (`±inf`) is the data's own: it cuts nothing, and prints as the extent it fits.
    let (lo, hi) = (if lo.is_infinite() { min } else { lo }, if hi.is_infinite() { max } else { hi });
    let end = |value: f64| -> Result<serde_json::Value, Diagnostic> {
        if dated { crate::annotation::day_text(value).map(serde_json::Value::from) } else { Ok(authored_end(value)) }
    };
    let path = ["charts", chart_id, "style", "axis_x", "scale", "continuous", "domain"].map(String::from).to_vec();
    Ok(Some(diag::warn_data_outside_x_domain(chart_id, column, end(min)?, end(max)?, end(lo)?, end(hi)?).at_path(diagnostic::ModelPath(path)).with_field(column)))
}

/// One warning per chart, column and domain: the findings of one chart that share them (a panel or color group each) fold into one that spans
/// all their values, in the order the first was found.
pub fn merge_cuts(found: &mut Vec<Diagnostic>) {
    let code = diagnostic::codes::WARN_LAYER_DATA_OUTSIDE_DOMAIN.id;
    let key = |d: &Diagnostic| ["chart_id", "layer_col", "lo", "hi"].map(|name| d.params.get(name).cloned());
    let mut merged: Vec<Diagnostic> = Vec::new();
    for next in std::mem::take(found) {
        let same = if next.code == code { merged.iter().position(|seen| seen.code == code && key(seen) == key(&next)) } else { None };
        let Some(at) = same else {
            merged.push(next);
            continue;
        };
        let bound = |d: &Diagnostic, name: &str| d.params.get(name).and_then(serde_json::Value::as_f64);
        if let (Some(a_min), Some(b_min), Some(a_max), Some(b_max)) = (bound(&merged[at], "data_min"), bound(&next, "data_min"), bound(&merged[at], "data_max"), bound(&next, "data_max")) {
            merged[at].params.insert("data_min", serde_json::Value::from(a_min.min(b_min)));
            merged[at].params.insert("data_max", serde_json::Value::from(a_max.max(b_max)));
        }
    }
    *found = merged;
}

/// `layer_data_outside_domain`: one warning per layer whose clipped own domain hides some of its values, anchored on that domain.
pub fn outside_domain_warnings(chart_id: &str, layers: &[Own<'_>]) -> Vec<Diagnostic> {
    layers
        .iter()
        .enumerate()
        .filter(|(_, own)| clips(own))
        .filter_map(|(at, own)| {
            let domain = domain_of(own)?;
            let y = own.layer.base().y.as_deref()?;
            let data = own.values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), value| (a.min(*value), b.max(*value)));
            Some(cut_warning(chart_id, y, data, domain, Some(at)))
        })
        .collect()
}

/// The same law over a chart the engine did not draw, read from its rows: the base series against its authored y pair `base_domain`, and,
/// where a layer pins a side, each layer that clips at its own pair. A layer reads its own query's rows, else the chart's.
pub fn refused_cuts(chart_id: &str, chart: &board_model::chart::Chart, base_domain: Option<(f64, f64)>, run: &crate::run::RunResult, id: &board_model::ids::ChartId) -> Result<Vec<Diagnostic>, Diagnostic> {
    use board_model::chart::{Chart, Columns};
    use crate::rows::coerce_numeric_cell;
    let (fields, layers, base_scale) = match chart {
        Chart::Line(c) => (&c.cartesian, &c.layers, true),
        Chart::Area(c) => (&c.cartesian, &c.layers, true),
        Chart::Scatter(c) => (&c.cartesian, &c.layers, true),
        Chart::Bar(c) => (&c.cartesian, &c.layers, false),
        _ => return Ok(Vec::new()),
    };
    let Some(query) = crate::query_id(chart)? else { return Ok(Vec::new()) };
    let base = run.dataset(query, id)?;
    let rows = base.rows.as_slice();
    let spans = |rows: &[serde_json::Map<String, serde_json::Value>], column: &str| {
        let values: Vec<f64> = rows.iter().filter_map(|row| coerce_numeric_cell(row.get(column))).collect();
        (!values.is_empty()).then(|| values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), value| (a.min(*value), b.max(*value))))
    };
    let mut found = Vec::new();
    if let (true, Some(domain), Some(Columns::One(y))) = (base_scale, base_domain, &fields.y) {
        let (lo, hi) = (domain.0.min(domain.1), domain.0.max(domain.1));
        if let Some(data) = spans(rows, y.as_str()).filter(|data| data.0 < lo || data.1 > hi) {
            found.push(cut_warning(chart_id, y.as_str(), data, domain, None));
        }
    }
    let drawn = layers::drawn_layers(layers);
    if !pins_a_side(&drawn) {
        return Ok(found);
    }
    for (at, layer) in drawn.iter().enumerate() {
        let own = layer.base();
        let (Some(y), Some(scale)) = (own.y.as_deref(), own.axis_y.as_ref().and_then(|axis| axis.scale.as_ref())) else { continue };
        let Some(pair) = scale.domain.as_ref().filter(|_| scale.clip) else { continue };
        let domain = (pair.min.get(), pair.max.get());
        let (lo, hi) = (domain.0.min(domain.1), domain.0.max(domain.1));
        let layer_rows = crate::layers::layer_dataset(id, *layer, base, run)?.rows.as_slice();
        if let Some(data) = spans(layer_rows, y).filter(|data| data.0 < lo || data.1 > hi) {
            found.push(cut_warning(chart_id, y, data, domain, Some(at)));
        }
    }
    Ok(found)
}

/// A series whose drawn band is under this share of the shared axis is crushed (`layered_chart_shared_y_axis_scale_mismatch`).
const CRUSHED_REACH: f64 = 0.06;

/// One y series a layered chart compares: where it was authored, its column and the lowest and highest of its values.
pub struct YSeries {
    pub path: Vec<String>,
    pub col: String,
    pub lo: f64,
    pub hi: f64,
}

/// The series' place on the shared axis: the one whose drawn band (zero to its values, clipped to the axis) is the smallest share of
/// the axis `domain` gives the series' joint extent, when it is under [`CRUSHED_REACH`] (`layered_chart_shared_y_axis_scale_mismatch`'s rule). The comparison axis always
/// includes zero: a series is crushed by its magnitude against the other, never by how close it sits to a zoomed axis's floor.
pub fn crushed_series(chart_id: &str, series: &[YSeries], domain: impl Fn((f64, f64)) -> Option<(f64, f64)>) -> Option<Diagnostic> {
    if series.len() < 2 {
        return None;
    }
    let data = series.iter().fold(None, |data: Option<(f64, f64)>, s| Some(data.map_or((s.lo, s.hi), |(a, b)| (a.min(s.lo), b.max(s.hi)))));
    let (shown_lo, shown_hi) = domain(data?)?;
    let (floor, ceiling) = (shown_lo.min(0.0), shown_hi.max(0.0));
    let span = ceiling - floor;
    if span == 0.0 {
        return None;
    }
    let reaches: Vec<(f64, String, &YSeries)> = series
        .iter()
        .filter_map(|s| {
            let (lo, hi) = (s.lo.min(0.0).max(floor), s.hi.max(0.0).min(ceiling));
            (hi > lo).then(|| ((hi - lo) / span, s.path.join("."), s))
        })
        .collect();
    if reaches.len() < 2 {
        return None;
    }
    // Python's tuple order: reach, then the authored path, then the column.
    let order = |a: &&(f64, String, &YSeries), b: &&(f64, String, &YSeries)| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.col.cmp(&b.2.col));
    let (crushed, widest) = (reaches.iter().min_by(order)?, reaches.iter().max_by(order)?);
    if crushed.0 >= CRUSHED_REACH {
        return None;
    }
    let label = format!("{} reaches {:.1}% of the axis — this is the series that flattens", py_str_repr(&crushed.2.col), crushed.0 * 100.0);
    Some(
        diag::warn_layered_chart_shared_y_axis_scale_mismatch(chart_id, widest.2.col.as_str(), crushed.2.col.as_str(), crushed.0)
            .with_sink_param("path_a", widest.1.clone().into())
            .with_sink_param("path_b", crushed.1.clone().into())
            // The geometry sinks keep a warning's params alone, so the anchors ride in them too (`relay_geometry`).
            .with_sink_param("path", widest.1.clone().into())
            .with_sink_param("related_path", crushed.1.clone().into())
            .with_sink_param("related_message", label.clone().into())
            .at_path(diagnostic::ModelPath(widest.2.path.clone()))
            .relating_path(diagnostic::ModelPath(crushed.2.path.clone()), label),
    )
}

/// `layered_chart_shared_y_axis_scale_mismatch`: a layered chart whose y series all share the base's scale, one crushed on it
/// ([`crushed_series`]). A series is its query and column (`base` is the chart's own `y:` over its rows, absent for a wide
/// `y: [..]`; two layers on one query and column are one series); the axis is `domain`'s.
pub fn shared_scale_mismatch(chart_id: &str, base: Option<(&Dataset, &str)>, layers: &[(Layer<'_>, &Dataset)], chart_query: Option<&ChartQuery>, domain: &ValueDomain) -> Option<Diagnostic> {
    if matches!(domain.scale, ValueScale::Log { .. }) {
        return None;
    }
    let candidates = base.map(|(rows, col)| (None, col, rows, vec!["charts".to_string(), chart_id.to_string(), "y".to_string()])).into_iter().chain(layers.iter().enumerate().filter_map(|(at, (layer, rows))| {
        let query = match (&layer.base().query, layer.shares_rows(chart_query)) {
            (Some(LayerQuery::Hoisted(query)), false) => Some(query),
            _ => None,
        };
        let path = ["charts", chart_id, "layers", &at.to_string(), "y"].map(String::from).to_vec();
        Some((query, layer.base().y.as_deref()?, *rows, path))
    }));
    let mut seen = Vec::new();
    let mut series = Vec::new();
    for (query, col, rows, path) in candidates {
        if seen.contains(&(query, col)) {
            continue;
        }
        seen.push((query, col));
        let values: Vec<f64> = rows.rows.iter().filter_map(|row| numeric_cell(row.get(col)?)).collect();
        if let (Some(lo), Some(hi)) = (values.iter().copied().reduce(f64::min), values.iter().copied().reduce(f64::max)) {
            series.push(YSeries { path, col: col.to_string(), lo, hi });
        }
    }
    let (authored, pins, zero_baked) = (domain.authored.map(|authored| (authored.extent.lo(), authored.extent.hi())), (domain.min.map(|pin| pin.value), domain.max.map(|pin| pin.value)), domain.zero == Zero::Pinned(true));
    crushed_series(chart_id, &series, |extent| effective_domain(authored, pins, zero_baked, Some(extent)))
}

/// A cell Python's `numeric_column_values` reads as a number: a finite number, or a numeric string.
pub fn numeric_cell(cell: &serde_json::Value) -> Option<f64> {
    match cell {
        serde_json::Value::Number(number) => number.as_f64(),
        serde_json::Value::String(text) => text.trim().parse::<f64>().ok().filter(|value| value.is_finite()),
        _ => None,
    }
}

/// `layer_data_outside_domain` for a chart that failed after its data ran: the engine's detector reads the rows and the authored
/// domains, not a drawing, so a layer whose clipped own domain hides some of its values still warns. One warning per such layer.
pub fn outside_domain_of_rows(chart_id: &board_model::ids::ChartId, public_id: &str, layers: &[Layer<'_>], base: &Dataset, run: &crate::run::RunResult) -> Result<Vec<Diagnostic>, Diagnostic> {
    if !pins_a_side(layers) {
        return Ok(Vec::new());
    }
    let mut warnings = Vec::new();
    for (at, layer) in layers.iter().enumerate() {
        let authored = layer.base();
        let Some(y) = authored.y.as_deref() else { continue };
        let Some(scale) = authored.axis_y.as_ref().and_then(|axis| axis.scale.as_ref()).filter(|scale| scale.clip) else { continue };
        let Some(pair) = scale.domain.as_ref() else { continue };
        let (lo, hi) = (pair.min.get().min(pair.max.get()), pair.min.get().max(pair.max.get()));
        let rows = &layers::layer_dataset(chart_id, *layer, base, run)?.rows;
        let values: Vec<f64> = rows.iter().filter_map(|row| numeric_cell(row.get(y)?)).collect();
        if values.iter().any(|value| !(lo..=hi).contains(value)) {
            let data = values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), value| (a.min(*value), b.max(*value)));
            warnings.push(cut_warning(public_id, y, data, (lo, hi), Some(at)));
        }
    }
    Ok(warnings)
}

/// Whether any layer pins a side, which gives every layer an axis of its own.
pub fn pins_a_side(layers: &[Layer<'_>]) -> bool {
    layers.iter().any(|layer| layer.base().axis_y.as_ref().is_some_and(|axis| axis.position.is_some()))
}

/// The format the query a layer reads declares for its `y:` column: its own query's (`layer_query_formats`), else the chart's.
pub fn declared(board: &Board, chart_query: Option<&QueryId>, layer: Layer<'_>, formats: Formats<'_>) -> Result<Option<AuthoredFormat>, Diagnostic> {
    let base = layer.base();
    let Some(y) = base.y.as_deref() else { return Ok(None) };
    let query = match &base.query {
        None => chart_query,
        Some(LayerQuery::Hoisted(query)) => Some(query),
        Some(LayerQuery::Name(name)) => return Err(diag::err_internal(format!("normalize hoists layer query {name}"))),
    };
    declared_column_format(board, query, &[y], formats, false)
}

/// Whether `layer` prints in a format of its own (`own_format`): a set of rows apart from the base's, so it adds none to a column of the base's.
pub fn has_own_format(layer: Layer<'_>, declared: Option<&AuthoredFormat>) -> bool {
    declared.is_some() || layer.base().axis_y.as_ref().and_then(|axis| axis.labels.as_ref()).is_some_and(|labels| labels.format.is_some())
}

/// The format a layer prints its values in where it authors its own `axis_y.labels.format` or its query declares one for its `y:`
/// column (`axis_format`): the authored over the declared, voted over `values` (its hover's `voted`, its axis' none);
/// neither leaves the base's.
pub fn own_format(context: &Context, p: &Prelude<'_>, layer: Layer<'_>, declared: Option<&AuthoredFormat>, register: Notation, values: &[f64]) -> Result<Option<ResolvedFormat>, Diagnostic> {
    if !has_own_format(layer, declared) {
        return Ok(None);
    }
    let authored = layer.base().axis_y.as_ref().and_then(|axis| axis.labels.as_ref()).and_then(|labels| labels.format.as_ref());
    let own = authored.map(|spec| authored_over(&[Tri::Value(spec)]).ok_or_else(|| diag::err_internal("a set `format:` reads as a format"))).transpose()?;
    column_format(Kind::Number, Tiers { own: own.as_ref(), column: declared, ..Tiers::default() }, p.formats(context), None, Some(register), values).map(Some)
}

/// The side each layer stands on and the side the base moves to (`YSides::of`).
fn sides(layers: &[Own<'_>]) -> (Vec<Edge>, Edge) {
    let pins: Vec<Option<Edge>> = layers.iter().map(|own| own.layer.base().axis_y.as_ref().and_then(|axis| axis.position).map(|side| if side == YAxisPosition::Left { Edge::Left } else { Edge::Right })).collect();
    let free = if pins.iter().flatten().all(|side| *side == Edge::Left) { Edge::Right } else { Edge::Left };
    let sides: Vec<Edge> = pins.iter().map(|pin| pin.unwrap_or(free)).collect();
    let base = if sides.iter().all(|side| *side == Edge::Left) { Edge::Right } else { Edge::Left };
    (sides, base)
}

/// Every layer's own value scale and the axis it stands on, with the base's axis moved to the side no layer takes and its hidden title
/// restored (`DualAxisTitles`): a restored title wears the theme's own title style, unless an authored `y_label`
/// with a hidden title suppressed it on the base. The base pops its label padding where the re-pin moves it, which leaves Vega's own
/// default of 2. `canvas` is the ink canvas an axis color's text and grid are made readable against.
#[allow(clippy::too_many_arguments)]
pub fn own_axes(p: &Prelude<'_>, family: &str, base: (&ResolvedFormat, bool), (styles, base_title): (&mut AxisStyles, &mut Option<String>), placed: &Placed<'_>, canvas: &str, layers: &[Own<'_>], nominal_base: bool) -> Result<Vec<(Scale, AxisStyle)>, Diagnostic> {
    let (sides, base_side) = sides(layers);
    // A category axis stays beside the layers' own scales: Vega pins it to the same edge.
    let base_side = if nominal_base { sides[0] } else { base_side };
    let base_style = &mut styles.y[0];
    let hidden = base_style.title.is_none() && !p.y_title.is_empty();
    // The theme's own axis as if it showed its grid and title: a layer's `grid.visible: true` over a hidden grid draws in its lines,
    // and a restored title in its font family.
    let shown = p.y_ladder.shown_parts(placed.scope, family)?;
    let theme_title = shown.title.ok_or_else(|| diag::err_internal("a shown axis has a title"))?;
    let title = theme_title.clone();
    if hidden && !p.y_labeled {
        base_style.title = Some(title.clone());
        *base_title = Some(p.y_title.clone());
    }
    let template = base_style.clone();
    if base_style.side != base_side {
        if let Some(labels) = base_style.labels.as_mut() {
            labels.padding = layers::MOVED_BASE_LABEL_PAD;
        }
        base_style.moved = base_style.side == Edge::Left;
    }
    base_style.side = base_side;
    layers.iter().zip(&sides).enumerate().map(|(index, (own, side))| own_axis(p, family, base, &template, &title, shown.grid.as_ref(), placed, canvas, (own, index), *side, nominal_base)).collect()
}

/// A layer over a category y stands alone on its scale, which fits and rounds as the shared one of a numeric y does: the smart-zero verdict
/// over the layer's own values, a rung ladder at its count, the bounds the shared law leaves.
fn shared_law(p: &Prelude<'_>, family: &str, format: &ResolvedFormat, (own, count): (&Own<'_>, usize), side: Edge, placed: &Placed<'_>) -> Result<((f64, f64), Vec<f64>), Diagnostic> {
    let context = placed.context;
    let labeling = cartesian::axis_labeling(&p.y_ladder, placed, family, false, side == Edge::Right, format, true, Some(side))?;
    let axis = domain::Axis {
        scale: ValueScale::Linear,
        zero: cartesian::zero_on(ValueScale::Linear, zero::verdict(zero::Family::Scatter, p.y_ladder.zero_setting(), &own.values)),
        headroom: p.y_ladder.headroom().unwrap_or(0.0),
        percent: format.spec.contains('%'),
        count: Some(Count::N(count)),
        values: None,
        domain: None,
        include: Vec::new(),
        min_step: d3rs::numeral_scale::tick_min_step_for_format(&format.spec),
        independent: false,
        nice: Some(true),
        authored_nice: p.y_ladder.nice(),
        floor: None,
        empty_base: false,
        mark: domain::Mark::Points,
    };
    let shared = cartesian::linear_domain(context, &axis, &own.values, format, &labeling, "layer y domain")?;
    let bounds = shared.bounds.extent;
    let rungs = match &shared.ladder {
        Ladder::Fixed(fixed) => fixed.rungs().iter().map(|rung| rung.value).filter(|value| (bounds.lo()..=bounds.hi()).contains(value)).collect(),
        _ => return Err(diag::err_internal("a counted layer ladder is fixed")),
    };
    Ok(((bounds.lo(), bounds.hi()), rungs))
}

/// Spells a ladder's rungs through the layer axis' own format.
type Spell<'a> = Box<dyn Fn(&[f64]) -> Result<Vec<String>, Diagnostic> + 'a>;

#[allow(clippy::too_many_arguments)]
fn own_axis(p: &Prelude<'_>, family: &str, base: (&ResolvedFormat, bool), template: &AxisStyle, title: &Title, theme_grid: Option<&Line>, placed: &Placed<'_>, canvas: &str, (own, index): (&Own<'_>, usize), side: Edge, nominal_base: bool) -> Result<(Scale, AxisStyle), Diagnostic> {
    let context = placed.context;
    let (base_format, base_composed) = base;
    let authored = own.layer.base().axis_y.as_ref();
    let extent = own.values.iter().fold((0.0_f64, 0.0_f64), |(lo, hi), value| (lo.min(*value), hi.max(*value)));
    let own_count = authored.and_then(|axis| axis.ticks.as_ref()).and_then(|ticks| ticks.count);
    let count = match (own_count, cartesian::count(&p.y_ladder)?) {
        (Some(count), _) => usize::try_from(count).unwrap_or(0).max(1),
        (None, Some(Count::N(count))) => count.max(1),
        (None, Some(Count::Auto) | None) => Count::Auto.target(),
    };
    let own_format = own_format(context, p, own.layer, own.declared, Notation::Narrative, &[])?;
    // A rung step finer than the format prints would repeat a label (`3% 3%`): the ladder steps no finer than it.
    let min_step = d3rs::numeral_scale::tick_min_step_for_format(&own_format.as_ref().unwrap_or(base_format).spec);
    let domain = authored.and_then(|axis| axis.scale.as_ref()).and_then(|scale| scale.domain.as_ref());
    // A layer on its own scale at `auto` picks its step by the plot's length, as every value axis does: layout chooses among the steps baked here.
    let auto = own_count.is_none() && matches!(cartesian::count(&p.y_ladder)?, Some(Count::Auto) | None);
    let (bounds, ticks, authored_domain) = match domain {
        Some(pair) => {
            let (lo, hi) = (pair.min.get(), pair.max.get());
            let sorted = (lo.min(hi), lo.max(hi));
            let extent = Extent::new(sorted.0, sorted.1).map_err(|invalid| diag::err_internal(format!("{family} layer axis is invalid: {invalid:?}")))?;
            // A descending pair keeps its direction: its ladder runs from the authored start (d3's ticks of a reversed pair).
            (sorted, d3rs::ticks::d3_ticks(lo, hi, d3rs::ticks::vega_tick_count(sorted.0, sorted.1, count, min_step)), Some(Authored { extent, reversed: lo > hi }))
        }
        None if nominal_base => {
            let (bounds, ticks) = shared_law(p, family, base_format, (own, count), side, placed)?;
            (bounds, ticks, None)
        }
        None => {
            let (bounds, ticks) = layers::own_ticks(extent, count, min_step);
            (bounds, ticks, None)
        }
    };
    // The layer stands on a side of its own, so it is labeled by that edge's facts, not the base's.
    let (format, composed, spell) = match own_format {
        Some(format) => {
            // The resolved format, an alias's affix and sign included, is what the engine's validation reads.
            if !format.prefix.is_empty() && format.sign_placement == Some(crate::formats::SignPlacement::BeforePrefix) && format.repeat == Some(crate::formats::Repeat::Anchor) {
                return Err(diag::err_format_sign_before_anchored_prefix(format!("charts.{}.layers[{index}].axis_y.labels.format", placed.public_id)));
            }
            // No house tick label trims a layer's own format (`affix_tick_label`): every rung prints through it, a house SI ladder
            // at its shared tier with the zero rung wearing the affix too (`ladderless_tick_label`).
            let locale = &context.number_locale;
            let painted = format.clone();
            let spell: Spell<'_> = Box::new(move |ticks| {
                if painted.is_house_si() {
                    ticks.iter().map(|tick| painted.paint_house(locale, *tick)).collect::<Result<_, _>>()
                } else {
                    cartesian::affix_text(&painted, locale, ticks, ticks, false)
                }
            });
            (format, true, spell)
        }
        None => {
            let labeling = cartesian::axis_labeling(&p.y_ladder, placed, family, false, side == Edge::Right, base_format, true, Some(side))?;
            // A base that prints through a ruler or tick label leaves the layer its format's spec alone (`base_bare`); any other prints
            // the rungs through the base's format with no ruler (`format_y_label` over the layer's own, absent, tick label).
            let spell: Spell<'_> = Box::new(move |ticks| {
                if base_composed {
                    ticks.iter().map(|tick| crate::formats::locale::d3_format(&context.number_locale, &base_format.spec, *tick).map_err(diag::err_internal)).collect::<Result<_, _>>()
                } else {
                    cartesian::layer_rung_text(context, base_format, &labeling, ticks)
                }
            });
            (base_format.clone(), base_composed, spell)
        }
    };
    let labeling = cartesian::axis_labeling(&p.y_ladder, placed, family, false, side == Edge::Right, &format, true, Some(side))?;
    let name = authored.and_then(|axis| axis.title.as_ref()).map_or(own.name, |title| title.as_str());
    let texts = spell(&ticks)?;
    let steps = if auto && authored_domain.is_none() && !nominal_base {
        d3rs::ticks::candidate_steps(bounds.0, bounds.1, min_step, crate::plot::domain::printed_unit(format.spec.contains('%')), 1e3)
            .into_iter()
            .map(|step| {
                let rungs = d3rs::ticks::ticks_at_step(bounds.0, bounds.1, step).into_iter().filter(|rung| bounds.0 <= *rung && *rung <= bounds.1).collect::<Vec<_>>();
                Ok((step, spell(&rungs)?, rungs))
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?
    } else {
        Vec::new()
    };
    let scale = layers::own_scale((bounds, authored_domain), (&ticks, steps), texts, name.to_string(), format, composed, labeling).map_err(|invalid| diag::err_internal(format!("{family} layer axis is invalid: {invalid:?}")))?;
    let mut style = template.clone();
    style.side = side;
    // The engine paints the layer's tick labels as `ScaledLayer::axis` makes them: no `labels.expr` rewrite, no flush.
    // The engine's layer ladder is a handful of d3 ticks and every one draws: no `parity_visible` thinning
    // (`union_axis_ink`), so no gap between two labels is too small.
    if let Some(labels) = style.labels.as_mut() {
        labels.expr = None;
        labels.flush = None;
        labels.min_gap = f64::MIN;
    }
    style.title = Some(title.clone());
    // The layer's own `grid.visible` stands in for the theme's on its axis, and with it the zero rule nested after its marks.
    let grid = authored.and_then(|axis| axis.grid.as_ref());
    match grid.and_then(|grid| grid.visible) {
        Some(false) => style.grid = None,
        Some(true) if style.grid.is_none() => style.grid = Some(theme_grid.cloned().ok_or_else(|| diag::err_internal("a shown axis has a grid"))?),
        Some(true) | None => {}
    }
    if let (Some(line), Some(grid)) = (style.grid.as_mut(), grid) {
        if let Some(color) = &grid.color {
            line.color = color.as_str().to_string();
        }
        if let Some(width) = grid.width {
            line.width = width;
        }
        if let Some(dash) = &grid.dash {
            line.dash = Some(dash.clone());
        }
        if let Some(opacity) = grid.opacity {
            line.opacity = opacity;
        }
    }
    if let Some(color) = authored.and_then(|axis| axis.color.as_ref()) {
        paint(&mut style, color, own, grid.is_some_and(|grid| grid.color.is_some()), grid.is_some_and(|grid| grid.opacity.is_some()), theme_grid, (canvas, placed.style, placed.ink()))?;
    }
    Ok((scale, style))
}

/// A layer axis's `color` (`layer_axis_color`): the color fills the grid unless the grid authors its own, at the opacity that holds the
/// theme grid's contrast against the canvas unless one is authored, and the tick labels and title in the color made readable on it.
fn paint(style: &mut AxisStyle, color: &Engine<board_model::facet::Color, Auto>, own: &Own<'_>, own_grid: bool, own_opacity: bool, theme_grid: Option<&Line>, (canvas, scope, board_ink): (&str, &board_model::style::style::Style, Option<&str>)) -> Result<(), Diagnostic> {
    let color = match color {
        Engine::Value(color) => crate::derived::resolve_color_token(scope, color.as_str(), "a layer `axis_y.color`")?,
        Engine::Rule(_) => own.ink.ok_or_else(|| diag::err_internal("an `auto` axis color over a layer with no one ink is `ERR-AXIS-COLOR-AUTO-NO-INK`, raised by `layer_checks`"))?.to_string(),
    };
    if let Some(line) = style.grid.as_mut().filter(|_| !own_grid) {
        line.color = color.clone();
        if !own_opacity {
            let theme = theme_grid.ok_or_else(|| diag::err_internal("a shown axis has a grid"))?;
            let target = ::color::wcag_contrast(&theme.color, canvas).map_err(diag::err_internal)?;
            line.opacity = ::color::opacity_for_contrast(&color, canvas, target).map_err(diag::err_internal)?;
        }
    }
    let text = crate::style::axis_color::readable(&color, canvas, board_ink)?;
    if let Some(labels) = style.labels.as_mut() {
        labels.face.color = text.clone();
    }
    if let Some(title) = style.title.as_mut() {
        title.face.color = text;
    }
    Ok(())
}

#[cfg(test)]
mod cut_tests {
    use super::*;

    fn data(warning: &Diagnostic) -> (f64, f64) {
        (warning.params["data_min"].as_f64().unwrap(), warning.params["data_max"].as_f64().unwrap())
    }

    #[test]
    fn a_pinned_pair_prints_as_authored_and_anchors_on_the_chart_or_its_layer() {
        let chart = cut_warning("c", "temp", (167.0, 280.0), (290.0, 230.0), None);
        assert_eq!(chart.path.as_ref().unwrap().to_string(), "charts.c.style.axis_y.scale.continuous.domain");
        assert_eq!((&chart.params["lo"], &chart.params["hi"]), (&serde_json::json!(230), &serde_json::json!(290)), "an authored whole number stays an int");
        let fractional = cut_warning("c", "temp", (1.0, 9.0), (0.5, 8.0), Some(1));
        assert_eq!(fractional.path.as_ref().unwrap().to_string(), "charts.c.layers.1.axis_y.scale.domain");
        assert_eq!((&fractional.params["lo"], &fractional.params["hi"]), (&serde_json::json!(0.5), &serde_json::json!(8)));
    }

    #[test]
    fn findings_of_one_chart_column_and_domain_fold_into_one_over_the_whole_range() {
        let mut found = vec![
            cut_warning("c", "trend", (3.0, 9.5), (0.0, 8.0), None),
            cut_warning("c", "other", (1.0, 2.0), (0.0, 1.0), None),
            cut_warning("c", "trend", (1.0, 8.5), (0.0, 8.0), None),
            cut_warning("c", "trend", (1.0, 8.5), (0.0, 9.0), None),
        ];
        merge_cuts(&mut found);
        assert_eq!(found.len(), 3);
        assert_eq!(data(&found[0]), (1.0, 9.5));
        assert_eq!(found[1].params["layer_col"], "other");
        assert_eq!(data(&found[2]), (1.0, 8.5), "another domain is another finding");
    }
}
