//! An unstacked area whose series never trade places reads as a stacked one: production's
//! `WARN-AREA-UNSTACKED-READS-AS-STACKED` detector (`render/warnings/area_unstacked_reads_as_stacked.py`).
//!
//! Whether two bands trade the top position is a fact about their values at the x's they share, never about the
//! order the chart paints them in, so no x is sorted or typed here. A pair CROSSES when the largest gap by which
//! one sits over the other and the largest gap the other way both clear `0.03 x` the panel's y span. A panel the
//! detector cannot judge (a duplicate (series, x), an unusable span) decides nothing, and a faceted chart is
//! judged per panel.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::bound::{Ladder, Pin, ValueDomain, Zero};
use crate::rows::coerce_numeric_cell;

/// `_MIN_DISCERNIBLE_FRACTION`: a fraction of the y span rather than a pixel count, since area carries no
/// baked plot height to convert against.
const MIN_DISCERNIBLE_FRACTION: f64 = 0.03;

/// `_COMPOSES_TOTAL_MIN_HIDDEN_FRACTION`: above it the series plausibly compose a total.
const COMPOSES_TOTAL_MIN_HIDDEN_FRACTION: f64 = 0.4;

/// What a judged chart says: the widest panel's judged band count and the share of the real total the outer
/// edge hides.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Overlap {
    pub count: usize,
    pub hidden: f64,
}

impl Overlap {
    /// `_remedy`: the fix that leads with `style.stack: "zero"` when the series plausibly compose a total, and with
    /// `type: line` when one dominates.
    pub fn remedy(&self) -> &'static str {
        if self.hidden >= COMPOSES_TOTAL_MIN_HIDDEN_FRACTION {
            "Set `style.stack: \"zero\"` so the bands read as parts of a whole (use `type: line` instead if the series are independent trends)."
        } else {
            "Use `type: line`: one series here dominates the rest, so stacking would likely misread them as parts of a whole they do not compose (set `style.stack: \"zero\"` instead if they truly do)."
        }
    }
}

/// A cell as Python's dict keys it: a bool is the number it equals, a null is a key of its own.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Null,
    Number(u64),
    Text(String),
}

fn key(cell: Option<&Value>) -> Key {
    let number = |number: f64| Key::Number((if number == 0.0 { 0.0 } else { number }).to_bits());
    match cell {
        None | Some(Value::Null) => Key::Null,
        Some(Value::Bool(flag)) => number(f64::from(u8::from(*flag))),
        Some(Value::Number(n)) => n.as_f64().map_or_else(|| Key::Text(n.to_string()), number),
        Some(Value::String(text)) => Key::Text(text.clone()),
        Some(other) => Key::Text(other.to_string()),
    }
}

/// Each series' value at each x (`_SeriesValues`), and whether some series repeats an x.
type SeriesValues<'a> = BTreeMap<Key, BTreeMap<Key, &'a Value>>;

/// The rows a chart judges, as the fields that name them: `series` is the `color:` column, or the fold's label
/// field, and `value` the measure or the fold's value field.
pub struct Fields<'a> {
    pub x: &'a str,
    pub series: &'a str,
    pub value: &'a str,
}

/// `_series_values`: a null x drops the row and a null measure skips that x alone; a null series key is a real
/// painted band. The second is true when a (series, x) repeats, which makes the panel abstain.
fn series_values<'a>(rows: &'a [Map<String, Value>], panel: &[usize], fields: &Fields<'_>) -> (SeriesValues<'a>, bool) {
    let mut grouped = SeriesValues::new();
    let mut duplicate = false;
    for &index in panel {
        let row = &rows[index];
        let (Some(value), x) = (row.get(fields.value).filter(|value| !value.is_null()), key(row.get(fields.x))) else { continue };
        if x == Key::Null {
            continue;
        }
        let bucket = grouped.entry(key(row.get(fields.series))).or_default();
        duplicate |= bucket.insert(x, value).is_some();
    }
    (grouped, duplicate)
}

