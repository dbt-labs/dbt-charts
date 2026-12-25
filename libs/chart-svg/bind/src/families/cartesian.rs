//! The laws the cartesian families share: the opening every family writes ([`Prelude`]), the one
//! series of a chart without `color:` ([`single_series`]), plain chart text, number cells, the house axis format,
//! the grid's threshold rules, a ticks count, a chart's dataset, a `color:` field's series and a
//! fixed ladder's rung text.
//! Each refuses what the bind does not model yet by name, for every family alike.
//! `color_series` paints a `color:` field's series from the category plan.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;

use board_model::board::Board;
use indexmap::IndexMap;
use board_model::style::bar::StackMode;
use board_model::style::axis::AxisMirror;
use board_model::rule::Auto;
use board_model::style::legend::{LegendAlign, LegendEdge, LegendStyleBase};
use board_model::chart::{CartesianChartFields, Chart, Columns};
use board_model::ids::ChartId;
use color::Rgba;
use column_types::Dataset;
use diagnostic::{diag, Diagnostic};
use board_model::style::style::Style;
use board_model::facet::Color;
use board_model::facet::NumberTimeFormatName;
use board_model::primitives::{NumberTimeFormatSpec, PatternStyle};
use model_core::{Engine, Resolved, Tri};

use crate::category_colors::{scale_for, series_colors, slot_for, CategoryColorScale};
use crate::color_scale::ContinuousColor;
use crate::column_kind::{field_channel, ChannelType, Role};
use crate::context::Context;
use crate::formats::locale::{d3_format, NumberLocale};
use crate::derived::{DerivedChart, Placed};
use crate::formats::sign_on_digits;
use crate::formats::ruler::RulerConfig;
use crate::formats::{Notation, column_format, Alias, resolve_format_parts, AuthoredFormat, Formats, Kind, Repeat, ResolvedFormat, Tiers};
use crate::legend::{authored_ends, hides_title, runs_vertical};
use crate::legend_position::decide;
use crate::legend_numerals::column_key_format;
use crate::bound::{self, AxisLabeling, AxisStyles, Extent, GradientKey, GutterEstimate, Key, Ladder, Legend, LegendEntry, LayerPrinter, Pad, Paint, Series, Spelling, SeriesKey, Toggle, ValueAxis, ValueDomain, ValueScale, Zero};
use crate::variables::LEGEND_VIEW_PREFIX;
use crate::x_errors::{AxisGates, XFacts, YField};
use crate::plot::caps::caps_bottom;
use crate::plot::domain::{self, Count, Spread};
use crate::style::axis_color::{bake_axis_color, base_axis_ink};
use crate::run::RunResult;
use crate::stack::Stack;
use crate::style::axis::{AxisLadder, AxisName};
use crate::style::Tiers as StyleTiers;

/// The title of a count axis, and the key of the one measure it counts.
pub const COUNT_TITLE: &str = "#";

/// `FacetFeature.apply`: a chart with `multiples:` and a `support_table:` is the engine's error.
pub fn refuse_multiples_support_table(fields: &CartesianChartFields, public_id: &str) -> Result<(), Diagnostic> {
    if fields.multiples.is_some() && fields.support_table.is_some() {
        return Err(diag::err_multiples_support_table(public_id));
    }
    Ok(())
}

/// A visible legend of series slid to the center of its edge has no single plot to
/// slide in under `multiples:`. (An `align: end` that is not an overlay is resolve's `ERR-LEGEND-POSITION-UNSUPPORTED`
/// before the sentinel is read.)
pub fn centered_legend_error(placed: &Placed<'_>, series: bool) -> Result<Option<Diagnostic>, Diagnostic> {
    let centered = placed.legend()?.position.leaves.align == Engine::Value(LegendAlign::Center);
    Ok((series && centered && placed.key_visible()?)
        .then(|| diag::err_legend_align_unsupported(placed.public_id, "small multiples and endpoint-label rails have no single plot to align in").with_sink_param("source_path", format!("charts.{}", placed.public_id).into())))
}

/// A rail takes the plot's side, so a legend slid to the center of its edge or floated over the plot has nowhere to go beside it.
pub fn rail_legend_error(placed: &Placed<'_>, series: bool) -> Result<Option<Diagnostic>, Diagnostic> {
    let leaves = &placed.legend()?.position.leaves;
    let reason = match (leaves.align == Engine::Value(LegendAlign::Center), leaves.overlay == Engine::Value(true)) {
        (true, _) => "small multiples and endpoint-label rails have no single plot to align in",
        (_, true) => "an endpoint-label rail leaves no plot for a floating legend to sit over",
        _ => return Ok(None),
    };
    Ok((series && placed.key_visible()?).then(|| diag::err_legend_align_unsupported(placed.public_id, reason).with_sink_param("source_path", format!("charts.{}", placed.public_id).into())))
}

pub fn unsupported(message: String) -> Diagnostic {
    Diagnostic::refused(message)
}

pub(crate) fn total_style<'a>(placed: &'a Placed<'a>) -> Result<&'a Style, Diagnostic> {
    placed.body()?.style.as_deref().ok_or_else(|| diag::err_internal("a normalized board carries its total style"))
}

/// A chart over no rows, in its frame and `derived`'s walked style
/// (`no_results::render`): the headline in the legend label font.
pub fn no_data(derived: DerivedChart, public_id: &str, run: &RunResult, title: Option<String>, subtitle: Option<String>) -> bound::Chart {
    let headline = derived.legend.base.label.element.font.clone();
    let empty = bound::Empty { filters: run.empty_filters_line(public_id) };
    bound::Chart { title, subtitle, frame: Some(derived.frame), family: Ok(bound::Family::Cartesian(bound::Cartesian::NoData { empty, headline })) }
}

/// What every cartesian family reads before its own steps: the board's total style, the tiers and
/// both axes' ladders over them, the two fields and their titles.
pub struct Prelude<'a> {
    pub style: &'a Style,
    pub fields: &'a CartesianChartFields,
    pub placed: &'a Placed<'a>,
    pub(crate) aliases: IndexMap<String, Alias>,
    /// The formats the query declares for the x column and the y column(s), the tooltips' column tier.
    pub x_declared: Option<AuthoredFormat>,
    y_declared: Option<AuthoredFormat>,
    pub tiers: StyleTiers<'a>,
    pub x_ladder: AxisLadder<'a>,
    pub y_ladder: AxisLadder<'a>,
    /// The continuous scale type each axis is authored on; a family refuses or draws it, so none
    /// ignores one (linear for an axis that is not a value axis, whose type is refused outright).
    pub x_scale: ValueScale,
    pub y_scale: ValueScale,
    pub x_field: &'a str,
    pub y_field: &'a str,
    /// Each axis's title: the authored `x_label:` / `y_label:` as written (its newlines read as
    /// spaces, a blank one stays blank), else the field's title. Tooltips and the series name read it too.
    pub x_title: String,
    pub y_title: String,
    /// What a hover names each axis's value by: a blank label only hides the axis title, so the hover reads the field's own title.
    pub x_hover: String,
    pub y_hover: String,
    /// Whether the chart authors a non-empty label for the axis, which shows an `auto` title.
    pub x_labeled: bool,
    pub y_labeled: bool,
}

impl<'a> Prelude<'a> {
    /// `fields`' chart as `placed`, its x axis carrying an `x_type` field and its y axis a `y_type` one.
    /// The refusal every family shares: an axis leaf no walk reads.
    pub fn of(fields: &'a CartesianChartFields, board: &Board, x_type: ChannelType, y_type: ChannelType, placed: &'a Placed<'a>) -> Result<Self, Diagnostic> {
        let y_field = match &fields.y {
            Some(Columns::One(y)) => y.as_str(),
            _ => return Err(diag::err_internal("a cartesian chart binds one `y:` column")),
        };
        let y_title = axis_title(y_field, fields.y_label.as_deref(), fields)?;
        let y_hover = axis_title(y_field, hover_label(fields.y_label.as_deref()), fields)?;
        Self::open(fields, board, x_type, y_type, y_field, (y_title, y_hover), placed)
    }

    /// A wide chart (`y: [a, b]`): its y is the fold's value field, titled `y_label:` when authored, else the
    /// measures' labels joined (`wide_measures_title`).
    #[allow(clippy::too_many_arguments)]
    pub fn wide(fields: &'a CartesianChartFields, board: &Board, x_type: ChannelType, y_type: ChannelType, measures: &[String], placed: &'a Placed<'a>) -> Result<Self, Diagnostic> {
        let measures_title = |label: Option<&str>| match label {
            Some(label) => Ok(display_text::collapse_title_newlines(label)),
            None => {
                let labels: HashMap<String, String> = fields.labels.field_labels.clone().into_iter().collect();
                display_text::wide_measures_title(measures, &labels).map_err(diag::err_internal)
            }
        };
        let y_title = measures_title(fields.y_label.as_deref())?;
        let y_hover = measures_title(hover_label(fields.y_label.as_deref()))?;
        Self::open(fields, board, x_type, y_type, crate::wide::WIDE_VALUE_FIELD, (y_title, y_hover), placed)
    }

    /// A chart that counts rows (a histogram) has no `y:` column: its y is the count, titled `y_label:`
    /// when that is non-empty, else `#`.
    pub fn counting(fields: &'a CartesianChartFields, board: &Board, x_type: ChannelType, placed: &'a Placed<'a>) -> Result<Self, Diagnostic> {
        let y_title = fields.y_label.as_deref().filter(|label| !label.is_empty()).map_or_else(|| COUNT_TITLE.to_string(), display_text::collapse_title_newlines);
        Self::open(fields, board, x_type, ChannelType::Quantitative, COUNT_TITLE, (y_title.clone(), y_title), placed)
    }

    /// Raised after the family's scale-type errors: a null domain end follows the data beside a number on the measure y of a
    /// line, area, bar or scatter, and beside a date on a time x of those families; any other open end refuses.
    pub fn reject_unfitted_open_domain(&self) -> Result<(), Diagnostic> {
        let chart_type = chart_type(self.placed.chart)?;
        let y_unfitted = matches!(chart_type, "heatmap" | "histogram");
        // A date beside an open end follows the data only on a time x of a family that draws one; any other pin (a number, or a date on
        // another axis) has no open end to fit.
        let x = &self.x_ladder;
        let time_x = x.is_temporal() && matches!(chart_type, "line" | "area" | "bar" | "scatter");
        let x_open = x.domain_open_end() && (x.open_end().is_some() || !time_x);
        let y = &self.y_ladder;
        let y_open = y.domain_open_end() && (y_unfitted || y.open_end().is_none());
        for (axis, open_end) in [("axis_x", x_open), ("axis_y", y_open)] {
            if open_end {
                return Err(diag::err_domain_open_end_unsupported(self.placed.public_id, axis, chart_type));
            }
        }
        Ok(())
    }

    /// A number the continuous arm leaves on a band: its x axis crowds its labels as a band's does and takes a quantitative axis's face.
    pub fn x_numbers_on_a_band(&mut self) -> Result<(), Diagnostic> {
        self.x_ladder = AxisLadder::styled(AxisName::X, (ChannelType::Nominal, ChannelType::Quantitative), &self.tiers, self.x_declared.as_ref().map(column_rung), false)?;
        Ok(())
    }

    /// The board's `style.formats` aliases, which a format naming one resolves against.
    pub fn formats<'c>(&'c self, context: &'c Context) -> Formats<'c> {
        Formats::new(&context.number_locale, Some(&self.aliases))
    }

