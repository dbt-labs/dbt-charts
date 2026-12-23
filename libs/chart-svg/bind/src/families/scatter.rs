//! Scatter: one point per row on a quantitative x and y. The engine's laws composed: the
//! smart-zero verdicts (`plot::zero`), the linear domain (`plot::domain`), the axis and
//! tooltip formats (`formats`) and the zero-rule gates. A row with a null x draws nothing,
//! yet its y joins the y domain, as Vega-Lite's invalid filter keeps it there. What the
//! bind does not model yet refuses by name.
//!
//! A `shape:` column (`ShapeScale`) gives each category, in ascending order, a symbol of Vega's default
//! range and draws a legend of its own (`ShapeScale::title` is the raw field); the point mark's authored
//! `shape` is the one symbol of every point (`Shape::Symbol`) and `filled: false` rings each point over the
//! mark's interior (`Unfilled`). A shape on the `color:` field merges into the color legend (`ShapeScale::on_color`), unless
//! a mirrored facet's rule layer keeps the two apart.
//!
//! A `size:` column scales each point's area (`bound::SizeScale`), which carries its legend's title.
//! Under `multiples:` a color legend asks for a top strip (`Naming::asks_top_strip`), one legend above the panels.
//!
//! A nominal `color:` splits the points into series painted from the board's category plan
//! (`cartesian::color_series`), heads each hover with the series name, and names them in a side
//! legend whose entries are buttons (`bound::Toggle`) where the theme shows a hover emphasis; `values:`
//! picks and orders the entries, and `limit:` folds nothing, as the engine's scatter does not.
//!
//! `multiples:` partitions the rows into panels (`plot::facets`) on shared scales: the domains and
//! ladders span every row, each panel holds its drawn datums in query order, and a panel's hover
//! reads x then y where a single plot's reads y then x (the engine's facet marks carry Vega-Lite's
//! own description). `multiples.scale: independent` gives each panel its own y axis over its own points
//! (`value_axis`'s `independent`) and draws no baseline rule, an authored `zero: false` rounding clear of its panel's data;
//! a `size:` beside it refuses by name, and a panel with no drawn point does too.
//! `tests/it/scatter_facets.rs` replays `scatter_facets_recording.json`.
//!
//! A date or datetime x is a time scale (`plot::time::x_domain`, the line's own): each point stands at its
//! value's instant, floored to the grain the x-type law settles on, and its hover names the date
//! (`temporal::tooltip_header_date`) or, over timed rows within two days, the time of day. A row with a
//! null or empty x draws nothing, as a number x's does.
//!
//! A text x or y is a point scale (`plot::band::ascending_domain`, `ScaleKind::Point`): each point stands at its
//! category's band center, the categories in Vega's ascending order with a null one a band of its own, over the
//! x axis' `scale.padding` (the theme's 0) or a y axis' fixed half step. With a `color:` the one category axis
//! and one number axis are a dot plot, whose hover names the category, then the series, then the value.
//! Under `multiples:` a text x is the shared scale (a band scale beside a mirror,
//! `mirror_wants_band`); a text y narrows to each panel's own categories once a panel holds fewer, unless a mirror
//! (never beside a text y) shares it, and an independent scale gives every panel its own.
//!
//! A number `color:` is a continuous scale, not a set of categories: each point takes the `blues` ramp's color at its
//! own value (one series per distinct value, which `continuous_series` paints) and the plot names one color bar
//! (`cartesian::gradient_key`), which a `size:` or `shape:` legend stacks under. A row whose color is null draws no point.
//!
//! A list `y:` folds onto one number axis (`wide::fold_wide`): a point per row and measure, one series per measure
//! (or per `color:` value and measure) in raw-key order, each named by its measure's title under a legend with no
//! title, and a hover of Vega-Lite's own (x, the value, then `Series:`). `size:`, `shape:`, `multiples:`, `layers:` and a
//! legend `values:` beside it refuse by name.
//!
//! `type: scatter` layers draw as a dot layer over the points (`Mark::Dots`), and `type: line`
//! layers as a stroke over them (`Mark::Lines`, mixing the legend strip: the points' entries draw as circles, and a null in
//! a line's `y:` refuses): each is a
//! series of its own (the layer's `label:`, else its measure's title) painted from the shared color scale
//! (`layers::claim`), named on one legend after the base's measure, with a y scale and title that span the base and every
//! layer, rounded as a layer union rounds (`value_axis`'s `nice`). A layer's hover names the x's cell and its own value as
//! they are (a layered chart has no structured card). A layer on its own `query:` or `x:` column reads its own rows and
//! joins the one linear x scale, whose extent spans the base and every layer. A layer's value labels caption its rows on the
//! base's x (`line::layer_labels`). A bar layer on a time or ordinal date x, value labels on a layer's own `x:` or a time axis, and a base with `multiples:`, a time or text axis or a
//! baseline rule refuse by name.
//!
//! Binds a quantitative, temporal or text x and a quantitative or text y to a `Family::Cartesian`; a year-shaped
//! x, a text on both axes beside a time x and any other y type are refused by name.
//! `tests/it/scatter.rs` replays `scatter_recording.json`: each YAML twin's bound answer, beside its recorded final SVG.

use crate::context::Context;
use std::collections::{BTreeMap, HashMap};

use board_model::board::Board;
use board_model::chart::{ColorColumn, Columns, MultiplesScale, ScatterChart};
use board_model::ids::ChartId;
use board_model::primitives::SizeScaleType;
use board_model::style::marks::{labels_drawn, LabelVisible, MarkLabelsBase, PointLabelsStyle};
use board_model::style::scatter::ScatterFrame;
use d3rs::vega_symbol::VegaSymbol;
use column_types::Dataset;
use model_core::Engine;
use diagnostic::{codes, diag, Diagnostic};

use crate::column_kind::{channel_type, field_kind, ChannelType, ColumnKind, Role};
use crate::bound::BandDomain;
use crate::plot::band::{ascending_domain, sorted_point_domain, Aggregate, Sort};
use board_model::chart::annotation::SortOrder;
use crate::decode::{decode, Decoded};
use crate::pie::field_display_text;
use crate::plot::wide::{self, WideY};
use crate::wide::WIDE_LABEL_FIELD;
use crate::rows::{color_domain_of, row_str};
use crate::stack::{ranked_series, RankBy};
use crate::time_axis::Instant;
use crate::plot::time;
use crate::derived::{Placed};
use crate::mark_conditional::{self, MarkPatch, Rule};
use board_model::chart::conditional_formatting::Predicate;
use board_model::style::axis::AxisLabelFontConditional;
use board_model::style::marks::FontStyleConditional;
use board_model::style::scatter::ScatterChartStyleConditional;
use crate::category_colors::CategoryColorScale;
use crate::color_scale::ContinuousColor;
use crate::families::cartesian::{self, axis_format, count, hex, no_data, single_series, threshold_rules, unsupported, value, Prelude};
use crate::layer_axis;
use crate::families::line::failure_card;
use crate::layers::{self, Layer};
use crate::legend::{legend_order, LayerEntry};
use crate::legend_view::{present_series, Variable};
use crate::effective_palette;
use board_model::primitives::LinkOpen;
use crate::links::{LinkField, LinkFields, LinkText};
use crate::formats::{hover_register, column_format, resolve_format_parts, Kind, ResolvedFormat, Tiers};
use crate::bound::{self, AuthoredLegend, Panels, Sharing, TimeDomain, AxisLabeling, LegendEntry, SizeScale,
    Baselines,  Bounds, BoundsReason, Extent, Datum, GutterEstimate, Key, Legend, Mark, MarkLayer, MarkStyle, Naming, Orient,
    FixedLadder, Ladder, PlaneParts, Pos, RowRef, Scale, ScaleKind, Shape,
    PointStyle, ShapeScale, Tooltip, Unfilled, TooltipEntry, TooltipHeader, ValueAxis, ValueDomain, Zero, ValueScale,
};
use crate::plot::domain::{self, Count, Side};
use crate::plot::facets;
use crate::plot::zero::{self, Family};
use crate::bound::Failure;
use crate::run::RunResult;
use column_types::ColumnType;
use crate::style::axis::AxisLadder;

/// `reject_tooltip_beside_date_y` (`_tooltip.py`): a scatter with a `tooltip:` whose single `y` holds only dates (date
/// values or ISO date text) draws no hover card to add rows to, so resolve fails the chart.
fn tooltip_beside_date_y(id: &ChartId, chart: &ScatterChart, run: &RunResult, placed: &Placed<'_>) -> Result<Option<Failure>, Diagnostic> {
    let Some(Columns::One(y)) = &chart.cartesian.y else { return Ok(None) };
    if chart.tooltip.tooltip.is_empty() {
        return Ok(None);
    }
    let y = y.as_str();
    let dataset = cartesian::dataset(id, &chart.cartesian, run)?;
    let declared_date = matches!(dataset.schema.get(y).map_err(diag::err_internal)?, ColumnType::Date | ColumnType::Datetime | ColumnType::DatetimeTz);
    let mut cells = dataset.rows.iter().filter_map(|row| row.get(y)).filter(|cell| !cell.is_null()).peekable();
    if cells.peek().is_none() || !cells.all(|cell| declared_date || cell.as_str().is_some_and(crate::display_text::is_temporal_text)) {
        return Ok(None);
    }
    let name = placed.public_id;
    let message = format!("Chart {}: tooltip is not supported beside a date-valued y ({}); a scatter draws no hover card for it. Remove tooltip, or plot the date on x.", pyrepr::py_repr(&serde_json::json!(name)), pyrepr::py_repr(&serde_json::json!(y)));
    Ok(Some(Failure {
        chart: id.clone(),
        diagnostic: Diagnostic::raised_by_resolve(message).with_sink_param("chart_id", name.into()),
 table: None,
    }))
}

impl Rule for ScatterChartStyleConditional {
    fn predicate(&self) -> &Predicate {
        &self.predicate
    }

    fn predicate_mut(&mut self) -> &mut Predicate {
        &mut self.predicate
    }

    fn text_font(&self) -> Option<&FontStyleConditional> {
        self.marks.as_ref()?.text.as_ref()?.font.as_ref()
    }

    fn axis_font(&self) -> Option<&AxisLabelFontConditional> {
        self.axis_x.as_ref()?.labels.as_ref()?.font.as_ref()
    }

    fn leaves(&self) -> Vec<&'static str> {
        mark_conditional::point_leaves(self.marks.as_ref().and_then(|marks| marks.point.as_ref().map(|ringed| &ringed.point)))
    }

    fn paint(&self, patch: &mut MarkPatch) {
        if let Some(point) = self.marks.as_ref().and_then(|marks| marks.point.as_ref()) {
            mark_conditional::paint_point(&point.point, patch);
        }
    }
}


/// `style.series_symbols` are the range frame's alone, which the engine raises anywhere else.
fn refuse_unframed_ink(chart: &ScatterChart, public_id: &str) -> Option<Diagnostic> {
    (chart.style.frame != ScatterFrame::Range && chart.style.series_symbols.is_some()).then(|| diag::err_scatter_frame_required(public_id, "`style.series_symbols`"))
}

/// The chart's card for a measure column declared as text, as the engine's render raises it.
fn measure_is_text(id: &ChartId, field: &str, placed: &Placed<'_>) -> bound::Chart {
    let diagnostic = diag::err_chart_measure_is_text(field).with_sink_param("source_path", serde_json::json!(format!("charts.{}", placed.public_id))).with_sink_param("chart_id", serde_json::json!(placed.public_id));
    failure_card(id, diagnostic)
}

/// One `type: scatter` or `type: line` layer: the rows it reads, its measure column, legend name, mark and the color it
/// authors.
struct PlotLayer<'a> {
    layer: Layer<'a>,
    /// Its x column: its own `x:`, else the base's.
    x: &'a str,
    y: &'a str,
    name: String,
    mark: Mark,
    own: Option<String>,
    legend: bool,
    /// A line or dot layer's `color:`, which splits its rows into one stroke or dot color per value.
    color: Option<&'a str>,
    /// Its drawn value labels.
    labels: Option<PointLabelsStyle>,
    /// `labels` print a constant line's value once (`line::layer_drawn_labels`).
    constant: bool,
    /// A bar layer's merged marks, which size its bars once its rows are placed.
    bar_marks: Option<board_model::style::marks::BarMarkStyle>,
}

/// The layers of `chart`, on their own query and x or the base's: value labels only on
/// the base's x, where the engine stands them whatever x the layer's marks sit at. Every other shape refuses by name.
fn dot_layers<'a>(chart: &'a ScatterChart, x_field: &'a str, (id, run): (&ChartId, &RunResult), placed: &Placed<'_>, labels: &HashMap<String, String>) -> Result<Vec<PlotLayer<'a>>, Diagnostic> {
    let context = placed.context;
    layers::drawn_layers(&chart.layers)
        .into_iter()
        .map(|layer| {
            let base = layer.base();
            let y = base.y.as_deref().expect("`check_layers` raises a layer with no y");
            let mut bar_marks = None;
            let (mark, own, (captions, constant)) = match layer {
                Layer::Scatter(scatter) => {
                    let drawn = layers::scatter_dots(placed, scatter, "scatter")?;
                    (Mark::Dots(drawn.style), drawn.own, (drawn.labels, false))
                }
                // A line layer over the points: the layer's stroke as a bar's line layer reads it (`_layers.py`).
                Layer::Line(line) => {
                    let style = super::line::layer_style(placed, line, false)?;
                    let captions = super::line::layer_drawn_labels(placed, line)?;
                    let own = layers::authored_ink(&style.ink);
                    (Mark::Lines(style), own, captions)
                }
                Layer::Area(area) => {
                    let marks = super::bar::layer_area_marks(placed, area)?;
                    let style = super::area::layer_style(&marks, false)?;
                    let own = layers::authored_ink(&style.edge.ink);
                    (Mark::Areas(style), own, (super::area::layer_drawn_labels(&marks), false))
                }
                // A bar layer's width over the closest pair of x values is set once the rows are placed.
                Layer::Bar(bar) => {
                    let marks = super::bar::layer_bar_marks(placed, bar)?;
                    bar_marks = Some(marks.clone());
                    let own = super::bar::layer_bar_ink(&marks);
                    (Mark::BarLayer(bound::BarLayerMark { bars: super::bar::plain_bar_style(&marks)?, split: false, clip: false }), own, (None, false))
                }
            };
            Ok(PlotLayer { layer, x: base.x.as_deref().unwrap_or(x_field), y, name: layers::layer_name(placed.layer_label(context, id, base.label.as_deref(), run)?.as_deref(), y, labels)?, mark, own, legend: base.key, color: base.color.as_ref().map(ColorColumn::as_str), labels: captions, constant, bar_marks })
        })
        .collect()
}

/// Vega-Lite's default mark color, the ring of an unfilled point that no color channel or authored
/// color paints.
const VL_DEFAULT_MARK_COLOR: &str = "#4c78a8";

/// The point mark: the chart's total `marks.point`. An `auto` stroke width draws no outline, as the engine's `stroke_width.unwrap_or(0.0)`.
/// `colored` is whether the chart has a `color:` channel, whose series paint an unfilled point's ring
/// (`unfilled_stroke`), the mark's own color otherwise.
fn point_style(chart: &ScatterChart, colored: bool) -> Result<PointStyle, Diagnostic> {
    let point = &chart.style.marks.point.point;
    let size = match point.size {
        Engine::Value(size) => Some(size),
        Engine::Rule(_) => None,
    };
    let stroke_width = cartesian::ring_width(&point.stroke_width);
    let ring = match &point.color {
        Engine::Value(color) => color.as_str(),
        Engine::Rule(_) => VL_DEFAULT_MARK_COLOR,
    };
    let hollow = Unfilled { interior: cartesian::point_interior(point.fill.as_ref())?, stroke: (!colored).then(|| ring.to_string()) };
    let unfilled = (!point.filled).then(|| hollow.clone());
    Ok(PointStyle { size, opacity: point.opacity, stroke_width, unfilled, link_open: LinkOpen::Page, hollow, patches: HashMap::new(), labels: None, halo: chart.style.marks.point.halo })
}

/// The point mark's value labels (`value_labels` in the engine's scatter layout): one per drawn point in row order, in the
/// labels' own format over the measure axis'. A text y gives the labels' quantitative channel no position, so none is drawn.
/// `colored` is whether the chart has a `color:` channel, whose series ink a label with no font color takes; the theme sets a gray
/// one, so a label takes the series' ink only where `font.color: series` is authored.
fn point_labels(labels: &PointLabelsStyle, placed: &Placed<'_>, p: &Prelude<'_>, (locale, rows): (&crate::formats::locale::NumberLocale, &[serde_json::Map<String, serde_json::Value>]), (colored, y_nominal, y_right): (bool, bool, bool), (panels, axis_format): (&[Vec<Datum>], &ResolvedFormat)) -> Result<Option<bound::LineLabels>, Diagnostic> {
    if !labels_drawn(&labels.base.visible) {
        return Ok(None);
    }
    if let Engine::Value(LabelVisible::Anchors(_)) = &labels.base.visible {
        return Err(diag::err_labels_anchor_unsupported(placed.public_id, format!("charts.{}.style.marks.point.labels.visible", placed.public_id), "a scatter chart"));
    }
    let datums: Vec<Datum> = panels.iter().flatten().cloned().collect();
    let mut row_panel = vec![0; rows.len()];
    for (panel, datums) in panels.iter().enumerate() {
        for datum in datums {
            row_panel[datum.row.0] = panel;
        }
    }
    let painted: Vec<f64> = datums.iter().map(|datum| datum.y1).collect();
    let mut bound = crate::families::line::line_labels(labels, placed, &datums, rows, axis_format, p, &painted, locale, (true, false, None, None, false, true), &row_panel, &|datum| datum.y1, crate::value_labels::Reading::Marks)?;
    bound.right = y_right;
    if y_nominal {
        bound.sites.clear();
    }
    bound.series_ink = bound.color.is_none() && (colored || matches!(labels.font.as_ref().and_then(|font| font.color.as_ref()), Some(Engine::Rule(_))));
    Ok(Some(bound))
}

/// Whether each series of `plot` is one point, so its `color:` names the point: one plain point layer in one panel, sized and
/// shaped alike, keyed by a category with two or more series.
fn names_its_points(plot: &bound::Plane) -> bool {
    let [layer] = plot.layers() else { return false };
    let Mark::Points { shape: Shape::Symbol(_), size: None } = &layer.mark else { return false };
    let [datums] = layer.panels.as_slice() else { return false };
    let mut held = vec![0_usize; plot.series().len()];
    for datum in datums {
        held[datum.series] += 1;
    }
    plot.panels() == &bound::Panels::Single && plot.gradient().is_none() && !plot.magnitude_colored() && held.len() >= 2 && held.iter().all(|&count| count == 1)
        && plot.series().iter().all(|series| !matches!(series.key, bound::SeriesKey::Measure(_)))
}

