//! The laws that label a value-axis ladder with numerals, shared by the resolve stage that bakes
//! them and the renderer that re-derives them once a legend view refits the axis:
//! does a ladder compact and at what magnitude,
//! and the fixed-point precision a ladder that does not compact writes its rungs with.

use crate::invariant::at;

/// The exponents of d3's SI prefixes — the tiers a
/// shared scale may land on.
pub const TIERS: &[i32] = &[3, 6, 9, 12];

/// A set compacts only when its extreme value, written out in plain
/// digits, reaches this many integer digits.
pub const COMPACTION_DIGIT_THRESHOLD: u32 = 6;

/// Once the magnitude is chosen, the extreme value at that scale reaching
/// this many integer digits means the suffix must repeat rather than
/// anchor once.
pub const MODE_TRIGGER_DIGITS: u32 = 4;

/// A set of values stops sharing one letter when a member would print this many integer digits in it (`14,700k`); every
/// member then writes out its exact grouped digits. A ruler's trigger is [`MODE_TRIGGER_DIGITS`].
pub const SET_DIGIT_LIMIT: u32 = 5;

/// `SuffixMode` — which of the two compacting modes a shared scale uses.
/// `ResolvedColumnSharedScale.mode`'s own two string values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuffixMode {
    Anchor,
    Repeat,
}

impl SuffixMode {
    pub fn as_str(self) -> &'static str {
        match self {
            SuffixMode::Anchor => "anchor",
            SuffixMode::Repeat => "repeat",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SharedScale {
    pub exponent: i32,
    pub mode: SuffixMode,
}

/// Digits before the decimal point in `value`'s
/// plain, written-out form. Truncates rather than rounds.
pub fn integer_digit_count(value: f64) -> u32 {
    value.abs().floor().to_string().len() as u32
}

/// [`SuffixMode::Repeat`] when the scaled extreme prints [`MODE_TRIGGER_DIGITS`] or more digits,
/// else [`SuffixMode::Anchor`].
pub fn mode_for_scaled_extreme(scaled_extreme: f64) -> SuffixMode {
    if integer_digit_count(scaled_extreme) >= MODE_TRIGGER_DIGITS {
        SuffixMode::Repeat
    } else {
        SuffixMode::Anchor
    }
}

/// The largest SI tier (at or above thousands)
/// `step` divides into evenly (a whole multiple, float-noise tolerant —
/// `nice_tick_values` rounds to 10 decimal places).
pub fn largest_tier_dividing(step: f64) -> Option<i32> {
    let mut tiers: Vec<i32> = TIERS.to_vec();
    tiers.sort_unstable_by(|a, b| b.cmp(a));
    for tier in tiers {
        let ratio = step / 10f64.powi(tier);
        if ratio >= 1.0 && (ratio - ratio.round()).abs() <= 1e-9 * ratio.round().abs().max(1.0) {
            return Some(tier);
        }
    }
    None
}

/// `shared_scale_for_ladder`: resolve the shared scale for a `nice_tick_
/// values`-produced axis ladder, or `None` if it doesn't compact. The
/// magnitude comes from the tick STEP (never a majority vote over the
/// ticks — we chose them ourselves, so voting would be circular): some SI
/// tier at or above thousands must divide the step evenly, and the extreme
/// tick, written out in plain digits, must reach the compaction-digit
/// threshold.
pub fn shared_scale_for_ladder(ticks: &[f64]) -> Option<SharedScale> {
    if ticks.len() < 2 {
        return None;
    }
    let step = (*at(ticks, 1) - *at(ticks, 0)).abs();
    let tier = largest_tier_dividing(step)?;
    let extreme = ticks.iter().fold(0.0_f64, |acc, &t| acc.max(t.abs()));
    if integer_digit_count(extreme) < COMPACTION_DIGIT_THRESHOLD {
        return None;
    }
    let tier = rolled_up_tier(tier, step, extreme);
    Some(SharedScale {
        exponent: tier,
        mode: mode_for_scaled_extreme(extreme / 10f64.powi(tier)),
    })
}

/// `tier`, or the next tier up when the top tick would
/// print 4+ digits and `step` is a whole number of tenths of that next tier
/// (500k -> `0.5M`; 250k stays in thousands).
fn rolled_up_tier(tier: i32, step: f64, extreme: f64) -> i32 {
    let Some(&next) = TIERS.iter().filter(|&&t| t > tier).min() else { return tier };
    if integer_digit_count(extreme / 10f64.powi(tier)) < MODE_TRIGGER_DIGITS {
        return tier;
    }
    let tenths = step / 10f64.powi(next) * 10.0;
    if tenths >= 1.0 && (tenths - tenths.round()).abs() <= 1e-9 * tenths.round().abs().max(1.0) {
        next
    } else {
        tier
    }
}

/// The SI tier `value`'s own magnitude falls into, `None` below thousands.
fn natural_tier(value: f64) -> Option<i32> {
    TIERS.iter().rev().copied().find(|&tier| value.abs() >= 10f64.powi(tier))
}

/// The tier of a run of labels: its natural tier, and 0 below thousands, where a label carries no letter.
pub fn run_tier(value: f64) -> Option<i32> {
    if value.abs() < 1e3 { Some(0) } else { natural_tier(value) }
}

/// The SI tier most of `values` fall in: every non-zero value votes its `tier`, and a `None` vote is no tier. Where
/// tiers tie the higher one wins; a tie that includes `None` has no tier.
fn majority_tier(values: &[f64], tier: fn(f64) -> Option<i32>) -> Option<i32> {
    let mut tally: Vec<(Option<i32>, usize)> = Vec::new();
    for tier in values.iter().filter(|&&value| value != 0.0).map(|&value| tier(value)) {
        match tally.iter_mut().find(|(seen, _)| *seen == tier) {
            Some((_, count)) => *count += 1,
            None => tally.push((tier, 1)),
        }
    }
    let top_count = tally.iter().map(|&(_, count)| count).max()?;
    let tied: Vec<Option<i32>> = tally.iter().filter(|&&(_, count)| count == top_count).map(|&(tier, _)| tier).collect();
    if tied.contains(&None) {
        return None;
    }
    tied.into_iter().flatten().max()
}

/// `majority_letter`: the magnitude most of a set's nonzero values fall in, a long member or not. A support-table strip
/// row shares it whatever its members' lengths: its cells are the tightest budget in the system (RJ 2026-07-30: "The strip
/// keeps compacting and accepts the long outlier").
pub fn majority_letter(values: &[f64]) -> Option<i32> {
    majority_tier(values, natural_tier)
}

/// `shared_letter`: the [`majority_letter`] of a set, or `None` when there is none or a member would print
/// [`SET_DIGIT_LIMIT`] digits in it (the set writes out its exact digits).
pub fn shared_letter(values: &[f64]) -> Option<i32> {
    majority_letter(values).filter(|&tier| fits_letter(values, tier))
}

/// Whether every one of `values` prints fewer than [`SET_DIGIT_LIMIT`] integer digits in `10^tier` units, rounded as it
/// prints (9,999.6k is `10,000k`).
fn fits_letter(values: &[f64], tier: i32) -> bool {
    values.iter().all(|value| integer_digit_count((value / 10f64.powi(tier)).round()) < SET_DIGIT_LIMIT)
}

/// `shared_scale_for_column`: the one magnitude a table column's values share ([`shared_letter`]), or `None` when the
/// column does not compact: none is shared, or its extreme value is short of the compaction digits. A column anchors its
/// letter, whatever digits it prints; repeating it is a ruler's mode.
pub fn shared_scale_for_column(values: &[f64]) -> Option<SharedScale> {
    let exponent = shared_letter(values)?;
    let extreme = values.iter().fold(0.0_f64, |acc, &value| acc.max(value.abs()));
    if integer_digit_count(extreme) < COMPACTION_DIGIT_THRESHOLD {
        return None;
    }
    Some(SharedScale { exponent, mode: SuffixMode::Anchor })
}

/// `forced_shared_scale`: the scale a column takes when a sibling prints SI and its own vote declined: the
/// unit of its largest value. `None` when that value is below thousands or a member would print [`SET_DIGIT_LIMIT`]
/// digits in the unit.
pub fn forced_shared_scale(values: &[f64]) -> Option<SharedScale> {
    let extreme = values.iter().fold(0.0_f64, |acc, &value| acc.max(value.abs()));
    let exponent = natural_tier(extreme).filter(|&tier| fits_letter(values, tier))?;
    Some(SharedScale { exponent, mode: SuffixMode::Anchor })
}

/// The `ruler_digit_format` and `non_compacting_tick_format`
/// shared tail: `dataclasses.replace(parsed, type="f", precision=…,
/// trim=True, comma=True, symbol="", width=None, zero=False)` serialized —
/// every field but `precision`/`sign` is fixed by that replace; `sign`
/// (`'-'`, the default, writes nothing) is the one field a source spec can
/// still carry through.
pub fn digit_spec_str(sign: char, precision: usize) -> String {
    let sign_str = if sign == '-' {
        String::new()
    } else {
        sign.to_string()
    };
    format!("{sign_str},.{precision}~f")
}

/// The finest grid, in decimal places, a fixed-point spec writes a ladder's step to.
const MAX_STEP_PRECISION: i32 = 10;

/// `non_compacting_tick_format`: the spec the ladder `ticks` paints with when it
/// does NOT compact, `(currency prefix, digit-only spec,
/// precision)`. Precision is [`Ceiling::Step`]'s; a `%` step is read in
/// displayed percent points. An SI source is rebuilt as the trimmed,
/// comma-grouped fixed-point digit spec; a fixed-point source keeps its own
/// type, sign and grouping and is not trimmed, so every rung carries the
/// decimal. A step finer than the fixed-point grid takes the scientific register
/// at the format's own significant figures, whose precision is `None`: it has no
/// decimal position to pad.
pub fn non_compacting_tick_format(
    format_spec: &str,
    ticks: &[f64],
) -> Result<(String, String, Option<usize>), String> {
    let parts =
        crate::format::parse_parts(format_spec).map_err(|e| format!("{format_spec}: {e}"))?;
    let exponent = if parts.type_ == '%' { -2 } else { 0 };
    let prefix = if parts.symbol { "$" } else { "" }.to_string();
    let sign = if parts.sign == '-' {
        String::new()
    } else {
        parts.sign.to_string()
    };
    let Some(SetPlaces { decimals, .. }) = set_places(ticks, exponent, Ceiling::Step, false) else {
        let digits = parts.precision.map_or(String::new(), |p| format!(".{p}"));
        return Ok((prefix, format!("{sign}{digits}~e"), None));
    };
    let precision = decimals as usize;
    if parts.type_ == 's' {
        return Ok((
            prefix,
            digit_spec_str(parts.sign, precision),
            Some(precision),
        ));
    }
    let comma = if parts.comma { "," } else { "" };
    Ok((
        prefix,
        format!("{sign}{comma}.{precision}{}", parts.type_),
        Some(precision),
    ))
}

/// Which rung wears a unit written once; zero never takes one.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    /// The topmost label of a vertical axis.
    Highest,
    /// The topmost label of a reversed vertical axis.
    Lowest,
    /// A row (an authored `repeat: anchor`): the largest positive rung, else the most negative.
    Row,
}

impl Anchor {
    pub fn of(vertical: bool, reversed: bool) -> Self {
        match (vertical, reversed) {
            (true, false) => Self::Highest,
            (true, true) => Self::Lowest,
            (false, _) => Self::Row,
        }
    }

