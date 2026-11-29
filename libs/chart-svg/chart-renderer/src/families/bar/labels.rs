//! Value labels: where they sit, the ink they take and whether they fit.

use crate::common::{MarkLabels, format_mark_label};
use board_model::style::marks::LabelAnchor;
use ::bind::rows::{row_num, row_str};
use crate::families::cartesian::{BandScale};
use d3rs::scale::Continuous;
use crate::families::span::RangedBars;
use ::layout::plot::annotation::DataMark;
use ::layout::plot::placement::{EPS, Obstacle};
pub(super) use ::layout::plot::layer_labels::LayerCaptions;
use crate::vega_fit;

use measure::FontBook;
pub(super) use ::layout::plot::bar_labels::category_clearance;
use ::bind::bound::SpanLabel;
use ::layout::plot::bar_labels::{LABEL_FIT_PADDING, Outside, other_side_of_the_bar_end, LabelFace, LabelSpot, anchor_value, resolved_position, segment_anchor, horizontal_offset, LabelSide, inside_bar, label_box, label_need, label_node, label_spot, plain_label_place};
use ::layout::pattern::LabelOn;
use scene::{Attrs, Node, Role};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

use super::BarResolved;
use super::domain::SegmentSpans;

/// The position `_build_bar_text_layer` resolves: unset is `above`, and a
/// stacked `above` folds to `top` — the label sits inside its own segment, not
/// past the whole stack.
pub(super) fn label_position(ml: &MarkLabels, stacked: bool) -> &str {
    resolved_position(ml.position.as_deref().unwrap_or("above"), stacked)
}

/// A horizontal-bar value label's own offset/alignment for its position
/// (`BAR_POS_MAP_HORIZONTAL`) — shared so a value label's measured ink (the
/// fit closure, which needs these numbers ahead of paint) and its painted
/// position (`mark_labels`) cannot diverge.
/// Returns `(dx, dy, align)`: `dx`/`dy` are an authored `ml.dx`/`ml.dy`
/// override over the position's own default; `align` is
/// `vega_fit::text_ink`'s alignment ("left"/"right"/"center"), which also
/// selects `mark_labels`'s SVG `text-anchor` ("left" → "start", "right"
/// → "end", "center" → "middle").
pub(super) fn horizontal_mark_label_offset(
    ml: &MarkLabels,
    stacked: bool,
) -> Result<(f64, f64, &'static str), String> {
    let other = label_position(ml, stacked);
    horizontal_offset(other, (ml.dx, ml.dy)).ok_or_else(|| format!("bar: mark labels position {other:?} is not a position"))
}

/// One value label's anchor and the tooltip description its datum carries.
pub(super) struct LabelPoint {
    /// The band-axis coordinate the label centers on.
    pub(super) center: f64,
    /// Where the label's baseline anchors along the measure axis: the bar's
    /// own end pixel for "above"/"top", HALF the value's pixel for "middle"
    /// (`_build_bar_text_layer`'s non-stacked `middle` branch:
    /// `datum[y_field] / 2`), and a stacked segment's own end or midpoint
    /// (`stacked_label_points`).
    pub(super) extent: f64,
    /// The datum's aria-label, byte-identical to its bar's
    /// (`bar_datum_aria`); `None` when the bar wires none.
    pub(super) aria: Option<String>,
    /// The fill of the bar this label names, set only where the text mark
    /// inherits the outer color channel (a grouped bar's outside label): an
    /// unpinned text color is then the series color.
    pub(super) series_fill: Option<String>,
    /// The fit test blanked the text: the mark stays, empty (Vega writes
    /// a self-closed `<text/>`), so its aria-label still twins the datum.
    pub(super) blank: bool,
    pub(super) side: Option<LabelSide>,
    /// The bar's drawn `(base, tip)` along the measure axis, in pixels clamped to the plot:
    /// where a label blocked by a layer line can go past the bar's other end.
    pub(super) ends: Option<(f64, f64)>,
    /// A stack's segment below its outermost one: it has no outside to move its label to, so the
    /// label keeps its place in the segment.
    pub(super) inner_segment: bool,
    /// How a ranged bar's label reads its span; `None` on any other bar.
    pub(super) span: Option<SpanLabel>,
    /// The printed text (`LabelSpec::text`).
    pub(super) text: String,
    /// The datum's link, which wraps its label.
    pub(super) href: Option<String>,
    /// The bar this label names recedes, so the label does with it.
    pub(super) recede: Option<crate::selected::Recede>,
    /// The label's ink box, plot-relative: what the text node carries as its measured box.
    /// `None` in a genuine-zero layer that labels nothing at this size, and on an off-the-chart bar.
    pub(super) ink: Option<vega_fit::Bounds>,
    /// A conditional rule's font color and weight for this label.
    pub(super) font_color: Option<String>,
    pub(super) font_weight: Option<String>,
    /// What the label takes where it sits over its bar's fill.
    pub(super) on: LabelOn,
    /// The rectangle of the bar this label names, plot-relative.
    pub(super) rect: Option<vega_fit::Bounds>,
}

/// The text a value label prints for `value` (a ranged bar's `span` reading
/// leads a change with its sign).
pub(super) fn label_text(ml: &MarkLabels, is_house: bool, value: f64, span: Option<SpanLabel>) -> Result<String, String> {
    let paint = |v: f64| format_mark_label(ml.format.as_ref(), v, is_house).map_err(|e| format!("bar: {e}"));
    let magnitude = paint(value)?;
    Ok(match span.and_then(SpanLabel::lead) {
        Some(sign) => format!("{sign}{magnitude}"),
        None if value != 0.0 && !has_nonzero_digit(&magnitude) => {
            // Too small for the format's digits: the smallest step it can show as a bound, never a bare zero.
            let first = value.abs().log10().ceil() as i32;
            let mut step = None;
            for k in first..first + 40 {
                let text = paint(10_f64.powi(k).copysign(value))?;
                if has_nonzero_digit(&text) {
                    step = Some(text);
                    break;
                }
            }
            let step = step.ok_or_else(|| format!("bar: no step of the label format paints a nonzero digit for {value}"))?;
            format!("{}{step}", if value > 0.0 { '<' } else { '>' })
        }
        None => magnitude,
    })
}

fn has_nonzero_digit(text: &str) -> bool {
    text.chars().any(|c| ('1'..='9').contains(&c))
}

/// What turns a row into a value label (`_build_bar_text_layer`): the
/// position it resolves to, where that anchors on the measure axis, and the
/// text it prints.
pub(super) struct LabelSpec {
    pub(super) ml: MarkLabels,
    pub(super) position: String,
    pub(super) is_house: bool,
    /// `labels_draw_text`: `labels.field` names a column with a non-number
    /// value, so every value prints verbatim.
    pub(super) field_is_text: bool,
    /// The layer's mean measure, which `middle_aligned` halves (a
    /// `joinaggregate` over every row of the layer).
    pub(super) mean: f64,
    /// Set on the labels of a colorless bar with ribbons: its bars are stages.
    pub(super) funnel: Option<FunnelLabels>,
}

/// The label law of bars joined by ribbons: `percent_of_first` reads against the first stage,
/// `percent_of_previous` against the stage before, and a `middle` label centers on its mark or,
/// where it does not fit, sits just outside the mark's right edge. A percent whose divisor is 0
/// or absent is undefined, so only a template that names it errs.
#[derive(Clone)]
pub(super) struct FunnelLabels {
    /// The first stage's value, the divisor of `percent_of_first`.
    pub(super) first: Option<f64>,
    pub(super) cat_field: String,
    /// Each stage's divisor for `percent_of_previous`: the stage before's value or, for the
    /// first stage, its own value. A stage whose divisor is 0 or absent has no entry.
    pub(super) previous: HashMap<String, f64>,
    pub(super) band_width: f64,
    pub(super) max_size: Option<f64>,
}