    /// The base series' own name (legend entries, tooltips): the y column's title under layers, since `y_label:` titles the axis
    /// only; an unlayered chart's single series keeps naming itself by its axis title.
    pub fn y_name(&self, layered: bool) -> Result<String, Diagnostic> {
        match &self.fields.y {
            Some(Columns::One(_)) if layered => layered_y_name(self.fields, self.y_field),
            _ => Ok(self.y_title.clone()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn open(fields: &'a CartesianChartFields, board: &Board, x_type: ChannelType, y_type: ChannelType, y_field: &'a str, (y_title, y_hover): (String, String), placed: &'a Placed<'a>) -> Result<Self, Diagnostic> {
    let context = placed.context;
        let style = total_style(placed)?;
        let x_field = fields.x.as_ref().expect("`positional::bound` names a cartesian chart's `x:`").as_str();
        let tiers = StyleTiers::of(placed.chart, placed.own, &style.charts)?;
        let aliases = crate::formats::aliases(&style.formats);
        let formats = Formats::new(&context.number_locale, Some(&aliases));
        let y_names = fields.y.as_ref().map(|y| y.slot().names).unwrap_or_default();
        let x_declared = declared_axis_format(board, fields, &[x_field], x_type, formats)?;
        let y_declared = declared_axis_format(board, fields, &y_names, y_type, formats)?;
        let mut x_ladder = AxisLadder::new(AxisName::X, x_type, &tiers, x_declared.as_ref().map(column_rung), false)?;
        let mut y_ladder = AxisLadder::new(AxisName::Y, y_type, &tiers, y_declared.as_ref().map(column_rung), false)?;
        x_ladder.chart = placed.public_id.to_string();
        y_ladder.chart = placed.public_id.to_string();
        for ladder in [&x_ladder, &y_ladder] {
            if let Some((key, own)) = ladder.null_domain() {
                let at = if own { format!("charts.{}.style.{key}", placed.public_id) } else { format!("style.charts.{key}") };
                return Err(diag::err_validation_field(format!("{at}.scale.continuous"), "Value error, domain: null is not accepted here. Omit the key to leave the field unset."));
            }
        }
        // The measure axis is never temporal, so an authored step has no cadence to anchor (the merged `axis_y` check).
        if y_ladder.any_ticks_step() {
            return Err(diag::err_ticks_interval_measure_axis());
        }
        // Only the measure y axis of a line, area, bar or scatter closes a null domain end from the data.
        let chart_type = chart_type(placed.chart)?;
        // A histogram and a heatmap draw no reversed axis: the chart's own ask is refused, an inherited one is no ask of theirs.
        if matches!(chart_type, "heatmap" | "histogram") {
            for (ladder, key) in [(&x_ladder, "axis_x.scale.x_reverse"), (&y_ladder, "axis_y.scale.y_reverse")] {
                if ladder.own_reverse() {
                    return Err(diag::err_engine_refused(format!("{chart_type}: chart {:?} sets {key}, which is not supported", placed.public_id)).with_sink_param("raised", serde_json::json!(true)));
                }
            }
        }
        // Only a scatter bends an axis; a line, area, bar or histogram refuses it on its x whatever that resolved to. The y is each family's own call, after its y checks.
        if let Some(bent @ ("pow" | "sqrt" | "symlog")) = x_ladder.continuous_scale().filter(|_| chart_type != "scatter" && chart_type != "heatmap") {
            return Err(diag::err_scale_type_scatter_only(placed.public_id, chart_type, "axis_x", bent));
        }
        let x_title = axis_title(x_field, fields.x_label.as_deref(), fields)?;
        let x_hover = axis_title(x_field, hover_label(fields.x_label.as_deref()), fields)?;
        let x_scale = if x_type == ChannelType::Quantitative { x_ladder.value_scale()? } else { ValueScale::Linear };
        let y_scale = if y_type == ChannelType::Quantitative { y_ladder.value_scale()? } else { ValueScale::Linear };
        Ok(Self { style, fields, placed, aliases, x_declared, y_declared, tiers, x_ladder, y_ladder, x_scale, y_scale, x_field, y_field, x_title, y_title, x_hover, y_hover, x_labeled: is_labeled(&fields.x_label), y_labeled: is_labeled(&fields.y_label) })
    }

    /// A numeric x's tooltip format, voted by `values`: the x twin of [`Self::tooltip_format`], read from `axis_x` and x's declared
    /// format, so a y format never prints an x.
    pub fn x_tooltip_format(&self, context: &Context, register: Notation, values: &[f64]) -> Result<ResolvedFormat, Diagnostic> {
        self.hover_format(context, AxisName::X, self.x_declared.as_ref(), register, values)
    }

    /// A numeric x's hover header format, when the query declares one for its column: the chart's own `axis_x.labels.format` merges
    /// over it field by field, as the y tooltip's does; `None` leaves the header as the cell was written.
    pub fn x_header_format(&self, context: &Context, values: &[f64]) -> Result<Option<ResolvedFormat>, Diagnostic> {
        let Some(declared) = self.x_declared.as_ref().filter(|_| !values.is_empty()) else { return Ok(None) };
        let own = AxisLadder::own_axis_format(AxisName::X, &self.tiers);
        column_format(Kind::Number, Tiers { own: own.as_ref(), column: Some(declared), ..Tiers::default() }, self.formats(context), None, None, values).map(Some)
    }

    /// The tooltip's number format, voted by `values`: the board's tooltip format, unless the chart's own `axis_y.labels.format` or the
    /// query's declared format for the y column(s) is set; those two merge field by field.
    pub fn tooltip_format(&self, context: &Context, register: Notation, values: &[f64]) -> Result<ResolvedFormat, Diagnostic> {
        self.hover_format(context, AxisName::Y, self.y_declared.as_ref(), register, values)
    }

    fn hover_format(&self, context: &Context, name: AxisName, declared: Option<&AuthoredFormat>, register: Notation, values: &[f64]) -> Result<ResolvedFormat, Diagnostic> {
        let board = AuthoredFormat::named(self.style.charts.tooltip.format.as_str());
        let axis = AxisLadder::own_axis_format(name, &self.tiers);
        let tiers = if axis.is_some() || declared.is_some() { Tiers { own: axis.as_ref(), column: declared, ..Tiers::default() } } else { Tiers { own: Some(&board), ..Tiers::default() } };
        column_format(Kind::Number, tiers, self.formats(context), None, Some(register), values)
    }

    /// The format a legend keys the color column `field` in ([`column_key_format`]).
    pub fn key_format(&self, context: &Context, board: &Board, field: &str) -> Result<ResolvedFormat, Diagnostic> {
        column_key_format(board, crate::hoisted(self.fields.shared.base.query.as_ref())?, field, self.formats(context))
    }

    /// How the query says a numeric color column prints: its declared format, voted by the column's
    /// `values`, which a mark's value text wears. `None` where the query declares none.
    pub fn color_format(&self, context: &Context, board: &Board, field: &str, values: &[f64]) -> Result<Option<ResolvedFormat>, Diagnostic> {
        let Some(declared) = declared_axis_format(board, self.fields, &[field], ChannelType::Quantitative, self.formats(context))? else { return Ok(None) };
        column_format(Kind::Number, Tiers { column: Some(&declared), ..Tiers::default() }, self.formats(context), None, None, values).map(Some)
    }
}

/// The `type:` the engine names a cartesian chart by in its errors.
fn chart_type(chart: &Chart) -> Result<&'static str, Diagnostic> {
    Ok(match chart {
        Chart::Scatter(_) => "scatter",
        Chart::Bar(_) => "bar",
        Chart::Funnel(_) => "funnel",
        Chart::Histogram(_) => "histogram",
        Chart::Line(_) => "line",
        Chart::Area(_) => "area",
        Chart::Heatmap(_) => "heatmap",
        _ => return Err(diag::err_internal("the prelude binds a cartesian chart")),
    })
}

/// A numeric x whose authored `scale.continuous.domain` holds a text end: Vega reads the end as NaN, every mark stands at the range's
/// start and the axis draws no tick. The domain spans far more than any data, so each value's fraction of it is zero.
pub fn collapse_to_start(domain: &mut ValueDomain, what: &str) -> Result<(), Diagnostic> {
    const SPAN: f64 = 1e12;
    let start = domain.extent.lo();
    let invalid = bound::Invalid::within(what);
    let extent = Extent::new(start, start + SPAN).map_err(&invalid)?;
    domain.bounds = bound::Bounds { extent, reason: bound::BoundsReason::Authored };
    domain.ladder = Ladder::Fixed(bound::FixedLadder::new(Vec::new(), extent).map_err(&invalid)?);
    Ok(())
}

/// A declared format as the axis cascade's column rung.
fn column_rung(declared: &AuthoredFormat) -> Cow<'static, NumberTimeFormatSpec> {
    let name = declared.spec.clone().expect("a declared format is a named one");
    Cow::Owned(NumberTimeFormatSpec::Name(NumberTimeFormatName::try_from(name).expect("an axis column's declared format is no text name")))
}

fn is_labeled(label: &Option<String>) -> bool {
    label.as_deref().is_some_and(|label| !label.is_empty())
}

/// An axis title (`axis_title_text`): the authored `label` with its newlines read as spaces, else `field`'s title.
fn hover_label(label: Option<&str>) -> Option<&str> {
    label.filter(|label| !label.trim().is_empty())
}

/// The base series' own name under layers (`y_name(true)`) for a single `y:`: its column's title, `y_label:` titling the axis only.
pub fn layered_y_name(fields: &CartesianChartFields, y_field: &str) -> Result<String, Diagnostic> {
    axis_title(y_field, None, fields)
}

fn axis_title(field: &str, label: Option<&str>, fields: &CartesianChartFields) -> Result<String, Diagnostic> {
    match label {
        Some(label) => Ok(display_text::collapse_title_newlines(label)),
        None => {
            let labels: HashMap<String, String> = fields.labels.field_labels.clone().into_iter().collect();
            display_text::field_title(field, &labels).map_err(diag::err_internal)
        }
    }
}

/// The one series of a chart without `color:`: the measure `y_field`, painted the chart's single
/// fill, its label ink read against the canvas of `derived`.
pub fn single_series(placed: &Placed<'_>, y_field: &str, title: &str, derived: &DerivedChart) -> Result<Series, Diagnostic> {
    Ok(Series { gray: placed.single_series_gray()?, ..painted_series(y_field, title, derived, placed.single_series_fill()?, placed.ink())? })
}

/// [`single_series`] painted `fill`, the chart's single fill or the one a number `color:` gives its first datum.
pub fn painted_series(y_field: &str, title: &str, derived: &DerivedChart, fill: Rgba, board_ink: Option<&str>) -> Result<Series, Diagnostic> {
    let ink = color::label_ink(&hex(fill), &hex(derived.frame.canvas), board_ink).map_err(diag::err_internal)?;
    Ok(Series {
        key: SeriesKey::Measure(y_field.to_string()),
        display: title.to_string(),
        slot: 0,
        rung: None,
        paint: Paint::Solid(fill),
        ink: color::parse_css_color(&ink).map_err(diag::err_internal)?,
        authored: None,
        gray: false,
    })
}

/// `resolve_pattern` over a chart's `pattern:` column (`field`) and merged `style.pattern`, `color` being its authored `color:` channel and
/// `local_ink` the chart's own `style.pattern.color`, on the opaque `canvas` a `background` ground lies on.
pub fn plane_pattern(placed: &Placed<'_>, dataset: &Dataset, (field, color): (&str, Option<&str>), (style, local_ink): (&PatternStyle, Tri<&Color>), canvas: &str) -> Result<bound::PlanePattern, Diagnostic> {
    pattern_plane(placed, Some(dataset), (field, color, false), (style, local_ink), canvas)
}

/// [`plane_pattern`] over the series a theme binding `palettes.fill_category` patterns a chart by (`identity_series`): no `color:` hue, that role's palette.
///
/// `dataset` is the rows that hold `series`; a wide fold's measure label is no column of them, and names one text series per measure.
pub fn identity_pattern(placed: &Placed<'_>, dataset: Option<&Dataset>, series: &str, (style, local_ink): (&PatternStyle, Tri<&Color>), canvas: &str) -> Result<bound::PlanePattern, Diagnostic> {
    pattern_plane(placed, dataset, (series, None, true), (style, local_ink), canvas)
}

fn pattern_plane(placed: &Placed<'_>, dataset: Option<&Dataset>, (field, color, by_series): (&str, Option<&str>, bool), (style, local_ink): (&PatternStyle, Tri<&Color>), canvas: &str) -> Result<bound::PlanePattern, Diagnostic> {
    let scale = match dataset {
        Some(dataset) => crate::pattern::pattern_scale(crate::column_kind::field_kind(&dataset.schema, &dataset.rows, field)?, field)?,
        None => crate::pattern::PatternScale::Category,
    };
    let local_ink = match local_ink {
        Tri::Value(ink) => Some(ink.as_str()),
        Tri::Unset | Tri::Null => None,
    };
    let single_color = placed.pattern_ink()?;
    let input = crate::pattern::PatternInput { board_ink: placed.ink(), by_series, ..crate::pattern::PatternInput::of(field, color, style, local_ink, &single_color) };
    let resolved = crate::pattern::ResolvedPattern { pins: crate::pattern::pins(placed.style, field), ..crate::pattern::resolve(&input, scale, &crate::pattern::roles(placed.style))? };
    Ok(bound::PlanePattern { resolved, canvas: canvas.to_string(), rows: Vec::new() })
}

/// The pattern of a chart that authors no `pattern:` but whose `color:` column (`field`) the board pins in
/// `category_patterns`; `None` when it pins none.
pub fn pinned_pattern(placed: &Placed<'_>, field: &str, (style, _): (&PatternStyle, Tri<&Color>), canvas: &str) -> Result<Option<bound::PlanePattern>, Diagnostic> {
    let single_color = placed.pattern_ink()?;
    let input = crate::pattern::PatternInput { board_ink: placed.ink(), ..crate::pattern::PatternInput::of(field, Some(field), style, None, &single_color) };
    Ok(crate::pattern::pinned(&input, placed.style)?.map(|resolved| bound::PlanePattern { resolved, canvas: canvas.to_string(), rows: Vec::new() }))
}

/// A cell of a number column as a value; `None` for a null, or for text Python's `float()` does not
/// read (`coerce_numeric_cell`).
pub fn value(key: &Key) -> Result<Option<f64>, Diagnostic> {
    match key {
        Key::Null => Ok(None),
        Key::Text(text) => Ok(d3rs::py_str::py_float(text).filter(|value| value.is_finite())),
        Key::Int(i) => Ok(Some(*i as f64)),
        Key::Num { value, .. } => Ok(Some(*value)),
        // A date column in a number position reads its ISO text: `float()` fails, so the cell holds no number.
        Key::Date { .. } => Ok(None),
        other => Err(diag::err_internal(format!("a declared number column decoded to {other:?}"))),
    }
}

/// The engine's x-axis ERR gates (`x_errors::check`) over a `family` chart read as `p` over `dataset`, its
/// series column `color`. The axis leaves the gates read beyond the label format and the authored domain
/// (`labels.values`, `ticks.step` and `ticks.time_unit`) are the x ladder's own. The panel fields are the chart's `multiples:` columns: a calendar
/// grain keys its gap-fill buckets per panel.
pub fn check_x(placed: &Placed<'_>, p: &Prelude<'_>, family: &str, horizontal: bool, (color, group): (Option<&str>, Option<&str>), measures: &[String], dataset: &Dataset) -> Result<(), Diagnostic> {
    let context = placed.context;
    with_x_facts(placed, p, family, horizontal, (color, group), measures, |facts| crate::x_errors::check(context, facts, &dataset.schema, &dataset.rows))
}

/// `read` over the x-axis facts of a `family` chart as [`check_x`] states them.
pub fn with_x_facts<T>(placed: &Placed<'_>, p: &Prelude<'_>, family: &str, horizontal: bool, (color, group): (Option<&str>, Option<&str>), measures: &[String], read: impl FnOnce(&XFacts<'_>) -> Result<T, Diagnostic>) -> Result<T, Diagnostic> {
    let context = placed.context;
    let x_format = p.x_ladder.labels_format().map(|authored| resolve_format_parts(&authored, p.formats(context))).transpose()?;
    let y_format = p.y_ladder.labels_format().map(|authored| resolve_format_parts(&authored, p.formats(context))).transpose()?;
    let x_values = p.x_ladder.label_values();
    let panel_fields: Vec<&str> = p.fields.multiples.iter().flat_map(|multiples| [multiples.rows.as_deref(), multiples.columns.as_deref()]).flatten().collect();
    let facts = XFacts {
        id: placed.public_id,
        chart_type: family,
        x: p.x_field,
        y: Some(if measures.is_empty() { YField::One(p.y_field) } else { YField::Many(measures.iter().map(String::as_str).collect()) }),
        color,
        group,
        horizontal,
        axis_x: AxisGates { format: x_format.as_ref().map(|f| f.spec.as_str()), domain: p.x_ladder.domain_set(), values: x_values.as_deref(), step: p.x_ladder.ticks_step_set(), time_unit: p.x_ladder.tick_cadence().is_some() },
        law: crate::plot::time::law_axis(context, &p.x_ladder),
        axis_y: Some(AxisGates { format: y_format.as_ref().map(|f| f.spec.as_str()), domain: p.y_ladder.domain().is_some(), ..AxisGates::default() }),
        band_step: false,
        wide_measures: measures,
        panel_fields: &panel_fields,
    };
    read(&facts)
}

/// `axis_layer_format`: the format the chart's query declares for every column an axis plots, the axis cascade's column rung
/// (`declared_column_format`). A band axis prints its category as it is.
fn declared_axis_format(board: &Board, fields: &CartesianChartFields, names: &[&str], channel: ChannelType, formats: Formats<'_>) -> Result<Option<AuthoredFormat>, Diagnostic> {
    if channel == ChannelType::Nominal {
        return Ok(None);
    }
    crate::kpi::declared_column_format(board, crate::hoisted(fields.shared.base.query.as_ref())?, names, formats, channel == ChannelType::Temporal)
}

/// The axis's label format, resolved.
pub fn axis_format(ladder: &AxisLadder<'_>, formats: Formats<'_>) -> Result<ResolvedFormat, Diagnostic> {
    // `column_format("number", formats, winner)`, so an affix-only format takes the
    // board's `number` spec.
    match ladder.labels_format() {
        Some(authored) => column_format(Kind::Number, Tiers { own: Some(&authored), ..Tiers::default() }, formats, None, None, &[]),
        None => Ok(ResolvedFormat::default()),
    }
}

/// The format an annotation prints an x number in: the engine bakes no ladder for an x (`ticks.count` only reaches Vega), so its
/// `ladderless_tick_label` swaps a house SI spec for its sub-unit digit spec, which keeps every digit and adds no suffix
/// (`.3~s` prints 1234 as `1.23K`, `.3~r` as `1230`). An axis with a log scale, a `labels.expr` or a format that is not house SI
/// prints through its own format.
pub fn ladderless_x_format(ladder: &AxisLadder<'_>, log: bool, format: &ResolvedFormat, formats: Formats<'_>) -> Result<ResolvedFormat, Diagnostic> {
    if log || ladder.labels_expr().is_some() {
        return Ok(format.clone());
    }
    let mut resolved = if *format == ResolvedFormat::default() { column_format(Kind::Number, Tiers::default(), formats, None, None, &[])? } else { format.clone() };
    if resolved.is_house_si() {
        resolved.spec = d3rs::format::sub_unit_specs(&resolved.spec).map_err(diag::err_internal)?.0;
    }
    Ok(resolved)
}

/// An affixed `labels.format` on a text axis is rejected at resolve
/// (`ERR-FORMAT-AFFIX-NOMINAL-AXIS-UNSUPPORTED`), before any render-time gate.
pub fn check_text_axis_affix(ladder: &AxisLadder<'_>, formats: Formats<'_>, chart_id: &str, axis: &str) -> Result<(), Diagnostic> {
    if ladder.labels_format().is_some() && axis_format(ladder, formats)?.has_affix() {
        return Err(diag::err_format_affix_nominal_axis_unsupported(format!("charts.{chart_id}.style.{axis}.labels.format"), axis, "nominal"));
    }
    Ok(())
}

/// The engine's mirror errors for a chart whose y axis is mirrored (`mirrored`: by the author, the theme or the default of
/// panels in columns).
pub fn check_mirror(mirrored: bool, facts: crate::mirror::Facts<'_>) -> Result<(), Diagnostic> {
    if !mirrored {
        return Ok(());
    }
    crate::mirror::check(&facts)
}

/// Whether the axis prints a percent (`baseline.py`). Such an axis
/// draws the rule at 100% where its domain reaches it, and a scatter x on one anchors at zero.
pub fn is_percent(format: &ResolvedFormat) -> bool {
    format.spec.contains('%')
}

/// `labels.format`'s number spec on a bar's band axis, which lists the categories in its caption; a time format is not one.
pub fn band_format(context: &Context, p: &Prelude<'_>) -> Result<Option<String>, Diagnostic> {
    Ok(match (p.x_ladder.labels_format(), p.x_ladder.labels_expr()) {
        (Some(_), None) => Some(axis_format(&p.x_ladder, p.formats(context))?.spec).filter(|spec| !crate::formats::is_time_format(spec)),
        _ => None,
    })
}

/// Whether labels print as a hover page rests them: on one, and on every render under a theme with an x-ray, whose static
/// export is the hovered chart.
pub(crate) fn rests_as_hovered(charts: &board_model::style::charts::ChartsStyle, page_runtime: bool) -> bool {
    page_runtime || charts.hover_emphasis.details.visible
}

/// The x-ray, where the theme turns it on: hidden until hovered on a page that ships the hover runtime, else at rest.
pub(crate) fn xray(charts: &board_model::style::charts::ChartsStyle, page_runtime: bool) -> Option<Box<bound::Xray>> {
    let (style, hover) = (&charts.hover_emphasis.details, &charts.hover_emphasis);
    style.visible.then(|| Box::new(bound::Xray {
        grid: bound::Line { color: style.color.as_str().to_string(), width: style.grid.width, opacity: 1.0, dash: None },
        zero_width: style.grid.zero_width,
        overhang: style.overhang,
        lines: style.grid.count as usize,
        inset: style.labels.inset,
        face: crate::style::axis_parts::face(&style.labels.font),
        on_hover: page_runtime,
        ends_at_rest: false,
        drop: (hover.drop_line_color.as_str().to_string(), hover.drop_line_width, hover.drop_line_dash.clone()),
    }))
}

/// The one law the families call for the parts both axes draw, walked over the placing scope
/// (`ChartStyles.scope`); the title of an axis is `None` where the walked `title.visible` hides it or its text is blank, and
/// an `auto` title shows only where `p` says the chart authors the axis's label. `y_domain` is `None` for
/// a y axis with no value ladder (a point scale).
/// `y_mirrors`: the family draws the y axis's `mirror` ghost.
#[allow(clippy::too_many_arguments)]
pub fn axes(context: &Context,
    p: &Prelude<'_>,
    y_domain: Option<&ValueDomain>,
    scope: &Resolved<Style>,
    family: &str,
    x_is_ruler: bool,
    y_is_ruler: bool,
    y_auto_right: bool,
    y_mirrors: bool,
    merges_scales: bool,
    layers_share_axis: bool,
) -> Result<(AxisStyles, [Option<String>; 2]), Diagnostic> {
    let grid = p.y_ladder.grid_visible() == Some(true);
    // A point y scale bakes no ladder, so its floor is unknown and a drawn grid is taken to cap the plot.
    let caps = y_domain.map_or(grid, |domain| caps_bottom(domain, grid, merges_scales));
    let band_format = if family == "bar" { band_format(context, p)? } else { None };
    let mut x_style = p.x_ladder.parts(scope, family, x_is_ruler, y_auto_right, caps, p.x_labeled, band_format)?;
    let mut y_style = p.y_ladder.parts(scope, family, y_is_ruler, y_auto_right, false, p.y_labeled, None)?;
    let ink = base_axis_ink(family, p.fields.color.is_some(), matches!(p.fields.y, Some(Columns::Many(_))), layers_share_axis, || p.placed.single_series_ink())?;
    let canvas = hex(p.placed.derive()?.frame.canvas);
    let theme_grid = p.style.charts.axis_y.grid.color.as_ref().unwrap_or(&p.style.charts.axis.grid.color).as_str();
    bake_axis_color(&mut y_style, p.tiers.own.axis_y, &ink, (&canvas, theme_grid), p.placed.public_id, (p.placed.style, p.placed.ink()))?;
    if let Some(AxisMirror::Relabel(relabel)) = p.y_ladder.mirror().filter(|_| y_mirrors) {
        let format = crate::formats::authored_over(&[relabel.format.as_ref()])
            .map(|authored| column_format(Kind::Number, Tiers { own: Some(&authored), ..Tiers::default() }, p.formats(context), None, None, &[]))
            .transpose()?;
        let expr = match &relabel.expr {
            model_core::Tri::Value(src) => Some(src.clone()),
            model_core::Tri::Null | model_core::Tri::Unset => None,
        };
        y_style.mirror_relabel = Some(bound::MirrorRelabel { format, expr });
    }
    // The ghost sits on the edge opposite the primary; a label alignment authored for that edge's own side needs the ghost's
    // labels measured (`MirrorAxisFeature`, `unmeasurable_align`). A railed chart (`!y_auto_right`) is `check_mirror`'s error first;
    // a histogram or heatmap has no rail and passes `false` for its own reasons.
    if y_mirrors && y_style.mirror && matches!(p.fields.y, Some(Columns::One(_)) | None) && !layers_share_axis && (y_auto_right || matches!(family, "histogram" | "heatmap")) {
        unmeasurable_align(p, scope, family, &(y_is_ruler, y_auto_right), &y_style, y_domain.is_some())?;
    }
    // A line's y axis tears where the domain excludes zero; an area and a plain bar ignore the slot.
    // A scatter tears each value axis on request. Layout owns that law for the one plot; a faceted line's panels tear by the
    // composer's laws, not ported.
    if family != "scatter" {
        x_style.torn_baseline = None;
    }
    if !matches!(family, "line" | "bar" | "scatter") {
        y_style.torn_baseline = None;
    }
    // A blank title draws no text and reserves no band, however the walk shows it.
    for (style, title) in [(&mut x_style, &p.x_title), (&mut y_style, &p.y_title)] {
        if title.is_empty() {
            style.title = None;
        }
    }
    // The engine wraps a hidden title too and warns of one it cuts (`resolve_xy_titles`): the layout measures it.
    for (style, title) in [(&mut x_style, &p.x_title), (&mut y_style, &p.y_title)] {
        style.hidden_title_text = (style.title.is_none() && !title.is_empty()).then(|| title.clone());
    }
    let titles = [x_style.title.is_some().then(|| p.x_title.clone()), y_style.title.is_some().then(|| p.y_title.clone())];
    Ok((AxisStyles { x: x_style, y: vec![y_style], xray: None, bar_overhang: None }, titles))
}

/// Whether the axis's grid draws its threshold rules.
pub fn threshold_rules(ladder: &AxisLadder<'_>) -> Result<bool, Diagnostic> {
    let walked = ladder.grid_visible().zip(ladder.threshold_visible());
    let (grid, threshold) = walked.ok_or_else(|| diag::err_internal("the total axis slot ends every grid walk"))?;
    Ok(grid && threshold)
}

/// The axis's authored `ticks.count`. The engine's `nice_tick_values` answers any count below 2 with
/// the one rung at the domain's low end, so a count below 1 is carried as 0.
pub fn count(ladder: &AxisLadder<'_>) -> Result<Option<Count>, Diagnostic> {
    Ok(match ladder.ticks_count() {
        None => None,
        Some(Engine::Rule(_)) => Some(Count::Auto),
        Some(Engine::Value(n)) => Some(Count::N(usize::try_from(*n).unwrap_or(0))),
    })
}

pub fn hex(color: Rgba) -> String {
    color::rgb01_to_hex(color.0, color.1, color.2)
}

/// The dataset a cartesian chart reads.
pub fn dataset<'a>(id: &ChartId, chart: &CartesianChartFields, run: &'a RunResult) -> Result<&'a Dataset, Diagnostic> {
    // A chart that names no query holds no rows (`vega_lite.py` renders it over none).
    let Some(query) = crate::hoisted(chart.shared.base.query.as_ref())? else { return run.rows_of(None, id) };
    run.dataset(query, id)
}

