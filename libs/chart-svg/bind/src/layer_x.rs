//! The x a layer shares with its base: the shared domain every layer's own x column widens
//! (`rendered_x_domain`) and the paint-order warning when that widening has no order to follow.

use crate::context::Context;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{json, Map, Value};

use crate::bound::{BandDomain, Key, Pos, TimeDomain};
use crate::rows::row_str;
use diagnostic::{diag, Diagnostic};

/// A categorical x domain widened by layers, as Vega-Lite renders it.
pub struct XUnion {
    pub domain: Vec<String>,
    /// The layer-contributed values painted after a base that states no order to place them into, when two or more
    /// datasets contributed.
    pub paint_order: Option<Vec<Value>>,
}

static LEX_SORTABLE_DATE_LIKE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"^\d{4}-Q[1-4]$",
        r"^\d{4}Q[1-4]$",
        r"^\d{4}-\d{2}$",
        r"^FY\d{4}$",
        r"^\d{4}-H[12]$",
        r"^\d{4}-W\d{2}$",
        r"^\d{4}-\d{2}-\d{2}$",
        r"^\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}(:\d{2}(\.\d+)?)?$",
    ]
    .iter()
    .map(|pattern| Regex::new(&format!("(?i){pattern}")).expect("a literal pattern compiles"))
    .collect()
});

/// `defined_domain_order`: `values` in their one defined ascending order, or `None` when they have none. Two rules
/// count: every value is a date-like bucket whose string order is chronological, or every value is a number. Anything
/// else (month names, `low/medium/high`) states an order the data does not.
fn defined_domain_order(values: &[String]) -> Option<Vec<String>> {
    if values.is_empty() {
        return None;
    }
    if values.iter().all(|value| LEX_SORTABLE_DATE_LIKE.iter().any(|pattern| pattern.is_match(value))) {
        let mut sorted = values.to_vec();
        sorted.sort();
        return Some(sorted);
    }
    let mut numeric: Vec<(f64, &String)> = Vec::with_capacity(values.len());
    for value in values {
        numeric.push((value.trim().parse::<f64>().ok().filter(|number| number.is_finite())?, value));
    }
    numeric.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(numeric.into_iter().map(|(_, value)| value.clone()).collect())
}

/// `extend_domain_in_base_order`: `base + extra` in the order `base` itself states, ascending or descending, or `None`
/// when it states none.
pub fn extend_domain_in_base_order(base: &[String], extra: &[String]) -> Option<Vec<String>> {
    let ordered = defined_domain_order(base)?;
    let ascending = if base == ordered.as_slice() {
        true
    } else if base.iter().eq(ordered.iter().rev()) {
        false
    } else {
        return None;
    };
    let all: Vec<String> = base.iter().chain(extra).cloned().collect();
    let mut merged = defined_domain_order(&all)?;
    if !ascending {
        merged.reverse();
    }
    Some(merged)
}

/// The x domain after each layer's own x values join `base_domain`: `base_domain` unchanged when no layer adds a
/// category, the layer-only values placed into the order the base states when it states one, else the union in paint
/// order across the independently ordered result sets. An authored field `sorted` tails the layer-only values after the
/// sorted base and never earns the warning.
pub fn union_x_domain(base_domain: &[String], layers: &[(&[Map<String, Value>], &str)], sorted: bool) -> XUnion {
    let mut union: Vec<String> = base_domain.to_vec();
    let mut seen: HashSet<String> = union.iter().cloned().collect();
    let mut layer_only: Vec<Value> = Vec::new();
    let mut layer_only_keys: Vec<String> = Vec::new();
    let mut contributors = usize::from(!base_domain.is_empty());
    for (rows, x_field) in layers {
        let mut added = false;
        for row in *rows {
            let Some(value) = row.get(*x_field).filter(|value| !value.is_null()) else { continue };
            let key = row_str(row, x_field);
            if seen.insert(key.clone()) {
                union.push(key.clone());
                layer_only_keys.push(key);
                layer_only.push(value.clone());
                added = true;
            }
        }
        contributors += usize::from(added);
    }
    if layer_only.is_empty() || sorted {
        return XUnion { domain: union, paint_order: None };
    }
    if let Some(domain) = extend_domain_in_base_order(base_domain, &layer_only_keys) {
        return XUnion { domain, paint_order: None };
    }
    XUnion { domain: union, paint_order: (contributors > 1).then_some(layer_only) }
}

