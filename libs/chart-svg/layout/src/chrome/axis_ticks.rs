//! The tick marks of a value axis and the label an above-gridline tick carries: a threshold rule's
//! continued tick and the span it joins, the baseline over a rule, the ink a theme must supply. Moved from chart-renderer
//! (D-45); it imports them back.

use scene::{Node, Role};

use crate::chrome::axis_style::AxisTicks;
use crate::contract::rule;

/// A painted threshold rule, for the axis tick that marks its value: that tick is the rule continued
/// past the plot edge. `at` is the rule's own position along the axis; `tick_at` is where that axis's
/// tick snap puts the tick for the rule's value, which names the tick to redraw.
#[derive(Clone, Copy)]
pub struct ThresholdRule<'a> {
    pub at: f64,
    pub tick_at: f64,
    pub stroke: &'a str,
    pub width: f64,
}

/// The baseline y of an above-gridline value label at `tick` (the row [`tick_row`] snaps its rung to): a fixed gap over
/// the top edge of the rule it sits on, so a thicker threshold rule painted at the tick lifts its label by the
/// extra half-width instead of crowding it. Against a gridline of `grid_width` the baseline sits `baseline_shift("bottom")`
/// over the rule's center, where Vega's own bottom-baseline label would.
pub fn above_label_y(rules: &[ThresholdRule], tick: f64, grid_width: f64, font_size: f64) -> f64 {
    let (center, width) = rules.iter().find(|rule| (rule.tick_at - tick).abs() < 1e-6).map_or((tick, grid_width), |rule| (rule.at, rule.width));
    center - width / 2.0 + grid_width / 2.0 + measure::baseline_shift("bottom", font_size)
}

/// A gridline or tick ink the resolve stage always fills; its absence refuses
/// by name rather than painting a guessed color.
pub fn required_ink<'a>(ink: Option<&'a str>, family: &str, field: &str) -> Result<&'a str, String> {
    ink.ok_or_else(|| format!("{family}: {field} absent (theme required)"))
}

/// `(position, stroke, width)` of the tick snapped to `pos`: the rule it continues when `rules` paint one at its
/// value, else the themed `stroke`/`width` at `pos`.
pub fn tick_look<'a>(rules: &[ThresholdRule<'a>], pos: f64, stroke: &'a str, width: f64) -> (f64, &'a str, f64) {
    rules.iter().find(|rule| (rule.tick_at - pos).abs() < 1e-6).map_or((pos, stroke, width), |rule| (rule.at, rule.stroke, rule.width))
}

/// Whether a baseline rule spanning `(x1, x2)` reaches the value-axis `edge`: it ends less than a pixel short of it.
/// The one law for both halves of a continued tick: the rule stretches out to a reached edge ([`join_rule_to_edges`])
/// and only a reached edge's tick is the rule continued; a detached axis keeps ordinary ticks.
pub fn rule_reaches((x1, x2): (f64, f64), edge: f64) -> bool {
    edge > x1 - 1.0 && edge < x2 + 1.0
}

/// A baseline rule's extent `(x1, x2)` joined to every value-axis `edge` it [`rule_reaches`], so the rule and its
/// continued tick meet with no gap.
pub fn join_rule_to_edges(span: (f64, f64), edges: &[f64]) -> (f64, f64) {
    edges.iter().filter(|&&edge| rule_reaches(span, edge)).fold(span, |(lo, hi), &edge| (lo.min(edge), hi.max(edge)))
}

/// One horizontal tick mark per row in `rows`, `len` long, running outward from
/// the axis `edge_x` (rightward when `outward` is positive, leftward when
/// negative), stroked with `ticks`' own color and width unless `rules` paint a
/// threshold rule at its value. Vega draws a mark per rung on every axis whose
/// `ticks` is true (`vega-parser/src/parsers/axis.js`).
pub fn value_ticks(
    ticks: &AxisTicks,
    rows: impl IntoIterator<Item = f64>,
    edge_x: f64,
    outward: f64,
    len: f64,
    rules: &[ThresholdRule],
) -> Result<Vec<Node>, String> {
    let mut rows = rows.into_iter().peekable();
    if rows.peek().is_none() {
        return Ok(Vec::new());
    }
    let color = required_ink(ticks.color.as_deref(), "axis", "ticks.color")?;
    Ok(value_stubs((color, ticks.width.unwrap_or(1.0)), rows, edge_x, outward, len, rules))
}

/// [`value_ticks`] in a stroke already resolved: `(color, width)`.
pub fn value_stubs((color, width): (&str, f64), rows: impl IntoIterator<Item = f64>, edge_x: f64, outward: f64, len: f64, rules: &[ThresholdRule]) -> Vec<Node> {
    let (x1, x2) = if outward > 0.0 { (edge_x, edge_x + len) } else { (edge_x - len, edge_x) };
    rows.into_iter()
        .map(|row| {
            let (y, stroke, width) = tick_look(rules, row, color, width);
            rule(Role::Axis, (x1, y), (x2, y), stroke, width)
        })
        .collect()
}