/// How the engine labels a ladder (`decide_ruler`, else `decide_tick_label`).
enum Labeling {
    Ruler(d3rs::numeral_scale::RulerChoice),
    TickLabel(d3rs::numeral_scale::TickLabelChoice),
}

/// The labeling the engine bakes for a ladder, `None` where it bakes none.
fn tick_label_choice(format: &ResolvedFormat, labeling: &AxisLabeling, ticks: &[f64], drawn: &[f64], rulers: bool) -> Result<Option<Labeling>, Diagnostic> {
    // `bytes` and `duration` are natives with no d3 spec: a literal format, never an SI or fixed one.
    let parts = if d3rs::predefined_formats::PREDEFINED_NATIVE.contains(&format.spec.as_str()) {
        None
    } else {
        Some(d3rs::format::parse_parts(&format.spec).map_err(diag::err_internal)?)
    };
    let type_ = parts.as_ref().map(|parts| parts.type_);
    let repeat = format.repeat.map(|repeat| repeat.to_string());
    let inputs = d3rs::numeral_scale::LabelInputs {
        si_format: (type_ == Some('s') && !labeling.literal_forced_right).then_some(format.spec.as_str()),
        fixed_decimal_format: (format.is_house() && matches!(type_, Some('f' | '%')) && parts.as_ref().is_some_and(|parts| parts.symbol || parts.precision.is_some_and(|p| p > 0)))
            .then_some(format.spec.as_str()),
        format_is_house: format.is_house(),
        format_affixed: !format.prefix.is_empty() || !format.suffix.is_empty(),
        notation: format.notation.map(|notation| notation.as_str()),
        repeat: repeat.as_deref(),
        label_expr_authored: labeling.label_expr,
        column_forming: labeling.column_forming,
        reversed: labeling.reversed,
        start_anchored: labeling.start_anchored,
        tabular: labeling.tabular,
    };
    let ruler = if rulers {
        d3rs::numeral_scale::decide_ruler(&inputs, drawn).map_err(|e| match e {
            d3rs::numeral_scale::LabelError::ColumnNeedsTabularFont => diag::err_axis_column_requires_tabular_font(labeling.chart_id.as_str(), labeling.family.as_str()),
            d3rs::numeral_scale::LabelError::Other(message) => diag::err_internal(message),
        })?
    } else {
        None
    };
    let anchored_sign = || diag::err_format_sign_before_anchored_prefix(format!("charts.{}.style.{}.labels.format", labeling.chart_id, labeling.axis_key));
    let signs_before_prefix = !format.prefix.is_empty() && format.sign_placement == Some(crate::formats::SignPlacement::BeforePrefix);
    if let Some(ruler) = ruler {
        if signs_before_prefix && !ruler.prefix_repeats {
            return Err(anchored_sign());
        }
        return Ok(Some(Labeling::Ruler(ruler)));
    }
    let tick_label = d3rs::numeral_scale::decide_tick_label(&inputs, ticks, drawn).map_err(Diagnostic::refused)?;
    if signs_before_prefix && tick_label.as_ref().is_some_and(|choice| choice.anchor.is_some()) {
        return Err(anchored_sign());
    }
    Ok(tick_label.map(Labeling::TickLabel))
}