/// A band domain after each layer's own x joins it, and the paint-order values that went unplaced (`union_x_domain`).
pub fn widen_band(categories: &BandDomain, layers: &[(&[Map<String, Value>], &str)], sorted: bool) -> Result<(BandDomain, Option<Vec<Value>>), Diagnostic> {
    // A layer reads the bands by their raw values: the dates a date band labels, not the labels.
    let base = categories.listed();
    let union = union_x_domain(&base, layers, sorted);
    if union.domain == base {
        return Ok((categories.clone(), None));
    }
    let keys = union.domain.iter().map(|text| Key::Text(text.clone())).collect();
    // A dated band's layer dates join it raw: its caller labels the whole union as it labels the dates.
    let text = union.domain.clone();
    let widened = BandDomain::new(keys, text).map_err(|invalid| diag::err_internal(format!("a widened band domain is invalid: {invalid:?}")))?;
    Ok((widened, union.paint_order))
}

/// Where each x text of a shared scale stands: its slot in the scale's order and its position on it. A layer's row is
/// keyed by its x text through this, whatever the scale (a band slot, an instant).
pub struct Slots {
    at: HashMap<String, (usize, Pos)>,
    /// The hover header of each x text of a dated scale: the date it carried.
    header: HashMap<String, String>,
    /// The x texts the scale deliberately gives no place: a row of one draws nothing.
    unplaced: HashSet<String>,
}

/// How a numeric x's hover header is formatted, voted by the scale's numbers: `None` leaves the cell as it was written.
pub type HeaderFormat<'a> = &'a dyn Fn(&[f64]) -> Result<Option<crate::formats::ResolvedFormat>, Diagnostic>;

impl Slots {
    pub fn band(domain: &BandDomain) -> Self {
        Self { at: domain.listed().into_iter().enumerate().map(|(slot, text)| (text, (slot, Pos::Band(slot)))).collect(), header: HashMap::new(), unplaced: HashSet::new() }
    }

    /// These slots whose hover opens on `header` for the x texts it names.
    pub fn headed(self, header: HashMap<String, String>) -> Self {
        Self { header, ..self }
    }

    /// A dated band: each x text stands in the slot of the bucket holding it.
    /// A text that is no bucket's start (`off_start`) has no place: the engine places a point by its raw date.
    pub fn bucketed(domain: &BandDomain, bucket_of: &HashMap<String, String>, off_start: &HashSet<String>, header: HashMap<String, String>) -> Self {
        let slot_of: HashMap<&String, usize> = domain.text().iter().enumerate().map(|(slot, text)| (text, slot)).collect();
        let at = bucket_of.iter().filter(|(text, _)| !off_start.contains(*text)).filter_map(|(text, bucket)| slot_of.get(bucket).map(|slot| (text.clone(), (*slot, Pos::Band(*slot))))).collect();
        Self { at, header, unplaced: off_start.clone() }
    }

    /// A point scale of dates: each x text stands in the slot of the instant `iso_of` reads it at, the band whose key it is.
    pub fn instants(domain: &BandDomain, iso_of: &HashMap<String, String>, header: HashMap<String, String>) -> Self {
        let slot_of: HashMap<&str, usize> = domain.keys().iter().enumerate().filter_map(|(slot, key)| match key {
            Key::Text(iso) => Some((iso.as_str(), slot)),
            _ => None,
        }).collect();
        let at = iso_of.iter().filter_map(|(text, iso)| slot_of.get(iso.as_str()).map(|slot| (text.clone(), (*slot, Pos::Band(*slot))))).collect();
        Self { at, header, unplaced: HashSet::new() }
    }

