//! Board-wide category-to-color planning: one data value gets one palette slot
//! across every chart on the board. A value's identity is its slot, not a hex,
//! so a nested board repaints the same slot from its own palette.
//!
//! Display order is deliberately absent: the plan decides which slot a value
//! owns, never the order a chart shows its values in.
//!
//! Planned once per board, before any chart binds.

use std::collections::{HashMap, HashSet};

use board_model::board::Board;
use board_model::chart::ChartLink;
use board_model::primitives::LinkSpec;
use board_model::variable::{OptionValues, StaticOptions};
use column_types::{ColumnType, Dataset};
use diagnostic::{codes, diag, Diagnostic};
use indexmap::IndexMap;
use serde_json::{json, Value};

use crate::board::ChartStyles;
use crate::run::RunResult;


/// Authored pins: data field to (value to color).
pub type Pins = IndexMap<String, IndexMap<String, String>>;

/// What one chart draws for one color field (`FieldObservation`): its distinct values in first-seen row
/// order, a null cell last as the series `null`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FieldObservation {
    pub values: Vec<String>,
    /// Each value's sum of the chart's measure (a scatter's mean), in first-seen order; empty for a chart with no
    /// additive measure, which weighs nothing.
    pub totals: IndexMap<String, f64>,
    /// The order the author explicitly asked of this chart (`stack_order: data` or `alphabetical`); empty when none.
    pub stacked: Vec<String>,
}

/// What one chart draws, per color field.
pub type ChartFieldValues = IndexMap<String, FieldObservation>;

/// The text the engine names a null color cell by: a drawn null owns a slot like any value.
const NULL_SERIES: &str = "null";

/// How a chart sizes the series it colors: the column whose sum is a series' size (a scatter's mean), a ranged bar's
/// start column, whether the author runs the measure axis backwards, and the explicit stack order asked of it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sizing<'a> {
    pub measure: Option<&'a str>,
    pub mean: bool,
    pub start: Option<&'a str>,
    pub backwards: bool,
    pub stack_order: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct CategoryColorScale {
    pub field: String,
    /// Value to palette slot, in domain order.
    pub slots: IndexMap<String, usize>,
    /// Pins naming a color outside the palette: the value still owns a slot
    /// (its companion ink indexes it) but paints this literal.
    #[serde(default)]
    pub overrides: IndexMap<String, String>,
    /// Pins whose value no chart draws; they claim no slot.
    #[serde(default)]
    pub unseen_pins: IndexMap<String, String>,
    /// A pin is written `category[N]`: it owns slot `N - 1`, and every value steps a pattern ladder or line palette by its slot.
    #[serde(default)]
    pub by_stop: bool,
    /// Values pinned to a chrome token the theme draws in light ink: each paints the ink and draws the light form of its mark.
    #[serde(default)]
    pub gray: Vec<String>,
}

impl CategoryColorScale {
    /// `value`'s `(step, span)` on a pattern ladder or line palette: its slot and the scale's highest slot + 1, the same on every chart.
    /// `None` where no pin names a stop.
    pub fn rung(&self, value: &str) -> Result<Option<(usize, usize)>, String> {
        if !self.by_stop {
            return Ok(None);
        }
        let step = *self.slots.get(value).ok_or_else(|| format!("`{value}` has no palette slot in the board's `{}` category-color scale.", self.field))?;
        Ok(Some((step, self.slots.values().max().map_or(0, |highest| highest + 1))))
    }
}

/// The color a pin paints: a `category[N]` pin is that stop of `palette`.
pub fn pin_color<'a>(pin: &'a str, palette: &'a [String]) -> Result<&'a str, String> {
    match board_model::palette::category_stop(pin) {
        None => Ok(pin),
        Some(slot) => palette.get(slot).map(String::as_str).ok_or_else(|| format!("`{pin}` names a stop past this palette's {} colors.", palette.len())),
    }
}