impl LabelSpec {
    pub(super) fn new(
        ml: &MarkLabels,
        stacked: bool,
        is_house: bool,
        rows: &[serde_json::Map<String, Value>],
        y_field: &str,
    ) -> Self {
        let field_is_text = ml.field_is_text(rows);
        let measures: Vec<f64> = rows.iter().filter_map(|row| row_num(row, y_field)).collect();
        let mean = if measures.is_empty() { 0.0 } else { measures.iter().sum::<f64>() / measures.len() as f64 };
        LabelSpec { ml: ml.clone(), position: label_position(ml, stacked).to_string(), is_house, field_is_text, mean, funnel: None }
    }

    /// The measure value a non-stacked label anchors at: the bar end for
    /// `above`/`top`, half of it for `middle`, the baseline for `bottom`, and
    /// half the layer's mean for `middle_aligned`.
    pub(super) fn anchor(&self, value: f64) -> f64 {
        anchor_value(&self.position, value, self.mean)
    }

    /// The measure-axis pixel of a non-stacked label, clamped to the plot.
    pub(super) fn extent(&self, value: f64, position: impl Fn(f64) -> f64, plot_extent: f64) -> f64 {
        position(self.anchor(value)).clamp(0.0, plot_extent)
    }

    /// The `labels.template` text of `row`: its columns, `value`, and on a funnel
    /// `percent_of_first` and `percent_of_previous`.
    fn templated(&self, source: &str, row: Option<&serde_json::Map<String, Value>>, value: f64) -> Result<String, String> {
        let row = row.ok_or("bar: a label template needs the row it labels")?;
        let mut names = vec![("value", value)];
        if let Some(funnel) = &self.funnel {
            if let Some(first) = funnel.first {
                names.push(("percent_of_first", value / first));
            }
            if let Some(previous) = funnel.previous.get(row_str(row, &funnel.cat_field).as_str()) {
                names.push(("percent_of_previous", value / previous));
            }
        }
        ::bind::value_labels::template_line("bar", source, row, &names)
    }

    /// `(text, blank)` of `row`'s label. `labels.field` prints that column —
    /// formatted when every value is a number, verbatim when any is text,
    /// blank where it is null (`_house_register_text_encoding`'s `condition`);
    /// otherwise the formatted measure `value`.
    pub(super) fn text(
        &self,
        row: Option<&serde_json::Map<String, Value>>,
        value: f64,
        span: Option<SpanLabel>,
    ) -> Result<(String, bool), String> {
        if let Some(source) = &self.ml.template {
            return Ok((self.templated(source, row, value)?, false));
        }
        if self.ml.field.is_none() {
            return Ok((label_text(&self.ml, self.is_house, value, span)?, false));
        }
        self.ml.field_text(self.is_house, self.field_is_text, row, value).map_err(|e| format!("bar: {e}"))
    }
}

/// What only the drawing of a row's bar knows about its label: the datum's
/// description and, where the text mark inherits the color channel, the fill.
#[derive(Default)]
pub(super) struct LabelDecor {
    pub(super) aria: Option<String>,
    pub(super) fill: Option<String>,
    /// A conditional rule's `marks.text.font` for this bar's label.
    pub(super) color: Option<String>,
    pub(super) weight: Option<String>,
    /// What a label over this bar's fill takes.
    pub(super) on: LabelOn,
    /// The bar's drawn rectangle, plot-relative: the mark a ground stays inside.
    pub(super) rect: Option<vega_fit::Bounds>,
    /// The label keeps the aria it would have without a decor: this decor only carries paint.
    pub(super) paint_only: bool,
}

pub(super) type LabelDecors = HashMap<(String, String), LabelDecor>;

/// One value label before any geometry: where it anchors on the measure axis
/// and what it prints.
pub(super) struct LabelSite {
    pub(super) cat: String,
    /// The measure value that anchors the label (`LabelSpec::anchor`, or the
    /// segment's midpoint, or a span's anchor).
    pub(super) at: f64,
    pub(super) slot: Option<usize>,
    /// The measure the label prints and the fit test reads: the row's, a
    /// span's change, or the stack total.
    pub(super) value: f64,
    /// The row's own measure, which the datum's description names.
    pub(super) raw: f64,
    pub(super) span: Option<SpanLabel>,
    /// A stacked segment's or ranged span's `(base, tip)` in measure units: the drawn ends, nearer the
    /// baseline first, which its label must fit inside.
    pub(super) segment: Option<(f64, f64)>,
    /// The segment ends its stack in its own direction, so a label too big for it has an outside to flip to.
    pub(super) outermost: bool,
    /// The measure value where the bar is drawn to in the value's direction, which a label too big
    /// for its bar flips just past. A bar from zero ends at its value; a centered one at its span's end.
    pub(super) tip: f64,
    pub(super) text: String,
    /// The mark exists but prints nothing: `labels.field` is null here, or a
    /// genuine-zero label on a nonzero row.
    pub(super) blank: bool,
    /// `(category, series)` of the bar this label names, for its decor.
    pub(super) key: (String, String),
    /// The datum's link, which wraps its label like its bar.
    pub(super) href: Option<String>,
    /// The bar runs off the chart: its mark stays, empty, but bounds nothing, since the bar adds
    /// no ink past the plot.
    pub(super) off_chart: bool,
}

/// `label_points`'s row walk: `place(row, category, value)` returns the row's
/// site, or `None` for a row that owns none. Built from the rows directly,
/// never a category domain: a bar-type layer's union domain can carry bands
/// `rows` has no entry for, and a plain lookup keyed on the domain can't tell
/// "no row" from "a genuine 0".
pub(super) fn label_sites<'a>(
    rows: impl IntoIterator<Item = &'a serde_json::Map<String, Value>>,
    (cat_field, y_field): (&str, &str),
    link: Option<&crate::href::DatumLink>,
    mut place: impl FnMut(&serde_json::Map<String, Value>, &str, f64) -> Result<Option<LabelSite>, String>,
) -> Result<Vec<LabelSite>, String> {
    let mut sites = Vec::new();
    for (row, val) in ::bind::rows::valued_rows(rows, y_field) {
        if let Some(mut site) = place(row, &row_str(row, cat_field), val)? {
            site.href = link.map(|link| link.href(row)).transpose()?;
            sites.push(site);
        }
    }
    Ok(sites)
}