/// The point mark's authored `shape` (`point_glyph`): its Vega symbol, a circle when `auto`.
fn point_symbol(chart: &ScatterChart) -> Result<VegaSymbol, Diagnostic> {
    match chart.style.marks.point.point.shape {
        Engine::Rule(_) => Ok(VegaSymbol::Circle),
        Engine::Value(shape) => symbol_of(shape.as_str()),
    }
}

fn symbol_of(name: &str) -> Result<VegaSymbol, Diagnostic> {
    VegaSymbol::from_name(name).ok_or_else(|| diag::err_internal(format!("the point shape {name:?} is no Vega symbol")))
}

/// How the engine reads a scatter axis: it bakes the y axis (headroom, count, the step floor) and
/// leaves x unbaked, ticked by Vega at its count with no headroom, so an x headroom refuses.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Baked {
    X,
    Y,
}

/// The value axis over `values`. A log axis (the engine's `LogAxis`) ticks at d3's default count on y
/// (the axis's own under layers) and at the axis's own on x, and has no zero to join; every other scale ticks and rounds as a linear one. `nice` forces
/// the rounding of a y that spans layers (Vega-Lite's union brings its default back). `independent` marks a panel's
/// axis under `multiples.scale: independent`, with the extent of every row its gutter is sized over.
#[allow(clippy::too_many_arguments)]
pub(crate) fn value_axis(context: &Context,
    ladder: &AxisLadder<'_>,
    scale: ValueScale,
    baked: Baked,
    (zero, nice, independent): (Zero, Option<bool>, Option<Extent>),
    values: &[f64],
    format: ResolvedFormat,
    labeling: AxisLabeling,
) -> Result<ValueAxis, Diagnostic> {
    let what = if baked == Baked::Y { "y domain" } else { "x domain" };
    let (headroom, axis_count, min_step) = match baked {
        Baked::Y => (
            ladder.headroom().unwrap_or(0.0),
            count(ladder)?,
            d3rs::numeral_scale::tick_min_step_for_format(&format.spec),
        ),
        // The engine bakes headroom onto a measure axis only: a scatter x with `scale.headroom` reaches its renderer unbaked.
        Baked::X => (0.0, None, None),
    };
    let mut domain = match scale {
        ValueScale::Log { base } => {
            let mut spec = log_spec(base, ladder, baked, nice, &format)?;
            if let Some(open) = ladder.open_end().filter(|_| baked == Baked::Y) {
                spec.authored = spec.authored.or(domain::close_open_ends(&ladder.chart, open, values, (false, true, 0.0, false))?);
            }
            cartesian::log_domain(context, spec.base, spec.count, spec.authored, cartesian::LogLaw { nice: spec.nice, rungs: spec.rungs.clone(), pad: None }, values, &spec.format, what)?
        }
        scale => {
            let axis = domain::Axis {
                scale,
                zero,
                headroom,
                percent: format.spec.contains('%'),
                count: axis_count,
                values: authored_rungs(ladder, baked)?,
                domain: ladder.domain(),
                include: ladder.include().to_vec(),
                min_step,
                // An axis no row feeds is Vega's zero-span domain with its lone `0` tick, as an independent panel's is.
                independent: independent.is_some() || values.is_empty(),
                nice,
                authored_nice: ladder.nice(),
                floor: None,
                empty_base: false,
                mark: domain::Mark::Points,
            };
            let axis = if baked == Baked::Y && !values.is_empty() { cartesian::close_open_domain(ladder, axis, values)? } else { axis };
            cartesian::linear_domain(context, &axis, values, &format, &labeling, what)?
        }
    };
    if baked == Baked::X && !scale.is_log() {
        let count = count(ladder)?;
        let target = count.unwrap_or(Count::Auto).target();
        // The engine fits an x to its data only clear of zero a pinned `zero: false` fits whatever the data spans, and a fit across zero stays niced.
        if domain.authored.is_none() && ladder.nice() != Some(false) && (zero == Zero::Pinned(false) || zero == Zero::Free && !cartesian::spans_zero(values)) {
            let data = (domain.extent.lo(), domain.extent.hi());
            let (lo, hi) = domain::nice_clear_of_data(data.0, data.1, data, target, None);
            domain.bounds = Bounds { extent: Extent::new(lo, hi).map_err(crate::bound::Invalid::within(&format!("scatter {what}")))?, reason: BoundsReason::ClearOfData };
        }
        domain.ladder = x_ladder(context, (count.and_then(Count::authored), ladder.min_step()), &domain, &format, &labeling)?;
    }
    if baked == Baked::X && ladder.domain_has_text() {
        cartesian::collapse_to_start(&mut domain, &format!("scatter {what}"))?;
    }
    // An independent panel bakes no domain, nor does an axis that sets no `ticks.count`: one that keeps no zero rounds clear of
    // its data, as x does.
    let unbaked = independent.is_some() && zero == Zero::Pinned(false)
        || axis_count.is_none() && zero == Zero::Free && !cartesian::spans_zero(values);
    if baked == Baked::Y && unbaked && !scale.is_log() && domain.authored.is_none() && !values.is_empty() {
        let data = values.iter().copied().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
        let (lo, hi) = domain::nice_clear_of_data(data.0, data.1, data, 10, None);
        domain.bounds = Bounds { extent: Extent::new(lo, hi).map_err(crate::bound::Invalid::within(&format!("scatter {what}")))?, reason: BoundsReason::ClearOfData };
    }
    let unfed = independent.is_some() && values.is_empty();
    if unfed {
        let bounds = domain.bounds.extent;
        domain.bounds.reason = BoundsReason::Unfed;
        domain.ladder = Ladder::Fixed(FixedLadder::new(Vec::new(), bounds).map_err(crate::bound::Invalid::within(&format!("scatter {what}")))?);
    }
    if baked == Baked::Y && ladder.reverse() {
        domain.reverse();
    }
    let mut axis = cartesian::value_axis(domain, format, labeling, baked == Baked::Y)?;
    // An independent panel's gutter is sized over every row estimates the labels once; an axis no row feeds over its lone `0`.
    let empty = values.is_empty().then(|| Extent::new(0.0, 0.0)).transpose().map_err(crate::bound::Invalid::within(&format!("scatter {what}")))?;
    if let Some(rows) = independent.or(empty).filter(|_| !unfed) {
        axis.estimate = Some(Box::new(GutterEstimate { rows, format: None, unbaked: false, log_base: match scale { ValueScale::Log { base } => Some(base), _ => None }, measured: false }));
    }
    Ok(axis)
}

/// What makes a log axis' domain: the tick count Vega ticks it at, its authored pair, rounding and rungs, and the format its rungs print in.
fn log_spec(base: f64, ladder: &AxisLadder<'_>, baked: Baked, layered: Option<bool>, format: &ResolvedFormat) -> Result<bound::LogSpec, Diagnostic> {
    let count = match baked {
        // A layered spec reads the axis's own baked count (6 unset) where a lone chart's log axis keeps d3's default.
        Baked::Y if layered.is_some() => match count(ladder)? {
            Some(Count::N(n)) => n,
            Some(Count::Auto) | None => 6,
        },
        Baked::Y => cartesian::LOG_TICK_COUNT,
        Baked::X => count(ladder)?.unwrap_or(Count::Auto).target(),
    };
    // Vega labels an unformatted log x with d3's bare `,` specifier (`log_x_axis`).
    let bare = ResolvedFormat { spec: ",".into(), ..ResolvedFormat::default() };
    let printed = if baked == Baked::X && *format == ResolvedFormat::default() { bare } else { format.clone() };
    Ok(bound::LogSpec { base, count, authored: ladder.domain(), nice: ladder.nice(), rungs: authored_rungs(ladder, baked)?, format: printed })
}

/// A log axis under an authored `scale.padding`: its own law over the data, the pair widened by those pixels of the plot's length.
fn padded_log(axis: ValueAxis, base: f64, ladder: &AxisLadder<'_>, baked: Baked, layered: Option<bool>, pad: f64, cut: Option<Box<bound::PadCut>>) -> Result<ScaleKind, Diagnostic> {
    let spec = log_spec(base, ladder, baked, layered, &axis.format)?;
    Ok(ScaleKind::Padded(bound::PaddedAxis { axis, pad, rounding: bound::PaddedRounding::Logged(Box::new(spec)), tear: None, cut }))
}

/// The ladder an axis authors: the engine reads `scale.values` on the measure axis only, so a scatter x draws as one that sets none.
fn authored_rungs(ladder: &AxisLadder<'_>, baked: Baked) -> Result<Option<Vec<f64>>, Diagnostic> {
    if baked == Baked::Y { ladder.values() } else { Ok(None) }
}

/// A numeric x's ladder over its bounds, each rung printed as an unbaked one: the step picker's at an authored `count`, else
/// the ladder of every step the axis may draw at, for layout to pick from by the plot's width.
pub(crate) fn x_ladder(context: &Context, (count, min_step): (Option<usize>, Option<f64>), domain: &ValueDomain, format: &ResolvedFormat, labeling: &AxisLabeling) -> Result<Ladder, Diagnostic> {
    let bounds = domain.bounds.extent;
    let (lo, hi) = (bounds.lo(), bounds.hi());
    let ladder = |ticks: Vec<f64>| -> Result<FixedLadder, Diagnostic> {
        let rungs = format.label_unbaked(context, &context.number_locale, ticks, labeling, domain.max.is_some())?;
        FixedLadder::new(rungs, bounds).map_err(crate::bound::Invalid::within("scatter x ladder"))
    };
    let picked = ladder(d3rs::ticks::vega_ticks(lo, hi, count.unwrap_or(domain::AUTO_TICK_TARGET), min_step))?;
    let steps = match count {
        Some(_) => Vec::new(),
        None => d3rs::ticks::candidate_steps(lo, hi, min_step, domain::printed_unit(cartesian::is_percent(format)), d3rs::ticks::AXIS_K_TIER)
            .into_iter()
            .map(|step| Ok((step, ladder(d3rs::ticks::step_ticks(lo, hi, step))?)))
            .collect::<Result<_, Diagnostic>>()?,
    };
    Ok(Ladder::Fixed(picked.with_steps(steps)))
}

/// Whether zero is on a scatter x: an authored domain decides alone, else a pinned zero, a percent
/// axis's anchored one or data that reaches it.
fn x_holds_zero(axis: &ValueAxis, zero: Zero, percent: bool, values: &[f64]) -> bool {
    match axis.domain.authored {
        Some(authored) => authored.extent.lo() <= 0.0 && 0.0 <= authored.extent.hi(),
        None => zero == Zero::Pinned(true) || (percent && zero == Zero::Anchored) || cartesian::spans_zero(values),
    }
}

/// The scale `x` draws on, read off the data: a chart with no rows has none to read, and its frame is
/// drawn over a number x, as is a declared number column with no value, whose rows draw no point.
fn x_channel(id: &ChartId, chart: &ScatterChart, run: &RunResult) -> Result<ChannelType, Diagnostic> {
    let x_field = chart.cartesian.x.as_ref().expect("`positional::bound` names a cartesian chart's `x:`").as_str();
    let dataset = cartesian::dataset(id, &chart.cartesian, run)?;
    if dataset.rows.is_empty() {
        return Ok(ChannelType::Quantitative);
    }
    let kind = field_kind(&dataset.schema, &dataset.rows, x_field)?;
    // The engine types a column off its cells (`infer_vega_type`), where a boolean is a number, though no boolean is a value
    // (`row_num`): a boolean x draws no row.
    let channel = match kind {
        ColumnKind::Empty if dataset.schema.get(x_field).map_err(Diagnostic::refused)?.is_number() => ChannelType::Quantitative,
        ColumnKind::Boolean => ChannelType::Quantitative,
        kind => channel_type(kind, Role::Dimension, x_field)?,
    };
    Ok(channel)
}

/// The scale type `y` styles its axis on (a date is temporal, any other non-number nominal) and
/// whether it draws on a number scale, which Vega-Lite decides off the cells (`infer_vega_type`): a column of numbers and
/// booleans does, though a boolean is no value (`row_num`), and every other column is a band of its cells as text. A chart
/// with no rows has none to read and its frame is drawn over a number y.
fn y_channel(id: &ChartId, chart: &ScatterChart, run: &RunResult) -> Result<(ChannelType, bool), Diagnostic> {
    let Some(Columns::One(y_field)) = &chart.cartesian.y else { unreachable!("a list `y:` draws on a number y without reading it") };
    let y_field = y_field.as_str();
    let dataset = cartesian::dataset(id, &chart.cartesian, run)?;
    if dataset.rows.is_empty() {
        return Ok((ChannelType::Quantitative, true));
    }
    let declared_number = dataset.schema.get(y_field).map_err(Diagnostic::refused)?.is_number();
    let style = match field_kind(&dataset.schema, &dataset.rows, y_field)? {
        // The engine types an inline column off its cells, so it raises its column-type error for one with no value.
        ColumnKind::Empty if declared_number => return Err(diagnostic::result_column::holds_no_value(y_field, "")),
        ColumnKind::Empty => ChannelType::Nominal,
        kind => channel_type(kind, Role::Free, y_field)?,
    };
    let number = crate::temporal::infer_vega_type(&dataset.schema, &dataset.rows, y_field).map_err(Diagnostic::refused)? == crate::temporal::VegaType::Quantitative;
    Ok((style, number))
}

/// Whether the board authors `axis_x.type: nominal` for `chart`, read off the ladder a temporal x would walk.
fn placed_nominal(chart: &ScatterChart, board: &Board, measures: Option<&[String]>, y_type: ChannelType, placed: &Placed<'_>) -> Result<bool, Diagnostic> {
    let prelude = match measures {
        Some(measures) => Prelude::wide(&chart.cartesian, board, ChannelType::Temporal, y_type, measures, placed),
        None => Prelude::of(&chart.cartesian, board, ChannelType::Temporal, y_type, placed),
    }?;
    Ok(prelude.x_ladder.x_type() == Some("nominal"))
}

/// Whether the board's axes read a text x as dates, off the ladder a temporal x would walk.
fn placed_reads_time(chart: &ScatterChart, board: &Board, measures: Option<&[String]>, y_type: ChannelType, placed: &Placed<'_>) -> Result<bool, Diagnostic> {
    let prelude = match measures {
        Some(measures) => Prelude::wide(&chart.cartesian, board, ChannelType::Temporal, y_type, measures, placed),
        None => Prelude::of(&chart.cartesian, board, ChannelType::Temporal, y_type, placed),
    }?;
    Ok(prelude.x_ladder.reads_text_as_time())
}

/// A row's x cell: a number, the text of a date, a year written as a number, or a category.
#[derive(Clone, Copy)]
enum XCell<'a> {
    Num(f64),
    Date(&'a str),
    Year(i64),
    /// `None` is a null category.
    Category(Option<&'a str>),
}

/// A row's y cell: a number or a category.
#[derive(Clone, Copy)]
enum YCell<'a> {
    Num(f64),
    Category(Option<&'a str>),
}

/// `None` for a null, and for a date cell with no text, which the engine reads as no value
/// (`scatter.rs`: `x_reading`). A category is a cell whatever it holds: a null one is a band of its own
/// (`kept_reading`).
fn x_cell(key: &Key, x_type: ChannelType) -> Result<Option<XCell<'_>>, Diagnostic> {
    match x_type {
        ChannelType::Quantitative => match key {
            Key::Bool(_) => Ok(None),
            key => Ok(value(key)?.map(XCell::Num)),
        },
        ChannelType::Nominal => category(key).map(|category| Some(XCell::Category(category))),
        ChannelType::Temporal => match key {
            Key::Null => Ok(None),
            Key::Text(text) | Key::Date { text, .. } => Ok((!text.is_empty()).then_some(XCell::Date(text))),
            Key::Int(year) => Ok(Some(XCell::Year(*year))),
            other => Err(diag::err_internal(format!("a temporal x column decoded to {other:?}"))),
        },
    }
}

fn y_cell(key: &Key, y_nominal: bool) -> Result<Option<YCell<'_>>, Diagnostic> {
    match (y_nominal, key) {
        (true, key) => category(key).map(|category| Some(YCell::Category(category))),
        (false, Key::Bool(_)) => Ok(None),
        (false, key) => Ok(value(key)?.map(YCell::Num)),
    }
}

/// A category cell: its text, `None` for a null. A boolean is its JSON text, as the engine's `category_text` reads it.
fn category(key: &Key) -> Result<Option<&str>, Diagnostic> {
    match key {
        Key::Text(text) | Key::Date { text, .. } | Key::Num { text, .. } => Ok(Some(text)),
        Key::Bool(on) => Ok(Some(if *on { "true" } else { "false" })),
        Key::Null => Ok(None),
        other => Err(diag::err_internal(format!("a text axis decoded to {other:?}"))),
    }
}

/// A number x an enabled torn baseline widens: an engine-chosen domain that leaves zero out is drawn past its end nearest zero, where
/// the paper stands. An authored domain tears on its own end and a log axis has no zero to cut off.
fn torn_x(kind: ScaleKind, tear: Option<&bound::TornBaseline>) -> ScaleKind {
    let Some(tear) = tear else { return kind };
    match kind {
        ScaleKind::Padded(padded) => ScaleKind::Padded(bound::PaddedAxis { tear: Some(tear.amplitude), ..padded }),
        ScaleKind::Linear(axis) if axis.domain.authored.is_none() && !axis.domain.scale.is_log() && crate::plot::tear::torn_edge_value(axis.domain.bounds.extent.lo(), axis.domain.bounds.extent.hi()).is_some() => {
            ScaleKind::Padded(bound::PaddedAxis { axis, pad: 0.0, rounding: bound::PaddedRounding::Fitted, tear: Some(tear.amplitude), cut: None })
        }
        other => other,
    }
}

/// The x scale of the drawn rows, each one's position on it and the x row of its hover.
struct PlacedX {
    kind: ScaleKind,
    /// Whether the x grid's threshold rule draws.
    threshold: bool,
    /// Whether the x grid's rule at 100% draws.
    unity: bool,
    at: Vec<Pos>,
    text: Vec<String>,
    /// Where each layer's date stands on an ordinal date x's bands (`dated_point_x`).
    layer_slots: Option<crate::layer_x::Slots>,
}

/// The y scale of the drawn rows, each one's value on it (a band's index on a point scale) and the y row of
/// its hover.
struct PlacedY {
    at: Vec<f64>,
    text: Vec<String>,
}

