//! Histogram: one bar per bin of a quantitative x, as tall as the rows that land in it. Production's
//! laws composed: d3's `bin()` at Vega-Lite's `autoMaxBins` (10) over the x (a constant column takes
//! vega-statistics' one-step extent), the x scale ticked at every bin edge, and a count axis from zero to
//! d3's nice of the tallest bin. A row with a null x lands in no bin yet joins the count domain as a group
//! of its own. The count axis never bakes a headroom or a count, and a binned scale ticks every edge whatever
//! `ticks.count` says, as production does. An empty bin draws nothing but keeps its place on the x scale.
//! What the bind does not model yet refuses by name.
//!
//! A nominal `color:` stacks each bin: one series per value, ranked by the rows that carry it (highest
//! first, the name breaking a tie) and seated in the palette in that order, the first at the stack's base. A
//! null color is a series of its own at the base, unfilled, which the legend leaves out; the legend lists the
//! other series top of the stack first, and `legend.values` picks and orders its entries. A date-like text column
//! is an ordinal scale, a number or a date a continuous one with a color bar.
//!
//! Binds a quantitative x to a `Family::Cartesian` with one `Mark::Bins` layer, a datum per segment of each
//! populated bin at `Pos::Span(start, end)`, base first. `tests/it/histogram.rs` replays `histogram_production/`,
//! production's final SVG of each YAML twin, recorded by `record_histogram_bind.py`.

use std::collections::BTreeMap;

use board_model::board::Board;
use board_model::chart::{BarChart, ColorColumn};
use board_model::primitives::LinkOpen;
use board_model::ids::ChartId;
use color::Rgba;
use d3rs::bin::{bin, vega_constant_extent, Thresholds};
use diagnostic::{diag, refuse, Diagnostic};
use board_model::style::axis::TextAlign;
use board_model::style::font::LetterCase;
use model_core::{Engine, SetLeaves};

use crate::category_colors::series_colors;
use crate::color_scale::{ContinuousColor, ScaleTarget};
use crate::column_kind::ChannelType;
use crate::bound::{
    self, AuthoredLegend, Baselines, BinStyle, Bounds, BoundsReason, Datum, Extent, FixedLadder, GradientKey, Href, Key, Ladder, Legend,
    LegendEntry, Mark, MarkLayer, MarkStyle, Naming, Orient, Paint, Panels, Pos, RowRef, Scale, ScaleKind, Series, SeriesKey, Tooltip,
    TooltipEntry, ValueAxis, ValueDomain, ValueScale, Zero,
};
use crate::decode::decode;
use crate::derived::{DerivedChart, Placed};
use crate::effective_palette;
use crate::families::cartesian::{self, axis_format, hex, no_data, single_series, unsupported, value, Prelude};
use crate::formats::locale::{active_number_locale, d3_format};
use crate::legend::legend_order;
use crate::pie::field_display_text;
use crate::run::RunResult;
use crate::links::{LinkField, LinkFields, LinkText};
use crate::temporal::{date_cell_day, date_column_aware, date_label, infer_vega_type, VegaType};

/// The thresholds a histogram asks d3's `bin()` for: Vega-Lite's `autoMaxBins("x")`, which a bare `bin: true`
/// takes. The theme's `bin_maxbins` is not read, as production does not.
const MAXBINS: f64 = 10.0;

/// A series that paints nothing.
const TRANSPARENT: Rgba = (0.0, 0.0, 0.0, 0.0);

/// The scope this bind does not model yet, refused by name before anything is read.
fn refuse_unported(chart: &BarChart) -> Result<(), Diagnostic> {
    let fields = &chart.cartesian;
    let unported = [
        ("`layers:`", !chart.layers.is_empty()),
        ("`annotations:`", !chart.annotations.is_empty()),
        ("`multiples:`", fields.multiples.is_some()),
        ("`tooltip:` columns", !chart.tooltip.tooltip.is_empty()),
        ("`sort:`", fields.sort.is_some()),
        ("`support_table:`", fields.support_table.is_some()),
        ("`pattern:`", chart.pattern.pattern.is_some()),
    ];
    match unported.into_iter().find_map(|(field, set)| set.then_some(field)) {
        Some(field) => Err(unsupported(refuse!("a histogram with {field} is not supported"))),
        None => Ok(()),
    }
}

