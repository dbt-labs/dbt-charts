//! Line: one path through the rows on a time x and a quantitative y. The engine's laws composed:
//! the x-type law (`x_type`), the time domain (`plot::time`), the smart-zero verdict
//! (`plot::zero`), the linear domain (`plot::domain`), the axis and tooltip formats (`formats`)
//! and the zero-rule gate. A row with a null y keeps its place in x order and breaks the path.
//! What the bind does not model yet refuses by name.
//!
//! A literal `curve: step` bands a text x and a calendar-bucketed date x (`ScaleKind::Plateau`, `band_step_of`):
//! each datum stands on its band and layout draws the pair of points on the band's edges through `StepAfter`
//! (`step_band.apply_step_band`). Several series on such an x are the engine's error card; a quantitative x and a
//! date no calendar grain buckets keep d3's own step on the x scale. A step layer over a band x (a text x, which it compiles
//! as a band scale under the base's marks too) rides the bands as the base does.
//!
//! An area is the same laws over the same rows (`plotted`, shared with `families::area`, which adds the
//! fill's own facts): `Kind` names which of the two a bind serves.
//!
//! A datum's hover text opens with its date's tooltip header (`temporal::tooltip_header_date`), the
//! x axis' style carries how its labels crowd (`bound::LabelCrowding`), and the mark style the halo
//! pad; the stroke and the points are the density-adaptive law's, which layout derives from
//! the cell.
//!
//! A `type: scatter` layer over the lines draws its dots on the same x and y scale (`Drawn::Dots`). Under `multiples:` a layer
//! on the chart's own rows draws its panel's slice, one on a query of its own its whole dataset in every panel.
//!
//! Binds a date x and one value y to a `Family::Cartesian` of one `Mark::Lines` layer on a time x;
//! a quantitative x is refused by name. A `color:` column splits the rows into one series each: they
//! paint in first-appearance order from the category plan, the legend lists them by their last value
//! (descending, name ascending) and each hover is headed by its series and that rank. Only a legend
//! placed on a side draws: with `auto` or `endpoints` the engine names the series on an endpoint rail,
//! which has no port, so that refuses by name. `style.dashes` makes a colored line's series dashed, cycling its lists in the
//! order of their colors' palette slots (`bound::style_ranks`, as a line palette's styles go), which `bound::Dash::PerSeries` carries; an annotation on a colored chart
//! takes one scope per series it names, each inked in its own color. A y that the engine's sampled rule
//! (`column_kind::y_is_numeric`: the first 20 non-null cells, numeric-looking text counting as
//! a number, no cell never tripping it) calls non-numeric is the chart's
//! `ERR-LINE-Y-NOT-NUMERIC` error card (a bar's is `ERR-BAR-Y-NOT-NUMERIC`), named by its public
//! id. A text-declared y the rule does not call non-numeric is refused by name.
//! `tests/it/line.rs` replays `line_recording.json`, whose drawn vertices and x axis description
//! `engine/tests/it/line_recording.rs` regenerates.

use crate::context::Context;
use indexmap::IndexMap;
use board_model::board::Board;
use board_model::chart::annotation::Annotation;
use board_model::chart::{CartesianChartFields, ColorColumn, Columns, LineChart, MultiplesScale};
use board_model::style::area::AreaChartStyleConditional;
use board_model::style::axis::AxisLabelFontConditional;
use board_model::style::line::{LineChartMarksStyle, LineChartStyleConditional};
use board_model::style::marks::{AreaMarkStyleConditional, FontStyleConditional, PointMarkStyleConditional, StrokeStyleConditional};
use board_model::chart::conditional_formatting::Predicate;
use crate::mark_conditional::{self, MarkPatch, Rule};
use board_model::style::marks::PointMarkStyle;
use board_model::ids::ChartId;
use board_model::style::bar::{StackMode, SeriesOrder};
use board_model::chart::tooltip::TooltipField;
use board_model::style::key::DirectPosition;
use board_model::style::marks::{labels_drawn, AreaTotalLabelStyle, LabelAnchor, LabelVisible, PointLabelsStyle};
use board_model::facet::Color;
use board_model::primitives::{Curve, LineCap, LineJoin, LinkOpen, StrokeStyle};
use diagnostic::{codes, diag, Diagnostic};
use pyrepr::py_str_repr;
use board_model::rule::Auto;
use model_core::{Engine, Tri};
use crate::formats::{hover_register, Notation, authored_over, column_format, Kind as FormatKind, Tiers};

use std::borrow::Cow;

use crate::annotation;
use crate::checks;
use column_types::{ColumnTypes, Dataset};
use crate::column_kind::{channel_type, field_kind, y_is_numeric, ChannelType, ColumnKind, Role};
use crate::decode::decode;
use crate::derived::{DerivedChart, Placed};
use crate::legend::{legend_order, LayerEntry};
use crate::families::cartesian::{self, axis_format, measure_axis, no_data, single_series, threshold_rules, unsupported, value, zero_rule, Prelude};
use crate::support_table::SupportStrip;
use board_model::style::table::SupportTableStyle;
use crate::formats::ResolvedFormat;
use crate::formats::resolve_format_parts;
use crate::bound::{self, AuthoredLegend, BandDomain,
    AxisStyle, AxisStyles, Baselines, Bounds, BoundsReason, Datum, EdgeInk, Extent, Ladder, ValueDomain, Failure, Key, Legend, LegendEntry, LineStyle, Mark, MarkLayer, MarkStyle, Naming, Orient,
    Pos, RowRef, Scale, ScaleKind, Series, Toggle, Tooltip, TooltipEntry, TooltipHeader, ValueScale, ViewWidth, Zero,
};
use crate::category_colors::CategoryColorScale;
use crate::layer_axis;
use crate::layers::{self, Layer};

use crate::legend_view::{present_series, Variable};
use crate::variables::LEGEND_VIEW_PREFIX;
use crate::effective_palette;
use crate::plot::domain::{self, Count, LogUse, Side};
use crate::families::scatter::{self, x_ladder};
use crate::plot::band::check_sort_field;
use crate::rows::{dimension_sort_domain, row_str, ChartSort, SortAggregate};
use crate::plot::time;
use crate::plot::facets::{self, Partition};
use crate::plot::overlap;
use crate::plot::wide::{self, WideY};
use crate::wide::WIDE_LABEL_FIELD;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use crate::plot::zero::{self, Family, Setting};
use crate::stack::{rail_anchor, ranked_series, sorted_by_series_order, RankBy, Stack};
use crate::run::RunResult;
use crate::temporal::{x_is_standard_date, TimeUnit, VegaType};
use crate::time_axis::{Grain as TimeGrain, TimeAxis};
use crate::x_type::Grain as XGrain;

/// The theme's x tick offset (`_base.yaml` `style.charts.axis_x.ticks.offset`, pinned by `tests/test_default_x_tick_offset.py`), which the engine's time x keeps whatever the author sets.
const DEFAULT_X_TICK_OFFSET: f64 = 1.0;

/// Which of the two plotted families a bind serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Line,
    Area,
}

impl Kind {
    /// The family's name, as the x-type law and the time axis read it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Line => "line",
            Kind::Area => "area",
        }
    }

    /// The family's name titles it in an error (`str.title()`).
    fn title(self) -> &'static str {
        match self {
            Kind::Line => "Line",
            Kind::Area => "Area",
        }
    }

    fn is_line(self) -> bool {
        matches!(self, Kind::Line)
    }

    fn zero_family(self, pile: Option<&Pile>, independent: bool) -> Family {
        match self {
            Kind::Line => Family::Line,
            Kind::Area => Family::Area {
                center: pile.is_some_and(|pile| pile.mode == StackMode::Center),
                stacked: pile.is_some(),
                independent,
                log: false,
            },
        }
    }

    /// The error card a chart of this family shows for a y that is not a number.
    fn y_not_numeric(self, public_id: &str, y_field: &str) -> Diagnostic {
        match self {
            Kind::Line => diag::err_line_y_not_numeric(public_id, y_field),
            Kind::Area => diag::err_area_encoding_swapped(public_id, format!("y column {} is not numeric.", py_str_repr(y_field))),
        }
    }

    fn y_not_numeric_code(self) -> &'static str {
        match self {
            Kind::Line => codes::ERR_LINE_Y_NOT_NUMERIC.id,
            Kind::Area => codes::ERR_AREA_ENCODING_SWAPPED.id,
        }
    }
}

/// A layer of a line chart as its marks draw it.
enum Drawn {
    Line(Box<LineStyle>),
    /// The area and the value labels it draws.
    Area(Box<bound::AreaStyle>, Option<Box<board_model::style::marks::PointLabelsStyle>>),
    Dots(Box<layers::ScatterDots>),
    Bars(Box<board_model::style::marks::BarMarkStyle>),
}

/// An area's `style.stack` (never `none`) and its `stack_order`: the series pile over the x columns instead of overlapping.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pile {
    pub(crate) mode: StackMode,
    pub(crate) order: Option<SeriesOrder>,
}

/// What a line chart's laws bind: the two scales, the one series and a datum per row.
#[derive(Debug)]
pub struct Lines {
    /// How a value prints in the chart's hover, which its screen-reader summary prints values in.
    pub value_format: ResolvedFormat,
    /// The measure's axis title, which the summary names the measure by.
    pub measure: String,
    /// What the bind decided for the host.
    pub export: bound::Export,
    /// How many rows the query returned.
    pub rows: usize,
    /// The width the theme gives a plot in a card that leaves it none (`plot.continuous_width`, `discrete_width` for a text x).
    pub view_width: ViewWidth,
    /// `charts.preferred_width`, the width the resolver tiers a card by where the card leaves the plot none.
    pub preferred_width: f64,
    /// What the layer draws: the line itself, or the area whose edge it is.
    pub mark: Mark,
    pub x: Scale,
    /// The measure scale, or one per panel under `multiples.scale: independent`, in panel order.
    pub y: Vec<Scale>,
    /// One per `color:` value in first-appearance order, or the one series of a chart with no `color:`.
    pub series: Vec<Series>,
    /// The `color:` legend, none without one.
    pub legends: Vec<Legend>,
    /// The chart's support table, resolved over its rows.
    pub support: Option<SupportStrip>,
    /// One per row, series by series, each in x order. A row with a null y is `defined: false`.
    pub datums: Vec<Datum>,
    /// How `multiples:` splits the rows into panels; one panel holding every row without it.
    pub partition: Partition,
    pub baselines: Baselines,
    pub axis_styles: AxisStyles,
    /// The frame, fill and legend the placement derives, after the chart's data has passed its refusals.
    pub derived: DerivedChart,
    /// The chart's own axis keys the other tiers already answer.
    pub diagnostics: Vec<Diagnostic>,
    /// The chart's rules and bands, baked.
    pub annotations: Vec<Vec<bound::Annotation>>,
    /// Where each series prefers its name inside the plot (`key.direct.overlay_x`), by series name.
    pub overlay_x: Vec<(String, bound::AnnotationAnchor)>,
    /// Each layer's own value scale and the axis it stands on, once a layer pins a side; empty where every layer shares the base's.
    pub layer_ys: Vec<(Scale, AxisStyle)>,
    /// Each layer's mark, datums over the base's rows and captions, in authored order.
    pub layer_marks: Vec<(Mark, Vec<Datum>, Option<bound::LayerLabels>)>,
    /// Each layer's legend name, which names its entry where none of its rows place (`MarkLayer::name`).
    pub layer_names: Vec<String>,
    /// The legends of the layers colored by a number.
    pub layer_gradients: Vec<bound::LayerGradient>,
    /// See [`bound::Plane::magnitude_colored`].
    pub magnitude_colored: bool,
    /// The view the board holds on the legend, and whether it hides a row (the plot as it draws with none is bound beside it).
    pub held_view: Option<bound::HeldView>,
    pub narrows: bool,
    /// A colored base beside layers that all decline their keys keeps its `auto` rail, naming the base alone.
    pub declined_rail: bool,
    /// Keyed layers beside that rail still list the whole chart's series in a legend above the plot.
    pub legend_beside_rail: bool,
    /// The layered chart's endpoint rail, where the engine draws one.
    pub layered_rail: Option<bound::Rail>,
    /// A pile's endpoint-rail cascade range ([`crate::stack::stacked_cascade_bounds`]).
    pub cascade: Option<(f64, f64)>,
    /// The area's `pattern:` channel, resolved.
    pub pattern: Option<bound::PlanePattern>,
    /// See [`bound::MarkStyle::link`].
    pub link: Option<bound::SetterLink>,
}

/// A rule's `marks.line.stroke` with its dash parsed, which the engine reads as a `line` mark's even for an area's edge.
#[derive(Debug, Clone)]
struct RunStroke {
    color: Option<String>,
    width: Option<f64>,
    dash: Option<Vec<f64>>,
}

/// A line's or an area's `style.conditional` rule as `mark_conditional` reads it: what the two families share (`marks.point`, the
/// x-axis labels' font), the line's value-label font, and what restyles the line or the area itself.
#[derive(Debug, Clone)]
pub(crate) struct DrawnRule {
    predicate: Predicate,
    point: Option<PointMarkStyleConditional>,
    text: Option<FontStyleConditional>,
    axis: Option<AxisLabelFontConditional>,
    stroke: Option<RunStroke>,
    area: Option<AreaMarkStyleConditional>,
    /// The rule has a `marks.line` or a `marks.area` at all (`sets_segment_style`), which turns on cutting and its refusals.
    restyles_run: bool,
}

/// A rule's stroke leaves, the dash read as the engine's `patch_of` reads it: `line:` names it whichever family draws.
fn run_stroke(stroke: Option<&StrokeStyleConditional>) -> Option<RunStroke> {
    let stroke = stroke?;
    let dash = stroke.dasharray.as_ref().map(|raw| crate::dash::held(raw.as_str()));
    Some(RunStroke { color: stroke.color.as_ref().map(|color| color.as_str().to_string()), width: stroke.width.map(|width| width.get()), dash })
}

impl From<&LineChartStyleConditional> for DrawnRule {
    fn from(rule: &LineChartStyleConditional) -> Self {
        let marks = rule.marks.as_ref();
        let line = marks.and_then(|marks| marks.line.as_ref());
        DrawnRule {
            predicate: rule.predicate.clone(),
            point: marks.and_then(|marks| marks.point.clone()),
            text: marks.and_then(|marks| marks.text.as_ref()?.font.clone()),
            axis: rule.axis_x.as_ref().and_then(|axis| axis.labels.as_ref()?.font.clone()),
            stroke: run_stroke(line.and_then(|line| line.stroke.as_ref())),
            area: None,
            restyles_run: line.is_some(),
        }
    }
}

impl From<&AreaChartStyleConditional> for DrawnRule {
    fn from(rule: &AreaChartStyleConditional) -> Self {
        let marks = rule.marks.as_ref();
        let line = marks.and_then(|marks| marks.line.as_ref());
        let area = marks.and_then(|marks| marks.area.clone());
        DrawnRule {
            predicate: rule.predicate.clone(),
            point: marks.and_then(|marks| marks.point.clone()),
            text: None,
            axis: rule.axis_x.as_ref().and_then(|axis| axis.labels.as_ref()?.font.clone()),
            stroke: run_stroke(line.and_then(|line| line.stroke.as_ref())),
            restyles_run: line.is_some() || area.is_some(),
            area,
        }
    }
}

impl Rule for DrawnRule {
    fn predicate(&self) -> &Predicate {
        &self.predicate
    }

    fn predicate_mut(&mut self) -> &mut Predicate {
        &mut self.predicate
    }

    fn text_font(&self) -> Option<&FontStyleConditional> {
        self.text.as_ref()
    }

    fn axis_font(&self) -> Option<&AxisLabelFontConditional> {
        self.axis.as_ref()
    }

    fn restyles_run(&self) -> bool {
        self.restyles_run
    }

    fn leaves(&self) -> Vec<&'static str> {
        let stroke = self.stroke.iter().flat_map(|stroke| [(stroke.color.is_some(), "marks.line.stroke.color"), (stroke.width.is_some(), "marks.line.stroke.width"), (stroke.dash.is_some(), "marks.line.stroke.dasharray")]);
        let area = self.area.iter().flat_map(|area| [(area.color.is_some(), "marks.area.color"), (area.opacity.is_some(), "marks.area.opacity")]);
        mark_conditional::point_leaves(self.point.as_ref()).into_iter().chain(area.chain(stroke).filter_map(|(set, leaf)| set.then_some(leaf))).collect()
    }

    fn paint(&self, patch: &mut MarkPatch) {
        if let Some(point) = &self.point {
            mark_conditional::paint_point(point, patch);
        }
        if let Some(stroke) = &self.stroke {
            patch.line_color = stroke.color.clone().or(patch.line_color.take());
            patch.line_width = stroke.width.or(patch.line_width);
            patch.line_dash = stroke.dash.clone().or(patch.line_dash.take());
        }
        if let Some(area) = &self.area {
            patch.area_color = area.color.as_ref().map(|color| color.as_str().to_string()).or(patch.area_color.take());
            patch.area_opacity = area.opacity.map(|opacity| opacity.get()).or(patch.area_opacity);
        }
    }
}