/// The distinct strings `field` holds in `dataset` and whether a cell is null, or `None` for a column that names
/// positions or measures (a non-null cell that is not a string, or a column not declared `string`).
fn column_values(dataset: &Dataset, field: &str) -> Option<(Vec<String>, bool)> {
    let declared_text = dataset.schema.0.get(field).is_none_or(|declared| *declared == ColumnType::String);
    let mut values: Vec<String> = Vec::new();
    let mut has_null = false;
    for cell in dataset.rows.iter().map(|row| row.get(field).unwrap_or(&Value::Null)) {
        if cell.is_null() {
            has_null = true;
            continue;
        }
        let text = cell.as_str().filter(|_| declared_text)?;
        if !values.iter().any(|seen| seen == text) {
            values.push(text.to_string());
        }
    }
    Some((values, has_null))
}

/// The distinct names a chart's `color:` field holds, in the order the plan seats them (`_observe`), over the rows the chart draws and the rows that rank its series (`ranking_rows`: the board under
/// its variables' defaults, so a filter never reshuffles the plan): the ranking view's names seat first, then the drawn
/// view's, and either view naming positions or measures disqualifies the field. `None` is a disqualified field.
pub fn observe_ranked(drawn: &Dataset, ranking: &Dataset, field: &str, pinned: bool) -> Option<Vec<String>> {
    let (mut ranking_values, ranking_null) = column_values(ranking, field)?;
    let (mut drawn_values, drawn_null) = column_values(drawn, field)?;
    let mut named = ranking_values.clone();
    named.extend(drawn_values.iter().filter(|value| !ranking_values.contains(value)).cloned());
    if !pinned && !named.is_empty() && named.iter().all(|v| column_types::is_date_like(v)) {
        return None;
    }
    if ranking_null {
        ranking_values.push(NULL_SERIES.to_string());
    }
    if drawn_null {
        drawn_values.push(NULL_SERIES.to_string());
    }
    let extra: Vec<String> = drawn_values.into_iter().filter(|value| !ranking_values.contains(value)).collect();
    ranking_values.extend(extra);
    Some(ranking_values)
}

/// Each series' sum of `measure` over `rows` (`series_totals`), or its mean (`series_means`), in first-seen order.
/// A ranged bar's measure is each bar's drawn length from `start`, not where it ends.
pub fn series_sizes(dataset: &Dataset, field: &str, sizing: &Sizing<'_>) -> IndexMap<String, f64> {
    let Some(measure) = sizing.measure else { return IndexMap::new() };
    let number = |row: &serde_json::Map<String, Value>, column: &str| row.get(column).filter(|cell| cell.is_number()).and_then(Value::as_f64);
    // `sized`: every cell of the measure is a number or null; a text one leaves the chart unweighed.
    if dataset.rows.iter().any(|row| row.get(measure).is_some_and(|cell| !cell.is_null() && !cell.is_number())) {
        return IndexMap::new();
    }
    let mut sums: IndexMap<String, (f64, usize)> = IndexMap::new();
    for row in dataset.rows.iter() {
        let Some(series) = row.get(field).filter(|cell| !cell.is_null()) else { continue };
        let size = match sizing.start {
            Some(start) => number(row, measure).zip(number(row, start)).map(|(end, start)| (end - start).abs()),
            None => number(row, measure),
        };
        if let Some(size) = size {
            let entry = sums.entry(py_series_name(series)).or_default();
            entry.0 += size;
            entry.1 += 1;
        }
    }
    let mut totals: IndexMap<String, f64> = sums.into_iter().map(|(name, (sum, n))| (name, if sizing.mean { sum / n as f64 } else { sum })).collect();
    if sizing.backwards && !totals.is_empty() {
        // A rank (1 on top) makes the smaller value the better one: flipped by magnitude, the scale size ranks on.
        let sizes: Vec<f64> = totals.values().map(|total| total.abs()).collect();
        let top = sizes.iter().copied().fold(f64::MIN, f64::max) + sizes.iter().copied().fold(f64::MAX, f64::min);
        totals = totals.into_iter().map(|(name, total)| (name, top - total.abs())).collect();
    }
    totals
}

/// `str(cell)` of a series name: the text itself.
fn py_series_name(cell: &Value) -> String {
    cell.as_str().map_or_else(|| cell.to_string(), str::to_string)
}