/// The sites of the single-series shapes: one label per row at its band's
/// center.
pub(super) fn plain_sites<'a>(
    rows: impl IntoIterator<Item = &'a serde_json::Map<String, Value>>,
    fields: (&str, &str),
    link: Option<&crate::href::DatumLink>,
    spec: &LabelSpec,
    ranged: Option<&RangedBars>,
    // A colorless centered bar's label sits on its drawn span, not on a bar that starts at zero.
    centered: Option<&SegmentSpans>,
) -> Result<Vec<LabelSite>, String> {
    label_sites(rows, fields, link, |row, cat, val| {
        let drawn = centered.and_then(|spans| spans.get(&(cat.to_string(), String::new())));
        let drawn_end = drawn.map(|seg| if val < 0.0 { seg.start } else { seg.end });
        let mut span_ends = None;
        let (at, value, span) = match ranged {
            None => match drawn {
                Some(seg) if spec.position == "middle" => ((seg.start + seg.end) / 2.0, val, None),
                Some(_) if matches!(spec.position.as_str(), "above" | "top") => (drawn_end.expect("a drawn span has an end"), val, None),
                _ => (spec.anchor(val), val, None),
            },
            Some(rb) => {
                let start = rb.starts.get(&(cat.to_string(), String::new())).copied();
                let start = start.ok_or_else(|| format!("bar: no start for category {cat:?}"))?;
                // A date span never starts at zero: its start is a date, and it prints its length.
                let (magnitude, numeric) = SpanLabel::of(start, val);
                let span = if rb.is_date() { SpanLabel::Change { rises: val >= start } } else { numeric };
                span_ends = Some((start, val));
                (span.anchor(&spec.position, start, val), magnitude, Some(span))
            }
        };
        let (mut text, blank) = spec.text(Some(row), value, span)?;
        if let (Some(rb), None) = (ranged.filter(|rb| rb.is_date()), spec.ml.field.as_ref()) {
            let start = rb.starts[&(cat.to_string(), String::new())];
            text = rb.duration_text(start, val)?;
        }
        let funnel_segment = centered
            .filter(|_| spec.funnel.is_some())
            .and_then(|spans| spans.get(&(cat.to_string(), String::new())))
            .map(|seg| (seg.start, seg.end));
        let segment = span_ends.or(funnel_segment);
        Ok(Some(LabelSite {
            cat: cat.to_string(),
            at,
            slot: None,
            value,
            raw: val,
            span,
            segment,
            outermost: false,
            tip: drawn_end.unwrap_or(val),
            text,
            blank,
            key: (cat.to_string(), String::new()),
            href: None,
            off_chart: false,
        }))
    })
}

/// The sites of a stacked or grouped bar's labels, one per row that owns a
/// span: `top`/`above` at the segment end, `middle` at its midpoint.
/// Production's mark order follows `rows` — except a stacked `middle`, whose
/// layer carries no stack of its own, so the outer `order` channel sorts its
/// marks by series rank (`rank_order`).
#[allow(clippy::too_many_arguments)]
pub(super) fn segment_sites(
    spans: &SegmentSpans,
    rows: &[serde_json::Map<String, Value>],
    fields: (&str, &str),
    link: Option<&crate::href::DatumLink>,
    color_field: &str,
    spec: &LabelSpec,
    rank_order: Option<&[String]>,
    ranged: bool,
) -> Result<Vec<LabelSite>, String> {
    let ordered: Vec<&serde_json::Map<String, Value>> = match rank_order {
        Some(order) => order
            .iter()
            .flat_map(|series| rows.iter().filter(move |row| row_str(row, color_field) == *series))
            .collect(),
        None => rows.iter().collect(),
    };
    let mut sites = label_sites(ordered, fields, link, |row, cat, row_value| {
        let key = (cat.to_string(), row_str(row, color_field));
        let Some(span) = spans.get(&key) else { return Ok(None) };
        let value = row_value;
        // A stack stores a falling segment low end first; its tip is the end farther from zero.
        // A ranged span runs from its start to its end, whichever way.
        let (base, tip) = if ranged || span.end.abs() >= span.start.abs() { (span.start, span.end) } else { (span.end, span.start) };
        let (at, value, label_span) = if ranged {
            let (magnitude, label_span) = SpanLabel::of(span.start, span.end);
            (label_span.anchor(&spec.position, span.start, span.end), magnitude, Some(label_span))
        } else {
            (segment_anchor(&spec.position, (base, tip), spec.mean), value, None)
        };
        let (text, blank) = spec.text(Some(row), value, label_span)?;
        Ok(Some(LabelSite {
            cat: cat.to_string(),
            at,
            slot: span.slot,
            value,
            raw: row_value,
            span: label_span,
            segment: Some((base, tip)),
            outermost: false,
            tip,
            text,
            blank,
            key,
            href: None,
            off_chart: false,
        }))
    })?;
    // A segment is outermost when no other segment of its category reaches farther in the same
    // direction; an empty segment is never a tip, except the last one of a stack that draws nothing,
    // whose zero has no segment to sit on.
    let mut tips: HashMap<(String, Option<usize>, bool), f64> = HashMap::new();
    for site in &sites {
        if let Some((base, tip)) = site.segment.filter(|(base, tip)| base != tip) {
            let falls = tip < base;
            tips.entry((site.cat.clone(), site.slot, falls))
                .and_modify(|far| *far = if falls { far.min(tip) } else { far.max(tip) })
                .or_insert(tip);
        }
    }
    for site in &mut sites {
        site.outermost = site.segment.is_some_and(|(base, tip)| base != tip && tips[&(site.cat.clone(), site.slot, tip < base)] == tip);
    }
    let draws = |cat: &str, slot| tips.contains_key(&(cat.to_string(), slot, false)) || tips.contains_key(&(cat.to_string(), slot, true));
    let mut seen = std::collections::HashSet::new();
    for site in sites.iter_mut().rev() {
        if site.segment.is_some() && !draws(&site.cat, site.slot) && seen.insert((site.cat.clone(), site.slot)) {
            site.outermost = true;
        }
    }
    Ok(sites)
}

/// The stack-total label's sites (`_build_bar_total_label_layer`): a
/// `joinaggregate` sum prints the category's total at the stack's top. One mark
/// per category, taken from the stack's first row by series rank: every row of
/// a stack shares that position, so more marks would overprint.
pub(super) fn total_sites(
    spans: &SegmentSpans,
    totals: &HashMap<String, f64>,
    rows: &[serde_json::Map<String, Value>],
    fields: (&str, &str),
    link: Option<&crate::href::DatumLink>,
    color_field: &str,
    rank_order: &[String],
    spec: &LabelSpec,
) -> Result<Vec<LabelSite>, String> {
    let ranked = rank_order
        .iter()
        .flat_map(|series| rows.iter().filter(move |row| row_str(row, color_field) == *series));
    let mut stacks_marked = HashSet::new();
    label_sites(ranked, fields, link, |row, cat, _| {
        let key = (cat.to_string(), row_str(row, color_field));
        let Some(span) = spans.get(&key) else { return Ok(None) };
        if !stacks_marked.insert(cat.to_string()) {
            return Ok(None);
        }
        let total = totals
            .get(cat)
            .copied()
            .ok_or_else(|| format!("bar: internal error — no stacked total for category {cat:?}"))?;
        let (text, blank) = spec.text(Some(row), total, None)?;
        Ok(Some(LabelSite { cat: cat.to_string(), at: total, slot: span.slot, value: total, raw: total, span: None, segment: None, outermost: false, tip: total, text, blank, key, href: None, off_chart: false }))
    })
}

/// The geometry a value label's site resolves against: the band axis, the
/// measure scale, and the plot extent that clamps a label to its rect.
pub(super) struct LabelGeometry<'a> {
    pub(super) band: &'a BandScale,
    /// A site's category, its band's own start and its slot to the label's band-axis center.
    pub(super) center: &'a dyn Fn(&str, f64, Option<usize>) -> f64,
    pub(super) linear: &'a Continuous,
}

