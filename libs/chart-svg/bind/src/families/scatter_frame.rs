//! A scatter with `style.frame: range`: each axis a line from its least to its greatest value with a tick and a label at each
//! end, the y title over the plot, a canvas-colored ring (`halo`) around every point. This reads the bound [`Plane`] and the axes' ladders, and refuses by name the shapes it draws
//! no frame for.
//!
//! The axis ends and their labels are data facts, decided here: the domain is d3's `nice` at count 10 over the framed values,
//! joined to zero unless the axis turns zero off; a label is the axis' authored format, else the house narrative SI at two
//! significant digits (80, 7.6k, 412k), the two ends told apart by up to two extra digits.

use crate::context::Context;
use diagnostic::{diag, Diagnostic};
use model_core::Engine;

use crate::plot::domain::{Decided, End, StepBy};
use crate::bound::{Ladder, SeriesKey, Face, FrameEnds, FrameKey, Mark, Panels, Plane, Pos, RangeFrame, ScaleKind, Shape, Side, ValueScale};
use crate::formats::ResolvedFormat;
use crate::plot::zero::Setting;
use crate::style::axis::AxisLadder;
use board_model::style::axis::TextAlign;
use board_model::style::legend::{LegendAlign, LegendDirection, LegendEdge};
use board_model::style::scatter::ScatterSeriesSymbol;
use d3rs::vega_symbol::VegaSymbol;

/// The tick stub a framed axis draws at each end.
const FRAME_TICK: f64 = 4.0;
/// The most digits that told-apart ends may gain.
const MAX_EXTRA_DIGITS: usize = 2;

/// One axis' parts: its ladder, its walked style, which edge it stands on and its name in a refusal.
pub(super) struct Framed<'a> {
    pub ladder: &'a AxisLadder<'a>,
    pub name: &'static str,
    pub scale: ValueScale,
    /// The axis' authored label format; `None` prints the range-end rule.
    pub format: Option<&'a ResolvedFormat>,
}

/// The frame of `plane` (`x` and `y` the axes' ladders) over the formats of its labels, `id` naming the chart in an error. The
/// checks run in the order the engine's do: the shapes, the axis keys, each axis' range, the halo, the series' glyphs and key.
#[allow(clippy::too_many_arguments)]
pub(super) fn range_frame(context: &Context, id: &str, plane: &Plane, halo: Option<f64>, symbols: Option<&[ScatterSeriesSymbol]>, planned: bool, x: &Framed<'_>, y: &Framed<'_>) -> Result<RangeFrame, Diagnostic> {
    refuse_shape(id, plane)?;
    let [layer] = plane.layers() else { return Err(diag::err_scatter_frame_shape(id, "`layers:`")) };
    let datums = &layer.panels[0];
    let xs = datums.iter().map(|datum| match datum.x {
        Pos::Num(x) => Ok(x),
        _ => Err(diag::err_internal(format!("chart {id}: a range frames point has no number x"))),
    });
    let xs = xs.collect::<Result<Vec<f64>, Diagnostic>>()?;
    let ys: Vec<f64> = datums.iter().map(|datum| datum.y1).collect();
    let styles = plane.axis_styles();
    refuse_axis(id, x, &styles.x, (Side::Bottom, &plane.x().kind))?;
    refuse_axis(id, y, &styles.y[0], (Side::Left, &plane.y()[0].kind))?;
    let (x_ends, y_ends) = (ends(context, id, x, &xs)?, ends(context, id, y, &ys)?);
    let Some(halo) = halo else {
        return Err(diag::err_scatter_frame_halo(id));
    };
    let (symbols, key) = series_ink(id, plane, symbols, planned)?;
    let key_max_width = plane.naming().authored.style.base.label.max_width;
    Ok(RangeFrame { x: x_ends, y: y_ends, halo, symbols, key, key_max_width, names: None })
}

