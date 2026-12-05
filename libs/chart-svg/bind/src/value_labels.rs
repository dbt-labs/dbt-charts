//! The text of a value label, shared by every family that prints one: which marks `labels.visible`
//! anchors pick ([`anchored_points`]), what a `labels.field` prints ([`field_text`]) and a
//! `labels.template`'s one line ([`template_line`]).

use std::collections::{HashMap, HashSet};

use board_model::style::marks::LabelAnchor;
use diagnostic::{diag, Diagnostic};
use serde_json::{Map, Value};

use crate::label_template::{owned_by, RowScope, Template, TemplateError};

/// The `(series, axis position)` each anchor picks from `points`, the non-null
/// `(series, axis position, value)` of a chart. Every series answers for itself,
/// and `min` or `max` picks every position tied for it.
pub fn anchored_points(anchors: &[LabelAnchor], points: &[(String, usize, f64)]) -> HashSet<(String, usize)> {
    #[derive(Clone, Copy)]
    struct Span {
        first: usize,
        last: usize,
        min: f64,
        max: f64,
    }
    let mut spans: HashMap<&str, Span> = HashMap::new();
    for (series, at, value) in points {
        let (at, value) = (*at, *value);
        let span = spans.entry(series).or_insert(Span { first: at, last: at, min: value, max: value });
        span.first = span.first.min(at);
        span.last = span.last.max(at);
        span.min = span.min.min(value);
        span.max = span.max.max(value);
    }
    let mut picked = HashSet::new();
    for (series, at, value) in points {
        let span = &spans[series.as_str()];
        if anchors.iter().any(|anchor| match anchor {
            LabelAnchor::First => *at == span.first,
            LabelAnchor::Last => *at == span.last,
            LabelAnchor::Min => *value == span.min,
            LabelAnchor::Max => *value == span.max,
        }) {
            picked.insert((series.clone(), *at));
        }
    }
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
pub fn template_lines(source: &str, row: &Map<String, Value>, names: &[(&str, f64)]) -> Result<Vec<String>, TemplateError> {
    Template::parse(source)?.render(&RowScope { row, names })
}

/// A `labels.template`'s one line; `owner` is the chart type the error names.
pub fn template_line(owner: &str, source: &str, row: &Map<String, Value>, names: &[(&str, f64)]) -> Result<String, TemplateError> {
    let mut lines = template_lines(source, row, names)?;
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
pub fn raw_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

/// The names a funnel's ribbon label reads, from the stage it leaves (`before`), the stage it flows into (`after`) and the
/// series' first stage (`first`, `None` where the series has none): `value` is what the stage lost, and each percent is
/// undefined where its divisor is 0 or absent (`ribbons.py`).
pub fn ribbon_names(before: f64, after: f64, first: Option<f64>) -> Vec<(&'static str, f64)> {
    let lost = after - before;
    let mut names = vec![("value", lost)];
    names.extend((before != 0.0).then_some(("percent_of_previous", lost / before)));
    names.extend(first.filter(|start| *start != 0.0).map(|start| ("percent_of_first", lost / start)));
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
pub fn format_mark_label(fmt: Option<&crate::formats::ResolvedFormat>, value: f64, is_house: bool) -> Result<String, String> {
    match fmt {
        Some(slot) => {
            if let Some(run) = slot.bare {
                return slot.paint_bare(value, run);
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
                    return slot.paint_as(&crate::formats::locale::active_number_locale(), &sub_unit, None, value).map_err(|e| e.to_string());
                }
                return slot
                    .paint_as(&crate::formats::locale::active_number_locale(), spec, Some(slot.notation.unwrap_or(crate::formats::Notation::Narrative)), value)
                    .map_err(|e| e.to_string());
            }
            slot.paint(&crate::formats::locale::active_number_locale(), value).map_err(|e| e.to_string())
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
            return Ok(format!("{}{step}", if value > 0.0 { '<' } else { '>' }));
        }
    }
    Err(E::from(format!("no step of the label format paints a nonzero digit for {value}")))
}

fn has_nonzero_digit(text: &str) -> bool {
    text.chars().any(|c| ('1'..='9').contains(&c))
}

#[cfg(test)]
mod span_tests {
    use super::span_rises_only;

    #[test]
    fn a_row_missing_an_end_does_not_make_a_span_run_backwards() {
        assert!(span_rises_only([(Some(5.0), None), (None, Some(9.0)), (Some(3.0), Some(1.0))].into_iter()));
        assert!(!span_rises_only([(Some(1.0), Some(3.0))].into_iter()));
    }
}

/// The value-label style of one mark: whether `labels.visible` draws any, and the style's own `labels.field`.
#[derive(Debug, Clone, Default)]
pub struct MarkLabels {
    pub drawn: bool,
    pub field: Option<String>,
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
    /// The mark key (`bar`, `line` or `point`) and style the judged labels were switched on under.
    fn painted(&self) -> Option<(&'static str, &MarkLabels)> {
        Some(match self {
            LabelMarks::Named => return None,
            LabelMarks::Bar(labels) => ("bar", labels),
            LabelMarks::Line(labels) => ("line", labels),
            LabelMarks::Point(labels) => ("point", labels),
            LabelMarks::LineOrPoint { line, point } => if line.drawn { ("line", line) } else { ("point", point) },
        })
    }
}

/// `value_labels_crowd_width`'s anchor, the one copy: the `style.marks.<mark>.labels` the judged
/// labels of chart `chart_id` (or of its authored layer `layer`) were switched on under, and the column they print (the label style's own
/// `field`, else `measure`, which is none for a wide chart: its `y` is the folded column no author wrote).
pub fn labels_site(chart_id: &str, layer: Option<usize>, marks: &LabelMarks, measure: Option<&str>) -> (diagnostic::ModelPath, Option<String>) {
    let owner = ["charts".to_string(), chart_id.to_string()].into_iter().chain(layer.into_iter().flat_map(|n| ["layers".to_string(), n.to_string()]));
    let Some((mark, labels)) = marks.painted() else {
        return (diagnostic::ModelPath(owner.chain(["style", "named"].map(String::from)).collect()), None);
    };
    let path = owner.chain(["style", "marks", mark, "labels"].map(String::from)).collect();
    (diagnostic::ModelPath(path), labels.field.clone().or_else(|| measure.map(str::to_string)))
}

/// The value-label warnings (`WARN-VALUE-LABELS-CROWD-WIDTH`, `-THINNED`, `-NO-MARKERS`) of one render, anchored: each takes the path `site`
/// names for its (chart id, layer), crowding the column it prints too, and a chart or layer that crowds in several facet panels or color groups
/// keeps its worst overshoot alone. `site` is the caller's reading of its own chart: none for a family whose labels have no style path here.
pub fn anchor_warnings(
    warnings: &mut Vec<diagnostic::Diagnostic>,
    mut site: impl FnMut(&str, Option<usize>) -> Result<Option<(diagnostic::ModelPath, Option<String>)>, diagnostic::Diagnostic>,
) -> Result<(), diagnostic::Diagnostic> {
    use diagnostic::codes::{WARN_VALUE_LABELS_CROWD_WIDTH as CROWD, WARN_VALUE_LABELS_NO_MARKERS as NO_MARKERS, WARN_VALUE_LABELS_THINNED as THINNED};
    use std::collections::BTreeMap;
    let key = |d: &diagnostic::Diagnostic| (d.params["chart_id"].as_str().unwrap_or_default().to_string(), d.params.get("layer").and_then(Value::as_u64).map(|layer| layer as usize));
    let overshoot = |d: &diagnostic::Diagnostic| d.params["label_width"].as_f64().unwrap_or(0.0) - d.params["slot_width"].as_f64().unwrap_or(0.0);
    let mut worst: BTreeMap<(String, Option<usize>), f64> = BTreeMap::new();
    for d in warnings.iter().filter(|d| d.code == CROWD.id) {
        let over = overshoot(d);
        worst.entry(key(d)).and_modify(|seen| *seen = seen.max(over)).or_insert(over);
    }
    let mut kept: Vec<(String, Option<usize>)> = Vec::new();
    warnings.retain(|d| {
        if d.code != CROWD.id {
            return true;
        }
        let at = key(d);
        if overshoot(d) < worst[&at] || kept.contains(&at) {
            return false;
        }
        kept.push(at);
        true
    });
    for d in warnings.iter_mut().filter(|d| [CROWD.id, THINNED.id, NO_MARKERS.id].contains(&d.code)) {
        let (chart, layer) = key(d);
        let Some((path, field)) = site(&chart, layer)? else { continue };
        // The host's geometry sinks keep a warning's params alone, so the anchor rides in them too.
        let mut anchored = d.clone().with_sink_param("path", path.to_string().into()).at_path(path);
        if let Some(field) = field.filter(|_| d.code == CROWD.id) {
            anchored = anchored.with_sink_param("field", field.clone().into()).with_field(field);
        }
        *d = anchored;
    }
    Ok(())
}