    /// A time scale: each x text at its instant on the scale's grain, in the slot of its bucket among the scale's. A date the
    /// scale does not hold joins an ungrained one as data (`TimeDomain::widen`) and only moves a grained one's end
    /// (`TimeDomain::reach`; `bars` names the texts a bar layer holds), as every layer's x joins the engine's scale.
    pub fn time(context: &Context, domain: &mut TimeDomain, texts: &[String], bars: &HashSet<String>, (chart_id, x_field): (&str, &str), hours24: bool) -> Result<Self, Diagnostic> {
        let mut instants = Vec::with_capacity(texts.len());
        for text in texts {
            let instant = domain.axis.read(text).map_err(|unreadable| unreadable.diagnostic(chart_id, x_field, "bar"))?.clone();
            instants.push((text, instant));
        }
        let held = |domain: &TimeDomain, pos: f64| domain.buckets.iter().any(|bucket| bucket.pos == pos);
        let outer: Vec<_> = instants.iter().filter(|(_, instant)| !held(domain, instant.pos)).collect();
        let outside: Vec<f64> = outer.iter().map(|(_, instant)| instant.at).collect();
        // A grained scale ends at the floored start of a layer's last date, one bucket past that for a bar layer's (`vertical.rs`'s
        // `spans_buckets`), and starts at the floored start of the first: it gains no bucket of its own, only its ends. A fiscal
        // axis floors on its own calendar, which the engine's layer ends do not follow.
        if let (Some(unit), false) = (domain.grain(), outside.is_empty()) {
            if domain.fiscal_start.is_some_and(|month| month.get() != 1) && unit.is_fiscal_sensitive() {
                return Err(diag::err_internal("a fiscal-year axis reached the continuous time scale a bar layer joins: its bars stand on date bands"));
            }
            for (text, instant) in outer {
                domain.reach.push(instant.pos);
                if bars.contains(*text) {
                    domain.reach.push(instant.end.ok_or_else(|| diag::err_internal("a calendar-grained layer date has the end of its bucket"))?);
                }
            }
        } else if !outside.is_empty() {
            domain.widen(&outside)?;
        }
        let mut poses: Vec<f64> = domain.buckets.iter().map(|bucket| bucket.pos).collect();
        poses.extend(instants.iter().map(|(_, instant)| instant.pos));
        poses.sort_by(f64::total_cmp);
        poses.dedup();
        let mut at = HashMap::new();
        let mut header = HashMap::new();
        // Timed rows over a grainless axis head their hover by the time of day, as the base's do.
        let clock = domain.clock_header(context, hours24)?;
        for (text, instant) in instants {
            let slot = poses.binary_search_by(|pos| pos.total_cmp(&instant.pos)).expect("a layer date is a pos of the shared time scale");
            let head = match &clock {
                Some(clock) => clock.text(context, instant.at).map_err(diag::err_internal)?,
                None => crate::temporal::tooltip_header_date(context, instant.date, domain.header_grain()).map_err(diag::err_internal)?,
            };
            header.insert(text.clone(), head);
            at.insert(text.clone(), (slot, Pos::Time(instant)));
        }
        Ok(Self { at, header, unplaced: HashSet::new() })
    }

    /// A padded numeric scale: each x text at its number, in the slot of its rank among the scale's distinct numbers. The bars'
    /// own x (`bars`, every row with a number) and every layer's x name the scale.
    pub fn numeric(context: &Context, bars: &[String], layers: &[String], header_format: HeaderFormat<'_>) -> Result<Self, Diagnostic> {
        let number = |text: &String| text.parse::<f64>().map(|at| (text.clone(), at)).map_err(|_| diag::err_internal(format!("a numeric x text {text:?} reads as a number")));
        let mut numbers: Vec<(String, f64)> = bars.iter().map(number).collect::<Result<_, _>>()?;
        for text in layers {
            numbers.push(number(text)?);
        }
        let mut ranks: Vec<f64> = numbers.iter().map(|(_, at)| *at).collect();
        ranks.sort_by(f64::total_cmp);
        ranks.dedup();
        // A number x the query declares a format for heads its hover in that format, else as the cell was written.
        let header = match header_format(&ranks)? {
            Some(own) => {
                let locale = &context.number_locale;
                numbers.iter().map(|(text, at)| Ok((text.clone(), own.paint(locale, *at)?))).collect::<Result<_, Diagnostic>>()?
            }
            None => numbers.iter().map(|(text, _)| (text.clone(), text.clone())).collect(),
        };
        let at = numbers.into_iter().map(|(text, number)| (text, (ranks.binary_search_by(|rank| rank.total_cmp(&number)).expect("a number is its own rank"), Pos::Num(number)))).collect();
        Ok(Self { at, header, unplaced: HashSet::new() })
    }