    pub fn rung(self, drawn: &[f64]) -> Option<f64> {
        let nonzero = drawn.iter().copied().filter(|&v| v != 0.0);
        match self {
            Self::Highest => nonzero.reduce(f64::max),
            Self::Lowest => nonzero.reduce(f64::min),
            Self::Row => nonzero.reduce(|best, v| if (v > 0.0 && v > best) || (best < 0.0 && v < best) { v } else { best }),
        }
    }
}

/// `tick_min_step_for_format`: the smallest step a fixed-decimal d3 spec can
/// distinguish, or `None`. `d` is always whole; `f` derives `10^-precision`; `%`
/// derives two extra zeros of precision (it multiplies by 100 first). A
/// precision-less `f`/`%` takes d3's own default of 6. Every other type, or a
/// spec d3 cannot parse (a native predefined name), has none.
pub fn tick_min_step_for_format(spec: &str) -> Option<f64> {
    if spec.is_empty() {
        return None;
    }
    let parts = crate::format::parse_parts(spec).ok()?;
    let precision = parts.precision.unwrap_or(6) as i32;
    match parts.type_ {
        'd' => Some(1.0),
        'f' => Some(10f64.powi(-precision)),
        '%' => Some(10f64.powi(-(precision + 2))),
        _ => None,
    }
}

/// What deciding a ladder's labels reads of an axis, as plain values: resolve gets them from the
/// axis it is baking, the renderer from the axis it was handed, and both decide with the same
/// function.
pub struct LabelInputs<'a> {
    /// The format's spec when it is SI-shaped and the axis may compact (not a raw spec that
    /// `force_right` only right-aligned).
    pub si_format: Option<&'a str>,
    /// The format's spec when it is a house fixed-decimal format (percent, currency_full, ...).
    pub fixed_decimal_format: Option<&'a str>,
    /// The author named a predefined format.
    pub format_is_house: bool,
    /// The format carries a prefix or suffix text.
    pub format_affixed: bool,
    /// The authored magnitude-word register.
    pub notation: Option<&'a str>,
    /// `anchor` or `every`: how the affix repeats.
    pub repeat: Option<&'a str>,
    pub label_expr_authored: bool,
    /// The ticks stack into a column (everything but a horizontal bar's measure axis).
    pub column_forming: bool,
    /// The value axis runs from its high end, so its topmost rung is its lowest.
    pub reversed: bool,
    /// The labels end up anchored at the axis's start.
    pub start_anchored: bool,
    /// The label font has tabular figures.
    pub tabular: bool,
}

/// The magnitude ruler a ladder is labeled with.
pub struct RulerChoice {
    pub exponent: i32,
    pub mode: SuffixMode,
    /// A currency symbol leads the digits.
    pub currency: bool,
    pub digit_spec: String,
    /// `analytic` or `narrative`.
    pub register: String,
    /// Non-suffixed ticks reserve the suffix's width, and mixed decimals are padded to align.
    pub reserve: bool,
    pub prefix_repeats: bool,
}

/// Why a ladder could not be labeled.
pub enum LabelError {
    /// A column-forming axis needs a font whose digits share one width.
    ColumnNeedsTabularFont,
    Other(String),
}

impl From<String> for LabelError {
    fn from(message: String) -> Self {
        LabelError::Other(message)
    }
}

