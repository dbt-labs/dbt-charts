//! The color-scale law a KPI's `{column, scale}` background reads: domain, nice widening, diverging hinge and arms,
//! and the stop interpolation. Error wording is included, since the engine's card prints it.

use crate::context::Context;
use crate::legend_numerals::{legend_numerals, LegendNumeral};
use board_model::primitives::{ScalePalette, ScaleTargetConfig, ScaleTargetRest};
use d3rs::color::{byte, format_hex, format_rgb, interpolate_hcl_color, interpolate_rgb, piecewise, rgb_text, Color, Rgb};
use d3rs::scale::linear_range;
use d3rs::sequential::{Diverging, Sequential};
use diagnostic::{diag, Diagnostic};
use serde_json::Value;

/// Ticks a nice-widened gradient domain lays out.
pub const GRADIENT_NICE_TICK_COUNT: usize = 6;

/// The data extent of `values`, `(min, max)` where an explicit bound wins outright (`(0, 1)` when no value is numeric).
pub fn scale_domain(values: impl IntoIterator<Item = f64>, min: Option<f64>, max: Option<f64>) -> (f64, f64) {
    if let (Some(lo), Some(hi)) = (min, max) {
        return (lo, hi);
    }
    let values: Vec<f64> = values.into_iter().collect();
    if values.is_empty() {
        return (min.unwrap_or(0.0), max.unwrap_or(1.0));
    }
    let lo = min.unwrap_or_else(|| values.iter().cloned().fold(f64::INFINITY, f64::min));
    let hi = max.unwrap_or_else(|| values.iter().cloned().fold(f64::NEG_INFINITY, f64::max));
    (lo, hi)
}

/// The nice tick ladder over a data extent: the one rounding law every gradient consumer
/// (heatmap, channel colors, maps, table columns) shares.
#[allow(clippy::disallowed_methods, reason = "the color legend's rungs")]
pub fn nice_ticks(lo: f64, hi: f64) -> Vec<f64> {
    d3rs::ticks::key_tick_values(lo, hi, GRADIENT_NICE_TICK_COUNT, None)
}

/// The steps between the rungs of `ticks`, when its ends are the domain's.
fn intervals_of(ticks: &[f64], (lo, hi): (f64, f64)) -> u32 {
    let spans = ticks.first() == Some(&lo) && ticks.last() == Some(&hi);
    if spans { u32::try_from(ticks.len() - 1).unwrap_or(0) } else { 0 }
}

/// A gradient's color domain over the data extent `(lo, hi)`: widened to `nice_ticks`' round ends when
/// `nice` and neither bound is authored (a single-sided bound fixes that edge exactly); otherwise the
/// extent itself. An empty (non-finite) extent stays empty. Callers resolve `nice` as the author's
/// value, else whether the scale's legend is drawn.
pub fn nice_domain(min: Option<f64>, max: Option<f64>, nice: bool, (lo, hi): (f64, f64)) -> (f64, f64) {
    if !nice || min.is_some() || max.is_some() || !lo.is_finite() || !hi.is_finite() {
        return (lo, hi);
    }
    let ticks = nice_ticks(lo, hi);
    (ticks[0], ticks[ticks.len() - 1])
}

pub fn expand_hex(c: &str) -> String {
    let h = c.trim_start_matches('#');
    if h.len() == 3 {
        let mut out = String::with_capacity(7);
        out.push('#');
        for ch in h.chars() {
            out.push(ch);
            out.push(ch);
        }
        out
    } else {
        format!("#{h}")
    }
}

/// A `#rgb` or `#rrggbb` stop, which the engine's `int(h[0:2], 16)` raises on
/// when it is anything else.
fn parse_stop(c: &str) -> Result<Rgb, Diagnostic> {
    d3rs::color::parse_hex(&expand_hex(c)).ok_or_else(|| diag::err_scale_palette_unresolved(format!("stop {c:?} is not a #rgb or #rrggbb color")))
}

/// The Vega schemes `gradient_hinge_mismatch._family` sorts by role; every other Vega scheme is cyclical or categorical.
const VEGA_SEQUENTIAL: [&str; 41] = [
    "blues", "tealblues", "teals", "greens", "browns", "greys", "oranges", "purples", "reds", "warmgreys", "viridis", "magma", "inferno", "plasma", "cividis", "turbo", "bluegreen", "bluepurple", "goldgreen", "goldorange",
    "goldred", "greenblue", "orangered", "purplebluegreen", "purpleblue", "purplered", "redpurple", "yellowgreenblue", "yellowgreen", "yelloworangebrown", "yelloworangered", "darkblue", "darkgold", "darkgreen", "darkmulti",
    "darkred", "lightgreyred", "lightgreyteal", "lightmulti", "lightorange", "lighttealblue",
];
const VEGA_DIVERGING: [&str; 10] = ["blueorange", "brownbluegreen", "purplegreen", "pinkyellowgreen", "purpleorange", "redblue", "redgrey", "redyellowblue", "redyellowgreen", "spectral"];

/// The family of a named scale palette, `sequential` or `diverging`: a Vega scheme's by its role, any other name's by its palette.
pub fn scale_family(palette: &ScalePalette) -> Option<&'static str> {
    let ScalePalette::Name(name) = palette else { return None };
    let name = name.as_str();
    if d3rs::vega_schemes::scheme(name).is_some() {
        return [("sequential", &VEGA_SEQUENTIAL[..]), ("diverging", &VEGA_DIVERGING[..])].into_iter().find(|(_, names)| names.contains(&name)).map(|(family, _)| family);
    }
    board_model::palette::palette_family(name).ok()
}

/// `gradient_hinge_mismatch._problem` over a color scale: a diverging palette with no hinge, a sequential one with a
/// hinge, or `hinge: auto` over a domain with no neutral value to pivot on. `(lo, hi)` is the scale's authored bound
/// where set, else the data's.
pub fn hinge_problem(
    palette: &ScalePalette,
    hinge: Option<&Value>,
    (lo, hi): (Option<f64>, Option<f64>),
    col_format: Option<&str>,
) -> Option<String> {
    let name = match palette {
        ScalePalette::Name(name) => name.as_str(),
        _ => "",
    };
    match (scale_family(palette), hinge) {
        (Some("diverging"), None) => Some(format!("uses the diverging palette '{name}' with no hinge, so its neutral color falls at the middle of the data, not at a chosen value")),
        (Some("sequential"), Some(_)) => Some(format!("sets a hinge on the sequential palette '{name}', which has no neutral center to pivot on")),
        (_, Some(auto)) if auto.as_str() == Some("auto") => match (lo, hi) {
            (Some(lo), Some(hi)) if lo != hi && !has_auto_pivot(lo, hi, col_format) => Some(format!(
                "sets hinge: auto but its domain {} to {} does not cross zero, so the pivot falls back to the midpoint {}",
                d3rs::py_float::format_g(lo),
                d3rs::py_float::format_g(hi),
                d3rs::py_float::format_g((lo + hi) / 2.0)
            )),
            _ => None,
        },
        _ => None,
    }
}

/// Whether `hinge: auto` finds a neutral value to pivot on (`auto_hinge_pivot`): zero inside the domain, or one inside it on a percent column.
fn has_auto_pivot(lo: f64, hi: f64, col_format: Option<&str>) -> bool {
    (lo < 0.0 && 0.0 <= hi) || (col_format.is_some_and(|f| f.contains('%')) && lo < 1.0 && 1.0 < hi)
}

/// `resolve_hinge`: `None` for sequential; a degenerate domain (`lo == hi`)
/// falls back to sequential regardless of what was authored; an explicit
/// float short-circuits; `"auto"` runs the zero-crossing → percent-crosses-
/// one → midpoint decision tree.
pub fn resolve_hinge(
    hinge: Option<&Value>,
    lo: f64,
    hi: f64,
    col_format: Option<&str>,
) -> Option<f64> {
    let hinge = hinge?;
    if lo == hi {
        return None;
    }
    if let Some(f) = hinge.as_f64() {
        return Some(f);
    }
    if hinge.as_str() != Some("auto") {
        return None;
    }
    if lo < 0.0 && 0.0 <= hi {
        return Some(0.0);
    }
    let is_percent = col_format.is_some_and(|f| f.contains('%'));
    if is_percent && lo < 1.0 && 1.0 < hi {
        return Some(1.0);
    }
    Some((lo + hi) / 2.0)
}

/// `diverging_arm_denominators`: the distance each arm's ramp runs over, one
/// shared wider-arm width when asymmetric.
pub fn arm_denominators(pivot: f64, (lo, hi): (f64, f64), asymmetric: bool) -> (f64, f64) {
    let (neg, pos) = (pivot - lo, hi - pivot);
    if asymmetric {
        let wider = neg.max(pos).max(1e-12);
        return (wider, wider);
    }
    (neg.max(1e-12), pos.max(1e-12))
}

