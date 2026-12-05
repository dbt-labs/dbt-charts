//! A KPI's `style.conditional` rules over one row, and the sign rules `good` stands for. A column's
//! rules are one ordered list: every matching non-default rule contributes its outputs, the last
//! match winning per output; a `default: true` rule fires only when no other rule in the column
//! matched. A rule paints the card's background, the headline's and the label's font color and
//! weight, and the support row's font color, weight and tone; a font that extends a named font takes
//! that font's color and weight under its own. A rule color is a hex color, `transparent` or `none`,
//! sanitizes it. A rule over an aggregate is the author's error (`aggregate_operand`),
//! raised before any rule is read.

use board_model::chart::annotation::AggregateFn;
use board_model::chart::conditional_formatting::{Aggregate, Between, Bound, Operand, Predicate, Threshold};
use board_model::chart::ChartQuery;
use board_model::chart::kpi::Good;
use board_model::facet::{Color, FontWeightValue};
use board_model::ids::ChartId;
use board_model::primitives::Tone;
use board_model::style::font::NamedFont;
use board_model::style::kpi::{KpiChartStyleConditional, KpiGlyphSet, KpiTonesStyle, SingleLineFontStyleConditional};
use column_types::{ColumnType, Dataset};
use diagnostic::{diag, Diagnostic};
use indexmap::IndexMap;
use serde_json::Value;

use crate::run::RunResult;

/// What `good` draws for a cell: the sign's glyph and the color of its tone.
#[derive(Debug, Default, PartialEq)]
pub struct Signed {
    pub glyph: Option<String>,
    pub tone_color: Option<String>,
}

/// What the matched rules set on the card, the later match winning per output.
#[derive(Debug, Default, PartialEq)]
pub struct CardPatch {
    /// `background`: the card's fill, over a gradient's and the card's own.
    pub background: Option<String>,
    /// `support.font.color`.
    pub color: Option<String>,
    /// `support.font.weight`: the support row's and its glyph's weight.
    pub support_weight: Option<FontWeightValue>,
    /// `support.tone`.
    pub tone: Option<Tone>,
    /// `value.font.color`: it paints the whole headline run, over the tone `good` derives.
    pub value_color: Option<String>,
    /// `value.font.weight`: the value slot's weight.
    pub value_weight: Option<FontWeightValue>,
    /// `label.font.color` and `label.font.weight`.
    pub label_color: Option<String>,
    pub label_weight: Option<FontWeightValue>,
}

/// `json_loose_eq`: numbers compare by value (`1 == 1.0`); everything else must match in type and value.
fn loose_eq(value: &Value, want: &Value) -> bool {
    match (value, want) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        _ => value == want,
    }
}

fn same_kind_eq(value: Option<&Value>, want: &Value) -> bool {
    let value = value.unwrap_or(&Value::Null);
    matches!(value, Value::Bool(_)) == matches!(want, Value::Bool(_)) && loose_eq(value, want)
}

/// A cell a date operand orders, as days since the epoch: a date or timestamp text, or a year-shaped integer as the
/// first of that year, else `ERR-CONDITIONAL-NOT-A-DATE` naming `column`.
pub fn date_cell_day(column: &str, cell: &Value) -> Result<f64, Diagnostic> {
    let year = crate::column_kind::is_year_number(cell).then(|| cell.as_f64()).flatten();
    let day = year.map(|year| d3rs::calendar::days_from_civil(year as i32, 1, 1) as f64);
    day.or_else(|| cell.as_str().and_then(crate::time_axis::date_text_day)).ok_or_else(|| {
        Diagnostic::new(
            &diagnostic::codes::ERR_CONDITIONAL_NOT_A_DATE,
            [("column", Value::String(column.to_string())), ("value", cell.clone())],
        )
    })
}

/// Whether `p` orders by date: its `lt`, `lte`, `gt`, `gte` or `between` operand is one.
fn orders_dates(p: &Predicate) -> bool {
    let date = |b: &Bound| matches!(b, Bound::Threshold(Threshold::Date { .. }));
    [&p.lt, &p.lte, &p.gt, &p.gte].into_iter().flatten().any(date) || p.between.as_ref().is_some_and(|b| b.0.iter().any(date))
}