/// The decision of the ruler `ticks` are labeled with, or `None`
/// for every one of its early-return gates (the ladder does not compact, no SI format, an authored
/// `label.expr`, or a start-anchored column-forming axis).
pub fn decide_ruler(inputs: &LabelInputs, ticks: &[f64]) -> Result<Option<RulerChoice>, LabelError> {
    let Some(raw_scale) = shared_scale_for_ladder(ticks) else { return Ok(None) };
    let Some(si_format) = inputs.si_format else { return Ok(None) };
    if inputs.label_expr_authored || (inputs.column_forming && inputs.start_anchored) {
        return Ok(None);
    }
    let mode = if inputs.column_forming { raw_scale.mode } else { SuffixMode::Repeat };
    let parts = crate::format::parse_parts(si_format).map_err(|e| format!("{si_format}: {e}"))?;
    let register = inputs.notation.unwrap_or(if mode == SuffixMode::Anchor { "analytic" } else { "narrative" });
    if inputs.column_forming && !inputs.tabular {
        return Err(LabelError::ColumnNeedsTabularFont);
    }
    Ok(Some(RulerChoice {
        exponent: raw_scale.exponent,
        mode,
        currency: parts.symbol,
        // One trimmed place, not the step's: a ruler also prints rungs off its ladder (a legend view's lone `−0.5M`).
        digit_spec: digit_spec_str(parts.sign, 1),
        register: register.to_string(),
        reserve: inputs.column_forming,
        prefix_repeats: inputs.repeat.map_or(!inputs.column_forming, |r| r == "every"),
    }))
}

/// The labels of a ladder that does not compact: every rung written in full, to the precision the
/// step needs.
pub struct TickLabelChoice {
    pub prefix: String,
    pub digit_spec: String,
    /// `None` for the scientific register, which has no decimal position.
    pub precision: Option<usize>,
    /// Where the affix is written once; `None` when every rung wears it.
    pub anchor: Option<Anchor>,
    /// Mixed decimals are padded to align, when the rungs carry more than one depth.
    pub pad_decimals: bool,
}

/// Python's `tick_label` decision: how a ladder that does not compact is
/// labeled, `None` when the format is not one resolve derives a precision for (a literal spec stays as
/// written) or the ladder has fewer than two distinct rungs. `drawn_ticks` are the rungs inside the
/// domain.
pub fn decide_tick_label(inputs: &LabelInputs, ticks: &[f64], drawn_ticks: &[f64]) -> Result<Option<TickLabelChoice>, String> {
    let compacts = !drawn_ticks.is_empty() && shared_scale_for_ladder(drawn_ticks).is_some();
    let step_format = inputs.fixed_decimal_format.or(if compacts { None } else { inputs.si_format });
    let two_distinct_rungs = ticks.len() >= 2 && *at(ticks, 0) != *at(ticks, 1);
    let (Some(step_format), true, true) = (step_format, two_distinct_rungs, inputs.format_is_house && !inputs.label_expr_authored) else {
        return Ok(None);
    };
    let (prefix, digit_spec, precision) = non_compacting_tick_format(step_format, ticks)?;
    let anchored = match inputs.repeat {
        None => inputs.column_forming,
        Some(repeat) => repeat == "anchor",
    };
    let anchor = ((!prefix.is_empty() || inputs.format_affixed) && anchored).then(|| Anchor::of(inputs.column_forming, inputs.reversed));
    Ok(Some(TickLabelChoice {
        prefix,
        digit_spec,
        precision,
        anchor,
        pad_decimals: precision.is_some() && inputs.column_forming && !inputs.start_anchored && inputs.tabular,
    }))
}

/// The effective align: a resolved `left` or `right` stays and any other becomes `center`; with
/// none, it is the side opposite the `edge`.
pub fn effective_align<'a>(resolved_align: Option<&'a str>, edge: Option<&str>) -> Option<&'a str> {
    if let Some(a) = resolved_align {
        return Some(if a == "left" || a == "right" {
            a
        } else {
            "center"
        });
    }
    match edge {
        Some("right") => Some("left"),
        Some("left") => Some("right"),
        _ => None,
    }
}

/// Whether the label-align fallback fires: an edge label whose effective align is `center`, or
/// equals the edge under an upper or lower case.
pub fn label_align_fallback_fires(label_align: Option<&str>, edge: Option<&str>, case: &str) -> bool {
    if !matches!(edge, Some("left") | Some("right")) {
        return false;
    }
    let effective = effective_align(label_align, edge);
    effective == Some("center") || (effective == edge && matches!(case, "upper" | "lower"))
}

/// The align that actually reaches
/// paint, after render's own-side/center safety net.
pub fn render_align<'a>(
    label_align: Option<&'a str>,
    edge: Option<&str>,
    fallback_fires: bool,
) -> Option<&'a str> {
    effective_align(if fallback_fires { None } else { label_align }, edge)
}

/// `run_joins_axis`: whether a run of value labels prints bare digits in its value axis's magnitude
/// (`10^axis_exponent`). It joins when more than half its nonzero labels fall in that magnitude (0 below
/// thousands) and none would print below 0.1 in it; an even split does not.
pub fn run_joins_axis(values: &[f64], axis_exponent: i32) -> bool {
    let nonzero: Vec<f64> = values.iter().filter(|value| **value != 0.0).map(|value| value.abs()).collect();
    let in_axis_tier = nonzero.iter().filter(|value| run_tier(**value) == Some(axis_exponent)).count();
    in_axis_tier * 2 > nonzero.len() && nonzero.iter().all(|value| value / 10f64.powi(axis_exponent) >= 0.1)
}

/// What bounds the decimals a set shares, before any all-zero place is dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ceiling {
    /// Enough decimals for the figures (6 when `None`) at the smallest ordinary label of the set's magnitude.
    Figures(Option<usize>),
    /// Enough decimals for the figures at the integer-digit count most labels of 1 or more have, never more than any label
    /// carries (`4.5` stays `4.5`, not `4.50`), and never more than `cap` where the format trims.
    Fixed { figures: usize, cap: Option<u32> },
    /// The percent spec's own precision (6 when `None`); no places at all when a nonzero label would print below 0.1.
    Percent(Option<usize>),
    /// A ladder's rungs (an axis's ticks, a scale): the places its step (the first two values) needs, so a half-step never
    /// rounds away; `set_places` is `None` for a step finer than the fixed-point grid.
    Step,
}

/// The places a set of labels shares in `10^exponent` units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetPlaces {
    pub decimals: u32,
    /// The integer digits most of the set's labels have.
    pub ordinary_digits: u32,
    /// The decimals left once every trailing place is dropped that loses no information: every ordinary label's raw value
    /// is exact without it (`2.0m 1.4m`, not `2.00m 1.40m`; `40.0%` for 40.04, never a trim that rounds); every percent
    /// label's, for a percent set. A label keeps the rest, zeros included where they are digits of its own number
    /// (`39.8 40 40.1`, `5.10k`), and every percent label all of them (`39.8% 40.0%`).
    pub pad: u32,
}

