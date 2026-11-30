//! A layer's own value axis (`axis_y`), shared by every base a layer stands on (`_layers.py`'s axis code, chart-renderer's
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

use board_model::board::Board;
use board_model::chart::{ChartQuery, LayerQuery};
use column_types::Dataset;
use board_model::ids::QueryId;
use board_model::rule::Auto;
use board_model::style::axis::YAxisPosition;
use diagnostic::{diag, py_str_repr, Diagnostic};
use model_core::{Engine, Tri};

use crate::bound::{Authored, Extent, AxisStyle, AxisStyles, Line, Scale, Side as Edge, Title, ValueAxis, ValueDomain, ValueScale, Zero};
use crate::plot::domain::effective_domain;
use crate::derived::Placed;
use crate::families::cartesian::{self, Prelude};
use crate::formats::{authored_over, column_format, AuthoredFormat, Formats, Kind, ResolvedFormat, Tiers};
use crate::kpi::declared_column_format;
use crate::layers::{self, Layer};
use crate::plot::domain::Count;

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

/// `layer_data_outside_domain.py`: one warning per layer whose clipped own domain hides some of its values, anchored on that domain.
pub fn outside_domain_warnings(chart_id: &str, layers: &[Own<'_>]) -> Vec<Diagnostic> {
    layers
        .iter()
        .enumerate()
        .filter(|(_, own)| clips(own))
        .filter_map(|(at, own)| {
            let (lo, hi) = domain_of(own)?;
            let y = own.layer.base().y.as_deref()?;
            let (data_min, data_max) = own.values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), value| (a.min(*value), b.max(*value)));
            let path = diagnostic::ModelPath(["charts", chart_id, "layers", &at.to_string(), "axis_y", "scale", "domain"].map(String::from).to_vec());
            Some(diag::warn_layer_data_outside_domain(chart_id, y, data_min, data_max, lo, hi).at_path(path).with_field(y))
        })
        .collect()
}

/// A series whose drawn band is under this share of the shared axis is crushed (`layered_chart_shared_y_axis_scale_mismatch.py`).
const CRUSHED_REACH: f64 = 0.06;

/// One y series a layered chart compares: where it was authored, its column and the lowest and highest of its values.
pub struct YSeries {
    pub path: Vec<String>,
    pub col: String,
    pub lo: f64,
    pub hi: f64,
}

/// What fixes the shared y axis the series are compared on (`effective_measure_domain`): the authored domain, else the baked edges
/// (each falling back to the series' own extent), and whether resolve baked `scale.continuous.zero: true`.
pub struct SharedAxis {
    pub authored: Option<(f64, f64)>,
    pub pins: (Option<f64>, Option<f64>),
    pub zero_baked: bool,
}

/// The series' place on the shared axis: the one whose drawn band (zero to its values, clipped to the axis) is the smallest share of
/// the axis, when it is under [`CRUSHED_REACH`] (`layered_chart_shared_y_axis_scale_mismatch.py`'s rule). The comparison axis always
/// includes zero: a series is crushed by its magnitude against the other, never by how close it sits to a zoomed axis's floor.
pub fn crushed_series(chart_id: &str, series: &[YSeries], axis: &SharedAxis) -> Option<Diagnostic> {
    if series.len() < 2 {
        return None;
    }
    let data = series.iter().fold(None, |data: Option<(f64, f64)>, s| Some(data.map_or((s.lo, s.hi), |(a, b)| (a.min(s.lo), b.max(s.hi)))));
    let (shown_lo, shown_hi) = effective_domain(axis.authored, axis.pins, axis.zero_baked, None, data)?;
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
            .at_path(diagnostic::ModelPath(widest.2.path.clone()))
            .relating_path(diagnostic::ModelPath(crushed.2.path.clone()), label),
    )
}

/// `layered_chart_shared_y_axis_scale_mismatch.py`: a layered chart whose y series all share the base's scale, one crushed on it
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
    let axis = SharedAxis { authored: domain.authored.map(|authored| (authored.extent.lo(), authored.extent.hi())), pins: (domain.min.map(|pin| pin.value), domain.max.map(|pin| pin.value)), zero_baked: domain.zero == Zero::Pinned(true) };
    crushed_series(chart_id, &series, &axis)
}

/// A cell Python's `numeric_column_values` reads as a number: a finite number, or a numeric string.
pub fn numeric_cell(cell: &serde_json::Value) -> Option<f64> {
    match cell {
        serde_json::Value::Number(number) => number.as_f64(),
        serde_json::Value::String(text) => text.trim().parse::<f64>().ok().filter(|value| value.is_finite()),
        _ => None,
    }
}

/// `layer_data_outside_domain.py` for a chart that failed after its data ran: production's detector reads the rows and the authored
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
            let (data_min, data_max) = values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), value| (a.min(*value), b.max(*value)));
            let path = diagnostic::ModelPath(["charts", public_id, "layers", &at.to_string(), "axis_y", "scale", "domain"].map(String::from).to_vec());
            warnings.push(diag::warn_layer_data_outside_domain(public_id, y, data_min, data_max, lo, hi).at_path(path).with_field(y));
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