/// `match_predicate`. `value` is the cell as the caller reads it:
/// a KPI passes `None` for a null cell, a mark family the row's own `row.get(column)`.
fn matches(p: &Predicate, column: &str, value: Option<&Value>, family: &str) -> Result<bool, Diagnostic> {
    if p.default.is_some() {
        return Ok(true);
    }
    if let Some(want_null) = p.is_null {
        return Ok(value.is_none() == want_null);
    }
    if let Some(eq) = &p.eq {
        return Ok(same_kind_eq(value, literal(eq)?));
    }
    if let Some(ne) = &p.ne {
        return Ok(!same_kind_eq(value, literal(ne)?));
    }
    if let Some(candidates) = &p.r#in {
        if candidates.0.iter().any(|c| matches!(c.0, Value::Array(_) | Value::Object(_))) {
            return Err(diag::err_conditional_rule_invalid(family, "`in:` holds a list or object candidate, which no cell equals"));
        }
        return Ok(candidates.0.iter().any(|c| same_kind_eq(value, &c.0)));
    }
    let v = match value.filter(|cell| !cell.is_null()) {
        Some(cell) if orders_dates(p) => date_cell_day(column, cell)?,
        _ => match value.and_then(Value::as_f64).filter(|v| v.is_finite()) {
            Some(v) => v,
            None => return Ok(false),
        },
    };
    if let Some(lt) = &p.lt {
        return Ok(v < key(lt)?);
    }
    if let Some(lte) = &p.lte {
        return Ok(v <= key(lte)?);
    }
    if let Some(gt) = &p.gt {
        return Ok(v > key(gt)?);
    }
    if let Some(gte) = &p.gte {
        return Ok(v >= key(gte)?);
    }
    if let Some(Between([low, high])) = &p.between {
        return Ok(key(low)? <= v && v <= key(high)?);
    }
    Err(diag::err_internal("a conditional rule sets one predicate (the model requires exactly one)"))
}

/// `matching`: the rules to apply for `value`, in order: every non-default rule that matches, or,
/// when none did, the `default: true` rule.
/// `family` words an `in` list's non-scalar candidate under that family's name.
pub fn matching<'a, R>(rules: &'a [R], predicate: impl Fn(&R) -> &Predicate, column: &str, value: Option<&Value>, family: &str) -> Result<Vec<&'a R>, Diagnostic> {
    let (mut hits, mut default_rule) = (Vec::new(), None);
    for rule in rules {
        let p = predicate(rule);
        if p.default.is_some() {
            default_rule = Some(rule);
        } else if matches(p, column, value, family)? {
            hits.push(rule);
        }
    }
    if hits.is_empty() {
        hits.extend(default_rule);
    }
    Ok(hits)
}

/// A KPI reads one row, so a rule comparing to an aggregate (`has_aggregate`
/// over `eq`, `ne`, `lt`, `lte`, `gt`, `gte` and `between`) is the author's error, raised for the first
/// column holding one whether or not its rule matches.
pub fn aggregate_operand(id: &ChartId, conditional: &IndexMap<String, Vec<KpiChartStyleConditional>>) -> Option<Diagnostic> {
    conditional
        .iter()
        .find(|(_, rules)| rules.iter().any(|rule| has_aggregate(&rule.predicate)))
        .map(|(column, _)| diag::err_kpi_conditional_aggregate(id.as_str(), column.as_str()))
}

/// `has_aggregate`: `p` compares to an aggregate of the column, in `eq`, `ne`, `lt`, `lte`, `gt`,
/// `gte` or `between`.
pub fn has_aggregate(p: &Predicate) -> bool {
    [&p.eq, &p.ne].into_iter().flatten().any(|o| matches!(o, Operand::Extreme(_)))
        || [&p.lt, &p.lte, &p.gt, &p.gte].into_iter().flatten().chain(p.between.iter().flat_map(|b| b.0.iter())).any(|b| matches!(b, Bound::Aggregate(_)))
}