/// `_series_value_span`: the panel's y span in data units, `0` where it is unusable. A log axis abstains, since no
/// linear gap over the span is right at any magnitude. Otherwise `effective_measure_domain`: the authored domain,
/// else the baked edges, each falling back to the zero anchor and then the panel's own extent.
fn span(domain: &ValueDomain, values: &SeriesValues<'_>) -> f64 {
    if domain.scale.is_log() {
        return 0.0;
    }
    let numbers: Vec<f64> = values.values().flat_map(BTreeMap::values).filter_map(|cell| coerce_numeric_cell(Some(cell))).collect();
    if numbers.is_empty() {
        return 0.0;
    }
    if let Some(authored) = domain.authored {
        return authored.extent.hi() - authored.extent.lo();
    }
    let lo = numbers.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = numbers.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let anchored = matches!(domain.zero, Zero::Anchored | Zero::Pinned(true));
    let top = match domain.max {
        Some(Pin { value, .. }) => value,
        None if anchored => hi.max(0.0),
        None => hi,
    };
    let bottom = match domain.min {
        Some(Pin { value, .. }) => value,
        // An authored tick list states positions, never a domain bound (`zero_anchor_pinned_floor`).
        None if anchored => match domain.ladder {
            Ladder::Authored(_) => lo.min(0.0),
            _ => domain.bounds.extent.lo(),
        },
        None => lo,
    };
    top - bottom
}

/// `_pair_crossed`: `None` when the pair shares no coercible x, or when the compared values do not all sit on one
/// side of zero, since neither is a real comparison. A pair crosses when both directional maxima of the shared
/// diffs clear the threshold.
fn pair_crossed(a: &BTreeMap<Key, &Value>, b: &BTreeMap<Key, &Value>, span: f64) -> Option<bool> {
    let (mut max_pos, mut max_neg) = (0.0_f64, 0.0_f64);
    let mut compared = Vec::new();
    for (x, a_cell) in a {
        let Some(b_cell) = b.get(x) else { continue };
        let (Some(a_value), Some(b_value)) = (coerce_numeric_cell(Some(a_cell)), coerce_numeric_cell(Some(b_cell))) else { continue };
        compared.extend([a_value, b_value]);
        let diff = a_value - b_value;
        max_pos = max_pos.max(diff);
        max_neg = max_neg.max(-diff);
    }
    if compared.is_empty() || !(compared.iter().all(|v| *v >= 0.0) || compared.iter().all(|v| *v <= 0.0)) {
        return None;
    }
    let threshold = MIN_DISCERNIBLE_FRACTION * span;
    Some(max_pos >= threshold && max_neg >= threshold)
}

/// `_any_pair_crossed`: `Some(true)` at the first crossing; `Some(false)` with the names that shared a real
/// comparison when at least one pair was compared and none crossed; `None` when no pair was.
fn any_pair_crossed<'v>(values: &'v SeriesValues<'_>, span: f64) -> Option<(bool, Vec<&'v Key>)> {
    let names: Vec<&Key> = values.keys().collect();
    let mut judged = std::collections::BTreeSet::new();
    for (i, a_name) in names.iter().enumerate() {
        for b_name in &names[i + 1..] {
            match pair_crossed(&values[*a_name], &values[*b_name], span) {
                None => {}
                Some(true) => return Some((true, Vec::new())),
                Some(false) => judged.extend([*a_name, *b_name]),
            }
        }
    }
    (!judged.is_empty()).then(|| (false, judged.into_iter().collect()))
}

/// `_judged_band_count` and `_remedy`'s `_hidden_fraction`, over every panel at once: `None` when nothing is decided
/// anywhere or some panel crossed. The band count is the widest panel's judged names (a series with no same-side
/// comparison paints in a region the reader never mistakes for part of this nesting); the hidden fraction is
/// `1 - sum(max |v|) / sum(sum |v|)` per x over the judged series of every decided panel, magnitude rather than
/// signed value so a below-baseline panel is as real as an above-baseline one.
pub fn judge(rows: &[Map<String, Value>], panels: &[&[usize]], fields: &Fields<'_>, domain: &ValueDomain) -> Option<Overlap> {
    let mut widest = 0;
    let (mut total_of_totals, mut total_of_tops) = (0.0, 0.0);
    for panel in panels {
        let (values, duplicate) = series_values(rows, panel, fields);
        if duplicate {
            continue;
        }
        let span = span(domain, &values);
        if span <= 0.0 {
            continue;
        }
        let Some((crossed, judged)) = any_pair_crossed(&values, span) else { continue };
        if crossed {
            return None;
        }
        widest = widest.max(judged.len());
        let mut per_x: BTreeMap<&Key, Vec<f64>> = BTreeMap::new();
        for name in judged {
            for (x, cell) in &values[name] {
                if let Some(number) = coerce_numeric_cell(Some(cell)) {
                    per_x.entry(x).or_default().push(number.abs());
                }
            }
        }
        for magnitudes in per_x.values() {
            total_of_totals += magnitudes.iter().sum::<f64>();
            total_of_tops += magnitudes.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        }
    }
    (widest > 0).then(|| Overlap { count: widest, hidden: if total_of_totals == 0.0 { 0.0 } else { 1.0 - total_of_tops / total_of_totals } })
}
