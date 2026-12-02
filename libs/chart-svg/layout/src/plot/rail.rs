//! The endpoint rail's labels: the pane's width, each label's layouts (one line, wrapped, name only, cut), the
//! cascade that spreads them clear of one another along the y scale, and the step the whole rail reads at. Line, area
//! and bar share this one law (`_endpoint_rail.py`, `features/endpoint_labels.py`).

use crate::contract::{more_series_attrs, MoreSeries};
use crate::plot::constants::{ENDPOINT_LABEL_MAX_WIDTH_FRACTION, ENDPOINT_LABEL_VALUE_MAX_WIDTH_FRACTION};
use crate::text::lines_label_node;
use diagnostic::codes;
use diagnostic::Diagnostic;
use scene::{Attrs, Node, Role};
use serde_json::json;
use std::collections::HashMap;


/// The two measurements the rail's laws take of a name: what production bakes at the painted weight, and the raw
/// advance sum its truncation reads. The engine's book and chart-renderer's measure alike.
pub trait RailFonts {
    /// `text` at the painted CSS weight (`get_weighted_font_measurer`).
    fn painted(&self, text: &str, family: &str, size: f64, css_weight: &str) -> Result<f64, String>;
    /// `text`'s raw advance sum, at the face's default instance.
    fn raw(&self, text: &str, family: &str, size: f64) -> Result<f64, String>;
}

impl RailFonts for measure::FontBook {
    fn painted(&self, text: &str, family: &str, size: f64, css_weight: &str) -> Result<f64, String> {
        crate::chrome::font::measure_at_css_weight(self, text, family, size, css_weight)
    }

    fn raw(&self, text: &str, family: &str, size: f64) -> Result<f64, String> {
        self.measure(text, family, size)
    }
}

impl RailFonts for measure::shaped::FontBook {
    fn painted(&self, text: &str, family: &str, size: f64, css_weight: &str) -> Result<f64, String> {
        self.painted_advance(text, measure::stand_in_family(family), size, measure::fonts::css_weight_axis(css_weight)?)
    }

    fn raw(&self, text: &str, family: &str, size: f64) -> Result<f64, String> {
        self.raw_advance(text, &measure::shaped::Font { family: measure::stand_in_family(family), size, weight: None, italic: false })
    }
}

/// Production's endpoint-rail label pane measurement, shared by the line
/// and bar rail arms: the widest series name plus the 4px edge gap
/// (`_endpoint_rail._LABEL_GAP_PX`), capped at a third of the chart width
/// (`ENDPOINT_LABEL_MAX_WIDTH_FRACTION`).
///
/// The names are measured at `font_weight` (`series_label.font_weight`, the
/// weight the labels paint at): `measure_label_pane_width` instances the font
/// at it (`_endpoint_rail.py:106`), so a bold name is not under-counted.
pub fn rail_pane_width(
    series: &[String],
    font_family: &str,
    font_size: f64,
    font_weight: &str,
    fonts: &impl RailFonts,
    chart_w: f64,
) -> Result<f64, String> {
    let widest = series.iter().try_fold(0.0_f64, |acc, s| {
        fonts.painted(s, font_family, font_size, font_weight).map(|w| acc.max(w))
    })?;
    Ok((widest + RAIL_LABEL_GAP).min(rail_cap(chart_w)))
}

/// The four layouts a rail can take, in the order it prefers them. One rail takes one step:
/// every label on it reads at the same step.
const STEP_ONE_LINE: usize = 0;
const STEP_WRAPPED: usize = 1;
const STEP_NAME_ONLY: usize = 2;
const STEP_CUT: usize = 3;

/// How one rail label can be laid out at each step, `None` where the label does not fit that
/// step in width. The cut step always exists.
#[derive(Clone, Debug, PartialEq)]
pub struct RailPlan {
    steps: [Option<Vec<String>>; 4],
    has_value: bool,
    step: usize,
    /// What the label reads uncut: `{value} {name}`, or the name alone.
    full: String,
}

impl RailPlan {
    /// This label's lines at `step`: a step it has no layout for reads as the closest earlier
    /// one it has, so a label that fits on one line stays on one line while its neighbors wrap.
    fn lines_at(&self, step: usize) -> Option<&Vec<String>> {
        match step {
            STEP_WRAPPED => self.steps[STEP_ONE_LINE].as_ref().or(self.steps[STEP_WRAPPED].as_ref()),
            STEP_CUT => self.steps[STEP_ONE_LINE].as_ref().or(self.steps[STEP_WRAPPED].as_ref()).or(self.steps[STEP_CUT].as_ref()),
            _ => self.steps[step].as_ref(),
        }
    }

    /// The lines this label paints.
    pub fn lines(&self) -> &[String] {
        self.lines_at(self.step).expect("a plan's step is one every label has a layout for")
    }

    /// The pixels this label stands taller than a one-line one.
    pub fn extra_px(&self, line_height: f64) -> f64 {
        (self.lines().len() - 1) as f64 * line_height
    }

    /// The full text of a label painted cut with an ellipsis, for its hover `<title>`.
    pub fn cut_full_text(&self) -> Option<&str> {
        self.is_cut().then_some(self.full.as_str())
    }

    /// Whether this label paints its name cut with an ellipsis.
    fn is_cut(&self) -> bool {
        self.step == STEP_CUT && self.steps[STEP_ONE_LINE].is_none() && self.steps[STEP_WRAPPED].is_none()
    }
}

/// The first step every label on the rail has a layout for.
fn first_viable_step(plans: &HashMap<String, RailPlan>) -> usize {
    (STEP_ONE_LINE..STEP_CUT).find(|&step| plans.values().all(|plan| plan.lines_at(step).is_some())).unwrap_or(STEP_CUT)
}

/// Every line the rail may paint: those of its first viable step and, because the rail may
/// move on when the stack has no room, of each later one. A rail that fits on one line never
/// moves, so it reserves just that.
pub fn rail_reserved_lines(plans: &HashMap<String, RailPlan>) -> Vec<String> {
    let first = first_viable_step(plans);
    let last = if first == STEP_ONE_LINE { STEP_ONE_LINE } else { STEP_CUT };
    (first..=last)
        .filter(|&step| plans.values().all(|plan| plan.lines_at(step).is_some()))
        .flat_map(|step| plans.values().flat_map(move |plan| plan.lines_at(step).expect("checked above").clone()))
        .collect()
}

/// One rail label as one text mark: a wrapped label's lines are `<tspan>`s that step a line
/// height down from the first (`attrs` place it), and a label cut with an ellipsis carries its
/// full text in a hover `<title>`.
pub fn rail_label_node(at: (f64, f64), attrs: Attrs, plan: &RailPlan, line_height: f64) -> Node {
    lines_label_node(Role::Label, at, attrs, plan.lines(), plan.cut_full_text(), 0.0, line_height)
}


/// The widest prefix of `words` (at least one when it fits) that fits `first` within the cap;
/// returns the grown line and how many words it took.
fn fill_line(first: String, words: &[&str], fits: &impl Fn(&str) -> Result<bool, String>) -> Result<(String, usize), String> {
    let (mut line, mut taken) = (first, 0);
    for word in words {
        let grown = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
        if !fits(&grown)? {
            break;
        }
        line = grown;
        taken += 1;
    }
    Ok((line, taken))
}