/// `resolve_mark_conditional`: the rules with their aggregate operands computed over the query's rows
/// ([`resolve_rule_aggregates`]), after the checks compile raises and this engine refuses by name: a rule column the
/// query lacks, and two columns patching one property. `properties` lists what a rule sets, each with whether it is set;
/// `unmodeled` words a refusal in the family's own name.
pub(crate) fn check_mark_rules<R: Clone>(
    id: &ChartId,
    query: Option<&ChartQuery>,
    run: &RunResult,
    rules: &IndexMap<String, Vec<R>>,
    predicate: impl Fn(&mut R) -> &mut Predicate,
    properties: impl Fn(&R) -> Vec<(&'static str, bool)>,
    unmodeled: impl Fn(&str) -> Diagnostic,
) -> Result<IndexMap<String, Vec<R>>, Diagnostic> {
    if rules.is_empty() {
        return Ok(IndexMap::new());
    }
    let dataset = run.rows_of(crate::hoisted(query)?, id)?;
    let rows = dataset.rows.as_slice();
    if let Some(row) = rows.first() {
        if let Some(column) = rules.keys().find(|column| !row.contains_key(column.as_str())) {
            return Err(unmodeled(&format!("a conditional rule on column `{column}`, which the query does not return")));
        }
    }
    let mut owner: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for (column, column_rules) in rules {
        for (property, _) in column_rules.iter().flat_map(&properties).filter(|(_, set)| *set) {
            if *owner.entry(property).or_insert(column.as_str()) != column.as_str() {
                return Err(unmodeled("conditional rules on two columns that set one property"));
            }
        }
    }
    let mut resolved = IndexMap::new();
    for (column, column_rules) in rules {
        let cells: Vec<&Value> = rows.iter().filter_map(|row| row.get(column.as_str())).filter(|cell| !cell.is_null()).collect();
        let dated = !cells.is_empty()
            && column_rules.iter().any(|rule| has_aggregate(predicate(&mut rule.clone())))
            && matches!(dataset.schema.get(column).map_err(Diagnostic::refused)?, ColumnType::Date | ColumnType::Datetime | ColumnType::DatetimeTz);
        let kept = resolve_rule_aggregates(column_rules, &predicate, column, &cells, dated, &unmodeled)?;
        if !kept.is_empty() {
            resolved.insert(column.clone(), kept);
        }
    }
    Ok(resolved)
}

/// `resolve_rule_aggregates` over `column`'s non-null cells in `dataset`, after `aggregate_error`, the engine's `ValueError` for
/// a column an aggregate cannot read; `at` is the block the rules sit in. Rules holding no aggregate pass through untouched.
pub(crate) fn resolve_column_aggregates<R: Clone>(rules: &[R], predicate: impl Fn(&R) -> &Predicate, predicate_mut: impl Fn(&mut R) -> &mut Predicate, column: &str, dataset: &Dataset, at: &str) -> Result<Vec<R>, Diagnostic> {
    if !rules.iter().any(|rule| has_aggregate(predicate(rule))) {
        return Ok(rules.to_vec());
    }
    let cells: Vec<&Value> = dataset.rows.iter().filter_map(|row| row.get(column)).filter(|cell| !cell.is_null()).collect();
    let dated = !cells.is_empty() && matches!(dataset.schema.get(column).map_err(diag::err_internal)?, ColumnType::Date | ColumnType::Datetime | ColumnType::DatetimeTz);
    if let Some(error) = rules.iter().filter(|rule| has_aggregate(predicate(rule))).find_map(|rule| aggregate_error(predicate(rule), &cells, dated, at)) {
        return Err(error);
    }
    resolve_rule_aggregates(rules, predicate_mut, column, &cells, dated, |why| diag::err_internal(why))
}

/// The engine's `ValueError` for a rule column the query's rows lack, listing the columns they have.
pub(crate) fn missing_column(column: &str, row: &serde_json::Map<String, Value>) -> Diagnostic {
    let mut available: Vec<&str> = row.keys().map(String::as_str).collect();
    available.sort_unstable();
    let available = available
        .iter()
        .map(|name| diagnostic::py_str_repr(name))
        .collect::<Vec<_>>()
        .join(", ");
    Diagnostic::raised_by_resolve(format!("ValueError: style.conditional targets column '{column}' which is not in the query result. Available: [{available}]"))
}

/// `_computed`'s `ValueError` for the first aggregate operand of `p` that reads a cell it cannot: a column that is not numeric
/// (nor, for `min()` and `max()`, `dated`), named by its first cell that is no number. `at` is the block the rule sits in.
pub(crate) fn aggregate_error(
    p: &Predicate,
    cells: &[&Value],
    dated: bool,
    at: &str,
) -> Option<Diagnostic> {
    let operands = [&p.eq, &p.ne].into_iter().flatten().filter_map(|o| {
        if let Operand::Extreme(call) = o {
            Some(call)
        } else {
            None
        }
    });
    let bounds = [&p.lt, &p.lte, &p.gt, &p.gte]
        .into_iter()
        .flatten()
        .chain(p.between.iter().flat_map(|b| b.0.iter()))
        .filter_map(|b| {
            if let Bound::Aggregate(call) = b {
                Some(call)
            } else {
                None
            }
        });
    let bad = cells
        .iter()
        .find(|cell| crate::rows::coerce_numeric_cell(Some(cell)).is_none())?;
    operands.chain(bounds).find_map(|call| {
        let function = call.r#fn?;
        let extreme = matches!(function, AggregateFn::Min | AggregateFn::Max);
        if extreme && dated {
            return None;
        }
        let name = match model_core::first_set([call.percent.as_ref()])
            .copied()
            .filter(|_| function == AggregateFn::Percentile)
        {
            Some(percent) => format!("percentile({})", d3rs::py_float::format_g(percent)),
            None => format!("{}()", function.as_str()),
        };
        let reads = if extreme {
            "a numeric or date"
        } else {
            "a numeric"
        };
        Some(Diagnostic::raised_by_resolve(format!(
            "ValueError: {at}: {name} needs {reads} column, got {}",
            diagnostic::py_repr(bad)
        )))
    })
}

/// `resolve_rule_aggregates`: `rules` with each aggregate operand computed over `cells`, the column's non-null values
/// (`dated`: a declared date or timestamp column). A rule with an aggregate over a column that holds no value matches no
/// row, so it is dropped.
pub(crate)
fn resolve_rule_aggregates<R: Clone>(rules: &[R], predicate: impl Fn(&mut R) -> &mut Predicate, column: &str, cells: &[&Value], dated: bool, unmodeled: impl Fn(&str) -> Diagnostic) -> Result<Vec<R>, Diagnostic> {
    let mut out = Vec::new();
    for rule in rules {
        let mut rule = rule.clone();
        let p = predicate(&mut rule);
        if !has_aggregate(p) {
            out.push(rule);
            continue;
        }
        if cells.is_empty() {
            continue;
        }
        for operand in [&mut p.eq, &mut p.ne].into_iter().flatten() {
            if let Operand::Extreme(call) = operand {
                *operand = Operand::Value(computed(call, column, cells, dated, &unmodeled)?.0);
            }
        }
        let bounds = [&mut p.lt, &mut p.lte, &mut p.gt, &mut p.gte].into_iter().flatten().chain(p.between.iter_mut().flat_map(|b| b.0.iter_mut()));
        for bound in bounds {
            if let Bound::Aggregate(call) = bound {
                *bound = Bound::Threshold(computed(call, column, cells, dated, &unmodeled)?.1);
            }
        }
        out.push(rule);
    }
    Ok(out)
}

/// `_computed`: `call` over `cells`, as the cell an `eq` compares with and the threshold a bound orders by. `min()` and
/// `max()` give the extreme cell itself, the first that holds it, over numbers or, in a `dated` column, over instants; the
/// rest compute over the numbers. Any other text is refused
/// by name.
fn computed(call: &Aggregate, column: &str, cells: &[&Value], dated: bool, unmodeled: impl Fn(&str) -> Diagnostic) -> Result<(Value, Threshold), Diagnostic> {
    let function = call.r#fn.ok_or_else(|| diag::err_internal("an aggregate operand names its function"))?;
    let numbers: Option<Vec<f64>> = cells.iter().map(|cell| crate::rows::coerce_numeric_cell(Some(cell))).collect();
    let extreme = matches!(function, AggregateFn::Min | AggregateFn::Max);
    let Some(numbers) = numbers else {
        if extreme && dated {
            let days = cells.iter().map(|cell| Ok((date_cell_day(column, cell)?, cell))).collect::<Result<Vec<_>, Diagnostic>>()?;
            let pick = days.iter().copied().reduce(|best, next| match function {
                AggregateFn::Min if next.0 < best.0 => next,
                AggregateFn::Max if next.0 > best.0 => next,
                _ => best,
            });
            let (day, cell) = pick.ok_or_else(|| diag::err_internal("an aggregate runs over a value"))?;
            let text = cell.as_str().ok_or_else(|| diag::err_internal("a date column's cell is date text"))?.to_string();
            return Ok(((*cell).clone(), Threshold::Date { text, day }));
        }
        return Err(unmodeled("a conditional rule over an aggregate of a column that is not numeric"));
    };
    if extreme {
        let pick = crate::annotation::aggregate(function, None, &numbers)?;
        let at = numbers.iter().position(|n| *n == pick).ok_or_else(|| diag::err_internal("an extreme is one of its values"))?;
        let cell = cells.get(at).ok_or_else(|| diag::err_internal("one cell per number"))?;
        return Ok(((*cell).clone(), Threshold::Number(pick)));
    }
    let value = crate::annotation::aggregate(function, model_core::first_set([call.percent.as_ref()]).copied(), &numbers)?;
    Ok((serde_json::json!(value), Threshold::Number(value)))
}

fn literal(operand: &Operand) -> Result<&Value, Diagnostic> {
    match operand {
        Operand::Value(v) => Ok(v),
        Operand::Extreme(_) => Err(diag::err_internal("a conditional aggregate operand reaches its match".to_string())),
    }
}

fn key(bound: &Bound) -> Result<f64, Diagnostic> {
    match bound {
        Bound::Threshold(t) => Ok(t.key()),
        Bound::Aggregate(_) => Err(diag::err_internal("a conditional aggregate bound reaches its match".to_string())),
    }
}

/// A rule's color (`sanitized_color`): a hex
/// color as written, a CSS color name as its hex, `transparent` or `none` as `transparent`. The engine errors on any other text too.
fn rule_color(color: &str) -> Result<String, Diagnostic> {
    crate::kpi::sanitized_color(color)
}

/// The board's color for `tone`.
pub fn tone_color(tones: &KpiTonesStyle, tone: Tone) -> &str {
    match tone {
        Tone::Positive => tones.positive.as_str(),
        Tone::Negative => tones.negative.as_str(),
        Tone::Warning => tones.warning.as_str(),
        Tone::Info => tones.info.as_str(),
    }
}

/// A rule font's color and weight: its own, over those of the named font it extends ([`named_font`]).
pub fn rule_font(extends: Option<&String>, color: Option<&Color>, weight: Option<&FontWeightValue>, fonts: &IndexMap<String, NamedFont>, at: &str) -> Result<(Option<Color>, Option<FontWeightValue>), Diagnostic> {
    let named = named_font(extends, fonts, at)?;
    Ok((color.or(named.and_then(|font| font.color.as_ref())).cloned(), weight.or(named.and_then(|font| font.weight.as_ref())).cloned()))
}

/// The registry font a slot extends (`expand_named_fonts`), every field of which the slot takes under its own; an unknown name
/// is the registry's error, naming the slot's authored path `at`.
pub fn named_font<'a>(extends: Option<&String>, fonts: &'a IndexMap<String, NamedFont>, at: &str) -> Result<Option<&'a NamedFont>, Diagnostic> {
    let Some(name) = extends else { return Ok(None) };
    fonts.get(name).map(Some).ok_or_else(|| {
        let mut known: Vec<&str> = fonts.keys().map(String::as_str).collect();
        known.sort_unstable();
        diag::err_font_unknown(format!("Unknown font '{name}' at {at}. Known fonts: {}.", known.join(", ")))
    })
}