/// What `value_label_layers` reads: the chart's rows, spans and label slots.
pub(super) struct LabelBuild<'a> {
    pub(super) r: &'a BarResolved,
    pub(super) rows: &'a [serde_json::Map<String, Value>],
    /// The rows a colorless bar labels, in the order the arm paints them.
    pub(super) plain_rows: &'a [&'a serde_json::Map<String, Value>],
    pub(super) cat_field: &'a str,
    /// The drawn category axis, which `labels.visible` anchors rank the rows on.
    pub(super) cat_domain: &'a [String],
    pub(super) val_field: &'a str,
    pub(super) color_field: Option<&'a str>,
    pub(super) is_grouped: bool,
    pub(super) is_stacked: bool,
    pub(super) horizontal: bool,
    pub(super) spans: &'a SegmentSpans,
    /// Where a centered stack's labels sit, which is not where its bars are.
    pub(super) label_spans: Option<&'a SegmentSpans>,
    pub(super) series_order: &'a [String],
    pub(super) totals: &'a HashMap<String, f64>,
    /// The genuine-zero label's slot, used when no value label is authored.
    pub(super) zero_text: Option<&'a MarkLabels>,
    /// A date-ranged bar's spans, when its authored labels print them.
    pub(super) span: Option<&'a RangedBars>,
    pub(super) fonts: &'a FontBook,
    pub(super) board_style: Option<&'a crate::BoardStyle>,
    pub(super) link: Option<&'a crate::href::DatumLink<'a>>,
}

/// The drawn category axis in time order, a time axis's own rank (not the drawn
/// order, which a horizontal bar sorts by value). `None` on a categorical axis.
fn chronological_axis(b: &LabelBuild) -> Result<Option<Vec<String>>, String> {
    let dates: Vec<&str> = b.cat_domain.iter().map(String::as_str).collect();
    let mut chronological = b.cat_domain.to_vec();
    if ::bind::temporal::x_is_standard_date(&b.r.column_types, b.cat_field, &dates)? {
        let mut axis = ::bind::time_axis::TimeAxis::new(Default::default(), HashMap::new());
        for date in &dates {
            axis.add(date).map_err(|e| e.diagnostic(&b.r.id, b.cat_field, "bar").to_string())?;
        }
        axis.sort_by_instant(&mut chronological);
        return Ok(Some(chronological));
    }
    if ::bind::rows::is_year_shaped(&b.r.column_types, b.rows, b.cat_field)? {
        // A year-shaped integer axis is a time axis: its years order numerically.
        let mut years = chronological
            .iter()
            .map(|c| c.parse::<i32>().map(|y| (y, c.clone())).map_err(|_| format!("bar: category {c:?} is no year on a year axis")))
            .collect::<Result<Vec<_>, _>>()?;
        years.sort();
        return Ok(Some(years.into_iter().map(|(_, c)| c).collect()));
    }
    Ok(None)
}

/// The category axis anchors rank on: the time axis, or the drawn order on a
/// categorical axis, which has no `first` or `last` bar.
fn anchor_axis(anchors: &[LabelAnchor], b: &LabelBuild) -> Result<Vec<String>, String> {
    match chronological_axis(b)? {
        Some(axis) => Ok(axis),
        None if anchors.iter().any(|a| matches!(a, LabelAnchor::First | LabelAnchor::Last)) => {
            Err("bar: labels.visible \"first\" and \"last\" need a time axis on a bar chart; a categorical axis has no first or last bar".into())
        }
        None => Ok(b.cat_domain.to_vec()),
    }
}

/// The sites whose category `anchors` pick from `values`, each category's one
/// value. The compile stage refuses a grouped bar, so no category holds two.
fn anchored_categories(sites: Vec<LabelSite>, values: impl Iterator<Item = (String, f64)>, anchors: &[LabelAnchor], b: &LabelBuild) -> Result<Vec<LabelSite>, String> {
    let axis = anchor_axis(anchors, b)?;
    let rank: HashMap<&str, usize> = axis.iter().enumerate().map(|(at, c)| (c.as_str(), at)).collect();
    let points: Vec<(String, usize, f64)> = values.filter_map(|(cat, v)| rank.get(cat.as_str()).map(|at| (String::new(), *at, v))).collect();
    let anchored = ::bind::value_labels::anchored_points(anchors, &points);
    Ok(sites.into_iter().filter(|s| rank.get(s.cat.as_str()).is_some_and(|at| anchored.contains(&(String::new(), *at)))).collect())
}

/// A stacked bar's anchors: the totals of the stacks they pick, printed above
/// each stack in the value labels' own format and font.
fn anchored_total_layer(ml: &MarkLabels, b: &LabelBuild) -> Result<LabelLayer, String> {
    let total = MarkLabels { position: Some("above".into()), anchors: Vec::new(), template: None, ..ml.clone() };
    let spec = LabelSpec::new(&total, false, b.r.style.label_is_house, b.rows, b.val_field);
    let color = b.color_field.expect("is_stacked implies color");
    let sites = total_sites(b.spans, b.totals, b.rows, (b.cat_field, b.val_field), b.link, color, b.series_order, &spec)?;
    let sites = anchored_categories(sites, b.totals.iter().map(|(c, t)| (c.clone(), *t)), &ml.anchors, b)?;
    LabelLayer::new(spec, sites, b.horizontal, false, false, false, true, b.fonts, b.board_style)
}

/// A bar's value-label layers, one law for both orientations: the authored
/// (or genuine-zero) label layer, then the stack-total layer.
pub(super) fn value_label_layers(b: &LabelBuild) -> Result<Vec<LabelLayer>, String> {
    let r = b.r;
    let authored = r.style.mark.labels.as_ref().filter(|ml| ml.visible && r.wide_measures.is_empty());
    let mut layers = Vec::new();
    if let Some(ml) = authored.filter(|ml| b.is_stacked && !ml.anchors.is_empty()) {
        layers.push(anchored_total_layer(ml, b)?);
    } else if let Some(ml) = authored.or(b.zero_text) {
        let zero_only = authored.is_none();
        let mut spec = LabelSpec::new(ml, b.is_stacked, r.style.label_is_house && !zero_only, b.rows, b.val_field);
        if r.style.mark.ribbons.visible() && !zero_only && b.color_field.is_none() {
            let (first, previous) = funnel_stages(b)?;
            spec.funnel = Some(FunnelLabels {
                first,
                cat_field: b.cat_field.to_string(),
                previous,
                band_width: r.style.mark.band_width,
                max_size: r.style.mark.max_size,
            });
        }
        let sites = match b.color_field.filter(|_| b.is_grouped) {
            Some(color) => segment_sites(
                b.label_spans.unwrap_or(b.spans),
                b.rows,
                (b.cat_field, b.val_field),
                b.link,
                color,
                &spec,
                (b.is_stacked && spec.position == "middle").then_some(b.series_order),
                b.span.is_some(),
            )?,
            None => plain_sites(
                b.plain_rows.iter().copied(),
                (b.cat_field, b.val_field),
                b.link,
                &spec,
                b.span,
                b.label_spans,
            )?,
        };
        let sites = if ml.anchors.is_empty() {
            sites
        } else {
            let mut values = Vec::new();
            for row in b.rows {
                if let Some(v) = row_num(row, b.val_field) {
                    values.push((row_str(row, b.cat_field), v));
                }
            }
            anchored_categories(sites, values.into_iter(), &ml.anchors, b)?
        };
        layers.push(LabelLayer::new(
            spec,
            sites,
            b.horizontal,
            b.is_stacked,
            b.span.is_some(),
            zero_only,
            false,
            b.fonts,
            b.board_style,
        )?);
    }
    if b.is_stacked && r.style.mark.total_label.as_ref().is_some_and(|t| t.visible == Some(true)) {
        let total_label = r.style.mark.total_label.as_ref().expect("checked above").as_mark_labels()?;
        let spec = LabelSpec::new(&total_label, false, r.style.total_label_is_house, b.rows, b.val_field);
        let sites = total_sites(
            b.spans,
            b.totals,
            b.rows,
            (b.cat_field, b.val_field),
            b.link,
            b.color_field.expect("is_stacked implies color"),
            b.series_order,
            &spec,
        )?;
        layers.push(LabelLayer::new(spec, sites, b.horizontal, false, false, false, true, b.fonts, b.board_style)?);
    }
    Ok(layers)
}