/// The one wrap law of a label that outgrows its cap: the name on one line, else wrapped at a
/// word boundary onto two, else (when `may_cut`) cut with an ellipsis at the end of line two, or
/// of line one when no word fits it. `None` when it fits neither and may not be cut.
pub fn two_line_label(
    name: &str,
    fits: &impl Fn(&str) -> Result<bool, String>,
    cut: &impl Fn(&str) -> Result<String, String>,
    may_cut: bool,
) -> Result<Option<Vec<String>>, String> {
    if fits(name)? {
        return Ok(Some(vec![name.to_string()]));
    }
    let words: Vec<&str> = name.split(' ').collect();
    let (first, taken) = fill_line(String::new(), &words, fits)?;
    if taken == 0 {
        return may_cut.then(|| cut(name).map(|cut| vec![cut])).transpose();
    }
    let rest = words[taken..].join(" ");
    if fits(&rest)? {
        return Ok(Some(vec![first, rest]));
    }
    if !may_cut {
        return Ok(None);
    }
    Ok(Some(vec![first, cut(&rest)?]))
}

/// The layouts one rail label can take. The value, when there is one, leads: `{value} {name}`
/// on one line within the value cap; else the name wraps at a word boundary onto a second
/// line; else the value is set aside and the name alone wraps within the rail cap; and a name
/// that fits none of these is cut with an ellipsis at the end of its second line.
pub fn plan_rail_label(
    value: Option<&str>,
    name: &str,
    chart_w: f64,
    font: (&str, f64, &str),
    fonts: &impl RailFonts,
) -> Result<RailPlan, String> {
    let (family, size, weight) = font;
    let measured = |text: &str| fonts.painted(text, family, size, weight);
    let truncated = |text: &str, cap: f64| crate::chrome::axis_labels::truncate_label_with(text, cap, |s| fonts.raw(s, family, size));
    let fits_rail = |text: &str| Ok(measured(text)? <= rail_cap(chart_w));
    let words: Vec<&str> = name.split(' ').collect();
    let name_alone = |may_cut: bool| {
        let cut = |text: &str| truncated(text, rail_cap(chart_w));
        two_line_label(name, &fits_rail, &cut, may_cut)
    };
    let Some(value) = value else {
        let whole = name_alone(false)?;
        let cut = name_alone(true)?.expect("a cut layout always exists");
        return Ok(RailPlan { steps: [whole.clone().filter(|l| l.len() == 1), whole.clone().filter(|l| l.len() == 2), whole, Some(cut)], has_value: false, step: STEP_ONE_LINE, full: name.to_string() });
    };
    let cap = rail_value_cap(chart_w);
    let fits_value = |text: &str| Ok(measured(text)? <= cap);
    let one_line = format!("{value} {name}");
    let one = fits_value(&one_line)?.then(|| vec![one_line]);
    let (first, taken) = fill_line(value.to_string(), &words, &fits_value)?;
    let rest = words[taken..].join(" ");
    let wrapped = (!rest.is_empty() && fits_value(&first)? && fits_value(&rest)?).then(|| vec![first.clone(), rest.clone()]);
    let cut = vec![first, truncated(&rest, cap)?];
    Ok(RailPlan { steps: [one, wrapped, name_alone(false)?, Some(cut)], has_value: true, step: STEP_ONE_LINE, full: format!("{value} {name}") })
}

/// A rail's labels, each with the layouts it can take. Each entry is `(key, value, name)`.
pub fn plan_rail_labels(
    entries: &[(String, Option<String>, String)],
    chart_w: f64,
    font: (&str, f64, &str),
    fonts: &impl RailFonts,
) -> Result<HashMap<String, RailPlan>, String> {
    entries
        .iter()
        .map(|(key, value, name)| Ok((key.clone(), plan_rail_label(value.as_deref(), name, chart_w, font, fonts)?)))
        .collect()
}

/// The warnings a rail's final layout earns: `WARN-RAIL-VALUE-DROPPED` naming the series whose
/// fit forced the values off, and `WARN-SERIES-LABEL-TRUNCATED` for each name cut with an
/// ellipsis.
pub fn warn_rail_plan(
    chart_id: &str,
    authored_field: &str,
    keys: &[String],
    name_of: impl Fn(&str) -> String,
    plans: &HashMap<String, RailPlan>,
    forcing: &[String],
) {
    let cut: Vec<String> = keys.iter().filter(|key| plans[*key].is_cut()).map(|key| name_of(key)).collect();
    warn_rail_labels_cut(chart_id, authored_field, &cut);
    let forcing_names: Vec<String> = forcing.iter().map(|key| name_of(key)).collect();
    warn_rail_values_dropped(chart_id, authored_field, &forcing_names);
}

/// `WARN-RAIL-VALUE-DROPPED`: the series whose rail label lost its value because neither one
/// line nor two fit the rail.
pub fn warn_rail_values_dropped(chart_id: &str, authored_field: &str, names: &[String]) {
    if names.is_empty() {
        return;
    }
    let many = names.len() != 1;
    let quoted: Vec<String> = names.iter().map(|n| diagnostic::py_repr(&json!(n))).collect();
    let labels = match quoted.split_at_checked(3) {
        Some((head, rest)) if !rest.is_empty() => format!("{} and {} more", head.join(", "), rest.len()),
        _ => quoted.join(", "),
    };
    diagnostic::warn(
        Diagnostic::new(
            &codes::WARN_RAIL_VALUE_DROPPED,
            [
                ("authored_field", json!(authored_field)),
                ("chart_id", json!(chart_id)),
                ("count", json!(names.len())),
                ("labels", json!(labels)),
                ("labels_noun", json!(if many { "labels" } else { "label" })),
                ("were", json!(if many { "were" } else { "was" })),
            ],
        )
        .with_sink_param("series_names", json!(names)),
    );
}

/// A rail label's number: the series' own final datum. Under a house SI axis
/// format it reads like a value label beside a mark (the format's own digits,
/// the narrative letter), not the axis's ladder digits. Otherwise it goes
/// through the y axis's tick-label law (`format_y_label`: ruler, then
/// `tick_label`, then `labels.format`, then the default) as the sole tick of
/// its axis, so an anchored affix such as a currency symbol always shows.
pub fn rail_value_text(value: f64, ax_y: &crate::chrome::axis_style::AxisStyle) -> Result<String, String> {
    if let Some(slot) = ax_y.labels.format.as_ref().filter(|slot| slot.is_house() && slot.spec.ends_with('s')) {
        let narrative = bind::formats::ResolvedFormat { notation: None, ..slot.clone() };
        return bind::value_labels::format_mark_label(Some(&narrative), value, true);
    }
    let trimmed = ax_y.labels.format.as_ref().and_then(bind::formats::ResolvedFormat::trimmed_house_percent);
    let format = trimmed.as_ref().or(ax_y.labels.format.as_ref());
    crate::chrome::axis_ladder::format_y_label(value, ax_y.ruler.as_ref(), ax_y.tick_label.as_ref(), format, 0, 1)
}

pub const RAIL_LABEL_GAP: f64 = 4.0;

/// The widest a label carrying a value may be, so the plot keeps its
/// width on a narrow card. Past it the label wraps, then loses its value.
fn rail_value_cap(chart_w: f64) -> f64 {
    chart_w * ENDPOINT_LABEL_VALUE_MAX_WIDTH_FRACTION
}

/// The widest a rail may grow: `endpoint_labels.max_width_fraction` of the chart.
fn rail_cap(chart_w: f64) -> f64 {
    chart_w * ENDPOINT_LABEL_MAX_WIDTH_FRACTION
}