/// `set_places`: the one law of the places a set of labels shares, in `10^exponent` units under `ceiling`. `in_tier_only`
/// limits the vote to labels whose magnitude is `exponent`'s. `None` where the ceiling finds no labels to vote or a
/// percent set cannot share (a nonzero label prints below 0.1).
pub fn set_places(values: &[f64], exponent: i32, ceiling: Ceiling, in_tier_only: bool) -> Option<SetPlaces> {
    let decimals = match ceiling {
        Ceiling::Figures(figures) => {
            let scaled: Vec<f64> = values.iter().filter(|value| **value != 0.0 && run_tier(**value) == Some(exponent)).map(|value| value.abs() / 10f64.powi(exponent)).collect();
            let ordinary = most_common(scaled.iter().map(|value| integer_digit_count(*value)))?;
            let pivot = scaled.iter().copied().filter(|value| integer_digit_count(*value) == ordinary).fold(f64::INFINITY, f64::min);
            (figures.unwrap_or(6) as i64 - (pivot.log10().floor() as i64 + 1)).max(0) as u32
        }
        Ceiling::Fixed { figures, cap } => {
            let ordinary = most_common(values.iter().filter(|value| value.abs() >= 1.0).map(|value| integer_digit_count(*value)))?;
            let carried = values.iter().map(|value| needed_places(*value)).max().unwrap_or(0);
            let needed = (figures as u32).saturating_sub(ordinary).min(carried);
            cap.map_or(needed, |cap| needed.min(cap))
        }
        Ceiling::Percent(precision) => {
            if values.iter().any(|value| *value != 0.0 && value.abs() * 100.0 < 0.1) {
                return None;
            }
            precision.map_or(6, |precision| precision as u32)
        }
        Ceiling::Step => {
            let [first, second, ..] = values else { return None };
            let step = (second - first).abs();
            let step = if exponent < 0 { step * 10f64.powi(-exponent) } else { step / 10f64.powi(exponent) };
            if step < 10f64.powi(-MAX_STEP_PRECISION) {
                return None;
            }
            let written = format!("{:.*}", MAX_STEP_PRECISION as usize, (step * 10f64.powi(MAX_STEP_PRECISION)).round() / 10f64.powi(MAX_STEP_PRECISION));
            written.trim_end_matches('0').split_once('.').map_or(0, |(_, places)| places.len() as u32)
        }
    };
    let scaled: Vec<f64> = values
        .iter()
        .filter(|value| **value != 0.0 && (!in_tier_only || run_tier(**value) == Some(exponent)))
        .map(|value| if exponent < 0 { value.abs() * 10f64.powi(-exponent) } else { value.abs() / 10f64.powi(exponent) })
        .collect();
    let ordinary_digits = most_common(scaled.iter().filter(|value| **value >= 1.0).map(|value| integer_digit_count(*value))).unwrap_or(0);
    // A percentage is an exact ratio, so every value of a percent set votes its places; any other set's ordinary labels do.
    let votes = |value: f64| matches!(ceiling, Ceiling::Percent(_)) || (value >= 1.0 && integer_digit_count(value) == ordinary_digits);
    let pad = scaled.iter().filter(|value| votes(**value)).map(|value| lossless_places(*value, decimals)).max().unwrap_or(0);
    Some(SetPlaces { decimals, ordinary_digits, pad })
}

/// The places a percent set shares ([`set_places`]), its strays taking no part ([`voters`]): every surface's one vote,
/// with or without the sign on its labels.
pub fn percent_places(values: &[f64], precision: Option<usize>) -> Option<SetPlaces> {
    let shared = |set: &[f64]| set_places(set, -2, Ceiling::Percent(precision), false);
    shared(&voters(values, -2, |rest| shared(rest).map_or(0, |set| set.pad)))
}

/// The magnitude a scale's rung `value` prints in with its own letter (none under a thousand), and the places the
/// ladder `rungs`' step needs there: `10.25k` beside `10.5k`, never `10.3k`.
pub fn rung_places(rungs: &[f64], value: f64) -> Option<(i32, u32)> {
    let tier = run_tier(value)?;
    Some((tier, set_places(rungs, tier, Ceiling::Step, false)?.decimals))
}

/// Whether a run's members share its letter (value labels) or each print in its own (a range frame's ends, which stand
/// in for the axis's ruler).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Letters {
    Shared,
    Own,
}

/// The letter and places a run of value labels shares when it does not join its value axis (or the chart has none): the
/// magnitude most labels fall in, none under a thousand, and the decimals and ordinary integer digits there. Every
/// member prints in that letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SuffixedRun {
    pub tier: i32,
    pub decimals: u32,
    pub ordinary_digits: u32,
    pub pad: u32,
    pub sig_figs: usize,
    /// The decimal places the measure records, which a label keeps as it would a digit of its number ([`real_places`]).
    pub written: u32,
    pub letters: Letters,
}

/// `suffixed_run`: the letter a run's labels share, their [`majority_tier`], and its places at `sig_figs` significant
/// figures. A member that would print [`SET_DIGIT_LIMIT`] digits in that letter writes the run out: its letter is
/// none. `None` when a nonzero label is below 1 or the run has no majority tier.
pub fn suffixed_run(values: &[f64], sig_figs: usize, letters: Letters) -> Option<SuffixedRun> {
    let mut figures = sig_figs;
    loop {
        let run = suffixed_run_at(values, figures, letters)?;
        if figures >= sig_figs + MAX_CLOSE_FIGURES || !run.all_print_alike(values) {
            return Some(run);
        }
        figures += 1;
    }
}

/// The figures a set may add, one at a time, to tell close values apart.
const MAX_CLOSE_FIGURES: usize = 3;

fn suffixed_run_at(values: &[f64], sig_figs: usize, letters: Letters) -> Option<SuffixedRun> {
    if values.iter().any(|value| *value != 0.0 && value.abs() < 1.0) {
        return None;
    }
    let at = |tier: i32, written_out: bool| -> Option<SuffixedRun> {
        let places = set_places(values, tier, Ceiling::Figures(Some(sig_figs)), true);
        // A run written out may have no member under a thousand to vote its places.
        let SetPlaces { decimals, ordinary_digits, pad } = if written_out { places.unwrap_or(SetPlaces { decimals: 0, ordinary_digits: 0, pad: 0 }) } else { places? };
        Some(SuffixedRun { tier, decimals, ordinary_digits, pad, sig_figs, written: 0, letters })
    };
    let run = at(majority_tier(values, run_tier)?, false)?;
    if letters == Letters::Own || run.tier == 0 {
        return Some(run);
    }
    // A bound saves one value, never half the set: a set that would print half its nonzero members as bounds, or a
    // member too long for the letter, writes out.
    let nonzero = values.iter().filter(|value| **value != 0.0).count();
    let bounds = values.iter().filter(|value| run.bound_step(**value).is_some()).count();
    if bounds * 2 >= nonzero || !fits_letter(values, run.tier) { at(0, true) } else { Some(run) }
}

impl SuffixedRun {
    /// Whether the set's different values all print as the same figures (`185.1m 184.6m 185.2m` at three figures, all `185m`):
    /// close values, which the set tells apart with one more figure. One label that already differs, a `132m` beside
    /// two `185m`, leaves the set as it is.
    fn all_print_alike(&self, values: &[f64]) -> bool {
        let printed = |value: f64| -> Option<(i64, i64)> {
            let scaled = value / 10f64.powi(self.tier);
            let places = match self.precision(value) {
                Some((precision, _)) => precision as i32 - integer_digit_count(scaled.abs()) as i32,
                None => self.in_tier_places(value)? as i32,
            };
            Some(((scaled * 10f64.powi(places)).round() as i64, i64::from(places)))
        };
        let keys: Vec<(i64, i64)> = values.iter().filter_map(|&value| printed(value)).collect();
        let (Some(&first), Some(key)) = (values.first(), keys.first()) else { return false };
        keys.len() == values.len() && values.iter().any(|&value| value != first) && keys.iter().all(|other| other == key)
    }

