//! The cartesian plot, family-agnostic: [`plan`] composes the chart's title, the plot-box
//! negotiation and both axes at a cell; [`draw`] paints the canvas, the title, the grids, the
//! family's marks (a painter the caller supplies) and the axes, in paint order.
//!
//! The y axis is a linear value axis. The x axis is a linear value axis or, on a time scale, the
//! [`TimeAxis`]: its ticks stand the gridlines (not the labels' anchors), a label of two rows (a
//! year under a month) is drawn as two texts a row apart, and a tilted or hidden label, an authored
//! tick count, label format or axis title are refused by name.
//!
//! The frame is family-agnostic: `plan` and `draw` are replayed against the scatter
//! twins by `engine/tests/it/plot.rs`.

use crate::plot::line_labels::{DOT_KEY, TURN_KEY};
use bind::time_format::AuthoredTimeFormat;
use bind::context::Context;
use bind::bound::{self, AxisStyle, Face, Family, Line, Mark, Orient, Panels, Scale, ScaleKind, Side as Edge, Ticks, TimeDomain};
use bind::plot::time::TimeUnitSetting;
use bind::temporal::TimeUnit;
use bind::time_axis::Dates;
use d3rs::calendar::MS_PER_DAY;
use board_model::facet::FontWeightValue;
use board_model::style::axis::TextAlign;
use board_model::style::board::ChartTitleStyle;
use board_model::style::style::Style;
use d3rs::format::format_float;
use diagnostic::{diag, Diagnostic};
use measure::shaped::{Font, FontBook};
use measure::LINE_SEP;
use model_core::Engine;
use board_model::rule::Auto;
use scene::{Attrs, Extent, Node, Role, Shape, Transform};

use crate::chrome::axis_style::AxisTitleStyle;
use crate::chrome::axis_ticks::{join_rule_to_edges, value_stubs};
use crate::chrome::axis_caption::{AxisCaption, CaptionScale};
use crate::contract::{axis_description, axis_frame, axis_title_attrs, grid_group, hidden_mark_group, span_description, AxisChannel};
use crate::geom::{Insets, EdgePad, Rect, Size};
use crate::knockout::placed_scope;
use crate::time_labels::{build_all_temporal_labels, fold_steep, band_interval_axis, LabelPeriods, ordinal_date_labels, rewrite_with_expr, TemporalLabel, resolve_vertical_temporal_labels, ExprBands, LabelOverlap, LabelUnit, VerticalTemporalLabels};
use crate::plot::bar_labels::{category_clearance, clear_of_floating_legend, label_reach, BREATHING_ROOM};
use crate::plot::annotation;
use crate::plot::bars;
use crate::plot::xray;
use crate::plot::off_chart::OffChart;
use crate::plot::rules::{floor_span, Rules};
use crate::plot::tear::{self, snap, Law, LineTear, Tear};
use crate::plot::band_axis::{BandAxis, BandGeometry, BandLabels, BandPlan, Overlap, Periods, CRISP};
use crate::plot::label::{vega_baseline, Align, Baseline};
use crate::legend_view::Inset;
use crate::plot::legend::{self, Legends};
use crate::plot::plot_height::{Estimate, TopLegend};
use crate::tier::WidthTier;
use crate::plot::label_view;
use crate::plot::negotiate::{self, body, negotiate_from, Passes};
use crate::plot::block_plan::{fit_block, pad_block, BlockPlan};
use crate::plot::strip_plan::{pad_strip, AxisPass, StripPlan, XAxisInk};
use crate::plot::endpoint_rail;
use crate::plot::top_rail::RowRail;
use crate::plot::lines::{self, Metrics};
use crate::plot::rail;
use crate::plot::points::{self, linear};
use crate::plot::time_axis::{day_extent, padded_extent, Clock, DayLabels, LabelGrain, Placement as TimePlacement, TimeAxis, TimeLabels};
use crate::plot::time_cadence::Crowding;
use crate::plot::value_axis::{direction, AxisTitle, GutterRule, LabelExpr, Mirror, Placement, Side, ValueAxis, ValueLabels};
use crate::board::band::TitleShift;
use crate::spacing::{self, Space, SpaceBox};
use crate::board::cut_marker::CutMarker;
use crate::title::{chart_title, ChartTitle, TitleMetrics};

/// How tall a capital stands, in em: a wrapped name centers its ink on its band by it (`horizontal.rs`).
pub(crate) const CAP_HEIGHT_EM: f64 = 0.73;

/// Vega's default `labelLimit`, which an `auto` `max_width` stands for.
const LABEL_LIMIT: f64 = 180.0;

/// What a plan measures and prints with.
#[derive(Clone, Copy)]
pub struct Env<'a> {
    pub book: &'a FontBook,
    pub context: &'a Context,
    /// The family's gutter law (`GutterRule`).
    pub rule: GutterRule,
    /// The board's `style.frame.card_padding`, which the board layer adds to the chart's own
    /// padding on every side.
    pub card_padding: f64,
    /// The pixels a time x range keeps off each plot edge (a line's `lines::Metrics::pad`, each end decided on its own by
    /// [`plan`]); a time axis refuses an env that states none, a value axis ignores it.
    pub x_inset: Option<EdgePad>,
    /// The room each seated x end gave up ([`laid_out_seated`]): the end's label hangs that far further into free space, unreserved,
    /// so seating moves no plot edge.
    pub x_spill: EdgePad,
    /// The chart's id, which names what the plot mints (a color bar's gradient).
    pub chart_id: &'a str,
    /// Which placement of the chart this is: later ones mint their ids in their own scope (`knockout::placed_scope`).
    pub placement: usize,
    /// Whether the plan decides where the side legend stands ([`legend::position`]) or keeps the
    /// position the natural layout decided.
    pub legend: legend::Strip,
    /// Whether the support strip's cells crowded their columns: the chart is drawn as authored
    /// without it, in
    /// the margins a padded plot keeps.
    pub strip_hidden: bool,
    /// The `cols` row's title shift: the cell is `body_dy` taller, and the plot and its title move down by it, so the plot body keeps its natural height.
    pub band: TitleShift,
    /// Draw the plot with its rail off, naming its series in the legend a tiny card gets: the plan a static render falls
    /// back to where its rail folded into a "+N more" no hover can list.
    pub railless: bool,
    /// The pixels the plot keeps clear on its right beyond the chart's padding, for ink drawn past the plot.
    pub right_reserve: f64,
    /// The pixels a right legend stands off past its usual place, for ink drawn between it and the plot.
    pub legend_standoff: f64,
}

/// What a family's painter draws: its marks in plot-local coordinates, and which axis
/// paints first. Both axes paint over every mark: a line paints its y axis before its x axis, every
/// other family its x axis first.
pub struct Painted {
    pub marks: Vec<Node>,
    pub y_first: bool,
    /// Where among `marks` the rules of an underlay plot go: a line's paint before every
    /// mark, an area's between its fills and its edge line.
    pub rules_at: usize,
    /// The zero rules of the layers on a scale of their own, each nested after its layer's marks.
    pub nested_rules: Vec<NestedRule>,
    /// A bar's value labels, which paint after the rules and ahead of the axes.
    pub labels: Vec<Node>,
    /// A line's value labels, placed once the y axis exists: they keep off its text.
    pub late: Option<crate::plot::line_labels::Late>,
    /// A line's series named inside the plot, placed once the axes exist and ahead of the value labels, which keep off them.
    pub names: Option<crate::plot::in_plot_names::Names>,
    /// A rail's series that stop early, named at their last points; placed with `names`.
    pub early_ends: Option<crate::plot::early_ends::EarlyEnds>,
    /// What the painter warns of; `draw` ignores them, so a family's layout collects them from its own painter.
    pub diagnostics: Vec<Diagnostic>,
    /// Nodes drawn over the axes (a line's foreground annotations).
    pub foreground: Vec<Node>,
    /// The `<defs>` of the pattern tiles the marks paint with, which the chart's root holds ahead of its title.
    pub defs: Option<Node>,
    /// The slot of the line palette's styles each series of each line layer draws, by layer then series: the one map the marks drew with
    /// and the legend's swatches read; empty where the plot has no line palette.
    pub line_slots: Vec<Vec<usize>>,
}

/// A layer's own zero rule (nested in the layer's entry): where among the painted marks it follows its
/// layer, the row it stands on, the number its mark set takes and the axis edge it runs out to.
pub struct NestedRule {
    pub at: usize,
    pub y: f64,
    pub layer: usize,
    pub edge: f64,
}

/// What a chart's title is resolved from: the board scope's total style, whose chart title slot picks
/// the width-tier face (`chart_title`).
pub struct Heading<'a> {
    pub chart_id: &'a str,
    /// The board's style, which the title's board-level faces and ramp come from.
    pub style: &'a Style,
    /// The chart's title slot as its tiers walk it (`bound::Frame::title`).
    pub title: &'a ChartTitleStyle,
    /// The card width whose tier picks the title's face: the chart's first placement's under an
    /// equal style.
    pub tier: f64,
    /// A cut chart's marker, the block's last row (`chart_title`).
    pub cut: Option<&'a CutMarker>,
}

/// A text face as painted: the family stack, size, weight and ink.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ink {
    family: String,
    features: Vec<String>,
    pub(crate) size: f64,
    /// The weight on the font's `wght` axis; `None` where the authored name resolves to none, which measures at the face's default instance (`font_measure.py`).
    pub(crate) weight: Option<f32>,
    /// The weight as Vega writes it: a number as its digits, a name as authored.
    pub(crate) written: String,
    pub(crate) color: String,
    /// Vega's own legend face: its text carries no `font-style` unless italic, and bold is written as the word.
    plain: bool,
    italic: bool,
}

impl Ink {
    pub(crate) fn of(face: &Face) -> Result<Self, Diagnostic> {
        let (weight, written) = match &face.weight {
            FontWeightValue::Number(n) => (Some(*n as f32), f64::from(*n as f32).to_string()),
            FontWeightValue::Name(name) => (measure::fonts::css_weight_axis(name).map_err(diag::err_internal)?, name.clone()),
        };
        Ok(Self {
            family: face.family.clone(),
            features: face.features.clone(),
            size: face.size,
            weight,
            written,
            color: face.color.clone(),
            plain: false,
            italic: face.italic,
        })
    }

    pub(crate) fn plain(self, plain: bool) -> Self {
        Self { plain, ..self }
    }

    /// This face with tabular figures, as a column of numbers sets them.
    pub(crate) fn tabular(mut self) -> Self {
        if !self.features.iter().any(|feature| feature == "tnum") {
            self.features.push("tnum".to_string());
        }
        self
    }

    pub(crate) fn inked(&self, color: &str) -> Self {
        Self { color: color.to_string(), ..self.clone() }
    }

    pub(crate) fn family(&self) -> &str {
        &self.family
    }

    pub(crate) fn features(&self) -> &[String] {
        &self.features
    }

    /// The `font-style` the face paints with.
    pub(crate) fn slant(&self) -> &'static str {
        if self.italic { "italic" } else { "normal" }
    }

    pub(crate) fn font(&self) -> Font<'_> {
        Font { family: &self.family, size: self.size, weight: self.weight, italic: false, features: &self.features }
    }

    pub(crate) fn attrs(&self, anchor: Option<&str>) -> Attrs {
        let attrs = match anchor {
            Some(anchor) => Attrs::new().set("text-anchor", anchor),
            None => Attrs::new(),
        };
        if self.plain {
            let weight = if self.weight.is_some_and(|weight| weight >= 700.0) { "bold" } else { self.written.as_str() };
            return attrs.vega("font-family", self.family.as_str()).font_features(&self.features).num("font-size", self.size).set_if(self.italic, "font-style", "italic").set("font-weight", weight).set("fill", self.color.as_str());
        }
        attrs
            .vega("font-family", self.family.as_str())
            .font_features(&self.features)
            .num("font-size", self.size)
            .set("font-style", if self.italic { "italic" } else { "normal" })
            .set("font-weight", self.written.as_str())
            .set("fill", self.color.as_str())
    }
}

/// One planned axis: what its style draws and where its labels and title sit.
pub(crate) struct Planned {
    pub(crate) grid: Option<Line>,
    /// The value labels stand above their gridlines, which run out under them to the gutter's outer edge.
    pub(crate) labels_above: bool,
    /// Those labels stand on their rule's snapped pixel row (`tick_round`); a histogram's count axis stands them on the exact tick.
    pub(crate) above_snaps: bool,
    /// A threshold rule at a label's tick lifts it by its extra half-width: a single plot's labels read the rules, a facet panel's do not.
    pub(crate) above_lifts: bool,
    /// The tick marks an x axis draws.
    pub(crate) ticks: Option<Ticks>,
    /// How far the axis group hangs below (or beside) the plot (`ticks.offset`).
    pub(crate) offset: f64,
    /// The angle the labels turn to, in degrees (a band axis's; every other axis draws flat).
    pub(crate) angle: f64,
    pub(crate) labels: Ink,
    /// The ink of each label a `style.conditional` rule colors, by its rung's place; empty where none is.
    pub(crate) label_inks: Vec<Option<String>>,
    /// A category axis' labels painted as one text, a `tspan` per row, the full name on hover where
    /// it was cut. Each label's
    /// full name by its rung's place, `None` where it fits; `None` for every other axis, whose rows are texts of their own.
    pub(crate) names: Option<Vec<Option<String>>>,
    /// The rows of a name hang from the label's baseline, as an x axis's do, where a y axis centers them on the band.
    pub(crate) rows_down: bool,
    pub(crate) title: Option<Ink>,
    /// The whole title where the wrap cut it, for its hover.
    pub(crate) title_cut: Option<String>,
    pub(crate) placement: Placement,
    pub(crate) caption: String,
    /// The description of the mirror axis the placement's ghost draws: the axis's own, with no title.
    pub(crate) mirror_caption: Option<String>,
    /// Whether a label the overlap rule hides draws nothing: on a log axis the cadence hides
    /// minor ticks by design, and on any other value axis the parity rule thins a crowded ladder.
    pub(crate) drops_overlapped: bool,
    /// Every label draws whatever the overlap rule says of it: a bar's numeric x (`ContinuousXAxis`) runs no `labelOverlap`.
    pub(crate) paints_every_label: bool,
    /// The labels stand on their exact x, without the axis group's crisp half pixel: a heatmap's x axis
    /// (`heatmap_facet.rs::HeatmapXAxis::nodes` writes `plot_left + center`, the ticks alone snapped).
    pub(crate) exact_x: bool,
    /// Tick marks and gridlines snap down to the pixel, not to the nearest, and labels stand on their exact x: a line's
    /// text x under a mirror stands on band centers (`tick_snap`'s band arm).
    pub(crate) floor_ticks: bool,
    /// Whether a label of empty text still prints: a band axis prints every band's label, a null category's
    /// empty one too, while a value axis' blank label (a minor log tick d3's `tickFormat` blanks) draws none.
    pub(crate) prints_blank: bool,
    /// An authored `labels.expr` makes the labels: a label of several lines is one text, a `tspan` per line, where a dated
    /// band's year row stands as a text of its own.
    pub(crate) expr_lines: bool,
    /// `labels.visible: false` on a band axis: the labels are fitted and reserve their room, and none is painted.
    pub(crate) unpainted: bool,
    /// A 100% stack's value axis: its labels between zero and the whole wait for the x-ray.
    pub(crate) ends_at_rest: bool,
    /// `labels.visible: false` on an axis that reserves nothing for its labels: a value or time axis places none.
    pub(crate) hidden: bool,
    /// The x of each boundary tick between the periods a dated band axis's labels name, or under the labels that speak where
    /// the ladder skips bands, which stand where the labels do not.
    pub(crate) boundaries: Option<Vec<f64>>,
    /// A label the parity rule hides is painted at no opacity, as a dated band axis's are.
    pub(crate) parity: bool,
    /// The axis stands above the plot: its ticks rise from the top edge (`XEdge::Top`).
    pub(crate) above: bool,
    /// The axis draws nothing and reserves no room (a horizontal bar's value axis with its labels, grid, ticks and domain
    /// line hidden): no axis group is emitted for it.
    pub(crate) silent: bool,
}

impl Planned {
    /// Where an x axis's tick marks and gridlines stand before their snap to the crisp half pixel.
    pub(crate) fn tick_xs(&self) -> impl Iterator<Item = f64> + '_ {
        let stops = self.boundaries.as_deref().map_or_else(|| self.placement.rungs.iter().map(|rung| rung.x).collect(), <[f64]>::to_vec);
        stops.into_iter().map(|x| self.tick_at(x))
    }

    /// A band tick's position along its axis: the whole pixel it floors to (`tick_snap`'s band arm,
    /// `band_tick_snap`), where every other tick keeps its exact position until the crisp snap.
    pub(crate) fn tick_at(&self, along: f64) -> f64 {
        if self.floor_ticks { along.floor() } else { along }
    }
}

/// A time x axis as planned: its ticks (the x of each, where a gridline stands) and labels.
pub(crate) struct PlannedTime {
    grid: Option<Line>,
    /// The tick stubs the axis draws at each of its `ticks`, or at `stub_xs` where it ticks under its painted labels.
    stubs: Option<Ticks>,
    /// The x of each tick under a label a thinned bar's or scatter's axis paints, where its stubs stand alone (`TimeAxis::ticks_under_labels`).
    stub_xs: Option<Vec<f64>>,
    /// A tick sat past the plot's right edge and was snapped inward: the value gridlines end there too.
    edge_in: bool,
    /// How far the axis line hangs below the plot (`ticks.offset`).
    offset: f64,
    pub(crate) labels: Ink,
    pub(crate) placement: TimePlacement,
    ticks: Vec<f64>,
    caption: String,
    title: Option<Ink>,
    title_cut: Option<String>,
    /// The authored field the title draws (`x_label`, or `y_label` of a horizontal chart).
    title_field: &'static str,
    /// The axis stands above the plot (`XEdge::Top`): its labels rise and its stubs go up.
    pub(crate) above: bool,
    /// A line or area's two-row label under a top axis still stacks its second row below the first, as the line family
    /// paints it; a point plot's second row stands on the anchor with the first above it (`scatter_axis.rs`).
    rows_down: bool,
    /// Each label's own color where a `style.conditional` rule on the x column paints it, parallel to `placement.labels`.
    fills: Vec<Option<String>>,
    /// The axis paints no label (`labels.visible: false`); its ticks, grid and title stand.
    unpainted: bool,
}

impl Planned {
    /// The nodes of the label at `value`: on an axis resting at its ends, one between them waits for the x-ray.
    fn label_at_rest(&self, value: f64, nodes: Vec<Node>) -> Vec<Node> {
        if self.ends_at_rest && !xray::at_rest(value) {
            nodes.into_iter().map(xray::until_hover).collect()
        } else {
            nodes
        }
    }

    /// The labels a quantitative axis paints (what `axis_items` draws), or `None` for a band, point or time axis.
    fn painted_labels(&self) -> Option<impl Iterator<Item = &str>> {
        Some(self.painted_rungs()?.map(|rung| rung.text.as_str()))
    }

    /// The rungs under [`Self::painted_labels`].
    fn painted_rungs(&self) -> Option<impl Iterator<Item = &crate::plot::value_axis::PlacedRung>> {
        (["linear scale", "log scale", "sqrt scale"].iter().any(|scale| self.caption.contains(scale)) && !self.unpainted).then(|| {
            self.placement.rungs.iter().filter(|rung| rung.visible || self.paints_every_label || !self.drops_overlapped)
        })
    }

    /// The rungs the x-ray stands on, and the most of them it keeps: every number this axis prints takes its gridline, and
    /// where it prints none the theme's most (`lines`).
    fn xray_scale(&self, lines: usize) -> (Vec<crate::plot::value_axis::PlacedRung>, usize) {
        match self.painted_rungs().filter(|_| !self.hidden) {
            Some(painted) => (painted.cloned().collect(), usize::MAX),
            None => (self.placement.rungs.clone(), lines),
        }
    }
}

pub(crate) enum XPlanned {
    Value(Planned),
    Time(PlannedTime),
}

/// The days of the dates an x axis' `labels.values` keeps; an entry that cannot be read as a date
/// is the x gates' error.
fn x_parts_listed(context: &bind::context::Context, style: &AxisStyle) -> Option<Vec<f64>> {
    let values = style.crowding.as_ref()?.values.as_ref()?;
    Some(values.iter().filter_map(|v| v.as_str().and_then(|text| crate::time_labels::iso_format_day(context, text))).collect())
}

/// The words a time axis names its periods and midnights with, in the board language.
struct TimeWords {
    clock: [String; 2],
    /// The days an authored `labels.values` keeps a label on.
    listed: Option<Vec<f64>>,
}

/// A planned plot: the cell, the plot box in it, the title block and both axes.
pub struct PlotPlan {
    /// The plane that was planned where it is not the card's own, which the card draws: its end labels' names moved to a legend.
    pub(crate) keyed: Option<Box<bound::Plane>>,
    size: Size,
    /// The free room past the card's left and right edges, which a lone area's end values may run into.
    pub(crate) reach: (f64, f64),
    /// The x-ray's scale: the value axis's rungs, spelled as the values print. No axis reads them.
    xray_rungs: Option<Vec<crate::plot::value_axis::PlacedRung>>,
    /// The value axis prints nothing, so the x-ray prints its rungs' numbers.
    xray_numbers: bool,
    /// Where the capitals of the first name set above a horizontal bar's bars begin, which its zero line reaches up to.
    name_cap_top: Option<f64>,
    /// A capped column plot's height and its width before the cap: the plot the next pass judges its names' wrap at.
    column_judged: Option<(f64, f64)>,
    /// How far a capped column plot stands right of where the fit left it: the card's content but its title moves as one piece to center it.
    centering: f64,
    /// A support strip's nodes, in the canvas's coordinates.
    strip: Vec<Node>,
    /// A horizontal bar's column block, in the plot's coordinates: it paints after the marks' labels and before the axes.
    columns: Vec<Node>,
    pub(crate) background: String,
    /// The databox fill (`style.charts.plot.background`): a rect over the plot rectangle, behind its gridlines and marks.
    pub(crate) databox: Option<String>,
    /// The line chart's torn baseline, where it tears.
    tear: Option<LineTear>,
    /// The chart's canvas color, which a floating legend's labels are outlined in.
    canvas: String,
    chart_id: String,
    heading: Option<(ChartTitle, Vec<Node>)>,
    /// A facet panel, whose axis titles stamp no authored key (faceting rearranges which axis carries what).
    faceted: bool,
    /// The card's content edge, where its title starts.
    content_left: f64,
    pub plot: Rect,
    /// How far the axes' and marks' ink reaches past the plot, which annotation text clears.
    pub ink: annotation::Reach,
    pub(crate) x: XPlanned,
    /// The pixels the x range keeps off each plot edge, which a line's or area's marks are drawn at: the env's, with an end a
    /// drawn line stands on seated at 0.
    pub x_pad: Option<EdgePad>,
    /// The room the seated x ends gave up (`Env::x_spill`).
    pub x_spill: EdgePad,
    pub(crate) y: Planned,
    /// The value axes of the layers on a scale of their own, in layer order, each on its own side.
    layer_ys: Vec<Planned>,
    /// What each value axis decided.
    pub(crate) axes: Vec<crate::plot::value_axis::AxisRecord>,
    /// The y axis's tick marks and the edge it stands on, and how far a facet panel's axis stands off its plot (`None`
    /// for a single plot, whose stub at a horizontal rule's value continues that rule). Only a line or an area plot draws them.
    y_ticks: Option<(Ticks, Edge, Option<f64>)>,
    /// Each layer axis's tick marks and the edge it stands on, drawn in the axis's own group.
    layer_ticks: Vec<Option<(Ticks, Edge)>>,
    /// The x each y axis frame opens on (`y_baseline`): the base axis's, then each layer axis's.
    y_origins: Vec<f64>,
    /// The side legend and its origin in the plot's coordinates.
    legend: Option<(Legends, (f64, f64))>,
    /// The control that clears the board's view of the legend, in the card's coordinates.
    clear: Option<Node>,
    /// The endpoint rail's group, drawn beside the plot.
    rail: Option<RailPlanned>,
    /// The plot names its series without its rail: the plane to draw is its [`bound::Plane::without_rail`].
    without_rail: bool,
    /// The plot sets a horizontal bar's names above its bars: the plane to draw is its [`bound::Plane::names_above`].
    names_above: bool,
    /// A horizontal stack's top rail labels, in the card's coordinates.
    rail_labels: Vec<Node>,
    /// The measure runs along x: the bottom axis titles the authored `y_label`, the side one `x_label`.
    horizontal: bool,
    /// Where the side legend stands.
    legend_side: Option<board_model::style::legend::LegendEdge>,
    /// The spacing this plan applies, in the card's coordinates; measured only while the overlay records.
    spacing: Vec<SpaceBox>,
    /// Whether the y label on the plot's bottom edge rises off its gridline (every family but the histogram, and a
    /// facet panel).
    rises: bool,
    /// What the axes' labels raise: a point axis whose labels still collide at its last tilt.
    warnings: Vec<Diagnostic>,
}

/// An endpoint rail laid out: its group, the pane's offset from the plot's left edge and the canvas the concat draws.
pub(crate) struct RailPlanned {
    group: Node,
    /// The rail closed on a "+N more" entry.
    folded: bool,
    /// Its ends stand too close to match each label to its line.
    crowded: bool,
    offset: f64,
    /// The width the pane reserved for names.
    pane_w: f64,
    canvas_w: f64,
    /// The names' family, size, weight and style.
    face: (String, f64, String, &'static str),
    /// What `group` was stacked from, which stacks it again when an early series joins it.
    stack: RailStack,
}

/// The arguments of [`endpoint_rail::Measured::group`], and the findings its first stacking raised.
struct RailStack {
    chart_id: String,
    width: f64,
    domain: bound::ValueDomain,
    tear: Option<LineTear>,
    height: f64,
    bounds: (f64, f64),
    room_below: f64,
    warnings: Vec<Diagnostic>,
}

/// A plot's natural cell height at `width`: its content height, grown by `growth` (a torn bar's cap band,
/// [`crate::plot::bars::torn_growth`]), under the card and chart padding.
pub fn plot_height(frame: &bound::Frame, growth: f64, card_padding: f64, width: f64) -> Result<f64, Diagnostic> {
    Ok(frame.sizing.content_height(width)? * (1.0 + growth) + 2.0 * card_padding + frame.padding.top + frame.padding.bottom)
}

impl PlotPlan {
    /// How far the resting upright rules rise above the plot: to the first name's cap top, where names sit above bars.
    fn rule_rise(&self) -> f64 {
        self.name_cap_top.map_or(0.0, |top| (-top).max(0.0))
    }

    /// Whether a line is drawn at rest on the value each end of the x range stands for: an x gridline at exactly that value,
    /// or a y axis's domain line on that side of the plot. Hover has no part in it.
    pub(crate) fn ends_on_lines(&self, plot: &bound::Plane) -> Result<(bool, bool), Diagnostic> {
        let (first, last, ticks, gridded) = match (&plot.x().kind, &self.x) {
            (ScaleKind::Time(domain), XPlanned::Time(planned)) => {
                let (first, last) = day_extent(domain, false);
                (first, last, planned.placement.ticks.clone(), planned.grid.is_some())
            }
            (ScaleKind::Linear(axis), XPlanned::Value(planned)) => {
                let (first, last) = direction(&axis.domain);
                (first, last, planned.placement.rungs.iter().map(|rung| rung.value).collect(), planned.grid.is_some())
            }
            _ => return Err(diag::err_internal("the ends of a line's x range stand on a time or a number axis")),
        };
        let domain_line = |edge: Edge| plot.axis_styles().y.iter().any(|axis| axis.domain.is_some() && axis.offset == 0.0 && axis.side == edge);
        Ok((domain_line(Edge::Left) || (gridded && ticks.contains(&first)), domain_line(Edge::Right) || (gridded && ticks.contains(&last))))
    }

    /// How much taller a rail concat's sizing render is than the height it was planned at: the
    /// correction
    /// decides how far pane 0 may shrink from a probe whose title wraps at the card's whole width (pane 0's own pre-correction width), then the real title wraps at the
    /// narrower width the rail leaves it, and every line the narrower wrap adds is chrome the shrink never saw (`fontSize + 2` each).
    /// The paint at the slot's decided height does not repeat it.
    pub fn rail_probe_growth(&self, texts: (Option<&str>, Option<&str>), heading: Option<&Heading>, width: f64, book: &FontBook) -> Result<f64, Diagnostic> {
        let (Some(_), Some((real, _)), Some(wide)) = (&self.rail, &self.heading, heading_title(texts, heading, width, book)?) else { return Ok(0.0) };
        Ok((real.band.height() - wide.band.height()).max(0.0))
    }

    /// The ink a mirror's ghost rules take: the labels' of the value axis, which a horizontal bar stands along x.
    pub fn ghost_ink(&self) -> &str {
        match (&self.x, self.horizontal) {
            (XPlanned::Value(x), true) => &x.labels.color,
            _ => &self.y.labels.color,
        }
    }

    /// Whether the plot sets a horizontal bar's names above its bars.
    pub fn names_above(&self) -> bool {
        self.names_above
    }

    /// The canvas the plan draws: the cell, or a padded plot's grown canvas.
    pub fn canvas(&self) -> Size {
        self.size
    }

    /// The title's band, when the chart is titled.
    pub fn title(&self) -> Option<TitleMetrics> {
        self.heading.as_ref().map(|(title, _)| title.band)
    }

    /// Where the plan stood the side legend: the decision to freeze for the layouts after it.
    pub fn legend_side(&self) -> Option<board_model::style::legend::LegendEdge> {
        self.legend_side
    }

    /// Whether the plan stood a top legend and then dropped it where it yields to the plot ([`legend::Legends::of`]).
    pub fn legend_yielded(&self) -> bool {
        self.legend_side == Some(board_model::style::legend::LegendEdge::Top) && self.legend.is_none()
    }

    /// The warnings the axes' labels raised, then the card's width raised against the plot's title and
    /// subtitle: the geometry detectors in order.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        let title = self.heading.iter().flat_map(|(title, _)| &title.diagnostics);
        self.warnings.iter().chain(title).cloned().collect()
    }
}

fn side_of(edge: Edge, horizontal: bool) -> Result<Side, Diagnostic> {
    match (edge, horizontal) {
        (Edge::Bottom, true) => Ok(Side::Bottom),
        (Edge::Top, true) => Ok(Side::Top),
        (Edge::Left, false) => Ok(Side::Left),
        (Edge::Right, false) => Ok(Side::Right),
        _ => Err(diag::err_internal(format!("a value axis on the {edge:?} edge of the wrong orientation"))),
    }
}

/// A discrete domain's description: its count and values, the middle elided past seven
/// (`domainCaption`'s `maxlen`).
pub(crate) fn discrete_description(count: usize, values: &[String]) -> String {
    const LISTED: usize = 7;
    let listed = match values.split_last() {
        Some((last, _)) if values.len() > LISTED => format!("{}, ending with {last}", values[..LISTED - 2].join(", ")),
        _ => values.join(", "),
    };
    format!("{count} value{}: {listed}", if count == 1 { "" } else { "s" })
}

/// The labels a value axis's description prints its ends as.
pub(crate) enum EndLabels<'a> {
    /// The axis's own ([`bind::families::cartesian::axis_text`]).
    Own,
    /// A mirror's own `format` ([`bind::families::cartesian::relabel_text`]).
    Relabeled(&'a bind::formats::ResolvedFormat),
    /// A facet's mirror, which prints each rung of its own `format` alone.
    FacetRelabeled(&'a bind::formats::ResolvedFormat),
}

impl EndLabels<'_> {
    fn text(&self, context: &Context, axis: &bound::ValueAxis, rungs: &[f64], value: f64) -> Result<String, Diagnostic> {
        match self {
            EndLabels::Own => Ok(bind::families::cartesian::axis_text(context, axis, rungs, &[value])?.concat()),
            EndLabels::Relabeled(format) => Ok(bind::families::cartesian::relabel_text(context, &axis.domain, &axis.labeling, format, rungs, &[value])?.concat()),
            EndLabels::FacetRelabeled(format) => format.paint_tick(&context.number_locale, value),
        }
    }
}