/// The shapes the frame draws no ink for.
fn refuse_shape(id: &str, plane: &Plane) -> Result<(), Diagnostic> {
    let style = plane.mark_style().points.as_ref();
    let points = plane.layers().first().map(|layer| &layer.mark);
    let sized = matches!(points, Some(Mark::Points { size: Some(_), .. }));
    let shaped = matches!(points, Some(Mark::Points { shape: Shape::Channel(_), .. }));
    let reshaped = matches!(points, Some(Mark::Points { shape: Shape::Symbol(symbol), .. }) if *symbol != VegaSymbol::Circle);
    let unframed = [
        (plane.layers().len() > 1, "`layers:`"),
        (plane.panels() != &Panels::Single, "`multiples:`"),
        (!matches!(plane.x().kind, ScaleKind::Linear(_)), "a date or category x"),
        (!matches!(plane.y().first().map(|scale| &scale.kind), Some(ScaleKind::Linear(_))), "a category y"),
        (plane.series().len() > 1 && plane.series().iter().any(|series| matches!(series.key, SeriesKey::Measure(_))), "several `y:` measures"),
        (sized, "`size:`"),
        (shaped, "`shape:`"),
        (plane.gradient().is_some() || plane.magnitude_colored(), "a numeric `color:`"),
        (!plane.annotations(0).is_empty(), "`annotations:`"),
        (style.is_some_and(|style| !style.patches.is_empty()), "`style.conditional`"),
        (style.is_some_and(|style| style.labels.is_some()), "point value labels"),
        (reshaped || style.is_some_and(|style| style.unfilled.is_some()), "an authored point shape or an unfilled point"),
        (style.is_some_and(|style| style.opacity != 1.0), "`marks.point.opacity`"),
        (plane.axis_styles().y[0].mirror, "`axis_y.mirror`"),
    ];
    match unframed.iter().find(|(hit, _)| *hit) {
        Some((_, what)) => Err(diag::err_scatter_frame_shape(id, *what)),
        None => Ok(()),
    }
}

/// The first axis key the frame cannot honor: it draws its own line, end ticks and end labels on `side`, in the line's ink, on a
/// linear scale, with no grid or authored ticks.
fn refuse_axis(id: &str, axis: &Framed<'_>, style: &crate::bound::AxisStyle, (side, scale_kind): (Side, &ScaleKind)) -> Result<(), Diagnostic> {
    let authored_values = axis.name == "axis_y" && axis.ladder.values()?.is_some();
    let ruler = takes_ruler(axis, scale_kind)?;
    let line = style.domain.as_ref();
    let labels = style.labels.as_ref();
    let at_edge = if side == Side::Bottom { TextAlign::Center } else { TextAlign::Right };
    let checks = [
        (style.side != side, "position"),
        (line.is_none(), "line.visible"),
        (style.ticks.is_none(), "ticks.visible"),
        (style.ticks.as_ref().is_some_and(|ticks| ticks.length != FRAME_TICK), "ticks.length"),
        (style.ticks.as_ref().is_some_and(|ticks| Some(&ticks.line.color) != line.map(|l| &l.color)), "ticks.color"),
        (style.ticks.as_ref().is_some_and(|ticks| Some(ticks.line.width) != line.map(|l| l.width)), "ticks.width"),
        (axis.ladder.ticks_step_set(), "ticks.step"),
        (labels.is_none(), "labels.visible"),
        (axis.ladder.labels_expr().is_some(), "labels.expr"),
        (labels.is_some_and(|l| matches!(l.angle, Engine::Value(angle) if angle != 0.0)), "labels.angle"),
        (labels.is_some_and(|l| matches!(l.max_width, Engine::Value(_))), "labels.max_width"),
        (labels.is_some_and(|l| matches!(&l.align, Engine::Value(align) if *align != at_edge)), "labels.align"),
        (labels.is_some_and(|l| l.flush.is_some()), "labels.flush"),
        (axis.ladder.label_values().is_some(), "labels.values"),
        (style.grid.is_some(), "grid.visible"),
        (ruler, "ruler"),
        (axis.scale != ValueScale::Linear, "scale.continuous.type"),
        (authored_values, "scale.values"),
    ];
    match checks.iter().find(|(hit, _)| *hit) {
        Some((_, key)) => Err(diag::err_scatter_frame_axis(id, axis.name, *key)),
        None => Ok(()),
    }
}

/// Whether the engine bakes a magnitude ruler on the axis: the y axis' tick ladder, as the bound axis carries it
/// (the authored one or the baked one, with the theme's headroom and any authored domain applied), compacts under an SI-shaped
/// label format the axis authors. An x axis bakes no ladder in the engine, so it takes none, and a y axis whose tick count is unset
/// bakes none either (a ladder sized by the plot), so neither can carry a ruler.
fn takes_ruler(axis: &Framed<'_>, kind: &ScaleKind) -> Result<bool, Diagnostic> {
    // An axis that authors no label format prints through no SI spec, and the engine's resolve bakes no ruler for it.
    let (ScaleKind::Linear(value), Some(format), "axis_y") = (kind, axis.format, axis.name) else { return Ok(false) };
    let ticks: Vec<f64> = match &value.domain.ladder {
        Ladder::Authored(rungs) => rungs.iter().map(|rung| rung.value).collect(),
        Ladder::Fixed(fixed) => fixed.rungs().iter().map(|rung| rung.value).collect(),
        _ => return Ok(false),
    };
    crate::families::cartesian::takes_ruler(format, &value.labeling, &ticks)
}

