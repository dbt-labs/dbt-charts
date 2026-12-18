//! The text of a value label, shared by every family that prints one: which marks `labels.visible`
//! anchors pick ([`anchored_points`]), what a `labels.field` prints ([`field_text`]) and a
//! `labels.template`'s one line ([`template_line`]).

use crate::context::Context;
use crate::formats::Formats;
use std::collections::{HashMap, HashSet};

use board_model::style::marks::LabelAnchor;
use diagnostic::{diag, Diagnostic};
use serde_json::{Map, Value};

use crate::label_template::{owned_by, RowScope, Template, TemplateError};

/// How a chart's anchors read its marks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    /// Each mark answers for itself: every position tied for an extreme prints.
    Marks,
    /// A line reads its extremes off one point each: a tied extreme prints once, at a first or last position that prints it,
    /// else at the latest tied position. Two or more series read as one batch: each its first and last, and the chart's one
    /// least and greatest value on whichever series holds it; none of them turns.
    Line,
}

/// The positions [`anchored_points`] picks, and the rank by prominence (0 the most prominent) of each picked by `turns` alone,
/// which a turn budget keeps in that order.
#[derive(Default)]
pub struct Anchored {
    pub picked: HashSet<(String, usize)>,
    pub turn_rank: HashMap<(String, usize), usize>,
}

/// The `(series, axis position)` each anchor picks from `points`, the non-null
/// `(series, axis position, value)` of a chart. Every series answers for itself, but for a batch of lines (`reading`);
/// `min` or `max` picks the positions tied for it as `reading` says, and `turns` each of its [`turns`].
pub fn anchored_points(anchors: &[LabelAnchor], points: &[(String, usize, f64)], reading: Reading) -> Anchored {
    let batch = reading == Reading::Line && points.iter().map(|p| p.0.as_str()).collect::<HashSet<_>>().len() > 1;
    let scope = |series: &str| if batch { String::new() } else { series.to_string() };
    let mut ends: HashMap<&str, (usize, usize)> = HashMap::new();
    let mut extremes: HashMap<String, (f64, f64)> = HashMap::new();
    for (series, at, value) in points {
        let end = ends.entry(series).or_insert((*at, *at));
        *end = (end.0.min(*at), end.1.max(*at));
        let extreme = extremes.entry(scope(series)).or_insert((*value, *value));
        *extreme = (extreme.0.min(*value), extreme.1.max(*value));
    }
    let mut turned: HashMap<(String, usize), f64> = HashMap::new();
    if anchors.contains(&LabelAnchor::Turns) && !batch {
        let mut marks: HashMap<&str, Vec<(usize, f64)>> = HashMap::new();
        for (series, at, value) in points {
            marks.entry(series).or_default().push((*at, *value));
        }
        for (series, marks) in marks {
            turned.extend(turns(&marks).into_iter().map(|(at, prominence)| ((series.to_string(), at), prominence)));
        }
    }
    let at_end = |series: &str, at: usize| {
        let (first, last) = ends[series];
        (anchors.contains(&LabelAnchor::First) && at == first) || (anchors.contains(&LabelAnchor::Last) && at == last)
    };
    let mut picked = HashSet::new();
    let mut by_other = HashSet::new();
    for (series, at, value) in points {
        let (lo, hi) = extremes[&scope(series)];
        let other = at_end(series, *at) || (anchors.contains(&LabelAnchor::Min) && *value == lo) || (anchors.contains(&LabelAnchor::Max) && *value == hi);
        if other {
            by_other.insert((series.clone(), *at));
        }
        if other || turned.contains_key(&(series.clone(), *at)) {
            picked.insert((series.clone(), *at));
        }
    }
    if reading == Reading::Line {
        for (key, (lo, hi)) in &extremes {
            let asked = [(LabelAnchor::Min, *lo), (LabelAnchor::Max, *hi)].into_iter().filter(|(anchor, _)| anchors.contains(anchor));
            for (_, extreme) in asked {
                let tied: Vec<(usize, &String)> = points.iter().filter(|(series, at, value)| scope(series) == *key && *value == extreme && picked.contains(&(series.clone(), *at))).map(|(series, at, _)| (*at, series)).collect();
                let held: Vec<(usize, &String)> = tied.iter().copied().filter(|(at, series)| at_end(series, *at)).collect();
                let kept = if held.is_empty() { tied.iter().copied().max().into_iter().collect() } else { held };
                for (at, series) in tied.iter().filter(|point| !kept.contains(point)) {
                    picked.remove(&((*series).clone(), *at));
                    by_other.remove(&((*series).clone(), *at));
                }
            }
        }
    }
    let mut alone: Vec<(&(String, usize), f64)> = turned.iter().filter(|(key, _)| picked.contains(*key) && !by_other.contains(*key)).map(|(key, prominence)| (key, *prominence)).collect();
    alone.sort_by(|a, b| a.0 .0.cmp(&b.0 .0).then_with(|| b.1.total_cmp(&a.1)).then_with(|| a.0.cmp(b.0)));
    let mut turn_rank = HashMap::new();
    for (key, _) in alone {
        let rank = turn_rank.keys().filter(|(series, _): &&(String, usize)| *series == key.0).count();
        turn_rank.insert(key.clone(), rank);
    }
    Anchored { picked, turn_rank }
}