/// `WARN-SERIES-LABEL-TRUNCATED` for the rail names cut with an ellipsis.
pub fn warn_rail_labels_cut(chart_id: &str, authored_field: &str, series: &[String]) {
    if series.is_empty() {
        return;
    }
    // Production lists the cut names in sorted order.
    let mut cut: Vec<&str> = series.iter().map(String::as_str).collect();
    cut.sort_unstable();
    let many = cut.len() != 1;
    let quoted: Vec<String> = cut.iter().map(|n| diagnostic::py_repr(&json!(n))).collect();
    let labels = match quoted.split_at_checked(3) {
        Some((head, rest)) if !rest.is_empty() => format!("{} and {} more", head.join(", "), rest.len()),
        _ => quoted.join(", "),
    };
    diagnostic::warn(
        Diagnostic::new(
            &codes::WARN_SERIES_LABEL_TRUNCATED,
            [
                ("authored_field", json!(authored_field)),
                ("chart_id", json!(chart_id)),
                ("count", json!(cut.len())),
                ("labels", json!(labels)),
                ("labels_noun", json!(if many { "labels" } else { "label" })),
                ("were", json!(if many { "were" } else { "was" })),
            ],
        )
        .with_sink_param("series_names", json!(cut)),
    );
}

/// Bidirectional greedy collision-avoidance over a set of rail anchors, in
/// data-space y units. Mirrors production's `_apply_label_cascade`
/// (`render/chart/features/endpoint_labels.py`): every anchor is
/// clamped into the caller's y-domain first — an anchor outside
/// `[y_domain_min, y_domain_max]` is off-domain, not a collision — then the
/// branch is chosen by comparing the anchor mean to the *domain* midpoint
/// (not the anchor span's own midpoint), and packed anchors are pushed no
/// closer than `min_gap` to the previously *placed* anchor. Returns the placed
/// labels and the names it dropped.
pub fn cascade_rail_anchors(
    anchors: &[(String, f64)],
    min_gap: f64,
    extra: &HashMap<String, f64>,
    y_domain_min: f64,
    y_domain_max: f64,
) -> (Vec<(String, f64)>, Vec<String>) {
    let clamped: Vec<(String, f64)> = anchors
        .iter()
        .map(|(name, v)| (name.clone(), v.clamp(y_domain_min, y_domain_max)))
        .collect();
    if clamped.len() <= 1 || min_gap <= 0.0 {
        return (clamped, Vec::new());
    }
    let domain_mid = (y_domain_min + y_domain_max) / 2.0;
    let mean = clamped.iter().map(|(_, v)| *v).sum::<f64>() / clamped.len() as f64;
    // Two neighbors stand `min_gap` apart plus half of what each is taller than one line.
    let gap = |a: &str, b: &str| min_gap + (extra[a] + extra[b]) / 2.0;

    // Anchors arrive in paint order: among equals the top-painted series takes the top label.
    let mut ascending = clamped.clone();
    ascending.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
    let mut descending = clamped.clone();
    descending.reverse();
    descending.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
    let down = pack_against_bound(descending, |anchor, prev, prev_name, name| anchor.min(prev - gap(prev_name, name)), |y| y < y_domain_min);
    let up = pack_against_bound(ascending, |anchor, prev, prev_name, name| anchor.max(prev + gap(prev_name, name)), |y| y > y_domain_max);
    // The side that keeps the most names nearest their marks; the emptier half of the domain breaks a tie.
    let cost = |(placed, dropped): &(Vec<(String, f64)>, Vec<String>)| {
        let moved: f64 = placed.iter().map(|(name, y)| (y - clamped.iter().find(|(n, _)| n == name).expect("a placed anchor").1).abs()).sum();
        (dropped.len(), moved)
    };
    let (down_cost, up_cost) = (cost(&down), cost(&up));
    let up_wins = up_cost.0 < down_cost.0 || (up_cost.0 == down_cost.0 && up_cost.1 < down_cost.1 - 1e-9);
    let down_wins = down_cost.0 < up_cost.0 || (up_cost.0 == down_cost.0 && down_cost.1 < up_cost.1 - 1e-9);
    if up_wins || (!down_wins && mean < domain_mid) { up } else { down }
}

/// `_pack_against_bound`: greedy-pack extremity-first `items` against a bound.
/// An item that would cross the bound evicts placed items off the top of the
/// stack, but only ones that were themselves pushed off their own anchor, so a
/// label with real room is never dropped for a neighbor's crowding.
fn pack_against_bound(
    items: Vec<(String, f64)>,
    push: impl Fn(f64, f64, &str, &str) -> f64,
    overflows: impl Fn(f64) -> bool,
) -> (Vec<(String, f64)>, Vec<String>) {
    let mut stack: Vec<(String, f64, f64)> = Vec::new(); // (name, forced_y, own_anchor)
    let mut dropped = Vec::new();
    for (name, anchor) in items {
        let forced = |stack: &[(String, f64, f64)]| {
            stack.last().map_or(anchor, |top| push(anchor, top.1, &top.0, &name))
        };
        let mut y = forced(&stack);
        while overflows(y) && stack.last().is_some_and(|top| top.1 != top.2) {
            dropped.push(stack.pop().expect("checked non-empty").0);
            y = forced(&stack);
        }
        if overflows(y) {
            dropped.push(name);
            continue;
        }
        stack.push((name, y, anchor));
    }
    (stack.into_iter().map(|(name, y, _)| (name, y)).collect(), dropped)
}

/// `_distribute_evenly`: the labels spread evenly across the domain in anchor
/// order, top first. Needs no slope.
fn spread_evenly(anchors: &[(String, f64)], y_domain_min: f64, y_domain_max: f64) -> Vec<(String, f64)> {
    let step = (y_domain_max - y_domain_min) / (anchors.len() - 1) as f64;
    let mut ordered: Vec<&(String, f64)> = anchors.iter().collect();
    ordered.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());
    let mut placed: Vec<(String, f64)> =
        ordered.iter().enumerate().map(|(i, (name, _))| (name.clone(), y_domain_min + i as f64 * step)).collect();
    placed.reverse();
    placed
}

/// Extra heights for labels that are all one line.
pub fn one_line_extras(anchors: &[(String, f64)]) -> HashMap<String, f64> {
    anchors.iter().map(|(name, _)| (name.clone(), 0.0)).collect()
}

/// How a rail's labels stack in a pane: the one reading of the pixel gap, the labels' extra
/// heights and the domain behind both `recascade_rail_anchors` and the cascade's room test.
enum RailRoom {
    /// The y scale has no slope, or there is no neighbor to clear.
    Unsloped,
    /// The gaps alone exceed the domain.
    Overflow,
    /// The cascade's placement and the labels it found no room for.
    Packed(Vec<(String, f64)>, Vec<String>),
}

fn rail_room(
    anchors: &[(String, f64)],
    pixel_gap: f64,
    extra_px: &HashMap<String, f64>,
    px_per_unit: Option<f64>,
    y_domain_min: f64,
    y_domain_max: f64,
) -> Result<RailRoom, String> {
    if let Some((name, _)) = anchors.iter().find(|(name, _)| !extra_px.contains_key(name)) {
        return Err(format!("rail label {name:?} has no layout plan"));
    }
    let Some(px_per_unit) = px_per_unit.filter(|_| y_domain_max > y_domain_min && anchors.len() > 1) else {
        return Ok(RailRoom::Unsloped);
    };
    let min_data_gap = pixel_gap / px_per_unit;
    let extra: HashMap<String, f64> = anchors.iter().map(|(name, _)| (name.clone(), extra_px[name] / px_per_unit)).collect();
    if (anchors.len() - 1) as f64 * min_data_gap + extra.values().sum::<f64>() > y_domain_max - y_domain_min {
        return Ok(RailRoom::Overflow);
    }
    let (placed, dropped) = cascade_rail_anchors(anchors, min_data_gap, &extra, y_domain_min, y_domain_max);
    Ok(RailRoom::Packed(placed, dropped))
}

/// The labels a rail with no room for all of them shows: those that fit from the top down, each at its series' own
/// end, and always the bottom series, closed by a "+N more" entry for the rest.
#[derive(Clone, Debug, PartialEq)]
pub struct RailFold {
    /// The series with no label, top first.
    pub hidden: Vec<String>,
    /// Where the "+N more" entry's line stands, in data space.
    pub at: f64,
}