fn font_of(font: Option<&SingleLineFontStyleConditional>, fonts: &IndexMap<String, NamedFont>, column: &str, color: &mut Option<String>, weight: &mut Option<FontWeightValue>) -> Result<(), Diagnostic> {
    let Some(font) = font else { return Ok(()) };
    let (set_color, set_weight) = rule_font(font.extends.as_ref(), font.color.as_ref(), font.weight.as_ref(), fonts, &format!("style.conditional.{column}"))?;
    if let Some(set) = set_color {
        *color = Some(rule_color(set.as_str())?);
    }
    if let Some(set) = set_weight {
        *weight = Some(set);
    }
    Ok(())
}

/// Every rule's named fonts resolve, matched or not, as compile raises an unknown name; nothing
/// else of a rule that does not match is read.
fn check_fonts(rule: &KpiChartStyleConditional, fonts: &IndexMap<String, NamedFont>, column: &str) -> Result<(), Diagnostic> {
    let ruled = [rule.value.as_ref().and_then(|value| value.font.as_ref()), rule.label.as_ref().and_then(|label| label.font.as_ref())];
    for font in ruled.into_iter().flatten() {
        rule_font(font.extends.as_ref(), None, None, fonts, &format!("style.conditional.{column}"))?;
    }
    if let Some(font) = rule.support.as_ref().and_then(|support| support.font.as_ref()) {
        rule_font(font.extends.as_ref(), None, None, fonts, &format!("style.conditional.{column}"))?;
    }
    Ok(())
}