/// The places among `marks` (`(place in order, value)` of one series) that hold `extreme`, thinned to the earliest and then
/// each later one at least a quarter of the series' span after the last kept. A tie within that reach of a place another
/// anchor already prints (`printed`, the first or last) is told there, so it prints nothing more.
pub fn tied_spread(marks: &[(usize, f64)], extreme: f64, printed: &[usize]) -> Vec<usize> {
    let span = marks.iter().map(|m| m.0).max().unwrap_or(0) - marks.iter().map(|m| m.0).min().unwrap_or(0);
    let near = |a: usize, b: usize| (a.abs_diff(b) as f64) < span as f64 / 4.0;
    let told: Vec<usize> = marks.iter().filter(|m| m.1 == extreme && printed.contains(&m.0)).map(|m| m.0).collect();
    let mut tied: Vec<usize> = marks.iter().filter(|m| m.1 == extreme).map(|m| m.0).collect();
    tied.sort_unstable();
    let mut picked: Vec<usize> = Vec::new();
    for at in tied {
        if !told.iter().any(|&end| end != at && near(at, end)) && picked.last().is_none_or(|&last| !near(at, last)) {
            picked.push(at);
        }
    }
    picked
}

/// A turn's least prominence, as a share of its series' range, for `labels.visible: turns` to print it.
const TURN_PROMINENCE: f64 = 0.4;

/// The places among `marks` (`(place, value)` of one series) where it turns, each with its prominence: a peak or a trough, a flat top or bottom at its
/// first place, with lower (higher) neighbors on both sides, whose prominence is at least [`TURN_PROMINENCE`] of the series'
/// range. A peak's prominence is its rise over the higher of the lowest values on its two sides, each side reaching to the
/// nearest higher value or to the series' end; a trough's mirrors it. An end is never a turn.
pub fn turns(marks: &[(usize, f64)]) -> Vec<(usize, f64)> {
    let mut marks = marks.to_vec();
    marks.sort_by_key(|m| m.0);
    let values: Vec<f64> = marks.iter().map(|m| m.1).collect();
    let (lo, hi) = values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let least = TURN_PROMINENCE * (hi - lo);
    let mut picked = Vec::new();
    if least <= 0.0 {
        return picked;
    }
    for sign in [1.0, -1.0] {
        let v: Vec<f64> = values.iter().map(|value| sign * value).collect();
        let mut at = 1;
        while at + 1 < v.len() {
            let end = at + v[at..].iter().take_while(|value| **value == v[at]).count();
            if end < v.len() && v[at - 1] < v[at] && v[end] < v[at] {
                let side = |run: &mut dyn Iterator<Item = &f64>| run.take_while(|value| **value <= v[at]).fold(f64::INFINITY, |low, value| low.min(*value));
                let base = side(&mut v[..at].iter().rev()).max(side(&mut v[end..].iter()));
                if v[at] - base >= least {
                    picked.push((marks[at].0, v[at] - base));
                }
            }
            at = end;
        }
    }
    picked.sort_by_key(|turn| turn.0);
    picked
}

/// `labels_draw_text`: `field`'s column prints verbatim when any of its non-null cells is not a number.
pub fn field_is_text<'a>(rows: impl IntoIterator<Item = &'a Map<String, Value>>, field: &str) -> bool {
    !rows.into_iter().filter_map(|row| row.get(field)).filter(|v| !v.is_null()).all(Value::is_number)
}