/// Vega's description of an axis: a value axis's by its ends, printed as `labels` over the drawn ladder `rungs`.
///
/// `parts`: the axis's faces, whose `labels.format` a discrete axis's caption lists its categories
/// through (the
/// labels paint raw under it, and are listed raw under a `labels.expr`); a dated band lists its
/// buckets as they are.
/// `over_data`: a line's or area's number x captions the extent of its data, not the niced domain it draws (`x_axis_caption`).
pub(crate) fn caption(context: &Context, channel: &str, title: Option<&str>, scale: &Scale, (labels, rungs): (EndLabels<'_>, &[f64]), parts: Option<&Parts>, over_data: bool) -> Result<String, Diagnostic> {
    let title = title.map(crate::chrome::axis_caption::caption_title);
    let title = title.as_deref();
    // Vega's linear scale over a NaN domain, which a histogram over no numbers draws.
    if let ScaleKind::NoNumbers = &scale.kind {
        return Ok(axis_description(channel, title, "linear", &span_description("NaN", "NaN")));
    }
    if let ScaleKind::Band(domain) | ScaleKind::Point { domain, .. } | ScaleKind::Plateau { domain, .. } = &scale.kind {
        // A number a quantitative channel stands on a band is spoken as the axis's own `~s` format reads it; a null's band is spoken as NaN.
        let spoken = match (parts.and_then(|parts| parts.format.as_deref()), domain.grain()) {
            (Some(spec), None) => domain.text().iter().map(|text| ::bind::formats::locale::category_label_text(&context.number_locale, text, Some(spec), board_model::style::font::LetterCase::None)).collect::<Result<_, _>>()?,
            _ if domain.numbers() => domain.text().iter().map(|text| if text.is_empty() { Ok("NaN".to_string()) } else { text.parse::<f64>().map_err(|error| diag::err_internal(error.to_string())).and_then(|value| format_float(&context.number_locale.locale, Some(".3~s"), value).map_err(diag::err_internal)) }).collect::<Result<_, _>>()?,
            _ => domain.listed(),
        };
        return Ok(axis_description(channel, title, "discrete", &discrete_description(domain.keys().len(), &spoken)));
    }
    let axis = linear(scale, channel)?;
    let (start, stop) = if over_data { (axis.domain.extent.lo(), axis.domain.extent.hi()) } else { direction(&axis.domain) };
    // A measure of dates is a time scale to Vega, though its ladder is drawn over day numbers.
    if matches!(axis.domain.ladder, bound::Ladder::Dates { .. }) {
        let format = match labels {
            EndLabels::Relabeled(format) | EndLabels::FacetRelabeled(format) => format,
            EndLabels::Own => &axis.format,
        };
        let format = Some(format.spec.clone()).filter(|spec| d3rs::format_spec::is_time_format(spec));
        let scale = CaptionScale::Time { utc: false, aware: false, domain: (start * MS_PER_DAY, stop * MS_PER_DAY), format };
        let channel = if channel == "X" { AxisChannel::X } else { AxisChannel::Y };
        return AxisCaption { title: title.map(str::to_string), scale, bare: false }.describe(context, channel).map_err(diag::err_internal);
    }
    // Vega's scale over no value spans `[Infinity, -Infinity]`.
    if axis.is_unfed() {
        return Ok(axis_description(channel, title, axis.domain.scale.name(), &span_description("Infinity", "\u{2212}Infinity")));
    }
    let ends = span_description(&labels.text(context, axis, rungs, start)?, &labels.text(context, axis, rungs, stop)?);
    Ok(axis_description(channel, title, axis.domain.scale.name(), &ends))
}

/// Whether `scale` is a band or point scale.
fn is_band(scale: &Scale) -> bool {
    matches!(scale.kind, ScaleKind::Band(_) | ScaleKind::Point { .. } | ScaleKind::Plateau { .. })
}

/// Whether a label the overlap rule hides on `plot`'s `channel` axis over `scale` draws nothing.
/// `labelOverlap` runs
/// (the mantissa cadence on log, parity on the rest, `visible_tick_labels`) on a value axis of a
/// scatter, a bar, a
/// histogram's x and a line or area's y and numeric x (a layer past the base's range collapses the plot, so its ladder crowds); a
/// histogram's count axis paints every label, so it refuses a hidden one.
fn drops_hidden_labels(plot: &bound::Plane, scale: &Scale, channel: &str) -> bool {
    // The base layer's family decides: a bar under line layers still thins its value axis.
    let has = |mark: fn(&Mark) -> bool| plot.layers().first().is_some_and(|layer| mark(&layer.mark));
    matches!(&scale.kind, ScaleKind::Linear(_))
        && match channel {
            "X" => true,
            _ => !has(|mark| matches!(mark, Mark::Bins)),
        }
}

/// Whether every label of `plot`'s `channel` axis over `scale` draws, hidden by the overlap rule or
/// not: a bar
/// paints a numeric x's ladder whole (`ContinuousXAxis::nodes`), where a scatter's or a histogram's x runs `labelOverlap`.
fn paints_all_labels(plot: &bound::Plane, scale: &Scale, channel: &str) -> bool {
    let ordinal = matches!(&scale.kind, ScaleKind::Linear(axis) if axis.ordinal);
    channel == "X" && matches!(&scale.kind, ScaleKind::Linear(_)) && plot.orient() == bound::Orient::Vertical && (ordinal || plot.layers().first().is_some_and(|layer| matches!(layer.mark, Mark::Bars)))
}

/// An axis laid over `scale` by its walked `style`, with the faces it paints in and the title text.
pub(crate) struct Parts {
    pub(crate) edge: Edge,
    pub(crate) labels: Ink,
    case: board_model::style::font::LetterCase,
    /// The authored `labels.expr`, compiled by [`parts`]; the labels paint what it makes of them.
    pub(crate) expr: Option<String>,
    /// The number spec a band axis's categories read through (`Labels::format`).
    format: Option<String>,
    pub(crate) title: Option<Ink>,
    pub(crate) title_text: Option<String>,
    /// The authored title where [`wrap_title`] cut it.
    pub(crate) title_cut: Option<String>,
    /// `title_text` is already wrapped at the panel's width, its lines joined by `\n`.
    pub(crate) wraps_title: bool,
    /// The authored `title.angle` is 0: a value axis on the side stands its title flat above its labels.
    pub(crate) title_flat: bool,
    pub(crate) padding: f64,
    pub(crate) title_padding: f64,
    min_gap: f64,
    flush: Option<f64>,
    pub(crate) limit: f64,
    /// The angle the labels of a left or right axis turn to, in degrees.
    angle: f64,
    /// The `labels.angle` an undated band or point axis tilts its labels to, whatever the overlap rule would pick.
    authored_tilt: Option<f64>,
    /// The `labels.align` a bar's or point axis's band labels anchor on, in place of the angle's own.
    authored_align: Option<Align>,
    pub(crate) offset: f64,
    pub(crate) ticks: Option<Ticks>,
    /// The marks' look when an interval time axis draws them over `ticks.visible: false`.
    pub(crate) tick_look: Ticks,
    mirror: bool,
    /// The mirror's ghost stands on the primary's own edge, aligned as it is ([`ValueLabels::ghost_aligned`]).
    ghost_aligned: bool,
    /// The width of a support strip's column block between a beside axis's labels and the plot, which widens their padding.
    block: f64,
    /// Whether a band axis picks its tilt and clears its block over the raw categories, which a `labels.expr` rewrites: the
    /// axis under a support strip, whose composed arm measures them so.
    measures_raw: bool,
    /// The labels stand above their gridlines ([`AxisStyle::labels_above`]).
    labels_above: bool,
    /// A left axis's above-gridline labels start at the gutter's outer edge (`labels.align: left`).
    start_outer: bool,
    mirror_relabel: Option<bind::bound::MirrorRelabel>,
    /// The axis stands on the mirror's own edge ([`Mirror::Swapped`]): a facet panel's in-cell axis beside a left primary.
    mirror_swapped: bool,
    /// The axis's labels are hidden (`labels.visible: false`): it paints and reserves nothing for them, though a band axis's bands
    /// are sized by the face they would wear.
    pub(crate) labels_hidden: bool,
    /// The axis draws no label yet reserves the room they would take: a line's or area's x axis with hidden labels (`LineXAxis::nodes`
    /// gates only the label marks).
    pub(crate) labels_unpainted: bool,
    /// The axis keeps its band geometry, ticks and gridlines but reserves no room for its labels: a scatter's category axis with hidden
    /// labels (`scatter_axis.rs`: `labels_hidden`).
    labels_unreserved: bool,
    /// A horizontal bar's category labels center on their gutter (`labels.align: center`): each is anchored `middle` at half
    /// the widest label past the breathing room (`CategoryGutter::at`).
    centered: bool,
}

/// What an authored `labels.angle` does on an axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AuthoredAngle {
    /// The axis turns its labels to it about their anchors: a histogram's count axis (`histogram/layout.rs`, `y_angle`), a
    /// heatmap's category y (`heatmap/layout.rs`, `y_angle`) and a line's or area's numeric x (`bare_label_layout`).
    Turns,
    /// A y value axis, a scatter's or bar's numeric or value axis, a histogram's x, a band or point axis beside the plot and a
    /// faceted heatmap's y draw flat whatever it says.
    Ignored,
    /// A bar's, scatter's or heatmap's band or point axis, dated or not, tilts its labels to it, whatever the overlap rule would pick
    /// (`Overlap::Authored`), and keeps the angle's own anchor whatever `labels.align` says.
    Tilts,
    /// A line's or area's point axis tilts as [`Self::Tilts`] does, and anchors its labels as `labels.align` says
    /// (`nominal_label_anchor`).
    TiltsAligned,
    /// A grained time x of a line or area skips its thinning ladder and labels every bucket at the angle
    /// (`TimeAxis::angled`).
    TimeTilts,
}

impl AuthoredAngle {
    /// This reading on a line's or area's axis, when `lines` (`bare_label_layout`, `nominal_label_anchor`).
    fn on_lines(self, lines: bool, scale: &Scale) -> Self {
        match self {
            Self::Ignored if lines => Self::Turns,
            Self::Tilts if lines && matches!(scale.kind, ScaleKind::Point { .. } | ScaleKind::Plateau { .. }) => Self::TiltsAligned,
            reading => reading,
        }
    }

    /// This reading on an axis beside the plot, whose labels stand in a column and never tilt: a
    /// band or point
    /// scale is drawn flat there, whatever angle or alignment it says.
    fn beside(self) -> Self {
        if matches!(self, Self::Tilts | Self::TiltsAligned) { Self::Ignored } else { self }
    }

    /// The reading of the axis over `scale`; `histogram` is the plot's count axis.
    fn of(scale: &Scale, histogram: bool) -> Self {
        match (&scale.kind, histogram) {
            (ScaleKind::Linear(_), true) => Self::Turns,
            (ScaleKind::Linear(_) | ScaleKind::Padded(_) | ScaleKind::NoNumbers, _) => Self::Ignored,
            (ScaleKind::Time(_), _) => Self::TimeTilts,
            (ScaleKind::Band(_) | ScaleKind::Point { .. } | ScaleKind::Plateau { .. }, _) => Self::Tilts,
        }
    }
}

/// `style` with its labels drawn: a hidden axis's own face, shown.
fn shown(style: &AxisStyle) -> AxisStyle {
    AxisStyle { labels: style.labels.clone().or_else(|| style.hidden_labels.clone()), ..style.clone() }
}

/// An axis with no labels, grid, ticks, domain line or title: a horizontal bar's value axis that way is no axis at all.
pub(crate) fn silent_axis(style: &AxisStyle) -> bool {
    style.labels.is_none() && style.grid.is_none() && style.ticks.is_none() && style.domain.is_none() && style.title.is_none()
}

/// The title style of an axis with no title.
pub(crate) fn no_title_style() -> AxisTitleStyle {
    AxisTitleStyle { font: crate::chrome::font::Font::default(), padding: None, visible: Some(false) }
}

/// `band`: the axis stands over a band or point scale; `title`: the title text bind gives the axis;
/// `reads`: what an authored `labels.angle` does here.
pub(crate) fn parts(style: &AxisStyle, band: bool, title: Option<&str>, reads: AuthoredAngle) -> Result<Parts, Diagnostic> {
    // An axis with hidden labels keeps the face bind walked for them: it draws no label and reserves no padding for one.
    let hidden = style.labels.is_none();
    let labels = style.labels.as_ref().or(style.hidden_labels.as_ref()).expect("bind walks every axis's labels, shown or hidden");
    if let Some(src) = &labels.expr {
        crate::labels_expr::compile(src)?;
    }
    let limit = match labels.max_width {
        Engine::Value(width) => width,
        Engine::Rule(_) => LABEL_LIMIT,
    };
    // A band axis's bottom labels have no edge for `inward` to resolve against, which a theme sets
    // for the bars' category axis in general.
    // A left axis authored `labels.align: right` is its ghost's own edge: the ghost copies the align and its gutter is measured
    // over its labels (`ghost_aligned`).
    let ghost_aligned = !band && style.mirror && style.side == Edge::Left && matches!(&labels.align, Engine::Value(TextAlign::Right));
    let band_anchor = match (&labels.align, reads) {
        (Engine::Value(TextAlign::Left), AuthoredAngle::TiltsAligned | AuthoredAngle::TimeTilts) => Some(Align::Left),
        (Engine::Value(TextAlign::Center), AuthoredAngle::TiltsAligned | AuthoredAngle::TimeTilts) => Some(Align::Center),
        (Engine::Value(TextAlign::Right), AuthoredAngle::TiltsAligned | AuthoredAngle::TimeTilts) => Some(Align::Right),
        _ => None,
    };
    // A bar's or scatter's category labels keep the angle's anchor whatever the axis says.
    let angle = match (&labels.angle, reads) {
        _ if hidden => 0.0,
        (Engine::Value(angle), AuthoredAngle::Turns) => *angle,
        _ => 0.0,
    };
    let title_ink = style
        .title
        .as_ref()
        .map(|title| {
            Ok::<_, Diagnostic>((Ink::of(&title.face)?, title.padding))
        })
        .transpose()?;
    if title_ink.is_some() != title.is_some() {
        return Err(diag::err_internal("bind hands a scale its title text exactly where its axis style draws a title"));
    }
    let (title_ink, title_padding) = title_ink.map_or((None, 0.0), |(ink, padding)| (Some(ink), padding));
    Ok(Parts {
        ghost_aligned,
        edge: style.side,
        labels: Ink::of(&labels.face)?,
        case: labels.case,
        expr: labels.expr.clone(),
        format: labels.format.clone(),
        title: title_ink,
        title_text: title.map(str::to_string),
        title_cut: None,
        wraps_title: false,
        title_flat: style.title.as_ref().is_some_and(|title| matches!(title.angle, Engine::Value(angle) if angle == 0.0)),
        padding: if hidden { 0.0 } else { labels.padding },
        title_padding,
        min_gap: labels.min_gap,
        flush: labels.flush,
        limit,
        angle,
        authored_tilt: match (&labels.angle, reads) {
            (Engine::Value(angle), AuthoredAngle::Tilts | AuthoredAngle::TiltsAligned | AuthoredAngle::TimeTilts) if !hidden => Some(*angle),
            _ => None,
        },
        authored_align: band_anchor,
        offset: style.offset,
        ticks: style.ticks.clone(),
        tick_look: style.tick_look.clone(),
        mirror: style.mirror,
        mirror_relabel: style.mirror_relabel.clone(),
        mirror_swapped: false,
        labels_hidden: hidden,
        labels_unpainted: false,
        labels_unreserved: false,
        centered: false,
        block: 0.0,
        measures_raw: false,
        labels_above: style.labels_above,
        start_outer: style.side == Edge::Left && matches!(&labels.align, Engine::Value(TextAlign::Left)),
    })
}

/// The title an axis paints (`across`: along the top or bottom edge, else beside the plot): it
/// wraps to at most two lines inside the chart's height
/// (`wrap_axis_title`, `extent`), and lets one longer than its plot overflow the plot. A truncated authored title
/// warns; a hidden title's warning is [`hidden_title_warning`]'s. A facet panel wraps in the
/// card's budget (`PanelAt::title_extent`), which the caller passes as `extent`.
fn wrap_title(parts: &mut Parts, authored_field: &str, across: bool, (extent, panels): (f64, f64), env: &Env) -> Result<Option<Diagnostic>, Diagnostic> {
    let (Some(ink), Some(text)) = (&parts.title, &parts.title_text) else { return Ok(None) };
    if matches!(parts.edge, Edge::Top | Edge::Bottom) != across {
        return Ok(None);
    }
    let font = ink.font();
    let (lines, cut) = crate::chrome::wrap::wrap_axis_title(text, extent, panels, &|part| env.book.run(part, &font).map(|run| run.advance)).map_err(diag::err_internal)?;
    let warning = cut.then(|| diag::warn_axis_title_truncated(env.chart_id, authored_field, text.as_str()));
    parts.title_cut = cut.then(|| text.clone());
    parts.title_text = Some(lines.join("\n"));
    parts.wraps_title = across;
    Ok(warning)
}

/// The warning for an axis title, drawn (`title` is the scale's text) or hidden by its style, that
/// is cut when it
/// wraps to two lines in `extent` shared by `panels` (`wrapped_axis_title`): a facet's bottom
/// title, which its panels do not wrap.
pub(crate) fn axis_title_warning(style: &AxisStyle, title: Option<&str>, authored_field: &str, extent: (f64, f64), env: &Env) -> Result<Option<Diagnostic>, Diagnostic> {
    let (Some(face), Some(text)) = (&style.title, title.filter(|text| !text.is_empty())) else {
        return hidden_title_warning(style, authored_field, extent, env);
    };
    let ink = Ink::of(&face.face)?;
    let font = ink.font();
    let (_, cut) = crate::chrome::wrap::wrap_axis_title(text, extent.0, extent.1, &|part| env.book.run(part, &font).map(|run| run.advance)).map_err(diag::err_internal)?;
    Ok(cut.then(|| diag::warn_axis_title_truncated(env.chart_id, authored_field, text)))
}

/// The warning for an axis title the style hides, which still wraps and warns when it cuts.
pub(crate) fn hidden_title_warning(style: &AxisStyle, authored_field: &str, (extent, panels): (f64, f64), env: &Env) -> Result<Option<Diagnostic>, Diagnostic> {
    let (Some(title), Some(text)) = (&style.hidden_title, &style.hidden_title_text) else { return Ok(None) };
    let ink = Ink::of(&title.face)?;
    let font = ink.font();
    let (_, cut) = crate::chrome::wrap::wrap_axis_title(text, extent, panels, &|part| env.book.run(part, &font).map(|run| run.advance)).map_err(diag::err_internal)?;
    Ok(cut.then(|| diag::warn_axis_title_truncated(env.chart_id, authored_field, text.as_str())))
}

impl Parts {
    /// The title as the composer paints a row axis's or a left axis's: hidden when the axis has none.
    pub(crate) fn title_style(&self) -> AxisTitleStyle {
        match &self.title {
            Some(face) => AxisTitleStyle {
                font: crate::chrome::font::Font { family: Some(face.family().to_string()), features: face.features().to_vec(), color: Some(face.color.clone()), size: Some(face.size), weight: Some(face.written.parse::<f64>().map_or_else(|_| serde_json::Value::from(face.written.as_str()), serde_json::Value::from)), style: Some(face.slant().to_string()), ..crate::chrome::font::Font::default() },
                padding: Some(self.title_padding),
                visible: Some(true),
            },
            None => no_title_style(),
        }
    }

    /// The authored `labels.expr`, parsed for the scale `scale` names.
    pub(crate) fn expr(&self, scale: &'static str) -> Result<Option<crate::labels_expr::Expr>, Diagnostic> {
        self.expr.as_deref().map(|src| crate::labels_expr::parse_on(src, scale).map_err(Diagnostic::refused)).transpose()
    }

    /// Whether a beside axis's labels sit on their own side: `inward`, or the edge's own `left`/`right`, grows them
    /// back across the axis from a `labelPadding` measured off the widest (`y_labels_own_side`, the
    /// horizontal bar's `cat_flip`). A `labels.expr` or a date axis paints through a `labelExpr` and keeps
    /// Vega-Lite's away-side default.
    pub(crate) fn labels_own_side(&self, align: &Engine<TextAlign, Auto>, dated: bool) -> bool {
        let own = match self.edge {
            Edge::Left => TextAlign::Left,
            Edge::Right => TextAlign::Right,
            Edge::Top | Edge::Bottom => return false,
        };
        matches!(align, Engine::Value(a) if *a == TextAlign::Inward || *a == own) && !dated && self.expr.is_none()
    }

    /// The `labelPadding` baked for own-side labels: the widest of `texts` capped at the label
    /// limit, plus its
    /// breathing room.
    pub(crate) fn own_side_padding(&self, texts: &[String], book: &FontBook) -> Result<f64, Diagnostic> {
        Ok(self.widest_label(texts, book)?.min(self.limit) + BREATHING_ROOM)
    }

    /// The widest of `texts`, shaped in the painted face, which a gutter is measured by
    /// (`horizontal.rs::cat_gutters`).
    pub(crate) fn widest_label(&self, texts: &[String], book: &FontBook) -> Result<f64, Diagnostic> {
        let font = self.labels.font();
        let widths = texts.iter().map(|text| book.run(text, &font).map(|run| run.advance)).collect::<Result<Vec<_>, _>>().map_err(diag::err_internal)?;
        Ok(widths.into_iter().fold(0.0, f64::max))
    }

    /// The text a band axis paints for each of `domain`'s bands: the band itself, or `labels.expr`'s rewrite of it.
    pub(crate) fn band_texts(&self, context: &bind::context::Context, scale: &'static str, domain: &[String]) -> Result<Vec<String>, Diagnostic> {
        let spoken = match self.expr(scale)? {
            Some(expr) => crate::labels_expr::band_texts(context, &expr, domain).map_err(Diagnostic::refused)?,
            None => domain.to_vec(),
        };
        spoken.iter().map(|text| crate::plot::time_cadence::cased(self.case, text)).collect()
    }
}

fn axis<'a>(scale: &'a Scale, parts: &'a Parts, horizontal: bool, env: &'a Env) -> Result<ValueAxis<'a>, Diagnostic> {
    let value = linear(scale, if horizontal { "x" } else { "y" })?;
    let title = match (&parts.title, &parts.title_text) {
        (Some(ink), Some(text)) => Some(AxisTitle { text, font: ink.font(), padding: parts.title_padding, wraps: parts.wraps_title, flat: parts.title_flat && !horizontal }),
        _ => None,
    };
    let labels = ValueLabels {
        font: parts.labels.font(),
        format: &value.format,
        labeling: &value.labeling,
        locale: &env.context.number_locale,
        side: side_of(parts.edge, horizontal)?,
        min_gap: parts.min_gap,
        flush: parts.flush,
        limit: parts.limit,
        // A y axis moved out by `ticks.offset` hangs its labels, gutter and title that far further (`ax_off_y + val_tick_size`).
        tick: parts.ticks.as_ref().map_or(0.0, |ticks| ticks.length) + if horizontal { 0.0 } else { parts.offset },
        padding: parts.padding,
        rule: env.rule,
        estimate_extent: value.domain.extent,
        estimate: value.estimate.as_deref(),
        // A facet's panels carry no `mirror` (the composer paints the ghost), so the swap reads the relabeling alone.
        mirror: match &parts.mirror_relabel {
            Some(relabel) if parts.mirror_swapped => Some(Mirror::Swapped { format: relabel.format.as_ref(), expr: relabel.expr.as_deref() }),
            Some(relabel) => parts.mirror.then_some(Mirror::Relabel { format: relabel.format.as_ref(), expr: relabel.expr.as_deref() }),
            None => parts.mirror.then_some(Mirror::Repeat),
        },
        expr: parts.expr.as_deref().map(|src| LabelExpr { src, scale: if horizontal { "x" } else { "y" }, spec: Some(value.format.spec.as_str()).filter(|spec| !spec.is_empty()) }),
        case: parts.case,
        ghost_aligned: parts.ghost_aligned,
        title,
    };
    Ok(ValueAxis::new(&value.domain, labels, env.book)?.labels_above(parts.labels_above, parts.start_outer).tilted(parts.angle).labels_hidden(parts.labels_hidden))
}

/// How much of a time axis's width a line's or an area's endpoint rail takes; a bar's rail leaves the axis its whole width.
fn time_rail_w(plot: &bound::Plane, rail: Option<&endpoint_rail::Measured>) -> f64 {
    match plot.layers().first().map(|layer| &layer.mark) {
        Some(Mark::Lines(_) | Mark::Areas(_)) => rail.map_or(0.0, |rail| rail.pane_w + rail.offset()),
        _ => 0.0,
    }
}

/// A time x axis over `domain` in a cell of `cell`. Its crowding is judged against `crowd_width` (a facet panel's spec
/// width, else the cell's) less the endpoint rail (`rail_w`) by the theme's usable ratio, and a clipped edge period against
/// `edge_width` less the rail, which is estimated before its fit settles. A point plot reads
/// `crowd_width` for its
/// edge periods and its clock; a line's clock reads the cell.
///
/// `points`: the marks are points, which draw only the clock's ticks where a line also names the data's end
/// points and its days (`scatter_axis.rs:675, 908-934`).
fn time_axis<'a>(domain: &'a TimeDomain, style: &'a AxisStyle, parts: &'a Parts, cell: Size, crowd_width: f64, edge_width: f64, env: &Env<'a>, words: &'a TimeWords, points: bool, estimated: bool, spans_buckets: bool, rail_w: f64) -> Result<TimeAxis<'a>, Diagnostic> {
    let context = env.context;
    let time = style.crowding.as_ref().ok_or_else(|| diag::err_internal("bind hands a temporal x axis its crowding style"))?;
    let inset = env.x_inset.ok_or_else(|| diag::err_internal("a time x axis is planned with its edge pad stated"))?;
    // A line or area leaves its days to the axis when its labels show with no authored format or angle (`plan_for`).
    let day_labels = if style.labels.is_some() && domain.label_format.is_none() && parts.authored_tilt.is_none() { DayLabels::OnDayTicks } else { DayLabels::Off };
    // A point plot's whole date axis, its clock included, is resolved at the crowding width; a line's clock reads the plot.
    let clock_width = if points { crowd_width } else { cell.width };
    let labels = TimeLabels {
        font: parts.labels.font(),
        limit: parts.limit,
        offset: parts.padding,
        min_gap: parts.min_gap,
        tick_unit: match &time.tick_cadence {
            None => TimeUnitSetting::Absent,
            Some(cadence) if cadence.unit == "auto" => TimeUnitSetting::Auto,
            Some(cadence) => TimeUnitSetting::Unit(bind::temporal::parse_authored_time_unit(&cadence.unit).ok_or_else(|| crate::time_ladder::no_cadence(&cadence.unit))?),
        },
        tick_step: time.tick_cadence.as_ref().and_then(|cadence| cadence.step),
        label_unit: match time.label_unit.as_deref().map(|name| bind::temporal::NamedLabelUnit::parse(name).ok_or_else(|| diag::err_internal(format!("axis_x.labels.time_unit {name:?} is not a label time unit")))).transpose()? {
            None => LabelGrain::Absent,
            Some(bind::temporal::NamedLabelUnit::Auto) => LabelGrain::Auto,
            Some(bind::temporal::NamedLabelUnit::Raw(part)) => LabelGrain::Raw(part),
            Some(bind::temporal::NamedLabelUnit::Calendar(unit)) => LabelGrain::Calendar(unit),
        },
        crowding: Crowding {
            skip: time.skip,
            tilt: time.tilt.as_deref(),
            usable_width: if points && !estimated { (crowd_width - rail_w).max(1.0) * time.usable_ratio } else { (edge_width - rail_w).max(1.0) },
            flush: parts.flush,
            font_size: parts.labels.size,
            bucket_aligned: spans_buckets,
        },
        // A scatter's or bar's edge periods are judged against the crowding width, a line's against the plot's estimate;
        // both stand in the slot less the endpoint rail (`line/layout.rs`: `x_slot_w`, `plot_w_estimate`).
        edge_width: if points && !estimated { (crowd_width - rail_w).max(1.0) * time.usable_ratio } else { (edge_width - rail_w).max(1.0) },
        inset,
        case: parts.case,
        tick_count: time.ticks_count,
        format: domain.label_format.as_deref().map(|spec| AuthoredTimeFormat::parse(context, "time axis", Some(spec)).expect("bind validated the label format").expect("bind keeps only a time format")),
        clock: Clock { hours24: time.hours24, outer_width: clock_width, available_width: clock_width - rail_w, day_labels, words: &words.clock, points: !points, edge_points: true, authored_values: time.values.is_some() },
        spans_buckets,
        listed: words.listed.as_deref(),
        expr: parts.expr.as_deref(),
    };
    let axis = TimeAxis::angled(context, domain, labels, env.book, parts.authored_tilt)?.aligned(parts.authored_align).on_top(parts.edge == Edge::Top).labels_hidden(parts.labels_hidden).spilling(env.x_spill);
    Ok(match (&parts.title, &parts.title_text) {
        (Some(ink), Some(text)) => axis.titled(AxisTitle { text, font: ink.font(), padding: parts.title_padding, wraps: parts.wraps_title, flat: false }, parts.offset),
        _ => axis,
    })
}

/// Vega's description of a time axis (`axisCaption`, `domainCaption`): a `utc` scale over the bucket
/// starts under a calendar grain, a `time` scale over the instants without one, its two ends printed
/// by the grain's default format (`temporal.rs::time_unit_specifier`) or, with no grain, by
/// `%A, %d %B %Y, %X`. `padded` is the inset and the plot's width of a scale that pads its domain
/// ([`padded_extent`]), which the description then names the ends of.
fn time_caption(context: &bind::context::Context, domain: &TimeDomain, title: Option<&str>, padded: Option<(f64, f64)>, (spans_buckets, drawn_as_lines): (bool, bool)) -> Result<String, Diagnostic> {
    let grain_spec = match domain.grain() {
        Some(TimeUnit::Year) => Some("%Y"),
        Some(TimeUnit::YearQuarter) => Some("%Y Q%q"),
        Some(TimeUnit::YearMonth) => Some("%b %Y"),
        Some(TimeUnit::YearWeek) => Some("%Y W%U"),
        Some(TimeUnit::YearMonthDate) => Some("%b %d, %Y"),
        None => None,
    };
    let mut extent = day_extent(domain, spans_buckets);
    // No finite date feeds a line's or area's scale when every one is a year below 100, yet its description names the dates as written.
    if drawn_as_lines && domain.buckets.iter().all(|bucket| bucket.nan) && !domain.buckets.is_empty() {
        let written = domain.buckets.iter().map(|bucket| bucket.pos);
        extent = (written.clone().fold(f64::INFINITY, f64::min), written.fold(f64::NEG_INFINITY, f64::max));
    }
    let (first, last) = padded.map_or(extent, |(inset, width)| padded_extent(extent, inset, width));
    // Instants over no grain print in the board zone; a bucket start is a UTC-midnight date, printed as written.
    let scale = CaptionScale::Time {
        utc: domain.grain().is_some(),
        aware: domain.grain().is_none() && domain.aware(),
        domain: (first * MS_PER_DAY, last * MS_PER_DAY),
        format: domain.label_format.clone().or_else(|| grain_spec.map(str::to_string)),
    };
    AxisCaption { title: title.map(crate::chrome::axis_caption::caption_title), scale, bare: false }.describe(context, AxisChannel::X).map_err(diag::err_internal)
}

/// The x axis on a plot of `size`, hanging `offset` below the plot's bottom edge: its placement is
/// made on the plot grown by it and its bottom gutter counts it.
fn place_x(context: &bind::context::Context, x: &ValueAxis, size: Size, offset: f64) -> Result<Placement, Diagnostic> {
    if x.is_above() {
        // The axis group hangs `offset` above the plot's top edge, its labels and title standing past it (`XEdge::Top`).
        let mut placement = x.place(context, size)?;
        for rung in &mut placement.rungs {
            rung.y -= offset;
            rung.ink.y1 -= offset;
            rung.ink.y2 -= offset;
            rung.space.y1 -= offset;
            rung.space.y2 -= offset;
        }
        if let Some(title) = &mut placement.title {
            title.y -= offset;
            title.ink.y1 -= offset;
            title.ink.y2 -= offset;
        }
        placement.gutter.top += offset;
        return Ok(placement);
    }
    let mut placement = x.place(context, Size { width: size.width, height: size.height + offset })?;
    placement.gutter.bottom += offset;
    Ok(placement)
}

/// A padded numeric x on a plot `width` px across, as the linear scale its width settles; `None` for any other scale,
/// which is the same at every width.
fn x_scale_at(context: &bind::context::Context, scale: &Scale, width: f64) -> Result<Option<Scale>, Diagnostic> {
    let ScaleKind::Padded(padded) = &scale.kind else { return Ok(None) };
    let axis = padded.at(context, width)?;
    Ok(Some(Scale { kind: ScaleKind::Linear(axis), title: scale.title.clone() }))
}