/// A measure scale under an authored `scale.padding`: its domain widens by those pixels of the plot's own height, which layout
/// settles (`unauthored_measure_domain`), then rounds as the scale did unpadded.
fn padded_y(kind: ScaleKind, (ladder, layered): (&AxisLadder<'_>, Option<bool>), cut: Option<Box<bound::PadCut>>) -> Result<ScaleKind, Diagnostic> {
    let pad = ladder.padding().unwrap_or(0.0);
    let ScaleKind::Linear(axis) = kind else { return Ok(kind) };
    if pad == 0.0 {
        return Ok(ScaleKind::Linear(axis));
    }
    if let ValueScale::Log { base } = axis.domain.scale {
        return padded_log(axis, base, ladder, Baked::Y, layered, pad, cut);
    }
    let rounding = match axis.domain.bounds.reason {
        // A panel holding no value has no extent to widen.
        BoundsReason::Empty | BoundsReason::Unfed => return Ok(ScaleKind::Linear(axis)),
        BoundsReason::Niced | BoundsReason::LayerNiced => bound::PaddedRounding::Rounded,
        BoundsReason::ClearOfData => bound::PaddedRounding::Cleared,
        BoundsReason::Fitted | BoundsReason::Pinned | BoundsReason::Authored | BoundsReason::Stacked => bound::PaddedRounding::Widened,
    };
    Ok(ScaleKind::Padded(bound::PaddedAxis { axis, pad, rounding, tear: None, cut }))
}

/// A point scale over the distinct `categories`, `padding` of a step outside the first and last band, and each
/// cell's band and hover text.
fn point_scale(categories: &[Option<&str>], sorted: Option<&BandDomain>, (padding, as_band, round): (f64, bool, bool), field: &str) -> Result<(ScaleKind, Vec<usize>, Vec<String>), Diagnostic> {
    let domain = match sorted {
        Some(domain) => domain.clone(),
        None => ascending_domain(categories)?,
    };
    let band_of: HashMap<&str, usize> = domain.text().iter().enumerate().map(|(band, text)| (text.as_str(), band)).collect();
    let bands = categories.iter().map(|category| band_of[category.unwrap_or("null")]).collect();
    let text = categories.iter().map(|category| category.unwrap_or("null").to_string()).collect();
    Ok((ScaleKind::Point { domain, padding, field: field.to_string(), as_band, round, inset: 0.0 }, bands, text))
}

/// The category x of the `drawn` rows: a point scale over the x axis' `scale.padding`, which the engine reads
/// where the theme leaves none as Vega's own 0.5 (`point_x_padding`). A mirrored facet's ghost layer shares the x
/// encoding and makes Vega compile a band scale (`mirror_wants_band`), whose centers are a point scale's over half a
/// step of padding.
fn point_x(p: &Prelude<'_>, (mirrored, numeric_xs): (bool, Option<&[Key]>), drawn: &[(usize, XCell<'_>, YCell<'_>)], layer_categories: Option<&[Option<String>]>) -> Result<PlacedX, Diagnostic> {
    let mut categories: Vec<Option<&str>> = drawn.iter().map(|(_, x, _)| match x {
        XCell::Category(category) => *category,
        _ => unreachable!("a text x holds categories"),
    }).collect();
    // Every layer's category joins the one scale the base's x makes, after the rows' own: the drawn rows alone are placed. A layered
    // chart's scale lists its categories as the rows first name them, where a plain scatter's sorts them.
    let rows = categories.len();
    // A layered scale keys its categories by their text, as Vega does, so a null and the text `null` stand on one band.
    let appearance = layer_categories.map(|layer| {
        categories.extend(layer.iter().map(Option::as_deref));
        for category in &mut categories {
            category.get_or_insert("null");
        }
        let mut seen: Vec<&str> = Vec::new();
        for category in categories.iter().flatten() {
            if !seen.contains(category) {
                seen.push(category);
            }
        }
        let (keys, text): (Vec<Key>, Vec<String>) = seen.into_iter().map(|text| (Key::Text(text.to_string()), text.to_string())).unzip();
        BandDomain::new(keys, text).expect("distinct categories, one text each")
    });
    // A number x an authored `type: nominal` bands lists its categories by value, not by the text they print as.
    let by_value = numeric_xs.filter(|_| appearance.is_none()).map(|xs| {
        let mut seen: Vec<(f64, &str)> = Vec::new();
        for (row, x, _) in drawn {
            let XCell::Category(Some(text)) = x else { continue };
            let Key::Num { value, .. } = &xs[*row] else { unreachable!("a number x column's category is a Num key") };
            if !seen.iter().any(|(_, seen)| seen == text) {
                seen.push((*value, text));
            }
        }
        seen.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (keys, text): (Vec<Key>, Vec<String>) = seen.into_iter().map(|(_, text)| (Key::Text(text.to_string()), text.to_string())).unzip();
        BandDomain::new(keys, text).expect("distinct categories, one text each")
    });
    let (kind, mut bands, mut text) = point_scale(&categories, appearance.as_ref().or(by_value.as_ref()), (p.x_ladder.padding().unwrap_or(0.5), mirrored, p.x_ladder.round()), p.x_field)?;
    bands.truncate(rows);
    text.truncate(rows);
    Ok(PlacedX { kind, threshold: false, unity: false, at: bands.into_iter().map(Pos::Band).collect(), text, layer_slots: None })
}

/// An authored `sort:` over a category y: the order the whole chart ranks its categories in, and what each panel that
/// narrows to its own categories ranks them by over its own rows (`point_scale_domain`).
struct RankedY<'a> {
    whole: BandDomain,
    sort: Sort<'a>,
    /// Every row's category, one per row of `rows`.
    categories: Vec<Option<&'a str>>,
    rows: &'a [serde_json::Map<String, serde_json::Value>],
}

/// The category y of the `drawn` rows: a point scale a half step in from each end, whatever the y axis'
/// `scale.padding` (the engine's `band`, `(0.5 + i) / n`). `own` is the panel count of a facet whose panels narrow to
/// their own categories: one scale per panel over the rows `panel_of` seats in it (each holds a drawn row), each row at its slot in its own panel's,
/// ranked by the panel's own rows under an authored `sort:`.
fn point_y(p: &Prelude<'_>, sorted: Option<&RankedY<'_>>, drawn: &[(usize, XCell<'_>, YCell<'_>)], (panel_of, own): (&[usize], Option<usize>)) -> Result<(Vec<ScaleKind>, PlacedY), Diagnostic> {
    let categories: Vec<Option<&str>> = drawn.iter().map(|(_, _, y)| match y {
        YCell::Category(category) => *category,
        YCell::Num(_) => unreachable!("a text y holds categories"),
    }).collect();
    let Some(panels) = own else {
        let (kind, bands, text) = point_scale(&categories, sorted.map(|ranked| &ranked.whole), (0.5, false, false), p.y_field)?;
        return Ok((vec![kind], PlacedY { at: bands.into_iter().map(|band| band as f64).collect(), text }));
    };
    let (mut at, mut text, mut kinds) = (vec![0.0; drawn.len()], vec![String::new(); drawn.len()], Vec::new());
    for panel in 0..panels {
        let seated: Vec<usize> = (0..drawn.len()).filter(|&at| panel_of[drawn[at].0] == panel).collect();
        let ranked = sorted
            .map(|ranked| {
                let own_rows: Vec<usize> = (0..ranked.rows.len()).filter(|&row| panel_of[row] == panel).collect();
                let rows: Vec<serde_json::Map<String, serde_json::Value>> = own_rows.iter().map(|&row| ranked.rows[row].clone()).collect();
                let categories: Vec<Option<&str>> = own_rows.iter().map(|&row| ranked.categories[row]).collect();
                sorted_point_domain(&rows, &categories, ranked.sort)
            })
            .transpose()?;
        let (kind, bands, texts) = point_scale(&seated.iter().map(|&index| categories[index]).collect::<Vec<_>>(), ranked.as_ref(), (0.5, false, false), p.y_field)?;
        for ((&index, band), shown) in seated.iter().zip(bands).zip(texts) {
            (at[index], text[index]) = (band as f64, shown);
        }
        kinds.push(kind);
    }
    Ok((kinds, PlacedY { at, text }))
}

/// A time x cell read by its text: a year written as a number is keyed as the x-type law's rewrite keys it (`row_str`).
fn date_text<'a>(x: &XCell<'a>) -> Result<std::borrow::Cow<'a, str>, Diagnostic> {
    match x {
        XCell::Date(text) => Ok(std::borrow::Cow::Borrowed(*text)),
        XCell::Year(year) => Ok(std::borrow::Cow::Owned(year.to_string())),
        XCell::Num(x) => Err(diag::err_internal(format!("a time x read the number {x}"))),
        XCell::Category(_) => unreachable!("a time x holds dates"),
    }
}

/// The date a hover names for `instant`: at the data's grain, or the time of day over rows of one or two days.
/// `clock` is the domain's [`TimeDomain::clock_header`], read once per chart.
fn date_header(context: &Context, domain: &TimeDomain, clock: Option<time::ClockHeader>, instant: &Instant) -> Result<String, Diagnostic> {
    match clock {
        Some(clock) => clock.text(context, instant.at).map_err(diag::err_internal),
        None => crate::temporal::tooltip_header_date(context, instant.date, domain.header_grain()).map_err(diag::err_internal),
    }
}

/// The time x of the `drawn` rows: the line's domain over their dates and the `layer_dates` of every layer, each point at
/// its instant. The hover names the date at the data's grain, or the time of day over rows of one or two days.
fn time_x(context: &Context, id: &ChartId, dataset: &Dataset, p: &Prelude<'_>, drawn: &[(usize, XCell<'_>, YCell<'_>)], layer_dates: &[String], label_rules: Option<bound::TimeLabelRules>) -> Result<PlacedX, Diagnostic> {
    let cells: Vec<std::borrow::Cow<'_, str>> = drawn.iter().map(|(_, x, _)| date_text(x)).collect::<Result<_, _>>()?;
    let texts: Vec<&str> = cells.iter().map(|text| text.as_ref()).chain(layer_dates.iter().map(String::as_str)).collect();
    let label_format = p.x_ladder.labels_format().map(|authored| resolve_format_parts(&authored, p.formats(context))).transpose()?;
    let law = time::x_law(context, dataset, p.x_field, "scatter", &p.x_ladder, false)?;
    // The engine's axis builder `expect`s a calendar grain under an ordinal date column and panics where there is none.
    if law.0.vl_type == crate::temporal::VegaType::Ordinal {
        return Err(diag::err_internal("a scatter date x typed ordinal with no calendar grain: a date column routes ordinal only over a calendar grain"));
    }
    let mut domain = time::x_domain(context, id.as_str(), "scatter", &law, p.x_field, &p.x_ladder, (label_format.as_ref().map(|format| format.spec.as_str()), p.formats(context)), &texts)?;
    domain.label_rules = label_rules;
    // An authored `scale.continuous.domain` seats its ends on the plot's edges: no edge pad stands off them.
    domain.pad = p.x_ladder.padding().filter(|pad| *pad != 0.0).or(domain.pinned.map(|_| 0.0));
    let texts = &texts[..cells.len()];
    let instants = texts
        .iter()
        .map(|text| domain.axis.get(text).ok_or_else(|| diag::err_internal(format!("the time axis read every x, but not {text:?}"))))
        .collect::<Result<Vec<&Instant>, _>>()?;
    let clock = domain.clock_header(context, p.x_ladder.hours24())?;
    let text = instants.iter().map(|instant| date_header(context, &domain, clock, instant)).collect::<Result<_, _>>()?;
    let at = instants.into_iter().map(|instant| Pos::Time(instant.clone())).collect();
    Ok(PlacedX { kind: ScaleKind::Time(domain), threshold: false, unity: false, at, text, layer_slots: None })
}

/// A date x an authored `type: ordinal` bands: a point scale over every calendar bucket from the first to the last, each
/// point in the bucket holding its date and headed by the date it carried. `None` over a time scale.
fn dated_point_x(context: &Context, id: &ChartId, dataset: &Dataset, p: &Prelude<'_>, drawn: &[(usize, XCell<'_>, YCell<'_>)], layer_dates: &[String], banded: bool) -> Result<Option<PlacedX>, Diagnostic> {
    let Some(time::Bucketing { unit, fiscal_start, rewritten, .. }) = time::ordinal_bucketing(context, dataset, p.x_field, "scatter", &p.x_ladder)? else { return Ok(None) };
    let texts = drawn.iter().map(|(_, x, _)| date_text(x).map(std::borrow::Cow::into_owned)).collect::<Result<Vec<String>, _>>()?;
    let law_dates: Vec<String> = texts.iter().map(|text| rewritten.get(text).unwrap_or(text).clone()).collect();
    let mut bands = time::date_bands(context, id.as_str(), "scatter", p.x_field, &texts, layer_dates, (unit, fiscal_start), false, None, rewritten)?;
    // The engine's point scale holds the dates its rows carry (its axis labels them, thinned, whichever bucket they fall in).
    let speaking: Vec<String> = bands.domain.listed().into_iter().zip(bands.domain.keys()).map(|(start, key)| bands.keys.iter().position(|row| row == key).map_or(start, |row| law_dates[row].clone())).collect();
    bands.domain = bands.domain.clone().speaking(speaking).expect("a dated band's dates speak for its domain");
    // The one point scale a layer shares holds a category for each layer date off a bucket's start, after the buckets in the order
    // their dates state (`union_x_domain`), and that date stands on its own band.
    let mut layer_buckets = bands.layer_buckets.clone();
    if !bands.layer_off_start.is_empty() {
        let rows: Vec<serde_json::Map<String, serde_json::Value>> = layer_dates.iter().map(|date| serde_json::Map::from_iter([("x".to_string(), serde_json::Value::String(date.clone()))])).collect();
        let union = crate::layer_x::union_x_domain(&bands.domain.listed(), &[(&rows, "x")], false);
        bands.domain = BandDomain::dated(union.domain, unit, fiscal_start).expect("the union lists each date once");
        layer_buckets.extend(bands.layer_off_start.iter().map(|date| (date.clone(), date.clone())));
    }
    let at = bands.slots()?.into_iter().map(Pos::Band).collect();
    let layer_slots = Some(crate::layer_x::Slots::bucketed(&bands.domain, &layer_buckets, &std::collections::HashSet::new(), bands.layer_headers.clone()));
    let kind = ScaleKind::Point { domain: bands.domain, padding: p.x_ladder.padding().unwrap_or(0.5), field: p.x_field.to_string(), as_band: banded, round: p.x_ladder.round(), inset: 0.0 };
    Ok(Some(PlacedX { kind, threshold: false, unity: false, at, text: bands.headers, layer_slots }))
}