/// What a `labels.field` cell prints: nothing (a blank mark) where
/// it is null or absent, the cell as JavaScript prints it in a text column, else the number in `paint`.
pub fn field_text(cell: Option<&Value>, field: &str, is_text: bool, paint: impl FnOnce(f64) -> Result<String, String>) -> Result<Option<String>, String> {
    match cell.filter(|v| !v.is_null()) {
        None => Ok(None),
        Some(v) if is_text => Ok(Some(crate::links::js_string(Some(v))?)),
        Some(v) => paint(v.as_f64().ok_or_else(|| format!("labels.field {field:?} is not a number"))?).map(Some),
    }
}

/// A `labels.template`'s lines over `row` and `names` (`value`, and a funnel's percents).
pub fn template_lines(context: &Context, formats: Formats<'_>, source: &str, row: &Map<String, Value>, names: &[(&str, f64)]) -> Result<Vec<String>, TemplateError> {
    Template::parse(source)?.render(context, formats, &RowScope { row, names, retired: &[] })
}

/// [`template_lines`] for a funnel ribbon, which refuses the names a bar's label keeps.
pub fn ribbon_lines(context: &Context, formats: Formats<'_>, source: &str, row: &Map<String, Value>, names: &[(&str, f64)]) -> Result<Vec<String>, TemplateError> {
    Template::parse(source)?.render(context, formats, &RowScope { row, names, retired: RETIRED_RIBBON_NAMES })
}

/// A `labels.template`'s one line; `owner` is the chart type the error names.
pub fn template_line(context: &Context, formats: Formats<'_>, owner: &str, source: &str, row: &Map<String, Value>, names: &[(&str, f64)]) -> Result<String, TemplateError> {
    let mut lines = template_lines(context, formats, source, row, names)?;
    match lines.len() {
        1 => Ok(lines.remove(0)),
        _ => Err(TemplateError::Unmodeled(format!("{source:?} prints {} lines; a {owner} label is one line", lines.len()))),
    }
}

/// The chart's error for a template that does not fill: the author's `ERR-LABELS-TEMPLATE-INVALID`, else the engine's
/// refusal naming `owner`.
pub fn template_failure(owner: &str, chart_id: &str, error: TemplateError) -> Diagnostic {
    match error {
        TemplateError::Raised(why) => diag::err_labels_template_invalid(chart_id, why),
        unmodeled => Diagnostic::refused(owned_by(owner, unmodeled)),
    }
}

/// True when no row runs backwards, so a span's difference is an extent, not a move. A row missing either end counts as
/// rising (`span_rises_only`).
pub fn span_rises_only(pairs: impl Iterator<Item = (Option<f64>, Option<f64>)>) -> bool {
    pairs.into_iter().all(|(end, start)| !matches!((end, start), (Some(end), Some(start)) if end < start))
}

/// A number as Vega prints it where a label has no format: an integer without a fraction, else its shortest form.
fn raw_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

/// A bar's label names that mean something else on a ribbon, each with the ribbon name that replaces it.
const RETIRED_RIBBON_NAMES: &[(&str, &str)] = &[("value", "change"), ("percent_of_previous", "change_of_previous"), ("percent_of_first", "change_of_first_points")];

/// The names a funnel's ribbon label reads, from the stage it leaves (`before`), the stage it flows into (`after`) and the
/// series' first stage (`first`, `None` where the series has none): `change` is `after` less `before`, `change_of_previous`
/// that over `before` and `change_of_first_points` the two stages' shares of the first, in whole points. A name is undefined
/// where its divisor is 0 or absent.
pub fn ribbon_names(before: f64, after: f64, first: Option<f64>) -> Vec<(&'static str, f64)> {
    let change = after - before;
    let mut names = vec![("change", change)];
    names.extend((before != 0.0).then_some(("change_of_previous", change / before)));
    names.extend(first.filter(|start| *start != 0.0).map(|start| ("change_of_first_points", change / start * 100.0)));
    names
}

/// The divisors of a funnel's stage labels (`funnel_stages`), over each stage's measure in stage order: `percent_of_first`
/// reads against the first stage and `percent_of_previous` against the stage before (the first stage's own). A divisor of
/// 0 or absent is left out, so only a template that names its percent errs. The second is `(stage, divisor)` pairs.
pub fn stage_divisors(values: &[Option<f64>]) -> (Option<f64>, Vec<(usize, f64)>) {
    let first = values.first().copied().flatten().filter(|first| *first != 0.0);
    let previous = (0..values.len()).filter_map(|at| Some((at, values[at.saturating_sub(1)]?))).filter(|(_, divisor)| *divisor != 0.0).collect();
    (first, previous)
}