/// The x axis: a value axis over a linear scale, a band axis over a category scale, or a time axis.
enum XAxis<'a> {
    /// A value axis that draws nothing and reserves no room ([`Planned::silent`]).
    Silent,
    /// A histogram's x axis over no numbers (`ScaleKind::NoNumbers`): the axis group, captioned, with no tick, label or title in it, reserving no room.
    Empty,
    Value(ValueAxis<'a>),
    Band(BandPlan<'a>),
    Time(TimeAxis<'a>),
}

impl XAxis<'_> {
    /// [`XAxis::gutter`] as a legend clears it: a line or area's turned band axis counts its labels hung flat (Vega's
    /// `yBounds` read the axis before its labels turn, `line/layout.rs`' `x_axis_y2`); a bar or scatter clears the turned ink.
    fn legend_gutter(&self,plot: &bound::Plane, size: Size, offset: f64, clear: f64) -> Result<Insets, Diagnostic> {
    let context = plot.context();
        match self {
            XAxis::Band(band) if matches!(plot.layers().first().map(|layer| &layer.mark), Some(Mark::Lines(_) | Mark::Areas(_))) => Ok(band.with_crisp(band.flat_gutter(size, clear)?, size.width)),
            other => other.gutter(context, size, offset, clear),
        }
    }

    /// How far the axis, hanging `offset` below the plot's bottom edge, reaches past a plot of `size`:
    /// its placement is made on the plot grown by the offset and its bottom gutter counts it.
    fn gutter(&self, context: &bind::context::Context, size: Size, offset: f64, clear: f64) -> Result<Insets, Diagnostic> {
        match self {
            XAxis::Silent | XAxis::Empty => Ok(Insets::ZERO),
            XAxis::Value(axis) => Ok(place_x(context, axis, size, offset)?.gutter),
            // The band axis hangs its labels `ticks.offset` further down from construction.
            XAxis::Band(band) => Ok(band.with_crisp(band.place_cleared(size, clear)?.gutter, size.width)),
            XAxis::Time(axis) => {
                let mut gutter = axis.place(context, size)?.gutter;
                if !axis.is_bare() {
                    if axis.is_above() {
                        gutter.top += offset;
                    } else {
                        gutter.bottom += offset;
                    }
                }
                Ok(gutter)
            }
        }
    }
}

/// The label of each band of a dated band x axis over `domain` (ISO bucket starts) at `grain`, as the calendar
/// ladder speaks it over a card of `width` (`bar/axes.rs::bar_temporal_labels`, `heatmap/layout.rs`:
/// `ordinal_date_labels`). The axes draw one label under every band, so a ladder that skips bands is refused; a second row (a month under
/// its year) joins the label with `LINE_SEP`.
/// `bands`: a bar's `labels.expr` labels every bucket (`bar_temporal_labels`), a heatmap's only those the ladder keeps
/// (`heatmap_facet.rs`).
fn date_labels(context: &bind::context::Context, domain: &[String], (grain, authored): (TimeUnit, Option<&str>), style: &AxisStyle, parts: &Parts, (width, edge_width): (f64, f64), bands: ExprBands, kind: DateAxis, fiscal: u8, book: &FontBook) -> Result<DatedLabels, Diagnostic> {
    let crowding = style.crowding.as_ref().ok_or_else(|| diag::err_internal("a dated band axis carries its crowding"))?;
    let overlap = LabelOverlap { skip: crowding.skip, tilt: crowding.tilt.is_some() };
    let authored = authored.map(|spec| AuthoredTimeFormat::parse(context, "heatmap", Some(spec)).map_err(diag::err_internal)).transpose()?.flatten();
    let font = parts.labels.font();
    let expr = parts.expr("x")?;
    let case = parts.case;
    let mut measure = |text: &str| book.run(&crate::plot::time_cadence::cased(case, text).map_err(|e| e.to_string())?, &font).map(|run| run.advance);
    let unit = LabelUnit::resolve(grain, crowding.label_unit.as_deref()).map_err(diag::err_internal)?;
    let dates = Dates::read(context, domain);
    let ladder = ordinal_date_labels(context,
        &dates,
        grain,
        unit,
        parts.authored_tilt,
        Some(&overlap),
        crowding.tilt.as_deref(),
        crowding.label_unit.as_deref(),
        crowding.values.as_deref(),
        fiscal,
        authored,
        matches!(kind, DateAxis::Band | DateAxis::Grid),
        kind == DateAxis::Point,
        // A bar's and a step line's cadence measures the plot its card leaves, estimated before the fit settles; the other date axes keep the card's usable share.
        if matches!(kind, DateAxis::Band | DateAxis::Plateau) { edge_width } else { width * crowding.usable_ratio },
        width,
        Some(crowding.usable_ratio),
        expr.as_ref(),
        bands,
        &crate::labels_expr::env(),
        &mut measure,
        font.size,
    )
    .map_err(diag::err_internal)?;
    // Labels named over a calendar period coarser than the bands stand mid-period between boundary ticks, unless
    // the author pinned them or authored a format (`interval_labels_allowed`).
    let centered = kind == DateAxis::Band;
    let pinned = !centered || crowding.tick_cadence.is_some() || crowding.ticks_count.is_some() || crowding.values.is_some() || expr.is_some();
    if let (LabelUnit::Calendar(format_tu), true, false, true, true) = (unit, ladder.ticks_restored, pinned, style.labels.is_some(), authored.is_none()) {
        let periods = LabelPeriods { format_tu, visibility_tu: ladder.visibility_tu, thinned: ladder.year_step > 1 };
        if let Some(intervals) = band_interval_axis(context, &dates, grain, periods, edge_width, fiscal, &mut measure).map_err(diag::err_internal)? {
            let texts = intervals.labels.iter().map(|label| crate::plot::time_cadence::cased(case, &rows(label))).collect::<Result<_, _>>()?;
            let centers = intervals.label_spans.iter().map(|&(from, to)| (from + to) / 2.0).collect();
            let owners = (0..domain.len()).map(|i| intervals.label_spans.iter().position(|&(from, to)| from <= i as f64 + 0.5 && (i as f64 + 0.5) < to)).collect::<Vec<_>>();
            let column_centers = Some(owners.iter().map(|owner| owner.map(|k| (intervals.label_spans[k].0 + intervals.label_spans[k].1) / 2.0)).collect());
            return Ok(DatedLabels { texts, periods: Some(DatedPeriods { centers, bands: domain.len() }), ticks: Some(intervals.ticks), marks: true, blanks: false, angle: 0.0, parity: false, keep: crate::plot::support_table::first_bucket_of_each_label(&owners), column_centers, ticks_interval: false });
        }
    }
    // Unthinned, every bucket of a point scale speaks (`build_all_temporal_labels`); the opener gate applies once thinned.
    let speaking = match (unit, kind == DateAxis::Point, ladder.visibility_tu == grain && ladder.year_step == 1 && ladder.angle.is_none() && parts.authored_tilt.is_none() && expr.is_none() && crowding.values.is_none()) {
        (LabelUnit::Calendar(format_tu), true, true) => build_all_temporal_labels(context, &dates, format_tu, fiscal, None).map_err(diag::err_internal)?,
        _ => ladder.labels.clone(),
    };
    let mut texts = vec![String::new(); domain.len()];
    for label in &speaking {
        texts[label.domain_idx] = crate::plot::time_cadence::cased(case, &rows(label))?;
    }
    let ticks = ladder.ticks_restored.then(|| speaking.iter().map(|label| label.domain_idx as f64 + 0.5).collect());
    let keep = crate::plot::support_table::label_period_keep(&dates.date, grain, ladder.visibility_tu, fiscal);
    let ticks_interval = kind == DateAxis::Point && (matches!(unit, LabelUnit::Calendar(format_tu) if format_tu == grain) && ladder.visibility_tu == grain && ladder.year_step == 1 || crowding.tick_cadence.is_some());
    Ok(DatedLabels { texts, periods: None, ticks, marks: matches!(kind, DateAxis::Band | DateAxis::Grid), blanks: speaking.len() != domain.len(), angle: parts.authored_tilt.or(ladder.angle).unwrap_or(0.0), parity: ladder.parity, keep, column_centers: None, ticks_interval })
}

/// A label that names its year on a second row paints both, as one multi-row label.
fn rows(label: &TemporalLabel) -> String {
    if label.row2.is_empty() { label.row1.clone() } else { format!("{}{LINE_SEP}{}", label.row1, label.row2) }
}

/// What a dated band axis stands over: a bar's bands, a scatter's or line's points, a step line's plateaus, or a heatmap's cell grid.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DateAxis {
    Band,
    Point,
    Plateau,
    Grid,
}

/// The text a dated band axis paints, and the periods it names when they run over several bands.
struct DatedLabels {
    texts: Vec<String>,
    periods: Option<DatedPeriods>,
    /// The bucket coordinate of each tick that shows between or under the labels, once the labels grow sparser than the buckets.
    ticks: Option<Vec<f64>>,
    /// A bar's ticks show at them; a line's or scatter's gridlines stand there with no mark.
    marks: bool,
    /// Some band has no label, which prints nothing where a blank band's text would still print.
    blanks: bool,
    /// The tilt the crowding remedies picked, and whether `labelOverlap: parity` thins the labels.
    angle: f64,
    parity: bool,
    /// The buckets a support strip opens a column on, when the labels thinned from the bucket grain ([`strip_keep`]).
    keep: Option<Vec<bool>>,
    /// The bucket coordinate each bucket's strip column stands on under period labels: the center of its label's period.
    column_centers: Option<Vec<Option<f64>>>,
    /// Vega is asked to tick every boundary of a point scale (`ticks_interval_on_discrete`), which it throws on: the labels stand unthinned at the
    /// bucket grain or the author set a tick cadence.
    ticks_interval: bool,
}

/// Period labels over a dated band axis: where each centers, in bucket coordinates.
struct DatedPeriods {
    centers: Vec<f64>,
    bands: usize,
}

/// The label of each band of a date y axis over `domain`, as the vertical ladder speaks it over a
/// chart
/// `height` tall (`heatmap/layout.rs::y_date_labels`, `resolve_vertical_temporal_labels`). The ladder reads the
/// chart-wide `labels.overlap` and usable ratio, which the x axis (`x_style`) carries (`charts.axis` is their one
/// home), and the y axis's own `min_gap`. A band the ladder skips speaks nothing, a second row (a year under its month) joins the label with `LINE_SEP`, and a ladder that leaves its
/// labels crowded hands them to Vega's greedy overlap pass, whose `labelSeparation` (the axis's `min_gap`) is returned.
pub(crate) fn date_labels_y(context: &bind::context::Context, domain: &[String], (grain, authored): (TimeUnit, Option<&str>), x_style: &AxisStyle, y_style: &AxisStyle, parts: &Parts, height: f64) -> Result<(Vec<String>, Option<f64>), Diagnostic> {
    let crowding = x_style.crowding.as_ref().ok_or_else(|| diag::err_internal("a date band axis's x axis carries its crowding"))?;
    let labels = y_style.labels.as_ref().or(y_style.hidden_labels.as_ref()).ok_or_else(|| diag::err_internal("a date y axis draws its labels"))?;
    let authored = authored.map(|spec| AuthoredTimeFormat::parse(context, "heatmap", Some(spec)).map_err(diag::err_internal)).transpose()?.flatten();
    let ladder = resolve_vertical_temporal_labels(context, &Dates::read(context, domain), grain, height * crowding.usable_ratio, 1, crowding.skip, parts.labels.font().size, labels.min_gap, authored)
        .map_err(diag::err_internal)?;
    // An authored expression rewrites the text of the labels the ladder keeps, from the raw band (`heatmap/layout.rs`).
    let ladder = match parts.expr("y")? {
        Some(expr) => VerticalTemporalLabels { labels: rewrite_with_expr(context, ladder.labels, domain, &expr, ExprBands::KeptByLadder, &crate::labels_expr::env()).map_err(Diagnostic::refused)?, ..ladder },
        None => VerticalTemporalLabels { labels: fold_steep(ladder.labels, (parts.angle != 0.0).then_some(parts.angle), grain), ..ladder },
    };
    let greedy = (!ladder.fits && crowding.skip).then_some(labels.min_gap);
    // A band the ladder skips speaks nothing.
    let mut spoken = vec![String::new(); domain.len()];
    for label in ladder.labels {
        *spoken.get_mut(label.domain_idx).ok_or_else(|| diag::err_internal("a date label names a band of its domain"))? = rows(&label);
    }
    Ok((spoken, greedy))
}

/// How a band axis sets a name wider than its room.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Wrap {
    /// The axis's overlap rule decides: a name stays on one line.
    No,
    /// The name wraps onto at most this many lines, cut past them, within the axis's label limit (a horizontal bar's names).
    Limit(usize),
    /// The name wraps onto two lines as `Limit` does, within this many px, the room a capped column leaves it.
    Pitch(f64),
}

/// What a band axis stands over.
pub(crate) enum Bands<'a> {
    /// A plot's band or point scale.
    Scale { plot: &'a bound::Plane, scale: &'a Scale, wrap: Wrap },
    /// A heatmap's cell grid, whose bands abut: `text` names them, and an x axis's labels draw at the angle
    /// an earlier layout decided (`frozen`) rather than the ladder's. `grain` makes `text` the ISO starts of
    /// a dated x axis's buckets, which the calendar ladder labels. `within` names the bands of `text` a narrowed panel holds, in its
    /// order: the ladder is read over all of `text`, and the axis draws what it gave those bands. `pad_over`: the bands whose
    /// widest label sizes an own-side gutter, where a panel draws a subset of the chart's.
    Grid { text: &'a [String], grain: Option<TimeUnit>, fiscal: Option<bind::bound::Month>, frozen: Option<f64>, format: Option<&'a str>, within: Option<&'a [usize]>, pad_over: Option<&'a [String]> },
}

/// A band or point axis over `bands`, standing `side` of a plot in a card of `card` px. A bar's category
/// axis (a band) has labels flat and no grid; a scatter's x axis (a point scale) tilts them down the theme's
/// ladder and draws its grid at each band's center, and its y axis keeps them flat. Labels that still
/// collide draw at the last tilt (`vega_fit::category_label_layout`); the
/// plan warns of a point axis's (`lay_out`).
/// A beside axis's labels `flip` to start on the plot's own side.
pub(crate) fn band_axis<'a>(bands: Bands<'a>, style: &AxisStyle, parts: &'a Parts, side: Side, (card, edge_width): (f64, f64), flip: bool, env: &'a Env) -> Result<BandPlan<'a>, Diagnostic> {
    let context = env.context;
    let scale_bands = matches!(bands, Bands::Scale { .. });
    let unmeasured = matches!(&bands, Bands::Scale { plot, .. } if plot.orient() == Orient::Horizontal && plot.layers().len() > 1 && plot.layers()[0].panels.iter().all(Vec::is_empty));
    let wrap = if let Bands::Scale { wrap, .. } = &bands { *wrap } else { Wrap::No };
    // Names under columns (never a calendar's), which wrap before they turn.
    let columns = matches!(&bands, Bands::Scale { plot, scale, wrap: Wrap::No } if plot.orient() == Orient::Vertical && plot.layers()[0].mark == Mark::Bars && matches!(&scale.kind, ScaleKind::Band(domain) if domain.grain().is_none()));
    let kind = match &bands {
        Bands::Scale { scale, .. } => match &scale.kind {
            ScaleKind::Band(domain) if domain.grain().is_some() && matches!(&bands, Bands::Scale { plot, .. } if plot.mark_style().bars.as_ref().is_some_and(|bars| bars.point.is_some())) => DateAxis::Point,
            ScaleKind::Band(_) => DateAxis::Band,
            ScaleKind::Point { .. } => DateAxis::Point,
            _ => DateAxis::Plateau,
        },
        Bands::Grid { .. } => DateAxis::Grid,
    };
    let crisp = kind == DateAxis::Band;
    let pad_over = if let Bands::Grid { pad_over, .. } = &bands { *pad_over } else { None };
    let bar_points = matches!(&bands, Bands::Scale { plot, .. } if plot.mark_style().bars.as_ref().is_some_and(|bars| bars.point.is_some()));
    // Bars that span a bucket tick under each label (`time_x.rs`: `tick_under_labels`); a bar at an instant has no tick.
    let stepped = matches!(&bands, Bands::Scale { plot, .. } if plot.mark_style().bars.as_ref().is_some_and(|bars| bars.point.as_ref().is_some_and(|point| !point.instants)));
    let (text, grain, geometry, frozen, fiscal, format, within) = match bands {
        Bands::Scale { plot, scale, .. } => match &scale.kind {
            ScaleKind::Band(domain) => {
                let Some(bars) = &plot.mark_style().bars else {
                    return Err(diag::err_internal("a band axis on a plot with no bar mark"));
                };
                // A point scale of dates lays its labels flat, every one of them, at the authored
                // angle (`time_x.rs`: `parity` off),
                // and a band whose every value leads with a date likewise (`vertical.rs`: `all_dates`).
                let frozen = (bars.point.is_some() || domain.all_dates(context)).then(|| parts.authored_tilt.unwrap_or(0.0));
                (domain.text(), domain.grain(), BandGeometry { padding_inner: bars.padding_inner, padding_outer: bars.padding_outer, align: 0.5, round: false, lone_at_edge: false, at_start: false, inset: 0.0 }, frozen, domain.fiscal_start(), domain.label_format(), None)
            }
            ScaleKind::Point { domain, padding, as_band, round, inset, .. } => {
                let lines = matches!(plot.layers(), [layer, ..] if matches!(layer.mark, Mark::Lines(_)));
                (domain.text(), domain.grain(), BandGeometry { lone_at_edge: lines && !*as_band, ..BandGeometry::point(*padding, *as_band, *round, *inset) }, None, domain.fiscal_start(), domain.label_format(), None)
            }
            ScaleKind::Plateau { domain, padding, .. } => (domain.text(), domain.grain(), BandGeometry { padding_inner: padding.min(1.0), padding_outer: *padding, align: 0.5, round: false, lone_at_edge: false, at_start: false, inset: 0.0 }, None, domain.fiscal_start(), domain.label_format(), None),
            _ => return Err(diag::err_internal("a band axis over a scale that is not a band")),
        },
        Bands::Grid { text, grain, fiscal, frozen, format, within, .. } => (text, grain, BandGeometry { padding_inner: 0.0, padding_outer: 0.0, align: 0.5, round: false, lone_at_edge: false, at_start: false, inset: 0.0 }, frozen, fiscal, format, within),
    };
    // A date x axis' labels lie flat: the ladder, not the tilt, thins them.
    let dated;
    let fiscal = fiscal.map_or(1, bind::bound::Month::get);
    let (text, frozen, periods, parity, ticks, blanks, (keep, column_centers)) = match grain {
        Some(grain) if matches!(side, Side::Bottom | Side::Top) => {
            dated = date_labels(context, text, (grain, format), style, parts, (card, edge_width), if scale_bands { ExprBands::AllBuckets } else { ExprBands::KeptByLadder }, kind, fiscal, env.book)?;
            if dated.ticks_interval && bar_points {
                let Bands::Scale { plot, .. } = &bands else { unreachable!("bar points are a scale's") };
                return Err(crate::labels_expr::painted_no_marks(card, env.chart_id.into(), plot.rows()));
            }
            (dated.texts.as_slice(), Some(dated.angle), dated.periods.as_ref(), dated.parity, dated.ticks.clone().map(|ticks| (ticks, dated.marks || stepped)), dated.blanks || dated.texts.iter().any(String::is_empty), (dated.keep.clone(), dated.column_centers.clone()))
        }
        Some(_) => return Err(diag::err_internal("a dated band reached a beside axis")),
        None => (text, frozen, None, kind == DateAxis::Grid && matches!(side, Side::Bottom | Side::Top), stepped.then(|| ((0..text.len()).map(|band| band as f64 + 0.5).collect(), true)), false, (None, None)),
    };
    let held: Vec<String>;
    let text = match within {
        Some(within) => {
            held = within.iter().map(|&band| text[band].clone()).collect();
            held.as_slice()
        }
        None => text,
    };
    if parts.flush.is_some() {
        return Err(diag::err_internal("bind refuses a band axis that sets `labels.flush`: a band axis never flushes"));
    }
    let below = matches!(side, Side::Bottom | Side::Top);
    // A grid's caller has spoken its own bands: the date ladder keeps some and rewrites those.
    let mut spoken = if scale_bands && grain.is_none() { parts.band_texts(context, if below { "x" } else { "y" }, text)? } else { text.to_vec() };
    let shown = spoken.clone();
    if wrap != Wrap::No {
        let (limit, lines) = match wrap {
            Wrap::Pitch(pitch) => (pitch.min(parts.limit), 2),
            Wrap::Limit(lines) => (parts.limit, lines),
            Wrap::No => unreachable!("an unwrapped axis takes no wrap"),
        };
        let font = parts.labels.font();
        let fits = |name: &str| Ok(env.book.run(name, &font).map(|run| run.advance)? <= limit);
        let cut = |name: &str| measure::fit::truncate(name, limit, |t| env.book.run(t, &font).map(|run| run.advance));
        for name in &mut spoken {
            let rows = crate::plot::rail::lined_label(name, &fits, &cut, true, lines).map_err(diag::err_internal)?;
            *name = rows.expect("a name that may be cut always has a layout").join(&LINE_SEP.to_string());
        }
    }
    let text_raw = text;
    let text = spoken.as_slice();
    // A y axis' labels stand in a column, never crowd and never tilt.
    let (overlap, tilt_width) = match (&style.crowding, frozen) {
        // A name wrapped to a capped column's pitch fits its band by construction, so it never tilts.
        _ if below && matches!(wrap, Wrap::Pitch(_)) => (Overlap::Unchecked, 0.0),
        (Some(_), Some(angle)) if below => (Overlap::Authored(angle), 0.0),
        (Some(crowding), None) if below => match parts.authored_tilt {
            Some(angle) => (Overlap::Authored(angle), 0.0),
            None => (crowding.tilt.as_deref().map_or(Overlap::Flat, Overlap::Tilt), card * crowding.usable_ratio),
        },
        (None, _) if !below => (if parts.angle == 0.0 { Overlap::Unchecked } else { Overlap::Authored(parts.angle) }, 0.0),
        _ => return Err(diag::err_internal("bind hands exactly an x axis over bands its crowding style")),
    };
    let tick = parts.ticks.as_ref().map_or(0.0, |ticks| ticks.length);
    let names = || if unmeasured { Vec::new() } else { pad_over.unwrap_or(text).iter().flat_map(|name| name.split(LINE_SEP)).map(str::to_string).collect::<Vec<_>>() };
    // `horizontal.rs`: a centered gutter is `VALUE_AXIS_BREATHING_ROOM` plus half the widest name, the labels anchored `middle` at its start.
    let centered = (parts.centered && !below && !parts.labels_hidden).then(|| parts.widest_label(&names(), env.book).map(|widest| widest.min(parts.limit) / 2.0)).transpose()?;
    let offset = if below {
        parts.offset + parts.padding
    } else if let Some(half) = centered {
        parts.offset + tick + BREATHING_ROOM + half + parts.block
    } else if flip {
        // The widest label plus its breathing room (`VALUE_AXIS_BREATHING_ROOM`), past the tick.
        parts.offset + tick + parts.own_side_padding(&names(), env.book)? + parts.block
    } else {
        parts.offset + tick + parts.padding + parts.block
    };
    // A hidden axis draws no label, and no row's ink reaches past the plot.
    let (text, text_raw) = if parts.labels_hidden { (&[][..], &[][..]) } else { (text, text_raw) };
    let labels = BandLabels { text, font: parts.labels.font(), overlap, limit: parts.limit, tilt_width, offset, beside: if side == Side::Right { parts.block } else { 0.0 }, periods: periods.map(|periods| Periods { centers: &periods.centers, bands: periods.bands }), parity: parity.then_some(parts.min_gap), align: parts.authored_align };
    let raw = if parts.measures_raw { text_raw } else { text };
    let mut axis = BandAxis::new_over(&labels, raw, env.book).map_err(diag::err_internal)?;
    let own_turn = matches!(labels.overlap, Overlap::Flat | Overlap::Tilt(_)) && (axis.angle() != 0.0 || axis.collides());
    if columns && side == Side::Bottom && !parity && own_turn {
        // Each name on up to two lines inside its column, a word space short of its neighbor; a name two lines cannot
        // hold leaves the axis as it was.
        let column = edge_width / text.len() as f64 - env.book.run(" ", &labels.font).map(|run| run.advance)?;
        let fits = |name: &str| Ok(env.book.run(name, &labels.font).map(|run| run.advance)? <= column.min(parts.limit));
        let mut rows = Vec::with_capacity(text.len());
        for name in text {
            let lines = crate::plot::rail::lined_label(name, &fits, &|rest| Ok(rest.to_string()), false, 2).map_err(diag::err_internal)?;
            rows.extend(lines.map(|lines| lines.join(&LINE_SEP.to_string())));
        }
        if rows.len() == text.len() {
            let lined = BandLabels { text: &rows, overlap: Overlap::Unchecked, ..labels };
            axis = BandAxis::new_over(&lined, &rows, env.book).map_err(diag::err_internal)?;
        }
    }
    if below && (side == Side::Top) != (parts.edge == Edge::Top) {
        return Err(diag::err_internal("a band axis stands on the edge its style names"));
    }
    let title = match (&parts.title, &parts.title_text) {
        (Some(ink), Some(text)) => Some(AxisTitle { text, font: ink.font(), padding: parts.title_padding, wraps: parts.wraps_title, flat: false }),
        _ => None,
    };
    Ok(BandPlan { axis, geometry, book: env.book, title, font: parts.labels.font(), side, offset, flip, centered, title_overhangs: scale_bands, boundaries: ticks, crisp, blanks, keep, column_centers, wraps_title: parts.wraps_title, wrapped: Vec::new(), shown, limit: parts.limit, thin: None, own_side: flip, tick_reach: (parts.labels_hidden || parts.labels_unreserved).then_some(tick), unmeasured })
}

/// The y axis: a value axis over a linear scale, or a band axis over a point scale.
enum YAxis<'a> {
    Value(ValueAxis<'a>),
    Band(BandPlan<'a>),
}

impl YAxis<'_> {
    fn place(&self, context: &bind::context::Context, size: Size) -> Result<Placement, Diagnostic> {
        match self {
            YAxis::Value(axis) => axis.place(context, size),
            YAxis::Band(band) => band.place(size),
        }
    }

    /// [`Self::place`] over the drawn rungs alone: the ink Vega measures, which a rail's concat takes for the pane's extent.
    fn place_drawn(&self, context: &bind::context::Context, size: Size) -> Result<Placement, Diagnostic> {
        match self {
            YAxis::Value(axis) => axis.place_drawn(context, size),
            YAxis::Band(band) => band.place(size),
        }
    }

    /// The axis on a plot of `size` with its category labels moved `clear` off the plot.
    fn place_cleared(&self, context: &bind::context::Context, size: Size, clear: f64) -> Result<Placement, Diagnostic> {
        match self {
            YAxis::Band(band) if clear > 0.0 => band.place_cleared(size, clear),
            _ => self.place(context, size),
        }
    }
}

/// The y axis as drawn on a plot of `size`; a right value axis stands off the plot by how far its points
/// overhang it, unless they stand on a point scale. The fit that sizes the plot does not count the
/// stand-off.
fn place_y(plot: &bound::Plane, y: &YAxis, size: Size, panel: Option<PanelAt>, clear: f64) -> Result<Placement, Diagnostic> {
    let context = plot.context();
    Ok(y.place_cleared(context, size, clear)?.stood_off(y_stand_off(plot, y, size, panel)?))
}

/// How far a right value axis stands off its plot: its facet's stand-off and how far the points overhang the plot,
/// unless they stand on a point scale, which seats its ends on the edges so no mark's ink hangs past them.
fn y_stand_off(plot: &bound::Plane, y: &YAxis, size: Size, panel: Option<PanelAt>) -> Result<f64, Diagnostic> {
    match y {
        YAxis::Value(axis) if axis.is_right() => {
            // A text point or plateau scale seats its ends on the edges, so no mark's ink hangs past them: only the facet's own
            // stand-off. A dated point scale is no category axis (`x_nominal`), so its marks' reach
            // counts.
            let hung = if matches!(&plot.x().kind, ScaleKind::Point { domain, .. } if domain.grain().is_none()) || matches!(plot.x().kind, ScaleKind::Plateau { .. }) { 0.0 } else { points::stand_off(plot, panel.map(|panel| panel.index), size)? };
            Ok(panel.map_or(0.0, |panel| panel.stand_off) + hung)
        }
        // A category axis on the right stands off by the facet's alone: no mark hangs past a point scale's edge.
        YAxis::Band(band) if band.side == Side::RightAway => Ok(panel.map_or(0.0, |panel| panel.stand_off)),
        _ => Ok(0.0),
    }
}

/// How far the marks' ink reaches past the plot's left and right edges.
fn marks_overhang(plot: &bound::Plane, panel: usize, marks: Option<Metrics>, size: Size) -> Result<(f64, f64), Diagnostic> {
    match marks {
        Some(metrics) => lines::edge_overhang(plot, panel, metrics, size),
        None => points::edge_overhang(plot, None, size),
    }
}

/// How far the unclipped marks of the layers reach past the plot's top and bottom: Vega fits the plot around their ink where a datum
/// stands on the domain's end (`union` of each mark's bounds; a bar's border grows its rect). A layer on a scale of its own counts
/// whatever it draws; on the shared scale only a bar layer's pile (its baseline kept on the plot) and an area's pile count, and only
/// where no plot clip cuts them. A top legend (`for_legend`) clears only the ink of a mark Vega-Lite wraps in a scope group of its
/// own (`scope_group_top`): a rounded, outlined bar layer, and a line layer split by its `color:` (read off its datums holding
/// several series).
fn layer_ink(plot: &bound::Plane, size: Size, basis: f64, for_legend: bool) -> Result<Insets, Diagnostic> {
    let mut ink = Insets { top: 0.0, right: 0.0, bottom: 0.0, left: 0.0 };
    // A scatter's own-axis layers are cut at the plot clip, yet the plot is fitted around where
    // they stand (the marks of a clipped layer
    // over a scatter join the fit).
    let over_points = matches!(plot.layers().first().map(|base| &base.mark), Some(Mark::Points { .. }));
    let horizontal = plot.orient() == Orient::Horizontal;
    for (index, layer) in plot.layers().iter().enumerate().skip(1) {
        let (shared, scale) = match plot.layer_scale(index, 0).ok_or_else(|| diag::err_internal("a layer ink of a layer the plot lacks"))? {
            bound::LayerScale::Shared(scale) => (true, scale),
            bound::LayerScale::Own { scale, .. } => (false, scale),
        };
        let domain = &points::linear(scale, "y")?.domain;
        // A horizontal bar's measure runs along the width, its larger values to the right.
        let at = |value: f64| if horizontal { crate::plot::value_axis::pixel(domain, value, 0.0, size.width) } else { crate::plot::value_axis::pixel(domain, value, size.height, 0.0) };
        let floor = domain.bounds.extent.lo();
        let stroked = matches!(&layer.mark, Mark::BarLayer(bars) if bars.bars.outline.as_ref().is_some_and(|(color, width)| color != "none" && *width > 0.0));
        let split = layer.panels.iter().flatten().map(|datum| datum.series).collect::<std::collections::BTreeSet<_>>().len() > 1;
        let (reach, spans) = match &layer.mark {
            // A band step's plateaus run to the plot's own edges, where the stroke adds ink whatever the clip and the scale, and clears a top legend as it does (`vertical.rs`: `step_layers`).
            Mark::Lines(bound::LineStyle { band_step: Some(_), .. }) => (lines::layer_reach(plot, index, basis)?, false),
            Mark::Lines(style) if (!shared || (over_points && style.cut.is_some())) && (!style.clip || split || over_points) && (!for_legend || (split && !over_points)) => (lines::layer_reach(plot, index, basis)?, false),
            Mark::Dots(style) if (!shared || over_points) && (!style.clip || over_points) && !for_legend => (d3rs::vega_symbol::VegaSymbol::radius(style.size) + style.ring.as_ref().map_or(0.0, |ring| ring.stroke_width), false),
            Mark::BarLayer(bars) if (!shared && !bars.clip && (!for_legend || bars.bars.radius > 0.0)) || (shared && !(bars.clip || bars.bars.ranged) && (!for_legend || (bars.bars.radius > 0.0 && stroked))) => (bars.bars.outline.as_ref().filter(|(color, _)| color != "none").map_or(0.0, |(_, width)| *width), true),
            // A color-split area layer's series are scope groups whose stroked edge clears a top legend as a line layer's does.
            Mark::Areas(area) if area.scoped && for_legend => (lines::edge_width(&area.edge), false),
            Mark::Areas(area) if (!area.clip || (over_points && area.edge.cut.is_some())) && !for_legend => (if shared && area.edge.cut.is_none() { 0.0 } else { lines::edge_width(&area.edge) }, true),
            _ => continue,
        };
        for datum in layer.panels.iter().flatten().filter(|datum| datum.defined) {
            let (low, high) = match (&layer.mark, shared) {
                // A shared pile keeps its baseline on the plot, a zoomed floor above zero: only a negative one reaches below it.
                (Mark::BarLayer(_), true) => (at(datum.y0.max(datum.y1).max(floor)), at(datum.y0.min(datum.y1).min(0.0).max(floor))),
                (Mark::Areas(_), _) if !for_legend => {
                    let (below, end) = datum.pile.ok_or_else(|| diag::err_internal("an area layer's datum carries its pile"))?;
                    (at(end), at(below))
                }
                _ if spans => (at(datum.y0.max(datum.y1)), at(datum.y0.min(datum.y1))),
                _ => (at(datum.y1), at(datum.y1)),
            };
            if horizontal {
                ink.left = ink.left.max(reach - high);
                ink.right = ink.right.max(low + reach - size.width);
            } else {
                ink.top = ink.top.max(reach - low);
                ink.bottom = ink.bottom.max(high + reach - size.height);
            }
        }
    }
    Ok(Insets { top: ink.top.ceil(), bottom: ink.bottom.ceil(), left: ink.left.ceil(), right: ink.right.ceil() })
}

/// The axes' reach a side legend clears: `axis`, and the line's stroke past the plot's edges.
fn legend_axes(plot: &bound::Plane, marks: Option<Metrics>, axis: Insets, size: Size, left_strip: bool) -> Result<Insets, Diagnostic> {
    let Some(metrics) = marks else { return Ok(axis) };
    let (left, right) = lines::stroke_overhang(plot, 0, metrics, size, left_strip)?;
    Ok(Insets { left: axis.left.max(left), right: axis.right.max(right), ..axis })
}

/// The room two axes leave past each edge together: the wider of each.
fn widest(a: Insets, b: Insets) -> Insets {
    Insets { top: a.top.max(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom), left: a.left.max(b.left) }
}