impl RailFold {
    /// What the entry reads.
    pub fn text(&self) -> String {
        bind::legend::more_note(self.hidden.len())
    }
}

/// The room a folded rail's "+N more" entry may take below the plot: the value at the plot's bottom edge, and how many
/// pixels below that edge the entry's line may reach before it would clip at the card's edge or meet what is drawn there.
#[derive(Clone, Copy, Debug)]
pub struct Floor {
    pub value: f64,
    pub room_px: f64,
}

/// Where a rail's labels land: each at its position in data space, read at one layout step, and the fold when not
/// all of them have room.
#[derive(Debug)]
pub struct RailPlacement {
    pub placed: Vec<(String, f64)>,
    pub plans: HashMap<String, RailPlan>,
    /// The series whose fit forced the values off, for the warning.
    pub forcing: Vec<String>,
    pub fold: Option<RailFold>,
}

/// The labels kept when the rail cannot hold them all: walking down from the top, a label stays at its own end when
/// it clears the last one kept, and the bottom series always stays, taking the place of kept labels it would crowd.
/// The "+N more" entry takes no row: it stands a pitch below the bottom label, unless that would reach past `floor`'s
/// room, when it stands just inside the plot's bottom edge and the kept labels it would crowd fold too, the bottom
/// series' among them. `extra_px` is each label's height past one line; `high_on_top` says which end of the domain is
/// the plot's top.
#[allow(clippy::too_many_arguments)]
fn fold_rail(
    anchors: &[(String, f64)],
    pixel_gap: f64,
    line_height: f64,
    extra_px: &HashMap<String, f64>,
    px_per_unit: f64,
    (lo, hi): (f64, f64),
    high_on_top: bool,
    floor: Floor,
) -> (Vec<(String, f64)>, RailFold) {
    let mut order: Vec<(String, f64)> = anchors.iter().map(|(name, v)| (name.clone(), v.clamp(lo, hi))).collect();
    // A stable sort: among equals the top-painted series stays on top.
    order.sort_by(|a, b| if high_on_top { b.1.total_cmp(&a.1) } else { a.1.total_cmp(&b.1) });
    let clear = |a: &(String, f64), b: &(String, f64)| (a.1 - b.1).abs() * px_per_unit + 1e-9 >= pixel_gap + (extra_px[&a.0] + extra_px[&b.0]) / 2.0;
    let (bottom, rest) = order.split_last().expect("a fold has labels");
    let mut kept: Vec<&(String, f64)> = Vec::new();
    for label in rest {
        if kept.last().is_none_or(|last| clear(last, label)) {
            kept.push(label);
        }
    }
    while kept.last().is_some_and(|last| !clear(last, bottom)) {
        kept.pop();
    }
    kept.push(bottom);
    // Downward on the plot, in data units.
    let down = if high_on_top { -1.0 } else { 1.0 } / px_per_unit;
    let half_line = line_height / 2.0;
    let below_floor = |v: f64| (v - floor.value) / down;
    let mut at = bottom.1 + down * (extra_px[&bottom.0] / 2.0 + pixel_gap);
    if below_floor(at) + half_line > floor.room_px + 1e-9 {
        at = floor.value - down * half_line;
        let clears_entry = |label: &(String, f64)| (label.1 - at).abs() * px_per_unit + 1e-9 >= pixel_gap + extra_px[&label.0] / 2.0;
        while kept.last().is_some_and(|last| !clears_entry(last)) {
            kept.pop();
        }
    }
    let hidden = order.iter().filter(|(name, _)| !kept.iter().any(|(k, _)| k == name)).map(|(name, _)| name.clone()).collect();
    let placed = kept.into_iter().cloned().collect();
    (placed, RailFold { hidden, at })
}

/// `recascade_endpoint_labels` for a rail whose labels all have room: the cascade's placement `room`, or, on a y scale
/// with no slope, the labels spread evenly across the domain with the warning production records.
fn cascade_all(chart_id: &str, anchors: &[(String, f64)], pixel_gap: f64, room: RailRoom, (lo, hi): (f64, f64)) -> Vec<(String, f64)> {
    if anchors.len() <= 1 {
        return cascade_rail_anchors(anchors, 0.0, &one_line_extras(anchors), lo, hi).0;
    }
    match room {
        RailRoom::Packed(placed, _) => placed,
        // Tied anchors spread across a cascade domain with no span still tie, so no
        // slope is measurable from them either.
        RailRoom::Unsloped => {
            diagnostic::warn(
                Diagnostic::new(&codes::WARN_ENDPOINT_LABEL_RAIL_TIED, [("chart_id", json!(chart_id)), ("series_count", json!(anchors.len()))])
                    .with_sink_param("gap_px", json!(pixel_gap)),
            );
            spread_evenly(anchors, lo, hi)
        }
        RailRoom::Overflow => unreachable!("a rail whose gaps exceed its domain folds"),
    }
}

/// The warning a folded rail earns: `WARN-ENDPOINT-LABEL-GAP-OVERFLOW` when the labels need more room than the plot
/// has wherever they stand, `WARN-ENDPOINT-LABEL-RAIL-OVERFLOW` naming the hidden series when only their crowding
/// hides them.
fn warn_fold(chart_id: &str, anchors: &[(String, f64)], pixel_gap: f64, room: &RailRoom, fold: &RailFold) {
    let n = anchors.len();
    let warning = match room {
        RailRoom::Overflow => Diagnostic::new(
            &codes::WARN_ENDPOINT_LABEL_GAP_OVERFLOW,
            [("chart_id", json!(chart_id)), ("gap_px", json!(pixel_gap)), ("series_count", json!(n))],
        ),
        _ => Diagnostic::new(
            &codes::WARN_ENDPOINT_LABEL_RAIL_OVERFLOW,
            [
                ("chart_id", json!(chart_id)),
                ("dropped_count", json!(fold.hidden.len())),
                ("gap_px", json!(pixel_gap)),
                ("series_count", json!(n)),
            ],
        )
        .with_sink_param("dropped_series", json!(fold.hidden)),
    };
    diagnostic::warn(warning);
}