/// The text a value label paints for one point — shared by each family's
/// emission and by the fit closure that has to measure the SAME text to
/// reserve its ink before the plot rect is known. No authored format → the
/// VL text encoding renders the raw quantitative value (Vega string
/// coercion); the engine backfills a format at resolve time,
/// so a payload reaching here with
/// `format: null` is the rare unresolved shape, not the common path.
///
/// The error carries no family prefix — callers add their own.
pub fn format_mark_label(context: &Context, fmt: Option<&crate::formats::ResolvedFormat>, value: f64, is_house: bool) -> Result<String, String> {
    match fmt {
        Some(slot) => {
            if let Some(run) = slot.bare {
                return slot.paint_bare(&context.number_locale, value, run);
            }
            let spec = slot.spec.as_str();
            // The house register's sub-unit guard (`sub_unit_guarded_vega_expr`): an
            // SI-shaped format alias (`resolve_label_format` set `is_house`)
            // paints a sub-1 value through the SI spec's `r` sibling — d3's
            // milli/micro prefixes are not house suffixes — and below
            // `SUB_UNIT_SCIENTIFIC_FLOOR` (nonzero) through its `e` sibling,
            // which `d3rs` does not port and so refuses by name. From 1 up the
            // letter is spelled at the authored notation, else the narrative
            // register; a literal d3 spec, or any non-SI
            // format, paints the raw d3 output.
            if is_house && spec.ends_with('s') {
                if value.abs() < 1.0 {
                    let (digit, scientific) = d3rs::format::sub_unit_specs(spec)
                        .map_err(|e| format!("mark label format {spec:?}: {e}"))?;
                    let sub_unit = if value != 0.0 && value.abs() < d3rs::format::SUB_UNIT_SCIENTIFIC_FLOOR { scientific } else { digit };
                    return slot.paint_as(&context.number_locale, &sub_unit, None, value).map_err(|e| e.to_string());
                }
                return slot
                    .paint_as(&context.number_locale, spec, Some(slot.notation.unwrap_or(crate::formats::Notation::Narrative)), value)
                    .map_err(|e| e.to_string());
            }
            slot.paint(&context.number_locale, value).map_err(|e| e.to_string())
        }
        None => Ok(raw_number(value)),
    }
}

/// `value` through `paint`, never a bare zero: a nonzero value too small for the format's digits prints the smallest
/// step the format shows as a bound (`<$1`, `>−$1`).
pub fn bounded<E: From<String>>(value: f64, paint: impl Fn(f64) -> Result<String, E>) -> Result<String, E> {
    let magnitude = paint(value)?;
    if value == 0.0 || has_nonzero_digit(&magnitude) {
        return Ok(magnitude);
    }
    let first = value.abs().log10().ceil() as i32;
    for k in first..first + 40 {
        let step = paint(10_f64.powi(k).copysign(value))?;
        if has_nonzero_digit(&step) {
            return Ok(bound(value, &step));
        }
    }
    Err(E::from(format!("no step of the label format paints a nonzero digit for {value}")))
}

/// `step`, the least amount a label shows with `value`'s sign, as the bound `value` lies inside.
pub(crate) fn bound(value: f64, step: &str) -> String {
    format!("{}{step}", if value > 0.0 { '<' } else { '>' })
}

fn has_nonzero_digit(text: &str) -> bool {
    text.chars().any(|c| ('1'..='9').contains(&c))
}

#[cfg(test)]
mod span_tests {
    use super::{anchored_points, span_rises_only, tied_spread, turns, LabelAnchor, Reading};

    fn placed(values: &[f64]) -> Vec<(usize, f64)> {
        values.iter().copied().enumerate().collect()
    }

    #[test]
    fn a_strong_peak_and_the_trough_beside_it_turn_and_a_wiggle_does_not() {
        assert_eq!(turns(&placed(&[10.0, 12.0, 11.0, 40.0, 14.0, 13.0, 35.0, 12.0, 13.0, 11.0])).into_iter().map(|turn| turn.0).collect::<Vec<_>>(), [3, 5, 6]);
    }

    fn series(name: &str, values: &[f64]) -> Vec<(String, usize, f64)> {
        values.iter().enumerate().map(|(at, value)| (name.to_string(), at, *value)).collect()
    }

    #[test]
    fn a_line_asked_for_turns_alone_keeps_every_tied_trough() {
        let picked = anchored_points(&[LabelAnchor::Turns], &series("a", &[50.0, 0.0, 60.0, 0.0, 55.0]), Reading::Line).picked;
        assert!(picked.contains(&("a".to_string(), 1)) && picked.contains(&("a".to_string(), 3)), "{picked:?}");
    }