/// The divisors of a funnel's bar labels: `FunnelLabels::first` and `FunnelLabels::previous`.
fn funnel_stages(b: &LabelBuild) -> Result<(Option<f64>, HashMap<String, f64>), String> {
    let value = |cat: &String| b.rows.iter().find(|row| row_str(row, b.cat_field) == *cat).and_then(|row| row_num(row, b.val_field));
    let values: Vec<Option<f64>> = b.cat_domain.iter().map(value).collect();
    if values.is_empty() {
        return Err("bar: a funnel has no stages".into());
    }
    let (first, previous) = ::bind::value_labels::stage_divisors(&values);
    let previous = previous.into_iter().map(|(at, divisor)| (b.cat_domain[at].clone(), divisor)).collect();
    Ok((first, previous))
}

/// One value-label layer: its sites, how they print, and where they sit.
pub(super) struct LabelLayer {
    pub(super) spec: LabelSpec,
    pub(super) font: LabelFont,
    pub(super) style: LabelStyle,
    pub(super) sites: Vec<LabelSite>,
    /// The printed text's measured width, per site.
    pub(super) widths: Vec<f64>,
    pub(super) stacked: bool,
    pub(super) ranged: bool,
    /// A genuine-zero label: its blank marks keep the bars' ink.
    pub(super) zero_only: bool,
    /// The stack-total layer, which no `data-dbt-value-label` group stamps.
    pub(super) total: bool,
    pub(super) horizontal: bool,
}

/// Where `LabelLayer::place` puts one site. `side` is `None` or `Some(Bare)`
/// where the label sits at its position's own spot; `Bare` paints in ink.
pub(super) struct LabelPlace {
    pub(super) center: f64,
    pub(super) extent: f64,
    pub(super) blank: bool,
    pub(super) side: Option<LabelSide>,
    pub(super) ends: Option<(f64, f64)>,
}

pub(super) use ::layout::plot::bar_labels::zero_label_blank;

/// How far the plain value labels of `layers` hang past the plot edge the
/// category axis sits on (`edge`), the plot being `ph` tall.
pub(super) fn label_hang(layers: &[LabelLayer], geom: &LabelGeometry, ph: f64, edge: crate::common::XEdge) -> f64 {
    layers
        .iter()
        .filter(|layer| !layer.total)
        .flat_map(|layer| layer.site_inks(geom))
        .map(|(_, ink)| match edge {
            crate::common::XEdge::Bottom => ink.y2 - ph,
            crate::common::XEdge::Top => -ink.y1,
        })
        .fold(0.0_f64, f64::max)
}

impl LabelLayer {
    pub(super) fn new(
        spec: LabelSpec,
        sites: Vec<LabelSite>,
        horizontal: bool,
        stacked: bool,
        ranged: bool,
        zero_only: bool,
        total: bool,
        fonts: &FontBook,
        board_style: Option<&crate::BoardStyle>,
    ) -> Result<Self, String> {
        let style = LabelStyle::new(&spec.ml, horizontal, stacked, board_style)?;
        let font = label_font(&spec.ml, board_style)?;
        let widths = sites
            .iter()
            .map(|site| if site.blank { Ok(0.0) } else { fonts.measure(&site.text, &font.family, font.size) })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(LabelLayer { spec, font, style, sites, widths, stacked, ranged, zero_only, total, horizontal })
    }

    /// Where a site's label sits, or `None` where its category has no band. A
    /// plain bar, a ranged span and the outermost segment of a stack follow
    /// `plain_label_place` measured on their own drawn extent, so a label too big
    /// for it flips past its tip; an inner stacked segment has no outside, so
    /// its label blanks where the segment is drawn shorter than the room the label
    /// needs, and a stack total never hides.
    pub(super) fn place(&self, site: &LabelSite, width: f64, geom: &LabelGeometry) -> Option<LabelPlace> {
        let band_x = geom.band.position(&site.cat)?;
        let center = (geom.center)(&site.cat, band_x, site.slot);
        let at = geom.linear.scale(site.at);
        let blank_at = |blank| Some(LabelPlace { center, extent: at, blank, side: None, ends: None });
        if site.blank {
            return blank_at(true);
        }
        if let (Some(funnel), Some((start, end)), "middle") = (&self.spec.funnel, site.segment, self.spec.position.as_str()) {
            return Some(self.funnel_place(funnel, (start, end), width, center, geom));
        }
        let inner = self.inner_segment(site);
        let inside = matches!(self.spec.position.as_str(), "top" | "middle" | "bottom");
        let need = label_need(self.horizontal, width, self.font.size);
        if let (true, Some((base, tip))) = (inner && inside, site.segment) {
            if (geom.linear.scale(tip) - geom.linear.scale(base)).abs() < need {
                return blank_at(true);
            }
        } else if inner || self.total {
            return blank_at(false);
        }
        let linear = geom.linear;
        let px = |v: f64| linear.scale(v);
        let range = (linear.range[0], linear.range[1]);
        if self.zero_only && zero_label_blank(&px, range, site.value) {
            return blank_at(true);
        }
        let (lo, hi) = (range.0.min(range.1), range.0.max(range.1));
        let (extent, side, ends) = match site.segment.filter(|_| self.ranged || self.stacked) {
            // A span or segment is measured from its own base, not from zero. An inner segment
            // has already passed its fit test and has no outside to flip to: it only takes its side.
            Some((base, tip)) => {
                let from_base = |v: f64| px(base + v);
                let need = if inner { 0.0 } else { need };
                // A change row's `top` label is centered on its span (`SpanLabel::anchor`), so it needs no end padding.
                let position = match (self.spec.position.as_str(), site.span) {
                    ("top", Some(SpanLabel::Change { .. })) => "middle",
                    (position, _) => position,
                };
                let (extent, side) = plain_label_place(position, tip - base, at, &from_base, range, need, tip - base, self.horizontal);
                // A ranged label's own position (`span_spot`) decides every placement but the flip.
                (extent, side.filter(|side| !self.ranged || matches!(side, LabelSide::Out(_))), (px(base).clamp(lo, hi), px(tip).clamp(lo, hi)))
            }
            None => {
                let (extent, side) = plain_label_place(&self.spec.position, site.value, at, &px, range, need, site.tip, self.horizontal);
                (extent, side, (px(0.0).clamp(lo, hi), px(site.tip).clamp(lo, hi)))
            }
        };
        Some(LabelPlace { center, extent, blank: false, side, ends: Some(ends) })
    }

    /// A funnel label centers on its bar; one that does not fit the bar's drawn width or thickness
    /// sits just past the bar's right edge.
    fn funnel_place(&self, funnel: &FunnelLabels, (start, end): (f64, f64), width: f64, center: f64, geom: &LabelGeometry) -> LabelPlace {
        let (a, b) = (geom.linear.scale(start), geom.linear.scale(end));
        let (left, right) = (a.min(b), a.max(b));
        let band = geom.band.bandwidth();
        let thickness = super::marks::capped_thickness((band * funnel.band_width).min(band), funnel.max_size);
        let fits = ::layout::plot::bar_labels::funnel_label_fits(right - left, thickness, width, self.font.size);
        if fits {
            LabelPlace { center, extent: (left + right) / 2.0, blank: false, side: None, ends: None }
        } else {
            LabelPlace { center, extent: right, blank: false, side: Some(LabelSide::Out(1.0)), ends: None }
        }
    }