/// What `rule` sets on the card: its background, the value's and label's font color and weight, and
/// the support row's font color, weight and tone.
fn apply(rule: &KpiChartStyleConditional, fonts: &IndexMap<String, NamedFont>, column: &str, out: &mut CardPatch) -> Result<(), Diagnostic> {
    if let Some(background) = &rule.background {
        out.background = Some(rule_color(background.as_str())?);
    }
    font_of(rule.value.as_ref().and_then(|value| value.font.as_ref()), fonts, column, &mut out.value_color, &mut out.value_weight)?;
    font_of(rule.label.as_ref().and_then(|label| label.font.as_ref()), fonts, column, &mut out.label_color, &mut out.label_weight)?;
    let Some(support) = &rule.support else {
        return Ok(());
    };
    if let Some(font) = &support.font {
        let (color, weight) = rule_font(font.extends.as_ref(), font.color.as_ref(), font.weight.as_ref(), fonts, &format!("style.conditional.{column}"))?;
        if let Some(color) = color {
            out.color = Some(rule_color(color.as_str())?);
        }
        if let Some(weight) = weight {
            out.support_weight = Some(weight);
        }
    }
    if let Some(tone) = support.tone {
        out.tone = Some(tone);
    }
    Ok(())
}

/// The support row's patch from every column's rules, each tested against its own cell of `row`.
pub fn card_patch(conditional: &IndexMap<String, Vec<KpiChartStyleConditional>>, row: &serde_json::Map<String, Value>, fonts: &IndexMap<String, NamedFont>) -> Result<CardPatch, Diagnostic> {
    let mut out = CardPatch::default();
    for (column, rules) in conditional {
        let Some(cell) = row.get(column) else {
            return Err(missing_column(column, row));
        };
        let cell = Some(cell).filter(|cell| !cell.is_null());
        for rule in rules {
            check_fonts(rule, fonts, column)?;
        }
        for rule in matching(rules, |rule| &rule.predicate, column, cell, "kpi")? {
            apply(rule, fonts, column, &mut out)?;
        }
    }
    Ok(out)
}