/// `values` in the order that has no author behind it: their own, else size. Values that are all one stem and a
/// number (`P1`..`P10`) go by the number. Otherwise the largest total takes the first slot, by magnitude (a series
/// summing to -100 draws larger than one summing to 10); each chart's totals first become shares, so charts on
/// different measures weigh equally. Ties go alphabetical (`_ranked`).
fn ranked(values: &[&str], observations: &[&FieldObservation]) -> Vec<String> {
    let numbers: Option<Vec<(String, u64)>> = values.iter().map(|value| crate::stack::ranked_number(value)).collect();
    if let Some(numbers) = numbers.filter(|numbers| numbers.windows(2).all(|pair| pair[0].0 == pair[1].0)) {
        let mut order: Vec<usize> = (0..values.len()).collect();
        order.sort_by(|a, b| numbers[*a].1.cmp(&numbers[*b].1).then_with(|| values[*a].cmp(values[*b])));
        return order.into_iter().map(|i| values[i].to_string()).collect();
    }
    let mut weight: HashMap<&str, f64> = values.iter().map(|value| (*value, 0.0)).collect();
    for chart in observations {
        let grand_total: f64 = chart.totals.values().map(|total| total.abs()).sum();
        if grand_total == 0.0 {
            continue;
        }
        for (value, total) in &chart.totals {
            if let Some(weight) = weight.get_mut(value.as_str()) {
                *weight += total.abs() / grand_total;
            }
        }
    }
    let mut ordered: Vec<&str> = values.to_vec();
    ordered.sort_by(|a, b| weight[b].total_cmp(&weight[a]).then_with(|| a.cmp(b)));
    ordered.into_iter().map(str::to_string).collect()
}

/// Every value the field seats, in slot order: what the author said (the variable's `options`, then explicit stack
/// orders), then the rest ranked (`_discover`).
fn discover(options: &[String], stacked: &[&str], drawn: &[&str], observations: &[&FieldObservation]) -> Vec<String> {
    let mut said: Vec<String> = Vec::new();
    for value in options.iter().map(String::as_str).chain(stacked.iter().copied()) {
        if !said.iter().any(|seen| seen == value) {
            said.push(value.to_string());
        }
    }
    let mut rest: Vec<&str> = Vec::new();
    for value in drawn.iter().copied() {
        if !said.iter().any(|seen| seen == value) && !rest.contains(&value) {
            rest.push(value);
        }
    }
    said.extend(ranked(&rest, observations));
    said
}

/// One scale per field some chart colors by, whether one chart or many do. One rule decides which slot each value
/// of a field takes, on every chart type: what the author said, in this order (the pins; the options of a variable
/// a chart's link sets from the field, `seeded`, in option order; then an explicit `stack_order: data` or
/// `alphabetical` on a chart); then the values' own order when they are all one stem and a number; then size, the
/// largest total first, ties alphabetical. Slot assignment never reads row order. Seeding never costs a binding:
/// options the palette cannot seat alongside the pins are left unseeded.
///
/// A field with more values than the palette seats does not bind, except an authored one, which is refused.
pub fn plan_category_colors(
    observations: &[ChartFieldValues],
    authored: &Pins,
    palette: &[String],
    seeded: &IndexMap<String, Vec<String>>,
) -> Result<IndexMap<String, CategoryColorScale>, Diagnostic> {
    let mut per_field: IndexMap<&str, Vec<&FieldObservation>> = authored.keys().map(|field| (field.as_str(), Vec::new())).collect();
    for chart in observations {
        for (field, observation) in chart {
            per_field.entry(field).or_default().push(observation);
        }
    }

    let mut scales = IndexMap::new();
    for (field, field_observations) in per_field {
        let is_authored = authored.contains_key(field);
        let options: &[String] = seeded.get(field).map_or(&[], Vec::as_slice);
        let stacked: Vec<&str> = field_observations.iter().flat_map(|o| o.stacked.iter().map(String::as_str)).collect();
        let drawn: Vec<&str> = field_observations.iter().flat_map(|o| o.values.iter().map(String::as_str)).collect();
        if drawn.is_empty() && options.is_empty() {
            continue;
        }
        let seated = discover(options, &stacked, &drawn, &field_observations);
        let seated: Vec<&str> = seated.iter().map(String::as_str).collect();
        let unseeded = (!options.is_empty()).then(|| discover(&[], &stacked, &drawn, &field_observations));
        let mut seats = Seats::for_values(authored.get(field), &seated, palette);
        let unseeded_refs: Vec<&str> = unseeded.iter().flatten().map(String::as_str).collect();
        if unseeded.is_some() && seats.needed > palette.len() {
            seats = Seats::for_values(authored.get(field), &unseeded_refs, palette);
        }
        if seats.needed > palette.len() {
            if !is_authored {
                continue;
            }
            return Err(Diagnostic::new(
                &codes::ERR_CATEGORY_COLOR_PALETTE_EXHAUSTED,
                [
                    ("field", json!(field)),
                    ("swatch_count", json!(palette.len())),
                    ("value_count", json!(seats.needed)),
                ],
            ));
        }
        scales.insert(field.to_string(), seats.into_scale(field, palette)?);
    }
    Ok(scales)
}