    #[test]
    fn each_series_ranks_its_own_turns() {
        let points: Vec<_> = series("a", &[0.0, 10.0, 0.0]).into_iter().chain(series("b", &[0.0, 5.0, 0.0])).collect();
        let ranks = anchored_points(&[LabelAnchor::Turns], &points, Reading::Marks).turn_rank;
        assert_eq!((ranks.get(&("a".to_string(), 1)), ranks.get(&("b".to_string(), 1))), (Some(&0), Some(&0)), "{ranks:?}");
    }

    #[test]
    fn a_flat_top_turns_once_at_its_start_and_an_end_never_turns() {
        assert_eq!(turns(&placed(&[0.0, 10.0, 10.0, 0.0])), [(1, 10.0)]);
        assert!(turns(&placed(&[0.0, 5.0, 10.0])).is_empty());
        assert!(turns(&placed(&[3.0, 3.0, 3.0])).is_empty());
    }

    #[test]
    fn a_peak_reads_its_prominence_from_the_higher_of_its_side_lows() {
        // The 6 rises 5 over the 1 on its left but only 2 over the 4 before the 9 on its right: 2 is under 40% of the range of 9.
        assert!(!turns(&placed(&[1.0, 6.0, 4.0, 9.0, 0.0])).iter().any(|turn| turn.0 == 1));
    }

    #[test]
    fn of_tied_marks_the_earliest_is_kept_and_a_later_one_only_a_quarter_span_on() {
        let marks = [(0, 1.0), (1, 9.0), (2, 9.0), (7, 9.0)];
        assert_eq!(tied_spread(&marks, 9.0, &[]), [1, 7]);
        assert_eq!(tied_spread(&marks, 1.0, &[]), [0]);
    }

    #[test]
    fn a_tie_near_a_printed_end_that_holds_the_extreme_is_told_there() {
        let marks = [(0, 1.0), (7, 9.0), (8, 9.0)];
        assert_eq!(tied_spread(&marks, 9.0, &[0, 8]), [8]);
        assert_eq!(tied_spread(&marks, 9.0, &[0]), [7]);
        assert_eq!(tied_spread(&[(0, 9.0), (8, 9.0)], 9.0, &[0, 8]), [0, 8]);
    }

    #[test]
    fn a_row_missing_an_end_does_not_make_a_span_run_backwards() {
        assert!(span_rises_only([(Some(5.0), None), (None, Some(9.0)), (Some(3.0), Some(1.0))].into_iter()));
        assert!(!span_rises_only([(Some(1.0), Some(3.0))].into_iter()));
    }
}

/// The value-label style of one mark: whether `labels.visible` draws any.
#[derive(Debug, Clone, Default)]
pub struct MarkLabels {
    pub drawn: bool,
}

/// The marks whose value labels a chart or layer paints, as the family names them.
#[derive(Debug, Clone)]
pub enum LabelMarks {
    Bar(MarkLabels),
    /// An area's labels ride its line mark.
    Line(MarkLabels),
    Point(MarkLabels),
    /// A line's labels fall back to its point mark while the line's are not drawn.
    LineOrPoint { line: MarkLabels, point: MarkLabels },
    /// A point map names its largest points by `style.named` (it has no `marks.<mark>.labels`).
    Named,
}

impl LabelMarks {
    /// The mark key (`bar`, `line` or `point`) the labels were switched on under.
    fn painted(&self) -> Option<&'static str> {
        Some(match self {
            LabelMarks::Named => return None,
            LabelMarks::Bar(_) => "bar",
            LabelMarks::Line(_) => "line",
            LabelMarks::Point(_) => "point",
            LabelMarks::LineOrPoint { line, .. } => if line.drawn { "line" } else { "point" },
        })
    }
}

/// The value-label warnings' anchor, the one copy: the `style.marks.<mark>.labels` the labels of chart `chart_id` (or of its authored
/// layer `layer`) were switched on under.
pub fn labels_site(chart_id: &str, layer: Option<usize>, marks: &LabelMarks) -> diagnostic::ModelPath {
    let owner = ["charts".to_string(), chart_id.to_string()].into_iter().chain(layer.into_iter().flat_map(|n| ["layers".to_string(), n.to_string()]));
    let Some(mark) = marks.painted() else {
        return diagnostic::ModelPath(owner.chain(["style", "named"].map(String::from)).collect());
    };
    diagnostic::ModelPath(owner.chain(["style", "marks", mark, "labels"].map(String::from)).collect())
}