/// A gradient scale's authored target (`ResolvedScaleTarget`): the palette, its bounds and the diverging pivot.
/// Steps a textured diverging scale draws on each side of its hinge: the ramp it draws in has twice as many.
pub const DIVERGING_SIDE_STEPS: usize = 3;

/// The step of the textured diverging ramp (hatch below the hinge, dots above, each denser with distance) that `number` takes
/// over the domain `[lo, hi]`, or none at the hinge itself, which stays plain canvas. The nearest third of an arm is its lightest step.
pub fn diverging_step(number: f64, hinge: f64, (lo, hi): (f64, f64), shared_arm: bool) -> Option<usize> {
    if number == hinge {
        return None;
    }
    let (below, above) = arm_denominators(hinge, (lo, hi), shared_arm);
    let distance = if number < hinge { (hinge - number) / below } else { (number - hinge) / above };
    let n = DIVERGING_SIDE_STEPS;
    let tier = ((distance.min(1.0) * n as f64).ceil() as usize).clamp(1, n) - 1;
    Some(if number < hinge { n - 1 - tier } else { n + tier })
}

/// `nice` unset follows the legend.
#[derive(Debug, Clone, PartialEq)]
pub struct ScaleTarget {
    pub palette: ScalePalette,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub nice: Option<bool>,
    /// A number, or `"auto"`.
    pub hinge: Option<Value>,
    pub arm_mode: String,
}

impl ScaleTarget {
    /// The target a style's `color.gradient` block authors.
    pub fn of(config: &ScaleTargetConfig) -> Self {
        Self::read(config.palette.clone(), &config.rest)
    }

    /// The target a `palette` and the bounds, pivot and arms `rest` author.
    pub fn read(palette: ScalePalette, rest: &ScaleTargetRest) -> Self {
        ScaleTarget {
            palette,
            min: rest.domain.as_ref().and_then(|domain| domain.min.as_ref()).map(|limit| limit.get()),
            max: rest.domain.as_ref().and_then(|domain| domain.max.as_ref()).map(|limit| limit.get()),
            nice: rest.nice,
            hinge: rest.hinge.as_ref().map(|hinge| match hinge {
                model_core::Engine::Value(pivot) => serde_json::json!(pivot),
                model_core::Engine::Rule(_) => serde_json::json!("auto"),
            }),
            arm_mode: rest.arm_mode.as_str().to_string(),
        }
    }
}

/// `value`'s place in `[min, max]` as d3's `normalize` puts it: a zero-width domain maps everything to the middle,
/// and so does the empty domain (NaN ends) of a color scale no mark fed.
pub fn unit_position(value: f64, min: f64, max: f64) -> f64 {
    if max == min || min.is_nan() || max.is_nan() {
        0.5
    } else {
        (value - min) / (max - min)
    }
}