/// The board scale for `field` among `scales` (`category_scale_for`).
pub fn category_scale_for<'a>(scales: &'a [CategoryColorScale], field: &str) -> Option<&'a CategoryColorScale> {
    scales.iter().find(|scale| scale.field == field)
}

/// The scale a chart that draws `field` over `palette` paints from (`category_scale_for`). The plan seats against the board's palette, but a chart's own palette can be
/// shorter: a scale whose highest slot it cannot seat is dropped and the chart colors by position,
/// as it did before the board seated the field.
pub fn scale_for<'a>(scales: &'a [CategoryColorScale], field: &str, palette: &[String]) -> Option<&'a CategoryColorScale> {
    category_scale_for(scales, field).filter(|scale| scale.slots.values().all(|slot| *slot < palette.len()))
}

/// The palette slot `value` owns under `scale`, valid for a palette of `palette_len` swatches.
/// The plan seats every value any chart draws for the field, so a missing one is a
/// defect upstream; a slot past a scope's shorter palette is the engine's `ChartDataError`, never
/// a silent wrap.
pub fn slot_for(scale: &CategoryColorScale, value: &str, palette_len: usize) -> Result<usize, String> {
    let slot = *scale.slots.get(value).ok_or_else(|| {
        format!("`{value}` has no palette slot in the board's `{}` category-color scale.", scale.field)
    })?;
    if slot >= palette_len {
        return Err(format!(
            "`{value}` needs palette slot {slot} for the board's `{}` category-color scale, but this chart's palette has only {palette_len} swatches.",
            scale.field
        ));
    }
    Ok(slot)
}

/// The fill `value` paints under `scale`: its pin literal, else its palette slot (`color_at`).
pub fn color_at(scale: &CategoryColorScale, value: &str, palette: &[String]) -> Result<String, String> {
    match scale.overrides.get(value) {
        Some(pinned) => Ok(pinned.clone()),
        None => Ok(palette[slot_for(scale, value, palette.len())?].clone()),
    }
}

/// The ink a label on `value`'s fill takes (`category_ink`): a pinned literal's own ink against
/// `canvas`, else the companion of its palette slot in `companions`.
pub fn ink_at(scale: &CategoryColorScale, value: &str, companions: &[String], canvas: &str, ink: Option<&str>) -> Result<String, String> {
    match scale.overrides.get(value) {
        Some(pinned) => color::mark_ink(pinned, canvas, ink).map_err(|e| e.to_string()),
        None => Ok(companions[slot_for(scale, value, companions.len())?].clone()),
    }
}

/// The swatch of an unplanned series at `position` in its chart's series order, wrapping past the
/// palette's end as an ordinal scale cycles a short range.
pub fn position_fill(palette: &[String], position: usize) -> Result<&str, String> {
    position
        .checked_rem(palette.len())
        .map(|slot| palette[slot].as_str())
        .ok_or_else(|| "a series color read an empty palette".to_string())
}