/// How far either axis's ink, the marks' ink beside the plot, a bar's value labels, the rules' ink, the annotation text
/// (where `annotated` names the canvas, a plot that grows its margin to hold it) and the side legend reach past each
/// edge of a plot of `size`. Annotation text clears the ink before it, and the legend clears the text. `labeled` is the
/// metrics the line labels are placed by: a line's `marks`, or an area's.
fn reach(plot: &bound::Plane, (marks, labeled): (Option<Metrics>, Option<Metrics>), x: &XAxis, x_offset: f64, (y, layer_ys): (&YAxis, &[ValueAxis]), legend: Option<&Legends>, size: Size, cell: Size, (book, chart_id): (&FontBook, &str), (rules, annotated, standoff): (Insets, Option<&str>, f64)) -> Result<Insets, Diagnostic> {
    let context = plot.context();
    let inks = bars::value_label_inks(plot, 0, size, cell, book)?;
    let line_inks = match labeled {
        Some(metrics) => lines::label_inks(plot, 0, metrics, size, (book, chart_id))?,
        None => Vec::new(),
    };
    let point_inks = points::label_inks(plot, 0, size, (book, chart_id))?;

    let labels = label_reach(inks.iter().map(|(_, ink)| ink).chain(&line_inks).chain(&point_inks), size);
    let y_placed = y.place_cleared(context, size, y_clearance(plot, y, &inks, size.height)?)?;
    // Over a top axis nothing paints under the plot, so the lowest value label hangs past it (`vertical.rs`' `value_label_hang`).
    let hang = if matches!(x, XAxis::Band(band) if band.side == Side::Top) { y_placed.rungs.iter().map(|rung| rung.space.y2 - size.height).fold(0.0, f64::max) } else { 0.0 };
    let y = Insets { bottom: y_placed.gutter.bottom.max(hang), ..y_placed.gutter };
    let y = layer_ys.iter().try_fold(y, |y, axis| Ok::<_, Diagnostic>(widest(y, axis.place(context, size)?.gutter)))?;
    let x_flat = x.legend_gutter(plot, size, x_offset, x_clearance(plot, x, labels))?;
    let x = x.gutter(context, size, x_offset, x_clearance(plot, x, labels))?;
    // An area's endpoint rail over a log y fits through the rail-concat arm, whose x band stands
    // 4px taller (`line/layout.rs`' `x_band_of`).
    let log_area_rail = plot.naming().rail.is_some()
        && matches!(plot.layers().first().map(|layer| &layer.mark), Some(Mark::Areas(_)))
        && matches!(plot.y().first().map(|y| &y.kind), Some(ScaleKind::Linear(axis)) if axis.domain.scale.is_log());
    let x = if log_area_rail { Insets { bottom: x.bottom + 4.0, ..x } } else { x };
    let x_bottom = x_ink_bottom(x_flat, labels);
    // An area over a time x runs edge to edge, its fill (no stroke) reaching past the plot where its data stand outside an authored domain (Vega's bounds read the unclipped mark).
    let ink_marks = marks.or_else(|| labeled.filter(|_| matches!(plot.x().kind, ScaleKind::Time(_))).map(|metrics| Metrics { reach: 0.0, ceiling: None, ..metrics }));
    let (ink_left, ink_right) = marks_overhang(plot, 0, ink_marks, size)?;
    // A facet fits each panel from its own rows, so only a single plot reads its points' reach here.
    let points_y = if plot.panels() == &bound::Panels::Single { points::y_overhang(plot, None, size)? } else { Insets::ZERO };
    let (own, legend_own) = (layer_ink(plot, size, marks.map_or(size.width, |metrics| metrics.basis), false)?, layer_ink(plot, size, marks.map_or(size.width, |metrics| metrics.basis), true)?);
    let marks_y = match labeled {
        Some(metrics) if plot.panels() == &bound::Panels::Single => lines::y_ink(plot, metrics, size)?,
        _ => Insets::ZERO,
    };
    let base = bars::authored_reach(plot, size)?;
    // A layer's captions join the fit like any text mark, but no category label clears them.
    let captions = label_reach(&lines::layer_label_inks(plot, 0, labeled, size, book)?, size);
    let across = bars::across_reach(plot, size)?;
    let axes = Insets {
        top: x.top.max(y.top).max(labels.top).max(bars::torn_top(plot, cell)).max(bars::names_top(plot)).max(own.top).max(marks_y.top).max(base.top).max(captions.top).max(points_y.top),
        right: x.right.max(y.right).max(ink_right).max(labels.right).max(bars::torn_right(plot, cell, book)?).max(captions.right).max(across.1),
        bottom: x.bottom.max(y.bottom).max(labels.bottom).max(own.bottom).max(marks_y.bottom).max(base.bottom).max(captions.bottom).max(bars::bottom_reach(plot, size)?).max(points_y.bottom),
        left: x.left.max(y.left).max(ink_left).max(labels.left).max(captions.left).max(across.0),
    };
    let bare = axes;
    let axes = widest(axes, rules);
    let reach = if text_clears_rules(plot) { bare } else { axes };
    let (axes, text_right, text_top) = match (marks.or(labeled), annotated) {
        (Some(metrics), Some(canvas)) => {
            let (ink, text_top) = lines::annotation_ink(plot, 0, metrics, size, annotation::Reach::of(axes), (book, chart_id, canvas))?;
            (widest(axes, ink), 0.0, text_top)
        }
        (None, Some(canvas)) if text_placed_by_plot(plot) => {
            let (overhang, text_x2, text_top) = annotation::text_reach(plot, 0, size, annotation::Reach::of(reach), (book, chart_id, canvas))?;
            (widest(axes, overhang), text_x2 - size.width, text_top)
        }
        _ => (axes, 0.0, 0.0),
    };
    let Some(legend) = legend else { return Ok(axes) };
    let left_strip = legend.edge() == Some(board_model::style::legend::LegendEdge::Left);
    // A left strip clears the stroke of an area on a band x too (`left_legend_x1`).
    let beside = legend_axes(plot, if left_strip { marks.or(labeled) } else { marks }, y, size, left_strip)?;
    // A side legend stands beyond the annotation text too (`legendParams`' `xBounds` takes `text_x2`).
    let beside = Insets { right: beside.right.max(bars::across_reach(plot, size)?.1).max(text_right), ..beside };
    let (axes, beside) = if legend.edge() == Some(board_model::style::legend::LegendEdge::Right) { (Insets { right: axes.right + standoff, ..axes }, Insets { right: beside.right + standoff, ..beside }) } else { (axes, beside) };
    legend.widen(context, axes, size, beside, bars::top_reach(plot, size, cell)?.max(legend_own.top).max(x.top).max(text_top).max(y_placed.flat_title_top()), x_bottom, book)
}

/// The tear of a ranged bar's value axis over a plot of `at`, which rests on the edge on whichever axis the value runs.
fn bar_tear(plot: &bound::Plane, at: Size) -> Result<Option<Tear>, Diagnostic> {
    let edge = match plot.orient() {
        Orient::Horizontal => tear::Edge::Vertical,
        Orient::Vertical => tear::Edge::Horizontal,
    };
    match tear::of_bar(plot) {
        Some(baseline) => Ok(Tear::new(baseline, &linear(&plot.y()[0], "y")?.domain, Law::Bar(edge), at)),
        None => Ok(None),
    }
}

/// A bar or scatter with annotations: its text is placed by the plot's size, so its margins settle
/// on the third
/// rounded pass.
fn text_placed_by_plot(plot: &bound::Plane) -> bool {
    !plot.annotations(0).is_empty() && (plot.mark_style().bars.is_some() || matches!(plot.layers().first().map(|layer| &layer.mark), Some(Mark::Points { .. })))
}

/// A bar's annotation text clears its axes' and marks' ink, not its rules' (`vertical.rs`, `horizontal.rs`: the fit's
/// `b`); every other plot's rules count.
fn text_clears_rules(plot: &bound::Plane) -> bool {
    plot.mark_style().bars.is_some()
}

/// How far below the plot the x axis's ink and a bar's value labels reach: the edge a bottom legend clears.
fn x_ink_bottom(x: Insets, labels: Insets) -> f64 {
    x.bottom.max(labels.bottom)
}

/// How far a bar's category labels move down, clear of the value labels hanging `labels.bottom` below the plot
/// (`vertical.rs::x_clear_of`, [`category_clearance`]); a plot with no bars clears nothing.
fn x_clearance(plot: &bound::Plane, x: &XAxis, labels: Insets) -> f64 {
    match x {
        // A time axis clears nothing (`x_clear_of`: `time_axis.is_some()`), and a point scale of dates is one.
        XAxis::Band(band) if plot.mark_style().bars.as_ref().is_some_and(|bars| bars.point.is_none()) => category_clearance(labels.bottom, band.offset),
        _ => 0.0,
    }
}

/// How far a horizontal bar's category labels move left of the plot, clear of the value labels `inks` hanging past its
/// left edge (`horizontal.rs`: `side_clear`, [`category_clearance`]): each hanging label clears its own row's
/// category, whose width counts where the labels align on the plot's side; nothing where no label hangs.
fn y_clearance(plot: &bound::Plane, y: &YAxis, inks: &[(Option<usize>, scene::Bounds)], height: f64) -> Result<f64, Diagnostic> {
    let YAxis::Band(band) = y else { return Ok(0.0) };
    let band = band.at(height);
    if plot.orient() != Orient::Horizontal || plot.mark_style().bars.is_none() || band.side != Side::Left {
        return Ok(0.0);
    }
    let ScaleKind::Band(domain) = &plot.x().kind else {
        return Err(diag::err_internal("a horizontal bar's categories are not a band"));
    };
    inks.iter().filter(|(_, ink)| ink.x1 < 0.0).try_fold(0.0_f64, |clear, (slot, ink)| {
        // A category row is measured shaped in the painted face, as the flipped gutter's widest label is
        // measured (`band_axis`).
        let row = if band.flip || band.centered.is_some() {
            let slot = slot.ok_or_else(|| diag::err_internal("a horizontal bar's value label stands on no band"))?;
            let text = domain.text().get(slot).ok_or_else(|| diag::err_internal("a value label on a band the axis does not label"))?;
            // The full name's width is cleared, capped at the label limit, whether it wraps or is
            // cut; half of it where the labels center.
            let width = band.book.run(text, &band.font).map(|run| run.advance).map_err(diag::err_internal)?.min(band.limit);
            if band.centered.is_some() { width / 2.0 } else { width }
        } else {
            0.0
        };
        Ok(clear.max(category_clearance(-ink.x1, band.offset - row)))
    })
}

/// The plot of `chart` in a cell of `cell` px: the title above, then the plot box the two value
/// axes leave. `heading` is the chart's title resolved, present exactly when the chart has one.
/// What the walked styles draw that is not ported here is refused by name; those refusals are
/// plain `Diagnostic::refused`, allowlisted as invariants until a caller reaches them.
pub fn plan(chart: &bound::Chart, heading: Option<&Heading>, cell: Size, env: &Env) -> Result<PlotPlan, Diagnostic> {
    let planned = laid_out(chart, heading, cell, None, None, None, env)?;
    crate::observed::axes(env.chart_id, planned.axes.clone());
    Ok(planned)
}

/// [`plan`] of a plot with a support strip, whose view width a render before it settled on when
/// `held` is set: a height-corrected plot
/// is drawn at the width it corrected before, without correcting it again.
pub fn plan_strip(chart: &bound::Chart, heading: Option<&Heading>, cell: Size, held: Option<f64>, env: &Env) -> Result<PlotPlan, Diagnostic> {
    laid_out(chart, heading, cell, None, None, held, env)
}

/// [`plan`] with the plot box given instead of negotiated, in the cell's coordinates: for a caller
/// that knows the box it must draw (a replay of a recorded render), the title and axes still laid
/// as `plan` lays them.
pub fn plan_at(chart: &bound::Chart, heading: Option<&Heading>, cell: Size, plot: Rect, env: &Env) -> Result<PlotPlan, Diagnostic> {
    laid_out(chart, heading, cell, Some(plot), None, None, env)
}

/// The plot's legends laid out on `side` in a card of `card` inside the padding. A
/// histogram's color bar is named `hist_grad-<scoped id>` and a scatter's
/// `scatter_grad-<scoped id>`; no other plot binds one.
fn legends_in(plot: &bound::Plane, env: &Env, side: Option<board_model::style::legend::LegendEdge>, card: Size, room: Option<f64>) -> Result<Option<Legends>, Diagnostic> {
    let gradient_id = match (plot.gradient(), plot.layers().iter().map(|layer| &layer.mark).next()) {
        (None, _) => None,
        (Some(_), Some(Mark::Bins)) => Some(format!("hist_grad-{}", placed_scope(env.chart_id, env.placement))),
        (Some(_), Some(Mark::Points { .. })) => Some(format!("scatter_grad-{}", placed_scope(env.chart_id, env.placement))),
        // A bar's own color bar is the first of its numeric legends, named as a layer's is (`numeric_legends_of`).
        (Some(_), Some(Mark::Bars)) => Some(format!("layer_grad-{}-0", placed_scope(env.chart_id, env.placement))),
        (Some(_), _) => return Err(diag::err_internal("a color bar on a plot that is no histogram, scatter or bar")),
    };
    let layer_id = format!("layer_grad-{}", placed_scope(env.chart_id, env.placement));
    Legends::of(plot, &plot.naming().authored, side, env.book, card, room, (gradient_id.as_deref(), &layer_id, env.chart_id))
}

/// The least height a plot's cell can be planned at: the padding, and under the title the smallest the legend can be.
/// The plan accepts every height from there up, a taller side legend folding into the room.
pub fn floor(chart: &bound::Chart, heading: Option<&Heading>, width: f64, env: &Env) -> Result<f64, Diagnostic> {
    let (Ok(Family::Cartesian(bound::Cartesian::Plane(plot))), Some(frame)) = (&chart.family, &chart.frame) else {
        return Err(diag::err_internal("a plot floor reached a chart that is not a plot with a frame"));
    };
    let plot = legend::plane(plot, width, env)?;
    let side = env.legend.of(plot, &plot.naming().authored, width, env)?;
    let strip = legends_in(plot, env, side, Size { width, height: 0.0 }, None)?.map_or(0.0, |legends| legends.height());
    let title = if strip > 0.0 {
        let across = width - frame.padding.left - frame.padding.right - 2.0 * env.card_padding;
        heading_title((chart.title.as_deref(), chart.subtitle.as_deref()), heading, across, env.book)?.map_or(0.0, |title| title.band.height())
    } else {
        0.0
    };
    Ok(strip + title + frame.padding.top + env.band.body_dy + frame.padding.bottom + 2.0 * env.card_padding)
}

/// A bar's plot-height estimate in a card `width` wide, as the plan charges its legend: the whole card's, so a faceted bar's
/// is the flat bar's. `None` for a plot that is no bar.
pub fn plot_height_facts(chart: &bound::Chart, heading: Option<&Heading>, width: f64, env: &Env) -> Result<Option<crate::plot::plot_height::Facts>, Diagnostic> {
    let Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) = &chart.family else {
        return Err(diag::err_internal("a plot-height estimate reached a chart that is not a plot"));
    };
    let plot = legend::plane(plot, width, env)?;
    let Some(height) = plot.mark_style().bars.as_ref().and_then(|bars| bars.height.as_ref()) else { return Ok(None) };
    // A top legend is charged by its naming rule, not by the strip the layout draws: a wrapped
    // strip (a tiny card, or a row
    // that does not fit) is the compact one, any other the flat row, and a stack's compact one yields where it would squeeze its segments.
    let authored = &plot.naming().authored;
    // A tiny card folds the series into the compact top strip even where the plot's own legend is absent (a per-series support table).
    let side = if legend::folds_tiny(plot, width) && height.series > 0 && !legend::hidden(authored) { Some(board_model::style::legend::LegendEdge::Top) } else { env.legend.of(plot, authored, width, env)? };
    let top = match side {
        Some(board_model::style::legend::LegendEdge::Top) => {
            let columns = legend::top_wrap_columns(plot, authored, width, env.book)?;
            let tiny = WidthTier::of(width) == WidthTier::Tiny;
            if tiny && crate::plot::plot_height::can_yield(height, plot.orient() == Orient::Vertical) && yielded_legend(chart, heading, plot, width, env)? {
                None
            } else if !tiny && height.stacked && plot.panels() == &bound::Panels::Single {
                // A stack names its series in a column (`top_legend_series` is none); only a faceted one's legend stands over its panels.
                None
            } else if tiny || columns.is_some() {
                Some(TopLegend::Compact { columns })
            } else {
                Some(TopLegend::Row)
            }
        }
        _ => None,
    };
    Ok(Some(Estimate::of(height, width, env.card_padding)?.facts(top, legend::symbol_limit(authored))))
}

/// Whether the plan drops `chart`'s top legend where it yields: judged on the plan's own strip, fitted to the plot's room, since the
/// columns the card's width first wraps are more than the strip may keep and so understate the rows.
fn yielded_legend(chart: &bound::Chart, heading: Option<&Heading>, plot: &bound::Plane, width: f64, env: &Env) -> Result<bool, Diagnostic> {
    let frame = chart.frame.as_ref().ok_or_else(|| diag::err_internal("a plot carries its frame"))?;
    let height = plot_height(frame, bars::torn_growth(plot, frame.sizing.height), env.card_padding, width)?;
    Ok(plan(chart, heading, Size { width, height }, env)?.legend_yielded())
}

/// One facet panel of a plot: panel `index`'s datums on a plot of `size`, which the facet composer
/// decides, with its right value axis standing `stand_off` px farther off the plot (`row_footer`
/// anchors the shared axis at `ceil(cell x2)`, past the marks' own reach).
#[derive(Debug, Clone, Copy)]
pub struct PanelAt {
    pub index: usize,
    pub size: Size,
    pub stand_off: f64,
    /// A line's marks, sized by the panel width the card's budget gives every panel, not by this panel's own size.
    pub marks: Option<Metrics>,
    /// The panel width the emitters judge a band x axis's crowding at (`BarFacetPanelOpts::decision_w`): the
    /// budget the card leaves a panel, not the plot the composer settles on.
    pub decision_width: f64,
    /// What a rotated y title wraps in: the card's height divided across the rows and that row count (`facet_title_boxes`), not the panel's own.
    pub title_extent: (f64, f64),
    /// What the shared footer title wraps in: the panel width the card's budget gives each column and that column count.
    pub x_title_extent: (f64, f64),
    /// The value axis is authored on the left of a shared-scale vertical bar: the panels draw it,
    /// a right axis with start-aligned labels and no title, and the composer paints the left one
    /// (`FacetSpec::left_title`).
    pub left_primary: bool,
    /// A horizontal bar's category axis title is the composer's row header title, which wraps in its row's budget: the
    /// panel's plan draws none.
    pub row_title: bool,
}

/// The plan of one facet panel of `chart`: its plot is the panel's whole cell, untitled.
pub(crate) fn plan_panel(chart: &bound::Chart, panel: PanelAt, env: &Env) -> Result<PlotPlan, Diagnostic> {
    let plot = Rect { x: 0.0, y: 0.0, width: panel.size.width, height: panel.size.height };
    laid_out(chart, None, panel.size, Some(plot), Some(panel), None, env)
}

/// [`lay_out`], its failures an authored `labels.expr` raised (a throw or a rejection, [`crate::labels_expr::recode`])
/// made the diagnostics raised for them: a bar or histogram that throws paints no marks.
fn laid_out(chart: &bound::Chart, heading: Option<&Heading>, cell: Size, pinned: Option<Rect>, panel: Option<PanelAt>, held_width: Option<f64>, env: &Env) -> Result<PlotPlan, Diagnostic> {
    let Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) = &chart.family else {
        return laid_out_in_week(chart, heading, cell, pinned, panel, held_width, env);
    };
    if panel.is_none() && label_view::reads(plot.axis_styles()) {
        label_view::replay(pinned, || laid_out_seated(chart, heading, cell, pinned, held_width, env))
    } else if panel.is_none() {
        laid_out_seated(chart, heading, cell, pinned, held_width, env)
    } else {
        laid_out_in_week(chart, heading, cell, pinned, panel, held_width, env)
    }
}

/// [`laid_out_in_week`] of a plot that is not a facet's panel, a line's or area's continuous x laid out again with the
/// ends a drawn line stands on seated: the ticks are the plan's own, so it decides each end once and plans no more than
/// the once more. The first plan keeps the edge pad at both ends.
fn laid_out_seated(chart: &bound::Chart, heading: Option<&Heading>, cell: Size, pinned: Option<Rect>, held_width: Option<f64>, env: &Env) -> Result<PlotPlan, Diagnostic> {
    let plan = laid_out_in_week(chart, heading, cell, pinned, None, held_width, env)?;
    let (Ok(Family::Cartesian(bound::Cartesian::Plane(plot))), Some(pad)) = (&chart.family, env.x_inset) else { return Ok(plan) };
    if !lines::seatable(plot) {
        return Ok(plan);
    }
    let (left, right) = plan.ends_on_lines(plot)?;
    if !(left || right) {
        return Ok(plan);
    }
    let seated = EdgePad { left: if left { 0.0 } else { pad.left }, right: if right { 0.0 } else { pad.right } };
    let spill = EdgePad { left: pad.left - seated.left, right: pad.right - seated.right };
    let plan = laid_out_in_week(chart, heading, cell, pinned, None, held_width, &Env { x_inset: Some(seated), x_spill: spill, ..*env })?;
    // The wider range can thin the ticks: an end seated on a line that is no longer drawn would stand on the edge alone.
    let (kept_left, kept_right) = plan.ends_on_lines(plot)?;
    if (left && !kept_left) || (right && !kept_right) {
        return Err(diag::err_internal(format!("chart {}: an x end seated on a drawn line lost it when the plot widened", env.chart_id)));
    }
    Ok(plan)
}

/// The marks of the line or area layer on a plot `width` across, keeping the edge pad the env states.
fn line_marks(plot: &bound::Plane, width: f64, env: &Env) -> Result<Metrics, Diagnostic> {
    let pad = env.x_inset.ok_or_else(|| diag::err_internal("a line plot is planned with its edge pad stated"))?;
    Ok(Metrics { pad, spill: env.x_spill, ..Metrics::of_plot(plot, width)? })
}

fn laid_out_in_week(chart: &bound::Chart, heading: Option<&Heading>, cell: Size, pinned: Option<Rect>, panel: Option<PanelAt>, held_width: Option<f64>, env: &Env) -> Result<PlotPlan, Diagnostic> {
    if let Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) = &chart.family {
        if plot.mark_style().bars.as_ref().is_some_and(|bars| bars.flat) || plot.mark_style().bins.as_ref().is_some_and(|bins| bins.paints_nothing) {
            return Err(crate::labels_expr::painted_no_marks(cell.width, env.chart_id.into(), plot.rows()));
        }
    }
    // A date span that covers no time draws every bar at zero width (`rendering.py`).
    if let Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) = &chart.family {
        let flat = plot.y().iter().any(|scale| matches!(&scale.kind, bound::ScaleKind::Linear(axis) if matches!(axis.domain.ladder, bound::Ladder::Dates { .. }) && axis.domain.extent.lo() == axis.domain.extent.hi()));
        if flat {
            return Err(crate::labels_expr::painted_no_marks(cell.width, env.chart_id.into(), plot.rows()));
        }
    }
    // A capped column's pitch is a share of the plot's height, which the category names' wrap helps set: the wrap is judged again at
    // the height each pass drew, until two passes agree.
    let settle = |env: &Env, above: bool| {
        let mut plan = settled(chart, heading, cell, pinned, panel, held_width, env, above);
        for _ in 0..3 {
            let Ok(PlotPlan { column_judged: Some(judged), .. }) = &plan else { break };
            let judged = *judged;
            plan = lay_out(chart, heading, cell, pinned, panel, held_width, env, None, None, Some(judged), above);
            if matches!(&plan, Ok(PlotPlan { column_judged: Some(again), .. }) if again.0 == judged.0) {
                break;
            }
        }
        plan
    };
    let mut plan = settle(env, false);
    // Decided once, on the plot the end labels were drawn on: the legend's plot has no names left to crowd.
    if let (Ok(PlotPlan { rail: Some(RailPlanned { crowded: true, .. }), .. }), Ok(Family::Cartesian(bound::Cartesian::Plane(plot)))) = (&plan, &chart.family) {
        if let Some(keyed) = plot.with_names_in_legend() {
            let plane = Box::new(keyed);
            let keyed = bound::Chart { title: chart.title.clone(), subtitle: chart.subtitle.clone(), frame: chart.frame.clone(), family: Ok(Family::Cartesian(bound::Cartesian::Plane(plane.clone()))) };
            // Where the card cannot hold the legend, the names stay at the end.
            match laid_out_in_week(&keyed, heading, cell, pinned, panel, held_width, env) {
                Err(too_tall) if too_tall == crate::plot::legend::Unfit::TooTall.side() => {}
                laid => return laid.map(|laid| PlotPlan { keyed: Some(plane), ..laid }),
            }
        }
    }
    // A static render has no hover to list what "+N more" folds: its folded rail gives way to the legend.
    if let (Ok(PlotPlan { rail: Some(RailPlanned { folded: true, .. }), .. }), Ok(Family::Cartesian(bound::Cartesian::Plane(plot)))) = (&plan, &chart.family) {
        if plot.naming().rail.as_ref().is_some_and(|rail| !rail.page_runtime) {
            // Where the card cannot hold the whole legend, the rail's fold stays.
            match settle(&Env { railless: true, ..*env }, false) {
                Err(too_tall) if too_tall == crate::plot::legend::Unfit::TooTall.side() => {}
                Ok(PlotPlan { legend: Some((legends, _)), .. }) if legends.folded() => {}
                legend => plan = legend,
            }
        }
    }
    // A horizontal bar sets its names above its bars where those beside would take more than their share of the card's width.
    if let (Ok(beside), Ok(Family::Cartesian(bound::Cartesian::Plane(plot)))) = (&plan, &chart.family) {
        if names_above_wins(plot, beside, cell, pinned, panel, env)? {
            plan = settle(env, true);
        }
    }
    plan.map_err(|failure| match &chart.family {
        Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) => crate::labels_expr::recode(failure, || {
            let family = match plot.layers().first().map(|layer| &layer.mark) {
                Some(Mark::Lines(_)) => "line",
                Some(Mark::Areas(_)) => "area",
                Some(Mark::Points { .. }) => "scatter",
                _ => "bar",
            };
            crate::labels_expr::throw_diagnostic(family, || crate::labels_expr::painted_no_marks(cell.width, env.chart_id.into(), plot.rows()))
        }),
        _ => failure,
    })
}

/// The plan with each padded measure scale settled on the plot height it leaves: the domain widens
/// by pixels of the plot
/// it is drawn on, so the plan is laid out again at the height the last one left until the two agree. A pinned plot box (a facet
/// panel's) is the height.
fn settled(chart: &bound::Chart, heading: Option<&Heading>, cell: Size, pinned: Option<Rect>, panel: Option<PanelAt>, held_width: Option<f64>, env: &Env, above: bool) -> Result<PlotPlan, Diagnostic> {
    let pads = matches!(&chart.family, Ok(Family::Cartesian(bound::Cartesian::Plane(plot))) if plot.pads_y());
    let mut at = None;
    for _ in 0..=Y_SETTLE_PASSES {
        let planned = lay_out(chart, heading, cell, pinned, panel, held_width, env, None, at, None, above)?;
        if !pads || pinned.is_some() || at.is_some_and(|height| (planned.plot.height - height).abs() < 1e-9) {
            return Ok(planned);
        }
        at = Some(planned.plot.height);
    }
    Err(diag::err_internal(format!("the padded y domain of chart {} does not settle on a plot height", env.chart_id)))
}

/// How many times a padded y domain is laid out again before its plot height is called unsettled.
const Y_SETTLE_PASSES: usize = 4;

/// Whether a horizontal bar's names stand above its bars (`horizontal.rs`: `names_above`): the theme set `labels_above`, the bar is a
/// lone plot on the left of a bottom value axis that no mirror, top rail or support block shares, and the names beside the bars, on one
/// line, would take more than the share of the card's width the theme allows.
fn names_above_wins(plot: &bound::Plane, beside: &PlotPlan, cell: Size, pinned: Option<Rect>, panel: Option<PanelAt>, env: &Env) -> Result<bool, Diagnostic> {
    let Some((share, _)) = plot.names_above() else { return Ok(false) };
    let drawn = legend::plane(plot, cell.width, env)?;
    let styles = drawn.axis_styles();
    let lone = pinned.is_none() && panel.is_none() && styles.y[0].side == Edge::Left && !styles.y[0].mirror && styles.x.side == Edge::Bottom && !drawn.mark_style().bars.as_ref().is_some_and(|bars| bars.column_steps.is_some()) && RowRail::of(drawn, cell.width)?.is_none();
    Ok(lone && beside.y.placement.gutter.left > share * cell.width)
}