/// The leaves of the chart's own style the walks read: its axes (the shared `axis` and each one's own), key, title, bar paint, band width and
/// corner radius. A histogram's own `style:` is written into `charts.bar` (`family_slots!`) while its marks
/// and frame are read from `charts.histogram`, so any other leaf would draw with the theme's value.
const OWN_WALKED: [&str; 8] = ["axis", "axis_x", "axis_y", "key", "title", "marks.bar.color", "marks.bar.band_width", "marks.bar.border.radius"];

/// The leaf a `color:` series paints from: the chart's own categorical palette (its single-series ink paints
/// no series of a colored chart).
const COLOR_WALKED: [&str; 2] = ["color.categorical", "color.gradient"];

fn refuse_own_style(placed: &Placed<'_>, colored: bool) -> Result<(), Diagnostic> {
    let mut unwalked = None;
    placed.own.charts.bar.set_leaves("", &mut |path| {
        let read = |walked: &str| path == walked || path.starts_with(&format!("{walked}."));
        if !OWN_WALKED.iter().any(|walked| read(walked)) && !(colored && COLOR_WALKED.iter().any(|walked| read(walked))) {
            unwalked.get_or_insert_with(|| path.to_string());
        }
    });
    match unwalked {
        Some(leaf) => Err(unsupported(refuse!("a histogram that sets `style.{leaf}` is not supported"))),
        None => Ok(()),
    }
}

/// A `color:`: the stack's series, base first, the legend over them and each row's series.
struct Colored {
    /// Title of the color field in a mark's hover text.
    title: String,
    series: Vec<Series>,
    /// Whether each series paints its segments: a continuous scale's null series and every series of a one-color
    /// scale stack without a mark.
    drawn: Vec<bool>,
    /// The symbol legend; none for a continuous scale, which draws a color bar or nothing.
    legend: Option<Legend>,
    /// A continuous scale's color bar, when its legend is drawn.
    gradient: Option<GradientKey>,
    /// What a continuous scale's hinge gets wrong, for `WARN-GRADIENT-HINGE-MISMATCH`.
    hinge_problem: Option<(String, String)>,
    /// Each row's index into `series`; meaningful for a row with an x, the only rows a bin holds.
    of_row: Vec<usize>,
}

/// The palette a histogram's `color:` series paint from, and whether they take its slots in
/// alphabetical order rather than ranked.
struct Seating {
    colors: Vec<String>,
    alphabetical: bool,
}

/// The series of a nominal `color:`, whose cell in each row is `cells` and x is `xs`. Series are ranked by
/// their row count over every row with a color,
/// highest first, the name breaking a tie; that order stacks them from the base and seats them in `palette`,
/// unless it seats them alphabetically.
/// A null color is a series of its own at the base, unfilled (its paint is transparent and bins print it as
/// none), when a row that lands in a bin carries one. The legend lists the other series top of the stack
/// first, or the authored `legend.values`.
fn nominal_color(cells: &[Option<&str>], xs: &[Option<f64>], palette: &Seating, derived: &DerivedChart, title: String, board_ink: Option<&str>) -> Result<Colored, Diagnostic> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for name in cells.iter().flatten() {
        *counts.entry(name).or_default() += 1;
    }
    let mut ranked: Vec<(&str, usize)> = counts.into_iter().collect();
    ranked.sort_by(|(a, na), (b, nb)| nb.cmp(na).then_with(|| a.cmp(b)));
    let names: Vec<String> = ranked.iter().map(|(name, _)| name.to_string()).collect();
    let mut seats = names.clone();
    if palette.alphabetical {
        seats.sort();
    }
    let seat_fills = series_colors(&seats, &palette.colors, None)?;
    let fills: Vec<&String> = names.iter().map(|name| &seat_fills[seats.iter().position(|seat| seat == name).expect("every series has a seat")]).collect();
    let canvas = hex(derived.frame.canvas);
    let mut series = Vec::new();
    let has_null = cells.iter().zip(xs).any(|(cell, x)| cell.is_none() && x.is_some());
    if has_null {
        series.push(Series { key: SeriesKey::Value(Key::Null), display: "null".to_string(), slot: 0, paint: Paint::Solid(TRANSPARENT), ink: TRANSPARENT, authored: None });
    }
    let base = series.len();
    for (name, fill) in names.iter().zip(fills) {
        let paint = color::parse_css_color(fill).map_err(diag::err_internal)?;
        let ink = color::label_ink(&hex(paint), &canvas, board_ink).map_err(diag::err_internal)?;
        series.push(Series {
            key: SeriesKey::Value(Key::Text(name.clone())),
            display: name.clone(),
            slot: 0, paint: Paint::Solid(paint),
            ink: color::parse_css_color(&ink).map_err(diag::err_internal)?,
            authored: None,
        });
    }
    let of_row = cells
        .iter()
        .map(|cell| match cell {
            Some(name) => base + names.iter().position(|ranked| ranked == name).expect("every colored row is ranked"),
            None => 0,
        })
        .collect();
    let top_first: Vec<&str> = names.iter().rev().map(String::as_str).collect();
    let order = legend_order(derived.legend.base.values.as_deref(), &top_first, None);
    let entries = order.into_iter().map(|at| LegendEntry { series: base + names.len() - 1 - at, label: top_first[at].to_string() }).collect();
    Ok(Colored { title: title.clone(), drawn: vec![true; series.len()], series, gradient: None, hinge_problem: None, legend: Some(Legend { folds: true, title: Some(title), entries, circles: Vec::new(), toggle: None, stamps_series: false }), of_row })
}