/// The fill each of `series` paints (`series_colors`): its pin literal or board-wide slot under
/// `scale`, else, where the board binds no scale for the field, the palette slot of its position
/// in `series`.
pub fn series_colors(series: &[String], palette: &[String], scale: Option<&CategoryColorScale>) -> Result<Vec<String>, Diagnostic> {
    series
        .iter()
        .enumerate()
        .map(|(position, value)| match scale {
            None => position_fill(palette, position).map(str::to_string),
            Some(scale) => color_at(scale, value, palette),
        })
        .collect::<Result<_, String>>()
        .map_err(diag::err_internal)
}

/// A field's pins and values, laid out for seating.
struct Seats<'a> {
    /// Pins naming a value the field draws, in authored order. A pin naming
    /// anything else claims nothing: the planner sees one render's rows, and a
    /// value goes missing for reasons that are no typo (a filter, a failed sibling).
    pinned: IndexMap<&'a str, &'a str>,
    unseen: IndexMap<String, String>,
    /// Authored pins first, then the remaining values found in the data.
    domain: Vec<&'a str>,
    /// Palette swatches the field consumes: palette-member pins plus unpinned
    /// values. A pin outside the palette paints its own literal and needs none.
    needed: usize,
    by_stop: bool,
}

/// Whether `palette` lists `color` at every stop: a one-ink palette, whose stops a pattern or dash tells apart, not a color.
fn one_ink(color: &str, palette: &[String]) -> bool {
    palette.len() > 1 && palette.iter().all(|c| c.eq_ignore_ascii_case(color))
}

/// The palette slot a pin claims: the stop a `category[N]` names, else the slot of a palette color it repeats. The ink of a
/// one-ink palette names no one slot: the pin takes a free slot like any color outside the palette.
fn pin_slot(pin: &str, palette: &[String]) -> Option<usize> {
    board_model::palette::category_stop(pin)
        .or_else(|| palette.iter().position(|color| color.eq_ignore_ascii_case(pin)).filter(|_| !one_ink(pin, palette)))
}

impl<'a> Seats<'a> {