/// The plan, a bar's top or bottom legend strip refit to `room`, the plot's width: a strip wider
/// than that wraps into fewer
/// columns once the plot is known (`limited_labels`), so a plan whose strip overruns its plot is laid out again at it.
fn lay_out(chart: &bound::Chart, heading: Option<&Heading>, cell: Size, pinned: Option<Rect>, panel: Option<PanelAt>, held_width: Option<f64>, env: &Env, room: Option<f64>, y_height: Option<f64>, judged: Option<(f64, f64)>, above: bool) -> Result<PlotPlan, Diagnostic> {
    let context = env.context;
    let (Ok(Family::Cartesian(bound::Cartesian::Plane(plot))), Some(frame)) = (&chart.family, &chart.frame) else {
        return Err(diag::err_internal("a plot plan reached a chart that is not a plot with a frame"));
    };
    // A horizontal bar whose names would take more than their share of the card sets them above its bars, on the plane bound for it.
    let plot: &bound::Plane = if above { plot.names_above().ok_or_else(|| diag::err_internal("a plot of names above its bars is bound for them"))?.1? } else { plot };
    // A tiny card names its series in a compact top legend, whatever its rail would do.
    let railed_plot: &bound::Plane = plot;
    let plot_width = railed_plot.sized_width(cell.width);
    // An unrailed plot in a card with no width lays out at the view width, whole (a railed one's rail concat holds the card's own).
    let card = cell;
    let cell = if railed_plot.naming().rail.is_none() { Size { width: plot_width, ..cell } } else { cell };
    let plot: &bound::Plane = legend::plane(plot, railed_plot.tier_width(cell.width), env)?;
    let without_rail = !std::ptr::eq(railed_plot, plot);
    if plot.y().len() > plot.layers().len() && !plot.panels_own_scales() {
        return Err(diag::err_internal("a plot of several measures is not laid out here"));
    }
    let horizontal = plot.orient() == Orient::Horizontal;
    if horizontal && !plot.layers().iter().all(|layer| matches!(layer.mark, Mark::Bars | Mark::Lines(_) | Mark::Dots(_) | Mark::BarLayer(_) | Mark::Areas(_))) {
        return Err(diag::err_internal("only bars, and line, dot, bar and area layers over them, lie horizontally"));
    }
    if (plot.panels() != &Panels::Single) != panel.is_some() {
        return Err(match panel {
            None => Diagnostic::refused("a plot of facet panels is not supported"),
            Some(_) => diag::err_internal("a facet panel's plan reached a plot of one panel"),
        });
    }
    // A bar on a time scale pads the scale's domain as a scatter does, and spans its bucket when it kept its grain.
    let bar_time = plot.mark_style().bars.as_ref().is_some_and(|bars| bars.time.is_some());
    let points = bar_time || plot.layers().iter().all(|layer| matches!(layer.mark, Mark::Points { .. }));
    let scatter_fit = plot.layers().first().is_some_and(|layer| matches!(layer.mark, Mark::Points { .. }));
    let spans_buckets = plot.mark_style().bars.as_ref().and_then(|bars| bars.time.as_ref()).is_some_and(|time| time.sizing == bind::bound::TimeSizing::Bucket);
    // A line's marks are sized by the cell's width: its stroke, its points and the pad its ranges keep. An area keeps
    // the same pad on a number x, which its fill is drawn over; on a time x it runs edge to edge.
    let number_x = matches!(plot.x().kind, ScaleKind::Linear(_));
    let line_metrics = plot.layers().first().is_some_and(|layer| matches!(layer.mark, Mark::Lines(_)) || (number_x && matches!(layer.mark, Mark::Areas(_)))).then(|| match panel {
        Some(PanelAt { marks: Some(marks), .. }) => Ok(marks),
        Some(_) => Err(diag::err_internal("a line's facet panel is planned without its marks' metrics")),
        None => line_marks(plot, cell.width, env),
    }).transpose()?;
    // An area's labels are placed by the same sizing, though only a line's insets and overhangs enter the fit.
    let labeled = match (line_metrics, plot.layers().first().map(|layer| &layer.mark), panel) {
        (None, Some(Mark::Areas(_)), None) => Some(line_marks(plot, cell.width, env)?),
        _ => line_metrics,
    };
    if plot.naming().asks_top_strip && plot.legends().is_empty() && plot.layer_gradients().is_empty() && !plot.strip_names_series() {
        return Err(Diagnostic::refused("a plot with a top legend strip is not supported"));
    }
    let row_rail = RowRail::of(plot, cell.width)?;
    let rail = if horizontal { None } else { endpoint_rail::Measured::of(plot, cell.width, env.book)? };
    let railed = |layer: &bound::MarkLayer| match layer.mark {
        Mark::Lines(_) | Mark::Areas(_) => true,
        Mark::Bars => !horizontal,
        _ => false,
    };
    if rail.is_some() && (!plot.layers().first().is_some_and(railed) || panel.is_some() || pinned.is_some()) {
        return Err(diag::err_internal("an endpoint rail reached a plot that is not a line or area chart or a vertical bar"));
    }
    let ((left, right, top, bottom), lift) = env.band.padded((frame.padding.left, frame.padding.right, frame.padding.top, frame.padding.bottom));
    let padding = Insets { top: top + env.card_padding, right: right + env.card_padding + env.right_reserve, bottom: bottom + env.card_padding, left: left + env.card_padding };
    // A padded y domain is laid out at the plot height of the pass before, the card's own at first (`y_ladder_pass`).
    let y_resolved = plot.y_at(context, pinned.map(|rect| rect.height).or(y_height).unwrap_or(cell.height - padding.top - padding.bottom))?;
    let (plot, cut_warnings) = match &y_resolved {
        Some((resolved, found)) => (resolved, found.as_slice()),
        None => (plot, [].as_slice()),
    };
    let styles = plot.axis_styles();
    // A horizontal bar draws its measure (`axis_y`) along the bottom and its categories (`axis_x`)
    // beside the plot, on the side `axis_y.position` names; a category label aligned on that side
    // starts at the measured gutter's edge.
    let (along, beside, authored_align, labels_hidden) = if horizontal {
        // Bind stands the category's edge on `axis_y` (`axis_x.position` places the categories) and the measure's edge on `axis_x`.
        if styles.x.ticks.is_some() {
            return Err(Diagnostic::refused("bar: axis_x.ticks.visible: true on a horizontal bar's category axis is not supported"));
        }
        let (mut along, mut beside) = (styles.y[0].clone(), styles.x.clone());
        along.side = styles.x.side;
        beside.side = styles.y[0].side;
        // Names set above their bars hang from no axis: the category axis keeps no offset and paints no label of its own.
        if plot.mark_style().bars.as_ref().is_some_and(|bars| bars.names_above) {
            beside.offset = 0.0;
        }
        if panel.is_some_and(|at| at.row_title) {
            beside.title = None;
        }
        let labels_hidden = beside.labels.is_none() || plot.mark_style().bars.as_ref().is_some_and(|bars| bars.names_above);
        let mut labels = crate::plot::bars::category_labels(&beside)?.clone();
        let authored = std::mem::replace(&mut labels.align, Engine::Rule(Auto::Auto));
        beside.labels = Some(labels);
        (along, beside, authored, labels_hidden)
    } else {
        let mut beside = styles.y[0].clone();
        // A value axis whose labels are hidden keeps the face it walked: the axis draws no label and reserves no gutter for one.
        let hidden = beside.labels.is_none();
        if hidden {
            beside.labels = beside.hidden_labels.clone();
        }
        if panel.is_some_and(|at| at.left_primary) {
            beside.side = Edge::Right;
            beside.title = None;
            if let Some(labels) = beside.labels.as_mut() {
                labels.align = Engine::Rule(Auto::Auto);
            }
        }
        (styles.x.clone(), beside, Engine::Rule(Auto::Auto), hidden)
    };
    let base_y = &plot.y()[panel.map_or(0, |at| plot.y_scale(&plot.layers()[0], at.index))];
    let x_at = plot.x_scale(panel.map_or(0, |at| at.index));
    let (x_scale, y_scale) = if horizontal { (base_y, x_at) } else { (x_at, base_y) };
    label_view::register(plot, (x_scale, y_scale))?;
    let histogram = plot.layers().iter().any(|layer| layer.mark == Mark::Bins);
    // Line and area plots, and a facet panel, draw their y stubs whatever else the plot holds, and only they lift a y label off the
    // bottom edge (`rising_bottom_label`).
    let stubs = panel.is_some() || plot.layers().iter().all(|layer| matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_) | Mark::BarLayer(_)));
    // A vertical bar's category axis keeps the theme's `inward`, which has no edge to resolve against along the
    // bottom (`clarity.yaml`: `charts.bar.axis_x`); a time scale and a padded numeric x read it as a band does.
    // A horizontal bar's value axis with nothing to draw is no axis at all (a funnel's): its parts are only borrowed from the
    // category labels so the axis's readers have a face, and its plan is [`XAxis::Silent`].
    let silent = horizontal && silent_axis(&along);
    let along = if silent { AxisStyle { labels: beside.labels.clone(), ..along } } else { along };
    // The families read `labels.visible: false` each their own way. A line, an area and a vertical
    // bar keep the room an x axis's
    // labels would take and paint none (`LineXAxis::nodes`, `BandXAxis::nodes`); a histogram, a vertical bar over a number x and the
    // axes of layers paint theirs whatever it says (`ContinuousXAxis`, `layer_axis`); the rest give the room back.
    let first = plot.layers().first().map(|layer| &layer.mark);
    let paints_anyway = histogram || (matches!(first, Some(Mark::Bars)) && !horizontal && matches!(x_scale.kind, ScaleKind::Linear(_) | ScaleKind::Padded(_)));
    let x_unpainted = panel.is_none() && !silent && along.labels.is_none() && !paints_anyway && (matches!(first, Some(Mark::Lines(_) | Mark::Areas(_))) || (matches!(first, Some(Mark::Bars)) && !horizontal));
    let along = if x_unpainted || paints_anyway { shown(&along) } else { along };
    // An axis along the plot whose labels are hidden keeps the face it walked and draws and reserves nothing for them.
    let along_hidden = !silent && along.labels.is_none();
    let along = if along_hidden { AxisStyle { labels: along.hidden_labels.clone(), ..along } } else { along };
    let (mut x_parts, mut y_parts) = (parts(&along, is_band(x_scale) || bar_time || matches!(x_scale.kind, ScaleKind::Padded(_)), x_scale.title.as_deref(), AuthoredAngle::of(x_scale, false).on_lines(plot.layers().iter().any(|layer| matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_))), x_scale))?, parts(&beside, is_band(y_scale), y_scale.title.as_deref().filter(|_| beside.title.is_some()), AuthoredAngle::of(y_scale, histogram).beside())?);
    x_parts.labels_unpainted = x_unpainted;
    // A band axis fits its labels as drawn (tilt, rows and reach) and then paints none; a value or time axis, or a scatter's category axis (`scatter_axis.rs`: `labels_hidden`), reserves nothing for them.
    let along_banded = along_hidden && !horizontal && matches!(x_scale.kind, ScaleKind::Band(_) | ScaleKind::Point { .. } | ScaleKind::Plateau { .. });
    x_parts.labels_unreserved = along_banded && matches!(first, Some(Mark::Points { .. }));
    if along_hidden && !along_banded {
        x_parts.labels_hidden = true;
        x_parts.padding = 0.0;
    }
    y_parts.mirror_swapped = !horizontal && panel.is_some_and(|at| at.left_primary);
    // Only a line's and an area's ghost copies the align and re-measures its gutter (`mirror_axis.py`); every other family anchors it by its own law.
    y_parts.ghost_aligned &= plot.layers().first().is_some_and(|layer| matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_)));
    // A support table's strip takes the corner above the labels, so its plot keeps the title turned beside them.
    y_parts.title_flat &= plot.support().is_none();
    y_parts.centered = !labels_hidden && matches!(authored_align, Engine::Value(TextAlign::Center));
    if labels_hidden {
        y_parts.labels_hidden = true;
        y_parts.padding = 0.0;
    }
    // Under `labels_above` a horizontal bar's names never wrap beside its bars: one line, cut at the share of the card past which a
    // bar of one bar per category sets them above its bars (`names_above_wins`).
    let one_line = plot.names_above().filter(|_| horizontal).map(|(share, _)| share);
    if let Some(share) = one_line {
        y_parts.limit = share * cell.width;
    }
    let title_warning = wrap_title(&mut y_parts, if horizontal { "x_label" } else { "y_label" }, false, panel.map_or((cell.height, 1.0), |panel| panel.title_extent), env)?;
    // A facet's panels do not carry their plan's warnings to the report, and every panel's title is the one chart's: it warns once.
    let title_warning = match (panel, title_warning) {
        (Some(_), Some(warning)) => {
            diagnostic::warn(warning);
            None
        }
        (_, warning) => warning,
    };
    // A bottom title wraps in the card's width too, and may overhang a narrower plot; a facet's shared footer title wraps in its
    // panel's budget. A vertical facet's cut is warned by the composer (`warn_cut_x_title`), a horizontal one's here.
    let x_title_warning = match panel {
        None => wrap_title(&mut x_parts, if horizontal { "y_label" } else { "x_label" }, true, (card.width, 1.0), env)?,
        Some(panel) => {
            let cut = wrap_title(&mut x_parts, if horizontal { "y_label" } else { "x_label" }, true, panel.x_title_extent, env)?;
            if let Some(warning) = cut.filter(|_| horizontal) {
                diagnostic::warn(warning);
            }
            None
        }
    };
    let hidden_warning = hidden_title_warning(&beside, if horizontal { "x_label" } else { "y_label" }, panel.map_or((cell.height, 1.0), |panel| panel.title_extent), env)?;
    let title_warning = match (panel, hidden_warning) {
        (Some(_), Some(warning)) => {
            diagnostic::warn(warning);
            title_warning
        }
        (_, warning) => title_warning.or(warning),
    };
    let x_title_warning = x_title_warning.or(if panel.is_none() { hidden_title_warning(&along, if horizontal { "y_label" } else { "x_label" }, (card.width, 1.0), env)? } else { None });
    x_parts.measures_raw = plot.support().is_some() && !horizontal && !env.strip_hidden;
    // A horizontal bar's strip is a column block beside the plot, which the category labels' padding clears.
    let columns = match plot.support() {
        Some(support) if horizontal => Some(BlockPlan::of(context, plot, support, cell.height, x_parts.padding, env.book)?),
        _ => None,
    };
    if let Some(columns) = &columns {
        y_parts.block = columns.label_footprint(y_parts.edge == Edge::Left);
    }
    // An authored expression drops the flip gutter that is measured, as it drops an own-side align,
    // so Vega's own
    // shaped measure sizes the labels.
    // A category axis moved to the right by a reversed value axis starts its labels past the padding, whatever the baked alignment.
    let flip = horizontal && !labels_hidden && !beside.moved && y_parts.labels_own_side(&authored_align, false);
    // A vertical bar's value axis, labels and title move out by `ticks.offset` over a category or
    // time x (`ax_off_y`, the layer axes' too);
    // a scatter, line, area, histogram or bar over a number x draws its y axis on the plot's edge whatever it says.
    let y_offset = if !horizontal && !matches!(x_scale.kind, ScaleKind::Linear(_) | ScaleKind::Padded(_)) && plot.layers().iter().any(|layer| matches!(layer.mark, Mark::Bars | Mark::BarLayer(_))) { beside.offset } else { 0.0 };
    if !horizontal {
        y_parts.offset = y_offset;
    }
    // A y label whose tick is on the plot's bottom edge rises off its gridline (`YEdges::baseline`)
    // in every family but a histogram and a bar on a numeric x (`continuous.rs`), which paint its y labels at the axis's own baseline alone
    // (`histogram/layout.rs`: `value_label_baseline`): one verdict of the chart's structure. A histogram's
    // count axis on the right starts its labels past the padding, Vega's default, where the other families
    // end theirs at the gutter's far edge: no own-side `labelPadding` is measured for it unless the
    // labels' alignment is authored, which the axis refuses.
    // A facet panel draws no x labels below it (the composer paints them once), and an x axis with hidden labels draws none, so
    // nothing under its bottom label makes it rise (`YEdges::below`).
    let rises = !histogram && panel.is_none() && (scatter_fit || !matches!(x_scale.kind, ScaleKind::Padded(_))) && along.labels.is_some() && !x_unpainted && x_parts.edge != Edge::Top;
    // A plot with no endpoint rail (the line family's `Shape::Fit`) is judged by every y label as
    // drawn, the bottom one risen;
    // the rail's concat (`RailConcat`) places them all on the one middle baseline (`y_mask_at`).
    let reads_rise = !stubs || rail.is_none();
    let y_axis = match &y_scale.kind {
        ScaleKind::Band(domain) if horizontal => {
            let font = y_parts.labels.font();
            let wide = if y_parts.labels_hidden { false } else {
                let mut wide = false;
                for text in y_parts.band_texts(context, "y", domain.text())? {
                    wide |= env.book.run(&text, &font).map(|run| run.advance).map_err(diag::err_internal)? > y_parts.limit;
                }
                wide
            };
            let side = match y_parts.edge {
                Edge::Left => Side::Left,
                Edge::Right if beside.moved || (!flip && !y_parts.centered && !labels_hidden) => Side::RightAway,
                Edge::Right => Side::Right,
                Edge::Top | Edge::Bottom => unreachable!("a category axis stands on the left or right edge"),
            };
            let mut one = band_axis(Bands::Scale { plot, scale: y_scale, wrap: Wrap::No }, &beside, &y_parts, side, (cell.width, cell.width), flip, env)?;
            // A name wider than the label limit wraps onto as many rows as the band step holds, up to two, or
            // three beside the several bars of a group, and is cut on one row elsewhere.
            if wide && one_line.is_none() {
                let grouped = plot.mark_style().bars.as_ref().is_some_and(|bars| bars.column_steps.is_some() || bars.groups.is_some());
                for lines in (2..=if grouped { 3 } else { 2 }).rev() {
                    let rows = band_axis(Bands::Scale { plot, scale: y_scale, wrap: Wrap::Limit(lines) }, &beside, &y_parts, side, (cell.width, cell.width), flip, env)?;
                    one.wrapped.push((Box::new(rows), lines as f64 * crate::text::line_height(font.size)));
                }
            }
            YAxis::Band(one)
        }
        ScaleKind::Point { .. } => {
            let side = match y_parts.edge {
                Edge::Left => Side::Left,
                Edge::Right => Side::RightAway,
                Edge::Top | Edge::Bottom => unreachable!("a y axis stands on the left or right edge"),
            };
            YAxis::Band(band_axis(Bands::Scale { plot, scale: y_scale, wrap: Wrap::No }, &beside, &y_parts, side, (cell.width, cell.width), false, env)?)
        }
        ScaleKind::Linear(value) => {
            // A `labels.expr` drops an align that would keep the labels at the gutter (`align_kept`): only a baked `left` stays.
            // A date measure's gutter is unmeasurable (no number is read off its date strings), so
            // its labels start past the padding.
            let away = (histogram && !value.estimate.as_deref().is_some_and(|estimate| estimate.measured)) || matches!(value.domain.ladder, bound::Ladder::Dates { .. }) || (y_parts.expr.is_some() && value.labeling.align != Some("left")) || beside.moved || (plot.layers().iter().any(|layer| layer.mark == Mark::Bars || matches!(layer.mark, Mark::Points { .. })) && value.holds_no_value()) || panel.is_some_and(|at| at.left_primary);
            YAxis::Value(axis(y_scale, &y_parts, false, env)?.rising_bottom_label(rises, reads_rise).right_labels_away(away).tilted(y_parts.angle).torn(LineTear::of(plot, panel.map_or(0, |at| at.index)).or_else(|| LineTear::bar(plot))))
        }
        _ => {
            let moved = beside.moved;
            YAxis::Value(axis(y_scale, &y_parts, false, env)?.rising_bottom_label(rises, reads_rise).right_labels_away(histogram || y_parts.expr.is_some() || moved || panel.is_some_and(|at| at.left_primary)))
        }
    };
    // A layer's own axis is the bare template: its labels start past the tick and the padding and no bottom
    // label rises, which is the away axis of a base re-pinned onto the right (`LayerAxis`, `layer_axis`).
    let own = plot.layer_scales_from();
    // A layer's own title is never wrapped: it is drawn on one line, overflowing the plot
    // (`LayerAxis::axis_at`).
    let mut layer_parts = plot.y()[own..].iter().zip(&styles.y[own..]).map(|(scale, style)| parts(&shown(style), false, scale.title.as_deref(), AuthoredAngle::of(scale, false).beside())).collect::<Result<Vec<_>, _>>()?;
    layer_parts.iter_mut().for_each(|layer| layer.offset = y_offset);
    let layer_axes = plot.y()[own..].iter().zip(&layer_parts).map(|(scale, parts)| Ok::<_, Diagnostic>(axis(scale, parts, false, env)?.right_labels_away(true))).collect::<Result<Vec<_>, _>>()?;
    let words = match &x_scale.kind {
        ScaleKind::Time(_) => Some(TimeWords {
            clock: bind::time_locale::clock_words().map_err(diag::err_internal)?,
            listed: x_parts_listed(context, &along),
        }),
        _ => None,
    };
    // A clipped edge period is judged against the plot estimated before its fit settles: the card
    // less its padding and the value axis's gutter.
    // The value axis the plot's estimate is made without: its tick, label gap (`labels.padding` on the left, the breathing room past a right
    // gutter) and widest label, not its title's band (`plot_w_estimate`, a bar's `plot_w_in`).
    let y_estimate = || -> Result<f64, Diagnostic> {
        let widest = y_axis.place(context, cell)?.rungs.iter().map(|rung| rung.width.min(y_parts.limit)).fold(0.0_f64, f64::max);
        let gap = if y_parts.edge == Edge::Left { y_parts.padding } else { crate::plot::value_axis::RIGHT_GUTTER_PAD };
        Ok(y_parts.ticks.as_ref().map_or(0.0, |ticks| ticks.length) + gap + widest)
    };
    let edge_of = |card: f64| -> Result<f64, Diagnostic> { Ok((card - padding.left - padding.right - y_estimate()?).max(1.0)) };
    // A bar's `plot_w_in` is the card's edge, whatever width a padded plot is drawn again at; a line's slot already has the padding off.
    // A card with no width resolves crowded to its floor (the plot's own width never reaches the crowding), so the time labels it
    // keeps are the ones that fit one pixel (the crowding runs at the card's width, not the view's).
    let card_less = card.width <= 0.0 && railed_plot.naming().rail.is_none();
    let time_edge = |card_w: f64, width: f64| -> Result<f64, Diagnostic> { if bar_time { edge_of(card_w) } else { Ok((if card_less { card.width } else { width } - y_estimate()?).max(1.0)) } };
    let x_wrap = match judged {
        Some((height, width)) => bars::column_pitch(plot, height, width)?.map_or(Wrap::No, Wrap::Pitch),
        None => Wrap::No,
    };
    let x_first = x_scale_at(context, x_scale, cell.width)?;
    let x_first = x_first.as_ref().unwrap_or(x_scale);
    let x_axis = match (&x_scale.kind, &words) {
        _ if silent => XAxis::Silent,
        (ScaleKind::NoNumbers, _) => XAxis::Empty,
        (ScaleKind::Time(domain), Some(words)) => {
            side_of(x_parts.edge, true)?;
            // A facet panel's labels are judged at the panel width its spec gave, before the composite's width correction.
            let crowd_width = panel.map_or(cell.width, |panel| panel.decision_width);
            XAxis::Time(time_axis(domain, &along, &x_parts, cell, crowd_width, time_edge(crowd_width, crowd_width)?, env, words, points, bar_time, spans_buckets, time_rail_w(plot, rail.as_ref()))?)
        }
        (ScaleKind::Band(_) | ScaleKind::Point { .. } | ScaleKind::Plateau { .. }, _) => {
            let crowding = panel.map_or(cell.width, |panel| panel.decision_width);
            let side = if x_parts.edge == Edge::Top { Side::Top } else { Side::Bottom };
            XAxis::Band(band_axis(Bands::Scale { plot, scale: x_scale, wrap: x_wrap }, &along, &x_parts, side, (crowding, if panel.is_some() { (crowding - y_estimate()?).max(1.0) } else { edge_of(crowding)? }), false, env)?)
        }
        _ => {
            // A facet's area is no line plot, yet its panel keeps the same edge pad off a number x.
            let inset = line_metrics.or(panel.and_then(|panel| panel.marks)).map_or(EdgePad::default(), |metrics| metrics.pad);
            XAxis::Value(axis(x_first, &x_parts, true, env)?.shaped_parity(horizontal).bin_edges(histogram).inset(inset).torn(LineTear::bar(plot)))
        }
    };

    // A facet panel draws no legend and no title: the composite stacks the chart's beside and above its grid.
    let block = match panel {
        Some(_) => None,
        None => heading_block((chart.title.as_deref(), chart.subtitle.as_deref()), heading, cell.width, (padding.left, padding.top - lift), padding.right - env.right_reserve + rail.as_ref().map_or(0.0, |rail| rail.pane_w + rail.offset()), env.book)?,
    };
    let above_legend = padding.top + block.as_ref().map_or(0.0, |(title, _)| title.band.height());
    let (legend_side, legend) = match panel {
        Some(_) => (None, None),
        None => {
            let side = env.legend.of(plot, &plot.naming().authored, cell.width, env)?;
            (side, legends_in(plot, env, side, Size { width: cell.width, height: cell.height - above_legend - padding.bottom }, room)?)
        }
    };
    let strip = plot.support().filter(|_| !horizontal).map(|support| StripPlan::of(plot, support, env.strip_hidden, y_parts.padding, y_parts.edge == Edge::Right, rail.as_ref().map_or((0.0, 0.0), |rail| (rail.pane_w, rail.offset())), XAxisInk { label_padding: x_parts.padding, label_size: x_parts.labels.size, title: x_parts.title.as_ref().map(|title| (x_parts.title_padding, title.size)) })).transpose()?;
    let area = body(
        Rect { x: 0.0, y: 0.0, width: cell.width, height: cell.height },
        padding,
        block.as_ref().map(|(title, _)| &title.band),
        Insets { right: rail.as_ref().map_or(0.0, |rail| rail.pane_w + rail.offset()), ..Insets::ZERO },
    );
    // Every plot's margin grows to hold its annotation text, an endpoint rail's too: the rail arm
    // still takes the text's top.
    let canvas = canvas_hex(frame);
    let annotated = Some(canvas.as_str());
    let ink_with = |y: &YAxis, x: &XAxis, size: Size, legend: Option<&Legends>, annotated: Option<&str>, rules: Insets| -> Result<Insets, Diagnostic> {
        reach(plot, (line_metrics, labeled), x, x_parts.offset, (y, &layer_axes), legend, size, cell, (env.book, env.chart_id), (rules, annotated, env.legend_standoff))
    };
    let axes_plain = |y: &YAxis, x: &XAxis, size: Size| -> Result<Insets, Diagnostic> {
        ink_with(y, x, size, legend.as_ref(), annotated, Rules::of(plot, size)?.ink(size))
    };
    // The concat stacks a row rail's strip past the plot pane's own ink, which the margins ceil around.
    let axes_with = |y: &YAxis, x: &XAxis, size: Size| -> Result<Insets, Diagnostic> {
        let axes = axes_plain(y, x, size)?;
        Ok(match &row_rail {
            // A top rail stands above the pane's bounds, which a column block's headers reach into.
            Some(rail) => rail.widen(axes, columns.as_ref().map_or(0.0, BlockPlan::header_reach)),
            None => axes,
        })
    };
    // A padded plot is drawn again at its corrected width, which decides the category labels' tilt and the dated labels' cadence there.
    let x_at = |width: f64| -> Result<XAxis, Diagnostic> {
        match (&x_scale.kind, &words) {
            (ScaleKind::Time(domain), Some(words)) => Ok(XAxis::Time(time_axis(domain, &along, &x_parts, Size { width, height: cell.height }, width, time_edge(cell.width, width)?, env, words, points, bar_time, spans_buckets, time_rail_w(plot, rail.as_ref()))?)),
            (ScaleKind::Linear(_), _) => {
                let inset = line_metrics.map_or(EdgePad::default(), |metrics| metrics.pad);
                Ok(XAxis::Value(axis(x_first, &x_parts, true, env)?.shaped_parity(horizontal).bin_edges(histogram).inset(inset).torn(LineTear::bar(plot).or_else(|| LineTear::scatter_x(plot)))))
            }
            _ => Ok(XAxis::Band(band_axis(Bands::Scale { plot, scale: x_scale, wrap: x_wrap }, &along, &x_parts, if x_parts.edge == Edge::Top { Side::Top } else { Side::Bottom }, (width, edge_of(width)?), false, env)?)),
        }
    };
    let padded = match (&strip, pinned) {
        // The padded plot is drawn again at its corrected width, and the title wraps there.
        (Some(strip), None) => Some(pad_strip(context, strip, cell, padding, held_width, |view| heading_title((chart.title.as_deref(), chart.subtitle.as_deref()), heading, view - padding.left - padding.right, env.book), env.chart_id, env.book, |view| {
            let x = x_at(view.width)?;
            let (label_block, (left, right), (columns, keep)) = match &x {
                // A band axis group's crisp half-pixel translate reaches its labels' ink; a point-scale axis group (a line's text x) carries none.
                XAxis::Band(band) => (band.axis.block_height(), if matches!(x_scale.kind, ScaleKind::Band(_)) { band.crisp_overhang(view.width) } else { (0.0, 0.0) }, (strip.band_columns(context, view.width, band.column_centers.as_deref(), EdgePad::default())?, strip.carrying(band.keep.clone()))),
                XAxis::Time(axis) => {
                    let placement = axis.place(context, view)?;
                    let edge_half = along.grid.iter().map(|rule| rule.width).chain(x_parts.ticks.iter().map(|ticks| ticks.line.width)).fold(0.0, f64::max) / 2.0;
                    (x_parts.labels.size, axis.strip_overhang(&placement, view.width)?, axis.strip_columns(&placement, &strip.days()?, view.width, edge_half, plot.layers().first().is_some_and(|layer| layer.mark == Mark::Bars))?)
                }
                // A numeric x's cells stand at their values, none hanging past the plot.
                XAxis::Value(_) => (x_parts.labels.size, (0.0, 0.0), (strip.band_columns(context, view.width, None, line_metrics.map_or(EdgePad::default(), |metrics| metrics.pad))?, strip.carrying(None))),
                XAxis::Silent | XAxis::Empty => return Err(diag::err_internal("a strip's x axis is a band or a time axis")),
            };
            let axes = axes_with(&y_axis, &x, view)?;
            // A top legend stands above the strip, which anchors to the plot: its band adds to the
            // strip's top ink.
            let legend_top = (axes.top - ink_with(&y_axis, &x, view, None, annotated, Rules::of(plot, view)?.ink(view))?.top).max(0.0);
            // A side legend stands past the strip's own ink as well (the stub column reaches beyond the axis labels it starts from).
            let bare = ink_with(&y_axis, &x, view, None, annotated, Rules::of(plot, view)?.ink(view))?;
            let legend_right = (axes.right - bare.right).max(0.0);
            let legend_bottom = (axes.bottom - bare.bottom).max(0.0);
            Ok(AxisPass { axes: Insets { left: axes.left.max(left), right: axes.right.max(right) - legend_right, top: axes.top - legend_top, bottom: axes.bottom - legend_bottom }, label_block, columns, keep, legend_top, legend_right, legend_bottom })
        })?),
        (Some(_), Some(_)) => return Err(diag::err_internal("a plot with a support strip is laid out at a pinned box")),
        (None, _) => match (&columns, pinned) {
            (Some(columns), None) if row_rail.is_some() => {
                Some(fit_block(columns, cell, padding, held_width, |card| heading_title((chart.title.as_deref(), chart.subtitle.as_deref()), heading, card - padding.left - padding.right, env.book), (env.chart_id, env.book), |view| axes_with(&y_axis, &x_axis, view))?)
            }
            (Some(columns), None) => {
                Some(pad_block(columns, cell, padding, held_width, |card| heading_title((chart.title.as_deref(), chart.subtitle.as_deref()), heading, card - padding.left - padding.right, env.book), (env.chart_id, env.book), |view| axes_with(&y_axis, &x_axis, view))?)
            }
            (Some(_), Some(_)) => return Err(diag::err_internal("a plot with a support strip is laid out at a pinned box")),
            (None, _) => None,
        },
    };
    let x_axis = match &padded {
        Some(padded) if strip.is_some() => x_at(padded.plot.width)?,
        _ => x_axis,
    };
    // A padded numeric x's domain, and so its rungs and labels, change with the plot's width.
    let axes_at = |y: &YAxis, size: Size| match x_scale_at(context, x_scale, size.width)? {
        Some(scale) => axes_with(y, &XAxis::Value(axis(&scale, &x_parts, true, env)?.shaped_parity(horizontal)), size),
        None => axes_with(y, &x_axis, size),
    };
    // Where a data-sized ladder never repeats across the fit's refits, the axis drawn is the one the last fit measured.
    let mut drawn_y: Option<YAxis> = None;
    let mut centering = 0.0;
    let mut natural_w = None;
    let (plot_box, concat) = match (pinned, &padded) {
        (Some(plot_box), _) => (plot_box, None),
        // The pad's canvas holds the rail's pane at its right: the concat's grid is the pad's own two passes.
        (None, Some(padded)) => (padded.plot, rail.as_ref().map(|rail| rail::RailConcat { plot_w: padded.plot.width, natural_plot_w: padded.plot.width, rail_x_rel: padded.canvas.width - padding.right - rail.pane_w - padded.plot.x, canvas_w: padded.canvas.width })),
        (None, None) => {
            let hangs = bars::hangs_past(plot)?;
            // An annotated bar's text is placed by the plot's width, so its margins settle on the
            // third rounded pass; so does a plot whose legend slides for `align` (the slide is read
            // off a plot with whole-pixel margins), and so do a bar's on a continuous time x, whose
            // plot settles at a whole width and pads the scale's domain over.
            let slid = !hangs && legend.as_ref().is_some_and(Legends::slides);
            let sized = match &y_axis {
                YAxis::Value(axis) if axis.sized_by_plot() && plot.layers().first().is_some_and(|layer| matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_))) => Some(axis),
                _ => None,
            };
            let rounded = !scatter_fit && ((bar_time && !spans_buckets && !hangs) || text_placed_by_plot(plot) || slid);
            let fit_in = |area: Rect| if rounded { negotiate::rounded(area, |size| axes_at(&y_axis, size)) } else { negotiate_from(area, Passes::Bounded { start: cell }, |size| axes_at(&y_axis, size)) };
            let fit = if let (Some(axis), false, false) = (sized, scatter_fit, rounded) {
                let (fit, unsettled) = negotiate::refit_rungs(context, axis, (area, cell), |pinned, size| axes_at(&YAxis::Value(pinned.clone()), size))?;
                drawn_y = unsettled.map(YAxis::Value);
                fit
            } else {
                fit_in(area)?
            };
            // A max thickness runs the fit again in the card the cap frees room from, so every fit decision is taken at the capped extent.
            natural_w = Some(fit.plot.width);
            let fit = match bars::capped_extent(plot, fit.plot.size())? {
                Some(extent) if horizontal => fit_in(Rect { height: area.height - (fit.plot.height - extent), ..area })?,
                // A capped column plot keeps the card's width and stands centered in what it frees.
                Some(extent) => {
                    let freed = fit.plot.width - extent;
                    centering = freed / 2.0;
                    fit_in(Rect { width: area.width - freed, ..area })?
                }
                None => fit,
            };
            match &rail {
                None => (fit.plot, None),
                // The concat's own grid decides the plot's width and where the canvas ends. Pane 0 starts after the card's padding
                // and the y axis's own ink, which the concat does not widen for another axis's reach (a long first x label
                // hangs past it); its right bound is read again at each pass's width.
                Some(rail) => {
                    let y_ink = y_axis.place_drawn(context, fit.plot.size())?.gutter.left;
                    let y_extent = rail::y_extent(y_ink, None);
                    let title_x2 = block.as_ref().map(|(title, _)| title.ink().width - y_ink);
                    // A start column stands left of the plot, a value beside its point ending a hair past it, and pane 0 holds it as
                    // it holds the y axis.
                    let starts = match labeled {
                        Some(metrics) => lines::label_inks(plot, 0, metrics, fit.plot.size(), (env.book, env.chart_id))?.iter().filter(|ink| ink.x2 < 1.0).map(|ink| -ink.x1).fold(0.0, f64::max),
                        None => 0.0,
                    };
                    let spec = rail::RailConcatSpec { target_w: card.width, uncorrected_w: plot_width, left: padding.left + y_extent.max(starts), pad_right: padding.right, pane_w: rail.pane_w, spacing: rail.offset(), dash_legend_w: None };
                    // Pane 0's ink to the right at a pass's pane width: the marks' and the rules', and the x labels' overhang, which
                    // the concat counts for every axis but a grained time axis (its labels flush inside the pane's own ink).
                    let right_at = |width: f64| -> Result<f64, Diagnostic> {
                        let size = Size { width, height: fit.plot.height };
                        let (_, marks_right) = marks_overhang(plot, 0, line_metrics, size)?;
                        // An area's biggest point (a rule's size) hangs its reach less the pad its
                        // x range keeps past the plot. The datum
                        // slack is 0 here: a step curve, a bar layer and a colored area with layers, the only sources of it, are refused.
                        let marks_right = match (line_metrics, labeled, &plot.layers()[0].mark) {
                            (None, Some(metrics), Mark::Areas(_)) => marks_right.max(lines::x_overhang(lines::ceiling_reach(metrics), metrics.pad.right + metrics.spill.right)),
                            _ => marks_right,
                        };
                        let labels_right = match &x_axis {
                            XAxis::Time(axis) if axis.is_grained() => 0.0,
                            axis => axis.gutter(context, size, x_parts.offset, 0.0)?.right,
                        };
                        // The value labels' ink is part of the pane's bounds too: a line's, and a bar's (a stack's total label pushed past
                        // the plot by an authored `dx` included).
                        let values_right = match labeled {
                            Some(metrics) => label_reach(lines::label_inks(plot, 0, metrics, size, (env.book, env.chart_id))?.iter().chain(&lines::layer_label_inks(plot, 0, labeled, size, env.book)?), size).right,
                            None => 0.0,
                        };
                        let bar_values_right = label_reach(bars::value_label_inks(plot, 0, size, cell, env.book)?.iter().map(|(_, ink)| ink), size).right;
                        // A bar's annotation text past the plot is pane 0's own ink; the chart's other ink is not its reach.
                        let text_right = match annotated.filter(|_| text_placed_by_plot(plot)) {
                            Some(canvas) => annotation::text_reach(plot, 0, size, annotation::Reach::default(), (env.book, env.chart_id, canvas))?.0.right,
                            None => 0.0,
                        };
                        // A y axis on the right keeps its gutter between the plot and the rail's pane.
                        let y_right = y_axis.place(context, size)?.gutter.right;
                        // A side legend stands inside pane 0 (`Shape::RailConcat`), past the value axis: the pane's ink reaches its far edge.
                        let legend_right = match &legend {
                            Some(legends) => legends.widen(context, Insets::ZERO, size, Insets { right: y_right, ..Insets::ZERO }, 0.0, 0.0, env.book)?.right,
                            None => 0.0,
                        };
                        Ok(marks_right.max(labels_right).max(y_right).max(values_right).max(bar_values_right).max(Rules::of(plot, size)?.ink(size).right).max(text_right).max(legend_right))
                    };
                    let capped = |width: f64| bars::capped_extent(plot, Size { width, height: fit.plot.height }).map(|extent| extent.unwrap_or(width));
                    let concat = rail::rail_concat_capped(&spec, |width| Ok::<_, Diagnostic>(rail::pane0_right(width, right_at(width)?, 0.0, title_x2, 0.0)), capped).map_err(|error| match error {
                        rail::RailConcatError::Pane(diagnostic) => diagnostic,
                        rail::RailConcatError::Overshoot { plot_w, canvas_w } => rail::overshoot_error(plot_w, canvas_w, cell.width),
                    })?;
                    natural_w = Some(concat.natural_plot_w);
                    centering = (concat.natural_plot_w - concat.plot_w) / 2.0;
                    (Rect { x: spec.left, width: concat.plot_w, ..fit.plot }, Some(concat))
                }
            }
        }
    };
    let y_axis = drawn_y.unwrap_or(y_axis);
    // Only a bar's legend is refit: the line family never calls `limited_labels`, so its strip keeps the resolver's columns.
    // A horizontal bar beside a support block: the renderer asks the legend for the fitted pane less the card's padding and the
    // category gutter again (the gutter holds the block's footprint); with no block, for the card less its padding and the category
    // gutter (`horizontal.rs`'s `legend_span`). A vertical bar's room is the plot's width and the layer axes' gutter on the side the base
    // axis is not on: `vertical.rs`'s `legend_span` takes off the base axis's reach alone, so a top row may run past the plot over a
    // layer axis.
    if room.is_none() && matches!(plot.layers()[0].mark, Mark::Bars) {
        let budget = if horizontal && y_parts.block > 0.0 {
            plot_box.width - padding.left - padding.right - y_axis.place_drawn(context, plot_box.size())?.gutter.left
        } else if horizontal {
            // A top or bottom row runs from the plot's left edge to the card's right padding, so its room is what the category gutter leaves
            // (`horizontal.rs`'s `legend_span`: `view_w - pad_r - (pad_l + ax_off + gutter + cat_title_extra)`).
            let base = y_axis.place(context, plot_box.size())?.gutter;
            cell.width - padding.left - padding.right - base.left - base.right
        } else if strip.is_some() {
            // A support_table's vertical bar draws at `autosize: pad`, so the renderer's `view_w` is the plot's own width and the
            // span takes the card's padding and the axis's reach off it again (`vertical.rs`'s `legend_span`).
            let base = y_axis.place(context, plot_box.size())?.gutter;
            plot_box.width - padding.left - padding.right - base.left - base.right
        } else {
            let base = y_axis.place(context, plot_box.size())?.gutter;
            let layers = layer_axes.iter().try_fold(Insets::ZERO, |layers, axis| Ok::<_, Diagnostic>(widest(layers, axis.place(context, plot_box.size())?.gutter)))?;
            // The card's width less its padding and the axes' gutters, which the plot box then rounds down and
            // an axis offset narrows: the legend span takes neither off (`vertical.rs`'s
            // `legend_span`).
            let slack = (cell.width - padding.left - padding.right - plot_box.width - base.left - base.right - layers.left - layers.right).max(0.0);
            plot_box.width + slack + if base.left > 0.0 { layers.right } else { layers.left }
        };
        if legend.as_ref().and_then(Legends::strip_width).is_some_and(|width| width > budget) {
            return lay_out(chart, heading, cell, pinned, panel, held_width, env, Some(budget), y_height, judged, above);
        }
    }
    let at = plot_box.size();
    let x_final = x_scale_at(context, x_scale, at.width)?;
    let x_final = x_final.as_ref().unwrap_or(x_scale);
    let x_axis = match &x_scale.kind {
        ScaleKind::Padded(_) => XAxis::Value(axis(x_final, &x_parts, true, env)?.shaped_parity(horizontal)),
        _ => x_axis,
    };
    // A horizontal bar's silent value axis places its rungs for the x-ray alone.
    let silent_rungs = match (&x_axis, &x_final.kind) {
        (XAxis::Silent, ScaleKind::Linear(_)) if xray_of(plot).is_some() => Some(place_x(context, &axis(x_final, &x_parts, true, env)?.shaped_parity(horizontal), at, x_parts.offset)?.rungs),
        _ => None,
    };
    // A scatter axis no point feeds captions the lone `0` it holds, not the domain Vega widens around it.
    let over_data = |channel: &str, scale: &Scale| (channel == "X" && matches!(scale.kind, ScaleKind::Linear(_)) && matches!(plot.layers()[0].mark, Mark::Lines(_) | Mark::Areas(_))) || (matches!(plot.layers()[0].mark, Mark::Points { .. }) && matches!(&scale.kind, ScaleKind::Linear(value) if value.holds_no_value()));
    let planned = |placement: Placement, parts: &Parts, scale: &Scale, style: &AxisStyle, channel: &str, angle: f64| -> Result<Planned, Diagnostic> {
        let ladder: Vec<f64> = silent_rungs.as_ref().filter(|_| channel == "X").unwrap_or(&placement.rungs).iter().map(|rung| rung.value).collect();
        let relabel = parts.mirror_relabel.as_ref().and_then(|relabel| relabel.format.as_ref());
        // An axis on the mirror's edge wears the relabeling itself.
        let own = match relabel.filter(|_| parts.mirror_swapped) {
            Some(format) => EndLabels::Relabeled(format),
            None => EndLabels::Own,
        };
        // Thinning leaves no gridline past the outermost label: a rung with nothing to say stands only between the labels.
        let mut placement = placement;
        if drops_hidden_labels(plot, scale, channel) && !paints_all_labels(plot, scale, channel) {
            let labeled = |rung: &crate::plot::value_axis::PlacedRung| rung.visible && !rung.text.is_empty();
            if let (Some(first), Some(last)) = (placement.rungs.iter().position(labeled), placement.rungs.iter().rposition(labeled)) {
                let mut index = 0;
                placement.rungs.retain(|rung| {
                    index += 1;
                    (first..=last).contains(&(index - 1)) || rung.text.is_empty()
                });
            }
        }
        let floor_ticks = channel == "X" && matches!(scale.kind, ScaleKind::Point { as_band: true, .. });
        // A faceted scatter's footer prints a point scale's labels exactly on their centers, with no crisp half pixel.
        let faceted_points = channel == "X" && panel.is_some() && matches!(scale.kind, ScaleKind::Point { .. }) && matches!(plot.layers().first().map(|layer| &layer.mark), Some(Mark::Points { .. }));
        Ok(Planned {
            // A band axis draws no gridline, whatever its style says (bars' `BandXAxis`, the heatmap's axes).
            grid: style.grid.clone().filter(|_| !matches!(scale.kind, ScaleKind::Band(_))),
            labels_above: parts.labels_above,
            above_snaps: !plot.layers().iter().any(|layer| layer.mark == Mark::Bins),
            above_lifts: panel.is_none(),
            // A horizontal bar's value axis with hidden labels draws no tick marks, whatever `ticks.visible` says.
            ticks: parts.ticks.clone().filter(|_| !(horizontal && channel == "X" && parts.labels_hidden)),
            offset: parts.offset,
            angle,
            caption: caption(context, channel, parts.title_text.as_deref(), scale, (own, &ladder), Some(parts), over_data(channel, scale))?,
            mirror_caption: parts.mirror.then(|| caption(context, channel, None, scale, (relabel.map_or(EndLabels::Own, EndLabels::Relabeled), &ladder), None, false)).transpose()?,
            drops_overlapped: drops_hidden_labels(plot, scale, channel),
            paints_every_label: paints_all_labels(plot, scale, channel),
            exact_x: channel == "X" && (matches!(scale.kind, ScaleKind::Band(_)) || floor_ticks || faceted_points),
            floor_ticks,
            prints_blank: is_band(scale),
            expr_lines: parts.expr.is_some(),
            unpainted: parts.labels_unpainted,
            hidden: parts.labels_hidden,
            above: channel == "X" && parts.edge == Edge::Top,
            silent: false,
            ends_at_rest: false,
            placement,
            labels: parts.labels.clone(),
            label_inks: match &scale.kind {
                ScaleKind::Band(domain) | ScaleKind::Point { domain, .. } | ScaleKind::Plateau { domain, .. } => domain.label_inks().to_vec(),
                _ => Vec::new(),
            },
            names: None,
            rows_down: false,
            title: parts.title.clone(),
            title_cut: parts.title_cut.clone(),
            boundaries: None,
            parity: false,
        })
    };
    let mut x = match &x_axis {
        XAxis::Silent => {
            let empty = Placement { rungs: Vec::new(), gutter: Insets::ZERO, title: None, ghost: None, mirror: Vec::new() };
            XPlanned::Value(Planned { silent: true, ..planned(empty, &x_parts, x_final, &along, "X", x_parts.angle)? })
        }
        XAxis::Empty => {
            let empty = Placement { rungs: Vec::new(), gutter: Insets::ZERO, title: None, ghost: None, mirror: Vec::new() };
            XPlanned::Value(planned(empty, &x_parts, x_final, &along, "X", 0.0)?)
        }
        XAxis::Value(axis) => XPlanned::Value(planned(place_x(context, axis, at, x_parts.offset)?, &x_parts, x_final, &along, "X", x_parts.angle)?),
        XAxis::Band(band) => {
            // A facet's shared axis stands where its panels end, whatever hangs below their plots: only a single plot's
            // pane clears its value labels (`x_clear_of`).
            let inks = if panel.is_some() { Vec::new() } else { bars::value_label_inks(plot, 0, at, cell, env.book)? };
            let clear = x_clearance(plot, &x_axis, label_reach(inks.iter().map(|(_, ink)| ink), at));
            let mut planned = planned(band.place_cleared(at, clear)?, &x_parts, x_scale, &along, "X", band.axis.angle().rem_euclid(360.0))?;
            planned.parity = band.axis.parity();
            // A capped column's name wrapped to its pitch is painted with its rows as one text,
            // hanging from the baseline.
            if matches!(x_wrap, Wrap::Pitch(_)) {
                planned.rows_down = true;
                // A cut name carries no full text on hover here.
                planned.names = Some(vec![None; band.shown.len()]);
            }
                        planned.unpainted = along_banded || x_parts.labels_unpainted;
            // A date band whose labels skip bands leaves them unlabeled, where a blank band's text still prints.
            planned.prints_blank &= !band.blanks;
            // Boundary ticks are what separate one period's label from the next: they draw whatever `ticks.visible` says.
            if let Some(boundaries) = band.boundary_xs(at.width) {
                if band.marks_boundaries() {
                    planned.ticks = x_parts.ticks.clone().or_else(|| Some(x_parts.tick_look.clone()));
                }
                planned.boundaries = Some(boundaries);
            }
            XPlanned::Value(planned)
        }
        XAxis::Time(axis) => {
            let ScaleKind::Time(domain) = &x_scale.kind else {
                return Err(diag::err_internal("a time axis over a scale that is not a time scale"));
            };
            let placement = axis.place(context, at)?;
            // The boundary ticks are what separate one period's label from the next: an interval axis
            // always draws them.
            let under = !placement.interval && axis.ticks_under_labels();
            let stubs = x_parts.ticks.clone().or_else(|| (placement.interval || under).then(|| x_parts.tick_look.clone()));
            // The crisp snap rounds a tick at the plot's right edge a pixel past it, beside the line or area whose last datum
            // stands on that edge: the tick, its stub and its gridline all snap inward, under the mark, and the value gridlines
            // end on it.
            let last = (at.width - 1.0).floor();
            let stub_xs = under.then(|| placement.ticks.iter().filter(|tick| placement.labels.iter().any(|label| label.visible && (label.day - **tick).abs() <= 1.0)).map(|day| axis.x_of(*day, at.width).min(last)).collect());
            let raw_ticks: Vec<f64> = placement.ticks.iter().map(|day| axis.x_of(*day, at.width)).collect();
            let edge_in = raw_ticks.iter().any(|x| *x > last);
            let ticks = raw_ticks.into_iter().map(|x| x.min(last)).collect();
            // A label names the period from its own start: an interval label's span, an on-tick label's day. Labels coarser than
            // the data's buckets name every row up to the next label's start.
            let coarse = match (axis.cadence(), domain.unit) {
                (Some(cadence), Some(data)) => (cadence.visibility as u8) < (data as u8),
                _ => false,
            };
            let starts: Vec<f64> = placement.labels.iter().map(|label| label.span.0).collect();
            let fills = placement
                .labels
                .iter()
                .map(|label| {
                    domain
                        .label_rules
                        .as_ref()
                        .map(|rules| {
                            let next = starts.iter().copied().filter(|start| *start > label.span.0).fold(f64::INFINITY, f64::min);
                            rules.fill(context, label.text.split('\n').next().unwrap_or_default(), label.span.0, (next, coarse))
                        })
                        .transpose()
                        .map(|fill| fill.flatten().map(str::to_string))
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            XPlanned::Time(PlannedTime { grid: along.grid.clone(), stubs, stub_xs, edge_in, offset: x_parts.offset, labels: x_parts.labels.clone(), fills, placement, ticks, caption: time_caption(context, domain, x_parts.title_text.as_deref(), env.x_inset.filter(|_| points || matches!(plot.layers().first().map(|layer| &layer.mark), Some(Mark::Points { .. }))).map(|inset| (inset.left, at.width)), (spans_buckets, matches!(plot.layers().first().map(|layer| &layer.mark), Some(Mark::Lines(_) | Mark::Areas(_)))))?, title: x_parts.title.clone(), title_cut: x_parts.title_cut.clone(), title_field: if horizontal { "y_label" } else { "x_label" }, above: x_parts.edge == Edge::Top, rows_down: matches!(plot.layers().first().map(|layer| &layer.mark), Some(Mark::Lines(_) | Mark::Areas(_))), unpainted: x_parts.labels_hidden || x_parts.labels_unpainted })
        }
    };
    let mut name_cap_top = None;
    let y_clear = y_clearance(plot, &y_axis, &bars::value_label_inks(plot, panel.map_or(0, |panel| panel.index), at, cell, env.book)?, at.height)?;
    let mut y = planned(place_y(plot, &y_axis, at, panel, y_clear)?, &y_parts, y_scale, &beside, "Y", y_parts.angle)?;
    if let (YAxis::Band(_), ScaleKind::Band(domain)) = (&y_axis, &y_scale.kind) {
        if plot.mark_style().bars.as_ref().is_some_and(|bars| bars.names_above) {
            let font = y_parts.labels.font();
            let (names, advance, cut) = (y_parts.band_texts(context, "y", domain.text())?, |text: &str| env.book.run(text, &font).map(|run| run.advance).map_err(diag::err_internal), |text: &str, width: f64| measure::fit::truncate(text, width, |t| env.book.run(t, &font).map(|run| run.advance)).map_err(diag::err_internal));
            let (rungs, fulls) = bars::name_rungs(plot, at, &names, font.size, (&advance, &cut))?;
            let cap_em = env.book.cap_height_em(font.family).map_err(diag::err_internal)?;
            name_cap_top = bars::first_name_cap_top(&rungs, font.size, cap_em);
            y.placement.rungs = rungs;
            y.names = Some(fulls);
        }
    }
    if let YAxis::Band(band) = &y_axis {
        // A name wider than the label limit is painted with its rows as one text, a cut one
        // carrying its full name on hover; under `labels_above` it is one row.
        if !band.wrapped.is_empty() || one_line.is_some() {
            let band = band.at(at.height);
            y.names = Some((0..band.shown.len()).map(|slot| Some(&band.shown[slot]).filter(|name| band.axis.drawn_text(slot).replace(LINE_SEP, " ") != **name).cloned()).collect());
        }
    }
    // A share's scale is the value axis's own; a layer's second axis keeps every number.
    if xray_of(plot).is_some_and(|style| style.on_hover && style.ends_at_rest) {
        if !horizontal {
            y.ends_at_rest = true;
        } else if let XPlanned::Value(planned) = &mut x {
            planned.ends_at_rest = true;
        }
    }
    // The stubs stand off the plot as far as the labels do. A plot not in a panel with nothing to stand off has none, which
    // is what lets its horizontal rules join the stubs.
    let stand_off = Some(y_stand_off(plot, &y_axis, at, panel)?).filter(|off| panel.is_some() || *off != 0.0);
    // Labels above their gridlines paint no tick marks, though the tick length stays reserved in the gutter.
    let y_ticks = y.ticks.take().filter(|_| !y_parts.labels_above).map(|ticks| (ticks, y_parts.edge, stand_off));
    let mut layer_ys = layer_axes.iter().zip(&layer_parts).zip(plot.y()[own..].iter().zip(&styles.y[own..])).map(|((axis, parts), (scale, style))| planned(axis.place(context, at)?, parts, scale, style, "Y", parts.angle)).collect::<Result<Vec<_>, _>>()?;
    let axes = {
        use crate::plot::value_axis::AxisRole;
        let x_record = match (&x_axis, &x) {
            (XAxis::Value(axis), XPlanned::Value(planned)) => Some(axis.record(AxisRole::X, at.width, &planned.placement)),
            _ => None,
        };
        let y_record = match &y_axis {
            YAxis::Value(axis) => Some(axis.record(AxisRole::Y, at.height, &y.placement)),
            YAxis::Band(_) => None,
        };
        let layers = layer_axes.iter().zip(&layer_ys).enumerate().map(|(at_layer, (axis, planned))| axis.record(AxisRole::Layer(at_layer), at.height, &planned.placement));
        x_record.into_iter().chain(y_record).chain(layers).collect()
    };
    let layer_ticks = layer_ys.iter_mut().zip(&layer_parts).map(|(layer, parts)| layer.ticks.take().filter(|_| !parts.labels_above).map(|ticks| (ticks, parts.edge))).collect();
    let y_origins = std::iter::once(y_parts.edge).chain(layer_parts.iter().map(|parts| parts.edge)).map(|edge| y_baseline(edge, at.width, stand_off.unwrap_or(0.0))).collect::<Result<Vec<_>, _>>()?;
    let gutter = layer_ys.iter().fold(y.placement.gutter, |gutter, layer| widest(gutter, layer.placement.gutter));
    let x_below = {
        let labels = label_reach(bars::value_label_inks(plot, panel.map_or(0, |panel| panel.index), at, cell, env.book)?.iter().map(|(_, ink)| ink), at);
        x_axis.legend_gutter(plot, at, x_parts.offset, x_clearance(plot, &x_axis, labels)).map(|x| x_ink_bottom(x, labels))
    };
    let rail_labels = match &row_rail {
        Some(rail) => rail.labels(((plot_box.x, plot_box.y), at), axes_plain(&y_axis, &x_axis, at)?, columns.as_ref().map_or(0.0, BlockPlan::header_reach), env.book)?,
        None => Vec::new(),
    };
    // The chart's own ink past the plot, which annotation text clears; a rail's concat does not read it.
    let ink = match annotated {
        Some(_) => {
            let rules = if text_clears_rules(plot) { Insets::ZERO } else { Rules::of(plot, at)?.ink(at) };
            annotation::Reach::of(ink_with(&y_axis, &x_axis, at, None, None, rules)?)
        }
        None => annotation::Reach::default(),
    };
    // A side legend stands beyond the annotation text (`legendParams`' `xBounds` takes `text_x2`).
    let (text_right, text_top) = match annotated {
        Some(canvas) if text_placed_by_plot(plot) => {
            let (_, text_x2, text_top) = annotation::text_reach(plot, 0, at, ink, (env.book, env.chart_id, canvas))?;
            (text_x2 - at.width, text_top)
        }
        Some(canvas) => match labeled {
            Some(metrics) => (0.0, lines::annotation_ink(plot, panel.map_or(0, |panel| panel.index), metrics, at, ink, (env.book, env.chart_id, canvas))?.1),
            None => (0.0, 0.0),
        },
        None => (0.0, 0.0),
    };
    let left_strip = legend_side == Some(board_model::style::legend::LegendEdge::Left);
    let beside = legend_axes(plot, if left_strip { line_metrics.or(labeled) } else { line_metrics }, gutter, at, left_strip)?;
    let strip_right = padded.as_ref().filter(|_| strip.is_some()).map_or(0.0, |padded| padded.strip_right);
    // As in the fit, a horizontal bar's outline past the domain's end clears a right legend too.
    let standoff = if legend_side == Some(board_model::style::legend::LegendEdge::Right) { env.legend_standoff } else { 0.0 };
    let beside = Insets { right: beside.right.max(text_right).max(strip_right).max(bars::across_reach(plot, at)?.1) + standoff, ..beside };
    let legend = legend
        .map(|legend| {
            let marks_top = bars::top_reach(plot, at, cell)?.max(layer_ink(plot, at, line_metrics.map_or(at.width, |metrics| metrics.basis), true)?.top).max(x_axis.gutter(context, at, x_parts.offset, 0.0)?.top).max(text_top).max(y.placement.flat_title_top());
            let x_bottom = x_below.clone()?;
            let legend = legend.at_plot(context, at, beside, (marks_top, x_bottom), env.book)?;
            let origin = legend.origin(env.chart_id, at, beside, marks_top, x_bottom)?;
            Ok::<_, Diagnostic>((origin, legend))
        })
        .transpose()?
        // A top legend stands above a strip that floats over the plot.
        .map(|(origin, legend)| {
            let above_strip = padded.as_ref().filter(|_| strip.as_ref().is_some_and(|strip| !strip.hidden() && strip.floats_above())).map_or(0.0, |padded| padded.strip_top);
            let below_strip = padded.as_ref().filter(|_| strip.as_ref().is_some_and(|strip| !strip.hidden() && !strip.floats_above())).map_or(0.0, |padded| padded.strip_below_axes);
            let shifted = match legend_side {
                Some(board_model::style::legend::LegendEdge::Top) => origin.1 - above_strip,
                Some(board_model::style::legend::LegendEdge::Bottom) => origin.1 + below_strip,
                _ => origin.1,
            };
            (legend, (origin.0, shifted))
        });
    // Only a scatter's point axis warns: a bar's band axis and a nominal-x line keep the
    // tilt of crowded labels and draw their collision unremarked.
    let mut warnings = match (&x_axis, &x_scale.kind) {
        (XAxis::Band(band), ScaleKind::Point { field, .. }) if points => band.axis.collision(env.chart_id, field).into_iter().collect(),
        // A line's, area's or scatter's time axis warns when the skip and tilt ladder ran out; a bar's keeps its collision unremarked.
        (XAxis::Time(axis), ScaleKind::Time(domain)) if !matches!(plot.layers().first().map(|layer| &layer.mark), Some(Mark::Bars)) => axis.collision(env.chart_id, &domain.field).into_iter().collect(),
        _ => Vec::new(),
    };
    // A facet's panels do not carry their plan's warnings to the report, and every panel's axis is the one chart's: the first says it once.
    if let Some(at) = panel {
        if at.index == 0 {
            warnings.iter().filter(|warning| warning.code == diagnostic::codes::WARN_AXIS_LABEL_COLLISION.id).cloned().for_each(diagnostic::warn);
        }
    }
    warnings.extend(title_warning);
    warnings.extend(x_title_warning);
    // A facet's panels carry no plan warnings to the report, so a panel's cut points warn through the sink, which holds a finding once.
    if panel.is_some() {
        cut_warnings.iter().cloned().for_each(diagnostic::warn);
    } else {
        warnings.extend(cut_warnings.iter().cloned());
    }
    if panel.is_none() {
        let axes = std::iter::once(&y).chain(layer_ys.iter()).chain(match &x {
            XPlanned::Value(x) => Some(x),
            XPlanned::Time(_) => None,
        });
        warnings.extend(crate::axis_unit::mismatches(env.chart_id, chart.title.as_deref(), chart.subtitle.as_deref(), axes.filter_map(Planned::painted_labels)));
    }
    // The histogram resolver never consults the width tier, so a histogram neither folds nor warns.
    if panel.is_none() && !histogram {
        warnings.extend(crate::plot::legend::width_fallback(plot, cell.width, env.chart_id));
    }
    warnings.extend(columns.as_ref().and_then(|columns| columns.share_warning(env.chart_id, plot_box.width)));
    let rail = match (&rail, concat) {
        (Some(rail), Some(concat)) => {
            let ScaleKind::Linear(axis) = &y_scale.kind else { return Err(diag::err_internal("an endpoint rail over a y scale that is not linear")) };
            let drawn = || plot.layers().iter().flat_map(|layer| layer.panels.iter().flatten()).filter(|datum| datum.defined).map(|datum| datum.y1);
            let data = (drawn().fold(f64::INFINITY, f64::min), drawn().fold(f64::NEG_INFINITY, f64::max));
            let authored = axis.domain.authored.map(|authored| if authored.reversed { (authored.extent.hi(), authored.extent.lo()) } else { (authored.extent.lo(), authored.extent.hi()) });
            let bounds = plot.naming().rail.as_ref().and_then(|rail| rail.cascade).unwrap_or_else(|| rail::cascade_bounds(authored, data));
            // What the card leaves below the plot inside its padding.
            let room_below = cell.height - padding.bottom - (plot_box.y + plot_box.height);
            // The rail's placement warns through the sink; the plan carries those findings to the report with its own.
            let tear = LineTear::of(plot, panel.map_or(0, |at| at.index));
            let (group, rail_warnings) = diagnostic::collect(|| rail.group(env.chart_id, (&axis.domain, tear), at.height, bounds, room_below, &[], env.book));
            let (group, folded, crowded) = group?;
            warnings.extend(rail_warnings.iter().cloned());
            let stack = RailStack { chart_id: env.chart_id.to_string(), width: cell.width, domain: axis.domain.clone(), tear, height: at.height, bounds, room_below, warnings: rail_warnings };
            Some(RailPlanned { group, folded, crowded, offset: concat.rail_x_rel, pane_w: rail.pane_w, canvas_w: concat.canvas_w, face: rail.type_of(), stack })
        }
        _ => None,
    };
    let heading_at = match &padded {
        Some(padded) => (padding.left + padded.title_shift.0, padding.top + padded.title_shift.1),
        None => (padding.left, padding.top - lift),
    };
    let (size, block, strip, columns) = match padded {
        Some(padded) => {
            let (dx, dy) = padded.title_shift;
            let block = match (padded.title, heading) {
                (Some(title), Some(h)) => {
                    let nodes = title.nodes((padding.left + dx, padding.top + dy), h.title);
                    Some((title, nodes))
                }
                _ => None,
            };
            if horizontal { (padded.canvas, block, Vec::new(), padded.nodes) } else { (padded.canvas, block, padded.nodes, Vec::new()) }
        }
        None => (cell, block, Vec::new(), Vec::new()),
    };
    // The chart's own ink past the plot, which annotation text clears; a rail's concat does not read it.
    let ink = match annotated {
        Some(_) => {
            let rules = if text_clears_rules(plot) { Insets::ZERO } else { Rules::of(plot, at)?.ink(at) };
            annotation::Reach::of(ink_with(&y_axis, &x_axis, at, None, None, rules)?)
        }
        None => annotation::Reach::default(),
    };
    let clear = match legend.as_ref() {
        Some((legends, origin)) => {
            let titles: &[Node] = block.as_ref().map_or(&[], |(_, nodes)| nodes);
            let inset = Inset::below_titles(titles, padding.top, size.width - padding.right, size.height - padding.bottom);
            if legends.ahead_of_plot() || legends.after_plot() {
                legends.clear((plot_box.x + origin.0, plot_box.y + origin.1), inset, env.book)?
            } else {
                // A legend drawn in the plot's group carries its control in the group's coordinates, after its own nodes.
                let inset = Inset { top: inset.top - plot_box.y, right: inset.right - plot_box.x, bottom: inset.bottom - plot_box.y };
                legends.clear(*origin, inset, env.book)?
            }
        }
        None => None,
    };
    let spacing = if crate::spacing::recording() { chart_spacing(&plot_box, horizontal, (&x_parts, &y_parts), (&x, &y), block.as_ref().map(|(title, _)| (title, heading_at, size.width - padding.left - padding.right)), legend.as_ref().filter(|(legends, _)| !legends.floats()).map(|(legends, origin)| legends.spacing((plot_box.x + origin.0, plot_box.y + origin.1)))) } else { Vec::new() };
    // The x-ray's scale stands on the value axis's rungs, thinned where the axis prints none and spelled as that axis
    // spells its own.
    // A scale of numbers only: a time axis or a measure of dates reads its own labels.
    let planned = xray_of(plot).and_then(|style| match (horizontal, silent_rungs, &x) {
        (true, Some(silent), _) => Some((style, x_final, (silent, style.lines))),
        (true, None, XPlanned::Value(planned)) => Some((style, x_final, planned.xray_scale(style.lines))),
        (true, None, XPlanned::Time(_)) => None,
        (false, ..) => Some((style, y_scale, y.xray_scale(style.lines))),
    });
    let xray_numbers = planned.as_ref().is_some_and(|(.., (_, most))| *most != usize::MAX);
    let xray_rungs = match planned {
        Some((_, scale, (rungs, most))) => match &scale.kind {
            ScaleKind::Linear(axis) if !matches!(axis.domain.ladder, bound::Ladder::Dates { .. }) => {
                // Thinned before spelling, so what the ladder writes once lands on a rung the scale draws.
                let rungs: Vec<_> = xray::thinned(&rungs, |rung| rung.value, most).into_iter().cloned().collect();
                let values: Vec<f64> = rungs.iter().map(|rung| rung.value).collect();
                let texts = bind::families::cartesian::axis_text(context, axis, &values, &values)?;
                Some(rungs.into_iter().zip(texts).map(|(rung, text)| crate::plot::value_axis::PlacedRung { text, ..rung }).collect())
            }
            _ => None,
        },
        None => None,
    };
    Ok(PlotPlan { keyed: None, content_left: padding.left, size, reach: (0.0, 0.0), xray_rungs, xray_numbers, name_cap_top, centering, column_judged: bars::capped_columns(plot).and(natural_w).map(|natural| (plot_box.height, natural)), strip, columns, background: marks_background(frame), databox: frame.plot_fill.clone(), tear: LineTear::of(plot, panel.map_or(0, |at| at.index)), clear, canvas: canvas_hex(frame), chart_id: env.chart_id.to_string(), heading: block, faceted: panel.is_some(), plot: plot_box, ink, x, y, layer_ys, axes, y_ticks, legend, rail, rail_labels, without_rail, names_above: above, horizontal, legend_side, rises, warnings, layer_ticks, y_origins, spacing, x_pad: env.x_inset, x_spill: env.x_spill })
}

/// The chart's canvas color as a hex string: the paint a bar's outline knocks out of the grid.
pub(crate) fn canvas_hex(frame: &bound::Frame) -> String {
    dbt_charts_color::rgb01_to_hex(frame.canvas.0, frame.canvas.1, frame.canvas.2)
}

/// The databox: the plot rectangle in plot-local coordinates, filled with `style.charts.plot.background`.
pub(crate) fn databox_rect(fill: &str, width: f64, height: f64) -> Node {
    Node::rect(Role::Chrome, (0.0, 0.0, width, height), Attrs::new().set("fill", fill))
}

/// What the chart's marks root paints behind everything (`frame.card`, the card fill):
/// `transparent` where the chart has no card of its own, else the fill's hex. A translucent fill is
/// the chart's own `style.background` (bind refuses a scope's), which paints as
/// authored, with no `fill-opacity` split.
pub(crate) fn marks_background(frame: &bound::Frame) -> String {
    let (r, g, b, a) = frame.card.rgba;
    match a {
        0.0 => "transparent".to_string(),
        1.0 => dbt_charts_color::rgb01_to_hex(r, g, b),
        _ => frame.card.text.clone(),
    }
}

/// The chart's title resolved against its heading (present exactly when the chart has a title or a
/// subtitle, which with no title is the block's only row): the fitted block and its nodes at the
/// card's padded top left `(left, top)`, `None` when the text is blank. `width` is the card's outer width, which picks the title's face, and the line may take what
/// `right` padding and `left` leave of it.
pub(crate) fn heading_block((title, subtitle): (Option<&str>, Option<&str>), heading: Option<&Heading>, width: f64, (left, top): (f64, f64), right: f64, book: &FontBook) -> Result<Option<(ChartTitle, Vec<Node>)>, Diagnostic> {
    let (Some(title), Some(h)) = (heading_title((title, subtitle), heading, width - left - right, book)?, heading) else {
        return Ok(None);
    };
    let nodes = title.nodes((left, top), h.title);
    Ok(Some((title, nodes)))
}

/// The chart's title block in the tier of the heading's `tier` width, wrapped at `avail_w`.
pub(crate) fn heading_title((title, subtitle): (Option<&str>, Option<&str>), heading: Option<&Heading>, avail_w: f64, book: &FontBook) -> Result<Option<ChartTitle>, Diagnostic> {
    if (title.is_some() || subtitle.is_some() || heading.is_some_and(|h| h.cut.is_some())) != heading.is_some() {
        return Err(diag::err_internal("a chart's heading is resolved exactly when the chart has a title, a subtitle or a cut marker"));
    }
    let Some(h) = heading else { return Ok(None) };
    chart_title(h.chart_id, title.unwrap_or_default(), subtitle, h.cut, h.style, h.title, h.tier, avail_w, book)
}

fn anchor(align: Align) -> &'static str {
    match align {
        Align::Left => "start",
        Align::Center => "middle",
        Align::Right => "end",
    }
}