/// The domain of a framed axis over the values `(lo, hi)`: d3's `nice` at count 10 over them, joined to zero unless the axis turns
/// zero off, and the rule behind each end. An authored pair must contain the values and already end on ticks.
fn domain(id: &str, axis: &Framed<'_>, (lo, hi): (f64, f64)) -> Result<((f64, f64), Decided), Diagnostic> {
    let ladder = axis.ladder;
    let needs = |why: &str| Err(diag::err_scatter_frame_scale(id, axis.name, why));
    if ladder.padding().is_some_and(|padding| padding != 0.0) {
        return needs("`scale.padding` pads it");
    }
    if ladder.headroom().is_some_and(|headroom| headroom != 0.0) {
        return needs("`scale.headroom` pads it");
    }
    let nice = ladder.nice();
    if nice == Some(false) || (ladder.domain_set() && nice != Some(true)) {
        return needs("fits it to the data without `scale.nice: true`");
    }
    if let Some(pair) = ladder.domain() {
        if !(pair.0 <= lo && hi <= pair.1) {
            return needs("`scale.continuous.domain` does not contain the data");
        }
        let authored = Decided { low: End::Authored, high: End::Authored, step: StepBy::Unticked };
        return if crate::plot::domain::nice_ends(pair.0, pair.1) == pair { Ok((pair, authored)) } else { needs("`scale.continuous.domain` does not end on ticks") };
    }
    let zero = !matches!(ladder.zero_setting(), Some(Setting::Value(false)));
    let (lo, hi) = crate::plot::domain::nice_ends(if zero { lo.min(0.0) } else { lo }, if zero { hi.max(0.0) } else { hi });
    let end = |value: f64| if zero && value == 0.0 { End::Zero } else { End::Niced };
    Ok(((lo, hi), Decided { low: end(lo), high: end(hi), step: StepBy::Unticked }))
}

/// What a framed axis over `values` stands on and says at its two ends.
fn ends(context: &Context, id: &str, axis: &Framed<'_>, values: &[f64]) -> Result<FrameEnds, Diagnostic> {
    let extent = values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    let (domain, decided) = domain(id, axis, extent)?;
    if domain.0 == domain.1 {
        return Err(diag::err_scatter_frame_one_value(id, axis.name));
    }
    Ok(FrameEnds { domain, extent, labels: end_labels(context, axis, extent)?, decided })
}

/// An axis's two end labels: each end in the authored format, else by the range-end rule.
fn end_labels(context: &Context, axis: &Framed<'_>, (lo, hi): (f64, f64)) -> Result<[String; 2], Diagnostic> {
    let locale = &context.number_locale;
    match axis.format {
        Some(authored) => Ok([authored.paint_tick(locale, lo)?, authored.paint_tick(locale, hi)?]),
        None => range_end_labels(context, lo, hi),
    }
}

/// The range-end rule over both ends of an axis. Two different values that print alike gain one digit together, up to
/// [`MAX_EXTRA_DIGITS`], keeping trailing zeros so both show the same decimals; ends still alike after that print the plain rule.
fn range_end_labels(context: &Context, lo: f64, hi: f64) -> Result<[String; 2], Diagnostic> {
    let plain = [range_end_label(context, lo, 0, true)?, range_end_label(context, hi, 0, true)?];
    if lo == hi || plain[0] != plain[1] {
        return Ok(plain);
    }
    for extra in 1..=MAX_EXTRA_DIGITS {
        let pair = [range_end_label(context, lo, extra, false)?, range_end_label(context, hi, extra, false)?];
        if pair[0] != pair[1] {
            return Ok(pair);
        }
    }
    Ok(plain)
}