    fn for_values(
        authored: Option<&'a IndexMap<String, String>>,
        values: &[&'a str],
        palette: &[String],
    ) -> Self {
        let mut pinned = IndexMap::new();
        let mut unseen = IndexMap::new();
        for (value, color) in authored.into_iter().flatten() {
            if values.contains(&value.as_str()) {
                pinned.insert(value.as_str(), color.as_str());
            } else {
                unseen.insert(value.clone(), color.clone());
            }
        }
        let domain: Vec<&str> = pinned
            .keys()
            .copied()
            .chain(values.iter().copied().filter(|v| !pinned.contains_key(v)))
            .collect();
        let claimed: HashSet<usize> = pinned.values().filter_map(|c| pin_slot(c, palette)).collect();
        let needed = claimed.len() + domain.iter().filter(|v| !pinned.contains_key(*v)).count();
        let by_stop = pinned.values().any(|color| board_model::palette::category_stop(color).is_some());
        Seats { pinned, unseen, domain, needed, by_stop }
    }

    /// Every value takes a palette slot: pins claim theirs, the rest the next
    /// free one. An outside-the-palette pin burns a free slot while one can be
    /// spared; past that it shares a slot (and so a companion ink) with another value.
    fn into_scale(self, field: &str, palette: &[String]) -> Result<CategoryColorScale, Diagnostic> {
        let pinned_slot = |value: &str| self.pinned.get(value).and_then(|color| pin_slot(color, palette));
        // Two pins on one swatch: the same slot, or the same literal outside the palette.
        let mut owner: HashMap<Result<usize, String>, &str> = HashMap::new();
        for (value, color) in &self.pinned {
            // Pins on a one-ink palette's ink take their own slots, which its patterns or dashes tell apart.
            if board_model::palette::category_stop(color).is_none() && one_ink(color, palette) {
                continue;
            }
            let seat = pinned_slot(value).ok_or_else(|| color.to_lowercase());
            if let Some(first) = owner.insert(seat, value) {
                return Err(Diagnostic::new(
                    &codes::ERR_CATEGORY_COLOR_PIN_DUPLICATE,
                    [
                        ("color", json!(color)),
                        ("field", json!(field)),
                        ("first_value", json!(first)),
                        ("second_value", json!(value)),
                    ],
                ));
            }
        }
        let claimed: HashSet<usize> = self.domain.iter().filter_map(|v| pinned_slot(v)).collect();
        let mut free = (0..palette.len()).filter(|i| !claimed.contains(i));
        let unpinned = self.domain.iter().filter(|v| !self.pinned.contains_key(*v)).count();
        let mut spare = palette.len() - claimed.len() - unpinned;
        let mut shared = (0..palette.len()).cycle();

        let mut slots = IndexMap::new();
        let mut overrides = IndexMap::new();
        for value in &self.domain {
            let slot = match (pinned_slot(value), self.pinned.get(value)) {
                (Some(slot), _) => slot,
                (None, Some(color)) => {
                    overrides.insert(value.to_string(), color.to_string());
                    if spare > 0 {
                        spare -= 1;
                        free.next().expect("the seats needed leave a free slot")
                    } else {
                        shared.next().expect("a non-empty palette")
                    }
                }
                (None, None) => free.next().expect("the seats needed leave a free slot"),
            };
            slots.insert(value.to_string(), slot);
        }
        Ok(CategoryColorScale {
            field: field.to_string(),
            slots,
            overrides,
            unseen_pins: self.unseen,
            by_stop: self.by_stop,
            gray: Vec::new(),
        })
    }
}

/// The cells of a choice variable's options, as authored or queried.
pub fn option_cells(name: &str, variable: &board_model::variable::Variable, run: &RunResult, styles: &ChartStyles) -> Result<Vec<Value>, Diagnostic> {
    Ok(match variable.static_options().map(StaticOptions::values) {
        Some(OptionValues::Strings(texts)) => texts.iter().cloned().map(Value::String).collect(),
        Some(OptionValues::Numbers(numbers)) => numbers.iter().cloned().map(Value::Number).collect(),
        None => crate::variables::query_option_cells(name, variable, run, &styles.root_queries)?.into_iter().cloned().collect(),
    })
}

/// The options a choice variable's linked charts seed their color field with: a
/// chart whose authored link is exactly `?name={{ color }}`, where `name` is a select, radio or
/// multiselect the board declares, seeds its `color:` field with that variable's options in option
/// order, so a filter that leaves rows for one option moves no series' swatch. Each option is the text
/// the engine prints it as (a JSON scalar's own text); a list holding anything but scalars seeds nothing.
pub fn linked_options(board: &Board, styles: &ChartStyles, run: &RunResult) -> Result<IndexMap<String, Vec<String>>, Diagnostic> {
    let mut seeded = IndexMap::new();
    for (_, _, chart) in crate::placed_charts(board)? {
        let (Some(field), Some(ChartLink::On(LinkSpec::Url(link)))) = (crate::color_field(chart), chart.base().and_then(|base| base.link.as_ref())) else {
            continue;
        };
        let Some((name, _)) = board_model::primitives::link_setter(link.as_str()).filter(|(_, channel)| *channel == "color") else {
            continue;
        };
        let Some(variable) = crate::links::choice_variable(&board.body, name) else {
            continue;
        };
        let cells = option_cells(name, variable, run, styles)?;
        let Some(texts) = cells.iter().map(scalar_text).collect::<Option<Vec<_>>>() else {
            continue;
        };
        let mut options: Vec<String> = Vec::new();
        for text in texts {
            if !options.contains(&text) {
                options.push(text);
            }
        }
        if !options.is_empty() {
            seeded.insert(field.to_string(), options);
        }
    }
    Ok(seeded)
}

/// `json.dumps` of a string, number or boolean option; `None` for any other cell.
fn scalar_text(cell: &Value) -> Option<String> {
    match cell {
        Value::String(text) => Some(text.clone()),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Number(n) => Some(match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(int), ..) => int.to_string(),
            (None, Some(uint), _) => uint.to_string(),
            (None, None, Some(float)) => pyrepr::float_repr(float),
            (None, None, None) => return None,
        }),
        _ => None,
    }
}