/// Whether `patch`, a tier an author wrote (a chart's own `style:` or a board's), asks a chart whose style sits in the family
/// slot `slot` (`ChartPatch::family_slot`) for value labels: a `labels.visible` or `labels.field` on a mark the family labels,
/// or a point map's `named`. A theme's tier is never one.
pub fn asks(patch: &crate::derived::StylePatch, slot: &str) -> bool {
    use model_core::IsAuthored;
    let (charts, every) = (&patch.charts, &patch.charts.marks);
    match slot {
        "line" => [&every.line.labels.base, &every.point.labels.base, &charts.line.marks.line.labels.base, &charts.line.marks.point.labels.base].into_iter().any(labels_asked),
        "area" => [&every.line.labels.base, &every.point.labels.base, &charts.area.marks.line.labels.base, &charts.area.marks.point.labels.base].into_iter().any(labels_asked),
        "scatter" => [&every.point.labels.base, &charts.scatter.marks.point.point.labels.base].into_iter().any(labels_asked),
        "bar" => [&every.bar.labels.labels.base, &charts.bar.marks.bar.labels.labels.base].into_iter().any(labels_asked),
        "point_map" => charts.point_map.named.is_authored(),
        _ => false,
    }
}

/// Whether `patch`, a tier an author wrote, sets the ink of the value labels a chart's lines print, its own or a layer's.
/// A theme's tier is never one.
pub fn inks(patch: &crate::derived::StylePatch, slot: &str) -> bool {
    let (charts, every) = (&patch.charts, &patch.charts.marks);
    let family = match slot {
        "line" => Some([&charts.line.marks.line.labels.font, &charts.line.marks.point.labels.font]),
        "area" => Some([&charts.area.marks.line.labels.font, &charts.area.marks.point.labels.font]),
        _ => None,
    };
    [&every.line.labels.font, &every.point.labels.font].into_iter().chain(family.into_iter().flatten()).any(colored)
}

/// The family label `visible`s that `patch`, a board's `style:`, sets for every chart of a family, its layers included
/// (`Placed::layer_marks`): `line.line`, `line.point`, `area.line`, `area.point`, `bar` and `scatter`, each also set through `charts.marks`.
/// A chart's own `style:` labels its own marks, and a theme's tier is never one.
pub fn board_layer_labels(patch: &crate::derived::StylePatch) -> Vec<&'static str> {
    let (charts, every) = (&patch.charts, &patch.charts.marks);
    let (line, point, bar) = (every.line.labels.base.visible.is_some(), every.point.labels.base.visible.is_some(), every.bar.labels.labels.base.visible.is_some());
    let set = [
        ("line.line", line || charts.line.marks.line.labels.base.visible.is_some()),
        ("line.point", point || charts.line.marks.point.labels.base.visible.is_some()),
        ("area.line", line || charts.area.marks.line.labels.base.visible.is_some()),
        ("area.point", point || charts.area.marks.point.labels.base.visible.is_some()),
        ("bar", bar || charts.bar.marks.bar.labels.labels.base.visible.is_some()),
        ("scatter", point || charts.scatter.marks.point.point.labels.base.visible.is_some()),
    ];
    set.into_iter().filter_map(|(family, set)| set.then_some(family)).collect()
}

/// Whether a style tier asks for a bar chart's stack totals: an authored `total_label.visible: true`.
pub fn asks_totals(patch: &crate::derived::StylePatch) -> bool {
    let shown = model_core::Engine::Value(true);
    [&patch.charts.marks.bar.total_label.visible, &patch.charts.bar.marks.bar.total_label.visible].into_iter().any(|visible| visible.as_ref() == Some(&shown))
}

/// Whether a layer's own `style` asks for its value labels (`labels_asked`). A layer draws labels only when its own `style` asks,
/// or, a bar chart's bar layer, through the chart's own bar labels: the chart's ask (`Placed::asks_labels`) that callers join to
/// this one is for the layer's own mark wherever it reaches a layer.
pub fn layer_asks(layer: crate::layers::Layer<'_>) -> bool {
    use crate::layers::Layer as CartesianLayer;
    match layer {
        CartesianLayer::Bar(bar) => bar.style.as_ref().is_some_and(|style| labels_asked(&style.marks.bar.labels.labels.base)),
        CartesianLayer::Line(line) => line.style.as_ref().is_some_and(|style| labels_asked(&style.marks.line.labels.base) || labels_asked(&style.marks.point.labels.base)),
        CartesianLayer::Area(area) => area.style.as_ref().is_some_and(|style| labels_asked(&style.marks.line.labels.base) || labels_asked(&style.marks.point.labels.base)),
        CartesianLayer::Scatter(scatter) => scatter.style.as_ref().is_some_and(|style| labels_asked(&style.marks.point.labels.base)),
    }
}