/// The sign rules `good` stands for on `cell`, as the outputs they give it. A positive
/// value takes the `up` glyph and a negative one the `down` glyph, each in the tone of its direction
/// (`good: up` makes up positive), and zero the `neutral` glyph alone. A null cell matches none.
/// `cell` is a number or none: a cell that reads as no number draws no sign, as a strict `as_f64`
/// does, and the engine's resolve rejects the rest.
pub fn good_overrides(good: Good, glyphs: &KpiGlyphSet, tones: &KpiTonesStyle, cell: Option<&Value>) -> Result<Signed, Diagnostic> {
    let mut out = Signed::default();
    let (Some(up), Some(down)) = (&glyphs.up, &glyphs.down) else {
        return Err(diag::err_internal("a KPI `good` reaches bind with no `up` or `down` glyph, which resolve rejects"));
    };
    let (up_tone, down_tone) = match good {
        Good::Up => (Tone::Positive, Tone::Negative),
        Good::Down => (Tone::Negative, Tone::Positive),
    };
    let Some(v) = cell.and_then(Value::as_f64) else {
        return Ok(out);
    };
    let (glyph, tone) = if v > 0.0 {
        (up, Some(up_tone))
    } else if v < 0.0 {
        (down, Some(down_tone))
    } else {
        match &glyphs.neutral {
            Some(neutral) => (neutral, None),
            None => return Ok(out),
        }
    };
    out.glyph = Some(glyph.clone());
    out.tone_color = tone.map(|tone| tone_color(tones, tone).to_string());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn date(day: u8) -> Bound {
        let text = format!("2026-01-{day:02}");
        Bound::Threshold(Threshold::Date { text, day: d3rs::calendar::days_from_civil(2026, 1, day) as f64 })
    }

    fn rule(predicate: Predicate) -> KpiChartStyleConditional {
        KpiChartStyleConditional { predicate, background: None, value: None, label: None, support: None }
    }

    fn unset() -> Predicate {
        Predicate { eq: None, ne: None, lt: None, lte: None, gt: None, gte: None, between: None, r#in: None, is_null: None, default: None }
    }

    #[test]
    fn a_date_rule_orders_date_cells_and_refuses_any_other_cell() {
        let gt = rule(Predicate { gt: Some(date(1)), ..unset() });
        assert!(matches(&gt.predicate, "d", Some(&json!("2026-01-02")), "pie").unwrap());
        assert!(!matches(&gt.predicate, "d", Some(&json!("2025-12-31")), "pie").unwrap());
        assert!(!matches(&gt.predicate, "d", None, "pie").unwrap());
        let between = rule(Predicate { between: Some(Between([date(1), date(31)])), ..unset() });
        assert!(matches(&between.predicate, "d", Some(&json!("2026-01-31")), "pie").unwrap());
        let err = matches(&between.predicate, "d", Some(&json!(42)), "pie").unwrap_err();
        assert!(err.starts_with("ERR-CONDITIONAL-NOT-A-DATE"), "{err}");
    }

    #[test]
    fn a_year_shaped_integer_cell_compares_as_the_first_of_its_year() {
        let gte = rule(Predicate { gte: Some(date(1)), ..unset() });
        assert!(matches(&gte.predicate, "year", Some(&json!(2026)), "bar").unwrap());
        assert!(matches(&gte.predicate, "year", Some(&json!(2027)), "bar").unwrap());
        assert!(!matches(&gte.predicate, "year", Some(&json!(2025)), "bar").unwrap());
        let err = matches(&gte.predicate, "year", Some(&json!(12)), "bar").unwrap_err();
        assert!(err.starts_with("ERR-CONDITIONAL-NOT-A-DATE"), "{err}");
    }

    /// An `in` list holding a list or object matches no cell, and the rule is refused naming its family.
    #[test]
    fn an_in_rule_with_a_non_scalar_candidate_is_refused_and_a_scalar_list_matches() {
        let nested: Predicate = board_model::fixtures::build(&json!({"in": [["nested"]]})).unwrap();
        let err = matches(&nested, "c", Some(&json!("nested")), "table").unwrap_err();
        assert!(err.contains("`in:` holds a list or object candidate") && err.contains("table"), "{err}");
        let scalars: Predicate = board_model::fixtures::build(&json!({"in": ["a", 2]})).unwrap();
        assert!(matches(&scalars, "c", Some(&json!(2)), "table").unwrap());
        assert!(!matches(&scalars, "c", Some(&json!("b")), "table").unwrap());
    }

    fn predicate(authored: Value) -> Predicate {
        board_model::fixtures::build(&authored).unwrap()
    }

    fn hit(authored: Value, cell: Option<Value>) -> bool {
        matches(&predicate(authored), "c", cell.as_ref(), "table").unwrap()
    }

    /// `eq` and `ne` never equate a boolean with a number (`1 == True` in Python): a cross-type pair fails `eq` and satisfies `ne`.
    #[test]
    fn eq_and_ne_hold_a_boolean_apart_from_a_number() {
        assert!(hit(json!({"eq": "urgent"}), Some(json!("urgent"))));
        assert!(!hit(json!({"eq": "urgent"}), Some(json!("normal"))));
        assert!(!hit(json!({"eq": true}), Some(json!(1))));
        assert!(hit(json!({"eq": true}), Some(json!(true))));
        assert!(hit(json!({"ne": true}), Some(json!(1))));
        assert!(!hit(json!({"ne": true}), Some(json!(true))));
    }

    /// An ordering rule never reads a numeric string, text or a missing cell as a number; its bounds are inclusive where it says so.
    #[test]
    fn an_ordering_rule_reads_numbers_only() {
        assert!(!hit(json!({"lte": 30}), Some(json!("29.5"))));
        assert!(hit(json!({"lte": 30}), Some(json!(30))));
        assert!(hit(json!({"gt": 90}), Some(json!(91))));
        assert!(!hit(json!({"gt": 90}), Some(json!(90))));
        assert!(hit(json!({"between": [10, 20]}), Some(json!(15))));
        assert!(hit(json!({"between": [10, 20]}), Some(json!(20))));
        assert!(!hit(json!({"between": [10, 20]}), Some(json!(21))));
        assert!(!hit(json!({"gt": 1}), Some(json!("Zed"))));
        assert!(!hit(json!({"gt": 1}), None));
    }

    #[test]
    fn is_null_matches_a_missing_cell_only_and_in_matches_any_scalar_candidate() {
        assert!(hit(json!({"is_null": true}), None));
        assert!(!hit(json!({"is_null": true}), Some(json!(5))));
        assert!(hit(json!({"in": ["a", "b"]}), Some(json!("b"))));
        assert!(!hit(json!({"in": ["a", "b"]}), Some(json!("c"))));
    }

    #[test]
    fn a_predicate_naming_no_operator_is_an_internal_error() {
        let err = matches(&unset(), "c", Some(&json!(1)), "table").unwrap_err();
        assert_eq!(err.code, "ERR-INTERNAL");
    }

    fn rules(rule: Value) -> IndexMap<String, Vec<KpiChartStyleConditional>> {
        IndexMap::from([("g".to_string(), vec![board_model::fixtures::build(&rule).unwrap()])])
    }

    fn accent() -> IndexMap<String, NamedFont> {
        IndexMap::from([("accent".to_string(), board_model::fixtures::build(&json!({"color": "#8a2be2", "weight": 700})).unwrap())])
    }

    /// A rule font that extends a named font takes that font's color and weight under its own, as
    /// `expand_named_fonts` lays a slot's fields over its registry entry.
    #[test]
    fn a_rule_font_extends_its_named_font_under_its_own_fields() {
        let rule = json!({"default": true, "value": {"font": {"extends": "accent"}}, "support": {"font": {"extends": "accent", "color": "#111111"}}});
        let row = serde_json::Map::from_iter([("g".to_string(), json!(1))]);
        let patch = card_patch(&rules(rule), &row, &accent()).unwrap();
        assert_eq!(patch.value_color.as_deref(), Some("#8a2be2"));
        assert_eq!(patch.value_weight, accent()["accent"].weight.clone());
        assert_eq!(patch.color.as_deref(), Some("#111111"));
        assert_eq!(patch.support_weight, accent()["accent"].weight.clone());
    }

    #[test]
    fn a_rule_font_that_extends_an_unknown_font_is_the_font_registrys_error() {
        let rule = json!({"default": true, "label": {"font": {"extends": "nope"}}});
        let row = serde_json::Map::from_iter([("g".to_string(), json!(1))]);
        let err = card_patch(&rules(rule), &row, &accent()).unwrap_err();
        assert_eq!(err.code, "ERR-FONT-UNKNOWN");
    }
}