/// The rail's final label positions and the one layout step they read at: the first step every
/// label fits in width, moved on to the next that the stack has room for, as the cascade has
/// no room for two-line labels. Dropping values helps only if the shorter layout then fits;
/// else the rail keeps what the width allows. A rail with no step that holds every label folds
/// ([`RailFold`]) at the step that keeps the most labels, the earliest of equals.
/// `high_on_top` says which end of the y domain is the plot's top, and `floor` the room the fold's entry has below it.
#[allow(clippy::too_many_arguments)]
pub fn place_rail_labels(
    chart_id: &str,
    anchors: &[(String, f64)],
    plans: &HashMap<String, RailPlan>,
    pixel_gap: f64,
    line_height: f64,
    px_per_unit: Option<f64>,
    bounds: (f64, f64),
    high_on_top: bool,
    floor: Floor,
) -> Result<RailPlacement, String> {
    let mut plans = plans.clone();
    let extras_at = |plans: &HashMap<String, RailPlan>, step: usize| -> Option<HashMap<String, f64>> {
        plans
            .iter()
            .map(|(name, plan)| plan.lines_at(step).map(|lines| (name.clone(), (lines.len() - 1) as f64 * line_height)))
            .collect()
    };
    let room_at = |extra_px: &HashMap<String, f64>| rail_room(anchors, pixel_gap, extra_px, px_per_unit, bounds.0, bounds.1);
    let fits = |room: &RailRoom| match room {
        RailRoom::Unsloped => true,
        RailRoom::Overflow => false,
        RailRoom::Packed(_, lost) => lost.is_empty(),
    };
    let first = first_viable_step(&plans);
    // A rail that fits on one line reserved only that layout's width, so it never moves on.
    let last = if first == STEP_ONE_LINE { STEP_ONE_LINE } else { STEP_CUT };
    let mut steps = Vec::new();
    for step in first..=last {
        if let Some(extras) = extras_at(&plans, step) {
            let room = if anchors.len() > 1 { room_at(&extras)? } else { RailRoom::Unsloped };
            steps.push((step, extras, room));
        }
    }
    let whole = steps.iter().position(|(_, _, room)| fits(room));
    let folded = match (whole, px_per_unit) {
        // The step that keeps the most labels, the earliest of equals (`max_by_key` keeps the last of equals).
        (None, Some(per_unit)) => steps
            .iter()
            .map(|(_, extras, _)| fold_rail(anchors, pixel_gap, line_height, extras, per_unit, bounds, high_on_top, floor))
            .enumerate()
            .rev()
            .max_by_key(|(_, (kept, _))| kept.len()),
        _ => None,
    };
    let chosen_at = folded.as_ref().map_or(whole.unwrap_or(0), |(at, _)| *at);
    let chosen = steps[chosen_at].0;
    plans.values_mut().for_each(|plan| plan.step = chosen);
    let mut forcing = Vec::new();
    if chosen == STEP_NAME_ONLY {
        let width_forced = |plan: &RailPlan| plan.has_value && plan.lines_at(STEP_WRAPPED).is_none();
        forcing = anchors.iter().filter(|(name, _)| width_forced(&plans[name])).map(|(name, _)| name.clone()).collect();
        if forcing.is_empty() {
            let wrapped = |plan: &RailPlan| plan.has_value && plan.lines_at(STEP_WRAPPED).is_some_and(|lines| lines.len() > 1);
            forcing.extend(anchors.iter().find(|(name, _)| wrapped(&plans[name])).map(|(name, _)| name.clone()));
        }
    }
    let (placed, fold) = match folded {
        Some((at, (placed, fold))) => {
            warn_fold(chart_id, anchors, pixel_gap, &steps[at].2, &fold);
            (placed, Some(fold))
        }
        None => (cascade_all(chart_id, anchors, pixel_gap, steps.swap_remove(chosen_at).2, bounds), None),
    };
    Ok(RailPlacement { placed, plans, forcing, fold })
}

/// The "+N more" entry closing a folded rail, its line at `at` (its [`RailFold::at`] on the plot), in the rail's type
/// and `fill`, the muted ink of secondary text, carrying `hidden` for its hover; and its ink's `(top, bottom)`, for
/// what must clear it.
pub fn rail_more_label(face: &RailFace, fold: &RailFold, at: f64, fill: &str, hidden: &[MoreSeries], fonts: &impl RailFonts) -> Result<(Node, (f64, f64)), String> {
    let text = fold.text();
    let plan = RailPlan { steps: [Some(vec![text.clone()]), None, None, Some(vec![text.clone()])], has_value: false, step: STEP_ONE_LINE, full: text };
    let label = RailLabel { plan: &plan, series_key: None, fill, announces: None };
    let (node, first_y) = rail_label(face, &label, at, |attrs| more_series_attrs(attrs, hidden), fonts)?;
    Ok((node, (first_y - face.size, first_y + 0.3 * face.size)))
}

/// The data range the rail cascade clamps into: `_y_domain`, the authored domain when ascending, else the raw data
/// extent, never the niced rendered one (a descending pair would also make `f64::clamp` panic).
pub fn cascade_bounds(authored: Option<(f64, f64)>, data: (f64, f64)) -> (f64, f64) {
    match authored {
        Some((lo, hi)) if hi >= lo => (lo, hi),
        _ => data,
    }
}

/// The y axis's extent left of pane 0's plot (C3): Vega lays each axis out in whole pixels before the panes
/// negotiate widths, so the ink is ceiled, and a caption hanging left of the plot's origin (`caption_x1`, its ink's
/// left bound) widens it like any mark. The chart title keeps the raw `ink`: its group anchors at the view bounds'
/// own `x1`.
pub fn y_extent(ink: f64, caption_x1: Option<f64>) -> f64 {
    caption_x1.map_or(ink.ceil(), |x1| ink.ceil().max((-x1).ceil()))
}

/// A rail label's type: the series-label font at the card's width tier.
pub struct RailFace<'a> {
    pub family: &'a str,
    pub size: f64,
    pub weight: &'a str,
    pub style: &'a str,
}

/// What one rail label says and paints.
pub struct RailLabel<'a> {
    pub plan: &'a RailPlan,
    /// The `data-dbt-series` the label carries.
    pub series_key: Option<&'a str>,
    pub fill: &'a str,
    /// The color field and series name Vega's default description of the text mark pairs (`field: series`, never the
    /// truncated text); `None` announces nothing, as a wide fold's synthetic field does. An announcing label sits in the
    /// `concat_1_marks` group.
    pub announces: Option<(&'a str, &'a str)>,
}

/// One rail label at anchor `at` (the y of its series' value in the pane): the text mark, wrapped in its mark group
/// when it announces, and the y of its first line. A wrapped label's lines straddle the anchor, and Vega's middle
/// baseline shifts the text down. `button` finishes the text's attributes (a legend toggle's, a receded label's).
pub fn rail_label(face: &RailFace, label: &RailLabel, at: f64, button: impl FnOnce(Attrs) -> Attrs, fonts: &impl RailFonts) -> Result<(Node, f64), String> {
    let line_h = crate::text::line_height(face.size);
    let top = at - label.plan.extra_px(line_h) / 2.0;
    let first_y = top + measure::baseline_shift("middle", face.size);
    let attrs = Attrs::new()
        .set("text-anchor", "start")
        .vega("font-family", face.family)
        .num("font-size", face.size)
        .set("font-weight", face.weight)
        .set("font-style", face.style);
    let attrs = match label.series_key {
        Some(key) => attrs.set(crate::contract::SERIES_KEY, key),
        None => attrs,
    }
    .set("fill", label.fill);
    let attrs = match label.announces {
        Some((field, series)) => attrs.extend(crate::contract::series_label_attrs(field, series)?),
        None => attrs,
    };
    let mut widest = 0.0_f64;
    for line in label.plan.lines() {
        widest = widest.max(fonts.painted(line, face.family, face.size, face.weight)?);
    }
    let mut ink = crate::text_ink::text_ink(0.0, top, widest, face.size, "left", "middle");
    ink.y2 += (label.plan.lines().len() - 1) as f64 * line_h;
    let text = rail_label_node((0.0, first_y), button(attrs), label.plan, line_h).with_text_bounds(ink.into());
    let node = match label.announces {
        Some(_) => crate::contract::mark_group("text", "concat_1_marks", vec![text])?,
        None => text,
    };
    Ok((node, first_y))
}


#[cfg(test)]
mod pane0_tests {
    use super::{cascade_bounds, y_extent};

    /// A descending authored domain never stands in for the raw extent.
    #[test]
    fn the_cascade_range_is_the_authored_ascending_domain_or_the_data() {
        assert_eq!(cascade_bounds(Some((1000.0, 0.0)), (5.0, 90.0)), (5.0, 90.0));
        assert_eq!(cascade_bounds(Some((0.0, 1000.0)), (5.0, 90.0)), (0.0, 1000.0));
        assert_eq!(cascade_bounds(None, (5.0, 90.0)), (5.0, 90.0));
    }

    #[test]
    fn the_y_extent_is_whole_pixels_widened_by_a_hanging_caption() {
        assert_eq!(y_extent(29.2, None), 30.0);
        assert_eq!(y_extent(29.2, Some(-40.5)), 41.0);
        assert_eq!(y_extent(29.2, Some(-10.0)), 30.0);
    }
}

