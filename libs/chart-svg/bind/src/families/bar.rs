//! Bar: one bar per row on a band x and a quantitative y, from the zero baseline, oriented by
//! the engine's orientation law (`orientation`). A horizontal bar keeps x the band and y the
//! measure: its bands rank by value, largest first, and its measure axis is the ruler along the
//! bottom.
//! The engine's laws composed: the band order (`plot::band`), the zero-anchored value domain
//! (`plot::zero`, `plot::domain`), the axis and tooltip formats (`formats`) and the zero-rule
//! gate. A row with a null y keeps its category's band and draws no bar. A nominal `color:` splits
//! the rows into one series per value, drawn grouped, which is the engine's default arrangement:
//! every bar grows from the baseline (`y0` is 0) and takes the sub-band of its series index
//! within its category's band. A color with one value per category is not grouped: each category's
//! one bar takes its own color on a plain band. A vertical bar takes `type: line` layers on its shared y:
//! the bars first, then one layer per authored layer, over one value domain that spans bars and
//! layers. What the bind does not model yet refuses by name.
//!
//! A nominal `color:` over a `stack` piles the series instead, in the `zero`, `center` and `normalize` modes: baseline-first, the
//! largest total first (`sorted_by_series_order`), each segment spanning from the pile under it (`Stack`: floated
//! under `center`, hanging below the baseline for a `zero` stack's negatives, a share of its column under `normalize`), the hover closing on the category's total,
//! the legend listing the series from the top of the pile down. A vertical stack whose legend is neither shown nor placed
//! is named on an endpoint rail instead (`Stack::rail_anchors`, over `[0, tallest total]`, the value axis moving left and
//! re-nicing), a horizontal one on a top rail over its first row; a `normalize` stack that names its series on the rail, a colorless `normalize` stack refuses by name.
//!
//! A `pattern:` that names neither axis is the series field, as a `color:` is, and every series paints its motif in the one ink (`resolve_pattern`).
//! A `pattern:` on the x or on a number is a single series' (`PlanePattern::rows`): a tile per bar, by its category's slot or its value's step on the ramp. A single series' `pattern:` beside `layers:`, and a `pattern:` under `multiples:`, refuse by name.
//!
//! A vertical bar whose x the one x-type law resolves to an ordinal calendar grain stands on a dated band: one band per
//! calendar bucket, the empty ones between the first and last included (`date_bands`). A null or boolean x is a band of
//! its text (`row_str`); a time scale and a linear scale stay refused by name.
//!
//! Under `multiples:` a vertical bar splits its rows into panels on one shared band and one shared value domain:
//! each panel stacks, piles and checks its categories against its own rows (`panel_of_row`), the series, palette and
//! legend stay the chart's, and the value axis mirrors on the grid's far edge by default for panels in columns
//! (`facets::mirrors_by_default`). One legend names a faceted series above the panels
//! (`Naming::asks_top_strip`), the rail being off. `multiples.scale: independent` gives each panel
//! its own value axis over its own rows (`value_domain_rows`) and draws no baseline rule. A layer on the bars' own query draws
//! and piles each panel's own rows, one on a query of its own its whole dataset in every panel. A
//! `color:` or layers under an independent scale, a layer that sets `axis_y:`, a link without layers, a sort, an authored
//! value domain, anchored or total labels and a facet field as x, y or `color:` refuse by name.
//!
//! Binds a band x and one value y to a `Family::Cartesian` of vertical bars (`Mark::Bars`).
//! - A nominal `color:` seats one series per value in the engine's sorted order, from the
//!   board-wide plan, with a `Legend`; non-negative bars are painted before negative ones.
//! - A list `y:` folds its measures into one series each (`crate::wide`), crossed with an authored `color:` dimension: the fold's
//!   rows replace the query's, its sorted keys are the series' domain and stack order, and the legend, the hover and the plot name
//!   them by the measures' labels. It draws no value labels and takes no legend toggle.
//! - A ranged bar (`y_start:`) takes any layers over its own rows (a candlestick's wick and body, a dumbbell's dots): all carry one combined
//!   hover (`span_block`), and a bar layer paints under the plot clip, squared, where the baked domain leaves zero out of it (`layer_clip`).
//! - A vertical bar takes `type: line`, `type: scatter`, `type: bar` (also ranged, `y_start:`, one rect per row) and `type: area` layers on its shared y: one `Mark::Lines`, `Mark::Dots`,
//!   `Mark::BarLayer` or `Mark::Areas` layer per authored layer after the bars, in its own walked marks, reading its own `query:`, `x:` and `color:`. The value
//!   domain spans bars and layers' values (a bar layer's segments pile on their band, which the domain does not span: a pile past it
//!   refuses; an area layer's fill piles its rows on their band and spans the domain at its values, so a pile past it refuses too) and is re-niced as a shared scale, the gutter sized over the exact bounds
//!   before it; the layers' inks and series are `crate::layers`' law (`layer_inks`, `claim`); one
//!   `Legend` covers the bars and layers, and the chart asks for it on a top strip
//!   (`Naming::asks_top_strip`), where the engine puts a layered bar's. A line or scatter layer's value labels caption its
//!   datums (`line::layer_labels`), which layout paints after the layer's marks; a horizontal bar's are not described.
//! - Once a layer pins a side (`axis_y: position:`), every layer draws on a value scale of its own (`layer_axis::own_axes`, shared
//!   with the line and the scatter): the bars keep theirs on the side no layer takes, and `y[1 + layer]` is the layer's.
//!
//! - The text layers over the bars (`label_layers`): the authored value labels (a template's line, a `field:` cell or
//!   the label format; anchors filter them, or on a stack print the totals of the piles they pick), else a plain bar's
//!   genuine-zero labels, then a stack's `total_label`. Anchors the engine cannot place are its
//!   `ERR-LABELS-ANCHOR-UNSUPPORTED` card.
//!
//! `tests/it/bar.rs` replays `bar_recording.json`, whose drawn SVG, bar pixels and legend title
//! `engine/tests/it/bar_recording.rs` regenerates, and
//! `tests/it/bar_layers.rs` replays `bar_layers_recording.json`.

use crate::formats::locale::d3_format;
use crate::context::Context;
use indexmap::IndexMap;
use std::collections::{HashMap, HashSet};

use crate::conditional::{named_font, rule_font};
use crate::formats::{hover_register, Notation, authored_over, column_format, Kind, ResolvedFormat, Tiers};
use crate::mark_conditional::{self, MarkPatch, MarkRules, Rule};
use crate::support_table::SupportStrip;
use crate::value_labels;
use board_model::board::{Board, Length, VerticalCap};
use board_model::chart::annotation::SortOrder;
use board_model::chart::conditional_formatting::Predicate;
use board_model::chart::layer::{AreaLayer, BarLayer};
use board_model::chart::{BarChart, Chart, ChartQuery, ColorColumn, Columns, MultiplesScale};
use board_model::facet::FontWeightValue;
use board_model::ids::ChartId;
use board_model::rule::Auto;
use board_model::style::key::DirectEdge;
use board_model::style::area::AreaChartMarksStyle;
use board_model::style::axis::AxisLabelFontConditional;
use board_model::style::bar::BarChartStyleConditional;
use board_model::style::bar::{Orientation, OutliersVariant, Overlap, SeriesOrder, StackMode};
use board_model::style::font::{FontSlant, FontStyle, LetterCase};
use board_model::style::marks::FontStyleConditional;
use board_model::style::marks::{
    labels_drawn, BarLabelPosition, BarMarkStyle, LabelAnchor, LabelVisible, PointLabelsStyle,
};
use board_model::style::table::SupportTablePosition;
use diagnostic::{codes, diag, Diagnostic};
use pyrepr::py_str_repr;
use model_core::{first_set, Engine, Leaf, Tri};

use super::line::PlacedX;
use crate::bound::{Href, LabelRun, XrayShares};
use crate::bound::{
    self, AreaStyle, AuthoredLegend, AxisStyle, AxisStyles, BandDomain, BarLabels, BarLayerMark,
    BarStack, BarStyle, Baselines, Bounds, BoundsReason, Datum, DotStyle, Extent, Failure,
    ImputedCell, Key, LabelAria, LabelKind, LabelSite, Ladder, Legend, LegendEntry, LineStyle,
    Mark, MarkLayer, MarkStyle, Naming, NumericBars, Orient, PaddedAxis, Pos, RowRef, Scale,
    PointBars, ScaleKind, Series, SpanLabel, SpanReading, TimeBars, TimeSizing, Tooltip, TooltipEntry,
    TooltipHeader, ValueDomain, ValueScale, Zero, HOVER_BAND_TRIGGER_FRACTION,
};
use crate::category_colors::CategoryColorScale;
use crate::color_scale::{ContinuousColor, ScaleTarget};
use crate::column_kind::{
    field_channel, field_kind, is_date_text, is_year_text, window_cells, y_is_numeric,
    ChannelType, ColumnKind, Role, Window, SAMPLE,
};
use crate::decode::decode;
use crate::derived::{DerivedChart, Placed};
use crate::effective_palette;
use crate::families::cartesian::{
    self, axis_format, hex, no_data, single_series, threshold_rules, unsupported, value,
    Prelude,
};
use crate::families::line::series_color;
use crate::formats::locale::NumberLocale;
use crate::layer_axis;
use crate::layer_x;
use crate::layers::{self, Layer};
use crate::legend::{grouped_legend_order, legend_order, stacked_legend_order, LayerEntry};
use crate::legend_view::{present_series, Variable};
use crate::links::{LinkField, LinkFields};
use crate::plot::band::{band_domain, Aggregate, Sort};
use crate::plot::bar_width::{pad_px, ContinuousWidth};
use crate::plot::domain::Count;
use crate::plot::domain::{self, LogUse};
use crate::plot::facets::{self, Partition};
use crate::plot::time::{self, DateBands};
use crate::plot::wide::{self, WideY};
use crate::plot::zero::{self, Family};
use crate::rows::color_domain_of;
use crate::rows::{row_num, row_str};
use crate::run::RunResult;
use crate::span_block;
use crate::stack::{
    ranked_series, series_major, sorted_by_series_order, stack_listed, vertical_legend_order,
    CenterStack, RankBy, Stack,
};
use crate::temporal::{TimePart, TimeUnit};
use crate::temporal::VegaType;
use crate::time_axis::{Grain as TimeGrain, Instant, TimeAxis, Unreadable};
use crate::torn_outlier;
use crate::wide::WIDE_LABEL_FIELD;
use crate::x_type::Grain as XGrain;
use board_model::chart::LayerQuery;
use board_model::ids::QueryId;
use board_model::primitives::LinkOpen;
use column_types::Dataset;
use column_types::{ColumnType, ColumnTypes};
use serde_json::{Map, Value};

/// What a bar chart's laws bind: the two scales, the series and a datum per row.
#[derive(Debug)]
pub struct Bars {
    /// How a value prints in the chart's hover, which its screen-reader summary prints values in.
    pub value_format: ResolvedFormat,
    /// The measure's axis title, which the summary names the measure by.
    pub measure: String,
    /// What the bind decided for the host.
    pub export: bound::Export,
    /// How many rows the query returned.
    pub rows: usize,
    pub x: Scale,
    /// Each panel's own band under a narrowing facet, else empty.
    pub panel_x: Vec<Scale>,
    /// Each panel draws its own category axis (the engine narrows over the rows it draws).
    pub cell_axes: bool,
    /// The bars' measure scale, or one per panel under `multiples.scale: independent`, in panel order.
    pub y: Vec<Scale>,
    /// Each layer's own value scale and the axis it stands on, once a layer pins a side; empty where every layer shares the bars' scale.
    pub layer_ys: Vec<(Scale, AxisStyle)>,
    /// The legends of the layers colored by a number.
    pub layer_gradients: Vec<bound::LayerGradient>,
    /// The chart authors `style.color.gradient`, whatever its color column holds.
    pub authored_gradient: bool,
    /// The bars' own color bar under `multiples:`, which the facet chrome stacks as a scatter's (`render_facet`); a lone plot lists it
    /// among `layer_gradients`.
    pub gradient: Option<bound::GradientKey>,
    /// See [`bound::Plane::magnitude_colored`].
    pub magnitude_colored: bool,
    /// The one measure series, or one per `color:` value in the engine's sorted order.
    pub series: Vec<Series>,
    /// Naming the series of a `color:`.
    pub legend: Option<Legend>,
    /// A stack's series named on an endpoint rail, which replaces its legend.
    pub rail: Option<bound::Rail>,
    /// See [`bound::Naming::crowd`].
    pub crowd: Option<bound::RailCrowd>,
    /// One per row, in the order the engine paints them. A row with a null y is `defined: false`.
    pub datums: Vec<Datum>,
    /// The rows' panels under `multiples:`, else one panel of every row.
    pub partition: Partition,
    /// Each layer's marks and datums in authored layer order: one datum per row, in row order, a line's null y
    /// `defined: false` and a scatter's drawing no dot. The layer's series follows the bars' in `series`.
    pub layers: Vec<(Mark, Vec<Datum>, Option<bound::LayerLabels>)>,
    /// Each layer's legend name, in layer order.
    pub layer_names: Vec<String>,
    /// The chart's support table, resolved over its rows.
    pub support: Option<SupportStrip>,
    /// The legend a strip naming the series retires, which the plot draws again when the strip is hidden.
    pub retired_legend: Option<Legend>,
    /// The support strip's rows name the series, standing in for the legend.
    pub strip_names_series: bool,
    pub baselines: Baselines,
    pub axis_styles: AxisStyles,
    pub style: BarStyle,
    /// The variable the bars' link sets ([`bound::MarkStyle::link`]).
    pub link: Option<bound::SetterLink>,
    pub orient: Orient,
    /// A horizontal bar's distinct non-null category texts (`cartesian_color_domain_values`); empty for a vertical one.
    pub dimension: Vec<String>,
    /// The `pattern:` channel, resolved.
    pub pattern: Option<bound::PlanePattern>,
    /// The frame, fill and legend the placement derives, after the chart's data has passed its refusals.
    pub derived: DerivedChart,
    /// The chart's rules, bands and notes, baked.
    pub annotations: Vec<Vec<bound::Annotation>>,
    /// The chart's own axis keys the other tiers already answer.
    pub diagnostics: Vec<Diagnostic>,
    /// The chart's view param and its value, when the board holds one: the chart carries it whether or not it draws a way
    /// to change it.
    pub held_view: Option<bound::HeldView>,
    /// The chart as it draws with no view, once the view hides a row: the plot box the viewed one keeps.
    pub unviewed: Option<Box<Bars>>,
}

/// The layers of `chart`, in authored order.
fn drawn_layers(chart: &BarChart) -> Vec<Layer<'_>> {
    layers::drawn_layers(&chart.layers)
}

/// What a bar's layer may author that the engine does not model, refused by name: the marks `layer_style` and
/// `layer_bar_marks` refuse.
fn refuse_layers(chart: &BarChart, placed: &Placed<'_>) -> Result<(), Diagnostic> {
    for layer in drawn_layers(chart) {
        match layer {
            Layer::Line(line) => {
                super::line::layer_style(placed, line, true)?;
            }
            Layer::Scatter(scatter) => {
                layers::scatter_dots(placed, scatter, "bar")?;
            }
            Layer::Bar(bar) => {
                layer_bar_marks(placed, bar)?;
            }
            Layer::Area(area) => {
                if area.base.y.is_none() {
                    return Err(unsupported("bar: layer payload: invalid type: null, expected a string".to_string()));
                }
                super::area::layer_style(&layer_area_marks(placed, area)?, true)?;
            }
        }
    }
    Ok(())
}


type LabelDescribe<'a> = dyn Fn(&Datum, &Map<String, Value>) -> Result<Option<String>, Diagnostic> + 'a;

/// What a bar layer's value labels read off the bind that draws the layer.
pub(crate) struct LayerLabelsOf<'a> {
    pub prelude: &'a Prelude<'a>,
    pub run: &'a RunResult,
    /// The rows the layer's datums index.
    pub rows: &'a [Map<String, Value>],
    pub datums: &'a [Datum],
    /// A label's own description over its datum and row, where the labels are described; `None` leaves it bare.
    pub describe: &'a LabelDescribe<'a>,
    pub locale: &'a NumberLocale,
    /// The format a label with no format of its own takes: the layer's own, else its axis's, as a main mark's labels fall back.
    pub format: &'a ResolvedFormat,
}

/// A bar layer's value labels (`layer_bar_labels`): one per drawn row at its plain value, in the layer's own merged label
/// style over the chart's. The text is the template's line, else the `field:` cell, else the value in the house register of
/// the label's own format, else `LayerLabelsOf::format`.
pub(crate) fn layer_value_labels(context: &Context, of: &LayerLabelsOf<'_>, layer: &BarLayer, marks: &BarMarkStyle) -> Result<Vec<BarLabels>, Diagnostic> {
    let LayerLabelsOf { prelude: p, run, rows, datums, describe, locale, format: layer_format } = *of;
    let style = &marks.labels;
    if !labels_drawn(&style.labels.base.visible) {
        return Ok(Vec::new());
    }
    let placed = p.placed;
    let measures: Vec<f64> = datums.iter().filter(|datum| datum.defined).map(|datum| datum.y1).collect();
    let mean = if measures.is_empty() { 0.0 } else { measures.iter().sum::<f64>() / measures.len() as f64 };
    // An authored format is voted over the layer's own values (`resolve_label_format`), not the bars'.
    let format = style
        .labels
        .base
        .format
        .as_ref()
        .map(|authored| {
            let own = authored_over(&[Tri::Value(authored)]).expect("a set `format:` reads as a format");
            column_format(Kind::Number, Tiers { own: Some(&own), ..Tiers::default() }, p.formats(context), None, Some(Notation::Narrative), &measures)
        })
        .transpose()?;
    let labeled = layer_format.with_register(Notation::Narrative);
    let paint = |value: f64| format.as_ref().unwrap_or(&labeled).paint_label(locale, value);
    let field_is_text = style.labels.base.field.as_ref().is_some_and(|field| value_labels::field_is_text(rows, field));
    let sites = datums
        .iter()
        .filter(|datum| datum.defined)
        .map(|datum| {
            let row = &rows[datum.row.0];
            let aria = describe(datum, row)?.map_or(LabelAria::Bare, LabelAria::Own);
            let text = if let Some(source) = &style.template {
                let line = value_labels::template_line(context, of.prelude.formats(context), "bar", source, row, &[("value", datum.y1)]).map_err(|e| value_labels::template_failure("bar", of.prelude.placed.public_id, e))?;
                run.env.charge_rendered(line.len())?;
                Some(line)
            } else if let Some(field) = &style.labels.base.field {
                value_labels::field_text(row.get(field), field, field_is_text, |number| paint(number).map_err(String::from)).map_err(Diagnostic::refused)?
            } else {
                Some(paint(datum.y1)?)
            };
            Ok(LabelSite { row: datum.row, value: datum.y1, segment: None, anchor: None, span: None, text, aria, mean, off_chart: false })
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let offset = |pixels: &Engine<i32, Auto>| match pixels {
        Engine::Value(pixels) => Some(f64::from(*pixels)),
        Engine::Rule(_) => None,
    };
    let font = style.labels.font.as_ref().expect("the walked style fills a bar layer label's font from the text mark");
    let own = match layer.style.as_ref().map(|style| style.marks.bar.labels.labels.font.as_ref()) {
        Some(Tri::Value(font)) => Tri::Value(font),
        Some(Tri::Null) => Tri::Null,
        Some(Tri::Unset) | None => placed.own.charts.bar.marks.bar.labels.labels.font.as_ref(),
    };
    let face = face_of(font, own, placed)?;
    Ok(vec![BarLabels {
        funnel: false,
        kind: LabelKind::Values,
        position: style.position,
        dx: offset(&style.labels.base.dx),
        dy: offset(&style.labels.base.dy),
        family: face.family,
        features: face.features,
        size: face.size,
        color: face.color,
        neutral: placed.label_ink()?,
        rest: off_bar_ink(placed)?,
        board_ink: placed.ink().map(str::to_string),
        weight: face.weight,
        slant: face.slant,
        stacked: false,
        sites,
        run: None,
        kept: None,
        inside_only: false,
        anchors_only: false,
        restated: false,
        asked: placed.asks_labels || value_labels::layer_asks(crate::layers::Layer::Bar(layer)),
        series_ink: face.series,
    }])
}

/// An area layer's family marks: the chart's own area marks with the layer's laid over them.
pub(crate) fn layer_area_marks(placed: &Placed<'_>, layer: &AreaLayer) -> Result<AreaChartMarksStyle, Diagnostic> {
    placed.layer_marks(layer.style.as_ref(), |upper, own| upper.charts.area.marks.merge(own.marks.clone()), |style| &style.charts.area.marks)
}

/// A bar layer's bar mark: the chart's own `marks.bar` with the layer's over it, its value labels included.
pub(crate) fn layer_bar_marks(placed: &Placed<'_>, layer: &BarLayer) -> Result<BarMarkStyle, Diagnostic> {
    placed.layer_marks(layer.style.as_ref(), |upper, own| upper.charts.bar.marks.merge(own.marks.clone()), |style| &style.charts.bar.marks.bar)
}

/// What a `group:` does not combine with: each is its own error, never an approximation of the bars it would draw.
fn group_errors(chart: &BarChart, placed: &Placed<'_>, layers: &[Layer<'_>], (scaled, null_group): (bool, bool)) -> Result<(), Diagnostic> {
    let refused = [
        (scaled, "an x on a time or number scale"),
        (null_group, "a row with no value in its group column"),
        (matches!(&chart.style.overlap, Some(Engine::Value(fraction)) if *fraction > 0.0) || matches!(&chart.style.overlap, Some(Engine::Rule(Overlap::Partial | Overlap::Full))), "a positive `style.overlap`"),
        (chart.style.marks.bar.ribbons.visible, "ribbons"),
        (placed.asks_endpoints()?, "endpoint labels (`style.key.type: direct`)"),
        (chart.cartesian.support_table.is_some(), "a `support_table`"),
        (chart.cartesian.multiples.is_some(), "`multiples`"),
        (layers.iter().any(|layer| matches!(layer, Layer::Bar(_))), "a bar layer"),
        (chart.style.outliers.variant == OutliersVariant::TornWithCap, "torn outliers"),
    ];
    match refused.into_iter().find(|(set, _)| *set) {
        Some((_, option)) => Err(diag::err_bar_group_unsupported(placed.public_id, option)),
        None => Ok(()),
    }
}

/// The color a bar layer authors for its series: its `marks.bar.color`, the palette's seat while that is `auto`.
pub(crate) fn layer_bar_ink(marks: &BarMarkStyle) -> Option<String> {
    layers::authored_ink(&super::line::ink_of(&marks.color))
}

fn is_funnel(placed: &Placed<'_>) -> bool {
    matches!(placed.chart, board_model::chart::Chart::Funnel(_))
}

/// `ERR-FUNNEL-BAND-WIDTH-TOO-THIN` and `ERR-FUNNEL-VERTICAL` (`bar.py`): a funnel's bars must be thicker than its ribbons,
/// and a funnel is drawn horizontally.
fn funnel_errors(chart: &BarChart, placed: &Placed<'_>, orient: Orient) -> Result<(), Diagnostic> {
    if !is_funnel(placed) {
        return Ok(());
    }
    let band_width = chart.style.marks.bar.band_width;
    if band_width <= 0.5 {
        return Err(diag::err_funnel_band_width_too_thin(placed.public_id, band_width));
    }
    if orient == Orient::Vertical {
        return Err(diag::err_funnel_vertical(placed.public_id));
    }
    Ok(())
}

/// `ValueLabelFeature.apply`: a stacked or span bar has no `middle_aligned` position (a wide chart reads neither). It reads no
/// row, so a query that returned none raises it too.
fn middle_aligned_error(chart: &BarChart, placed: &Placed<'_>, wide: bool, spans: bool) -> Result<(), Diagnostic> {
    if wide || !labels_drawn(chart.style.marks.bar.labels.visible()) || chart.style.marks.bar.labels.position != BarLabelPosition::MiddleAligned {
        return Ok(());
    }
    if spans {
        return Err(diag::err_span_middle_aligned_labels().with_sink_param("source_path", format!("charts.{}", placed.public_id).into()).with_sink_param("chart_id", placed.public_id.into()));
    }
    if stack_of(chart) != StackMode::None {
        return Err(diag::err_stacked_middle_aligned_labels().with_sink_param("source_path", format!("charts.{}", placed.public_id).into()).with_sink_param("chart_id", placed.public_id.into()));
    }
    Ok(())
}

/// The scope this bind does not model yet, refused by name before anything is read.
fn refuse_unported(chart: &BarChart, placed: &Placed<'_>) -> Result<(), Diagnostic> {
    let fields = &chart.cartesian;
    let wide = matches!(fields.y, Some(Columns::Many(_)));
    // A list `y:` over a gradient `color:` is the engine's own error, raised with the chart's other wide checks.
    let series_field = series_color(fields, chart.pattern.pattern.as_ref().map(|column| column.as_str()));
    let colored = series_field.is_some() || wide;
    if fields.multiples.is_some() {
        if let Some(error) = cartesian::centered_legend_error(placed, fields.color.is_some())? {
            return Err(error);
        }
    }
    // The engine raises this for any pinned layer axis (`bar.rs`), whatever else the chart sets.
    if fields.multiples.is_some() && drawn_layers(chart).iter().any(|layer| layer.base().axis_y.is_some()) {
        return Err(diag::err_multiples_dual_axis_layer("bar"));
    }
    // Ribbon labels are a funnel's.
    if !is_funnel(placed) && chart.style.marks.bar.ribbons.labels.visible {
        return Err(diag::err_ribbon_labels_funnel_only(placed.public_id, format!("charts.{}.style.marks.bar.ribbons.labels.visible", placed.public_id)));
    }
    let bar = &chart.style.marks.bar;
    for (path, source) in [("labels.template", &bar.labels.template), ("ribbons.labels.template", &bar.ribbons.labels.template)] {
        // A template that does not parse is the template pass's finding, raised before this bind runs.
        if let Some(spec) = source.as_deref().and_then(|source| template::accounting_spec_beside_secondary(source).ok().flatten()) {
            return Err(diag::err_label_template_accounting_parens(placed.public_id, format!("charts.{}.style.marks.bar.{path}", placed.public_id), spec));
        }
    }
    // The engine's own error (`refuse_folded_panel_layer`), raised after those: a panel's base-query rows are folded, so a layer on them has no rows to read.
    if wide && fields.multiples.is_some() && drawn_layers(chart).iter().any(|layer| layer.base().query.is_none()) {
        return Err(Diagnostic::new(&codes::ERR_ENGINE_REFUSED, [("message", "bar: multiples over a y list with a layer on the base query not supported".into())]).with_sink_param("raised", serde_json::json!(true)));
    }
    // A colorless `normalize` bar names the missing `color:`.
    if stack_of(chart) == StackMode::Normalize && !colored {
        return Err(diag::err_bar_normalize_needs_color(placed.public_id));
    }
    refuse_layers(chart, placed)?;
    Ok(())
}

/// A single series' pattern by band (`single_series_paint`): the motif of its category's slot, or the ramp step of the
/// value in the category's first row over the extent of the rows' own values. A band no row maps to (a calendar gap
/// bucket) holds no bar and no paint.
fn single_series_bands(resolved: &crate::pattern::ResolvedPattern, dataset: &Dataset, xs: &[Key], band_of: &HashMap<&Key, usize>) -> Result<Vec<Option<bound::PatternAt>>, Diagnostic> {
    if resolved.scale == board_model::palette::PatternKind::Categorical {
        return Ok((0..band_of.len()).map(|slot| Some(bound::PatternAt::Slot { slot, count: band_of.len() })).collect());
    }
    let values = dataset.rows.iter().map(|row| row_num(row, &resolved.field).ok_or_else(|| Diagnostic::from(format!("pattern on {:?}: every row needs a number in it", resolved.field)))).collect::<Result<Vec<_>, _>>()?;
    let lo = values.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mut bands = vec![None; band_of.len()];
    for (row, value) in values.into_iter().enumerate() {
        bands[band_of[&xs[row]]].get_or_insert(bound::PatternAt::Ramp { value, lo, hi });
    }
    Ok(bands)
}

/// A bar with `y_start:` sets each bar's own start, so it never stacks, whatever stack the theme carries (`bar.py`'s
/// `resolved_stack`).
pub(crate) fn stack_of(chart: &BarChart) -> StackMode {
    if chart.y_start.is_some() { StackMode::None } else { chart.style.stack }
}

/// `ERR-LABELS-ANCHOR-UNSUPPORTED` (`bar.py`): `first` and `last` need a time axis, and a `color:` other than the x takes anchors only on a `zero` stack with no `labels.field` and no
/// visible `total_label`, whose anchors print stack totals.
fn anchor_errors(chart: &BarChart, public_id: &str, x_field: &str, color_field: Option<&str>, temporal: bool) -> Result<(), Diagnostic> {
    let bar = &chart.style.marks.bar;
    let Engine::Value(LabelVisible::Anchors(anchors)) = &bar.labels.labels.base.visible else { return Ok(()) };
    let error = |r#where: &str| Err(diag::err_labels_anchor_unsupported(public_id, format!("charts.{public_id}.style.marks.bar.labels.visible"), r#where));
    if !temporal && anchors.iter().any(|anchor| matches!(anchor, LabelAnchor::First | LabelAnchor::Last)) {
        return error("a bar chart whose category axis is not a time axis, where `min` and `max` work");
    }
    if color_field.is_none_or(|color| color == x_field) {
        return Ok(());
    }
    match stack_of(chart) {
        StackMode::None => error("a grouped bar chart"),
        mode @ (StackMode::Normalize | StackMode::Center) => error(&format!("a `stack: {}` bar chart", mode.as_str())),
        StackMode::Zero if bar.total_label.visible == Engine::Value(true) => error("a stacked bar chart whose total_label is visible"),
        StackMode::Zero if bar.labels.labels.base.field.is_some() => error("a stacked bar chart whose labels name a field"),
        StackMode::Zero => Ok(()),
    }
}

/// The authored orientation, else vertical over layers or a
/// bucketed x (`time_unit` walked), else horizontal when the first non-null x cells read as
/// discrete (`enrich.py::is_column_discrete_for_bar_orientation`), else vertical (no x cell is the
/// emitter's vertical default).
pub(crate) fn orientation(
    chart: &BarChart,
    (x_field, time_unit_set): (&str, bool),
    schema: &ColumnTypes,
    rows: &[Map<String, Value>],
) -> Result<Orient, Diagnostic> {
    match chart.style.orientation {
        Some(Engine::Value(Orientation::Vertical)) => return Ok(Orient::Vertical),
        Some(Engine::Value(Orientation::Horizontal)) => return Ok(Orient::Horizontal),
        Some(Engine::Rule(_)) | None => {}
    }
    if !chart.layers.is_empty() || time_unit_set {
        return Ok(Orient::Vertical);
    }
    let declared = schema.get(x_field).map_err(Diagnostic::refused)?;
    // A year-shaped sample is continuous before any cell is read alone.
    match field_kind(schema, rows, x_field)? {
        ColumnKind::Number { year: true } | ColumnKind::Text { year: true, .. } => {
            return Ok(Orient::Vertical)
        }
        // `is_year_shaped` reads each json cell's own type, so integer years beside year text are a year.
        ColumnKind::Other
            if *declared == ColumnType::Json
                && json_years(window_cells(rows, x_field, Window::NonNull(SAMPLE))) =>
        {
            return Ok(Orient::Vertical);
        }
        _ => {}
    }
    let discrete = |cell: &Value| match (declared, cell) {
        (_, Value::Bool(_)) => true,
        (_, Value::Number(_)) => false,
        (ColumnType::Date | ColumnType::Datetime | ColumnType::DatetimeTz, _) => false,
        (ColumnType::String | ColumnType::Json, Value::String(text)) => !is_date_text(text),
        _ => true,
    };
    let horizontal = window_cells(rows, x_field, Window::NonNull(SAMPLE)).any(discrete);
    Ok(if horizontal {
        Orient::Horizontal
    } else {
        Orient::Vertical
    })
}


/// The bands of a bar whose x the one x-type law resolves to an ordinal calendar `unit`
/// (`vertical.rs::render_vertical_panel`, `time.is_none()` over `detected_data_tu`); see [`time::date_bands`].
#[allow(clippy::too_many_arguments)]
fn date_bands(context: &Context,
    id: &ChartId,
    p: &Prelude<'_>,
    layer_texts: &[String],
    texts: &[String],
    unit: TimeUnit,
    fill_gaps: bool,
    rewritten: HashMap<String, String>,
) -> Result<DateBands, Diagnostic> {
    let header_spec = time::redefined_grain_format(Some(unit), p.formats(context))?;
    time::date_bands(context, id.as_str(), "bar", p.x_field, texts, layer_texts, (unit, p.x_ladder.fiscal_start(context)), fill_gaps, header_spec.as_deref(), rewritten)
}

/// The instant a datum on a time scale stands at, in days.
fn time_at(datum: &Datum) -> f64 {
    match &datum.x {
        Pos::Time(instant) => instant.at,
        other => unreachable!("a bar on a time scale stands at an instant: {other:?}"),
    }
}

/// How a bar on `placed_x`'s time scale is sized (`bar/time_x.rs`: `Sizing`) and how far its range stands off the
/// plot's edges (`continuous_pad_px`).
fn time_bars(chart: &BarChart, p: &Prelude<'_>, grain: XGrain, placed_x: &super::line::PlacedX) -> Result<TimeBars, Diagnostic> {
    let ScaleKind::Time(domain) = &placed_x.scale else {
        return Err(diag::err_internal("a time x places its rows on a time scale"));
    };
    let mark = &chart.style.marks.bar;
    let padding = p.x_ladder.padding().ok_or_else(|| diag::err_internal("the theme states the x axis's `scale.padding`"))?;
    match grain {
        XGrain::Calendar(_) => Ok(TimeBars { sizing: TimeSizing::Bucket, pad: padding }),
        // A part's bars span its bucket on the folded cycle (`time_x.rs`: `TimeX::read`); an hour has no bucket, so it sits on its
        // instant once value labels keep it from spanning the hour.
        XGrain::Part(part) if part != TimePart::HourOfDay || !labels_drawn(mark.labels.visible()) => Ok(TimeBars { sizing: TimeSizing::Bucket, pad: padding }),
        XGrain::None | XGrain::Part(_) => {
            let width = ContinuousWidth::ladder(mark.size, mark.gap, mark.min_size, mark.max_size);
            // Over several dates the width reads the closest pair's gap (`closest_pair`): the first pair of the
            // narrowest gap among the distinct instants in order.
            let days: Vec<(f64, f64)> = domain.buckets.iter().map(|instant| (instant.at, instant.at)).collect();
            let closest = crate::temporal::closest_pair(&days);
            Ok(TimeBars { sizing: TimeSizing::Instant { width, closest }, pad: pad_px(mark.size, mark.max_size, padding) })
        }
    }
}

/// The dates of a bar under value labels, the point scale of `time_x.rs`'s `Indexed::Point`: one band per distinct instant in time
/// order, each labeled in d3's multi-scale format, and the width a bar takes at one step. The engine sizes a bar over the closest pair
/// of dates, which a point scale holds only where the first two dates are it: otherwise the width is NaN and nothing paints, so
/// the bars are flat (`ERR-CHART-PAINTED-NO-MARKS`).
fn point_dates(context: &Context, chart: &BarChart, (id, p): (&ChartId, &Prelude<'_>), (placed_x, bars): (&mut super::line::PlacedX, &TimeBars), grain: XGrain, (texts, layer_texts, rewritten): (&[String], &[String], &HashMap<String, String>), ys: &[Option<f64>]) -> Result<(DateBands, PointBars, bool), Diagnostic> {
    let public_id = id.as_str();
    let grouped = chart.cartesian.color.is_some() && stack_of(chart) == StackMode::None;
    // A time axis has no band to divide, so any authored overlap raises before the band's own checks.
    if grouped && !matches!(&chart.style.overlap, None | Some(Engine::Rule(Overlap::Auto))) {
        return Err(diag::err_bar_overlap_continuous_axis(public_id, "x"));
    }
    // Grouped bars on a band of their buckets (`Sizing::Band`: a calendar grain or a time part, or dates with a closest pair) beside a support table are the engine's own refusal (`render_vertical_panel`).
    let on_band = matches!(&bars.sizing, TimeSizing::Bucket | TimeSizing::Instant { closest: Some(_), .. });
    if grouped && on_band && chart.cartesian.support_table.is_some() {
        return Err(Diagnostic::new(&codes::ERR_ENGINE_REFUSED, [("message", Value::String("bar: a support table under grouped value labels on a time x axis is not supported".into()))]).with_sink_param("raised", serde_json::json!(true)));
    }
    // A calendar grain is a step of its buckets (`Sizing::Stepped`), the bucket dates labeled by the cadence ladder the layout thins.
    if let XGrain::Calendar(unit) = grain {
        let header_spec = time::redefined_grain_format(Some(unit), p.formats(context))?;
        let bands = time::date_bands(context, public_id, "bar", p.x_field, texts, layer_texts, (unit, p.x_ladder.fiscal_start(context)), false, header_spec.as_deref(), rewritten.clone())?;
        let mark = &chart.style.marks.bar;
        return Ok((bands, PointBars { width: ContinuousWidth::stepped(mark.size), paired: true, grouped, padding: bars.pad.min(1.0), instants: false }, false));
    }
    // A time part's bars span its bucket (`Sizing::Stepped`) on the folded cycle, whose dates Vega labels under d3's multi-scale format.
    let folded = matches!(grain, XGrain::Part(part) if part != TimePart::HourOfDay);
    let width = match &bars.sizing {
        TimeSizing::Instant { width, .. } => *width,
        TimeSizing::Bucket if folded => ContinuousWidth::stepped(chart.style.marks.bar.size),
        sizing => unreachable!("a point scale of dates sizes its bars over the closest pair: {sizing:?}"),
    };
    // A part's instant stands on its cycle's key.
    let pointed = |instant: &Instant| -> Instant {
        if folded {
            Instant { iso: instant.key.clone(), at: instant.pos, date: crate::time_axis::TimeAxis::leading_date(&context.zone, &instant.key).expect("a part axis keys its dates by the cycle instant"), ..instant.clone() }
        } else {
            instant.clone()
        }
    };
    let instants: Vec<Instant> = placed_x
        .at
        .iter()
        .map(|at| match at {
            Some(Pos::Time(instant)) => pointed(instant),
            other => unreachable!("a bar on a time scale stands at an instant: {other:?}"),
        })
        .collect();
    let mut distinct: Vec<&Instant> = Vec::new();
    for instant in &instants {
        if !distinct.iter().any(|seen| seen.iso == instant.iso) {
            distinct.push(instant);
        }
    }
    distinct.sort_by(|a, b| a.at.total_cmp(&b.at));
    // Vega-Lite splits a mixed-sign bar into the rows `>= 0` (a null counts) and the rows `< 0`, and a discrete scale reads the dates of one
    // then the other.
    let mixed = ys.iter().flatten().any(|y| *y > 0.0) && ys.iter().flatten().any(|y| *y < 0.0);
    if mixed {
        let above = |instant: &&Instant| instants.iter().zip(ys).any(|(at, y)| at.iso == instant.iso && y.is_none_or(|y| y >= 0.0));
        let (up, down): (Vec<&Instant>, Vec<&Instant>) = distinct.iter().copied().partition(|instant| above(instant));
        distinct = up.into_iter().chain(down).collect();
    }
    // The bars alone size a bar (`closest_pair` reads the bars' dates), so the gap law reads them before the layers' own dates join.
    let mut days: Vec<f64> = distinct.iter().map(|instant| instant.at).collect();
    days.sort_by(f64::total_cmp);
    let gaps: Vec<f64> = days.windows(2).map(|pair| pair[1] - pair[0]).collect();
    // Every layer's own dates join the scale: after the bars' in a mixed-sign scale, in time order among them otherwise (`time_x.rs`: `cats`).
    let ScaleKind::Time(time_domain) = &mut placed_x.scale else { unreachable!("a bar on a time scale stands on a time domain") };
    let mut layer_instants: Vec<(&String, Instant, String)> = Vec::with_capacity(layer_texts.len());
    for text in layer_texts {
        let read = time_domain.axis.read(text).map_err(|unreadable| unreadable.diagnostic(public_id, p.x_field, "bar"))?.clone();
        let header = crate::temporal::tooltip_header_date(context, read.date, time_domain.header_grain()).map_err(diag::err_internal)?;
        layer_instants.push((text, pointed(&read), header));
    }
    let mut joining: Vec<&Instant> = Vec::new();
    for (_, instant, _) in &layer_instants {
        if !distinct.iter().chain(&joining).any(|seen| seen.iso == instant.iso) {
            joining.push(instant);
        }
    }
    joining.sort_by(|a, b| a.at.total_cmp(&b.at));
    distinct.extend(joining);
    if !mixed {
        distinct.sort_by(|a, b| a.at.total_cmp(&b.at));
    }
    let locale = &context.time_locale;
    // An authored format words every date; else Vega labels each category under d3's multi-scale format.
    let authored = p.x_ladder.labels_format().map(|authored| crate::formats::resolve_format_parts(&authored, p.formats(context))).transpose()?;
    let authored = crate::time_format::AuthoredTimeFormat::parse(context, "bar", authored.as_ref().map(|format| format.spec.as_str())).map_err(diag::err_internal)?;
    let text = distinct
        .iter()
        .map(|instant| {
            let (y, m, d) = instant.date;
            match authored {
                Some(format) => Ok(format.text(context, y, m, d)),
                None => d3rs::time_format::multi_format((d3rs::calendar::days_from_civil(y, m, d) as f64 * 86_400_000.0).round(), 0.0, locale).map_err(diag::err_internal),
            }
        })
        .collect::<Result<Vec<String>, _>>()?;
    let keys = |instants: &[&Instant]| instants.iter().map(|instant| Key::Text(instant.iso.clone())).collect::<Vec<Key>>();
    let all: Vec<&Instant> = instants.iter().collect();
    let domain = BandDomain::new(keys(&distinct), text).map_err(|invalid| diag::err_internal(format!("{invalid:?}")))?;
    let nan = !folded && gaps.first().is_some_and(|first| *first > gaps.iter().copied().fold(f64::INFINITY, f64::min));
    // A part's hover opens with the date of its cycle (`bar/vertical.rs`: `tip`), worded at the grain the folded dates detect.
    let label_headers = match grain {
        XGrain::Part(part) if folded => {
            let unit = if part == TimePart::MonthOfYear { TimeUnit::YearMonth } else { TimeUnit::YearMonthDate };
            instants.iter().map(|instant| crate::temporal::tooltip_header_date(context, instant.date, Some(unit)).map_err(diag::err_internal)).collect::<Result<Vec<_>, _>>()?
        }
        _ => Vec::new(),
    };
    let layer_buckets = layer_instants.iter().map(|(text, instant, _)| ((*text).clone(), instant.iso.clone())).collect();
    let layer_headers = layer_instants.into_iter().map(|(text, _, header)| (text.clone(), header)).collect();
    let bands = DateBands { keys: keys(&all), headers: placed_x.header.clone(), label_headers, bucket_headers: Vec::new(), domain, layer_buckets, layer_headers, layer_off_start: HashSet::new() };
    Ok((bands, PointBars { width, paired: folded || !gaps.is_empty(), grouped, padding: bars.pad.min(1.0), instants: !folded }, nan))
}

/// A bar's x as the scale it stands on places each row, and what its hover opens with.
struct XPlaced {
    scale: ScaleKind,
    at: Vec<Option<Pos>>,
    header: Vec<String>,
}

/// What the engine's continuous arm asks of a bar's shape (`continuous.rs::continuous_x_shape_ok`), stated once for
/// the bind: one colorless, unstacked series with no value labels, on an x scale the author left
/// untouched (linear, no domain; the Prelude refuses `nice: false` by name, so no field carries it), its value axis baked on the
/// right.
pub struct ContinuousXShape {
    pub colorless: bool,
    pub stack_none: bool,
    pub labels_off: bool,
    pub x_scale_untouched: bool,
    pub y_right_baked: bool,
}

impl ContinuousXShape {
    pub fn holds(&self) -> bool {
        self.colorless && self.stack_none && self.labels_off && self.x_scale_untouched && self.y_right_baked
    }
}

/// Whether a bar on a numeric x stands on the engine's continuous arm (`continuous.rs::continuous_x_gate`): a vertical
/// bar of [`ContinuousXShape`] over at least two distinct drawn x values. The engine draws any other shape as a band whose
/// categories are the numbers, labeled in the quantitative channel's tabular face (`Prelude::x_numbers_on_a_band`). An authored
/// x scale is not named here: the band's axis walk refuses it. A row with a null x draws no bar there and holds no place in the
/// domain.
fn continuous_x(chart: &BarChart, p: &Prelude<'_>, orient: Orient, wide: bool, dataset: &Dataset) -> Result<bool, Diagnostic> {
    let (lo, hi) = drawn_x_extent(p, dataset);
    // Resolve bakes tick values unless the ladder is the plot's to pick: an independent panel's or a log axis's (`domain::scale_for`).
    let independent = chart.cartesian.multiples.as_ref().is_some_and(|multiples| multiples.scale == MultiplesScale::Independent);
    let y_baked = !independent && !p.y_scale.is_log() && (p.y_ladder.values()?.is_some() || cartesian::count(&p.y_ladder)?.is_some());
    let shape = ContinuousXShape {
        // A list `y:` colors by measure, so it is drawn on a band, as a `color:` is.
        colorless: chart.cartesian.color.is_none() && !wide,
        stack_none: stack_of(chart) == StackMode::None,
        labels_off: !labels_drawn(chart.style.marks.bar.labels.visible()),
        x_scale_untouched: p.x_scale == ValueScale::Linear && !p.x_ladder.domain_set() && !matches!(p.x_ladder.x_type(), Some("nominal" | "ordinal")),
        y_right_baked: p.y_ladder.side(true, "bar")? == bound::Side::Right && y_baked,
    };
    // A support table's strip rides the band arm (`bar/layout.rs`: the continuous arm runs only with none), the numbers its categories.
    Ok(orient == Orient::Vertical && shape.holds() && lo < hi && p.x_ladder.labels_format().is_some() && chart.cartesian.support_table.is_none())
}

/// The least and greatest x of the rows that draw a bar (`continuous.rs`: a row with no y or no x draws none).
fn drawn_x_extent(p: &Prelude<'_>, dataset: &Dataset) -> (f64, f64) {
    dataset.rows.iter().filter_map(|row| row_num(row, p.x_field).filter(|_| row_num(row, p.y_field).is_some())).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)))
}

/// A bar on a numeric x (`bar/continuous.rs`): each row stands at its number, on a scale whose domain only layout
/// can settle ([`PaddedAxis`]), and its bar is as wide as the law says over the closest pair of x values.
fn numeric_axis(chart: &BarChart, p: &Prelude<'_>, placed: &Placed<'_>, dataset: &Dataset, layer_texts: &[String]) -> Result<(XPlaced, NumericBars), Diagnostic> {
    let context = placed.context;
    let x_field = p.x_field;
    let (lo, hi) = drawn_x_extent(p, dataset);
    // Every layer's own x joins the scale's domain (Vega-Lite unions each layer's x field); the bars stay where their numbers stand.
    let (lo, hi) = layer_texts.iter().filter_map(|text| text.parse::<f64>().ok()).fold((lo, hi), |(lo, hi), x| (lo.min(x), hi.max(x)));
    let raw = Extent::new(lo, hi).map_err(bound::Invalid::within("bar"))?;
    let format = axis_format(&p.x_ladder, p.formats(context))?;
    let labeling = cartesian::axis_labeling(&p.x_ladder, placed, "bar", true, true, &format, false, None)?;
    let count = cartesian::count(&p.x_ladder)?.and_then(Count::authored);
    let domain = ValueDomain { scale: ValueScale::Linear, extent: raw, zero: Zero::Free, headroom: 0.0, authored: None, ladder: p.x_ladder.min_step().map_or(Ladder::Counted(count), |min_step| Ladder::BySize { min_step: Some(min_step), count }), min: None, max: None, bounds: Bounds { extent: raw, reason: BoundsReason::Fitted }, gutter: None };
    let mark = &chart.style.marks.bar;
    let padding = p.x_ladder.padding().ok_or_else(|| diag::err_internal("the theme states the x axis's `scale.padding`"))?;
    let axis = PaddedAxis { axis: cartesian::value_axis(domain, format, labeling, false)?, pad: pad_px(mark.size, mark.max_size, padding), rounding: bound::PaddedRounding::Niced, tear: None, cut: None };
    // The closest pair reads the x column alone, whatever each row's y.
    let min_step = crate::plot::bar_width::min_gap(dataset.rows.iter().filter_map(|row| row_num(row, x_field)));
    // A number x the query declares a format for heads its hover in that format, as a line's does.
    let numbers: Vec<f64> = dataset.rows.iter().filter_map(|row| row_num(row, x_field)).collect();
    let header_format = p.x_header_format(context, &numbers)?;
    let locale = &context.number_locale;
    let tooltip_header = dataset.rows.iter().map(|row| match (&header_format, row_num(row, x_field)) {
        (Some(own), Some(value)) => own.paint(locale, value),
        _ => Ok(row_str(row, x_field)),
    }).collect::<Result<Vec<String>, _>>()?;
    let at = dataset.rows.iter().map(|row| row_num(row, x_field).map(Pos::Num)).collect();
    Ok((XPlaced { scale: ScaleKind::Padded(axis), at, header: tooltip_header }, NumericBars { width: ContinuousWidth::ladder(mark.size, mark.gap, mark.min_size, mark.max_size), min_step }))
}

/// The rows of a dated band's chart whose x reads as a date, in row order. A band keeps any other value as a category
/// after the dates (`vertical.rs`), but the gap fill's buckets replace the domain, so such a row stands in no band and
/// draws nothing; only a value the axis cannot print refuses.
fn dated_rows(context: &Context, id: &ChartId, x_field: &str, dataset: &Dataset, rewritten: &HashMap<String, String>) -> Result<Vec<bool>, Diagnostic> {
    let mut reader = TimeAxis::new(context.clone(), TimeGrain::default(), rewritten.clone());
    dataset
        .rows
        .iter()
        .map(|row| match reader.add(&row_str(row, x_field)) {
            Ok(()) => Ok(true),
            Err(Unreadable::NotADate(_)) => Ok(false),
            Err(outside) => Err(outside.diagnostic(id.as_str(), x_field, "bar")),
        })
        .collect()
}

/// Json cells read in order, each by its own type: an
/// integer, or four-digit text, in 1700..=2100.
fn json_years<'a>(mut cells: impl Iterator<Item = &'a Value>) -> bool {
    cells.all(|cell| match cell {
        Value::Number(n) => n.as_i64().is_some_and(|n| (1700..=2100).contains(&n)),
        Value::String(text) => is_year_text(text.strip_suffix('\n').unwrap_or(text)),
        _ => false,
    })
}

/// `domain.rs::build_cat_domain`'s `CatOrder::ValueDesc`: the categories by the sum of their rows'
/// values, largest first, a null value adding nothing (Vega's `sum`); ties keep their order.
fn value_descending(categories: BandDomain, xs: &[Key], ys: &[Key]) -> Result<BandDomain, Diagnostic> {
    let mut sums: HashMap<&Key, f64> = HashMap::new();
    for (x, y) in xs.iter().zip(ys) {
        *sums.entry(x).or_insert(0.0) += value(y)?.unwrap_or(0.0);
    }
    let mut order: Vec<(Key, String)> = categories.keys().iter().cloned().zip(categories.text().iter().cloned()).collect();
    order.sort_by(|(a, _), (b, _)| sums[b].total_cmp(&sums[a]));
    let (keys, text) = order.into_iter().unzip();
    BandDomain::new(keys, text).map_err(bound::Invalid::within("bar"))
}

/// A horizontal bar's hover header per row: the date its x cell reads as, at the grain the dates detect (`tooltip_header_text`),
/// or `None` where the cells read as no standard date and the header is the category text.
fn horizontal_heads(context: &Context, x_texts: &[String], x_field: &str, schema: &ColumnTypes, formats: crate::formats::Formats<'_>) -> Result<Option<Vec<String>>, Diagnostic> {
    let mut seen = HashSet::new();
    let distinct: Vec<String> = x_texts.iter().filter(|text| seen.insert(text.as_str())).cloned().collect();
    let strs: Vec<&str> = distinct.iter().map(String::as_str).collect();
    let axis = TimeAxis::over(context.clone(), &distinct);
    let unit = crate::temporal::detect_time_unit(&axis.dates(&distinct));
    // The header is the category text only where the domain detects no grain and reads as no standard date (`tooltip_header_text`).
    if unit.is_none() && !crate::temporal::x_is_standard_date(schema, x_field, &strs).map_err(diag::err_internal)? {
        return Ok(None);
    }
    let spec = time::redefined_grain_format(unit, formats)?;
    x_texts
        .iter()
        .map(|text| {
            // A row with no date is an error (`contract.rs`: `tooltip header: unparsed date`).
            let date = axis.date(text).ok_or_else(|| diag::err_date_axis_value_unparsed("bar", text.as_str()))?;
            match &spec {
                Some(spec) => Ok(crate::time_format::AuthoredTimeFormat::parse(context, "bar", Some(spec)).map_err(diag::err_internal)?.expect("bind validated the header format").text(context, date.0, date.1, date.2)),
                None => crate::temporal::tooltip_header_date(context, date, unit).map_err(diag::err_internal),
            }
        })
        .collect::<Result<Vec<_>, Diagnostic>>()
        .map(Some)
}

/// Where each band of a horizontal bar's date categories falls in time: the categories stand in the order the bars sort to, and
/// `first` and `last` read them by date.
fn date_ranks(context: &Context, categories: &BandDomain) -> Vec<usize> {
    let texts = categories.listed();
    let axis = TimeAxis::over(context.clone(), &texts);
    let dates: Vec<_> = texts.iter().map(|text| axis.date(text)).collect();
    let mut order: Vec<usize> = (0..dates.len()).collect();
    order.sort_by_key(|&band| dates[band]);
    let mut ranks = vec![0; dates.len()];
    for (rank, band) in order.into_iter().enumerate() {
        ranks[band] = rank;
    }
    ranks
}

/// A horizontal bar's date categories, each labeled as `horizontal.rs`'s `date_text` does: through the authored time format, else
/// in the grain the dates detect; text that reads as no date, or that an authored label expression rewrites, prints verbatim.
/// A vertical bar's ungrained dates (`detects` false) print verbatim unless the axis authors a format (`vertical.rs`: `raw_date_format`).
#[allow(clippy::too_many_arguments)]
fn date_labeled(context: &Context, categories: BandDomain, (detects, expr): (bool, bool), authored: Option<String>, fiscal_start: Option<bound::Month>, x_field: &str, schema: &ColumnTypes, formats: crate::formats::Formats<'_>) -> Result<BandDomain, Diagnostic> {
    let texts: Vec<String> = categories.text().to_vec();
    let strs: Vec<&str> = texts.iter().map(String::as_str).collect();
    if expr || !crate::temporal::x_is_standard_date(schema, x_field, &strs).map_err(diag::err_internal)? {
        return Ok(categories);
    }
    let axis = TimeAxis::over(context.clone(), &texts);
    let unit = crate::temporal::detect_time_unit(&axis.dates(&texts)).filter(|_| detects);
    // The board's redefined `date_<grain>` stands in for the grain's default where the axis authors no format (`axis_time_format`).
    let authored = match authored {
        Some(spec) => Some(spec),
        None if detects => time::redefined_grain_format(unit, formats)?,
        None => None,
    };
    let authored = crate::time_format::AuthoredTimeFormat::parse(context, "bar", authored.as_deref()).map_err(diag::err_internal)?;
    // A month or quarter axis read in time order names its year once, on the earliest row and at each year start; rows in any other
    // order have no year boundary to read, so each names its own.
    let dates = axis.dates(&texts);
    let civils = dates.civils();
    let in_time_order = civils.windows(2).all(|pair| pair[0] <= pair[1]) || civils.windows(2).all(|pair| pair[0] >= pair[1]);
    if let (None, true, Some(unit @ (crate::temporal::TimeUnit::YearMonth | crate::temporal::TimeUnit::YearQuarter))) = (&authored, in_time_order, unit) {
        let fiscal = fiscal_start.map_or(1, |month| month.get());
        let dated = dates.dated();
        let anchor = crate::temporal::chronological_first(&civils, &(0..civils.len()).collect::<Vec<_>>());
        let mut labels = texts.clone();
        for (position, (index, (y, m, d))) in dated.into_iter().enumerate() {
            let (row1, row2) = crate::temporal::format_label(context, y, m, d, unit, position == anchor, fiscal).map_err(diag::err_internal)?;
            labels[index] = [row1, row2].join(" ").trim_end().to_string();
        }
        return Ok(BandDomain::new(categories.keys().to_vec(), labels).map_err(bound::Invalid::within("bar"))?.with_keyed_dates());
    }
    let labels = texts
        .iter()
        .map(|text| {
            let (y, m, d) = axis.date(text).ok_or_else(|| diag::err_internal(format!("the time axis read every x, but not {text:?}")))?;
            match (&authored, unit) {
                (Some(format), _) => Ok(format.text(context, y, m, d)),
                (None, Some(unit)) => crate::temporal::vl_default_format(context, y, m, d, unit).map_err(diag::err_internal),
                (None, None) => Ok(text.clone()),
            }
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    Ok(BandDomain::new(categories.keys().to_vec(), labels).map_err(bound::Invalid::within("bar"))?.with_keyed_dates())
}

/// The border's ink: `None` for `none`.
fn border_ink(bar: &BarMarkStyle) -> Result<Option<String>, Diagnostic> {
    let color = bar.border.color.as_ref();
    if color == "none" {
        return Ok(None);
    }
    // Normalize settles every token into a color, `theme.background` into the canvas.
    let parsed = color::parse_css_color(color).map_err(|e| diag::err_internal(format!("a bar border color is a color: {e}")))?;
    Ok(Some(hex(parsed)))
}

/// The color a reader sees on each layer's mark: an outline-only bar layer is read by its border, any other by
/// the ink its claimant took.
pub(crate) fn seen_inks<'a>(placed: &Placed<'_>, layers: impl Iterator<Item = Layer<'a>>, claimants: &[layers::Claimant]) -> Result<Vec<Option<String>>, Diagnostic> {
    layers
        .zip(claimants)
        .map(|(layer, claimant)| match layer {
            Layer::Bar(bar) => {
                let style = plain_bar_style(&layer_bar_marks(placed, bar)?)?;
                Ok(match (style.opacity, style.outline) {
                    (Some(0.0), Some((border, _))) => Some(border),
                    _ => claimant.ink.ink.clone(),
                })
            }
            _ => Ok(claimant.ink.ink.clone()),
        })
        .collect()
}

/// A bar mark before any chart law splits or piles it: the band share, corner radius, outline
/// (the border, where it has a width) and opacity, uncapped,
/// one column, one series.
pub(crate) fn plain_bar_style(bar: &BarMarkStyle) -> Result<BarStyle, Diagnostic> {
    let ink = border_ink(bar)?;
    let outline = ink.clone().filter(|_| bar.border.width > 0.0).map(|ink| (ink, bar.border.width));
    let opacity = match bar.opacity {
        Engine::Value(opacity) => Some(opacity),
        Engine::Rule(_) => None,
    };
    Ok(BarStyle {
        band_width: bar.band_width,
        gap: bar.gap,
        size: None,
        max_size: None,
        radius: bar.border.radius,
        outline,
        opacity,
        padding_inner: 0.0,
        padding_outer: 0.0,
        column_steps: None,
        groups: None,
        collapsed: false,
        columns_among: None,
        swatch_stroke: bar.border.color.as_ref().to_string(),
        patches: HashMap::new(),
        sign_layers: false,
        ranged: false,
        stack: None,
        double_stroke: true,
        folded: false,
        labels: Vec::new(),
        xray_values: None,
        xray_shares: Box::default(),
        link_open: LinkOpen::Page,
        flat: false,
        time: None,
        numeric: None,
        point: None,
        torn: None,
        off_chart: None,
        height: None,
        ribbons: None,
        max_thickness: None,
        names_above: false,
    })
}

/// `style` as a horizontal bar draws it with its names above its bars: each category a row `NAME_ABOVE_ROW_PX` tall whose bar fills the
/// band the name leaves, and the plane's first name hangs above it.
fn names_above_style(above: bool, style: BarStyle) -> BarStyle {
    if !above {
        return style;
    }
    let name_room = crate::plot::bar_width::NAME_ABOVE_ROW_PX - crate::plot::bar_width::NAME_ABOVE_BAR_PX;
    BarStyle { band_width: 1.0, padding_inner: name_room / crate::plot::bar_width::NAME_ABOVE_ROW_PX, padding_outer: 0.0, names_above: true, ..style }
}

/// The bar mark: the chart's total `marks.bar`. A band split into `column_steps` columns pads
/// as the grouped style says; any other band has no padding.
fn bar_style(chart: &BarChart, column_steps: Option<f64>, (sign_layers, ranged): (bool, bool), stack: Option<Box<BarStack>>, labels: Vec<BarLabels>, (link_open, time, numeric): (LinkOpen, Option<TimeBars>, Option<NumericBars>), point: Option<&PointBars>) -> Result<BarStyle, Diagnostic> {
    let bar = &chart.style.marks.bar;
    let (padding_inner, padding_outer) = match (column_steps, point) {
        (_, Some(PointBars { padding, grouped, .. })) => (if *grouped { 0.0 } else { 1.0 }, *padding),
        (Some(_), None) => (chart.style.grouped.padding_inner, chart.style.grouped.padding_outer),
        (None, None) => (0.0, 0.0),
    };
    let double_stroke = stack.as_ref().is_none_or(|stack| stack.colorless) && !ranged && numeric.is_none() && !point.is_some_and(|point| point.instants) && !time.as_ref().is_some_and(|time| matches!(time.sizing, TimeSizing::Instant { .. }));
    let cap = |length: Length| match length {
        Length::Px(px) => bound::Cap::Px(px.get()),
        Length::Percent(percent) => bound::Cap::Percent(percent),
    };
    let max_thickness = chart
        .style
        .max_thickness
        .as_ref()
        .filter(|_| chart.cartesian.multiples.is_none() && bar.size.is_none() && bar.max_size.is_none())
        .map(|cap_of| bound::MaxThickness { horizontal: cap(cap_of.horizontal.0), vertical: match cap_of.vertical { VerticalCap::Capped(length) => Some(cap(length)), VerticalCap::Uncapped => None } });
    Ok(BarStyle { max_thickness, size: bar.size, max_size: bar.max_size, padding_inner, padding_outer, column_steps, collapsed: false, sign_layers, ranged, stack, double_stroke, labels, link_open, time, numeric, ..plain_bar_style(bar)? })
}

/// What each distinct value of `ends` prints as a cap or an off-chart label, through `paint`: the bars' own format, whatever
/// template or `field:` the value labels take (`label_text`).
fn end_texts(paint: impl Fn(f64) -> Result<String, Diagnostic>, ends: impl Iterator<Item = f64>) -> Result<Vec<(f64, String)>, Diagnostic> {
    let mut texts: Vec<(f64, String)> = Vec::new();
    for end in ends {
        if !texts.iter().any(|(value, _)| *value == end) {
            texts.push((end, paint(end)?));
        }
    }
    Ok(texts)
}

/// A text layer's face: the family and size it is measured and painted in, and the color, weight and slant its font
/// authors.
#[derive(Clone)]
struct Face {
    family: String,
    features: Vec<String>,
    size: f64,
    color: Option<String>,
    weight: Option<FontWeightValue>,
    slant: Option<FontSlant>,
    /// The color asked for was `series`, which is no paint: each outside value takes its series' ink.
    series: bool,
}

/// A stack total's face: its font is whole (`total_label.font` inherits `charts.font`), so it paints every leaf.
fn total_face(placed: &Placed) -> Face {
    whole_face(&placed.style.charts.bar.marks.bar.total_label.font)
}

/// `font` as a face, every leaf painted.
fn whole_face(font: &FontStyle) -> Face {
    Face { family: font.family.as_ref().to_string(), features: font.features.iter().map(|tag| tag.as_ref().to_string()).collect(), size: font.size, color: Some(font.color.as_str().to_string()), weight: Some(font.weight.clone()), slant: Some(font.style), series: false }
}

/// The value labels' face: the walked font's family and size, and the color, weight and slant as the author set them
/// on bar labels (the engine reads no `case` or `decoration` on a bar label): the chart's own, its named font
/// expanded as compile expands it (`expand_named_fonts`), then the theme and board layers' family then global bar
/// marks (`Resolved::folded`, expanded, before the walk links the text mark's font in). The engine's label font is only
/// what bar labels set (`MarkLabelsStyle.font` takes no parent from `marks.text.font`), so an inherited leaf is not
/// authored.
fn label_face(chart: &BarChart, placed: &Placed) -> Result<Face, Diagnostic> {
    let font = chart.style.marks.bar.labels.labels.font.as_ref().expect("the walked style fills a bar label's font from the text mark");
    face_of(font, placed.own.charts.bar.marks.bar.labels.labels.font.as_ref(), placed)
}

/// The gray a value off its bar reads in: the point labels' own, where the theme states one.
fn off_bar_ink(placed: &Placed) -> Result<String, Diagnostic> {
    match placed.style.charts.marks.point.labels.font.as_ref().and_then(|font| font.color.as_ref()) {
        Some(Engine::Value(color)) if color.as_str() != "series" => Ok(color.as_str().to_string()),
        _ => placed.label_ink(),
    }
}

/// The face of labels whose walked font is `font` and whose own tier's patch is `own_patch`.
fn face_of(font: &FontStyle, own_patch: Tri<&<FontStyle as Leaf>::Patch>, placed: &Placed) -> Result<Face, Diagnostic> {
    type Patch = <FontStyle as Leaf>::Patch;
    let own = match own_patch {
        Tri::Value(font) => {
            let extends = match font.extends.as_ref() { Tri::Value(name) => Some(name), Tri::Null | Tri::Unset => None };
            let named = named_font(extends, &placed.style.fonts, "style.marks.bar.labels.font")?;
            let (color, weight) = rule_font(extends, font.color.as_ref(), font.weight.as_ref(), &placed.style.fonts, "style.marks.bar.labels.font")?;
            let slant = font.style.as_ref().copied().or(named.and_then(|named| named.style));
            (color.map_or(Tri::Unset, Tri::Value), weight.map_or(Tri::Unset, Tri::Value), slant.map_or(Tri::Unset, Tri::Value))
        }
        Tri::Null => (Tri::Null, Tri::Null, Tri::Null),
        Tri::Unset => (Tri::Unset, Tri::Unset, Tri::Unset),
    };
    let folded = &placed.scope.folded.charts;
    let tiers = [&folded.bar.marks.bar, &folded.marks.bar].map(|bar| bar.labels.labels.font.as_ref());
    fn leaf<'a, T: Clone>(own: Tri<&'a T>, tiers: &[Tri<&'a Patch>], read: fn(&'a Patch) -> Option<&'a T>) -> Option<T> {
        let folded = tiers.iter().map(|font| match *font {
            Tri::Value(font) => read(font).map_or(Tri::Unset, Tri::Value),
            Tri::Null => Tri::Null,
            Tri::Unset => Tri::Unset,
        });
        first_set(std::iter::once(own).chain(folded)).cloned()
    }
    let color = leaf(own.0.as_ref(), &tiers, |font| font.color.as_ref());
    let weight = leaf(own.1.as_ref(), &tiers, |font| font.weight.as_ref());
    let slant = leaf(own.2.as_ref(), &tiers, |font| font.style.as_ref());
    Ok(Face { family: font.family.as_ref().to_string(), features: font.features.iter().map(|tag| tag.as_ref().to_string()).collect(), size: font.size, color: color.as_ref().map(|color| color.as_str().to_string()).filter(|color| color != "series"), weight, slant, series: color.is_some_and(|color| color.as_str() == "series") })
}

/// What a bar's label layers read off its bind: the rows and their values, the drawn datums (a stack's carry their
/// segments), the stack, the stack's series baseline first and the color series.
struct Labeled<'a> {
    ordered: bool,
    /// The render is a hover page: preferred anchors thin its labels, which a static render prints in full.
    page_runtime: bool,
    /// Where a numeric x's columns stand, zero clamped into the value domain: a positive bar's `above` label never rests below it.
    numeric_floor: Option<f64>,
    /// The x is a time scale: its datums stand at instants, not on a band.
    /// Each row's column by the rank of its position, where the bars stand on a time or number scale.
    time_ranks: Option<&'a [usize]>,
    chart: &'a BarChart,
    placed: &'a Placed<'a>,
    rows: &'a [Map<String, Value>],
    ys: &'a [Option<f64>],
    datums: &'a [Datum],
    stack: Option<&'a Stack>,
    /// Each row's facet panel: a stack's columns are a panel's bands, panel by panel.
    panel_of_row: &'a [usize],
    bands: usize,
    /// The bars a `group:` sets in each band, and each row's: a pile is a panel's band's group's.
    groups: usize,
    group_of_row: &'a [usize],
    /// A ranged bar's orientation: its datums are sorted into direction layers, so its labels follow the rows (vertical)
    /// or the bands (horizontal) instead (`plain_rows`).
    ranged: Option<Orient>,
    /// A date span prints each bar's length in this unit.
    duration: Option<crate::duration::DurationUnit>,
    stack_order: Option<&'a [String]>,
    /// The bars are columns.
    upright: bool,
    colors: Option<&'a cartesian::ColorSeries>,
    locale: &'a crate::formats::locale::NumberLocale,
    formats: crate::formats::Formats<'a>,
    /// A list `y:`'s bars carry no value labels in the engine (`authored_labels` reads none of a wide chart), whatever the chart authors.
    folded: bool,
    /// The stages of a colorless bar joined by ribbons: its labels read their percents against them.
    stages: Option<Stages>,
    /// Where each band's date falls in time, for a horizontal bar's date categories, which stand in the order the bars sort to:
    /// `first` and `last` anchor to the date, not the band.
    date_ranks: Option<Vec<usize>>,
}

/// The divisors of a funnel's labels (`funnel_stages`), by band: `percent_of_first` reads against the first stage, which has
/// none when it is 0 or absent, and `percent_of_previous` against the stage before (the first stage's own); a stage whose
/// divisor is 0 or absent has no entry, so only a template that names its percent errs.
struct Stages {
    first: Option<f64>,
    previous: HashMap<usize, f64>,
}

impl Stages {
    /// Each band's stage is the measure of the first row standing on it.
    fn of(bands: usize, row_bands: impl Iterator<Item = usize>, ys: &[Option<f64>]) -> Self {
        let mut values: Vec<Option<Option<f64>>> = vec![None; bands];
        for (row, band) in row_bands.enumerate() {
            values[band].get_or_insert(ys[row]);
        }
        let (first, previous) = value_labels::stage_divisors(&values.into_iter().map(Option::flatten).collect::<Vec<_>>());
        Stages { first, previous: previous.into_iter().collect() }
    }
}

/// A stack column's up and down sums, each with a datum standing in it.
type Sums<'a> = [Option<(&'a Datum, f64)>; 2];

impl Labeled<'_> {
    /// The stack column of `band` in row `row`'s facet panel.
    fn column(&self, row: usize, band: usize) -> usize {
        (self.panel_of_row[row] * self.bands + band) * self.groups + self.group_of_row[row]
    }

    /// The column a datum's bar stands in: its band, or the rank of its instant among the bars' on a time scale.
    fn band(&self, datum: &Datum) -> usize {
        match (&datum.x, self.time_ranks) {
            (Pos::Band(band), _) => *band,
            (_, Some(ranks)) => ranks[datum.row.0],
            _ => unreachable!("a bar stands on a band"),
        }
    }

    /// The position `first` and `last` read a datum at: its band's place among the dates, else its column.
    fn anchor_at(&self, datum: &Datum) -> usize {
        match &self.date_ranks {
            Some(ranks) => ranks[self.band(datum)],
            None => self.band(datum),
        }
    }

    /// The series a datum's label is anchored within: its facet panel's, and its color's.
    fn series_key(&self, datum: &Datum) -> String {
        format!("{}/{}", self.panel_of_row[datum.row.0], datum.series)
    }

    /// A stacked datum's slot in the pile, baseline first.
    fn slot(&self, datum: &Datum) -> Option<usize> {
        let (order, colors) = (self.stack_order?, self.colors?);
        order.iter().position(|name| *name == colors.series[datum.series].display)
    }

    /// The defined datums in the order the engine labels them: a ranged bar's rows (vertical) or bands (horizontal),
    /// whatever order its direction layers paint in.
    fn labeled_order(&self, colored: bool) -> Vec<&Datum> {
        let mut defined: Vec<&Datum> = self.datums.iter().filter(|datum| datum.defined).collect();
        match (self.ranged, colored) {
            (Some(Orient::Vertical), _) | (None, true) => defined.sort_by_key(|datum| datum.row.0),
            (Some(Orient::Horizontal), _) => defined.sort_by_key(|datum| self.band(datum)),
            (None, false) => {}
        }
        defined
    }

    /// The defined datums in row order.
    fn by_row(&self) -> Vec<&Datum> {
        let mut defined: Vec<&Datum> = self.datums.iter().filter(|datum| datum.defined).collect();
        defined.sort_by_key(|datum| datum.row.0);
        defined
    }

    /// The text of the label of `datum` reading `value`: the template's line, else `field:`'s cell, else `value`
    /// in `format`; `None` prints a blank mark.
    fn text(&self, context: &Context, datum: &Datum, value: f64, sign: Option<char>, format: &ResolvedFormat, field_is_text: bool) -> Result<Option<String>, Diagnostic> {
        let labels = &self.chart.style.marks.bar.labels;
        let row = &self.rows[datum.row.0];
        if let Some(source) = &labels.template {
            let mut names = vec![("value", value)];
            if let Some(stages) = &self.stages {
                names.extend(stages.first.map(|first| ("percent_of_first", value / first)));
                names.extend(stages.previous.get(&self.band(datum)).map(|previous| ("percent_of_previous", value / previous)));
            }
            let line = value_labels::template_line(context, self.formats, "bar", source, row, &names).map_err(|e| value_labels::template_failure("bar", self.placed.public_id, e))?;
            return Ok(Some(line));
        }
        match &labels.labels.base.field {
            Some(field) => value_labels::field_text(row.get(field), field, field_is_text, |number| format.paint_label(self.locale, number).map_err(String::from)).map_err(Diagnostic::refused),
            // A ranged bar's change leads with its sign (`label_text`).
            None => Ok(Some(match sign {
                Some(sign) => format!("{sign}{}", format.paint_house(self.locale, value)?),
                None => format.paint_label(self.locale, value)?,
            })),
        }
    }

    /// The mean of the measures of the rows `row`'s panel holds, which `middle_aligned` halves (`LabelSpec::new`).
    fn mean(&self, row: usize) -> f64 {
        let panel = self.panel_of_row[row];
        let measures: Vec<f64> = self.ys.iter().zip(self.panel_of_row).filter(|(_, own)| **own == panel).filter_map(|(y, _)| *y).collect();
        if measures.is_empty() { 0.0 } else { measures.iter().sum::<f64>() / measures.len() as f64 }
    }

    /// One site per pile, at its total: taken from the pile's first segment by stack order, baseline first, then row
    /// (`total_sites`), and kept where `keep` holds for its band.
    fn total_sites(&self, format: &ResolvedFormat, keep: impl Fn(usize) -> bool) -> Result<Vec<LabelSite>, Diagnostic> {
        self.piles(keep)
            .into_iter()
            .map(|(datum, total)| Ok(LabelSite { row: datum.row, value: total, segment: None, anchor: None, span: None, text: Some(format.paint_label(self.locale, total)?), aria: LabelAria::Bar, mean: self.mean(datum.row.0), off_chart: false }))
            .collect()
    }

    /// A column stack holding values on both sides of zero has no one total to print (its net reads as neither side's
    /// sum): its up sum and its down sum instead, for each panel's first, last, tallest and lowest columns. `None` off
    /// such a stack.
    fn signed_totals(&self) -> Option<Vec<(&Datum, f64)>> {
        let zero = self.stack.is_some_and(|stack| stack.mode() == StackMode::Zero);
        let both = self.ys.iter().flatten().any(|y| *y > 0.0) && self.ys.iter().flatten().any(|y| *y < 0.0);
        if !(zero && both && self.upright) {
            return None;
        }
        // Each column's up and down sums, under a datum that stands in it.
        let mut columns: Vec<Sums> = Vec::new();
        let mut at = HashMap::new();
        let mut ranked = self.by_row();
        ranked.sort_by_key(|datum| self.slot(datum));
        for datum in ranked {
            let value = self.ys[datum.row.0].unwrap_or(0.0);
            let column = *at.entry(self.column(datum.row.0, self.band(datum))).or_insert_with(|| {
                columns.push([None, None]);
                columns.len() - 1
            });
            if value != 0.0 {
                let sum = columns[column][usize::from(value < 0.0)].get_or_insert((datum, 0.0));
                sum.1 += value;
            }
        }
        let key = |sums: &Sums| sums.iter().flatten().next().map(|(datum, _)| (self.panel_of_row[datum.row.0].to_string(), self.anchor_at(datum)));
        let points = |side: usize| columns.iter().filter_map(|sums| key(sums).map(|(panel, anchor)| (panel, anchor, sums[side].map_or(0.0, |sum| sum.1)))).collect::<Vec<_>>();
        let mut picked = value_labels::anchored_points(&[LabelAnchor::First, LabelAnchor::Last, LabelAnchor::Max], &points(0), value_labels::Reading::Marks).picked;
        picked.extend(value_labels::anchored_points(&[LabelAnchor::Min], &points(1), value_labels::Reading::Marks).picked);
        Some(columns.iter().filter(|sums| key(sums).is_some_and(|key| picked.contains(&key))).flat_map(|sums| sums.iter().flatten().copied()).collect())
    }

    /// Each pile kept where `keep` holds for its band, as its first segment by stack order and its total.
    fn piles(&self, keep: impl Fn(usize) -> bool) -> Vec<(&Datum, f64)> {
        let mut marked = HashSet::new();
        let mut ranked = self.by_row();
        ranked.sort_by_key(|datum| self.slot(datum));
        ranked
            .into_iter()
            .filter(|datum| {
                let band = self.band(datum);
                marked.insert(self.column(datum.row.0, band)) && keep(band)
            })
            .map(|datum| (datum, self.stack.expect("a total site is a stack's").total(self.column(datum.row.0, self.band(datum)))))
            .collect()
    }
}

/// A label's format: its own `format:` over the measure axis's, and whether it labels a stage (a ribboned bar's).
/// The third argument is the values of a run of labels on every mark (`None`: not a run); a run beside a house SI axis
/// comes back for layout to decide.
type LabelFormat<'a> = dyn for<'f> Fn(Option<&'f board_model::primitives::NumberTimeFormatSpec>, bool, Option<&'f [f64]>) -> Result<(ResolvedFormat, Option<LabelRun>), Diagnostic> + 'a;

/// The text layers over a bar, in the engine's paint order (`value_label_layers`): the authored labels (on a stack's
/// anchors, the totals of the piles they pick), or the genuine-zero labels where none are authored; then a stack's
/// `total_label`. `labels.stacked: false` leaves a stack's segments unlabeled. `label_format` is a label's own format
/// over the measure axis's.
/// The second is the x-ray's segment values (`BarStyle.xray_values`), where `xray` gives its face. Only a hover page thins values
/// to a theme's preferred anchors; an author's own `preferred` thins them everywhere.
/// The third is a 100% stack's two-line form and hovered totals (`BarStyle.xray_shares`), the totals only on a page that ships the hover runtime.
fn label_layers(context: &Context, l: &Labeled, label_format: &LabelFormat<'_>, colored: bool, mixed_stack: bool, named: bool, xray: Option<Face>) -> Result<(Vec<BarLabels>, Option<BarLabels>, XrayShares), Diagnostic> {
    // A labeled line layer over the stacks restates the totals its line crosses; so does a constant line that names itself (`named`).
    let restated = named || drawn_layers(l.chart).into_iter().any(|layer| matches!(layer, Layer::Line(_)) && value_labels::layer_asks(layer));
    let bar = &l.chart.style.marks.bar;
    let labels = &bar.labels;
    let stacked = l.stack_order.is_some();
    let visible = labels.visible();
    let drawn = labels_drawn(visible) && !(stacked && labels.stacked == Engine::Value(false)) && !l.folded;
    let offset = |pixels: &Engine<i32, Auto>| match pixels {
        Engine::Value(pixels) => Some(f64::from(*pixels)),
        Engine::Rule(_) => None,
    };
    let neutral = l.placed.label_ink()?;
    let rest = off_bar_ink(l.placed)?;
    let layer = |kind, position, (dx, dy), face: Face, stacked, sites| BarLabels {
        funnel: false,
        kind,
        position,
        dx,
        dy,
        family: face.family,
        features: face.features,
        size: face.size,
        color: face.color,
        neutral: neutral.clone(),
        rest: rest.clone(),
        board_ink: l.placed.ink().map(str::to_string),
        weight: face.weight,
        slant: face.slant,
        stacked,
        sites,
        run: None,
        kept: None,
        inside_only: false,
        anchors_only: false,
        restated: false,
        asked: l.placed.asks_labels,
        series_ink: face.series,
    };
    let offsets = (offset(&labels.labels.base.dx), offset(&labels.labels.base.dy));
    let anchors = match visible {
        Engine::Value(LabelVisible::Anchors(anchors)) => anchors.as_slice(),
        _ => &[],
    };
    // Labels on every mark that print the measure are a run, voted by every measure value.
    let values: Vec<f64> = l.ys.iter().flatten().copied().collect();
    let run = (*visible == Engine::Value(LabelVisible::All) && labels.labels.base.field.is_none()).then_some(values.as_slice());
    let mut layers = Vec::new();
    let mut hovered = None;
    if drawn && stacked && !anchors.is_empty() {
        let (format, _) = label_format(labels.labels.base.format.as_ref(), true, None)?;
        let held: Vec<(String, usize, f64)> = l.by_row().into_iter().map(|datum| (String::new(), l.anchor_at(datum), l.stack.expect("an anchored total is a stack's").total(l.column(datum.row.0, l.band(datum))))).collect();
        let picked = value_labels::anchored_points(anchors, &held, value_labels::Reading::Marks).picked;
        let sites = l.total_sites(&format, |band| picked.contains(&(String::new(), l.date_ranks.as_ref().map_or(band, |ranks| ranks[band]))))?;
        layers.push(BarLabels { restated, ..layer(LabelKind::Total, BarLabelPosition::Above, offsets, label_face(l.chart, l.placed)?, false, sites) });
    } else if drawn {
        // A template or a date span's length prints no number in the format.
        let run = run.filter(|_| labels.template.is_none() && l.duration.is_none());
        let (format, run) = label_format(labels.labels.base.format.as_ref(), true, run)?;
        let field_is_text = labels.labels.base.field.as_ref().is_some_and(|field| value_labels::field_is_text(l.rows, field));
        // A single series paints band by band; a color split in row order, and a stack's `middle` layer, which carries no
        // stack of its own, series by series baseline first (`segment_sites`).
        let mut ordered = l.labeled_order(colored);
        if stacked && labels.position == BarLabelPosition::Middle {
            ordered.sort_by_key(|datum| l.slot(datum));
        }
        let picked = (!anchors.is_empty()).then(|| {
            let points: Vec<(String, usize, f64)> = ordered.iter().map(|datum| (String::new(), l.anchor_at(datum), datum.y1)).collect();
            value_labels::anchored_points(anchors, &points, value_labels::Reading::Marks).picked
        });
        let mut sites = Vec::new();
        let mut points = Vec::new();
        for datum in ordered.into_iter().filter(|datum| picked.as_ref().is_none_or(|picked| picked.contains(&(String::new(), l.anchor_at(datum))))) {
            // A ranged bar reads its span: a change prints its size under its sign, a bar from zero its end
            // (`SpanLabel::of`).
            let (value, span, sign) = if l.ranged.is_some() {
                let (magnitude, label) = SpanLabel::of(datum.y0, datum.y1);
                (magnitude, Some(SpanReading { start: datum.y0, end: datum.y1 }), label.lead())
            } else {
                (l.ys[datum.row.0].expect("a labeled datum is defined"), None, None)
            };
            let mut text = l.text(context, datum, value, sign, &format, field_is_text)?;
            // A date span prints its length in the chart's one unit, whatever the number format (`duration_text`), unless a field names the text.
            if let (Some(unit), None) = (l.duration, &labels.labels.base.field) {
                text = Some(unit.text(&context.number_locale, datum.y1 - datum.y0).map_err(diag::err_internal)?);
            }
            // A segment's label fits inside its span: a split center stack's both-signs one (`stack_label_spans`).
            let span_of = |slot: usize| l.stack.map(|stack| {
                let [start, end] = stack.label_span(slot, l.column(datum.row.0, l.band(datum)));
                (start, end)
            });
            let segment = l.slot(datum).and_then(span_of);
            // A colorless centered bar's label sits on its drawn span, not on a bar that starts at zero; a funnel's `middle` label
            // also fits inside it or flips past its end.
            let drawn = span_of(0).filter(|_| l.colors.is_none() && l.ranged.is_none());
            let anchor = drawn.and_then(|(start, end)| match labels.position {
                BarLabelPosition::Middle => Some((start + end) / 2.0),
                BarLabelPosition::Above | BarLabelPosition::Top => Some(if value < 0.0 { start } else { end }),
                _ => None,
            });
            let segment = segment.or(drawn.filter(|_| l.stages.is_some() && labels.position == BarLabelPosition::Middle));
            points.push((datum.row, l.series_key(datum), l.anchor_at(datum), value));
            sites.push(LabelSite { row: datum.row, value, segment, anchor, span, text, aria: LabelAria::Bar, mean: l.mean(datum.row.0), off_chart: false });
        }
        let kept = kept_rows(labels.preferred().filter(|_| l.page_runtime || l.placed.authored("preferred_labels")), points);
        let values = layer(LabelKind::Values, labels.position, offsets, label_face(l.chart, l.placed)?, stacked, sites);
        let anchors_only = l.page_runtime && l.ordered && kept.is_some();
        // A single series' values that rest may leave off read on hover, inside their bars, at the end a resting inside label takes.
        let single = !stacked && !colored && !mixed_stack && !l.folded && l.chart.layers.is_empty() && l.ranged.is_none() && l.stages.is_none();
        if let Some(face) = xray.clone().filter(|_| single && l.page_runtime && kept.is_some()) {
            let hover = layer(LabelKind::Values, BarLabelPosition::Top, (None, None), face, false, values.sites.clone());
            hovered = Some(BarLabels { run: run.clone(), inside_only: true, ..hover });
        }
        layers.push(BarLabels { funnel: l.stages.is_some(), run, kept, anchors_only, ..values });
    } else if matches!(visible, Engine::Rule(_)) && !stacked && !colored && !mixed_stack && l.chart.layers.is_empty() {
        // The genuine-zero labels' text is never the house register (`label_is_house && !zero_only`).
        let (format, _) = label_format(labels.labels.base.format.as_ref(), true, None)?;
        let sites = l
            .labeled_order(false)
            .into_iter()
            .map(|datum| Ok(LabelSite { row: datum.row, value: datum.y1, segment: None, anchor: l.numeric_floor.filter(|_| datum.y1 > 0.0).map(|floor| datum.y1.max(floor)), span: None, text: Some(format.floored(datum.y1, |value| format.paint(l.locale, value))?), aria: LabelAria::Bar, mean: l.mean(datum.row.0), off_chart: false }))
            .collect::<Result<_, Diagnostic>>()?;
        layers.push(layer(LabelKind::Zero, BarLabelPosition::Above, (None, None), label_face(l.chart, l.placed)?, false, sites));
    }
    // A normalized stack's columns all total 100%: a theme's totals stay off it, and an author's ask is the chart's error.
    let shares = l.stack.is_some_and(|stack| stack.mode() == StackMode::Normalize);
    let totaled = stacked && bar.total_label.visible == Engine::Value(true) && !(shares && !l.placed.asks_totals);
    if let Some(sums) = l.signed_totals().filter(|_| totaled) {
        let total = &bar.total_label;
        let values: Vec<f64> = sums.iter().map(|(_, sum)| *sum).collect();
        let (format, run) = label_format(total.format.as_ref(), false, Some(&values))?;
        let sites = sums
            .into_iter()
            .map(|(datum, sum)| Ok(LabelSite { row: datum.row, value: sum, segment: None, anchor: None, span: None, text: Some(format.paint_label(l.locale, sum)?), aria: LabelAria::Bar, mean: l.mean(datum.row.0), off_chart: false }))
            .collect::<Result<_, Diagnostic>>()?;
        layers.push(BarLabels { run, asked: l.placed.asks_totals, restated, ..layer(LabelKind::Total, BarLabelPosition::Above, (offset(&total.dx), offset(&total.dy)), total_face(l.placed), false, sites) });
    } else if totaled {
        let total = &bar.total_label;
        let totals: Vec<f64> = l.piles(|_| true).into_iter().map(|(_, total)| total).collect();
        let (format, run) = label_format(total.format.as_ref(), false, Some(&totals))?;
        let sites = l.total_sites(&format, |_| true)?;
        // A stack's totals add no turns: only a bar's own values do.
        let without_turns: Option<Vec<LabelAnchor>> = labels.preferred().map(|anchors| anchors.iter().copied().filter(|anchor| *anchor != LabelAnchor::Turns).collect());
        let kept = kept_rows(without_turns.as_deref(), l.piles(|_| true).into_iter().map(|(datum, total)| (datum.row, l.panel_of_row[datum.row.0].to_string(), l.anchor_at(datum), total)).collect());
        layers.push(BarLabels { anchors_only: l.page_runtime && l.ordered && kept.is_some(), run, kept, asked: l.placed.asks_totals, restated, ..layer(LabelKind::Total, BarLabelPosition::Above, (offset(&total.dx), offset(&total.dy)), total_face(l.placed), false, sites) });
    }
    let Some(face) = xray.filter(|_| stacked && !l.folded) else { return Ok((layers, hovered, XrayShares::default())) };
    let (format, _) = label_format(labels.labels.base.format.as_ref(), true, None)?;
    let mut ordered = l.labeled_order(colored);
    ordered.sort_by_key(|datum| l.slot(datum));
    let mut sites = Vec::new();
    let mut shared = Vec::new();
    for datum in ordered {
        let value = l.ys[datum.row.0].expect("a labeled datum is defined");
        let column = l.column(datum.row.0, l.band(datum));
        let segment = l.slot(datum).zip(l.stack).map(|(slot, stack)| {
            let [start, end] = stack.label_span(slot, column);
            (start, end)
        });
        let text = l.text(context, datum, value, None, &format, false)?;
        let site = LabelSite { row: datum.row, value, segment, anchor: None, span: None, text, aria: LabelAria::Bar, mean: l.mean(datum.row.0), off_chart: false };
        match l.stack.filter(|_| shares).zip(l.slot(datum)) {
            // The share is the segment's drawn span: each sign piles on its own from zero.
            Some((stack, slot)) => {
                let [start, end] = stack.span(slot, column);
                let share = d3_format(&context.number_locale, ".0%", end - start).map_err(diag::err_internal)?;
                // A count that reads as its share is that share (values already summing to 100): the segment says it once.
                let restates = site.text.as_deref().is_some_and(|count| count.trim_end_matches('%') == share.trim_end_matches('%'));
                let count = if restates { LabelSite { text: None, ..site.clone() } } else { site.clone() };
                shared.push((LabelSite { text: Some(share), ..site }, count));
            }
            None => sites.push(site),
        }
    }
    if shared.is_empty() {
        return Ok((layers, Some(layer(LabelKind::Values, BarLabelPosition::Middle, (None, None), face, true, sites)), XrayShares::default()));
    }
    // A 100% stack's x-ray prints shares, which its axis reads, with each count on a line below where the segment holds both. The
    // pair fits a segment as one line fits its middle half, the same midpoint, so each line keeps its own fit and ground.
    let half = |site: &LabelSite| LabelSite { segment: site.segment.map(|(start, end)| ((3.0 * start + end) / 4.0, (start + 3.0 * end) / 4.0)), ..site.clone() };
    let lead = face.size * 0.6;
    let lines = vec![
        layer(LabelKind::Values, BarLabelPosition::Middle, (None, Some(-lead)), face.clone(), true, shared.iter().map(|(share, _)| half(share)).collect()),
        layer(LabelKind::Values, BarLabelPosition::Middle, (None, Some(lead)), face.clone(), true, shared.iter().map(|(_, count)| half(count)).collect()),
    ];
    // Hovered, the column's total stands over it, at its whole.
    let totals = if l.page_runtime {
        let total = &bar.total_label;
        let piles: Vec<f64> = l.piles(|_| true).into_iter().map(|(_, total)| total).collect();
        let (format, _) = label_format(total.format.as_ref(), false, Some(&piles))?;
        let tops = l.total_sites(&format, |_| true)?.into_iter().map(|site| LabelSite { value: 1.0, ..site }).collect();
        vec![layer(LabelKind::Total, BarLabelPosition::Above, (offset(&total.dx), offset(&total.dy)), total_face(l.placed), false, tops)]
    } else {
        Vec::new()
    };
    let alone = shared.into_iter().map(|(share, _)| share).collect();
    Ok((layers, Some(layer(LabelKind::Values, BarLabelPosition::Middle, (None, None), face, true, alone)), XrayShares { lines, totals }))
}

/// The rows whose labels `preferred` keeps when they do not fit their columns, each with its rank (`BarLabels.kept`), from
/// each label's row, series, place in order and value; `None` keeps every one. Of marks tied for a series' highest or lowest,
/// the earliest is picked, and a later one only at least a quarter of the series' span after the last one picked.
fn kept_rows(preferred: Option<&[LabelAnchor]>, labels: Vec<(RowRef, String, usize, f64)>) -> Option<Vec<(RowRef, usize, Option<usize>)>> {
    let anchors = preferred?;
    let mut series: HashMap<&str, Vec<(usize, f64)>> = HashMap::new();
    for (_, name, at, value) in &labels {
        series.entry(name).or_default().push((*at, *value));
    }
    let ends: HashMap<&str, _> = series
        .iter()
        .map(|(name, marks)| {
            let (lo, hi) = marks.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), m| (lo.min(m.1), hi.max(m.1)));
            let first = marks.iter().map(|m| m.0).min().unwrap_or(0);
            let last = marks.iter().map(|m| m.0).max().unwrap_or(0);
            let printed: Vec<usize> = anchors.iter().filter_map(|anchor| match anchor {
                LabelAnchor::First => Some(first),
                LabelAnchor::Last => Some(last),
                LabelAnchor::Min | LabelAnchor::Max | LabelAnchor::Turns => None,
            }).collect();
            let (lows, highs) = (value_labels::tied_spread(marks, lo, &printed), value_labels::tied_spread(marks, hi, &printed));
            let anchored: Vec<usize> = [first, last].into_iter().chain(lows.iter().copied()).chain(highs.iter().copied()).collect();
            (*name, (first, last, lows, highs, prominent_turns(marks, &anchored)))
        })
        .collect();
    Some(
        labels
            .iter()
            .filter_map(|(row, name, at, _)| {
                let (first, last, lows, highs, turns) = &ends[name.as_str()];
                let rank = anchors.iter().position(|anchor| match anchor {
                    LabelAnchor::First => at == first,
                    LabelAnchor::Last => at == last,
                    LabelAnchor::Min => lows.contains(at),
                    LabelAnchor::Max => highs.contains(at),
                    LabelAnchor::Turns => turns.contains(at),
                })?;
                let turn = (anchors[rank] == LabelAnchor::Turns).then(|| turns.iter().position(|turn| turn == at)).flatten();
                Some((*row, rank, turn))
            })
            .collect(),
    )
}

/// The places of one series' turns, peaks and troughs, that no other anchor (`anchored`) already prints, nor a tie of its
/// highest or lowest value (`tied_spread` told it), the most prominent first. Layout prints as many as the label budget holds.
fn prominent_turns(marks: &[(usize, f64)], anchored: &[usize]) -> Vec<usize> {
    let (lo, hi) = marks.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), m| (lo.min(m.1), hi.max(m.1)));
    let mut turns: Vec<_> = value_labels::turns(marks).into_iter().filter(|turn| !anchored.contains(&turn.0) && !marks.iter().any(|m| m.0 == turn.0 && (m.1 == lo || m.1 == hi))).collect();
    turns.sort_by(|a, b| b.1.total_cmp(&a.1));
    turns.into_iter().map(|turn| turn.0).collect()
}

/// The ribbons joining each bar to the next category's, and their labels (`RibbonDraft::paint`): a bar joins the bar of its
/// own series in the next band, or the next band's first bar where each category is its own series. Only the bars drawn,
/// the first of each (band, series), join. A ribbon's label reads the row it flows into and the change from the stage before it
/// (`value_labels::ribbon_names`).
fn ribbons(context: &Context, l: &Labeled) -> Result<Option<Box<bound::Ribbons>>, Diagnostic> {
    let marks = &l.chart.style.marks.bar.ribbons;
    if !marks.visible {
        return Ok(None);
    }
    let panels = l.panel_of_row.iter().max().map_or(1, |last| last + 1);
    let column = |datum: &Datum| l.panel_of_row[datum.row.0] * l.bands + l.band(datum);
    let mut by_key: HashMap<(usize, usize), &Datum> = HashMap::new();
    let mut by_column: Vec<Vec<&Datum>> = vec![Vec::new(); panels * l.bands];
    for datum in l.datums.iter().filter(|datum| datum.defined) {
        if let std::collections::hash_map::Entry::Vacant(slot) = by_key.entry((column(datum), datum.series)) {
            slot.insert(datum);
            by_column[column(datum)].push(datum);
        }
    }
    let by_category = |panel: usize| l.colors.is_some() && by_column[panel * l.bands..(panel + 1) * l.bands].iter().all(|bars| bars.iter().all(|bar| bar.series == bars[0].series));
    let face = match marks.labels.visible {
        true => {
            let face = label_face(l.chart, l.placed)?;
            let source = marks.labels.template.as_deref().expect("a theme that shows ribbon labels gives them a template");
            Some((bound::RibbonFace { family: face.family, features: face.features, size: face.size, color: face.color, neutral: l.placed.label_ink()?, board_ink: l.placed.ink().map(str::to_string), weight: face.weight }, source))
        }
        false => None,
    };
    let value = |datum: &Datum| l.ys[datum.row.0].expect("a drawn bar has its measure");
    let mut links = Vec::new();
    for panel in 0..panels {
        let by_category = by_category(panel);
        for band in 1..l.bands {
            let (this, next) = (panel * l.bands + band - 1, panel * l.bands + band);
            for from in &by_column[this] {
                let to = if by_category { by_column[next].first() } else { by_key.get(&(next, from.series)) };
                let Some(to) = to else { continue };
                // A ribbon between bars either of which has no length is never painted, so its template is never run.
                let drawn = [from, to].iter().all(|datum| datum.y1 != datum.y0);
                let text = match &face {
                    Some((_, source)) if drawn => {
                        let first = by_key.get(&(panel * l.bands, from.series)).map(|first| value(first));
                        let names = value_labels::ribbon_names(value(from), value(to), first);
                        let mut lines = value_labels::ribbon_lines(context, l.formats, source, &l.rows[to.row.0], &names).map_err(|e| value_labels::template_failure("bar", l.placed.public_id, e))?;
                        if lines.len() != 1 {
                            return Err(diag::err_ribbon_label_multiline(lines.len()));
                        }
                        let line = lines.remove(0);
                        Some(line)
                    }
                    _ => None,
                };
                links.push(bound::RibbonLink { from: from.row, to: to.row, text });
            }
        }
    }
    Ok(Some(Box::new(bound::Ribbons { by_category: (0..panels).map(by_category).collect(), links, face: face.map(|(face, _)| face) })))
}

/// What a full overlap names as the series it cannot lay out: a wide chart's measures, which fold into the synthetic color field
/// (`overlap_errors`), else the color field.
fn overlap_series<S: AsRef<str>>(measures: Option<&[S]>, color: &str) -> String {
    measures.map_or_else(|| color.to_string(), |measures| measures.iter().map(AsRef::as_ref).collect::<Vec<_>>().join(", "))
}

/// A grouped band's column width in sub-steps, `1 + overlap` floored:
/// `auto` is a quarter step of overlap between exactly two series and a tenth of a gap between any
/// other count. The shapes the engine raises on before it draws stay errors: a full overlap, and a
/// positive one off two series (`overlap_errors`).
fn column_steps(chart: &BarChart, public_id: &str, color: &str, n_series: usize, led: bool) -> Result<f64, Diagnostic> {
    let (fraction, authored) = match &chart.style.overlap {
        // `auto` overlaps a quarter step only where one of exactly two series clearly leads (`auto_leader`: an authored `series_order`
        // keeps its slots, so it overlaps only when it already puts the leader first); the leader then sits behind the other in the
        // first slot (`leader_slots`).
        None | Some(Engine::Rule(Overlap::Auto)) => {
            // The engine's `build_data_map` leaves a ranged row out of the leader's sums (`y_start.is_none()`).
            (if led { 0.25 } else { -0.1 }, false)
        }
        Some(Engine::Rule(Overlap::None)) => (-0.1, true),
        Some(Engine::Rule(Overlap::Flush)) => (0.0, true),
        Some(Engine::Rule(Overlap::Partial)) => (0.25, true),
        Some(Engine::Rule(Overlap::Full)) => (1.0, true),
        Some(Engine::Value(fraction)) => (*fraction, true),
    };
    if authored && fraction >= 1.0 {
        return Err(diag::err_bar_overlap_full_non_unique_color(public_id, color).with_sink_param("source_path", format!("charts.{public_id}").into()));
    }
    if authored && fraction > 0.0 && n_series != 2 {
        return Err(diag::err_bar_overlap_series_count(public_id, n_series as u64));
    }
    Ok((1.0 + fraction).max(0.05))
}

/// A ranged bar's start column: each row's start, the start's row title, and whether no bar runs backwards.
struct Span {
    title: String,
    starts: Vec<f64>,
    rises_only: bool,
    /// A date span reads its lengths in this one unit, the median length's (`span_duration_unit`).
    unit: Option<crate::duration::DurationUnit>,
    /// Each row's hover length unit: its facet panel's own median's (the whole chart's, unfaceted).
    row_units: Option<Vec<crate::duration::DurationUnit>>,
}

/// A null start is `ERR-BAR-Y-START-NULL` (1-based row), a text end is
/// `ERR-BAR-Y-NOT-NUMERIC`, and the two columns must share a kind (`ERR-BAR-Y-START-KIND`). A bar layer on the
/// bars' own value axis is held to its kind too: `axis` is the bars' numeric value column, named where it differs.
/// Returns the kind of the value axis the span draws on: `numeric`, or `temporal` for a span between dates.
pub(crate) fn check_span(chart_id: &str, y_field: &str, start: &str, axis: Option<&str>, types: &ColumnTypes, rows: &[Map<String, Value>]) -> Result<&'static str, Diagnostic> {
    if let Some(row) = rows.iter().position(|row| row.get(start).is_none_or(Value::is_null)) {
        return Err(diag::err_bar_y_start_null(chart_id, start, row as u64 + 1));
    }
    // `enrich.py::classify_column_type`: a boolean is categorical and text that looks like dates is temporal. Text read
    // as numbers is numeric to the engine, which raises that it is no measure once its own checks have passed.
    let kind_of = |field: &str| crate::layer_checks::span_kind(types, rows, field);
    let ((y_kind, y_text), (start_kind, start_text)) = (kind_of(y_field)?, kind_of(start)?);
    if y_kind == "categorical" {
        return Err(diag::err_bar_y_not_numeric(chart_id, y_field));
    }
    if start_kind != y_kind {
        return Err(diag::err_bar_y_start_kind(chart_id, y_field, y_kind, start, start_kind));
    }
    if let Some(axis) = axis.filter(|_| y_kind != "numeric") {
        return Err(diag::err_bar_y_start_kind(chart_id, y_field, y_kind, axis, "numeric"));
    }
    // Text that reads as numbers is no measure to the engine, which names the column.
    if let Some(column) = [(y_text, y_field), (start_text, start)].into_iter().find_map(|(text, column)| text.then_some(column)) {
        return Err(diag::err_chart_measure_is_text(column).with_sink_param("source_path", format!("charts.{chart_id}").into()).with_sink_param("chart_id", chart_id.into()));
    }
    Ok(y_kind)
}

/// `dataset` with each row's date `fields` as day numbers (a time of day as the fraction of its day). A number in one of
/// `numbers` is already a bar end's day, which the engine leaves; any other cell that is not text is no date.
fn day_numbers(context: &Context, chart_id: &str, dataset: &Dataset, fields: &[&str], numbers: &[&str]) -> Result<Dataset, Diagnostic> {
    let mut axis = crate::time_axis::TimeAxis::new(context.clone(), crate::time_axis::Grain::default(), HashMap::new());
    let mut rows = dataset.rows.to_vec();
    for (index, row) in rows.iter_mut().enumerate() {
        for field in fields.iter().copied() {
            let text = match row.get(field) {
                Some(Value::String(text)) => text,
                Some(Value::Number(_)) if numbers.contains(&field) => continue,
                other => return Err(diag::err_internal(format!("bar: row {index}: date column {field:?} holds {other:?}, not a date"))),
            };
            let day = axis.read(text).map_err(|unreadable| unreadable.diagnostic(chart_id, field, "bar"))?.at;
            row.insert(field.to_string(), Value::from(day));
        }
    }
    Ok(Dataset { truncation: None, rows: rows.into(), schema: fields.iter().copied().fold(dataset.schema.clone(), |schema, field| schema.with(field, column_types::ColumnType::Float)), cell_text: dataset.cell_text.clone() })
}

impl Rule for BarChartStyleConditional {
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
        let bar = self.marks.as_ref().and_then(|marks| marks.bar.as_ref());
        let border = bar.and_then(|bar| bar.border.as_ref());
        [
            (bar.is_some_and(|bar| bar.color.is_some()), "marks.bar.color"),
            (border.is_some_and(|border| border.width.is_some()), "marks.bar.border.width"),
            (border.is_some_and(|border| border.color.is_some()), "marks.bar.border.color"),
            (bar.is_some_and(|bar| bar.opacity.is_some()), "marks.bar.opacity"),
        ]
        .into_iter()
        .filter_map(|(set, leaf)| set.then_some(leaf))
        .collect()
    }

    fn paint(&self, patch: &mut MarkPatch) {
        let Some(bar) = self.marks.as_ref().and_then(|marks| marks.bar.as_ref()) else { return };
        patch.color = bar.color.as_ref().map(|color| color.as_str().to_string()).or(patch.color.take());
        patch.opacity = bar.opacity.or(patch.opacity);
        if let Some(border) = &bar.border {
            patch.stroke = border.color.as_ref().map(|color| color.as_str().to_string()).or(patch.stroke.take());
            patch.stroke_width = border.width.or(patch.stroke_width);
        }
    }
}

/// `bar.py`'s `resolve_mark_conditional` over the query's rows: the chart's rules with their fonts expanded and aggregates
/// computed, or the engine's error.
pub fn conditional_rules(id: &ChartId, chart: &BarChart, run: &RunResult, placed: &Placed<'_>) -> Result<MarkRules<BarChartStyleConditional>, Diagnostic> {
    if chart.style.conditional.is_empty() {
        return mark_conditional::resolve(
            "bar",
            placed.public_id,
            &chart.style.conditional,
            &Dataset::default(),
            &placed.style.fonts,
            &[],
        );
    }
    let dataset = run.rows_of(
        crate::hoisted(chart.cartesian.shared.base.query.as_ref())?,
        id,
    )?;
    mark_conditional::resolve(
        "bar",
        placed.public_id,
        &chart.style.conditional,
        dataset,
        &placed.style.fonts,
        &[],
    )
}

/// The fields whose repeat is a duplicate row: the plotted key, and a group's bars stand side by side, so the grain gains its field.
/// A null x draws no bar and holds no place, so it is no key of the duplicate-rows check.
fn keyed_by_x<'a>(rows: impl IntoIterator<Item = &'a Map<String, Value>>, x_field: &str) -> Vec<Map<String, Value>> {
    rows.into_iter().filter(|row| row.get(x_field).is_some_and(|x| !x.is_null())).cloned().collect()
}

fn grain_key(schema: &ColumnTypes, rows: &[Map<String, Value>], (x_field, y_field): (&str, &str), (color_field, group_field): (Option<&str>, Option<&str>)) -> Result<Vec<String>, Diagnostic> {
    let mut key = crate::checks::plot_key_fields("bar", schema, rows, x_field, &[y_field], color_field)?;
    if let Some(group) = group_field.filter(|_| !key.is_empty()) {
        key.push(group.to_string());
    }
    Ok(key)
}

/// The laws of a bar chart over its rows; `None` when the query returned no rows. `scales` is the
/// board-wide category color plan a `color:` series paints from, `rules` the chart's [`conditional_rules`].
#[allow(clippy::too_many_arguments)]
pub fn bars(
    id: &ChartId,
    chart: &BarChart,
    board: &Board,
    run: &RunResult,
    placed: &Placed<'_>,
    scales: &[CategoryColorScale],
    rail_off: bool,
    names_above: bool,
    rules: &MarkRules<BarChartStyleConditional>,
    viewing: bool,
) -> Result<Option<Bars>, Diagnostic> {
    let context = placed.context;
    let (Some(x_name), Some(y)) = (chart.cartesian.x.as_ref(), chart.cartesian.y.as_ref()) else {
        unreachable!("`positional::bound` names a bar's `x:` and its `y:`");
    };
    let x_name = x_name.as_str();
    let authored_color = chart.cartesian.color.as_ref().map(ColorColumn::as_str);
    let group_field = chart.group.as_ref().map(|group| group.as_str());
    // A theme that binds `palettes.fill_category` patterns a chart that authors no `pattern:` by its `color:` field (`identity_series`), unless an axis draws that field.
    let axes: Vec<&str> = chart.cartesian.x.iter().map(|x| x.as_str()).chain(match &chart.cartesian.y {
        Some(Columns::One(y)) => Some(y.as_str()),
        _ => None,
    }).collect();
    let authored_pattern = chart.pattern.pattern.as_ref().map(|column| column.as_str());
    let gray = crate::effective_gray(&placed.own.charts.bar.cartesian.painted.color.categorical, |own| own.palette.as_ref(), placed.style)?;
    let identity = crate::pattern::identity_series(placed.style.palettes.contains_key(crate::pattern::FILL_CATEGORY), authored_pattern, authored_color, &axes, matches!(&chart.cartesian.y, Some(Columns::Many(_))), gray.len());
    let pattern_field = authored_pattern.or(identity);
    let field_labels: HashMap<String, String> = chart.cartesian.labels.field_labels.clone().into_iter().collect();
    let measures: Option<Vec<String>> = match y {
        Columns::Many(measures) => Some(measures.iter().map(|measure| measure.as_str().to_string()).collect()),
        Columns::One(_) => None,
    };
    // A list `y:` crosses its measures with the `color:` dimension: its series are the fold's, whatever the authored color.
    let wide = measures.as_deref().map(|measures| WideY { chart: placed.public_id, measures, field_labels: &field_labels, dimension: authored_color });
    let color_field = if wide.is_some() { Some(WIDE_LABEL_FIELD) } else { series_color(&chart.cartesian, pattern_field) };
    let layers = drawn_layers(chart);
    // A chart that names no query holds no rows (`vega_lite.py` renders it over none): its frame is the no-results card.
    if chart.cartesian.shared.base.query.is_none() {
        return Ok(None);
    }
    let start_field = chart.y_start.as_ref().map(|field| field.as_str());
    let y_fields: Vec<&str> = match (&measures, y) {
        (Some(measures), _) => measures.iter().map(String::as_str).collect(),
        (None, Columns::One(y_name)) => vec![y_name.as_str()],
        (None, Columns::Many(_)) => unreachable!("a list `y:` is the measures"),
    };
    let source = cartesian::dataset(id, &chart.cartesian, run)?;
    // The x axis's cascade is keyed by the channel the engine classifies the column to.
    let x_type = field_channel(&source.schema, &source.rows, x_name, Role::Dimension)?;
    let prelude = |x_type| match &wide {
        Some(wide) => Prelude::wide(&chart.cartesian, board, x_type, ChannelType::Quantitative, wide.measures, placed),
        None => Prelude::of(&chart.cartesian, board, x_type, ChannelType::Quantitative, placed),
    };
    let mut p = prelude(x_type)?;
    // An authored `type: nominal` keys a date-like text x's cascade as the plain categories it then is.
    let x_type = if x_type == ChannelType::Temporal && p.x_ladder.x_type() == Some("nominal") {
        p = prelude(ChannelType::Nominal)?;
        ChannelType::Nominal
    } else {
        x_type
    };
    // A date a fiscal start places inside another bucket is keyed by the bucket that encloses it, ahead of every other law.
    let rekeyed;
    let source = match p.x_ladder.fiscal_start(context) {
        Some(_) if x_type == ChannelType::Temporal && chart.cartesian.multiples.is_none() => match time::rekey_to_enclosing_buckets(context, source, x_name, "bar", &p.x_ladder, false)? {
            Some(moved) => {
                rekeyed = moved;
                &rekeyed
            }
            None => source,
        },
        _ => source,
    };
    if p.y_scale.is_log() {
        domain::refuse_log(placed.public_id, LogUse::Bar, None)?;
    }
    let (x_field, y_field) = (p.x_field, p.y_field);
    let link = crate::links::chart_link(chart.cartesian.shared.base.link.as_ref(), crate::tooltip::automatic_link(&chart.tooltip.tooltip, &chart.cartesian.shared.base, placed, board, run)?, board)?;
    let link_fields = LinkFields { x: Some(LinkField::raw(x_field)), y: Some(LinkField::raw(y_field)), color: color_field.map(LinkField::raw), theta: None };
    if let Some((template, _)) = link {
        crate::links::require_encoded(template, link_fields.encoded(), placed.public_id)?;
    }
    let y_format = axis_format(&p.y_ladder, p.formats(context))?;
    // The engine raises these at resolve, from the authored `y:` alone, so a query that returned no rows raises them too.
    let gradient = crate::channels::style_gradient(placed.chart, placed.own).is_some();
    let wide_color = || wide::refuse_gradient_color(placed.public_id, "bar", authored_color, gradient);
    let layers_empty = layers.iter().try_fold(true, |empty, layer| -> Result<bool, Diagnostic> { Ok(empty && crate::layers::layer_dataset(id, *layer, source, run)?.rows.is_empty()) })?;
    if source.rows.is_empty() && layers_empty {
        cartesian::refuse_scale(placed.public_id, p.y_scale, "bar", "y")?;
        p.reject_unfitted_open_domain()?;
        middle_aligned_error(chart, placed, wide.is_some(), start_field.is_some())?;
        if let Some(wide) = &wide {
            wide_color()?;
            wide.check()?;
        }
        return Ok(None);
    }
    let orient = orientation(
        chart,
        (p.x_field, p.x_ladder.time_unit_set()),
        &source.schema,
        &source.rows,
    )?;
    let horizontal = orient == Orient::Horizontal;
    p.x_ladder.horizontal_bar = horizontal;
    p.y_ladder.horizontal_bar = horizontal;
    // `axis_y.scale.y_reverse`, and a horizontal bar's `axis_x.scale.x_reverse`, run the value axis from its high end. A vertical bar never
    // reads `x_reverse`.
    let value_reversed = p.y_ladder.reverse() || horizontal && p.x_ladder.reverse();
    let dropped_edges = [p.x_ladder.wrong_edge(placed.public_id)?, p.y_ladder.wrong_edge(placed.public_id)?];
    if orient == Orient::Horizontal {
        // The engine widens an authored pair to reach zero and turns a descending one into a
        // reversed axis that moves the categories to the right (`horizontal.rs`: `reversed`).
        // The engine draws a layer over a horizontal bar on the bars' one shared axis, a layer's own value axis beside it being its error
        // (`axis_y.position` raises in `check_layers`).
    }
    let axis_kind = start_field.map(|start| check_span(placed.public_id, y_field, start, None, &source.schema, &source.rows)).transpose()?;
    // The engine names the first measure that is not a number.
    for measure in &y_fields {
        if axis_kind != Some("temporal") && !y_is_numeric(&source.schema, &source.rows, measure, placed.public_id)? {
            let error = diag::err_bar_y_not_numeric(placed.public_id, *measure);
            return Err(match x_type {
                ChannelType::Quantitative => error.with_hint(format!("Column {} looks numeric — did you mean to swap x and y?", py_str_repr(x_field))),
                _ => error,
            });
        }
    }
    funnel_errors(chart, placed, orient)?;
    crate::layer_checks::labels_field_error(id, placed, &[chart.style.marks.bar.labels.labels.base.field.as_deref()], chart.cartesian.shared.base.query.as_ref(), &drawn_layers(chart), source, run)?;
    middle_aligned_error(chart, placed, wide.is_some(), start_field.is_some())?;
    cartesian::refuse_scale(placed.public_id, p.y_scale, "bar", "y")?;
    p.reject_unfitted_open_domain()?;
    let fold = wide.as_ref().map(|wide| wide_color().and_then(|()| wide::fold_wide(wide, &source.rows))).transpose()?;
    let folded;
    // The fold's rows are the engine's (`unfold_wide_rows`), in the measures' authored order: the series' raw key in the label
    // field, the measure's cell in the value field. Rows with no value in any measure are the engine's one quiet "No results" card.
    let dataset = match &wide {
        Some(wide) => {
            folded = crate::wide::unfold_wide_dataset(source, wide.measures, wide.measures, wide.dimension).map_err(Diagnostic::refused)?;
            if folded.rows.is_empty() {
                return Ok(None);
            }
            &folded
        }
        None => source,
    };
    let shared_y = (!layers.iter().any(|layer| layer.base().axis_y.as_ref().is_some_and(|axis| axis.position.is_some()))).then_some(y_field);
    // A date span draws as day numbers on the numeric arms (`span::with_day_numbers`), over a time axis ([`bound::Ladder::Dates`]).
    let date_span = axis_kind == Some("temporal");
    if date_span && !chart.annotations.is_empty() {
        return Err(diag::err_annotation_invalid(
            placed.public_id,
            0,
            "annotations do not draw on a bar over a date span",
        ));
    }
    // A repeated key is the author's error before it is a gap-fill bucket collision (`x_filled`); a facet's panels are checked once partitioned.
    // A year or labeled bucket reads as the date it names (`time::rewritten_rows`); a null x is trimmed before drawing, so it is no key.
    if chart.cartesian.multiples.is_none() {
        match measures.as_deref() {
            // A list `y:` is validated as the author wrote it, keyed by the authored measures and `color:`, never by the fold's synthetic label field.
            Some(measures) => {
                let authored_ys: Vec<&str> = measures.iter().map(String::as_str).collect();
                let (law_rows, _) = time::rewritten_rows(source, x_field, &p.x_ladder)?;
                let law_rows = keyed_by_x(law_rows.iter(), x_field);
                let authored_key = crate::checks::plot_key_fields("bar", &source.schema, &law_rows, x_field, &authored_ys, authored_color)?;
                crate::checks::duplicate_rows(placed.public_id, "Bar", &authored_key, &law_rows)?;
            }
            None => {
                let (law_rows, _) = time::rewritten_rows(dataset, x_field, &p.x_ladder)?;
                let law_rows = keyed_by_x(law_rows.iter(), x_field);
                crate::checks::duplicate_rows(placed.public_id, "Bar", &grain_key(&dataset.schema, &law_rows, (x_field, y_field), (color_field, group_field))?, &law_rows)?;
            }
        }
    }
    let day_numbered;
    let day_run;
    let (dataset, run) = match (date_span, start_field) {
        (true, Some(start)) => {
            // The unpinned layers plot their own `y:` and `y_start:` on the bars' date axis, in day numbers too (`with_layer_day_numbers`),
            // a layer of another query in that query's rows.
            let mut fields = vec![y_field, start];
            let base_query = match &chart.cartesian.shared.base.query {
                Some(ChartQuery::Hoisted(query)) => Some(query),
                _ => None,
            };
            let mut own: Vec<(&QueryId, Vec<&str>)> = Vec::new();
            for layer in &layers {
                let base = layer.base();
                if base.axis_y.as_ref().is_some_and(|axis| axis.position.is_some()) {
                    continue;
                }
                let ends = [base.y.as_deref(), match layer { Layer::Bar(bar) => bar.y_start.as_ref().map(|start| start.as_str()), _ => None }];
                let wanted = match &base.query {
                    Some(LayerQuery::Hoisted(query)) if Some(query) != base_query => match own.iter().position(|(seen, _)| *seen == query) {
                        Some(at) => &mut own[at].1,
                        None => {
                            own.push((query, Vec::new()));
                            &mut own.last_mut().expect("just pushed").1
                        }
                    },
                    Some(LayerQuery::Name(name)) => return Err(diag::err_internal(format!("normalize hoists layer query {name}"))),
                    _ => &mut fields,
                };
                for field in ends.into_iter().flatten() {
                    if !wanted.contains(&field) {
                        wanted.push(field);
                    }
                }
            }
            day_numbered = day_numbers(context, placed.public_id, dataset, &fields, &[])?;
            let mut converted = run.clone();
            for (query, wanted) in &own {
                let rows = day_numbers(context, placed.public_id, run.dataset(query, id)?, wanted, &[y_field, start])?;
                converted.datasets.insert((*query).clone(), rows);
            }
            day_run = converted;
            (&day_numbered, &day_run)
        }
        _ => (dataset, run),
    };
    let link_fields = LinkFields { y: Some(LinkField { name: y_field, text: if date_span { crate::links::LinkText::Days } else { crate::links::LinkText::Raw } }), ..link_fields };

    cartesian::with_x_facts(placed, &p, "bar", orient == Orient::Horizontal, (color_field, None), &[], |facts| crate::layer_checks::layer_x(id, &layer_host(chart), &layers, run, placed, facts))?;
    let chart_query = crate::hoisted(chart.cartesian.shared.base.query.as_ref())?;
    let declared = layers.iter().map(|layer| layer_axis::declared(board, chart_query, *layer, p.formats(context))).collect::<Result<Vec<_>, _>>()?;
    let mut layer_reads = layers.iter().map(|layer| LayerRead::of(id, *layer, (x_field, shared_y), if wide.is_some() { source } else { dataset }, run, placed)).collect::<Result<Vec<_>, _>>()?;
    // The one x-type law, read once over the whole chart's rows (`bar.rs::x_resolution`).
    let (filled, rewritten) = time::x_filled(context, dataset, x_field, "bar", &p.x_ladder, false)?;
    let iso_start = rewritten.clone();
    // A dataset holding no row declares no column, so its x is no number.
    let x_is_number = match dataset.schema.get(x_field) {
        Ok(declared) => declared.is_number(),
        Err(_) if dataset.rows.is_empty() => false,
        Err(undeclared) => return Err(Diagnostic::refused(undeclared)),
    };
    // A calendar band reads each bucket as the date it names; a number x (a year) is no date text.
    let dated_text = filled.resolution.vl_type == VegaType::Temporal || (matches!(filled.resolution.grain, XGrain::Calendar(_)) && !x_is_number);
    let link_fields = LinkFields { x: Some(LinkField { name: x_field, text: crate::links::x_link_text(context, dated_text, dataset, x_field)? }), ..link_fields };
    let dated = match (filled.resolution.vl_type, filled.resolution.grain) {
        // A time scale (`bar/time_x.rs`, `continuous.rs`), whatever grain it keeps.
        (VegaType::Temporal, _) => None,
        (VegaType::Ordinal, XGrain::None | XGrain::Part(_)) => None,
        (VegaType::Ordinal, XGrain::Calendar(unit)) => Some(unit),
        (VegaType::Nominal | VegaType::Quantitative, _) => None,
    };
    // A horizontal bar never draws a time scale or a calendar band: its dates are the category texts, labeled as their grain
    // reads them (`horizontal.rs`: `date_text`).
    // Dates no calendar grain explains stand on a band keyed by their text, labeled and headed as a horizontal bar's date categories are (`vertical.rs`: `raw_date_format`).
    let ungrained = filled.resolution.vl_type == VegaType::Ordinal && matches!(filled.resolution.grain, XGrain::None | XGrain::Part(_));
    let horizontal_dates = horizontal && (dated.is_some() || filled.resolution.vl_type == VegaType::Temporal || ungrained);
    let date_text = ungrained || horizontal_dates;
    let dated = dated.filter(|_| !horizontal_dates);
    let time_x = filled.resolution.vl_type == VegaType::Temporal && !horizontal_dates;
    let local_expr = time::local_time_label_expr(context, placed.public_id, &chart.cartesian, x_field, "bar", &p.x_ladder, dataset, (horizontal, false))?;
    // Genuine numbers draw on a linear scale (`continuous.rs`); text and booleans stay on the band.
    let numeric_x = filled.resolution.vl_type == VegaType::Quantitative && dataset.rows.iter().any(|row| row_num(row, x_field).is_some()) && continuous_x(chart, &p, orient, wide.is_some(), dataset)?;
    // A number the continuous arm declines stands on a band like text, its labels crowding as a band's do.
    let numbers_on_a_band = (filled.resolution.vl_type == VegaType::Quantitative || (x_is_number && filled.resolution.grain == XGrain::None && matches!(filled.resolution.vl_type, VegaType::Nominal | VegaType::Ordinal))) && !numeric_x;
    let mut p = if numbers_on_a_band {
        let mut band = prelude(ChannelType::Nominal)?;
        band.x_numbers_on_a_band()?;
        band
    } else {
        p
    };
    p.x_ladder.horizontal_bar = horizontal;
    p.y_ladder.horizontal_bar = horizontal;
    // A genuine number's axis carries its own format; a band axis's labels are text.
    if !time_x && !numeric_x {
        cartesian::check_text_axis_affix(&p.x_ladder, p.formats(context), placed.public_id, "axis_x")?;
    }
    cartesian::check_x(placed, &p, "bar", horizontal, (color_field, group_field), &[], dataset)?;
    // Rows that name no date draw no bar on a filled date band; without the fill they would follow the dates as categories.
    let trimmed;
    let untrimmed = dataset;
    // The rows that stay once the undated ones go: a facet value whose every row went still holds its (empty) panel.
    let mut kept: Option<Vec<bool>> = None;
    // The engine's gap fill writes one row per calendar bucket and series between the first and the last, the missing ones by the axis's
    // `fill`, and a time scale plots them like the rest (`bar/time_x.rs::plot_rows`).
    let scaffolded;
    let dataset = match time_x.then(|| time::fill_time_buckets(context, dataset, x_field, "bar", &p.x_ladder, (&color_field.into_iter().collect::<Vec<_>>(), &time::panel_fields(chart.cartesian.multiples.as_ref())))).transpose()?.flatten() {
        Some(filled) => {
            scaffolded = filled;
            &scaffolded
        }
        None => dataset,
    };
    let dataset = match dated {
        // A row with no date or number draws no bar on a time or linear scale and holds no place (`time_x.rs`: `None | Some(Null) => {}`).
        None if (time_x || numeric_x) && dataset.rows.iter().any(|row| row.get(x_field).is_none_or(Value::is_null)) => {
            let dates: Vec<bool> = dataset.rows.iter().map(|row| row.get(x_field).is_some_and(|cell| !cell.is_null())).collect();
            trimmed = Dataset { truncation: None, rows: dataset.rows.iter().zip(&dates).filter(|(_, &date)| date).map(|(row, _)| row.clone()).collect(), schema: dataset.schema.clone(), cell_text: if dataset.cell_text.is_empty() { Vec::new() } else { dataset.cell_text.iter().zip(&dates).filter(|(_, &date)| date).map(|(text, _)| text.clone()).collect() } };
            kept = Some(dates);
            &trimmed
        }
        Some(_) => {
            let dates = dated_rows(context, id, x_field, dataset, &rewritten)?;
            if dates.iter().all(|&date| date) {
                dataset
            } else if filled.filled.is_none() {
                // A band is dated only where the law reads `Ordinal` over a calendar grain, and `law_axis` (no authored
                // grain, no continuous fill) always runs the gap fill there: no fill means a date every row.
                return Err(diag::err_internal("a dated band whose x holds a value that is no date ran no gap fill"));
            } else {
                fn keep<T>(rows: impl IntoIterator<Item = T>, dates: &[bool]) -> Vec<T> {
                    rows.into_iter().zip(dates).filter(|(_, &date)| date).map(|(row, _)| row).collect()
                }
                trimmed = Dataset { truncation: None, rows: keep(dataset.rows.iter().cloned(), &dates).into(), schema: dataset.schema.clone(), cell_text: if dataset.cell_text.is_empty() { Vec::new() } else { keep(dataset.cell_text.iter().cloned(), &dates) } };
                kept = Some(dates);
                &trimmed
            }
        }
        None => dataset,
    };
    let decoded = decode(context, dataset)?;
    // A nested column has no band.
    decoded.keys(x_field)?;
    // `build_cat_domain` keys every band by the cell's text (`row_str`): a null is the empty text, a boolean `true`.
    let x_texts: Vec<String> = dataset.rows.iter().map(|row| row_str(row, x_field)).collect();
    let ys = decoded.keys(y_field)?;
    // A time scale places each row at its instant, headed by its date (`line::time_x`, the line's own).
    let mut time_placed = if time_x {
        let mut placed_x = super::line::time_x(context, "bar", id, (dataset, &time::x_law(context, dataset, x_field, "bar", &p.x_ladder, false)?), &p, decoded.keys(x_field)?)?;
        if let ScaleKind::Time(domain) = &mut placed_x.scale {
            // A continuous time scale is pinned to the range the host proved the x filtered to, unless the author set a domain
            // (`bar/time_x.rs`); a band's scaffold is the data's own.
            // The proof is the query's: a layer drawing other rows or another x stands on a scale the proof does not reach.
            let own = layers.iter().all(|layer| layer.base().query.is_none() && layer.base().x.as_deref().is_none_or(|x| x == x_field));
            let proven = chart_query.filter(|_| own).and_then(|query| run.x_date_ranges.get(query)).and_then(|columns| columns.get(x_field));
            let authored = p.x_ladder.day_domain("bar")?;
            let range_pin = match (authored, proven) {
                (None, Some(range)) => {
                    let grain = match filled.resolution.grain {
                        XGrain::None | XGrain::Part(crate::temporal::TimePart::HourOfDay) => None,
                        XGrain::Calendar(unit) => Some(unit),
                        XGrain::Part(crate::temporal::TimePart::MonthOfYear) => Some(TimeUnit::YearMonth),
                        XGrain::Part(crate::temporal::TimePart::DayOfWeek | crate::temporal::TimePart::DayOfMonth | crate::temporal::TimePart::DayOfYear) => Some(TimeUnit::YearMonthDate),
                    };
                    let dates: Vec<String> = dataset.rows.iter().filter(|row| row.get(x_field).is_some_and(|cell| !cell.is_null())).map(|row| row_str(row, x_field)).collect();
                    let dates: Vec<&str> = dates.iter().map(String::as_str).collect();
                    let fiscal = p.x_ladder.fiscal_start(context).map_or(1, crate::bound::Month::get);
                    crate::time_axis::range_domain(&mut domain.axis, [&range[0], &range[1]], grain, &dates, fiscal).map_err(|e| e.diagnostic(placed.public_id, x_field, "bar"))?.map(|(lower, upper)| (lower as f64, upper as f64))
                }
                _ => None,
            };
            match range_pin {
                Some((low, high)) => domain.pin(Some((Some(low), Some(high)))),
                None => domain.pin(authored),
            }
        }
        Some(placed_x)
    } else {
        None
    };
    let time_bars = time_placed.as_ref().map(|placed_x| time_bars(chart, &p, filled.resolution.grain, placed_x)).transpose()?;
    let mut layer_texts: Vec<String> = layer_reads.iter().flat_map(|read| read.dataset.rows.iter().filter(|row| row.get(read.x).is_some_and(|cell| !cell.is_null())).map(|row| row_str(row, read.x))).collect();
    layer_texts.sort();
    layer_texts.dedup();
    // Value labels retype the field nominal, so ungrained dates stand on a point scale (`time_x.rs`: `Indexed::Point`).
    let point = match (&mut time_placed, &time_bars) {
        (Some(placed_x), Some(bars)) if labels_drawn(chart.style.marks.bar.labels.visible()) => Some(point_dates(context, chart, (id, &p), (placed_x, bars), filled.resolution.grain, (&x_texts, &layer_texts, &rewritten), &dataset.rows.iter().map(|row| row_num(row, y_field)).collect::<Vec<_>>())?),
        _ => None,
    };
    let (time_placed, time_bars) = if point.is_some() { (None, None) } else { (time_placed, time_bars) };
    if let Some(column) = rules.label_column().filter(|_| numeric_x) {
        return Err(Diagnostic::refused(format!("bar: a numeric x axis draws its labels per tick, so style.conditional.{column} cannot color the x-axis labels")));
    }
    let numeric = numeric_x.then(|| numeric_axis(chart, &p, placed, dataset, &layer_texts)).transpose()?;
    let numeric_bars = numeric.as_ref().map(|(_, bars)| bars.clone());
    // A column over a numeric x stands from where its scale starts (`floor_anchor`, read for an
    // authored descending domain), so under a plain reverse its length would be the axis's top
    // less its value.
    if !horizontal && numeric_bars.is_some() && p.y_ladder.reverse() {
        return Err(Diagnostic::new(&codes::ERR_ENGINE_REFUSED, [("message", format!("bar: chart {:?} sets axis_y.scale.y_reverse on columns over a numeric x, which is not supported", placed.public_id).into())]).with_sink_param("raised", serde_json::json!(true)));
    }
    let mut placed_x = match (time_placed, numeric) {
        (Some(PlacedX { scale, at, header, .. }), _) => Some(XPlaced { scale, at, header }),
        (None, Some((placed, _))) => Some(placed),
        (None, None) => None,
    };
    let (xs, date_headers): (Vec<Key>, Option<DateBands>) = match dated {
        Some(unit) => {
            // A date an annotation pins the axis at past the rows joins the filled buckets as data does (`vertical.rs`: `dates_outside`).
            let mut band_texts = layer_texts.clone();
            if filled.filled.is_some() {
                let days: Vec<f64> = x_texts.iter().filter_map(|text| crate::x_type::parse_date(context, text)).map(|((y, m, d), _)| d3rs::calendar::days_from_civil(y, m, d) as f64).collect();
                let data = crate::annotation::extent_of(&days);
                let pins = crate::annotation::authored_x_pin_days(&chart.annotations, data, run.env.rendered_at);
                band_texts.extend(crate::time_axis::dates_outside(&days, pins).text);
            }
            let mut bands = date_bands(context, id, &p, &band_texts, &x_texts, filled.filled.unwrap_or(unit), filled.filled.is_some(), rewritten)?;
            let authored = p.x_ladder.labels_format().map(|authored| crate::formats::resolve_format_parts(&authored, p.formats(context))).transpose()?;
            let spec = match authored {
                Some(format) => Some(format.spec),
                None => match bands.domain.grain() {
                    Some(data_tu) => time::redefined_grain_format(crate::temporal::NamedLabelUnit::label_grain(p.x_ladder.label_unit().as_deref(), data_tu), p.formats(context))?,
                    None => None,
                },
            };
            bands.domain = bands.domain.with_label_format(spec.map(|spec| time::authored_time_format(context, "bar", &spec)).transpose()?);
            (bands.keys.clone(), Some(bands))
        }
        None => match &point {
            Some((bands, ..)) => (bands.keys.clone(), None),
            None => (x_texts.iter().cloned().map(Key::Text).collect(), None),
        },
    };
    let (date_headers, point) = match point {
        Some((bands, bars, flat)) => (Some(bands), Some((bars, flat))),
        None => (date_headers, None),
    };
    let xs = xs.as_slice();
    anchor_errors(chart, placed.public_id, x_field, color_field, time_x || dated.is_some() || horizontal_dates)?;
    let time_x = time_x && point.is_none();
    // An authored sort ranks by the smallest value of its column per category: the stacked total
    // is the one other fold (`domain.rs::cat_order`).
    let mode = stack_of(chart);
    let stacked = color_field.is_some() && mode != StackMode::None;
    if let Some(field) = group_field {
        let null_group = dataset.rows.iter().any(|row| row.get(field).is_none_or(Value::is_null));
        group_errors(chart, placed, &layers, (time_x || numeric_x, null_group))?;
    }
    let (group_names, group_of_row): (Vec<String>, Vec<usize>) = match group_field {
        Some(field) => {
            let domain = color_domain_of(&dataset.rows, field);
            let ordered = sorted_by_series_order(&domain, &dataset.rows, field, y_field, chart.style.series_order.map(SeriesOrder::as_str)).map_err(diag::err_internal)?;
            let places = dataset.rows.iter().map(|row| ordered.iter().position(|group| *group == row_str(row, field)).expect("the ordered groups hold every row's")).collect();
            (ordered, places)
        }
        None => (Vec::new(), vec![0; dataset.rows.len()]),
    };
    let groups = group_names.len().max(1);
    // The engine refuses grouped date bars under a strip only where they stand on a continuous scale, which value labels turn into a band (`bars_on_band`, drawn or refused by other guards).
    if time_x && color_field.is_some() && mode == StackMode::None && chart.cartesian.support_table.is_some() && !labels_drawn(chart.style.marks.bar.labels.visible()) {
        return Err(diag::err_bar_grouped_time_support_table(placed.public_id));
    }
    let sort = chart.cartesian.sort.as_ref().map(|sort| Sort {
        by: sort.by.as_str(),
        descending: sort.order == SortOrder::Desc,
        aggregate: Aggregate::of_bar(&sort.by, Some(y_field), stacked),
    });
    let ranked = band_domain(&dataset.rows, xs, sort, |key| match key {
        Key::Text(text) => text.clone(),
        other => unreachable!("every x key is text: {other:?}"),
    })?;
    // A dated axis lists its buckets by date, whatever the authored sort ranked (`vertical.rs`: `sort_by_instant`).
    let categories = match &date_headers {
        Some(bands) => bands.domain.clone(),
        None => ranked,
    };
    // A colorless horizontal bar with no sort ranks its categories by value, largest first, unless it is ranged
    // (`sorts_by_value_by_default`).
    let categories = match (orient, sort) {
        (Orient::Horizontal, None) if start_field.is_none() && color_field.is_none() => value_descending(categories, xs, decoded.keys(y_field)?)?,
        _ => categories,
    };
    // Each row's hover header: its date at the grain the dates detect, as a dated band's, or a horizontal bar's date categories' own.
    let row_heads: Option<Vec<String>> = match (&date_headers, date_text) {
        (Some(bands), _) => Some(bands.headers.clone()),
        (None, true) => horizontal_heads(context, &x_texts, x_field, &dataset.schema, p.formats(context))?,
        (None, false) => None,
    };
    let label_dates = |p: &Prelude<'_>, categories: BandDomain| -> Result<BandDomain, Diagnostic> {
        let authored = p.x_ladder.labels_format().map(|authored| crate::formats::resolve_format_parts(&authored, p.formats(context))).transpose()?;
        let authored = authored.map(|format| time::authored_time_format(context, "bar", &format.spec)).transpose()?;
        date_labeled(context, categories, (horizontal, p.x_ladder.labels_expr().is_some()), authored, p.x_ladder.fiscal_start(context), x_field, &dataset.schema, p.formats(context))
    };
    let categories = if date_text { label_dates(&p, categories)? } else { categories };
    // A horizontal bar's y channel is its category, which a default mirror would repaint at the far edge.
    let mirror = facets::mirrors(placed.public_id, chart.cartesian.multiples.as_ref(), p.y_ladder.mirror(), orient == Orient::Vertical && layers.is_empty())?;
    // `mirrors` reads panels alone: a plot with no `multiples:` draws its own mirror, which is the authored one.
    let authored_mirror = matches!(p.y_ladder.mirror(), Some(board_model::style::axis::AxisMirror::Verbatim | board_model::style::axis::AxisMirror::Relabel(_)));
    let value_axis_above = orient == Orient::Horizontal && (mirror || authored_mirror || p.y_ladder.value_axis_top());
    if value_axis_above && (chart.cartesian.multiples.is_some() || chart.cartesian.support_table.is_some() || chart.style.outliers.variant == OutliersVariant::TornWithCap) {
        return Err(diag::err_bar_horizontal_top_axis_combo(placed.public_id));
    }
    let view = facets::view_width(placed.style, if orient == Orient::Horizontal { facets::ViewScale::Continuous } else { facets::ViewScale::Discrete });
    let partition = match &kept {
        Some(kept) => facets::keeping(facets::partition_rows(chart.cartesian.multiples.as_ref(), &decode(context, untrimmed)?, untrimmed, mirror, view)?, kept),
        None => facets::partition_rows(chart.cartesian.multiples.as_ref(), &decoded, dataset, mirror, view)?,
    };
    if let Some(multiples) = &chart.cartesian.multiples {
        let key = grain_key(&dataset.schema, &dataset.rows, (x_field, y_field), (color_field, group_field))?;
        // The engine validates each panel's rows with the partition columns dropped (`cartesian_errors.rs::check`), so a
        // facet field as x or `color:` leaves its key empty and a panel of two rows is a duplicate.
        let facet_fields: Vec<&String> = [&multiples.rows, &multiples.columns].into_iter().flatten().collect();
        for panel in &partition.panels {
            let held: Vec<_> = keyed_by_x(panel.rows.iter().map(|&row| &dataset.rows[row]), x_field).into_iter().map(|mut held| {
                for field in &facet_fields {
                    held.remove(field.as_str());
                }
                held
            }).collect();
            crate::checks::duplicate_rows(placed.public_id, "Bar", &key, &held)?;
        }
    }
    let percent_reads_raw = (mode == StackMode::Normalize && y_format.spec.contains('%')).then(|| {
        let measures = wide.as_ref().map_or_else(|| y_field.to_string(), |wide| wide.measures.join(", "));
        let panels: Vec<&[usize]> = partition.panels.iter().map(|panel| panel.rows.as_slice()).collect();
        crate::checks::normalize_percent_reads_raw(placed.public_id, &y_format.spec, &measures, (x_field, y_field), &dataset.rows, &panels)
    }).flatten();
    // A columns-only facet orders each panel's band by that panel's own rows (`bar/facet.rs`, `panel_cat_rows`),
    // and Vega narrows it to the panel's own categories with an x axis in each cell;
    // a rows or grid facet keeps one shared band scale. One shared band
    // draws a columns-only facet only where every panel meets every category in the band's order.
    let panel_order = |rows: &[usize]| {
        let mut seen: Vec<&Key> = Vec::new();
        for &row in rows {
            if !seen.contains(&&xs[row]) {
                seen.push(&xs[row]);
            }
        }
        seen
    };
    let effective = effective_palette(&placed.own.charts.bar.cartesian.painted.color.categorical, |own| own.palette.as_ref(), p.style)?;
    // `resolve_pattern`, then the palette every series paints in the pattern's one ink (`inked_palette`).
    let pattern_style = (&placed.style.charts.bar.pattern, placed.own.charts.bar.pattern.color.as_ref());
    let canvas_hex = cartesian::hex(placed.derive()?.frame.canvas);
    let pattern = match (authored_pattern, identity) {
        (Some(field), _) => Some(cartesian::plane_pattern(placed, dataset, (field, authored_color), pattern_style, &canvas_hex)?),
        (None, Some(series)) => Some(cartesian::identity_pattern(placed, wide.is_none().then_some(dataset), series, pattern_style, &canvas_hex)?),
        (None, None) => authored_color.map(|field| cartesian::pinned_pattern(placed, field, pattern_style, &canvas_hex)).transpose()?.flatten(),
    };
    // A layer's ink draws from the palette the pattern has not yet inked.
    let layer_palette = effective.clone();
    let effective = crate::pattern::inked_palette(effective, pattern.as_ref().map(|pattern| &pattern.resolved));
    // A scale whose highest slot the chart's own palette cannot seat is dropped.
    let seated: Vec<CategoryColorScale> = scales.iter().filter(|scale| scale.slots.values().all(|slot| *slot < effective.len())).cloned().collect();
    let scales = seated.as_slice();
    let palette_len = effective.len();
    let palette = effective;
    let derived = placed.derive()?;
    // A number `color:` is a continuous scale, not a set of series (`use_numeric_color`): a row with no number draws no bar.
    let color_channel = color_field.filter(|_| fold.is_none()).map(|field| field_channel(&dataset.schema, &dataset.rows, field, Role::Free)).transpose()?;
    // An authored gradient makes the channel a continuous scale over the column's numbers (a text column is the engine's measure-is-text error).
    // A boolean, date or date-string column keeps its categorical series: the engine's gradient reads no number in it (`use_numeric_color`).
    let gradient_reads = color_field.filter(|_| fold.is_none()).map(|field| field_kind(&dataset.schema, &dataset.rows, field)).transpose()?.is_none_or(|kind| matches!(kind, ColumnKind::Number { .. } | ColumnKind::Empty | ColumnKind::Text { date_like: false, .. }));
    let style_gradient = crate::channels::style_gradient(placed.chart, placed.own).filter(|_| gradient_reads);
    let numeric = color_field
        .filter(|_| fold.is_none())
        .map(|field| match style_gradient {
            Some(_) => cartesian::gradient_color(field, dataset, decoded.keys(field)?).map(Some).map_err(|error| error.with_sink_param("source_path", format!("charts.{}", placed.public_id).into()).with_sink_param("chart_id", placed.public_id.into())),
            None => cartesian::numeric_color(field, dataset, decoded.keys(field)?, scales, &palette, false),
        })
        .transpose()?
        .flatten()
        .filter(|colors| colors.iter().any(Option::is_some));
    // The query's declared format prints a number color's legend and tooltip.
    let color_format = match (&numeric, color_field) {
        (Some(colors), Some(field)) => p.color_format(context, board, field, &colors.iter().flatten().map(|(value, _)| *value).collect::<Vec<_>>())?,
        _ => None,
    };
    let magnitude_colored = crate::channels::magnitude_colored(placed.chart, placed.own, dataset, color_field)?;
    let mut hinge_problem = None;
    let ramp = numeric
        .as_ref()
        .map(|colors| {
            let (lo, hi) = colors.iter().flatten().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (value, _)| (lo.min(*value), hi.max(*value)));
            match style_gradient {
                Some(gradient) => {
                    let target = ScaleTarget::of(gradient);
                    let scale = ContinuousColor::gradient(&target, Some((lo, hi)), (lo, hi), derived.key_visible).map_err(Diagnostic::refused)?;
                    hinge_problem = crate::color_scale::hinge_problem(&target.palette, target.hinge.as_ref(), (target.min.or(Some(lo)), target.max.or(Some(hi))), None).map(|problem| (color_field.unwrap_or_default().to_string(), problem));
                    Ok::<_, Diagnostic>(scale)
                }
                None => ContinuousColor::sequence(placed.style, lo, hi, derived.key_visible),
            }
        })
        .transpose()?;
    let colorless: Vec<bool> = match &numeric {
        Some(colors) => colors.iter().map(Option::is_none).collect(),
        None => vec![false; dataset.rows.len()],
    };
    // `x_narrowed`: some panel holds a proper subset of the categories and the panels take their own bands: a
    // columns-only facet's vertical bar, or a horizontal bar without layers or
    // a mirror, whichever the facet's shape (`cat_narrowed`; whether the extra axis fits the card is layout's call).
    // The engine narrows over the rows it draws; a row with no number draws no bar but keeps its category in its panel's band.
    let narrower = || crate::multiples::some_panel_narrower(partition.panels.iter().map(|panel| panel.rows.iter().filter(|&&row| !colorless[row]).map(|&row| format!("{:?}", xs[row])).collect()));
    let narrowing_facet = placed_x.is_none()
        && chart.cartesian.multiples.as_ref().is_some_and(|multiples| if horizontal { layers.is_empty() && !mirror } else { multiples.rows.is_none() });
    let narrows_x = narrowing_facet && narrower();
    // A column facet whose panels all hold the chart's categories in another order still draws each panel's own order,
    // its one axis staying in the shared footer. A dated band lists its buckets by date in every panel (`vertical.rs`:
    // `sort_by_instant`), so its panels never reorder.
    let reorders_x = !horizontal
        && !narrows_x
        && placed_x.is_none()
        && date_headers.is_none()
        && chart.cartesian.multiples.as_ref().is_some_and(|multiples| multiples.rows.is_none())
        && partition.panels.iter().any(|panel| !panel.rows.is_empty() && !panel_order(&panel.rows).into_iter().eq(categories.keys().iter()));
    let own_bands = narrows_x || reorders_x;
    // A narrowed panel's band is its own categories in the order its rows meet them; a colorless horizontal bar ranks
    // them by the panel's own values, largest first (`sorts_by_value_by_default`).
    let panel_keys: Vec<Vec<Key>> = if own_bands {
        let values = decoded.keys(y_field)?.iter().map(value).collect::<Result<Vec<_>, _>>()?;
        partition
            .panels
            .iter()
            .map(|panel| {
                let mut keys: Vec<Key> = panel_order(&panel.rows).into_iter().cloned().collect();
                if date_headers.is_some() {
                    keys.sort_by_key(|key| categories.keys().iter().position(|band| band == key));
                }
                if horizontal && sort.is_none() && start_field.is_none() && color_field.is_none() {
                    let sum = |key: &Key| -> f64 { panel.rows.iter().filter(|&&row| xs[row] == *key).map(|&row| values[row].unwrap_or(0.0)).sum() };
                    keys.sort_by(|a, b| sum(b).total_cmp(&sum(a)));
                }
                keys
            })
            .collect()
    } else {
        Vec::new()
    };
    // Each row's panel; a plot of one panel is panel 0 throughout.
    let mut panel_of_row = vec![0; dataset.rows.len()];
    for (panel, rows) in partition.panels.iter().enumerate() {
        for &row in &rows.rows {
            panel_of_row[row] = panel;
        }
    }
    // The view the board holds on the chart's legend (`LegendView::of`): none where the legend cannot hide series, which then
    // draws as though no view were held. A fold's series are measures, a layer or strip names series of its own, a panel's
    // legend only previews, a normalized stack's shares would move, a color-keyed link sets its variable instead, and with no
    // visible hover emphasis nothing shows an entry hidden.
    let hover = &p.style.charts.hover_emphasis;
    let linked_by_color = link.is_some_and(|(template, _)| board_model::primitives::link_setter(template).is_some_and(|(_, channel)| channel == "color"));
    // The declared variable a link sets from the color: its options seat the series in option order, whichever the rows hold.
    let linked_whole = match (color_field, link) {
        (Some(field), Some((template, _))) if linked_by_color => {
            let by_color = board_model::primitives::link_setter(template).filter(|(_, channel)| *channel == "color");
            let scale = scales.iter().find(|scale| scale.field == field);
            crate::pie::legend_variable(placed, board, run, Some(field), by_color, magnitude_colored, scale, &dataset.rows)?
        }
        _ => None,
    };
    // The entries it lists are what the chart can draw (`Variable::narrowed_by`); a legend the host could not read lists the drawn series and
    // sets no variable, and every series keeps its slot in the whole option list.
    let (listing_variable, linked_dropped) = match linked_whole.map(|variable| variable.narrowed_by(run, placed.public_id)).transpose()? {
        Some((variable, reason)) => (Some(variable), reason.map(|reason| diag::warn_linked_legend_dropped(placed.public_id, reason))),
        None => (None, None),
    };
    let declared_variable = listing_variable.clone().filter(|_| linked_dropped.is_none());
    let linked_variable = listing_variable.filter(crate::legend_view::Variable::seats_the_rows);
    let view_param = crate::legend_view::param(placed.public_id);
    let view = match color_field {
        Some(field) if viewing && group_field.is_none() && fold.is_none() && !magnitude_colored && layers.is_empty() && chart.cartesian.support_table.is_none() && chart.cartesian.multiples.is_none() && !(stacked && mode == StackMode::Normalize) && !linked_by_color && hover.visible => {
            let held = crate::legend_view::held_series(run, &view_param)?;
            Some(Variable::view(&view_param, held, present_series(&dataset.rows, field)))
        }
        _ => None,
    };
    // A held view draws only the rows of the series it shows, over the whole chart's series, categories and zero anchor
    // (`narrowed`): the rows of a hidden series hold no value for the marks, the stacks and the value axis.
    let hidden: Vec<bool> = match (&view, color_field) {
        (Some(view), Some(field)) if view.is_held() => dataset.rows.iter().map(|row| !view.holds(&row_str(row, field))).collect(),
        _ => vec![false; dataset.rows.len()],
    };
    let narrows = hidden.iter().any(|hidden| *hidden);
    // A color with one value per category is no grouping: each category keeps one bar on a plain band. A facet asks it
    // of every panel on its own (`color_1to1_across_panels`): a panel's categories are its rows.
    // A horizontal bar asks it of the rows a view leaves; a vertical one of the whole chart's (`horizontal.rs`, `vertical.rs`).
    // A panel with no row abstains, and a chart where every panel abstains is not 1:1 (`color_1to1_across_panels`' `checked`).
    let judged: Vec<Vec<usize>> = partition.panels.iter().map(|panel| panel.rows.iter().copied().filter(|&row| !(horizontal && hidden[row]) && !colorless[row]).collect::<Vec<usize>>()).filter(|rows| !rows.is_empty()).collect();
    let one_to_one = color_field.is_some() && group_field.is_none() && !judged.is_empty() && judged.iter().all(|rows| panel_order(rows).len() == rows.len());
    // A stack paints its series baseline-first, which is the order they take palette slots in too, unless the
    // color is 1:1 with the category or the palette is empty (`palette_domain`).
    // The series' keys are their raw identity, which every lookup keys on; the legend, the hover and the plot name them by the measures' labels.
    // A number color's series are named by the text its declared format paints.
    let printed: HashMap<&str, String> = match (&numeric, &color_format) {
        (Some(row_colors), Some(format)) => row_colors.iter().flatten().map(|(value, raw)| Ok((raw.as_str(), format.paint(&context.number_locale, *value)?))).collect::<Result<_, Diagnostic>>()?,
        _ => HashMap::new(),
    };
    let shown = |raw: &str| match &fold {
        Some(fold) => fold.series.iter().find(|series| series.key == raw).expect("a folded series is a measure").display.clone(),
        None => printed.get(raw).cloned().unwrap_or_else(|| raw.to_string()),
    };
    // A category cannot be painted or named for a row that has none (`validate_color_series`); the fold would drop it silently.
    if let Some(dimension) = authored_color.filter(|_| fold.is_some() || (numeric.is_none() && color_channel == Some(ChannelType::Nominal))) {
        cartesian::reject_null_color("Bar", placed.public_id, &source.rows, dimension)?;
    }
    // A date's null is a series of its own in the legend; the legend takes a toggle only over two or more series that hold a value.
    let one_valued_series = authored_color
        .filter(|_| fold.is_none() && numeric.is_none() && color_channel != Some(ChannelType::Nominal))
        .is_some_and(|dimension| {
            let valued: HashSet<String> = source.rows.iter().filter_map(|row| row.get(dimension).filter(|value| !value.is_null()).map(|_| row_str(row, dimension))).collect();
            valued.len() < 2 && source.rows.iter().any(|row| row.get(dimension).is_none_or(Value::is_null))
        });
    // A fold's series are its measures' (crossed with the dimension), sorted, each measure owning its place whether or not a row holds a value.
    // A board that colors the field by slot lists them in this chart's own ranked order, the largest first (`ranked_series`).
    let series_domain = |field: &str| match &fold {
        Some(fold) => fold.series.iter().map(|series| series.key.clone()).collect(),
        None => {
            // A link's declared variable seats every option, whichever the rows hold: an option no row holds keeps its slot.
            let seen = match (&linked_variable, numeric.is_none()) {
                (Some(variable), true) => variable.domain().to_vec(),
                _ => color_domain_of(dataset.rows.iter().zip(&colorless).filter(|(_, none)| !**none).map(|(row, _)| row), field),
            };
            // A number color is a board scale for the engine's horizontal bar (`numeric_color` seats one), which ranks its series.
            match (crate::category_colors::category_scale_for(scales, field), numeric.is_some() && horizontal) {
                (None, false) => seen,
                _ => ranked_series(&seen, &dataset.rows, field, y_field, RankBy { start: start_field, ascending: p.y_ladder.domain().is_some_and(|(low, high)| low > high), mean: false }),
            }
        }
    };
    // A stack with no `color:` is one series: the stack's domain is baked and a `center` bar floats all the same.
    let stack_order = match color_field {
        Some(field) if stacked => {
            let authored = chart.style.series_order.map(SeriesOrder::as_str);
            Some(sorted_by_series_order(&series_domain(field), &dataset.rows, field, y_field, authored).map_err(diag::err_internal)?)
        }
        None if mode != StackMode::None => Some(vec![String::new()]),
        _ => None,
    };
    let colors = color_field
        .map(|field| {
            let domain = match &stack_order {
                _ if linked_variable.is_some() && fold.is_none() && numeric.is_none() => linked_variable.as_ref().map(|variable| variable.domain().to_vec()).unwrap_or_default(),
                Some(order) if !one_to_one => order.clone(),
                // A grouped bar's series take `series_order` as a stack's do, the largest aggregate first by default (`grouped_series_order`).
                None if !one_to_one && linked_variable.is_none() => sorted_by_series_order(&series_domain(field), &dataset.rows, field, y_field, chart.style.series_order.map(SeriesOrder::as_str)).map_err(diag::err_internal)?,
                _ => series_domain(field),
            };
            match (&numeric, &ramp) {
                (Some(row_colors), Some(ramp)) => {
                    let values: Vec<cartesian::RowColor> = domain.iter().map(|text| row_colors.iter().flatten().find(|(_, held)| held == text).cloned().ok_or_else(|| diag::err_internal(format!("a number color has no row for its series {text:?}")))).collect::<Result<_, _>>()?;
                    // A row with no number holds the first series' place: it draws no bar.
                    let held: Vec<&cartesian::RowColor> = row_colors.iter().map(|color| color.as_ref().unwrap_or(&values[0])).collect();
                    cartesian::continuous_colors(&values, &held, ramp, derived.frame.canvas, placed.ink())
                }
                _ => {
                    let series = cartesian::color_series(field, dataset, domain, decoded.keys(field)?, &(0..dataset.rows.len()).collect::<Vec<_>>(), scales, (&palette, &gray), derived.frame.canvas, placed.ink())?;
                    // A linked legend lists the options no row holds after the series the rows hold, which keep the plot's columns.
                    Ok(match &linked_variable {
                        Some(variable) if fold.is_none() && numeric.is_none() => series.plotted_first(variable.domain(), &present_series(&dataset.rows, field)),
                        _ => series,
                    })
                }
            }
        })
        .transpose()?;
    // The engine decides a chart with nothing to plot before it raises an overlap error (`lib.rs`: `nothing_to_plot`).
    let y_values = ys.iter().map(value).collect::<Result<Vec<_>, _>>()?;
    let whole_drawn: Vec<f64> = y_values.iter().flatten().copied().collect();
    let whole_y_values = y_values.clone();
    // A row with no number draws no bar, though the value axis still fits it (resolve baked the axis over every row).
    let y_values: Vec<Option<f64>> = y_values.iter().zip(&hidden).zip(&colorless).map(|((y, hidden), colorless)| y.filter(|_| !hidden && !colorless)).collect();
    let drawn: Vec<f64> = y_values.iter().flatten().copied().collect();
    let axis_fit: Vec<f64> = whole_y_values.iter().zip(&hidden).filter(|(_, hidden)| !**hidden).filter_map(|(y, _)| *y).collect();
    // Nothing to plot at all is the engine's "No results" card; a held view that shows only valueless rows leaves bars elsewhere.
    if drawn.is_empty() && whole_drawn.is_empty() && layers.is_empty() {
        return Ok(None);
    }
    // The series a grouped band's columns are split among: the ones a held view shows (`shown_among`).
    let among: Option<Vec<usize>> = match (&view, &colors) {
        (Some(view), Some(colors)) if narrows => Some((0..colors.series.len()).filter(|&series| view.holds(&colors.series[series].display)).collect()),
        _ => None,
    };
    let leader = match (&colors, color_field) {
        (Some(colors), Some(_)) if !one_to_one && !stacked && among.is_none() && colors.series.len() == 2 => {
            let mut cells: HashMap<(String, String), f64> = HashMap::new();
            // `build_data_map` over the whole chart's rows (every facet panel): a repeated cell is a row stacked over the earlier ones,
            // kept under its tier's name, so the pair's cell is the first row's; a ranged bar's rows are not tiered, the last one wins.
            // A row counts toward its cell's tier whether or not it holds a value (`row_keys`), and only a valued first row fills the cell.
            let mut seen: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();
            for (row, y) in whole_y_values.iter().enumerate().filter(|(row, _)| !colorless[*row]) {
                let key = (format!("{:?}", xs[row]), colors.series[colors.of_row[row]].display.clone());
                let first = seen.insert(key.clone());
                match (y, chart.y_start.is_some()) {
                    (Some(y), true) => {
                        cells.insert(key, *y);
                    }
                    (Some(y), false) if first => {
                        cells.insert(key, *y);
                    }
                    _ => {}
                }
            }
            let domain: Vec<String> = colors.series.iter().map(|series| series.display.clone()).collect();
            crate::stack::leading_series(&domain, &cells)
        }
        _ => None,
    };
    // The leader overlaps only under `auto` overlap, and an authored `series_order` keeps its slots, so it overlaps only when it already puts
    // the leader first; it then takes the first slot, behind the other (`leader_first`).
    let auto_overlap = matches!(&chart.style.overlap, None | Some(Engine::Rule(Overlap::Auto)));
    let led = leader.filter(|&leader| auto_overlap && (chart.style.series_order.is_none() || leader == 0));
    let column_steps = match (&colors, color_field, group_field) {
        (_, _, Some(group)) => Some(column_steps(chart, placed.public_id, group, groups, false)?),
        (Some(colors), Some(field), None) if !one_to_one && !stacked => Some(column_steps(chart, placed.public_id, &overlap_series(measures.as_deref(), field), among.as_ref().map_or(colors.series.len(), Vec::len), led.is_some())?),
        _ => None,
    };
    // A stack's series are named on an endpoint rail unless its legend is placed or shown (`endpoint_rail_request`);
    // a legend shown or placed keeps its strip, drawn where the placement decides. A facet turns
    // the `auto` rail off: its one legend names the series.
    let faceted = chart.cartesian.multiples.is_some();
    let rail_requested = placed.rail_wanted()? && !faceted && numeric.is_none();
    let negative = drawn.iter().any(|y| *y < 0.0);
    // A faceted funnel floats each panel on its own tallest stage only while the chart is layered (`facet.rs`: `layered`); otherwise
    // every panel floats on the tallest of them all, as any other centered bar does.
    let layered = labels_drawn(chart.style.marks.bar.labels.visible()) || chart.style.marks.bar.total_label.visible == Engine::Value(true) || !layers.is_empty();
    // The bars' own color domain, in this chart's ranked order where the board colors the field by slot: a bar layer sharing it stacks over it.
    let base_domain = color_field.map(|field| match &fold {
        Some(_) => color_domain_of(&dataset.rows, field),
        None => series_domain(field),
    });
    // Every layer's own x joins the shared scale; the bars' own band stays where the layers add no category (`union_x_domain`).
    let layer_columns: Vec<(&[Map<String, Value>], &str)> = layer_reads.iter().map(|read| (&read.dataset.rows[..], read.x)).collect();
    let (categories, paint_order) = if !time_x && date_headers.is_none() {
        let (widened, paint_order) = layer_x::widen_band(&categories, &layer_columns, sort.is_some())?;
        // A layer's own dates join a horizontal bar's categories raw, and the whole union reads as dates (`horizontal.rs`: `date_text`).
        let relabeled = if date_text && widened.listed() != categories.listed() { label_dates(&p, widened)? } else { widened };
        (relabeled, paint_order)
    } else {
        (categories, None)
    };
    let date_ranks = horizontal_dates.then(|| date_ranks(context, &categories));
    let date_heads: Option<HashMap<String, String>> = match date_text {
        true => horizontal_heads(context, &categories.listed(), x_field, &dataset.schema, p.formats(context))?.map(|heads| categories.listed().into_iter().zip(heads).collect()),
        false => None,
    };
    let slots = match (&date_headers, placed_x.as_mut().map(|placed_x| &mut placed_x.scale)) {
        (Some(bands), _) if point.is_some() => layer_x::Slots::instants(&categories, &bands.layer_buckets, bands.layer_headers.clone()),
        (Some(bands), _) => layer_x::Slots::bucketed(&categories, &bands.layer_buckets, &bands.layer_off_start, bands.layer_headers.clone()),
        (None, Some(ScaleKind::Time(domain))) => {
            let bar_texts: std::collections::HashSet<String> = layer_reads.iter().filter(|read| matches!(read.layer, Layer::Bar(_))).flat_map(|read| read.dataset.rows.iter().filter(|row| row.get(read.x).is_some_and(|cell| !cell.is_null())).map(|row| row_str(row, read.x))).collect();
            layer_x::Slots::time(context, domain, &layer_texts, &bar_texts, (id.as_str(), x_field), p.x_ladder.hours24())?
        }
        (None, Some(ScaleKind::Padded(_))) => {
            let mut bars: Vec<String> = dataset.rows.iter().filter(|row| row_num(row, x_field).is_some()).map(|row| row_str(row, x_field)).collect();
            bars.sort();
            bars.dedup();
            // A layer's hover heads in the x column's declared format, as the bars' own do.
            layer_x::Slots::numeric(context, &bars, &layer_texts, &|numbers| p.x_header_format(context, numbers))?
        }
        (None, _) => {
            layer_x::Slots::band(&categories).headed(date_heads.clone().unwrap_or_default())
        }
    };
    // The bars' own hover reads the grain the whole category domain detects, a layer's dates included (`horizontal.rs`: `tooltip_tu`).
    // A narrowed panel reads the grain its own categories detect (`facet.rs`: `panel_cat_rows`).
    let row_heads = match (&date_heads, date_text && own_bands) {
        (_, true) => {
            let mut heads = vec![String::new(); x_texts.len()];
            let mut dated = true;
            for (panel, keys) in partition.panels.iter().zip(&panel_keys) {
                let texts: Vec<String> = keys.iter().map(|key| if let Key::Text(text) = key { text.clone() } else { unreachable!("every x key is text: {key:?}") }).collect();
                match horizontal_heads(context, &texts, x_field, &dataset.schema, p.formats(context))? {
                    Some(panel_heads) => {
                        let by_text: HashMap<&String, &String> = texts.iter().zip(&panel_heads).collect();
                        for &row in &panel.rows {
                            heads[row] = by_text[&x_texts[row]].clone();
                        }
                    }
                    None => dated = false,
                }
            }
            dated.then_some(heads)
        }
        (Some(heads), false) => Some(x_texts.iter().map(|text| heads.get(text).cloned().ok_or_else(|| diag::err_internal(format!("the date heads hold every x, but not {text:?}")))).collect::<Result<Vec<_>, _>>()?),
        (None, false) if date_text => None,
        (None, false) => row_heads,
    };
    // The engine sizes a numeric x's bar layer by its own mark and its own x spacing (`LayerBarSizing`).
    let layer_numeric: Vec<Option<NumericBars>> = layer_reads
        .iter()
        .map(|read| match (read.layer, &numeric_bars) {
            (Layer::Bar(bar), Some(_)) => {
                let mark = layer_bar_marks(placed, bar)?;
                Ok(Some(NumericBars { width: ContinuousWidth::ladder(mark.size, mark.gap, mark.min_size, mark.max_size), min_step: crate::plot::bar_width::min_gap(read.dataset.rows.iter().filter_map(|row| row_num(row, read.x))) }))
            }
            _ => Ok(None),
        })
        .collect::<Result<_, Diagnostic>>()?;
    // A bar layer on a time scale sizes its columns by its own mark over its own instants (`TimeX::layer_columns`).
    let layer_time = layer_reads.iter().map(|read| read.time_sizing(time_bars.as_ref(), &slots)).collect::<Result<Vec<_>, _>>()?;
    // A step layer rides its bars' band edges (`step_band.apply_step_band`). Over a time x the engine draws it through the
    // continuous bars' own columns, and over grouped bars it also reshapes the bars onto the shared offset scale: both refuse by name.
    // Over a temporal x the engine's `band_x` is false (a band x is a nominal or ordinal one), so a step layer is d3's own step
    // through the bars' centers, whether they stand on instants or fill their buckets.
    let instants = time_bars.is_some() && dated.is_none();
    for read in &mut layer_reads {
        if let LayerMarks::Line(style) = &mut read.marks {
            if style.band_step.is_some() && instants {
                style.band_step = None;
            }
            if let Some(step) = style.band_step.as_mut() {
                step.dated = time_x || dated.is_some();
            }
        }
    }
    // A layer on the bars' own rows piles each facet panel's rows on their own stacks a panel's slice.
    let faceted_rows = |read: &LayerRead| (chart.cartesian.multiples.is_some() && read.layer.shares_rows(chart.cartesian.shared.base.query.as_ref())).then_some(&panel_of_row[..]);
    let layer_rows = layer_reads.iter().map(|read| read.rows(context, &slots, base_domain.as_deref().filter(|_| read.color == color_field), faceted_rows(read), horizontal, stacked)).collect::<Result<Vec<_>, _>>()?;
    // The bars and the layers share one scale, so it spans them all; a pinned layer owns its own.
    let pinned = layer_axis::pins_a_side(&layers);
    let start_values = start_field.map(|field| decoded.keys(field)?.iter().map(value).collect::<Result<Vec<_>, _>>()).transpose()?;
    // The bake's inputs that the axes' later passes move or mutate, kept for pass two.
    let (y_format_baked, baked_time, baked_number) = (y_format.clone(), placed_x.as_ref().filter(|_| time_x).map(|placed| placed.at.clone()), placed_x.as_ref().filter(|_| numeric_x).map(|placed| placed.at.clone()));
    let aliases = p.aliases.clone();
    // Pass one, before the layers claim their inks: a layer's column reads the chart's own ink; pass two (below) redoes it with the claimed ones.
    let (colors_bake, y_values_bake) = (colors.clone(), y_values.clone());
    let bake_annotations = |claimed: Option<&[layers::LayerInk]>| -> Result<(Vec<Vec<bound::Annotation>>, Vec<Diagnostic>), Diagnostic> {
        let base_ink = placed.pattern_ink()?;
        let layer_columns = layer_reads
            .iter()
            .zip(&layer_rows)
            .enumerate()
            .map(|(at, (read, rows))| {
                let decoded = decode(context, read.dataset)?;
                let xs = decoded.keys(read.x);
                let cell = |row: &LayerRow| pyrepr::py_str(read.dataset.rows[row.row].get(read.x).unwrap_or(&Value::Null));
                let points = rows
                    .iter()
                    .filter_map(|row| row.y.map(|y| (row, y)))
                    .map(|(row, y)| {
                        let point = match &row.x {
                            Pos::Time(instant) => crate::annotation::Point { x: instant.at, cell: crate::annotation::time_cell(&xs.clone()?[row.row], instant)?, y },
                            Pos::Num(at) | Pos::Span(at, _) => crate::annotation::Point { x: *at, cell: cell(row), y },
                            Pos::Band(_) => crate::annotation::Point { x: row.band as f64, cell: cell(row), y },
                        };
                        Ok((0, row.row, point))
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                crate::annotation::LayerColumn::new(at, read.y, matches!(read.layer, Layer::Area(_)), read.color, &read.dataset.rows, points, (claimed.map(|claimed| &claimed[at]), &base_ink))
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        super::bar_annotation::bake(context, &super::bar_annotation::Plotted { chart, placed, run, canvas: derived.frame.canvas, horizontal, x_type, time_x: baked_time.as_deref(), number_x: baked_number.as_deref(), on_point: point.is_some(), x_field, y_field, y_format: &y_format_baked, formats: crate::formats::Formats::new(&context.number_locale, Some(&aliases)), dataset, categories: &categories, xs, panels: &partition.panels.iter().map(|panel| panel.rows.clone()).collect::<Vec<_>>(), y_values: &y_values_bake, layer_columns: &layer_columns, color: colors_bake.as_ref().zip(color_field).map(|(colors, field)| (field, colors, palette.as_slice(), scales)) })
    };
    let (mut annotations, mut annotation_gaps) = bake_annotations(None)?;
    // An x anchor's number widens the continuous x's extent as a data value does (`continuous.rs`: `widen_numbers`).
    if let Some(XPlaced { scale: ScaleKind::Padded(padded), .. }) = placed_x.as_mut() {
        let raw = padded.axis.domain.bounds.extent;
        let anchors = crate::annotation::x_numbers(&annotations.iter().flatten().cloned().collect::<Vec<_>>(), (raw.lo(), raw.hi()));
        let (lo, hi) = anchors.into_iter().fold((raw.lo(), raw.hi()), |(lo, hi), n| (lo.min(n), hi.max(n)));
        let widened = Extent::new(lo, hi).map_err(bound::Invalid::within("bar"))?;
        padded.axis.domain.extent = widened;
        padded.axis.domain.bounds.extent = widened;
    }
    // A row with no x draws no bar yet stays in the measure's domain: the engine resolves the scale over every row.
    let unplaced: Vec<f64> = if time_x || numeric_x || dated.is_some() { untrimmed.rows.iter().filter(|row| row.get(x_field).is_none_or(Value::is_null)).filter_map(|row| row_num(row, y_field)).collect() } else { Vec::new() };
    // A bar spans from zero, so zero is data an annotation's range can meet.
    let bar_data = crate::annotation::extent_of(whole_drawn.iter().chain([&0.0]));
    let annotated = crate::annotation::y_values(&annotations.iter().flatten().filter(|annotation| annotation.layer.is_none()).cloned().collect::<Vec<_>>(), bar_data);
    let spanned_with = |(drawn, starts): (&[f64], &[f64]), keeps: &dyn Fn(&LayerRead) -> bool| -> Vec<f64> { drawn.iter().copied().chain(unplaced.iter().copied()).chain(annotated.iter().copied()).chain(starts.iter().copied()).chain(layer_reads.iter().zip(&layer_rows).filter(|(read, _)| keeps(read)).flat_map(|(_, rows)| rows.iter().filter_map(|row| row.y)).filter(|_| !pinned)).chain(layer_reads.iter().filter(|read| keeps(read)).flat_map(|read| read.start.into_iter().flat_map(|start| read.dataset.rows.iter().filter_map(move |row| row_num(row, start)))).filter(|_| !pinned)).collect() };
    let spanned_over = |drawn: &[f64], starts: &[f64]| spanned_with((drawn, starts), &|_| true);
    // The zero anchor is the whole chart's verdict: a view of one series far from zero does not float the axis.
    // A view that leaves no value to fit keeps the axis the whole chart's rows baked (`legend_view::refit`); one that shows rows fits
    // their starts and ends alone.
    let whole_starts: Vec<f64> = start_values.iter().flatten().flatten().copied().collect();
    let fit_starts: Vec<f64> = if axis_fit.is_empty() { whole_starts.clone() } else { start_values.iter().flat_map(|starts| starts.iter().zip(&hidden)).filter(|(_, hidden)| !**hidden).filter_map(|(start, _)| *start).collect() };
    let spanned = if axis_fit.is_empty() { spanned_over(&whole_drawn, &whole_starts) } else { spanned_over(&axis_fit, &fit_starts) };
    let whole_spanned = spanned_over(&whole_drawn, &whole_starts);

    // `resolve_torn_break`: a chart the cap cannot represent is the engine's error; one with nothing to tear draws plain.
    // `variant: torn` draws a tear past the card's top, which this bind does not model: a chart that has one is refused.
    let outliers = &chart.style.outliers;
    let median_multiplier = match outliers.median_multiplier {
        Engine::Value(multiplier) => Some(multiplier),
        Engine::Rule(_) => None,
    };
    // The engine tears over the whole dataset (`resolve_torn_break`, `plan_off_chart`), so a held legend view tears where the unheld chart does.
    let (whole_extents, whole_floor) = torn_outlier::bar_extents(xs.iter().zip(&whole_y_values).filter_map(|(x, y)| Some((x, (*y)?))), mode != StackMode::None);
    let mut off_chart: Option<bool> = None;
    let torn_plan = if outliers.variant == OutliersVariant::TornWithCap {
        let shape = torn_outlier::Shape {
            stack_normalize: mode == StackMode::Normalize,
            ranged: start_field.is_some(),
            multiples: faceted,
            bar_layer_on_shared_scale: false,
            authored_domain: p.y_ladder.domain(),
            zero_false: p.y_ladder.zero_setting() == Some(zero::Setting::Value(false)),
        };
        let plan = torn_outlier::resolve(placed.public_id, &shape, &whole_extents, whole_floor, (p.y_ladder.headroom(), median_multiplier), &[])?;
        // A time scale's bars own their extents and a tear spans one shared width: the engine's own error.
        if plan.is_some() && time_bars.is_some() {
            return Err(diag::err_torn_outlier_unsupported(placed.public_id, "on a bar whose x is a date axis"));
        }
        plan
    } else {
        let layer_top = annotated.iter().copied().chain(layer_rows.iter().flatten().filter_map(|row| row.y).filter(|_| !pinned)).reduce(f64::max);
        // `plan_off_chart`: a shape the off-chart bar cannot draw drops the automatic break and draws plain; only a pinned axis maximum a bar passes
        // still draws plain under a warning.
        // Only a quantitative x is left out (`quantitative_x`); a temporal x tears like a band.
        let drawable = !value_reversed
            && numeric_bars.is_none()
            && mode == StackMode::None
            && !faceted
            && !drawn_layers(chart).iter().any(|layer| matches!(layer, Layer::Bar(_)))
            && start_field.is_none()
            && p.y_ladder.mirror().is_none()
            && p.y_ladder.zero_setting() != Some(zero::Setting::Value(false));
        off_chart = torn_outlier::off_chart_break(&whole_extents, (p.y_ladder.headroom(), median_multiplier), p.y_ladder.domain(), layer_top).map(|_| drawable);
        // An automatic break pins the axis to the plot the uncut bars alone would have, so the renderer needs no second rule.
        if let (Some(true), None) = (off_chart, p.y_ladder.domain()) {
            let layer_floor = crate::annotation::y_values(&annotations.iter().flatten().cloned().collect::<Vec<_>>(), bar_data).into_iter().chain(layer_rows.iter().flatten().filter_map(|row| row.y).filter(|_| !pinned)).fold(whole_floor, f64::min);
            let break_value = torn_outlier::off_chart_break(&whole_extents, (p.y_ladder.headroom(), median_multiplier), None, layer_top).expect("an automatic break was just found");
            p.y_ladder.bake_domain((if layer_floor < 0.0 { d3rs::measure_axis::apply_negative_headroom(layer_floor, p.y_ladder.headroom()) } else { 0.0 }, break_value));
        }
        None
    };
    let labels: HashMap<String, String> = chart.cartesian.labels.field_labels.clone().into_iter().collect();
    let y_zero = zero::verdict(Family::Bar { stacked, y_start: start_field.is_some(), date_span }, p.y_ladder.zero_setting(), &whole_spanned);
    // A layer joining the bars' scale makes it round like any shared scale (`nice_shared_scale`).
    let nice = (!layers.is_empty() && !pinned).then_some(true);
    // `value_domain_and_ticks` nices a horizontal bar's extent only where resolve baked no ladder: a
    // right-hand axis or a facet panel (`_domain.py`), neither of which a horizontal bar reaches here
    // (its categories stand left, and it refuses `multiples:`), so both orientations
    // fit their extent.
    let y_percent = cartesian::is_percent(&y_format);
    let band_of: HashMap<&Key, usize> = categories.keys().iter().enumerate().map(|(band, key)| (key, band)).collect();
    // A stack's series pile over each band baseline first, each facet panel's bands its own columns (a pile is keyed by
    // its panel and category, `stacked_domain_top`); its ladder tops out at the tallest pile of them all.
    let bands = categories.keys().len();
    // A continuous time x draws its bars at their instants and the engine's rail reads its columns in time order (`TimeX::read`'s
    // `cats`), whatever order the rows arrive in; any other x reads the bands as drawn.
    let time_rank: Option<Vec<usize>> = placed_x.as_ref().map(|placed_x| {
        let instants: Vec<f64> = placed_x.at.iter().map(|at| match at { Some(Pos::Time(instant)) => instant.at, Some(Pos::Num(at)) => *at, other => unreachable!("a continuous x places each row at a position: {other:?}") }).collect();
        let mut sorted = instants.clone();
        sorted.sort_by(f64::total_cmp);
        sorted.dedup();
        instants.iter().map(|at| sorted.partition_point(|held| held < at)).collect()
    });
    let rail_band = |row: usize| time_rank.as_ref().map_or_else(|| band_of[&xs[row]], |rank| rank[row]);
    let column = |row: usize, band: usize| (panel_of_row[row] * bands + band) * groups + group_of_row[row];
    let stack_slot = |series: &Series| stack_order.as_ref().and_then(|order| order.iter().position(|name| *name == series.display));
    let row_slot = |row: usize| colors.as_ref().map_or(Some(0), |colors| stack_slot(&colors.series[colors.of_row[row]]));
    // The piles of the series over each row's column, `band` naming the column: the drawn bands, or the rail's time order.
    let piled = |band: &dyn Fn(usize) -> usize, filled: bool, y_values: &[Option<f64>]| -> Result<Option<Stack>, Diagnostic> {
        match &stack_order {
            Some(order) => {
                let mut cells: Vec<(usize, usize, f64)> = (0..xs.len()).filter_map(|row| Some((row_slot(row).expect("a stacked series has its slot"), column(row, band(row)), y_values[row]?))).collect();
                if filled {
                    // A series with no datum in a column stacks there as a zero (`stacked_rail_anchors`).
                    let held: HashSet<(usize, usize)> = cells.iter().map(|&(slot, column, _)| (slot, column)).collect();
                    cells.extend((0..order.len()).flat_map(|slot| (0..partition.panels.len() * bands * groups).map(move |column| (slot, column))).filter(|cell| !held.contains(cell)).map(|(slot, column)| (slot, column, 0.0)));
                }
                // A centered stack floats on the tallest pile of its sign layer, which a corner radius over values of both signs splits.
                let split = CenterStack::splits(Some(chart.style.marks.bar.border.radius), cells.iter().map(|&(_, _, y)| y));
                let center = (mode == StackMode::Center).then(|| CenterStack::over([cells.iter().map(|&(_, column, y)| (column, y))], split));
                let mut stack = Stack::new(mode, order.clone(), partition.panels.len() * bands * groups, &cells, center).map_err(diag::err_internal)?;
                if is_funnel(placed) && mode == StackMode::Center && partition.panels.len() > 1 && (layered || split) {
                    stack.centered_by_group(&(0..partition.panels.len()).map(|panel| panel * bands..(panel + 1) * bands).collect::<Vec<_>>());
                }
                Ok(Some(stack))
            }
            None => Ok(None),
        }
    };
    let stack = piled(&|row| band_of[&xs[row]], false, &y_values)?;
    // A view that leaves no value to pile keeps the axis the whole chart's piles span.
    let axis_stack = if drawn.is_empty() { piled(&|row| band_of[&xs[row]], false, &whole_y_values)? } else { None };
    // `key.type: direct` names the series on the rail whatever the shape: a requested rail stands untouched;
    // the shapes the engine then draws otherwise or refuses are refused here by name.
    let asks_endpoints = color_field.is_some() && placed.asks_endpoints()?;
    let sorted_on_numbers = chart.cartesian.sort.as_ref().is_none_or(|sort| dataset.rows.iter().any(|row| crate::rows::row_num(row, sort.by.as_str()).is_some()));
    // Keyed colorless layers over a vertical bar with plain x and y columns would share the rail that `key.type: direct` asks for
    // (`layered_endpoint_rail_fires`). The rail anchors on one y scale, which a pinned layer leaves: the engine raises that for any
    // base ahead of any tier, and a tiny card draws its legend with the error carried on the plane (`Plane::with_wide_error`).
    let keyed = || layers.iter().filter(|layer| layer.base().key);
    let rail_shared = fold.is_none() && orient == Orient::Vertical && keyed().next().is_some() && keyed().all(|layer| layer.base().color.is_none()) && chart.cartesian.multiples.is_none() && placed.asks_endpoints()?;
    let layers_pinned = layers.iter().any(|layer| layer.base().axis_y.as_ref().is_some_and(|axis| axis.position.is_some()));
    if let (false, true, true) = (rail_off, rail_shared, layers_pinned) {
        return Err(diag::err_layer_axis_position_endpoint_labels(placed.public_id));
    }
    // Over a colorless base the rail would name the base and each layer, so it retires the legend, and neither the legend nor the rail is drawn.
    let layered_rail = (rail_shared && color_field.is_none() && !rail_off).then_some(layers_pinned);
    if asks_endpoints {
        // `endpoint_rail` raises these three on a stack whose rail is requested: the cumulative anchors need an orderable sort,
        // a stack that is not centered (a top rail) and no negative segment.
        if stacked && !rail_off {
            if !sorted_on_numbers {
                let sort = chart.cartesian.sort.as_ref().expect("an unorderable sort is authored");
                return Err(diag::err_endpoint_labels_unorderable_sort(placed.public_id, sort.by.as_str()).with_sink_param("source_path", format!("charts.{}", placed.public_id).into()));
            }
            if orient == Orient::Horizontal && mode == StackMode::Center {
                return Err(diag::err_endpoint_labels_center_stack(placed.public_id));
            }
            if negative {
                return Err(diag::err_endpoint_labels_negative_stack(placed.public_id).with_sink_param("source_path", format!("charts.{}", placed.public_id).into()));
            }
        }
    }
    // Direct labeling is what `auto` means; these disqualifiers name the series in a legend instead: a
    // negative measure, layers, a sort on a column holding no number, a center stack laid out horizontally, and a chart
    // where no category piles two series.
    // A horizontal rail names the series on the row nearest it: the first, or the last under `key.direct.edge: bottom`.
    let rail_below = orient == Orient::Horizontal && placed.direct_key()?.edge == DirectEdge::Bottom;
    let anchor_band = if rail_below { band_of.len().saturating_sub(1) } else { 0 };
    let (railed, auto_rail) = {
        let horizontal = orient == Orient::Horizontal;
        let whole_cells = || (0..xs.len()).filter(|&row| whole_y_values[row].is_some());
        let piles = whole_cells().count() > whole_cells().map(|row| band_of[&xs[row]]).collect::<HashSet<_>>().len();
        let names_series = chart.cartesian.support_table.as_ref().is_some_and(|table| table.names_series());
        // A horizontal rail has no cascade to seat a series absent from its anchor row (a wide chart with no `color:` dimension passes).
        // Resolve reads every row, a held view's hidden ones too.
        let reaches_anchor = !horizontal || (fold.is_some() && authored_color.is_none()) || colors.as_ref().is_none_or(|colors| whole_cells().filter(|&row| band_of[&xs[row]] == anchor_band).map(|row| colors.of_row[row]).collect::<HashSet<_>>().len() == colors.series.len());
        let auto_rail = reaches_anchor && stacked && group_field.is_none() && !faceted && !names_series && !negative && layers.is_empty() && sorted_on_numbers && !(horizontal && mode == StackMode::Center) && piles;
        // A horizontal rail is the stacked chart's top strip: a grouped horizontal bar names its series in the legend whatever the edge.
        (!rail_off && !faceted && ((asks_endpoints && !(horizontal && !stacked)) || (rail_requested && auto_rail)), auto_rail)
    };
    if railed && value_axis_above && !rail_below {
        return Err(diag::err_bar_horizontal_top_axis_combo(placed.public_id));
    }
    if railed {
        if let Some(error) = cartesian::rail_legend_error(placed, color_field.is_some())? {
            return Err(error);
        }
    }
    let normalized = stack.as_ref().is_some_and(|stack| stack.mode() == StackMode::Normalize);
    // The format a share axis's `.0%` pin replaces: value labels and the gutter's estimate still print through it.
    let value_format = y_format.clone();
    // Each railed series' anchor: a stack's band midpoint in its last full column (`Stack::rail_anchors`), or a grouped bar's last
    // bar's value, read: rows ranked by the drawn band order, then `last_nonnull_value_per_series`.
    let rail_anchors: Option<Vec<Option<f64>>> = match (railed, &stack) {
        (false, _) => None,
        (true, Some(drawn)) => {
            let colors = colors.as_ref().expect("a rail names a `color:` series");
            let timed = time_rank.as_ref().map(|_| piled(&rail_band, false, &y_values)).transpose()?.flatten();
            let anchors = timed.as_ref().unwrap_or(drawn).rail_anchors();
            // A series no row of the view holds anchors zero-height in the last column (`stacked_rail_anchors`).
            let filled = if anchors.iter().any(Option::is_none) { piled(&rail_band, true, &y_values)? } else { None };
            Some(colors.series.iter().map(|series| {
                let slot = stack_slot(series).expect("a stacked series has its slot");
                anchors[slot].or_else(|| filled.as_ref().map(|filled| crate::stack::rail_anchor(filled.span(slot, bands - 1))))
            }).collect())
        }
        (true, None) => {
            let colors = colors.as_ref().expect("a rail names a `color:` series");
            let field = color_field.expect("a rail names a `color:` series");
            let mut domain = vec![String::new(); categories.keys().len()];
            for row in 0..xs.len() {
                domain[rail_band(row)] = crate::rows::row_str(&dataset.rows[row], x_field);
            }
            let ranked = crate::rows::x_ranked_rows(&dataset.rows, x_field, &domain).map_err(diag::err_internal)?;
            let last = crate::rows::last_nonnull_value_per_series(&ranked, x_field, y_field, field).map_err(diag::err_internal)?;
            let mut raw: Vec<Option<String>> = vec![None; colors.series.len()];
            for (row, cells) in dataset.rows.iter().enumerate() {
                raw[colors.of_row[row]].get_or_insert_with(|| crate::rows::row_str(cells, field));
            }
            Some(raw.into_iter().map(|raw| raw.and_then(|raw| last.get(&raw).copied())).collect())
        }
    };
    let independent = chart.cartesian.multiples.as_ref().is_some_and(|multiples| multiples.scale == MultiplesScale::Independent);
    let y_labeling = cartesian::axis_labeling(&p.y_ladder, placed, "bar", horizontal, !horizontal, &y_format, !horizontal, None)?;
    // Each panel of an independent scale owns its axis over its own rows (`value_domain_rows`), its first the plot's `y_axis`.
    let mut panel_axes = Vec::new();
    if independent {
        let all = Extent::new(drawn.iter().copied().fold(f64::INFINITY, f64::min), drawn.iter().copied().fold(f64::NEG_INFINITY, f64::max)).map_err(bound::Invalid::within("bar"))?;
        for panel in &partition.panels {
            let mut values: Vec<f64> = panel.rows.iter().filter_map(|&row| y_values[row]).collect();
            // A panel's stack domain spans its own piles' totals, each sign summed on its own (`value_domain_rows`).
            if stack.is_some() {
                let mut piles: HashMap<(&Key, bool), f64> = HashMap::new();
                for &row in &panel.rows {
                    if let Some(value) = y_values[row] {
                        *piles.entry((&xs[row], value < 0.0)).or_default() += value;
                    }
                }
                values = piles.into_values().collect();
            }
            // A pile stands on its baseline, so a stack's axis is zero-anchored whatever the ladder says (`stacked_axis`).
            let zero = if stack.is_some() { bound::Zero::Anchored } else { zero::verdict(Family::Bar { stacked: false, y_start: false, date_span: false }, p.y_ladder.zero_setting(), &values) };
            let mark = if stack.is_some() || horizontal { domain::Mark::Bar } else { domain::Mark::VerticalBar };
            // A horizontal panel's layers stand on its own ladder: its domain is not re-niced by them. Only a horizontal panel keeps the
            // ladder's count: a vertical one, stacked or not, ticks by its height (`independent`).
            panel_axes.push(cartesian::independent_measure_axis(context, &p.y_ladder, zero, (&values, all), y_format.clone(), mark, (nice.filter(|_| !horizontal), horizontal), y_labeling.clone())?);
        }
    }
    // A group's bars each pile a fraction of what a layer over all of them totals, so the shared domain holds the layers' values,
    // where a plain stack's layer rests on its pile's top.
    let group_layer_values: Vec<f64> = layer_rows.iter().filter(|_| group_field.is_some() && !pinned).flatten().filter_map(|row| row.y).collect();
    let mut y_axis = if independent {
        panel_axes.remove(0)
    } else if let Some(plan) = &torn_plan {
        let mark = if start_field.is_some() { domain::Mark::Bar } else { domain::Mark::VerticalBar };
        cartesian::torn_axis(context, &p.y_ladder, plan, (stack.as_ref(), railed), y_format, mark, &spanned, y_labeling)?
    } else if let Some(stack) = &stack {
        // A share axis sizes a right gutter over the unit extent in the share format it draws (`estimated_gutter`), so "100%" fits.
        let mut axis = cartesian::stacked_axis(context, &p.y_ladder, (axis_stack.as_ref().unwrap_or(stack), &group_layer_values), if normalized { cartesian::share_format() } else { y_format }, domain::Mark::Bar, y_zero, (railed || (!layers.is_empty() && !pinned && !normalized), false, narrows && !axis_fit.is_empty() && matches!(mode, StackMode::Zero | StackMode::Center) && p.y_ladder.values()?.is_none()), y_labeling)?;
        if normalized {
            axis.estimate = Some(Box::new(bound::GutterEstimate { rows: bound::Extent::new(0.0, 1.0).map_err(bound::Invalid::within("bar"))?, format: None, unbaked: true, log_base: None, measured: false }));
        }
        axis
    } else if date_span {
        // The scale is the dates' exact extent: Vega-Lite never nices a time scale (`span::date_axis`).
        let (lo, hi) = spanned.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), day| (lo.min(*day), hi.max(*day)));
        let extent = Extent::new(lo, hi).map_err(bound::Invalid::within("bar"))?;
        let count = match cartesian::count(&p.y_ladder)? {
            Some(Count::N(count)) => Some(count.max(1)),
            Some(Count::Auto) => Some(Count::Auto.target()),
            None => None,
        };
        let domain = bound::ValueDomain { scale: bound::ValueScale::Linear, extent, zero: bound::Zero::Free, headroom: 0.0, authored: None, ladder: bound::Ladder::Dates { count }, min: None, max: None, bounds: bound::Bounds { extent, reason: bound::BoundsReason::Fitted }, gutter: None };
        cartesian::value_axis(domain, y_format, y_labeling, false)?
    } else {
        let mark = if start_field.is_some() { domain::Mark::Bar } else { domain::Mark::VerticalBar };
        if !layers.is_empty() && !pinned {
            // Only the bars' own rows fit a ranged bar's floor: a layer's zero anchors the ladder, never the domain.
            let base_low = axis_fit.iter().copied().chain(unplaced.iter().copied()).chain(fit_starts.iter().copied()).fold(f64::INFINITY, f64::min);
            match (start_field, y_zero) {
                (Some(_), Zero::Anchored) if base_low.is_finite() && p.y_ladder.values()?.is_none() => cartesian::floored_measure_axis(context, &p.y_ladder, y_zero, (&spanned, base_low), y_format, mark, nice, y_labeling)?,
                _ => {
                    let mut axis = cartesian::layered_measure_axis(context, &p.y_ladder, y_zero, &spanned, y_format, mark, (nice, None, false), y_labeling)?;
                    // `nice_shared_scale` filters a baked ladder by the niced floor only when it is not zero.
                    if matches!(axis.domain.ladder, Ladder::Authored(_)) && axis.domain.bounds.extent.lo() == 0.0 {
                        axis.domain.bounds.reason = bound::BoundsReason::LayerNiced;
                    }
                    axis
                }
            }
        } else {
            cartesian::measure_axis(context, &p.y_ladder, y_zero, &spanned, y_format, mark, nice.or(railed.then_some(true)), y_labeling)?
        }
    };
    // A reversed value axis is a descending pair of the domain it drew, as an authored one is (`horizontal.rs`).
    if value_reversed {
        for axis in std::iter::once(&mut y_axis).chain(panel_axes.iter_mut()) {
            axis.domain.reverse();
        }
    }
    // The top row's piles on the span the stacked measure domain divides by: an authored domain, else zero to the stack's headroom top.
    let crowd = match (&colors, &stack_order) {
        (Some(colors), Some(order)) if auto_rail && orient == Orient::Horizontal => {
            let mut top: HashMap<&str, f64> = HashMap::new();
            for row in (0..xs.len()).filter(|&row| band_of[&xs[row]] == anchor_band) {
                if let Some(y) = y_values[row] {
                    top.insert(colors.series[colors.of_row[row]].display.as_str(), y);
                }
            }
            // A held view's rail names the series it shows alone.
            let order: Vec<&String> = order.iter().filter(|name| !narrows || view.as_ref().is_none_or(|view| view.holds(name))).collect();
            let piles: Vec<f64> = order.iter().map(|name| top.get(name.as_str()).copied().unwrap_or(0.0)).collect();
            let total: f64 = piles.iter().sum();
            let mut below = 0.0;
            let marks = order
                .iter()
                .zip(&piles)
                .map(|(name, &pile)| {
                    let mid = below + pile / 2.0;
                    below += pile;
                    bound::RailMark { text: shown(name), mid: if normalized && total > 0.0 { mid / total } else { mid }, pile }
                })
                .collect();
            let span = if normalized {
                Some((0.0, 1.0))
            } else if let Some(authored) = &y_axis.domain.authored {
                let (lo, hi) = (authored.extent.lo(), authored.extent.hi());
                (hi > lo).then_some((lo, hi))
            } else {
                // The stack's own top: the engine's span ignores the annotations a pin reaches for.
                let tallest = stack.as_ref().map_or(0.0, Stack::tallest);
                (tallest > 0.0).then(|| (0.0, crate::plot::domain::headroom_top(tallest, y_axis.domain.headroom, y_percent, (0.0, tallest))))
            };
            Some(bound::RailCrowd { marks, span, font: placed.direct_key()?.font, gutter: Vec::new() })
        }
        _ => None,
    };
    // A bar or area layer paints under a clip when the shared scale leaves its zero baseline out (`bar_clip`); a pile past the
    // scale, which spans the layers' values and not their piles, grows the view in layout (`layer_ink`).
    // A plain horizontal bar's axis reaches zero (`zero: true`), so an authored pair that leaves it out is widened to hold it
    // and the bars stand on the plot's edge; a ranged or vertical bar keeps its pair (`authored_domain_and_ticks`).
    if let (true, None, Some(authored)) = (horizontal, start_field, y_axis.domain.authored) {
        let widened = Extent::new(authored.extent.lo().min(0.0), authored.extent.hi().max(0.0)).map_err(bound::Invalid::within("bar"))?;
        y_axis.domain.extent = widened;
        y_axis.domain.bounds.extent = widened;
    }
    // `{{ value | format }}` prints in the format the value axis' baked ladder gives (`_annotations.py`: `render`, after the axes
    // resolve); an independent scale bakes no ladder to read.
    if !independent {
        crate::annotation::retext(context, &mut annotations, placed.public_id, &cartesian::annotation_format(&y_axis)?, p.formats(context))?;
    }
    // A layer's shared scale re-filters the baked ladder, an authored one included, with an epsilon of `hi * 1e-9` (`nice_shared_scale`),
    // which is negative under a domain wholly below zero: both end rungs fall outside it and are never drawn, though the gutter was
    // sized over them; a torn axis' break leaves its next rung past the domain the same way. An independent scale is not shared
    // (`shares_this_scale`).
    let drops_end_rungs = |axis: &bound::ValueAxis| nice == Some(true) && (!independent || axis.domain.bounds.extent.hi() < 0.0) && (axis.domain.bounds.extent.hi() < 0.0 || torn_plan.is_some());
    for axis in std::iter::once(&mut y_axis).chain(panel_axes.iter_mut()) {
        if !drops_end_rungs(axis) {
            continue;
        }
        let (lo, hi) = (axis.domain.bounds.extent.lo(), axis.domain.bounds.extent.hi());
        let eps = hi * 1e-9;
        let keeps = |rung: &bound::Rung| rung.value <= hi + eps && (lo == 0.0 || rung.value >= lo - eps);
        match &axis.domain.ladder {
            bound::Ladder::Fixed(fixed) => {
                let refilter = |ladder: &bound::FixedLadder| {
                    let (inner, dropped): (Vec<_>, Vec<_>) = ladder.rungs().iter().cloned().partition(keeps);
                    Ok::<_, bound::Invalid>(bound::FixedLadder::new(inner, ladder.bounds())?.with_undrawn(dropped).with_baked(ladder.baked().to_vec()))
                };
                let by_step = fixed.steps().iter().map(|(step, ladder)| Ok((*step, refilter(ladder)?))).collect::<Result<Vec<_>, bound::Invalid>>().map_err(bound::Invalid::within("bar"))?;
                axis.domain.ladder = bound::Ladder::Fixed(refilter(fixed).map_err(bound::Invalid::within("bar"))?.with_steps(by_step));
            }
            bound::Ladder::Authored(rungs) => {
                let inner = rungs.iter().filter(|rung| keeps(rung)).cloned().collect();
                axis.domain.ladder = bound::Ladder::Authored(inner);
            }
            _ => {}
        }
    }
    let bounds = y_axis.domain.bounds.extent;
    // A bar layer under the plot clip paints inside the plot whatever its values, and a horizontal ranged one outside it grows the
    // view to hold its ends (`across_reach`).
    let clip = !pinned && layers::baseline_outside_domain(&y_axis.domain);
    // The engine sizes a reversed domain's plot around the bars that run past it, which collapses the plot: every bar is flat, and it
    // raises `ERR-CHART-PAINTED-NO-MARKS` (`BarStyle::flat`).
    let reversed_past = !horizontal && !faceted && layer_reads.is_empty() && stack.is_none() && start_field.is_none() && torn_plan.is_none() && y_axis.domain.authored.is_some_and(|authored| authored.reversed && y_values.iter().flatten().any(|value| *value < authored.extent.lo() || *value > authored.extent.hi()));
    // A bar past the scale's maximum is cut at its card's top edge (a horizontal bar's, the right) and ends in a tear (`bar/off_chart.rs`: `off_chart_max`). Its extent
    // folds from zero, so a domain wholly below zero cuts every bar.
    let cut_at = (!faceted
        && !layer_reads.iter().any(|read| matches!(read.layer, Layer::Bar(_)))
        && stack.is_none()
        && start_field.is_none()
        && torn_plan.is_none()
        && !(mirror || authored_mirror)
        && y_axis.domain.authored.is_some_and(|authored| !authored.reversed)
        && bounds.lo() < bounds.hi()
        && y_values.iter().flatten().fold(0.0, |top, value| f64::max(top, *value)) > bounds.hi())
    .then_some(bounds.hi());
    // A line layer's marks clip as one group where the scale's floor stands above zero (`vertical.rs`, `AreaFrame::clip`).
    let floored = !pinned && bounds.lo() > 0.0;
    // A horizontal bar's measure axis is the ruler along the bottom, and its category axis stands
    // beside the plot where `axis_x.position` puts it, on the left unless a reversed value axis moves the zero line right.
    // Layout reads the category's edge off the first y style, which the horizontal arm stands beside the plot, and the measure's edge (bottom, or
    // top for `axis_y.position: top`) off the x style.
    let (mut axis_styles, [x_shown, mut y_shown]) = cartesian::axes(context, &p, Some(&y_axis.domain), placed.scope, "bar", false, horizontal, !horizontal && !railed && layered_rail.is_none(), true, false, !layers.is_empty() && shared_y.is_some())?;
    axis_styles.xray = cartesian::xray(&p.style.charts, run.env.page_runtime);
    axis_styles.bar_overhang = Some(p.style.charts.hover_emphasis.details.overhang);
    // The continuous arm draws every baked rung of its value axis: the engine applies no `labelOverlap` there (`bar/continuous.rs`).
    if numeric_x {
        if let Some(labels) = axis_styles.y[0].labels.as_mut() {
            labels.min_gap = f64::MIN;
        }
    }
    // The family's `ticks.visible: false` is a category axis's: a number x with no gridline of its own ticks its labels as a
    // histogram's does, unless the chart's own `axis_x.ticks.visible` says otherwise.
    let own_ticks = p.tiers.own.axis_x.is_some_and(|own| !matches!(crate::walk::sparse(&own.ticks.visible), model_core::Tri::Unset));
    if numeric_x && !horizontal && !own_ticks && axis_styles.x.grid.is_none() {
        axis_styles.x.ticks = Some(axis_styles.x.tick_look.clone());
    }
    let category_ticks = axis_styles.x.ticks.is_some();
    if horizontal {
        std::mem::swap(&mut axis_styles.y[0].side, &mut axis_styles.x.side);
    }
    // A reversed value axis puts the zero line on the right, and an unplaced category axis goes with it, its labels
    // starting past the padding as a moved axis's do (`horizontal.rs`: `cat_on_right`).
    let reversed = y_axis.domain.authored.is_some_and(|authored| authored.reversed);
    if horizontal && reversed && (chart.cartesian.multiples.is_some() || chart.cartesian.support_table.is_some()) {
        return Err(Diagnostic::new(&codes::ERR_ENGINE_REFUSED, [("message", format!("bar: chart {:?} has a reversed value axis (axis_x.scale.x_reverse or a descending axis_y domain) with facets or a support table, which is not supported", placed.public_id).into())]).with_sink_param("raised", serde_json::json!(true)));
    }
    if horizontal && reversed && color_field.is_some_and(|color| color != x_name) && stack_of(chart) != StackMode::None {
        return Err(Diagnostic::new(&codes::ERR_ENGINE_REFUSED, [("message", format!("bar: chart {:?} is stacked under a reversed value axis (axis_x.scale.x_reverse or a descending axis_y domain), which is not supported", placed.public_id).into())]).with_sink_param("raised", serde_json::json!(true)));
    }
    // An authored `axis_x.position` keeps the categories there; only an unplaced axis follows the zero line (`cat_on_right`).
    if horizontal && start_field.is_none() && reversed && axis_styles.y[0].side == bound::Side::Left && p.x_ladder.position_x().is_none() {
        axis_styles.y[0].side = bound::Side::Right;
        axis_styles.x.moved = true;
    }
    // A bar tears only over a start column (`ValueTear` in `vertical.rs` and `horizontal.rs` reads `y_start`, `continuous.rs` does not); any other draws plain.
    if start_field.is_none() || numeric_bars.is_some() {
        axis_styles.y[0].torn_baseline = None;
    }
    // A band axis lists its categories through the axis's number format, in its caption and on its labels alike.
    let band_format = cartesian::band_format(context, &p)?;
    let mut crowd = crowd;
    if let Some(crowd) = crowd.as_mut() {
        let raw = dimension_texts(&dataset.rows, x_field);
        crowd.gutter = if p.x_ladder.labels_expr().is_some() {
            raw
        } else {
            let case = axis_styles.x.labels.as_ref().map_or(LetterCase::None, |labels| labels.case);
            raw.iter().map(|text| crate::formats::locale::category_label_text(&context.number_locale, text, band_format.as_deref(), case)).collect::<Result<_, _>>()?
        };
    }
    cartesian::check_mirror(mirror || axis_styles.y[0].mirror, crate::mirror::Facts { chart_id: placed.public_id, multiples: chart.cartesian.multiples.is_some(), layered: !layers.is_empty(), own_scale: horizontal || crate::layer_axis::pins_a_side(&layers), measures: measures.as_deref().unwrap_or(&[]), rail: railed })?;
    // Panels' grid draws their ghost (`facets::mirrors`); a plot alone draws its own.
    axis_styles.y[0].mirror &= matches!(partition.layout, bound::Panels::Single);
    if horizontal {
        axis_styles.x.crowding = None;
    }

    // The runtime gathers the marks sharing one band's header into a card (`collectMatchingMarks`), so the value's unit prints a
    // row per series and per layer on the base's format there, a pile's total and a range's start and end. A share is a unit of
    // its own, and each numeric `tooltip:` column prints one row per gathered series: one row reads as prose, several as a column.
    let Some(ChartQuery::Hoisted(query)) = &chart.cartesian.shared.base.query else {
        return Err(diag::err_internal("a cartesian chart reaches bind with its query hoisted"));
    };
    let piled_with_series = colors.is_some() && stack.is_some();
    let gathered = colors.as_ref().map_or(1, |colors| colors.series.len());
    let base_layers = layers.iter().zip(&declared).filter(|(layer, declared)| !layer_axis::has_own_format(**layer, declared.as_ref())).count();
    let register = hover_register(gathered + base_layers + usize::from(start_field.is_some()) + usize::from(piled_with_series));
    let tooltip_format = p.tooltip_format(context, register, &drawn)?;
    let extras = crate::tooltip::resolve(&chart.tooltip.tooltip, &chart.cartesian.labels.field_labels, board, Some(query), &dataset.rows, p.formats(context), placed.public_id, gathered)?;
    let locale = &context.number_locale;
    // A label's own format, else the measure axis's, voted by the values it paints.
    // Ribboned bars are stages: each label is a datum beside its mark, formatted as a callout's value (`callout_label_format`:
    // the label's own, the column's declared, then the column's type default), not a reading of the measure ruler.
    let stage_labels = chart.style.marks.bar.ribbons.visible;
    // A cut bar and a cap print in the labels' own format, a run's included.
    let bar_labels = &chart.style.marks.bar.labels;
    let labels_run = (*bar_labels.visible() == Engine::Value(LabelVisible::All) && bar_labels.labels.base.field.is_none()).then(|| drawn.clone());
    // A run of labels on every mark beside a measure axis that shows its labels drops the unit that axis declares.
    let axis_labeled = p.y_ladder.labels_visible() != Some(&Engine::Value(false)) && !normalized;
    let label_format = |authored: Option<&board_model::primitives::NumberTimeFormatSpec>, stage: bool, run: Option<&[f64]>| {
        let own = authored.map(|authored| authored_over(&[Tri::Value(authored)]).expect("a set `format:` reads as a format"));
        if stage && stage_labels {
            let declared = crate::kpi::declared_column_format(board, chart_query, &[y_field], p.formats(context), false)?;
            let cells: Vec<Option<&serde_json::Number>> = dataset.rows.iter().map(|row| row.get(y_field).and_then(Value::as_number)).collect();
            let tiers = Tiers { own: own.as_ref(), column: declared.as_ref(), inferred: crate::formats::inferred_number_format(y_field, &cells), ..Tiers::default() };
            return Ok((column_format(Kind::Number, tiers, p.formats(context), None, Some(Notation::Narrative), &drawn)?, None));
        }
        match &own {
            None => value_format.label_fallback((!normalized).then_some(run.unwrap_or(&drawn)), run.is_some(), axis_labeled),
            Some(own) => Ok((column_format(Kind::Number, Tiers { own: Some(own), ..Tiers::default() }, p.formats(context), None, Some(Notation::Narrative), &drawn)?, None)),
        }
    };
    // A panel's rows lose their facet field, so a bar whose y is one has no value to stand on: the panels draw their axes
    // over the pooled domain and no bar.
    let y_is_facet = chart.cartesian.multiples.as_ref().is_some_and(|multiples| [&multiples.rows, &multiples.columns].into_iter().flatten().any(|field| field.as_str() == y_field));
    let y_values = if y_is_facet { vec![None; y_values.len()] } else { y_values };
    // A ranged bar's tooltip names its start, end and difference unless it starts at zero, which reads as a
    // plain bar (`structured_tooltip.py`: `datum[y_start] == 0 ? plain : span`). No bar running backwards
    // makes the difference an unsigned extent (`span_rises_only`).
    let span = match (&start_values, start_field) {
        (Some(starts), Some(field)) => {
            let starts = starts.iter().map(|start| start.expect("the span check refused a null start")).collect::<Vec<f64>>();
            let rises_only = value_labels::span_rises_only(y_values.iter().zip(&starts).map(|(end, start)| (*end, Some(*start))));
            let lengths_in = |panel: Option<usize>| -> Vec<f64> { y_values.iter().zip(&starts).enumerate().filter(|(row, _)| panel.is_none_or(|panel| panel_of_row[*row] == panel)).filter_map(|(_, (end, start))| Some((*end)? - start)).collect() };
            let unit = date_span.then(|| crate::duration::DurationUnit::of_median(lengths_in(None)));
            // A facet's panel reads its hover lengths in the unit of its own rows' median (`span_duration_unit` over the panel's data).
            let row_units = date_span.then(|| {
                let panels = panel_of_row.iter().max().map_or(1, |last| last + 1);
                let by_panel: Vec<crate::duration::DurationUnit> = (0..panels).map(|panel| crate::duration::DurationUnit::of_median(lengths_in(Some(panel)))).collect();
                panel_of_row.iter().map(|panel| by_panel[*panel]).collect::<Vec<_>>()
            });
            Some(Span { title: display_text::field_title(field, &labels).map_err(diag::err_internal)?, starts, rises_only, unit, row_units })
        }
        _ => None,
    };
    // A layer's value prints in the bars' format, voted by the bars' values alone.
    let href_of = |row: usize| -> Result<Option<Href>, Diagnostic> {
        let Some((template, _)) = link else { return Ok(None) };
        crate::links::resolve(&crate::links::row_link(template, &link_fields, &dataset.rows[row])?, run).map(Some)
    };
    // The chart's `tooltip:` columns follow a bar's value row, ahead of a stack's total; a layer's hover carries none.
    let base_name = p.y_name(true)?;
    let datums_of = |values: &[Option<f64>], title: &str, series_of: &dyn Fn(usize) -> usize, span: Option<&Span>, extra: bool| {
        values
            .iter()
            .enumerate()
            .map(|(row, y)| {
                let start = span.map(|span| span.starts[row]);
                // The authored `tooltip:` columns ride a plain hover only: a ranged bar's start, end and difference rows
                // carry none (`RangedBars::aria`).
                let mut plain = true;
                let mut entries = match (y, start, span) {
                    (Some(y), Some(start), Some(Span { title: start_title, row_units: Some(units), .. })) => {
                        plain = false;
                        let unit = units[row];
                        let days = *y - start;
                        let date = |day: f64| crate::duration::tooltip_date(context, day).map_err(diag::err_internal);
                        let duration = display_text::language::tr("tooltip.duration", None, &[]).map_err(diag::err_internal)?;
                        vec![
                            TooltipEntry { title: start_title.clone(), value: date(start)? },
                            TooltipEntry { title: title.to_string(), value: date(*y)? },
                            TooltipEntry { title: duration, value: unit.text(&context.number_locale, days).map_err(diag::err_internal)? },
                            TooltipEntry { title: crate::pie::MUTED.to_string(), value: unit.native_text(&context.number_locale, days).map_err(diag::err_internal)? },
                        ]
                    }
                    (Some(y), Some(start), Some(span)) if start != 0.0 => {
                        plain = false;
                        let difference = tooltip_format.span_difference(locale, span.rises_only, start, *y)?;
                        vec![
                            TooltipEntry { title: span.title.clone(), value: tooltip_format.paint_hover(locale, start)? },
                            TooltipEntry { title: title.to_string(), value: tooltip_format.paint_hover(locale, *y)? },
                            TooltipEntry { title: "\u{394}".to_string(), value: difference },
                        ]
                    }
                    (Some(y), ..) => vec![TooltipEntry { title: title.to_string(), value: tooltip_format.paint_hover(locale, *y)? }],
                    (None, ..) => Vec::new(),
                };
                if extra && plain && y.is_some() {
                    entries.extend(extras.entries(context, &dataset.rows[row], &dataset.schema, locale)?);
                }
                // A dated band heads its hover with its date, as a time x does; any other band's header is its text.
                let mut heads: Vec<TooltipHeader> = match (&row_heads, &placed_x) {
                    (Some(heads), _) => vec![TooltipHeader::plain(heads[row].clone())],
                    (None, Some(placed_x)) => vec![TooltipHeader::plain(placed_x.header[row].clone())],
                    (None, None) => Vec::new(),
                };
                // A layered chart names the series on each hover (`structured_tooltip.py`).
                // A colorless bar names its one series under layers; a color split names each row's own below. A ranged bar's
                // span hover names none, but a start at zero reads as a plain bar (`RangedBars::aria`'s `plain`).
                if !layers.is_empty() && color_field.is_none() && plain {
                    heads.push(TooltipHeader::series(base_name.clone()));
                }
                // A group's bar is headed by its x, which a band names nowhere else, and its group.
                if let Some(field) = group_field {
                    if heads.is_empty() {
                        heads.push(TooltipHeader::plain(x_texts[row].clone()));
                    }
                    heads.push(TooltipHeader::plain(row_str(&dataset.rows[row], field)));
                }
                Ok(Datum {
                    pile: None,
                    own: None,
                    group: group_field.map(|_| group_of_row[row]),
                    x: match &placed_x {
                        Some(placed_x) => placed_x.at[row].clone().expect("a null x was refused"),
                        None if own_bands => Pos::Band(panel_keys[panel_of_row[row]].iter().position(|key| *key == xs[row]).expect("a panel's band holds its rows' categories")),
                        None => Pos::Band(band_of[&xs[row]]),
                    },
                    y0: start.unwrap_or(0.0),
                    y1: y.unwrap_or(0.0),
                    series: series_of(row),
                    row: RowRef(row),
                    x_null: false,
                    tooltip: Tooltip { heads, entries },
                    href: href_of(row)?,
                    defined: y.is_some(),
                })
            })
            .collect::<Result<Vec<_>, Diagnostic>>()
    };
    let mut datums = datums_of(&y_values, &p.y_hover, &|row| colors.as_ref().map_or(0, |colors| colors.of_row[row]), span.as_ref(), true)?;
    datums.retain(|datum| !hidden[datum.row.0]);
    // `patch_of`: each bar's rules are tested against its own row (a stacked segment is its own row).
    let mut patches = HashMap::new();
    for datum in datums.iter().filter(|datum| datum.defined) {
        let patch = rules.patch(&dataset.rows[datum.row.0])?;
        if patch != MarkPatch::default() {
            patches.insert(datum.row.0, patch);
        }
    }
    // A single series paints band by band in the domain's order, left to right or top down
    // (`vertical.rs` and `horizontal.rs` walk the category domain).
    if colors.is_none() {
        // A numeric x paints in row order (`continuous.rs` walks `bars_data`).
        match (&placed_x, numeric_x) {
            (Some(_), false) => datums.sort_by(|a, b| time_at(a).total_cmp(&time_at(b))),
            (Some(_), true) => {}
            (None, _) => datums.sort_by_key(|datum| match datum.x {
                Pos::Band(band) => band,
                _ => unreachable!("a bar stands on a band"),
            }),
        }
    }
    // The hover names the series, and ranks it where the board plans the color field's scale (a fold's synthetic field is planned always)
    // (without a rank the legend stamps the series as its join key instead). A stack always
    // ranks, against its legend's order: top of the pile first.
    // A line, bar or area layer joins a color split to one shared scale with an explicit domain, which the rank reads back; a scatter layer does not.
    // A horizontal bar's layers join no shared scale (`horizontal.rs`: `order_domain`).
    let ranked = stacked || fold.is_some() || color_field.is_some_and(|field| (!horizontal && layers.iter().any(|layer| matches!(layer, Layer::Line(_) | Layer::Bar(_) | Layer::Area(_)))) || numeric.is_some() || cartesian::ranked(field, scales, &palette));
    // A stack's segments, category by category from the baseline up (`Stack`), and the pile's total the hover closes on.
    if let Some(stack) = &stack {
        for datum in datums.iter_mut().filter(|datum| datum.defined) {
            // A pile stands on its band, or on its instant of a time scale (one pile per distinct x).
            let band = band_of[&xs[datum.row.0]];
            let slot = row_slot(datum.row.0).expect("a stacked series has its slot");
            let at = column(datum.row.0, band);
            let [start, end] = stack.span(slot, at);
            (datum.y0, datum.y1) = (start, end);
            if normalized && colors.is_some() {
                // A normalized segment with no share (a column summing to 0) draws at NaN; the engine names the empty column.
                let Some(share) = crate::stack::share_entry(context, [start, end])? else {
                    return Err(diag::err_bar_normalize_no_share(placed.public_id));
                };
                if !negative {
                    datum.tooltip.entries.insert(0, share);
                }
            }
            // A pile holding both signs or floated by `center` closes on no total (`bar_datum_aria`).
            if colors.is_some() && !negative && mode != StackMode::Center {
                datum.tooltip.entries.push(TooltipEntry::total(tooltip_format.paint_hover(locale, stack.total(at))?));
            }
        }
        // Each pile paints its non-negative segments first, then its negative ones, each baseline first (`layered_by_sign`).
        let below = |datum: &Datum| y_values[datum.row.0].is_some_and(|y| y < 0.0);
        let slot_of = |datum: &Datum| row_slot(datum.row.0);
        match &placed_x {
            Some(_) => datums.sort_by(|a, b| time_at(a).total_cmp(&time_at(b)).then_with(|| (below(a), slot_of(a)).cmp(&(below(b), slot_of(b))))),
            None => datums.sort_by_key(|datum| {
                let Pos::Band(band) = datum.x else { unreachable!("a bar sits on a band") };
                (band, datum.group, below(datum), slot_of(datum))
            }),
        }
    }
    // A grouped bar on a time scale paints instant by instant, whatever order its rows arrive in (the stable sort keeps a
    // pair's series in row order); a numeric x paints in row order.
    if let (Some(_), None, Some(_), false) = (&colors, &stack, &placed_x, numeric_x) {
        datums.sort_by(|a, b| time_at(a).total_cmp(&time_at(b)));
    }
    // A clearly led pair paints its leader's bars first, behind the other's (`leader_first`), the rows' order otherwise kept.
    if let (Some(leader), None) = (led, &stack) {
        let behind = |datum: &Datum| datum.series != leader;
        match &placed_x {
            Some(_) => datums.sort_by(|a, b| behind(a).cmp(&behind(b)).then_with(|| time_at(a).total_cmp(&time_at(b)))),
            None if !numeric_x => datums.sort_by_key(|datum| (behind(datum), if let Pos::Band(band) = datum.x { band } else { 0 })),
            None => {}
        }
    }
    // A grouped bar ranks over its legend's domain, which an authored full reordering moves (`tooltip_order_domain`) unless layers
    // join the legend, whose values then narrow the merged list instead. A wide fold with no color dimension has no planned color
    // scale to read them from, so it ranks over its measures as folded.
    let grouped_rank = colors.as_ref().map(|colors| {
        let names: Vec<&str> = colors.series.iter().map(|series| series.display.as_str()).collect();
        match &linked_variable {
            Some(variable) if fold.is_none() && numeric.is_none() => variable.listed().iter().filter_map(|name| names.iter().position(|series| series == name)).collect(),
            _ => grouped_legend_order(derived.legend.base.values.as_deref().filter(|_| layers.is_empty() && (fold.is_none() || authored_color.is_some())), &names, &names),
        }
    });
    // A time axis names its series only where the color tells rows apart (`vertical.rs`: `series_promoted`).
    if let Some(colors) = colors.as_ref().filter(|colors| point.is_none() || colors.series.len() > 1) {
        for datum in &mut datums {
            let name = &colors.series[datum.series].display;
            datum.tooltip.heads.push(TooltipHeader::series(shown(name)));
            if ranked {
                let rank = stack_order.as_ref().map_or_else(|| grouped_rank.as_ref().and_then(|order| order.iter().position(|&series| series == datum.series)).expect("a grouped series has its rank"), |order| stack_listed(order, !horizontal).iter().position(|series| *series == name).expect("a stacked series has its rank"));
                datum.tooltip.heads.push(TooltipHeader::rank(rank));
            }
        }
    }
    // A panel's marks carry Vega-Lite's own description: one `title: value` row per channel (the x, the value, the series),
    // then the extras, with no header, rank, share or total (`StructuredTooltipFeature` does not apply under `multiples:`).
    if chart.cartesian.multiples.is_some() && !horizontal {
        let series_title = color_field.map(|field| crate::pie::field_display_text(field, &chart.cartesian.labels.field_labels, derived.legend.base.title.element.font.case.as_str())).transpose()?;
        // A series row earns its place on a time axis only where the color field tells rows apart (`series_row_promoted`).
        let time_scale = matches!(&placed_x, Some(XPlaced { scale: ScaleKind::Time(_), .. }));
        for datum in datums.iter_mut().filter(|datum| datum.defined) {
            let row = datum.row.0;
            // A ranged bar keeps its structured hover, headed by its category (the layout writes a panel's hover whole), unless it
            // starts at zero and reads as a plain bar (`RangedBars::aria`).
            if span.as_ref().is_some_and(|span| span.unit.is_some() || span.starts[row] != 0.0) {
                if datum.tooltip.heads.is_empty() {
                    datum.tooltip.heads.push(TooltipHeader::plain(crate::rows::row_str(&dataset.rows[row], x_field)));
                }
                continue;
            }
            // A date x prints as Vega-Lite's default for its bucket (`%b %Y` for a month, `%b %d, %Y` for a bare date).
            let x_text = match &placed_x {
                Some(XPlaced { scale: ScaleKind::Time(domain), at, .. }) => match &at[row] {
                    Some(Pos::Time(instant)) => crate::temporal::default_time_unit_text(context, instant.date, domain.unit).map_err(diag::err_internal)?,
                    other => unreachable!("a time x holds every drawn row's instant: {other:?}"),
                },
                // A labeled bucket or year reads as the ISO start the rows were rewritten to; any other x as its raw cell.
                _ => {
                    let raw = crate::rows::row_str(&dataset.rows[row], x_field);
                    iso_start.get(&raw).cloned().unwrap_or(raw)
                }
            };
            let mut rows = vec![TooltipEntry { title: p.x_title.clone(), value: x_text }, TooltipEntry { title: p.y_hover.clone(), value: tooltip_format.paint_hover(locale, y_values[row].expect("a defined datum has its value"))? }];
            match (&colors, &series_title) {
                (Some(colors), Some(title)) if !time_scale || colors.series.len() > 1 => rows.push(TooltipEntry { title: title.clone(), value: shown(&colors.series[datum.series].display) }),
                // A colorless base under layers names itself by its y column's field label (`y_label:` titles the axis only), under an empty series title.
                (None, _) if !layers.is_empty() => rows.push(TooltipEntry { title: String::new(), value: p.y_name(true)? }),
                _ => {}
            }
            rows.extend(extras.entries(context, &dataset.rows[row], &dataset.schema, locale)?);
            datum.tooltip = Tooltip { heads: Vec::new(), entries: rows };
        }
    }
    // A `zero` stack's pile too short to hover gets the engine's hover band layer, which one carrier row of it draws
    // (`HoverBand::stacked`): the pile's first row in data order, judged against the data's stacked top whatever
    // domain the author set. `normalize` and `center` declare none.
    let mixed_colorless = mode != StackMode::None && color_field.is_none() && span.is_none() && y_values.iter().flatten().any(|y| *y < 0.0);
    let mut stack_law = stack.as_ref().filter(|_| colors.is_some()).map(|stack| {
        let negatives = datums.iter().filter(|datum| datum.defined && y_values[datum.row.0].is_some_and(|y| y < 0.0)).map(|datum| datum.row).collect();
        let mut carriers = HashSet::new();
        let stacked_top = y_axis.domain.max.as_ref().map_or(0.0, |pin| pin.value);
        // A facet panel and a list `y:` declare none (`hover_band_for`); a category holding no value has no pile to judge
        // (`totals` reads only rows with a measure).
        if mode == StackMode::Zero && stacked_top > 0.0 && !faceted && fold.is_none() {
            let valued: HashSet<usize> = (0..xs.len()).filter(|&row| y_values[row].is_some()).map(|row| column(row, band_of[&xs[row]])).collect();
            let mut seen = HashSet::new();
            for row in 0..xs.len() {
                let at = column(row, band_of[&xs[row]]);
                if hidden[row] || !valued.contains(&at) || seen.contains(&at) || stack.pile(at).0 / stacked_top >= HOVER_BAND_TRIGGER_FRACTION {
                    continue;
                }
                seen.insert(at);
                carriers.insert(RowRef(row));
            }
        }
        let slots = (0..xs.len()).filter(|&row| y_values[row].is_some()).map(|row| (RowRef(row), row_slot(row).expect("a stacked series has its slot"))).collect();
        Box::new(BarStack { negative: negatives, carriers, slots, imputed: Vec::new(), colorless: false })
    });
    // A colorless stack's piles are one bar each: the engine lays both signs down as stack layers (each rounding its own tip) that declare no hover band.
    if mixed_colorless && stack_law.is_none() {
        let negative = datums.iter().filter(|datum| datum.defined && y_values[datum.row.0].is_some_and(|y| y < 0.0)).map(|datum| datum.row).collect();
        stack_law = Some(Box::new(BarStack { negative, carriers: HashSet::new(), slots: datums.iter().filter(|datum| datum.defined).map(|datum| (datum.row, 0)).collect(), imputed: Vec::new(), colorless: true }));
    }
    // A dated stack's hover band also draws a target for each (bucket, series) pair with no valued row (`imputed_datum_aria`);
    // it lists them in their pile's place, nonnegative layer first.
    if let (Some(bands), Some(law), Some(colors), Some(order), None) = (&date_headers, stack_law.as_mut().filter(|law| !law.carriers.is_empty()), &colors, &stack_order, group_field) {
        let valued: HashSet<(usize, usize)> = (0..xs.len()).filter(|&row| y_values[row].is_some()).map(|row| (band_of[&xs[row]], colors.of_row[row])).collect();
        // A band no row falls in (a calendar bucket the scaffold fills between the first and the last) is headed by the date its bucket starts at.
        let header_of: HashMap<usize, &str> = (0..xs.len()).map(|row| (band_of[&xs[row]], bands.headers[row].as_str())).collect();
        let header_at = |band: usize| header_of.get(&band).copied().unwrap_or_else(|| bands.bucket_headers[band].as_str());
        for band in 0..categories.keys().len() {
            for entry in colors.series.iter().enumerate().filter(|(series, _)| !valued.contains(&(band, *series))).map(|(_, entry)| entry) {
                let name = &entry.display;
                let rank = stack_listed(order, !horizontal).iter().position(|listed| listed == name).expect("a stacked series has its rank");
                let tooltip = Tooltip { heads: vec![TooltipHeader::plain(header_at(band).to_string()), TooltipHeader::series(shown(name)), TooltipHeader::rank(rank), TooltipHeader::imputed()], entries: Vec::new() };
                law.imputed.push(ImputedCell { band, slot: stack_slot(entry).expect("a stacked series has its slot"), label: tooltip.text() });
            }
        }
    }
    // A color-split chart holding both signs paints its non-negative bars first, then the negative
    // ones: the engine lays the two signs down as two layers so each rounds its own tip.
    let sign_layers = span.is_none() && colors.is_some() && !stacked && drawn.iter().any(|y| *y > 0.0) && drawn.iter().any(|y| *y < 0.0);
    // A ranged bar splits the same way by direction, rises first, each rounding its own tip. The engine's
    // `direction_layers` skips the split only for a style with no `border.radius` at all, which a resolved style never
    // is (an authored 0 is `Some(0.0)` and splits), so this reads no radius.
    let ranged_layers = span.is_some() && !stacked && {
        let rises = datums.iter().filter(|datum| datum.defined).map(|datum| datum.y1 >= datum.y0);
        rises.clone().any(|rise| rise) && rises.clone().any(|rise| !rise)
    };
    // A horizontal grouped bar paints series by series (`painted_series_bars` with `data_order` false), where a
    // vertical one paints in row order, unless it is a fold, whose rows are not the order Vega-Lite's own fold emits.
    // A ranged bar keeps its row order (`painted_series_bars`' ranged arm), rises before falls, below.
    if let Some(colors) = colors.as_ref().filter(|_| (horizontal || fold.is_some()) && !stacked && span.is_none()) {
        if placed_x.is_some() {
            // A time scale's bars paint series by series, each in date order; a numeric x paints in row order.
            if !numeric_x {
                datums.sort_by(|a, b| a.series.cmp(&b.series).then_with(|| time_at(a).total_cmp(&time_at(b))));
            }
        } else {
            // The leader takes the first slot, so a horizontal group paints it first (`leader_first`).
            let laid_out = |series: usize| match led {
                Some(leader) if series == leader => 0,
                Some(leader) if series < leader => series + 1,
                _ => series,
            };
            let rank: HashMap<(usize, usize), usize> = series_major(colors.series.len(), categories.keys().len()).enumerate().map(|(rank, bar)| (bar, rank)).collect();
            datums.sort_by_key(|datum| match datum.x {
                Pos::Band(band) => rank[&(laid_out(datum.series), band)],
                _ => unreachable!("a bar stands on a band"),
            });
        }
    }
    // A grouped ranged bar paints its rows in row order, whatever order its series were laid out in.
    if span.is_some() && colors.is_some() && !stacked {
        datums.sort_by_key(|datum| datum.row.0);
    }
    if sign_layers {
        datums.sort_by_key(|datum| datum.y1 < 0.0);
    } else if ranged_layers {
        datums.sort_by_key(|datum| datum.y1 < datum.y0);
    }
    let sign_layers = sign_layers || ranged_layers;
    let labeled = Labeled { ordered: filled.resolution.vl_type != VegaType::Nominal, page_runtime: run.env.page_runtime, numeric_floor: numeric_x.then(|| 0.0_f64.clamp(y_axis.domain.bounds.extent.lo(), y_axis.domain.bounds.extent.hi())), time_ranks: time_rank.as_deref().filter(|_| time_x || numeric_x), chart, placed, rows: &dataset.rows, ys: &y_values, datums: &datums, stack: stack.as_ref(), panel_of_row: &panel_of_row, groups, group_of_row: &group_of_row, bands: time_rank.as_ref().filter(|_| time_x || numeric_x).map_or(bands, |ranks| ranks.iter().max().map_or(0, |last| last + 1)), ranged: span.as_ref().map(|_| orient), duration: span.as_ref().and_then(|span| span.unit), stack_order: stack_order.as_deref().filter(|_| colors.is_some()), upright: !horizontal, colors: colors.as_ref(), locale, folded: fold.is_some(), formats: p.formats(context), stages: (chart.style.marks.bar.ribbons.visible && colors.is_none()).then(|| Stages::of(bands, (0..xs.len()).map(|row| band_of[&xs[row]]), &y_values)), date_ranks };
    // A constant line layer names its value once (`line::layer_drawn_labels`'s `constant`) where it holds one value throughout.
    let named = layer_reads.iter().zip(&layer_rows).any(|(read, rows)| {
        let mut ys = rows.iter().filter_map(|row| row.y);
        read.constant && ys.next().is_some_and(|first| ys.all(|y| y == first))
    });
    // An x-ray segment value takes no color of its own: its ink follows the fill it sits on.
    let xray_face = p.style.charts.hover_emphasis.details.visible.then(|| Face { color: None, ..whole_face(&p.style.charts.hover_emphasis.details.labels.font) });
    let (mut label_layers, xray_values, xray_shares) = label_layers(context, &labeled, &label_format, color_field.is_some(), mixed_colorless, named, xray_face)?;
    // A cut bar names its value itself, so its own value label prints nothing and rests at the scale's maximum (`OffChart::mute`).
    if let Some(max) = cut_at {
        for site in label_layers.iter_mut().flat_map(|layer| layer.sites.iter_mut()).filter(|site| site.value > max) {
            site.anchor = Some(max);
            site.text = None;
            site.off_chart = true;
        }
    }
    if chart.style.marks.bar.ribbons.visible && column_steps.is_some() {
        return Err(Diagnostic::new(&codes::ERR_ENGINE_REFUSED, [("message", Value::String("bar: ribbons on grouped bars are not supported; stack the series or draw one".into()))]).with_sink_param("raised", serde_json::json!(true)));
    }
    let ribbons = ribbons(context, &labeled)?;
    // The zero layer stands on the bars' own positions; layout refuses it where it would draw.
    if horizontal && !layers.is_empty() && !label_layers.is_empty() {
        // A horizontal bar describes its labels as a plain bar (`bar_datum_aria` with no series row nor `tooltip:` columns), none
        // where it has no hover text; a ranged bar's labels read its bar's own hover (the `LabelDecor`'s aria).
        for site in label_layers.iter_mut().flat_map(|layer| layer.sites.iter_mut()).filter(|_| span.is_none()) {
            if tooltip_format.spec.is_empty() {
                site.aria = LabelAria::Bare;
                continue;
            }
            let header = match &row_heads {
                Some(heads) => heads[site.row.0].clone(),
                None => row_str(&dataset.rows[site.row.0], x_field),
            };
            let entry = TooltipEntry { title: p.y_hover.clone(), value: tooltip_format.paint_hover(locale, site.value)? };
            site.aria = LabelAria::Own(Tooltip { heads: vec![TooltipHeader::plain(header)], entries: vec![entry] }.text());
        }
    } else if let Some(label_heads) = date_headers.as_ref().map(|bands| &bands.label_headers).filter(|heads| !heads.is_empty()) {
        // A time part's value labels open their hover with the date of the cycle, where its bars open with the date they stand for (`vertical.rs`: `tip`).
        for site in label_layers.iter_mut().flat_map(|layer| layer.sites.iter_mut()) {
            let entry = TooltipEntry { title: p.y_hover.clone(), value: tooltip_format.paint(locale, site.value)? };
            site.aria = LabelAria::Own(Tooltip { heads: vec![TooltipHeader::plain(label_heads[site.row.0].clone())], entries: vec![entry] }.text());
        }
    } else if layers.iter().any(|layer| matches!(layer, Layer::Bar(_))) {
        // Beside bar layers the base's labels are described by their x alone (`native_label`); beside a scatter layer too,
        // the engine describes none.
        let bare = layers.iter().any(|layer| matches!(layer, Layer::Scatter(_)));
        for site in label_layers.iter_mut().flat_map(|layer| layer.sites.iter_mut()) {
            site.aria = if bare { LabelAria::Bare } else { LabelAria::Own(format!("{}: {}", p.x_title, row_str(&dataset.rows[site.row.0], x_field))) };
        }
    }

    // Bars grow from a zero-anchored axis, so the rule at zero draws, but never under an
    // independent scale (`BaselineFeature.apply` returns early: no panel's rows decide a pooled verdict); a normalized
    // stack's definitional ceiling carries the 100% rule whatever format the author wrote (`unity_rule`, `bar/marks.rs`). A layer on a
    // side of its own skips the feature on a band or time x and re-adds the zero rule alone (`bar/vertical.rs`: `!independent_y`); a
    // numeric x draws through the continuous arm, which never reads the pinned side (`bar/continuous.rs`).
    let unity = !independent && !(pinned && !numeric_x) && cartesian::unity_rule(&p.y_ladder, y_percent || normalized, &y_axis.domain)?;
    // A ranged bar has no zero baseline unless its axis reaches zero anyway (`baseline.py`: `should_fire`).
    let zero_rule = (span.is_none() || matches!(y_zero, bound::Zero::Anchored | bound::Zero::Pinned(true))) && !layers::baseline_outside_domain(&y_axis.domain);
    // (a domain pinned away from zero leaves the rule no position: `domain_holds_zero`)
    // Bars stand on zero, so its rule needs no grid; centered bars float around zero rather than standing on it.
    let zero_on = if stack_of(chart) == StackMode::Center { threshold_rules(&p.y_ladder)? } else { p.y_ladder.threshold_visible().ok_or_else(|| diag::err_internal("the total axis slot ends every grid walk"))? };
    // A still draws the x-ray's scale at rest, whose zero gridline is then the one line at zero.
    let scale_at_rest = axis_styles.xray.as_ref().is_some_and(|xray| !xray.on_hover) && !faceted && !matches!(y_axis.domain.ladder, Ladder::Dates { .. });
    let baselines = Baselines { zero: !independent && !source.rows.is_empty() && zero_on && zero_rule && !scale_at_rest, unity, x_threshold: false, x_unity: false };
    let colors_split = colors.is_some();
    let pattern = match pattern {
        // A number x draws through the continuous arm, which never reads the pattern (`bar/continuous.rs`): its bars take the plain fill.
        Some(_) if !colors_split && numeric_x => None,
        Some(mut pattern) if !colors_split => {
            let bands = single_series_bands(&pattern.resolved, dataset, xs, &band_of)?;
            pattern.rows = xs.iter().map(|x| bands[band_of[x]]).collect();
            Some(pattern)
        }
        pattern => pattern,
    };
    let series_count = colors.as_ref().map_or(0, |colors| colors.series.len());
    let mut layer_gradients = Vec::new();
    let mut gradient = None;
    // Each series' group where every color stands in one: the legend then draws a section per group.
    let series_groups = group_field.and(colors.as_ref()).and_then(|colors| crate::legend::series_groups(&colors.of_row, &group_of_row, colors.series.len()));
    let (mut series, mut legend) = match colors {
        Some(colors) if ramp.is_some() => {
            // The engine draws the bars' color bar as the first of the plot's numeric legends (`numeric_legends_of`), before any layer's.
            let scale = ramp.clone().expect("checked above");
            let title = crate::pie::field_display_text(color_field.expect("a number color has its field"), &chart.cartesian.labels.field_labels, derived.legend.base.title.element.font.case.as_str())?;
            if chart.cartesian.multiples.is_some() && layers.is_empty() {
                let format = p.key_format(context, board, color_field.expect("a number color has its field"))?;
                gradient = cartesian::gradient_key(derived.key_visible, style_gradient.is_none(), scale, &derived, title, Some(format))?;
            } else {
                let format = p.key_format(context, board, color_field.expect("a number color has its field"))?;
                let entries = scale.symbol_ladder(context, &format)?;
                layer_gradients.push(bound::LayerGradient { entries, title, unlisted_line: false, bar: Some(scale), authored: style_gradient.is_some(), format: Some(format) });
            }
            let mut series = colors.series;
            for entry in &mut series {
                entry.display = shown(&entry.display);
            }
            (series, None)
        }
        Some(colors) => {
            // A fold's synthetic color field names no title.
            let title = color_field.filter(|_| fold.is_none()).map(|field| display_text::field_title(field, &labels).map_err(diag::err_internal)).transpose()?;
            let mut legend = colors.legend(title);
            // `apply_legend_entry_order`: a stack lists its series from the top of the pile down, a grouped bar its
            // palette domain; an authored `legend.values` narrows the stack's list and may reorder either (a grouped
            // bar's only as a full reordering). No bar folds its entries at `limit:`.
            let values = derived.legend.base.values.as_deref();
            match &stack_order {
                Some(order) => {
                    // A vertical stack lists the series piling above the baseline top down, then the ones below it (`vertical_legend_order`).
                    let mut listed: Vec<String> = if horizontal { stack_listed(order, false).into_iter().map(String::from).collect() } else { vertical_legend_order(order, &dataset.rows, color_field.unwrap_or_default(), y_field) };
                    // A linked legend lists only the options the chart can draw, as a grouped bar's does.
                    if let Some(variable) = linked_variable.as_ref().filter(|_| fold.is_none() && numeric.is_none()) {
                        listed.retain(|name| variable.listed().contains(name));
                    }
                    let listed: Vec<&str> = listed.iter().map(String::as_str).collect();
                    legend.entries = stacked_legend_order(values, &listed, &listed)
                        .into_iter()
                        .map(|pick| LegendEntry { series: colors.series.iter().position(|series| series.display == listed[pick]).expect("a stacked series is a series"), label: shown(listed[pick]) })
                        .collect();
                    if !horizontal && values.is_none() {
                        legend.top_down = legend.entries.iter().map(|entry| entry.series).collect();
                    }
                }
                None => {
                    let names: Vec<&str> = colors.series.iter().map(|series| series.display.as_str()).collect();
                    legend.entries = match &linked_variable {
                        // The options in option order, then the series the rows hold that are none.
                        Some(variable) if fold.is_none() && numeric.is_none() && values.is_none() => variable.listed().iter().filter_map(|name| names.iter().position(|series| series == name)).map(|series| LegendEntry { series, label: shown(names[series]) }).collect(),
                        _ => grouped_legend_order(values, &names, &names).into_iter().map(|series| LegendEntry { series, label: shown(names[series]) }).collect(),
                    };
                }
            }
            if let Some(of_series) = &series_groups {
                legend.sections = crate::legend::sectioned(&mut legend.entries, of_series, &group_names);
            }
            legend.stamps_series = !ranked;
            // A link that sets a declared variable from the color is the legend's view (`LegendView::of`): a click writes that variable, which
            // may hide a normalized column's series or a panel's. A link to an undeclared variable has no view: its entries follow the link.
            let by_color = link.and_then(|(template, _)| board_model::primitives::link_setter(template)).filter(|(_, channel)| *channel == "color");
            // A lone listed series has nothing to switch to (`Variable::pressable`), so it carries no toggle; its swatch keeps its slot.
            let declared = declared_variable.clone().filter(crate::legend_view::Variable::pressable);
            // Hiding a series would move a normalized column's shares, so its legend only previews; a fold's series are measures no view hides (`LegendView::of`).
            let hides = if by_color.is_some() { declared.is_some() } else { !normalized && chart.cartesian.multiples.is_none() };
            let recede = (p.style.charts.hover_emphasis.visible && !one_valued_series && !magnitude_colored && chart.cartesian.support_table.is_none() && fold.is_none() && hides).then(|| (hex(derived.frame.canvas), p.style.charts.hover_emphasis.recede_contrast));
            legend.toggle = colors.toggle(placed.public_id, recede, view.as_ref().and_then(Variable::held).map(<[String]>::to_vec), &legend);
            if let (Some(toggle), Some(variable)) = (legend.toggle.as_mut(), declared) {
                toggle.param = variable.param.clone();
                toggle.held = variable.held().map(<[String]>::to_vec);
                toggle.domain = variable.listed().to_vec();
                toggle.declared = Some(variable);
            }
            let mut series = colors.series;
            for entry in &mut series {
                entry.display = shown(&entry.display);
            }
            (series, Some(legend))
        }
        None => {
            (vec![single_series(placed, y_field, &p.y_name(!layers.is_empty())?, &derived)?], None)
        }
    };
    let mut layer_marks = Vec::new();
    let mut layer_names: Vec<String> = Vec::new();
    let mut layer_ys = Vec::new();
    let mut pin_clips: Vec<bool> = vec![false; layer_reads.len()];
    let mut pin_warnings = Vec::new();
    let mut layer_own_values: Vec<Option<Vec<String>>> = Vec::new();
    let mut header_inks = IndexMap::new();
    if !layers.is_empty() {
        let canvas = hex(derived.frame.canvas);
        let base_entries = layers::base_entries(&series);
        let mut board_colors = layers::board_colors(color_field.and_then(|field| crate::category_colors::scale_for(scales, field, &layer_palette)), &layer_palette)?;
        // A pattern that splits the series on a column no `color:` names seats its values on the palette as a color would.
        if board_colors.is_empty() && color_field.is_some() && fold.is_none() {
            board_colors = series.iter().filter_map(|series| layer_palette.get(series.slot).cloned()).collect();
        }
        let names = layer_reads.iter().map(|read| read.name(&labels)).collect::<Result<Vec<_>, _>>()?;
        layer_names = names.clone();
        let asks = layer_reads.iter().zip(&names).map(|(read, name)| read.ask(placed, name, faceted_rows(read).filter(|_| panel_sliced(true, read.line_style())).map(|of| (of, partition.panels.len())))).collect::<Result<Vec<_>, _>>()?;
        layer_own_values = asks.iter().map(|ask| layers::own_values(&ask.color)).collect();
        layer_gradients.extend(layers::gradient_legends(context, (board, chart_query, p.formats(context)), layer_reads.iter().zip(&asks).filter(|(read, _)| read.layer.base().key).filter_map(|(read, ask)| Some((&ask.color, read.color?, read.layer))))?);
        let inks = layers::layer_inks(&asks, &layers::LayerBase { shared: ramp.is_none(), series: base_entries, known: Vec::new() }, (&layer_palette, &gray), &board_colors, &crate::authored_pins(board)?, &hex(placed.single_series_fill()?), placed.public_id)?;
        let claimants: Vec<layers::Claimant> = layer_reads
            .iter()
            .zip(names)
            .zip(inks)
            .zip(&asks)
            .map(|(((read, name), ink), ask)| layers::Claimant { name, ink, legend: read.layer.base().key, paletted: ask.palette.is_some() })
            .collect();
        // An annotation naming a layer's column styles itself in that layer's ink, which is claimed only now.
        if crate::annotation::names_a_column(&chart.annotations, &layer_reads.iter().map(|read| read.y).collect::<Vec<_>>()) {
            let claimed_inks: Vec<layers::LayerInk> = claimants.iter().map(|claimant| claimant.ink.clone()).collect();
            (annotations, annotation_gaps) = bake_annotations(Some(&claimed_inks))?;
            if !independent {
                crate::annotation::retext(context, &mut annotations, placed.public_id, &cartesian::annotation_format(&y_axis)?, p.formats(context))?;
            }
        }
        if pinned {
            let owns: Vec<layer_axis::Own<'_>> = layer_reads
                .iter()
                .zip(&layer_rows)
                .zip(&claimants)
                .zip(&declared)
                .enumerate()
                .map(|(at, (((read, rows), claimant), declared))| {
                    let spans = matches!(read.layer, Layer::Bar(_) | Layer::Area(_));
                    // The values annotations anchor on this layer's axis join its domain as its rows do.
                    let values: Vec<f64> = rows.iter().flat_map(|row| if spans { row.span.into_iter().flat_map(|(near, far)| [near, far]).collect::<Vec<_>>() } else { row.y.into_iter().collect() }).collect();
                    let annotated = crate::annotation::y_values(&annotations.iter().flatten().filter(|annotation| annotation.layer == Some(at)).cloned().collect::<Vec<_>>(), crate::annotation::extent_of(&values));
                    let values = values.into_iter().chain(annotated).collect();
                    layer_axis::Own { layer: read.layer, name: &claimant.name, values, ink: claimant.ink.ink.as_deref(), declared: declared.as_ref() }
                })
                .collect();
            pin_clips = owns.iter().map(layer_axis::clips).collect();
            pin_warnings = layer_axis::outside_domain_warnings(placed.public_id, &owns);
            layer_ys = layer_axis::own_axes(&p, "bar", (&y_axis.format, y_axis.composed), (&mut axis_styles, &mut y_shown), placed, &canvas, &owns, false)?;
        } else {
            let compared: Vec<_> = layer_reads.iter().map(|read| (read.layer, read.dataset)).collect();
            pin_warnings.extend(layer_axis::shared_scale_mismatch(placed.public_id, fold.is_none().then_some((source, y_field)), &compared, chart.cartesian.shared.base.query.as_ref(), &y_axis.domain));
        }
        if !pinned && numeric_x {
            // A numeric x's layers share the value axis, whose title joins theirs (`continuous.rs`); a band's keeps the base's.
            y_shown = y_shown.map(|title| layers::merged_axis_title(title, p.fields.y_label.is_some(), claimants.iter().map(|claimant| claimant.name.clone())));
        }
        let base_legend = legend.take();
        let entries = match &base_legend {
            Some(legend) => legend.entries.clone(),
            // The bars' color bar stands for their series, so a layer's legend lists its own series alone.
            None if ramp.is_some() => Vec::new(),
            None => series.iter().enumerate().map(|(series, s)| LegendEntry { series, label: s.display.clone() }).collect(),
        };
        let base_labels: Vec<String> = series.iter().map(|s| s.display.clone()).collect();
        let claimed = layers::claim(std::mem::take(&mut series), entries, colors_split, false, &claimants, &canvas, placed.ink())?;
        series = claimed.series;
        let circled = circle_labels(&base_labels, colors_split, color_field, numeric_x, &layer_reads.iter().zip(&claimants).collect::<Vec<_>>());
        let circles: Vec<usize> = claimed.entries.iter().filter(|entry| circled.contains(&entry.label)).map(|entry| entry.series).collect();
        for (layer_no, (((((read, rows), of), claimant), time), declared)) in layer_reads.iter().zip(&layer_rows).zip(&claimed.layers).zip(&claimants).zip(layer_time.iter().cloned()).zip(&declared).enumerate() {
            // A layer's own format, voted over its own values, is the format its hover prints in.
            let own_values: Vec<f64> = rows.iter().filter_map(|row| row.y).collect();
            let own_format = layer_axis::own_format(context, &p, read.layer, declared.as_ref(), hover_register(1), &own_values)?;
            let layer_format = own_format.clone().unwrap_or_else(|| tooltip_format.clone());
            // A layer's value labels fall back on the format its axis reads in, as the main mark's do: its own, else the base's.
            let label_format = own_format.unwrap_or_else(|| y_axis.format.clone());
            let mut datums = read.datums(rows, of, &claimant.name, (&layer_format, &labels), locale, (horizontal, faceted_rows(read).filter(|_| panel_sliced(true, read.line_style()))))?;
            // A layer on the bars' own rows carries the chart's link, filled from the base's row (`layer_link`); one on a query of its
            // own carries none.
            if read.layer.shares_rows(chart.cartesian.shared.base.query.as_ref()) {
                for datum in &mut datums {
                    datum.href = href_of(datum.row.0)?;
                }
            }
            // A layer on its own `x:` names that column in its captions (`native_label`), the bars' x its title; a horizontal
            // bar's captions are not described (`horizontal.rs` passes no `describe_label`).
            let described = !horizontal && !tooltip_format.spec.is_empty();
            let x_title = read.layer.base().x.as_deref().unwrap_or(&p.x_title);
            let sliced = panel_sliced(read.layer.shares_rows(chart.cartesian.shared.base.query.as_ref()), read.line_style());
            let captions = read
                .labels
                .as_ref()
                .map(|style| {
                    let described_as = |datum: &Datum, row: &serde_json::Map<String, Value>| described.then(|| layers::layer_caption(x_title, datum, || crate::rows::row_str(row, read.x), &claimant.name)).transpose();
                    super::line::layer_labels(style, placed, &p, (locale, &label_format), &read.dataset.rows, &datums, (sliced.then_some(&panel_of_row[..]), partition.panels.len()), described_as, read.layer, read.constant)
                })
                .transpose()?
                .flatten();
            // A line or area layer past the scale's pair is cut by the plot clip, its points dropped (`layer_clip`, `cut_pair`): on the
            // shared scale where a value leaves the authored domain, and past a horizontal normalized stack's 0 to 1. An area also clips
            // where the scale's floor stands above zero, while a domain wholly below zero lets it hang from its top edge (`AreaFrame::clip`).
            let (floor, ceiling) = (y_axis.domain.bounds.extent.lo(), y_axis.domain.bounds.extent.hi());
            let values: Vec<f64> = layer_rows[layer_no].iter().filter_map(|row| row.y).collect();
            let outside = values.iter().any(|value| !(floor..=ceiling).contains(value));
            let shared_cut = !pinned && matches!(read.layer, Layer::Line(_) | Layer::Area(_)) && y_axis.domain.authored.is_some_and(|authored| values.iter().any(|value| !(authored.extent.lo()..=authored.extent.hi()).contains(value)));
            let cut = shared_cut || (horizontal && normalized && outside && matches!(read.layer, Layer::Line(_) | Layer::Area(_)));
            // The engine clips a bar layer a value leaves a horizontal normalized stack's scale by, as it does a line layer.
            let area_clip = if matches!(read.marks, LayerMarks::Area(_)) { floored || shared_cut || (horizontal && normalized && outside) } else { clip || (horizontal && normalized && outside && matches!(read.layer, Layer::Bar(_))) };
            let mut mark = read.mark(of, (area_clip, floored, pin_clips[layer_no], horizontal), (link.map_or(LinkOpen::Page, |(_, open)| open), time, column_steps))?;
            if let Mark::BarLayer(bars) = &mut mark {
                bars.bars.numeric = layer_numeric[layer_no].clone();
                // Under the plot clip on a number x a layer's bar strokes once.
                bars.bars.double_stroke &= !(numeric_x && bars.clip);
            }
            // A scatter layer a value leaves a horizontal normalized stack's scale by paints under the plot clip, unclamped (`layer_clip`).
            if let Mark::Dots(dots) = &mut mark {
                dots.clip |= horizontal && normalized && outside;
            }
            let dots_cut = matches!(mark, Mark::Dots(_)) && horizontal && normalized && outside;
            if cut || dots_cut {
                let line = match &mut mark {
                    Mark::Lines(style) => Some(style),
                    Mark::Areas(area) => Some(&mut area.edge),
                    _ => None,
                };
                if let Some(style) = line {
                    style.clip = true;
                    style.cut = Some((floor, ceiling));
                }
                let (data_min, data_max) = values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), value| (lo.min(*value), hi.max(*value)));
                // `refuse_layers` has refused a line layer with no `y:`.
                if let Some(y) = read.layer.base().y.as_deref() {
                    pin_warnings.push(diag::warn_layer_data_outside_domain(placed.public_id, y, data_min, data_max, floor, ceiling));
                }
            }
            if let (LayerMarks::Bars(bar_marks), Layer::Bar(bar), Mark::BarLayer(drawn)) = (&read.marks, read.layer, &mut mark) {
                let x_title = read.layer.base().x.as_deref().unwrap_or(&p.x_title);
                // The engine's label description on a numeric x leaves the x text empty.
                let described = !tooltip_format.spec.is_empty();
                let describe = |datum: &Datum, row: &Map<String, Value>| described.then(|| layers::layer_caption(x_title, datum, || if numeric_x { String::new() } else { row_str(row, read.x) }, &claimant.name)).transpose();
                drawn.bars.labels = layer_value_labels(context, &LayerLabelsOf { prelude: &p, run, rows: &read.dataset.rows, datums: &datums, describe: &describe, locale, format: &label_format }, bar, bar_marks)?;
            }
            layer_marks.push((mark, datums, captions));
        }
        let seen = seen_inks(placed, layer_reads.iter().map(|read| read.layer), &claimants)?;
        let reads: Vec<(Option<&str>, Option<String>)> = layer_reads.iter().map(|read| Some(read.y)).zip(seen).collect();
        let base_fill = color_field.is_none().then(|| placed.single_series_ink()).transpose()?;
        header_inks = layers::series_header_inks(Some(y_field), base_fill.as_deref(), &reads, derived.key_visible, &canvas, placed.ink())?;
        // A ranged bar and the layers over its rows carry one hover (`vertical.rs`: `span_block`), unless a layer reads a query
        // of its own, which leaves the bar its own span hover and each layer its own.
        let shared_rows = layers.iter().all(|layer| layer.shares_rows(chart.cartesian.shared.base.query.as_ref()));
        // A facet panel's scatter layer over a plain band describes its points as the bars: the x, the layer's value, then an empty-titled
        // series row holding the bars' own value title, when the layer shares the bars' measure (`vertical.rs`: `paint_scatter_layer`).
        if chart.cartesian.multiples.is_some() && !horizontal && !independent && placed_x.is_none() && dated.is_none() && start_field.is_none() {
            for (read, (_, layer_datums, _)) in layer_reads.iter().zip(layer_marks.iter_mut()).filter(|(read, _)| matches!(read.layer, Layer::Scatter(_))) {
                for datum in layer_datums.iter_mut().filter(|datum| datum.tooltip.entries.first().is_some_and(|value| value.title == p.y_hover)) {
                    // Headed by the bars' titled x whatever x the layer authors, and printed in the bars' tooltip format.
                    let rows = vec![
                        TooltipEntry { title: p.x_title.clone(), value: row_str(&read.dataset.rows[datum.row.0], read.x) },
                        TooltipEntry { title: p.y_hover.clone(), value: tooltip_format.paint_hover(locale, datum.y1)? },
                        TooltipEntry { title: String::new(), value: p.y_name(true)? },
                    ];
                    datum.tooltip = Tooltip { heads: Vec::new(), entries: rows };
                }
            }
        }
        // A scatter layer over a numeric x names its points by the bars' own measure, whatever column it plots (`numeric_scatter_layer`).
        if let (Some(XPlaced { scale: ScaleKind::Padded(_), .. }), true, None) = (&placed_x, !horizontal, start_field) {
            for (_, (_, layer_datums, _)) in layer_reads.iter().zip(layer_marks.iter_mut()).filter(|(read, _)| matches!(read.layer, Layer::Scatter(_)) && read.layer.base().axis_y.is_none()) {
                for datum in layer_datums.iter_mut().filter(|datum| datum.defined) {
                    if let Some(series) = datum.tooltip.heads.iter_mut().find(|head| head.marker == '\u{2062}') {
                        *series = TooltipHeader::series(p.y_name(true)?);
                    }
                    if let Some(entry) = datum.tooltip.entries.first_mut() {
                        entry.title = p.y_hover.clone();
                    }
                }
            }
        }
        // A scatter layer of a ranged bar describes its points only through the block (`vertical.rs`: `scatter_layer_marks`'
        // `describe`), so its points are bare where the layers share no rows.
        if start_field.is_some() && !shared_rows {
            for (_, (_, layer_datums, _)) in layer_reads.iter().zip(layer_marks.iter_mut()).filter(|(read, _)| matches!(read.layer, Layer::Scatter(_))) {
                layer_datums.iter_mut().for_each(|datum| datum.tooltip = Tooltip { heads: Vec::new(), entries: Vec::new() });
            }
        }
        if let (Some(start), true) = (start_field, shared_rows) {
            let titled = |field: &str| display_text::field_title(field, &labels).map_err(diag::err_internal);
            // The first ranged bar layer is the nested one (`bar_layers.find_map`); every other layer is named in the block.
            let inner_at = layer_reads.iter().position(|read| read.start.is_some());
            let inner = match inner_at {
                Some(at) => {
                    let (end, start) = (layer_reads[at].y, layer_reads[at].start.expect("matched a ranged layer"));
                    Some(span_block::Ends { end, end_title: titled(end)?, start, start_title: titled(start)? })
                }
                None => None,
            };
            let base = span_block::Ends { end: y_field, end_title: p.y_hover.clone(), start, start_title: titled(start)? };
            // A named layer's paint is the one its label claimed; rows key to the shared scale by title, so two layers named
            // alike both read the last one's (`layer_block_rows`). Swatched only when every named layer claims one paint.
            let fill_of = |index: usize| match &claimants[index].ink.ink {
                Some(_) if layer_reads[index].color.is_none() => match &claimed.layers[index] {
                    layers::LayerSeries::One(series_index) => {
                        let color = series[*series_index].paint.rgba();
                        Some(hex(color))
                    }
                    layers::LayerSeries::ByValue { .. } | layers::LayerSeries::PerPanel(_) => None,
                },
                _ => None,
            };
            let named_at: Vec<usize> = (0..layer_reads.len()).filter(|at| Some(*at) != inner_at).collect();
            let swatched = !named_at.is_empty() && named_at.iter().all(|at| fill_of(*at).is_some());
            let named: Vec<span_block::BlockRow> = named_at
                .iter()
                .map(|&at| {
                    let name = &claimants[at].name;
                    let swatch = (0..claimants.len()).rev().find(|other| claimants[*other].name == *name).and_then(fill_of).filter(|_| swatched);
                    span_block::BlockRow { title: name.clone(), field: layer_reads[at].y, swatch }
                })
                .collect();
            let bar_swatch = if swatched { Some(hex(placed.single_series_fill()?)) } else { None };
            // A facet's panel reads its length unit and its rise from its own rows (`span_duration_unit` over the panel's data).
            let blocks: Vec<span_block::SpanBlock> = (0..panel_of_row.iter().max().map_or(1, |last| last + 1))
                .map(|panel| {
                    let rows: Vec<Map<String, Value>> = dataset.rows.iter().zip(&panel_of_row).filter(|(_, of)| **of == panel).map(|(row, _)| row.clone()).collect();
                    span_block::SpanBlock::new(&rows, &base, named.clone(), inner.as_ref(), bar_swatch.as_deref(), date_span)
                })
                .collect();
            // A bar's hover reads the row it stands for (the first of its category and color), a layer's mark its own; a row short of
            // a value fails the render at the first painted mark that reads it (`SpanBlock::label`).
            let row_of = |datum_row: usize| {
                let key = |at: usize| (&xs[at], color_field.map(|field| row_str(&dataset.rows[at], field)));
                (0..dataset.rows.len()).find(|at| key(*at) == key(datum_row)).expect("a row is its own category's first")
            };
            // A colorless bar names the series the first layer's color splits its category into, bracketed by that value's
            // paint (`layer_series_swatches`); the layers' marks and the bar carry it alike. A colored bar's own series names
            // its marks, and its layers' rows, where they share its color.
            let lent: HashMap<usize, TooltipHeader> = match (color_field, layer_reads.iter().zip(&layer_rows).zip(&claimed.layers).find(|((read, _), of)| read.color.is_some_and(|field| layers::layer_color_promoted(&read.dataset.rows, field)) && !of.is_gradient())) {
                (None, Some(((_, rows), of))) => rows
                    .iter()
                    .map(|row| {
                        let index = of.of(row.color.as_deref())?;
                        let color = series[index].paint.rgba();
                        Ok((row.band, TooltipHeader::swatched_series(&hex(color), &series[index].display)))
                    })
                    .collect::<Result<_, Diagnostic>>()?,
                _ => HashMap::new(),
            };
            let base_domain = color_field.map(|field| color_domain_of(&dataset.rows, field)).unwrap_or_default();
            let write = |datum: &mut Datum, block_row: usize, named: Option<TooltipHeader>, layer_bar: bool| -> Result<(), Diagnostic> {
                datum.tooltip.entries = blocks[panel_of_row[block_row]].entries(context, &dataset.rows[block_row], &tooltip_format, locale, layer_bar)?;
                let date = row_heads.as_ref().map(|heads| TooltipHeader::plain(heads[block_row].clone()));
                datum.tooltip.heads = date.into_iter().chain(named).collect();
                Ok(())
            };
            // A horizontal colored base describes each bar by its own ranged hover with the series' rank, never the shared block.
            for datum in datums.iter_mut().filter(|datum| datum.defined && !(horizontal && color_field.is_some())) {
                let Pos::Band(band) = datum.x else { unreachable!("a bar stands on a band") };
                let named = match color_field {
                    Some(_) => Some(TooltipHeader::series(series[datum.series].display.clone())),
                    None => lent.get(&band).cloned(),
                };
                write(datum, row_of(datum.row.0), named, false)?;
            }
            for (read, (_, layer_datums, _)) in layer_reads.iter().zip(layer_marks.iter_mut()) {
                // A line point with no value carries no hover (`layers.rs`: no description before `describe`).
                // A horizontal bar describes its line and area layers' points by their own plain hover, never the span's block.
                if horizontal && matches!(read.layer, Layer::Line(_) | Layer::Area(_)) {
                    continue;
                }
                for datum in layer_datums.iter_mut().filter(|datum| datum.defined) {
                    let Pos::Band(band) = datum.x else { unreachable!("a layer's mark stands on a band") };
                    // Only a ranged layer sharing the bars' color names that row's color value; every other layer borrows (`layer_series`).
                    let shared = color_field.filter(|field| read.start.is_some() && read.color == Some(*field)).map(|field| row_str(&dataset.rows[datum.row.0], field)).filter(|value| base_domain.contains(value));
                    let named = match shared {
                        Some(value) => Some(TooltipHeader::series(value)),
                        None => lent.get(&band).cloned(),
                    };
                    write(datum, datum.row.0, named, matches!(read.layer, Layer::Bar(_)))?;
                    // The block heads a layer's hover with the bars' own x of its row, not the layer's (`block_aria`).
                    if row_heads.is_none() && read.x != x_field {
                        datum.tooltip.heads.insert(0, TooltipHeader::plain(row_str(&dataset.rows[datum.row.0], x_field)));
                    }
                }
            }
        }
        let title = match &base_legend {
            Some(legend) => legend.title.clone(),
            None => {
                let fields = layer_reads.iter().zip(&claimed.layers).filter(|(read, of)| read.layer.base().key && !of.is_gradient()).filter_map(|(read, _)| read.color);
                let hidden = derived.legend.base.title.visible == Engine::Value(false);
                Some(layers::merged_legend_title(String::new(), false, fields, hidden)).filter(|title| !title.is_empty())
            }
        };
        // `narrow_legend_entries`: an authored `legend.values` narrows and orders the whole list, base and layers alike.
        // A bar layer sharing the bars' `color:` with values they lack adds no entry: the legend lists the bars' own.
        let lacked: HashSet<String> = layer_reads
            .iter()
            .filter(|read| matches!(read.layer, Layer::Bar(_)) && read.color.is_some() && read.color == color_field)
            .flat_map(|read| layers::layer_color_values(&read.dataset.rows, read.color.expect("filtered to a colored layer")))
            .filter(|value| !base_domain.as_ref().is_some_and(|base| base.contains(value)))
            .collect();
        let listed: Vec<&LegendEntry> = claimed.entries.iter().filter(|entry| !lacked.contains(&entry.label)).collect();
        let names: Vec<&str> = listed.iter().map(|entry| entry.label.as_str()).collect();
        let mut entries: Vec<LegendEntry> = legend_order(derived.legend.base.values.as_deref(), &names, None).into_iter().map(|pick| listed[pick].clone()).collect();
        let sections = series_groups.as_ref().map(|of_series| crate::legend::sectioned(&mut entries, of_series, &group_names)).unwrap_or_default();
        // A vertical layered bar's legend stamps its series even over a colorless base; a horizontal one only a grouped base's (`stamp_legend_series`).
        let stamps_series = base_legend.as_ref().map_or(!horizontal && ramp.is_none(), |base| base.stamps_series);
        let top_down = base_legend.as_ref().filter(|_| derived.legend.base.values.is_none()).map_or_else(Vec::new, |base| base.top_down.clone());
        legend = Some(Legend { folds: false, title, entries, sections, top_down, circles, toggle: None, stamps_series });
    }
    // `legend_values_unresolved.py`: an authored `legend.values` entry naming no entry of the legend's domain is
    // dropped and reported, where the legend shows, or for a grouped bar's color whose order it still reads.
    let authored = derived.legend.base.values.as_deref();
    let reads_values = derived.key_visible || (colors_split && !stacked && color_channel == Some(ChannelType::Nominal));
    // A link that sets a variable from the category of a bar with no `color:`, or from the color of one, recedes the bars of every other
    // value (`Selection`). A held value no bar links to selects nothing: the chart draws as authored (`selected::settled`).
    let selection_link = match link {
        Some((template, _)) => match board_model::primitives::link_setter(template).filter(|(_, channel)| if *channel == "x" { color_field.is_none() } else { *channel == "color" && color_field.is_some() && !magnitude_colored }) {
            Some((name, _)) => {
                let hrefs = (0..dataset.rows.len()).map(|row| Ok(href_of(row)?.map(|href| href.as_str().to_string()))).collect::<Result<Vec<_>, Diagnostic>>()?;
                let held = crate::pie::held_value(run, name).filter(|held| {
                    let selected = crate::links::expand_channels(template, |_| Ok::<_, std::convert::Infallible>(held.clone())).unwrap_or_else(|never| match never {});
                    hrefs.iter().flatten().any(|href| *href == selected)
                });
                Some(bound::SetterLink {
                    template: template.to_string(),
                    held,
                    recede_contrast: Some(&placed.style.charts.hover_emphasis).filter(|hover| hover.visible).map(|hover| hover.recede_contrast),
                    canvas: hex(derived.frame.canvas),
                })
            }
            None => None,
        },
        None => None,
    };
    let mut legend_warning = None;
    if let Some(authored) = authored.filter(|_| reads_values) {
        let layer_entries = layer_reads
            .iter()
            .zip(layer_own_values)
            .map(|(read, own_values)| Ok(LayerEntry { label: read.name(&labels)?, y: read.y, legend: read.layer.base().key, own_values }))
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        legend_warning = match color_field {
            // A layered chart's shared scale: the base's color values, or its label, then each layer's.
            _ if !layers.is_empty() => {
                let base = crate::legend::LayeredBase { chart_id: placed.public_id, wide: None, color: color_field.map(|field| (field, color_domain_of(&dataset.rows, field))), name: &p.y_name(true)?, y: y_field, quantitative_y: true };
                crate::legend::layered_warning(&base, Some(authored), &layer_entries, &labels)?
            }
            Some(field) => {
                // A wide fold's legend domain is its series' labels: the measures in authored order, or each crossed with the color dimension in plan order.
                let domain: Vec<String> = match &wide {
                    Some(wide) => {
                        let mut listed: Vec<&bound::Series> = series.iter().collect();
                        if wide.dimension.is_none() {
                            listed.sort_by_key(|listed| match &listed.key {
                                bound::SeriesKey::Value(Key::Text(raw)) => wide.measures.iter().position(|authored| authored == raw),
                                _ => None,
                            });
                        }
                        listed.into_iter().map(|listed| listed.display.clone()).collect()
                    }
                    None => color_domain_of(&dataset.rows, field),
                };
                let names: Vec<&str> = domain.iter().map(String::as_str).collect();
                crate::legend::unresolved_warning(placed.public_id, Some(authored), &names, None, wide.is_none().then_some(field))
            }
            None => None,
        };
    }
    let band_text: Vec<String> = categories.keys().iter().map(|key| if let Key::Text(text) = key { text.clone() } else { unreachable!("every x key is text: {key:?}") }).collect();
    let fills = rules.label_fills(x_field, &band_text, &dataset.rows)?;
    let categories = categories.with_label_inks(band_text.iter().map(|text| fills.get(text).cloned()).collect());
    let categories = if numbers_on_a_band { categories.with_numbers() } else { categories };
    let panel_x = panel_keys
        .iter()
        .map(|keys| {
            // A horizontal bar's panel labels its dates over its own categories: the year is named once where they stand in date order.
            let panel = match date_text {
                true => label_dates(&p, BandDomain::new(keys.clone(), keys.iter().map(|key| if let Key::Text(text) = key { text.clone() } else { unreachable!("every x key is text: {key:?}") }).collect()).map_err(bound::Invalid::within("bar"))?)?,
                false => categories.narrowed(keys.clone()).map_err(bound::Invalid::within("bar"))?,
            };
            Ok(Scale { kind: ScaleKind::Band(panel), title: x_shown.clone() })
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let x = Scale { kind: match placed_x { Some(placed_x) => placed_x.scale, None => ScaleKind::Band(categories) }, title: x_shown };
    cartesian::refuse_multiples_support_table(&chart.cartesian, placed.public_id)?;
    // A grouped bar's strip inks each series by its alphabetical place among the series, whatever slot the board seats it in
    // (`alphabetical_companion_ink`); a stack's follows the slot.
    let strip_series: Vec<Series> = if mode == StackMode::None && chart.cartesian.support_table.is_some() {
        let canvas = hex(derived.frame.canvas);
        let companions = palette.iter().map(|swatch| color::mark_ink(swatch, &canvas, placed.ink())).collect::<Result<Vec<_>, _>>().map_err(diag::err_internal)?;
        let names: Vec<Option<String>> = series.iter().map(|series| match &series.key { bound::SeriesKey::Value(key) => Some(crate::support_table::key_text(key)), _ => None }).collect();
        let mut inked = series.clone();
        for (entry, name) in inked.iter_mut().zip(&names) {
            if let Some(name) = name {
                let rank = names.iter().flatten().filter(|other| other.as_str() < name.as_str()).count();
                entry.ink = color::parse_css_color(&companions[rank % companions.len()]).map_err(diag::err_internal)?;
            }
        }
        inked
    } else {
        series.clone()
    };
    let stage_ink = chart.style.marks.bar.ribbons.visible.then(|| axis_styles.y[0].labels.as_ref().or(axis_styles.y[0].hidden_labels.as_ref()).map(|labels| labels.face.color.clone())).flatten();
    let strip_color_title = color_field.map(|field| display_text::field_title(field, &labels).map_err(diag::err_internal)).transpose()?;
    let support = chart.cartesian.support_table.as_ref().map(|table| crate::support_table::bind(context, table, &chart.style.cartesian.support_table, crate::support_table::Site { chart_id: placed.public_id, category_axis: if horizontal { crate::support_table::CategoryAxis::Vertical(if axis_styles.y[0].side == bound::Side::Left { SupportTablePosition::Left } else { SupportTablePosition::Right }) } else { crate::support_table::CategoryAxis::Horizontal }, stacked: chart.style.stack != StackMode::None, link_open: link.map_or(LinkOpen::Page, |(_, open)| open), fonts: &placed.style.fonts, ribbon_rows: chart.style.marks.bar.ribbons.visible, stage_ink: stage_ink.as_deref(), prefold: wide.as_ref().map(|wide| (source.rows.as_slice(), wide.measures.len())) }, &dataset.rows, &p, &[y_field], &header_inks, board, query, color_field, &x, &strip_series, crate::support_table::SeriesOrder::AsPlotted, strip_color_title, date_headers.as_ref().map(|_| xs))).transpose()?;
    // The rail names each series at its band's midpoint in the last full column (`Stack::rail_anchors`) over `[0, tallest total]`, or a
    // grouped bar's at its last bar's value (`last_nonnull_value_per_series`), the labels leading with it.
    let rail = if railed {
        let canvas = derived.frame.canvas;
        let ends = match (&crowd, orient) {
            // A horizontal stack's labels stand over the top row's segments; a series with no value there is left unnamed, but a folded
            // measure names itself on a zero-width seam (`cumulative_stack_midpoints`).
            (Some(crowd), Orient::Horizontal) => crowd
                .marks
                .iter()
                .filter(|mark| mark.pile > 0.0 || fold.is_some())
                .map(|mark| {
                    let index = series.iter().position(|series| series.display == mark.text).expect("a stacked series is a series");
                    cartesian::rail_end(index, &series[index], mark.mid, String::new(), canvas, placed.ink())
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?,
            _ => series
                .iter()
                .enumerate()
                .zip(rail_anchors.into_iter().flatten())
                // A grouped series with no value anywhere has no last bar to name: the rail leaves it out (`grouped_rail_anchors`).
                .filter_map(|((index, series), anchor)| {
                    let anchor = anchor?;
                    Some((|| {
                        let value = if stack.is_some() { String::new() } else { cartesian::rail_text(context, &y_axis, anchor)? };
                        cartesian::rail_end(index, series, anchor, value, canvas, placed.ink())
                    })())
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?,
        };
        let toggle = legend.as_ref().and_then(|legend| legend.toggle.clone());
        let field = color_field.map(str::to_string);
        let cascade = axis_stack.as_ref().or(stack.as_ref()).map(|stack| crate::stack::stacked_cascade_bounds(mode == StackMode::Normalize, stack.tallest()));
        let direct = placed.direct_key()?;
        Some(bound::Rail { below: horizontal && direct.edge == DirectEdge::Bottom, shows_values: stack.is_none(), keyed: true, cascade, toggle, field, label_offset: direct.offset, strip_height: direct.height, font: direct.font, more_ink: crate::derived::secondary_ink(placed.style)?, page_runtime: run.env.page_runtime, ends, early: Vec::new() })
    } else {
        None
    };
    // A cap prints its segment's end in the bars' own format (`label_text`), whatever template or `field:` the labels take.
    let torn_style = match &torn_plan {
        Some(plan) => {
            let (format, run) = label_format(chart.style.marks.bar.labels.labels.base.format.as_ref(), true, labels_run.as_deref())?;
            let texts = end_texts(|end| format.paint_label(locale, end), datums.iter().filter(|datum| datum.defined).map(|datum| datum.y1))?;
            let face = label_face(chart, placed)?;
            Some(Box::new(bound::TornOutlier { break_value: plan.break_value, band: outliers.cap.band, cap: outliers.cap.length, texts, run, family: face.family, features: face.features, size: face.size, color: face.color, ink: placed.scope().font.color.as_str().to_string(), weight: face.weight }))
        }
        None => None,
    };
    if chart.style.marks.bar.ribbons.visible && torn_style.is_some() {
        return Err(Diagnostic::new(&codes::ERR_ENGINE_REFUSED, [("message", Value::String(format!("bar: chart {:?} sets style.outliers.variant torn_with_cap with ribbons, which is not supported", placed.public_id)))]).with_sink_param("raised", serde_json::json!(true)));
    }
    // `bar.py`'s floor entries: the color split's, or a layers-only chart's one, and each unlabeled layer's own.
    // Beside another series' values, a layer's values take their series' ink unless the layer sets their ink: an ink no other value
    // shares ties each to its mark.
    let printing = usize::from(label_layers.iter().any(|labels| labels.kind == bound::LabelKind::Values && !labels.sites.is_empty()))
        + layer_marks.iter().filter(|(mark, _, captions)| captions.as_ref().is_some_and(|captions| !captions.sites.is_empty()) || matches!(mark, Mark::BarLayer(bars) if bars.bars.labels.iter().any(|labels| !labels.sites.is_empty()))).count();
    if printing >= 2 {
        for (read, (mark, _, captions)) in layer_reads.iter().zip(layer_marks.iter_mut()) {
            if let Some(captions) = captions.as_mut().filter(|_| !value_labels::layer_inks(read.layer)) {
                captions.ink = bound::LabelInk::Series;
            }
            if let Mark::BarLayer(bars) = mark {
                bars.bars.labels.iter_mut().for_each(|labels| labels.series_ink = true);
            }
        }
    }
    let unlabeled = layers.iter().filter(|layer| layer.base().color.is_none() && layer.base().key).count();
    let floor_entries = match (series_count, layers.is_empty()) {
        (0, true) => 0,
        (0, false) => 1 + unlabeled,
        (series, _) => series + unlabeled,
    };
    let rail_title = if horizontal { &axis_styles.y[0].title } else { &axis_styles.x.title };
    let height = bound::PlotHeight {
        series: series_count,
        floor_entries,
        subtitle: placed.chart_text(context, id, chart.cartesian.shared.subtitle.as_ref(), run)?.is_some_and(|text| !text.is_empty()).then_some(derived.frame.title.base.subtitle.font.size),
        axis_title: rail_title.as_ref().map_or(0.0, |title| title.face.size + title.padding),
        stacked: mode != StackMode::None,
        sizing: derived.frame.sizing,
    };
    // A cut bar names its value itself, in the bars' own format, whatever template or `field:` the value labels take.
    let off_chart_style = match cut_at {
        Some(max) => {
            let (format, run) = label_format(chart.style.marks.bar.labels.labels.base.format.as_ref(), true, labels_run.as_deref())?;
            let texts = end_texts(|end| format.paint_label(locale, end), datums.iter().filter(|datum| datum.defined).map(|datum| datum.y1).filter(|end| *end > max))?;
            let face = label_face(chart, placed)?;
            let reveal = match outliers.reveal {
                board_model::style::bar::OutliersReveal::Bar => bound::Reveal::Bar,
                board_model::style::bar::OutliersReveal::Chart => bound::Reveal::Chart,
            };
            Some(Box::new(bound::OffChart { max, reveal, texts, run, family: face.family, features: face.features, size: face.size, color: face.color, ink: placed.scope().font.color.as_str().to_string(), board_ink: placed.ink().map(str::to_string) }))
        }
        None => None,
    };
    // A normalized stack's total labels would stand at their raw totals on the 0-to-1 share scale, a card tens of thousands of
    // pixels tall: the engine raises a user error when the author asks.
    if normalized && placed.asks_totals && chart.style.marks.bar.total_label.visible == Engine::Value(true) && drawn.iter().any(|y| *y != 0.0) {
        return Err(diag::err_bar_normalize_total_labels(placed.public_id));
    }
    // A centered stack of negatives alone piles from 0, so the engine's value axis tops out at its last baked tick and it raises the chart's
    // painted-no-marks error when that is 0 or less. The top is the tick ladder's last rung, which an authored domain or `values` ladder
    // sets, and an authored domain trims the baked ladder to its grid (a domain of [-200, 25] ends on 0, one of [-200, 50] on 50): at or below 0 the plot has no height.
    let center_top = match &y_axis.domain.ladder {
        Ladder::Authored(rungs) => rungs.last().map(|rung| rung.value),
        Ladder::Fixed(fixed) if y_axis.domain.authored.is_some() => fixed.rungs().last().map(|rung| rung.value),
        _ => y_axis.domain.authored.map(|authored| authored.extent.hi()),
    };
    let flat_center = mode == StackMode::Center && whole_drawn.iter().all(|y| *y <= 0.0) && drawn.iter().any(|y| *y != 0.0) && !center_top.is_some_and(|top| top > 0.0);
    let retires = support.as_ref().is_some_and(|support| support.body.retires_series_legend && (!horizontal || stack_law.is_some()));
    // An automatic legend of the bars' own category names, beside an axis that prints them, only repeats the axis.
    let names_repeat = color_field == Some(x_field) && layers.is_empty() && placed.legend_is_automatic()? && axis_styles.x.labels.is_some();
    let (legend, retired_legend) = if names_repeat || (rail.is_some() && !layers.iter().any(|layer| layer.base().key)) || layered_rail == Some(false) { (None, None) } else if retires { (None, legend) } else { (legend, None) };
    Ok(Some(Bars {
        value_format: tooltip_format.clone(),
        measure: p.y_title.clone(),
        export: bound::Export {
            y_axis: None,
            y_zero_unbaked: false,
            y_zero: (p.y_ladder.zero_setting() == Some(zero::Setting::Value(true)))
                .then_some(Zero::Pinned(true)),
            y_axis_baked: match (&torn_plan, mode) {
                (Some(plan), _) => bound::YBaked::Torn {
                    break_value: plan.break_value,
                    domain_min: plan.domain_min,
                    authored: p.y_ladder.domain(),
                    stacked: stack.is_some(),
                },
                (None, StackMode::Normalize) => bound::YBaked::Normalized,
                _ => bound::YBaked::Plane,
            },
            line_mark_connect: None,
            stacks_series: false,
            horizontal: false,
            panel_axes: facets::panel_axes(chart.cartesian.multiples.as_ref(), &partition),
        },
        rows: dataset.rows.len(),
        x,
        panel_x,
        cell_axes: narrows_x,
        y: std::iter::once(y_axis).chain(panel_axes).map(|axis| Scale { kind: ScaleKind::Linear(axis), title: y_shown.clone() }).collect(),
        layer_ys,
        layer_gradients,
        authored_gradient: crate::channels::style_gradient(placed.chart, placed.own).is_some(),
        gradient,
        magnitude_colored,
        series,
        legend,
        retired_legend,
        strip_names_series: retires,
        rail,
        crowd,
        datums,
        partition,
        layers: layer_marks,
        layer_names,
        support,
        baselines,
        axis_styles,
        style: names_above_style(names_above, BarStyle { xray_values: xray_values.map(Box::new), xray_shares: Box::new(xray_shares), folded: fold.is_some(), patches, ribbons, height: Some(Box::new(height)), torn: torn_style, off_chart: off_chart_style, flat: flat_center || reversed_past || point.as_ref().is_some_and(|(_, nan)| *nan), point: point.as_ref().map(|(bars, _)| bars.clone()), columns_among: among.or_else(|| led.map(|leader| vec![leader, 1 - leader])).filter(|_| column_steps.is_some()), groups: group_field.map(|_| groups), ..bar_style(chart, column_steps, (sign_layers, span.is_some()), stack_law, label_layers, (link.map_or(LinkOpen::Page, |(_, open)| open), time_bars, numeric_bars), point.as_ref().map(|(bars, _)| bars))? }),
        link: selection_link,
        orient,
        dimension: if horizontal { dimension_texts(&dataset.rows, x_field) } else { Vec::new() },
        pattern,
        derived,
        annotations,
        diagnostics: crate::restated::axes(&p.tiers, [&p.x_ladder, &p.y_ladder], placed.public_id)
            .into_iter()
            .chain(crate::restated::hidden_titles(&p, "bar", pinned))
            .chain(crate::checks::one_color_palette(placed, "bar")?)
            .chain(crate::checks::label_style_without_labels(placed, labels_drawn(chart.style.marks.bar.labels.visible())))
            .chain((orient == Orient::Vertical && !numeric_x).then(|| crate::checks::too_many_x_categories(placed.public_id, x_field, &dataset.rows, time_x)).flatten())
            .chain(crate::checks::too_many_color_categories(placed.public_id, match &measures { Some(measures) => Some(crate::checks::Series::Wide { measures, dimension: authored_color }), None => color_field.map(crate::checks::Series::Field) }, if measures.is_some() { source } else { dataset }, palette_len))
            .chain(crate::checks::series_labels_repeat_word(placed.public_id, &chart.cartesian, match &measures { Some(measures) => Some(crate::checks::Series::Wide { measures, dimension: authored_color }), None => color_field.map(crate::checks::Series::Field) }, dataset))
            .chain(legend_warning)
            .chain(linked_dropped.filter(|_| !railed))
            .chain((orient == Orient::Vertical && matches!(filled.resolution.vl_type, VegaType::Nominal | VegaType::Ordinal) && category_ticks).then(|| crate::checks::bar_category_ticks(placed.public_id)))
            .chain(dropped_edges.into_iter().flatten())
            .chain(local_expr)
            .chain((off_chart.is_some() && cut_at.is_none() && p.y_ladder.domain().is_some()).then(|| diag::warn_outliers_torn_unsupported(placed.public_id)))
            .chain(color_field.filter(|_| (time_x || point.is_some()) && filled.resolution.grain == XGrain::None && mode == StackMode::None).map(|_| diag::warn_bar_grouped_series_coincide(placed.public_id, x_field)))
            .chain(annotation_gaps)
            .chain(pin_warnings)
            .chain(paint_order.map(|only| layer_x::paint_order_warning(placed.public_id, x_field, &only)))
            .chain(percent_reads_raw)
            .chain(hinge_problem.map(|(field, problem)| diag::warn_gradient_hinge_mismatch(placed.public_id, field, problem)))
            .chain((railed && rail_below && !p.y_ladder.value_axis_top()).then(|| diag::warn_endpoint_label_below_axis(placed.public_id)))
            .collect(),
        held_view: if viewing { crate::legend_view::chart_view(run, placed.public_id)? } else { None },
        unviewed: if narrows { Some(Box::new(bars(id, chart, board, run, placed, scales, rail_off, names_above, rules, false)?.ok_or_else(|| diag::err_internal("a chart bound with no view draws no rows"))?)) } else { None },
    }))
}

/// `field`'s distinct values in the rows, nulls dropped, as text.
fn dimension_texts(rows: &[serde_json::Map<String, serde_json::Value>], field: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    rows.iter().filter(|row| !row.get(field).is_none_or(serde_json::Value::is_null)).map(|row| row_str(row, field)).filter(|text| seen.insert(text.clone())).collect()
}

fn layer_host(chart: &BarChart) -> crate::layer_checks::Host<'_> {
    crate::layer_checks::Host { family: crate::layer_checks::Family::Bar, fields: &chart.cartesian, horizontal: chart.style.orientation == Some(Engine::Value(Orientation::Horizontal)), y_start: chart.y_start.as_ref().map(|start| start.as_str()) }
}

/// `chart` bound over its run, in the style of the board body that places it. No rows is
/// [`bound::Cartesian::NoData`] in the chart's frame, once the chart's own style has passed the refusals.
pub fn bind(
    id: &ChartId,
    chart: &BarChart,
    board: &Board,
    run: &RunResult,
    placed: &Placed<'_>,
    scales: &[CategoryColorScale],
) -> Result<bound::Chart, Diagnostic> {
    let context = placed.context;
    let tiny_error = crate::layer_checks::check_layers(id, board, &layer_host(chart), &drawn_layers(chart), run, placed)?;
    match refuse_unported(chart, placed) {
        Err(error) if [codes::ERR_MULTIPLES_ENDPOINT_LABELS.id, codes::ERR_LEGEND_ALIGN_UNSUPPORTED.id].contains(&error.code) => {
            let family = Err(Failure { chart: id.clone(), diagnostic: error, table: None });
            return Ok(bound::Chart { title: None, subtitle: None, frame: None, family });
        }
        other => other?,
    }
    let title = placed.chart_text(context, id, chart.cartesian.shared.title.as_ref(), run)?;
    let subtitle = placed.chart_text(context, id, chart.cartesian.shared.subtitle.as_ref(), run)?;
    // The plane under one rule for naming the series: `rail_off` binds it as a tiny card draws it, its rail gone.
    let bound_plane = |rail_off: bool, names_above: bool| -> Result<Result<(bound::Plane, Option<bound::Frame>), bound::Chart>, Diagnostic> {
        let rules = match conditional_rules(id, chart, run, placed) {
            Ok(rules) => rules,
            Err(diagnostic) => return Ok(Err(bound::Chart { title: None, subtitle: None, frame: None, family: Err(Failure { chart: id.clone(), diagnostic: diagnostic.with_sink_param("chart_id", placed.public_id.into()), table: None }) })),
        };
        let bars = match bars(id, chart, board, run, placed, scales, rail_off, names_above, &rules, true) {
            // A sort column missing from the rows is the engine's error card, raised at resolve.
            Err(error) if error.code == codes::ERR_SORT_FIELD_NOT_FOUND.id || error.code == codes::ERR_LAYER_LABEL_COLLISION.id => {
                let diagnostic = error.with_sink_param("chart_id", placed.public_id.into());
                let family = Err(Failure { chart: id.clone(), diagnostic, table: None });
                return Ok(Err(bound::Chart { title: None, subtitle: None, frame: None, family }));
            }
            Err(error) if [codes::ERR_CHART_MEASURE_IS_TEXT.id, codes::ERR_BAR_Y_NOT_NUMERIC.id, codes::ERR_LABELS_ANCHOR_UNSUPPORTED.id, codes::ERR_LINK_CHANNEL_NOT_ENCODED.id, codes::ERR_BAR_Y_START_NULL.id, codes::ERR_BAR_Y_START_KIND.id, codes::ERR_LABELS_FIELD_NOT_FOUND.id, codes::ERR_SPAN_MIDDLE_ALIGNED_LABELS.id, codes::ERR_STACKED_MIDDLE_ALIGNED_LABELS.id, codes::ERR_SUPPORT_TABLE_FORMAT_NOT_NUMERIC.id, codes::ERR_TORN_OUTLIER_UNSUPPORTED.id, codes::ERR_MULTI_Y_COLOR_CONFLICT.id, codes::ERR_COLOR_NULL_SERIES.id, codes::ERR_FIELD_LABELS_WIDE_COLLISION.id, codes::ERR_WIDE_MEASURE_NAME_CONTAINS_SEPARATOR.id, codes::ERR_BAR_NORMALIZE_NEEDS_COLOR.id, codes::ERR_BAR_NORMALIZE_NO_SHARE.id, codes::ERR_BAR_NORMALIZE_TOTAL_LABELS.id, codes::ERR_ANNOTATION_INVALID.id, codes::ERR_ANNOTATION_UNSUPPORTED.id, codes::ERR_LAYERED_NO_PALETTE.id].contains(&error.code) || crate::tooltip::is_chart_error(&error) => {
                let family = Err(Failure { chart: id.clone(), diagnostic: error, table: None });
                return Ok(Err(bound::Chart { title: None, subtitle: None, frame: None, family }));
            }
            other => other?,
        };
        let Some(bars) = bars else {
            let derived = placed.derive()?;
            return Ok(Err(no_data(derived, placed.public_id, run, title.clone(), subtitle.clone())));
        };
        let frame = Some(bars.derived.frame.clone());
        let plot = plane_of(context, chart, subtitle.is_some(), bars)?;
        Ok(Ok((plot, frame)))
    };
    let bound = match bound_plane(false, false) {
        Err(error) if [codes::ERR_LAYER_AXIS_POSITION_ENDPOINT_LABELS.id, codes::ERR_ENDPOINT_LABELS_CENTER_STACK.id, codes::ERR_ENDPOINT_LABELS_UNORDERABLE_SORT.id, codes::ERR_ENDPOINT_LABELS_NEGATIVE_STACK.id].contains(&error.code) => bound_plane(true, false)?.map(|(plane, frame)| (plane.with_wide_error(error), frame)),
        other => other?,
    };
    let (plot, frame) = match bound {
        Ok(bound) => bound,
        Err(card) => return Ok(card),
    };
    // A tiny card has no room for a rail: it names the series in a compact top legend instead, on a plane of its own.
    // A colorless layered bar's legend is retired for a rail that is never drawn, so the tiny card's own legend is a plane of its own too.
    let retired = plot.naming().asked_endpoints && plot.naming().rail.is_none() && plot.legends().is_empty() && plot.layers().len() > 1;
    let plot = if plot.naming().rail.is_some() || retired {
        let tiny = bound_plane(true, false).map(|bound| bound.map(|(plane, _)| plane).expect("a chart that binds with its rail on binds with it off"));
        plot.with_tiny(tiny)
    } else {
        plot
    };
    // The rail's endpoint error stands on a wide card; a tiny card has no rail and raises the layer check that waited behind it.
    let plot = match tiny_error {
        Some(error) => {
            assert!(plot.wide_error().is_some(), "a layer check waits only behind the rail error the plane carries");
            plot.with_tiny(Err(error))
        }
        None => plot,
    };
    // A horizontal bar of one pile per category, whose hover rows are its own, may set its names above its bars: the plane that draws
    // them stands beside this one, and layout takes it where the names beside would take more than their share of the card.
    let plot = match chart.style.labels_above.as_ref() {
        Some(above) if chart.style.orientation == Some(Engine::Value(Orientation::Horizontal)) && chart.cartesian.multiples.is_none() && chart.cartesian.support_table.is_none() && chart.layers.is_empty() && !matches!(chart.cartesian.y, Some(Columns::Many(_))) && matches!(chart.style.stack, StackMode::None | StackMode::Zero) => {
            let drawn = bound_plane(false, true).map(|bound| bound.map(|(plane, _)| plane).expect("a chart that binds with its names beside binds with them above"));
            // The plane that draws the names above names its series as the plane beside does: with its rail, or in a tiny card's legend.
            let drawn = drawn.and_then(|plane| match plane.naming().rail.is_some() {
                true => bound_plane(true, true).map(|bound| plane.with_tiny(Ok(bound.map(|(tiny, _)| tiny).expect("a chart that binds with its rail on binds with it off")))),
                false => Ok(plane),
            });
            plot.with_names_above(above.max_share, drawn)
        }
        _ => plot,
    };
    Ok(bound::Chart { title, subtitle, frame, family: Ok(bound::Family::Cartesian(bound::Cartesian::Plane(Box::new(plot)))) })
}

/// The plot `bars` bind to, with the plot as it draws with no view beside it when the board's view hides rows.
fn plane_of(context: &Context, chart: &BarChart, subtitle_present: bool, mut bars: Bars) -> Result<bound::Plane, Diagnostic> {
    let view = match (bars.held_view.take(), bars.unviewed.take()) {
        (Some(held), unviewed) => Some(Box::new(bound::PlaneView { held, unviewed: unviewed.map(|whole| plane_of(context, chart, subtitle_present, *whole)).transpose()?, pinned: false })),
        (None, _) => None,
    };
    let has_layers = !bars.layers.is_empty() || bars.layer_gradients.iter().any(|gradient| !gradient.authored);
    let piled = bars.style.stack.is_some();
    // A faceted series is named by one legend above the panels, not beside whichever it lands next to.
    let asks_top_row = chart.cartesian.multiples.is_some() && bars.legend.is_some();
    // A layered bar whose legend the rail retired (`layered_endpoint_rail_fires`) names nothing, so it has no strip to ask for.
    let names_series = bars.legend.is_some() || bars.retired_legend.is_some();
    let Partition { panels, layout } = bars.partition;
    let mut panel_of = vec![0; bars.rows];
    for (panel, rows) in panels.iter().enumerate() {
        for &row in &rows.rows {
            panel_of[row] = panel;
        }
    }
    // Vega-Lite facets only the base's data: a layer on the bars' own rows draws its panel's slice, one on
    // a query of its own (whose rows index that query's) its whole dataset in every panel, as does a band-step line layer,
    // whose doubled rows are inline data.
    let by_panel = |datums: Vec<Datum>, sliced: bool| {
        if panels.len() == 1 {
            return vec![datums];
        }
        if !sliced {
            return vec![datums; panels.len()];
        }
        let mut of_panel = vec![Vec::new(); panels.len()];
        for datum in datums {
            of_panel[panel_of[datum.row.0]].push(datum);
        }
        of_panel
    };
    // Panels that own their scales share one axis style. Each layer's own scale, once a layer pins a side, is `y[1 + layer]`.
    let mut axis_styles = bars.axis_styles;
    let shared = axis_styles.y[0].clone();
    axis_styles.y.resize(bars.y.len(), shared);
    let mut y = bars.y;
    let own = !bars.layer_ys.is_empty();
    for (scale, style) in bars.layer_ys {
        y.push(scale);
        axis_styles.y.push(style);
    }
    let export = bars.export;
    let (value_format, measure) = (bars.value_format, bars.measure);
    let plane = bound::Plane::new(context, bound::PlaneParts {
        rows: bars.rows,
        orient: bars.orient,
        x: bars.x,
        panel_x: bars.panel_x,
        cell_axes: bars.cell_axes,
        y,
        panels: layout,
        series: bars.series,
        layers: std::iter::once(MarkLayer { mark: Mark::Bars, y_scale: 0, panels: by_panel(bars.datums, true), labels: None, name: String::new(), sliced: true })
            .chain(bars.layers.into_iter().zip(drawn_layers(chart)).zip(bars.layer_names).enumerate().map(|(at, (((mark, datums, labels), layer), name))| {
                let sliced = panel_sliced(layer.shares_rows(chart.cartesian.shared.base.query.as_ref()), match &mark {
                    Mark::Lines(style) => Some(style),
                    _ => None,
                });
                MarkLayer { mark, y_scale: usize::from(own) * (at + 1), panels: by_panel(datums, sliced), labels, name, sliced }
            }))
            .collect(),
        naming: Naming {
            rail: bars.rail,
            crowd: bars.crowd,
            asked_endpoints: bars.derived.asked_endpoints,
            entries: Vec::new(),
            asks_top_strip: (has_layers && !piled && names_series) || asks_top_row || bars.style.groups.is_some(),
            authored_gradient: bars.authored_gradient,
            authored: AuthoredLegend { style: bars.derived.legend.clone(), visible: bars.derived.key_visible, boxed: bars.derived.legend_boxed, tick: bars.derived.key_tick.clone() },
            top_fit: Some(bound::TopFit {
                sizing: bars.derived.frame.sizing,
                subtitle: subtitle_present.then_some(bars.derived.frame.title.base.subtitle.font.size),
                dimension: bars.dimension,
                multiples: chart.cartesian.multiples.is_some(),
            }),
        },
        legends: bars.legend.into_iter().collect(),
        retired_legends: bars.retired_legend.into_iter().collect(),
        strip_names_series: bars.strip_names_series,
        support: bars.support,
        baselines: bars.baselines,
        axis_styles,
        diagnostics: bars.diagnostics,
        annotations: bars.annotations,
        gradient: bars.gradient,
        magnitude_colored: bars.magnitude_colored,
        layer_gradients: bars.layer_gradients,
        pattern: bars.pattern,
        mark_style: MarkStyle { points: None, bars: Some(bars.style), bins: None, link: bars.link },
        view,
        held: None,
    })
    .map(|plane| plane.with_export(export))
    .map_err(bound::Invalid::within("bar"))?;
    let locale = &context.number_locale;
    crate::summary::of_plane(context, plane, &measure, &|value| value_format.with_register(Notation::Narrative).paint_prose(locale, value))
}

/// A bar's layer as its rows read: the dataset it draws (its own `query:`, else the bars'), its x, y and
/// `color:` columns, and its walked marks.
struct LayerRead<'a> {
    layer: Layer<'a>,
    dataset: &'a Dataset,
    x: &'a str,
    y: &'a str,
    /// A ranged bar layer's start column: its segments span `start..y` and never pile.
    start: Option<&'a str>,
    color: Option<&'a str>,
    marks: LayerMarks,
    /// The color the layer's marks author, which its series wears: a line's stroke, a scatter's point, a bar's fill.
    own: Option<String>,
    /// The value labels a line or scatter layer draws.
    labels: Option<PointLabelsStyle>,
    /// `labels` print a constant line's value once (`line::layer_drawn_labels`).
    constant: bool,
    /// The layer's `label:` as drawn, its template filled like the chart's title; none leaves its y column's title to name it.
    label: Option<String>,
}

/// Whether a layer's rows are the facet panel's slice: a layer on the bars' own rows, except a band-step line layer, whose doubled
/// rows are inline data and draw whole in every panel. Its marks and its value labels both read this.
fn panel_sliced(shares_rows: bool, line: Option<&LineStyle>) -> bool {
    shares_rows && !line.is_some_and(|style| style.band_step.is_some())
}

enum LayerMarks {
    Line(LineStyle),
    Dots(DotStyle),
    Bars(Box<BarMarkStyle>),
    Area(AreaStyle),
}

/// One drawn row of a layer: its band, its value (none breaks the line) and its color value, and a bar layer's span on
/// its band's pile, from its near end to its far end (a negative segment's far end is its lower).
struct LayerRow {
    row: usize,
    /// The date a dated scale's hover opens with.
    header: Option<String>,
    /// Its slot on the shared x scale, which orders and piles its rows; `x` is where it stands.
    band: usize,
    x: Pos,
    y: Option<f64>,
    color: Option<String>,
    span: Option<(f64, f64)>,
}

impl<'a> LayerRead<'a> {
    fn of(id: &ChartId, layer: Layer<'a>, (base_x, shared_y): (&'a str, Option<&str>), base: &'a Dataset, run: &'a RunResult, placed: &Placed<'_>) -> Result<Self, Diagnostic> {
    let context = placed.context;
        let dataset = match &layer.base().query {
            None => base,
            Some(LayerQuery::Hoisted(query)) => run.dataset(query, id)?,
            Some(LayerQuery::Name(name)) => return Err(diag::err_internal(format!("normalize hoists layer query {name}"))),
        };
        let y = layer.base().y.as_deref().ok_or_else(|| diag::err_internal("a bar layer reaches the bind without its own `y:`"))?;
        let x = layer.base().x.as_deref().unwrap_or(base_x);
        let start = match layer {
            Layer::Bar(bar) => bar.y_start.as_ref().map(|start| start.as_str()),
            _ => None,
        };
        // A layer reads its measure only where a cell holds a number (`row_num`, the engine's): a span between dates, or a text column, paints no mark.
        if let Some(start) = start {
            check_span(placed.public_id, y, start, shared_y, &dataset.schema, &dataset.rows)?;
        }
        let color = layer.base().color.as_ref().map(ColorColumn::as_str);
        let (marks, own, (labels, constant)) = match layer {
            Layer::Line(line) => {
                let style = super::line::layer_style(placed, line, true)?;
                // The layer's own ink is its marks' authored stroke color, else the scale's.
                let own = layers::authored_ink(&style.ink);
                (LayerMarks::Line(style), own, super::line::layer_drawn_labels(placed, line)?)
            }
            Layer::Scatter(scatter) => {
                let dots = layers::scatter_dots(placed, scatter, "bar")?;
                (LayerMarks::Dots(dots.style), dots.own, (dots.labels, false))
            }
            Layer::Bar(bar) => {
                let marks = layer_bar_marks(placed, bar)?;
                let own = layer_bar_ink(&marks);
                (LayerMarks::Bars(Box::new(marks)), own, (None, false))
            }
            Layer::Area(area) => {
                let marks = layer_area_marks(placed, area)?;
                (LayerMarks::Area(super::area::layer_style(&marks, true)?), None, (super::area::layer_drawn_labels(&marks), false))
            }
        };
        let label = placed.layer_label(context, id, layer.base().label.as_deref(), run)?;
        Ok(Self { layer, dataset, x, y, start, color, marks, own, labels, constant, label })
    }

    /// The layer's mark, in the layer's series' paint: a bar layer's carries its bar mark settled over `canvas`, its links opening as
    /// the chart's do.
    fn mark(&self, of: &layers::LayerSeries, (clip, floored, own, horizontal): (bool, bool, bool, bool), (link_open, time, columns): (LinkOpen, Option<TimeBars>, Option<f64>)) -> Result<Mark, Diagnostic> {
        Ok(match &self.marks {
            // The engine clips a horizontal line layer only where it leaves an authored domain, never for a floor above zero (`layer_clip`).
            LayerMarks::Line(style) => Mark::Lines(LineStyle { clip: (floored && !horizontal) || own, link_open, ..style.clone() }),
            LayerMarks::Dots(dots) => Mark::Dots(DotStyle { clip: own, link_open, ..dots.clone() }),
            LayerMarks::Area(area) => Mark::Areas(AreaStyle { scoped: self.color.is_some(), clip: clip || own, edge: LineStyle { clip: own, link_open, ..area.edge.clone() }, ..area.clone() }),
            LayerMarks::Bars(bar) => {
                let clip = clip || own;
                // A layer under the plot clip draws square (`layer_radius`).
                // A horizontal layer under the plot clip ends `Rounded::Fall`, which strokes once (`bar_passes`).
                // Over grouped bars on a bucketed time scale the engine's offset scale leaves the layer no column: its bars stand at their
                // column's center, no wide (an engine quirk, mirrored).
                let collapsed = columns.filter(|_| time.as_ref().is_some_and(|time| time.sizing == TimeSizing::Bucket));
                let mut bars = BarStyle { ranged: self.start.is_some(), double_stroke: self.start.is_none() && !(horizontal && clip), size: time.as_ref().and(bar.size), column_steps: collapsed, collapsed: collapsed.is_some(), time, link_open, ..plain_bar_style(bar)? };
                if clip {
                    bars.radius = 0.0;
                }
                Mark::BarLayer(BarLayerMark { bars, split: !matches!(of, layers::LayerSeries::One(_)), clip })
            }
        })
    }

    /// How a bar layer on a time scale is sized: the base's sizing law over the layer's own mark and instants.
    fn time_sizing(&self, base: Option<&TimeBars>, slots: &layer_x::Slots) -> Result<Option<TimeBars>, Diagnostic> {
        let (LayerMarks::Bars(bar), Some(base)) = (&self.marks, base) else { return Ok(None) };
        Ok(Some(match &base.sizing {
            TimeSizing::Bucket | TimeSizing::Centered => base.clone(),
            TimeSizing::Instant { .. } => {
                let width = ContinuousWidth::ladder(bar.size, bar.gap, bar.min_size, bar.max_size);
                let mut days: Vec<(f64, f64)> = self.dataset.rows.iter().filter(|row| row_num(row, self.y).is_some()).filter_map(|row| match slots.place(&row_str(row, self.x))? {
                    (_, Pos::Time(instant)) => Some((instant.at, instant.at)),
                    _ => None,
                }).collect();
                days.sort_by(|a, b| a.0.total_cmp(&b.0));
                days.dedup();
                TimeBars { sizing: TimeSizing::Instant { width, closest: crate::temporal::closest_pair(&days) }, pad: base.pad }
            }
        }))
    }

    /// The rows the layer draws on `categories`. A row with no x has no place on the band and draws nothing, as
    /// the engine's band position of it is none (`line_layer_marks`' `x_of`). A bar layer's carry their segment on
    /// the pile of their band (`bar_layer_marks`): rows sharing an x stack in row order, a color-grouped layer's
    /// series in Vega-Lite's descending color order, the first value on top, over `shared`, the bars' own color
    /// domain (which holds every value the layer does) where the layer groups by their color field. Its rows are in the order the engine paints them: row by row,
    /// or a color-grouped layer's band by band, series from the baseline up.
    /// `panel_of` is each row's facet panel where the layer's rows are the bars' own under `multiples:`.
    fn rows(&self, context: &Context, slots: &layer_x::Slots, shared: Option<&[String]>, panel_of: Option<&[usize]>, horizontal: bool, stacked: bool) -> Result<Vec<LayerRow>, Diagnostic> {
        let decoded = decode(context, self.dataset)?;
        // A layer query without the x column has no x on any row, so draws nothing, as a row with no x does.
        if self.start.is_none() && self.dataset.rows.iter().all(|row| !row.contains_key(self.x)) && decoded.keys(self.x).is_err() {
            return Ok(Vec::new());
        }
        let xs = decoded.keys(self.x)?;
        let ys = decoded.keys(self.y)?;
        let mut rows = Vec::with_capacity(xs.len());
        for (row, (x, y)) in xs.iter().zip(ys).enumerate() {
            // A ranged bar layer's row with no x stands on the band the scale gives that missing x, as the engine's does.
            if *x == Key::Null && self.start.is_none() {
                continue;
            }
            let text = row_str(&self.dataset.rows[row], self.x);
            if slots.is_unplaced(&text) {
                continue;
            }
            let placed = slots.place(&text).cloned();
            if placed.is_none() && *x == Key::Null {
                continue;
            }
            let (band, at) = placed.ok_or_else(|| diag::err_internal(format!("the shared x scale holds every layer x, but not row {row}'s")))?;
            let color = self.color.and_then(|field| crate::layers::layer_color_of(&self.dataset.rows[row], field));
            // Production hands a layer its rows as the query wrote them and reads a measure only from a number (`row_num`).
            let y = if matches!(y, Key::Text(_)) { None } else { value(y)? };
            rows.push(LayerRow { row, header: slots.header(&text).cloned(), band, x: at, y, color, span: None });
        }
        match self.layer {
            // A ranged layer paints one rect per row in row order, spanning its two ends; a row missing its value draws none.
            Layer::Bar(_) if self.start.is_some() => {
                let starts = decoded.keys(self.start.expect("matched a ranged layer"))?;
                for row in &mut rows {
                    row.span = match (row.y, value(&starts[row.row])?) {
                        (Some(end), Some(start)) => Some((start, end)),
                        _ => None,
                    };
                }
            }
            Layer::Bar(_) => self.pile(&mut rows, shared, panel_of, horizontal, stacked)?,
            // An area never stacks: each fill runs from zero to its own row's value, rows sharing an x overlap, and its rows
            // stay in row order, which the painter groups by series.
            Layer::Area(_) => {
                for row in &mut rows {
                    row.span = row.y.map(|y| (0.0, y));
                }
            }
            Layer::Line(_) | Layer::Scatter(_) => {}
        }
        Ok(rows)
    }

    /// The layer's series from the baseline up, in Vega-Lite's descending color order, over `shared`, the bars' own color
    /// domain, where one is given. A horizontal layer reads the stack along the measure axis, which runs the other way: a
    /// null-colored row first, then the domain in order (`horizontal_bar_layer_marks`).
    fn baseline_first(&self, shared: Option<&[String]>, horizontal: bool, stacked: bool) -> Result<Vec<Option<String>>, Diagnostic> {
        Ok(match self.color {
            None => vec![None],
            Some(field) => {
                let own = layers::layer_color_values(&self.dataset.rows, field);
                // Vega-Lite merges the layer's color values into the bars' scale, after the bars' own.
                let domain = shared.map_or(own.clone(), |shared| shared.iter().cloned().chain(own.iter().filter(|value| !shared.contains(value)).cloned()).collect());
                // Over a vertical stack sharing its color the stack's order holds (`vertical.rs`: `series_from_baseline`), the layer's own values first.
                if let (Some(shared), true, false) = (shared, stacked, horizontal) {
                    let (seen, unseen): (Vec<String>, Vec<String>) = domain.into_iter().partition(|value| shared.contains(value));
                    let ordered = crate::stack::sorted_by_series_order(&seen, &self.dataset.rows, field, self.y, None).map_err(diag::err_internal)?;
                    return Ok(unseen.into_iter().chain(ordered).map(Some).collect());
                }
                let any_null = self.dataset.rows.iter().any(|row| layers::layer_color_of(row, field).is_none());
                if horizontal {
                    any_null.then_some(None).into_iter().chain(domain.into_iter().map(Some)).collect()
                } else {
                    layers::layer_series_order(&domain, any_null)
                }
            }
        })
    }

    /// Each drawn row's span on its band's pile, by row: every row joins its band's pile series by series from the
    /// baseline, over every row the layer reads (`layers::layer_piles`), or over its facet panel's rows where `panel_of` names each row's.
    fn spans(&self, baseline_first: &[Option<String>], panel_of: Option<&[usize]>) -> HashMap<usize, (f64, f64)> {
        let piled = |rows: &[Map<String, Value>]| layers::layer_piles(rows, self.x, self.color, self.y, baseline_first, false);
        let Some(panel_of) = panel_of else {
            return piled(&self.dataset.rows).into_iter().filter_map(|pile| Some((pile.row?, pile.span))).collect();
        };
        let mut spans = HashMap::new();
        for panel in 0..panel_of.iter().max().map_or(0, |last| last + 1) {
            let own: Vec<usize> = (0..self.dataset.rows.len()).filter(|row| panel_of[*row] == panel).collect();
            let rows: Vec<Map<String, Value>> = own.iter().map(|row| self.dataset.rows[*row].clone()).collect();
            spans.extend(piled(&rows).into_iter().filter_map(|pile| Some((own[pile.row?], pile.span))));
        }
        spans
    }

    /// Stacks a bar layer's `rows` and puts them in paint order (`paint_bar_layer`): a row with no value has no segment.
    fn pile(&self, rows: &mut Vec<LayerRow>, shared: Option<&[String]>, panel_of: Option<&[usize]>, horizontal: bool, stacked: bool) -> Result<(), Diagnostic> {
        let baseline_first = self.baseline_first(shared, horizontal, stacked)?;
        let slot = |row: &LayerRow| baseline_first.iter().position(|series| *series == row.color).expect("a layer row's color is in its series order");
        let spans = self.spans(&baseline_first, panel_of);
        for row in rows.iter_mut() {
            row.span = spans.get(&row.row).map(|&(lower, upper)| if row.y.is_some_and(|y| y < 0.0) { (upper, lower) } else { (lower, upper) });
        }
        // A colorless layer paints row by row, a color-grouped one band by band, series from the baseline up.
        // A row with no color on a vertical stack sharing its color has no series to paint in (`series_from_baseline` holds only values).
        let mut painted: Vec<usize> = (0..rows.len()).filter(|row| rows[*row].y.is_some() && (self.color.is_none() || baseline_first.contains(&rows[*row].color))).collect();
        if self.color.is_some() {
            painted.sort_by_key(|row| (rows[*row].band, slot(&rows[*row])));
        }
        let mut by_row: Vec<Option<LayerRow>> = std::mem::take(rows).into_iter().map(Some).collect();
        *rows = painted.into_iter().map(|row| by_row[row].take().expect("each row paints once")).collect();
        Ok(())
    }

    /// The layer's legend name: its `label:`, else its y column's title.
    fn name(&self, labels: &HashMap<String, String>) -> Result<String, Diagnostic> {
        layers::layer_name(self.label.as_deref(), self.y, labels)
    }

    /// What the layer asks of the shared color scale: a categorical `color:` claims each value over every row the
    /// layer reads (`rows_of(layer)`), drawn or not.
    fn ask(&self, placed: &Placed<'_>, name: &str, panels: Option<(&[usize], usize)>) -> Result<layers::InkAsk, Diagnostic> {
        let color = match panels {
            Some(panels) => layers::color_ask_in_panels(placed.style, self.dataset, self.color, panels, placed.key_visible()? && self.layer.base().key)?,
            None => layers::color_ask(placed.style, self.dataset, self.color, placed.key_visible()? && self.layer.base().key)?,
        };
        Ok(layers::InkAsk { has_y: true, name: Some(name.to_string()), own: self.own.clone(), color, palette: layers::layer_palette(placed, self.layer)? })
    }

    /// The layer's line style, which a band-step line's rows draw whole in every panel by.
    fn line_style(&self) -> Option<&LineStyle> {
        match &self.marks {
            LayerMarks::Line(style) => Some(style),
            _ => None,
        }
    }

    /// The layer's datums in paint order, each on the series its color value names (`panels`: each row's panel, for a gradient a facet scales per panel). A hover names the layer, and
    /// the row's color value after it where the layer's color splits its rows (`layer_series_text`) in a line or a bar
    /// layer, over one value row under the layer's name; a vertical scatter's never names the
    /// color value (a horizontal one's does). A scatter's or bar's row with no value draws no mark. A bar's datum spans its segment on the pile.
    fn datums(&self, rows: &[LayerRow], of: &layers::LayerSeries, name: &str, (format, labels): (&ResolvedFormat, &HashMap<String, String>), locale: &NumberLocale, (horizontal, panels): (bool, Option<&[usize]>)) -> Result<Vec<Datum>, Diagnostic> {
        // A ranged layer's hover (`RangedLayerAria`) names its two ends under the layer's own: its start, end and difference.
        let ranged = match self.start {
            Some(start) => {
                let title = display_text::field_title(start, labels).map_err(diag::err_internal)?;
                let rises_only = value_labels::span_rises_only(self.dataset.rows.iter().map(|row| (row_num(row, self.y), row_num(row, start))));
                Some((title, rises_only))
            }
            None => None,
        };
        let drawn = |row: &&LayerRow| matches!(self.layer, Layer::Line(_) | Layer::Area(_)) || row.y.is_some();
        rows.iter()
            .filter(drawn)
            .map(|row| {
                let of = of.in_panel(panels.map_or(0, |panels| panels[row.row]));
                let promoted = (horizontal || !matches!(self.layer, Layer::Scatter(_))) && matches!(of, layers::LayerSeries::ByValue { values, .. } if values.len() > 1);
                let index = of.of(row.color.as_deref())?;
                let head = match (&row.color, promoted, &ranged) {
                    (value, true, Some((start_title, _))) => format!("{start_title} \u{2013} {name}: {}", value.as_deref().unwrap_or(layers::NULL_COLOR_TEXT)),
                    (_, false, Some((start_title, _))) => format!("{start_title} \u{2013} {name}"),
                    (value, true, None) => format!("{name}: {}", value.as_deref().unwrap_or(layers::NULL_COLOR_TEXT)),
                    _ => name.to_string(),
                };
                let entries = match (row.y, row.span, &ranged) {
                    (Some(_), Some((start, end)), Some((start_title, rises_only))) => vec![
                        TooltipEntry { title: start_title.clone(), value: format.paint_hover(locale, start)? },
                        TooltipEntry { title: name.to_string(), value: format.paint_hover(locale, end)? },
                        TooltipEntry { title: "\u{394}".to_string(), value: format.span_difference(locale, *rises_only, start, end)? },
                    ],
                    (Some(y), ..) => vec![TooltipEntry { title: name.to_string(), value: format.paint_hover(locale, y)? }],
                    (None, ..) => Vec::new(),
                };
                // A bar's datum spans its segment; an area's stays on its value, its fill's span riding beside it.
                let (y0, y1) = match self.layer {
                    Layer::Bar(_) => row.span.unwrap_or((0.0, row.y.unwrap_or(0.0))),
                    _ => (0.0, row.y.unwrap_or(0.0)),
                };
                Ok(Datum {
                    x: row.x.clone(),
                    y0,
                    y1,
                    series: index,
                    group: None,
                    row: RowRef(row.row),
                    x_null: false,
                    tooltip: Tooltip { heads: row.header.iter().cloned().map(TooltipHeader::plain).chain([TooltipHeader::series(head)]).collect(), entries },
                    href: None,
                    defined: row.y.is_some(),
                    pile: row.span.filter(|_| matches!(self.layer, Layer::Area(_))),
                    own: None,
                })
            })
            .collect()
    }
}

/// The legend labels a bar's layers draw as circles, by the engine's `circle_datums` law. A line or area layer mixes the
/// strip (`claim_layer`): every scatter layer's entries and every area layer's entries draw circles, and layout draws a
/// line layer's own as a stroke instead. Without one, a bar layer that is colorless or colored by a field of its own
/// draws every entry as the bars' square. Otherwise the strip is the bars' own, and a scatter layer's entries draw
/// circles where its values do, or where the bars are color-split (`scatter_legend_entries`): the base's entries then
/// draw them too, and a colorless layer's name, each label by its first entry. `base` is the bars' own series names,
/// `color_field` their `color:`.
fn circle_labels(base: &[String], colors_split: bool, color_field: Option<&str>, numeric_x: bool, layers: &[(&LayerRead<'_>, &layers::Claimant)]) -> Vec<String> {
    let scatter = |read: &LayerRead<'_>| matches!(read.layer, Layer::Scatter(_));
    let names = |claimant: &layers::Claimant| -> Vec<String> {
        match &claimant.ink.ink {
            Some(_) => vec![claimant.name.clone()],
            None => claimant.ink.series.iter().map(|(value, _)| value.clone()).collect(),
        }
    };
    if layers.iter().any(|(read, _)| matches!(read.layer, Layer::Line(_) | Layer::Area(_))) {
        return layers.iter().filter(|(read, _)| read.layer.layer_type().legend_circle()).flat_map(|(_, claimant)| names(claimant)).collect();
    }
    // Over a numeric x with no color of its own, a bar layer split by a `color:` of its own draws each entry as a circle path, not the bars' square.
    if numeric_x && color_field.is_none() && layers.iter().any(|(read, _)| matches!(read.layer, Layer::Bar(_)) && read.color.is_some()) {
        return layers.iter().filter(|(read, _)| matches!(read.layer, Layer::Bar(_)) && read.color.is_some()).flat_map(|(_, claimant)| names(claimant)).collect();
    }
    if !layers.iter().any(|(read, _)| scatter(read)) {
        return Vec::new();
    }
    if layers.iter().any(|(read, _)| matches!(read.layer, Layer::Bar(_)) && (read.color.is_none() || read.color != color_field)) {
        return Vec::new();
    }
    let mut entries: Vec<(String, bool)> = base.iter().map(|label| (label.clone(), colors_split)).collect();
    for (read, claimant) in layers.iter().filter(|(_, claimant)| claimant.legend) {
        let circle = scatter(read) && (claimant.ink.ink.is_none() || colors_split);
        for label in names(claimant) {
            if !entries.iter().any(|(seen, _)| *seen == label) {
                entries.push((label, circle));
            }
        }
    }
    entries.into_iter().filter(|(_, circle)| *circle).map(|(label, _)| label).collect()
}

/// `WARN-BAR-CATEGORY-TICKS`: a vertical `bar` whose x axis is a category (nominal or ordinal) with its ticks on draws a tick under every bar.
fn category_ticks_warning(
    placed: &Placed<'_>,
    vertical: bool,
    x_type: &str,
    ticks: Option<crate::style::axis::TicksShown>,
) -> Option<Diagnostic> {
    (matches!(placed.chart, Chart::Bar(_))
        && vertical
        && matches!(x_type, "nominal" | "ordinal")
        && ticks == Some(crate::style::axis::TicksShown::Yes))
    .then(|| crate::checks::bar_category_ticks(placed.public_id))
}

/// The category-tick warning of a bar the engine refuses to draw, from the same inputs `bars` reads: the x axis's cascade and the x-type law over the
/// chart's rows. A chart whose x column no type resolves (the law refuses it) draws no category axis, so it has none to warn of.
pub fn category_ticks(
    placed: &Placed<'_>,
    chart: &BarChart,
    dataset: &Dataset,
) -> Result<Option<Diagnostic>, Diagnostic> {
    let context = placed.context;
    use crate::style::axis::{AxisLadder, AxisName};
    let Some(x_field) = chart.cartesian.x.as_ref().map(|x| x.as_str()) else {
        return Ok(None);
    };
    let tiers = crate::style::Tiers::of(
        placed.chart,
        placed.own,
        &cartesian::total_style(placed)?.charts,
    )?;
    let Ok(x_type) = field_channel(&dataset.schema, &dataset.rows, x_field, Role::Dimension) else {
        return Ok(None);
    };
    let ladder = AxisLadder::new(AxisName::X, x_type, &tiers, None, false)?;
    let Ok(orient) = orientation(
        chart,
        (x_field, ladder.time_unit_set()),
        &dataset.schema,
        &dataset.rows,
    ) else {
        return Ok(None);
    };
    let Ok((filled, _)) = time::x_filled(context, dataset, x_field, "bar", &ladder, false) else {
        return Ok(None);
    };
    Ok(category_ticks_warning(
        placed,
        orient == Orient::Vertical,
        time::x_verdict(placed.context, &filled, &ladder).vl_type,
        ladder.ticks_shown(),
    ))
}