    /// The slot and position of the x text `text`, or `None` when the scale holds no such value.
    pub fn place(&self, text: &str) -> Option<&(usize, Pos)> {
        self.at.get(text)
    }

    /// Whether the scale deliberately gives the x text `text` no place.
    pub fn is_unplaced(&self, text: &str) -> bool {
        self.unplaced.contains(text)
    }

    /// The date a dated scale's hover opens with for the x text `text`.
    pub fn header(&self, text: &str) -> Option<&String> {
        self.header.get(text)
    }
}

/// `WARN-LAYER-X-DOMAIN-PAINT-ORDER`: a layer contributed `layer_only` x values the base states no order to place, so
/// the shared domain stays in paint order.
pub fn paint_order_warning(chart_id: &str, x_field: &str, layer_only: &[Value]) -> Diagnostic {
    const SAMPLE: usize = 3;
    let mut sample: Vec<String> = layer_only.iter().take(SAMPLE).map(pyrepr::py_repr).collect();
    if layer_only.len() > SAMPLE {
        sample.push("…".to_string());
    }
    diagnostic::diag::warn_layer_x_domain_paint_order(chart_id, layer_only.len(), if layer_only.len() == 1 { "y" } else { "ies" }, sample.join(", "), x_field).with_sink_param("layer_only", json!(layer_only))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(field: &str, values: &[Value]) -> Vec<Map<String, Value>> {
        values.iter().map(|value| json!({ field: value }).as_object().unwrap().clone()).collect()
    }

    fn texts(values: &[&str]) -> Vec<String> {
        values.iter().map(ToString::to_string).collect()
    }

    /// Each case is `(base, layers, sorted, domain, paint-order values)`: a value no earlier column holds joins at the end
    /// of an unordered base and in order into an ordered one, ascending or descending; only two or more contributing
    /// datasets over an unordered base warn; an authored sort never does; a null x joins nothing.
    #[test]
    fn a_layers_own_x_widens_the_domain_in_the_order_the_base_states() {
        type Case<'a> = (&'a [&'a str], &'a [&'a [Value]], bool, &'a [&'a str], Option<usize>);
        let cases: [Case<'_>; 9] = [
            (&["2024-01", "2024-03"], &[&[json!("2024-02"), json!("2024-04")]], false, &["2024-01", "2024-02", "2024-03", "2024-04"], None),
            (&["North", "South"], &[&[json!("Central")]], false, &["North", "South", "Central"], Some(1)),
            (&["a", "b"], &[&[json!("a")]], false, &["a", "b"], None),
            (&["2", "10"], &[&[json!(5)]], false, &["2", "5", "10"], None),
            (&["10", "2"], &[&[json!(5)]], false, &["10", "5", "2"], None),
            (&["North", "South"], &[&[json!("Central")]], true, &["North", "South", "Central"], None),
            (&["North"], &[&[json!("East")], &[json!("West")]], false, &["North", "East", "West"], Some(2)),
            (&["North"], &[&[Value::Null]], false, &["North"], None),
            (&["jan", "feb"], &[&[json!("mar")]], false, &["jan", "feb", "mar"], Some(1)),
        ];
        for (at, (base, layers, sorted, domain, warned)) in cases.into_iter().enumerate() {
            let stored: Vec<Vec<Map<String, Value>>> = layers.iter().map(|values| rows("x", values)).collect();
            let columns: Vec<(&[Map<String, Value>], &str)> = stored.iter().map(|rows| (rows.as_slice(), "x")).collect();
            let union = union_x_domain(&texts(base), &columns, sorted);
            assert_eq!(union.domain, domain, "case {at}: the domain");
            assert_eq!(union.paint_order.map(|order| order.len()), warned, "case {at}: the paint-order values");
        }
    }

    #[test]
    fn the_paint_order_warning_samples_three_values_and_names_the_chart() {
        let only: Vec<Value> = ["a", "b", "c", "d"].iter().map(|text| json!(text)).collect();
        let warning = paint_order_warning("c", "region", &only);
        let rendered = warning.message().unwrap();
        assert!(rendered.contains("4 x categories ('a', 'b', 'c', …)"), "{rendered}");
        assert!(rendered.contains("'region'"), "{rendered}");
    }
}