/// Each row's color cell as text: a nominal or date-like column reads as text, and decode keeps no other cell.
fn text_cells<'a>(keys: &'a [Key], kind: &str) -> Result<Vec<Option<&'a str>>, Diagnostic> {
    keys.iter()
        .map(|key| match key {
            Key::Null => Ok(None),
            Key::Text(text) => Ok(Some(text.as_str())),
            other => Err(diag::err_internal(format!("a {kind} histogram color column holds {other:?}"))),
        })
        .collect()
}

/// A date-like text `color:` as production's `ordinal_color`: its distinct values among the rows with an x,
/// sorted with a null first, each the `blues` scheme's quantized sample at its rank. The stack runs from the
/// highest value at the base; the legend lists them ascending, or the authored `legend.values`.
fn ordinal_color(cells: &[Option<&str>], xs: &[Option<f64>], derived: &DerivedChart, title: String, board_ink: Option<&str>) -> Result<Colored, Diagnostic> {
    let mut ascending: Vec<Option<&str>> = cells.iter().zip(xs).filter(|(_, x)| x.is_some()).map(|(cell, _)| *cell).collect();
    ascending.sort();
    ascending.dedup();
    let count = ascending.len();
    let name = |value: &Option<&str>| value.unwrap_or("null").to_string();
    let canvas = hex(derived.frame.canvas);
    let series = ascending
        .iter()
        .enumerate()
        .rev()
        .map(|(rank, value)| {
            let paint = color::parse_css_color(&d3rs::color::rgb_text(d3rs::color::quantize_sample(&d3rs::vega_schemes::BLUES, count, rank))).map_err(diag::err_internal)?;
            let ink = color::label_ink(&hex(paint), &canvas, board_ink).map_err(diag::err_internal)?;
            let key = value.map_or(Key::Null, |text| Key::Text(text.to_string()));
            Ok(Series { key: SeriesKey::Value(key), display: name(value), slot: 0, paint: Paint::Solid(paint), ink: color::parse_css_color(&ink).map_err(diag::err_internal)?, authored: None })
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let of_row = cells.iter().map(|cell| ascending.iter().position(|value| value == cell).map_or(0, |rank| count - 1 - rank)).collect();
    let names: Vec<String> = ascending.iter().map(name).collect();
    let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let order = legend_order(derived.legend.base.values.as_deref(), &name_refs, None);
    let entries = order.into_iter().map(|rank| LegendEntry { series: count - 1 - rank, label: names[rank].clone() }).collect();
    Ok(Colored { title: title.clone(), drawn: vec![true; series.len()], series, gradient: None, hinge_problem: None, legend: Some(Legend { folds: true, title: Some(title), entries, circles: Vec::new(), toggle: None, stamps_series: false }), of_row })
}

/// A number `color:`, or any under an authored `style.color.gradient`, as production's continuous stack
/// (`chart-renderer/src/families/histogram/bind.rs::stack_color`): one series per distinct value among the rows
/// with an x, the highest at the base, each painted by `scale` and printed `as_text`; a null stacks last and draws
/// nothing. `values` is each row's finite color, `xs` its x.
fn continuous_color(values: &[Option<f64>], xs: &[Option<f64>], scale: &ContinuousColor, as_text: impl Fn(f64) -> Result<String, Diagnostic>, derived: &DerivedChart, title: String, board_ink: Option<&str>) -> Result<Colored, Diagnostic> {
    // A row whose x is no finite number lands in no bin (`d3rs::bin`), so it seats no series.
    let binned: Vec<Option<f64>> = values.iter().zip(xs).filter(|(_, x)| x.is_some_and(f64::is_finite)).map(|(v, _)| *v).collect();
    let mut distinct: Vec<f64> = binned.iter().flatten().copied().collect();
    distinct.sort_by(|a, b| b.total_cmp(a));
    distinct.dedup();
    let paints = scale.paints();
    let named = distinct.iter().map(|&value| Ok((value, as_text(value)?))).collect::<Result<Vec<_>, Diagnostic>>()?;
    let mut series = cartesian::continuous_series(&named, scale, derived.frame.canvas, board_ink)?;
    let mut drawn = vec![paints; series.len()];
    let null_at = series.len();
    if binned.iter().any(Option::is_none) {
        series.push(Series { key: SeriesKey::Value(Key::Null), display: "null".to_string(), slot: 0, paint: Paint::Solid(TRANSPARENT), ink: TRANSPARENT, authored: None });
        drawn.push(false);
    }
    // Only a binned row's series is read; a row outside every bin may carry a value no binned row has.
    let of_row = values.iter().map(|v| v.map_or(null_at, |v| distinct.iter().position(|d| *d == v).unwrap_or(null_at))).collect();
    Ok(Colored { title, series, drawn, legend: None, gradient: None, hinge_problem: None, of_row })
}

/// `chart` bound over its run, in the style of the board body that places it. No rows is
/// [`bound::Cartesian::NoData`] in the chart's frame, once the chart's own style has passed the refusals.
pub fn bind(id: &ChartId, chart: &BarChart, board: &Board, run: &RunResult, placed: &Placed<'_>) -> Result<bound::Chart, Diagnostic> {
    refuse_unported(chart)?;
    let color_field = chart.cartesian.color.as_ref().map(ColorColumn::as_str);
    refuse_own_style(placed, color_field.is_some())?;
    let title = placed.chart_text(id, chart.cartesian.shared.title.as_ref(), run)?;
    let subtitle = placed.chart_text(id, chart.cartesian.shared.subtitle.as_ref(), run)?;
    let p = Prelude::counting(&chart.cartesian, board, ChannelType::Quantitative, placed)?;
    for (axis, scale) in [("x", p.x_scale), ("y", p.y_scale)] {
        if scale.is_log() {
            return Err(diag::err_histogram_log_scale_not_supported(placed.public_id, format!("axis_{axis}")));
        }
        cartesian::refuse_scale(placed.public_id, scale, "histogram", axis)?;
    }
    let x_field = p.x_field;
    let x_format = axis_format(&p.x_ladder, p.formats())?;
    let dataset = cartesian::dataset(id, &chart.cartesian, run)?;
    if dataset.rows.is_empty() {
        return Ok(no_data(placed.derive()?, placed.public_id, run, title, subtitle));
    }
    let x_type = infer_vega_type(&dataset.schema, &dataset.rows, x_field).map_err(Diagnostic::refused)?;
    if x_type != VegaType::Quantitative {
        return Err(diag::err_histogram_non_numeric(placed.public_id, x_field, x_type.name()));
    }
    crate::checks::histogram_preaggregated(placed.public_id, x_field, color_field, &dataset.schema, &dataset.rows)?;
    let decoded = decode(dataset)?;
    // Production bins only the rows whose x is a JSON number (`row_num`); any other cell in a column that reads as numbers (a boolean, a text or a date) lands in no bin, as a null does.
    let keys = decoded.keys(x_field)?;
    let non_number = |key: &Key| !matches!(key, Key::Null | Key::Int(_) | Key::Num { .. });
    let any_non_number = keys.iter().any(non_number);
    let xs = keys.iter().map(|key| if non_number(key) { Ok(None) } else { value(key) }).collect::<Result<Vec<_>, _>>()?;
    // A non-finite value is no number to d3: it sets no extent and lands in no bin.
    let numbers: Vec<f64> = xs.iter().map(|x| x.filter(|x| x.is_finite()).unwrap_or(f64::NAN)).collect();
    let first = numbers.iter().copied().find(|x| !x.is_nan());
    if first.is_none() {
        if xs.iter().all(Option::is_none) && !any_non_number {
            return Ok(no_data(placed.derive()?, placed.public_id, run, title, subtitle));
        }
        if !any_non_number {
            return Err(Diagnostic::from("a histogram column holds numbers, none of them finite".to_string()));
        }
    }
    // A column with no number bins nothing: production draws the frame with no bin and no x tick (`histogram/bind.rs`: `row_num` leaves no row to bin).
    let bins = match first {
        Some(first) => {
            // d3's extent of a repeated value is zero wide; Vega widens it to one step.
            let constant = numbers.iter().all(|x| x.is_nan() || *x == first).then(|| vega_constant_extent(first, MAXBINS));
            bin(&numbers, Thresholds::Count(MAXBINS), constant)
        }
        None => Vec::new(),
    };
    let span = match (bins.first(), bins.last()) {
        (Some(first), Some(last)) => Some((first.x0, last.x1)),
        _ if first.is_none() => None,
        _ => return Err(diag::err_internal("d3 bins a column with a number into at least one bin")),
    };
    if span.is_some_and(|(start, stop)| stop <= start) {
        return Err(diag::err_internal("a histogram's bins span a domain with width"));
    }
    // Every row with no number in x forms a group of its own: no bar, but it sets the count domain's top.
    let unbinned = numbers.iter().filter(|x| x.is_nan()).count();
    let tallest = bins.iter().map(|bin| bin.members.len()).max().unwrap_or(0).max(unbinned);

    // Production bakes no tick labels into a histogram's x axis: the edges are labeled from the axis slot's
    // format alone, every edge at one shared tier.
    let x_labeling = cartesian::axis_labeling(&p.x_ladder, placed, "histogram", true, false, &x_format, false, None)?;
    let x_kind = match span {
        Some((start, stop)) => {
            let edges: Vec<f64> = bins.iter().map(|bin| bin.x0).chain([stop]).collect();
            let rungs = x_format.label_unbaked(&active_number_locale(), edges, &x_labeling, false)?;
            let x_extent = Extent::new(start, stop).map_err(bound::Invalid::within("histogram x extent"))?;
            let x_domain = ValueDomain {
                scale: ValueScale::Linear,
                extent: x_extent,
                zero: Zero::Free,
                headroom: 0.0,
                authored: None,
                ladder: Ladder::Fixed(FixedLadder::new(rungs, x_extent).map_err(bound::Invalid::within("histogram x ladder"))?),
                min: None,
                max: None,
                bounds: Bounds { extent: x_extent, reason: BoundsReason::Fitted },
                gutter: None,
            };
            ScaleKind::Linear(cartesian::value_axis(x_domain, x_format.clone(), x_labeling, false)?)
        }
        None => ScaleKind::NoNumbers,
    };
    let top = d3rs::ticks::d3_nice(0.0, tallest as f64, 10).1;
    let y_extent = Extent::new(0.0, tallest as f64).map_err(bound::Invalid::within("histogram y extent"))?;
    let y_domain = ValueDomain {
        scale: ValueScale::Linear,
        extent: y_extent,
        zero: Zero::Anchored,
        headroom: 0.0,
        authored: None,
        ladder: Ladder::Counts,
        min: None,
        max: None,
        bounds: Bounds { extent: Extent::new(0.0, top).map_err(bound::Invalid::within("histogram y bounds"))?, reason: BoundsReason::Niced },
        gutter: None,
    };
    let y_format = axis_format(&p.y_ladder, p.formats())?;
    let y_labeling = cartesian::axis_labeling(&p.y_ladder, placed, "histogram", false, false, &y_format, true, None)?;
    let (axis_styles, [x_shown, y_shown]) = cartesian::axes(&p, Some(&y_domain), placed.scope, "histogram", true, false, false, true, false, false)?;
    // `measure_axis_to_vl` bakes a measured `labelPadding` for an own-side `labels.align` over a concrete `labels.format` and an
    // authored domain, which it reads before any data: the gutter is the cover ladder over that domain.
    let mut y_estimate = None;
    if let (Some((low, high)), Some(y)) = (p.y_ladder.domain(), axis_styles.y.first()) {
        let own = if y.side == bound::Side::Left { TextAlign::Left } else { TextAlign::Right };
        let measured = y.labels.as_ref().is_some_and(|labels| labels.align == Engine::Value(own) && labels.expr.is_none() && !matches!(labels.case, LetterCase::Upper | LetterCase::Lower)) && p.y_ladder.labels_format_authored();
        if measured {
            y_estimate = Some(Box::new(bound::GutterEstimate { rows: Extent::new(low.min(high), low.max(high)).map_err(bound::Invalid::within("histogram y extent"))?, format: None, unbaked: false, log_base: None, measured: true }));
        }
    }

    let counts: Vec<f64> = bins.iter().map(|bin| bin.members.len() as f64).collect();
    let tooltip_format = p.tooltip_format(&counts)?;
    let derived = placed.derive()?;
    // An authored gradient makes the channel a continuous scale over the column's numbers whatever its type.
    let gradient = crate::channels::style_gradient(placed.chart, placed.own);
    let typed_color = color_field
        .map(|field| match gradient {
            Some(_) => Ok((field, VegaType::Quantitative)),
            None => infer_vega_type(&dataset.schema, &dataset.rows, field).map(|vega_type| (field, vega_type)).map_err(Diagnostic::refused),
        })
        .transpose()?;
    let dated_color = matches!(typed_color, Some((_, VegaType::Temporal)));
    let colored = match typed_color {
        Some((field, vega_type)) => {
            let own = effective_palette(&placed.own.charts.bar.cartesian.painted.color.categorical, |own| own.palette.as_ref(), p.style)?;
            // An empty palette of the chart's own paints from the board's, seated in the alphabetical domain.
            let alphabetical = own.is_empty();
            let colors = crate::series_palette(own, p.style)?;
            let palette = Seating { colors, alphabetical };
            let title = field_display_text(field, &chart.cartesian.labels.field_labels, derived.legend.base.title.element.font.case.as_str())?;
            let keys = decoded.keys(field)?;
            Some(match vega_type {
                VegaType::Nominal => nominal_color(&text_cells(keys, "nominal")?, &xs, &palette, &derived, title, placed.ink())?,
                VegaType::Ordinal => ordinal_color(&text_cells(keys, "date-like")?, &xs, &derived, title, placed.ink())?,
                VegaType::Quantitative => {
                    let legend_drawn = derived.key_visible;
                    // A cell that is no finite number stacks with the nulls (`row_num`).
                    let values: Vec<Option<f64>> = keys
                        .iter()
                        .map(|key| match key {
                            Key::Int(i) => Some(*i as f64),
                            Key::Num { value, .. } => Some(*value).filter(|v| v.is_finite()),
                            _ => None,
                        })
                        .collect();
                    // The query's declared format prints the color's legend and tooltip (`_color_column_format`).
                    let color_format = p.color_format(board, field, &values.iter().flatten().copied().collect::<Vec<_>>())?;
                    let painted = |v: f64, plain: Result<String, Diagnostic>| match &color_format {
                        Some(format) => format.paint(&crate::formats::locale::active_number_locale(), v),
                        None => plain,
                    };
                    let extent = |values: &mut dyn Iterator<Item = f64>| values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
                    let kept = extent(&mut values.iter().zip(&xs).filter(|(_, x)| x.is_some_and(f64::is_finite)).filter_map(|(v, _)| *v));
                    match gradient {
                        Some(gradient) => {
                            let all = extent(&mut values.iter().flatten().copied());
                            let all = (all.0 <= all.1).then_some(all);
                            // An unset `nice` follows the legend: a drawn one widens the domain.
                            let target = ScaleTarget::of(gradient);
                            let scale = ContinuousColor::gradient(&target, all, kept, legend_drawn).map_err(Diagnostic::refused)?;
                            // A gradient's value prints through d3's default format (`quantitative_text`).
                            let colored = continuous_color(&values, &xs, &scale, |v| painted(v, d3_format("", v).map_err(diag::err_internal)), &derived, title.clone(), placed.ink())?;
                            let hinge_problem = crate::color_scale::hinge_problem(&target.palette, target.hinge.as_ref(), (target.min.or(all.map(|all| all.0)), target.max.or(all.map(|all| all.1))), None).map(|problem| (field.to_string(), problem));
                            Colored { gradient: cartesian::gradient_key(legend_drawn, false, scale, &derived, title, color_format)?, hinge_problem, ..colored }
                        }
                        None => {
                            let scale = ContinuousColor::blues(kept.0, kept.1);
                            let colored = continuous_color(&values, &xs, &scale, |v| painted(v, Ok(d3rs::js_math::js_number_string(v))), &derived, title.clone(), placed.ink())?;
                            Colored { gradient: cartesian::gradient_key(legend_drawn, false, scale, &derived, title, color_format)?, ..colored }
                        }
                    }
                }
                VegaType::Temporal => {
                    let legend_drawn = derived.key_visible;
                    let values: Vec<Option<f64>> = dataset.rows.iter().map(|row| row.get(field).and_then(date_cell_day)).collect();
                    let kept = values.iter().zip(&xs).filter(|(_, x)| x.is_some_and(f64::is_finite)).filter_map(|(v, _)| *v).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
                    let aware = date_column_aware(&dataset.schema, &dataset.rows, field).map_err(diag::err_internal)?;
                    let scale = ContinuousColor::dates(&d3rs::vega_schemes::BLUES, kept.0, kept.1, aware);
                    let colored = continuous_color(&values, &xs, &scale, |day| date_label(day, aware, true).map_err(diag::err_internal), &derived, title.clone(), placed.ink())?;
                    Colored { gradient: cartesian::gradient_key(legend_drawn, false, scale, &derived, title, None)?, ..colored }
                }
            })
        }
        None => None,
    };
    let series_of = |row: usize| colored.as_ref().map_or(0, |colored| colored.of_row[row]);
    let series_count = colored.as_ref().map_or(1, |colored| colored.series.len());
    let drawn = |series: usize| colored.as_ref().is_none_or(|colored| colored.drawn[series]);
    let x_spec = x_format.spec.as_str();
    let link = crate::links::chart_link(chart.cartesian.shared.base.link.as_ref(), crate::links::automatic(run, placed.public_id), board)?;
    // `DatumLink::href`: `{{ x }}` and `{{ color }}` read the row's own cells; a channel the chart does not encode
    // refuses by name.
    let row_href = |template: &str, row: usize| -> Result<Href, Diagnostic> {
        let fields = LinkFields { x: Some(LinkField::raw(x_field)), color: color_field.map(|name| LinkField { name, text: if dated_color { LinkText::Date } else { LinkText::Raw } }), ..LinkFields::default() };
        crate::links::resolve(&crate::links::row_link(template, &fields, &dataset.rows[row])?, run)
    };
    // Under an affixed tooltip format an SI bin end under one prints in its sub-unit spec (`histogram/bind.rs`, `fmt`).
    let affixed = tooltip_format.has_affix();
    let locale = active_number_locale();
    let span_end = |spec: &str, v: f64| -> Result<String, Diagnostic> {
        let sub_unit = affixed && v.abs() < 1.0 && d3rs::format::parse_parts(spec).is_ok_and(|parts| parts.type_ == 's');
        let spec = if sub_unit { d3rs::format::sub_unit_specs(spec).map_err(diag::err_internal)?.0 } else { spec.to_string() };
        d3_format(&spec, v).map_err(diag::err_internal)
    };
    let mut datums = Vec::new();
    for (index, bin) in bins.iter().enumerate().filter(|(_, bin)| !bin.members.is_empty()) {
        let span = format!("{} \u{2013} {}", span_end(x_spec, bin.x0)?, span_end(x_spec, bin.x1)?);
        let mut counts = vec![0usize; series_count];
        for &row in &bin.members {
            counts[series_of(row)] += 1;
        }
        let mut below = 0.0;
        for (series, &count) in counts.iter().enumerate().filter(|(_, count)| **count > 0) {
            // A link splits the series' rows into one segment per distinct href (`link_runs`).
            let runs = match link {
                None => vec![(None, count)],
                Some((template, _)) => {
                    let hrefs = bin.members.iter().filter(|&&row| series_of(row) == series).map(|&row| row_href(template, row)).collect::<Result<Vec<_>, _>>()?;
                    crate::stack::link_runs(hrefs, colored.is_some()).into_iter().map(|(href, rows)| (Some(href), rows)).collect()
                }
            };
            for (href, rows) in runs {
                // An affixed tooltip format paints the count itself, affix and all (`histogram/bind.rs`).
                let count_text = if affixed { tooltip_format.paint(&locale, rows as f64)? } else { d3_format(&y_format.spec, rows as f64).map_err(diag::err_internal)? };
                let mut entries = vec![TooltipEntry { title: p.x_title.clone(), value: span.clone() }, TooltipEntry { title: p.y_title.clone(), value: count_text }];
                if let Some(colored) = &colored {
                    entries.push(TooltipEntry { title: colored.title.clone(), value: colored.series[series].display.clone() });
                }
                datums.push(Datum {
                    x: Pos::Span(bin.x0, bin.x1),
                    y0: below,
                    y1: below + rows as f64,
                    series,
                    row: RowRef(index),
                    x_null: false,
                    tooltip: Tooltip { heads: Vec::new(), entries },
                    href,
                    defined: drawn(series),
                    pile: None,
                    own: None,
                });
                below += rows as f64;
            }
        }
    }

    // Production raises a chart whose color draws no segment (a one-color scale, or only null colors) as one that
    // painted no marks (`ERR-CHART-PAINTED-NO-MARKS`), whose card width is a layout fact bind does not hold.
    let paints_nothing = colored.is_some() && datums.iter().all(|datum| !datum.defined);
    let frame = Some(derived.frame.clone());
    let (series, legends, gradient, hinge_problem) = match colored {
        Some(colored) => (colored.series, colored.legend.into_iter().collect(), colored.gradient, colored.hinge_problem),
        None => (vec![single_series(placed, p.y_field, &p.y_title, &derived)?], Vec::new(), None, None),
    };
    // The chart's own bar style, written into `charts.bar`, wins over the histogram's.
    let bar = &placed.style.charts.histogram.marks.bar;
    let own = &placed.own.charts.bar.marks.bar;
    let (radius, band_width) = (own.border.radius.unwrap_or(bar.border.radius), own.band_width.unwrap_or(bar.band_width));
    let baselines = Baselines { zero: false, unity: false, x_threshold: false, x_unity: false };
    let plot = bound::Plane::new(bound::PlaneParts {
        rows: dataset.rows.len(),
        orient: Orient::Vertical,
        x: Scale { kind: x_kind, title: x_shown },
        panel_x: Vec::new(),
        cell_axes: false,
        // A count axis bakes no ladder, so no tick label is composed into it.
        y: vec![Scale { kind: ScaleKind::Linear(ValueAxis { domain: y_domain, format: y_format, composed: y_labeling.label_expr, estimate: y_estimate, labeling: y_labeling }), title: y_shown }],
        panels: Panels::Single,
        series,
        layers: vec![MarkLayer { mark: Mark::Bins, y_scale: 0, panels: vec![datums], labels: None, name: String::new(), sliced: true }],
        naming: Naming { rail: None, entries: Vec::new(), asks_top_strip: false, authored: AuthoredLegend { style: derived.legend.clone(), visible: derived.key_visible, boxed: derived.legend_boxed }, top_fit: None, crowd: None, asked_endpoints: false },
        legends,
        retired_legends: Vec::new(),
        support: None,
        baselines,
        axis_styles,
        diagnostics: crate::restated::axes(&p.tiers, [&p.x_ladder, &p.y_ladder], placed.public_id)
            .into_iter()
            .chain(crate::restated::hidden_titles(&p, "histogram", false))
            .chain(hinge_problem.map(|(field, problem)| diag::warn_gradient_hinge_mismatch(placed.public_id, field, problem)))
            .collect(),
        annotations: Vec::new(),
        gradient,
        magnitude_colored: crate::channels::magnitude_colored(placed.chart, placed.own, dataset, color_field)?,
        layer_gradients: Vec::new(),
        pattern: None,
        view: None,
        mark_style: MarkStyle { points: None, bars: None, bins: Some(BinStyle { radius, band_width, border: bar.border.color.as_ref().to_string(), link_open: link.map_or(LinkOpen::Page, |(_, open)| open), paints_nothing }) },
    })
    .map_err(bound::Invalid::within("histogram plot"))?;
    Ok(bound::Chart { title, subtitle, frame, family: Ok(bound::Family::Cartesian(bound::Cartesian::Plane(Box::new(plot)))) })
}