#[cfg(test)]
mod rail_cascade_tests {
    use super::{place_rail_labels, rail_reserved_lines, RailPlan, STEP_ONE_LINE};
    use std::collections::HashMap;

    type Steps<'a> = [Option<&'a [&'a str]>; 4];

    fn plan(steps: Steps) -> RailPlan {
        let owned = steps.map(|lines| lines.map(|l| l.iter().map(|s| s.to_string()).collect()));
        RailPlan { steps: owned, has_value: true, step: STEP_ONE_LINE, full: "50 a name".into() }
    }

    /// Series `a` and `b`, 5 data units apart on a 1px/unit scale, line height 13, gap 8.
    fn place(a: Steps, bounds: (f64, f64)) -> (HashMap<String, RailPlan>, Vec<String>) {
        let b: Steps = [Some(&["60 b"]), Some(&["60 b"]), Some(&["b"]), Some(&["60 b"])];
        let plans = HashMap::from([("a".to_string(), plan(a)), ("b".to_string(), plan(b))]);
        let anchors = vec![("a".to_string(), 50.0), ("b".to_string(), 55.0)];
        let placement = place_rail_labels("c1", &anchors, &plans, 8.0, 13.0, Some(1.0), bounds, true, super::Floor { value: f64::NEG_INFINITY, room_px: f64::INFINITY }).unwrap();
        (placement.plans, placement.forcing)
    }

    fn lines(plans: &HashMap<String, RailPlan>, key: &str) -> Vec<String> {
        plans[key].lines().to_vec()
    }

    const FITS_ONE: Steps = [Some(&["50 a"]), Some(&["50 a"]), Some(&["a"]), Some(&["50 a"])];
    const FITS_WRAPPED: Steps = [None, Some(&["50", "a name"]), Some(&["a", "name"]), Some(&["50", "a name"])];
    const NAME_FITS_ONE_LINE: Steps = [None, Some(&["50", "a name"]), Some(&["a"]), Some(&["50", "a name"])];
    const FITS_NAME_ONLY: Steps = [None, None, Some(&["a", "name"]), Some(&["50", "a n\u{2026}"])];
    const FITS_CUT_ONLY: Steps = [None, None, None, Some(&["50", "a n\u{2026}"])];

    #[test]
    fn step_one_a_rail_that_fits_on_one_line_keeps_every_value() {
        let (plans, forcing) = place(FITS_ONE, (0.0, 200.0));
        assert_eq!((lines(&plans, "a"), lines(&plans, "b")), (vec!["50 a".into()], vec!["60 b".into()]));
        assert!(forcing.is_empty());
    }

    #[test]
    fn step_two_wrapped_values_stay_while_the_stack_has_room_and_neighbors_keep_one_line() {
        let (plans, forcing) = place(FITS_WRAPPED, (0.0, 200.0));
        assert_eq!((lines(&plans, "a"), lines(&plans, "b")), (vec!["50".into(), "a name".into()], vec!["60 b".into()]));
        assert!(forcing.is_empty());
    }

    #[test]
    fn step_three_by_vertical_room_every_label_drops_its_value_and_the_wrapped_one_is_named() {
        // 14px fits two one-line labels (8px apart) but not the taller pair (14.5px apart).
        let (plans, forcing) = place(NAME_FITS_ONE_LINE, (0.0, 14.0));
        assert_eq!(forcing, vec!["a".to_string()]);
        assert_eq!((lines(&plans, "a"), lines(&plans, "b")), (vec!["a".into()], vec!["b".into()]));
    }

    #[test]
    fn step_three_by_width_drops_every_value_and_names_the_label_that_forced_it() {
        let (plans, forcing) = place(FITS_NAME_ONLY, (0.0, 200.0));
        assert_eq!(forcing, vec!["a".to_string()]);
        assert_eq!((lines(&plans, "a"), lines(&plans, "b")), (vec!["a".into(), "name".into()], vec!["b".into()]));
        assert!(!plans["a"].is_cut());
    }

    #[test]
    fn step_four_when_dropping_values_would_still_cut_the_values_stay_and_line_two_is_cut() {
        let (plans, forcing) = place(FITS_CUT_ONLY, (0.0, 200.0));
        assert!(forcing.is_empty(), "no value drop when it would not prevent the cut");
        assert_eq!((lines(&plans, "a"), lines(&plans, "b")), (vec!["50".into(), "a n\u{2026}".into()], vec!["60 b".into()]));
        assert!(plans["a"].is_cut() && !plans["b"].is_cut());
    }

    #[test]
    fn a_rail_too_cramped_for_the_name_only_layout_keeps_its_values() {
        // Two-line names stand 14.5px apart; 5px of room fits nothing, so the width answer stands.
        let (plans, forcing) = place(FITS_WRAPPED, (0.0, 5.0));
        assert!(forcing.is_empty());
        assert_eq!(lines(&plans, "a"), vec!["50".to_string(), "a name".to_string()]);
    }

    #[test]
    fn a_late_move_paints_only_lines_the_pane_reserved() {
        let plans = HashMap::from([("a".to_string(), plan(NAME_FITS_ONE_LINE))]);
        let reserved = rail_reserved_lines(&plans);
        let (placed, _) = place(NAME_FITS_ONE_LINE, (0.0, 14.0));
        assert!(lines(&placed, "a").iter().all(|line| reserved.contains(line)), "{reserved:?}");
    }

    #[test]
    fn a_rail_that_fits_on_one_line_reserves_nothing_more() {
        let plans = HashMap::from([("a".to_string(), plan(FITS_ONE))]);
        assert_eq!(rail_reserved_lines(&plans), vec!["50 a".to_string()]);
    }
}

#[cfg(test)]
mod fold_tests {
    use super::{place_rail_labels, Floor, RailPlan, RailPlacement, STEP_ONE_LINE};
    use diagnostic::collect;
    use serde_json::json;
    use std::collections::HashMap;

    fn one_line(names: &[(String, f64)]) -> HashMap<String, RailPlan> {
        names
            .iter()
            .map(|(name, _)| (name.clone(), RailPlan { steps: [Some(vec![name.clone()]), None, None, Some(vec![name.clone()])], has_value: false, step: STEP_ONE_LINE, full: name.clone() }))
            .collect()
    }

    /// One-line labels on a 1px-per-unit scale, 20px apart at least, with all the room below the plot they want.
    fn place(anchors: &[(String, f64)], bounds: (f64, f64), high_on_top: bool) -> (RailPlacement, Vec<diagnostic::Diagnostic>) {
        place_over(anchors, bounds, high_on_top, Floor { value: f64::NEG_INFINITY, room_px: f64::INFINITY })
    }

    fn place_over(anchors: &[(String, f64)], bounds: (f64, f64), high_on_top: bool, floor: Floor) -> (RailPlacement, Vec<diagnostic::Diagnostic>) {
        collect(|| place_rail_labels("c1", anchors, &one_line(anchors), 20.0, 13.0, Some(1.0), bounds, high_on_top, floor).unwrap())
    }

    fn named(values: &[f64]) -> Vec<(String, f64)> {
        values.iter().enumerate().map(|(i, v)| (format!("s{i}"), *v)).collect()
    }