    /// The `s` spec's precision and whether it trims for `value`, `None` for a label outside the run's tier, or one
    /// its figures round up out of it. An ordinary label prints the run's places, zeros included where they are digits of
    /// the raw number ([`real_places`]). Any other keeps its own figures, the same zeros included, where they fit the run's
    /// places, else the run's places shorten it and its zeros trim.
    pub fn precision(&self, value: f64) -> Option<(usize, bool)> {
        if run_tier(value) != Some(self.tier) {
            return None;
        }
        let scaled = value.abs() / 10f64.powi(self.tier);
        let digits = integer_digit_count(scaled) as usize;
        let unit = 10f64.powi(self.sig_figs as i32 - digits as i32);
        if (scaled * unit).round() / unit >= 1000.0 {
            return None;
        }
        if digits == self.ordinary_digits as usize {
            return Some((digits + real_places(value, self.tier, self.pad, self.written) as usize, false));
        }
        // A label never rounds its integer part: it keeps at least its integer digits, and a compact stray shortened to the
        // run's places keeps its own figures instead where the shortening would change them (`7.6k`, never `8k`; `8.04k` is
        // `8k`). A set with no letter shortens it (`24` beside `127`).
        let shortened = (scaled * 10f64.powi(self.decimals as i32)).round() / 10f64.powi(self.decimals as i32);
        Some(if self.sig_figs.saturating_sub(digits) <= self.decimals as usize {
            let figures = whole_figures(value, self.sig_figs);
            (figures.min(digits + real_places(value, self.tier, (figures - digits) as u32, self.written) as usize), false)
        } else if self.tier > 0 && shortened.trunc() != scaled.trunc() {
            (whole_figures(value, self.sig_figs), true)
        } else if self.written > 0 {
            (digits + real_places(value, self.tier, self.decimals, self.written) as usize, false)
        } else {
            (digits + self.decimals as usize, true)
        })
    }

    /// The places a member `value` outside the run's magnitude prints in the run's letter (where [`Self::precision`] is
    /// `None`): a larger one keeps every integer digit in it (`1,205k` beside `973k`), a smaller one prints the places the
    /// run shows, and reads as their bound where they show none of it (`<0.1m`). `None` under 1: a stray, or a fraction of
    /// a run with no letter, prints by its own law.
    pub fn in_tier_places(&self, value: f64) -> Option<u32> {
        if self.letters == Letters::Own || value.abs() < 1.0 || self.precision(value).is_some() {
            return None;
        }
        let scaled = value.abs() / 10f64.powi(self.tier);
        if scaled < 1.0 {
            return Some(self.pad);
        }
        let figures = (self.sig_figs as i32 - integer_digit_count(scaled) as i32).max(0) as u32;
        Some(real_places(value, self.tier, figures, self.written))
    }

    /// The step whose bound a member `value` of the run prints as, in the run's letter: a smaller member under the
    /// smallest step the run shows (`<0.1m` for 47,300 beside `1.2m 3.4m 2.8m`), never rounded up to it.
    pub fn bound_step(&self, value: f64) -> Option<f64> {
        let places = self.in_tier_places(value)?;
        stray_step(value, self.tier, places)
    }

    /// The decimals `value` prints at `precision` without its letter, `None` where the letter saves digits: figures that
    /// reach the ones digit print the full number (`40,001`, never `40.001k`; `1,000.2`, never `1.0002k`).
    pub fn unsuffixed_places(&self, value: f64, precision: usize) -> Option<usize> {
        let digits = integer_digit_count(value.abs()) as usize;
        (self.tier > 0 && precision >= digits).then(|| precision - digits)
    }
}

/// The decimals `value` needs to print exactly, arithmetic noise aside (`20.5`: 1, `5100`: 0, `14.000000000000002`: 0).
/// A float records no more than these. d3 prints at most 20 places.
fn needed_places(value: f64) -> u32 {
    lossless_places(value, 20)
}

/// The most of a run's `places` a label of `value` prints in `10^exponent` units: a padded zero only where it is a digit
/// of the value's own number (`5.10k`, `2.0m`), never past the decimals it needs (`10` beside `20.5`, not `10.0`).
pub fn real_places(value: f64, exponent: i32, places: u32, written: u32) -> u32 {
    let carried = if value == 0.0 { needed_places(value) } else { needed_places(value).max(written) };
    places.min((exponent + carried as i32).max(0) as u32)
}

/// The fewest of `places` at which `value` prints exactly, within arithmetic noise (`14.000000000000002` is 14): the
/// trailing places it drops lose no information (`97` for 97, `97.0` for 97.04 at one place).
pub fn lossless_places(value: f64, places: u32) -> u32 {
    let value = value.abs();
    (0..places).find(|&p| ((value * 10f64.powi(p as i32)).round() / 10f64.powi(p as i32) - value).abs() <= value * 1e-11).unwrap_or(places)
}

/// The places one value prints at `sig_figs` significant figures on its own, never rounding an integer digit (`132,400`)
/// and trimmed where that loses nothing (`lossless_places`): `64.6`, `9.51`, `102`, `97` for an exact 97.
pub fn value_places(value: f64, sig_figs: usize) -> u32 {
    if value == 0.0 {
        return 0;
    }
    let digits = value.abs().log10().floor() as i32 + 1;
    lossless_places(value, (sig_figs as i32 - digits).max(0) as u32)
}

/// The places a set that shares one unit prints at: its deepest voter's own (`value_places`), so no value prints fewer
/// figures than the data supports (`9.51` makes `10.19`) and a stray never deepens the set ([`voters`]). Each value prints
/// them where its raw number carries them (`lossless_places`): an exact `40` beside `40.97` is `40`, `41.0`.
pub fn set_value_places(values: &[f64], sig_figs: usize) -> u32 {
    let deepest = |set: &[f64]| set.iter().filter(|value| value.is_finite()).map(|value| value_places(*value, sig_figs)).max().unwrap_or(0);
    deepest(&voters(values, 0, deepest))
}

/// The significant figures `value` prints at under `sig_figs`: never fewer than its integer digits in its own SI tier, so
/// 132,400 at two figures reads `132k`, not `130k`.
pub fn whole_figures(value: f64, sig_figs: usize) -> usize {
    let scaled = value.abs() / 10f64.powi(natural_tier(value).unwrap_or(0));
    sig_figs.max(integer_digit_count(scaled) as usize)
}

/// The most frequent digit count, the larger on a tie, so a run prints the same whatever its row order.
fn most_common(items: impl Iterator<Item = u32>) -> Option<u32> {
    let mut counts: Vec<(u32, usize)> = Vec::new();
    for item in items {
        match counts.iter_mut().find(|(seen, _)| *seen == item) {
            Some((_, count)) => *count += 1,
            None => counts.push((item, 1)),
        }
    }
    counts.into_iter().max_by_key(|&(item, count)| (count, item)).map(|(item, _)| item)
}

/// The stray vote, the one law of a value too small for its set: nonzero values under one unit (of the set's tier) are
/// stray candidates when they are fewer than half the nonzero values; a set mostly under one unit prints them all.
pub fn has_strays(values: &[f64]) -> bool {
    let under = values.iter().filter(|value| is_sub_unit(**value)).count();
    under > 0 && under * 2 < values.iter().filter(|value| **value != 0.0).count()
}

/// A nonzero value under one unit.
fn is_sub_unit(value: f64) -> bool {
    value != 0.0 && value.abs() < 1.0
}

/// The values of a set in `10^exponent` units that vote its places, `places` deciding a set's places from its voters: all
/// of them, less its strays. A stray is a candidate ([`has_strays`]) that would read as zero at the places the rest of the
/// set takes: it never deepens the set and prints as the bound of the set's smallest step ([`stray_step`]: `<1`, `<0.01`,
/// `<$1`, `<0.1%`), so the set keeps its places and no nonzero value reads as zero. A candidate the rest's places show
/// (`0.982` beside `1.074`) votes like any other value.
pub fn voters(values: &[f64], exponent: i32, places: impl Fn(&[f64]) -> u32) -> Vec<f64> {
    let unit = 10f64.powi(exponent);
    if !has_strays(&values.iter().map(|value| value / unit).collect::<Vec<f64>>()) {
        return values.to_vec();
    }
    let rest: Vec<f64> = values.iter().copied().filter(|value| !is_sub_unit(value / unit)).collect();
    let floor = places(&rest);
    values.iter().copied().filter(|value| stray_step(*value, exponent, floor).is_none()).collect()
}