    /// A stack's segment below its outermost one, which has no outside.
    fn inner_segment(&self, site: &LabelSite) -> bool {
        self.stacked && !self.total && !site.outermost
    }

    /// The points `mark_labels` paints, in site order. `decor` is each
    /// site's description and inherited fill.
    pub(super) fn points(
        &self,
        geom: &LabelGeometry,
        decors: &LabelDecors,
        selection: &crate::selected::Selection,
        plain_aria: impl Fn(&LabelSite) -> Result<Option<String>, String>,
    ) -> Result<Vec<LabelPoint>, String> {
        let mut points = Vec::with_capacity(self.sites.len());
        let silent = self.silent(geom);
        for (site, &width) in self.sites.iter().zip(&self.widths) {
            let Some(place) = self.place(site, width, geom) else { continue };
            let ink = (!silent && !site.off_chart).then(|| self.ink_of(site, width, &place));
            let LabelPlace { center, extent, blank, side, ends } = place;
            let decor = decors.get(&site.key);
            let (aria, series_fill) = match decor {
                Some(d) if !d.paint_only => (d.aria.clone(), d.fill.clone()),
                Some(d) => (plain_aria(site)?, d.fill.clone()),
                None => (plain_aria(site)?, None),
            };
            points.push(LabelPoint {
                center,
                extent,
                aria,
                series_fill,
                blank,
                side,
                ends,
                inner_segment: self.inner_segment(site),
                span: site.span,
                text: site.text.clone(),
                href: site.href.clone(),
                recede: selection.recede_of(site.href.as_deref()),
                ink,
                font_color: decor.and_then(|d| d.color.clone()),
                font_weight: decor.and_then(|d| d.weight.clone()),
                on: decor.map(|d| d.on.clone()).unwrap_or_default(),
                rect: decor.and_then(|d| d.rect),
            });
        }
        Ok(points)
    }

    /// A blanked mark keeps a zero-width box one line tall (`autosize: fit` bounds it), except
    /// an off-the-chart bar's, and except in a genuine-zero layer that labels nothing at this
    /// size, whose marks are all blank and move nothing.
    fn placements<'a>(
        &'a self,
        geom: &'a LabelGeometry,
    ) -> impl Iterator<Item = (&'a LabelSite, vega_fit::Bounds, Option<LabelSide>)> + 'a {
        let silent = self.silent(geom);
        self.sites.iter().zip(&self.widths).filter_map(move |(site, &width)| {
            if silent || site.off_chart {
                return None;
            }
            let place = self.place(site, width, geom)?;
            Some((site, self.ink_of(site, width, &place), place.side))
        })
    }

    fn silent(&self, geom: &LabelGeometry) -> bool {
        self.zero_only && self.sites.iter().zip(&self.widths).all(|(site, &width)| self.place(site, width, geom).is_none_or(|p| p.blank))
    }

    fn ink_of(&self, site: &LabelSite, width: f64, place: &LabelPlace) -> vega_fit::Bounds {
        let spot = label_spot((self.spec.ml.dx, self.spec.ml.dy), &self.style.position, self.style.horizontal_offset, place.center, place.extent, site.span, place.side);
        let w = if place.blank { 0.0 } else { width };
        vega_fit::text_ink(spot.x, spot.y, w, self.font.size, spot.align(), spot.baseline)
    }

    pub(super) fn site_inks<'a>(
        &'a self,
        geom: &'a LabelGeometry,
    ) -> impl Iterator<Item = (&'a LabelSite, vega_fit::Bounds)> + 'a {
        self.placements(geom).map(|(site, ink, _)| (site, ink))
    }

    /// `WARN-VALUE-LABELS-CROWD-WIDTH` over the labels this layer paints; `layer` is the authored
    /// layer index. A label drawn over its bar must also fit `bar_width(site)`. A horizontal bar
    /// passes none: its text runs along the bar, and `plain_label_place` flips it out when it
    /// does not fit. The stack-total and auto-zero layers are not the authored `labels` block.
    pub(super) fn warn_if_crowded(
        &self,
        chart_id: &str,
        layer: Option<usize>,
        geom: &LabelGeometry,
        bar_width: Option<&dyn Fn(&LabelSite) -> f64>,
    ) {
        if self.total || self.zero_only {
            return;
        }
        crate::common::warn_value_labels_crowd(
            chart_id,
            layer,
            self.placements(geom).map(|(site, ink, side)| {
                let drawn_over_bar = self.style.inside_bar && !matches!(side, Some(LabelSide::Out(_)));
                (ink, bar_width.filter(|_| drawn_over_bar).map(|width| width(site)))
            }),
        );
    }

    pub(super) fn ink(&self, geom: &LabelGeometry, b: &mut vega_fit::Bounds) {
        for (_, ink) in self.site_inks(geom) {
            b.union(&ink);
        }
    }
}

/// The band x's step geometry a layer's captions anchor against.
pub(super) fn step_band_of(band: &BandScale, cat_domain: &[String]) -> crate::families::layers::StepBand {
    let center = |cat: Option<&String>| {
        band.position(cat.expect("a painted layer has a category domain")).expect("a domain category has a band")
            + band.bandwidth() / 2.0
    };
    crate::families::layers::StepBand {
        bandwidth: band.bandwidth(),
        first: center(cat_domain.first()),
        last: center(cat_domain.last()),
    }
}

/// One layer's value-label ink in the vertical fit: its style, one item per
/// row, and its authored position (which picks its own axis once layers own one).
pub(super) struct LayerLabelFit<'a> {
    pub(super) style: crate::families::layers::LayerLabelStyle<'a>,
    pub(super) items: Vec<LayerLabelFitItem>,
    pub(super) layer: usize,
}

/// A layer row's measure, caption width, category and caption spot.
pub(super) struct LayerLabelFitItem {
    pub(super) val: f64,
    pub(super) width: f64,
    pub(super) cat: String,
    pub(super) spot: ::layout::plot::placement::CaptionSpot,
}

/// A value label's own font: `ml.font` over the chart's defaults.
pub(crate) struct LabelFont {
    pub family: String,
    pub size: f64,
    pub weight: String,
    /// `None` takes the position's own default ink.
    pub color: Option<String>,
    /// The board's text color: the ink a label takes before the ground it sits on moves it,
    /// when nothing authored or inherited names one.
    pub ink: String,
    /// The board's hex `style.roles.ink`, which no ink here moves.
    pub board_ink: Option<String>,
}

pub(crate) fn label_font(ml: &MarkLabels, board_style: Option<&crate::BoardStyle>) -> Result<LabelFont, String> {
    let f = ml.font.as_ref();
    let (family, size) = crate::common::value_label_face(f, board_style)?;
    let ink = crate::common::board_text_ink(board_style)?;
    Ok(LabelFont {
        family,
        size,
        weight: f.map(|f| f.weight_str()).unwrap_or_else(|| "400".into()),
        color: f.and_then(|f| f.color.clone()),
        ink,
        board_ink: board_style.and_then(|b| b.ink.clone()),
    })
}