/// A grid of `line`s crossing the plot `extent` px, one at each of `positions` along the other axis.
/// A vertical gridline under a `tear` stops on the paper at its own x instead of poking through it.
fn grid(line: &Line, vertical: bool, extent: f64, positions: impl Iterator<Item = f64>, tear: Option<&Tear>) -> Result<Node, Diagnostic> {
    Ok(grid_group(gridlines(line, vertical, extent, positions, tear, true, (0.0, 0.0))?))
}

/// [`grid`] of horizontal rules that run `out` px past the plot's left and right edges.
/// A rule under a `tear` stops on the paper at its own y.
fn grid_out(line: &Line, extent: f64, positions: impl Iterator<Item = f64>, out: (f64, f64), tear: Option<&Tear>) -> Result<Node, Diagnostic> {
    Ok(grid_group(gridlines(line, false, extent, positions, tear, true, out)?))
}

/// How far a value axis's gridlines run out past the plot's left and right edges: labels above their gridlines have the rules run under
/// them to the gutter's outer edge (`reach_label_edges`), the labels' own outer ink.
fn runs_out(axis: &Planned, width: f64) -> (f64, f64) {
    if !axis.labels_above {
        return (0.0, 0.0);
    }
    let rungs = &axis.placement.rungs;
    let (mut left, mut right) = (rungs.iter().map(|rung| rung.ink.x1).fold(0.0_f64, f64::min), rungs.iter().map(|rung| rung.ink.x2).fold(width, f64::max));
    // The mirror ghost's labels, on the other edge, run the rules out to their own outer edge too.
    if let Some(ghost) = &axis.placement.ghost {
        match ghost.x < 0.0 {
            true => left = left.min(ghost.x),
            false => right = right.max(ghost.x),
        }
    }
    (-left, right - width)
}

/// The lines of a grid, each stamped with its opacity (`opacity: 1` too) or, unstamped, only where it dims.
fn gridlines(line: &Line, vertical: bool, extent: f64, positions: impl Iterator<Item = f64>, tear: Option<&Tear>, stamped: bool, (out_left, out_right): (f64, f64)) -> Result<Vec<Node>, Diagnostic> {
    Ok(positions
        .map(|position| {
            let mut attrs = Attrs::new().set("stroke", line.color.as_str()).num("stroke-width", line.width);
            if let Some(dash) = &line.dash {
                attrs = attrs.set("stroke-dasharray", crate::dash::svg_value(dash, false));
            }
            if stamped || line.opacity != 1.0 {
                attrs = attrs.num("opacity", line.opacity);
            }
            let at = snap(position);
            if vertical {
                let (from, to) = tear.and_then(|tear| tear.crossing(at)).unwrap_or((CRISP, extent + CRISP));
                crate::dash::line(Role::Grid, (at, from), (at, to), attrs)
            } else {
                let span = (CRISP - out_left, extent + CRISP + out_right);
                let (from, to) = tear.and_then(|tear| tear.clip(at, span)).unwrap_or(span);
                crate::dash::line(Role::Grid, (from, at), (to, at), attrs)
            }
        })
        .collect())
}