/// The smallest step a set printing `places` decimals in `10^exponent` units shows, in raw units and with `value`'s sign,
/// when nonzero `value` is smaller than it: the value prints as that step's bound ([`bound`]).
pub fn stray_step(value: f64, exponent: i32, places: u32) -> Option<f64> {
    let step = 10f64.powi(exponent - places as i32);
    (value != 0.0 && value.abs() < step).then(|| step.copysign(value))
}

/// `step`, painted with `value`'s sign, as the bound `value` lies inside: `<1`, `>−$1`.
pub fn bound(value: f64, step: &str) -> String {
    format!("{}{step}", if value > 0.0 { '<' } else { '>' })
}

/// `value` through `paint`, never a bare zero: a nonzero value too small for the format's digits (every digit it paints
/// is the zero digit, in any locale's numerals) prints the smallest step the format shows as its [`bound`] (`<$1`, `>−0.01`).
pub fn bounded<E: From<String>>(value: f64, paint: impl Fn(f64) -> Result<String, E>) -> Result<String, E> {
    let magnitude = paint(value)?;
    if value == 0.0 {
        return Ok(magnitude);
    }
    let zero = paint(0.0)?;
    let reads_as_zero = |text: &str| text.chars().filter(|c| c.is_numeric()).all(|c| zero.contains(c));
    if !reads_as_zero(&magnitude) {
        return Ok(magnitude);
    }
    let first = value.abs().log10().ceil() as i32;
    for k in first..first + 40 {
        let step = paint(10_f64.powi(k).copysign(value))?;
        if !reads_as_zero(&step) {
            return Ok(bound(value, &step));
        }
    }
    Err(E::from(format!("no step of the label format paints a nonzero digit for {value}")))
}

#[cfg(test)]
mod run_tests {
    use super::*;

    /// A zero painted bare beside cells at the set's places (`0` and `0.00`) is still a zero: the value prints as its bound.
    #[test]
    fn a_value_painting_only_zero_digits_prints_as_its_bound_whatever_the_zero_looks_like() {
        let paint = |v: f64| -> Result<String, String> { Ok(if v == 0.0 { "0".to_string() } else { format!("{v:.2}") }) };
        assert_eq!(bounded(0.001, paint).unwrap(), "<0.01");
        assert_eq!(bounded(0.5, paint).unwrap(), "0.50");
    }

    #[test]
    fn a_run_mostly_in_millions_joins_the_millions_axis_at_shared_decimals() {
        let run = [1_000_000.0, 1_250_000.0, 800_000.0];
        assert!(run_joins_axis(&run, 6));
        assert_eq!(set_places(&run, 6, Ceiling::Figures(Some(3)), true), Some(SetPlaces { decimals: 2, ordinary_digits: 1, pad: 2 }));
    }

    #[test]
    fn a_suffixed_run_reads_the_same_in_any_row_order() {
        for values in [[5100.0, 4920.0, 12.0, 25.0], [2_000_000.0, 1_400_000.0, -500_000.0, -900_000.0]] {
            let mut reversed = values;
            reversed.reverse();
            assert_eq!(suffixed_run(&values, 3, Letters::Shared), suffixed_run(&reversed, 3, Letters::Shared), "{values:?}");
        }
        assert_eq!(suffixed_run(&[-500_000.0, -900_000.0, 2_000_000.0, 1_400_000.0], 3, Letters::Shared).map(|run| run.tier), Some(6), "the higher tier wins a tie");
    }

    const DAILY30: [f64; 29] = [
        5430.0, 5490.0, 9990.0, 10410.0, 10140.0, 9150.0, 8670.0, 5820.0, 5100.0, 8970.0, 9240.0, 10290.0, 10740.0, 9540.0, 5700.0, 5220.0,
        10830.0, 10050.0, 11010.0, 11010.0, 10080.0, 4920.0, 5790.0, 9660.0, 10920.0, 9510.0, 10230.0, 6060.0, 5610.0,
    ];

    #[test]
    fn a_suffixed_run_shares_the_places_of_its_majority_tier_and_caps_the_larger_labels_at_their_own_figures() {
        let run = suffixed_run(&DAILY30, 3, Letters::Shared).unwrap();
        assert_eq!(run, SuffixedRun { tier: 3, decimals: 2, ordinary_digits: 1, pad: 2, sig_figs: 3, written: 0, letters: Letters::Shared });
        assert_eq!(run.precision(5100.0), Some((3, false)));
        assert_eq!(run.precision(4920.0), Some((3, false)));
        assert_eq!(run.precision(11010.0), Some((3, false)));
        assert_eq!(run.precision(10830.0), Some((3, false)));
    }

    #[test]
    fn a_suffixed_run_at_two_figures_never_rounds_a_labels_integer_part() {
        let run = suffixed_run(&[132_400.0, 61_800.0, 46_700.0, 2_070.0], 2, Letters::Shared).unwrap();
        assert_eq!([132_400.0, 61_800.0, 2_070.0].map(|value| run.precision(value)), [Some((3, false)), Some((2, false)), Some((1, true))]);
    }

    #[test]
    fn a_suffixed_run_shortens_a_stray_label_to_the_runs_places_and_trims_it() {
        let run = suffixed_run(&[412_000.0, 380_000.0, 455_000.0, 8040.0], 3, Letters::Shared).unwrap();
        assert_eq!(run, SuffixedRun { tier: 3, decimals: 0, ordinary_digits: 3, pad: 0, sig_figs: 3, written: 0, letters: Letters::Shared });
        assert_eq!(run.precision(8040.0), Some((1, true)));
        assert_eq!(run.precision(412_000.0), Some((3, false)));
    }

    #[test]
    fn a_suffixed_run_leaves_other_tiers_and_sub_one_labels_alone() {
        let mixed = [412_000.0, 398_000.0, 405_000.0, 1_100_000.0, 1_210_000.0];
        assert_eq!(suffixed_run(&mixed, 3, Letters::Own).unwrap().precision(1_210_000.0), None);
        assert_eq!(suffixed_run(&[412_000.0, 0.5, 380_000.0], 3, Letters::Shared), None);
        assert_eq!(suffixed_run(&[12.0, 25.0, 412_000.0], 3, Letters::Shared).unwrap().precision(412_000.0), None, "a lettered stray beside an unlettered run");
        let carried = [412_000.0, 380_000.0, 999_600.0];
        assert_eq!(suffixed_run(&carried, 3, Letters::Shared).unwrap().precision(999_600.0), None, "rounds up into millions, outside the run");
    }

    #[test]
    fn a_run_under_a_thousand_shares_places_by_the_same_rule_and_never_rounds_an_integer() {
        let run = suffixed_run(&[7.2, 13.1], 2, Letters::Shared).unwrap();
        assert_eq!(run, SuffixedRun { tier: 0, decimals: 0, ordinary_digits: 2, pad: 0, sig_figs: 2, written: 0, letters: Letters::Shared });
        assert_eq!([7.2, 13.1].map(|value| run.precision(value)), [Some((1, true)), Some((2, false))], "7 and 13");
        let run = suffixed_run(&[132.4, 61.8, 46.7], 2, Letters::Shared).unwrap();
        assert_eq!(run.precision(132.4), Some((3, false)), "132, never 130");
        assert_eq!(suffixed_run(&[800.0, 900.0, 1234.0], 2, Letters::Shared).unwrap().precision(1234.0), None, "1,234 keeps its letter (1.2k), never 1,200");
    }