/// The resolved look of one value-label layer: everything but the points.
pub(super) struct LabelStyle {
    pub(super) position: String,
    /// Its `color` is the authored `labels.font.color`; unset takes the
    /// position's default.
    pub(super) font: LabelFont,
    pub(super) font_style: Option<String>,
    /// `_build_bar_text_layer`'s `_INSIDE_BAR_POSITIONS` gate: a label painted
    /// OVER the bar's own ink (top/middle) defaults to the chart canvas color
    /// for legibility, unlike "above" (painted on the plot's own background,
    /// default `config.text.color`, or — where the text mark inherits the
    /// outer color channel — the series color).
    pub(super) inside_bar: bool,
    pub(super) horizontal_offset: Option<(f64, f64, &'static str)>,
}

impl LabelStyle {
    /// The horizontal branch's own offset/alignment table lives in
    /// `horizontal_mark_label_offset` (shared with the fit closure's ink).
    pub(super) fn new(
        ml: &MarkLabels,
        horizontal: bool,
        stacked: bool,
        board_style: Option<&crate::BoardStyle>,
    ) -> Result<Self, String> {
        let position = label_position(ml, stacked);
        if !matches!(position, "above" | "top" | "middle" | "bottom" | "middle_aligned") {
            return Err(format!("bar: mark labels position {position:?} is not a position"));
        }
        let horizontal_offset =
            if horizontal { Some(horizontal_mark_label_offset(ml, stacked)?) } else { None };
        Ok(LabelStyle {
            position: position.to_string(),
            font: label_font(ml, board_style)?,
            font_style: ml.font.as_ref().and_then(|f| f.style.clone()),
            inside_bar: inside_bar(position),
            horizontal_offset,
        })
    }
}

/// How far a `middle`-baselined value label drops so its capitals, not its text box, center on the point: half the
/// face's cap height less the baseline shift `middle` already applies. An authored `labels.dy` replaces it.
fn optical_middle_drop(fonts: &FontBook, font: &LabelFont) -> Result<f64, String> {
    let cap = fonts.measurer_at_weight(&font.family, &font.weight)?.cap_height_em().expect("a served face declares its cap height");
    Ok(measure::optical_middle_drop(cap, font.size))
}

/// Draw authored bar value labels (`style.mark.labels`) — production's
/// value_labels feature as a text layer per BAR_POS_MAP_HORIZONTAL/_VERTICAL,
/// with VL text-mark defaults (baseline middle, align center from the config
/// text style). Points come from `label_points`; `stacked` is
/// `_build_bar_text_layer`'s `is_stacked` (an `above` folds to `top`, and
/// every stacked label defaults to the canvas ink).
///
/// Labels whose points carry an aria-label form ONE text mark set named
/// `layer_{layer}_marks`, `layer` counting the layers painted before it —
/// stamped `data-dbt-value-label` (`contract::value_label_group_open`) for a
/// segment/value layer, plain for the stack-total layer; a point with no
/// aria-label prints a bare `<text>`, the same `tooltip_labels` gate the bars
/// use.
///
/// A label drawn over its bar takes the canvas color or the outside labels'
/// ink, whichever contrasts more with what `under` (the plot's marks,
/// plot-relative) paints at the label's center.
///
/// A blank label prints as a self-closing `<text/>`.
#[allow(clippy::too_many_arguments)]
pub(super) fn mark_labels(
    ml: &MarkLabels,
    horizontal: bool,
    stacked: bool,
    stamp_value_label: bool,
    points: &[LabelPoint],
    layer: usize,
    board_style: Option<&crate::BoardStyle>,
    fonts: &FontBook,
    plot_left: f64,
    plot_top: f64,
    canvas: &str,
    under: &[DataMark],
    strikes: &[Obstacle],
    captions: &mut LayerCaptions,
    link_open: crate::href::LinkOpen,
) -> Result<Vec<Node>, String> {
    let style = LabelStyle::new(ml, horizontal, stacked, board_style)?;
    let stamped = points.iter().any(|p| p.aria.is_some());
    let mut labels = Vec::new();
    // A label outside its bar with no series color to take reads as the neutral ink, kept readable on the canvas.
    let neutral_outside = dbt_charts_color::ensure_readable_ink(&style.font.ink, canvas, crate::common::OUTSIDE_INK_CONTRAST, style.font.board_ink.as_deref())?;
    let lines: Vec<Obstacle> = under.iter().filter(|m| matches!(m, DataMark::Line { .. })).flat_map(Obstacle::of_mark).chain(strikes.iter().cloned()).collect();
    let bars: Vec<vega_fit::Bounds> = under
        .iter()
        .filter(|m| matches!(m, DataMark::Tinted(inner, ..) if matches!(**inner, DataMark::Box(_))))
        .flat_map(DataMark::boxes)
        .collect();
    let optical = optical_middle_drop(fonts, &style.font)?;
    let outside = Outside { offset: (ml.dx, ml.dy), position: &style.position, horizontal_offset: style.horizontal_offset, font_size: style.font.size };
    let placed = |point: &LabelPoint| {
        let spot = label_spot((ml.dx, ml.dy), &style.position, style.horizontal_offset, point.center, point.extent, point.span, point.side);
        (spot, style.inside_bar && !matches!(point.side, Some(LabelSide::Out(_) | LabelSide::Bare)))
    };
    let swaps = |point: &LabelPoint, follow: bool| match (point.ink, point.span, point.blank, point.inner_segment) {
        (Some(at), None, false, false) => {
            let (spot, over_bar) = placed(point);
            other_side_of_the_bar_end(&outside, &spot, over_bar, point.center, (point.extent, point.ends), at, (&lines, follow), &bars)
        }
        _ => None,
    };
    // Once one label crosses its bar end, the layer's others follow where they fit: one side reads as one layer.
    let own: Vec<_> = points.iter().map(|p| swaps(p, false)).collect();
    let follow = own.iter().any(|s| s.as_ref().is_some_and(|&(.., across)| across));
    for (point, own) in points.iter().zip(own) {
        let LabelPoint { center, extent: _, ref aria, ref series_fill, blank, side, ends, inner_segment, span, ref text, ref href, recede, ink, ref font_color, ref font_weight, ref on, rect } = *point;
        let anchor = link_open.anchor(href.as_deref()).map(|anchor| crate::href::Anchor { recede, ..anchor });
        let (mut spot, mut over_bar) = placed(point);
        let mut ink = ink;
        if let Some((swapped, swapped_ink, now_over_bar, _)) = own.or_else(|| swaps(point, follow).filter(|_| follow)) {
            (spot, ink, over_bar) = (swapped, Some(swapped_ink), now_over_bar);
        }
        if let (Some(at), Some(ends), None, false) = (ink, ends, span, blank) {
            if let Some((stacked_spot, stacked_ink)) = captions.stack(&outside, center, ends, inner_segment, at) {
                (spot, ink, over_bar) = (stacked_spot, Some(stacked_ink), false);
            }
        }
        let inside = over_bar && !blank;
        let held = match (on, ink, rect) {
            (LabelOn::DarkPattern { .. } | LabelOn::LightPattern, Some(ink), Some(rect)) if inside => {
                let (cx, cy) = ((ink.x1 + ink.x2) / 2.0, (ink.y1 + ink.y2) / 2.0);
                (rect.x1 <= cx && cx <= rect.x2 && rect.y1 <= cy && cy <= rect.y2).then_some((ink, rect))
            }
            _ => None,
        };
        let on = if inside && (held.is_some() || !matches!(on, LabelOn::DarkPattern { .. } | LabelOn::LightPattern)) { on } else { &LabelOn::Color };
        let color = match font_color.as_deref().or(style.font.color.as_deref()) {
            Some(color) => color.to_string(),
            None if inside => match on {
                LabelOn::DarkPattern { ground } => {
                    let on_ground = |color: &str| dbt_charts_color::wcag_contrast(color, ground);
                    if on_ground(&neutral_outside)? > on_ground(canvas)? { neutral_outside.clone() } else { canvas.to_string() }
                }
                LabelOn::LightPattern => neutral_outside.clone(),
                LabelOn::Ink | LabelOn::Canvas | LabelOn::Color => {
                    let at = ink.map_or((spot.x, spot.y), |b| ((b.x1 + b.x2) / 2.0, (b.y1 + b.y2) / 2.0));
                    ::layout::plot::bar_labels::knockout_ink(canvas, &neutral_outside, under, at).map_err(|e| e.to_string())?
                }
            },
            None if over_bar => canvas.to_string(),
            None => match series_fill {
                Some(fill) => dbt_charts_color::label_ink(fill, canvas, style.font.board_ink.as_deref())?,
                None => neutral_outside.clone(),
            },
        };
        if let Some((ink, rect)) = held {
            let ground = match on {
                LabelOn::DarkPattern { ground } => ground.as_str(),
                _ => canvas,
            };
            let center = ((ink.x1 + ink.x2) / 2.0, (ink.y1 + ink.y2) / 2.0);
            let (w, h) = label_box(ink.x2 - ink.x1, style.font.size);
            let half = ::layout::pattern::STACK_EDGE_W / 2.0;
            let (x1, x2) = ((center.0 - w / 2.0).max(rect.x1 + half), (center.0 + w / 2.0).min(rect.x2 - half));
            let (y1, y2) = ((center.1 - h / 2.0).max(rect.y1 + half), (center.1 + h / 2.0).min(rect.y2 - half));
            let attrs = Attrs::new().set("fill", ground).set("pointer-events", "none");
            let ground_node = Node::rect(Role::Chrome, (plot_left + x1, plot_top + y1, x2 - x1, y2 - y1), attrs);
            labels.push(crate::href::linked(anchor.clone(), ground_node));
        }
        if ml.dy.is_none() && spot.baseline == "middle" {
            spot.y += optical;
        }
        let weight = font_weight.as_deref().unwrap_or(style.font.weight.as_str());
        let face = LabelFace { family: &style.font.family, size: style.font.size, weight, slant: style.font_style.as_deref() };
        let ink = ink.map(|ink| scene::Bounds { x1: plot_left + ink.x1, y1: plot_top + ink.y1, x2: plot_left + ink.x2, y2: plot_top + ink.y2 });
        let text = (!blank).then_some(text.as_str());
        let label = label_node(&spot, (plot_left, plot_top), &face, &color, aria.as_deref(), stamp_value_label, text, ink)?;

        labels.push(crate::href::linked(anchor, label));
    }
    if !stamped {
        return Ok(labels);
    }
    let name = format!("layer_{layer}_marks");
    Ok(vec![if stamp_value_label {
        ::layout::contract::value_label_group(&name, labels)?
    } else {
        ::layout::contract::mark_group("text", &name, labels)?
    }])
}


#[cfg(test)]
mod span_label_tests {
    use super::{SpanLabel, label_spot, label_text};
    use crate::common::MarkLabels;