/// A time axis' tick marks and labels, a text per row (the year under a month stands a row below).
/// `height` is the plot's, which the marks and labels hang below, and `floor` the y the tick stubs start from.
fn time_axis_group(book: &FontBook, planned: &PlannedTime, (height, floor): (f64, f64), rules: &Rules, stubbed: bool, faceted: bool) -> Result<Node, Diagnostic> {
    let size = planned.labels.size;
    let mut items = Vec::new();
    if let Some(stubs) = planned.stubs.as_ref().filter(|_| stubbed) {
        let end = stub_end(height, planned.offset, planned.above, stubs);
        // A top axis's stubs rise from the plot's top edge, where a zero rule would have to stand to color them.
        let from = if planned.above { (0.0, 0.0) } else { (floor, height) };
        items.extend(tick_stubs(planned.stub_xs.as_ref().unwrap_or(&planned.ticks).iter().copied(), stubs, rules, from, end));
    }
    // The overlap rule hides a label's text only; its tick stays.
    for (label, fill) in planned.placement.labels.iter().zip(&planned.fills).filter(|(label, _)| label.visible && !planned.unpainted) {
        let ink = fill.as_ref().map_or_else(|| planned.labels.clone(), |color| Ink { color: color.clone(), ..planned.labels.clone() });
        let attrs = ink.attrs(Some(anchor(label.align)));
        let y = height + planned.offset + label.y;
        // Over a top axis a point plot's block stands on its last row's baseline, the first row above it (`scatter_axis.rs`, `XEdge::Top`).
        let rows: Vec<&str> = label.text.split('\n').collect();
        let first = if planned.above {
            vega_baseline(-(planned.offset + label.y), Baseline::Bottom, size) + CRISP - if planned.rows_down { 0.0 } else { (rows.len() - 1) as f64 * crate::text::line_height(size) }
        } else {
            vega_baseline(y, label.baseline, size) + CRISP
        };
        // A point plot's turned two-row label is one text, its second row a tspan (`scatter_axis.rs`); a line's rows are texts of their own.
        if label.angle != 0.0 && !planned.rows_down && !planned.above {
            let block = crate::text::lines_label_node(book, Role::Label, (0.0, 0.0), attrs.clone(), &label.text.split('\n').map(str::to_string).collect::<Vec<_>>(), None, 0.0, crate::text::line_height(size)).map_err(diag::err_internal)?;
            items.push(block.translate(label.x + CRISP, y + CRISP).with_transform(Transform::Rotate { deg: label.angle, about: None }).translate(0.0, vega_baseline(0.0, label.baseline, size)));
            continue;
        }
        for (row, text) in rows.into_iter().enumerate() {
            let row_gap = row as f64 * crate::text::line_height(size);
            if label.angle == 0.0 {
                let at = (label.x + CRISP, first + row_gap);
                items.push(crate::text::lines_label_node(book, Role::Label, at, attrs.clone(), &[text.to_string()], None, at.0, crate::text::line_height(size)).map_err(diag::err_internal)?);
            } else {
                // A turned label is anchored at the origin: moved to its anchor, turned, then dropped by its baseline's shift.
                items.push(
                    crate::text::lines_label_node(book, Role::Label, (0.0, 0.0), attrs.clone(), &[text.to_string()], None, 0.0, crate::text::line_height(size)).map_err(diag::err_internal)?
                        .translate(label.x + CRISP, y + CRISP)
                        .with_transform(Transform::Rotate { deg: label.angle, about: None })
                        .translate(0.0, vega_baseline(0.0, label.baseline, size) + row_gap),
                );
            }
        }
    }
    if let (Some(title), Some(ink)) = (&planned.placement.title, &planned.title) {
        let y = if title.turn.is_some() { title.y } else { vega_baseline(title.y, title.baseline, ink.size) };
        let at = (title.x + CRISP, y + CRISP);
        let runs = crate::chrome::axis_title::title_runs(&title.text, ink.size, at.0, planned.title_cut.as_deref());
        let text = crate::text::node(book, Role::Axis, at, ink.attrs(Some("middle")), runs).map_err(diag::err_internal)?;
        items.push(Node::group(Role::Axis, axis_title_attrs((!faceted).then_some(planned.title_field)), vec![text]));
    }
    Ok(axis_frame("x-axis", &planned.caption, (CRISP, x_baseline(height, planned.offset, planned.above)), items))
}

/// The x axis's tick marks: a stub at each of `stops` (an x position before its snap) from the plot's
/// bottom edge to `end`, in the themed stroke, or in the stroke of a zero rule standing on that edge
/// (`x_tick_marks`, `common.rs`); the stub at a vertical rule's value is that rule continued.
fn tick_stubs(stops: impl Iterator<Item = f64>, ticks: &Ticks, rules: &Rules, (start, plot_height): (f64, f64), end: f64) -> Vec<Node> {
    let floor = rules.floor_color(plot_height).unwrap_or(ticks.line.color.as_str());
    stops
        .map(|stop| {
            let snapped = snap(stop);
            let (at, color, width) = rules.tick_look(snapped).unwrap_or((snapped, floor, ticks.line.width));
            Node::line(Role::Axis, (at, start), (at, end), Attrs::new().set("stroke", color).num("stroke-width", width))
        })
        .collect()
}

/// The y an x axis' frame opens on, the axis baseline the hover runtime reads: `offset` (`ticks.offset`) under the plot's bottom
/// edge `height`, or over the top edge for an axis `above` the plot.
pub(crate) fn x_baseline(height: f64, offset: f64, above: bool) -> f64 {
    if above { -offset + CRISP } else { height + offset + CRISP }
}

/// Where an x tick stub ends: its length away from the baseline. The one law of both x axes' stubs.
fn stub_end(height: f64, offset: f64, above: bool, ticks: &Ticks) -> f64 {
    x_baseline(height, offset, above) + if above { -ticks.length } else { ticks.length }
}

/// The x a y axis' frame opens on, the axis baseline the hover runtime reads: the plot edge the axis stands on, `stand_off` px
/// off the right one.
pub(crate) fn y_baseline(edge: Edge, width: f64, stand_off: f64) -> Result<f64, Diagnostic> {
    match edge {
        Edge::Left => Ok(CRISP),
        Edge::Right => Ok(width + stand_off + CRISP),
        Edge::Top | Edge::Bottom => Err(diag::err_internal("a y axis stands on the left or right edge")),
    }
}

/// A value label of `planned` anchored at `at` in plot coordinates.
fn label_node(book: &FontBook, planned: &Planned, ink: Option<&str>, (x, y): (f64, f64), align: Align, baseline: Baseline, (text, gap): (&str, f64), hidden: bool, full: Option<&str>) -> Result<Vec<Node>, Diagnostic> {
    let size = planned.labels.font().size;
    let attrs = match ink {
        Some(color) => Ink { color: color.to_string(), ..planned.labels.clone() }.attrs(Some(anchor(align))),
        None => planned.labels.attrs(Some(anchor(align))),
    }
    .set_if(hidden, "opacity", "0");
    // A turned label is anchored at the origin: moved to its anchor, turned, then dropped by its baseline's shift.
    let x = if planned.exact_x { x } else { x + CRISP };
    if planned.angle != 0.0 {
        // A dated label's second row rides the turned block as a tspan under the first (Vega turns the two-row text as one).
        let block = crate::text::lines_label_node(book, Role::Label, (0.0, 0.0), attrs, &[text.to_string()], None, 0.0, crate::text::line_height(size)).map_err(diag::err_internal)?;
        return Ok(vec![block
            .translate(x, y + CRISP)
            .with_transform(Transform::Rotate { deg: planned.angle, about: None })
            .translate(0.0, vega_baseline(0.0, baseline, size))]);
    }
    // A category's name wraps onto rows of one text, centered on its band by their ink (`horizontal.rs`: `cat_paint`).
    if planned.names.is_some() {
        let rows = crate::text::line_count(text);
        let y = if rows == 1 || planned.rows_down { vega_baseline(y, baseline, size) } else { y + CAP_HEIGHT_EM * size / 2.0 - crate::text::line_height(size) * (rows - 1) as f64 / 2.0 } + CRISP;
        return Ok(vec![crate::text::lines_label_node(book, Role::Label, (x, y), attrs, &[text.to_string()], full, x, crate::text::line_height(size)).map_err(diag::err_internal)?]);
    }
    if gap > 0.0 {
        return Ok(vec![crate::text::gapped(book, Role::Label, (x, vega_baseline(y, baseline, size) + CRISP), attrs, text, gap).map_err(diag::err_internal)?]);
    }
    // A dated band's label names its year on a second row: each row paints as a text of its own, a
    // row height below the one before (`BandXAxis::paint`: `rows_at`).
    // Over a top axis the last row stands on the anchor and the first is stacked above it (`rows_at`, `XEdge::Top`).
    let rows: Vec<&str> = text.split(LINE_SEP).collect();
    let last = rows.len() - 1;
    if planned.expr_lines {
        let first = if planned.above { -(last as f64) } else { 0.0 };
        let at = (x, vega_baseline(y, baseline, size) + CRISP + first * crate::text::line_height(size));
        return Ok(vec![crate::text::lines_label_node(book, Role::Label, at, attrs, &[text.to_string()], None, x, crate::text::line_height(size)).map_err(diag::err_internal)?
        ]);
    }
    rows.into_iter()
        .enumerate()
        .map(|(row, text)| {
            let steps = if planned.above { row as f64 - last as f64 } else { row as f64 };
            crate::text::plain(book, Role::Label, (x, vega_baseline(y, baseline, size) + CRISP + steps * crate::text::line_height(size)), attrs.clone(), text).map_err(diag::err_internal)
        })
        .collect()
}

/// A line or area plot's y tick marks: a stub per rung at its gridline's row, `ticks.length` off the plot edge
/// the axis stands on, the stub at a horizontal rule's value that rule continued (`line/layout.rs`: the y tick
/// marks, `y_tick_eff`). With the edge they start from, which the horizontal rules join. A tick of no length
/// draws nothing and joins nothing. A mirror axis's ghost draws its own stubs through this, on the opposite edge.
fn y_stubs(planned: &Planned, ticks: &Ticks, edge: Edge, plot: Size, rules: Option<&Rules>, stand_off: Option<f64>) -> Result<Option<(Vec<Node>, f64)>, Diagnostic> {
    if ticks.length <= 0.0 {
        return Ok(None);
    }
    let at = y_baseline(edge, plot.width, stand_off.unwrap_or(0.0))?;
    let outward = if edge == Edge::Left { -1.0 } else { 1.0 };
    let rows = planned.placement.rungs.iter().map(|rung| snap(rung.y));
    let thresholds = rules.filter(|_| stand_off.is_none()).map_or_else(Vec::new, Rules::horizontal_thresholds);
    Ok(Some((value_stubs((&ticks.line.color, ticks.line.width), rows, at, outward, ticks.length, &thresholds), at)))
}

/// The mirror axis a y axis asks for: its labels repeated on the plot's other edge, in a group of its own
/// that carries no title, on the edge the primary does not stand on.
/// The primary's tick marks carry over to it, on the opposite edge (`mirror_axis.py` overrides only `orient`,
/// `grid` and `title`).
fn ghost_group(book: &FontBook, planned: &Planned, plot: Size, rises: bool, ticks: Option<(&Ticks, Edge)>, rules: &Rules) -> Result<Option<Node>, Diagnostic> {
    let (Some(ghost), Some(caption)) = (&planned.placement.ghost, &planned.mirror_caption) else { return Ok(None) };
    let opposite = |edge| if edge == Edge::Left { Edge::Right } else { Edge::Left };
    let stubs = ticks.map(|(ticks, edge)| y_stubs(planned, ticks, opposite(edge), plot, Some(rules), None)).transpose()?.flatten().map(|(nodes, _)| nodes).unwrap_or_default();
    let mut items = stubs;
    for label in ghost.labels.iter().filter(|label| !label.text.is_empty()) {
        {
            // The ghost is the primary's own config on the far edge, so a label stands on the baseline its rung does.
            let baseline = crate::plot::value_axis::risen_baseline(ghost.baseline, label.y, rises, plot.height);
            let y = if planned.labels_above && planned.above_snaps {
                // The ghost's labels lift past a threshold rule at their tick as the primary's do.
                let grid_width = planned.grid.as_ref().map_or(0.0, |line| line.width);
                let thresholds = if planned.above_lifts { rules.horizontal_thresholds() } else { Vec::new() };
                let tick = snap(label.y);
                let lift = crate::chrome::axis_ticks::above_label_y(&thresholds, tick, grid_width, planned.labels.size) - crate::chrome::axis_ticks::above_label_y(&[], tick, grid_width, planned.labels.size);
                d3rs::js_math::js_round(label.y) + lift
            } else {
                label.y
            };
            items.extend(planned.label_at_rest(label.value, label_node(book, planned, None, (ghost.x + label.dx, y), ghost.align, baseline, (label.text.as_str(), label.gap), false, None)?));
        }
    }
    let origin = if ghost.align == Align::Left { plot.width + CRISP } else { CRISP };
    Ok(Some(axis_frame("y-axis", caption, (origin, 0.0), items)))
}

/// `plot_height` is the plot's height and `floor` the y an x axis's tick stubs start from: the plot's own floor,
/// which a facet's shared footer, hung below its cell's ink, may stand under; `rises` is a y axis whose label on the plot's bottom edge rises off
/// its gridline because the x axis hangs below with its labels drawn (`YEdges::baseline`, `common.rs`: a
/// verdict of the chart's structure alone; a plot with the x axis on top or its labels hidden is refused, so
/// the verdict holds for every plot laid out here). A histogram's never rises.
pub(crate) fn axis_group(book: &FontBook, planned: &Planned, (key, origin): (&str, (f64, f64)), authored: Option<&str>, plot_height_floor: (f64, f64), rises: bool, rules: &Rules, marks: Vec<Node>, stubbed: bool) -> Result<Node, Diagnostic> {
    let items = axis_items(book, planned, authored, plot_height_floor, rises, rules, marks, stubbed)?;
    Ok(axis_frame(key, &planned.caption, origin, items))
}

/// [`axis_group`]'s children alone: what an axis Vega-Lite drops (a bare one) leaves standing.
pub(crate) fn axis_items(book: &FontBook, planned: &Planned, authored: Option<&str>, (plot_height, floor): (f64, f64), rises: bool, rules: &Rules, marks: Vec<Node>, stubbed: bool) -> Result<Vec<Node>, Diagnostic> {
    let mut items = marks;
    if let Some(ticks) = planned.ticks.as_ref().filter(|_| stubbed) {
        let end = stub_end(plot_height, planned.offset, planned.above, ticks);
        items.extend(tick_stubs(planned.tick_xs(), ticks, rules, (floor, plot_height), end));
    }
    for (at, rung) in planned.placement.rungs.iter().enumerate().filter(|_| !planned.unpainted) {
        let hidden = !rung.visible && !planned.paints_every_label;
        if planned.unpainted || (rung.text.is_empty() && !planned.prints_blank) || (hidden && planned.drops_overlapped) {
            continue;
        }
        if hidden && !planned.parity {
            return Err(Diagnostic::refused("a value axis label hidden by the overlap rule is not supported"));
        }
        let baseline = rung.drawn_baseline(rises, plot_height);
        let ink = planned.label_inks.get(at).and_then(Option::as_deref);
        // A label above its gridline stands on the pixel row its rule snaps to (`above_label_y` of `tick_round`).
        let y = if planned.labels_above {
            // A threshold rule painted at the tick lifts the label by its extra half-width (`above_label_y`).
            let grid_width = planned.grid.as_ref().map_or(0.0, |line| line.width);
            let tick = snap(rung.y);
            let thresholds = if planned.above_lifts { rules.horizontal_thresholds() } else { Vec::new() };
            let lift = crate::chrome::axis_ticks::above_label_y(&thresholds, tick, grid_width, planned.labels.size) - crate::chrome::axis_ticks::above_label_y(&[], tick, grid_width, planned.labels.size);
            if planned.above_snaps { d3rs::js_math::js_round(rung.y) + lift } else { rung.y }
        } else {
            rung.y
        };
        items.extend(planned.label_at_rest(rung.value, label_node(book, planned, ink, (rung.x + rung.dx, y), rung.align, baseline, (rung.text.as_str(), rung.gap), hidden, planned.names.as_ref().and_then(|names| names.get(at)).and_then(Option::as_deref))?));
    }
    if let (Some(title), Some(ink)) = (&planned.placement.title, &planned.title) {
        // A turned title is anchored on its own x and y, with no baseline shift.
        let y = if title.turn.is_some() { title.y } else { vega_baseline(title.y, title.baseline, ink.size) };
        let at = (title.x + CRISP, y + CRISP);
        let runs = crate::chrome::axis_title::title_runs(&title.text, ink.size, at.0, planned.title_cut.as_deref());
        let text = crate::text::node(book, Role::Axis, at, ink.attrs(Some("middle")), runs).map_err(diag::err_internal)?;
        let text = match title.turn {
            Some(deg) => text.with_transform(Transform::Rotate { deg, about: Some(at) }),
            None => text,
        };
        items.push(Node::group(Role::Axis, axis_title_attrs(authored), vec![text]));
    }
    Ok(items)
}

/// The x axis as one group on a plot `plot_height` tall, its tick stubs starting at `floor` (see [`axis_group`]): a value
/// axis or a time axis, whichever the plan placed.
pub(crate) fn x_axis_group(book: &FontBook, plan: &PlotPlan, floor: (f64, f64), rules: &Rules) -> Result<Option<Node>, Diagnostic> {
    // A torn floor is no floor to continue: its edge has no tick.
    let stubbed = !plan.tear.is_some_and(|tear| tear.on_bottom(floor.1));
    match &plan.x {
        XPlanned::Value(planned) if planned.silent => Ok(None),
        XPlanned::Value(planned) => axis_group(book, planned, ("x-axis", (CRISP, x_baseline(floor.0, planned.offset, planned.above))), (!plan.faceted).then_some(if plan.horizontal { "y_label" } else { "x_label" }), floor, false, rules, Vec::new(), stubbed).map(Some),
        XPlanned::Time(planned) => time_axis_group(book, planned, floor, rules, stubbed, plan.faceted).map(Some),
    }
}

/// A value x axis's mirror as a group of its own on the plot's opposite edge: the primary's tick stubs and its shown labels,
/// relabeled by the mirror's own format, with no title (`mirror_axis.py`).
pub(crate) fn x_mirror_group(book: &FontBook, plan: &PlotPlan, rules: &Rules) -> Result<Option<Node>, Diagnostic> {
    let XPlanned::Value(planned) = &plan.x else { return Ok(None) };
    let Some(caption) = &planned.mirror_caption else { return Ok(None) };
    let height = plan.plot.height;
    let stubs = planned.ticks.as_ref().map(|ticks| {
        if planned.above {
            tick_stubs(planned.tick_xs(), ticks, rules, (height, height), stub_end(height, 0.0, false, ticks))
        } else {
            tick_stubs(planned.tick_xs(), ticks, rules, (0.0, height), -ticks.length + CRISP)
        }
    });
    let mut items: Vec<Node> = stubs.into_iter().flatten().collect();
    for rung in planned.placement.mirror.iter().filter(|rung| !rung.text.is_empty()) {
        items.extend(planned.label_at_rest(rung.value, label_node(book, planned, None, (rung.x + rung.dx, rung.y), rung.align, rung.baseline, (rung.text.as_str(), rung.gap), false, None)?));
    }
    Ok(Some(axis_frame("x-axis", caption, (CRISP, x_baseline(height, 0.0, !planned.above)), items)))
}

/// Where the x axis's gridlines stand in the plot and how far below it they run (the axis's offset), or
/// `None` with no grid: a facet cell's ink counts them (`bboxFull` counts a cell's axis-grid child).
pub(crate) fn x_grid_reach(plan: &PlotPlan) -> Option<(Vec<f64>, f64)> {
    match &plan.x {
        XPlanned::Value(planned) => planned.grid.as_ref().map(|_| (planned.tick_xs().collect(), planned.offset)),
        XPlanned::Time(planned) => planned.grid.as_ref().map(|_| (planned.ticks.clone(), planned.offset)),
    }
}

/// [`plot_body`]'s children, the y axis group's index among them, the pattern `<defs>`, the series the in-plot names left to a key, and the
/// line palette's slots the marks drew with (by layer then series), which the legend's swatches read, and the endpoint rail as
/// the early series that joined it left it, and whether a value stands past the card's edge.
pub(crate) type PlotBody = (Vec<Node>, usize, Option<Node>, Vec<String>, Vec<Vec<usize>>, Option<Node>, bool);

/// The plot group's children in plot coordinates: the grids, `paint`'s marks, the rules and the axes, in
/// paint order, the x axis left out where `x_axis` is false (a facet panel's, which the
/// composer draws once below the grid). Also the index of the y axis group among them.
pub(crate) fn plot_body(
    book: &FontBook,
    plot: &bound::Plane,
    plan: &PlotPlan,
    panel: usize,
    paint: impl Fn(&bound::Plane, Size, Option<&mut OffChart>) -> Result<Painted, Diagnostic>,
    x_axis: bool,
    off: Option<&mut OffChart>,
) -> Result<PlotBody, Diagnostic> {
    let context = plot.context();
    // The plane a plan of names above the bars draws: the one bound for them, unless the caller already took it.
    let plot = match (plan.names_above, plot.names_above()) {
        (true, Some((_, above))) => above?,
        _ => plot,
    };
    let plot = if plan.without_rail { plot.without_rail()? } else { plot };
    let y_resolved = plot.y_at(context, plan.plot.height)?;
    let plot = y_resolved.as_ref().map_or(plot, |(resolved, _)| resolved);
    let at = plan.plot.size();
    let mut inner = Vec::new();
    let rung_positions = |planned: &Planned, vertical: bool| -> Vec<f64> {
        if vertical {
            planned.tick_xs().collect()
        } else {
            planned.placement.rungs.iter().map(|rung| rung.y).collect()
        }
    };
    // A torn bar's tear rests on the break, so the value rung there draws no gridline.
    let torn_break = plot.mark_style().bars.as_ref().and_then(|style| style.torn.as_ref()).map(|torn| torn.break_value);
    // A line's tear is the floor of its y axis: the rung it sits on gives way, and the x gridlines stop on its paper.
    let torn = match (plan.tear, plan.tear.and_then(|tear| plot.y().get(tear.scale())).map(|scale| &scale.kind)) {
        (Some(tear), Some(ScaleKind::Linear(value))) => tear.paper(&value.domain, at),
        _ => None,
    };
    // A scatter's x tears on request too, and where both axes tear each stops at the other's paper.
    let x_torn = tear::scatter_x(plot, at)?;
    let (torn, x_torn) = match (torn, x_torn) {
        (Some(y), Some(x)) => (Some(y.cut_by(&x)), Some(x.cut_by(&y))),
        both => both,
    };
    // A ranged bar's tear rests on its edge on either axis, and no gridline crosses its paper.
    let bar_torn = bar_tear(plot, at)?;
    let gridded = |planned: &Planned, vertical: bool| -> Vec<f64> {
        let kept = planned.placement.rungs.iter().filter(|rung| torn_break != Some(rung.value) && !bar_torn.as_ref().is_some_and(|tear| tear.replaces(rung.value, rung.y)) && if vertical { !x_torn.as_ref().is_some_and(|tear| tear.replaces(rung.value, planned.tick_at(rung.x))) } else { !torn.as_ref().is_some_and(|tear| tear.replaces(rung.value, rung.y)) });
        match (vertical, planned.boundaries.is_some()) {
            (true, true) => planned.tick_xs().collect(),
            (true, false) => kept.map(|rung| planned.tick_at(rung.x)).collect(),
            (false, _) => kept.map(|rung| rung.y).collect(),
        }
    };
    let last = (at.width - 1.0).floor();
    let x_grid = match &plan.x {
        XPlanned::Value(planned) => planned.grid.as_ref().map(|line| (line, gridded(planned, true))),
        XPlanned::Time(planned) => planned.grid.as_ref().map(|line| (line, planned.ticks.clone())),
    };
    let edge_in = matches!(&plan.x, XPlanned::Time(planned) if planned.grid.is_some() && planned.edge_in);
    if let Some((line, positions)) = x_grid {
        inner.push(grid(line, true, at.height, positions.into_iter(), torn.as_ref())?);
    }
    if let Some(line) = &plan.y.grid {
        // Only a labeled rung's rule runs out under its label; an unlabeled one (a log axis' minor
        // rule) stops at the plot edge.
        let out = runs_out(&plan.y, at.width);
        let mut rules = Vec::new();
        for rung in plan.y.placement.rungs.iter().filter(|rung| torn_break != Some(rung.value) && !bar_torn.as_ref().is_some_and(|tear| tear.replaces(rung.value, rung.y)) && !torn.as_ref().is_some_and(|tear| tear.replaces(rung.value, rung.y))) {
            let reach = if rung.visible && !rung.text.is_empty() { out } else { (0.0, 0.0) };
            let length = if edge_in && reach.1 == 0.0 { last } else { at.width };
            rules.extend(gridlines(line, false, length, std::iter::once(rung.y), x_torn.as_ref(), true, reach)?);
        }
        inner.push(grid_group(rules));
    }
    let tear_node = |torn: &Tear, ink: &Line| {
        let attrs = Attrs::new().set("class", "torn-baseline").set("fill", "none").set("stroke", ink.color.as_str()).num("stroke-width", ink.width);
        Node::path(Role::Grid, torn.path(), attrs)
    };
    // A ranged bar's tear is drawn among a second value axis' rules: ahead of the layers' grids,
    // not after them.
    let tear_first = !plan.layer_ys.is_empty() && torn.is_none();
    if let (true, Some(bar_tear)) = (tear_first, bar_torn.as_ref()) {
        inner.push(tear_node(bar_tear, &plot.axis_styles().x.grid_ink));
    }
    // A bar's and a scatter's layer grids are groups of their own; a line's are bare lines in the plot's group.
    for layer in &plan.layer_ys {
        if let Some(line) = &layer.grid {
            if matches!(plot.layers()[0].mark, Mark::Lines(_)) {
                inner.extend(gridlines(line, false, at.width, rung_positions(layer, false).into_iter(), None, false, runs_out(layer, at.width))?);
            } else {
                inner.push(grid_out(line, at.width, rung_positions(layer, false).into_iter(), runs_out(layer, at.width), None)?);
            }
        }
    }
    if let Some(torn) = torn.as_ref().or(bar_torn.as_ref().filter(|_| !tear_first)) {
        inner.push(tear_node(torn, &plot.axis_styles().x.grid_ink));
    }
    if let Some(torn) = &x_torn {
        inner.push(tear_node(torn, &plot.axis_styles().y[0].grid_ink));
    }
    let mut rules = Rules::of_panel(plot, panel, at)?;
    let (stops, grid_width, tick_width) = match &plan.x {
        XPlanned::Value(planned) => (rung_positions(planned, true), planned.grid.as_ref(), planned.ticks.as_ref()),
        XPlanned::Time(planned) => (planned.ticks.clone(), planned.grid.as_ref(), planned.stubs.as_ref()),
    };
    let floor = floor_span(at.width, grid_width.map(|line| line.width), tick_width.map(|ticks| ticks.line.width), stops.iter().map(|stop| snap(*stop)));
    let base_stubs = plan.y_ticks.as_ref().map(|(ticks, edge, stand_off)| y_stubs(&plan.y, ticks, *edge, at, Some(&rules), *stand_off)).transpose()?.flatten();
    let floor = match (&base_stubs, plan.y_ticks.as_ref()) {
        (Some((_, edge)), Some((_, _, None))) => join_rule_to_edges(floor, &[*edge]),
        _ => floor,
    };
    // Labels above their gridlines have the base's rules run out under them too, to the gutter's outer edge (`reach_label_edges`); a
    // layer's own zero rule starts from the unextended floor and runs out under its own axis's labels alone.
    let floor_plain = floor;
    let floor = if plan.y.labels_above {
        let (left, right) = runs_out(&plan.y, at.width);
        (floor.0.min(CRISP - left), floor.1.max(at.width + CRISP + right))
    } else {
        floor
    };
    let Painted { mut marks, y_first, rules_at, nested_rules, labels, late, names, early_ends, mut foreground, diagnostics: _, defs, line_slots } = paint(plot, at, off)?;
    // The layers' own rules follow their marks, which come after the base's rules: nothing they shift lies before them.
    let (color, width) = plot.axis_styles().y[0].threshold.as_ref().map_or((String::new(), 0.0), |line| (line.color.clone(), line.width));
    for nested in nested_rules.iter().rev() {
        // A layer's own axis runs its zero rule out under its above-gridline labels: the one on the rule's side of the plot.
        let (left, right) = plan.layer_ys.iter().map(|layer| runs_out(layer, at.width)).fold((0.0_f64, 0.0_f64), |(l, r), (layer_left, layer_right)| if nested.edge < at.width / 2.0 { (l.max(layer_left), r) } else { (l, r.max(layer_right)) });
        let span = join_rule_to_edges(if left + right > 0.0 { (floor_plain.0.min(CRISP - left), floor_plain.1.max(at.width + CRISP + right)) } else { floor_plain }, &[nested.edge]);
        let attrs = Attrs::new().set("stroke", color.as_str()).num("stroke-width", width);
        marks.insert(nested.at, hidden_mark_group("rule", &format!("layer_{}_marks", nested.layer), vec![Node::line(Role::Rule, (span.0, nested.y), (span.1, nested.y), attrs)]));
    }
    rules = rules.with_nested(nested_rules.iter().map(|nested| (nested.y, color.clone(), width)));
    // With no value scale drawn beside it, a column chart's rule spans its bars, as the x-ray's zero gridline does, so it never
    // strikes through the scale the x-ray writes inside the plot.
    let axes = plot.axis_styles();
    let bare = !plan.horizontal && !plan.faceted && axes.y.first().is_some_and(|y| y.labels.is_none());
    let floor = match axes.bar_overhang.filter(|_| bare).zip(base_bar_bounds(&marks).into_iter().reduce(scene::Bounds::union)) {
        Some((overhang, bars)) => (bars.x1 - overhang, bars.x2 + overhang),
        None => floor,
    };
    let drawn = rules.nodes(at, floor, plan.rule_rise());
    let mut rules_spliced = (usize::MAX, 0);
    if rules.under() {
        rules_spliced = (rules_at, drawn.len());
        if rules_at > marks.len() {
            return Err(diag::err_internal(format!("a painter puts the rules at mark {rules_at} of {}", marks.len())));
        }
        marks.splice(rules_at..rules_at, drawn);
    } else {
        marks.extend(drawn);
    }
    marks.extend(labels);
    marks.extend(plan.columns.iter().cloned());
    let y_label = if plan.horizontal { "x_label" } else { "y_label" };
    let y_axis = axis_group(book, &plan.y, ("y-axis", (plan.y_origins[0], 0.0)), (!plan.faceted).then_some(y_label), (at.height, at.height), plan.rises, &rules, base_stubs.map(|(nodes, _)| nodes).unwrap_or_default(), true)?;
    let ghost = ghost_group(book, &plan.y, at, plan.rises, plan.y_ticks.as_ref().filter(|(.., stand_off)| stand_off.is_none()).map(|(ticks, edge, _)| (ticks, *edge)), &rules)?;
    let x_axis = x_axis.then(|| x_axis_group(book, plan, (at.height, at.height), &rules)).transpose()?.flatten();
    let x_mirror = if x_axis.is_some() { x_mirror_group(book, plan, &rules)? } else { None };
    // A line's series named inside the plot keep off the grids, marks, annotations and the y axis' tick labels; the value
    // labels placed next keep off the names. The tick labels box by `text_ink_rows`: a font-size
    // tall box per row at the rung's row, which rises an edge label. Both a name and a value label
    // keep off them; the axis nodes carry no ink of their own. An above-gridline label draws at the
    // rounded row, so its box stands at most half a pixel off the drawn text.
    let size = plan.y.labels.font().size;
    let name = |align: Align| match align {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right => "right",
    };
    let mut ticks: Vec<crate::plot::line_labels::Tick> = plan
        .y
        .placement
        .rungs
        .iter()
        .filter(|rung| rung.visible && !rung.text.is_empty())
        .map(|rung| {
            let x = if plan.y.exact_x { rung.x } else { rung.x + CRISP };
            let baseline = match rung.drawn_baseline(plan.rises, at.height) {
                Baseline::Middle => "middle",
                Baseline::Top => "top",
                Baseline::Bottom => "bottom",
            };
            let ink = crate::text_ink::text_ink_rows(x, rung.y, rung.ink.x2 - rung.ink.x1, size, name(rung.align), baseline, crate::text::line_count(&rung.text));
            crate::plot::line_labels::Tick { ink, text: rung.text.clone(), x, align: name(rung.align), width: rung.width, channel: true }
        })
        .collect();
    let mut unnamed = Vec::new();
    if let Some(names) = names {
        let under: Vec<Node> = inner.iter().chain(&marks).cloned().collect();
        let struck = crate::plot::placement::strikes(&under, &plan.canvas)?;
        let last_values = late.as_ref().map_or_else(Vec::new, |late| late.struck_last_values(&struck));
        let (placed, left) = names.place(&under, ticks.iter().map(|tick| crate::plot::placement::Obstacle::mark(tick.ink)).collect(), last_values).map_err(|unfit| match unfit {
            crate::plot::in_plot_names::Unfit::Failed(error) => error,
            other => diag::err_internal(format!("{other:?}")),
        })?;
        marks.extend(placed);
        unnamed = left;
    }
    let mut rail_group = plan.rail.as_ref().map(|rail| rail.group.clone());
    if let (Some(early_ends), Some(rail)) = (early_ends, &plan.rail) {
        let under: Vec<Node> = inner.iter().chain(&marks).chain(&foreground).cloned().collect();
        let stack = &rail.stack;
        let measured = endpoint_rail::Measured::of(plot, stack.width, book)?.ok_or_else(|| diag::err_internal("early ends on a plot with no rail"))?;
        let column = |joining: &[usize]| {
            let (group, raised) = diagnostic::collect(|| measured.group(&stack.chart_id, (&stack.domain, stack.tear), stack.height, stack.bounds, stack.room_below, joining, book));
            let (group, folded, _) = group?;
            Ok((group, folded, raised.into_iter().filter(|finding| !stack.warnings.contains(finding)).collect()))
        };
        let (names, group) = early_ends.place(&under, ticks.iter().map(|tick| crate::plot::placement::Obstacle::mark(tick.ink)).collect(), (rail.group.clone(), rail.offset, rail.pane_w), &rail.face, book, column)?;
        marks.extend(names);
        rail_group = Some(group);
    }
    let mut spilled = false;
    if let Some(late) = late {
        // A line's labels are placed against the grids, the marks and rules, and the y axis' text.
        // Each label is boxed by `text_ink_rows`: a font-size tall box at the drawn baseline, which
        // rises an edge label; the axis title is an obstacle and a tick label too.
        if let (Some(title), Some(_)) = (&plan.y.placement.title, &plan.y.title) {
            ticks.push(crate::plot::line_labels::Tick { ink: title.ink.into(), text: title.text.clone(), x: title.x, align: "center", width: 0.0, channel: false });
        }
        let at = late.after_marks().map_or(marks.len(), |after| if after >= rules_spliced.0 { after + rules_spliced.1 } else { after });
        // The annotations drawn over the marks are laid out already: a label keeps off their rules and text too, and off the x
        // axis' tick marks and labels.
        let under: Vec<Node> = inner.iter().chain(&marks[..at]).chain(&foreground).chain(&x_axis).cloned().collect();
        let legend_right = plan.legend_side() == Some(board_model::style::legend::LegendEdge::Right);
        let card = if plan.faceted { (0.0, 0.0) } else { (plan.plot.x, if legend_right { 0.0 } else { plan.size.width - plan.plot.x - plan.plot.width }) };
        let reach = if plan.faceted { (0.0, 0.0) } else { (plan.reach.0, if legend_right { 0.0 } else { plan.reach.1 }) };
        let crate::plot::line_labels::Placed { nodes: placed, gone, spilled: past } = late.spilling(card, reach).keeping(hover_scale(plot, plan, &under, book)?, &plot.context().number_locale.locale).place(&under, &ticks, plan.rail.as_ref().zip(rail_group.as_ref()).map(|(rail, group)| (std::slice::from_ref(group), (rail.offset, 0.0))), &plan.canvas)?;
        spilled = past;
        marks.splice(at..at, placed);
        // A clear hover target at the same spot keeps announcing its datum, and a layer's own point there stays drawn.
        let is_gone_dot = |node: &Node| is_dot_at(node, &gone);
        scene::prune(&mut marks, &is_gone_dot);
        scene::prune(&mut inner, &is_gone_dot);
    }
    // Only the first axis of the chart edits the label of a title the base draws none of.
    let layer_axes = plan.layer_ys.iter().enumerate().map(|(at_layer, layer)| axis_group(book, layer, ("y-axis", (plan.y_origins[at_layer + 1], 0.0)), (at_layer == 0 && plan.y.placement.title.is_none() && !plan.faceted).then_some(y_label), (at.height, at.height), false, &rules, plan.layer_ticks[at_layer].as_ref().map(|(ticks, edge)| y_stubs(layer, ticks, *edge, at, None, None)).transpose()?.flatten().map(|(nodes, _)| nodes).unwrap_or_default(), true)).collect::<Result<Vec<_>, _>>()?;
    // A bar's layer axes follow its value axis ahead of the category axis; a line's and a scatter's follow both.
    let (before_x, after_x) = if matches!(plot.layers()[0].mark, Mark::Bars) { (layer_axes, Vec::new()) } else { (Vec::new(), layer_axes) };
    let ghost = ghost.into_iter().chain(before_x);
    let y_at = if y_first {
        let index = marks.len();
        marks.push(y_axis);
        marks.extend(ghost);
        marks.extend(x_axis);
        marks.extend(x_mirror);
        index
    } else {
        marks.extend(x_axis);
        marks.extend(x_mirror);
        // A point plot's annotations stand between its axes: they paint right after the x axis, so
        // a rule on the plot edge covers its ticks.
        if matches!(plot.layers()[0].mark, Mark::Points { .. }) {
            marks.append(&mut foreground);
        }
        let index = marks.len();
        marks.push(y_axis);
        marks.extend(ghost);
        index
    };
    marks.extend(after_x);
    let y_at = inner.len() + y_at;
    inner.extend(marks);
    inner.extend(foreground);
    // A panel's body is the plot group itself: the databox leads it (a lone plot draws it beside the group, in `draw`).
    let (mut inner, y_at) = match (&plan.databox, plan.faceted) {
        (Some(fill), true) => ([vec![databox_rect(fill, at.width, at.height)], inner].concat(), y_at + 1),
        _ => (inner, y_at),
    };
    crate::plot::grid_meet::finish(&mut inner, &plan.canvas)?;
    Ok((inner, y_at, defs, unnamed, line_slots, rail_group, spilled))
}