/// How a value in the scale's domain becomes a color.
#[derive(Debug, Clone)]
enum Ramp {
    /// A scheme's control colors, mixed piecewise in sRGB along the unit
    /// position (every continuous scheme).
    Rgb(&'static [Rgb]),
    /// A time scale's two-value domain: a scheme sampled at a third and two thirds, mixed in HCL.
    DatePair(&'static [Rgb]),
    /// An authored palette, its stops mixed piecewise in HCL (Vega-Lite's
    /// default `interpolate` for a color range list), evenly over the domain.
    Stops(Vec<Color>),
    /// A diverging palette: `colors[i]` sits at `domain[i]`, mixed in HCL and
    /// clamped to the domain's ends.
    Diverging { domain: Vec<f64>, colors: Vec<Color> },
    /// A scheme under an asymmetric pivot: the domain spans the ramp's
    /// positions `extent`, clamped (`scheme.extent`).
    Windowed { ramp: &'static [Rgb], extent: (f64, f64) },
    /// A scheme under a symmetric pivot (`domainMid`): each arm of the domain
    /// spans half the ramp, clamped. A categorical scheme's array is a range
    /// list, mixed in HCL (`hcl`); a continuous scheme is sampled by position.
    Halved { ramp: &'static [Rgb], pivot: f64, hcl: bool },
    /// A named palette's baked stops (`texts`), mixed piecewise in sRGB: a heatmap's.
    Baked { texts: Vec<String>, colors: Vec<Rgb> },
    /// A table column's or KPI's hex stops, mixed piecewise in sRGB and printed as hex; a `hinge` puts the middle stop there
    /// and each side of it on its own arm.
    Table { colors: Vec<Rgb>, hinge: Option<f64>, asymmetric: bool },
}

/// What d3 gives a NaN position: `unknown`, undefined, which an SVG fill paints black.
const UNKNOWN: Rgb = (0, 0, 0);

/// `piecewise(interpolateRgb, scheme)(t)` as d3 prints it.
fn rgb_ramp(scheme: &[Rgb], t: f64) -> String {
    if t.is_nan() {
        return rgb_text(UNKNOWN);
    }
    rgb_text(piecewise(interpolate_rgb, scheme, t).expect("a scheme has two or more colors"))
}

/// `piecewise(interpolateHcl, colors)(t)` as d3 prints it. Vega paints an empty range black and a one-color range
/// as that color: there is no segment to mix.
fn hcl_ramp(colors: &[Color], t: f64) -> String {
    match colors {
        [] => rgb_text(UNKNOWN),
        [only] => format_rgb(*only),
        _ if t.is_nan() => rgb_text(UNKNOWN),
        _ => format_rgb(piecewise(interpolate_hcl_color, colors, t).expect("two or more colors")),
    }
}

/// A heatmap's color domain and legend ticks over the numbers `field` holds in `rows`.
///
/// An authored `min` AND `max` win outright. A single-sided bound is honored as that exact edge with
/// the raw data extent for the free one: Vega compiles it to `domainMin`/`domainMax` and nices neither
/// side. `nice: false` (or no legend drawn, with `nice` unset) keeps the raw extent with two endpoint
/// labels. Otherwise the domain widens to `nice_ticks(min, max)` and EVERY rung is labeled.
pub fn gradient_ladder<'a>(
    rows: impl IntoIterator<Item = &'a serde_json::Map<String, Value>>,
    field: &str,
    (min, max): (Option<f64>, Option<f64>),
    nice: Option<bool>,
    legend_drawn: bool,
) -> Result<(f64, f64, Vec<f64>), diagnostic::Diagnostic> {
    // `is_vega_numeric_value`: a number or a boolean; a numeric string is nominal.
    let vega_numeric = |row: &serde_json::Map<String, Value>| match row.get(field)? {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    };
    let (data_lo, data_hi) = rows.into_iter().filter_map(vega_numeric).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
    if !data_lo.is_finite() {
        // A quantitative color column with no number to span.
        return Err(diagnostic::diag::err_heatmap_color_no_values(field));
    }
    if let (Some(lo), Some(hi)) = (min, max) {
        return Ok((lo, hi, vec![lo, hi]));
    }
    if nice.unwrap_or(legend_drawn) && min.is_none() && max.is_none() {
        let ticks = nice_ticks(data_lo, data_hi);
        return Ok((ticks[0], ticks[ticks.len() - 1], ticks));
    }
    Ok((min.unwrap_or(data_lo), max.unwrap_or(data_hi), vec![min.unwrap_or(data_lo), max.unwrap_or(data_hi)]))
}

/// A diverging heatmap's ladder over its scale's `[lo, hi]`: the ticks a collapsed ladder (its two ends)
/// or a nice one lays out, with the `pivot` labeled beside them.
#[allow(clippy::disallowed_methods, reason = "the diverging color legend's rungs")]
pub fn pivot_ticks(ticks: &[f64], (lo, hi): (f64, f64), pivot: f64) -> Vec<f64> {
    let spans = ticks.first() == Some(&lo) && ticks.last() == Some(&hi);
    let mut ticks = match ticks.len() {
        2 => vec![lo, hi],
        _ if spans => ticks.to_vec(),
        _ => d3rs::ticks::legend_ticks(lo, hi, GRADIENT_NICE_TICK_COUNT, None),
    };
    if !ticks.contains(&pivot) {
        ticks.push(pivot);
        ticks.sort_by(f64::total_cmp);
    }
    ticks
}

/// A heatmap gradient's colors and ladder:
/// a named palette's baked stops (`bake_scale_target_stops`: any palette name that is no Vega scheme) paint
/// evenly in sRGB unless the scale is pivoted, any other by the scale `target` builds. The ticks of a
/// pivoted scale run over its own bounds.
pub fn heatmap_ladder<'a>(
    rows: impl IntoIterator<Item = &'a serde_json::Map<String, Value>> + Clone,
    field: &str,
    target: &ScaleTarget,
    legend_drawn: bool,
) -> Result<(f64, f64, Vec<f64>, ContinuousColor), diagnostic::Diagnostic> {
    let (min, max, ticks) = gradient_ladder(rows.clone(), field, (target.min, target.max), target.nice, legend_drawn)?;
    let named = match &target.palette {
        ScalePalette::Name(name) if d3rs::vega_schemes::scheme(name.as_str()).is_none() => {
            Some(board_model::palette::palette_list(name.as_str()).map_err(|e| diagnostic::Diagnostic::refused(e.to_string()))?)
        }
        _ => None,
    };
    if let (Some(stops), None) = (named.filter(|stops| stops.len() >= 2), &target.hinge) {
        return Ok((min, max, ticks, ContinuousColor::baked(stops, min, max)?));
    }
    let all = rows.into_iter().filter_map(|row| crate::rows::row_num(row, field)).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let scale = ContinuousColor::gradient(target, Some(all), all, legend_drawn).map_err(diagnostic::Diagnostic::refused)?;
    let Some(pivot) = scale.pivot else { return Ok((min, max, ticks, scale)) };
    let ticks = pivot_ticks(&ticks, (scale.lo, scale.hi), pivot);
    Ok((scale.lo, scale.hi, ticks, scale))
}

/// A color scale over the data extent `[lo, hi]`.
#[derive(Debug, Clone)]
pub struct ContinuousColor {
    ramp: Ramp,
    pub lo: f64,
    pub hi: f64,
    /// The scale runs over dates, in day numbers.
    dates: bool,
    /// A date scale over instants the board zone reads, which its ticks and labels follow.
    aware: bool,
    /// The diverging scale's pivot; Vega labels it on the legend beside the ticks.
    pub pivot: Option<f64>,
    /// How many equal steps the round ladder over `lo..hi` takes, which the scale's key labels; 0 when the domain is not niced.
    intervals: u32,
    /// A date scale whose every value opens a calendar period (a month or a year): the period and the days the data opens.
    periods: Option<(crate::temporal::TimeUnit, Vec<f64>)>,
}

impl ContinuousColor {
    /// Whether the scale gives a mark a color: Vega's interpolator over a one-color range yields none, so the engine
    /// paints no marks.
    pub fn paints(&self) -> bool {
        !matches!(&self.ramp, Ramp::Stops(colors) if colors.len() == 1)
    }

    #[cfg(test)]
    pub fn stops(colors: Vec<Rgb>, lo: f64, hi: f64) -> Self {
        Self { ramp: Ramp::Stops(colors.into_iter().map(Color::opaque).collect()), lo, hi, dates: false, aware: false, pivot: None, intervals: 0, periods: None }
    }

    /// The scale a table column's cell or a KPI background reads: hex `palette` over `[lo, hi]`, diverging about `hinge`
    /// (an odd number of stops, at least 3) with `arm_mode` deciding whether the two arms share one intensity unit
    /// (`asymmetric`, the longer arm) or each stretches to its own extreme (`symmetric`).
    pub fn table(palette: &[String], (lo, hi): (f64, f64), hinge: Option<f64>, arm_mode: &str) -> Result<Self, Diagnostic> {
        if palette.is_empty() {
            return Err(diag::err_scale_palette_unresolved("is empty"));
        }
        let colors: Vec<Rgb> = palette.iter().map(|c| parse_stop(c)).collect::<Result<_, _>>()?;
        match hinge {
            None if lo != hi && colors.len() < 2 => return Err(diag::err_scale_palette_unresolved(format!("needs two or more stops; it has {}", colors.len()))),
            Some(_) if colors.len() < 3 || colors.len().is_multiple_of(2) => {
                return Err(diag::err_scale_palette_unresolved(format!("must have an odd number of stops, at least 3, to diverge; it has {}", colors.len())))
            }
            _ => {}
        }
        let hinge = hinge.map(|hinge| hinge.clamp(lo, hi));
        let ramp = Ramp::Table { colors, hinge, asymmetric: arm_mode == "asymmetric" };
        Ok(Self { ramp, lo, hi, dates: false, aware: false, pivot: None, intervals: 0, periods: None })
    }

    /// The stop texts of a named palette's baked ramp, which a legend bar spaces evenly.
    pub fn baked_stops(&self) -> Option<&[String]> {
        match &self.ramp {
            Ramp::Baked { texts, .. } => Some(texts),
            _ => None,
        }
    }

    /// A named palette's `texts` over `[lo, hi]`.
    fn baked(texts: Vec<String>, lo: f64, hi: f64) -> Result<Self, diagnostic::Diagnostic> {
        let colors = texts
            .iter()
            .map(|stop| d3rs::color::parse_hex(stop).ok_or_else(|| diag::err_internal(format!("heatmap: gradient stop {stop:?} is not a #rrggbb color"))))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self { ramp: Ramp::Baked { texts, colors }, lo, hi, dates: false, aware: false, pivot: None, intervals: 0, periods: None })
    }

    /// Vega-Lite's default ramp, the Blues scheme, over the extent `[lo, hi]` of the values drawn.
    #[cfg(test)]
    pub fn blues(lo: f64, hi: f64) -> Self {
        Self { ramp: Ramp::Rgb(&d3rs::vega_schemes::BLUES), lo, hi, dates: false, aware: false, pivot: None, intervals: 0, periods: None }
    }

    /// The theme's default ramp for a number `color:` with no authored gradient: its `sequence` palette over the drawn extent `[lo, hi]`.
    pub fn sequence(style: &board_model::style::style::Style, lo: f64, hi: f64, legend_drawn: bool) -> Result<Self, diagnostic::Diagnostic> {
        let name = style.palettes.get("sequence").ok_or_else(|| diagnostic::diag::err_internal("the theme binds no `sequence` palette"))?;
        let scheme = board_model::facet::SchemeName::try_from(name.as_str().to_string()).map_err(diagnostic::diag::err_internal)?;
        let target = ScaleTarget { palette: ScalePalette::Name(scheme), min: None, max: None, nice: None, hinge: None, arm_mode: "asymmetric".to_string() };
        Self::gradient(&target, Some((lo, hi)), (lo, hi), legend_drawn).map_err(diagnostic::diag::err_internal)
    }

    /// A time scale over `[lo, hi]` days colored from `scheme` (Vega's Blues, a heatmap's `yellowgreenblue`) sampled at a third and two thirds and mixed in HCL
    /// (`quantize(scheme, 2)`); `aware` when its dates are instants the board zone reads.
    pub fn dates(scheme: &'static [Rgb], lo: f64, hi: f64, aware: bool) -> Self {
        Self { ramp: Ramp::DatePair(scheme), lo, hi, dates: true, aware, pivot: None, intervals: 0, periods: None }
    }

    /// This date scale over data whose every value opens a `grain` period, `starts` the distinct days it opens, in order.
    pub fn bucketed(self, grain: crate::temporal::TimeUnit, starts: Vec<f64>) -> Self {
        Self { periods: Some((grain, starts)), ..self }
    }

    /// The period every value opens and the days the data opens, for a date scale over bucketed data.
    pub fn periods(&self) -> Option<&(crate::temporal::TimeUnit, Vec<f64>)> {
        self.periods.as_ref()
    }

    /// The round ladder whose ends are `lo` and `hi`; empty when the domain is not niced.
    #[allow(clippy::disallowed_methods, reason = "a stepped color scale's even breaks (RJ 2026-12-17)")]
    pub fn rungs(&self) -> Vec<f64> {
        match self.intervals {
            0 => Vec::new(),
            intervals => d3rs::ticks::even_ticks(self.lo, self.hi, intervals),
        }
    }

    pub fn is_dated(&self) -> bool {
        self.dates
    }

    pub fn is_aware(&self) -> bool {
        self.aware
    }

    /// A gradient-mode channel's scale over `kept`, the extent of the values
    /// the marks draw, and `all`, the extent over every row
    /// (`gradient_scale_to_vl` with `channel_to_encoding`'s hinge-only data).
    ///
    /// A sequential scale spans `kept`, either end replaced by an authored
    /// `min`/`max`. A diverging one (`hinge`) spans its bounds extended to
    /// hold the pivot, with the palette's breakpoints placed from the pivot.
    pub fn gradient(scale: &ScaleTarget, all: Option<(f64, f64)>, kept: (f64, f64), legend_drawn: bool) -> Result<Self, String> {
        let nice = scale.nice.unwrap_or(legend_drawn);
        let palette = Palette::of(scale)?;
        // The ladder over the data whose ends the domain takes; a pivot past them leaves it unlabeled by its ends.
        let unbounded = nice && scale.min.is_none() && scale.max.is_none();
        let intervals_within = |lo: f64, hi: f64| match all.filter(|_| unbounded) {
            Some(extent) => intervals_of(&nice_ticks(extent.0, extent.1), (lo, hi)),
            None => 0,
        };
        if let Some(hinge) = &scale.hinge {
            if let Some(bounds) = diverging_bounds(scale, all, nice) {
                let raw = raw_bounds(scale, all).expect("bounds resolve only from raw bounds");
                if let Some(pivot) = resolve_hinge(Some(hinge), raw.0, raw.1, None) {
                    let (lo, hi) = (bounds.0.min(pivot), bounds.1.max(pivot));
                    let asymmetric = scale.arm_mode == "asymmetric";
                    let (neg, pos) = arm_denominators(pivot, (lo, hi), asymmetric);
                    let ramp = match palette {
                        Palette::Stops(stops) => {
                            let (domain, colors) = breakpoints_truncated(stops, pivot, (lo, hi), (neg, pos))?;
                            Ramp::Diverging { domain, colors }
                        }
                        Palette::Ramp(ramp) if asymmetric => {
                            // The ramp positions the domain's ends reach.
                            Ramp::Windowed { ramp, extent: (0.5 - (pivot - lo) / (2.0 * neg), 0.5 + (hi - pivot) / (2.0 * pos)) }
                        }
                        Palette::Ramp(ramp) => Ramp::Halved { ramp, pivot, hcl: false },
                        // A categorical array is no ramp to window, so it runs its colors evenly over the domain.
                        Palette::Array(stops) if asymmetric => Ramp::Stops(stops.iter().copied().map(Color::opaque).collect()),
                        Palette::Array(colors) => Ramp::Halved { ramp: colors, pivot, hcl: true },
                    };
                    return Ok(Self { ramp, lo, hi, dates: false, aware: false, pivot: Some(pivot), intervals: intervals_within(lo, hi), periods: None });
                }
            }
        }
        let data = (unbounded && kept.0.is_finite() && kept.1.is_finite()).then(|| nice_ticks(kept.0, kept.1));
        let kept = nice_domain(scale.min, scale.max, nice, kept);
        let (lo, hi) = (scale.min.unwrap_or(kept.0), scale.max.unwrap_or(kept.1));
        let ramp = match palette {
            Palette::Stops(stops) => Ramp::Stops(stops.into_iter().map(|stop| stop.vega).collect()),
            Palette::Ramp(ramp) => Ramp::Rgb(ramp),
            Palette::Array(colors) => Ramp::Stops(colors.iter().copied().map(Color::opaque).collect()),
        };
        Ok(Self { ramp, lo, hi, dates: false, aware: false, pivot: None, intervals: data.map_or(0, |ticks| intervals_of(&ticks, (lo, hi))), periods: None })
    }

    /// The color at `v`, printed the way d3 formats an `rgb()` (a table scale's as hex). A value past either end takes that
    /// end's color; a one-value domain maps everything to the middle of the ramp.
    pub fn fill(&self, v: f64) -> String {
        // `max`/`min` skip the `NaN` ends of an empty domain; a `NaN` value stays `NaN`.
        let v = if v.is_nan() { v } else { v.max(self.lo.min(self.hi)).min(self.lo.max(self.hi)) };
        match &self.ramp {
            Ramp::Diverging { domain, colors } => {
                // d3 pairs a one-point domain with no second stop, so every value takes the lone color.
                if domain.len() == 1 {
                    return format_rgb(colors[0]);
                }
                match linear_range(domain, colors, interpolate_hcl_color, true, v) {
                    Some(color) => format_rgb(color),
                    None => rgb_text(UNKNOWN),
                }
            }
            Ramp::Windowed { ramp, extent: (a, b) } => {
                let t = unit_position(v, self.lo, self.hi);
                rgb_ramp(ramp, a + t * (b - a))
            }
            Ramp::Halved { ramp, pivot, hcl } => {
                // An authored `min` past the pivot runs the domain backwards.
                let Some(t) = Diverging::new([self.lo, *pivot, self.hi], true).position(v) else { return rgb_text(UNKNOWN) };
                if *hcl {
                    hcl_ramp(&ramp.iter().copied().map(Color::opaque).collect::<Vec<_>>(), t)
                } else {
                    rgb_ramp(ramp, t)
                }
            }
            Ramp::Baked { colors, .. } => rgb_ramp(colors, unit_position(v, self.lo, self.hi)),
            Ramp::Table { colors, hinge, asymmetric } => {
                let mid = colors.len() / 2;
                let (stops, t) = match *hinge {
                    None if self.lo == self.hi => return format_hex(Color::opaque(colors[mid])),
                    None => (colors.clone(), (v - self.lo) / (self.hi - self.lo)),
                    Some(hinge) => {
                        let (below, above) = arm_denominators(hinge, (self.lo, self.hi), *asymmetric);
                        if v <= hinge {
                            (colors[..=mid].iter().rev().copied().collect(), (hinge - v) / below)
                        } else {
                            (colors[mid..].to_vec(), (v - hinge) / above)
                        }
                    }
                };
                format_hex(Color::opaque(piecewise(interpolate_rgb, &stops, t.clamp(0.0, 1.0)).expect("the constructor holds two or more stops")))
            }
            _ if self.dates => self.fill_at(unit_position(v, self.lo, self.hi)),
            _ => match Sequential::new([self.lo, self.hi], false).position(v) {
                Some(t) => self.fill_at(t),
                None => rgb_text(UNKNOWN),
            },
        }
    }

    /// The color a sequential ramp takes at position `t` of its domain.
    pub fn fill_at(&self, t: f64) -> String {
        let t = t.clamp(0.0, 1.0);
        // A pivoted scale is positioned by value; only its collapsed legend
        // (`lo == hi`) asks by fraction, and every fraction is that one value.
        if matches!(self.ramp, Ramp::Diverging { .. } | Ramp::Windowed { .. } | Ramp::Halved { .. }) {
            assert!(self.lo == self.hi, "a pivoted scale is positioned by value, never by fraction");
            return self.fill(self.lo);
        }
        match &self.ramp {
            Ramp::Rgb(colors) => rgb_ramp(colors, t),
            Ramp::DatePair(scheme) => rgb_text(d3rs::color::quantized_pair_hcl(scheme, t)),
            Ramp::Stops(colors) => hcl_ramp(colors, t),
            Ramp::Baked { colors, .. } => rgb_ramp(colors, t),
            Ramp::Diverging { .. } | Ramp::Windowed { .. } | Ramp::Halved { .. } | Ramp::Table { .. } => unreachable!("handled above, or never asked by fraction"),
        }
    }
}

/// How many ticks a symbol legend over a continuous scale draws (`legend.tickCount`'s default).
const SYMBOL_LEGEND_TICKS: usize = 5;

impl ContinuousColor {
    /// A symbol legend's entries over this scale: each tick's text and color.
    #[allow(clippy::disallowed_methods, reason = "the disc legend's rungs")]
    pub fn symbol_ladder(&self, context: &Context, format: &crate::formats::ResolvedFormat) -> Result<Vec<(LegendNumeral, String)>, Diagnostic> {
        let rungs = self.rungs();
        let ticks = if rungs.is_empty() { d3rs::ticks::legend_ticks(self.lo, self.hi, SYMBOL_LEGEND_TICKS, None) } else { rungs };
        let labels = legend_numerals(context, format, &ticks, true)?;
        Ok(labels.into_iter().zip(ticks.into_iter().map(|v| self.fill(v))).collect())
    }
}

/// What a gradient channel's `palette` names: color stops (a named palette's
/// baked ones, or the authored list), a continuous Vega scheme, or a
/// categorical one.
enum Palette {
    Stops(Vec<Stop>),
    Ramp(&'static [Rgb]),
    Array(&'static [Rgb]),
}

/// One authored palette stop: as Vega reads its text (`vega`, undefined when d3 cannot parse it, as
/// for a space-separated `hsl()`), and as the engine's own parser reads it for the HCL blends it
/// bakes (`python`).
#[derive(Clone, Copy)]
struct Stop {
    vega: Color,
    python: Option<Color>,
}

/// `colors.py::parse_css_color` over what d3-color does not read: `none`, and the CSS-4 function
/// spellings (space-separated channels, `/ alpha`, a `%` alpha, a `deg` hue).
fn python_color(text: &str) -> Option<Color> {
    let lowered = text.trim().to_ascii_lowercase();
    if lowered == "none" {
        return d3rs::color::parse_color("transparent");
    }
    if let Some(color) = d3rs::color::parse_color(&lowered) {
        return Some(color);
    }
    let (name, rest) = lowered.split_once('(')?;
    let body = rest.strip_suffix(')')?;
    if !matches!(name, "rgb" | "rgba" | "hsl" | "hsla") {
        return None;
    }
    let (channels, slash_alpha) = match body.split_once('/') {
        Some((channels, alpha)) => (channels.trim(), Some(alpha.trim())),
        None => (body.trim(), None),
    };
    let mut tokens: Vec<&str> = if channels.contains(',') { channels.split(',').map(str::trim).collect() } else { channels.split_whitespace().collect() };
    let alpha_token = match (slash_alpha, tokens.len()) {
        (Some(alpha), 3) => alpha,
        (None, 4) => tokens.pop().expect("four tokens"),
        (None, 3) => "1",
        _ => return None,
    };
    let alpha = match alpha_token.strip_suffix('%') {
        Some(percent) => percent.trim().parse::<f64>().ok()? / 100.0,
        None => alpha_token.parse::<f64>().ok()?,
    }
    .clamp(0.0, 1.0);
    let [first, second, third] = tokens[..] else { return None };
    if name.starts_with("rgb") {
        let channel = |token: &str| match token.strip_suffix('%') {
            Some(percent) => percent.trim().parse::<f64>().ok().map(|p| (p * 255.0 / 100.0).clamp(0.0, 255.0)),
            None => token.parse::<f64>().ok().map(|v| v.clamp(0.0, 255.0)),
        };
        return Some(Color { r: channel(first)?, g: channel(second)?, b: channel(third)?, a: alpha });
    }
    let hue = first.strip_suffix("deg").unwrap_or(first).trim();
    d3rs::color::parse_color(&format!("hsla({hue}, {second}, {third}, {alpha})"))
}

impl Palette {
    /// A palette name resolves to a Vega scheme's ramp or categorical colors, else to a shipped palette's stops
    /// (the engine bakes those into `resolved_stops`); a color list is its own stops.
    fn of(scale: &ScaleTarget) -> Result<Self, String> {
        let texts: Vec<String> = match &scale.palette {
            ScalePalette::Colors(colors) => colors.iter().map(|c| c.as_str().to_string()).collect(),
            ScalePalette::Name(name) => {
                if let Some(scheme) = d3rs::vega_schemes::scheme(name.as_str()) {
                    return Ok(if scheme.continuous { Self::Ramp(scheme.colors) } else { Self::Array(scheme.colors) });
                }
                board_model::palette::palette_list(name.as_str()).map_err(|e| format!("gradient palette {:?}: {e}", name.as_str()))?
            }
            ScalePalette::Stops(_) => return Err("a gradient palette of relative stops".to_string()),
        };
        Ok(Self::Stops(
            texts.iter().map(|c| Stop { vega: d3rs::color::parse_color(c).unwrap_or(Color::UNDEFINED), python: python_color(c) }).collect(),
        ))
    }
}

/// The data extent a diverging pivot is decided from, never nice-widened: an
/// authored bound wins per edge.
fn raw_bounds(scale: &ScaleTarget, all: Option<(f64, f64)>) -> Option<(f64, f64)> {
    if let (Some(lo), Some(hi)) = (scale.min, scale.max) {
        return Some((lo, hi));
    }
    let (lo, hi) = all?;
    Some((scale.min.unwrap_or(lo), scale.max.unwrap_or(hi)))
}

/// The bounds a diverging scale renders within: both
/// authored, else the nice-widened data extent when neither is, else the raw
/// bounds.
fn diverging_bounds(scale: &ScaleTarget, all: Option<(f64, f64)>, nice: bool) -> Option<(f64, f64)> {
    if let (Some(lo), Some(hi)) = (scale.min, scale.max) {
        return Some((lo, hi));
    }
    if scale.min.is_none() && scale.max.is_none() && nice {
        return all.map(|extent| nice_domain(None, None, true, extent));
    }
    raw_bounds(scale, all)
}

/// An HCL blend of two stops hands it to Vega (`interpolate_hcl`): a hex color
/// when opaque, else `rgba(r, g, b, a)` with the linearly blended alpha rounded to four
/// places; either way each channel is already a byte. An unreadable stop raises there.
fn blended(a: Stop, b: Stop, t: f64) -> Result<Stop, String> {
    let (Some(a), Some(b)) = (a.python, b.python) else {
        return Err("gradient palette stop is not a readable color".to_string());
    };
    let mixed = interpolate_hcl_color(a, b, t);
    let channels = (byte(mixed.r), byte(mixed.g), byte(mixed.b));
    let color = if mixed.a >= 1.0 {
        Color::opaque(channels)
    } else {
        let alpha: f64 = format!("{:.4}", mixed.a).parse().expect("a formatted float parses");
        Color { r: f64::from(channels.0), g: f64::from(channels.1), b: f64::from(channels.2), a: alpha }
    };
    Ok(Stop { vega: color, python: Some(color) })
}

/// The palette's stops at their natural
/// breakpoints about the pivot, cut to `[lo, hi]` with one HCL-blended stop
/// at a bound a dropped breakpoint crossed. An even stop count gains a
/// center stop blended from the two middle ones.
fn breakpoints_truncated(
    mut palette: Vec<Stop>,
    pivot: f64,
    (lo, hi): (f64, f64),
    (neg, pos): (f64, f64),
) -> Result<(Vec<f64>, Vec<Color>), String> {
    if palette.len() < 2 {
        return Err(format!("diverging gradient (hinge set) requires at least 2 palette stops, got {}", palette.len()));
    }
    if palette.len().is_multiple_of(2) {
        let mid = palette.len() / 2;
        palette.insert(mid, blended(palette[mid - 1], palette[mid], 0.5)?);
    }
    let n = palette.len();
    let mid = n / 2;
    let mut domain: Vec<f64> = (0..n)
        .map(|i| {
            if i <= mid {
                pivot - (mid - i) as f64 / mid as f64 * neg
            } else {
                pivot + (i - mid) as f64 / mid as f64 * pos
            }
        })
        .collect();
    let snap = 1e-9 * (hi - lo);
    if (domain[0] - lo).abs() < snap && lo < domain[1] {
        domain[0] = lo;
    }
    if (domain[n - 1] - hi).abs() < snap && hi > domain[n - 2] {
        domain[n - 1] = hi;
    }
    let points: Vec<(f64, Stop)> = domain.into_iter().zip(palette).collect();
    let mut kept: Vec<(f64, Stop)> = points.iter().copied().filter(|&(x, _)| lo <= x && x <= hi).collect();
    let dropped_lo = points.iter().copied().rfind(|&(x, _)| x < lo);
    let dropped_hi = points.iter().copied().find(|&(x, _)| x > hi);
    if let Some((x0, c0)) = dropped_lo {
        if kept[0].0 != lo {
            let (x1, c1) = kept[0];
            kept.insert(0, (lo, blended(c0, c1, (lo - x0) / (x1 - x0))?));
        }
    }
    if let Some((x1, c1)) = dropped_hi {
        let (x0, c0) = kept[kept.len() - 1];
        if x0 != hi {
            kept.push((hi, blended(c0, c1, (hi - x0) / (x1 - x0))?));
        }
    }
    let (domain, stops): (Vec<f64>, Vec<Stop>) = kept.into_iter().unzip();
    Ok((domain, stops.into_iter().map(|stop| stop.vega).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The theme's sequence ends on round numbers when its bar is drawn, and on the data when no key is.
    #[test]
    fn a_keyed_sequence_ends_on_round_numbers() {
        let style = board_model::fixtures::resolved_style("clarity").unwrap();
        let ends = |drawn| {
            let scale = ContinuousColor::sequence(&style, 44.0, 1022.0, drawn).unwrap();
            (scale.lo, scale.hi)
        };
        assert_eq!(ends(true), (0.0, 1200.0));
        assert_eq!(ends(false), (44.0, 1022.0));
    }

    fn color_rows(cells: &[serde_json::Value]) -> Vec<serde_json::Map<String, serde_json::Value>> {
        cells.iter().map(|cell| serde_json::json!({"c": cell}).as_object().unwrap().clone()).collect()
    }

    /// `nice` unset follows the legend: a drawn legend widens to round ends, none keeps the raw extent;
    /// an authored value wins either way.
    #[test]
    fn an_unset_nice_follows_the_legend() {
        let ladder = |nice: Option<bool>, legend: bool| {
            let rows = color_rows(&[12.0.into(), 50.0.into(), 88.0.into()]);
            let (lo, hi, _) = gradient_ladder(&rows, "c", (None, None), nice, legend).unwrap();
            (lo, hi)
        };
        assert_eq!(ladder(None, true), (0.0, 100.0));
        assert_eq!(ladder(None, false), (12.0, 88.0));
        assert_eq!(ladder(Some(true), false), (0.0, 100.0));
        assert_eq!(ladder(Some(false), true), (12.0, 88.0));
    }

    /// A color field with no number raises whether or not the author pinned both bounds, and a
    /// boolean counts as the number the engine's `is_vega_numeric_value` reads it as.
    #[test]
    fn a_gradient_color_with_no_number_raises_even_with_both_bounds_authored() {
        let bounds = (Some(0.0), Some(10.0));
        let err = gradient_ladder(&color_rows(&["n/a".into(), serde_json::Value::Null]), "c", bounds, Some(true), true).unwrap_err();
        assert_eq!(err.code, "ERR-HEATMAP-COLOR-NO-VALUES");
        assert_eq!(err.params["field"], serde_json::json!("c"));
        assert!(gradient_ladder(&color_rows(&[true.into()]), "c", bounds, Some(true), true).is_ok());
    }

    /// A named palette's stops interpolate piecewise in sRGB and print the way d3 formats a
    /// color; a stop that is not `#rrggbb` is an error, not black.
    #[test]
    fn a_baked_gradient_interpolates_its_stops_piecewise_in_srgb() {
        let stops = hexes(&["#000000", "#ff0000", "#ffffff"]);
        let scale = ContinuousColor::baked(stops, 0.0, 10.0).unwrap();
        assert_eq!(fills(&scale, &[0.0, 2.5, 7.5, 99.0]), ["rgb(0, 0, 0)", "rgb(128, 0, 0)", "rgb(255, 128, 128)", "rgb(255, 255, 255)"]);
        let err = ContinuousColor::baked(hexes(&["red", "#fff"]), 0.0, 1.0).unwrap_err();
        assert!(err.to_string().contains("red"), "{err}");
    }

    /// A target from the JSON a scale authors: `palette` (a scheme name or a color list), `min`, `max`, `nice`, `hinge`, `arm_mode`.
    fn scale_target(value: serde_json::Value) -> ScaleTarget {
        let palette = match &value["palette"] {
            Value::String(name) => ScalePalette::Name(board_model::facet::SchemeName::try_from(name.clone()).expect("a scheme name")),
            Value::Array(list) => ScalePalette::Colors(list.iter().map(|c| board_model::facet::Color::try_from(c.as_str().expect("a color").to_string()).expect("a color")).collect()),
            other => panic!("palette {other}"),
        };
        ScaleTarget {
            palette,
            min: value.get("min").and_then(Value::as_f64),
            max: value.get("max").and_then(Value::as_f64),
            nice: value.get("nice").and_then(Value::as_bool),
            hinge: value.get("hinge").cloned(),
            arm_mode: value["arm_mode"].as_str().expect("an arm mode").to_string(),
        }
    }

    /// Oracle: the engine's compiled histogram `color: w` over `w` in 2.5..20,
    /// `ladder/histogram/15`: the blues ramp end to end.
    #[test]
    fn a_blues_scale_runs_the_ramp_over_the_extent() {
        let scale = ContinuousColor::blues(2.5, 20.0);
        assert_eq!(scale.fill(2.5), "rgb(207, 225, 242)");
        assert_eq!(scale.fill(20.0), "rgb(10, 74, 144)");
        assert_eq!(scale.fill(10.0), "rgb(109, 174, 213)");
    }

    /// d3 normalizes a zero-width domain to 0.5.
    #[test]
    fn a_one_value_domain_takes_the_middle_color() {
        assert_eq!(ContinuousColor::blues(5.0, 5.0).fill(5.0), "rgb(91, 163, 207)");
    }

    /// Oracle: an engine histogram over `w` in 2.5..20 with
    /// `style.color.gradient.palette: ['#ffffcc', '#800026']`.
    #[test]
    fn an_authored_palette_mixes_in_hcl() {
        let scale = ContinuousColor::stops(vec![(255, 255, 204), (128, 0, 38)], 2.5, 20.0);
        assert_eq!(scale.fill(2.5), "rgb(255, 255, 204)");
        assert_eq!(scale.fill(7.5), "rgb(220, 189, 133)");
        assert_eq!(scale.fill(20.0), "rgb(128, 0, 38)");
    }

    fn gradient(palette: serde_json::Value, extra: serde_json::Value) -> ContinuousColor {
        let mut scale = serde_json::json!({"palette": palette, "nice": true, "arm_mode": "asymmetric"});
        for (k, v) in extra.as_object().expect("an object").clone() {
            scale[k] = v;
        }
        let target = scale_target(scale);
        ContinuousColor::gradient(&target, Some((2.5, 20.0)), (2.5, 20.0), true).expect("a scale")
    }

    /// Oracle: Vega's `viridis` over `[0, 100000]`. d3 multiplies by the domain's reciprocal, so
    /// 75000 sits at 0.7500000000000001 and rounds the blue tie down where dividing rounds it up.
    #[test]
    fn a_sequential_scale_multiplies_by_the_reciprocal_of_its_domain() {
        let scale = gradient(serde_json::json!("viridis"), serde_json::json!({"min": 0.0, "max": 100000.0}));
        assert_eq!(scale.fill(75000.0), "rgb(93, 201, 98)");
        assert_eq!(scale.fill(74999.99999999999), "rgb(93, 200, 99)");
    }

    fn fills(scale: &ContinuousColor, ws: &[f64]) -> Vec<String> {
        ws.iter().map(|&w| scale.fill(w)).collect()
    }

    /// Oracle: the engine's `histogram` over `w` in 2.5..20, `ladder/histogram/79`
    /// to `81`: a Vega scheme name, sampled by position, re-windowed about an
    /// asymmetric pivot, or halved about a symmetric one.
    #[test]
    fn a_vega_scheme_runs_plain_windowed_or_halved() {
        let plain = gradient(serde_json::json!("viridis"), serde_json::json!({"nice": false}));
        assert_eq!(fills(&plain, &[2.5, 10.0, 20.0]), ["rgb(68, 1, 84)", "rgb(39, 128, 142)", "rgb(253, 231, 37)"]);
        let windowed = gradient(serde_json::json!("viridis"), serde_json::json!({"hinge": 7.5}));
        assert_eq!(fills(&windowed, &[2.5, 7.5, 20.0]), ["rgb(53, 96, 141)", "rgb(33, 145, 141)", "rgb(253, 231, 37)"]);
        let halved = gradient(serde_json::json!("viridis"), serde_json::json!({"hinge": 7.5, "arm_mode": "symmetric"}));
        assert_eq!(fills(&halved, &[2.5, 5.0, 12.5]), ["rgb(68, 58, 131)", "rgb(49, 104, 142)", "rgb(67, 191, 113)"]);
    }

    /// Oracle: `ladder/histogram/77` and `78`: a categorical scheme's array is a
    /// range list mixed in HCL, under either pivot.
    #[test]
    fn a_categorical_scheme_is_a_range_list_under_a_pivot() {
        let symmetric =
            gradient(serde_json::json!("category10"), serde_json::json!({"hinge": 7.5, "arm_mode": "symmetric"}));
        assert_eq!(fills(&symmetric, &[2.5, 5.0, 20.0]), ["rgb(160, 155, 0)", "rgb(214, 39, 40)", "rgb(23, 190, 207)"]);
        let asymmetric = gradient(serde_json::json!("category10"), serde_json::json!({"hinge": 7.5}));
        assert_eq!(fills(&asymmetric, &[2.5, 5.0, 20.0]), ["rgb(233, 137, 0)", "rgb(110, 144, 0)", "rgb(23, 190, 207)"]);
    }

    /// Oracle: `ladder/histogram/42` to `45`: authored stops about a pivot, each
    /// arm its own width or the wider one, an even count gaining a center stop,
    /// a pivot beyond the data extending the domain to hold it.
    #[test]
    fn authored_stops_diverge_about_the_pivot() {
        let three = serde_json::json!(["#ffffcc", "#41b6c4", "#0c2c84"]);
        let asymmetric = gradient(three.clone(), serde_json::json!({"hinge": 7.5}));
        assert_eq!(fills(&asymmetric, &[2.5, 7.5, 12.5, 20.0]), ["rgb(137, 216, 186)", "rgb(65, 182, 196)", "rgb(0, 129, 182)", "rgb(12, 44, 132)"]);
        let symmetric = gradient(three.clone(), serde_json::json!({"hinge": 7.5, "arm_mode": "symmetric"}));
        assert_eq!(fills(&symmetric, &[2.5, 5.0]), ["rgb(190, 234, 186)", "rgb(124, 210, 187)"]);
        let four = gradient(serde_json::json!(["#ffffcc", "#a1dab4", "#41b6c4", "#0c2c84"]), serde_json::json!({"hinge": 7.5}));
        assert_eq!(fills(&four, &[2.5, 12.5, 15.0]), ["rgb(151, 215, 180)", "rgb(73, 186, 194)", "rgb(0, 156, 190)"]);
        let beyond = gradient(three, serde_json::json!({"hinge": 30.0}));
        assert_eq!(fills(&beyond, &[2.5, 20.0]), ["rgb(239, 250, 197)", "rgb(124, 210, 187)"]);
    }

    /// Oracle: `ladder/histogram/47`: authored bounds replace the data extent.
    #[test]
    fn authored_bounds_replace_the_data_extent() {
        let scale = gradient(serde_json::json!(["#ffffcc", "#800026"]), serde_json::json!({"min": 0.0, "max": 20.0}));
        assert_eq!(fills(&scale, &[2.5, 10.0]), ["rgb(239, 226, 171)", "rgb(195, 139, 91)"]);
    }

    /// A pivot on the domain's top bound leaves its arm zero-width, which d3
    /// paints as the segment's middle rather than a NaN black.
    #[test]
    fn a_pivot_on_the_upper_bound_paints_no_black() {
        let scale = gradient(
            serde_json::json!(["#ffffcc", "#41b6c4", "#0c2c84"]),
            serde_json::json!({"hinge": 100_000.0, "arm_mode": "symmetric"}),
        );
        assert_ne!(scale.fill(100_000.0), "rgb(0, 0, 0)");
    }

    /// Oracle: `ladder/histogram/82` to `/87`. A min above the data collapses the
    /// light arm onto the pivot; a min above the max collapses the whole domain to
    /// one stop, which d3 paints on every value, legend included.
    #[test]
    fn inverted_bounds_beside_a_hinge_follow_d3() {
        let palette = serde_json::json!(["#ffffcc", "#41b6c4", "#0c2c84"]);
        let above_data = gradient(palette.clone(), serde_json::json!({"min": 30.0, "hinge": 7.5}));
        assert_eq!(fills(&above_data, &[2.5, 7.5, 20.0]), ["rgb(65, 182, 196)", "rgb(65, 182, 196)", "rgb(12, 44, 132)"]);
        let above_max = gradient(palette, serde_json::json!({"min": 20.0, "max": 0.0, "hinge": 7.5}));
        assert_eq!(fills(&above_max, &[2.5, 7.5, 20.0]), ["rgb(65, 182, 196)"; 3]);
        assert_eq!(above_max.fill_at(0.0), above_max.fill_at(1.0));
    }

    /// A scheme palette over collapsed bounds paints one color at every position.
    #[test]
    fn a_collapsed_pivoted_scheme_paints_one_color() {
        for arm_mode in ["asymmetric", "symmetric"] {
            let scale = gradient(
                serde_json::json!("viridis"),
                serde_json::json!({"min": 20.0, "max": 0.0, "hinge": 7.5, "arm_mode": arm_mode}),
            );
            let at = |t| scale.fill_at(t);
            assert_eq!((at(0.0), at(0.5)), (at(1.0), at(1.0)), "{arm_mode}");
            assert_eq!(scale.fill(2.5), at(0.0), "{arm_mode}");
        }
    }

    #[test]
    fn a_hingeless_inverted_gradient_runs_the_ramp_backwards() {
        let scale = gradient(serde_json::json!(["#ffffcc", "#800026"]), serde_json::json!({"min": 20.0, "max": 0.0}));
        assert_eq!(scale.fill(20.0), "rgb(255, 255, 204)");
        assert_eq!(scale.fill(0.0), "rgb(128, 0, 38)");
    }

    #[test]
    fn a_one_color_ramp_paints_that_color_and_an_empty_one_paints_black() {
        let one = gradient(serde_json::json!(["#c8281e"]), serde_json::json!({}));
        assert_eq!(one.fill(10.0), "rgb(200, 40, 30)");
        let empty = gradient(serde_json::json!([]), serde_json::json!({}));
        assert_eq!(empty.fill(10.0), "rgb(0, 0, 0)");
    }

    #[test]
    fn a_palette_color_reads_as_hex_rgb_or_a_keyword() {
        let scale = gradient(serde_json::json!(["#f00", "blue", "rgb(0, 255, 0)"]), serde_json::json!({"nice": false}));
        assert_eq!(scale.fill(2.5), "rgb(255, 0, 0)");
        assert_eq!(scale.fill(20.0), "rgb(0, 255, 0)");
        // An unreadable color is d3's undefined color: it takes its neighbor's.
        let bad = gradient(serde_json::json!(["notacolor", "red"]), serde_json::json!({"nice": false}));
        assert_eq!(bad.fill(2.5), "rgb(255, 0, 0)");
        assert_eq!(bad.fill(20.0), "rgb(255, 0, 0)");
    }

    /// A diverging scale's bounds: both authored win; neither authored takes the
    /// nice-widened extent when `nice`; otherwise the raw extent.
    #[test]
    fn a_diverging_scale_nice_widens_only_an_unbounded_extent() {
        let target = |nice: bool| -> ScaleTarget {
            scale_target(serde_json::json!({"palette": ["#ffffcc", "#41b6c4", "#0c2c84"], "nice": nice, "arm_mode": "asymmetric", "hinge": 0.0}))
        };
        assert_eq!(diverging_bounds(&target(true), Some((2.5, 17.0)), true), Some((0.0, 20.0)));
        assert_eq!(diverging_bounds(&target(false), Some((2.5, 17.0)), false), Some((2.5, 17.0)));
        let mut bounded = target(true);
        bounded.min = Some(1.0);
        bounded.max = Some(9.0);
        assert_eq!(diverging_bounds(&bounded, Some((2.5, 17.0)), true), Some((1.0, 9.0)));
        assert_eq!(diverging_bounds(&target(true), None, true), None);
    }

    fn sequential_target(nice: Option<bool>, min: Option<f64>, max: Option<f64>) -> ScaleTarget {
        let mut target = scale_target(serde_json::json!({"palette": ["#000000", "#ffffff"], "nice": nice, "arm_mode": "asymmetric"}));
        (target.min, target.max) = (min, max);
        target
    }

    /// Every gradient consumer widens an unbounded extent through `nice_domain`: 12-88 reads 0-100, and
    /// `nice: false` or any authored bound keeps the extent exactly.
    #[test]
    fn nice_domain_widens_only_an_unbounded_extent_to_round_ends() {
        assert_eq!(nice_domain(None, None, true, (12.0, 88.0)), (0.0, 100.0));
        assert_eq!(nice_domain(None, None, false, (12.0, 88.0)), (12.0, 88.0));
        assert_eq!(nice_domain(Some(5.0), None, true, (12.0, 88.0)), (12.0, 88.0));
        assert_eq!(nice_domain(None, Some(90.0), true, (12.0, 88.0)), (12.0, 88.0));
        assert_eq!(nice_domain(None, None, true, (7.0, 7.0)), (7.0, 7.0));
        let (lo, hi) = nice_domain(None, None, true, (f64::NAN, f64::NAN));
        assert!(lo.is_nan() && hi.is_nan(), "an empty extent stays empty");
    }

    /// An author's `nice` always wins; unset follows the legend: a drawn legend widens, none keeps the extent.
    #[test]
    fn a_sequential_channel_gradient_nices_by_author_else_by_legend() {
        let paint = |nice, legend, min, max| {
            let scale =
                ContinuousColor::gradient(&sequential_target(nice, min, max), Some((12.0, 88.0)), (12.0, 88.0), legend).unwrap();
            (scale.lo, scale.hi, scale.fill(12.0))
        };
        assert_eq!(paint(None, true, None, None), (0.0, 100.0, "rgb(31, 31, 31)".to_string()));
        assert_eq!(paint(None, false, None, None).0, 12.0);
        assert_eq!(paint(Some(true), false, None, None).0, 0.0);
        assert_eq!(paint(Some(false), true, None, None).0, 12.0);
        assert_eq!(paint(Some(true), true, Some(12.0), None).0, 12.0);
    }

    /// Breakpoints cut to the bounds keep one HCL-blended stop at a bound a
    /// dropped breakpoint crossed.
    #[test]
    fn breakpoints_cut_to_the_bounds_gain_a_blended_edge_stop() {
        let stop = |rgb| {
            let color = Color::opaque(rgb);
            Stop { vega: color, python: Some(color) }
        };
        let palette: Vec<Color> = [(255, 255, 204), (65, 182, 196), (12, 44, 132)].into_iter().map(Color::opaque).collect();
        let stops: Vec<Stop> = [(255, 255, 204), (65, 182, 196), (12, 44, 132)].into_iter().map(stop).collect();
        let (domain, colors) = breakpoints_truncated(stops, 10.0, (4.0, 14.0), (10.0, 10.0)).unwrap();
        assert_eq!(domain, [4.0, 10.0, 14.0]);
        assert_eq!(colors[1], Color::opaque((65, 182, 196)));
        assert_ne!(colors[0], palette[0], "the dropped first breakpoint blends into the edge");
        assert!(breakpoints_truncated(vec![stop((0, 0, 0))], 0.0, (0.0, 1.0), (1.0, 1.0)).is_err());
    }

    /// A blended stop keeps the alpha the engine's `interpolate_hcl` blends, printed to four places.
    #[test]
    fn a_blended_translucent_stop_keeps_its_alpha() {
        let stop = |text: &str| Stop { vega: d3rs::color::parse_color(text).unwrap_or(Color::UNDEFINED), python: python_color(text) };
        let mixed = blended(stop("#ff000080"), stop("#0000ff"), 0.5).unwrap().vega;
        assert!((mixed.a - 0.7510).abs() < 1e-9, "{}", mixed.a);
        let opaque = blended(stop("#ff0000"), stop("#0000ff"), 0.5).unwrap().vega;
        assert_eq!(opaque.a, 1.0);
        assert!(blended(stop("notacolor"), stop("red"), 0.5).is_err());
        assert!(python_color("hsl(0 80% 50% / 50%)").is_some_and(|c| c.a == 0.5));
    }

    /// A value past either end takes that end's color, never an extrapolated one (RJ 2026-12-17: clamp to the end color).
    #[test]
    fn a_value_past_the_domain_takes_the_end_color() {
        for scale in [ContinuousColor::blues(10.0, 20.0), gradient(serde_json::json!("blues"), serde_json::json!({"min": 10, "max": 20}))] {
            assert_eq!(scale.fill(500.0), scale.fill(20.0));
            assert_eq!(scale.fill(-500.0), scale.fill(10.0));
        }
        let stops = hexes(&["#000000", "#808080", "#ffffff"]);
        for scale in [ContinuousColor::table(&stops, (10.0, 20.0), None, "asymmetric").unwrap(), ContinuousColor::table(&stops, (10.0, 20.0), Some(15.0), "symmetric").unwrap(), ContinuousColor::baked(stops.clone(), 10.0, 20.0).unwrap()] {
            assert_eq!(scale.fill(500.0), scale.fill(20.0));
            assert_eq!(scale.fill(-500.0), scale.fill(10.0));
        }
    }

    fn hexes(stops: &[&str]) -> Vec<String> {
        stops.iter().map(|stop| stop.to_string()).collect()
    }

    fn interpolate_scale_color(value: f64, lo: f64, hi: f64, palette: &[String], hinge: Option<f64>, arm_mode: &str) -> Result<String, Diagnostic> {
        Ok(ContinuousColor::table(palette, (lo, hi), hinge, arm_mode)?.fill(value))
    }

    /// A table column's sequential scale over the `bookings_share` domain of the dundersign accounts table on the 11-stop amber ramp.
    #[test]
    fn a_sequential_table_scale_runs_its_stops_over_the_domain() {
        let stops = hexes(&["#f6edde", "#f0e3cb", "#ead8b8", "#e4cea7", "#ddc495", "#d6b985", "#cfaf75", "#c8a565", "#c09b56", "#b89146", "#b08837"]);
        let (lo, hi) = (0.03504673019051552, 0.08099688589572906);
        let at = |value: f64| interpolate_scale_color(value, lo, hi, &stops, None, "asymmetric").unwrap();
        assert_eq!((at(lo), at(hi), at(0.059968847781419754)), ("#f6edde".to_string(), "#b08837".to_string(), "#d3b57e".to_string()));
    }

    /// A diverging table scale over the `win_rate` domain, hinge 0.4: the asymmetric arms share the wider arm's unit, so the domain's low end
    /// stops short of the first stop; symmetric arms each run to their own extreme.
    #[test]
    fn a_diverging_table_scale_shares_or_splits_its_arm_unit() {
        let stops = hexes(&["#c07995", "#cb8fa6", "#d5a6b7", "#dfbebd", "#e0d8d1", "#deddd5", "#c4d1b9", "#a1c6a7", "#88b891", "#6eaa7b", "#539d64"]);
        let (lo, hi, hinge) = (0.3448275923728943, 0.6129032373428345, Some(0.4));
        let at = |value: f64, arms: &str| interpolate_scale_color(value, lo, hi, &stops, hinge, arms).unwrap();
        assert_eq!(at(0.4888888895511627, "asymmetric"), "#9fc5a5");
        assert_eq!((at(0.4, "asymmetric"), at(lo, "asymmetric"), at(hi, "asymmetric")), ("#deddd5".to_string(), "#e0d0cb".to_string(), "#539d64".to_string()));
        assert_eq!(at(lo, "symmetric"), "#c07995");
    }

    /// A degenerate domain paints the middle stop; a diverging palette needs an odd stop count of at least three; a stop that is not hex and a
    /// one-stop palette over a varying domain are refused naming themselves.
    #[test]
    fn a_table_scale_palette_that_cannot_be_interpolated_is_refused_by_name() {
        let three = hexes(&["#000000", "#808080", "#ffffff"]);
        assert_eq!(interpolate_scale_color(5.0, 5.0, 5.0, &three, None, "asymmetric").unwrap(), "#808080");
        let two = hexes(&["#000000", "#ffffff"]);
        let odd = interpolate_scale_color(0.5, 0.0, 1.0, &two, Some(0.5), "asymmetric").unwrap_err();
        assert!(odd.to_string().contains("odd number"), "{odd}");
        let named = interpolate_scale_color(0.5, 0.0, 1.0, &hexes(&["#000000", "red"]), None, "asymmetric").unwrap_err();
        assert!(named.to_string().contains("red"), "{named}");
        let single = interpolate_scale_color(0.5, 0.0, 1.0, &hexes(&["#808080"]), None, "asymmetric").unwrap_err();
        assert!(single.to_string().contains("two or more stops"), "{single}");
        let empty = interpolate_scale_color(0.5, 0.0, 1.0, &[], None, "asymmetric").unwrap_err();
        assert!(empty.to_string().contains("is empty"), "{empty}");
    }

    /// `hinge: auto` pivots at zero when the domain crosses it (touching it from below counts), at one on a percent column that crosses one, else
    /// at the midpoint; an authored number is the pivot, and a degenerate domain is sequential whatever was authored.
    #[test]
    fn the_hinge_decision_tree_runs_zero_then_percent_one_then_the_midpoint() {
        let auto = serde_json::json!("auto");
        assert_eq!(resolve_hinge(Some(&serde_json::json!(0.4)), -100.0, 100.0, None), Some(0.4));
        assert_eq!(resolve_hinge(Some(&auto), 5.0, 5.0, None), None);
        assert_eq!((resolve_hinge(Some(&auto), -5.0, 10.0, None), resolve_hinge(Some(&auto), -5.0, 0.0, None)), (Some(0.0), Some(0.0)));
        assert_eq!(resolve_hinge(Some(&auto), 0.5, 2.0, Some(".0%")), Some(1.0));
        assert_eq!(resolve_hinge(Some(&auto), 0.5, 2.0, Some("percent")), Some(1.25), "the raw name holds no `%`; only the resolved spec does");
        assert_eq!(resolve_hinge(Some(&auto), 2.0, 8.0, None), Some(5.0));
        assert_eq!(resolve_hinge(None, 2.0, 8.0, None), None);
    }

    /// The domain is the numbers' extent; no number reads `(0, 1)`; two authored bounds win outright and one replaces its side.
    #[test]
    fn a_scale_domain_is_the_extent_unless_authored() {
        assert_eq!(scale_domain([3.0, 9.0], None, None), (3.0, 9.0));
        assert_eq!(scale_domain([], None, None), (0.0, 1.0));
        assert_eq!(scale_domain([], Some(-1.0), Some(1.0)), (-1.0, 1.0));
        assert_eq!(scale_domain([3.0, 9.0], Some(-1.0), Some(1.0)), (-1.0, 1.0));
        assert_eq!(scale_domain([3.0, 9.0], Some(0.0), None), (0.0, 9.0));
    }
}