    /// Twelve series ending between 104 and 14 in a plot of 160 px, too short for twelve labels 20 px apart: the top-down walk keeps each label at its own end
    /// only when it clears the last kept one, and the bottom series stays.
    #[test]
    fn a_rail_with_no_room_for_every_label_keeps_what_fits_from_the_top_and_the_bottom_series() {
        let anchors = named(&[104.0, 86.0, 82.0, 79.0, 76.0, 71.0, 52.0, 50.0, 47.0, 31.0, 29.0, 14.0]);
        let (placement, warnings) = place(&anchors, (0.0, 160.0), true);
        let kept: Vec<(&str, f64)> = placement.placed.iter().map(|(n, v)| (n.as_str(), *v)).collect();
        // 31 would crowd the bottom series (14), so the bottom series takes its place.
        assert_eq!(kept, vec![("s0", 104.0), ("s2", 82.0), ("s6", 52.0), ("s11", 14.0)]);
        let fold = placement.fold.expect("a folded rail");
        assert_eq!(fold.hidden, ["s1", "s3", "s4", "s5", "s7", "s8", "s9", "s10"]);
        // A pitch below the bottom series (14), under the plot's floor.
        assert_eq!((fold.at, fold.text().as_str()), (-6.0, "+8 more"));
        for pair in placement.placed.windows(2) {
            assert!((pair[0].1 - pair[1].1).abs() >= 20.0, "{pair:?} overprint");
        }
        let [warning] = warnings.as_slice() else { panic!("{warnings:?}") };
        assert_eq!(warning.code, "WARN-ENDPOINT-LABEL-GAP-OVERFLOW");
    }

    /// The bottom series takes the place of a kept label it would crowd.
    #[test]
    fn the_bottom_series_replaces_the_kept_label_it_would_crowd() {
        let anchors = named(&[100.0, 60.0, 55.0, 50.0, 45.0]);
        let (placement, _) = place(&anchors, (40.0, 110.0), true);
        let kept: Vec<&str> = placement.placed.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(kept, ["s0", "s4"]);
        assert_eq!(placement.fold.unwrap().hidden, ["s1", "s2", "s3"]);
    }

    /// On a descending domain the plot's top is the low end: the walk starts there and the high end is the bottom.
    #[test]
    fn a_descending_domain_walks_down_from_its_low_end() {
        let anchors = named(&[1.0, 2.0, 3.0, 40.0]);
        let (placement, _) = place(&anchors, (0.0, 50.0), false);
        let kept: Vec<&str> = placement.placed.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(kept, ["s0", "s3"]);
        // Below the bottom series (40), downward on a descending domain is up the values.
        assert_eq!(placement.fold.unwrap().at, 60.0);
    }

    #[test]
    fn a_rail_whose_labels_all_have_room_keeps_every_label_and_has_no_fold() {
        let anchors = named(&[104.0, 86.0, 52.0, 31.0, 14.0]);
        let (placement, warnings) = place(&anchors, (0.0, 160.0), true);
        assert_eq!(placement.placed.len(), 5);
        assert!(placement.fold.is_none() && warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn a_rail_cramped_everywhere_folds_and_reports_the_gap() {
        let anchors = named(&[50.0, 40.0, 30.0, 20.0, 10.0]);
        let (placement, warnings) = place(&anchors, (0.0, 60.0), true);
        assert_eq!(placement.placed.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["s0", "s2", "s4"]);
        let [warning] = warnings.as_slice() else { panic!("{warnings:?}") };
        assert_eq!(warning.code, "WARN-ENDPOINT-LABEL-GAP-OVERFLOW");
    }

    /// Each label wraps value-first onto two lines or reads its name alone on one: wrapped, the labels stand a full
    /// extra line apart and fewer fit, so the fold reads at the name-only step, the one that keeps the most, and names
    /// the label whose wrap forced the values off.
    #[test]
    fn a_folded_rail_reads_at_the_step_that_keeps_the_most_labels() {
        let anchors = named(&[100.0, 90.0, 80.0, 50.0, 40.0, 20.0]);
        let plans: HashMap<String, RailPlan> = anchors
            .iter()
            .map(|(name, _)| {
                let wrapped = vec!["50".to_string(), name.clone()];
                (name.clone(), RailPlan { steps: [None, Some(wrapped.clone()), Some(vec![name.clone()]), Some(wrapped)], has_value: true, step: STEP_ONE_LINE, full: name.clone() })
            })
            .collect();
        let (placement, _) = collect(|| place_rail_labels("c1", &anchors, &plans, 20.0, 13.0, Some(1.0), (20.0, 100.0), true, Floor { value: f64::NEG_INFINITY, room_px: f64::INFINITY }).unwrap());
        let kept: Vec<&str> = placement.placed.iter().map(|(n, _)| n.as_str()).collect();
        // Wrapped, a 33 px pitch keeps two (s0, s5); on one line a 20 px pitch keeps four.
        assert_eq!(kept, ["s0", "s2", "s3", "s5"]);
        assert!(placement.plans.values().all(|plan| plan.lines().len() == 1), "{:?}", placement.plans);
        assert_eq!(placement.forcing, ["s0"]);
        assert_eq!(placement.fold.unwrap().hidden, ["s1", "s4"]);
    }

    /// The entry stands a pitch below the last line of the bottom label, which a wrapped label pushes down half a line.
    #[test]
    fn the_plus_n_more_entry_sits_a_pitch_below_the_bottom_labels_last_line() {
        let anchors = named(&[100.0, 95.0, 40.0]);
        let unlimited = Floor { value: 0.0, room_px: f64::INFINITY };
        let extras = |bottom: f64| HashMap::from([("s0".to_string(), 0.0), ("s1".to_string(), 0.0), ("s2".to_string(), bottom)]);
        assert_eq!(super::fold_rail(&anchors, 20.0, 13.0, &extras(0.0), 1.0, (0.0, 160.0), true, unlimited).1.at, 20.0);
        assert_eq!(super::fold_rail(&anchors, 20.0, 13.0, &extras(13.0), 1.0, (0.0, 160.0), true, unlimited).1.at, 13.5);
    }

    /// With no room below the plot (no x axis, a tight card), the entry stands just inside the plot's bottom edge, and a
    /// kept label it would crowd folds too, the bottom series' among them.
    #[test]
    fn with_no_room_below_the_plot_the_entry_moves_inside_it_and_folds_a_label_it_crowds() {
        let anchors = named(&[104.0, 86.0, 82.0, 79.0, 76.0, 71.0, 52.0, 50.0, 47.0, 31.0, 29.0, 14.0]);
        let (placement, _) = place_over(&anchors, (0.0, 160.0), true, Floor { value: 0.0, room_px: 0.0 });
        let kept: Vec<&str> = placement.placed.iter().map(|(n, _)| n.as_str()).collect();
        // The entry's line stands half a line above the floor, 7.5 px under the bottom series (14), which folds.
        assert_eq!(kept, ["s0", "s2", "s6"]);
        let fold = placement.fold.unwrap();
        assert_eq!((fold.at, fold.text().as_str()), (6.5, "+9 more"));
        // A pitch of room is enough to stay below.
        let (roomy, _) = place_over(&anchors, (0.0, 160.0), true, Floor { value: 0.0, room_px: 12.5 });
        assert_eq!((roomy.placed.len(), roomy.fold.unwrap().at), (4, -6.0));
    }

    #[test]
    fn a_rail_on_a_scale_with_no_slope_spreads_evenly_and_reports_it() {
        let anchors = vec![("a".to_string(), 5.0), ("b".to_string(), 5.0), ("c".to_string(), 5.0)];
        let (placement, warnings) = collect(|| place_rail_labels("c1", &anchors, &one_line(&anchors), 18.2, 13.0, None, (0.0, 10.0), true, Floor { value: f64::NEG_INFINITY, room_px: f64::INFINITY }).unwrap());
        assert_eq!(placement.placed, vec![("c".into(), 10.0), ("b".into(), 5.0), ("a".into(), 0.0)]);
        assert!(placement.fold.is_none());
        let [tied] = warnings.as_slice() else { panic!("{warnings:?}") };
        assert_eq!(tied.code, "WARN-ENDPOINT-LABEL-RAIL-TIED");
        assert_eq!(serde_json::to_value(&tied.params).unwrap(), json!({"chart_id": "c1", "series_count": 3, "gap_px": 18.2}));
    }
}

#[cfg(test)]
mod rail_weight_tests {
    use super::rail_pane_width;
    use measure::FontBook;

    fn fonts() -> FontBook {
        FontBook::load_dir(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../src/dbt_charts/core/render/fonts"
        ))
        .expect("shipped fonts load")
    }

    fn pane(weight: &str) -> f64 {
        let names = ["Northeast Territory Revenue".to_string()];
        rail_pane_width(&names, "'Inter Variable', Inter", 14.0, weight, &fonts(), 2000.0).unwrap()
    }

    #[test]
    fn the_rail_widens_with_the_weight_the_labels_paint_at() {
        let (regular, bold) = (pane("400"), pane("700"));
        assert!(bold - regular > 2.0, "{regular} vs {bold}");
    }

    #[test]
    fn an_unparseable_series_label_weight_leaves_the_rail_at_the_regular_width() {
        assert_eq!(pane("semibold"), pane("400"));
    }
}

#[cfg(test)]
mod lines_label_tests {
    use super::*;