/// The prefix and digit spec a ladder that does not compact is labeled with (`decide_tick_label`): the precision its step needs, which a
/// host that prints a value the way the axis prints its ticks writes with.
pub fn tick_label_spec(format: &ResolvedFormat, labeling: &AxisLabeling, ticks: &[f64]) -> Result<Option<(String, String)>, Diagnostic> {
    Ok(match tick_label_choice(format, labeling, ticks, ticks, false)? {
        Some(Labeling::TickLabel(choice)) => Some((choice.prefix, choice.digit_spec)),
        _ => None,
    })
}

/// How `ladder`, an axis of chart `placed` drawn as a `family` chart, labels the rungs `format` prints
/// (`ruler`: a horizontal axis along a ruler; see [`axes`] for the other flags). `side` stands the axis on
/// an edge of its own, where it is not the one the ladder's tiers put it on.
#[allow(clippy::too_many_arguments)]
pub fn axis_labeling(ladder: &AxisLadder<'_>, placed: &Placed<'_>, family: &str, ruler: bool, y_auto_right: bool, format: &ResolvedFormat, column_forming: bool, side: Option<bound::Side>) -> Result<AxisLabeling, Diagnostic> {
    ladder.labeling(placed.scope, placed.public_id, family, ruler, y_auto_right, format, column_forming, side)
}

/// Whether the format's affix anchors on one rung.
fn anchors_affix(format: &ResolvedFormat) -> bool {
    format.repeat == Some(Repeat::Anchor) && (!format.prefix.is_empty() || !format.suffix.is_empty())
}

/// The axis over `domain` printing through `format`, and whether the engine composes its labels
/// (`ValueAxis::composed`): a baked ladder (`baked`: a fixed or authored one) with a tick label or an
/// anchored affix, a log ladder with an anchored affix, any other with no ladder baked (Vega ticks
/// it) with an anchored affix or a house SI format.
pub fn value_axis(domain: ValueDomain, format: ResolvedFormat, labeling: AxisLabeling, baked: bool) -> Result<ValueAxis, Diagnostic> {
    let rungs = |rungs: &[bound::Rung]| rungs.iter().map(|rung| rung.value).collect::<Vec<_>>();
    let ticks = match &domain.ladder {
        Ladder::Fixed(ladder) if baked => Some(rungs(ladder.rungs())),
        Ladder::Authored(authored) => Some(rungs(authored)),
        _ => None,
    };
    let composed = labeling.label_expr
        || anchors_affix(&format)
        || match (&ticks, &domain.ladder) {
            (Some(ticks), _) => tick_label_choice(&format, &labeling, ticks, ticks, true)?.is_some(),
            (None, Ladder::Log { .. }) => false,
            (None, _) => format.is_house_si(),
        };
    let printer = match (ticks, &domain.ladder) {
        (Some(whole), Ladder::Authored(_)) => bound::RungPrinter::Baked { drawn: domain::authored_drawn(&domain, &whole), whole },
        (Some(whole), _) => bound::RungPrinter::Baked { drawn: whole.clone(), whole },
        (None, Ladder::Log { .. }) => bound::RungPrinter::Log(Box::new(format.clone())),
        (None, _) => bound::RungPrinter::Unbaked,
    };
    Ok(ValueAxis { domain, format, composed, estimate: None, labeling, ordinal: false, printer })
}

/// The format an annotation's `{{ value | format }}` prints in: the y axis' own, with the spec its baked ladder's step needs
/// where the axis carries a `tick_label`. An axis with no baked ladder, a ruler or no
/// tick label prints through its format as it is.
pub fn annotation_format(axis: &ValueAxis) -> Result<ResolvedFormat, Diagnostic> {
    let rungs = |rungs: &[bound::Rung]| rungs.iter().map(|rung| rung.value).collect::<Vec<_>>();
    let ticks = match &axis.domain.ladder {
        Ladder::Fixed(ladder) => rungs(ladder.rungs()),
        Ladder::Authored(authored) => rungs(authored),
        _ => return Ok(axis.format.clone()),
    };
    match tick_label_choice(&axis.format, &axis.labeling, &ticks, &ticks, true)? {
        Some(Labeling::TickLabel(choice)) => {
            let mut format = axis.format.clone();
            format.spec = if choice.prefix.is_empty() { choice.digit_spec } else { d3rs::format::with_symbol(&choice.digit_spec, &choice.prefix) };
            Ok(format)
        }
        _ => Ok(axis.format.clone()),
    }
}

/// The magnitude (`10^exponent`) of the ruler the ladder `ticks` takes under `labeling`, `None` when it takes none.
pub fn ruler_exponent(format: &ResolvedFormat, labeling: &AxisLabeling, ticks: &[f64]) -> Result<Option<i32>, Diagnostic> {
    Ok(match tick_label_choice(format, labeling, ticks, ticks, true)? {
        Some(Labeling::Ruler(choice)) => Some(choice.exponent),
        _ => None,
    })
}

/// Whether the ladder `ticks` takes a magnitude ruler under `labeling`.
pub fn takes_ruler(format: &ResolvedFormat, labeling: &AxisLabeling, ticks: &[f64]) -> Result<bool, Diagnostic> {
    Ok(matches!(tick_label_choice(format, labeling, ticks, ticks, true)?, Some(Labeling::Ruler(_))))
}

/// A fixed ladder's rung text (a column of labels when `column_forming`)
/// (`build_resolved_axis`, painted by `format_y_label`): a ladder that compacts takes a magnitude
/// ruler, a house format whose ladder does not
/// takes the precision its step needs (`decide_tick_label`) with its currency symbol on the anchor
/// rung, any other format prints each rung as written, zero bare, and an anchored affix
/// (`repeat: anchor`) wears the anchor rung alone. A ruler column returns before the mixed-depth
/// check: the engine bakes a `decimal_pad_table` for it. A
/// non-ruler column of mixed decimal depths bakes a pad table, which layout measures ([`Pad::precision`]).
pub fn rung_text(context: &Context, format: &ResolvedFormat, labeling: &AxisLabeling, ticks: &[f64], drawn: &[f64]) -> Result<Vec<Spelling>, Diagnostic> {
    rung_text_decided(context, format, labeling, (ticks, drawn), ticks, drawn)
}

/// [`rung_text`] of `ticks`, labeled as the ladder `decided_over` is (its ruler, or its tick label's precision).
fn rung_text_decided(context: &Context, format: &ResolvedFormat, labeling: &AxisLabeling, decided_over: (&[f64], &[f64]), ticks: &[f64], drawn: &[f64]) -> Result<Vec<Spelling>, Diagnostic> {
    let decided = tick_label_choice(format, labeling, decided_over.0, decided_over.1, true)?;
    // The engine bakes the pad table where the ladder's own digits (no affix) reach more than one depth.
    let pad_precision = match &decided {
        Some(Labeling::TickLabel(choice)) if choice.pad_decimals => crate::formats::locale::mixed_fraction_depths(&context.number_locale, &choice.digit_spec, ticks).map_err(diag::err_internal)?.then_some(choice.precision).flatten(),
        _ => None,
    };
    let spellings = spell(context, format, decided, ticks, drawn, labeling)?;
    Ok(match pad_precision {
        Some(precision) => spellings
            .into_iter()
            .map(|spelling| {
                let at = d3rs::numeral_pad::digits_end(&spelling.text, &format.suffix);
                Spelling { pad: Some(Pad { at, precision, reserve: None }), ..spelling }
            })
            .collect(),
        None => spellings,
    })
}