/// The range-end rule for one end with no authored format: the house narrative SI register at two significant digits, never fewer
/// than the integer digits of the mantissa shown (80, 7.6k, 412k), plus `extra` digits; trailing zeros are trimmed unless `trim` is off.
fn range_end_label(context: &Context, v: f64, extra: usize, trim: bool) -> Result<String, Diagnostic> {
    let exponent = if v.abs() < 1.0 { 0.0 } else { (v.abs().log10() / 3.0).floor().min(8.0) * 3.0 };
    let mantissa_digits = (v.abs() / 10f64.powf(exponent)).log10().floor().max(0.0) as usize + 1;
    let spec = format!(".{}{}s", mantissa_digits.max(2) + extra, if trim { "~" } else { "" });
    let slot = ResolvedFormat { spec, raw: Some("number".into()), ..ResolvedFormat::default() };
    crate::value_labels::format_mark_label(context, Some(&slot), v, true).map_err(|e| diag::err_internal(format!("a range frame end label of {v}: {e}")))
}

/// The glyph each series draws and the key that names them. One series draws solid circles and no key. Several draw the open glyph
/// of their palette slot (`series_symbols`, which they then need) under a key above the plot, as does a lone series of a `color:`
/// field when `series_symbols` are set (a filter that leaves one value must not turn it solid). The key is one row only: a legend
/// anywhere else, or styled in a way that row has no ink for, is an error naming it.
fn series_ink(id: &str, plane: &Plane, symbols: Option<&[ScatterSeriesSymbol]>, planned: bool) -> Result<(Vec<ScatterSeriesSymbol>, Option<FrameKey>), Diagnostic> {
    // A lone series keeps its symbol only where the board planned its field's colors (`category_scale` in the oracle's `multi`).
    if plane.series().len() == 1 && !(symbols.is_some() && planned) {
        return Ok((Vec::new(), None));
    }
    let Some(symbols) = symbols else {
        return Err(diag::err_scatter_frame_symbols(id, "has several series and no `series_symbols`"));
    };
    let authored = &plane.naming().authored;
    if !authored.visible {
        let per_series = plane
        .series()
        .iter()
        .map(|series| symbols.get(series.slot).copied().ok_or_else(|| diag::err_scatter_frame_symbols(id, format!("has a series that takes slot {} of {} `series_symbols`", series.slot, symbols.len()))))
        .collect::<Result<Vec<_>, Diagnostic>>()?;
        return Ok((per_series, None));
    }
    let (style, base) = (&authored.style, &authored.style.base);
    let leaf = |hit: bool, key: &str| if hit { Err(diag::err_scatter_frame_key(id, format!("`legend.{key}`"))) } else { Ok(()) };
    if !matches!(style.position.edge, Engine::Value(LegendEdge::Top)) {
        return Err(diag::err_scatter_frame_key(id, "a legend off the top edge"));
    }
    leaf(!matches!(style.position.leaves.align, Engine::Rule(_) | Engine::Value(LegendAlign::Start)), "position.align")?;
    leaf(!matches!(style.position.leaves.overlay, Engine::Rule(_) | Engine::Value(false)), "position.overlay")?;
    leaf(!matches!(base.direction, Engine::Rule(_) | Engine::Value(LegendDirection::Horizontal)), "direction")?;
    leaf(base.columns != 0, "columns")?;
    leaf(!matches!(base.title.visible, Engine::Rule(_) | Engine::Value(false)), "title.visible")?;
    leaf(!matches!(base.symbol.shape, Engine::Rule(_)), "symbol.shape")?;
    leaf(!matches!(base.symbol.fill, Engine::Rule(_)), "symbol.fill")?;
    leaf(base.limit.is_some_and(|limit| (limit as usize) < plane.series().len()), "limit")?;
    let [legend] = plane.legends() else {
        return Err(diag::err_internal(format!("chart {id} has {} legends under a range frame", plane.legends().len())));
    };
    // The key names its entries in the legend's order, so the first series past the symbols it meets is the one an error names.
    let symbol_of = |series: usize| {
        let slot = plane.series()[series].slot;
        symbols.get(slot).copied().ok_or_else(|| diag::err_scatter_frame_symbols(id, format!("has a series that takes slot {slot} of {} `series_symbols`", symbols.len())))
    };
    for entry in &legend.entries {
        symbol_of(entry.series)?;
    }
    let per_series = (0..plane.series().len()).map(symbol_of).collect::<Result<Vec<_>, Diagnostic>>()?;
    let font = &base.label.element.font;
    let face = Face { family: font.family.as_str().to_string(), features: font.features.iter().map(|tag| tag.as_ref().to_string()).collect(), size: font.size, weight: font.weight.clone(), color: font.color.as_str().to_string(), italic: font.style == board_model::style::font::FontSlant::Italic };
    let entries = legend.entries.iter().map(|entry| (entry.series, entry.label.clone())).collect();
    Ok((per_series, Some(FrameKey { entries, face })))
}