/// How a layer's anchors read its marks: as a line along a line or an area's line, mark by mark on scatter dots and bars.
pub fn layer_reading(layer: crate::layers::Layer<'_>) -> Reading {
    use crate::layers::Layer as CartesianLayer;
    match layer {
        CartesianLayer::Line(_) | CartesianLayer::Area(_) => Reading::Line,
        CartesianLayer::Bar(_) | CartesianLayer::Scatter(_) => Reading::Marks,
    }
}

/// Whether a layer's own `style` sets its value labels' ink.
pub fn layer_inks(layer: crate::layers::Layer<'_>) -> bool {
    use crate::layers::Layer as CartesianLayer;
    match layer {
        CartesianLayer::Bar(_) => false,
        CartesianLayer::Line(line) => line.style.as_ref().is_some_and(|style| colored(&style.marks.line.labels.font) || colored(&style.marks.point.labels.font)),
        CartesianLayer::Area(area) => area.style.as_ref().is_some_and(|style| colored(&style.marks.line.labels.font) || colored(&style.marks.point.labels.font)),
        CartesianLayer::Scatter(scatter) => scatter.style.as_ref().is_some_and(|style| colored(&style.marks.point.labels.font)),
    }
}

fn colored(font: &model_core::Tri<<board_model::style::marks::ValueLabelFontStyle as model_core::Leaf>::Patch>) -> bool {
    use model_core::IsAuthored;
    matches!(font, model_core::Tri::Value(font) if font.color.is_authored())
}

/// Whether a labels block an author wrote asks for labels: a `labels.visible` that draws some, or a `labels.field`. `visible: false`
/// turns labels off, which asks for none.
fn labels_asked(base: &<board_model::style::marks::MarkLabelsBase as model_core::Leaf>::Patch) -> bool {
    use model_core::IsAuthored;
    base.visible.as_ref().is_some_and(board_model::style::marks::labels_drawn) || base.field.is_authored()
}

/// One series' asked-for labels: its name (none for a chart's only series), how many were left out and how many were asked for.
pub type LeftOut = (Option<String>, usize, usize);

/// `WARN-VALUE-LABELS-LEFT-OUT` for chart `chart_id`'s `series`, each listed as "5 of 6 Target values". The counts ride in the
/// `series` param, which [`anchor_warnings`] sums over a chart's panels and layers into its one warning.
pub fn left_out(chart_id: &str, series: &[LeftOut]) -> Diagnostic {
    let each: Vec<String> = series.iter().map(|(name, out, of)| format!("{out} of {of} {}values", name.as_ref().map_or_else(String::new, |name| format!("{name} ")))).collect();
    let phrase = match each.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    };
    let counts: Vec<Value> = series.iter().map(|(name, out, of)| serde_json::json!([name, out, of])).collect();
    diag::warn_value_labels_left_out(chart_id, phrase).with_sink_param("series", Value::Array(counts))
}

/// The one `WARN-VALUE-LABELS-LEFT-OUT` of each chart among `warnings`, in place of the first, over the summed counts of all of them.
fn one_left_out_per_chart(warnings: &mut Vec<Diagnostic>) {
    use diagnostic::codes::WARN_VALUE_LABELS_LEFT_OUT as LEFT_OUT;
    let mut charts: Vec<(String, Vec<LeftOut>)> = Vec::new();
    for d in warnings.iter().filter(|d| d.code == LEFT_OUT.id) {
        let chart = d.params["chart_id"].as_str().expect("a left-out warning names its chart").to_string();
        let at = charts.iter().position(|(seen, _)| *seen == chart).unwrap_or_else(|| {
            charts.push((chart, Vec::new()));
            charts.len() - 1
        });
        for count in d.params["series"].as_array().into_iter().flatten() {
            let name = count[0].as_str().map(str::to_string);
            let tally = |at: usize| count[at].as_u64().expect("a left-out count is a whole number") as usize;
            let (out, of) = (tally(1), tally(2));
            let tally = &mut charts[at].1;
            match tally.iter_mut().find(|(held, ..)| *held == name) {
                Some(held) => (held.1, held.2) = (held.1 + out, held.2 + of),
                None => tally.push((name, out, of)),
            }
        }
    }
    let mut told: Vec<String> = Vec::new();
    warnings.retain_mut(|d| {
        if d.code != LEFT_OUT.id {
            return true;
        }
        let chart = d.params["chart_id"].as_str().expect("a left-out warning names its chart").to_string();
        if told.contains(&chart) {
            return false;
        }
        let (_, series) = charts.iter().find(|(seen, _)| *seen == chart).expect("every left-out chart is tallied");
        let layer = d.params.get("layer").cloned();
        *d = left_out(&chart, series);
        // The first warning's layer anchors the chart's one warning.
        if let Some(layer) = layer {
            *d = d.clone().with_sink_param("layer", layer);
        }
        told.push(chart);
        true
    });
}

