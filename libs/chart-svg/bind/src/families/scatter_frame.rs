//! A scatter with `style.frame: range`: each axis a line from its least to its greatest value with a tick and a label at each
//! end, the y title over the plot, a canvas-colored ring (`halo`) around every point. This reads the bound [`Plane`] and the axes' ladders, and refuses by name the shapes it draws
//! no frame for.
//!
//! The axis ends and their labels are data facts, decided here: the domain is d3's `nice` at count 10 over the framed values,
//! joined to zero where the axis's smart-zero verdict includes it. Under the x-ray's grid the end where it is
//! dropped stands a grid step beyond the data. A label is the axis' authored format, else the house narrative SI at two
//! significant digits (80, 7.6k, 412k), the two ends told apart by up to two extra digits.

use crate::context::Context;
use diagnostic::{diag, Diagnostic};
use model_core::Engine;

use crate::plot::domain::{Decided, End, StepBy};
use crate::bound::{Zero, Ladder, SeriesKey, Face, FrameEnds, FrameKey, FramePoint, FrameTicks, Mark, Panels, Plane, Pos, RangeFrame, ScaleKind, Shape, Side, Tooltip, TooltipEntry, ValueScale};
use crate::formats::{resolve_format_parts, AuthoredFormat, Formats, ResolvedFormat};
use crate::style::axis::AxisLadder;
use board_model::style::axis::TextAlign;
use board_model::style::legend::{LegendAlign, LegendDirection, LegendEdge};
use board_model::style::scatter::ScatterSeriesSymbol;
use d3rs::vega_symbol::VegaSymbol;

/// The tick stub a framed axis draws at each end.
const FRAME_TICK: f64 = 4.0;