/// A drawn plot: its nodes, and what drawing it warned of.
#[derive(Debug)]
pub struct Drawn {
    pub nodes: Vec<Node>,
    pub warnings: Vec<Diagnostic>,
    /// The series the plot's in-plot names left to a key.
    pub unnamed: Vec<String>,
}

/// The plot as nodes: the chart's root `<svg>` with its canvas, title, grids, `paint`'s marks
/// (plot-local, for the plot's size) and axes. `plot` is the one `plan` was made from. A floating legend is drawn
/// over the finished plot, and warns when it covers a mark.
pub fn draw(plot: &bound::Plane,
    plan: &PlotPlan,
    paint: impl Fn(&bound::Plane, Size, Option<&mut OffChart>) -> Result<Painted, Diagnostic>,
    book: &FontBook,
) -> Result<Drawn, Diagnostic> {
    let context = plot.context();
    spacing::restart_with(&plan.spacing);
    // The plane a plan of names above the bars draws: the one bound for them, unless the caller already took it.
    let plot = match (plan.names_above, plot.names_above()) {
        (true, Some((_, above))) => above?,
        _ => plot,
    };
    let plot = if plan.without_rail { plot.without_rail()? } else { plot };
    let y_resolved = plot.y_at(context, plan.plot.height)?;
    let plot = y_resolved.as_ref().map_or(plot, |(resolved, _)| resolved);
    let Size { width, height } = plan.size;
    // The concat's own corrected width is the canvas the rail draws, which the slot does not hold to the pixel.
    let width = plan.rail.as_ref().map_or(width, |rail| rail.canvas_w);
    // A bar past the axis maximum is cut at the card's top edge: the header that stands over it lifts onto a band before the bars tear.
    // A row on the plot's top (a top axis's labels, a top support table) sits over every category's bar, so each cut bar's label drops.
    let row_above = plot.support().is_some_and(|strip| matches!(strip.style.position, Engine::Value(board_model::style::table::SupportTablePosition::Top)))
        || match &plan.x {
            XPlanned::Value(planned) => planned.above && !planned.silent,
            XPlanned::Time(planned) => planned.above && !planned.placement.labels.is_empty(),
        };
    let horizontal = plot.orient() == bound::Orient::Horizontal;
    // A horizontal bar runs to the card's right edge, with no header above it to lift onto a band.
    let reach = if horizontal { width - plan.plot.x } else { -plan.plot.y };
    let mut off = plot.mark_style().bars.as_ref().and_then(|bars| bars.off_chart.as_deref()).map(|style| OffChart::new(style, reach, horizontal, &plan.canvas, row_above));
    let lifted = off.is_some() && !horizontal;
    let mut head: Vec<Node> = Vec::new();
    if let Some(off) = off.as_mut().filter(|_| lifted) {
        head.extend(plan.heading.iter().flat_map(|(_, nodes)| nodes.iter().cloned()));
        let origin = (plan.plot.x, plan.plot.y);
        if let Some((legend, at)) = &plan.legend {
            let nodes = legend.nodes((origin.0 + at.0, origin.1 + at.1), &plan.canvas);
            if legend.floats() {
                off.keep_clear_of(&nodes, origin, book)?;
            } else if legend.ahead_of_plot() && !legend.after_plot() {
                head.extend(nodes);
            }
        }
        off.lift(&mut head, origin, plan.plot.width, &["role-title-text", "role-title-subtitle"], book)?;
    }
    let (mut inner, _, defs, unnamed, drawn_slots, rail_group, spilled) = plot_body(book, plot, plan, 0, paint, true, off.as_mut())?;
    // The texts above the plot that a cut bar crosses, the axes' and a strip's, are backed with the band across that bar.
    let mut strip = plan.strip.clone();
    if let Some(off) = off.as_mut().filter(|_| lifted) {
        let (plot_x, plot_y) = (plan.plot.x, plan.plot.y);
        let outer = Transform::Translate { x: plot_x, y: plot_y }.affine();
        for axis in inner.iter_mut().filter(|node| matches!(node.attrs.get("data-dct-role"), Some("x-axis" | "y-axis"))) {
            off.back(std::slice::from_mut(axis), outer, (plot_x, plot_y), book)?;
        }
        off.back(&mut strip, scene::Affine::IDENTITY, (plot_x, plot_y), book)?;
    }
    let legend = plan.legend.as_ref().map(|(legend, origin)| {
        let (dx, dy) = legend.corner_shift(Size { width: plan.plot.width, height: plan.plot.height }, || annotation::DataMark::plot_marks(&inner));
        (legend, (origin.0 + dx, origin.1 + dy))
    });
    if let Some(floating) = legend.as_ref().and_then(|(legend, origin)| legend.floating_box(*origin)).filter(|_| matches!(plot.layers().first().map(|layer| &layer.mark), Some(Mark::Bars))) {
        let under = annotation::DataMark::plot_marks(&inner);
        clear_of_floating_legend(&mut inner, floating, plot.orient() == bound::Orient::Horizontal, plan.plot.height, &plan.canvas, (&under, (0.0, 0.0), defs.as_slice()))?;
    }
    let mut children = vec![Node::rect(Role::Chrome, (0.0, 0.0, width, height), Attrs::new().set("fill", plan.background.as_str()))];
    children.extend(defs);
    if lifted {
        children.extend(head);
    } else if let Some((_, nodes)) = &plan.heading {
        children.extend(nodes.iter().cloned());
    }
    let kept = children.len();
    let mut warnings = Vec::new();
    // A line palette's legend entries draw the style each series' slot picks, which the plot's own pixels decide.
    let mut legend = match (&legend, plot.line_palette().is_empty()) {
        (Some((legend, origin)), false) => Some(((*legend).clone().with_line_slots(&drawn_slots, &plan.canvas), *origin)),
        (legend, _) => legend.as_ref().map(|(legend, origin)| ((*legend).clone(), *origin)),
    };
    // A top legend over one-ink grouped horizontal bars, or one that took the end labels' names, starts its swatches under the
    // title, wherever the category or start labels put the plot.
    let grouped = plot.mark_style().bars.as_ref().is_some_and(|bars| bars.column_steps.is_some());
    let beside_categories = plot.orient() == bound::Orient::Horizontal && grouped && plot.one_ink() && plan.legend_side() == Some(board_model::style::legend::LegendEdge::Top);
    if let Some((legend, origin)) = legend.as_mut().filter(|_| beside_categories || plot.naming().rail.as_ref().is_some_and(|rail| rail.values_only)) {
        let painted = legend.nodes(*origin, &plan.canvas).iter().filter_map(Node::bounds).map(|bounds| bounds.x1).fold(f64::INFINITY, f64::min);
        origin.0 += plan.content_left - plan.plot.x - painted;
    }
    if let Some((legend, origin)) = &legend {
        // The line layout alone warns; a bar's or a scatter's floating legend covers its marks
        // unremarked.
        if matches!(plot.layers().first().map(|layer| &layer.mark), Some(Mark::Lines(_) | Mark::Areas(_))) {
            warnings.extend(legend.covers_marks(&plan.chart_id, &inner, *origin));
        }
        // A bar's strip and a top strip are drawn ahead of the plot group, at the card's coordinates.
        if legend.ahead_of_plot() && !legend.after_plot() {
            // A cut bar's header took the legend's nodes already.
            if !lifted {
                // A capped column group moves as one piece, but its legend strip keeps its place in the card.
                children.extend(legend.nodes((plan.plot.x + origin.0 - plan.centering, plan.plot.y + origin.1), &plan.canvas));
            }
            children.extend(plan.clear.clone());
        } else if !legend.after_plot() {
            inner.extend(legend.nodes(*origin, &plan.canvas));
            inner.extend(plan.clear.clone());
        }
    }
    children.extend(plan.rail_labels.iter().cloned());
    // A hovered total stands clear of the titles over the plot.
    let titles: Vec<scene::Bounds> = scene::texts(&children).into_iter().map(|title| scene::Bounds { x1: title.x1 - plan.plot.x, y1: title.y1 - plan.plot.y, x2: title.x2 - plan.plot.x, y2: title.y2 - plan.plot.y }).collect();
    clear_totals(&mut inner, &titles);
    let (under, xray) = xray_layers(plot, xray_scale(plot, plan, &mut inner, book, true)?);
    let overflows = xray.is_some() || spilled;
    // The scale paints last, over the axes.
    lay_under_marks(&mut inner, under);
    inner.extend(xray);
    // A layer on a value axis of its own wraps the plot in a unit of its own: its tick stubs lead the gridlines, not follow them.
    let stubbed = crate::contract::tick_stubs_under_marks(inner);
    let stubbed = if plot.y().len() > plot.layer_scales_from() && matches!(plot.y()[0].kind, ScaleKind::Linear(_)) { crate::contract::tick_stubs_first(stubbed) } else { stubbed };
    if let Some(fill) = &plan.databox {
        children.push(databox_rect(fill, plan.plot.width, plan.plot.height).translate(plan.plot.x, plan.plot.y));
    }
    children.push(Node::group(Role::Chrome, Attrs::new(), stubbed).translate(plan.plot.x, plan.plot.y));
    if let Some(off) = off.as_mut() {
        children.extend(off.front());
    }
    // A floating legend and a bottom strip are drawn after the plot group, at the card's coordinates.
    if let Some((legend, origin)) = legend.as_ref().filter(|(legend, _)| legend.after_plot()) {
        children.extend(legend.nodes((plan.plot.x + origin.0, plan.plot.y + origin.1), &plan.canvas));
        children.extend(plan.clear.clone());
    }
    children.extend(strip);
    if let Some((rail, group)) = plan.rail.as_ref().zip(rail_group) {
        children.push(group.translate(plan.plot.x + rail.offset, plan.plot.y));
    }
    // A capped column group moves as one piece: the card's background, tiles and title stay at its edge.
    if plan.centering != 0.0 {
        let moved = children.split_off(kept);
        children.push(Node::group(Role::Chrome, Attrs::new().set("class", "plot-body"), moved).translate(plan.centering, 0.0));
    }
    // The x-ray's scale stands in the margin beside the plot and may run past the card: the chart's own svg clips nothing.
    let root = Node::new(Role::Chrome, Attrs::new().set("class", "marks").set_if(overflows, "overflow", "visible"), Shape::Svg { extent: Extent { width, height }, children });
    Ok(Drawn { nodes: vec![root], warnings, unnamed })
}

/// The x-ray a plot draws: a bar, line or area plot's, where the theme turns it on.
pub(crate) fn xray_of(plot: &bound::Plane) -> Option<&bind::bound::Xray> {
    let style = plot.axis_styles().xray.as_ref()?;
    matches!(plot.layers().first().map(|layer| &layer.mark), Some(Mark::Bars | Mark::Lines(_) | Mark::Areas(_))).then_some(style)
}

fn base_bar_bounds(nodes: &[Node]) -> Vec<scene::Bounds> {
    scene::marks(nodes).iter().filter(|mark| mark.layer == 0).map(|mark| mark.bounds).collect()
}

/// A plot's x-ray over its base layer's marks, at the value axis's rungs: a bar's extent is its base layer's bars, which
/// cut its gridlines; a line's or an area's is its drawn paths' and its later layers' marks, not its own points or hover
/// targets, and cuts none. Its labels are printed only where `labeled`: small multiples share one scale, printed by the panel that paints the value axis.
pub(crate) fn xray_scale(plot: &bound::Plane, plan: &PlotPlan, inner: &mut [Node], book: &FontBook, labeled: bool) -> Result<Option<Node>, Diagnostic> {
    let scale = scale_over(plot, plan, inner, book, labeled);
    strip_turn_marks(inner);
    Ok(scale?.0)
}

fn scale_over(plot: &bound::Plane, plan: &PlotPlan, inner: &mut [Node], book: &FontBook, labeled: bool) -> Result<(Option<Node>, Vec<(scene::Bounds, f64)>), Diagnostic> {
    let Some(style) = xray_of(plot) else { return Ok((None, Vec::new())) };
    let Some(rungs) = plan.xray_rungs.as_ref() else { return Ok((None, Vec::new())) };
    let drawn = scene::marks(inner);
    let (extent, bars): (Option<scene::Bounds>, Vec<(scene::Bounds, f64)>) = match plot.layers().first().map(|layer| &layer.mark) {
        Some(Mark::Bars) => {
            // A bar's ink: a painted outline reaches half its width past the bar's edge, a canvas-colored one is a knockout
            // that takes half its width from inside it. The outline is on the bar's rect, or, for a bar ringed open along the
            // zero line, on a path of its own over the same box.
            let knockout = plot.mark_style().bars.as_ref().and_then(|bars| bars.outline.as_ref()).map_or(0.0, |(_, width)| width / 2.0);
            let painted = |stroke: &str| stroke != "none" && !stroke.eq_ignore_ascii_case(&plan.canvas);
            let rings: Vec<(scene::Bounds, f64)> = scene::drawn(inner, |role| matches!(role, Role::Chrome))
                .iter()
                .filter(|node| matches!(node.node.shape, Shape::Path(_)) && node.paint("stroke").is_some_and(painted))
                .map(|node| (node.bounds, node.paint_num("stroke-width").unwrap_or(1.0) / 2.0))
                .collect();
            let same = |a: &scene::Bounds, b: &scene::Bounds| (a.x1 - b.x1).abs() + (a.x2 - b.x2).abs() + (a.y1 - b.y1).abs() + (a.y2 - b.y2).abs() < 0.05;
            let bars: Vec<(scene::Bounds, f64)> = drawn.iter().filter(|mark| mark.layer == 0).map(|mark| {
                let own = mark.attrs.get("stroke").filter(|stroke| painted(stroke)).map(|_| mark.attrs.get_num("stroke-width").unwrap_or(0.0) / 2.0);
                let ring = || rings.iter().find(|ring| same(&ring.0, &mark.bounds)).map(|ring| ring.1);
                (mark.bounds, own.or_else(ring).unwrap_or(-knockout))
            }).collect();
            (bars.iter().map(|(bar, _)| *bar).reduce(scene::Bounds::union), bars)
        }
        // A later layer's marks (an in-progress month's dots past the line) stand inside the scale too.
        _ => (drawn.iter().filter(|mark| matches!(mark.shape, Shape::Path(_)) || mark.layer > 0).map(|mark| mark.bounds).reduce(scene::Bounds::union), Vec::new()),
    };
    let Some(extent) = extent else { return Ok((None, Vec::new())) };
    // A line's or an area's vertices, where one may end on a gridline beside the scale.
    let ends: Vec<(f64, f64)> = scene::drawn(inner, |role| matches!(role, Role::Mark { .. })).iter().filter(|_| bars.is_empty()).flat_map(|mark| {
        let Shape::Path(path) = &mark.node.shape else { return Vec::new() };
        path.commands().iter().filter_map(|command| {
            let (scene::PathCommand::M(x, y) | scene::PathCommand::L(x, y) | scene::PathCommand::C(.., x, y)) = *command else { return None };
            let at = scene::Bounds { x1: x, y1: y, x2: x, y2: y }.transformed(&mark.map);
            Some((at.x1, at.y1))
        }).collect()
    }).collect();
    let axes = plot.axis_styles();
    let side = if plan.horizontal { axes.x.side } else { axes.y.first().ok_or_else(|| diag::err_internal("a column plot has a value axis"))?.side };
    // A scale number always prints, so a value that meets one gives way. On a one-series chart a value also gives way to a
    // gridline: any value while hovered, and in a static export a turn the theme picked. Every other one breaks the line.
    let single = plot.series().len() <= 1 && plot.layers().len() == 1;
    let resting = resting_boxes(inner, |node| !is_value(node));
    let values = values_drawn(inner, |node| single && (style.on_hover || is_turn(node)));
    let share = plot.mark_style().bars.as_ref().is_some_and(|bars| bars.xray_totals.is_some());
    // The resting zero rule's ends where it stands upright (`Rules::nodes`).
    let rule = plot.baselines().zero.then(|| (-plan.rule_rise(), plan.plot.height));
    let (scale, gone, numbers) = xray::scale(style, side, rungs, (extent, &bars, &ends), (&resting, &values), labeled && plan.xray_numbers, plan.name_cap_top, rule, share, (&plot.context().number_locale.locale, book))?;
    let mut dots = Vec::new();
    give_way(inner, &mut gone.into_iter(), style.on_hover, &mut dots);
    give_way_dots(inner, &dots, style.on_hover);
    Ok((scale, numbers))
}

/// Seats each hovered column total (`xray::hovered`) clear of `titles`: where its own seat crosses one, down against the
/// plot's top, and where that does too it is left out (the hover card carries it).
fn clear_totals(nodes: &mut [Node], titles: &[scene::Bounds]) {
    let crossed = |ink: scene::Bounds| titles.iter().any(|title| title.x1 < ink.x2 && ink.x1 < title.x2 && title.y1 < ink.y2 && ink.y1 < title.y2);
    for node in nodes {
        let total = node.attrs.get("class") == Some(crate::plot::xray::TOTAL);
        let (Shape::Group(children) | Shape::Link(children)) = &mut node.shape else { continue };
        if !total {
            clear_totals(children, titles);
            continue;
        }
        for group in children {
            let Shape::Group(totals) = &mut group.shape else { continue };
            *totals = std::mem::take(totals).into_iter().filter_map(|total| {
                let ink = total.bounds()?;
                if !crossed(ink) {
                    return Some(total);
                }
                let down = -ink.y2;
                (down > 0.0 && !crossed(scene::Bounds { y1: ink.y1 + down, y2: ink.y2 + down, ..ink })).then(|| total.translate(0.0, down))
            }).collect();
        }
    }
}

/// Takes each dot at one of `anchors` with its number: hidden on chart hover where the number is, else left out.
fn give_way_dots(nodes: &mut [Node], anchors: &[(f64, f64)], hover: bool) {
    for node in nodes {
        if let Shape::Group(children) | Shape::Link(children) = &mut node.shape {
            children.retain_mut(|child| {
                let out = is_dot_at(child, anchors);
                if out && hover {
                    hide_on_hover(child);
                }
                !out || hover
            });
            give_way_dots(children, anchors, hover);
        }
    }
}

fn hide_on_hover(node: &mut Node) {
    node.attrs = std::mem::take(&mut node.attrs).set("data-dbt-hide-on-hover", "");
}

/// A painted dot of a line's labeled point standing at one of `anchors`: never a hover target.
fn is_dot_at(node: &Node, anchors: &[(f64, f64)]) -> bool {
    matches!(node.shape, Shape::Circle { .. } | Shape::Path(_))
        && node.attrs.get("opacity") != Some("0")
        && node.attrs.get("data-dct-role") != Some("point")
        && matches!(node.transform.as_slice(), [scene::Transform::Translate { x, y }] if anchors.iter().any(|(ax, ay)| (ax - x).abs() < 0.01 && (ay - y).abs() < 0.01))
}

fn is_turn(node: &Node) -> bool {
    node.attrs.get(TURN_KEY).is_some()
}

/// Each value that gives way, in [`values_drawn`]'s order: hidden on chart hover, else left out, as nothing on a static
/// render brings it back. Gives `dots` the anchor of each whose dot is its label's.
fn give_way(nodes: &mut [Node], gone: &mut std::vec::IntoIter<bool>, hover: bool, dots: &mut Vec<(f64, f64)>) {
    for node in nodes {
        if let Shape::Group(children) | Shape::Link(children) = &mut node.shape {
            children.retain_mut(|child| {
                let out = matches!(child.role, Role::Label) && is_value(child) && child.bounds().is_some() && gone.next() == Some(true);
                if out {
                    dots.extend(child.attrs.get(DOT_KEY).and_then(|at| at.split_once(' ')).and_then(|(x, y)| x.parse().ok().zip(y.parse().ok())));
                    if hover {
                        hide_on_hover(child);
                    }
                } else {
                    give_way(std::slice::from_mut(child), gone, hover, dots);
                }
                !out || hover
            });
        }
    }
}

fn strip_turn_marks(nodes: &mut [Node]) {
    for node in nodes {
        if is_turn(node) || node.attrs.get(DOT_KEY).is_some() {
            node.attrs = std::mem::take(&mut node.attrs).without(&[TURN_KEY, DOT_KEY]);
        }
        if let Shape::Group(children) | Shape::Link(children) = &mut node.shape {
            strip_turn_marks(children);
        }
    }
}

/// A printed value: a label named for its category.
fn is_value(node: &Node) -> bool {
    node.attrs.get("data-dbt-category").is_some()
}

/// What the plot's values keep clear of so its scale, on chart hover or a static render, draws whole.
fn hover_scale(plot: &bound::Plane, plan: &PlotPlan, under: &[Node], book: &FontBook) -> Result<(Vec<crate::vega_bounds::Bounds>, Vec<(crate::vega_bounds::Bounds, f64)>), Diagnostic> {
    let Some(style) = xray_of(plot).filter(|_| !plan.horizontal) else { return Ok((Vec::new(), Vec::new())) };
    let (scale, numbers) = scale_over(plot, plan, &mut under.to_vec(), book, true)?;
    // With several series a value gives way to the numbers alone.
    let single = plot.series().len() <= 1 && plot.layers().len() == 1;
    let ink = scale.map_or_else(Vec::new, |scale| xray::hover_ink(&scale, style.inset, single).into_iter().map(Into::into).collect());
    Ok((ink, numbers.into_iter().map(|(b, value)| (b.into(), value)).collect()))
}

/// A plot's x-ray `scale` as the nodes to draw under its marks and the group to draw over them: a line's or an area's
/// gridlines draw under its fills and patterns, its labels over; a bar's gridlines stop at each bar's ink
/// and draw over it whole, the zero line covering the bars' base.
pub(crate) fn xray_layers(plot: &bound::Plane, scale: Option<Node>) -> (Option<Node>, Option<Node>) {
    match (scale, xray_of(plot)) {
        (Some(scale), Some(style)) if !matches!(plot.layers().first().map(|layer| &layer.mark), Some(Mark::Bars)) => {
            let (under, over) = xray::gridlines_apart(scale, style.on_hover);
            (Some(under), Some(over))
        }
        (scale, _) => (None, scale),
    }
}

/// Lays `under` into `nodes` just ahead of the first node that draws a mark or a mark's halo, and gives the index it took:
/// a halo cuts the gridlines it crosses.
pub(crate) fn lay_under_marks(nodes: &mut Vec<Node>, under: Option<Node>) -> Option<usize> {
    let under = under?;
    let mark_group = |node: &Node| node.attrs.get("class").is_some_and(|class| class.starts_with("mark-"));
    let at = nodes.iter().position(|node| mark_group(node) || !scene::marks(std::slice::from_ref(node)).is_empty()).unwrap_or(nodes.len());
    nodes.insert(at, under);
    Some(at)
}

/// Each printed value's box, as [`resting_boxes`] gives it, with whether it `yields` to a gridline.
fn values_drawn(nodes: &[Node], yields: impl Fn(&Node) -> bool) -> Vec<(scene::Bounds, bool)> {
    scene::walk(nodes)
        .filter(|(node, _)| matches!(node.role, Role::Label) && is_value(node))
        .filter_map(|(node, map)| node.bounds().map(|b| (b.transformed(&map), yields(node))))
        .collect()
}

/// The boxes of the labels `taken` among those drawn at rest under `nodes`, in their frame.
fn resting_boxes(nodes: &[Node], taken: impl Fn(&Node) -> bool) -> Vec<scene::Bounds> {
    scene::walk(nodes)
        .filter(|(node, _)| matches!(node.role, Role::Label) && taken(node))
        .flat_map(|(node, map)| letter_boxes(node).or_else(|| node.bounds().map(|b| vec![b])).unwrap_or_default().into_iter().map(move |b| b.transformed(&map)))
        .collect()
}

/// The box of each letter's ink when `node` is a name set along its line, a `<tspan>` per letter turned on its baseline;
/// the name's own box would take the whole stretch its slope sweeps. A letter's advance runs to the next letter's start,
/// the last one's to the name's ink edge.
fn letter_boxes(node: &Node) -> Option<Vec<scene::Bounds>> {
    let scene::Shape::Text { bounds, runs, .. } = &node.shape else { return None };
    let starts = runs.iter().map(|run| match run {
        scene::Run::Tspan { x: Some(x), y: Some(y), attrs, .. } => Some((*x, *y, attrs.get_num("rotate")?.to_radians().sin_cos())),
        _ => None,
    }).collect::<Option<Vec<_>>>()?;
    let size = node.attrs.get_num("font-size")?;
    let above = crate::text_ink::baseline_rise(size, "alphabetic");
    let below = size - above;
    let last = starts.last()?;
    let (sin, cos) = last.2;
    let end = (bounds.x2 - last.0 - (above * sin).max(-below * sin)) / cos;
    let advances = starts.windows(2).map(|pair| (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1)).chain([end]);
    Some(starts.iter().zip(advances).filter_map(|(&(x, y, (sin, cos)), advance)| {
        scene::Bounds::of_points([(0.0, -above), (advance, -above), (advance, below), (0.0, below)].map(|(along, across)| (x + along * cos - across * sin, y + along * sin + across * cos)))
    }).collect())
}

/// The spacing a plan applies, in the card's coordinates: the header's gap to the plot and each axis's label and title
/// padding, from the values the axes were laid out with. Only the bottom x axis and the left or right y axis are measured.
fn chart_spacing(plot: &Rect, horizontal: bool, (x_parts, y_parts): (&Parts, &Parts), (x, y): (&XPlanned, &Planned), header: Option<(&ChartTitle, (f64, f64), f64)>, legend: Option<Vec<SpaceBox>>) -> Vec<SpaceBox> {
    let mut boxes = legend.unwrap_or_default();
    if let Some((title, at, width)) = header {
        boxes.push(title.offset_box(at, width));
    }
    let mut add = |kind: Space, setting: String, px: f64, (x, y, w, h): (f64, f64, f64, f64)| {
        if w > 0.0 && h > 0.0 {
            boxes.push(SpaceBox { kind, setting, px, rect: (x, y, w, h) });
        }
    };
    let (bottom, beside) = if horizontal { ("style.axis_y", "style.axis_x") } else { ("style.axis_x", "style.axis_y") };
    let (labeled, title) = match x {
        XPlanned::Value(planned) => (!planned.placement.rungs.is_empty(), planned.placement.title.as_ref()),
        XPlanned::Time(planned) => (!planned.placement.labels.is_empty(), planned.placement.title.as_ref()),
    };
    if x_parts.edge == Edge::Bottom {
        let below = plot.y + plot.height;
        add(Space::Gap, format!("{bottom}.ticks.offset"), x_parts.offset, (plot.x, below, plot.width, x_parts.offset));
        if labeled {
            add(Space::Padding, format!("{bottom}.labels.padding"), x_parts.padding, (plot.x, below + x_parts.offset, plot.width, x_parts.padding));
        }
        if let Some(title) = title {
            add(Space::Padding, format!("{bottom}.title.padding"), x_parts.title_padding, (plot.x, plot.y + title.ink.y1 - x_parts.title_padding, plot.width, x_parts.title_padding));
        }
    }
    let tick = y_parts.ticks.as_ref().map_or(0.0, |ticks| ticks.length);
    let left = y_parts.edge == Edge::Left;
    if !y.placement.rungs.is_empty() {
        let near = if left { plot.x - tick - y_parts.padding } else { plot.x + plot.width + tick };
        add(Space::Padding, format!("{beside}.labels.padding"), y_parts.padding, (near, plot.y, y_parts.padding, plot.height));
    }
    if let Some(title) = &y.placement.title {
        let near = if left { plot.x + title.ink.x2 } else { plot.x + title.ink.x1 - y_parts.title_padding };
        add(Space::Padding, format!("{beside}.title.padding"), y_parts.title_padding, (near, plot.y, y_parts.title_padding, plot.height));
    }
    boxes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hovered_total_moves_down_from_a_title_or_is_left_out() {
        let total = |y1: f64, y2: f64| {
            let text = Node::text(Role::Xray, (5.0, y2), Attrs::new(), "101", scene::Bounds { x1: 0.0, y1, x2: 10.0, y2 });
            vec![Node::group(Role::Xray, Attrs::new().set("class", crate::plot::xray::TOTAL), vec![Node::group(Role::Xray, Attrs::new(), vec![text])])]
        };
        let seated = |mut nodes: Vec<Node>, title_bottom: f64| {
            clear_totals(&mut nodes, &[scene::Bounds { x1: 0.0, y1: title_bottom - 14.0, x2: 100.0, y2: title_bottom }]);
            scene::texts(&nodes).first().map(|ink| ink.y2)
        };
        assert_eq!(seated(total(-14.0, -3.0), -20.0), Some(-3.0), "clear of the title, it keeps its seat");
        assert_eq!(seated(total(-14.0, -3.0), -11.0), Some(0.0), "down against the plot's top");
        assert_eq!(seated(total(-14.0, -3.0), -5.0), None, "no seat clear of the title");
    }
}