/// The value-label warnings (`WARN-VALUE-LABELS-LEFT-OUT`, `-NO-MARKERS`) of one render, anchored: each takes the path `site` names
/// for its (chart id, layer). A chart that left out labels in several panels or layers is told once, over all of them. `site` is the
/// caller's reading of its own chart: none for a family whose labels have no style path here.
pub fn anchor_warnings(
    warnings: &mut Vec<diagnostic::Diagnostic>,
    mut site: impl FnMut(&str, Option<usize>) -> Result<Option<diagnostic::ModelPath>, diagnostic::Diagnostic>,
) -> Result<(), diagnostic::Diagnostic> {
    use diagnostic::codes::{WARN_VALUE_LABELS_LEFT_OUT as LEFT_OUT, WARN_VALUE_LABELS_NO_MARKERS as NO_MARKERS};
    let key = |d: &diagnostic::Diagnostic| (d.params["chart_id"].as_str().unwrap_or_default().to_string(), d.params.get("layer").and_then(Value::as_u64).map(|layer| layer as usize));
    one_left_out_per_chart(warnings);
    for d in warnings.iter_mut().filter(|d| [LEFT_OUT.id, NO_MARKERS.id].contains(&d.code)) {
        let (chart, layer) = key(d);
        let Some(path) = site(&chart, layer)? else { continue };
        // The host's geometry sinks keep a warning's params alone, so the anchor rides in them too.
        *d = d.clone().with_sink_param("path", path.to_string().into()).at_path(path);
    }
    Ok(())
}

#[cfg(test)]
mod ribbon_tests {
    use super::{ribbon_lines, ribbon_names, Context, Formats};

    /// A ribbon never prints a bar's names: each is refused with the name that replaces it, even beside a column of that name.
    #[test]
    fn a_ribbon_template_refuses_the_retired_names_naming_their_replacement() {
        let row = serde_json::json!({"value": 7}).as_object().unwrap().clone();
        let names = ribbon_names(3100.0, 1900.0, Some(4200.0));
        let context = Context::default();
        let formats = Formats::new(&context.number_locale, None);
        for (old, new) in [("value", "change"), ("percent_of_previous", "change_of_previous"), ("percent_of_first", "change_of_first_points")] {
            let why = format!("{:?}", ribbon_lines(&context, formats, &format!("{{{{ {old} }}}}"), &row, &names).unwrap_err());
            assert!(why.contains(&format!("`{old}`")) && why.contains(&format!("`{new}`")), "{old}: {why}");
        }
        assert_eq!(ribbon_lines(&context, formats, "{{ change_of_first_points | format('.1f') }}", &row, &names).unwrap(), ["−28.6"]);
    }
}

#[cfg(test)]
mod left_out_tests {
    use super::{left_out, one_left_out_per_chart};

    #[test]
    fn a_chart_that_leaves_labels_out_in_two_panels_is_told_once_over_both() {
        let mut warnings = vec![
            left_out("c", &[(Some("Target".into()), 5, 6)]).with_sink_param("panel", 0.into()),
            left_out("c", &[(Some("Target".into()), 1, 6), (Some("Won".into()), 1, 10)]).with_sink_param("panel", 1.into()),
            left_out("d", &[(None, 2, 3)]),
        ];
        one_left_out_per_chart(&mut warnings);
        let told: Vec<String> = warnings.iter().map(|d| d.message().unwrap()).collect();
        assert_eq!(told, [
            "Chart 'c': 6 of 12 Target values and 1 of 10 Won values were left out for want of a clear spot; hovering a mark still shows its value.",
            "Chart 'd': 2 of 3 values were left out for want of a clear spot; hovering a mark still shows its value.",
        ]);
    }
}