/// One axis' parts: its ladder, its walked style, which edge it stands on and its name in a refusal.
pub(super) struct Framed<'a> {
    pub ladder: &'a AxisLadder<'a>,
    pub name: &'static str,
    pub scale: ValueScale,
    /// The axis' authored label format; `None` prints the range-end rule.
    pub format: Option<&'a ResolvedFormat>,
    /// The hover card's title and format for this axis: what the point under the pointer prints in full.
    pub hover: (&'a str, &'a ResolvedFormat),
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
    let most = styles.xray.as_ref().map(|xray| xray.lines);
    let (x_ends, x_scale) = ends(context, id, x, &xs, (zero_of(id, &plane.x().kind)?, most))?;
    let (y_ends, y_scale) = ends(context, id, y, &ys, (zero_of(id, &plane.y()[0].kind)?, most))?;
    let Some(halo) = halo else {
        return Err(diag::err_scatter_frame_halo(id));
    };
    let (symbols, key) = series_ink(id, plane, symbols, planned)?;
    let key_max_width = plane.naming().authored.style.base.label.max_width;
    // The x-ray prints the point under the pointer on each frame line, in full: a point with nothing else to say takes no card.
    let locale = &context.number_locale;
    let points = match styles.xray.as_ref().filter(|xray| xray.on_hover) {
        Some(_) => datums
            .iter()
            .zip(xs.iter().zip(&ys))
            .map(|(datum, (xv, yv))| {
                let (x_text, y_text) = (x.hover.1.paint_hover(locale, *xv)?, y.hover.1.paint_hover(locale, *yv)?);
                // A row the frame prints: an axis' title over that axis' value.
                let printed = |entry: &TooltipEntry| (entry.title == x.hover.0 && entry.value == x_text) || (entry.title == y.hover.0 && entry.value == y_text);
                let unsaid = Tooltip { heads: datum.tooltip.heads.clone(), entries: datum.tooltip.entries.iter().filter(|entry| !printed(entry)).cloned().collect() };
                // A box that opens for anything says everything: the two values join the series' name.
                let card = if unsaid.text().is_empty() { &unsaid } else { &datum.tooltip };
                Ok(FramePoint { x: x_text, y: y_text, unsaid: card.text() })
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?,
        None => Vec::new(),
    };
    Ok(RangeFrame { x: x_ends, y: y_ends, halo, symbols, key, key_max_width, points, scale: (x_scale, y_scale), names: None })
}

/// The zero verdict the plane bound for a framed axis: the author's pin, else the smart-zero law.
fn zero_of(id: &str, kind: &ScaleKind) -> Result<Zero, Diagnostic> {
    match kind {
        ScaleKind::Linear(value) => Ok(value.domain.zero),
        _ => Err(diag::err_internal(format!("chart {id}: a range frame's axis has no value scale"))),
    }
}

/// The x-ray's gridlines over `(from, to)`: d3's ticks within the data's `extent`, at the largest count that keeps some
/// strictly inside and at most `most` of those (else at d3's default count, which layout thins as it thins every x-ray
/// scale), with that count's step. An end of the data that is a step takes its gridline too, and counts against nothing.
fn grid((from, to): (f64, f64), extent: (f64, f64), most: usize) -> (Vec<f64>, usize) {
    #[expect(clippy::disallowed_methods, reason = "gap: x-ray gridlines should come from plot::domain's step picker")]
    let ticks = |count: usize| d3rs::ticks::d3_ticks(from, to, count);
    let inside = |count: usize| ticks(count).iter().filter(|value| extent.0 < **value && **value < extent.1).count();
    let count = (1..=10).rev().find(|&count| (1..=most).contains(&inside(count))).unwrap_or(10);
    (ticks(count).into_iter().filter(|value| extent.0 <= *value && *value <= extent.1).collect(), count)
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

/// A framed axis's domain, the rule behind each end, and the x-ray's ticks on it.
type FrameDomain = ((f64, f64), Decided, Vec<f64>);

/// The domain of a framed axis over the values `(lo, hi)`, the rule behind each end and the x-ray's ticks. The values are
/// joined to zero where the axis's smart-zero verdict includes it or they are one, then rounded clear of the data as every
/// scatter's fitted domain is (`nice_clear_of_data`, count 10). Under the x-ray (`most`: the grid's count) the end nearer a
/// dropped zero rounds at the grid's count instead, so that plot edge is a gridline's place. An authored pair must contain
/// the values and already end on ticks.
fn domain(id: &str, axis: &Framed<'_>, (lo, hi): (f64, f64), (verdict, most): (Zero, Option<usize>)) -> Result<FrameDomain, Diagnostic> {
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
        let ticks = most.map_or_else(Vec::new, |most| grid(pair, (lo, hi), most).0);
        return if crate::plot::domain::nice_ends(pair.0, pair.1) == pair { Ok((pair, authored, ticks)) } else { needs("`scale.continuous.domain` does not end on ticks") };
    }
    // One value has no range to fit: it joins zero unless the author turned zero off.
    let zero = matches!(verdict, Zero::Anchored | Zero::Pinned(true)) || (lo == hi && verdict != Zero::Pinned(false));
    let (from, to) = if zero { (lo.min(0.0), hi.max(0.0)) } else { (lo, hi) };
    let fit = |count: usize| crate::plot::domain::nice_clear_of_data(from, to, (lo, hi), count, None);
    let mut domain = fit(10);
    let (mut ticks, mut below, mut above) = (Vec::new(), false, false);
    if let Some(most) = most.filter(|_| from < to) {
        let count;
        (ticks, count) = grid((from, to), (lo, hi), most);
        // The end nearer zero, where zero is dropped, stands on the grid's own step: its gridline is the frame's base.
        (below, above) = (!zero && lo > 0.0, !zero && hi < 0.0);
        if below {
            domain.0 = fit(count).0;
        }
        if above {
            domain.1 = fit(count).1;
        }
    }
    let niced = crate::plot::domain::nice_ends(from, to);
    let end = |value: f64, niced: f64, grid: bool| match value {
        0.0 if zero => End::Zero,
        _ if grid || value != niced => End::ClearOfData,
        _ => End::Niced,
    };
    let (lo, hi) = domain;
    Ok((domain, Decided { low: end(lo, niced.0, below), high: end(hi, niced.1, above), step: StepBy::Unticked }, ticks))
}

/// What a framed axis over `values` stands on and says at its two ends, and the x-ray's scale on it.
fn ends(context: &Context, id: &str, axis: &Framed<'_>, values: &[f64], zero: (Zero, Option<usize>)) -> Result<(FrameEnds, FrameTicks), Diagnostic> {
    let extent = values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    let (domain, decided, ticks) = domain(id, axis, extent, zero)?;
    if domain.0 == domain.1 {
        return Err(diag::err_scatter_frame_one_value(id, axis.name));
    }
    let labels: [String; 2] = spelled(context, axis, &[extent.0, extent.1])?.try_into().map_err(|_| diag::err_internal("two ends print as two labels"))?;
    let scale = ticks.iter().copied().zip(spelled(context, axis, &ticks)?).collect();
    Ok((FrameEnds { domain, extent, labels, decided }, scale))
}

/// Values on a framed axis as one set: each in the authored format, else at the end-value figures.
fn spelled(context: &Context, axis: &Framed<'_>, values: &[f64]) -> Result<Vec<String>, Diagnostic> {
    let locale = &context.number_locale;
    match axis.format {
        Some(authored) => values.iter().map(|&value| authored.paint_tick(locale, value)).collect(),
        None if values.is_empty() => Ok(Vec::new()),
        None => resolve_format_parts(&AuthoredFormat::named("number"), Formats::new(locale, None))?.paint_ends(locale, values),
    }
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