/// `WARN-CATEGORY-COLOR-PIN-UNSEEN`: one warning per
/// field whose scale dropped a pin because this render never draws its value, when the absence is
/// definite: a chart drawing the field reads no board variable, so no filter can have hidden the
/// value, or a dropped pin is a near miss of a drawn value, a likely typo. A pin absent only from
/// variable-filtered rows is a pin for another selection, which is what pins are for: without a definite
/// absence the warning names the near-miss pins alone. It carries the `chart_id` of the first chart drawing
/// the field, which that chart's `warnings_ignore` matches.
pub fn unseen_pin_warnings(board: &Board, styles: &ChartStyles, scales: &[CategoryColorScale]) -> Result<Vec<Diagnostic>, Diagnostic> {
    let charts = crate::placed_charts(board)?;
    let mut warnings: Vec<Diagnostic> = Vec::new();
    for (id, _, chart) in &charts {
        let Some(scale) = crate::color_field(chart).and_then(|field| category_scale_for(scales, field)) else {
            continue;
        };
        if scale.unseen_pins.is_empty() || warnings.iter().any(|seen| seen.params.get("field") == Some(&json!(scale.field))) {
            continue;
        }
        let drawn: Vec<String> = scale.slots.keys().cloned().collect();
        let mut definite = false;
        for (_, _, drawing) in &charts {
            let draws_field = crate::color_field(drawing) == Some(scale.field.as_str());
            definite |= draws_field && crate::query_id(drawing)?.is_some_and(|query| !styles.variable_queries.contains(query));
        }
        // Without a definite absence only a near miss is a finding: any other pin may be for another selection.
        let values: Vec<String> = scale
            .unseen_pins
            .keys()
            .filter_map(|pin| match model_core::nearest(pin, &drawn) {
                Some(close) => Some(format!("`{pin}` (did you mean `{close}`?)")),
                None => definite.then(|| format!("`{pin}`")),
            })
            .collect();
        if values.is_empty() {
            continue;
        }
        warnings.push(
            diag::warn_category_color_pin_unseen(
                scale.field.as_str(),
                values.join(", "),
                backticked_list(&drawn),
            )
            .at_path(diagnostic::ModelPath(
                ["style", "charts", "category_colors", scale.field.as_str()]
                    .map(String::from)
                    .to_vec(),
            ))
            .with_field(scale.field.as_str())
            // The chart a per-chart `warnings_ignore` is matched against: the first chart that draws the field.
            .with_sink_param("chart_id", json!(styles.public_id(id)?)),
        );
    }
    Ok(warnings)
}

/// `backticked_list`: the values backticked and comma-joined, the first ten and a count of the rest.
pub(crate) fn backticked_list(values: &[String]) -> String {
    const MAX_LISTED_VALUES: usize = 10;
    let shown = values.iter().take(MAX_LISTED_VALUES).map(|value| format!("`{value}`")).collect::<Vec<_>>().join(", ");
    match values.len().saturating_sub(MAX_LISTED_VALUES) {
        0 => shown,
        rest => format!("{shown} and {rest} more"),
    }
}

/// `ERR-CATEGORY-COLORS-INDISTINCT` for chart `chart_id` when `fills` paint two or more categories of `field` in one color (a
/// one-ink palette), which tells no category from another; none when one category or two colors are drawn. `fix` names what tells
/// them apart in the chart's family.
pub fn indistinct(chart_id: &str, field: &str, fills: &[String], fix: &str) -> Option<Diagnostic> {
    let colors: HashSet<&str> = fills.iter().map(String::as_str).collect();
    (fills.len() > 1 && colors.len() == 1).then(|| diag::err_category_colors_indistinct(chart_id, fills.len(), field, fix))
}

#[cfg(test)]
mod pin_warning_tests {
    use super::backticked_list;

    #[test]
    fn the_drawn_values_are_capped_at_ten_and_counted() {
        let values: Vec<String> = (0..13).map(|i| format!("v{i:02}")).collect();
        let listed = backticked_list(&values);
        assert!(listed.ends_with("`v09` and 3 more"), "{listed}");
        assert!(!listed.contains("`v10`"), "{listed}");
        assert_eq!(backticked_list(&values[..10]), listed.split(" and ").next().unwrap());
    }
}