    fn labels() -> MarkLabels {
        serde_json::from_value(serde_json::json!({
            "visible": true, "field": null, "format": "$,.0f", "dx": null, "dy": null,
            "font": null, "position": "top",
        }))
        .unwrap()
    }

    /// `_build_bar_span_text_layer`, `top`: a row from zero keeps the tip label,
    /// the change of any other row centers on its bar.
    #[test]
    fn a_span_label_anchors_at_the_tip_from_zero_and_the_midpoint_otherwise() {
        let anchored = |start, end| {
            let (magnitude, span) = SpanLabel::of(start, end);
            (span.anchor("top", start, end), magnitude, span)
        };
        assert_eq!(anchored(0.0, 120.0), (120.0, 120.0, SpanLabel::FromZero { rises: true }));
        assert_eq!(anchored(120.0, 148.0), (134.0, 28.0, SpanLabel::Change { rises: true }));
        assert_eq!(anchored(161.0, 139.0), (150.0, 22.0, SpanLabel::Change { rises: false }));
        // A bar from zero that falls (a negative total) is a fall at its tip.
        assert_eq!(anchored(0.0, -40.0), (-40.0, -40.0, SpanLabel::FromZero { rises: false }));
    }

    /// `_SPAN_POS_VERTICAL["top"]` is `(rise, fall) = (top/+4, bottom/-4)`, and a
    /// change row's `_SPAN_CENTERED_VERTICAL` is `middle/0`.
    #[test]
    fn a_span_label_takes_its_baseline_and_offset_from_its_row() {
        let ml = labels();
        let spot = |span| label_spot((ml.dx, ml.dy), "top", None, 10.0, 50.0, span, None);
        let (rise, fall, change) = (
            spot(Some(SpanLabel::FromZero { rises: true })),
            spot(Some(SpanLabel::FromZero { rises: false })),
            spot(Some(SpanLabel::Change { rises: true })),
        );
        assert_eq!((rise.baseline, rise.y), ("top", 54.0));
        assert_eq!((fall.baseline, fall.y), ("bottom", 46.0));
        assert_eq!((change.baseline, change.y), ("middle", 50.0));
        assert_eq!(spot(None).baseline, "top", "a plain bar's `top` label is unchanged");
    }

    fn labels_in(format: &str) -> MarkLabels {
        let mut ml = labels();
        ml.format = serde_json::from_value(serde_json::json!({"spec": format, "prefix": "", "suffix": ""})).ok();
        ml
    }

    #[test]
    fn a_nonzero_value_that_prints_as_zero_prints_as_a_bound() {
        let one_decimal = labels_in(",.1f");
        let text = |ml: &MarkLabels, value, span| label_text(ml, false, value, span).unwrap();
        assert_eq!(text(&one_decimal, 0.03, None), "<0.1");
        assert_eq!(text(&one_decimal, 0.03, Some(SpanLabel::FromZero { rises: true })), "<0.1");
        assert_eq!(text(&one_decimal, -0.03, None), format!(">{}", text(&one_decimal, -0.1, None)));
        assert_eq!(text(&one_decimal, 0.0, None), "0.0");
        assert_eq!(text(&one_decimal, 0.05, None), "0.1");
        assert_eq!(text(&labels_in(",.0f"), 0.4, None), "<1");
    }

    #[test]
    fn a_change_leads_its_size_with_its_sign() {
        let ml = labels();
        let text = |value, span| label_text(&ml, false, value, span).unwrap();
        assert_eq!(text(28.0, Some(SpanLabel::Change { rises: true })), "+$28");
        assert_eq!(text(22.0, Some(SpanLabel::Change { rises: false })), "\u{2212}$22");
        assert_eq!(text(120.0, Some(SpanLabel::FromZero { rises: true })), "$120");
        assert_eq!(text(120.0, None), "$120");
    }
}

#[cfg(test)]
mod plain_label_place_tests {
    use super::{LABEL_FIT_PADDING, LabelSide, label_need, plain_label_place};

    /// A column 13px tall under a 10px label: one line (11.5px) fits, but a `top` or
    /// `bottom` label sits `LABEL_FIT_PADDING` in from its end and would overhang the bar.
    #[test]
    fn a_column_shorter_than_a_line_plus_its_inset_flips_an_end_label_outside() {
        let px = |v: f64| 100.0 - v;
        let need = label_need(false, 20.0, 10.0);
        assert!(need < 13.0 && 13.0 < need + LABEL_FIT_PADDING);
        for position in ["top", "bottom"] {
            let (_, side) = plain_label_place(position, 13.0, px(13.0), &px, (100.0, 0.0), need, 13.0, false);
            assert!(matches!(side, Some(LabelSide::Out(_))), "{position} flips outside");
        }
        let (_, side) = plain_label_place("middle", 13.0, px(6.5), &px, (100.0, 0.0), need, 13.0, false);
        assert!(side.is_none(), "a middle label has no inset and stays");
    }
}