    /// The rail's wrapped label keeps its anchor and a line-height step at `x = 0`: the bar
    /// category axis shares the builder but places its own first baseline.
    #[test]
    fn a_two_line_rail_label_steps_a_line_height_from_the_given_baseline() {
        let lines = ["105 Region 03".to_string(), "Growth Segment".to_string()];
        let node = lines_label_node(Role::Label, (0.0, 10.0), Attrs::new(), &lines, None, 0.0, 15.4);
        let svg = print::print(&[node]);
        assert_eq!(
            svg,
            "<text x=\"0\" y=\"10\"><tspan>105 Region 03</tspan><tspan x=\"0\" dy=\"15.4\">Growth Segment</tspan></text>"
        );
    }
}

/// The plot-relative x where pane 0's ink ends in the rail concat, the union Vega's `gridLayout` reads: the
/// plot's mark reach (`pane_w + right_reach`, floored by a strip's stub column), the chart title's capped ink
/// (anchored at the pane's `viewBounds.x1`, so it ends at `title_ink - y_extent_ink`), and the last x label's
/// overhang past the pane (`pane_w + label_overhang`).
pub fn pane0_right(pane_w: f64, right_reach: f64, stub_x2: f64, title_x2: Option<f64>, label_overhang: f64) -> f64 {
    let ink = (pane_w + right_reach).max(stub_x2);
    title_x2.map_or(ink, |title| ink.max(title)).max(pane_w + label_overhang)
}

/// What the rail concat is laid out from, in canvas pixels.
#[derive(Debug, Clone, Copy)]
pub struct RailConcatSpec {
    /// The width the concat shrinks pane 0 to fit: production's `payload.width`.
    pub target_w: f64,
    /// Pane 0's width before the correction, which the probe measures it at.
    pub uncorrected_w: f64,
    /// The card's left padding plus the y axis's extent: where pane 0's plot starts.
    pub left: f64,
    pub pad_right: f64,
    /// The rail pane's own width.
    pub pane_w: f64,
    /// The concat's `spacing` between the panes (`endpoint_labels.label_offset`).
    pub spacing: f64,
    /// The root strokeDash legend's box width, when one sits after the rail.
    pub dash_legend_w: Option<f64>,
}

/// The rail concat's grid after `_correct_concat_overshoot`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RailConcat {
    /// Pane 0's corrected plot width, as far as a cap leaves it.
    pub plot_w: f64,
    /// Pane 0's corrected plot width before any cap.
    pub natural_plot_w: f64,
    /// The rail pane's offset from the plot's left edge: its own ceil of pane 0's ink, `spacing` added raw.
    pub rail_x_rel: f64,
    /// The canvas Vega draws, which is not necessarily `target_w`.
    pub canvas_w: f64,
}

/// Why the concat has no layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RailConcatError<E> {
    /// The pane's own ink could not be measured.
    Pane(E),
    /// The correction left pane 0 no width (`plot_w`); `canvas_w` is what the uncorrected concat drew.
    Overshoot { plot_w: f64, canvas_w: f64 },
}

/// `ERR-CONCAT-OVERSHOOT-NONPOSITIVE`: the rail concat's correction leaves pane 0 no width, `canvas_w` px laid out
/// for a `target_w` card.
pub fn overshoot_error(plot_w: f64, canvas_w: f64, target_w: f64) -> Diagnostic {
    Diagnostic::new(
        &codes::ERR_CONCAT_OVERSHOOT_NONPOSITIVE,
        [
            ("new_w", json!(plot_w)),
            ("orig_w", json!(target_w)),
            ("overshoot", json!(canvas_w - target_w)),
            ("target_width", json!(target_w)),
        ],
    )
}

/// Production's probe-shrink concat (`_wrap_hconcat_label_pane` + `_correct_concat_overshoot`) in closed form.
/// `pane_x2(w)` is pane 0's right bound at width `w` ([`pane0_right`]). Vega's `gridLayout` CEILS pane 0's own
/// bound and adds `spacing` raw (never one rounded sum); the canvas CEILs the whole row once. The correction
/// shrinks pane 0 by what the concat overshoots the target, then re-runs the same layout on it, so the canvas
/// moves by exactly what that ceil'd bound moved.
pub fn rail_concat<E>(spec: &RailConcatSpec, pane_x2: impl FnMut(f64) -> Result<f64, E>) -> Result<RailConcat, RailConcatError<E>> {
    rail_concat_capped(spec, pane_x2, |width| Ok(width))
}

/// [`rail_concat`] where `capped` is the plot width a `max_thickness` cap leaves of pane 0's natural width: the rail stands past that
/// narrower pane, while the canvas is the natural pane's.
pub fn rail_concat_capped<E>(spec: &RailConcatSpec, mut pane_x2: impl FnMut(f64) -> Result<f64, E>, capped: impl Fn(f64) -> Result<f64, E>) -> Result<RailConcat, RailConcatError<E>> {
    let content_end = |rail_x_rel: f64| match spec.dash_legend_w {
        Some(legend_w) => (rail_x_rel + spec.pane_w).ceil() + crate::plot::legend::OFFSET + legend_w,
        None => rail_x_rel + spec.pane_w,
    };
    let uncorrected_x2 = pane_x2(spec.uncorrected_w).map_err(RailConcatError::Pane)?;
    let canvas_w_uncorrected = (spec.left + content_end(uncorrected_x2.ceil() + spec.spacing) + spec.pad_right).ceil();
    let plot_w = if spec.target_w > 0.0 { 2.0 * spec.target_w - canvas_w_uncorrected } else { spec.uncorrected_w };
    if spec.target_w > 0.0 && plot_w <= 0.0 {
        return Err(RailConcatError::Overshoot { plot_w, canvas_w: canvas_w_uncorrected });
    }
    let corrected_x2 = pane_x2(plot_w).map_err(RailConcatError::Pane)?;
    let natural_plot_w = plot_w;
    let plot_w = capped(plot_w).map_err(RailConcatError::Pane)?;
    let rail_x_rel = pane_x2(plot_w).map_err(RailConcatError::Pane)?.ceil() + spec.spacing;
    let canvas_w = if spec.dash_legend_w.is_some() {
        (spec.left + content_end(rail_x_rel) + spec.pad_right).ceil()
    } else {
        canvas_w_uncorrected + corrected_x2.ceil() - uncorrected_x2.ceil()
    };
    Ok(RailConcat { plot_w, natural_plot_w, rail_x_rel, canvas_w })
}