    #[test]
    fn a_run_drops_a_trailing_place_only_where_no_label_loses_information() {
        assert_eq!(set_places(&[2_000_000.0, 1_400_000.0], 6, Ceiling::Figures(Some(3)), false).map(|run| run.pad), Some(1), "2.0m and 1.4m, never 2.00m");
        assert_eq!(set_places(&[1200.0, 2400.0, 4000.0], 3, Ceiling::Figures(Some(3)), false).map(|run| run.pad), Some(1), "1.2k 2.4k 4.0k");
        assert_eq!(set_places(&[4.0, 5.0, 6.0], 0, Ceiling::Figures(Some(2)), false).map(|run| run.pad), Some(0), "4 5 6");
        assert_eq!(set_places(&[4.1, 5.0, 6.2], 0, Ceiling::Figures(Some(2)), false).map(|run| run.pad), Some(1), "5.0 beside 4.1 is a real digit");
        assert_eq!(set_places(&[0.4004, 0.3998, 0.4002], -2, Ceiling::Percent(Some(1)), false).map(|run| run.pad), Some(1), "40.0%: the trim would round 40.04");
        assert_eq!(set_places(&[5100.0, 4920.0], 3, Ceiling::Figures(Some(3)), false).map(|run| run.pad), Some(2), "5.10k beside 4.92k");
    }

    #[test]
    fn a_runs_padded_zero_prints_only_where_it_is_a_digit_of_the_raw_number() {
        let run = suffixed_run(&[10.0, 20.5], 3, Letters::Shared).unwrap();
        assert_eq!([10.0, 20.5].map(|value| run.precision(value)), [Some((2, false)), Some((3, false))], "10 and 20.5, never 10.0");
        let run = suffixed_run(&[4920.0, 5100.0, 11_010.0], 3, Letters::Shared).unwrap();
        assert_eq!([4920.0, 5100.0, 11_010.0].map(|value| run.precision(value)), [Some((3, false)); 3], "4.92k 5.10k 11.0k: the zeros are its hundreds and tens");
        let run = suffixed_run(&[2_000_000.0, 1_400_000.0], 3, Letters::Shared).unwrap();
        assert_eq!(run.precision(2_000_000.0), Some((2, false)), "2.0m beside 1.4m");
        let run = suffixed_run(&[39.8, 40.0, 40.1], 3, Letters::Shared).unwrap();
        assert_eq!([39.8, 40.0, 40.1].map(|value| run.precision(value)), [Some((3, false)), Some((2, false)), Some((3, false))], "39.8 40 40.1");
    }

    #[test]
    fn an_even_split_or_a_label_below_a_tenth_keeps_its_own_letters() {
        assert!(!run_joins_axis(&[1_000_000.0, 800_000.0], 6));
        assert!(!run_joins_axis(&[1_000_000.0, 2_000_000.0, 50_000.0], 6));
    }

    #[test]
    fn a_percent_run_drops_a_place_every_label_ends_in_zero_and_keeps_its_sign_below_a_tenth() {
        assert_eq!(set_places(&[0.4, 0.25, 0.62], -2, Ceiling::Percent(Some(1)), false), Some(SetPlaces { decimals: 1, ordinary_digits: 2, pad: 0 }));
        assert_eq!(set_places(&[0.398, 0.4, 0.401], -2, Ceiling::Percent(Some(1)), false), Some(SetPlaces { decimals: 1, ordinary_digits: 2, pad: 1 }));
        assert_eq!(set_places(&[0.4, 0.0004], -2, Ceiling::Percent(Some(1)), false), None);
    }

    #[test]
    fn a_digit_count_tie_prints_alike_in_either_row_order() {
        let low_first = [9_400.0, 9_800.0, 10_200.0, 10_800.0];
        let high_first = [10_200.0, 10_800.0, 9_400.0, 9_800.0];
        for run in [low_first, high_first] {
            assert_eq!(set_places(&run, 3, Ceiling::Figures(Some(3)), true), Some(SetPlaces { decimals: 1, ordinary_digits: 2, pad: 1 }), "{run:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_finer_than_the_fixed_point_grid_takes_the_scientific_register() {
        let format = |step: f64| non_compacting_tick_format(".3~s", &[0.0, step]).unwrap();
        assert_eq!(format(1e-10), (String::new(), ",.10~f".to_string(), Some(10)));
        assert_eq!(format(5e-11), (String::new(), ".3~e".to_string(), None));
        assert_eq!(format(1e-11), (String::new(), ".3~e".to_string(), None));
        let (prefix, spec, precision) = non_compacting_tick_format("$,.2~s", &[0.0, 1e-12]).unwrap();
        assert_eq!((prefix.as_str(), spec.as_str(), precision), ("$", ".2~e", None));
    }

    #[test]
    fn the_scientific_floor_is_the_fixed_point_boundary() {
        let precision = |step: f64| non_compacting_tick_format(".3~s", &[0.0, step]).unwrap().2;
        assert!(precision(crate::format::SUB_UNIT_SCIENTIFIC_FLOOR * 10.0).is_some());
        assert!(precision(crate::format::SUB_UNIT_SCIENTIFIC_FLOOR / 10.0).is_none());
    }

    const LADDER_1_75M: [f64; 4] = [0.0, 500_000.0, 1_000_000.0, 1_500_000.0];

    #[test]
    fn a_vertical_anchor_is_the_topmost_nonzero_rung_and_a_row_keeps_its_largest() {
        assert_eq!(Anchor::Highest.rung(&[-3.0, -2.0, -1.0]), Some(-1.0));
        assert_eq!(Anchor::Highest.rung(&[-2.0, -1.0, 0.0]), Some(-1.0));
        assert_eq!(Anchor::Lowest.rung(&[0.0, 1.0, 2.0]), Some(1.0));
        assert_eq!(Anchor::Row.rung(&[-3.0, -2.0, -1.0]), Some(-3.0));
        assert_eq!(Anchor::Row.rung(&[-1.0, 0.0, 2.0, 1.0]), Some(2.0));
        assert_eq!(Anchor::Highest.rung(&[0.0]), None);
    }

    fn inputs(column_forming: bool) -> LabelInputs<'static> {
        LabelInputs {
            si_format: Some(",.1s"),
            fixed_decimal_format: None,
            format_is_house: true,
            format_affixed: false,
            notation: None,
            repeat: None,
            label_expr_authored: false,
            column_forming,
            reversed: false,
            start_anchored: false,
            tabular: true,
        }
    }

    #[test]
    fn a_vertical_ladder_whose_thousands_would_reach_four_digits_anchors_one_tier_up() {
        let ruler = decide_ruler(&inputs(true), &LADDER_1_75M).ok().flatten().unwrap();
        assert_eq!((ruler.exponent, ruler.mode), (6, SuffixMode::Anchor));
    }

    #[test]
    fn a_horizontal_ladder_repeats_at_the_rolled_up_tier() {
        let ruler = decide_ruler(&inputs(false), &LADDER_1_75M).ok().flatten().unwrap();
        assert_eq!((ruler.exponent, ruler.mode), (6, SuffixMode::Repeat));
    }

    #[test]
    fn a_quarter_million_step_stays_in_thousands() {
        let ticks = [0.0, 250_000.0, 500_000.0, 750_000.0, 1_000_000.0, 1_250_000.0];
        let scale = shared_scale_for_ladder(&ticks).unwrap();
        assert_eq!((scale.exponent, scale.mode), (3, SuffixMode::Repeat));
    }
}

#[cfg(test)]
mod column_scale_tests {
    use super::*;