/// `ticks` printed under the labeling `decided` chose, which the engine decides once over the axis' whole ladder.
/// `drawn` is the ladder the ticks sit in (an anchored affix wears its anchor rung).
#[allow(clippy::too_many_arguments)]
fn spell(context: &Context, format: &ResolvedFormat, decided: Option<Labeling>, ticks: &[f64], drawn: &[f64], labeling: &AxisLabeling) -> Result<Vec<Spelling>, Diagnostic> {
    let locale = &context.number_locale;
    let choice = match decided {
        None => return Ok(affix_text(format, locale, ticks, drawn, !labeling.label_expr, (labeling.column_forming, labeling.reversed))?.into_iter().map(Spelling::plain).collect()),
        Some(Labeling::Ruler(choice)) => {
            let ruler = RulerConfig::from_choice(&choice, labeling.reversed);
            let word = crate::formats::suffix_at_register(&context.number_locale, ruler.exponent, ruler.register().map_err(diag::err_internal)?).map_err(diag::err_internal)?;
            let painted = ticks
                .iter()
                .map(|tick| {
                    ruler.paint(&context.number_locale, *tick, drawn, Some(format)).map_err(diag::err_internal)
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            // Only a column stands on a decimal mark; a horizontal ruler's numbers sit side by side.
            let deepest = painted.iter().map(|(text, at, _)| d3rs::numeral_pad::fractional_digit_count(&text[..*at], &context.number_locale.locale.decimal)).max();
            let precision = deepest.filter(|_| labeling.column_forming).unwrap_or(0);
            return Ok(painted
                .into_iter()
                .map(|(text, at, reserves)| {
                    let reserve = reserves.then(|| word.clone());
                    let pad = (precision > 0 || reserve.is_some()).then_some(Pad { at, precision, reserve });
                    Spelling { text, pad }
                })
                .collect());
        }
        Some(Labeling::TickLabel(choice)) => choice,
    };
    spell_tick_label(context, format, &choice, ticks, drawn)
}

/// `ticks` printed as a layer's own axis prints them, labeled as its ladder `rungs` is: it takes no ruler, so it wears the tick
/// label its format decides, else the affix as written ([`LayerPrinter::Base`]). No house tick label trims a layer's own format:
/// every rung prints through it, a house SI zero wearing the affix too.
pub fn layer_text(context: &Context, how: LayerPrinter, format: &ResolvedFormat, labeling: &AxisLabeling, rungs: &[f64], ticks: &[f64]) -> Result<Vec<String>, Diagnostic> {
    let locale = &context.number_locale;
    let edge = (labeling.column_forming, labeling.reversed);
    match how {
        LayerPrinter::Own if format.is_house_si() => ticks.iter().map(|tick| format.paint_house(locale, *tick)).collect(),
        LayerPrinter::Own => affix_text(format, locale, ticks, ticks, false, edge),
        LayerPrinter::BaseSpec => ticks.iter().map(|tick| d3_format(locale, &format.spec, *tick).map_err(diag::err_internal)).collect(),
        LayerPrinter::Base => match tick_label_choice(format, labeling, rungs, rungs, false)? {
            None => affix_text(format, locale, ticks, ticks, false, edge),
            Some(Labeling::TickLabel(choice)) => Ok(spell_tick_label(context, format, &choice, ticks, ticks)?.into_iter().map(|spelling| spelling.text).collect()),
            Some(Labeling::Ruler(_)) => Err(diag::err_internal("a ruler was decided with rulers off")),
        },
    }
}

/// `values` as `axis` prints them beside its ladder `rungs`, the values being the labels drawn (so a once-only affix lands among them):
/// the one speller of the hover scale and of the ends an axis description names.
pub fn axis_text(context: &Context, axis: &ValueAxis, rungs: &[f64], values: &[f64]) -> Result<Vec<String>, Diagnostic> {
    let ValueAxis { format, labeling, domain, .. } = axis;
    let locale = &context.number_locale;
    let over = |ladder: &[f64], drawn: &[f64]| Ok(rung_text_decided(context, format, labeling, (ladder, drawn), values, values)?.into_iter().map(|spelling| spelling.text).collect());
    match (&domain.ladder, &axis.printer) {
        (Ladder::Counted(_), _) => values.iter().map(|&value| format.paint_counted(locale, rungs, value, labeling)).collect(),
        (_, bound::RungPrinter::Layer(how)) => layer_text(context, *how, format, labeling, rungs, values),
        (_, bound::RungPrinter::Log(printed)) => values.iter().map(|&value| printed.paint_tick(locale, value)).collect(),
        (Ladder::Authored(_), bound::RungPrinter::Baked { whole, drawn }) => over(whole, drawn),
        (_, bound::RungPrinter::Baked { whole, drawn }) if rungs.len() < 2 => over(whole, drawn),
        (_, bound::RungPrinter::Baked { .. }) => over(rungs, rungs),
        (_, bound::RungPrinter::Unbaked) if format.is_house_si() || format.is_house_fixed_money() => over(rungs, rungs),
        (_, bound::RungPrinter::Unbaked) => {
            let format = format.at_set_places(labeling, rungs)?;
            let worn = d3rs::numeral_scale::Anchor::of(labeling.column_forming, labeling.reversed).rung(values);
            values.iter().map(|&value| format.paint_unbaked_rung(locale, value, Some(worn))).collect()
        }
    }
}

/// `ticks` as a mirror's own `format` relabels them beside the ladder `rungs`: one decision over a baked ladder's every rung (a
/// preset such as `number` writes `2,000`, not the compact `2k` a rung painted alone gets), each rung alone over Vega's own ticks or where
/// the format would take a ruler. A mirror forms no column of its own (every nonzero rung wears an affix) and reads no `labels.expr` of the
/// primary's.
pub fn relabel_text(context: &Context, domain: &ValueDomain, labeling: &AxisLabeling, format: &ResolvedFormat, rungs: &[f64], ticks: &[f64]) -> Result<Vec<String>, Diagnostic> {
    let ghost = AxisLabeling { column_forming: false, label_expr: false, ..labeling.clone() };
    if matches!(domain.ladder, Ladder::Fixed(_) | Ladder::Authored(_)) && !takes_ruler(format, &ghost, rungs)? {
        return Ok(rung_text_decided(context, format, &ghost, (rungs, rungs), ticks, ticks)?.into_iter().map(|spelling| spelling.text).collect());
    }
    ticks.iter().map(|tick| format.paint_tick(&context.number_locale, *tick)).collect()
}

fn spell_tick_label(context: &Context, format: &ResolvedFormat, choice: &d3rs::numeral_scale::TickLabelChoice, ticks: &[f64], drawn: &[f64]) -> Result<Vec<Spelling>, Diagnostic> {
    let locale = &context.number_locale;
    let affixed = !format.prefix.is_empty() || !format.suffix.is_empty();
    let anchor_spec = if choice.prefix.is_empty() { choice.digit_spec.clone() } else { d3rs::format::with_symbol(&choice.digit_spec, &choice.prefix) };
    let anchored = choice.anchor.is_some();
    let worn = choice.anchor.map(|anchor| anchor.rung(drawn));
    let texts = ticks
        .iter()
        .map(|tick| {
            let on_anchor = *tick != 0.0 && worn.is_none_or(|rung| rung == Some(*tick));
            match (affixed, on_anchor) {
                (true, true) => format.paint_anchored(locale, &anchor_spec, *tick, anchored),
                (true, false) => format.bare_digits(locale, &choice.digit_spec, *tick),
                (false, true) if !choice.prefix.is_empty() => d3_format(&context.number_locale, &anchor_spec, *tick).map(|text| if anchored { sign_on_digits(&text) } else { text }).map_err(diag::err_internal),
                (false, _) => d3_format(&context.number_locale, &choice.digit_spec, *tick).map_err(diag::err_internal),
            }
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    Ok(texts.into_iter().map(Spelling::plain).collect())
}

/// The rungs of a ladder no tick label decides (`affix_tick_label`): an anchored affix
/// (`repeat: anchor`) wears the anchor rung alone, any other prints each rung as written (a house SI rung under 1 in its
/// plain sibling where `sub_unit_guarded`).
pub fn affix_text(format: &ResolvedFormat, locale: &NumberLocale, ticks: &[f64], drawn: &[f64], sub_unit_guarded: bool, (vertical, reversed): (bool, bool)) -> Result<Vec<String>, Diagnostic> {
    if !anchors_affix(format) {
        // A ladderless house SI tick under 1 never reaches the milli register (`sub_unit_guarded_format`, baked with the
        // tick label, which an authored `labels.expr` forgoes: `sub_unit_guarded`); any other path keeps `paint_tick`.
        return ticks.iter().map(|tick| if sub_unit_guarded && *tick != 0.0 && tick.abs() < 1.0 && format.is_house_si() { format.paint_house(locale, *tick) } else { format.paint_tick(locale, *tick) }).collect();
    }
    let anchor = d3rs::numeral_scale::Anchor::of(vertical, reversed).rung(drawn);
    ticks
        .iter()
        .map(|tick| {
            if anchor == Some(*tick) {
                format.paint_anchored(locale, &format.spec, *tick, true)
            } else {
                format.bare_digits(locale, &format.spec, *tick)
            }
        })
        .collect()
}

/// A domain built over an infallible rung printer: the domain laws take one, so the printer's first
/// refusal waits here and wins over the domain's result.
fn printed(
    print: impl Fn(&[f64], &[f64]) -> Result<Vec<Spelling>, Diagnostic>,
    domain: impl FnOnce(domain::RungText) -> Result<Option<ValueDomain>, bound::Invalid>,
    what: &str,
) -> Result<ValueDomain, Diagnostic> {
    let refused = RefCell::new(None);
    let text = |ticks: &[f64], drawn: &[f64]| match print(ticks, drawn) {
        Ok(texts) => texts,
        Err(diagnostic) => {
            refused.borrow_mut().get_or_insert(diagnostic);
            vec![Spelling::default(); ticks.len()]
        }
    };
    let domain = domain(&text);
    if let Some(diagnostic) = refused.into_inner() {
        return Err(diagnostic);
    }
    domain
        .map_err(|invalid| diag::err_internal(format!("cartesian {what} is invalid: {invalid:?}")))?
        .ok_or_else(|| diag::err_internal(format!("cartesian {what} has no value to span")))
}

/// The linear domain of `values` on `axis`, its ladder's rungs printed by [`rung_text`].
pub fn linear_domain(
    context: &Context,
    axis: &domain::Axis,
    values: &[f64],
    format: &ResolvedFormat,
    labeling: &AxisLabeling,
    what: &str,
) -> Result<ValueDomain, Diagnostic> {
    printed(|ticks, drawn| rung_text(context, format, labeling, ticks, drawn), |text| domain::scale_for(axis, Spread::Values(values), text), what)
}

/// `axis` with a one-sided domain closed over the `values` drawn against it; an independent scale refuses it (one shared closed domain
/// would contradict per-panel scales), and no value leaves the axis to fit as if it had no domain.
pub fn close_open_domain(ladder: &AxisLadder<'_>, axis: domain::Axis, values: &[f64]) -> Result<domain::Axis, Diagnostic> {
    let Some(open) = ladder.open_end() else { return Ok(axis) };
    if axis.independent {
        return Err(diag::err_domain_open_end_independent_scale(ladder.chart.as_str()));
    }
    let anchored = matches!(axis.zero, Zero::Anchored | Zero::Pinned(true));
    let values: Vec<f64> = values.iter().chain(&axis.include).copied().collect();
    let closed = domain::close_open_ends(&ladder.chart, open, &values, (anchored, axis.scale.is_log(), axis.headroom, axis.percent))?;
    Ok(domain::Axis { domain: closed, ..axis })
}

/// What a vertical cartesian measure axis authors and its format implies: headroom, count, the authored
/// domain and the step floor of the format.
fn linear_axis<'a>(ladder: &AxisLadder<'a>, zero: Zero, format: &ResolvedFormat, mark: domain::Mark, nice: Option<bool>) -> Result<domain::Axis, Diagnostic> {
    Ok(domain::Axis {
        scale: ValueScale::Linear,
        zero,
        headroom: ladder.headroom().unwrap_or(0.0),
        percent: is_percent(format),
        count: count(ladder)?,
        values: ladder.values()?,
        domain: ladder.domain(),
        include: ladder.include().to_vec(),
        min_step: d3rs::numeral_scale::tick_min_step_for_format(&format.spec),
        independent: false,
        nice,
        authored_nice: ladder.nice(),
        floor: None,
        empty_base: false,
        mark,
    })
}

/// `anchor` printed as the y axis prints one of its own rungs, the rail label's leading value: the axis' labeling is
/// decided over its whole ladder (`format_y_label` over the baked tick label), never over the sole value, whose own
/// magnitude would compact it (`3,000` is `3k` to a ladder of one rung). The value is then painted as the sole tick
/// (index 0 of 1), so an anchored affix such as a currency symbol always shows.
pub fn rail_text(context: &Context, axis: &ValueAxis, anchor: f64) -> Result<String, Diagnostic> {
    // Under a house SI axis format the value reads as a label beside a mark: the format's own digits and the narrative letter, not the ladder's digits.
    if axis.format.is_house_si() {
        let narrative = ResolvedFormat { notation: None, register: Some(Notation::Narrative), ..axis.format.clone() };
        return crate::value_labels::format_mark_label(context, Some(&narrative), anchor, true).map_err(diag::err_internal);
    }
    let domain = &axis.domain;
    // A ladder layout picks by the plot's height is not known here: its ends stand for it.
    let rungs: Vec<f64> = match &domain.ladder {
        Ladder::Authored(rungs) => rungs.iter().map(|rung| rung.value).collect(),
        Ladder::Fixed(fixed) => fixed.rungs().iter().map(|rung| rung.value).collect(),
        // A log axis bakes no ladder or tick label: a value prints through the format alone.
        Ladder::Log { .. } => vec![anchor],
        _ => vec![domain.bounds.extent.lo(), domain.bounds.extent.hi()],
    };
    let decided = tick_label_choice(&axis.format, &axis.labeling, &rungs, &rungs, true)?;
    let [value] = &spell(context, &axis.format, decided, &[anchor], &[anchor], &AxisLabeling { label_expr: true, column_forming: false, ..axis.labeling.clone() })?[..] else {
        return Err(diag::err_internal("one rung prints as one text"));
    };
    // A magnitude ruler names its word on the value itself (`3M`), where an axis carries it on its anchor rung alone.
    Ok(match &value.pad {
        Some(Pad { reserve: Some(word), .. }) => format!("{}{word}", value.text),
        _ => value.text.clone(),
    })
}

/// A normalized pile's axis format: a share axis whatever the author wrote (`pin_normalize_axis_format`). The pile's hover
/// keeps the raw value's.
pub fn share_format() -> ResolvedFormat {
    ResolvedFormat { spec: ".0%".into(), raw: Some(".0%".into()), ..ResolvedFormat::default() }
}

/// The rail label of `series` anchored at `anchor`: its ink is the dark companion of the series' paint, readable on the chart's canvas.
pub fn rail_end(index: usize, series: &Series, anchor: f64, value: String, canvas: Rgba, board_ink: Option<&str>) -> Result<bound::RailEnd, Diagnostic> {
    let paint = series.paint.rgba();
    let ink = color::label_ink(&hex(paint), &hex(canvas), board_ink).map_err(diag::err_internal)?;
    Ok(bound::RailEnd { series: index, anchor, alone: value.clone(), value, ink: color::parse_css_color(&ink).map_err(diag::err_internal)? })
}

/// The measure axis of `stack`. `beyond` are the values besides its piles that the domain holds (a group's layers). A bar's `zero` or `center` pile's ladder tops out flush with its tallest pile
/// (the baked `stacked_domain_max`; a centered stack shares it, its columns float inside
/// `[0, tallest]`), no annotation anchor joining the domain (a stacked domain has no such term), its floor the stack's own (`Stack::floor`: a zero
/// stack's most negative pile, 0 for a center one); a `normalize` pile's is the bar's unit extent on quartile rungs.
///
/// An area (`mark` is [`domain::Mark::Plotted`]) with a `zero` or `center` pile bakes its top as the tallest column total under the
/// headroom (`stacked_domain_max`), rail or not, with the ladder's rungs past it undrawn: the marks and ticks stand on that exact
/// top, and the domain announces it as is (recorded `area_identity_wide`: "0 to 116"). No pile rounds its end: a layered rail
/// and a bar's pile under a `rail` end on the same unrounded top (clause 17). A `normalize` pile is `[0, 1]` under a
/// `rail` and its authored pair without one, and bakes no ladder at all.
#[allow(clippy::too_many_arguments)]
pub fn stacked_axis(context: &Context,
    ladder: &AxisLadder<'_>,
    (stack, beyond): (&Stack, &[f64]),
    format: ResolvedFormat,
    mark: domain::Mark,
    zero: Zero,
    (rail, layered, unbaked): (bool, bool, bool),
    labeling: AxisLabeling,
) -> Result<ValueAxis, Diagnostic> {
    let area = mark == domain::Mark::Plotted;
    // A zero or center area stack's top is its tallest column total plus the headroom (`stacked_domain_max`), rail or not, and pins `nice: false` beside a baked headroom bound.
    let pinned_bar = !area && matches!(zero, Zero::Pinned(true));
    let pinned_negative_area = area && matches!(zero, Zero::Pinned(true)) && stack.floor() < 0.0;
    let axis = linear_axis(
        ladder,
        if pinned_bar || pinned_negative_area { zero } else { Zero::Anchored },
        &format,
        mark,
        ladder.nice(),
    )?;
    let axis = close_open_domain(ladder, axis, &[stack.floor(), stack.tallest()])?;
    // A layered normalize area keeps an authored tick count, where an unlayered one ticks by its plot's size.
    let counted = if layered { count(ladder)?.and_then(Count::authored) } else { None };
    let stacked = printed(
        |ticks, drawn| rung_text(context, &format, &labeling, ticks, drawn),
        |text| match (stack.mode(), area) {
            (StackMode::Normalize, true) => domain::scale_for(&axis, Spread::NormalizedArea { authored: ladder.domain().filter(|_| !rail), counted }, text),
            (StackMode::Normalize, false) => domain::scale_for(&axis, Spread::NormalizedBar, text),
            _ => domain::scale_for(
                &axis,
                Spread::Stacked { values: stack.drawn(), floor: stack.floor(), annotations: beyond, panel_max: Some(stack.tallest()), flush_top: true },
                text,
            )
            // An area's baked top is a headroom pin like a line's: the rungs past it draw no label and size no gutter.
            .map(|domain| domain.map(|domain| match domain.max.filter(|_| area && domain.bounds.reason == bound::BoundsReason::Stacked) {
                Some(pin) => ValueDomain { max: Some(bound::Pin { reason: bound::PinReason::Headroom, ..pin }), bounds: if stack.floor() == 0.0 { bound::Bounds { reason: bound::BoundsReason::Pinned, ..domain.bounds } } else { domain.bounds }, ..domain },
                None => domain,
            })),
        },
        "y domain",
    )?;
    // The engine pins the floor to the baked ladder's lowest rung, which rounds below a negative pile (`nice(-300..2000)` is
    // `[-1000, 2000]`).
    let stacked = match stacked.min.filter(|pin| pinned_bar && pin.value < stack.floor()) {
        Some(pin) => ValueDomain { bounds: bound::Bounds { extent: Extent::new(pin.value, stacked.bounds.extent.hi()).map_err(bound::Invalid::within("a plotted chart"))?, ..stacked.bounds }, ..stacked },
        None => stacked,
    };
    // A legend view's shown rows refit the pile's axis with no baked ladder: layout picks over the settled
    // domain.
    let stacked = match (unbaked, count(ladder)?) {
        (true, Some(count)) => ValueDomain { ladder: Ladder::BySize { min_step: d3rs::numeral_scale::tick_min_step_for_format(&format.spec), count: count.authored() }, ..stacked },
        _ => stacked,
    };
    let mut axis = value_axis(stacked, format, labeling, true)?;
    // A stack decides an authored ladder's labels over its every rung, those past the top included.
    if let bound::RungPrinter::Baked { whole, drawn } = &mut axis.printer {
        drawn.clone_from(whole);
    }
    Ok(axis)
}

/// The measure axis of a bar torn at `torn.break_value`: the domain ends exactly at the break, never niced past it, and
/// its low end is zero or the resolved floor; the rungs are `torn_outlier::ticks` (`bar.py`: `bar_domain_*`,
/// `torn_ticks`). A pile's `stack` spans the same domain. An endpoint `rail` re-nices the domain past the break
/// (`niced_rail_domain`), which the engine draws.
#[allow(clippy::too_many_arguments)]
pub fn torn_axis(context: &Context, ladder: &AxisLadder<'_>, torn: &crate::torn_outlier::Plan, (stack, rail): (Option<&Stack>, bool), format: ResolvedFormat, mark: domain::Mark, values: &[f64], labeling: AxisLabeling) -> Result<ValueAxis, Diagnostic> {
    let low = torn.domain_min.map_or(0.0, |floor| floor.min(0.0));
    let min_step = d3rs::numeral_scale::tick_min_step_for_format(&format.spec);
    let count = count(ladder)?;
    let ticks = crate::torn_outlier::ticks(None, count.map(Count::target), min_step, torn.break_value, torn.domain_min, stack.is_some());
    let axis = domain::Axis { domain: Some((low, torn.break_value)), values: Some(ticks.clone()), nice: Some(rail), ..linear_axis(ladder, Zero::Anchored, &format, mark, None)? };
    let spread = match stack {
        Some(stack) => Spread::Stacked { values: stack.drawn(), floor: stack.floor(), annotations: &[], panel_max: Some(stack.tallest()), flush_top: false },
        None => Spread::Values(values),
    };
    // An `auto` torn axis picks its step by the length from its floor to the break, as every value axis does, over the
    // multiples of each step from the floor to just under the break: a rung on the break would name the tear.
    let by_length = count == Some(Count::Auto) && !rail;
    let domain = printed(
        |ticks, drawn| rung_text(context, &format, &labeling, ticks, drawn),
        |text| {
            let Some(domain) = domain::scale_for(&axis, spread, text)? else { return Ok(None) };
            if !by_length {
                return Ok(Some(domain));
            }
            let kept = |multiples: Vec<f64>| multiples.into_iter().filter(|value| *value >= low && *value < torn.break_value).collect::<Vec<_>>();
            let extent = Extent::new(low, torn.break_value)?;
            let steps = domain::step_ladders((low, torn.break_value), &axis, |multiples| domain::fixed_to(kept(multiples), (None, None), (None, None), Some(extent), text))?;
            Ok(Some(ValueDomain { ladder: bound::Ladder::Fixed(domain::fixed_to(kept(ticks.clone()), (None, None), (None, None), Some(extent), text)?.with_steps(steps)), ..domain }))
        },
        "y domain",
    )?;
    value_axis(domain, format, labeling, true)
}

/// What an axis authors of a log domain beyond its bounds: `scale.nice`, the rungs of `scale.values`, and the `scale.padding`
/// with the plot length it is pixels of.
pub struct LogLaw {
    pub nice: Option<bool>,
    pub rungs: Option<Vec<f64>>,
    pub pad: Option<(f64, f64)>,
}

/// The domain of a log axis over `values` (all positive: [`domain::require_positive`]) between `authored` bounds, else the data niced out (`pad` px of a plot
/// length first), its rungs
/// printed prints a log tick, each through the axis format (`format_y_label` with no
/// ruler or tick label, which a log axis bakes none of).
#[allow(clippy::too_many_arguments)]
pub fn log_domain(
    context: &Context,
    base: f64,
    count: usize,
    authored: Option<(f64, f64)>,
    LogLaw { nice, rungs, pad }: LogLaw,
    values: &[f64],
    format: &ResolvedFormat,
    what: &str,
) -> Result<ValueDomain, Diagnostic> {
    let locale = &context.number_locale;
    printed(
        |ticks, _| ticks.iter().map(|tick| format.paint_tick(locale, *tick).map(Spelling::plain)).collect(),
        |text| {
            let shape = domain::LogShape { nice, rungs: rungs.as_deref(), pad };
            domain::log(base, count, values, authored, shape, text)
        },
        what,
    )
}

/// The zero verdict of an axis on `scale`: a log axis has no zero to anchor or cross, and so no rule at it.
pub fn zero_on(scale: ValueScale, verdict: Zero) -> Zero {
    if scale.is_log() {
        Zero::Free
    } else {
        verdict
    }
}

/// The ticks Vega draws on a log measure axis that carries no `ticks.count`: d3's own default of 10.
pub const LOG_TICK_COUNT: usize = 10;

/// Refuses a bent value axis scale (pow, sqrt, symlog): the engine's compile error off a scatter, whose callers do
/// not ask, since a line, bar or histogram would draw linear marks under an axis description naming the type. A log
/// scale is the caller's: a line draws it, a bar's is `refuse_log`'s and a histogram's its own error. `axis` is the
/// bare axis letter (`x` or `y`); the diagnostic names it as `axis_{axis}`.
pub fn refuse_scale(chart_id: &str, scale: ValueScale, family: &str, axis: &str) -> Result<(), Diagnostic> {
    match scale {
        ValueScale::Linear => Ok(()),
        scale if scale.is_log() => Ok(()),
        bent => Err(diag::err_scale_type_scatter_only(chart_id, family, format!("axis_{axis}"), bent.name())),
    }
}

/// The measure axis over `values`, baked bakes a cartesian measure axis:
/// headroom, count and the step floor of its format. `mark` is what draws it, which decides when
/// the scale rounds unless `nice` forces it. `labeling` says how its ladder is labeled.
#[allow(clippy::too_many_arguments)]
pub fn measure_axis(context: &crate::context::Context,
    ladder: &AxisLadder<'_>,
    zero: Zero,
    values: &[f64],
    format: ResolvedFormat,
    mark: domain::Mark,
    nice: Option<bool>,
    labeling: AxisLabeling,
) -> Result<ValueAxis, Diagnostic> {
    measured(context, ladder, linear_axis(ladder, zero, &format, mark, nice)?, values, format, labeling)
}

/// [`measure_axis`] of an anchored axis whose floor fits `floor`, the lowest end of the bars' own rows, where the zero that
/// anchors the ladder comes from a layer or an annotation (`bar.py`: `bar_zero` feeds the ladder, the renderer fits a ranged
/// bar's floor to the base's rows).
#[allow(clippy::too_many_arguments)]
pub fn floored_measure_axis(context: &crate::context::Context,
    ladder: &AxisLadder<'_>,
    zero: Zero,
    (values, floor): (&[f64], f64),
    format: ResolvedFormat,
    mark: domain::Mark,
    nice: Option<bool>,
    labeling: AxisLabeling,
) -> Result<ValueAxis, Diagnostic> {
    measured(context, ladder, domain::Axis { floor: Some(floor), ..linear_axis(ladder, zero, &format, mark, nice)? }, values, format, labeling)
}

/// The measure axis of one panel that owns its scale (`multiples.scale: independent`): over its own `values`, with no
/// baked ladder, headroom or floor, its rungs picked by layout from the plot's height. Its gutter is sized over
/// `all`, the chart's whole extent: the engine estimates the labels once over every row, not per panel. `nice` is
/// `Some(true)` where layers share the panel's scale, which then rounds like any shared scale. A horizontal bar's panels
/// tick at an authored `ticks.count`, where every other axis ticks by its length.
#[allow(clippy::too_many_arguments)]
pub fn independent_measure_axis(context: &crate::context::Context, ladder: &AxisLadder<'_>, zero: Zero, (values, all): (&[f64], Extent), format: ResolvedFormat, mark: domain::Mark, (nice, counted): (Option<bool>, bool), labeling: AxisLabeling) -> Result<ValueAxis, Diagnostic> {
    let axis = domain::Axis { independent: true, ..linear_axis(ladder, zero, &format, mark, nice)? };
    let count = axis.count.filter(|_| counted).and_then(domain::Count::authored);
    let mut measured = measured(context, ladder, axis, values, format, labeling)?;
    if let (Some(count), Ladder::BySize { count: at, .. }) = (count, &mut measured.domain.ladder) {
        *at = Some(count);
    }
    measured.estimate = Some(Box::new(GutterEstimate { rows: all, format: None, unbaked: nice.is_some(), log_base: None, measured: false }));
    Ok(measured)
}

/// [`measure_axis`] of a held legend view over its shown `values`: a ladder of fewer than two rungs has no ruler of its own to decide
/// (`shared_scale_for_ladder`), so it keeps the one the `whole` chart's ladder baked.
#[allow(clippy::too_many_arguments)]
pub fn held_measure_axis(context: &Context, ladder: &AxisLadder<'_>, zero: Zero, (values, whole): (&[f64], &[f64]), format: ResolvedFormat, mark: domain::Mark, nice: Option<bool>, labeling: AxisLabeling) -> Result<ValueAxis, Diagnostic> {
    let axis = close_open_domain(ladder, linear_axis(ladder, zero, &format, mark, nice)?, whole)?;
    let baked = match linear_domain(context, &axis, whole, &format, &labeling, "y domain")?.ladder {
        Ladder::Fixed(fixed) => fixed.rungs().iter().map(|rung| rung.value).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    let text = |ticks: &[f64], drawn: &[f64]| {
        if ticks.len() < 2 && !baked.is_empty() { rung_text_decided(context, &format, &labeling, (&baked, &baked), ticks, drawn) } else { rung_text(context, &format, &labeling, ticks, drawn) }
    };
    let domain = printed(text, |text| domain::scale_for(&axis, Spread::Values(values), text), "y domain")?;
    let axis = value_axis(domain, format, labeling, true)?;
    let short = matches!(&axis.printer, bound::RungPrinter::Baked { whole, .. } if whole.len() < 2);
    Ok(if short && !baked.is_empty() { ValueAxis { printer: bound::RungPrinter::Baked { drawn: baked.clone(), whole: baked }, ..axis } } else { axis })
}

fn measured(context: &crate::context::Context, ladder: &AxisLadder<'_>, axis: domain::Axis, values: &[f64], format: ResolvedFormat, labeling: AxisLabeling) -> Result<ValueAxis, Diagnostic> {
    let axis = close_open_domain(ladder, axis, values)?;
    let domain = linear_domain(context, &axis, values, &format, &labeling, "y domain")?;
    value_axis(domain, format, labeling, true)
}

/// [`measure_axis`] of a scale a layer re-nices: the engine measured the right gutter over resolve's exact bounds
/// (`exact_nice`, the nice setting before the layers), then re-niced the shared scale (`nice`).
#[allow(clippy::too_many_arguments)]
pub fn layered_measure_axis(context: &crate::context::Context,
    ladder: &AxisLadder<'_>,
    zero: Zero,
    values: &[f64],
    format: ResolvedFormat,
    mark: domain::Mark,
    (nice, exact_nice, empty_base): (Option<bool>, Option<bool>, bool),
    labeling: AxisLabeling,
) -> Result<ValueAxis, Diagnostic> {
    let over = |nice| Ok::<_, Diagnostic>(domain::Axis { empty_base, ..linear_axis(ladder, zero, &format, mark, nice)? });
    let mut axis = measured(context, ladder, over(nice)?, values, format.clone(), labeling.clone())?;
    let exact = measured(context, ladder, over(exact_nice)?, values, format.clone(), labeling)?;
    // An authored ladder is baked whole, so the engine measures its gutter over every rung whatever the bounds:
    // the re-nice moves no rung in or out.
    if !matches!(axis.domain.ladder, Ladder::Authored(_)) {
        axis.domain.gutter = axis.domain.gutter_of(&exact.domain)?;
    }
    Ok(axis)
}

/// Whether the rule at zero draws: the grid's threshold rules do, and zero is in the domain,
/// whether the zero verdict anchors it there or the data crosses it.
pub fn zero_rule(ladder: &AxisLadder<'_>, zero: Zero, values: &[f64]) -> Result<bool, Diagnostic> {
    let in_domain = matches!(zero, Zero::Anchored | Zero::Pinned(true)) || spans_zero(values);
    Ok(threshold_rules(ladder)? && in_domain)
}

/// Whether the 100% rule draws on a value axis of `domain` (`baseline.py`): the axis prints
/// a percent, the grid's threshold rules draw, and the domain the axis renders reaches 1. A log axis
/// draws it too. Only an authored `zero: true` is baked on a value axis (no inferred one is baked).
pub fn unity_rule(ladder: &AxisLadder<'_>, percent: bool, domain: &ValueDomain) -> Result<bool, Diagnostic> {
    if !(percent && threshold_rules(ladder)? && reaches_unity(domain, domain.zero == Zero::Pinned(true))) {
        return Ok(false);
    }
    Ok(true)
}

/// Whether the domain rendered on `domain`'s axis holds 1 (`effective_measure_domain`): the authored pair; else the baked edges (headroom applied, never the nice
/// ladder), each falling back to the data's own extent. `zero_baked` is whether resolve baked
/// `scale.continuous.zero: true` onto the axis, which stretches that extent to zero (below 1, so only
/// the top can fall short): a zero the family merely draws by default is not one, so a bar or line
/// anchored at zero by inference reads its own lowest value as the domain's floor.
pub fn reaches_unity(domain: &ValueDomain, zero_baked: bool) -> bool {
    let authored = domain.authored.map(|authored| (authored.extent.lo(), authored.extent.hi()));
    let pins = (domain.min.map(|pin| pin.value), domain.max.map(|pin| pin.value));
    let data = Some((domain.extent.lo(), domain.extent.hi()));
    crate::plot::domain::effective_domain(authored, pins, zero_baked, data).is_some_and(|(lo, hi)| lo <= 1.0 && 1.0 <= hi)
}

/// Whether the data reaches zero from both sides or touches it.
pub fn spans_zero(values: &[f64]) -> bool {
    let lo = values.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    lo <= 0.0 && 0.0 <= hi
}

/// The series of a `color:` field: one per value, and the series each row belongs to.
#[derive(Debug, Clone)]
pub struct ColorSeries {
    pub series: Vec<Series>,
    /// The index into `series` of each row `color_series` was asked for, in that order.
    pub of_row: Vec<usize>,
}

impl ColorSeries {
    /// The series `held` names first, then the rest, each run in `listed`'s order: the plotted series lead, so a grouped bar's columns
    /// are the plotted series' alone.
    pub fn plotted_first(self, listed: &[String], held: &[String]) -> Self {
        let mut order: Vec<usize> = (0..self.series.len()).collect();
        order.sort_by_key(|&index| {
            let name = &self.series[index].display;
            (!held.contains(name), listed.iter().position(|option| option == name))
        });
        let mut moved = vec![0; order.len()];
        for (to, &from) in order.iter().enumerate() {
            moved[from] = to;
        }
        let mut series: Vec<Option<Series>> = self.series.into_iter().map(Some).collect();
        Self { series: order.iter().map(|&from| series[from].take().expect("each series moves once")).collect(), of_row: self.of_row.into_iter().map(|index| moved[index]).collect() }
    }

    /// The legend naming every series, in series order, under `title`.
    pub fn legend(&self, title: Option<String>) -> Legend {
        let entries = self.series.iter().enumerate().map(|(series, s)| LegendEntry { series, label: s.display.clone() });
        Legend { folds: false, title, entries: entries.collect(), sections: Vec::new(), top_down: Vec::new(), circles: Vec::new(), toggle: None, stamps_series: false }
    }

    /// What a click on an entry of `legend` sets, for the chart `chart_id`, keyed by the entries' labels. A
    /// click hides series only where the theme shows a hover emphasis (`recede`: the canvas and contrast an entry the
    /// view hides recedes by), since nothing else shows an entry hidden (`LegendView::of`); a single series has nothing
    /// to narrow to. `held` is what the board's view leaves shown.
    pub fn toggle(&self, chart_id: impl std::fmt::Display, recede: Option<(String, f64)>, held: Option<Vec<String>>, legend: &Legend) -> Option<Toggle> {
        let recede = recede.filter(|_| self.series.len() >= 2)?;
        let mut domain: Vec<String> = Vec::new();
        for &index in &self.of_row {
            let name = &self.series[index].display;
            if !domain.contains(name) {
                domain.push(name.clone());
            }
        }
        Some(Toggle { param: format!("{LEGEND_VIEW_PREFIX}{chart_id}"), domain, keys: legend.entries.iter().map(|entry| entry.label.clone()).collect(), held, recede, declared: None })
    }
}

/// Whether the board's color plan seats `field`'s scale: the hover then ranks the series, and the legend
/// no longer stamps its labels with them.
pub fn ranked(field: &str, scales: &[CategoryColorScale], palette: &[String]) -> bool {
    scale_for(scales, field, palette).is_some()
}

/// The series of the categorical `color:` field `field`, whose cell in each row is `keys`: a number, a date or a boolean
/// names its category by its text (a null date names the empty one). The series
/// run in `domain`'s order, the values of the field sorted sorts a color domain
/// (`color_domain_of`) unless the chart paints them in another (a stack's baseline-first), and each paints what
/// [`series_colors`] gives it over `palette`, the palette of the scope that draws the chart: the
/// plan's seat for its value, or its position when the board binds no scale for the field. `rows` are the dataset rows
/// that draw a mark: the domain and each series' place read only them. `canvas` is what the label ink reads against.
#[allow(clippy::too_many_arguments)]
pub fn color_series(
    field: &str,
    dataset: &Dataset,
    domain: Vec<String>,
    keys: &[Key],
    rows: &[usize],
    scales: &[CategoryColorScale],
    palette: (&[String], &[usize]),
    canvas: Rgba,
    board_ink: Option<&str>,
) -> Result<ColorSeries, Diagnostic> {
    let (palette, gray) = palette;
    let texts = rows
        .iter()
        .map(|&row| match &keys[row] {
            Key::Text(text) => text.clone(),
            Key::Null | Key::Bool(_) | Key::Int(_) | Key::Num { .. } | Key::Date { .. } => crate::rows::row_str(&dataset.rows[row], field),
        })
        .collect::<Vec<_>>();
    let scale = scale_for(scales, field, palette);
    let fills = series_colors(&domain, palette, scale)?;
    let series = domain
        .iter()
        .zip(&fills)
        .enumerate()
        .map(|(position, (value, literal))| {
            let (slot, rung) = match scale {
                Some(scale) => (slot_for(scale, value, palette.len()).map_err(diag::err_internal)?, scale.rung(value).map_err(diag::err_internal)?),
                None => (position, None),
            };
            let fill = color::parse_css_color(literal).map_err(diag::err_internal)?;
            let ink = color::label_ink(&hex(fill), &hex(canvas), board_ink).map_err(diag::err_internal)?;
            Ok(Series {
                key: SeriesKey::Value(Key::Text(value.clone())),
                display: value.clone(),
                slot,
                rung,
                paint: Paint::Solid(fill),
                ink: color::parse_css_color(&ink).map_err(diag::err_internal)?,
                authored: Some(literal.clone()),
                // A pinned literal paints its pin, gray only where that pin is a light-ink chrome stop; any other value its slot.
                gray: match scale.filter(|scale| scale.overrides.contains_key(value)) {
                    Some(scale) => scale.gray.contains(value),
                    None => gray.contains(&(slot % palette.len())),
                },
            })
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let of_row = texts.into_iter().map(|text| domain.iter().position(|value| *value == text).expect("the domain holds every row's value")).collect();
    Ok(ColorSeries { series, of_row })
}

/// One series per `(value, text)` of a continuous `color:`, in the order given, each painted by `scale` and named
/// by its text. `canvas` is what the label ink reads against.
pub fn continuous_series(values: &[(f64, String)], scale: &ContinuousColor, canvas: Rgba, board_ink: Option<&str>) -> Result<Vec<Series>, Diagnostic> {
    values
        .iter()
        .map(|(value, text)| {
            let css = scale.fill(*value);
            let paint = color::parse_css_color(&css).map_err(diag::err_internal)?;
            let ink = color::label_ink(&hex(paint), &hex(canvas), board_ink).map_err(diag::err_internal)?;
            Ok(Series { key: SeriesKey::Value(Key::Num { value: *value, text: text.clone() }), display: text.clone(), slot: 0, rung: None, paint: Paint::Verbatim { rgba: paint, css }, ink: color::parse_css_color(&ink).map_err(diag::err_internal)?, authored: None, gray: false })
        })
        .collect()
}

/// A row's color value and the text its hover prints for it.
pub type RowColor = (f64, String);

/// The finite number each row's `color:` holds where the column is a continuous scale, `None` where it names
/// categories: the engine colors a mark on the `blues` ramp over the drawn rows' extent under one color bar
/// (`use_numeric_color`), and a row whose color is null or not finite draws no mark. A date column, a column a board
/// scale binds (`palette` seats it) and one an authored gradient paints (`gradient`) read as categories.
pub fn numeric_color(field: &str, dataset: &Dataset, keys: &[Key], scales: &[CategoryColorScale], palette: &[String], gradient: bool) -> Result<Option<Vec<Option<RowColor>>>, Diagnostic> {
    match field_channel(&dataset.schema, &dataset.rows, field, Role::Free)? {
        ChannelType::Nominal | ChannelType::Temporal => return Ok(None),
        ChannelType::Quantitative if ranked(field, scales, palette) || gradient => return Ok(None),
        ChannelType::Quantitative => {}
    }
    row_colors(keys).map(Some)
}

/// The finite number each row's `color:` holds under an authored `style.color.gradient`, which paints the channel as a continuous
/// scale whatever its type: a text column is the engine's `ERR-CHART-MEASURE-IS-TEXT`.
pub fn gradient_color(field: &str, dataset: &Dataset, keys: &[Key]) -> Result<Vec<Option<RowColor>>, Diagnostic> {
    field_channel(&dataset.schema, &dataset.rows, field, Role::Measure)?;
    row_colors(keys)
}

fn row_colors(keys: &[Key]) -> Result<Vec<Option<RowColor>>, Diagnostic> {
    keys.iter()
        .map(|key| match key {
            Key::Null => Ok(None),
            Key::Int(value) => Ok(Some((*value as f64, value.to_string()))),
            Key::Num { value, text } => Ok(Some((*value, text.clone())).filter(|(value, _)| value.is_finite())),
            other => Err(diag::err_internal(format!("a number color read the cell {other:?}"))),
        })
        .collect()
}

/// A category cannot be painted or named for a row that has none (`validate_color_series`): the engine raises
/// `ERR-COLOR-NULL-SERIES` over the rows as queried, whatever the chart draws of them.
pub fn reject_null_color(chart_type: &str, public_id: &str, rows: &[serde_json::Map<String, serde_json::Value>], field: &str) -> Result<(), Diagnostic> {
    let null_rows = rows.iter().filter(|row| row.get(field).is_none_or(serde_json::Value::is_null)).count();
    // The engine reads a boolean column as a number, which raises nothing and draws the null row as a series of its own.
    let boolean = rows.iter().any(|row| row.get(field).is_some_and(serde_json::Value::is_boolean));
    if null_rows > 0 && !boolean {
        return Err(diag::err_color_null_series(chart_type, public_id, null_rows, field).with_sink_param("source_path", format!("charts.{public_id}").into()));
    }
    Ok(())
}

/// A continuous `color:` as series: one per entry of `values`, in the order given, each painted by `scale`, and the series
/// each of `row_values` (the colors of the rows that draw a mark) belongs to.
pub fn continuous_colors(values: &[RowColor], row_values: &[&RowColor], scale: &ContinuousColor, canvas: Rgba, board_ink: Option<&str>) -> Result<ColorSeries, Diagnostic> {
    let series = continuous_series(values, scale, canvas, board_ink)?;
    let at: HashMap<&str, usize> = values.iter().enumerate().map(|(at, (_, text))| (text.as_str(), at)).collect();
    let of_row = row_values.iter().map(|(_, text)| at.get(text.as_str()).copied().ok_or_else(|| diag::err_internal(format!("a number color read {text:?} outside its series")))).collect::<Result<_, _>>()?;
    Ok(ColorSeries { series, of_row })
}

/// A continuous scale's color bar, `None` when the legend is hidden: Vega's gradient legend on the placement the walked leaves
/// decide, titled by the field unless the title is hidden. Authored `legend.values` label the bar in place of the scale's ticks.
pub fn gradient_key(drawn: bool, top_strip: bool, scale: ContinuousColor, derived: &DerivedChart, title: String, format: Option<ResolvedFormat>) -> Result<Option<GradientKey>, Diagnostic> {
    if !drawn {
        return Ok(None);
    }
    let legend = &derived.legend;
    let forced_top = top_strip && crate::legend_position::placed_edge(&legend.position.edge).is_none_or(|edge| edge == LegendEdge::Top);
    let placement = decide(&legend.position.edge, &legend.position.leaves, forced_top, false);
    // A top strip a family forces is one row whatever direction was authored.
    let base = if forced_top { LegendStyleBase { direction: Engine::Rule(Auto::Auto), ..legend.base.clone() } } else { legend.base.clone() };
    let title = (!hides_title(&base, placement.edge, runs_vertical(&base, placement.edge)) && !title.is_empty()).then_some(title);
    Ok(Some(GradientKey { scale, ends: authored_ends(&base), title, base, plain: false, placement, format, tick: derived.key_tick.clone() }))
}

/// A hollow point's ring width: an `auto` width draws no outline.
pub(crate) fn ring_width(width: &Engine<f64, Auto>) -> f64 {
    match width {
        Engine::Value(width) => *width,
        Engine::Rule(_) => 0.0,
    }
}

/// A hollow point's interior: the fill verbatim, which normalize settled into a color
/// (`theme.background` into the canvas).
pub(crate) fn point_interior(fill: &str) -> Result<String, Diagnostic> {
    color::parse_css_color(fill).map_err(|e| diag::err_internal(format!("a point fill is a color: {e}")))?;
    Ok(fill.to_string())
}

/// `ERR-MIRROR-UNMEASURABLE-ALIGN` (`cartesian_errors.rs::unmeasurable_align`): a `labels.align` authored for the ghost's own edge
/// grows its labels back over the plot, which needs them measured. An `expr`-painted, case-folded or unformatted axis cannot be, nor
/// can one with neither a baked ladder nor a measure field to estimate from (a histogram's count axis).
fn unmeasurable_align(p: &Prelude<'_>, scope: &Resolved<Style>, family: &str, (y_is_ruler, y_auto_right): &(bool, bool), y_style: &bound::AxisStyle, baked_format: bool) -> Result<(), Diagnostic> {
    use board_model::style::{axis::TextAlign, font::LetterCase};
    let Some(labels) = &y_style.labels else { return Ok(()) };
    let opposite = if y_style.side == bound::Side::Right { TextAlign::Left } else { TextAlign::Right };
    if !matches!(&labels.align, Engine::Value(align) if *align == opposite) {
        return Ok(());
    }
    let relabel = y_style.mirror_relabel.as_ref();
    let cased = {
        let cased = p.y_ladder.parts(scope, family, *y_is_ruler, *y_auto_right, false, p.y_labeled, None)?;
        cased.labels.is_some_and(|labels| matches!(labels.case, LetterCase::Upper | LetterCase::Lower))
    };
    // A heatmap's y is its nominal band axis: no numeric value to estimate from.
    // A histogram's right count axis bakes its ladder, so the engine measures it; its left one has none (`tick_values` of `cartesian_errors.rs`).
    let counted_right = family == "histogram" && y_style.side == bound::Side::Right;
    let has_source = counted_right || p.y_ladder.values()?.is_some_and(|values| !values.is_empty()) || (family != "heatmap" && matches!(p.fields.y, Some(Columns::One(_))));
    let measurable = if relabel.is_some_and(|relabel| relabel.expr.is_some()) {
        false
    } else if relabel.is_some_and(|relabel| relabel.format.is_some()) {
        has_source
    } else {
        // The engine also needs the resolved `labels.format` (`is_some_and(!null)`), which a value axis bakes and a categorical y, whose
        // point scale bakes no ladder, does not.
        has_source && labels.expr.is_none() && !cased && (baked_format || counted_right)
    };
    if measurable {
        return Ok(());
    }
    let side = if opposite == TextAlign::Left { "left" } else { "right" };
    Err(diag::err_mirror_unmeasurable_align(p.placed.public_id, side, side))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plot::domain::Axis;

    fn domain_of(zero: Zero, headroom: f64, authored: Option<(f64, f64)>, values: &[f64]) -> ValueDomain {
        let axis = Axis {
            scale: ValueScale::Linear,
            zero,
            headroom,
            percent: true,
            count: Some(Count::Auto),
            values: None,
            domain: authored,
            include: Vec::new(),
            min_step: None,
            independent: false,
            nice: None,
            authored_nice: None,
            floor: None,
            empty_base: false,
            mark: domain::Mark::Plotted,
        };
        domain::scale_for(&axis, Spread::Values(values), &|ticks, _| vec![Spelling::default(); ticks.len()]).unwrap().unwrap()
    }

    /// Only the baked top counts, never the nice ladder: headroom stops at 100% for a ratio axis whose
    /// data is all within it, so the top reaches 1 there and falls short of it below.
    #[test]
    fn the_unity_rule_reads_the_baked_top_and_never_the_ladder() {
        assert!(reaches_unity(&domain_of(Zero::Free, 0.08, None, &[0.4, 0.97]), false));
        assert!(!reaches_unity(&domain_of(Zero::Free, 0.08, None, &[0.2, 0.6]), false));
    }

    /// A floor above 1 keeps the rule off however far the axis is drawn below it, unless resolve baked
    /// `zero: true`, which stretches the floor to zero.
    #[test]
    fn the_unity_rule_stands_down_for_data_clear_of_1_unless_zero_is_baked() {
        let data = domain_of(Zero::Anchored, 0.08, None, &[1.1, 6.0]);
        assert!(!reaches_unity(&data, false));
        assert!(reaches_unity(&data, true));
        assert!(!reaches_unity(&domain_of(Zero::Free, 0.08, None, &[3.0, 6.0]), false));
    }

    /// An authored domain decides alone, whatever the data.
    #[test]
    fn an_authored_domain_decides_the_unity_rule_alone() {
        assert!(reaches_unity(&domain_of(Zero::Free, 0.0, Some((0.0, 1.2)), &[0.3, 0.5]), false));
        assert!(!reaches_unity(&domain_of(Zero::Free, 0.0, Some((0.0, 0.9)), &[0.3, 2.0]), false));
        assert!(reaches_unity(&domain_of(Zero::Free, 0.0, Some((1.2, 0.0)), &[0.3, 0.5]), false));
    }

    fn close(pin: (f64, bool), values: &[f64], shape: (bool, bool, f64, bool)) -> Result<Option<(f64, f64)>, Diagnostic> {
        domain::close_open_ends("c", pin, values, shape)
    }

    /// The pinned end stays exact; the open one is the fit the axis would have without a domain.
    #[test]
    fn an_open_end_closes_to_the_fit_and_the_pinned_end_stays_exact() {
        let (low, high) = (0.97, 0.995);
        let reach = 0.05 * (high - low);
        assert_eq!(close((1.0, true), &[low, high], (false, false, 0.05, false)).unwrap(), Some((low - reach, 1.0)));
        assert_eq!(close((0.9, false), &[low, high], (false, false, 0.05, false)).unwrap(), Some((0.9, high + reach)));
        assert_eq!(close((0.0, false), &[10.0, 20.0], (true, false, 0.1, false)).unwrap(), Some((0.0, 20.0 * 1.1)), "anchored: the top takes multiplicative headroom");
        assert_eq!(close((100.0, true), &[-10.0, 20.0], (true, false, 0.1, false)).unwrap(), Some((-10.0 * 1.1, 100.0)), "anchored: the floor under zero takes it too");
        assert_eq!(close((1.0, false), &[10.0, 1000.0], (false, true, 0.1, false)).unwrap(), Some((1.0, 1000.0)), "log: the data extreme, no headroom");
        assert_eq!(close((0.0, false), &[0.2, 0.9], (false, false, 0.2, true)).unwrap(), Some((0.0, 1.0)), "a share stops at 100%");
    }

    #[test]
    fn no_value_leaves_nothing_to_fit_an_open_end_to() {
        assert_eq!(close((1.0, false), &[], (false, false, 0.05, false)).unwrap(), None);
    }

    /// A fit that does not clear the pinned end would leave an empty or reversed domain.
    #[test]
    fn a_fit_that_does_not_clear_the_pinned_end_is_the_inverted_error() {
        let above = close((30.0, false), &[10.0, 20.0], (true, false, 0.1, false)).unwrap_err();
        assert_eq!(above.code, "ERR-DOMAIN-OPEN-END-INVERTED");
        assert_eq!((&above.params["chart_id"], &above.params["pinned_end"], &above.params["direction"]), (&serde_json::json!("c"), &serde_json::json!("lower"), &serde_json::json!("above")));
        let below = close((5.0, true), &[10.0, 20.0], (false, false, 0.0, false)).unwrap_err();
        assert_eq!(below.code, "ERR-DOMAIN-OPEN-END-INVERTED");
        assert_eq!((&below.params["pinned_end"], &below.params["direction"]), (&serde_json::json!("upper"), &serde_json::json!("below")));
    }
}