/// The format a layer prints its values in where it authors its own `axis_y.labels.format` or its query declares one for its `y:`
/// column (`_layers.py`'s `axis_format`): the authored over the declared, voted over `values` (its hover's `voted`, its axis' none);
/// neither leaves the base's.
pub fn own_format(p: &Prelude<'_>, layer: Layer<'_>, declared: Option<&AuthoredFormat>, values: &[f64]) -> Result<Option<ResolvedFormat>, Diagnostic> {
    let authored = layer.base().axis_y.as_ref().and_then(|axis| axis.labels.as_ref()).and_then(|labels| labels.format.as_ref());
    let own = authored.map(|spec| authored_over(&[Tri::Value(spec)]).ok_or_else(|| diag::err_internal("a set `format:` reads as a format"))).transpose()?;
    if own.is_none() && declared.is_none() {
        return Ok(None);
    }
    column_format(Kind::Number, Tiers { own: own.as_ref(), column: declared, ..Tiers::default() }, p.formats(), None, None, values).map(Some)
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
pub fn own_axes(p: &Prelude<'_>, family: &str, base: &ValueAxis, (styles, base_title): (&mut AxisStyles, &mut Option<String>), placed: &Placed<'_>, canvas: &str, layers: &[Own<'_>]) -> Result<Vec<(Scale, AxisStyle)>, Diagnostic> {
    let (sides, base_side) = sides(layers);
    let base_style = &mut styles.y[0];
    let hidden = base_style.title.is_none() && !p.y_title.is_empty();
    // The theme's own axis as if it showed its grid and title: a layer's `grid.visible: true` over a hidden grid draws in its lines,
    // and a restored title in its font family.
    let shown = p.y_ladder.shown_parts(placed.scope, family, false)?;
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
    layers.iter().zip(&sides).map(|(own, side)| own_axis(p, family, base, &template, &title, shown.grid.as_ref(), placed, canvas, own, *side)).collect()
}

#[allow(clippy::too_many_arguments)]
fn own_axis(p: &Prelude<'_>, family: &str, base: &ValueAxis, template: &AxisStyle, title: &Title, theme_grid: Option<&Line>, placed: &Placed<'_>, canvas: &str, own: &Own<'_>, side: Edge) -> Result<(Scale, AxisStyle), Diagnostic> {
    let authored = own.layer.base().axis_y.as_ref();
    let extent = own.values.iter().fold((0.0_f64, 0.0_f64), |(lo, hi), value| (lo.min(*value), hi.max(*value)));
    let own_count = authored.and_then(|axis| axis.ticks.as_ref()).and_then(|ticks| ticks.count);
    let count = match (own_count, cartesian::count(&p.y_ladder)?) {
        (Some(count), _) => usize::try_from(count).unwrap_or(0).max(1),
        (None, Some(Count::N(count))) => count.max(1),
        (None, Some(Count::Auto) | None) => Count::Auto.target(),
    };
    let domain = authored.and_then(|axis| axis.scale.as_ref()).and_then(|scale| scale.domain.as_ref());
    let (bounds, ticks, authored_domain) = match domain {
        Some(pair) => {
            let (lo, hi) = (pair.min.get(), pair.max.get());
            let sorted = (lo.min(hi), lo.max(hi));
            let extent = Extent::new(sorted.0, sorted.1).map_err(|invalid| diag::err_internal(format!("{family} layer axis is invalid: {invalid:?}")))?;
            // A descending pair keeps its direction: its ladder runs from the authored start (d3's ticks of a reversed pair).
            (sorted, d3rs::ticks::d3_ticks(lo, hi, count), Some(Authored { extent, reversed: lo > hi }))
        }
        None => {
            let (bounds, ticks) = layers::own_ticks(extent, count);
            (bounds, ticks, None)
        }
    };
    // The layer stands on a side of its own, so it is labeled by that edge's facts, not the base's.
    let (format, composed, texts) = match own_format(p, own.layer, own.declared, &[])? {
        Some(format) => {
            // No house tick label trims a layer's own format (`affix_tick_label`): every rung prints through it, a house SI ladder
            // at its shared tier with the zero rung wearing the affix too (`ladderless_tick_label`).
            let locale = crate::formats::locale::active_number_locale();
            let texts = if format.is_house_si() {
                ticks.iter().map(|tick| format.paint_house(&locale, *tick)).collect::<Result<_, _>>()?
            } else {
                cartesian::affix_text(&format, &locale, &ticks, &ticks, false)?
            };
            (format, true, texts)
        }
        None => {
            let labeling = cartesian::axis_labeling(&p.y_ladder, placed, family, false, side == Edge::Right, false, &base.format, true, Some(side))?;
            // A base that prints through a ruler or tick label leaves the layer its format's spec alone (`base_bare`); any other prints
            // the rungs through the base's format with no ruler (`format_y_label` over the layer's own, absent, tick label).
            let texts = if base.composed {
                ticks.iter().map(|tick| crate::formats::locale::d3_format(&base.format.spec, *tick).map_err(diag::err_internal)).collect::<Result<_, _>>()?
            } else {
                cartesian::layer_rung_text(&base.format, &labeling, &ticks)?
            };
            (base.format.clone(), base.composed, texts)
        }
    };
    let labeling = cartesian::axis_labeling(&p.y_ladder, placed, family, false, side == Edge::Right, false, &format, true, Some(side))?;
    let name = authored.and_then(|axis| axis.title.as_ref()).map_or(own.name, |title| title.as_str());
    let scale = layers::own_scale((bounds, authored_domain), &ticks, texts, name.to_string(), format, composed, labeling).map_err(|invalid| diag::err_internal(format!("{family} layer axis is invalid: {invalid:?}")))?;
    let mut style = template.clone();
    style.side = side;
    // Production paints the layer's tick labels as `ScaledLayer::axis` makes them: no `labels.expr` rewrite, no flush.
    // Production's layer ladder is a handful of d3 ticks and every one draws: no `parity_visible` thinning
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
        Engine::Value(color) => crate::derived::resolve_color_token(scope, color.as_str(), "a layer `axis_y.color`", true)?,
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