/// A chart's `style.conditional` rules in the one form [`mark_conditional`] reads, whichever family authored them.
pub(crate) fn drawn_rules<'a, R: 'a>(rules: &'a IndexMap<String, Vec<R>>) -> IndexMap<String, Vec<DrawnRule>>
where
    DrawnRule: From<&'a R>,
{
    rules.iter().map(|(column, rules)| (column.clone(), rules.iter().map(DrawnRule::from).collect())).collect()
}

/// The stroke styles lines draw in, when the theme binds `palettes.line_category` to a line palette: a line chart's series, or
/// the line layers over an area (whose own edge takes none), with no `style.dashes`, which outrank it. A shape the engine does not draw them in refuses by name; a binding that
/// does not resolve is the engine's own error.
fn line_palette_of(kind: Kind, layers: &[Layer<'_>], placed: &Placed<'_>) -> Result<Vec<board_model::palette::LineStyle>, Diagnostic> {
    let draws_lines = kind.is_line() || layers.iter().any(|layer| matches!(layer, Layer::Line(_)));
    if !draws_lines || dash_lists(placed).is_some() {
        return Ok(Vec::new());
    }
    let roles = crate::pattern::roles(placed.style);
    board_model::palette::line_palette_styles(&roles).map_err(|raised| match roles.get("line_category") {
        Some(authored) => diag::err_palette_unusable(authored.as_str(), "palettes.line_category", raised.message),
        None => diag::err_internal(raised.message),
    })
}

/// What a line's `layers:` author that the engine does not model, refused by name: its own
/// query, a line layer's `color:` (a scatter layer's splits its rows), a base with a list `y:` or a `color:` beside
/// `key.type: direct`.
fn refuse_layers(fields: &CartesianChartFields, layers: &[Layer<'_>], placed: &Placed<'_>) -> Result<(), Diagnostic> {
    if layers.is_empty() {
        return Ok(());
    }
    if wide_series(&fields.y) {
        // The engine's own error (`refuse_folded_panel_layer`, which names its family `line` for an area too): a panel's base-query
        // rows are folded, so a layer on them has no rows to read.
        if fields.multiples.is_some() && layers.iter().any(|layer| layer.base().query.is_none()) {
            return Err(diag::err_engine_refused("line: multiples over a y list with a layer on the base query not supported").with_sink_param("raised", serde_json::json!(true)));
        }
    }
    for layer in layers {
        match layer {
            Layer::Line(line) => {
                layer_style(placed, line, false)?;
            }
            Layer::Scatter(scatter) => {
                layers::scatter_dots(placed, scatter, "line")?;
            }
            Layer::Area(area) => {
                super::area::layer_style(&super::bar::layer_area_marks(placed, area)?, false)?;
            }
            Layer::Bar(bar) => {
                super::bar::layer_bar_marks(placed, bar)?;
            }
        }
    }
    Ok(())
}

/// The board's `style.dashes` lists where it has any: a colored or list-`y:` line's strokeDash encoding (`dashed` in
/// `line/layout.rs`; an area never binds one).
fn dash_lists<'a>(placed: &'a Placed<'_>) -> Option<&'a Vec<Vec<u32>>> {
    placed.scope().charts.dashes.as_ref().filter(|lists| !lists.is_empty())
}

/// Whether `y:` is a list of several measures, which draws one series each (`suppress_wide_measure_series`).
pub(crate) fn wide_series(y: &Option<Columns>) -> bool {
    matches!(y, Some(Columns::Many(measures)) if measures.len() > 1)
}

/// Labels on the last points alone are a line's end values: one set, which votes its format once wherever it prints.
fn reads_ends(base: &board_model::style::marks::MarkLabelsBase) -> bool {
    base.field.is_none() && base.format.is_none() && matches!(&base.visible, Engine::Value(LabelVisible::Anchors(anchors)) if anchors.as_slice() == [LabelAnchor::Last])
}

/// A colored line's series named on an endpoint rail, at the value each ends on, where the engine draws one
/// ([`Placed::rail_wanted`]); any other legend keeps its legend, which the plot's layout places or refuses by name.
fn rail_of(lines: &Lines, placed: &Placed<'_>, run: &RunResult, field: Option<&str>, labels: Option<&PointLabelsStyle>) -> Result<Option<bound::Rail>, Diagnostic> {
    let every_point_labeled = labels.is_some_and(|labels| labels_unplaced(labels) && !matches!(labels.base.visible, Engine::Value(LabelVisible::Anchors(_))));
    let context = placed.context;
    // A single series has no legend and nothing to name.
    if lines.legends.is_empty() {
        return Ok(None);
    }
    if !placed.rail_wanted()? {
        return Ok(None);
    }
    let bound::ScaleKind::Linear(y_axis) = &lines.y[0].kind else {
        return Err(diag::err_internal("a line's y scale is linear"));
    };
    let stacked = matches!(&lines.mark, Mark::Areas(area) if area.stacked);
    // A series that stops before the last x is named at its own last point. A pile's bands all reach it.
    let at = |datum: &Datum| match &datum.x {
        Pos::Band(slot) => *slot as f64,
        Pos::Num(value) => *value,
        Pos::Span(start, _) => *start,
        Pos::Time(instant) => instant.pos,
    };
    let last_x = lines.datums.iter().filter(|datum| datum.defined).map(at).fold(f64::NEG_INFINITY, f64::max);
    let (mut ends, mut early) = (Vec::new(), Vec::new());
    // A series that holds no value has no end to name (`last_nonnull_value_per_series`).
    for (index, series) in lines.series.iter().enumerate() {
        let Some(datum) = lines.datums.iter().rev().find(|datum| datum.series == index && datum.defined) else { continue };
        // A stacked series is named at the midpoint of its band, with no value.
        let anchor = if stacked { rail_anchor([datum.y0, datum.y1]) } else { datum.y1 };
        let value = if stacked { String::new() } else { cartesian::rail_text(context, y_axis, anchor)? };
        let end = cartesian::rail_end(index, series, anchor, value, lines.derived.frame.canvas, placed.ink())?;
        // A `connect:` path may end anywhere, so the series' furthest x decides, not its last point's.
        if !stacked && !lines.datums.iter().any(|datum| datum.series == index && datum.defined && at(datum) == last_x) {
            early.push(end);
        } else {
            ends.push(end);
        }
    }
    // Where the author labels the last points, the rail prints those labels: the same set, in the same format.
    let axis_shown = lines.axis_styles.y[0].labels.is_some();
    if labels.is_some_and(|labels| reads_ends(&labels.base)) && !stacked {
        let voted = y_axis.format.end_values(&ends.iter().chain(&early).map(|end| end.anchor).collect::<Vec<_>>(), axis_shown)?;
        for end in ends.iter_mut().chain(&mut early) {
            end.value = voted.paint_label(&context.number_locale, end.anchor)?;
            end.alone.clone_from(&end.value);
        }
    } else {
        // Where a legend takes the names, the values left at the ends print as the line's value labels do.
        let printed = y_axis.format.label_fallback(Some(&ends.iter().map(|end| end.anchor).collect::<Vec<_>>()), false, axis_shown)?.0;
        for end in &mut ends {
            end.alone = printed.paint_label(&context.number_locale, end.anchor)?;
        }
    }
    // A fold's series are measures, which no legend view hides and no description names (`LegendView::of`, `rail_announces`).
    let (field, toggle) = match field {
        Some(field) => (Some(field.to_string()), lines.legends.first().and_then(|legend| legend.toggle.clone())),
        None => (None, None),
    };
    // Auto value labels print every point's value, so the rail names its series alone (`rail_has_value`).
    let direct = placed.direct_key()?;
    Ok(Some(bound::Rail { below: false, shows_values: !stacked && !every_point_labeled, values_only: false, keyed: true, cascade: lines.cascade, toggle, field, label_offset: direct.offset, strip_height: direct.height, font: direct.font, more_ink: crate::derived::secondary_ink(placed.style)?, page_runtime: run.env.page_runtime, ends, early }))
}


/// A line's or area's labels in a theme's color rest in it, which lets a label on a dark fill still flip to the canvas; an
/// author's color is the ink outright.
fn rest_in_themed_ink(labels: &mut bound::LineLabels, placed: &Placed<'_>) {
    if !placed.inks_labels {
        if let Some(themed) = labels.color.take() {
            labels.neutral = themed;
        }
    }
}

/// The face value labels paint in: the labels' own font over the board's text-mark font.
struct LabelFace {
    family: String,
    features: Vec<String>,
    size: f64,
    ink: bound::LabelInk,
    weight: Option<board_model::facet::FontWeightValue>,
    slant: Option<board_model::style::font::FontSlant>,
}

fn label_face(labels: &PointLabelsStyle, placed: &Placed<'_>) -> Result<LabelFace, Diagnostic> {
    let text_font = &placed.style.charts.marks.text.font;
    let own = labels.font.as_ref();
    let ink = match own.and_then(|font| font.color.as_ref()) {
        Some(Engine::Value(color)) if color.as_str() != "series" => bound::LabelInk::Fixed(color.as_str().to_string()),
        Some(_) => bound::LabelInk::Series,
        None => bound::LabelInk::Neutral,
    };
    Ok(LabelFace {
        family: own.and_then(|font| font.family.as_ref()).map_or_else(|| text_font.family.as_ref().to_string(), |family| family.as_ref().to_string()),
        features: own.and_then(|font| font.features.as_ref()).unwrap_or(&text_font.features).iter().map(|tag| tag.as_ref().to_string()).collect(),
        size: own.and_then(|font| font.size).unwrap_or(text_font.size),
        ink,
        weight: own.and_then(|font| font.weight.clone()),
        slant: own.and_then(|font| font.style),
    })
}

/// The format value labels print in, voted by the `painted` values: the label's own `format`, else the measure axis's (`run`
/// when the labels are a run, joining the axis when it shows its labels).
fn label_format(context: &Context, own: Option<&board_model::primitives::NumberTimeFormatSpec>, axis_format: &ResolvedFormat, p: &Prelude<'_>, painted: &[f64], run: bool) -> Result<(ResolvedFormat, Option<bound::LabelRun>), Diagnostic> {
    let axis_shown = p.y_ladder.labels_visible() != Some(&Engine::Value(false));
    Ok(match own {
        None => axis_format.label_fallback(Some(painted), run, axis_shown)?,
        Some(authored) => {
            let authored = authored_over(&[Tri::Value(authored)]).expect("a set `format:` reads as a format");
            (column_format(FormatKind::Number, Tiers { own: Some(&authored), ..Tiers::default() }, p.formats(context), None, Some(Notation::Narrative), painted)?, None)
        }
    })
}

/// A single-series line's value labels (`features/value_labels.py`): one per defined datum, in the datums' order, each
/// printing `labels.field`'s cell or the value in the label's own format over the measure axis's,
/// voted by the values it paints. The face is the labels' own font over the text mark's. `dots_every` is a line whose every
/// label may take a dot: not a step, an area or a scatter. Only a hover page holds a theme's turns to the label budget; an
/// author's labels keep it everywhere.
#[allow(clippy::too_many_arguments)]
pub(crate) fn line_labels(labels: &PointLabelsStyle, placed: &Placed<'_>, datums: &[Datum], rows: &[serde_json::Map<String, Value>], axis_format: &ResolvedFormat, p: &Prelude<'_>, painted: &[f64], locale: &crate::formats::locale::NumberLocale, (by_rows, railed, width, point_size, dots_every, page_runtime): (bool, bool, Option<f64>, Option<f64>, bool, bool), row_panel: &[usize], value: &dyn Fn(&Datum) -> f64, reading: crate::value_labels::Reading) -> Result<bound::LineLabels, Diagnostic> {
    let context = placed.context;
    let base = &labels.base;
    // Labels on every mark printing the measure are a run.
    let run = base.visible == Engine::Value(LabelVisible::All) && base.field.is_none();
    let reads_ends = reads_ends(base);
    let field_is_text = base.field.as_ref().is_some_and(|field| crate::value_labels::field_is_text(rows, field));
    let mut sites = Vec::new();
    // A color or a list `y:` labels every datum in row order, each series' marks interleaved as its rows are; one series
    // labels its x domain's datums in domain order.
    let mut in_row_order: Vec<(usize, &Datum)> = datums.iter().enumerate().filter(|(_, datum)| datum.defined).collect();
    if by_rows {
        in_row_order.sort_by_key(|(_, datum)| datum.row.0);
    }
    // `labels.visible: [..]` picks marks (`anchored_points`): every series answers for itself, by the datum's rank on x.
    let anchors: &[LabelAnchor] = match &base.visible {
        Engine::Value(LabelVisible::Anchors(anchors)) => anchors,
        _ => &[],
    };
    // A panel is its own chart: its datums rank on x and answer to the anchors apart, and a label names its datum by its place in the panel.
    let panel_of = |datum: &Datum| row_panel[datum.row.0];
    let mut local = vec![0; datums.len()];
    let mut held = vec![0; row_panel.iter().max().map_or(1, |last| last + 1)];
    for (index, datum) in datums.iter().enumerate() {
        local[index] = held[panel_of(datum)];
        held[panel_of(datum)] += 1;
    }
    let key = |datum: &Datum| match &datum.x {
        Pos::Band(slot) => *slot as f64,
        Pos::Num(value) => *value,
        Pos::Span(start, _) => *start,
        Pos::Time(instant) => instant.pos,
    };
    let mut ranked: Vec<Vec<f64>> = vec![Vec::new(); held.len()];
    for datum in datums.iter().filter(|datum| datum.defined) {
        ranked[panel_of(datum)].push(key(datum));
    }
    for panel in &mut ranked {
        panel.sort_by(f64::total_cmp);
        panel.dedup();
    }
    let rank = |datum: &Datum| ranked[panel_of(datum)].iter().position(|at| *at == key(datum)).expect("a defined datum's x is ranked");
    let picked = |datum: &Datum| (panel_of(datum), datum.series.to_string(), rank(datum));
    let (mut anchored, mut ends, mut turn_rank) = (std::collections::HashSet::new(), std::collections::HashSet::new(), std::collections::HashMap::new());
    for panel in 0..held.len() {
        let points: Vec<(String, usize, f64)> = datums.iter().filter(|datum| datum.defined && panel_of(datum) == panel).map(|datum| (datum.series.to_string(), rank(datum), value(datum))).collect();
        let picks = crate::value_labels::anchored_points(anchors, &points, reading);
        anchored.extend(picks.picked.into_iter().map(|(series, at)| (panel, series, at)));
        turn_rank.extend(picks.turn_rank.into_iter().map(|((series, at), rank)| ((panel, series, at), rank)));
        ends.extend(crate::value_labels::anchored_points(&[LabelAnchor::Last], &points, crate::value_labels::Reading::Line).picked.into_iter().map(|(series, at)| (panel, series, at)));
    }
    // A null row breaks its line, which stops and starts there: `last` names the point before each break and `first` the
    // point after, as they name the series' own ends. `datums` hold each series in x order.
    let (firsts, lasts) = (anchors.contains(&LabelAnchor::First), anchors.contains(&LabelAnchor::Last));
    for (at, gap) in datums.iter().enumerate().filter(|(_, datum)| !datum.defined) {
        let same = |datum: &&Datum| datum.series == gap.series && panel_of(datum) == panel_of(gap);
        let before = datums[..at].iter().rev().take_while(same).find(|datum| datum.defined).filter(|_| lasts);
        let after = datums[at + 1..].iter().take_while(same).find(|datum| datum.defined).filter(|_| firsts);
        anchored.extend(before.into_iter().chain(after).map(picked));
    }
    let (format, run) = if reads_ends {
        let end_values: Vec<f64> = datums.iter().filter(|datum| datum.defined && ends.contains(&picked(datum))).map(value).collect();
        (axis_format.end_values(&end_values, p.y_ladder.labels_visible() != Some(&Engine::Value(false)))?, None)
    } else {
        label_format(context, base.format.as_ref(), axis_format, p, painted, run)?
    };
    for (index, datum) in in_row_order {
        // A rail prints each series' last value, so its label is not drawn twice.
        if !anchors.is_empty() && (!anchored.contains(&picked(datum)) || (railed && ends.contains(&picked(datum)))) {
            continue;
        }
        let row = &rows[datum.row.0];
        let text = match &base.field {
            Some(field) => crate::value_labels::field_text(row.get(field), field, field_is_text, |number| format.own_letters().paint_label(locale, number).map_err(String::from)).map_err(Diagnostic::refused)?,
            None => Some(format.paint_label(locale, value(datum))?),
        };
        let digits = if field_is_text { None } else { text.as_deref().and_then(crate::formats::DigitRun::of) };
        sites.push(bound::LineLabelSite { panel: panel_of(datum), datum: local[index], text, digits, value: value(datum), turn: turn_rank.get(&picked(datum)).copied().filter(|_| cartesian::rests_as_hovered(&placed.style.charts, page_runtime) || placed.authored("line_labels")) });
    }
    let face = label_face(labels, placed)?;
    // A labeled point on a dense line gets a dot: wherever there is room for its label there is room for one.
    let dense_dots = dots_every && base.visible == Engine::Value(LabelVisible::All) && width != Some(0.0) && point_size.is_none();
    Ok(bound::LineLabels {
        position: match &labels.position {
            Engine::Value(position) => position.as_str().to_string(),
            Engine::Rule(_) => "top".to_string(),
        },
        dx: match &base.dx { Engine::Value(pixels) => Some(f64::from(*pixels)), Engine::Rule(_) => None },
        dy: match &base.dy { Engine::Value(pixels) => Some(f64::from(*pixels)), Engine::Rule(_) => None },
        auto: labels_unplaced(labels),
        asked: placed.asks_labels,
        names: base.field.is_some(),
        right: false,
        family: face.family,
        features: face.features,
        size: face.size,
        series_ink: matches!(face.ink, bound::LabelInk::Series),
        color: match face.ink {
            bound::LabelInk::Fixed(color) => Some(color),
            bound::LabelInk::Neutral | bound::LabelInk::Series => None,
        },
        neutral: placed.label_ink()?,
        weight: face.weight,
        slant: face.slant,
        anchored_only: if dense_dots {
            Some(sites.iter().map(|site| (site.panel, site.datum)).collect())
        } else {
            (!anchors.is_empty() && width != Some(0.0) && point_size.is_none_or(|size| size == 0.0)).then(|| datums.iter().enumerate().filter(|(_, datum)| datum.defined && anchored.contains(&picked(datum))).map(|(index, datum)| (panel_of(datum), local[index])).collect())
        },
        dense_only: dense_dots,
        sites,
        run,
    })
}

/// A zero stack's `total_label` as its edge's labels: the sum of every series at each picked x, printed over the stack's
/// top on the datum that stands there. A panel is its own chart: `visible: true` picks its every x; anchors pick its first,
/// its last and its lowest or highest total, of which a tie keeps its earliest (`tied_spread`). The labels never move or drop.
#[allow(clippy::too_many_arguments)]
fn total_labels(total: &AreaTotalLabelStyle, placed: &Placed<'_>, p: &Prelude<'_>, datums: &[Datum], piled: &Piled, row_panel: &[usize], axis_format: &ResolvedFormat, locale: &crate::formats::locale::NumberLocale) -> Result<bound::LineLabels, Diagnostic> {
    let totals: Vec<f64> = (0..piled.leads.len()).map(|column| piled.stack.total(column)).collect();
    let mut tops: Vec<Option<usize>> = vec![None; totals.len()];
    let mut local = vec![0; datums.len()];
    let mut held = vec![0; piled.panels.len()];
    for (index, datum) in datums.iter().enumerate() {
        local[index] = held[row_panel[datum.row.0]];
        held[row_panel[datum.row.0]] += 1;
        let top = &mut tops[piled.columns[datum.row.0]];
        if top.is_none_or(|held| datums[held].y1 < datum.y1) {
            *top = Some(index);
        }
    }
    let (format, _) = label_format(placed.context, total.format.as_ref(), axis_format, p, &totals, false)?;
    let mut sites = Vec::new();
    for (panel, columns) in piled.panels.iter().enumerate().filter(|(_, columns)| !columns.is_empty()) {
        let (first, last) = (columns.start, columns.end - 1);
        let picked: Vec<usize> = match &total.visible {
            Engine::Value(LabelVisible::Anchors(anchors)) => {
                let marks: Vec<(usize, f64)> = columns.clone().map(|column| (column, totals[column])).collect();
                let ends: Vec<usize> = anchors.iter().filter_map(|anchor| match anchor {
                    LabelAnchor::First => Some(first),
                    LabelAnchor::Last => Some(last),
                    LabelAnchor::Min | LabelAnchor::Max | LabelAnchor::Turns => None,
                }).collect();
                let lows = crate::value_labels::tied_spread(&marks, marks.iter().map(|m| m.1).fold(f64::INFINITY, f64::min), &ends);
                let highs = crate::value_labels::tied_spread(&marks, marks.iter().map(|m| m.1).fold(f64::NEG_INFINITY, f64::max), &ends);
                let turns: Vec<usize> = crate::value_labels::turns(&marks).into_iter().map(|turn| turn.0).collect();
                columns
                    .clone()
                    .filter(|&column| {
                        anchors.iter().any(|anchor| match anchor {
                            LabelAnchor::First => column == first,
                            LabelAnchor::Last => column == last,
                            LabelAnchor::Min => lows.contains(&column),
                            LabelAnchor::Max => highs.contains(&column),
                            LabelAnchor::Turns => turns.contains(&column),
                        })
                    })
                    .collect()
            }
            _ => columns.clone().collect(),
        };
        for column in picked {
            let Some(datum) = tops[column] else { continue };
            let text = format.paint_label(locale, totals[column])?;
            sites.push(bound::LineLabelSite { panel, datum: local[datum], digits: crate::formats::DigitRun::of(&text), text: Some(text), value: totals[column], turn: None });
        }
    }
    let font = &placed.style.charts.area.marks.area.total_label.font;
    let offset = |pixels: &Engine<i32, Auto>| match pixels {
        Engine::Value(pixels) => Some(f64::from(*pixels)),
        Engine::Rule(_) => None,
    };
    Ok(bound::LineLabels {
        position: "top".to_string(),
        dx: offset(&total.dx),
        dy: offset(&total.dy),
        auto: false,
        asked: false,
        names: false,
        right: false,
        family: font.family.as_ref().to_string(),
        features: font.features.iter().map(|tag| tag.as_ref().to_string()).collect(),
        size: font.size,
        color: Some(font.color.as_str().to_string()),
        neutral: placed.label_ink()?,
        series_ink: false,
        weight: Some(font.weight.clone()),
        slant: Some(font.style),
        sites,
        run: None,
        anchored_only: None,
        dense_only: false,
    })
}

/// A layer's value labels (`layers.rs`: `LayerLabelStyle`, `layer_value_labels`), the one law for every family's layers: the
/// layer inherits the chart's labels and prints one caption per valued datum, each the value in the labels' own format
/// (voted over the layer's own values), else `layer_format`: the layer's own format, else its axis's, as a main mark's value
/// labels fall back on theirs; in the house register, or `labels.field`'s cell. A layer takes no anchors. `row_panel` is the
/// panel each row of a layer that draws its chart's rows is in; `None` is a layer that draws all its datums in every one of
/// the `panel_count` panels. `aria` describes a datum, where tooltips are on.
#[allow(clippy::too_many_arguments)]
pub(crate) fn layer_labels(labels: &PointLabelsStyle, placed: &Placed<'_>, p: &Prelude<'_>, (locale, layer_format): (&crate::formats::locale::NumberLocale, &crate::formats::ResolvedFormat), rows: &[serde_json::Map<String, Value>], datums: &[Datum], (row_panel, panel_count): (Option<&[usize]>, usize), aria: impl Fn(&Datum, &serde_json::Map<String, Value>) -> Result<Option<String>, Diagnostic>, layer: layers::Layer<'_>, constant: bool) -> Result<Option<bound::LayerLabels>, Diagnostic> {
    let reading = crate::value_labels::layer_reading(layer);
    let context = placed.context;
    let base = &labels.base;
    // `labels.visible` anchors pick the layer's valued rows along x in each series (`LayerLabelStyle::printed`): the first, the last,
    // the least or the greatest. `printed[i]` is whether datum `i` prints.
    let printed: Option<Vec<bool>> = match &base.visible {
        Engine::Value(LabelVisible::Anchors(anchors)) if !anchors.is_empty() => {
            // A panel is its own chart: its datums rank on the drawn x and answer to the anchors apart (`panel_layer_rows`).
            let panel_of = |datum: &Datum| row_panel.map_or(0, |of_row| of_row[datum.row.0]);
            let at = |datum: &Datum| match &datum.x {
                Pos::Band(slot) => *slot as f64,
                Pos::Time(instant) => instant.pos,
                Pos::Num(number) | Pos::Span(number, _) => *number,
            };
            let mut xs: Vec<Vec<f64>> = vec![Vec::new(); row_panel.map_or(1, |of_row| of_row.iter().max().map_or(1, |last| last + 1))];
            for datum in datums.iter().filter(|datum| datum.defined) {
                xs[panel_of(datum)].push(at(datum));
            }
            for panel in &mut xs {
                panel.sort_by(f64::total_cmp);
                panel.dedup();
            }
            let key = |datum: &Datum| (panel_of(datum), datum.series.to_string(), xs[panel_of(datum)].binary_search_by(|probe| probe.total_cmp(&at(datum))).expect("an x is among the xs"));
            let mut picked = std::collections::HashSet::new();
            for panel in 0..xs.len() {
                let points: Vec<(String, usize, f64)> = datums.iter().filter(|datum| datum.defined && panel_of(datum) == panel).map(|datum| { let (_, series, rank) = key(datum); (series, rank, datum.y1) }).collect();
                picked.extend(crate::value_labels::anchored_points(anchors, &points, reading).picked.into_iter().map(|(series, at)| (panel, series, at)));
            }
            Some(datums.iter().map(|datum| datum.defined && picked.contains(&key(datum))).collect())
        }
        _ => None,
    };
    let painted: Vec<f64> = datums.iter().filter(|datum| datum.defined).map(|datum| datum.y1).collect();
    let format = base
        .format
        .as_ref()
        .map(|authored| {
            let authored = authored_over(&[Tri::Value(authored)]).expect("a set `format:` reads as a format");
            column_format(FormatKind::Number, Tiers { own: Some(&authored), ..Tiers::default() }, p.formats(context), None, Some(Notation::Narrative), &painted)
        })
        .transpose()?;
    let labeled = layer_format.with_register(Notation::Narrative);
    let paint = |value: f64| format.as_ref().unwrap_or(&labeled).paint_label(locale, value).map_err(String::from);
    let field_is_text = base.field.as_ref().is_some_and(|field| crate::value_labels::field_is_text(rows, field));
    let mut held = vec![0; panel_count];
    let mut sites = Vec::new();
    for (index, datum) in datums.iter().enumerate() {
        let panels = match row_panel {
            Some(of_row) => of_row[datum.row.0]..=of_row[datum.row.0],
            None => 0..=panel_count - 1,
        };
        let (text, described) = if datum.defined {
            let row = &rows[datum.row.0];
            let text = match &base.field {
                Some(field) => crate::value_labels::field_text(row.get(field), field, field_is_text, |number| format.as_ref().unwrap_or(&labeled).own_letters().paint_label(locale, number).map_err(String::from)).map_err(Diagnostic::refused)?.unwrap_or_default(),
                None => paint(datum.y1)?,
            };
            (text, aria(datum, row)?)
        } else {
            (String::new(), None)
        };
        let digits = if field_is_text { None } else { crate::formats::DigitRun::of(&text) };
        for panel in panels {
            if datum.defined && printed.as_ref().is_none_or(|printed| printed[index]) {
                sites.push(bound::LayerLabelSite { panel, datum: held[panel], x: None, text: text.clone(), digits, aria: described.clone() });
            }
            held[panel] += 1;
        }
    }
    // Constant-only labels name a line whose every caption prints one text, and are no labels for any other line.
    if constant && (sites.is_empty() || sites.iter().any(|site| site.text.is_empty() || site.text != sites[0].text)) {
        return Ok(None);
    }
    let face = label_face(labels, placed)?;
    // A line over another mark prints in its own color, which ties each value to it, unless the author set the ink.
    let tied = matches!(layer, layers::Layer::Line(_) | layers::Layer::Area(_)) && !placed.inks_labels && !crate::value_labels::layer_inks(layer);
    Ok(Some(bound::LayerLabels {
        position: match &labels.position {
            Engine::Value(position) => position.as_str().to_string(),
            Engine::Rule(_) => "top".to_string(),
        },
        dx: match &base.dx { Engine::Value(pixels) => Some(f64::from(*pixels)), Engine::Rule(_) => None },
        dy: match &base.dy { Engine::Value(pixels) => Some(f64::from(*pixels)), Engine::Rule(_) => None },
        family: face.family,
        features: face.features,
        size: face.size,
        untied: tied.then(|| face.ink.clone()),
        ink: if tied { bound::LabelInk::Series } else { face.ink },
        neutral: placed.label_ink()?,
        board_ink: placed.ink().map(str::to_string),
        weight: face.weight,
        slant: face.slant,
        sites,
        asked: (placed.asks_labels || crate::value_labels::layer_asks(layer)) && !constant,
        constant,
        dot: match placed.style.charts.scatter.marks.point.point.size {
            Engine::Value(size) => size,
            Engine::Rule(_) => bound::AUTO_POINT_MAX_AREA,
        },
        halo: placed.style.charts.scatter.marks.point.halo,
    }))
}

/// The panel each row of the dataset is drawn in.
fn row_panels_of(panels: &[facets::Panel], rows: usize) -> Vec<usize> {
    let mut panel_of = vec![0; rows];
    for (panel, held) in panels.iter().enumerate() {
        for &row in &held.rows {
            panel_of[row] = panel;
        }
    }
    panel_of
}

/// Whether nothing positions the labels (no position, `dx` or `dy`): they start at `top` and may step to a clearer spot.
pub(crate) fn labels_unplaced(labels: &PointLabelsStyle) -> bool {
    matches!((&labels.position, &labels.base.dx, &labels.base.dy), (Engine::Rule(_), Engine::Rule(_), Engine::Rule(_)))
}

/// The value labels a line draws: `marks.line.labels` where they are visible, else `marks.point.labels`.
pub(crate) fn drawn_labels<'a>(line: &'a PointLabelsStyle, point: &'a PointLabelsStyle) -> Option<&'a PointLabelsStyle> {
    [line, point].into_iter().find(|labels| labels_drawn(&labels.base.visible))
}

/// Where a line's or area's direct names go (`direct_placement`): `names_on_chart` is whether the chart names its series on
/// the chart at all (an endpoint rail, here), `blocker` why its plot cannot hold them (`multiples:` or a connect, or an
/// unstacked area). Beside the plot unless the author put them inside it or left `auto` where the plot can hold them. An authored
/// `overlay` a blocker refuses is the engine's `ERR-DIRECT-OVERLAY-UNSUPPORTED`, naming the blocker.
pub(crate) fn direct_placement(chart_id: &str, position: &Engine<DirectPosition, Auto>, names_on_chart: bool, blocker: Option<&str>) -> Result<bound::DirectPlacement, Diagnostic> {
    Ok(match (position, blocker) {
        (Engine::Value(DirectPosition::End), _) => bound::DirectPlacement::End,
        _ if !names_on_chart => bound::DirectPlacement::End,
        (Engine::Value(DirectPosition::Overlay), Some(reason)) => return Err(diag::err_direct_overlay_unsupported(chart_id, reason)),
        (_, Some(_)) => bound::DirectPlacement::End,
        (Engine::Value(DirectPosition::Overlay), None) => bound::DirectPlacement::Overlay,
        (Engine::Rule(_), None) => bound::DirectPlacement::Auto,
    })
}

/// The value labels a chart's direct names inside the plot add: where the author asked for none, `marks.line.labels` shows the last
/// value of each series beside its name (`line.py`: the attempt's `visible: "last"`).
pub(crate) fn attempt_labels(line: &PointLabelsStyle, point: &PointLabelsStyle) -> Option<PointLabelsStyle> {
    drawn_labels(line, point).is_none().then(|| {
        let mut labels = line.clone();
        labels.base.visible = Engine::Value(LabelVisible::Anchors(vec![LabelAnchor::Last]));
        labels
    })
}

/// The value labels a `type: line` layer draws: the board's line marks under it (`layer_line_marks`) decide as they do a chart's.
/// Where they draw none, the line's labels print a constant line's value once: `true` beside them (`layer_labels`' `constant`).
pub(crate) fn layer_drawn_labels(placed: &Placed<'_>, layer: &board_model::chart::layer::LineLayer) -> Result<(Option<PointLabelsStyle>, bool), Diagnostic> {
    let marks = layer_line_marks(placed, layer)?;
    if let Some(labels) = drawn_labels(&marks.line.labels, &marks.point.labels) {
        return Ok((Some(labels.clone()), false));
    }
    let mut labels = marks.line.labels.clone();
    labels.base.visible = Engine::Value(LabelVisible::All);
    Ok((Some(labels), true))
}

/// `style` with its points drawn as `marks.point` authors them; each `auto` leaf is left to the density and the series. An authored
/// `shape` is not read: the key draws every point a circle.
pub(crate) fn pointed(style: LineStyle, point: &PointMarkStyle) -> Result<LineStyle, Diagnostic> {
    Ok(LineStyle {
        point_size: authored_point_size(&point.size),
        point_color: authored_point_color(point),
        ring: point_ring(point)?,
        point_opacity: (point.opacity != 1.0).then_some(point.opacity),
        point_stroke_width: match point.stroke_width {
            Engine::Rule(_) => None,
            Engine::Value(width) => Some(width),
        },
        ..style
    })
}

/// The authored `marks.point.size` (the point's area in square pixels, 0 drawing none); `auto` leaves it to the density.
fn authored_point_size(size: &Engine<f64, Auto>) -> Option<f64> {
    match size {
        Engine::Rule(_) => None,
        Engine::Value(size) => Some(*size),
    }
}

/// A point's authored `marks.point.color`; none wears the series' color.
fn authored_point_color(point: &PointMarkStyle) -> Option<String> {
    match &point.color {
        Engine::Rule(_) => None,
        Engine::Value(color) => Some(color.as_str().to_string()),
    }
}

/// A hollow point's interior (`filled: false`); none fills itself.
fn point_ring(point: &PointMarkStyle) -> Result<Option<String>, Diagnostic> {
    if point.filled { Ok(None) } else { cartesian::point_interior(point.fill.as_ref()).map(Some) }
}

/// The curve a board names, as d3 draws it. A literal `step` is d3's `curveStep` here: a band x flips it to
/// `StepAfter` over doubled rows once the x is read (`band_step_of`).
pub(crate) fn shape_curve(curve: Curve) -> d3rs::shape::Curve {
    match curve {
        Curve::Linear => d3rs::shape::Curve::Linear,
        Curve::Monotone => d3rs::shape::Curve::MonotoneX,
        Curve::Natural => d3rs::shape::Curve::Natural,
        Curve::Basis => d3rs::shape::Curve::Basis,
        Curve::Cardinal => d3rs::shape::Curve::Cardinal,
        Curve::Step => d3rs::shape::Curve::Step,
        Curve::StepBefore => d3rs::shape::Curve::StepBefore,
        Curve::StepAfter => d3rs::shape::Curve::StepAfter,
    }
}

/// A chart the engine's resolve refuses, as the card in its place: the chart's own failure, not the board's.
pub(crate) fn failure_card(id: &ChartId, diagnostic: Diagnostic) -> bound::Chart {
    let family = Err(Failure { chart: id.clone(), diagnostic, table: None });
    bound::Chart { title: None, subtitle: None, frame: None, family }
}

/// A stroke color as the line draws it: `auto` is the series' own, any other color as authored (normalize settles
/// `theme.background` into the canvas).
pub(crate) fn ink_of(color: &Engine<Color, Auto>) -> EdgeInk {
    match color {
        Engine::Rule(_) => EdgeInk::Series,
        Engine::Value(color) => EdgeInk::Fixed(color.as_str().to_string()),
    }
}

/// An authored dash list.
pub(crate) fn dashes_of(stroke: &StrokeStyle) -> Option<Vec<f64>> {
    stroke.dasharray.as_ref().map(|raw| crate::dash::held(raw.as_str()))
}

/// The line mark's stroke leaves, for the line family and a bar's line layer alike.
/// An absent cap or join is the mark's own default (`absent`); `auto` is the theme's to resolve, which this
/// does not. The width is `None` when it is the adaptive one.
pub(crate) fn read_stroke(stroke: &StrokeStyle, curve: d3rs::shape::Curve, halo_pad: f64, absent: (LineCap, LineJoin)) -> Result<LineStyle, Diagnostic> {
    // Zero is the engine's "no stroke" sentinel: `lines` draws no halo and no point companions for it.
    let width = match stroke.width {
        Engine::Rule(_) => None,
        Engine::Value(width) => Some(width.get()),
    };
    let cap = match stroke.cap {
        None => absent.0,
        Some(Engine::Value(cap)) => cap,
        Some(Engine::Rule(_)) => return Err(diag::err_internal("an `auto` stroke cap survives the cascade, which reads it as unset")),
    };
    let join = match stroke.join {
        None => absent.1,
        Some(Engine::Value(join)) => join,
        Some(Engine::Rule(_)) => return Err(diag::err_internal("an `auto` stroke join survives the cascade, which reads it as unset")),
    };
    Ok(LineStyle { halo_pad, curve, width, dash: bound::Dash::authored(dashes_of(stroke)), point_size: None, unfit_dash: None, cap, join, connect: false, x_padding: 0.0, ink: EdgeInk::Series, point_color: None, ring: None, point_opacity: None, point_stroke_width: None, labels: None, clip: false, cut: None, link_open: LinkOpen::Page, patches: Default::default(), point_ceiling: None, band_step: None, fill_between: None })
}

/// The board's line marks under a `type: line` layer (`_layers.py`: the layer merges the line family's
/// marks): the curve, stroke color, width, cap, join and dash (which its legend swatch draws, `LegendSymbol::Dash`), and the points' own
/// color and hollow ring. A layer has no halo, and a point follows the base's density (`Metrics::of_layer`) unless the layer authors a `marks.point.size`. An absent cap or join is the SVG's own.
pub(crate) fn layer_style(placed: &Placed<'_>, layer: &board_model::chart::layer::LineLayer, band: bool) -> Result<LineStyle, Diagnostic> {
    let marks = layer_line_marks(placed, layer)?;
    let stroke = &marks.line.stroke;
    // A step layer over a band x rides its bands (`step_band.apply_step_band`); over any other x it is d3's own step.
    let step = band && marks.line.curve == Curve::Step;
    let band_step = step.then(|| {
        // `connect: false` makes each row a plateau of its own, inset by `disconnected_width`; its cap is `disconnected_cap`
        // (`resolve_stroke_cap`), else the layer's own, butt when unset.
        let disconnected = matches!(marks.line.connect, Engine::Value(false));
        let cap = match (&stroke.cap, disconnected) {
            (_, true) => marks.line.disconnected_cap,
            (Some(Engine::Value(cap)), false) => *cap,
            _ => LineCap::Butt,
        };
        bound::BandStep { dated: false, disconnected, share: if disconnected { marks.line.disconnected_width } else { 1.0 }, cap }
    });
    let curve = shape_curve(marks.line.curve);
    // The engine fits a disconnected step's dash to each plateau, which fails for a list it cannot compile.
    if let (Some(raw), true) = (stroke.dasharray.as_ref().map(|raw| raw.as_str()), band_step.is_some_and(|step| step.disconnected)) {
        crate::dash::parse("layer", raw, true).map_err(unsupported)?;
    }
    pointed(LineStyle { ink: ink_of(&stroke.color), band_step, ..read_stroke(stroke, curve, 0.0, (LineCap::Butt, LineJoin::Miter))? }, &marks.point)
}

/// The line mark's leaves (`line/layout.rs`: the curve, `stroke.width`, `cap`,
/// `join` and `dasharray`, and `halo_pad`), and its points' (`pointed`). A `connect:` column (`ordered`) never breaks a path at a gap, as `marks.line.connect` does not. What the engine reads and the bind does not model
/// refuses by name.
/// The area fill's opacity, which a fill between series takes when none is authored.
const FILL_BETWEEN_OPACITY: f64 = 0.16;

/// `style.fill_between` as layout paints it: absent color is neutral.
fn fill_between(style: Option<&board_model::style::line::FillBetweenStyle>) -> Option<bound::FillBetween> {
    use board_model::primitives::{FillBetweenColor, FillBetweenInk};
    style.map(|style| bound::FillBetween {
        ink: match &style.color {
            None | Some(FillBetweenColor::Ink(FillBetweenInk::Neutral)) => bound::FillBetweenInk::Neutral,
            Some(FillBetweenColor::Ink(FillBetweenInk::Series)) => bound::FillBetweenInk::Series,
            Some(FillBetweenColor::One(color)) => bound::FillBetweenInk::One(color.as_str().to_string()),
            Some(FillBetweenColor::Two(first, second)) => bound::FillBetweenInk::Two(first.as_str().to_string(), second.as_str().to_string()),
        },
        opacity: style.opacity.map_or(FILL_BETWEEN_OPACITY, |opacity| opacity.get()),
    })
}

pub(crate) fn line_style(marks: &LineChartMarksStyle, ordered: bool) -> Result<LineStyle, Diagnostic> {
    let line = &marks.line;
    // An `auto` cap or join is the line's own round one: the theme sets none that differs, and the renderer reads an unset leaf as round.
    let stroke = StrokeStyle { cap: line.stroke.cap.clone().filter(|cap| !matches!(cap, Engine::Rule(_))), join: line.stroke.join.clone().filter(|join| !matches!(join, Engine::Rule(_))), ..line.stroke.clone() };
    // The engine fits a disconnected step's dash to each plateau, which fails for a list it cannot compile; whether the x bands is known later.
    let unfit_dash = match (&line.connect, stroke.dasharray.as_ref().map(|raw| raw.as_str())) {
        (Engine::Value(false), Some(raw)) => crate::dash::parse("line", raw, true).err(),
        _ => None,
    };
    pointed(LineStyle { connect: ordered || matches!(line.connect, Engine::Value(true)), band_step: matches!(line.connect, Engine::Value(false)).then_some(bound::BandStep { dated: false, disconnected: true, share: line.disconnected_width, cap: line.disconnected_cap }), unfit_dash, ..read_stroke(&stroke, shape_curve(line.curve), line.halo_pad, (LineCap::Round, LineJoin::Round))? }, &marks.point)
}

/// Whether an overlapping area is one band over its layers: no `color:`, `pattern:` or several `y:` columns splits it, and no
/// pile stacks it. A theme that binds `palettes.fill_category` paints such a band the ladder's lightest rung (`hollowed`).
pub(crate) fn lone_band(fields: &CartesianChartFields, pattern_field: Option<&str>, layered: bool, piled: bool) -> bool {
    layered && !piled && series_color(fields, pattern_field).is_none() && !wide_series(&fields.y)
}

/// The field that splits a chart's series: its `color:`, else (`pattern_series`) its `pattern:` where that names neither axis, so the
/// pattern alone splits the series.
pub(crate) fn series_color<'a>(fields: &'a CartesianChartFields, pattern_field: Option<&'a str>) -> Option<&'a str> {
    crate::pattern::series_field(pattern_field, fields.color.as_ref().map(ColorColumn::as_str), &drawn_axes(fields))
}

/// The columns a chart draws on its axes.
fn drawn_axes(fields: &CartesianChartFields) -> Vec<&str> {
    fields
        .x
        .iter()
        .map(|x| x.as_str())
        .chain(match &fields.y {
            Some(Columns::One(y)) => vec![y.as_str()],
            Some(Columns::Many(ys)) => ys.iter().map(|y| y.as_str()).collect(),
            None => Vec::new(),
        })
        .collect()
}

/// `marks.line.connect` when authored as a literal: `Some(true)` joins every point, `Some(false)` breaks each plateau.
fn joined_of(marks: &LineChartMarksStyle) -> Option<bool> {
    match marks.line.connect {
        Engine::Value(connect) => Some(connect),
        _ => None,
    }
}

/// The `connect:` column the engine refuses before it draws: alone, on a number x, in every row and never null.
fn check_connect(chart: &str, column: &str, x_field: &str, x_type: ChannelType, grouped: bool, rows: &[serde_json::Map<String, Value>]) -> Result<(), Diagnostic> {
    if grouped {
        return Err(diag::err_line_connect_alone(chart));
    }
    if x_type != ChannelType::Quantitative {
        return Err(diag::err_line_connect_needs_numeric_x(chart, x_field));
    }
    for (index, row) in rows.iter().enumerate() {
        let Some(cell) = row.get(column) else {
            let mut available: Vec<&String> = row.keys().collect();
            available.sort();
            return Err(diag::err_line_connect_column_not_found(chart, column, serde_json::json!(available)));
        };
        if cell.is_null() {
            return Err(diag::err_line_connect_null(chart, column, index + 1));
        }
    }
    Ok(())
}

/// The first measure that is not a number, with the swapped-axes hint on a numeric x.
fn non_numeric_y(kind: Kind, public_id: &str, schema: &ColumnTypes, rows: &[serde_json::Map<String, serde_json::Value>], y_fields: &[&str], x_field: &str, x_type: ChannelType) -> Result<Option<Diagnostic>, Diagnostic> {
    for measure in y_fields {
        if !y_is_numeric(schema, rows, measure, public_id)? {
            let error = kind.y_not_numeric(public_id, measure);
            return Ok(Some(match x_type {
                ChannelType::Quantitative => error.with_hint(format!("Column {} looks numeric — did you mean to swap x and y?", py_str_repr(x_field))),
                _ => error,
            }));
        }
    }
    Ok(None)
}

/// The laws of a line chart over its rows; `None` when the query returned no rows, and the chart's error where it fails as a card.
pub fn lines(
    id: &ChartId,
    chart: &LineChart,
    board: &Board,
    run: &RunResult,
    placed: &Placed<'_>,
    scales: &[CategoryColorScale],
) -> Result<Option<Lines>, Diagnostic> {
    let rules = drawn_rules(&chart.style.conditional);
    match plotted(Kind::Line, id, &chart.cartesian, &chart.annotations, &layers::drawn_layers(&chart.layers), Mark::Lines(LineStyle { fill_between: fill_between(chart.style.fill_between.as_ref()), ..line_style(&chart.style.marks, chart.connect.is_some())? }), &chart.style.cartesian.support_table, None, None, { let labels = drawn_labels(&chart.style.marks.line.labels, &chart.style.marks.point.labels); (labels, labels) }, chart.connect.as_deref(), &chart.tooltip.tooltip, &rules, board, run, placed, scales, joined_of(&chart.style.marks), false, true)? {
        Plotted::Drawn(lines) => Ok(Some(*lines)),
        Plotted::NoData => Ok(None),
        Plotted::Failed(error) => Err(error),
    }
}

/// What [`plotted`] makes of a chart: its laws, none because the query returned no rows, or the chart's own error card.
pub(crate) enum Plotted {
    Drawn(Box<Lines>),
    NoData,
    Failed(Diagnostic),
}

/// The laws of a line or an area over its rows: `mark` is the layer's mark and `style` the line (or the
/// area's edge) it draws. `None` when the query returned no rows.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plotted(
    kind: Kind,
    id: &ChartId,
    fields: &CartesianChartFields,
    authored: &[Annotation],
    layers: &[Layer<'_>],
    mut mark: Mark,
    support_style: &SupportTableStyle,
    pile: Option<Pile>,
    pattern_field: Option<&str>,
    // The labels the base prints, and the chart's own, which dots of its measure inherit: the in-plot attempt's last values
    // stand beside the names and are the base's alone.
    (labels, own_labels): (Option<&PointLabelsStyle>, Option<&PointLabelsStyle>),
    connect: Option<&str>,
    tooltip: &[TooltipField],
    rules: &IndexMap<String, Vec<DrawnRule>>,
    board: &Board,
    run: &RunResult,
    placed: &Placed<'_>,
    scales: &[CategoryColorScale],
    joined: Option<bool>,
    rail_off: bool,
    // The view the board holds on the legend is applied: `false` binds the chart as it draws with no view (a held view's twin).
    viewing: bool,
) -> Result<Plotted, Diagnostic> {
    let context = placed.context;
    let family = kind.name();
    refuse_layers(fields, layers, placed)?;
    cartesian::refuse_multiples_support_table(fields, placed.public_id)?;
    let x_type = x_channel(id, fields, run, !layers.is_empty())?;
    // An authored `type: nominal` reads a number x as the categories it spells, in row order.
    let typed_numbers = if x_type == ChannelType::Quantitative { numbers_typed(fields, board, measures_of(fields).as_deref(), placed)? } else { None };
    let x_type = if typed_numbers.is_some() { ChannelType::Nominal } else { x_type };
    let authored_color = fields.color.as_ref().map(ColorColumn::as_str);
    let color_field = series_color(fields, pattern_field);
    // `ClickInteractivityFeature`: each datum's marks, value labels and support table cells link the template filled from its own row.
    let link = crate::links::chart_link(fields.shared.base.link.as_ref(), crate::tooltip::automatic_link(tooltip, &fields.shared.base, placed, board, run)?, board)?;
    if let Some((template, _)) = link {
        let encoded = crate::links::Encoded { x: true, y: true, color: authored_color.is_some(), theta: false };
        crate::links::require_encoded(template, encoded, placed.public_id)?;
    }
    let field_labels: HashMap<String, String> = fields.labels.field_labels.clone().into_iter().collect();
    let measures: Option<Vec<String>> = match &fields.y {
        Some(Columns::Many(measures)) => Some(measures.iter().map(|measure| measure.as_str().to_string()).collect()),
        _ => None,
    };
    let wide = measures.as_deref().map(|measures| WideY { chart: placed.public_id, measures, field_labels: &field_labels, dimension: color_field });
    // An authored `scale.padding` replaces the edge pad of a continuous x and insets a point x's range; a band x reads it as a share no walk models.
    let padded = matches!(mark, Mark::Lines(_) | Mark::Areas(_)) && *curve_of(&mut mark)? != d3rs::shape::Curve::Step;
    // An authored `type: temporal` reads a text x as dates, and raises on a value that is none (`ERR-X-VALUE-NOT-A-DATE`).
    let forced = x_type == ChannelType::Nominal && forced_temporal(fields, board, wide.as_ref().map(|wide| wide.measures), placed)?;
    let x_type = if forced { ChannelType::Temporal } else { x_type };
    let p = match &wide {
        Some(wide) => Prelude::wide(fields, board, x_type, ChannelType::Quantitative, wide.measures, placed)?,
        None => Prelude::of(fields, board, x_type, ChannelType::Quantitative, placed)?,
    };
    if forced {
        let dataset = cartesian::dataset(id, fields, run)?;
        if let Err(error) = time::require_dates(context, placed.public_id, dataset, p.x_field, "line", &p.x_ladder) {
            return Ok(Plotted::Failed(error));
        }
    }
    if padded {
        let padding = p.x_ladder.padding().unwrap_or(0.0);
        edge_style(&mut mark)?.x_padding = padding;
    }
    // A date column the x-type law reads as nominal (one value in ten or more is no date) draws as a text
    // x; its axis keeps the style the column's kind cascades (the engine's `axis_band` is a band column's).
    let x_type = match x_type {
        ChannelType::Temporal if law_reads_nominal(context, id, fields, run, family, &p)? && !nominal_dates(context, id, fields, run, family, &p)? => ChannelType::Nominal,
        _ => x_type,
    };
    let (x_field, y_field) = (p.x_field, p.y_field);
    // A bar layer, or a step layer, compiles the shared x as a band scale under the base's marks too (`layer_band_step`).
    let bar_layer = layers.iter().any(|layer| match layer {
        Layer::Bar(_) => true,
        Layer::Line(line) => layer_line_marks(placed, line).is_ok_and(|marks| marks.line.curve == Curve::Step),
        Layer::Area(area) => super::bar::layer_area_marks(placed, area).is_ok_and(|marks| matches!(marks.area.curve, Engine::Value(Curve::Step))),
        Layer::Scatter(_) => false,
    });
    let y_format = axis_format(&p.y_ladder, p.formats(context))?;
    let x_format = if x_type == ChannelType::Quantitative { cartesian::ladderless_x_format(&p.x_ladder, p.x_scale.is_log(), &axis_format(&p.x_ladder, p.formats(context))?, p.formats(context))? } else { ResolvedFormat::default() };
    let y_fields: Vec<&str> = measures.as_deref().map_or_else(|| vec![y_field], |measures| measures.iter().map(String::as_str).collect());
    let layer_ys: Vec<&str> = layers.iter().filter_map(|layer| layer.base().y.as_deref()).collect();
    let gradient = crate::channels::style_gradient(placed.chart, placed.own).is_some();
    // The engine raises these at resolve, from the authored `y:` alone, so a query that returned no rows raises them too.
    let own_palette = match kind {
        Kind::Line => &placed.own.charts.line.cartesian.painted.color.categorical,
        Kind::Area => &placed.own.charts.area.cartesian.painted.color.categorical,
    };
    let authored_palette = effective_palette(own_palette, |own| own.palette.as_ref(), p.style)?;
    let gray = crate::effective_gray(own_palette, |own| own.palette.as_ref(), p.style)?;
    let palette_len = authored_palette.len();
    // A scale whose highest slot the chart's own palette cannot seat is dropped.
    let seatable: Vec<CategoryColorScale> = scales.iter().filter(|scale| scale.slots.values().all(|slot| *slot < authored_palette.len())).cloned().collect();
    let scales = seatable.as_slice();
    let palette = authored_palette;
    let source = cartesian::dataset(id, fields, run)?;
    let chart_query = crate::hoisted(fields.shared.base.query.as_ref())?;
    let declared = layers.iter().map(|layer| layer_axis::declared(board, chart_query, *layer, p.formats(context))).collect::<Result<Vec<_>, _>>()?;
    let layer_ds = layers.iter().map(|layer| layers::layer_dataset(id, *layer, source, run)).collect::<Result<Vec<_>, _>>()?;
    // A chart whose base holds no value and whose layers hold none either has nothing to plot (`no_results::nothing_to_plot`).
    // A layer whose `y:` is a date or a boolean draws no point and spans no scale (its rail label stays).
    let layer_value = |key: &Key| match key {
        Key::Int(_) | Key::Num { .. } | Key::Null => value(key),
        _ => Ok(None),
    };
    let layers_hold_value = || -> Result<bool, Diagnostic> {
        for (layer_y, ds) in layer_ys.iter().zip(&layer_ds) {
            if decode(context, ds)?.keys(layer_y)?.iter().map(layer_value).collect::<Result<Vec<_>, _>>()?.iter().any(Option::is_some) {
                return Ok(true);
            }
        }
        Ok(false)
    };
    let layer_colors = layers
        .iter()
        .zip(&layer_ds)
        .map(|(layer, ds)| layers::color_ask(placed.style, ds, layer.base().color.as_ref().map(ColorColumn::as_str), placed.key_visible()? && layer.base().key))
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let layer_gradients = layers::gradient_legends(context, (board, chart_query, p.formats(context)), layers.iter().zip(&layer_colors).filter(|(layer, _)| layer.base().key).filter_map(|(layer, color)| Some((color, layer.base().color.as_ref()?.as_str(), *layer))))?;
    // A number `color:` on a plain line is a continuous scale, not a set of series: the chart draws one line in the scale's color for its
    // first datum under one legend of the scale (`use_numeric_color`).
    let numeric_color = match color_field {
        Some(field) if wide.is_none() => {
            match cartesian::numeric_color(field, source, decode(context, source)?.keys(field)?, scales, &palette, gradient)? {
                Some(rows) => {
                    let values: Vec<f64> = rows.iter().flatten().map(|(value, _)| *value).collect();
                    let extent = values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), value| (lo.min(*value), hi.max(*value)));
                    let scale = crate::color_scale::ContinuousColor::sequence(placed.style, extent.0, extent.1, placed.key_visible()?)?;
                    let format = p.key_format(context, board, field)?;
                    let by_row: Vec<Option<f64>> = rows.iter().map(|cell| cell.as_ref().map(|(value, _)| *value)).collect();
                    values.first().map(|first| {
                        let fill = scale.fill(*first);
                        (scale, fill, field, format, by_row)
                    })
                }
                None => None,
            }
        }
        _ => None,
    };
    let color_field = if numeric_color.is_some() { None } else { color_field };
    let wide_color = || wide::refuse_gradient_color(placed.public_id, family, authored_color, gradient);
    // The engine's rules read the query's own rows, before a list `y:` folds them; an area's errors name `line:` too.
    let resolve_rules = || {
        mark_conditional::resolve(
            "line",
            placed.public_id,
            rules,
            source,
            &placed.style.fonts,
            measures.as_deref().unwrap_or(&[]),
        )
        .map_err(|diagnostic| diagnostic.with_sink_param("chart_id", placed.public_id.into()))
    };
    if source.rows.is_empty() && layers.is_empty() {
        cartesian::refuse_scale(placed.public_id, p.y_scale, family, "y")?;
        p.reject_unfitted_open_domain()?;
        if let Some(wide) = &wide {
            wide_color()?;
            wide.check()?;
        }
        return Ok(match resolve_rules() {
            Ok(_) => Plotted::NoData,
            Err(failed) => Plotted::Failed(failed),
        });
    }
    // The engine names the first measure that is not a number.
    if let Some(error) = non_numeric_y(kind, placed.public_id, &source.schema, &source.rows, &y_fields, x_field, x_type)? {
        return Err(error);
    }
    if let Some(column) = connect {
        check_connect(placed.public_id, column, x_field, x_type, !layers.is_empty() || fields.multiples.is_some(), &source.rows)?;
    }
    // A ranged bar layer's span is held to the value axis it shares.
    let shared_y = (!layer_axis::pins_a_side(layers)).then_some(y_field);
    for (layer, ds) in layers.iter().zip(&layer_ds) {
        if let (Layer::Bar(bar), Some(y)) = (layer, layer.base().y.as_deref()) {
            if let Some(start) = &bar.y_start {
                match super::bar::check_span(placed.public_id, y, start.as_str(), shared_y, &ds.schema, &ds.rows) {
                    // A span error is the chart's own card; the text-as-numbers refusal is a refusal.
                    Err(error) if [codes::ERR_BAR_Y_NOT_NUMERIC.id, codes::ERR_BAR_Y_START_NULL.id, codes::ERR_BAR_Y_START_KIND.id].contains(&error.code) => return Ok(Plotted::Failed(error)),
                    other => {
                        other?;
                    }
                }
            }
        }
    }
    for (layer_y, ds) in layer_ys.iter().zip(&layer_ds) {
        if !y_is_numeric(&ds.schema, &ds.rows, layer_y, placed.public_id)? {
            // Text is the engine's `ERR-CHART-MEASURE-IS-TEXT` (the payload check); a date or boolean `y:` draws nothing.
            if let ColumnKind::Text { dated: false, date_like: false, .. } = field_kind(&ds.schema, &ds.rows, layer_y)? {
                return Ok(Plotted::Failed(diag::err_chart_measure_is_text(*layer_y).with_sink_param("source_path", format!("charts.{}", placed.public_id).into()).with_sink_param("chart_id", placed.public_id.into())));
            }
        }
    }
    let fold = wide.as_ref().map(|wide| wide_color().and_then(|()| wide::fold_wide(wide, &source.rows))).transpose()?;
    let rules = match resolve_rules() {
        Ok(rules) => rules,
        Err(failed) => return Ok(Plotted::Failed(failed)),
    };
    // The engine validates the rows as the author wrote them (`validate_preaggregated_data`): keyed by the authored
    // measures and dimension, never by the fold's synthetic fields.
    let key = checks::plot_key_fields(family, &source.schema, &source.rows, x_field, &y_fields, color_field)?;
    // The engine validates each panel's rows on their own (`validate_preaggregated_data` per panel). `connect:` draws
    // one vertex per row, so a shared x is a revisit, not a duplicate.
    if fields.multiples.is_none() && connect.is_none() {
        checks::duplicate_rows(placed.public_id, kind.title(), &key, &source.rows)?;
    }
    if x_type == ChannelType::Nominal {
        cartesian::check_text_axis_affix(&p.x_ladder, p.formats(context), placed.public_id, "axis_x")?;
    }
    cartesian::check_x(placed, &p, family, false, (color_field, None), measures.as_deref().unwrap_or(&[]), source)?;
    let host = crate::layer_checks::Host { family: if matches!(kind, Kind::Line) { crate::layer_checks::Family::Line } else { crate::layer_checks::Family::Area }, fields, horizontal: false, y_start: None };
    cartesian::with_x_facts(placed, &p, family, false, (color_field, None), measures.as_deref().unwrap_or(&[]), |facts| crate::layer_checks::layer_x(id, &host, layers, run, placed, facts))?;
    if p.x_scale.is_log() {
        crate::layer_checks::require_positive_layers(id, &host, layers, run, placed, Side::X, p.x_field)?;
    }
    let folded;
    // The fold's rows are the engine's (`unfold_wide_rows`): the series' raw key in the label field, the measure's
    // cell in the value field, each row with its source row's cell tags.
    let dataset = match &wide {
        Some(wide) => {
            // A line unfolds its rows in the measures' authored order (`line/bind.rs`); only the series' seats are sorted.
            folded = crate::wide::unfold_wide_dataset(source, wide.measures, wide.measures, wide.dimension).map_err(Diagnostic::refused)?;
            // Rows with no value in any measure are the engine's one quiet "No results" card (`nothing_to_plot`), unless a
            // layer holds a value to draw.
            if folded.rows.is_empty() && !layers_hold_value()? {
                return Ok(Plotted::NoData);
            }
            &folded
        }
        None => source,
    };
    let series_field = if fold.is_some() { Some(WIDE_LABEL_FIELD) } else { color_field };
    // A pile seats its series baseline first, which is the order they take palette slots in.
    let pile_order = pile
        .zip(series_field)
        .map(|(pile, field)| {
            let domain: Vec<String> = match &fold {
                Some(fold) => fold
                    .series
                    .iter()
                    .map(|series| series.key.clone())
                    .collect(),
                None => crate::rows::color_domain_of(&dataset.rows, field),
            };
            sorted_by_series_order(
                &domain,
                &dataset.rows,
                field,
                y_field,
                pile.order.map(SeriesOrder::as_str),
            )
            .map_err(diag::err_internal)
        })
        .transpose()?;
    cartesian::refuse_scale(placed.public_id, p.y_scale, family, "y")?;
    p.reject_unfitted_open_domain()?;
    // A facet composite keys its quarterly dates as they are.
    let rekeyed;
    let dataset = match fields.multiples {
        None if x_type == ChannelType::Temporal => match time::rekey_to_enclosing_buckets(context, dataset, x_field, kind.name(), &p.x_ladder, *curve_of(&mut mark)? == d3rs::shape::Curve::Step)? {
            Some(moved) => {
                rekeyed = moved;
                &rekeyed
            }
            None => dataset,
        },
        _ => dataset,
    };
    // The axis's `fill` writes the buckets no row holds, before the law reads the rows. The value axis's bounds are baked
    // over the rows as queried, so a filled zero never reaches its domain.
    let unfilled = dataset;
    let filled_rows;
    let dataset = match x_type {
        ChannelType::Temporal => match time::fill_calendar_buckets(context, dataset, x_field, kind.name(), &p.x_ladder, (&series_field.into_iter().collect::<Vec<_>>(), &time::panel_fields(fields.multiples.as_ref())), *curve_of(&mut mark)? == d3rs::shape::Curve::Step)? {
            Some(filled) => {
                filled_rows = filled;
                &filled_rows
            }
            None => dataset,
        },
        _ => dataset,
    };
    // A shared layer's values follow the source rows, which the fill rebuilt (an empty bucket's row, the rows in date order).
    // A step line's layers read the rebuilt rows (the empty bucket's row holds no value in any column, a layer's included).
    let step_filled = *curve_of(&mut mark)? == d3rs::shape::Curve::Step && wide.is_none();
    let rebuilt = !dataset.rows.ptr_eq(&unfilled.rows) && *dataset.rows != *unfilled.rows;
    let layer_ds: Vec<&Dataset> = layers.iter().zip(&layer_ds).map(|(layer, own)| if (step_filled || rebuilt) && layer.shares_rows(fields.shared.base.query.as_ref()) { dataset } else { *own }).collect();
    let literal_step = *curve_of(&mut mark)? == d3rs::shape::Curve::Step;
    let band = band_step_of(context, kind, &mut mark, x_type, dataset, &p, (wide.is_some(), fields.multiples.is_some()))?;
    if band.is_some() {
        if wide.is_some() {
            return Err(diag::err_band_step_multi_metric(if kind.is_line() { "Line" } else { "Area" }, placed.public_id));
        }
        if color_field.is_some() {
            return Err(diag::err_step_band_multi_series(placed.public_id));
        }
    }
    // `connect: false` breaks a plateau of its own only where a literal step bands the x.
    if let (None, Mark::Lines(style)) = (&band, &mut mark) {
        style.band_step = None;
    }
    let decoded = decode(context, dataset)?;
    let independent = fields.multiples.as_ref().is_some_and(|multiples| multiples.scale == MultiplesScale::Independent);
    let log_use = match kind {
        Kind::Line => LogUse::Other,
        Kind::Area => LogUse::Area {
            stack: pile.map_or("none", |pile| pile.mode.as_str()),
            independent,
            authored_domain: p.y_ladder.domain().is_some(),
        },
    };
    if fields.multiples.is_some() {
        // The engine raises these as the chart's own errors, ahead of anything this bind refuses.
        if independent && p.y_scale.is_log() && matches!(log_use, LogUse::Area { .. }) {
            domain::refuse_log(placed.public_id, log_use, cartesian::count(&p.y_ladder)?)?;
        }
        if let Some(error) = cartesian::centered_legend_error(placed, series_field.is_some())? {
            return Err(error);
        }
    }
    let mirror = facets::mirrors(placed.public_id, fields.multiples.as_ref(), p.y_ladder.mirror(), layers.is_empty() && wide.is_none())?;
    let partition = facets::partition_rows(fields.multiples.as_ref(), &decoded, dataset, mirror, facets::view_width(placed.style, if x_type == ChannelType::Nominal { facets::ViewScale::Discrete } else { facets::ViewScale::Continuous }))?;
    // A pile over an x that is a measure, not a dimension: no x repeats once per series, judged
    // on each panel's first 500 non-null cells, which the engine refuses on the first y that holds a value.
    if let (Some(Pile { mode: mode @ (StackMode::Center | StackMode::Normalize), .. }), ChannelType::Quantitative, Some(color)) = (pile, x_type, color_field) {
        let samples = |panel: &[usize], field: &str| -> Vec<String> { panel.iter().filter_map(|&row| dataset.rows[row].get(field)).filter(|cell| !cell.is_null()).take(500).map(Value::to_string).collect() };
        let distinct = |cells: &[String]| cells.iter().collect::<std::collections::HashSet<_>>().len();
        let measure_x = partition.panels.iter().any(|panel| {
            let (xs, colors) = (samples(&panel.rows, x_field), samples(&panel.rows, color));
            distinct(&colors) > 1 && distinct(&xs) as f64 / xs.len() as f64 > 0.5
        });
        if measure_x && y_fields.iter().any(|y| dataset.rows.iter().any(|row| row.get(*y).is_some_and(|cell| !cell.is_null()))) {
            let reason = format!("x column {} is numeric, and `style.stack: {}` needs x to be a repeatable dimension, not a continuous value.", py_str_repr(x_field), mode.as_str());
            return Err(diag::err_area_encoding_swapped(placed.public_id, reason).with_hint(format!("Column {} looks numeric — did you mean to swap x and y?", py_str_repr(x_field))));
        }
    }
    let mut panel_of = vec![0; dataset.rows.len()];
    for (panel, rows) in partition.panels.iter().enumerate() {
        for &row in &rows.rows {
            panel_of[row] = panel;
        }
    }
    if fields.multiples.is_some() {
        // The engine validates each panel's rows as authored: a wide fold's one row per measure is not a duplicate.
        let authored;
        let panels = if fold.is_some() {
            authored = facets::partition_rows(fields.multiples.as_ref(), &decode(context, source)?, source, mirror, facets::view_width(placed.style, if x_type == ChannelType::Nominal { facets::ViewScale::Discrete } else { facets::ViewScale::Continuous }))?;
            &authored
        } else {
            &partition
        };
        for rows in &panels.panels {
            let held: Vec<_> = rows.rows.iter().map(|&row| source.rows[row].clone()).collect();
            checks::duplicate_rows(placed.public_id, kind.title(), &key, &held)?;
        }
    }
    let (xs, ys) = (decoded.keys(x_field)?, decoded.keys(y_field)?);
    let export = bound::Export {
        y_axis: None,
        y_zero_unbaked: false,
        y_zero: None,
        y_axis_baked: bound::YBaked::Plane,
        line_mark_connect: joined,
        stacks_series: pile.is_some() && (color_field.is_some() || wide.is_some()),
        horizontal: false,
        panel_axes: facets::panel_axes(fields.multiples.as_ref(), &partition),
    };
    let temporal_law = if x_type == ChannelType::Temporal {
        Some(time::x_law(context, unfilled, x_field, kind.name(), &p.x_ladder, band.is_some())?)
    } else {
        None
    };
    // A plot with no `multiples:` draws its own mirror, the authored one, which compiles a text x as a band scale too.
    let authored_mirror = matches!(p.y_ladder.mirror(), Some(board_model::style::axis::AxisMirror::Verbatim | board_model::style::axis::AxisMirror::Relabel(_)));
    // A band step's base is drawn from rows the engine rewrites, so under a layer it carries no link; any other x keeps them.
    let base_linked = layers.is_empty() || band.is_none();
    let ordinal_date = if band.is_none() && x_type == ChannelType::Temporal { ordinal_date_of(context, kind, dataset, &p, fields.multiples.is_some())? } else { None };
    // A step over categories draws its doubled rows in query order (`apply_step_band` never reorders); a `sort:` seats the bands only.
    let queried_order = matches!(band, Some(Band::Text));
    let dated_band = ordinal_date.is_some() || matches!(band, Some(Band::Dated(_)));
    let x = match (x_type, band) {
        (ChannelType::Temporal, Some(Band::Dated(bucketed))) => dated_x(context, kind, id.as_str(), &p, xs, bucketed, Some(p.x_ladder.padding().unwrap_or(0.0)))?,
        (ChannelType::Temporal, Some(Band::Text)) => {
            // The bands are the dates as written; each hover is headed by the date it parses to (no grain names it).
            let cells = x_cells(xs)?;
            let texts = cells.iter().map(|cell| Key::Text(cell.as_deref().unwrap_or_default().to_string())).collect::<Vec<_>>();
            let mut reader = TimeAxis::new(context.clone(), TimeGrain::default(), HashMap::new());
            for text in cells.iter().flatten() {
                reader.add(text).map_err(|unreadable| unreadable.diagnostic(id.as_str(), x_field, kind.name()))?;
            }
            let header = cells
                .iter()
                .map(|cell| match cell.as_deref().and_then(|text| reader.get(text)) {
                    Some(instant) => crate::temporal::tooltip_header_date(context, instant.date, None).map_err(diag::err_internal),
                    None => Ok(String::new()),
                })
                .collect::<Result<_, _>>()?;
            PlacedX { header, ..text_x(x_field, &dataset.rows, &texts, Some(p.x_ladder.padding().unwrap_or(0.0)), (false, p.x_ladder.padding().unwrap_or(0.0)), fields.sort.as_ref().map(ChartSort::from))? }
        }
        (ChannelType::Temporal, _) if ordinal_date.is_some() => dated_x(context, kind, id.as_str(), &p, xs, ordinal_date.expect("checked"), None)?,
        (ChannelType::Temporal, _) => {
            let law = temporal_law.expect("a temporal x read its law");
            if law.0.vl_type == VegaType::Ordinal {
                raw_date_x(context, kind, id, (dataset, &law), &p, xs, fields.sort.as_ref().map(ChartSort::from))?
            } else {
                time_x(context, kind.name(), id, (dataset, &law), &p, xs)?
            }
        }
        (ChannelType::Nominal, band) => {
            let text = text_x(x_field, &dataset.rows, xs, band.is_some().then(|| p.x_ladder.padding().unwrap_or(0.0)), (mirror || authored_mirror || bar_layer, p.x_ladder.padding().unwrap_or(0.0)), fields.sort.as_ref().map(ChartSort::from))?;
            match (typed_numbers, &text.scale) {
                (Some("ordinal"), ScaleKind::Point { as_band: false, .. }) => number_x(kind.name(), &p, placed, xs, xs.len(), &[], Some(&text.order))?,
                _ => text,
            }
        }
        (ChannelType::Quantitative, _) => number_x(kind.name(), &p, placed, xs, xs.len(), &[], None)?,
    };
    let x = match fields.sort.as_ref() {
        Some(sort) if dated_band => sorted_dated(x, &dataset.rows, &ChartSort::from(sort))?,
        _ => x,
    };
    // The x a date column lands on decides what its padding means: a time or number scale insets its edge pad, a point scale its range; any other keeps the walk's refusal.
    let mut x = x;
    let padding = p.x_ladder.padding().filter(|padding| *padding != 0.0);
    if let (true, Some(padding), ScaleKind::Point { as_band: false, inset, .. }) = (padded, padding, &mut x.scale) {
        *inset = padding;
    }
    let (x, mut layer_x, paint_order) = widen_x(context, x, x_type, xs, (&p, placed), (id, dataset), (&layers.iter().zip(&layer_ds).map(|(layer, ds)| (*layer, *ds)).collect::<Vec<_>>(), x_field))?;
    let band_x = matches!(x.scale, ScaleKind::Point { .. } | ScaleKind::Plateau { .. });
    // A layer on a wide base's own rows reads the source rows, each once; the fold's rows are the base's, so a source row stands
    // where its first folded row does.
    if let Some(wide) = &wide {
        let from: Vec<usize> = crate::wide::unfold_wide_indexed(&source.rows, wide.measures, wide.dimension).into_iter().map(|(from, _)| from).collect();
        let mut first: Vec<Option<usize>> = vec![None; source.rows.len()];
        for (folded, &of) in from.iter().enumerate() {
            first[of].get_or_insert(folded);
        }
        for at in layer_x.iter_mut().filter(|at| !at.own) {
            *at = LayerAt { own: true, at: first.iter().map(|folded| folded.and_then(|row| x.at[row].clone())).collect(), header: first.iter().map(|folded| folded.map(|row| x.header[row].clone()).unwrap_or_default()).collect() };
        }
    }
    let x = match rules.label_column() {
        Some(column) => label_rules_on(x, column, &rules, x_field, &dataset.rows, family)?,
        None => x,
    };
    let rows = xs.len();
    let derived = placed.derive()?;
    // `resolve_pattern`, then the palette every series paints in the pattern's one ink (`inked_palette`).
    let pattern_style = (&placed.style.charts.area.pattern, placed.own.charts.area.pattern.color.as_ref());
    // A theme binding `palettes.fill_category` patterns an area that authors no `pattern:` by its series.
    let fill_bound = placed.style.palettes.contains_key(crate::pattern::FILL_CATEGORY);
    let identity = if kind.is_line() { None } else { crate::pattern::identity_series(fill_bound, pattern_field, authored_color, &drawn_axes(fields), fold.is_some(), 0) };
    // A lone band has no series column: its pattern is the ladder's alone, over no rows.
    let band = fill_bound && !kind.is_line() && lone_band(fields, pattern_field, !layers.is_empty(), pile.is_some());
    let identity = identity.or(band.then_some(WIDE_LABEL_FIELD));
    let canvas_hex = cartesian::hex(derived.frame.canvas);
    let pattern = match (pattern_field, identity) {
        (Some(field), _) => Some(cartesian::plane_pattern(placed, dataset, (field, authored_color), pattern_style, &canvas_hex)?),
        (None, Some(series)) => Some(cartesian::identity_pattern(placed, (fold.is_none() && !band).then_some(dataset), series, pattern_style, &canvas_hex)?),
        (None, None) if kind.is_line() => None,
        (None, None) => authored_color.map(|field| cartesian::pinned_pattern(placed, field, pattern_style, &canvas_hex)).transpose()?.flatten(),
    };
    let palette = crate::pattern::inked_palette(palette, pattern.as_ref().map(|pattern| &pattern.resolved));
    let dashes = dash_lists(placed).filter(|_| kind.is_line() && (color_field.is_some() || fold.is_some()));
    // A category cannot be painted or named for a row that has none (`validate_color_series`): a wide chart's authored column
    // is read whatever its type, over the rows as queried (the fold drops those without one).
    let category_color = color_field.map(|field| Ok::<_, Diagnostic>(crate::column_kind::field_channel(&source.schema, &source.rows, field, Role::Free)? == ChannelType::Nominal)).transpose()?.unwrap_or(true);
    if let Some(field) = color_field.filter(|_| fold.is_some() || category_color) {
        cartesian::reject_null_color(kind.title(), placed.public_id, &source.rows, field)?;
    }
    // The declared variable a link sets from the color: its legend lists every option in option order, whichever the rows hold, so an
    // option no row holds still seats a series, last.
    let linked_variable = match (color_field, link.and_then(|(template, _)| board_model::primitives::link_setter(template)).filter(|(_, channel)| *channel == "color")) {
        (Some(field), Some(setter)) => crate::pie::legend_variable(placed, board, run, Some(field), Some(setter), false, scales.iter().find(|scale| scale.field == field), &dataset.rows)?,
        _ => None,
    };
    let listed_options = linked_variable.as_ref().filter(|_| fold.is_none());
    // A wide fold's color field is its own: the series in key order, the palette's slots with them.
    let mut colors = series_field
        .map(|field| {
            let mut domain = match (&pile_order, &fold) {
                (Some(order), _) => order.clone(),
                (None, Some(fold)) => fold.series.iter().map(|series| series.key.clone()).collect(),
                // A dash palette pins the color and strokeDash scales to the rows' own order.
                (None, None) if dashes.is_some() => crate::rows::first_appearance(&dataset.rows, field),
                (None, None) => crate::rows::color_domain_of(&dataset.rows, field),
            };
            if let Some(variable) = listed_options {
                let absent: Vec<String> = variable.domain().iter().filter(|name| !domain.contains(name)).cloned().collect();
                domain.extend(absent);
            }
            cartesian::color_series(field, dataset, domain, decoded.keys(field)?, &(0..dataset.rows.len()).collect::<Vec<_>>(), scales, (&palette, &gray), derived.frame.canvas, placed.ink())
        })
        .transpose()?;
    // A fold's raw measure names, each its entry's alias once the labels replace them (`wide_legend_aliases`).
    let raw_names: Option<Vec<String>> = colors.as_ref().filter(|_| fold.is_some()).map(|colors| colors.series.iter().map(|series| series.display.clone()).collect());
    // The series are keyed and ordered by their raw identity; their labels are the measures' titles.
    if let (Some(colors), Some(fold)) = (colors.as_mut(), &fold) {
        for series in &mut colors.series {
            let wide = fold
                .series
                .iter()
                .find(|wide| wide.key == series.display)
                .expect("a folded series is a measure");
            series.display = wide.display.clone();
        }
    }
    // Each panel of a numeric color's chart draws its own line, painted by the scale at that panel's first datum.
    let by_panel = numeric_color.as_ref().filter(|_| fields.multiples.is_some()).map(|_| row_panels_of(&partition.panels, rows));
    let of_row = colors.as_ref().map_or_else(|| by_panel.clone().unwrap_or_else(|| vec![0; rows]), |colors| colors.of_row.clone());
    let mut order: Vec<usize> = (0..rows).filter(|row| x.at[*row].is_some()).collect();
    match connect {
        Some(column) => {
            let by_column = crate::rows::connect_order(placed.public_id, column, &dataset.rows)?;
            let mut rank = vec![0; by_column.len()];
            for (place, row) in by_column.into_iter().enumerate() {
                rank[row] = place;
            }
            order.sort_by_key(|row| rank[*row]);
        }
        None if queried_order => {}
        None => order.sort_by(|a, b| x.order[*a].total_cmp(&x.order[*b])),
    }
    let mut y_values = ys.iter().map(value).collect::<Result<Vec<_>, _>>()?;
    // The view the board holds on the chart's legend (`LegendView::of`): none where the legend cannot hide series. A held view
    // draws only the rows of the series it shows, over the whole chart's series, x and legend: the rows of a hidden series hold
    // no value for the marks and the value axis, while the legend still lists them in the order the whole rows give.
    let view_param = crate::legend_view::param(placed.public_id);
    let holds_view = run.variables.contains_key(&format!("{LEGEND_VIEW_PREFIX}{}", placed.public_id));
    let linked_by_color = link.is_some_and(|(template, _)| board_model::primitives::link_setter(template).is_some_and(|(_, channel)| channel == "color"));
    let view = match color_field {
        Some(field) if viewing && holds_view && fold.is_none() && layers.is_empty() && fields.support_table.is_none() && fields.multiples.is_none() && pile.is_none_or(|pile| pile.mode != StackMode::Normalize) && !linked_by_color && p.style.charts.hover_emphasis.visible => {
            let held = crate::legend_view::held_series(run, &view_param)?;
            Some(Variable::view(&view_param, held, present_series(&dataset.rows, field)))
        }
        _ => None,
    };
    let hidden: Vec<bool> = match (&view, color_field) {
        (Some(view), Some(field)) if view.is_held() => dataset.rows.iter().map(|row| !view.holds(&row_str(row, field))).collect(),
        _ => vec![false; dataset.rows.len()],
    };
    let narrows = hidden.iter().any(|hidden| *hidden);
    let y_whole = y_values.clone();
    for (value, hidden) in y_values.iter_mut().zip(&hidden) {
        if *hidden {
            *value = None;
        }
    }
    let seats = colors.as_ref().map_or_else(|| if by_panel.is_some() { partition.panels.len() } else { 1 }, |colors| colors.series.len());
    let mut rows_of_seat: Vec<Vec<usize>> = vec![Vec::new(); seats];
    for &row in &order {
        rows_of_seat[of_row[row]].push(row);
    }
    let seat_name = |seat: usize| colors.as_ref().map(|colors| colors.series[seat].display.as_str());
    // A legend lists the series by the value each ends on, highest first, ties by name; a series that never
    // holds a value follows them all (`sorted_series_by_last_value`). A hover ranks its series so. A pile lists
    // the top of the pile first, its seats being the baseline order reversed.
    let last_value = |seat: usize| rows_of_seat[seat].iter().rev().find_map(|&row| y_whole[row]).unwrap_or(f64::NEG_INFINITY);
    // A tie breaks on the series' raw identity, which a fold's label is not (`sorted_series_by_last_value`).
    let tie = |seat: usize| match &fold {
        Some(fold) => Some(fold.series[seat].key.as_str()),
        None => seat_name(seat),
    };
    // A dash palette lists the series in the order the rows name them too (`order_domain`, `legend_domain`); a pile lists
    // the top of the pile first, its seats being the baseline order reversed.
    let by_last: Vec<usize> = if pile.is_some() {
        (0..seats).rev().collect()
    } else {
        let mut by_last: Vec<usize> = (0..seats).collect();
        if dashes.is_none() || fold.is_some() {
            by_last.sort_by(|a, b| last_value(*b).total_cmp(&last_value(*a)).then_with(|| tie(*a).cmp(&tie(*b))));
        }
        by_last
    };
    // Several series paint in first-appearance order, `colors` seating them alphabetically; a fold's paint in
    // the legend's (`fold_order=display_order`, which doubles as paint order), a stacked one's in the measures' order.
    let seated: Vec<usize> = if let (Some(measures), Some(order)) = (&measures, &pile_order) {
        crate::wide::wide_series_in_fold_order(measures, color_field, &source.rows)
            .iter()
            .map(|name| order.iter().position(|key| key == name).ok_or_else(|| diag::err_internal("a wide series is in the pile")))
            .collect::<Result<_, _>>()?
    } else if fold.is_some() {
        by_last.clone()
    } else if pile_order.is_some() && listed_options.is_none() {
        // A pile's series take their seats baseline first, as its palette slots and a column's stack do, so its fills climb the ladder from the base.
        (0..seats).filter(|&seat| of_row.is_empty() || !rows_of_seat[seat].is_empty()).collect()
    } else {
        let mut seated: Vec<usize> = Vec::new();
        for &seat in &of_row {
            if !seated.contains(&seat) {
                seated.push(seat);
            }
        }
        // A base with no row keeps its one series' legend entry beside the layers.
        if of_row.is_empty() || listed_options.is_some() {
            let unseated: Vec<usize> = (0..seats).filter(|seat| !seated.contains(seat)).collect();
            seated.extend(unseated);
        }
        seated
    };
    let rows_of_slot: Vec<Vec<usize>> = seated.iter().map(|&seat| rows_of_seat[seat].clone()).collect();
    // A rail takes the y axis's right side and nothing else of the scale: its column shares the settled headroom domain.
    // The engine turns the rail off under `multiples:` and names the series with a top legend.
    // A layered colorless line names the base and each layer on the rail only where the legend asks for endpoints; `auto`
    // is a legend there.
    let endpoints = placed.asks_endpoints()?;
    // A layer that splits by its own color names its values in a legend, which the engine draws instead of the rail
    // (`layered_endpoint_rail_fires`); beside an authored endpoint legend the rail stays off.
    let layered_rail = !layers.is_empty() && endpoints && !rail_off && fields.multiples.is_none() && layer_colors.iter().all(|color| *color == layers::LayerColor::None) && colors.is_none();
    // `auto` over a keyed layer is a legend, never the rail; layers that all decline their keys leave a colored
    // base's `auto` as it is, a rail naming the base with its value. Under endpoints a layer split by its own color keeps
    // the rail only when it declines its key: its values then have no entry a legend would list.
    let declined_rail = colors.is_some() && !layers.is_empty() && !rail_off && fields.multiples.is_none() && if endpoints { layers.iter().zip(&layer_colors).all(|(layer, color)| *color == layers::LayerColor::None || (!layer.base().key && matches!(color, layers::LayerColor::Values { .. }))) } else { !layers.iter().any(|layer| layer.base().key) && placed.rail_wanted()? };
    let railed = layered_rail || declined_rail || (!rail_off && colors.is_some() && fields.multiples.is_none() && layers.is_empty() && placed.rail_wanted()?);
    if railed {
        if let Some(error) = cartesian::rail_legend_error(placed, colors.is_some())? {
            return Err(error);
        }
    }
    // A held view narrows the engine's rows to the series it shows, recedes the hidden ones' labels, widens the cascade's
    // range and draws a clear control (`LegendView`, `rail_cascade`).
    // The rail names the series where a legend would, so a railed chart has none to warn of (`legend_values_unresolved.py`).
    // A line draws its legend in the series' own order whatever `legend.values` says: only a layered chart narrows it.
    let reads_values = derived.legend.base.values.as_deref().filter(|_| !railed && derived.key_visible);
    let mut legend_warning = match &colors {
        Some(colors) => {
            let names: Vec<&str> = colors.series.iter().map(|series| series.display.as_str()).collect();
            let raw: Option<Vec<&str>> = raw_names.as_ref().map(|raw| raw.iter().map(String::as_str).collect());
            let sets: Option<Vec<&[&str]>> = raw.as_ref().map(|raw| raw.iter().map(std::slice::from_ref).collect());
            crate::legend::unresolved_warning(placed.public_id, reads_values, &names, sets.as_deref(), color_field.filter(|_| fold.is_none()))
        }
        None => None,
    };
    // A view the legend cannot hide series by (several measures, layers, a support table, panels, a pile, a link that sets the color,
    // no visible hover emphasis) leaves the chart whole; value labels and layers under panels differ.
    let drawn: Vec<f64> = y_values.iter().flatten().copied().collect();
    if drawn.is_empty() && !layers_hold_value()? {
        return Ok(Plotted::NoData);
    }
    // The base and its layers share one y scale, so it spans them all.
    let layer_values = layer_ys.iter().zip(&layer_ds).map(|(layer_y, ds)| decode(context, ds)?.keys(layer_y)?.iter().map(layer_value).collect::<Result<Vec<_>, _>>()).collect::<Result<Vec<_>, Diagnostic>>()?;
    // A layer on a scale of its own (`axis_y.position`) spans none of it.
    let pinned = layer_axis::pins_a_side(layers);
    // A ranged bar layer's starts stand on the scale beside its ends.
    let layer_starts: Vec<Vec<Option<f64>>> = layers.iter().zip(&layer_ds).map(|(layer, ds)| match layer {
        Layer::Bar(bar) => bar.y_start.as_ref().map_or(Ok(Vec::new()), |start| decode(context, ds)?.keys(start.as_str())?.iter().map(layer_value).collect::<Result<Vec<_>, _>>()),
        _ => Ok(Vec::new()),
    }).collect::<Result<_, Diagnostic>>()?;
    let queried_cells = decode(context, unfilled)?.keys(y_field)?.iter().map(value).collect::<Result<Vec<_>, _>>()?;
    // The zero verdict is decided over every row the query returned, a held view's hidden ones too, so a view of one series far from
    // zero does not float the axis; the domain spans the rows the view shows.
    let queried_whole: Vec<f64> = queried_cells.iter().copied().flatten().collect();
    let queried: Vec<f64> = queried_cells
        .into_iter()
        .zip(&unfilled.rows)
        .filter(|(_, row)| match (&view, color_field) {
            (Some(view), Some(field)) if view.is_held() => view.holds(&row_str(row, field)),
            _ => true,
        })
        .filter_map(|(value, _)| value)
        .collect();
    // The engine resolves a list `y:` as a multi-metric line, whose scale spans its measures alone: a layer draws on it unspanned.
    let spanning = layer_values.iter().filter(|_| wide.is_none());
    let shared: Vec<f64> = queried.iter().copied().chain(spanning.chain(&layer_starts).flatten().flatten().copied().filter(|_| !pinned)).collect();
    // The engine rejects a non-positive value before it draws anything.
    if matches!(p.y_scale, ValueScale::Log { .. }) {
        // A list `y:` names the first measure with a value at or below zero, read off the rows as authored.
        if fold.is_some() {
            let authored_rows = decode(context, source)?;
            for measure in &y_fields {
                let values = authored_rows.keys(measure)?.iter().map(value).collect::<Result<Vec<_>, _>>()?;
                domain::require_positive(placed.public_id, Side::Y, measure, &values.into_iter().flatten().collect::<Vec<_>>())?;
            }
        } else {
            domain::require_positive(placed.public_id, Side::Y, y_field, &drawn)?;
        }
        for (layer_y, values) in layer_ys.iter().zip(&layer_values) {
            domain::require_positive(placed.public_id, Side::Y, layer_y, &values.iter().flatten().copied().collect::<Vec<_>>())?;
        }
    }
    // A layer wholly outside the pinned domain would paint off the plot. A side-pinned chart gives every layer its own scale.
    if let (false, Some((pinned_lo, pinned_hi))) = (pinned, p.y_ladder.domain()) {
        let (low, high) = (pinned_lo.min(pinned_hi), pinned_lo.max(pinned_hi));
        for (index, ((layer, layer_y), values)) in layers.iter().zip(&layer_ys).zip(&layer_values).enumerate() {
            // Only a line layer is held to the pinned domain.
            if !matches!(layer, Layer::Line(_)) {
                continue;
            }
            let values: Vec<f64> = values.iter().flatten().copied().collect();
            if !values.is_empty() && values.iter().all(|v| *v < low || *v > high) {
                let number = crate::layers::number;
                let (lo, hi) = values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
                return Err(diag::err_layer_outside_pinned_domain(placed.public_id, serde_json::json!([number(pinned_lo), number(pinned_hi)]), ["layers[", &index.to_string(), "] (", layer_y, ")"].concat(), number(lo), number(hi)));
            }
        }
    }

    // A row's x as an annotation reads it: its day, its number or its category's slot, with the cell's own text.
    let x_point = |row: usize, y: f64| -> Result<annotation::Point, Diagnostic> {
        let at = x.at[row].as_ref().ok_or_else(|| diag::err_internal("a drawn row is placed on the x"))?;
        Ok(match x_type {
            ChannelType::Temporal => annotation::Point { x: instant_of(at)?.at, cell: annotation::time_cell(&xs[row], instant_of(at)?)?, y },
            ChannelType::Nominal | ChannelType::Quantitative => annotation::Point { x: x.order[row], cell: x.header[row].clone(), y },
        })
    };
    let categories: Vec<String> = match x_type {
        ChannelType::Nominal => x.header.iter().cloned().collect::<std::collections::BTreeSet<_>>().into_iter().collect(),
        _ => Vec::new(),
    };
    let x_kind_of = match x_type {
        ChannelType::Temporal => annotation::XKind::Time,
        ChannelType::Quantitative => annotation::XKind::Number,
        ChannelType::Nominal => annotation::XKind::Category(&categories),
    };
    // Each panel's plotted points: a computed anchor reads its own panel's rows (`_scopes`). A dated band x is no time scale
    // for an annotation to read.
    let panels = partition.panels.len();
    let points_in = |rows: &[usize], panel: usize| -> Result<Vec<annotation::Point>, Diagnostic> {
        rows.iter()
            .filter(|&&row| panel_of[row] == panel)
            .filter(|_| x_type != ChannelType::Temporal || matches!(x.scale, ScaleKind::Time(_)))
            .filter_map(|&row| y_values[row].map(|y| (row, y)))
            .map(|(row, y)| x_point(row, y))
            .collect()
    };
    let annotated = match kind {
        Kind::Line => placed.style.charts.line.annotated.annotations.as_ref(),
        Kind::Area => placed.style.charts.area.annotated.annotations.as_ref(),
    };
    // A layer on its own query puts its dates or numbers on the shared x, which an x aggregate annotation spans too.
    let layer_xs: Vec<f64> = layer_x.iter().filter(|at| at.own).flat_map(|at| at.at.iter().flatten()).filter_map(|pos| match pos {
        Pos::Time(instant) => Some(instant.at),
        Pos::Num(value) => Some(*value),
        _ => None,
    }).collect();
    // Pass one, before the layers claim their inks: a layer's column reads the chart's own ink; pass two (below) redoes it with the claimed ones.
    let (colors_bake, y_format_bake) = (colors.clone(), y_format.clone());
    let bake_annotations = |layer_inks: Option<&[layers::LayerInk]>| -> Result<(Vec<Vec<bound::Annotation>>, Vec<Diagnostic>), Diagnostic> {
        // A `color:` chart's scopes take each series' ink from the palette over the sorted values,
        // whatever order `style.dashes` paints them in, and several series at once the secondary ink.
        let coloring = match (colors_bake.as_ref(), color_field) {
            (Some(_), Some(field)) if fold.is_none() => Some(annotation::Coloring { rows: dataset, field, palette: &palette, scales }),
            _ => None,
        };
        let ink = if fold.is_some() { annotation::SeriesInk::wide(placed)? } else { annotation::SeriesInk::of(placed, coloring)? };
        // A wide chart's base scope reads its first measure's rows alone (`_points` over `y_fields[0]`), and each measure its own
        // when a `y_column` names it.
        let wide_measures: Vec<&str> = match (&fields.y, fold.is_some()) {
            (Some(Columns::Many(measures)), true) => measures.iter().map(|measure| measure.as_str()).collect(),
            _ => Vec::new(),
        };
        let measure_rows: Vec<Vec<usize>> = wide_measures
            .iter()
            .map(|measure| order.iter().copied().filter(|&row| dataset.rows[row].get(crate::wide::WIDE_KEY_FIELD).and_then(Value::as_str) == Some(*measure)).collect())
            .collect();
        let base_rows: &[usize] = measure_rows.first().map_or(&order, Vec::as_slice);
        let points = (0..panels).map(|panel| points_in(base_rows, panel)).collect::<Result<Vec<_>, _>>()?;
        let measure_points = (0..panels).map(|panel| measure_rows.iter().map(|rows| points_in(rows, panel)).collect::<Result<Vec<_>, _>>()).collect::<Result<Vec<_>, Diagnostic>>()?;
        let series = (0..panels)
            .map(|panel| ink.series(|name| points_in(&rows_of_seat[annotation::seat(colors_bake.as_ref().expect("a split series has colors"), name)?], panel), pile.is_some().then(|| annotation::stacked_total(&points[panel]))))
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        // A panel's key is its facet values; a chart with no `multiples:` has none.
        let keys = partition
            .panels
            .iter()
            .map(|panel| {
                let Some(multiples) = &fields.multiples else { return Ok(None) };
                let row = &dataset.rows[panel.rows[0]];
                let cells: Vec<&Value> = [&multiples.rows, &multiples.columns].into_iter().flatten().map(|field| &row[field.as_str()]).collect();
                serde_json::to_string(&cells).map(Some).map_err(|error| diag::err_internal(error.to_string()))
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        // A layer's column an annotation names computes over the layer's own rows: those that place on the x,
        // each in its facet panel, with the ink its `theme.series` stands for (`LayerY.ink`).
        let base_ink = placed.pattern_ink()?;
        let layer_columns: Vec<annotation::LayerColumn> = layers
            .iter()
            .enumerate()
            .filter_map(|(at, layer)| Some((at, layer, layer.base().y.as_deref()?)))
            .map(|(at, layer, name)| {
                let (own, ds) = (&layer_x[at], layer_ds[at]);
                let mut points = Vec::new();
                for (row, y) in layer_values[at].iter().enumerate() {
                    let Some(y) = *y else { continue };
                    let point = if own.own {
                        match own.at[row].as_ref() {
                            None => continue,
                            Some(Pos::Time(instant)) => annotation::Point { x: instant.at, cell: annotation::cell_iso(&instant.iso)?, y },
                            Some(Pos::Num(at) | Pos::Span(at, _)) => annotation::Point { x: *at, cell: own.header[row].clone(), y },
                            Some(Pos::Band(slot)) => annotation::Point { x: *slot as f64, cell: own.header[row].clone(), y },
                        }
                    } else if x.at[row].is_none() || (x_type == ChannelType::Temporal && !matches!(x.scale, ScaleKind::Time(_))) {
                        continue;
                    } else {
                        x_point(row, y)?
                    };
                    let panel = if own.own {
                        let key = fields.multiples.as_ref().map(|multiples| serde_json::to_string(&[&multiples.rows, &multiples.columns].into_iter().flatten().map(|field| &ds.rows[row][field.as_str()]).collect::<Vec<_>>())).transpose().map_err(|error| diag::err_internal(error.to_string()))?;
                        let Some(panel) = keys.iter().position(|seen| *seen == key) else { continue };
                        panel
                    } else {
                        panel_of[row]
                    };
                    points.push((panel, row, point));
                }
                annotation::LayerColumn::new(at, name, matches!(layer, Layer::Area(_)), layer.base().color.as_ref().map(ColorColumn::as_str), &ds.rows, points, (layer_inks.map(|inks| &inks[at]), &base_ink))
            })
            .collect::<Result<_, Diagnostic>>()?;
        let shared_ink = crate::derived::secondary_ink(placed.style)?;
        let columns: Vec<Vec<annotation::PlottedColumn>> = (0..panels)
            .map(|panel| {
                let y_columns = annotation::plotted_columns(fields.y.as_ref(), y_field, matches!(kind, Kind::Area));
                let y_columns = match ink.one() {
                    Some(one) if !wide_measures.is_empty() => annotation::wide_columns(y_columns, &measure_points[panel], one),
                    _ => y_columns,
                };
                y_columns.into_iter().chain(layer_columns.iter().map(|column| column.column(Some(panel), &shared_ink))).collect()
            })
            .collect();
        let plotted: Vec<annotation::Plotted> = points
            .iter()
            .zip(series)
            .zip(&keys)
            .zip(&columns)
            .map(|(((points, series), key), columns)| annotation::Plotted { chart_id: placed.public_id, panel: key.as_deref(), columns, x_more: &layer_xs, horizontal: false, band: false, points, x: x_kind_of, y_categories: None, family: annotated, scope: placed.scope, canvas: derived.frame.canvas, series, rendered_at: run.env.rendered_at, y_format: &y_format_bake, x_format: Some(&x_format), formats: p.formats(context) })
            .collect();
        let mut baked = annotation::bake(context, &plotted, authored)?;
        // Once a layer pins a side every layer reads its own scale: a y anchor naming a layer's column sits on that layer's axis.
        if layer_axis::pins_a_side(layers) {
            for annotation in baked.0.iter_mut().flatten() {
                let reads = annotation::reads(&authored[annotation.index]);
                if let Some(name) = reads.y_column.filter(|_| reads.reads_y) {
                    annotation.layer = layers.iter().position(|layer| layer.base().y.as_deref() == Some(name));
                }
            }
        }
        Ok(baked)
    };
    let (mut annotations, mut annotation_gaps) = if authored.is_empty() { (Vec::new(), Vec::new()) } else { bake_annotations(None)? };
    // `key.direct.overlay_x` (`resolve_direct_overlay_x`): each drawn series' preferred x for its name, read as a rule's x over that
    // series' own points across every panel; a key that names no drawn series is a warning.
    let direct_overlay_x = placed.direct_key()?.overlay_x;
    let overlay_x = if direct_overlay_x.is_empty() {
        Vec::new()
    } else {
        // A series is keyed by its raw identity (a wide chart's column name); the plane holds it under the label it draws.
        let drawn: Vec<(String, String)> = match colors.as_ref() {
            Some(colors) => colors.series.iter().enumerate().map(|(seat, series)| (raw_names.as_ref().map_or_else(|| series.display.clone(), |raw| raw[seat].clone()), series.display.clone())).collect(),
            None => vec![(y_field.to_string(), y_field.to_string())],
        };
        // Only the rule's x is read; the ink styles a mark that is never drawn.
        let ink = "#000000";
        let mut resolved = Vec::new();
        for (seat, (name, label)) in drawn.iter().enumerate() {
            let Some((_, scalar)) = direct_overlay_x.iter().find(|(series, _)| series == name) else { continue };
            let rows: &[usize] = if colors.is_some() { &rows_of_seat[seat] } else { &order };
            let points = (0..panels).map(|panel| points_in(rows, panel)).collect::<Result<Vec<_>, _>>()?.concat();
            let plotted = annotation::Plotted { chart_id: placed.public_id, panel: None, columns: &[], x_more: &[], horizontal: false, band: false, points: &points, x: x_kind_of, y_categories: None, family: annotated, scope: placed.scope, canvas: derived.frame.canvas, series: annotation::Series::One(ink), rendered_at: run.env.rendered_at, y_format: &y_format, x_format: Some(&x_format), formats: p.formats(context) };
            let rule = Annotation::Rule(board_model::chart::annotation::RuleAnnotation { base: board_model::chart::annotation::AnnotationBase { text: None, plane: None, series: None, y_column: None }, x: Some(board_model::chart::annotation::Anchor::Scalar(scalar.clone())), y: None, style: None });
            let (mut baked, _) = annotation::bake_one(context, plotted, &[rule]).map_err(|error| match error.params.get("reason") {
                Some(reason) if error.code == codes::ERR_ANNOTATION_INVALID.id => diag::err_direct_overlay_x_invalid(placed.public_id, name.as_str(), reason.clone()),
                _ => error,
            })?;
            if let Some(x) = baked.pop().and_then(|annotation| annotation.x) {
                resolved.push((label.clone(), x));
            }
        }
        resolved
    };
    // `annotations.y_values` join the base y domain as data does (`line.py`: `line_y_values`; `area.py` over the positive ones for a log scale).
    // The axes span what any panel draws; an independent panel's scale spans its own rows
    // alone, no domain is baked under `scale: independent` (Vega-Lite fits each panel's marks).
    let every_annotation: Vec<bound::Annotation> = annotations.iter().flatten().filter(|annotation| annotation.layer.is_none()).cloned().collect();
    let annotated_ys = annotation::y_values(&every_annotation, annotation::extent_of(&shared));
    // The engine refits a narrowing view's axis over the shown rows and drops a y annotation that falls outside it; the domain here
    // would stretch to hold it.
    // The zero verdict reads the base and the annotations alone; the scale spans every layer.
    // A base with no row has no values to read, so the layers' stand for them.
    let held_by_layers: Vec<f64> = layer_values.iter().flatten().flatten().copied().filter(|_| source.rows.is_empty()).collect();
    let verdict_values: Vec<f64> = queried_whole.iter().chain(&held_by_layers).chain(&annotated_ys).copied().collect();
    // A narrowing view refits the axis over the rows it shows alone: a y annotation off that domain draws nothing.
    let domain_values: Vec<f64> = shared.iter().chain(annotated_ys.iter().filter(|_| !narrows)).copied().collect();

    // A normalized pile's axis is a share axis whatever format the author wrote (`pin_normalize_axis_format`); its
    // hover keeps the raw value's.
    let normalized = pile.is_some_and(|pile| pile.mode == StackMode::Normalize);
    let unpinned_format = y_format.clone();
    let y_format = if normalized { cartesian::share_format() } else { y_format };
    let y_percent = cartesian::is_percent(&y_format);
    // An independent scale walks the mirror leaf so an authored one is the engine's error below, not an unported leaf.
    let y_labeling = cartesian::axis_labeling(&p.y_ladder, placed, family, false, !railed, &y_format, true, None)?;
    // A log axis cannot pile (the arm below raises the engine's error), so a pile is only built over a linear one.
    let piled = match pile.filter(|_| !p.y_scale.is_log()) {
        Some(pile) => {
            // A pile of one series (no `color:`, a one-measure `y:`) is a band named by its measure.
            let names = colors.as_ref().map_or_else(|| vec![p.y_title.clone()], |colors| colors.series.iter().map(|series| series.display.clone()).collect());
            Some(pile_up(&pile, &y_values, &order, &x, (&of_row, &panel_of), names, partition.panels.len())?)
        }
        None => None,
    };
    // The rail anchors on a cumulative midpoint a negative segment breaks (`endpoint_rail`).
    if piled.is_some() && railed && colors.is_some() && y_values.iter().flatten().any(|y| *y < 0.0) {
        return Err(diag::err_endpoint_labels_negative_stack(placed.public_id).with_sink_param("source_path", format!("charts.{}", placed.public_id).into()));
    }
    let mut panel_axes = Vec::new();
    // The engine decides whether the grid caps the plot's bottom over the ladder resolve baked off every row, a held view's too.
    let mut whole_domain: Option<bound::ValueDomain> = None;
    let (y_zero, mut y_axis) = match (p.y_scale, &piled) {
        // A log axis has no zero to anchor or cross, and bakes no ladder or bounds. Vega-Lite's own inference
        // degenerates for an area on a log scale, so the engine bakes the data extent as the domain:
        // the bounds of an authored one, never niced. (An area's annotation values widen it.)
        (ValueScale::Log { base }, _) => {
            domain::refuse_log(placed.public_id, log_use, cartesian::count(&p.y_ladder)?)?;
            let closed_log = match p.y_ladder.open_end() {
                Some(open) => domain::close_open_ends(placed.public_id, open, &shared, (false, true, 0.0, false))?,
                None => None,
            };
            let authored = match (kind, p.y_ladder.domain().or(closed_log)) {
                (Kind::Area, None) => domain::log_area_domain(&shared, &annotated_ys.iter().copied().filter(|y| *y > 0.0).collect::<Vec<_>>()).map_err(bound::Invalid::within("a plotted chart"))?.map(|extent| (extent.lo(), extent.hi())),
                (_, authored) => authored,
            };
            let axis_over = |values: &[f64]| -> Result<bound::ValueAxis, Diagnostic> {
                let domain = cartesian::log_domain(context, base, cartesian::LOG_TICK_COUNT, authored, cartesian::LogLaw { nice: p.y_ladder.nice(), rungs: p.y_ladder.values()?, pad: None }, values, &y_format, "y domain")?;
                cartesian::value_axis(domain, y_format.clone(), y_labeling.clone(), false)
            };
            // The engine sizes a log axis's gutter by the cover ladder over the authored `scale.continuous.domain` when the axis pins
            // one, else over every row (`estimated_tick_label_gutter`), not by the labels it draws.
            let rows = match p.y_ladder.domain() {
                Some((a, b)) => Extent::new(a.min(b), a.max(b)),
                None => Extent::new(drawn.iter().copied().fold(f64::INFINITY, f64::min), drawn.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
            }
            .map_err(bound::Invalid::within("a plotted chart"))?;
            let estimate = bound::GutterEstimate { rows, format: None, unbaked: false, log_base: Some(base), measured: false };
            if independent {
                // Each panel owns its log domain over its own rows.
                for panel in &partition.panels {
                    let mut axis = axis_over(&panel.rows.iter().filter_map(|&row| y_values[row]).collect::<Vec<_>>())?;
                    axis.estimate = Some(Box::new(estimate.clone()));
                    panel_axes.push(axis);
                }
                (Zero::Free, panel_axes.remove(0))
            } else {
                let mut axis = axis_over(&shared)?;
                axis.estimate = Some(Box::new(estimate));
                (Zero::Free, axis)
            }
        }
        (_, Some(piled)) => {
            let y_zero = zero::verdict(kind.zero_family(pile.as_ref(), independent), p.y_ladder.zero_setting(), &verdict_values);
            // The engine sizes a right axis's gutter over the raw rows (a normalized pile's baked `[0, 1]`), through the
            // format the `.0%` pin has not yet replaced (`estimated_gutter`), never the pile's totals.
            let (lo, hi) = if normalized { (0.0, 1.0) } else { drawn.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), y| (lo.min(*y), hi.max(*y))) };
            let estimate = bound::GutterEstimate {
                rows: Extent::new(lo, hi).map_err(bound::Invalid::within("a plotted chart"))?,
                format: normalized.then(|| unpinned_format.clone()),
                unbaked: false,
                log_base: None,
                measured: false,
            };
            if independent && !normalized {
                // An independent pile tops out per panel: each panel's axis spans its own piles, with no baked ladder.
                let all = estimate.rows;
                for columns in &piled.panels {
                    let piles = columns.clone().map(|column| piled.stack.pile(column));
                    let values = [piles.clone().map(|pile| pile.1).fold(0.0, f64::min), piles.map(|pile| pile.0).fold(0.0, f64::max)];
                    let mut axis = cartesian::independent_measure_axis(context, &p.y_ladder, y_zero, (&values, all), y_format.clone(), domain::Mark::Plotted, (None, false), y_labeling.clone())?;
                    // A line's lone `0` is sized by the chart-wide estimate like every unbaked rung, which a bar's baked one is not.
                    if axis.holds_no_value() {
                        axis.estimate.as_mut().expect("an independent axis carries its gutter estimate").unbaked = true;
                    }
                    panel_axes.push(axis);
                }
            } else {
                // An unbaked zero (`zero::abstains`) leaves the pile's top to round up as a floating axis's does.
                let baked_zero = if zero::abstains(p.y_ladder.zero_setting(), &verdict_values, false) { Zero::Free } else { y_zero };
                let mut axis = cartesian::stacked_axis(context, &p.y_ladder, (&piled.stack, &[]), y_format, domain::Mark::Plotted, baked_zero, (railed, !layers.is_empty(), false), y_labeling)?;
                axis.estimate = Some(Box::new(estimate));
                if independent {
                    panel_axes.extend(piled.panels.iter().map(|_| axis.clone()));
                } else {
                    panel_axes.push(axis);
                }
            }
            (y_zero, if independent { panel_axes.remove(0) } else { panel_axes.pop().expect("one shared axis") })
        }
        (_, None) => {
            let family = kind.zero_family(None, independent);
            let mut y_zero = if independent { zero::independent(family, p.y_ladder.zero_setting(), &verdict_values) } else { zero::verdict(family, p.y_ladder.zero_setting(), &verdict_values) };
            // A wide line with a ladder and no authored domain keeps the zero its abstaining law settled on, pinned
            // (`line.py`: the multi-metric zero flag, over the zero floats with the annotations' values).
            if wide.is_some() && kind.is_line() && p.y_ladder.domain().is_none() && cartesian::count(&p.y_ladder)?.is_some() {
                y_zero = zero::baked_where_abstaining(p.y_ladder.zero_setting(), &verdict_values).unwrap_or(y_zero);
            }
            // Baked headroom bounds stand unrounded, a rail's included (`resolve_measure_domain`; only layers re-nice).
            let nice = Some(!layers.is_empty() && !pinned && p.y_ladder.domain().is_none());
            let axis = if independent {
                // Each panel owns its axis over its own rows (`independent_scale`), the zero verdict the chart's.
                let all = Extent::new(drawn.iter().copied().fold(f64::INFINITY, f64::min), drawn.iter().copied().fold(f64::NEG_INFINITY, f64::max)).map_err(bound::Invalid::within("a plotted chart"))?;
                for panel in &partition.panels {
                    // A panel's scale spans its own base rows and every layer's values over the whole data: Vega-Lite resolves the
                    // layers' domain once, not per panel.
                    let values: Vec<f64> = panel.rows.iter().filter_map(|&row| y_values[row]).chain(layer_values.iter().flatten().flatten().copied()).collect();
                    // A layered spec keeps the theme's `tickCount` where an unlayered independent panel takes Vega's `ceil(height / 40)`.
                    let mut axis = cartesian::independent_measure_axis(context, &p.y_ladder, y_zero, (&values, all), y_format.clone(), domain::Mark::Plotted, (None, !layers.is_empty()), y_labeling.clone())?;
                    // A line's lone `0` is sized by the chart-wide estimate like every unbaked rung, which a bar's baked one is not.
                    if axis.holds_no_value() {
                        axis.estimate.as_mut().expect("an independent axis carries its gutter estimate").unbaked = true;
                    }
                    panel_axes.push(axis);
                }
                panel_axes.remove(0)
            } else if layers.is_empty() || pinned {
                if narrows {
                    whole_domain = Some(measure_axis(context, &p.y_ladder, y_zero, &queried_whole, y_format.clone(), domain::Mark::Plotted, nice, y_labeling.clone())?.domain);
                    cartesian::held_measure_axis(context, &p.y_ladder, y_zero, (&domain_values, &queried_whole), y_format, domain::Mark::Plotted, nice, y_labeling)?
                } else { measure_axis(context, &p.y_ladder, y_zero, &domain_values, y_format, domain::Mark::Plotted, nice, y_labeling)? }
            } else {
                cartesian::layered_measure_axis(context, &p.y_ladder, y_zero, &domain_values, y_format, domain::Mark::Plotted, (nice, Some(false), source.rows.is_empty()), y_labeling)?
            };
            (y_zero, axis)
        }
    };
    // A held view that shows one value refits to a flat ladder with no pin, so Vega's own scale stands: its implicit zero, niced over
    // `[min(v, 0), max(v, 0)]`.
    let mut implicit_zero = false;
    if narrows && y_axis.domain.min.is_none() && y_axis.domain.max.is_none() && y_axis.domain.authored.is_none() {
        if let [value] = queried.iter().copied().fold(Vec::<f64>::new(), |mut distinct, v| { if !distinct.contains(&v) { distinct.push(v); } distinct })[..] {
            if matches!(y_zero, Zero::Pinned(false)) {
                // `scale.zero: false` keeps the scale off zero: the lone value's domain runs from it to its headroom, which for a negative one
                // lies below it, so the scale descends and the value stands at the foot.
                if value < 0.0 {
                    let extent = Extent::new(value * (1.0 + y_axis.domain.headroom), value).map_err(bound::Invalid::within("a plotted chart"))?;
                    y_axis.domain.authored = Some(bound::Authored { extent, reversed: true });
                    y_axis.domain.bounds = Bounds { extent, reason: BoundsReason::Authored };
                }
            } else {
                let (lo, hi) = crate::plot::domain::nice_ends(value.min(0.0), value.max(0.0));
                y_axis.domain.bounds = Bounds { extent: Extent::new(lo, hi).map_err(bound::Invalid::within("a plotted chart"))?, reason: BoundsReason::Niced };
                implicit_zero = true;
            }
        }
    }
    // `{{ value | format }}` prints in the format the y axis' baked ladder gives (`_annotations.py`: `render`, after the axes resolve);
    // an independent scale bakes no ladder to read.
    if !independent {
        annotation::retext(context, &mut annotations, placed.public_id, &cartesian::annotation_format(&y_axis)?, p.formats(context))?;
    }
    let (mut axis_styles, [x_shown, mut y_shown]) = cartesian::axes(context, &p, Some(whole_domain.as_ref().unwrap_or(&y_axis.domain)), placed.scope, family, x_type == ChannelType::Quantitative, false, !railed, true, railed && pile.is_none(), !layers.is_empty() && !layers.iter().any(|layer| layer.base().axis_y.as_ref().is_some_and(|axis| axis.position.is_some())))?;
    axis_styles.xray = cartesian::xray(&p.style.charts, run.env.page_runtime);
    cartesian::check_mirror(mirror || axis_styles.y[0].mirror, crate::mirror::Facts { chart_id: placed.public_id, multiples: fields.multiples.is_some(), layered: !layers.is_empty(), own_scale: crate::layer_axis::pins_a_side(layers), measures: measures.as_deref().unwrap_or(&[]), rail: railed })?;
    // The engine ignores an authored `axis_x.ticks.offset` on a time x.
    if x_type == ChannelType::Temporal {
        axis_styles.x.offset = DEFAULT_X_TICK_OFFSET;
    }
    // Panels' grid draws their ghost (`facets::mirrors`); a plot alone draws its own.
    axis_styles.y[0].mirror &= matches!(partition.layout, bound::Panels::Single);
    let Some(board_model::chart::ChartQuery::Hoisted(query)) = &fields.shared.base.query else {
        return Err(diag::err_internal("a cartesian chart reaches bind with its query hoisted"));
    };
    // The runtime gathers the marks of one plot sharing one x header into a card (`collectMatchingMarks`), so the value's
    // unit prints a row per series (a panel's own, under `multiples:`) and per layer on the base's format there, and a pile's
    // total. A share is a unit of its own, and each numeric `tooltip:` column prints one row per gathered series: one row reads
    // as prose, several as a column.
    let gathered = if fields.multiples.is_some() {
        partition.panels.iter().map(|panel| panel.rows.iter().map(|&row| of_row[row]).collect::<std::collections::HashSet<_>>().len()).max().unwrap_or(0).max(1)
    } else {
        seated.len().max(1)
    };
    let base_layers = layers.iter().zip(&declared).filter(|(layer, declared)| !layer_axis::has_own_format(**layer, declared.as_ref())).count();
    let register = hover_register(gathered + base_layers + usize::from(piled.is_some()));
    // The measure's recorded places are a value's digits, never a tick's.
    let written = crate::rows::recorded_places(&source.cell_text, &y_fields);
    let tooltip_format = p.placed.recorded_hover(p.tooltip_format(context, register, &drawn)?, written);
    if tooltip_format.spec.is_empty() {
        return Err(diag::err_internal("a plotted chart's tooltip format resolves to a spec (the engine paints no hover text without one)"));
    }
    let locale = &context.number_locale;
    // The chart's `tooltip:` columns follow a value row of the hover, ahead of a pile's share and total.
    let extras = crate::tooltip::resolve(tooltip, &fields.labels.field_labels, board, Some(query), &dataset.rows, p.formats(context), placed.public_id, gathered)?;
    // A hover names its series and ranks it only among several; one series is just the chart's.
    let name_of = |slot: usize| seat_name(seated[slot]).filter(|_| seated.len() > 1);
    // The legend and the hover rank list a pile top first, a wide chart's measures in `y:` order, and every other series by the value
    // each ends on, or in this chart's own ranked order when the board colors the field by slot (`legend_domain`).
    let listing: Vec<usize> = match authored_color.filter(|field| fold.is_none() && pile.is_none() && dashes.is_none() && crate::category_colors::category_scale_for(scales, field).is_some()) {
        Some(field) => {
            let names: Vec<String> = (0..seats).map(|seat| seat_name(seat).unwrap_or_default().to_string()).collect();
            let rank_by = RankBy { ascending: p.y_ladder.domain().is_some_and(|(low, high)| low > high), ..RankBy::default() };
            ranked_series(&names, &dataset.rows, field, y_field, rank_by).iter().map(|name| names.iter().position(|seen| seen == name).expect("a ranked series is a series")).collect()
        }
        None if fold.is_some() && pile.is_none() => (0..seats).collect(),
        None => by_last.clone(),
    };
    let listed: Vec<usize> = listing.iter().map(|seat| seated.iter().position(|s| s == seat).expect("every series is seated")).collect();
    // A pile's band runs through every column: the cells a series lacks are stand-in rows of other series.
    let rows_of_slot: Vec<Vec<usize>> = match &piled {
        Some(piled) => rows_of_slot.iter().map(|rows| piled.walk(rows)).collect(),
        None => rows_of_slot,
    };
    let link_fields = crate::links::LinkFields {
        x: Some(crate::links::LinkField { name: x_field, text: crate::links::x_link_text(context, x_type == ChannelType::Temporal, dataset, x_field)? }),
        y: Some(crate::links::LinkField::raw(y_field)),
        color: authored_color.map(crate::links::LinkField::raw),
        theta: None,
    };
    // A fold's synthetic color field names no title.
    let color_title = match color_field.filter(|_| fold.is_none()) {
        Some(field) => Some(display_text::field_title(field, &field_labels).map_err(diag::err_internal)?),
        None => None,
    };
    // Vega-Lite's description of an area's mark names the color field as written, where a line's is cased as a title.
    let legend_case = derived.legend.base.title.element.font.case.as_str();
    let described_title = |field: &str| match kind {
        Kind::Area => Ok(field_labels.get(field).cloned().unwrap_or_else(|| field.to_string())),
        Kind::Line => crate::pie::field_display_text(field, &fields.labels.field_labels, legend_case),
    };
    let strip_color_title = color_field.filter(|_| fold.is_none()).map(described_title).transpose()?;
    // The engine's panel of a date column faceted by that same column holds no x to place its rows at: they draw no mark.
    let faceted_by_x = x_type == ChannelType::Temporal && time::panel_fields(fields.multiples.as_ref()).contains(&x_field);
    let datums = rows_of_slot
        .iter()
        .enumerate()
        .flat_map(|(slot, rows)| rows.iter().map(move |&row| (slot, row)))
        // A hidden series draws no datum: its rows are narrowed away, so it does not start a label at the first x either.
        .filter(|&(_, row)| !hidden[row])
        .map(|(slot, row)| {
            // A stand-in row is another series' cell: this series holds no value there.
            let y = if of_row[row] == seated[slot] { y_values[row] } else { None };
            let mut entries = match y {
                Some(y) => vec![TooltipEntry {
                    title: p.y_hover.clone(),
                    value: tooltip_format.paint_hover(locale, y)?,
                }],
                None => Vec::new(),
            };
            if y.is_some() {
                entries.extend(extras.entries(context, &dataset.rows[row], &dataset.schema, locale)?);
            }
            let span = piled
                .as_ref()
                .map(|piled| piled.stack.span(seated[slot], piled.columns[row]));
            if let (Some(piled), Some(_)) = (&piled, span) {
                // A normalized pile's hover opens on the segment's share and, like a zero pile's, closes on the column's
                // total; a centered one has no group sum.
                let mode = piled.stack.mode();
                if mode == StackMode::Normalize {
                    entries.splice(0..0, piled.stack.share_entry(context, seated[slot], piled.columns[row])?);
                }
                if let Some(total) = piled.stack.hover_total(piled.columns[row]) {
                    entries.push(TooltipEntry::total(tooltip_format.paint_hover(locale, total)?));
                }
            }
            let mut heads = vec![TooltipHeader::plain(x.header[row].clone())];
            if let Some(name) = name_of(slot) {
                heads.push(TooltipHeader::series(name.to_string()));
                heads.push(TooltipHeader::rank(listed.iter().position(|s| *s == slot).expect("every series is listed")));
            } else if !layers.is_empty() {
                // A layered hover names every series, the base's by its measure's title like a layer's by its name.
                heads.push(TooltipHeader::series(p.y_hover.clone()));
            }
            Ok(Datum {
                x: x.at[row].clone().expect("a drawn row is placed"),
                // A normalized column with no total has no share (0/0): Vega paints its NaN edges at the top of the plot.
                y0: span.map_or(0.0, |span| if span[0].is_nan() { 1.0 } else { span[0] }),
                y1: span.map_or_else(
                    || y.unwrap_or(0.0),
                    |span| if span[1].is_nan() { 1.0 } else { span[1] },
                ),
                series: slot,
                row: RowRef(row),
                x_null: faceted_by_x || xs[row] == Key::Null,
                tooltip: Tooltip { heads, entries },
                href: link.filter(|_| y.is_some() && base_linked).map(|(template, _)| crate::links::resolve(&crate::links::row_link(template, &link_fields, &dataset.rows[row])?, run)).transpose()?,
                defined: y.is_some() && !faceted_by_x,
                group: None,
                pile: None,
                own: y.filter(|_| piled.is_some()),
            })
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;

    // `BaselineFeature.apply` returns early under an independent scale: no panel's rows decide a pooled verdict.
    let unity = !independent && cartesian::unity_rule(&p.y_ladder, y_percent, &y_axis.domain)?;
    // A line's percent axis authored from zero draws the rule though the data stays clear of it
    // (`authored_from_zero_percent`, `line/layout.rs`), never on a log axis; a scatter's has no such clause.
    let from_zero_percent = y_percent && !p.y_scale.is_log() && p.y_ladder.domain().is_some_and(|(a, b)| a.min(b) == 0.0) && threshold_rules(&p.y_ladder)?;
    // A normalized pile is always `[0, 1]`: both rules draw whenever the grid's threshold does, a
    // centered one's zero is its centerline, no baseline.
    let baselines = match piled.as_ref().map(|piled| piled.stack.mode()) {
        Some(StackMode::Normalize) => {
            let thresholds = threshold_rules(&p.y_ladder)? && !independent;
            Baselines {
                zero: thresholds,
                unity: thresholds,
                x_threshold: false,
                x_unity: false,
            }
        }
        Some(StackMode::Center) => Baselines {
            zero: false,
            unity,
            x_threshold: false,
            x_unity: false,
        },
        _ => Baselines {
            zero: !independent && (from_zero_percent || zero_rule(&p.y_ladder, y_zero, &if implicit_zero { shared.iter().copied().chain([0.0]).collect() } else { shared.clone() })?) && !layers::baseline_outside_domain(&y_axis.domain),
            unity,
            x_threshold: false,
            x_unity: false,
        },
    };
    let base_gradient = numeric_color
        .as_ref()
        .map(|(scale, _, field, format, _)| Ok::<_, Diagnostic>(bound::LayerGradient { entries: scale.symbol_ladder(context, format)?, title: display_text::field_title(field, &field_labels).map_err(diag::err_internal)?, unlisted_line: false, bar: None, authored: false, format: Some(format.clone()) }))
        .transpose()?;
    let (series, legends) = match colors {
        Some(colors) => {
            let names: Vec<String> = listed.iter().map(|slot| colors.series[seated[*slot]].display.clone()).collect();
            let entries = listed.iter().zip(&names).map(|(slot, label)| LegendEntry { series: *slot, label: label.clone() }).collect();
            // A click hides series only where the theme shows a hover emphasis, since nothing else
            // shows an entry hidden (`LegendView::of`).
            // A fold's series are measures, which no legend view hides; a normalized stack's view cannot hide series without refitting its shares (`LegendView::of`).
            // A faceted chart's legend only previews: the engine gives it no view, so no entry presses; a strip's chart presses none either.
            // A link that sets a declared variable from the color is the legend's view (`LegendView::of`): a click writes that variable,
            // its entries in option order. A link to an undeclared variable has no view.
            let by_color = link.and_then(|(template, _)| board_model::primitives::link_setter(template)).filter(|(_, channel)| *channel == "color");
            let declared = linked_variable;
            let mut entries: Vec<LegendEntry> = entries;
            if let Some(variable) = &declared {
                entries.sort_by_key(|entry| variable.domain().iter().position(|option| *option == entry.label).unwrap_or(usize::MAX));
            }
            let top_down = if pile.is_some() && declared.is_none() && derived.legend.base.values.is_none() { entries.iter().map(|entry| entry.series).collect() } else { Vec::new() };
            let mut toggle = (p.style.charts.hover_emphasis.visible && !normalized && fold.is_none() && seated.len() >= 2 && fields.multiples.is_none() && fields.support_table.is_none() && (by_color.is_none() || declared.is_some())).then(|| Toggle {
                param: format!("_dct_legend_{}", placed.public_id),
                domain: seated.iter().map(|seat| colors.series[*seat].display.clone()).collect(),
                keys: entries.iter().map(|entry| entry.label.clone()).collect(),
                held: view.as_ref().and_then(Variable::held).map(<[String]>::to_vec),
                recede: (cartesian::hex(derived.frame.canvas), p.style.charts.hover_emphasis.recede_contrast),
                declared: None,
            });
            if let (Some(toggle), Some(variable)) = (toggle.as_mut(), declared) {
                toggle.param = variable.param.clone();
                toggle.held = variable.held().map(<[String]>::to_vec);
                toggle.domain = variable.domain().to_vec();
                toggle.declared = Some(variable);
            }
            let legend = Legend { folds: false, title: color_title.clone(), entries, sections: Vec::new(), top_down, circles: Vec::new(), toggle, stamps_series: false };
            (seated.iter().map(|seat| colors.series[*seat].clone()).collect(), vec![legend])
        }
        None => {
            let name = p.y_name(!layers.is_empty())?;
            let series = match &numeric_color {
                None => vec![single_series(placed, y_field, &name, &derived)?],
                Some((scale, first, _, _, by_row)) => {
                    let painted = |fill: &str| cartesian::painted_series(y_field, &name, &derived, color::parse_css_color(fill).map_err(diag::err_internal)?, placed.ink());
                    match &by_panel {
                        None => vec![painted(first)?],
                        Some(panel_of) => (0..partition.panels.len())
                            .map(|panel| {
                                // A panel whose color cells are all null keeps the chart's own series fill.
                                match by_row.iter().zip(panel_of).find_map(|(value, row_panel)| value.filter(|_| *row_panel == panel)) {
                                    Some(value) => painted(&scale.fill(value)),
                                    None => painted(&placed.pattern_ink()?),
                                }
                            })
                            .collect::<Result<Vec<_>, _>>()?,
                    }
                }
            };
            (series, Vec::new())
        }
    };
    let (series, legends, layer_marks, layered_rail_bound, layer_scales, pin_warnings, header_inks, layer_names) = if layers.is_empty() {
        (series, legends, Vec::new(), None, Vec::new(), Vec::new(), IndexMap::new(), Vec::new())
    } else {
        let canvas = cartesian::hex(derived.frame.canvas);
        let base_entries = layers::base_entries(&series);
        let base_names: Vec<String> = series.iter().map(|series| series.display.clone()).collect();
        let board_colors = layers::board_colors(color_field.and_then(|field| crate::category_colors::scale_for(scales, field, &palette)), &palette)?;
        let styles = layers
            .iter()
            .map(|layer| match layer {
                Layer::Line(line) => Ok(Drawn::Line(Box::new(layer_style(placed, line, band_x)?))),
                Layer::Scatter(scatter) => {
                    let mut dots = layers::scatter_dots(placed, scatter, "line")?;
                    // Dots of the chart's own measure are more of its marks: unasked, they print the chart's labels.
                    let asked = scatter.style.as_ref().is_some_and(|style| style.marks.point.labels.base.visible.is_some());
                    if !asked && scatter.base.y.as_deref().is_some_and(|y| y_fields.contains(&y)) {
                        dots.labels = own_labels.cloned();
                    }
                    Ok(Drawn::Dots(Box::new(dots)))
                }
                Layer::Area(area) => {
                    let marks = super::bar::layer_area_marks(placed, area)?;
                    Ok(Drawn::Area(Box::new(super::area::layer_style(&marks, band_x)?), super::area::layer_drawn_labels(&marks).map(Box::new)))
                }
                Layer::Bar(bar) => Ok(Drawn::Bars(Box::new(super::bar::layer_bar_marks(placed, bar)?))),
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        let names = layers.iter().zip(&layer_ys).map(|(layer, y)| layers::layer_name(placed.layer_label(context, id, layer.base().label.as_deref(), run)?.as_deref(), y, &field_labels)).collect::<Result<Vec<_>, Diagnostic>>()?;
        let mut asks = Vec::with_capacity(layers.len());
        for (((style, name), color), layer) in styles.iter().zip(&names).zip(layer_colors).zip(layers.iter()) {
            // The layer's own ink is its marks' authored color: a line's stroke, a scatter's point; else the scale's.
            let own = match style {
                Drawn::Line(style) => layers::authored_ink(&style.ink),
                Drawn::Area(..) => None,
                Drawn::Bars(bar) => super::bar::layer_bar_ink(bar),
                Drawn::Dots(dots) => dots.own.clone(),
            };
            asks.push(layers::InkAsk { has_y: true, name: Some(name.clone()), own, color, palette: layers::layer_palette(placed, *layer)? });
        }
        let layer_palette = palette.clone();
        let inks = layers::layer_inks(&asks, &layers::LayerBase { shared: true, series: base_entries, known: Vec::new() }, (&layer_palette, &gray), &board_colors, &crate::authored_pins(board)?, &cartesian::hex(placed.single_series_fill()?), placed.public_id)?;
        let claimants: Vec<layers::Claimant> = layers.iter().zip(names.iter().cloned()).zip(inks).zip(&asks).map(|(((layer, name), ink), ask)| layers::Claimant { name, ink, legend: layer.base().key, paletted: ask.palette.is_some() }).collect();
        // An annotation naming a layer's column styles itself in that layer's ink, which is claimed only now.
        if annotation::names_a_column(authored, &layer_ys) {
            let claimed_inks: Vec<layers::LayerInk> = claimants.iter().map(|claimant| claimant.ink.clone()).collect();
            (annotations, annotation_gaps) = bake_annotations(Some(&claimed_inks))?;
            if !independent {
                annotation::retext(context, &mut annotations, placed.public_id, &cartesian::annotation_format(&y_axis)?, p.formats(context))?;
            }
        }
        // The base's entries keep the order its legend lists them in (by the value each series ends on).
        let entries = match legends.first() {
            Some(base) => base.entries.clone(),
            None => series.iter().enumerate().take(if by_panel.is_some() { 1 } else { series.len() }).map(|(index, s)| LegendEntry { series: index, label: s.display.clone() }).collect(),
        };
        let (layer_scales, pin_clips, pin_warnings) = if pinned {
            let owns: Vec<layer_axis::Own<'_>> = layers.iter().zip(&layer_values).zip(&layer_starts).zip(&claimants).zip(&declared).enumerate().map(|(at, ((((layer, values), starts), claimant), declared))| layer_axis::Own { layer: *layer, name: &claimant.name, values: { let own: Vec<f64> = values.iter().chain(starts).flatten().copied().collect(); let pins = annotation::y_values(&annotations.iter().flatten().filter(|annotation| annotation.layer == Some(at)).cloned().collect::<Vec<_>>(), annotation::extent_of(&own)); own.into_iter().chain(pins).collect() }, ink: claimant.ink.ink.as_deref(), declared: declared.as_ref() }).collect();
            let (clips, warned) = (owns.iter().map(layer_axis::clips).collect::<Vec<_>>(), layer_axis::outside_domain_warnings(placed.public_id, &owns));
            (layer_axis::own_axes(&p, family, (&y_axis.format, y_axis.composed), (&mut axis_styles, &mut y_shown), placed, &canvas, &owns, false)?, clips, warned)
        } else {
            // Layers on the base's own axis share its title, which joins theirs (`line/layout.rs`).
            y_shown = y_shown.map(|title| layers::merged_axis_title(title, p.fields.y_label.is_some(), claimants.iter().map(|claimant| claimant.name.clone())));
            let compared: Vec<_> = layers.iter().copied().zip(layer_ds.iter().copied()).collect();
            let shared = layer_axis::shared_scale_mismatch(placed.public_id, measures.is_none().then_some((source, y_field)), &compared, fields.shared.base.query.as_ref(), &y_axis.domain);
            (Vec::new(), vec![false; layers.len()], shared.into_iter().collect())
        };
        // A hidden legend names no series, so a `source:` header takes the ink of the mark that reads its measure.
        let seen = super::bar::seen_inks(placed, layers.iter().copied(), &claimants)?;
        let reads: Vec<(Option<&str>, Option<String>)> = layers.iter().map(|layer| layer.base().y.as_deref()).zip(seen).collect();
        let list_y = wide_series(&fields.y);
        let base_fill = (authored_color.is_none() && !list_y).then(|| placed.single_series_ink()).transpose()?;
        let header_inks = layers::series_header_inks((!list_y).then_some(y_field), base_fill.as_deref(), &reads, derived.key_visible, &canvas, placed.ink())?;
        let claimed = layers::claim(series, entries, color_field.is_some() || list_y, layered_rail, &claimants, &canvas, placed.ink())?;
        // A layer over the base's own rows draws each of them, whichever series of a color-split base holds it.
        let base_rows: Vec<usize> = rows_of_slot.iter().flatten().copied().collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        let row_panel = row_panels_of(&partition.panels, dataset.rows.len());
        // An area layer paints under the plot clip when the shared scale leaves its zero baseline out (`layer_clip`).
        let area_clip = !pinned && layers::baseline_outside_domain(&y_axis.domain);
        let mut marks = Vec::with_capacity(layers.len());
        for (layer_no, ((((style, values), name), of), layer)) in styles.into_iter().zip(&layer_values).zip(&names).zip(&claimed.layers).zip(layers).enumerate() {
            let color_field = layer.base().color.as_ref().map(ColorColumn::as_str);
            // A layer's own format, voted over its own values, is the format its hover prints in.
            let own_values: Vec<f64> = values.iter().flatten().copied().collect();
            let own_format = layer_axis::own_format(context, &p, *layer, declared[layer_no].as_ref(), hover_register(1), &own_values)?;
            let layer_written = crate::rows::recorded_places(&layer_ds[layer_no].cell_text, layer.base().y.as_deref().as_slice());
            let layer_format = p.placed.recorded_hover(own_format.clone().unwrap_or_else(|| tooltip_format.clone()), layer_written);
            // A layer's value labels fall back on the format its axis reads in, as the main mark's do: its own, else the base's.
            let label_format = own_format.unwrap_or_else(|| y_axis.format.clone()).recorded(layer_written);
            // The hover names the row's color value after the layer where its color splits it into several series (`layer_series_text`).
            // The layer's own legend names a gradient's values, so its hover does not.
            let promoted = matches!(of, layers::LayerSeries::ByValue { values, gradient: false, .. } if values.len() > 1);
            let at = &layer_x[layer_no];
            // A row of a layer's own query with no x is dropped drops it.
            let mut layer_rows: Vec<usize> = if at.own { (0..values.len()).filter(|&row| at.at(&x, row).is_some()).collect() } else { base_rows.clone() };
            let ds = layer_ds[layer_no];
            // A bar layer's segment spans its band's pile, a negative one's far end its lower (`LayerRead::pile`); a colored layer's series
            // pile from the baseline in Vega-Lite's descending order and paint band by band.
            let ranged = matches!(layer, Layer::Bar(bar) if bar.y_start.is_some());
            let spans: HashMap<usize, (f64, f64)> = match (&style, color_field) {
                (Drawn::Bars(_), _) if ranged => HashMap::new(),
                (Drawn::Bars(_), field) => {
                    let baseline_first = match field {
                        None => vec![None],
                        Some(field) => layers::layer_series_order(&layers::layer_color_values(&ds.rows, field), ds.rows.iter().any(|row| layers::layer_color_of(row, field).is_none())),
                    };
                    if field.is_some() {
                        layer_rows.sort_by_key(|&row| at.at(&x, row).map(|pos| match pos { Pos::Band(slot) => slot, _ => 0 }));
                    }
                    layers::layer_piles(&ds.rows, layer.base().x.as_deref().unwrap_or(p.x_field), field, layer_ys[layer_no], &baseline_first, false).into_iter().filter_map(|pile| Some((pile.row?, pile.span))).collect()
                }
                _ => HashMap::new(),
            };
            let sliced = layer.shares_rows(fields.shared.base.query.as_ref());
            let layer_open = link.map_or(LinkOpen::Page, |(_, open)| open);
            let datums = layer_rows
                .iter()
                // A dot layer draws no dot for a null value, where a line's path breaks.
                .filter(|&&row| matches!(style, Drawn::Line(_) | Drawn::Area(..)) || (values[row].is_some() && (!ranged || layer_starts[layer_no][row].is_some())))
                .map(|&row| {
                    let y = values[row];
                    let value = color_field.and_then(|field| layers::layer_color_of(&ds.rows[row], field));
                    let series = of.of(value.as_deref())?;
                    let head = if promoted { format!("{name}: {}", value.as_deref().unwrap_or(layers::NULL_COLOR_TEXT)) } else { name.clone() };
                    let entries = match y {
                        Some(y) => vec![TooltipEntry { title: name.clone(), value: layer_format.paint_hover(locale, y)? }],
                        None => Vec::new(),
                    };
                    let (y0, y1) = match (spans.get(&row), y) {
                        // A ranged segment spans its row's start to its end.
                        _ if ranged => (layer_starts[layer_no][row].expect("a drawn ranged row has its start"), y.expect("a drawn ranged row has its end")),
                        (Some(&(lower, upper)), Some(y)) if y < 0.0 => (upper, lower),
                        (Some(&span), _) => span,
                        (None, _) => (0.0, y.unwrap_or(0.0)),
                    };
                    Ok(Datum {
                        x: at.at(&x, row).expect("a drawn row is placed"),
                        y0,
                        y1,
                        series,
                        group: None,
                        row: RowRef(row),
                        x_null: false,
                        tooltip: Tooltip { heads: vec![TooltipHeader::plain(at.header(&x, row)), TooltipHeader::series(head)], entries },
                        // A layer links as the chart does, unless it reads a query of its own (`layer_link`).
                        href: link.filter(|_| sliced && y.is_some()).map(|(template, _)| crate::links::resolve(&crate::links::row_link(template, &link_fields, &ds.rows[row])?, run)).transpose()?,
                        defined: y.is_some() && !(faceted_by_x && sliced),
                        // An area layer never stacks: its fill runs from zero to the row's own value.
                        pile: y.filter(|_| matches!(style, Drawn::Area(..))).map(|y| (0.0, y)),
                        own: None,
                    })
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            // A layer on its own `x:` names that column in its captions (`native_label`), the base's x its title; a scatter layer's
            // captions are not described.
            let described = matches!(layer, Layer::Line(_) | Layer::Area(_)) && !tooltip_format.spec.is_empty();
            let x_title = layer.base().x.as_deref().unwrap_or(&p.x_title);
            let layer_x_field = layer.base().x.as_deref().unwrap_or(p.x_field);
            let (mark, (labels, constant)) = match (style, layer) {
                (Drawn::Line(style), Layer::Line(line)) => (Mark::Lines(LineStyle { clip: pin_clips[layer_no], link_open: layer_open, ..*style }), layer_drawn_labels(placed, line)?),
                (Drawn::Dots(dots), _) => (Mark::Dots(bound::DotStyle { clip: pin_clips[layer_no], link_open: layer_open, ..dots.style }), (dots.labels, false)),
                // A colored area layer is refused above, so a layer's fill is never scoped to a series.
                (Drawn::Area(area, labels), _) => (Mark::Areas(bound::AreaStyle { scoped: false, clip: area_clip || pin_clips[layer_no], edge: LineStyle { clip: pin_clips[layer_no], link_open: layer_open, ..area.edge.clone() }, ..*area }), (labels.as_deref().cloned(), false)),
                (Drawn::Bars(bar), _) => {
                    // A layer under the plot clip draws square (`layer_radius`).
                    let bar_clip = area_clip || pin_clips[layer_no];
                    let radius = if bar_clip { 0.0 } else { bar.border.radius };
                    let time = layer_time_bars(&x, at, ds.rows.len(), &bar);
                    // The engine spans a bucket by its own share, whatever the layer's `band_width`.
                    let band_width = if time.as_ref().is_some_and(|time| time.sizing == bound::TimeSizing::Bucket) { crate::plot::bar_width::DEFAULT_BAND_WIDTH } else { bar.band_width };
                    let Layer::Bar(bar_layer) = layer else { unreachable!("a bar layer draws bars") };
                    let described = !tooltip_format.spec.is_empty();
                    let describe = |datum: &Datum, row: &serde_json::Map<String, serde_json::Value>| described.then(|| layers::layer_caption(x_title, datum, || crate::rows::row_str(row, layer_x_field), name)).transpose();
                    let labels = super::bar::layer_value_labels(context, &super::bar::LayerLabelsOf { prelude: &p, run, rows: &ds.rows, datums: &datums, describe: &describe, locale, format: &label_format }, bar_layer, &bar)?;
                    let bars = bound::BarStyle { double_stroke: radius > 0.0 && !ranged, ranged, radius, link_open: layer_open, band_width, time, numeric: layer_numeric_bars(&x, at, ds.rows.len(), &bar), labels, ..super::bar::plain_bar_style(&bar)? };
                    (Mark::BarLayer(Box::new(bound::BarLayerMark { bars, split: matches!(of, layers::LayerSeries::ByValue { .. }), clip: bar_clip })), (None, false))
                }
                (Drawn::Line(_), _) => unreachable!("a line layer draws lines"),
            };
            let captions = labels
                .as_ref()
                .map(|labels| {
                    let described_as = |datum: &Datum, row: &serde_json::Map<String, Value>| described.then(|| layers::layer_caption(x_title, datum, || crate::rows::row_str(row, layer_x_field), name)).transpose();
                    layer_labels(labels, placed, &p, (locale, &label_format), &ds.rows, &datums, (sliced.then_some(&row_panel[..]), partition.panels.len()), described_as, *layer, constant)
                })
                .transpose()?
                .flatten();
            marks.push((mark, datums, captions));
        }
        // The rail names the base, then each layer that keeps its key, at the last value each holds along the shared x; a repeated name
        // keeps its first place and takes the later value.
        // A layer over no rows claims no series and takes no slot.
        let layer_series = claimed.layers.iter().map(|of| of.series().first().copied()).collect::<Vec<_>>();
        // A layer reads the source rows, the rail's slots the folded ones of a list `y:`.
        let rail_values: Vec<Vec<Option<f64>>> = match &wide {
            Some(wide) => {
                let from: Vec<usize> = crate::wide::unfold_wide_indexed(&source.rows, wide.measures, wide.dimension).into_iter().map(|(from, _)| from).collect();
                layers.iter().zip(&layer_values).map(|(layer, values)| if !layer.shares_rows(fields.shared.base.query.as_ref()) { values.clone() } else { from.iter().map(|&row| values[row]).collect() }).collect()
            }
            None => layer_values.clone(),
        };
        // The engine ranks the x column in place before it reads a rail's ends, so a layer plotting the x column itself ends where the
        // last x ranks on the axis (`x_ranked_rows`).
        let rail_values: Vec<Vec<Option<f64>>> = if wide.is_some() {
            rail_values
        } else {
            let mut distinct: Vec<f64> = x.order.iter().copied().filter(|at| at.is_finite()).collect();
            distinct.sort_by(f64::total_cmp);
            distinct.dedup();
            layers
                .iter()
                .zip(rail_values)
                .map(|(layer, values)| {
                    if layer.base().y.as_deref() == Some(p.x_field) && layer.shares_rows(fields.shared.base.query.as_ref()) {
                        x.order.iter().map(|at| distinct.iter().position(|seen| seen == at).map(|rank| rank as f64)).collect()
                    } else {
                        values
                    }
                })
                .collect()
        };
        let named = std::iter::once((claimed.series[0].display.clone(), 0, &y_values)).chain(layers.iter().zip(names.iter().cloned()).zip(layer_series).zip(&rail_values).filter(|(((layer, _), _), _)| layer.base().key).filter_map(|(((_, name), series), values)| Some((name, series?, values))));
        let mut ends: Vec<(String, usize, f64)> = Vec::new();
        for (name, series, values) in named {
            let Some(anchor) = rows_of_slot[0].iter().rev().find_map(|&row| values.get(row).copied().flatten()) else { continue };
            match ends.iter_mut().find(|(seen, _, _)| *seen == name) {
                Some(end) => end.2 = anchor,
                None => ends.push((name, series, anchor)),
            }
        }
        let rail = layered_rail
            .then(|| -> Result<bound::Rail, Diagnostic> {
            let rail_palette: Vec<String> = layer_palette.iter().cloned().chain(layers.iter().map(|layer| layers::layer_palette(placed, *layer)).collect::<Result<Vec<_>, _>>()?.into_iter().flatten().flatten()).collect();
            let companions = rail_palette.iter().map(|c| color::mark_ink(c, &canvas, placed.ink())).collect::<Result<Vec<_>, _>>().map_err(diag::err_internal)?;
            let ends = ends
                .into_iter()
                .map(|(_, series, anchor)| {
                    let fill = claimed.series[series].paint.rgba();
                    let ink = layers::companion_for_fill(&cartesian::hex(fill), &rail_palette, &companions);
                    Ok(bound::RailEnd { series, anchor, value: cartesian::rail_text(context, &y_axis, anchor)?, alone: String::new(), ink: color::parse_css_color(&ink).map_err(diag::err_internal)? })
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            // A pile cascades its layered rail over the stack's own range, each end anchored at its raw value.
            let cascade = piled.as_ref().map(|piled| crate::stack::stacked_cascade_bounds(piled.stack.mode() == StackMode::Normalize, piled.stack.tallest()));
            let direct = placed.direct_key()?;
                    Ok(bound::Rail { below: false, shows_values: false, values_only: false, keyed: false, cascade, toggle: None, field: Some("__label".to_string()), label_offset: direct.offset, strip_height: direct.height, font: direct.font, more_ink: crate::derived::secondary_ink(placed.style)?, page_runtime: run.env.page_runtime, ends, early: Vec::new() })
            })
            .transpose()?;
        // Under `multiples:` the rail is off and one legend above the panels names the base and each layer.
        let faceted = fields.multiples.is_some();
        let legends = if layered_rail {
            Vec::new()
        } else {
            // An area or scatter layer's entries draw as circles beside the strokes (`FadedCircle`); the layers' color fields join one title.
            let circles = layers.iter().zip(&claimed.layers).filter(|(layer, _)| layer.layer_type().legend_circle()).flat_map(|(_, of)| of.series()).collect();
            let fields = layers.iter().zip(&claimed.layers).filter(|(layer, of)| layer.base().key && !of.is_gradient()).filter_map(|(layer, _)| layer.base().color.as_ref().map(ColorColumn::as_str));
            let hidden = derived.legend.base.title.visible == Engine::Value(false);
            let base_title = legends.first().and_then(|legend| legend.title.clone()).unwrap_or_default();
            let title = Some(layers::merged_legend_title(base_title, color_field.is_some(), fields, hidden)).filter(|title| !title.is_empty());
            // `narrow_legend_entries`: an authored `legend.values` narrows and orders the whole list, base and layers alike.
            let labels: Vec<&str> = claimed.entries.iter().map(|entry| entry.label.as_str()).collect();
            let entries = legend_order(derived.legend.base.values.as_deref(), &labels, None).into_iter().map(|pick| claimed.entries[pick].clone()).collect();
            let layer_entries: Vec<LayerEntry<'_>> = layers
                .iter()
                .zip(&names)
                .zip(&layer_ys)
                .zip(&asks)
                .map(|(((layer, name), y), ask)| LayerEntry { label: name.clone(), y, legend: layer.base().key, own_values: layers::own_values(&ask.color) })
                .collect();
            let wide = measures.as_deref().map(|measures| crate::legend::wide_entries(measures, color_field, &source.rows, &field_labels)).transpose()?;
            let base = crate::legend::LayeredBase { chart_id: placed.public_id, wide, color: color_field.map(|field| (field, base_names)), name: &p.y_name(true)?, y: y_field, quantitative_y: true };
            // A layered chart's `legend.values` warns beside a direct key too: its rail names the base alone, never the layers' entries.
            let layered_values = derived.legend.base.values.as_deref().filter(|_| derived.key_visible);
            legend_warning = crate::legend::layered_warning(&base, layered_values, &layer_entries, &field_labels)?;
            let top_down = legends.first().filter(|_| derived.legend.base.values.is_none()).map_or_else(Vec::new, |base| base.top_down.clone());
            vec![Legend { folds: false, title, entries, sections: Vec::new(), top_down, circles, toggle: None, stamps_series: !faceted }]
        };
        (claimed.series, legends, marks, rail, layer_scales, pin_warnings, header_inks, names)
    };
    let mark = match (mark, labels) {
        (Mark::Areas(area), _) if area.total.is_some() => {
            let total = area.total.as_ref().expect("matched above");
            let piled = piled.as_ref().expect("a total_label is bound on a zero pile");
            let totals = total_labels(total, placed, &p, &datums, piled, &row_panels_of(&partition.panels, dataset.rows.len()), &y_axis.format.recorded(written), locale)?;
            Mark::Areas(bound::AreaStyle { edge: LineStyle { labels: Some(totals), ..area.edge.clone() }, ..area })
        }
        (Mark::Lines(style), Some(labels)) => {
            let right = axis_styles.y.first().is_some_and(|axis| axis.side == bound::Side::Right);
            let stepped = style.band_step.is_some() || matches!(style.curve, d3rs::shape::Curve::Step | d3rs::shape::Curve::StepBefore | d3rs::shape::Curve::StepAfter);
            let bound_labels = line_labels(labels, placed, &datums, &dataset.rows, &y_axis.format.recorded(written), &p, &drawn, locale, (fields.color.is_some() || wide_series(&fields.y), railed, style.width, style.point_size, !stepped, run.env.page_runtime), &row_panels_of(&partition.panels, dataset.rows.len()), &|datum| y_values[datum.row.0].unwrap_or(datum.y1), crate::value_labels::Reading::Line)?;
            let mut bound_labels = bound::LineLabels { right, ..bound_labels };
            rest_in_themed_ink(&mut bound_labels, placed);
            Mark::Lines(LineStyle { labels: Some(bound_labels), ..style })
        }
        (Mark::Areas(area), Some(labels)) => {
            let right = axis_styles.y.first().is_some_and(|axis| axis.side == bound::Side::Right);
            let measure_format = if normalized { &unpinned_format } else { &y_axis.format }.recorded(written);
            let reading = if area.flank_dot.is_some_and(|dot| dot.extremes) { crate::value_labels::Reading::Clear } else { crate::value_labels::Reading::Line };
            let mut bound_labels = line_labels(labels, placed, &datums, &dataset.rows, &measure_format, &p, &drawn, locale, (fields.color.is_some() || wide_series(&fields.y), railed && !area.stacked && !layered_rail, area.edge.width, area.edge.point_size, false, run.env.page_runtime), &row_panels_of(&partition.panels, dataset.rows.len()), &|datum| y_values[datum.row.0].unwrap_or(datum.y1), reading)?;
            // A normalized pile's labels read the format the axis had before its `.0%` pin: the raw value, as the resolve fallback does.
            // A pile's rail prints no values and a layered rail names the layers, so neither takes the last label's place (`rail_has_value`).
            // A pile's subtotals do not read as values, so only an authored position labels them.
            if area.stacked && labels_unplaced(labels) {
                bound_labels.sites.clear();
            }
            rest_in_themed_ink(&mut bound_labels, placed);
            Mark::Areas(bound::AreaStyle { edge: LineStyle { labels: Some(bound::LineLabels { right, ..bound_labels }), ..area.edge }, ..area })
        }
        (mark, _) => mark,
    };
    let mark = match (mark, link) {
        (Mark::Lines(style), Some((_, link_open))) => Mark::Lines(LineStyle { link_open, ..style }),
        (Mark::Areas(area), Some((_, link_open))) => Mark::Areas(bound::AreaStyle { edge: LineStyle { link_open, ..area.edge }, ..area }),
        (mark, _) => mark,
    };
    let mark = match (mark, link) {
        (Mark::Lines(style), Some((_, link_open))) => Mark::Lines(LineStyle { link_open, ..style }),
        (Mark::Areas(area), Some((_, link_open))) => Mark::Areas(bound::AreaStyle { edge: LineStyle { link_open, ..area.edge }, ..area }),
        (mark, _) => mark,
    };
    // The strokeDash encoding outranks the mark's own dasharray, and each series takes the list its color's slot places it at (`style_ranks`).
    let mark = match (mark, dashes) {
        (Mark::Lines(style), Some(lists)) => {
            let series_dashes = bound::style_ranks(series.iter().take(seated.len()).map(|series| series.slot)).iter().map(|rank| lists[rank % lists.len()].iter().map(|length| f64::from(*length)).collect()).collect();
            Mark::Lines(LineStyle { dash: bound::Dash::PerSeries(series_dashes), ..style })
        }
        (mark, _) => mark,
    };
    let mut patches = HashMap::new();
    for datum in &datums {
        // A stand-in is another series' row: this series has no row there, so no rule matches it.
        if of_row[datum.row.0] != seated[datum.series] {
            continue;
        }
        let patch = rules.patch(&dataset.rows[datum.row.0])?;
        if patch != MarkPatch::default() {
            patches.insert((datum.series, datum.row.0), patch);
        }
    }
    let point_ceiling = rules.point_size_ceiling();
    let mark = match mark {
        Mark::Lines(style) => Mark::Lines(LineStyle { patches, point_ceiling, ..style }),
        Mark::Areas(area) => Mark::Areas(bound::AreaStyle { edge: LineStyle { patches, point_ceiling, ..area.edge }, ..area }),
        mark => mark,
    };
    // A date an annotation anchors at past the rows joins the time axis as data does.
    let bar_end = bar_bucket_end(&x, &layers.iter().zip(&layer_x).zip(&layer_ds).filter(|((layer, _), _)| matches!(layer, Layer::Bar(_))).map(|((layer, at), ds)| (at, *ds, layer.base().x.as_deref().unwrap_or(x_field))).collect::<Vec<_>>());
    let x_kind = match x.scale {
        ScaleKind::Time(mut domain) => {
            let data = annotation::extent_of(domain.buckets.iter().map(|bucket| &bucket.at));
            domain.widen(&annotation::x_pin_days(&every_annotation, data)?)?;
            domain.anchored.extend(bar_end);
            ScaleKind::Time(domain)
        }
        // A number an annotation anchors at past the rows widens the extent before it is niced, as data does.
        ScaleKind::Linear(axis) if !axis.ordinal => {
            let pins = annotation::x_numbers(&every_annotation, (axis.domain.bounds.extent.lo(), axis.domain.bounds.extent.hi()));
            if pins.is_empty() { ScaleKind::Linear(axis) } else { number_x(kind.name(), &p, placed, xs, xs.len(), &pins, None)?.scale }
        }
        kind => kind,
    };
    let x = Scale { kind: x_kind, title: x_shown };
    let Some(board_model::chart::ChartQuery::Hoisted(query)) = &fields.shared.base.query else {
        return Err(diag::err_internal("a cartesian chart reaches bind with its query hoisted"));
    };
    let joins = (matches!(x.kind, ScaleKind::Time(_)) && pile.is_none() && layers.is_empty())
        .then(|| {
            let y_names: Vec<&str> = fold.as_ref().map_or_else(|| vec![y_field], |fold| fold.series.iter().map(|series| series.key.as_str()).collect());
            let multiples = fields.multiples.as_ref().into_iter().flat_map(|multiples| [&multiples.rows, &multiples.columns]).flatten().map(String::as_str);
            let groups: Vec<&str> = multiples.chain(color_field).collect();
            let rows = if fold.is_some() { &source.rows } else { &dataset.rows };
            let series = crate::plot::missing_periods::Series { x: x_field, groups: &groups, y_fields: &y_names, wide: fold.is_some() };
            crate::plot::missing_periods::detect(context, placed.public_id, kind.name(), rows, &series, joined == Some(true))
                .or_else(|| kind.is_line().then(|| crate::plot::missing_periods::detect_sparse(context, placed.public_id, rows, &series)).flatten())
        })
        .flatten();
    let overlap = (!kind.is_line() && pile.is_none() && layers.is_empty()).then(|| overlap_warning(placed.public_id, (&dataset.rows, &partition), (x_field, y_field, series_field), color_field, &y_axis)).flatten();
    // An authored y pair cuts a base series where it leaves the pair (layout clips it), a pile at its tops; the engine warns once per
    // chart and column over every series' values, and once per panel over its own under `multiples:`. A wide chart's column is the
    // measure each folded row came from.
    let cut_warning: Vec<Diagnostic> = match &y_axis.domain.authored {
        Some(_) => {
            let (lo, hi) = (y_axis.domain.bounds.extent.lo(), y_axis.domain.bounds.extent.hi());
            let scopes: Vec<std::collections::HashSet<usize>> = if fields.multiples.is_some() { partition.panels.iter().map(|panel| panel.rows.iter().copied().collect()).collect() } else { vec![(0..dataset.rows.len()).collect()] };
            let column = |row: usize| if fold.is_some() { crate::rows::row_str_ref(&dataset.rows[row], crate::wide::WIDE_KEY_FIELD) } else { std::borrow::Cow::Borrowed(y_field) };
            scopes.iter().flat_map(|scope| {
                let mut by_column: IndexMap<std::borrow::Cow<'_, str>, (f64, f64, bool)> = IndexMap::new();
                for datum in datums.iter().filter(|datum| datum.defined && scope.contains(&datum.row.0)) {
                    let (min, max, past) = by_column.entry(column(datum.row.0)).or_insert((f64::INFINITY, f64::NEG_INFINITY, false));
                    (*min, *max, *past) = (min.min(datum.y1), max.max(datum.y1), *past || !(lo..=hi).contains(&datum.y1));
                }
                by_column.into_iter().filter(|(_, (_, _, past))| *past).map(|(column, (min, max, _))| crate::layer_axis::cut_warning(placed.public_id, &column, (min, max), (lo, hi), None)).collect::<Vec<_>>()
            }).collect()
        }
        None => Vec::new(),
    };
    // An authored x pair cuts the series where it leaves the pair too (layout clips it).
    let x_pinned = match x_type {
        ChannelType::Quantitative => p.x_ladder.domain().map(|pair| (pair, false)),
        ChannelType::Temporal => p.x_ladder.day_domain(kind.name())?.map(|(low, high)| ((low.unwrap_or(f64::NEG_INFINITY), high.unwrap_or(f64::INFINITY)), true)),
        _ => None,
    };
    let x_cut_warning = match x_pinned {
        Some((pair, dated)) => crate::layer_axis::x_cut_warning(placed.public_id, x_field, datums.iter().filter(|datum| datum.defined).filter_map(|datum| match &datum.x {
            Pos::Num(x) => Some(*x),
            Pos::Time(instant) if !instant.nan => Some(instant.pos),
            _ => None,
        }), pair, dated)?,
        None => None,
    };
    let support = fields.support_table.as_ref().map(|table| crate::support_table::bind(context, table, support_style, crate::support_table::Site { chart_id: placed.public_id, category_axis: crate::support_table::CategoryAxis::Horizontal, stacked: pile.is_some(), link_open: board_model::primitives::LinkOpen::Page, fonts: &placed.style.fonts, ribbon_rows: false, stage_ink: None, prefold: fold.as_ref().map(|_| (&source.rows[..], y_fields.len())), cell_text: if fold.is_some() { &source.cell_text } else { &dataset.cell_text } }, &dataset.rows, &p, &y_fields, &header_inks, board, query, color_field, &x, &series, pile_order.as_deref().map_or(crate::support_table::SeriesOrder::LastYAscending, crate::support_table::SeriesOrder::Baseline), strip_color_title, None)).transpose()?;
    let percent_reads_raw = (matches!(kind, Kind::Area) && normalized && unpinned_format.spec.contains('%')).then(|| {
        let measures = wide.as_ref().map_or_else(|| y_field.to_string(), |wide| wide.measures.join(", "));
        let panels: Vec<&[usize]> = partition.panels.iter().map(|panel| panel.rows.as_slice()).collect();
        crate::checks::normalize_percent_reads_raw(placed.public_id, &unpinned_format.spec, &measures, (x_field, y_field), &dataset.rows, &panels)
    }).flatten();
    // `temporal_single_point.py`: one row on a time x draws one point, no line or area.
    let single_point = (source.rows.len() == 1 && matches!(x.kind, ScaleKind::Time(_))).then(|| diag::warn_temporal_single_point(placed.public_id, kind.name()).at_path(diagnostic::ModelPath(vec!["charts".into(), placed.public_id.into(), "x".into()])).with_field(x_field));
    let local_expr = time::local_time_label_expr(context, placed.public_id, fields, p.x_field, kind.name(), &p.x_ladder, dataset, (false, wide.is_none() && literal_step))?;
    // A link that sets a variable from the color links each legend entry as its series' marks; only an area's entries recede, a line
    // being too thin for a static recede to read. A held value no mark links to selects nothing.
    let setter_link = link.filter(|_| color_field.is_some() && base_gradient.is_none()).and_then(|(template, _)| {
        board_model::primitives::link_setter(template).filter(|(_, channel)| *channel == "color").map(|(name, _)| bound::SetterLink {
            template: template.to_string(),
            held: crate::pie::held_value(run, name).filter(|held| {
                let selected = crate::links::expand_channels(template, |_| Ok::<_, std::convert::Infallible>(held.clone())).unwrap_or_else(|never| match never {});
                datums.iter().any(|datum| datum.href.as_ref().is_some_and(|href| href.as_str() == selected))
            }),
            recede_contrast: Some(&p.style.charts.hover_emphasis).filter(|hover| hover.visible && !kind.is_line()).map(|hover| hover.recede_contrast),
            canvas: cartesian::hex(derived.frame.canvas),
        })
    });
    // Last, so nothing above reads a reversal as a pinned domain that cuts the data.
    if p.y_ladder.reverse() {
        for axis in std::iter::once(&mut y_axis).chain(panel_axes.iter_mut()) {
            axis.domain.reverse();
        }
    }
    Ok(Plotted::Drawn(Box::new(Lines {
        value_format: tooltip_format.clone(),
        measure: p.y_title.clone(),
        export: bound::Export {
            y_zero: Some(y_zero),
            y_zero_unbaked: zero::abstains(
                p.y_ladder.zero_setting(),
                &verdict_values,
                kind.is_line(),
            ),
            ..export
        },
        preferred_width: placed.style.charts.preferred_width,
        view_width: facets::view_width(placed.style, if x_type == ChannelType::Nominal { facets::ViewScale::Discrete } else { facets::ViewScale::Continuous }),
        rows: dataset.rows.len(),
        mark,
        x,
        y: std::iter::once(y_axis).chain(panel_axes).map(|axis| Scale { kind: ScaleKind::Linear(axis), title: y_shown.clone() }).collect(),
        series,
        legends,
        support,
        datums,
        partition,
        baselines,
        axis_styles,
        derived,
        diagnostics: crate::restated::axes(&p.tiers, [&p.x_ladder, &p.y_ladder], placed.public_id)
            .into_iter()
            .chain(crate::restated::hidden_titles(&p, family, pinned))
            .chain(crate::checks::one_color_palette(placed, family)?)
            .chain(local_expr)
            .chain(single_point)
            .chain(percent_reads_raw)
            .chain((x_type == ChannelType::Nominal).then(|| crate::checks::too_many_x_categories(placed.public_id, x_field, &dataset.rows, false)).flatten())
            .chain(crate::checks::too_many_color_categories(placed.public_id, match &measures { Some(measures) => Some(crate::checks::Series::Wide { measures, dimension: fields.color.as_ref().map(ColorColumn::as_str) }), None => color_field.map(crate::checks::Series::Field) }, dataset, palette_len))
            .chain(crate::checks::series_labels_repeat_word(placed.public_id, fields, match &measures { Some(measures) => Some(crate::checks::Series::Wide { measures, dimension: fields.color.as_ref().map(ColorColumn::as_str) }), None => color_field.map(crate::checks::Series::Field) }, dataset))
            .chain(annotation_gaps)
            .chain(legend_warning)
            .chain(overlap)
            .chain(cut_warning)
            .chain(x_cut_warning)
            .chain(pin_warnings)
            .chain(joins)
            .chain(paint_order.map(|only| crate::layer_x::paint_order_warning(placed.public_id, x_field, &only)))
            .collect(),
        annotations,
        overlay_x,
        layer_marks,
        layer_names,
        magnitude_colored: base_gradient.is_some(),
        layer_gradients: base_gradient.into_iter().chain(layer_gradients).collect(),
        held_view: if view.as_ref().is_some_and(Variable::is_held) { crate::legend_view::chart_view(run, placed.public_id)? } else { None },
        narrows,
        declined_rail,
        legend_beside_rail: declined_rail && layers.iter().any(|layer| layer.base().key),
        layer_ys: layer_scales,
        layered_rail: layered_rail_bound,
        cascade: piled.as_ref().map(|piled| crate::stack::stacked_cascade_bounds(piled.stack.mode() == StackMode::Normalize, piled.stack.tallest())),
        pattern,
        link: setter_link,
    })))
}

/// `WARN-AREA-UNSTACKED-READS-AS-STACKED` for an unstacked area of overlapping series that never trade places
///. A chart that splits into no series has none to judge.
fn overlap_warning(chart: &str, (rows, partition): (&[serde_json::Map<String, Value>], &Partition), (x, value, series): (&str, &str, Option<&str>), color: Option<&str>, y_axis: &bound::ValueAxis) -> Option<Diagnostic> {
    let series = series?;
    let panels: Vec<&[usize]> = partition.panels.iter().map(|panel| panel.rows.as_slice()).collect();
    let judged = overlap::judge(rows, &panels, &overlap::Fields { x, series, value }, &y_axis.domain)?;
    // A wide chart with no `color:` names its series by `y`, and one with a `color:` by that column (`chart_series`).
    let (key, field) = color.map_or(("y", "y"), |color| ("color", color));
    Some(
        Diagnostic::new(&codes::WARN_AREA_UNSTACKED_READS_AS_STACKED, [("chart_id", chart.into()), ("count", judged.count.into()), ("field", field.into())])
            .at_path(diagnostic::ModelPath(vec!["charts".into(), chart.into(), key.into()]))
            .with_fix(judged.remedy()),
    )
}

/// A pile built over a chart's rows, and the x column each row stands in. A panel piles its own columns, each series over
/// its own x (`multiples:` partitions the rows before Vega-Lite stacks them); one stack spans every panel's columns, so a
/// shared scale reaches the tallest of them.
struct Piled {
    stack: Stack,
    /// Per row: its global column.
    columns: Vec<usize>,
    /// Per global column: its first row, which stands in for the cell a series leaves out there.
    leads: Vec<usize>,
    /// Per panel: the global columns it holds.
    panels: Vec<std::ops::Range<usize>>,
}

impl Piled {
    /// `rows` (one series' rows, one per column it holds, in x order) with a stand-in row at every column of the
    /// panels it draws in that it lacks: the engine's impute pass gives that cell a zero wedge, which keeps the band's
    /// run unbroken. A stand-in is a row of another series, so its datum is told apart by its seat.
    fn walk(&self, rows: &[usize]) -> Vec<usize> {
        let mut walked = Vec::new();
        for columns in &self.panels {
            // `rows` run in x order across every panel, so a panel's own are picked out of them.
            let mut own = rows.iter().copied().filter(|&row| columns.contains(&self.columns[row])).peekable();
            if own.peek().is_none() {
                continue;
            }
            for column in columns.clone() {
                walked.push(own.next_if(|&row| self.columns[row] == column).unwrap_or(self.leads[column]));
            }
        }
        walked
    }
}

/// `pile`'s series piled over the x columns of each panel, one cell per series and column. The engine imputes a null or
/// absent cell as a zero wedge and piles a negative below zero. `of_row` is each row's series seat, which is its place in
/// the baseline order; `panel_of` each row's panel.
fn pile_up(pile: &Pile, ys: &[Option<f64>], order: &[usize], x: &PlacedX, (of_row, panel_of): (&[usize], &[usize]), names: Vec<String>, panels: usize) -> Result<Piled, Diagnostic> {
    let mut keys: Vec<Vec<f64>> = vec![Vec::new(); panels];
    for &row in order {
        keys[panel_of[row]].push(x.same[row]);
    }
    let mut ranges = Vec::with_capacity(panels);
    let mut offset = 0;
    for panel_keys in &mut keys {
        panel_keys.sort_by(f64::total_cmp);
        panel_keys.dedup();
        ranges.push(offset..offset + panel_keys.len());
        offset += panel_keys.len();
    }
    let mut columns = vec![0; ys.len()];
    let mut leads = vec![usize::MAX; offset];
    let mut cells = vec![vec![0.0; offset]; names.len()];
    for &row in order {
        let panel = panel_of[row];
        let column = ranges[panel].start + keys[panel].binary_search_by(|key| key.total_cmp(&x.same[row])).expect("a drawn row's x is one of its panel's columns");
        columns[row] = column;
        leads[column] = leads[column].min(row);
        cells[of_row[row]][column] = ys[row].unwrap_or(0.0);
    }
    let rows: Vec<(usize, usize, f64)> = cells.iter().enumerate().flat_map(|(seat, held)| held.iter().enumerate().map(move |(column, value)| (seat, column, *value))).collect();
    let mut stack = Stack::new(pile.mode, names, offset, &rows, None).map_err(diag::err_internal)?;
    if pile.mode == StackMode::Center && panels > 1 {
        stack.centered_by_group(&ranges);
    }
    Ok(Piled { stack, columns, leads, panels: ranges })
}

/// Where each row stands on the x scale the chart's x column draws, and what its hover opens with.
pub(crate) struct PlacedX {
    pub(crate) scale: ScaleKind,
    /// Per row: its position on the scale; `None` for a row a date axis has no bucket for (a null x),
    /// which draws nothing though its y still counts toward the y domain.
    pub(crate) at: Vec<Option<Pos>>,
    /// Per row: the hover header.
    pub(crate) header: Vec<String>,
    /// Per row: the key the path runs in ascending order of.
    order: Vec<f64>,
    /// Per row: the key two rows of one piled series may not share (`pile_up`); a plain line draws them all.
    same: Vec<f64>,
}

/// The scale `x` draws on, read off the data; a chart with no rows has none to read and its frame is
/// drawn over a time x, unless layers draw beside it: the engine then builds a discrete x from the layers' values alone.
/// A text column that reads as numbers refuses by name; a nominal x of no text is `ERR-LINE-X-NOT-PLOTTABLE`.
fn x_channel(id: &ChartId, fields: &CartesianChartFields, run: &RunResult, layered: bool) -> Result<ChannelType, Diagnostic> {
    let x_field = fields.x.as_ref().expect("`positional::bound` names a cartesian chart's `x:`").as_str();
    let dataset = cartesian::dataset(id, fields, run)?;
    if dataset.rows.is_empty() {
        return Ok(if layered { ChannelType::Nominal } else { ChannelType::Temporal });
    }
    let kind = field_kind(&dataset.schema, &dataset.rows, x_field)?;
    let channel = channel_type(kind, Role::Dimension, x_field)?;
    if channel == ChannelType::Nominal && !matches!(kind, ColumnKind::Text { .. }) {
        // The engine draws a boolean x on a number axis, whose caption fails on the first value; a list or struct x crashes it,
        // and an all-null one is `ERR-LINE-X-NOT-PLOTTABLE`.
        let ColumnKind::Boolean = kind else {
            let found = if kind == ColumnKind::Empty { "no value" } else { "times of day, bytes, JSON, lists or structs" };
            return Err(diag::err_line_x_not_plottable(x_field, found));
        };
        let first = dataset.rows[0][x_field].as_bool().map_or(String::new(), |flag| flag.to_string());
        return Err(diag::err_engine_refused(format!("axis aria: x value {first:?} is not a number")));
    }
    Ok(channel)
}

fn measures_of(fields: &CartesianChartFields) -> Option<Vec<String>> {
    match &fields.y {
        Some(Columns::Many(measures)) => Some(measures.iter().map(|measure| measure.as_str().to_string()).collect()),
        _ => None,
    }
}

/// The `axis_x.type` the board authors over a number x, when it reads the numbers as categories: `nominal` or `ordinal`.
fn numbers_typed(fields: &CartesianChartFields, board: &Board, measures: Option<&[String]>, placed: &Placed<'_>) -> Result<Option<&'static str>, Diagnostic> {
    let prelude = match measures {
        Some(measures) => Prelude::wide(fields, board, ChannelType::Quantitative, ChannelType::Quantitative, measures, placed),
        None => Prelude::of(fields, board, ChannelType::Quantitative, ChannelType::Quantitative, placed),
    }?;
    Ok(match prelude.x_ladder.x_type() {
        Some("nominal") => Some("nominal"),
        Some("ordinal") => Some("ordinal"),
        _ => None,
    })
}

fn forced_temporal(fields: &CartesianChartFields, board: &Board, measures: Option<&[String]>, placed: &Placed<'_>) -> Result<bool, Diagnostic> {
    let prelude = match measures {
        Some(measures) => Prelude::wide(fields, board, ChannelType::Temporal, ChannelType::Quantitative, measures, placed),
        None => Prelude::of(fields, board, ChannelType::Temporal, ChannelType::Quantitative, placed),
    }?;
    Ok(prelude.x_ladder.reads_text_as_time())
}

/// An authored `type: nominal` over a column every cell of which is a date: the engine keeps the time scale and its ticks, and Vega's
/// overlap pass thins their labels, where any other column the law reads as nominal is a band of its texts.
fn nominal_dates(context: &Context, id: &ChartId, fields: &CartesianChartFields, run: &RunResult, family: &str, p: &Prelude<'_>) -> Result<bool, Diagnostic> {
    if p.x_ladder.x_type() != Some("nominal") {
        return Ok(false);
    }
    let dataset = cartesian::dataset(id, fields, run)?;
    Ok(time::require_dates(context, id.as_str(), dataset, p.x_field, family, &p.x_ladder).is_ok())
}

fn law_reads_nominal(context: &Context, id: &ChartId, fields: &CartesianChartFields, run: &RunResult, family: &str, p: &Prelude<'_>) -> Result<bool, Diagnostic> {
    let dataset = cartesian::dataset(id, fields, run)?;
    if dataset.rows.is_empty() {
        return Ok(false);
    }
    let (law, _) = time::x_law(context, dataset, p.x_field, family, &p.x_ladder, false)?;
    Ok(law.vl_type == crate::temporal::VegaType::Nominal)
}

/// A rule on the x column colors the labels of the x axis: a categorical x reads each band's label, a date axis tests each tick's
/// day, and every other axis refuses it (`AxisLabelRules`). A rule on another column reads the rows a label names, which a date
/// axis's ticks do not model here.
fn label_rules_on<R: mark_conditional::Rule>(mut x: PlacedX, column: &str, rules: &mark_conditional::MarkRules<R>, x_field: &str, rows: &[serde_json::Map<String, Value>], family: &str) -> Result<PlacedX, Diagnostic> {
    match &mut x.scale {
        ScaleKind::Time(domain) => {
            let row_days: Vec<f64> = rows.iter().map(|row| domain.axis.get(&crate::rows::row_str(row, x_field)).map_or(f64::NAN, |instant| instant.at)).collect();
            let time_rules = rules.time_label_rules("line", x_field, rows, (row_days, domain.unit));
            // A date axis with no calendar grain draws d3's own ticks, which name instants and no row.
            if domain.unit.is_none() {
                if let Some(other) = time_rules.columns.iter().find(|colored| colored.column != x_field) {
                    let column = &other.column;
                    return Err(diag::err_conditional_axis_label_rule(column.as_str(), "this time axis's ticks name instants, not rows; key the rule on the x column instead"));
                }
            }
            domain.label_rules = Some(time_rules);
        }
        ScaleKind::Point { domain, .. } | ScaleKind::Plateau { domain, .. } | ScaleKind::Band(domain) => {
            let texts: Vec<String> = domain.text().to_vec();
            let fills = rules.label_fills(x_field, &texts, rows)?;
            *domain = domain.clone().with_label_inks(texts.iter().map(|text| fills.get(text).cloned()).collect());
        }
        ScaleKind::Linear(_) | ScaleKind::Padded(_) | ScaleKind::NoNumbers => return Err(diag::err_conditional_axis_label_rule(column, format!("a {family}'s numeric x axis draws its labels per tick"))),
    }
    Ok(x)
}

/// Each row's x as the date text the time axis reads: a year written as a number is read by its text, as the
/// x-type law's rewrite keys it (`row_str`); a null has none.
fn x_cells(xs: &[Key]) -> Result<Vec<Option<Cow<'_, str>>>, Diagnostic> {
    xs.iter()
        .map(|x| match x {
            Key::Text(text) | Key::Date { text, .. } => Ok(Some(Cow::Borrowed(text.as_str()))),
            Key::Int(year) => Ok(Some(Cow::Owned(year.to_string()))),
            Key::Null => Ok(None),
            other => Err(diag::err_internal(format!("a temporal x column decoded to {other:?}"))),
        })
        .collect()
}

/// A time x: each row at its instant on the line's time domain, headed by its date.
pub(crate) fn time_x(context: &Context, family: &str, id: &ChartId, (dataset, law): (&Dataset, &time::XLaw), p: &Prelude<'_>, xs: &[Key]) -> Result<PlacedX, Diagnostic> {
    let cells = x_cells(xs)?;
    let texts: Vec<&str> = cells.iter().flatten().map(|text| text.as_ref()).collect();
    let label_format = p.x_ladder.labels_format().map(|authored| resolve_format_parts(&authored, p.formats(context))).transpose()?;
    let domain = time::x_domain(context, id.as_str(), family, law, p.x_field, &p.x_ladder, (label_format.as_ref().map(|format| format.spec.as_str()), p.formats(context)), &texts)?;
    let instants = cells
        .iter()
        .map(|cell| cell.as_deref().map(|text| domain.axis.get(text).ok_or_else(|| diag::err_internal(format!("the time axis read every x, but not {text:?}")))).transpose())
        .collect::<Result<Vec<_>, _>>()?;
    let standard = x_is_standard_date(&dataset.schema, p.x_field, &texts).map_err(diag::err_internal)?;
    // With no grain and no standard date to name it, a line's or area's hover names the parsed instant by its ISO date; a bar's keeps the
    // grain-less header.
    let iso_header = family != "bar" && domain.unit.is_none() && !standard;
    let clock = domain.clock_header(context, p.x_ladder.hours24())?;
    let header = instants
        .iter()
        .map(|instant| match (instant, &clock) {
            (None, _) => Ok(String::new()),
            (Some(instant), Some(clock)) => clock.text(context, instant.at).map_err(diag::err_internal),
            (Some(instant), None) if iso_header => Ok(format!("{:04}-{:02}-{:02}", instant.date.0, instant.date.1, instant.date.2)),
            (Some(instant), None) => domain.header_text(context, instant.date).map_err(diag::err_internal),
        })
        .collect::<Result<_, _>>()?;
    // A pile's columns are the distinct x texts, ordered by instant (`x.time.sort`): two texts of one instant are two columns, and a
    // text repeated in a series keeps its last row (`stack_data`).
    let mut columns: Vec<&str> = Vec::new();
    for text in &texts {
        if !columns.contains(text) {
            columns.push(*text);
        }
    }
    let instant_of_text = |text: &str| domain.axis.get(text).ok_or_else(|| diag::err_internal(format!("the time axis read every x, but not {text:?}")));
    let mut ranked: Vec<(&str, f64, f64)> = columns.iter().map(|text| instant_of_text(text).map(|instant| (*text, instant.pos, instant.at))).collect::<Result<_, _>>()?;
    ranked.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)));
    let column_of = |text: &str| ranked.iter().position(|(seen, _, _)| *seen == text).map_or(f64::NAN, |column| column as f64);
    Ok(PlacedX {
        order: instants.iter().map(|instant| instant.map_or(f64::NAN, |instant| instant.at)).collect(),
        same: cells.iter().map(|cell| cell.as_deref().map_or(f64::NAN, column_of)).collect(),
        at: instants.iter().map(|instant| instant.map(|instant| Pos::Time(instant.clone()))).collect(),
        header,
        scale: ScaleKind::Time(domain),
    })
}

/// An authored `type: ordinal` over dates no calendar grain explains (`resolve_cartesian_x_type`): Vega draws them on the time scale,
/// yet the axis reads as a band to the mark, so the line runs through the x values in the domain's order (the rows', or an
/// authored `sort:`'s) and a lone date is a category labeled by its text (`line/layout.rs`: `x_is_band`, `x_domain`).
fn raw_date_x(context: &Context, kind: Kind, id: &ChartId, (dataset, law): (&Dataset, &time::XLaw), p: &Prelude<'_>, xs: &[Key], sort: Option<ChartSort>) -> Result<PlacedX, Diagnostic> {
    let cells = x_cells(xs)?;
    let mut seen = HashSet::new();
    let unsorted: Vec<String> = cells.iter().flatten().filter(|text| seen.insert(text.to_string())).map(|text| text.to_string()).collect();
    let domain = dimension_sort_domain(&dataset.rows, p.x_field, unsorted, sort.as_ref(), SortAggregate::Min, kind.name()).map_err(diag::err_internal)?;
    let slots: Vec<Option<usize>> = cells.iter().map(|cell| cell.as_deref().map(|text| domain.iter().position(|seen| seen == text).expect("every x is in its domain"))).collect();
    let order: Vec<f64> = slots.iter().map(|slot| slot.map_or(f64::NAN, |slot| slot as f64)).collect();
    if let [lone] = domain.as_slice() {
        let band = BandDomain::new(vec![Key::Text(lone.clone())], domain.clone()).expect("one category, one text");
        return Ok(PlacedX {
            at: slots.iter().map(|slot| slot.map(Pos::Band)).collect(),
            header: cells.iter().map(|cell| cell.as_deref().unwrap_or_default().to_string()).collect(),
            same: order.clone(),
            order,
            scale: ScaleKind::Point { domain: band, padding: 0.0, field: p.x_field.to_string(), as_band: false, round: false, inset: 0.0 },
        });
    }
    Ok(PlacedX { order, ..time_x(context, kind.name(), id, (dataset, law), p, xs)? })
}

/// How a literal `curve: step` draws on this x (`step_band.is_band_step`): over a category or a calendar bucket it
/// flips the x to a band scale and doubles every row onto its band's two edges; on any other x it is d3's own
/// `curveStep` over the x scale.
#[derive(Clone)]
enum Band {
    Text,
    Dated(Bucketed),
}

/// A calendar-bucketed date x a literal `step` flips ordinal: its grain, whether the empty buckets between the
/// first and the last are filled, and the labeled buckets and years the law rewrites to their ISO start. A plain plot's
/// empty buckets are filled upstream (`time::fill_calendar_buckets`), so only a panel's bands fill their own.
#[derive(Clone)]
struct Bucketed {
    unit: TimeUnit,
    fiscal_start: Option<crate::bound::Month>,
    fill_gaps: bool,
    rewritten: HashMap<String, String>,
}

/// The edge curve of a line or area mark.
fn curve_of(mark: &mut Mark) -> Result<&mut d3rs::shape::Curve, Diagnostic> {
    Ok(&mut edge_style(mark)?.curve)
}

/// The stroke of a line or area mark: the line's own, or the area's edge.
fn edge_style(mark: &mut Mark) -> Result<&mut LineStyle, Diagnostic> {
    match mark {
        Mark::Lines(style) => Ok(style),
        Mark::Areas(area) => Ok(&mut area.edge),
        other => Err(diag::err_internal(format!("a line or area chart's mark is {other:?}"))),
    }
}

/// Whether a literal `curve: step` bands the x, which then draws `StepAfter` over the doubled rows
/// (`step_band.BAND_STEP_INTERPOLATE`): a category, or a calendar-bucketed date the x-type law flips ordinal
/// under `step` alone (`resolve_cartesian_x_type`; a list `y:` builds its axis without the curve, and refuses where the
/// gap fill still reads it). `None`
/// leaves the mark's curve as d3's own. An ordinal date with no calendar bucket refuses by name.
fn band_step_of(context: &Context, kind: Kind, mark: &mut Mark, x_type: ChannelType, dataset: &Dataset, p: &Prelude<'_>, (wide, paneled): (bool, bool)) -> Result<Option<Band>, Diagnostic> {
    if *curve_of(mark)? != d3rs::shape::Curve::Step {
        return Ok(None);
    }
    let band = match x_type {
        ChannelType::Quantitative => return Ok(None),
        ChannelType::Nominal => Band::Text,
        ChannelType::Temporal => {
            let (filled, rewritten) = time::x_filled(context, dataset, p.x_field, kind.name(), &p.x_ladder, true)?;
            let resolution = filled.resolution;
            match (resolution.vl_type, resolution.grain) {
                (VegaType::Temporal, _) => return Ok(None),
                // A list `y:` keeps the axis temporal, yet the engine's gap fill still reads the step: every
                // empty bucket becomes a row null in every measure (`fill_calendar_buckets`), which breaks d3's step on that axis.
                _ if wide => return Ok(None),
                (VegaType::Ordinal | VegaType::Nominal, XGrain::Calendar(unit)) => {
                    Band::Dated(Bucketed { unit: filled.filled.unwrap_or(unit), fiscal_start: p.x_ladder.fiscal_start(context), fill_gaps: filled.filled.is_some() && paneled, rewritten })
                }
                (_, _) => Band::Text,
            }
        }
    };
    *curve_of(mark)? = d3rs::shape::Curve::StepAfter;
    Ok(Some(band))
}

/// A date x a step line bands: each row in the band of the calendar bucket holding it, headed by the date it
/// carried, over every bucket between the first and the last (`time::date_bands`). A row with no date has no
/// bucket: the engine's ordinal scaffold (`time::fill_calendar_buckets`) drops it while its y still counts.
fn dated_x(context: &Context, kind: Kind, id: &str, p: &Prelude<'_>, xs: &[Key], bucketed: Bucketed, plateau: Option<f64>) -> Result<PlacedX, Diagnostic> {
    let mut reader = TimeAxis::new(context.clone(), TimeGrain::default(), bucketed.rewritten.clone());
    let texts = x_cells(xs)?
        .into_iter()
        .map(|cell| cell.filter(|text| reader.add(text).is_ok()).map(Cow::into_owned))
        .collect::<Option<Vec<String>>>()
        .ok_or_else(|| diag::err_internal("the gap fill of a calendar-bucketed x drops every row with no date"))?;
    let field = p.x_field;
    let mut bands = time::date_bands(context, id, kind.name(), field, &texts, &[], (bucketed.unit, bucketed.fiscal_start), bucketed.fill_gaps, time::redefined_grain_format(Some(bucketed.unit), p.formats(context))?.as_deref(), bucketed.rewritten)?;
    // A band labels its grain with the spec a board redefined `date_<grain>` to, or the axis' own `labels.format`.
    let authored = p.x_ladder.labels_format().map(|authored| crate::formats::resolve_format_parts(&authored, p.formats(context))).transpose()?;
    let spec = match authored {
        Some(format) => Some(format.spec),
        None => match bands.domain.grain() {
            Some(data_tu) => time::redefined_grain_format(crate::temporal::NamedLabelUnit::label_grain(p.x_ladder.label_unit().as_deref(), data_tu), p.formats(context))?,
            None => None,
        },
    };
    bands.domain = bands.domain.with_label_format(spec.map(|spec| time::authored_time_format(context, kind.name(), &spec)).transpose()?);
    let slots = bands.slots()?.into_iter().map(|slot| slot as f64).collect::<Vec<_>>();
    Ok(PlacedX {
        at: slots.iter().map(|slot| Some(Pos::Band(*slot as usize))).collect(),
        header: bands.headers,
        order: slots.clone(),
        same: slots,
        scale: if let Some(padding) = plateau { ScaleKind::Plateau { domain: bands.domain, field: field.to_string(), padding } } else { ScaleKind::Point { domain: bands.domain, padding: 0.0, field: field.to_string(), as_band: false, round: false, inset: 0.0 } },
    })
}

/// The calendar bucketing of a date x an authored `type: ordinal` bands, which draws a label under every bucket from the
/// first to the last on a point scale; `None` over a time scale.
fn ordinal_date_of(context: &Context, kind: Kind, dataset: &Dataset, p: &Prelude<'_>, paneled: bool) -> Result<Option<Bucketed>, Diagnostic> {
    let bucketing = time::ordinal_bucketing(context, dataset, p.x_field, kind.name(), &p.x_ladder)?;
    Ok(bucketing.map(|time::Bucketing { unit, fiscal_start, fill_gaps, rewritten }| Bucketed { unit, fiscal_start, fill_gaps: fill_gaps && paneled, rewritten }))
}

/// A text x: a point scale over the categories in the order the rows first name them, or ranked by an authored
/// `sort:`'s minimum per category (`dimension_sort_domain`; the engine pins `sort: null` otherwise, `line/layout.rs`), with no padding (`scale.padding` is a
/// pixel inset of a line's range, and the walk refuses a nonzero one): the first category stands on the
/// plot's left edge. A mirrored facet's ghost layer shares the x encoding and makes Vega compile it as a band scale
/// (`mirror_wants_band`), whose centers are a point scale's over half a step of padding. Each row is at its category's slot, headed by its text; a null is the category of
/// the empty text, as the engine's domain prints it (`row_str`). A `plateau` (a step line) bands the same
/// categories instead, each owning a full band (`ScaleKind::Plateau`).
fn text_x(field: &str, rows: &[serde_json::Map<String, serde_json::Value>], xs: &[Key], plateau: Option<f64>, (mirrored, padding): (bool, f64), sort: Option<ChartSort>) -> Result<PlacedX, Diagnostic> {
    let xs = xs
        .iter()
        .map(|key| match key {
            Key::Text(_) => Ok(key.clone()),
            Key::Null => Ok(Key::Text(String::new())),
            Key::Int(number) => Ok(Key::Text(number.to_string())),
            Key::Num { text, .. } => Ok(Key::Text(text.clone())),
            other => Err(diag::err_internal(format!("a text x column decoded to {other:?}"))),
        })
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(sort) = &sort {
        check_sort_field(rows, &sort.by)?;
    }
    let texts = dimension_sort_domain(rows, field, crate::rows::first_appearance(rows, field), sort.as_ref(), SortAggregate::Min, "line").map_err(diag::err_internal)?;
    let domain = BandDomain::new(texts.iter().cloned().map(Key::Text).collect(), texts).expect("distinct categories, one text each");
    let slots = xs.iter().map(|key| domain.keys().iter().position(|seen| seen == key).expect("every x is in its domain")).collect::<Vec<_>>();
    Ok(PlacedX {
        at: slots.iter().map(|slot| Some(Pos::Band(*slot))).collect(),
        header: slots.iter().map(|slot| domain.text()[*slot].clone()).collect(),
        order: slots.iter().map(|slot| *slot as f64).collect(),
        same: slots.iter().map(|slot| *slot as f64).collect(),
        scale: if let Some(padding) = plateau { ScaleKind::Plateau { domain, field: field.to_string(), padding } } else { ScaleKind::Point { domain, padding: if mirrored { padding } else { 0.0 }, field: field.to_string(), as_band: mirrored, round: false, inset: 0.0 } },
    })
}

/// A number x: a linear scale over the data's extent, joined to zero only by a literal `zero: true`, rounded
/// out by d3's nice at 10 (an authored domain stands as written), over no edge pad: a line insets its pixel
/// range instead (`LinearX::over` with no `edge_pad`). The ladder
/// is Vega's own at `ticks.count`, as a scatter's x. Each row is at its value, headed by the cell as written.
/// The scale's domain is the first `base` keys' extent (widened by the annotation numbers): a later key, a layer's own x, is placed on
/// the scale past its ends (the engine's fraction of the base extent, `utc_fracs`).
///
/// An authored `type: ordinal` (`ordinal` holds each row's slot in the order the categories stand) stands the rows one step apart instead, and the axis is
/// a linear scale over those slots whose ticks are d3's over the numbers' own extent, each standing where the polyline through the rows' values puts it
/// (the engine's ordinal axis ticks the values, not the categories, and paints every one).
fn number_x(family: &str, p: &Prelude<'_>, placed: &Placed<'_>, xs: &[Key], base: usize, widened_by: &[f64], ordinal: Option<&[f64]>) -> Result<PlacedX, Diagnostic> {
    let context = placed.context;
    let internal = bound::Invalid::within("a line's x domain");
    let mut cells = Vec::with_capacity(xs.len());
    for key in xs {
        cells.push(match key {
            Key::Int(value) => (*value as f64, value.to_string()),
            Key::Num { value, text } => (*value, text.clone()),
            Key::Null => {
                return Err(diag::err_engine_refused(format!("{family}: quantitative x value \"\" is not a number")));
            }
            other => return Err(diag::err_internal(format!("a number x column decoded to {other:?}"))),
        });
    }
    if p.x_scale.is_log() {
        let values: Vec<f64> = cells[..base].iter().map(|(value, _)| *value).chain(widened_by.iter().copied()).collect();
        domain::require_positive(placed.public_id, Side::X, p.x_field, &values)?;
        let format = axis_format(&p.x_ladder, p.formats(context))?;
        let labeling = cartesian::axis_labeling(&p.x_ladder, placed, "line", true, true, &format, false, None)?;
        let axis = scatter::value_axis(context, &p.x_ladder, p.x_scale, scatter::Baked::X, (Zero::Free, None, None), &values, format, labeling)?;
        return placed_number_x(context, p, ScaleKind::Linear(axis), cells);
    }
    let (lo, hi) = cells[..base].iter().map(|(value, _)| value).chain(widened_by).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), value| (lo.min(*value), hi.max(*value)));
    // The axis caption names every key's extent, a layer's own included.
    let (all_lo, all_hi) = cells.iter().map(|(value, _)| value).chain(widened_by).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), value| (lo.min(*value), hi.max(*value)));
    let authored = domain::authored(p.x_ladder.domain()).map_err(&internal)?;
    let anchored = authored.is_none() && p.x_ladder.zero_setting() == Some(Setting::Value(true));
    let (near, far) = domain::continuous_x(p.x_ladder.domain().unwrap_or((lo, hi)), anchored, p.x_ladder.nice().unwrap_or(authored.is_none()), None, |pair| pair);
    let bounds = Bounds {
        extent: Extent::new(near.min(far), near.max(far)).map_err(&internal)?,
        reason: if authored.is_some() { BoundsReason::Authored } else { BoundsReason::Niced },
    };
    let format = axis_format(&p.x_ladder, p.formats(context))?;
    let mut domain = ValueDomain {
        scale: p.x_scale,
        extent: Extent::new(all_lo, all_hi).map_err(&internal)?,
        zero: if anchored { Zero::Pinned(true) } else { Zero::Free },
        headroom: 0.0,
        authored,
        ladder: Ladder::None,
        min: None,
        max: None,
        bounds,
        gutter: None,
    };
    let labeling = cartesian::axis_labeling(&p.x_ladder, placed, "line", true, true, &format, false, None)?;
    if let Some(slots) = ordinal {
        let stands: Vec<f64> = slots.iter().zip(&cells).map(|(slot, (value, _))| (*slot as usize, *value)).collect::<std::collections::BTreeMap<_, _>>().into_values().collect();
        // A tick stands on the first run between two consecutive rows that holds its value.
        let along = |value: f64| {
            let run = stands.windows(2).position(|run| (run[0].min(run[1])..=run[0].max(run[1])).contains(&value)).ok_or(bound::Invalid::RungOutside { value })?;
            Ok::<f64, bound::Invalid>(run as f64 + (value - stands[run]) / (stands[run + 1] - stands[run]))
        };
        let target = cartesian::count(&p.x_ladder)?.unwrap_or(Count::Auto).target();
        #[expect(clippy::disallowed_methods, reason = "gap: a numeric x on an ordinal line should offer layout the steps of bind::families::scatter::x_ladder")]
        let rungs = format
            .label_unbaked(context, &context.number_locale, d3rs::ticks::vega_ticks(all_lo, all_hi, target, p.x_ladder.min_step()), &labeling)?
            .into_iter()
            .map(|rung| Ok(bound::Rung { value: along(rung.value).map_err(&internal)?, ..rung }))
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        let extent = Extent::new(0.0, stands.len().saturating_sub(1) as f64).map_err(&internal)?;
        let domain = ValueDomain {
            extent,
            ladder: Ladder::Fixed(bound::FixedLadder::new(rungs, extent).map_err(&internal)?),
            bounds: Bounds { extent, reason: BoundsReason::Authored },
            authored: None,
            zero: Zero::Free,
            ..domain
        };
        let axis = bound::ValueAxis { ordinal: true, ..cartesian::value_axis(domain, format, labeling, false)? };
        return Ok(PlacedX {
            scale: ScaleKind::Linear(axis),
            at: slots.iter().map(|slot| Some(Pos::Num(*slot))).collect(),
            order: slots.to_vec(),
            same: slots.to_vec(),
            header: cells.into_iter().map(|(_, text)| text).collect(),
        });
    }
    domain.ladder = x_ladder(context, (cartesian::count(&p.x_ladder)?.and_then(Count::authored), p.x_ladder.min_step()), &domain, &format, &labeling)?;
    if p.x_ladder.domain_has_text() {
        cartesian::collapse_to_start(&mut domain, "a line's x domain")?;
    }
    placed_number_x(context, p, ScaleKind::Linear(cartesian::value_axis(domain, format, labeling, false)?), cells)
}

/// Each row of a number x at its value on `scale`, headed by the cell as written.
fn placed_number_x(context: &Context, p: &Prelude<'_>, scale: ScaleKind, cells: Vec<(f64, String)>) -> Result<PlacedX, Diagnostic> {
    Ok(PlacedX {
        scale,
        at: cells.iter().map(|(value, _)| Some(Pos::Num(*value))).collect(),
        order: cells.iter().map(|(value, _)| *value).collect(),
        same: cells.iter().map(|(value, _)| *value).collect(),
        header: match p.x_header_format(context, &cells.iter().map(|(value, _)| *value).collect::<Vec<_>>())? {
            Some(own) => {
                let locale = &context.number_locale;
                cells.iter().map(|(value, _)| own.paint(locale, *value)).collect::<Result<_, _>>()?
            }
            None => cells.into_iter().map(|(_, text)| text).collect(),
        },
    })
}

/// A temporal x cell as the ISO text a note anchored at its row prints.
fn instant_of(pos: &Pos) -> Result<&crate::time_axis::Instant, Diagnostic> {
    match pos {
        Pos::Time(instant) => Ok(instant),
        other => Err(diag::err_internal(format!("a line datum sits at {other:?}, not on a time axis"))),
    }
}

/// `chart` bound over its run, in the style of the board body that places it. No rows is
/// [`bound::Cartesian::NoData`] in the chart's frame, once the chart's own style has passed the refusals.
pub fn bind(
    id: &ChartId,
    chart: &LineChart,
    board: &Board,
    run: &RunResult,
    placed: &Placed<'_>,
    scales: &[CategoryColorScale],
) -> Result<bound::Chart, Diagnostic> {
    let host = crate::layer_checks::Host { family: crate::layer_checks::Family::Line, fields: &chart.cartesian, horizontal: false, y_start: None };
    crate::layer_checks::check_layers(id, board, &host, &crate::layers::drawn_layers(&chart.layers), run, placed)?;
    crate::layer_checks::base_labels_field(id, &host, &[chart.style.marks.line.labels.base.field.as_deref(), chart.style.marks.point.labels.base.field.as_deref()], &crate::layers::drawn_layers(&chart.layers), run, placed)?;
    bind_plotted(Kind::Line, id, &chart.cartesian, &chart.annotations, &layers::drawn_layers(&chart.layers), Mark::Lines(LineStyle { fill_between: fill_between(chart.style.fill_between.as_ref()), ..line_style(&chart.style.marks, chart.connect.is_some())? }), &chart.style.cartesian.support_table, None, None, drawn_labels(&chart.style.marks.line.labels, &chart.style.marks.point.labels), chart.connect.as_deref(), &chart.tooltip.tooltip, &drawn_rules(&chart.style.conditional), board, run, placed, scales, joined_of(&chart.style.marks), attempt_labels(&chart.style.marks.line.labels, &chart.style.marks.point.labels))
}

/// A line or an area bound over its run, once its own refusals have passed (see [`bind`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn bind_plotted(
    kind: Kind,
    id: &ChartId,
    fields: &CartesianChartFields,
    authored: &[Annotation],
    layers: &[Layer<'_>],
    layer: Mark,
    support_style: &SupportTableStyle,
    pile: Option<Pile>,
    pattern_field: Option<&str>,
    labels: Option<&PointLabelsStyle>,
    connect: Option<&str>,
    tooltip: &[TooltipField],
    rules: &IndexMap<String, Vec<DrawnRule>>,
    board: &Board,
    run: &RunResult,
    placed: &Placed<'_>,
    scales: &[CategoryColorScale],
    joined: Option<bool>,
    attempt_labels: Option<PointLabelsStyle>,
) -> Result<bound::Chart, Diagnostic> {
    let context = placed.context;
    let line_palette = line_palette_of(kind, layers, placed)?;
    let pile_stacked = pile.as_ref().map(|_| ());
    let title = placed.chart_text(context, id, fields.shared.title.as_ref(), run)?;
    let subtitle = placed.chart_text(context, id, fields.shared.subtitle.as_ref(), run)?;
    // The plane under one rule for naming the series: `rail_off` binds it as a tiny card draws it, its rail gone.
    // `attempt` binds the plane as `key.direct.position: auto` tries it: its series named inside the plot, so no rail, and each
    // series' last value labeled where the author set no labels.
    let held_view = std::cell::RefCell::new(None::<(bound::HeldView, bool)>);
    let bound_plane = |rail_off: bool, attempt: bool, viewing: bool| -> Result<Result<(bound::Plane, bound::Frame), bound::Chart>, Diagnostic> {
        let drawn = if attempt { attempt_labels.as_ref().or(labels) } else { labels };
        let lines = match plotted(kind, id, fields, authored, layers, layer.clone(), support_style, pile, pattern_field, (drawn, labels), connect, tooltip, rules, board, run, placed, scales, joined, rail_off, viewing) {
            Err(error) if [kind.y_not_numeric_code(), codes::ERR_LINE_CONNECT_ALONE.id, codes::ERR_LINE_CONNECT_COLUMN_NOT_FOUND.id, codes::ERR_LINE_CONNECT_NEEDS_NUMERIC_X.id, codes::ERR_LINE_CONNECT_NULL.id, codes::ERR_ANNOTATION_INVALID.id, codes::ERR_LINK_CHANNEL_NOT_ENCODED.id, codes::ERR_SUPPORT_TABLE_FORMAT_NOT_NUMERIC.id, codes::ERR_COLOR_NULL_SERIES.id, codes::ERR_WIDE_MEASURE_NAME_CONTAINS_SEPARATOR.id, codes::ERR_FIELD_LABELS_WIDE_COLLISION.id, codes::ERR_MULTI_Y_COLOR_CONFLICT.id, codes::ERR_LEGEND_ALIGN_UNSUPPORTED.id].contains(&error.code) || crate::pattern::is_raised(&error) || crate::tooltip::is_chart_error(&error) => {
                // An exception the engine's resolve raises is stamped with its chart, as the board's own card arm stamps it.
                let error = if error.is_raised_by_resolve() { error.with_sink_param("chart_id", placed.public_id.into()) } else { error };
                return Ok(Err(failure_card(id, error)));
            }
            Err(error) if error.code == codes::ERR_LAYER_LABEL_COLLISION.id => return Ok(Err(failure_card(id, error.with_sink_param("chart_id", placed.public_id.into())))),
            other => other?,
        };
        let mut lines = match lines {
            Plotted::Drawn(lines) => *lines,
            Plotted::NoData => return Ok(Err(no_data(placed.derive()?, placed.public_id, run, title.clone(), subtitle.clone()))),
            Plotted::Failed(error) => return Ok(Err(failure_card(id, error))),
        };
        if let Some(held) = lines.held_view.take() {
            *held_view.borrow_mut() = Some((held, lines.narrows));
        }
        let layered = !lines.layer_marks.is_empty();
        let rail = match lines.layered_rail.take() {
            Some(rail) => Some(rail),
            None if rail_off || (layered && !lines.declined_rail) || fields.multiples.is_some() => None,
            None => rail_of(&lines, placed, run, series_color(fields, pattern_field), drawn)?,
        };
        let railed = rail.is_some();
        let frame = lines.derived.frame.clone();
        let Partition { panels, layout } = lines.partition;
        let panel_of = row_panels_of(&panels, lines.rows);
        // Vega-Lite facets only the base's data: a layer on the chart's own rows draws its panel's slice, one
        // on a query of its own (whose rows index that query's) its whole dataset in every panel. `curve: step` refuses, so no
        // layer is band-step.
        let by_panel = |datums: Vec<Datum>, sliced: bool| -> Result<Vec<Vec<Datum>>, Diagnostic> {
            if !sliced {
                return Ok(vec![datums; panels.len()]);
            }
            let mut of_panel = vec![Vec::new(); panels.len()];
            for datum in datums {
                let panel = match panel_of.get(datum.row.0) {
                    Some(panel) => *panel,
                    None if panels.len() == 1 => 0,
                    None => {
                        let (row, count) = (datum.row.0, panels.len());
                        return Err(diag::err_internal(format!("row {row:?} of a layer is in none of the {count:?} panels")));
                    }
                };
                of_panel[panel].push(datum);
            }
            Ok(of_panel)
        };
        // Each layer's own scale, once a layer pins a side, is `y[1 + layer]`; panels that own their scales share one axis style.
        let own = !lines.layer_ys.is_empty();
        // The engine's own error (`render_facet`): a panel has no second value axis for a layer to own.
        if own && fields.multiples.is_some() {
            return Err(diag::err_multiples_dual_axis_layer("line"));
        }
        let mut axis_styles = lines.axis_styles;
        let shared = axis_styles.y[0].clone();
        axis_styles.y.resize(lines.y.len(), shared);
        let mut y = lines.y;
        for (scale, style) in lines.layer_ys {
            y.push(scale);
            axis_styles.y.push(style);
        }
        let strip_names_series = lines.support.as_ref().is_some_and(|support| support.body.retires_series_legend);
        let names_legends = !lines.legends.is_empty();
        let (legends, retired_legends) = if railed && !lines.legend_beside_rail { (Vec::new(), Vec::new()) } else if strip_names_series { (Vec::new(), lines.legends) } else { (lines.legends, Vec::new()) };
        let export = lines.export;
        let plane = bound::Plane::new(context, bound::PlaneParts {
            rows: lines.rows,
            orient: Orient::Vertical,
            x: lines.x,
            panel_x: Vec::new(),
            cell_axes: false,
            y,
            panels: layout,
            series: lines.series,
            layers: std::iter::once((((lines.mark, lines.datums, None), true), String::new()))
                .chain(lines.layer_marks.into_iter().zip(layers.iter().map(|layer| layer.shares_rows(fields.shared.base.query.as_ref()))).zip(lines.layer_names))
                .enumerate()
                .map(|(at, (((mark, datums, labels), sliced), name))| Ok(MarkLayer { mark, y_scale: if own { at } else { 0 }, panels: by_panel(datums, sliced)?, labels, name, sliced }))
                .collect::<Result<Vec<_>, Diagnostic>>()?,
            naming: Naming {
                rail,
                entries: Vec::new(),
                // One legend above the panels reads across the whole grid.
                asks_top_strip: (fields.multiples.is_some() || layered) && names_legends && (!railed || lines.legend_beside_rail),
                authored_gradient: false,
                authored: AuthoredLegend { style: lines.derived.legend.clone(), visible: lines.derived.key_visible, boxed: lines.derived.legend_boxed, tick: lines.derived.key_tick.clone() },
                top_fit: None,
                crowd: None,
                asked_endpoints: lines.derived.asked_endpoints,
            },
            legends,
            retired_legends,
            strip_names_series,
            support: lines.support,
            baselines: lines.baselines,
            axis_styles,
            diagnostics: lines.diagnostics,
            annotations: lines.annotations,
            gradient: None,
            magnitude_colored: lines.magnitude_colored,
            layer_gradients: lines.layer_gradients,
            view: None,
            held: None,
            pattern: lines.pattern,
            mark_style: MarkStyle { points: None, bars: None, bins: None, link: lines.link },
        })
        .map(|plane| plane.with_export(export))
        .map_err(bound::Invalid::within("a plotted chart"))?
        .with_line_palette(line_palette.clone())
        .with_view_width(lines.view_width, lines.preferred_width)
        .with_overlay_x(lines.overlay_x.clone());
        let locale = &context.number_locale;
        let plane = crate::summary::of_plane(context, plane, &lines.measure, &|value| lines.value_format.with_register(Notation::Narrative).paint_prose(locale, value))?;
        Ok(Ok((plane, frame)))
    };
    // A negative segment breaks the rail's cumulative midpoints: the engine raises that above the tiny tier, where the rail
    // is on, and a tiny card names its series in a legend and draws (`Plane::with_wide_error`).
    // A mirrored axis refuses the rail the same way: a tiny card draws no rail, so it has nothing to refuse and draws the plane with
    // its legend.
    let bound = match bound_plane(false, false, true) {
        Err(error) if [codes::ERR_MIRROR_ENDPOINT_LABELS.id, codes::ERR_MULTIPLES_ENDPOINT_LABELS.id].contains(&error.code) => {
            bound_plane(true, false, true)?.map(|(plane, frame)| (plane.with_wide_error(error), frame))
        }
        Err(error) if error.code == codes::ERR_ENDPOINT_LABELS_NEGATIVE_STACK.id => bound_plane(true, false, true)?.map(|(plane, frame)| (plane.with_wide_error(error), frame)),
        other => other?,
    };
    let (plot, frame) = match bound {
        Ok(bound) => bound,
        Err(card) => return Ok(card),
    };
    let frame = Some(frame);
    // A tiny card has no room for a rail: it names the series in a compact top legend instead, on a plane of its own.
    let plot = if plot.naming().rail.is_some() {
        let tiny = bound_plane(true, false, true).map(|bound| bound.map(|(plane, _)| plane).expect("a chart that binds with its rail on binds with it off"));
        plot.with_tiny(tiny)
    } else {
        plot
    };
    // A view that hides rows is drawn over the plot as it draws with none, whose box it keeps.
    let view = match held_view.borrow_mut().take() {
        Some((held, narrows)) => {
            let unviewed = if narrows {
                match bound_plane(false, false, false)? {
                    Ok((whole, _)) => Some(whole),
                    Err(_) => return Err(diag::err_internal("a chart bound with its view fails to bind without it")),
                }
            } else {
                None
            };
            Some(bound::PlaneView { held, unviewed, pinned: false })
        }
        None => None,
    };
    let plot = match &view {
        Some(view) => plot.with_view(view.clone()),
        None => plot.with_held(crate::legend_view::chart_view(run, placed.public_id)?),
    };
    // `key.direct.position` (`direct_placement`): a chart that names its series on the chart takes its names beside the plot
    // unless the author put them inside it, or left `auto` where the plot can hold them, in which case the engine lays the plot out
    // with them inside and keeps that layout where every name finds a clear spot. A layer that adds no name of its own (one that
    // declines its key over a colored base) is a mark the names keep off; a layer the rail names, a faceted or a connected line
    // (an area also unstacked) has no in-plot names.
    let blocker = if !layers.is_empty() && plot.naming().rail.as_ref().is_some_and(|rail| !rail.keyed) {
        Some("a layered chart's rail names its layers, which have no line of the base's to ride")
    } else if fields.multiples.is_some() {
        Some("a faceted chart has no single plot")
    } else if connect.is_some() {
        Some("a connected line runs back and forth, so it has no left-to-right path to name")
    } else if kind == Kind::Area && pile_stacked.is_none() {
        Some("the bands of an unstacked area overlap, so a name has no band of its own")
    } else {
        None
    };
    let direct_key = placed.direct_key()?;
    let direct = match direct_placement(placed.public_id, &direct_key.position, plot.naming().rail.is_some(), blocker) {
        Ok(direct) => direct,
        Err(error) => return Ok(failure_card(id, error.with_sink_param("source_path", serde_json::json!(format!("charts.{}", placed.public_id))).with_sink_param("chart_id", serde_json::json!(placed.public_id)))),
    };
    // The attempt binds the same rows as the plane did, so it fails as a card only where the plane would; an error of its own
    // stays with it, unread until layout decides by it.
    let attempt = if matches!(direct, bound::DirectPlacement::Auto | bound::DirectPlacement::Overlay) {
        match bound_plane(true, true, true) {
            Ok(Ok((plane, _))) => Some(placed.label_ink().and_then(|neutral| {
                let named = |plane: bound::Plane| plane.named_in_plot(bound::InPlotNames { font: direct_key.font.clone(), neutral: neutral.clone() }).with_direct(direct, None);
                let plane = named(plane);
                Ok(match &view {
                    // The twin of the attempt's view is the attempt without it, as the plot's is the plot.
                    Some(view) => match &view.unviewed {
                        Some(_) => match bound_plane(true, true, false) {
                            Ok(Ok((whole, _))) => plane.with_view(bound::PlaneView { held: view.held.clone(), unviewed: Some(named(whole)), pinned: false }),
                            Ok(Err(_)) => plane.with_view(view.clone()),
                            Err(error) => return Err(error),
                        },
                        None => plane.with_view(view.clone()),
                    },
                    None => plane,
                })
            })),
            Ok(Err(_)) => None,
            Err(error) => Some(Err(error)),
        }
    } else {
        None
    };
    // Names inside the plot label each series' last value in `marks.line.labels`' style where the author drew no labels.
    let labeled = labels.is_some() || attempt_labels.is_some() && matches!(attempt, Some(Ok(_)));
    let plot = plot.with_direct(direct, attempt).with_diagnostics(crate::checks::label_style_without_labels(placed, labeled));
    Ok(bound::Chart { title, subtitle, frame, family: Ok(bound::Family::Cartesian(bound::Cartesian::Plane(Box::new(plot)))) })
}

/// A bar layer spans its time bucket, so a grained time scale runs on to the end of the last bucket a bar occupies when that
/// passes every other datum (Vega-Lite's `timeUnit` `_end` field joins the domain). `layers` is each bar layer's places, rows and
/// x column; the engine reads the end of a text x alone, so a year written as a number extends nothing.
fn bar_bucket_end(x: &PlacedX, layers: &[(&LayerAt, &Dataset, &str)]) -> Option<f64> {
    let ScaleKind::Time(domain) = &x.scale else { return None };
    domain.grain()?;
    let last = domain.buckets.iter().map(|bucket| bucket.pos).fold(f64::NEG_INFINITY, f64::max);
    let end = layers.iter().flat_map(|(at, ds, field)| (0..ds.rows.len()).filter(|&row| matches!(ds.rows[row].get(*field), Some(Value::String(_)))).filter_map(|row| match at.at(x, row) {
        Some(Pos::Time(instant)) => instant.end,
        _ => None,
    })).fold(f64::NEG_INFINITY, f64::max);
    (end > last).then_some(end)
}

/// How a bar layer on a line's time scale is sized: across its bucket where the scale kept a grain, else centered on its
/// instant by the width ladder over the closest pair of its own instants. The bars' pad is the line's own inset, which layout
/// measures.
fn layer_time_bars(x: &PlacedX, at: &LayerAt, rows: usize, bar: &board_model::style::marks::BarMarkStyle) -> Option<bound::TimeBars> {
    let ScaleKind::Time(domain) = &x.scale else { return None };
    let sizing = match domain.grain() {
        Some(_) => bound::TimeSizing::Bucket,
        None => {
            let days: Vec<(f64, f64)> = (0..rows).filter_map(|row| match at.at(x, row) {
                Some(Pos::Time(instant)) => Some((instant.at, instant.at)),
                _ => None,
            }).collect();
            bound::TimeSizing::Instant { width: crate::plot::bar_width::ContinuousWidth::ladder(bar.size, bar.gap, bar.min_size, bar.max_size), closest: crate::temporal::closest_pair(&days) }
        }
    };
    Some(bound::TimeBars { sizing, pad: 0.0 })
}

/// How a bar layer on a line's number scale is sized: centered on its number by the width ladder over the closest pair of its
/// own x values, whatever each row's y.
fn layer_numeric_bars(x: &PlacedX, at: &LayerAt, rows: usize, bar: &board_model::style::marks::BarMarkStyle) -> Option<bound::NumericBars> {
    let ScaleKind::Linear(_) = &x.scale else { return None };
    let min_step = crate::plot::bar_width::min_gap((0..rows).filter_map(|row| match at.at(x, row) {
        Some(Pos::Num(value)) => Some(value),
        _ => None,
    }));
    Some(bound::NumericBars { width: crate::plot::bar_width::ContinuousWidth::ladder(bar.size, bar.gap, bar.min_size, bar.max_size), min_step })
}

/// A line layer's marks: the chart's line marks with the layer's own `style.marks` laid over them.
pub(crate) fn layer_line_marks(placed: &Placed<'_>, layer: &board_model::chart::layer::LineLayer) -> Result<LineChartMarksStyle, Diagnostic> {
    placed.layer_marks(layer.style.as_ref(), |upper, own| upper.charts.line.marks.merge(own.marks.clone()), |style| &style.charts.line.marks)
}

/// Where a layer's rows stand on the shared x: the base's own rows, or the layer's own dataset placed on the scale the base's
/// and every layer's x values make together (`layer_x`).
struct LayerAt {
    own: bool,
    at: Vec<Option<Pos>>,
    header: Vec<String>,
}

impl LayerAt {
    fn at(&self, base: &PlacedX, row: usize) -> Option<Pos> {
        if self.own { self.at[row].clone() } else { base.at[row].clone() }
    }

    fn header(&self, base: &PlacedX, row: usize) -> String {
        if self.own { self.header[row].clone() } else { base.header[row].clone() }
    }
}

/// The widened x, where each layer's rows stand, and the layer-only x values left in paint order.
type Widened = (PlacedX, Vec<LayerAt>, Option<Vec<Value>>);

/// The base's x placed together with the x of every layer on its own query or `x:` column: a time or number scale is made over
/// all the values at once (the grain law reads the base alone), a text one widens by `union_x_domain`.
fn widen_x(context: &Context, base: PlacedX, x_type: ChannelType, xs: &[Key], (p, placed): (&Prelude<'_>, &Placed<'_>), (id, dataset): (&ChartId, &Dataset), (layers, x_field): (&[(Layer<'_>, &Dataset)], &str)) -> Result<Widened, Diagnostic> {
    let own_of = |layer: &Layer<'_>| layer.base().query.is_some() || layer.base().x.as_deref().is_some_and(|own| own != x_field);
    let shared = |at: Vec<Option<Pos>>| LayerAt { own: false, at, header: Vec::new() };
    if !layers.iter().any(|(layer, _)| own_of(layer)) {
        return Ok((base, layers.iter().map(|_| shared(Vec::new())).collect(), None));
    }
    // Each own layer's x keys, by layer.
    let keys: Vec<Option<Vec<Key>>> = layers.iter().map(|(layer, ds)| if own_of(layer) { decode(context, ds)?.keys(layer.base().x.as_deref().unwrap_or(x_field)).map(|keys| Some(keys.to_vec())) } else { Ok(None) }).collect::<Result<_, Diagnostic>>()?;
    let mut all: Vec<Key> = xs.to_vec();
    all.extend(keys.iter().flatten().flatten().cloned());
    let mut paint_order = None;
    let combined = match x_type {
        ChannelType::Temporal => time_x(context, "line", id, (dataset, &time::x_law(context, dataset, x_field, "line", &p.x_ladder, false)?), p, &all)?,
        ChannelType::Quantitative => {
            number_x("line", p, placed, &all, xs.len(), &[], None)?
        }
        ChannelType::Nominal => {
            let own_rows: Vec<(&[serde_json::Map<String, Value>], &str)> = layers.iter().filter(|(layer, _)| own_of(layer)).map(|(layer, ds)| (&ds.rows[..], layer.base().x.as_deref().unwrap_or(x_field))).collect();
            let (ScaleKind::Point { domain, field, .. } | ScaleKind::Plateau { domain, field, .. }) = &base.scale else { return Err(diag::err_internal("a text x is a point scale")) };
            let (widened, unplaced) = crate::layer_x::widen_band(domain, &own_rows, false)?;
            paint_order = unplaced;
            let slots = crate::layer_x::Slots::band(&widened);
            let seat = |key: &Key| match key {
                Key::Text(text) => slots.place(text).map(|(_, pos)| pos.clone()),
                Key::Null => slots.place("").map(|(_, pos)| pos.clone()),
                _ => None,
            };
            let at: Vec<Option<Pos>> = all.iter().map(seat).collect();
            let header = all.iter().map(|key| if let Key::Text(text) = key { text.clone() } else { String::new() }).collect();
            let order = at.iter().map(|pos| if let Some(Pos::Band(slot)) = pos { *slot as f64 } else { f64::NAN }).collect::<Vec<_>>();
            let scale = match &base.scale {
                ScaleKind::Point { padding, as_band, round, inset, .. } => ScaleKind::Point { domain: widened, padding: *padding, field: field.clone(), as_band: *as_band, round: *round, inset: *inset },
                ScaleKind::Plateau { padding, .. } => ScaleKind::Plateau { domain: widened, field: field.clone(), padding: *padding },
                _ => return Err(diag::err_internal("a text x is a point scale")),
            };
            PlacedX { at, header, same: order.clone(), order, scale }
        }
    };
    let n = xs.len();
    let mut next = n;
    let mut placed_layers = Vec::new();
    for key in &keys {
        placed_layers.push(match key {
            Some(key) => {
                let part = LayerAt { own: true, at: combined.at[next..next + key.len()].to_vec(), header: combined.header[next..next + key.len()].to_vec() };
                next += key.len();
                part
            }
            None => shared(Vec::new()),
        });
    }
    Ok((PlacedX { at: combined.at[..n].to_vec(), header: combined.header[..n].to_vec(), order: combined.order[..n].to_vec(), same: combined.same[..n].to_vec(), scale: combined.scale }, placed_layers, paint_order))
}

/// An authored `sort:` seats a dated band axis' bands by each band's least sort value, in the sort's direction; a band no row feeds
/// (a gap-filled bucket) stands after the rest.
fn sorted_dated(mut x: PlacedX, rows: &[serde_json::Map<String, Value>], sort: &ChartSort) -> Result<PlacedX, Diagnostic> {
    check_sort_field(rows, &sort.by)?;
    let (ScaleKind::Point { domain, .. } | ScaleKind::Plateau { domain, .. }) = &x.scale else { return Ok(x) };
    let mut least: Vec<Option<f64>> = vec![None; domain.keys().len()];
    for (row, slot) in x.order.iter().enumerate() {
        let Some(value) = rows.get(row).and_then(|row| crate::rows::row_num(row, &sort.by)) else { continue };
        let held = &mut least[*slot as usize];
        *held = Some(held.map_or(value, |held| held.min(value)));
    }
    let mut order: Vec<usize> = (0..least.len()).collect();
    order.sort_by(|a, b| match (least[*a], least[*b]) {
        (Some(a), Some(b)) => if sort.order == crate::rows::SortDir::Desc { b.total_cmp(&a) } else { a.total_cmp(&b) },
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
    let seat: Vec<usize> = {
        let mut seat = vec![0; order.len()];
        for (new, old) in order.iter().enumerate() {
            seat[*old] = new;
        }
        seat
    };
    let reordered = domain.reordered(&order);
    x.scale = match x.scale {
        ScaleKind::Point { padding, field, as_band, round, inset, .. } => ScaleKind::Point { domain: reordered, padding, field, as_band, round, inset },
        ScaleKind::Plateau { field, padding, .. } => ScaleKind::Plateau { domain: reordered, field, padding },
        other => other,
    };
    x.at = x.at.iter().map(|pos| match pos { Some(Pos::Band(slot)) => Some(Pos::Band(seat[*slot])), other => other.clone() }).collect();
    x.order = x.order.iter().map(|slot| seat[*slot as usize] as f64).collect();
    x.same = x.order.clone();
    Ok(x)
}

#[cfg(test)]
mod direct_placement_tests {
    use super::*;
    use bound::DirectPlacement::{Auto, End, Overlay};
    use model_core::Engine;

    /// The engine's `direct_placement` (`_axes.py`): `end`, a chart that names nothing on the chart and a blocker (but for an authored
    /// `overlay`, which raises) give `end`; otherwise the position stands, `auto` staying `auto` for the family to try inside the plot.
    #[test]
    fn a_blocker_or_an_unnamed_chart_or_an_authored_end_places_the_names_beside_the_plot() {
        let auto = Engine::Rule(board_model::rule::Auto::Auto);
        let overlay = Engine::Value(DirectPosition::Overlay);
        let placement = |position, names, blocker| direct_placement("c", position, names, blocker);
        assert_eq!(placement(&auto, true, None).unwrap(), Auto);
        assert_eq!(placement(&overlay, true, None).unwrap(), Overlay);
        assert_eq!(placement(&Engine::Value(DirectPosition::End), true, None).unwrap(), End);
        assert_eq!(placement(&auto, false, None).unwrap(), End, "nothing named on the chart");
        assert_eq!(placement(&auto, true, Some("a faceted chart has no single plot")).unwrap(), End, "multiples, connect or an unstacked area");
        assert_eq!(placement(&overlay, false, Some("a faceted chart has no single plot")).unwrap(), End);
        let raised = placement(&overlay, true, Some("a faceted chart has no single plot")).unwrap_err();
        assert_eq!(raised.code, diagnostic::codes::ERR_DIRECT_OVERLAY_UNSUPPORTED.id);
    }
}