/// `chart` bound over its run, in the style of `body`, the board body that places it. No rows is
/// [`bound::Cartesian::NoData`] in the chart's frame, once the chart's own style has passed the refusals. The board's legend view
/// is applied when `viewed`; unset, the chart binds as it draws with none, a held view's unviewed twin.
pub fn bind(
    id: &ChartId,
    chart: &ScatterChart,
    board: &Board,
    run: &RunResult,
    placed: &Placed<'_>,
    scales: &[CategoryColorScale],
    viewed: bool,
) -> Result<bound::Chart, Diagnostic> {
    let context = placed.context;
    if let Some(failure) = tooltip_beside_date_y(id, chart, run, placed)? {
        return Ok(bound::Chart { title: None, subtitle: None, frame: None, family: Err(failure) });
    }
    let host = crate::layer_checks::Host { family: crate::layer_checks::Family::Scatter, fields: &chart.cartesian, horizontal: false, y_start: None };
    crate::layer_checks::check_layers(id, board, &host, &layers::drawn_layers(&chart.layers), run, placed)?;
    crate::layer_checks::base_labels_field(id, &host, &[chart.style.marks.point.point.labels.base.field.as_deref()], &layers::drawn_layers(&chart.layers), run, placed)?;
    let color_field = chart.cartesian.color.as_ref().map(ColorColumn::as_str);
    // A held view narrows the rows to the series it shows and refits the value axes to them; a layer names series of its own
    // that the narrowing does not reach. A list `y:`'s series are measures, which no view hides.
    let holds_view = color_field.is_some() && chart.cartesian.multiples.is_none() && run.variables.contains_key(&crate::legend_view::param(placed.public_id));
    // The engine raises these as the chart's own errors, ahead of anything this bind refuses.
    let error = if chart.cartesian.multiples.is_some() { cartesian::centered_legend_error(placed, color_field.is_some())? } else { None };
    // A category x is ordered by Vega alone, so a `sort:` there draws nothing, and a category y takes the authored order; either must name a column.
    let error = match (error, &chart.cartesian.sort) {
        (None, Some(sort)) => {
            let rows = &cartesian::dataset(id, &chart.cartesian, run)?.rows;
            crate::plot::band::check_sort_field(rows, sort.by.as_str()).err().map(|error| error.with_sink_param("chart_id", placed.public_id.into()))
        }
        (error, _) => error,
    };
    if let Some(error) = error {
        return Ok(failure_card(id, error));
    }
    if let Some(error) = refuse_unframed_ink(chart, placed.public_id) {
        return Ok(failure_card(id, error));
    }
    let field_labels: HashMap<String, String> = chart.cartesian.labels.field_labels.clone().into_iter().collect();
    let measures: Option<Vec<String>> = match &chart.cartesian.y {
        Some(Columns::Many(measures)) => Some(measures.iter().map(|measure| measure.as_str().to_string()).collect()),
        _ => None,
    };
    let wide = measures.as_deref().map(|measures| WideY { chart: placed.public_id, measures, field_labels: &field_labels, dimension: color_field });
    let title = placed.chart_text(context, id, chart.cartesian.shared.title.as_ref(), run)?;
    let subtitle = placed.chart_text(context, id, chart.cartesian.shared.subtitle.as_ref(), run)?;
    // A list `y:` folds onto one number axis (`y_ch_type` is quantitative for a list).
    let (y_type, y_number) = if wide.is_some() { (ChannelType::Quantitative, true) } else { y_channel(id, chart, run)? };
    let mut x_type = x_channel(id, chart, run)?;
    // An authored `type: nominal` reads a date-like text x, or a boolean one, as the plain categories it is.
    let x_boolean = x_type == ChannelType::Quantitative && {
        let dataset = cartesian::dataset(id, &chart.cartesian, run)?;
        let x_field = chart.cartesian.x.as_ref().expect("`positional::bound` names a cartesian chart's `x:`").as_str();
        matches!(field_kind(&dataset.schema, &dataset.rows, x_field)?, ColumnKind::Boolean)
    };
    let forced_nominal = (matches!(x_type, ChannelType::Temporal | ChannelType::Quantitative) || x_boolean) && placed_nominal(chart, board, wide.as_ref().map(|wide| wide.measures), y_type, placed)?;
    if forced_nominal {
        x_type = ChannelType::Nominal;
    }
    // An authored `time_unit` (or `type: temporal`) reads a text x as dates, and raises on a value that is none.
    let forced_temporal = x_type == ChannelType::Nominal && placed_reads_time(chart, board, wide.as_ref().map(|wide| wide.measures), y_type, placed)?;
    if forced_temporal {
        x_type = ChannelType::Temporal;
    }
    let (temporal, x_nominal, y_nominal) = (x_type == ChannelType::Temporal, x_type == ChannelType::Nominal, !y_number);
    let prelude = |x_type| {
        let p = match &wide {
            Some(wide) => Prelude::wide(&chart.cartesian, board, x_type, y_type, wide.measures, placed),
            None => Prelude::of(&chart.cartesian, board, x_type, y_type, placed),
        }?;
        Ok::<_, Diagnostic>(p)
    };
    let mut p = prelude(x_type)?;
    p.reject_unfitted_open_domain()?;
    if forced_temporal {
        let dataset = cartesian::dataset(id, &chart.cartesian, run)?;
        if let Err(error) = time::require_dates(context, placed.public_id, dataset, p.x_field, "scatter", &p.x_ladder) {
            return Ok(failure_card(id, error));
        }
    }
    let (x_field, y_field) = (p.x_field, p.y_field);
    // A point links to its own row (`ClickInteractivityFeature`): the base's marks only, with `{{ x }}` of a date x as its ISO date.
    let automatic = match crate::tooltip::automatic_link(&chart.tooltip.tooltip, &chart.cartesian.shared.base, placed, board, run) {
        Err(error) if crate::tooltip::is_chart_error(&error) => return Ok(failure_card(id, error)),
        automatic => automatic?,
    };
    let link = crate::links::chart_link(chart.cartesian.shared.base.link.as_ref(), automatic, board)?;
    let link_fields = LinkFields { x: Some(LinkField { name: x_field, text: if temporal { LinkText::Date } else { LinkText::Raw } }), y: Some(LinkField::raw(y_field)), color: color_field.map(LinkField::raw), theta: None };
    if let Some((template, _)) = link {
        crate::links::require_encoded(template, link_fields.encoded(), placed.public_id)?;
    }
    let labels: HashMap<String, String> = chart.cartesian.labels.field_labels.clone().into_iter().collect();
    if p.y_ladder.domain_has_text() {
        return Err(diag::err_axis_domain_not_numbers(placed.public_id, "axis_y.scale.continuous.domain", p.y_ladder.domain_text()));
    }
    let host = crate::layer_checks::Host { family: crate::layer_checks::Family::Scatter, fields: &chart.cartesian, horizontal: false, y_start: None };
    for (log, side) in [(p.y_scale.is_log(), Side::Y), (p.x_scale.is_log(), Side::X)] {
        if log {
            crate::layer_checks::require_positive_layers(id, &host, &layers::drawn_layers(&chart.layers), run, placed, side, x_field)?;
        }
    }
    let over = dot_layers(chart, x_field, (id, run), placed, &labels)?;
    // The engine's own error (`render_facet`): a panel has no second value axis for a layer to own, and a category y puts every layer on one.
    if chart.cartesian.multiples.is_some() && !over.is_empty() && (y_nominal || layer_axis::pins_a_side(&over.iter().map(|layer| layer.layer).collect::<Vec<_>>())) {
        return Err(diag::err_multiples_dual_axis_layer("scatter"));
    }
    let chart_query = crate::hoisted(chart.cartesian.shared.base.query.as_ref())?;
    let declared = over.iter().map(|layer| layer_axis::declared(board, chart_query, layer.layer, p.formats(context))).collect::<Result<Vec<_>, _>>()?;
    let x_format = if x_type == ChannelType::Quantitative { axis_format(&p.x_ladder, p.formats(context))? } else { ResolvedFormat::default() };
    let x_annotation_format = if x_type == ChannelType::Quantitative { cartesian::ladderless_x_format(&p.x_ladder, p.x_scale.is_log(), &x_format, p.formats(context))? } else { ResolvedFormat::default() };
    let y_format = if y_nominal { ResolvedFormat::default() } else { axis_format(&p.y_ladder, p.formats(context))? };
    // The scales layers draw on over a category y print as a value axis does.
    let y_axis_format_nominal = if y_nominal && !chart.layers.is_empty() { column_format(Kind::Number, Tiers::default(), p.formats(context), None, None, &[])? } else { ResolvedFormat::default() };
    let authored_ends = (p.x_ladder.labels_format_authored().then(|| x_format.clone()), p.y_ladder.labels_format_authored().then(|| y_format.clone()));
    let source = cartesian::dataset(id, &chart.cartesian, run)?;
    // `scatter.py` resolves the rules over the query's own rows, before a list `y:` folds them.
    let rules = match mark_conditional::resolve(
        "scatter",
        placed.public_id,
        &chart.style.conditional,
        source,
        &placed.style.fonts,
        measures.as_deref().unwrap_or(&[]),
    ) {
        Ok(rules) => rules,
        Err(diagnostic) => return Ok(bound::Chart { title: None, subtitle: None, frame: None, family: Err(Failure { chart: id.clone(), diagnostic: diagnostic.with_sink_param("chart_id", placed.public_id.into()), table: None }) }),
    };
    // The engine raises these at resolve, from the authored `y:` alone, so a query that returned no rows raises them too.
    if let Some(wide) = &wide {
        wide::refuse_gradient_color(placed.public_id, "scatter", color_field, crate::channels::style_gradient(placed.chart, placed.own).is_some())?;
        wide.check()?;
    }
    if source.rows.is_empty() {
        return Ok(no_data(placed.derive()?, placed.public_id, run, title, subtitle));
    }
    // A column with no non-null value only defaults to nominal, and paints no tick label to protect.
    let x_defaulted = source.rows.iter().all(|row| row.get(p.x_field).is_none_or(serde_json::Value::is_null));
    if x_nominal && !x_defaulted {
        cartesian::check_text_axis_affix(&p.x_ladder, p.formats(context), placed.public_id, "axis_x")?;
    }
    if y_nominal {
        cartesian::check_text_axis_affix(&p.y_ladder, p.formats(context), placed.public_id, "axis_y")?;
    }
    cartesian::check_x(placed, &p, "scatter", false, (color_field, None), measures.as_deref().unwrap_or(&[]), source)?;
    let host = crate::layer_checks::Host { family: crate::layer_checks::Family::Scatter, fields: &chart.cartesian, horizontal: false, y_start: None };
    cartesian::with_x_facts(placed, &p, "scatter", false, (color_field, None), measures.as_deref().unwrap_or(&[]), |facts| crate::layer_checks::layer_x(id, &host, &layers::drawn_layers(&chart.layers), run, placed, facts))?;
    // The fold's rows are the engine's (`unfold_wide_rows`): the series' raw key in the label field, the measure's
    // cell in the value field.
    let fold = wide.as_ref().map(|wide| wide::fold_wide(wide, &source.rows)).transpose()?;
    let wide_fold = fold.is_some();
    let folded;
    let dataset = match &wide {
        Some(wide) => {
            // Without a `color:` dimension the fold is the authored `y:` order; with one it sorts the measures.
            let mut order = wide.measures.to_vec();
            if wide.dimension.is_some() {
                order.sort();
            }
            folded = crate::wide::unfold_wide_dataset(source, wide.measures, &order, wide.dimension).map_err(Diagnostic::refused)?;
            &folded
        }
        None => source,
    };
    // A `size:` column declared as text is the chart's error at render, as a point map's is.
    if let Some(field) = chart.size.as_ref().map(|size| size.as_str()) {
        if matches!(dataset.schema.get(field).map_err(Diagnostic::refused)?, column_types::ColumnType::String) {
            return Ok(measure_is_text(id, field, placed));
        }
    }
    let decoded = decode(context, dataset)?;
    // An integer x an authored `type: nominal` bands is the category its digits spell.
    let spelled: Vec<Key>;
    let xs = if x_type == ChannelType::Nominal && decoded.keys(x_field)?.iter().any(|key| matches!(key, Key::Int(_))) {
        spelled = decoded.keys(x_field)?.iter().map(|key| match key {
            Key::Int(number) => Key::Num { value: *number as f64, text: number.to_string() },
            other => other.clone(),
        }).collect();
        &spelled[..]
    } else {
        decoded.keys(x_field)?
    };
    let ys = decoded.keys(y_field)?;
    // A category y is no measure, and a list `y:` of several has no both-edge meaning,
    // so a columns facet leaves either unmirrored.
    let mirror = facets::mirrors(placed.public_id, chart.cartesian.multiples.as_ref(), p.y_ladder.mirror(), !y_nominal && wide.is_none() && chart.layers.is_empty())?;
    if let (true, Some(board_model::style::axis::AxisMirror::Relabel(relabel))) = (y_nominal, p.y_ladder.mirror()) {
        // The ghost relabels a category scale with a number format (`mirror_format`).
        let spec = crate::formats::authored_over(&[relabel.format.as_ref()]).and_then(|authored| authored.spec);
        crate::x_errors::gate_label_format(context,
            spec.as_deref(),
            "axis_y.mirror.format",
            y_field,
            crate::temporal::VegaType::Nominal,
            &dataset.rows,
            Some("axis_y.mirror.format relabels the shared y-scale on the opposite edge, and that scale is categorical here \u{2014} it can't carry a number format. Remove axis_y.mirror.format; to format the measure instead, author it on style.axis_x.labels.format."),
        )?;
    }
    let mut partition = facets::partition_rows(chart.cartesian.multiples.as_ref(), &decoded, dataset, mirror, facets::view_width(placed.style, if x_nominal { facets::ViewScale::Discrete } else { facets::ViewScale::Continuous }))?;
    let independent = chart.cartesian.multiples.as_ref().is_some_and(|multiples| multiples.scale == MultiplesScale::Independent);
    // A category y narrows to each panel's own categories once a panel holds a proper subset of them, never beside a
    // mirror; an independent scale owns them whatever the panels hold. Whether the
    // extra axis each panel then draws fits the card is layout's call.
    let own_y = y_nominal
        && !mirror
        && chart.cartesian.multiples.is_some()
        && (independent || crate::multiples::some_panel_narrower(partition.panels.iter().map(|panel| panel.rows.iter().filter(|&&row| ys[row] != Key::Null).map(|&row| format!("{:?}", ys[row])).collect())));
    if own_y {
        partition.layout = match partition.layout {
            Panels::Grid(grid) => Panels::Grid(grid.with_y(if independent { Sharing::Independent } else { Sharing::Narrowed })),
            single => single,
        };
    }
    let sizes = chart.size.as_ref().map(|channel| size_scale(channel.as_str(), dataset, &decoded)).transpose()?;
    let palette = effective_palette(&placed.own.charts.scatter.cartesian.painted.color.categorical, |own| own.palette.as_ref(), p.style)?;
    let gray = crate::effective_gray(&placed.own.charts.scatter.cartesian.painted.color.categorical, |own| own.palette.as_ref(), p.style)?;
    // A wide fold's colors are its own series, never a ramp.
    let numeric_colors = color_field.filter(|_| wide.is_none()).map(|field| cartesian::numeric_color(field, dataset, decoded.keys(field)?, scales, &palette, crate::channels::style_gradient(placed.chart, placed.own).is_some())).transpose()?.flatten();
    let source_decoded = wide.as_ref().map(|_| decode(context, source)).transpose()?;
    let baked_y = count(&p.y_ladder)?.is_some();
    // The view the board holds on the legend (`LegendView::of`): none where the legend cannot hide series. A held view draws only the
    // points of the series it shows, over the whole chart's categories, series and legend: the value axes fit the points it shows.
    let view_param = crate::legend_view::param(placed.public_id);
    let view = match color_field {
        Some(field) if viewed && holds_view && wide.is_none() && p.style.charts.hover_emphasis.visible => {
            let held = crate::legend_view::held_series(run, &view_param)?;
            Some(Variable::view(&view_param, held, present_series(&dataset.rows, field)))
        }
        _ => None,
    };
    let hidden: Vec<bool> = match (&view, color_field) {
        // A layered chart's points are all drawn under a held view, whose legend only presses and recedes its entries.
        (Some(view), Some(field)) if view.is_held() && chart.layers.is_empty() => dataset.rows.iter().map(|row| !view.holds(&row_str(row, field))).collect(),
        _ => vec![false; dataset.rows.len()],
    };
    let narrows = hidden.iter().any(|hidden| *hidden);
    // A view that shows no row draws no point and leaves the axes of the whole chart (`legend_view::axis_rows`).
    let outside: Vec<bool> = if hidden.iter().all(|hidden| *hidden) { vec![false; hidden.len()] } else { hidden.clone() };
    let mut drawn = Vec::new();
    let mut size_of_row = BTreeMap::new();
    // A text x with no text in it names no band, so no row has an x to draw at (the oracle's axis holds 0 values).
    let x_blank = x_nominal && xs.iter().all(|key| matches!(key, Key::Null));
    let (mut x_values, mut y_values) = (Vec::new(), Vec::new());
    // The zero verdict reads every row the view hides too (`legend_view::refit`), so a view of one series far from zero does not float the axis.
    let mut y_whole = Vec::new();
    // A row that draws nothing leaves the domain, yet its numeric x still reaches the smart-zero verdict (`zero::scatter_x`):
    // Python bakes it over every row of the dataset, before the filter on y, size and color.
    let mut undrawn_xs = Vec::new();
    // The y of each row whose x alone is invalid, by row: it draws no point, yet the engine keeps it in its panel's y range (`y_when_x_invalid`).
    let mut y_of_invalid_x: Vec<(usize, f64)> = Vec::new();
    // The engine draws a row only where Vega-Lite's `filterinvalid` keeps it
    // `kept_reading`): a value x, a value y, a size that is a number and a color that is. The x domain reads the drawn rows.
    // Python bakes the y edges from every row with a value y (`_domain.py`) under
    // `ticks.count: auto`; an unbaked y is fitted by the renderer to the kept rows and the rows whose x alone is
    // invalid (`y_when_x_invalid`).
    for (row, (x, y)) in xs.iter().zip(ys).enumerate() {
        let size = sizes.as_ref().map(|sizes| sizes[row]);
        let (x, y) = (if x_blank { None } else { x_cell(x, x_type)? }, y_cell(y, y_nominal)?);
        let colored = numeric_colors.as_ref().is_none_or(|colors| colors[row].is_some());
        let valid = size.is_none_or(|size| size.is_some()) && colored;
        let kept = x.is_some() && y.is_some() && valid;
        if let (Some(XCell::Num(x)), true) = (x, !kept || outside[row]) {
            undrawn_xs.push(x);
        }
        if let (None, Some(YCell::Num(y)), true) = (x, y, valid) {
            y_of_invalid_x.push((row, y));
        }
        // An unbaked y is fitted to the rows the renderer keeps and the rows whose x alone is invalid.
        if let (Some(YCell::Num(y)), None) = (y, &wide) {
            if baked_y || kept || (x.is_none() && valid) {
                y_whole.push(y);
            }
            if !outside[row] && (baked_y || kept || (x.is_none() && valid)) {
                y_values.push(y);
            }
        }
        if let (Some(x), Some(y), Some(size), true) = (x, y, size.map_or(Some(None), |size| size.map(Some)), colored) {
            drawn.push((row, x, y));
            if let Some(size) = size {
                size_of_row.insert(row, size);
            }
            if let (XCell::Num(x), false) = (x, outside[row]) {
                x_values.push(x);
            }
        }
    }
    // A scale no row feeds has no domain: Vega-Lite types the x discrete, with no value to place.
    let x_type = if drawn.is_empty() && x_type == ChannelType::Quantitative { ChannelType::Nominal } else { x_type };
    if x_type == ChannelType::Nominal && !x_nominal {
        p = prelude(x_type)?;
    }
    if drawn.is_empty() && temporal {
        return Err(unsupported("scatter: a date x needs at least one kept date".to_string()));
    }
    // A wide y's edges read every measure cell of the source rows, the rows the fold drops
    // for a null `color:` included; each measure is checked on its own under a log scale.
    let y_columns: Vec<(&str, Vec<f64>)> = match (&measures, &source_decoded) {
        (Some(measures), Some(source_decoded)) => measures
            .iter()
            .map(|measure| Ok((measure.as_str(), source_decoded.keys(measure)?.iter().map(value).collect::<Result<Vec<_>, Diagnostic>>()?.into_iter().flatten().collect())))
            .collect::<Result<_, Diagnostic>>()?,
        _ => vec![(y_field, y_values)],
    };
    let y_values: Vec<f64> = y_columns.iter().flat_map(|(_, values)| values.iter().copied()).collect();
    let y_whole = if wide.is_some() { y_values.clone() } else { y_whole };
    // An unbaked wide y is fitted to the rows the renderer keeps, which drops the rows with no size; a baked one spans every cell.
    let y_fitted: Vec<f64> = match (&measures, &source_decoded, chart.size.as_ref(), baked_y) {
        (Some(measures), Some(source_decoded), Some(size), false) => {
            let sized: Vec<bool> = size_scale(size.as_str(), source, source_decoded)?.iter().map(Option::is_some).collect();
            let mut fitted = Vec::new();
            for measure in measures {
                for (key, _) in source_decoded.keys(measure)?.iter().zip(&sized).filter(|(_, sized)| **sized) {
                    fitted.extend(value(key)?);
                }
            }
            fitted
        }
        _ => y_values.clone(),
    };
    let drawn_rows: Vec<usize> = drawn.iter().map(|(row, ..)| *row).collect();
    // An authored `sort:` orders a category y alone, ranking its categories over every row, drawn or not
    // (`point_scale_domain`); the engine gives a category x no sort.
    let sorted_y = match (&chart.cartesian.sort, y_nominal) {
        (Some(sort), true) => {
            let categories = ys.iter().map(category).collect::<Result<Vec<_>, _>>()?;
            let sort = Sort { by: sort.by.as_str(), descending: sort.order == SortOrder::Desc, aggregate: Aggregate::Min };
            Some(RankedY { whole: sorted_point_domain(&dataset.rows, &categories, sort)?, sort, categories, rows: &dataset.rows })
        }
        _ => None,
    };
    let derived = placed.derive()?;
    // A categorical `color:` names its series before the annotations bake: their scopes read each series' points.
    let categorical = match (&numeric_colors, &fold, color_field) {
        (None, None, Some(field)) => Some(cartesian::color_series(field, dataset, color_domain_of(drawn_rows.iter().map(|&row| &dataset.rows[row]), field), decoded.keys(field)?, &drawn_rows, scales, (&palette, &gray), derived.frame.canvas, placed.ink())?),
        _ => None,
    };
    let mut panel_of = vec![0; dataset.rows.len()];
    for (panel, rows) in partition.panels.iter().enumerate() {
        for &row in &rows.rows {
            panel_of[row] = panel;
        }
    }

    if let (Some(_), Some(refusal)) = (chart.size.as_ref(), chart.style.size.log_range_starts_above_zero().into_iter().next()) {
        return Err(refusal);
    }
    // Zero-anchored over the drawn rows folds the domain from `(0, 0)`; a `log` scale spans their extent
    // instead, over sizes that must all be above zero.
    let size = match (sizes, chart.size.as_ref()) {
        (Some(sizes), Some(channel)) => {
            let style = &chart.style.size;
            if style.r#type == SizeScaleType::Log {
                let every: Vec<f64> = sizes.iter().flatten().copied().collect();
                domain::require_positive_size(placed.public_id, channel.as_str(), &every)?;
            }
            let domain = bound::SizeDomain::of(size_of_row.values().copied(), style.r#type);
            let format = crate::geoshape::column_legend_format(board, chart_query, placed, channel.as_str())?;
            let title = display_text::field_title(channel.as_str(), &field_labels).map_err(diag::err_internal)?;
            Some(SizeScale { title, domain, format, style: style.clone(), by_row: size_of_row, footnote: bound::SizeFootnote::of(style.r#type, placed.style)? })
        }
        _ => None,
    };
    if p.y_scale.is_log() {
        for (field, values) in &y_columns {
            domain::require_positive(placed.public_id, Side::Y, field, values)?;
        }
    }
    if p.x_scale.is_log() {
        domain::require_positive(placed.public_id, Side::X, x_field, &x_values)?;
    }
    if p.y_scale.is_log() {
        domain::refuse_log(placed.public_id, domain::LogUse::Other, count(&p.y_ladder)?)?;
    }
    let layered = !over.is_empty();
    let layer_ds = over.iter().map(|layer| layers::layer_dataset(id, layer.layer, source, run)).collect::<Result<Vec<_>, _>>()?;
    let layer_decoded = layer_ds.iter().map(|ds| decode(context, ds)).collect::<Result<Vec<_>, _>>()?;
    // Every layer's x joins the one linear scale the base's x makes (`XLayers`: each layer's column extends the extent).
    let mut x_axis_values = x_values.clone();
    for (layer, layer_keys) in over.iter().zip(&layer_decoded) {
        for key in layer_keys.keys(layer.x)? {
            if let Some(XCell::Num(x)) = x_cell(key, x_type)? {
                x_axis_values.push(x);
            }
        }
    }
    // A time scale spans every layer's dates too.
    let mut layer_dates = Vec::new();
    if x_type == ChannelType::Temporal {
        for (layer, layer_keys) in over.iter().zip(&layer_decoded) {
            for key in layer_keys.keys(layer.x)? {
                if let Some(cell) = x_cell(key, x_type)? {
                    layer_dates.push(date_text(&cell)?.into_owned());
                }
            }
        }
    }
    // A text x holds every layer's categories too.
    let mut layer_categories: Vec<Option<String>> = Vec::new();
    if x_type == ChannelType::Nominal {
        for (layer, layer_keys) in over.iter().zip(&layer_decoded) {
            for key in layer_keys.keys(layer.x)? {
                if let Some(XCell::Category(category)) = x_cell(key, x_type)? {
                    layer_categories.push(category.map(str::to_string));
                }
            }
        }
    }
    // A scatter's number x labels its ticks, which name no row; a date x's ticks name instants, which only a rule on the
    // x column can test, and paint them one by one.
    let label_rules = match rules.label_column() {
        None => None,
        Some(column) if !temporal => return Err(diag::err_conditional_axis_label_rule(column, "a scatter's non-date x axis draws its labels per tick")),
        Some(column) if column != p.x_field => return Err(diag::err_conditional_axis_label_rule(column, "this time axis's ticks name instants, not rows; key the rule on the x column instead")),
        Some(column) => Some(bound::TimeLabelRules::on_x("scatter", column, rules.label_rules(column))),
    };
    // A bar layer turns a category x into a band scale, whose bars stand at its band centers.
    let bar_layers = over.iter().any(|layer| matches!(layer.layer, Layer::Bar(_)));
    let early_x = match x_type {
        ChannelType::Temporal => match dated_point_x(context, id, dataset, &p, &drawn, &layer_dates, bar_layers)? {
            Some(placed) => Some(placed),
            None => {
                // The date axis spans the points a view shows; a hidden row's slot is never read.
                let fitted: Vec<_> = drawn.iter().filter(|(row, ..)| !outside[*row]).copied().collect();
                let placed = time_x(context, id, dataset, &p, &fitted, &layer_dates, label_rules)?;
                let mut shown = placed.at.into_iter().zip(placed.text);
                let (at, text) = drawn.iter().map(|(row, ..)| if outside[*row] { (Pos::Num(0.0), String::new()) } else { shown.next().expect("a shown row is placed") }).unzip();
                Some(PlacedX { at, text, ..placed })
            }
        },
        ChannelType::Nominal => Some(point_x(&p, (mirror || bar_layers, dataset.schema.get(p.x_field).map_err(Diagnostic::refused)?.is_number().then_some(xs)), &drawn, (!over.is_empty()).then_some(layer_categories.as_slice()))?),
        ChannelType::Quantitative => None,
    };
    // Where a source row's x cell stands on a time or text x, as a list `y:` annotates the query's own rows.
    let place_x = |key: &Key| -> Result<Option<(f64, String)>, Diagnostic> {
        match (x_type, early_x.as_ref().map(|x| &x.kind)) {
            (ChannelType::Temporal, Some(ScaleKind::Time(domain))) => {
                let Some(cell) = x_cell(key, x_type)? else { return Ok(None) };
                let text = date_text(&cell)?;
                // A row with no drawn mark (a null measure or size) is on no scale and annotates nothing.
                let Some(instant) = domain.axis.get(&text) else { return Ok(None) };
                Ok(Some((instant.at, crate::annotation::time_cell(key, instant)?)))
            }
            (ChannelType::Nominal, Some(ScaleKind::Point { domain, .. })) => {
                let Some(XCell::Category(category)) = x_cell(key, x_type)? else { return Ok(None) };
                let name = category.unwrap_or("null").to_string();
                let Some(slot) = domain.keys().iter().position(|seen| *seen == Key::Text(name.clone())) else { return Ok(None) };
                Ok(Some((slot as f64, name)))
            }
            _ => Ok(None),
        }
    };
    let y_placed = if y_nominal { Some(point_y(&p, sorted_y.as_ref(), &drawn, (&panel_of, own_y.then_some(partition.panels.len())))?) } else { None };
    // A text y's categories (each narrowed panel's own) and each annotated row's slot on its panel's.
    let y_of_rows: Option<super::scatter_annotation::YRows> = y_placed
        .as_ref()
        .map(|(kinds, placed_y)| {
            let at_of: HashMap<usize, usize> = drawn.iter().enumerate().map(|(at, (row, ..))| (*row, at)).collect();
            let slots: Vec<Vec<String>> = kinds
                .iter()
                .map(|kind| match kind {
                    ScaleKind::Point { domain, .. } => domain.text().to_vec(),
                    other => unreachable!("a text y is a point scale: {other:?}"),
                })
                .collect();
            // What an anchor may name is every category of the column, a narrowed panel's included.
            let known = match (&sorted_y, slots.as_slice()) {
                (_, [whole]) => Ok(whole.clone()),
                (Some(ranked), _) => Ok(ranked.whole.text().to_vec()),
                (None, _) => ascending_domain(&drawn.iter().map(|(_, _, y)| match y { YCell::Category(category) => *category, YCell::Num(_) => unreachable!("a text y holds categories") }).collect::<Vec<_>>()).map(|domain| domain.text().to_vec()),
            };
            known.map(|known| (known, slots, drawn_rows.iter().map(|row| placed_y.at[at_of[row]]).collect()))
        })
        .transpose()?;
    // Each annotated row's place on the x, which the annotations read (a hidden row has none).
    let x_of_rows: Option<(Vec<Pos>, Vec<String>)> = early_x.as_ref().map(|x| {
        let at_of: HashMap<usize, usize> = drawn.iter().enumerate().map(|(at, (row, ..))| (*row, at)).collect();
        (drawn_rows.iter().map(|row| x.at[at_of[row]].clone()).collect(), drawn_rows.iter().map(|row| x.text[at_of[row]].clone()).collect())
    });
    let (mut annotations, annotation_gaps) = super::scatter_annotation::bake(context, &super::scatter_annotation::Plotted { chart, placed, prelude: &p, run, canvas: derived.frame.canvas, types: (x_type, y_type), y_format: &y_format, x_format: &x_annotation_format, dataset, source, xs, ys, panels: partition.panels.iter().map(|panel| panel.rows.as_slice()).collect(), y: y_of_rows.as_ref().map(|(known, slots, rows)| (known.as_slice(), slots.iter().map(Vec::as_slice).collect(), rows.as_slice())), place: (x_type != ChannelType::Quantitative).then_some(&place_x as &super::scatter_annotation::PlaceX<'_>), x: x_of_rows.as_ref().map(|(at, text)| (at.as_slice(), text.as_slice(), x_type == ChannelType::Nominal)), drawn: &drawn_rows, gradient: numeric_colors.is_some(), colors: categorical.as_ref(), palette: &palette, scales })?;
    let every_annotation: Vec<bound::Annotation> = annotations.iter().flatten().cloned().collect();
    let annotated_ys = crate::annotation::y_values(&every_annotation, crate::annotation::extent_of(&y_fitted));
    let annotated_xs = crate::annotation::x_numbers(&every_annotation, crate::annotation::extent_of(&x_axis_values));
    x_axis_values.extend(&annotated_xs);
    for (layer, ds) in over.iter().zip(&layer_ds) {
        // A text column the payload check reads as nominal is the engine's `ERR-CHART-MEASURE-IS-TEXT` (`refuse_text_measures`); any other column
        // that is no declared number draws no point for its rows, and the layer still names its series.
        let declared_text = matches!(ds.schema.get(layer.y).map_err(Diagnostic::refused)?, ColumnType::String);
        if declared_text && !ds.rows.is_empty() && crate::temporal::infer_vega_type(&ds.schema, &ds.rows, layer.y).map_err(Diagnostic::refused)? == crate::temporal::VegaType::Nominal {
            return Ok(measure_is_text(id, layer.y, placed));
        }
    }
    let layer_colors = over
        .iter()
        .zip(&layer_ds)
        .map(|(layer, ds)| layers::color_ask(placed.style, ds, layer.color, placed.key_visible()? && layer.legend && numeric_colors.is_none()))
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    // A date or boolean column is no value here: its rows draw no point (the check above lets only those through that are not a number).
    let layer_values = over
        .iter()
        .zip(&layer_decoded)
        .zip(&layer_ds)
        .map(|((layer, layer_keys), ds)| {
            if ds.schema.get(layer.y).map_err(Diagnostic::refused)?.is_number() { layer_keys.keys(layer.y)?.iter().map(value).collect() } else { Ok(vec![None; ds.rows.len()]) }
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    // A ranged bar layer's span is held to the value axis it shares; a span of dates is no number there.
    for (layer, ds) in over.iter().zip(&layer_ds) {
        if let Layer::Bar(bar) = layer.layer {
            if let Some(start) = &bar.y_start {
                match super::bar::check_span(placed.public_id, layer.y, start.as_str(), Some(y_field), &ds.schema, &ds.rows) {
                    Err(error) if [codes::ERR_BAR_Y_NOT_NUMERIC.id, codes::ERR_BAR_Y_START_NULL.id, codes::ERR_BAR_Y_START_KIND.id].contains(&error.code) => return Ok(failure_card(id, error)),
                    other => {
                        other?;
                    }
                }
            }
        }
    }
    // A ranged bar layer's starts stand on the scale beside its ends.
    let layer_starts: Vec<Vec<Option<f64>>> = over
        .iter()
        .zip(&layer_decoded)
        .map(|(layer, layer_keys)| match layer.layer {
            Layer::Bar(bar) => bar.y_start.as_ref().map_or(Ok(Vec::new()), |start| layer_keys.keys(start.as_str())?.iter().map(value).collect()),
            _ => Ok(Vec::new()),
        })
        .collect::<Result<_, Diagnostic>>()?;
    // A bar layer's segment spans its x's pile: rows sharing an x stack in row order (`bar_layer_marks`).
    let layer_spans: Vec<HashMap<usize, (f64, f64)>> = over
        .iter()
        .zip(&layer_ds)
        .map(|(layer, ds)| match layer.layer {
            Layer::Bar(bar) if bar.y_start.is_none() => {
                // A color-grouped layer's series pile from the baseline up in Vega-Lite's descending color order.
                let baseline_first = match layer.color {
                    None => vec![None],
                    Some(field) => layers::layer_series_order(&layers::layer_color_values(&ds.rows, field), ds.rows.iter().any(|row| layers::layer_color_of(row, field).is_none())),
                };
                layers::layer_piles(&ds.rows, layer.x, layer.color, layer.y, &baseline_first, false).into_iter().filter_map(|pile| Some((pile.row?, pile.span))).collect()
            }
            _ => HashMap::new(),
        })
        .collect();
    // The base and its layers share one y scale, so it spans them all; the zero verdict reads the base's own values.
    // A layer on a scale of its own (`axis_y.position`) spans none of it.
    // Layers of numbers over a category y take a value scale of their own: the engine's y scales do not unite.
    let pinned = y_nominal || layer_axis::pins_a_side(&over.iter().map(|layer| layer.layer).collect::<Vec<_>>());
    let layered_values: Vec<f64> = layer_values.iter().flatten().flatten().copied().chain(layer_starts.iter().flatten().flatten().copied()).filter(|_| !pinned).collect();
    let domain_values: Vec<f64> = y_fitted.iter().chain(&annotated_ys).copied().chain(layered_values.iter().copied()).collect();
    // The zero rule's gate reads the rows' own values: an annotation widens the axis after `BaselineFeature` has decided.
    let gate_values: Vec<f64> = y_values.iter().copied().chain(layered_values).collect();
    // Only a dot plot's marks carry a shared header (the category) that the runtime gathers across series into one card
    // (`collectMatchingMarks`); every other scatter's mark is a card of its own (no header, or a header naming its own series),
    // and its layers' marks carry none. The measure's unit prints a row per gathered series, an x of numbers is a unit of its
    // own, and each numeric `tooltip:` column prints one row per gathered series: one row reads as prose, several as a column.
    let dot_plot = color_field.is_some() && x_nominal != y_nominal && !temporal && wide.is_none();
    let gathered = if dot_plot { color_domain_of(&dataset.rows, color_field.expect("a dot plot has a color field")).len().max(1) } else { 1 };
    let y_tooltip = p.tooltip_format(context, hover_register(gathered), &y_values)?;
    if wide.is_some() && y_tooltip.spec.is_empty() {
        return Err(diag::err_internal("a wide scatter's tooltip format resolves to a spec (the engine paints no hover text without one)"));
    }
    let x_tooltip = p.x_tooltip_format(context, hover_register(1), &x_values)?;
    let locale = &context.number_locale;
    let y_zero = cartesian::zero_on(p.y_scale, zero::verdict(Family::Scatter, p.y_ladder.zero_setting(), &y_whole.iter().chain(&annotated_ys).copied().collect::<Vec<_>>()));
    let (y_percent, x_percent) = (cartesian::is_percent(&y_format), cartesian::is_percent(&x_format));
    let mut panel_axes = Vec::new();
    let (y_kinds, y) = if let Some(placed_y) = y_placed {
        placed_y
    } else {
        let labeling = cartesian::axis_labeling(&p.y_ladder, placed, "scatter", false, true, &y_format, true, None)?;
        // Each panel owns its axis over its own points, the zero verdict the chart's (`independent_scale`).
        if independent {
            let all = Extent::new(y_values.iter().copied().fold(f64::INFINITY, f64::min), y_values.iter().copied().fold(f64::NEG_INFINITY, f64::max)).map_err(crate::bound::Invalid::within("scatter y domain"))?;
            for index in 0..partition.panels.len() {
                let values: Vec<f64> = drawn.iter().filter(|(row, ..)| panel_of[*row] == index && !outside[*row]).filter_map(|(_, _, y)| match y { YCell::Num(y) => Some(*y), YCell::Category(_) => None }).collect();
                // A panel whose rows draw no point still spans the y of the rows whose x alone is invalid (`y_when_x_invalid`).
                let values = if values.is_empty() { y_of_invalid_x.iter().filter(|(row, _)| panel_of[*row] == index).map(|(_, y)| *y).collect() } else { values };
                // Every panel's axis holds the annotations' y too, as the engine's draws them in each.
                let values: Vec<f64> = values.into_iter().chain(annotated_ys.iter().copied()).collect();
                let zero = zero::independent(Family::Scatter, p.y_ladder.zero_setting(), &y_values);
                panel_axes.push(value_axis(context, &p.y_ladder, p.y_scale, Baked::Y, (zero, None, Some(all)), &values, y_format.clone(), labeling.clone())?);
            }
        }
        let axis = if independent {
            panel_axes.remove(0)
        } else {
            let mut axis = value_axis(context, &p.y_ladder, p.y_scale, Baked::Y, (y_zero, (layered && !pinned).then_some(true), None), &domain_values, y_format.clone(), labeling.clone())?;
            // The engine sizes a right gutter over the bounds the shared scale had before its layers re-niced it.
            if layered && !pinned {
                let exact = value_axis(context, &p.y_ladder, p.y_scale, Baked::Y, (y_zero, None, None), &domain_values, y_format, labeling)?;
                axis.domain.gutter = axis.domain.gutter_of(&exact.domain)?;
            }
            axis
        };
        let at = drawn
            .iter()
            .map(|(_, _, y)| match y {
                YCell::Num(y) => Ok(*y),
                YCell::Category(_) => unreachable!("a number y holds numbers"),
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        let text = at.iter().map(|y| y_tooltip.paint_hover(locale, *y)).collect::<Result<_, _>>()?;
        (vec![ScaleKind::Linear(axis)], PlacedY { at, text })
    };
    let y_domain = match &y_kinds[0] {
        ScaleKind::Linear(axis) => Some(&axis.domain),
        _ => None,
    };
    // A linear y with an authored domain draws no point outside it; the cut row still spans its x. A log y draws every row, warning of none.
    let pinned_y = y_domain.filter(|domain| !domain.scale.is_log()).and_then(|domain| domain.authored.map(|authored| (domain.bounds.extent, authored.reversed)));
    // A padded pair cuts only past its own padded ends, which the plot's height settles in layout (`PadCut`).
    let padded = p.y_ladder.padding().is_some_and(|pad| pad != 0.0);
    // An authored x pair draws no point past it either, unless an authored `scale.padding` widens the scale past the pair.
    let x_pinned = match x_type {
        _ if p.x_ladder.padding().is_some_and(|pad| pad != 0.0) => None,
        ChannelType::Quantitative => p.x_ladder.domain().map(|pair| (pair, false)),
        ChannelType::Temporal => p.x_ladder.day_domain("scatter")?.map(|(low, high)| ((low.unwrap_or(f64::NEG_INFINITY), high.unwrap_or(f64::INFINITY)), true)),
        _ => None,
    };
    let x_of = |cell: &XCell<'_>| match cell {
        XCell::Num(x) => Some(*x),
        XCell::Date(text) => crate::time_axis::date_text_day(text),
        XCell::Year(year) => i32::try_from(*year).ok().map(|year| d3rs::calendar::days_from_civil(year, 1, 1) as f64),
        XCell::Category(_) => None,
    };
    let past_x = |cell: &XCell<'_>| x_pinned.is_some_and(|((a, b), _)| x_of(cell).is_some_and(|x| !(a.min(b)..=a.max(b)).contains(&x)));
    let cut_y: Vec<bool> = drawn.iter().enumerate().map(|(index, _)| !padded && pinned_y.is_some_and(|(extent, _)| !(extent.lo()..=extent.hi()).contains(&y.at[index]))).collect();
    let cut: Vec<bool> = drawn.iter().zip(&cut_y).map(|((_, x, _), cut_y)| *cut_y || past_x(x)).collect();
    // The engine folds the y of a row whose x alone is invalid into the range a cut warning names (`y_when_x_invalid`).
    let panel_range = |panel: usize| {
        let invalid_x = y_of_invalid_x.iter().filter(|(row, _)| panel_of[*row] == panel).map(|(_, y)| y);
        drawn.iter().zip(&y.at).filter(|((row, ..), _)| panel_of[*row] == panel).map(|(_, v)| v).chain(invalid_x).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(*v), hi.max(*v)))
    };
    let pad_cut = (padded && pinned_y.is_some()).then(|| Box::new(bound::PadCut { chart_id: placed.public_id.to_string(), column: y_field.to_string(), panels: (0..partition.panels.len()).map(|panel| (panel, panel_range(panel))).collect() }));
    let mut cut_warnings: Vec<Diagnostic> = Vec::new();
    if let Some(domain) = y_domain.filter(|_| !pinned && layered) {
        let compared: Vec<_> = over.iter().map(|layer| layer.layer).zip(layer_ds.iter().copied()).collect();
        cut_warnings.extend(layer_axis::shared_scale_mismatch(placed.public_id, measures.is_none().then_some((source, y_field)), &compared, chart.cartesian.shared.base.query.as_ref(), domain));
    }
    if let Some((extent, reversed)) = pinned_y {
        let (lo, hi) = if reversed { (extent.hi(), extent.lo()) } else { (extent.lo(), extent.hi()) };
        for panel in 0..partition.panels.len() {
            if !drawn.iter().zip(&cut_y).any(|((row, ..), cut)| *cut && panel_of[*row] == panel) {
                continue;
            }
            cut_warnings.push(crate::layer_axis::cut_warning(placed.public_id, y_field, panel_range(panel), (lo, hi), None));
        }
    }
    if let Some((pair, dated)) = x_pinned {
        cut_warnings.extend(crate::layer_axis::x_cut_warning(placed.public_id, x_field, drawn.iter().filter_map(|(_, x, _)| x_of(x)), pair, dated)?);
    }
    let (mut axis_styles, [x_shown, y_shown]) = cartesian::axes(context, &p, y_domain, placed.scope, "scatter", x_type == ChannelType::Quantitative, false, true, true, false, !over.is_empty() && !over.iter().any(|layer| layer.layer.base().axis_y.as_ref().is_some_and(|axis| axis.position.is_some())))?;
    axis_styles.xray = cartesian::xray(&p.style.charts, run.env.page_runtime);
    cartesian::check_mirror(mirror || axis_styles.y[0].mirror, crate::mirror::Facts { chart_id: placed.public_id, multiples: chart.cartesian.multiples.is_some(), layered: !chart.layers.is_empty(), own_scale: crate::layer_axis::pins_a_side(&layers::drawn_layers(&chart.layers)), measures: measures.as_deref().unwrap_or(&[]), rail: false })?;
    // Panels' grid draws their ghost (`facets::mirrors`); a plot alone draws its own.
    axis_styles.y[0].mirror &= matches!(partition.layout, bound::Panels::Single);
    // The layers' marks share the value axis, whose title joins theirs (`merged_axis_title`).
    // A hidden title joins the layers' too: the engine wraps and warns of the merged text.
    if layered && !pinned {
        axis_styles.y[0].hidden_title_text = axis_styles.y[0].hidden_title_text.take().map(|title| layers::merged_axis_title(title, p.fields.y_label.is_some(), over.iter().map(|layer| layer.name.clone())));
    }
    let mut y_shown = y_shown.map(|title| if layered && !pinned { layers::merged_axis_title(title, p.fields.y_label.is_some(), over.iter().map(|layer| layer.name.clone())) } else { title });
    let x = match early_x {
        Some(x) => x,
        None => {
            // Python bakes the zero verdict over the chart's own rows and its annotations: a layer's own x column joins the extent, never the verdict.
            let x_zero_values: Vec<f64> = x_values.iter().chain(&undrawn_xs).copied().chain(annotated_xs.iter().copied()).collect();
            let x_zero = cartesian::zero_on(p.x_scale, zero::scatter_x(p.x_ladder.zero_setting(), p.x_ladder.domain().is_some(), &x_zero_values));
            let labeling = cartesian::axis_labeling(&p.x_ladder, placed, "scatter", true, true, &x_format, false, None)?;
            let axis = value_axis(context, &p.x_ladder, p.x_scale, Baked::X, (x_zero, None, None), &x_axis_values, x_format, labeling)?;
            let threshold = threshold_rules(&p.x_ladder)? && x_holds_zero(&axis, x_zero, x_percent, &x_axis_values);
            let unity = x_percent && !p.x_scale.is_log() && threshold_rules(&p.x_ladder)? && cartesian::reaches_unity(&axis.domain, matches!(x_zero, Zero::Anchored | Zero::Pinned(true)));
            let (at, text) = drawn
                .iter()
                .map(|(_, x, _)| match x {
                    // A wide scatter's hover prints x as Vega does, with no format of its own.
                    XCell::Num(x) if wide.is_some() => Ok((Pos::Num(*x), d3rs::js_math::js_number_string(*x))),
                    XCell::Num(x) => Ok((Pos::Num(*x), x_tooltip.paint_hover(locale, *x)?)),
                    XCell::Date(text) => Err(diag::err_internal(format!("a number x read the date {text:?}"))),
                    XCell::Year(year) => Err(diag::err_internal(format!("a number x read the year {year}"))),
                    XCell::Category(_) => unreachable!("a number x holds numbers"),
                })
                .collect::<Result<(Vec<_>, Vec<_>), Diagnostic>>()?;
            // An authored `scale.padding` replaces the edge pad (`LinearX::over`): the domain widens by those pixels, then rounds as the nice leaf says (an authored pair only on `nice: true`).
            let authored_pad = p.x_ladder.padding().unwrap_or(0.0);
            let nice = p.x_ladder.nice();
            let fitted = axis.domain.authored.is_none();
            let kind = if let ValueScale::Log { base } = p.x_scale {
                if authored_pad == 0.0 { ScaleKind::Linear(axis) } else { padded_log(axis, base, &p.x_ladder, Baked::X, None, authored_pad, None)? }
            } else if authored_pad != 0.0 {
                let count = count(&p.x_ladder)?.and_then(Count::authored);
                let rounding = if (fitted && nice != Some(false)) || (!fitted && nice == Some(true)) { bound::PaddedRounding::NicedAt { count, min_step: p.x_ladder.min_step() } } else { bound::PaddedRounding::Unrounded { count, min_step: p.x_ladder.min_step() } };
                ScaleKind::Padded(bound::PaddedAxis { axis, pad: authored_pad, rounding, tear: None, cut: None })
            } else if nice == Some(false) && fitted {
                // An unrounded fit keeps `x_edge_pad` pixels off its data (`LinearX::over`).
                let pad = bound::x_edge_pad(bound::largest_area(point_style(chart, color_field.is_some())?.size.unwrap_or(bound::AUTO_POINT_MAX_AREA), size.as_ref()));
                let count = count(&p.x_ladder)?.and_then(Count::authored);
                ScaleKind::Padded(bound::PaddedAxis { axis, pad, rounding: bound::PaddedRounding::Unrounded { count, min_step: p.x_ladder.min_step() }, tear: None, cut: None })
            } else {
                ScaleKind::Linear(axis)
            };
            PlacedX { kind, threshold, unity, at, text, layer_slots: None }
        }
    };

    // A bar layer centers on its date, so a grained time scale runs half a bucket past the first and last date a bar stands on.
    let mut x = x;
    if let ScaleKind::Time(domain) = &mut x.kind {
        // A date an annotation pins x at past the points joins the time axis as data does.
        let data = crate::annotation::extent_of(domain.buckets.iter().map(|bucket| &bucket.at));
        domain.widen(&crate::annotation::x_pin_days(&every_annotation, data)?)?;
        if domain.grain().is_some() {
            let halves: Vec<f64> = over
                .iter()
                .zip(&layer_ds)
                .filter(|(layer, _)| matches!(layer.layer, Layer::Bar(_)))
                .flat_map(|(layer, ds)| ds.rows.iter().filter(|row| matches!(row.get(layer.x), Some(serde_json::Value::String(_)))).filter_map(|row| domain.axis.get(&row_str(row, layer.x))))
                .filter_map(|instant| instant.end.map(|end| (instant.pos, (end - instant.pos) / 2.0)))
                .flat_map(|(at, half)| [at - half, at + half])
                .collect();
            domain.anchored.extend(halves);
        }
    }
    // `{{ value | format }}` prints in the format the y axis' baked ladder gives (`_annotations.py`: `render`, after the axes resolve);
    // an independent scale bakes no ladder to read.
    if let (ScaleKind::Linear(y_axis), false) = (&y_kinds[0], independent) {
        crate::annotation::retext(context, &mut annotations, placed.public_id, &cartesian::annotation_format(y_axis)?, p.formats(context))?;
    }
    let frame = Some(derived.frame.clone());
    let (colors, gradient) = match (&numeric_colors, color_field) {
        (Some(values), Some(field)) => {
            let drawn_values: Vec<&(f64, String)> = drawn_rows.iter().map(|&row| values[row].as_ref().ok_or_else(|| diag::err_internal(format!("a number color read the missing cell of row {row}")))).collect::<Result<_, _>>()?;
            let extent = drawn_values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (v, _)| (lo.min(*v), hi.max(*v)));
            let scale = ContinuousColor::sequence(placed.style, extent.0, extent.1, derived.key_visible)?;
            let mut distinct: Vec<(f64, String)> = drawn_values.iter().map(|&value| value.clone()).collect();
            let order = |a: &(f64, String), b: &(f64, String)| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1));
            distinct.sort_by(order);
            distinct.dedup();
            let colors = cartesian::continuous_colors(&distinct, &drawn_values, &scale, derived.frame.canvas, placed.ink())?;
            let title = field_display_text(field, &chart.cartesian.labels.field_labels, derived.legend.base.title.element.font.case.as_str())?;
            let legend_drawn = derived.key_visible;
            (Some(colors), cartesian::gradient_key(legend_drawn, false, scale, &derived, title, Some(p.key_format(context, board, field)?))?)
        }
        _ => {
            // A wide fold's series are its measures in key order, the palette's slots with them, labeled by the
            // measures' titles; a measure with no value still owns its slot.
            let colors = match (&fold, color_field) {
                (Some(fold), _) => {
                    let domain = fold.series.iter().map(|series| series.key.clone()).collect();
                    let mut colors = cartesian::color_series(WIDE_LABEL_FIELD, dataset, domain, decoded.keys(WIDE_LABEL_FIELD)?, &drawn_rows, scales, (&palette, &gray), derived.frame.canvas, placed.ink())?;
                    for (series, wide) in colors.series.iter_mut().zip(&fold.series) {
                        series.display = wide.display.clone();
                    }
                    Some(colors)
                }
                (None, Some(_)) => categorical,
                (None, None) => None,
            };
            (colors, None)
        }
    };

    let shape = match &chart.shape {
        Some(channel) => Shape::Channel(shape_scale(channel.as_str(), color_field, mirror, dataset, &decoded, &drawn_rows, &p.style.font)?),
        None => Shape::Symbol(point_symbol(chart)?),
    };

    // The engine's panel marks carry Vega-Lite's own description, x then y; a single plot's tooltip
    // reads y then x.
    let faceted = chart.cartesian.multiples.is_some();
    // One category axis, one number axis and a color split is a dot plot: the hover names the
    // category, the series (ranked when the board plans the color field's scale) and the number, which the full
    // tooltip format paints.
    let dot_plot = colors.is_some() && x_nominal != y_nominal && !temporal && fold.is_none();
    let ranked = color_field.is_some_and(|field| cartesian::ranked(field, scales, &palette));
    let mut panels: Vec<Vec<Datum>> = vec![Vec::new(); partition.panels.len()];
    // The chart's `tooltip:` columns close each row's hover (`ScatterTooltip::extra`).
    let Some(board_model::chart::ChartQuery::Hoisted(query)) = &chart.cartesian.shared.base.query else {
        return Err(diag::err_internal("a cartesian chart reaches bind with its query hoisted"));
    };
    let extras = match crate::tooltip::resolve(&chart.tooltip.tooltip, &chart.cartesian.labels.field_labels, board, Some(query), &dataset.rows, p.formats(context), placed.public_id, gathered) {
        Err(error) if crate::tooltip::is_chart_error(&error) => return Ok(failure_card(id, error)),
        extras => extras?,
    };
    let series_title = display_text::language::tr("tooltip.series", None, &[]).map_err(diag::err_internal)?;
    // The engine's hover would read an all-date y as a temporal field it does not model, so it paints none (`y_is_date_like`).
    let y_date_like = y_nominal && drawn.iter().all(|(_, _, y)| matches!(y, YCell::Category(Some(text)) if crate::time_axis::parse_iso_date(&context.zone, text).is_some()));
    for (index, (row, cell, y_cell)) in drawn.iter().enumerate() {
        if cut[index] || hidden[*row] {
            continue;
        }
        let (x_at, y_at) = (x.at[index].clone(), y.at[index]);
        let (x_text, y_text) = (&x.text[index], &y.text[index]);
        let tooltip = match (&colors, dot_plot) {
            (Some(colors), true) => {
                let series = colors.of_row[index];
                // The engine's dot-plot header is the cell's own text, which reads a null as empty.
                let (category, measure) = if x_nominal {
                    let XCell::Category(category) = cell else { unreachable!("a dot plot's x is the category here") };
                    (category.unwrap_or_default().to_string(), TooltipEntry { title: p.y_hover.clone(), value: y_text.clone() })
                } else {
                    let XCell::Num(x) = cell else { unreachable!("a dot plot's y is the category, so its x is a number") };
                    let YCell::Category(category) = y_cell else { unreachable!("a dot plot's y is the category") };
                    (category.unwrap_or_default().to_string(), TooltipEntry { title: p.x_hover.clone(), value: y_tooltip.paint_hover(locale, *x)? })
                };
                let mut heads = vec![TooltipHeader::plain(category), TooltipHeader::series(colors.series[series].display.clone())];
                if ranked {
                    heads.push(TooltipHeader::rank(series));
                }
                let mut entries = vec![measure];
                entries.extend(extras.entries(context, &dataset.rows[*row], &dataset.schema, locale)?);
                Tooltip { heads, entries }
            }
            // A wide scatter falls back to Vega-Lite's own tooltip: x, the value, then the series, no header rows.
            (Some(colors), false) if fold.is_some() => {
                let entries = [
                    TooltipEntry { title: p.x_hover.clone(), value: x_text.clone() },
                    TooltipEntry { title: p.y_hover.clone(), value: y_text.clone() },
                    TooltipEntry { title: series_title.clone(), value: colors.series[colors.of_row[index]].display.clone() },
                ];
                Tooltip { heads: Vec::new(), entries: entries.into() }
            }
            // A panel's marks carry Vega-Lite's own description: the x as written (a date as its default text), the y, then the
            // color field, each as `title: value`, then the extras; no header rows (`StructuredTooltipFeature` does not apply).
            _ if faceted => {
                let x_value = match (&x_at, &x.kind) {
                    (Pos::Time(instant), ScaleKind::Time(domain)) => crate::temporal::default_time_unit_text(context, instant.date, domain.unit).map_err(diag::err_internal)?,
                    // An ordinal date x's panel description prints the band's bucket start through its grain's default format, not the hover's header.
                    (Pos::Band(band), ScaleKind::Point { domain, .. }) if x_type == ChannelType::Temporal => {
                        let start = &domain.text()[*band];
                        let date = crate::time_axis::parse_iso_date(&context.zone, start).ok_or_else(|| diag::err_internal(format!("an ordinal date x's bucket {start:?} is no date")))?;
                        crate::temporal::default_time_unit_text(context, date, domain.grain()).map_err(diag::err_internal)?
                    }
                    _ => crate::rows::row_str(&dataset.rows[*row], x_field),
                };
                let mut entries = vec![TooltipEntry { title: p.x_hover.clone(), value: x_value }, TooltipEntry { title: p.y_hover.clone(), value: y_text.clone() }];
                if let Some(field) = color_field {
                    let title = field_display_text(field, &chart.cartesian.labels.field_labels, derived.legend.base.title.element.font.case.as_str())?;
                    entries.push(TooltipEntry { title, value: crate::rows::row_str(&dataset.rows[*row], field) });
                }
                entries.extend(extras.entries(context, &dataset.rows[*row], &dataset.schema, locale)?);
                Tooltip { heads: Vec::new(), entries }
            }
            _ => {
                let x_entry = TooltipEntry { title: p.x_hover.clone(), value: x_text.clone() };
                let y_entry = TooltipEntry { title: p.y_hover.clone(), value: y_text.clone() };
                let mut entries = vec![y_entry, x_entry];
                entries.extend(extras.entries(context, &dataset.rows[*row], &dataset.schema, locale)?);
                let heads = colors.iter().map(|colors| TooltipHeader::swatched(colors.series[colors.of_row[index]].display.clone())).collect();
                Tooltip { heads, entries }
            }
        };
        let tooltip = if y_date_like { Tooltip { heads: Vec::new(), entries: Vec::new() } } else { tooltip };
        let series = colors.as_ref().map_or(0, |colors| colors.of_row[index]);
        let mut point = datum(*row, x_at, y_at, series, tooltip);
        if let Some((template, _)) = link {
            point.href = Some(crate::links::resolve(&crate::links::row_link(template, &link_fields, &dataset.rows[*row])?, run)?);
        }
        panels[panel_of[*row]].push(point);
    }

    let baselines = Baselines {
        // Under layers the shared domain, and so the rule's gate, spans every layer's values (`RuleFires::of`).
        zero: !independent && !y_nominal && cartesian::zero_rule(&p.y_ladder, y_zero, &gate_values_with_bars(&gate_values, &over, &y_kinds[0], pinned))?,
        unity: match &y_kinds[0] {
            ScaleKind::Linear(axis) if !independent => cartesian::unity_rule(&p.y_ladder, y_percent, &axis.domain)?,
            _ => false,
        },
        x_threshold: !independent && x.threshold,
        x_unity: !independent && x.unity,
    };
    let mut legend_warning = None;
    let shows_legend = derived.key_visible;
    let (series, legends) = match colors {
        // A number color's one color bar is the plot's `gradient`: it names no series.
        Some(colors) if numeric_colors.is_some() => (colors.series, Vec::new()),
        Some(colors) => {
            // A fold's synthetic color field names no title.
            let title = match &fold {
                Some(_) => None,
                None => Some(display_text::field_title(color_field.expect("a color series has its field"), &field_labels).map_err(diag::err_internal)?),
            };
            let mut legend = colors.legend(title);
            // `apply_legend_entry_order`: an authored `legend.values` picks and orders the entries, each keeping
            // its series' paint. The engine folds nothing at `limit:` for a scatter. A wide fold's entries
            // also answer to their raw measure names (`wide_legend_aliases`).
            let names: Vec<&str> = colors.series.iter().map(|series| series.display.as_str()).collect();
            let raw: Option<Vec<&str>> = fold.as_ref().map(|fold| fold.series.iter().map(|series| series.key.as_str()).collect());
            // A board that colors the field by slot lists the series in this chart's own order, its points ranked by their mean `y`
            // (all rows, so a legend view does not reorder it); a linked legend and a wide fold keep theirs (`own_series_order`).
            let own_order: Vec<usize> = match color_field.filter(|field| fold.is_none() && chart.layers.is_empty() && crate::category_colors::category_scale_for(scales, field).is_some()) {
                Some(field) => {
                    let owned: Vec<String> = names.iter().map(|name| name.to_string()).collect();
                    let rank_by = RankBy { mean: true, ascending: p.y_ladder.domain().is_some_and(|(low, high)| low > high), start: None };
                    ranked_series(&owned, &dataset.rows, field, y_field, rank_by).iter().map(|name| names.iter().position(|seen| seen == name).expect("a ranked series is a series")).collect()
                }
                None => (0..names.len()).collect(),
            };
            let (ranked_names, ranked_raw): (Vec<&str>, Option<Vec<&str>>) = (own_order.iter().map(|&series| names[series]).collect(), raw.as_ref().map(|raw| own_order.iter().map(|&series| raw[series]).collect()));
            legend.entries = legend_order(derived.legend.base.values.as_deref(), &ranked_names, ranked_raw.as_deref())
                .into_iter()
                .map(|pick| LegendEntry { series: own_order[pick], label: ranked_names[pick].to_string() })
                .collect();
            let sets: Option<Vec<&[&str]>> = raw.as_ref().map(|raw| raw.iter().map(std::slice::from_ref).collect());
            let field = if fold.is_some() { None } else { color_field };
            legend_warning = crate::legend::unresolved_warning(placed.public_id, derived.legend.base.values.as_deref().filter(|_| shows_legend), &names, sets.as_deref(), field);
            legend.stamps_series = dot_plot && !ranked;
            // The engine's facet legend presses nothing: only an unfaceted legend's entries set the view.
            legend.toggle = colors.toggle(placed.public_id, (p.style.charts.hover_emphasis.visible && fold.is_none() && chart.cartesian.multiples.is_none()).then(|| (hex(derived.frame.canvas), p.style.charts.hover_emphasis.recede_contrast)), view.as_ref().and_then(Variable::held).map(<[String]>::to_vec), &legend);
            (colors.series, vec![legend])
        }
        None => (vec![single_series(placed, y_field, &p.y_name(!chart.layers.is_empty())?, &derived)?], Vec::new()),
    };
    let colored = color_field.is_some() || fold.is_some();
    let mut layer_marks = Vec::with_capacity(over.len());
    let mut pin_clips = vec![false; over.len()];
    let mut pin_warnings = Vec::new();
    let mut layer_scales = Vec::new();
    let mut layer_gradients = Vec::new();
    let (series, legends) = if layered {
        // A category y claims no color of the shared scale: the layers start from its first.
        let (base_entries, known) = if y_nominal { (Vec::new(), layers::base_entries(&series)) } else { (layers::base_entries(&series), Vec::new()) };
        let board_colors = layers::board_colors(color_field.and_then(|field| crate::category_colors::scale_for(scales, field, &palette)), &palette)?;
        let layer_palette = palette.clone();
        // The engine draws no layer legend beside a number color's bar: the scatter's numeric legends stack only onto a color legend, which
        // a quantitative color never shows (`scatter/layout.rs`: `legend_shown`, `numeric_legends.stack_onto`).
        layer_gradients = layers::gradient_legends(context, (board, chart_query, p.formats(context)), over.iter().zip(&layer_colors).filter(|(layer, _)| layer.legend && numeric_colors.is_none()).filter_map(|(layer, color)| Some((color, layer.color?, layer.layer))))?;
        let asks = over.iter().zip(layer_colors).map(|(layer, color)| Ok(layers::InkAsk { has_y: true, name: Some(layer.name.clone()), own: layer.own.clone(), color, palette: layers::layer_palette(placed, layer.layer)? })).collect::<Result<Vec<_>, Diagnostic>>()?;
        let inks = layers::layer_inks(&asks, &layers::LayerBase { shared: numeric_colors.is_none(), series: base_entries, known }, (&layer_palette, &gray), &board_colors, &crate::authored_pins(board)?, &hex(placed.single_series_fill()?), placed.public_id)?;
        let claimants: Vec<layers::Claimant> = over.iter().zip(inks).zip(&asks).map(|((layer, ink), ask)| layers::Claimant { name: layer.name.clone(), ink, legend: layer.legend, paletted: ask.palette.is_some() }).collect();
        if pinned {
            let base_axis = match &y_kinds[0] {
                ScaleKind::Linear(axis) => (&axis.format, axis.composed),
                _ => (&y_axis_format_nominal, false),
            };
            let owns: Vec<layer_axis::Own<'_>> = over.iter().zip(&layer_values).zip(&claimants).zip(&declared).map(|(((layer, values), claimant), declared)| layer_axis::Own { layer: layer.layer, name: &claimant.name, values: values.iter().flatten().copied().collect(), ink: claimant.ink.ink.as_deref(), declared: declared.as_ref() }).collect();
            pin_clips = owns.iter().map(layer_axis::clips).collect();
            pin_warnings = layer_axis::outside_domain_warnings(placed.public_id, &owns);
            layer_scales = layer_axis::own_axes(&p, "scatter", base_axis, (&mut axis_styles, &mut y_shown), placed, &hex(derived.frame.canvas), &owns, y_nominal)?;
        }
        // A color base keeps its legend's entries ahead of the layers', and its title.
        let (entries, base_title) = match legends.first() {
            Some(base) => (base.entries.clone(), base.title.clone().unwrap_or_default()),
            // A category y names no series: the legend lists the layers alone.
            None if y_nominal => (Vec::new(), String::new()),
            None => (vec![LegendEntry { series: 0, label: series[0].display.clone() }], String::new()),
        };
        let claimed = layers::claim(series, entries, colored, false, &claimants, &hex(derived.frame.canvas), placed.ink())?;
        // Each layer's hover prints in its own format, voted over its own values, else the chart's (`tooltip_format_or`).
        let own_formats = over
            .iter()
            .zip(&layer_values)
            .zip(&declared)
            .map(|((layer, values), declared)| layer_axis::own_format(context, &p, layer.layer, declared.as_ref(), hover_register(1), &values.iter().flatten().copied().collect::<Vec<_>>()))
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        let layer_formats: Vec<ResolvedFormat> = own_formats.iter().map(|own| own.clone().unwrap_or_else(|| y_tooltip.with_register(hover_register(1)))).collect();
        // A layer's value labels fall back on the format its axis reads in, as the main mark's do: its own, else the base's.
        let base_format = match &y_kinds[0] {
            ScaleKind::Linear(axis) => axis.format.clone(),
            _ => y_axis_format_nominal.clone(),
        };
        let label_formats: Vec<ResolvedFormat> = own_formats.into_iter().map(|own| own.unwrap_or_else(|| base_format.clone())).collect();
        let area_floor = match &y_kinds[0] {
            ScaleKind::Linear(axis) => 0.0_f64.clamp(axis.domain.bounds.extent.lo(), axis.domain.bounds.extent.hi()),
            // Layers over a category y stand on scales of their own, which floor at zero.
            _ => 0.0,
        };
        let clock = match &x.kind {
            ScaleKind::Time(domain) => domain.clock_header(context, p.x_ladder.hours24())?,
            _ => None,
        };
        for (layer_no, ((((layer, of), values), (ds, layer_keys)), layer_format)) in over.iter().zip(&claimed.layers).zip(&layer_values).zip(layer_ds.iter().zip(&layer_decoded)).zip(&layer_formats).enumerate() {
            // A layer on a scale of its own runs its fill from that scale's zero, clipped where it leaves the domain; on the shared one the fill stops at the scale's floor.
            let floor = if pinned { 0.0 } else { area_floor };
            // A layer on another x column names it by its raw field, as the engine's layered hover does.
            let x_title = if layer.x == x_field { p.x_hover.clone() } else { layer.x.to_string() };
            // Where a cell of an x column stands on the shared x scale, and the hover text of its date or number (a number's only on the base's own x).
            let place = |key: &Key, shared_x: bool| -> Result<(Option<Pos>, Option<String>), Diagnostic> {
                let mut header = None;
                let at = match x_cell(key, x_type)? {
                    Some(XCell::Num(at)) => {
                        if shared_x {
                            header = Some(x_tooltip.paint_hover(locale, at)?);
                        }
                        Some(Pos::Num(at))
                    }
                    Some(cell @ (XCell::Date(_) | XCell::Year(_))) => {
                        let text = date_text(&cell)?;
                        match (&x.kind, &x.layer_slots) {
                            (ScaleKind::Time(domain), _) => {
                                let instant = domain.axis.get(&text).ok_or_else(|| diag::err_internal(format!("the time axis read every layer x, but not {text:?}")))?;
                                header = Some(date_header(context, domain, clock, instant)?);
                                Some(Pos::Time(instant.clone()))
                            }
                            // An ordinal x reads its dates as categories: a layer's date stands in the band of its bucket, an off-start date is refused upstream.
                            (_, Some(slots)) => {
                                header = slots.header(&text).cloned();
                                Some(slots.place(&text).ok_or_else(|| diag::err_internal(format!("an ordinal date x placed no band for the layer date {text:?}")))?.1.clone())
                            }
                            _ => return Err(diag::err_internal("a layer's date on an x that is neither a time nor an ordinal date scale")),
                        }
                    }
                    // A category stands on the band its name has on the scale the rows and every layer make.
                    Some(XCell::Category(category)) => match &x.kind {
                        ScaleKind::Point { domain, .. } => {
                            let key = Key::Text(category.unwrap_or("null").to_string());
                            let band = domain.keys().iter().position(|seen| *seen == key).ok_or_else(|| diag::err_internal(format!("the text x placed no band for the layer category {category:?}")))?;
                            Some(Pos::Band(band))
                        }
                        _ => return Err(diag::err_internal("a layer's category on an x that is not a point scale")),
                    },
                    _ => None,
                };
                Ok((at, header))
            };
            let sliced = layer.layer.shares_rows(chart.cartesian.shared.base.query.as_ref());
            let mut datums = Vec::new();
            for (row, (key, y)) in layer_keys.keys(layer.x)?.iter().zip(values).enumerate() {
                let (at, header) = place(key, layer.x == x_field)?;
                let (Some(at), Some(y)) = (at.clone(), y) else {
                    // A null breaks a line's path; a dot layer draws no dot for it.
                    if let (Mark::Lines(_) | Mark::Areas(_), Some(at), None) = (&layer.mark, at, y) {
                        let mut gap = datum(row, at, 0.0, of.of(layer.color.and_then(|field| layers::layer_color_of(&ds.rows[row], field)).as_deref())?, Tooltip { heads: Vec::new(), entries: Vec::new() });
                        gap.defined = false;
                        if matches!(layer.mark, Mark::Areas(_)) {
                            gap.y0 = floor;
                            gap.pile = Some((floor, floor));
                        }
                        datums.push(gap);
                    }
                    continue;
                };
                // A layered chart has no structured card: the hover is the x as the points' own hover reads it (a number on the base's x
                // through its tooltip format, else the cell's text), then the value in the layer's format.
                let value = layer_format.paint_hover(locale, *y)?;
                // A list `y:` chart's layer marks carry no hover (its tooltip is Vega-Lite's, which the layers do not join).
                let entries = if wide.is_some() { Vec::new() } else { vec![TooltipEntry { title: x_title.clone(), value: header.unwrap_or_else(|| row_str(&ds.rows[row], layer.x)) }, TooltipEntry { title: layer.name.clone(), value }] };
                let series = of.of(layer.color.and_then(|field| layers::layer_color_of(&ds.rows[row], field)).as_deref())?;
                let mut dot = datum(row, at, *y, series, Tooltip { heads: Vec::new(), entries });
                if let Layer::Bar(bar) = layer.layer {
                    if bar.y_start.is_some() {
                        // A ranged segment spans its row's start to its end, and a row with no start draws none.
                        let Some(start) = layer_starts[layer_no][row] else { continue };
                        dot.y0 = start;
                    } else if let Some(&(lower, upper)) = layer_spans[layer_no].get(&row) {
                        (dot.y0, dot.y1) = if *y < 0.0 { (upper, lower) } else { (lower, upper) };
                    }
                }
                // An area layer never stacks: its fill runs from the scale's floor to the row's own value (a domain that holds no zero keeps the fill on its edge).
                if matches!(layer.mark, Mark::BarLayer(_)) {
                    // A bar runs from the zero baseline even where the domain leaves it out: the plot's clip cuts it there (`clip` below).
                } else if matches!(layer.mark, Mark::Areas(_)) {
                    dot.y0 = floor;
                    dot.pile = Some((floor, *y));
                }
                // A layer reading another query's rows carries no link (`layer_link`).
                if let Some((template, _)) = link.filter(|_| layer.layer.shares_rows(chart.cartesian.shared.base.query.as_ref())) {
                    dot.href = Some(crate::links::resolve(&crate::links::row_link(template, &link_fields, &ds.rows[row])?, run)?);
                }
                datums.push(dot);
            }
            let described = !y_tooltip.spec.is_empty();
            // The engine describes a caption as the point's own hover (`describe_at`): the x as its hover prints it, then the value.
            // A caption stands on the base's own x field, whatever x the layer's marks sit at (`label_x_of`), and describes that x.
            let described_as = |datum: &Datum, row: &serde_json::Map<String, serde_json::Value>| {
                Ok(described.then(|| match datum.tooltip.entries.as_slice() {
                    [_, value] if layer.x != x_field => format!("{}: {}; {}: {}", p.x_hover, row_str(row, x_field), value.title, value.value),
                    entries => entries.iter().map(|entry| format!("{}: {}", entry.title, entry.value)).collect::<Vec<_>>().join("; "),
                }))
            };
            let captions = layer
                .labels
                .as_ref()
                .map(|labels| -> Result<_, Diagnostic> {
                    let Some(mut captions) = crate::families::line::layer_labels(labels, placed, &p, (locale, &label_formats[layer_no]), &ds.rows, &datums, (sliced.then_some(&panel_of[..]), partition.panels.len()), described_as, layer.layer, layer.constant)? else {
                        return Ok(None);
                    };
                    if layer.x != x_field {
                        // A row whose own rows hold no cell of the base's x column has no caption.
                        let sites = std::mem::take(&mut captions.sites);
                        if ds.schema.get(x_field).is_ok() {
                            let keys = layer_keys.keys(x_field)?;
                            for mut site in sites {
                                if let (Some(at), _) = place(&keys[datums[site.datum].row.0], true)? {
                                    site.x = Some(at);
                                    captions.sites.push(site);
                                }
                            }
                        }
                    }
                    Ok(Some(captions))
                })
                .transpose()?
                .flatten();
            let link_open = link.map_or(LinkOpen::Page, |(_, open)| open);
            // A line or area layer past the shared scale's authored pair is cut by the plot clip, its points dropped, and the chart warns (`layer_clip`, `cut_pair`).
            let shared_cut = match (y_domain.and_then(|domain| domain.authored), pinned, &layer.mark) {
                (Some(authored), false, Mark::Lines(_) | Mark::Areas(_)) if values.iter().flatten().any(|value| !(authored.extent.lo()..=authored.extent.hi()).contains(value)) => {
                    let (floor, ceiling) = y_domain.map_or((0.0, 0.0), |domain| (domain.bounds.extent.lo(), domain.bounds.extent.hi()));
                    let (data_min, data_max) = values.iter().flatten().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), value| (lo.min(*value), hi.max(*value)));
                    pin_warnings.push(diag::warn_layer_data_outside_domain(placed.public_id, layer.y, data_min, data_max, floor, ceiling));
                    Some((floor, ceiling))
                }
                _ => None,
            };
            let mark = match layer.mark.clone() {
                // A bar layer is centered on its date or number, as the points are, by the width ladder over the closest pair of its own x values.
                Mark::BarLayer(mut bar) => {
                    bar.split = matches!(of, layers::LayerSeries::ByValue { .. });
                    let ranged = matches!(layer.layer, Layer::Bar(bar) if bar.y_start.is_some());
                    let layer_bar = layer.bar_marks.as_ref().ok_or_else(|| diag::err_internal("a bar layer carries its marks"))?;
                    let min_step = crate::plot::bar_width::min_gap(datums.iter().filter_map(|datum| match datum.x {
                        Pos::Num(value) => Some(value),
                        _ => None,
                    }));
                    let width = crate::plot::bar_width::ContinuousWidth::ladder(layer_bar.size, layer_bar.gap, layer_bar.min_size, layer_bar.max_size);
                    match &x.kind {
                        ScaleKind::Time(domain) => {
                            // A bucket's width where the scale kept a grain, else the width ladder over the closest pair.
                            let (sizing, pad) = match domain.grain() {
                                Some(_) => (bound::TimeSizing::Centered, bound::x_edge_pad(bound::largest_area(point_style(chart, colored)?.size.unwrap_or(bound::AUTO_POINT_MAX_AREA), size.as_ref()))),
                                None => {
                                    let mut days: Vec<(f64, f64)> = datums.iter().filter_map(|datum| match &datum.x { Pos::Time(instant) => Some((instant.at, instant.at)), _ => None }).collect();
                                    days.sort_by(|a, b| a.0.total_cmp(&b.0));
                                    days.dedup();
                                    (bound::TimeSizing::Instant { width, closest: crate::temporal::closest_pair(&days) }, crate::plot::bar_width::pad_px(layer_bar.size, layer_bar.max_size, 0.0))
                                }
                            };
                            bar.bars.time = Some(bound::TimeBars { sizing, pad });
                        }
                        ScaleKind::Linear(_) | ScaleKind::Padded(_) => bar.bars.numeric = Some(bound::NumericBars { width, min_step }),
                        _ => {}
                    }
                    let Layer::Bar(bar_layer) = layer.layer else { unreachable!("a bar layer draws bars") };
                    bar.bars.labels = super::bar::layer_value_labels(context, &super::bar::LayerLabelsOf { prelude: &p, run, rows: &ds.rows, datums: &datums, describe: &described_as, locale, format: &label_formats[layer_no] }, bar_layer, layer_bar)?;
                    bar.clip = if pinned { pin_clips[layer_no] } else { floor != 0.0 };
                    bar.bars.ranged = ranged;
                    bar.bars.double_stroke = bar.bars.radius > 0.0 && !bar.clip && !ranged;
                    if bar.clip {
                        bar.bars.radius = 0.0;
                    }
                    Mark::BarLayer(bar)
                }
                Mark::Dots(dots) => Mark::Dots(bound::DotStyle { clip: pin_clips[layer_marks.len()], link_open, ..dots }),
                Mark::Lines(lines) => Mark::Lines(bound::LineStyle { clip: pin_clips[layer_marks.len()] || shared_cut.is_some(), cut: shared_cut, link_open, ..lines }),
                Mark::Areas(area) => Mark::Areas(bound::AreaStyle { scoped: layer.color.is_some(), clip: if pinned { pin_clips[layer_no] } else { floor != 0.0 || shared_cut.is_some() }, edge: bound::LineStyle { clip: pin_clips[layer_no] || shared_cut.is_some(), cut: shared_cut, ..area.edge }, ..area }),
                other => other,
            };
            // Vega-Lite facets only the base's data: a layer on the chart's own rows draws its panel's slice, one on a query of its own its whole dataset in every panel.
            let panels_of_layer = if sliced {
                let mut of_panel = vec![Vec::new(); partition.panels.len()];
                for datum in datums {
                    of_panel[panel_of[datum.row.0]].push(datum);
                }
                of_panel
            } else {
                vec![datums; partition.panels.len()]
            };
            layer_marks.push(MarkLayer { mark, y_scale: if layer_scales.is_empty() { 0 } else { layer_marks.len() + 1 }, panels: panels_of_layer, labels: captions, name: String::new(), sliced });
        }
        // A line layer mixes the strip: it strokes its entries and the points' draw as circles (`LayeredLegend::mixed`).
        let stroked: Vec<usize> = over.iter().zip(&claimed.layers).filter(|(layer, _)| matches!(layer.mark, Mark::Lines(_))).flat_map(|(_, of)| of.series()).collect();
        let circles = if stroked.is_empty() || y_nominal { Vec::new() } else { (0..claimed.series.len()).filter(|series| !stroked.contains(series)).collect() };
        // The layers' own color fields join one merged title (`LayeredLegend::title`).
        let fields = over.iter().zip(&claimed.layers).filter(|(layer, of)| layer.legend && !of.is_gradient()).filter_map(|(layer, _)| layer.color);
        let hidden = derived.legend.base.title.visible == Engine::Value(false);
        let title = Some(layers::merged_legend_title(base_title, colored, fields, hidden)).filter(|title| !title.is_empty());
        let names: Vec<&str> = claimed.entries.iter().map(|entry| entry.label.as_str()).collect();
        let entries: Vec<LegendEntry> = legend_order(derived.legend.base.values.as_deref(), &names, None).into_iter().map(|pick| claimed.entries[pick].clone()).collect();
        // A category y with no color names no series, and its legend lists the dot and bar layers alone (`colorless_dot_plot`: `only_filled`).
        let entries: Vec<LegendEntry> = if y_nominal && color_field.is_none() {
            let filled: Vec<usize> = over.iter().zip(&claimed.layers).filter(|(layer, _)| matches!(layer.mark, Mark::Dots(_) | Mark::BarLayer(_))).flat_map(|(_, of)| of.series()).collect();
            entries.into_iter().filter(|entry| filled.contains(&entry.series)).collect()
        } else {
            entries
        };
        let layer_entries: Vec<LayerEntry<'_>> = over
            .iter()
            .zip(&claimed.layers)
            .map(|(layer, of)| {
                let own_values = match of {
                    layers::LayerSeries::ByValue { values, .. } => Some(values.iter().map(|(value, _)| value.clone()).collect()),
                    layers::LayerSeries::One(_) | layers::LayerSeries::PerPanel(_) => None,
                };
                LayerEntry { label: layer.name.clone(), y: layer.y, legend: layer.legend, own_values }
            })
            .collect();
        let base = crate::legend::LayeredBase { chart_id: placed.public_id, wide: None, color: legends.first().map(|legend| (color_field.unwrap_or(y_field), legend.entries.iter().map(|entry| entry.label.clone()).collect())), name: &p.y_name(true)?, y: y_field, quantitative_y: !y_nominal };
        legend_warning = crate::legend::layered_warning(&base, derived.legend.base.values.as_deref().filter(|_| shows_legend), &layer_entries, &field_labels)?;
        // A color bar names no series, and the engine lists no layer beside it, by name or by its own number color (above).
        let unlisted = entries.is_empty() || numeric_colors.is_some();
        let legend = Legend { folds: false, title, entries, sections: Vec::new(), top_down: Vec::new(), circles, toggle: None, stamps_series: false };
        (claimed.series, if unlisted { Vec::new() } else { vec![legend] })
    } else {
        (series, legends)
    };
    let mut patches = HashMap::new();
    for datum in panels.iter().flatten() {
        let patch = rules.patch(&dataset.rows[datum.row.0])?;
        if patch != MarkPatch::default() {
            patches.insert(datum.row.0, patch);
        }
    }
    // Panels that own their scales share one axis style.
    let shared = axis_styles.y[0].clone();
    axis_styles.y.resize(y_kinds.len() + panel_axes.len(), shared);
    // Each layer's own scale, once a layer pins a side, is `y[1 + layer]`.
    let (layer_y, layer_styles): (Vec<Scale>, Vec<bound::AxisStyle>) = layer_scales.into_iter().unzip();
    axis_styles.y.extend(layer_styles);
    let y_axis_format = match &y_kinds[0] {
        ScaleKind::Linear(axis) => axis.format.clone(),
        _ => ResolvedFormat::default(),
    };
    let y_right = axis_styles
        .y
        .first()
        .is_some_and(|axis| axis.side == bound::Side::Right);
    let own_labels = &chart.style.marks.point.point.labels;
    let value_labels = point_labels(own_labels, placed, &p, (locale, &dataset.rows), (colored, y_nominal, y_right), (&panels, &y_axis_format))?;
    // Each point named by its `color:` cell, which an attempt to name the points instead of keying them draws.
    let name_labels = match color_field {
        Some(field) if value_labels.is_none() && patches.is_empty() => {
            let names = PointLabelsStyle { base: MarkLabelsBase { visible: Engine::Value(LabelVisible::All), field: Some(field.to_string()), ..own_labels.base.clone() }, ..own_labels.clone() };
            point_labels(&names, placed, &p, (locale, &dataset.rows), (colored, y_nominal, y_right), (&panels, &y_axis_format))?
        }
        _ => None,
    };
    // A label inked in its series follows the point's own color once a rule repaints it.
    if value_labels.as_ref().is_some_and(|labels| labels.series_ink) {
        for patch in patches.values_mut() {
            if let (None, Some(fill)) = (&patch.label_color, &patch.color) {
                patch.label_color = Some(color::label_ink(fill, &hex(derived.frame.canvas), placed.ink()).map_err(diag::err_internal)?);
            }
        }
    }
    let export = bound::Export {
        line_mark_connect: None,
        stacks_series: false,
        horizontal: false,
        ..Default::default()
    };
    let plot = bound::Plane::new(context, PlaneParts {
        rows: dataset.rows.len(),
        orient: Orient::Vertical,
        x: Scale { kind: torn_x(x.kind, axis_styles.x.torn_baseline.as_ref()), title: x_shown },
        panel_x: Vec::new(),
        cell_axes: false,
        y: y_kinds.into_iter().chain(panel_axes.into_iter().map(ScaleKind::Linear)).map(|kind| Ok(Scale { kind: padded_y(kind, (&p.y_ladder, (!independent && layered && !pinned).then_some(true)), pad_cut.clone())?, title: y_shown.clone() })).collect::<Result<Vec<_>, Diagnostic>>()?.into_iter().chain(layer_y).collect(),
        panels: partition.layout,
        series,
        layers: std::iter::once(MarkLayer { mark: Mark::Points { shape, size }, y_scale: 0, panels, labels: None, name: String::new(), sliced: true }).chain(layer_marks).collect(),
        naming: Naming {
            rail: None,
            entries: Vec::new(),
            // One legend above the panels reads across the whole grid; layers alone name no base series, so
            // theirs stays at the side (the rail check is handed no `has_layers` there).
            asks_top_strip: chart.cartesian.multiples.is_some() && !legends.is_empty() && !(layered && color_field.is_none()),
            authored_gradient: false,
            authored: AuthoredLegend { style: derived.legend.clone(), visible: derived.key_visible, boxed: derived.legend_boxed, tick: derived.key_tick.clone() },
            top_fit: None,
            crowd: None,
            asked_endpoints: derived.asked_endpoints,
        },
        legends,
        retired_legends: Vec::new(),
        strip_names_series: false,
        support: None,
        baselines,
        axis_styles,
        diagnostics: crate::restated::axes(&p.tiers, [&p.x_ladder, &p.y_ladder], placed.public_id)
            .into_iter()
            .chain(crate::restated::hidden_titles(&p, "scatter", layered && pinned))
            .chain(crate::checks::one_color_palette(placed, "scatter")?)
            .chain(crate::checks::label_style_without_labels(placed, labels_drawn(&chart.style.marks.point.point.labels.base.visible)))
            .chain(crate::checks::point_size_with_size_channel(placed))
            .chain(
                x_nominal
                    .then(|| {
                        crate::checks::too_many_x_categories(
                            placed.public_id,
                            x_field,
                            &dataset.rows,
                            false,
                        )
                    })
                    .flatten(),
            )
            .chain(crate::checks::too_many_color_categories(
                placed.public_id,
                match &measures {
                    Some(measures) => Some(crate::checks::Series::Wide {
                        measures,
                        dimension: color_field,
                    }),
                    None => color_field.map(crate::checks::Series::Field),
                },
                dataset,
                palette.len(),
            ))
            .chain(crate::checks::series_labels_repeat_word(
                placed.public_id,
                &chart.cartesian,
                match &measures {
                    Some(measures) => Some(crate::checks::Series::Wide {
                        measures,
                        dimension: color_field,
                    }),
                    None => color_field.map(crate::checks::Series::Field),
                },
                dataset,
            ))
            .chain(legend_warning)
            .chain(cut_warnings)
            .chain(pin_warnings)
            .chain(annotation_gaps)
            .collect(),
        annotations,
        gradient,
        magnitude_colored: crate::channels::magnitude_colored(placed.chart, placed.own, dataset, if wide_fold { Some(WIDE_LABEL_FIELD) } else { color_field })?,
        layer_gradients,
        pattern: None,
        view: None,
        held: None,
        mark_style: MarkStyle { link: None, points: Some(PointStyle { link_open: link.map_or(LinkOpen::Page, |(_, open)| open), patches, labels: value_labels, ..point_style(chart, colored)? }), bars: None, bins: None },
    })
    .map(|plane| plane.with_export(export))
    .map_err(crate::bound::Invalid::within("scatter plot"))?;
    let plot = if chart.style.frame == ScatterFrame::Range {
        let framed = |ladder, name, scale, format| super::scatter_frame::Framed { ladder, name, scale, format };
        let (x_axis, y_axis) = (framed(&p.x_ladder, "axis_x", p.x_scale, authored_ends.0.as_ref()), framed(&p.y_ladder, "axis_y", p.y_scale, authored_ends.1.as_ref()));
        match super::scatter_frame::range_frame(context, placed.public_id, &plot, chart.style.marks.point.halo, chart.style.series_symbols.as_ref().map(|symbols| symbols.0.as_slice()), color_field.is_some_and(|field| crate::category_colors::category_scale_for(scales, field).is_some()), &x_axis, &y_axis) {
            Ok(range) => plot.with_frame(range),
            // A frame this chart cannot draw is its card when the author set it; a theme's stays off, its y title still over the plot.
            Err(error) if error.code.starts_with("ERR-SCATTER-FRAME") && !placed.authored("frame") => plot.with_flat_y_title(),
            // The engine raises the frame's own errors as the chart's card.
            Err(error) if error.code.starts_with("ERR-SCATTER-FRAME") => return Ok(failure_card(id, error.with_sink_param("chart_id", placed.public_id.into()))),
            Err(error) => return Err(error),
        }
    } else {
        plot
    };
    let plot = match name_labels {
        Some(labels) if view.is_none() && derived.key_visible && placed.typed_asks()?.is_none() && names_its_points(&plot) => {
            let attempt = match plot.frame() {
                Some(frame) => frame.key.as_ref().map(|key| plot.clone().with_frame(bound::RangeFrame { names: Some(key.face.clone()), key: None, ..frame.clone() })),
                None => Some(plot.clone().named_points(labels)),
            };
            match attempt {
                Some(attempt) => plot.with_direct(bound::DirectPlacement::Auto, Some(Ok(attempt))),
                None => plot,
            }
        }
        _ => plot,
    };
    // A view that hides points is drawn over the plot as it draws with none, whose box it keeps.
    let plot = match view.filter(Variable::is_held) {
        Some(_) => {
            let held = crate::legend_view::chart_view(run, placed.public_id)?.expect("a held legend view names its chart's view");
            let unviewed = if narrows {
                match bind(id, chart, board, run, placed, scales, false)?.family {
                    Ok(bound::Family::Cartesian(bound::Cartesian::Plane(whole))) => Some(*whole),
                    _ => unreachable!("a scatter bound with its view binds without it"),
                }
            } else {
                None
            };
            plot.with_view(bound::PlaneView { held, unviewed, pinned: false })
        }
        None => plot,
    };
    Ok(bound::Chart { title, subtitle, frame, family: Ok(bound::Family::Cartesian(bound::Cartesian::Plane(Box::new(plot)))) })
}

/// A boolean column's cells as Vega reads them: `true` is 1 and `false` is 0.
fn bool_values(keys: &[Key]) -> Result<Vec<Option<f64>>, Diagnostic> {
    keys.iter().map(|key| match key {
        Key::Bool(on) => Ok(Some(f64::from(u8::from(*on)))),
        key => value(key),
    }).collect()
}

/// The size channel `field`: a declared number, or a boolean, which Vega reads as 1 and 0; a null
/// is no size, and a row without one draws no point (`kept_reading`). Any other column is read cell by cell as
/// JS `Number(cell)`, as `kept_reading` does: a list, a struct or a date is `NaN`, so no row of it draws.
fn size_scale(field: &str, dataset: &Dataset, decoded: &Decoded) -> Result<Vec<Option<f64>>, Diagnostic> {
    let kind = dataset.schema.get(field).map_err(Diagnostic::refused)?;
    if kind == &column_types::ColumnType::Boolean {
        return bool_values(decoded.keys(field)?);
    }
    if !kind.is_number() {
        return Ok(dataset.rows.iter().map(|row| row.get(field).and_then(crate::rows::js_to_number).filter(|size| size.is_finite())).collect());
    }
    decoded.keys(field)?.iter().map(value).collect()
}

/// The shape channel `field`: a column over the rows that draw a point, whose categories in
/// ascending order take the symbols of Vega's range (`ShapeScale`). `color` is the chart's own color field:
/// when it is the same column the engine merges the shapes into the color legend (`ShapeScale::on_color`),
/// unless a mirrored facet's rule layer keeps the two apart (`shape_merges_into_color`'s `!mirror`).
fn shape_scale(
    field: &str,
    color: Option<&str>,
    mirror: bool,
    dataset: &Dataset,
    decoded: &Decoded,
    drawn: &[usize],
    font: &board_model::style::board::RootFontStyle,
) -> Result<ShapeScale, Diagnostic> {
    // A nested column has no key and is refused by name here.
    decoded.keys(field)?;
    // The engine draws each cell as its text (`row_str`: a boolean or number is its JSON text, a null the
    // empty text), so the domain and each row's category read the same text. The domain reads the rows that
    // draw a point and sorts the blank first, which draws the first symbol with a blank legend label.
    let domain = color_domain_of(drawn.iter().map(|&row| &dataset.rows[row]), field);
    let by_row = drawn
        .iter()
        .map(|&row| {
            let text = row_str(&dataset.rows[row], field);
            domain.binary_search(&text).map(|category| (row, category)).map_err(|_| diag::err_internal(format!("the shape {text:?} is outside its domain")))
        })
        .collect::<Result<BTreeMap<_, _>, Diagnostic>>()?;
    Ok(ShapeScale { title: field.to_string(), domain, on_color: color == Some(field) && !mirror, by_row, font: font.family.as_ref().to_string(), font_features: font.features.iter().map(|tag| tag.as_ref().to_string()).collect() })
}

/// A bar layer paints from zero, which the zero rule's gate counts as one of its values wherever the shared domain holds zero (`scatter/layout.rs`).
fn gate_values_with_bars(gate: &[f64], over: &[PlotLayer<'_>], y: &ScaleKind, pinned: bool) -> Vec<f64> {
    let holds_zero = matches!(y, ScaleKind::Linear(axis) if axis.domain.bounds.extent.lo() <= 0.0 && 0.0 <= axis.domain.bounds.extent.hi());
    let bars = over.iter().any(|layer| matches!(layer.mark, Mark::BarLayer(_) | Mark::Areas(_)));
    gate.iter().copied().chain((bars && holds_zero && !pinned).then_some(0.0)).collect()
}

fn datum(row: usize, x: Pos, y: f64, series: usize, tooltip: Tooltip) -> Datum {
    Datum { x, y0: 0.0, y1: y, series, group: None, row: RowRef(row), x_null: false, tooltip, href: None, defined: true, pile: None, own: None }
}