    #[test]
    fn a_column_shares_the_majority_tier_once_its_extreme_has_six_digits() {
        let scale = shared_scale_for_column(&[150_000.0, 220_000.0, -310_000.0]).expect("one tier");
        assert_eq!((scale.exponent, scale.mode), (3, SuffixMode::Anchor));
        assert!(shared_scale_for_column(&[15_000.0, 22_000.0]).is_none(), "five digits do not compact");
    }

    #[test]
    fn a_forced_scale_takes_the_unit_of_the_largest_value_and_its_decimals_come_from_the_set() {
        assert_eq!(forced_shared_scale(&[858.0, 1270.0]).map(|s| s.exponent), Some(3));
        assert!(forced_shared_scale(&[858.0, 12.0]).is_none(), "below thousands");
        assert!(forced_shared_scale(&[2_659_000.0, 12.0]).map(|s| s.exponent) == Some(6));
        let decimals = |figures, values: &[f64]| set_places(values, 0, Ceiling::Figures(figures), false).map(|shared| shared.decimals);
        assert_eq!(decimals(Some(3), &[150.0]), Some(0));
        assert_eq!(decimals(None, &[1.25]), Some(5));
    }

    #[test]
    fn a_tie_with_no_tier_or_a_member_of_five_digits_shares_nothing() {
        assert!(shared_scale_for_column(&[1234.5, -99.6, 0.5, 1_000_000.0]).is_none(), "None ties the thousands");
        assert!(shared_scale_for_column(&[26_590_000.0, 631_000.0, 800_000.0, 900_000.0, 700_000.0]).is_none(), "26,590 K has outgrown the thousands");
        assert_eq!(shared_scale_for_column(&[2_659_000.0, 631_000.0, 800_000.0, 900_000.0, 700_000.0]).map(|scale| (scale.exponent, scale.mode)), Some((3, SuffixMode::Anchor)), "2,659 K still shares them, anchored");
        assert!(shared_scale_for_column(&[0.0, 0.0]).is_none());
    }
}

#[cfg(test)]
mod ladder_tests {
    use super::*;

    const THOUSAND: f64 = 1e3;

    fn ladder(start: f64, step: f64, count: usize) -> Vec<f64> {
        (0..count).map(|at| start + step * at as f64).collect()
    }

    fn scale(ticks: &[f64]) -> Option<(i32, SuffixMode)> {
        shared_scale_for_ladder(ticks).map(|s| (s.exponent, s.mode))
    }

    /// The magnitude comes from the step: a tier must divide it evenly, and the top rung written out must reach the compaction digits.
    #[test]
    fn a_ladder_compacts_by_its_step_and_the_digits_of_its_top_rung() {
        assert_eq!(scale(&ladder(0.0, 20.0, 5)), None, "0-80 carries no tier");
        assert_eq!(scale(&ladder(0.0, THOUSAND, 6)), None, "5,000 is four written digits");
        assert_eq!(scale(&ladder(0.0, 1e9, 6)), Some((9, SuffixMode::Anchor)));
        assert_eq!(scale(&ladder(0.0, 1e5, 6)), Some((3, SuffixMode::Anchor)), "500k stays in thousands");
        assert_eq!(scale(&ladder(0.0, 2e5, 6)), Some((6, SuffixMode::Anchor)), "1,000k would repeat, so it rolls up to millions");
        assert_eq!(scale(&ladder(0.0, 5e13, 5)), Some((12, SuffixMode::Anchor)));
        assert_eq!(scale(&ladder(0.0, 5e8, 6)), Some((9, SuffixMode::Anchor)), "2,500M would repeat, so it rolls up to billions");
        assert_eq!(scale(&ladder(0.0, 5e11, 4)), Some((12, SuffixMode::Anchor)));
        assert_eq!(scale(&ladder(100_000.0, THOUSAND, 6)), Some((3, SuffixMode::Anchor)));
    }

    /// A step that is a fraction of the lowest tier never compacts, whatever the rungs reach.
    #[test]
    fn an_off_tier_or_half_thousand_step_never_compacts() {
        assert_eq!(scale(&ladder(999_800.0, 100.0, 5)), None);
        assert_eq!(scale(&ladder(999_000.0, 500.0, 5)), None);
        assert_eq!(scale(&[998_500.0, 999_000.0, 999_500.0]), None);
    }

    /// The digit gate and the mode trigger count written digits, so a fractional value truncates rather than rounds up.
    #[test]
    fn the_integer_digit_count_truncates_a_fractional_value() {
        assert_eq!(integer_digit_count(99_999.6), 5);
        assert_eq!(integer_digit_count(-1234.9), 4);
    }

    /// A column votes each value's natural tier, a value below thousands voting for none; the majority wins, the higher tier a tie of
    /// tiers (in any order), and a tie with none, a short column or a minority of small values leaves nothing shared.
    #[test]
    fn a_column_shares_the_majority_tier_and_the_higher_of_a_tie() {
        let scale = |values: &[f64]| shared_scale_for_column(values).map(|s| (s.exponent, s.mode));
        assert_eq!(scale(&[1_200_000.0, 1_300_000.0, 900_000.0]), Some((6, SuffixMode::Anchor)), "millions outvote one thousand");
        assert_eq!(scale(&[1_200_000.0, 1_300_000.0, 900.0]), Some((6, SuffixMode::Anchor)), "a small minority renders small under one scale");
        assert_eq!(scale(&[1_000_000.0, 500.0, 600.0]), None, "the small majority vetoes a large outlier");
        assert_eq!(scale(&[1_000_000.0, 500.0]), None, "a tie with no tier shares none");
        assert_eq!(scale(&[1_504.0, 2_300.0, 900.0]), None, "four digits stay in plain digits");
        let tied = [1e6, 2e6, 1e9, 2e9];
        let reversed: Vec<f64> = tied.iter().rev().copied().collect();
        assert_eq!(scale(&tied), Some((9, SuffixMode::Anchor)));
        assert_eq!(scale(&reversed), scale(&tied));
    }

    /// A ladder that does not compact writes its rungs out in the precision its step needs; an SI source becomes the trimmed digit
    /// spec and a percent step is read in percent points.
    #[test]
    fn a_ladder_that_does_not_compact_prints_the_precision_its_step_needs() {
        let places = |step: f64| set_places(&[0.0, step], 0, Ceiling::Step, false).map(|shared| shared.decimals);
        assert_eq!(places(500.0), Some(0));
        assert_eq!(places(20_000.0), Some(0));
        assert_eq!(places(0.5), Some(1));
        assert_eq!(places(1.5), Some(1));
        assert_eq!(places(1e-11), None);
        let format = |spec: &str, step: f64| non_compacting_tick_format(spec, &[0.0, step]).unwrap();
        assert_eq!(format(".3~s", 20_000.0), (String::new(), ",.0~f".into(), Some(0)));
        assert_eq!(format(".3~s", 0.001), (String::new(), ",.3~f".into(), Some(3)));
        assert_eq!(format(".3~s", 0.5), (String::new(), ",.1~f".into(), Some(1)));
        assert_eq!(format("$~s", 20_000.0), ("$".into(), ",.0~f".into(), Some(0)));
        assert_eq!(format(",.3~s", 2_000.0), (String::new(), ",.0~f".into(), Some(0)));
        assert_eq!(format(".1%", 0.1), (String::new(), ".0%".into(), Some(0)));
        assert_eq!(format(".1%", 0.025), (String::new(), ".1%".into(), Some(1)));
        assert_eq!(format("+.1%", 0.1), (String::new(), "+.0%".into(), Some(0)));
    }
}
