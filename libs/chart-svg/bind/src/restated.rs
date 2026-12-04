//! WARN-RESTATED-INFERRED / -FORMAT for a chart's own axis keys, read off the axis ladders the
//! family bind already walks: each own leaf is judged by the same walk with its rung dropped, so
//! neither the ladders nor the chart are built again per key. A chart whose own tier authors no axis
//! slot costs nothing. The warnings ride `Plane.diagnostics` to `bound::Board.diagnostics`, which the
//! engine's report carries. WARN-AXIS-TITLE-ALREADY-HIDDEN is judged on the same walk.

use std::collections::BTreeSet;

use board_model::rule::Auto;
use diagnostic::{diag, restated_text, Diagnostic};
use model_core::Engine;

use crate::families::cartesian::Prelude;
use crate::style::axis::AxisLadder;
use crate::style::Tiers;

const SOURCE: &str = "what the renderer picks for this chart's data";

/// The own axis keys of a chart that the other tiers already answer. A chart whose own tier
/// authors no axis slot has none to restate and costs nothing.
pub fn axes(tiers: &Tiers<'_>, ladders: [&AxisLadder<'_>; 2], public_id: &str) -> Vec<Diagnostic> {
    if !tiers.own.sets_axis() {
        return Vec::new();
    }
    ladders
        .into_iter()
        .flat_map(AxisLadder::restated)
        .map(|r| {
            let path = format!("charts.{public_id}.style.{}.{}", r.slot, r.leaf);
            let value = restated_text(&r.value);
            if r.leaf == "labels.format" {
                diag::warn_restated_format(path, value, SOURCE)
            } else {
                diag::warn_restated_inferred(path, value, SOURCE)
            }
            .with_sink_param("why", "renderer picks it".into())
        })
        .collect()
}

/// Whether a title whose `title.visible` walks to `rule` is drawn: an `auto` one shows where the chart labels its axis.
fn shown(rule: Option<&Engine<bool, Auto>>, labeled: bool) -> bool {
    match rule {
        Some(Engine::Value(shown)) => *shown,
        Some(Engine::Rule(_)) | None => labeled,
    }
}

/// WARN-AXIS-TITLE-ALREADY-HIDDEN: the chart's own `title.visible: false` under `axis`, `axis_x` or
/// `axis_y`, or a blank `x_label`/`y_label`, aimed at axis titles the chart hides without it. `pinned`: the
/// chart's layers pin their own value axes, which restore a hidden y title unless a blank `y_label` keeps it off
/// ([`crate::layer_axis::own_axes`]), so neither key is judged on y.
pub fn hidden_titles(p: &Prelude<'_>, chart_type: &str, pinned: bool) -> Vec<Diagnostic> {
    const AXES: [&str; 2] = ["axis_x", "axis_y"];
    const LABELS: [&str; 2] = ["x_label", "y_label"];
    let ladders = [&p.x_ladder, &p.y_ladder];
    let labeled = [p.x_labeled, p.y_labeled];
    let warn = |field: String, value: &str, hidden: &[(usize, Option<&Engine<bool, Auto>>)]| {
        let path = format!("charts.{}.{field}", p.placed.public_id);
        let titles = match hidden {
            [(axis, _)] => format!("its {} title", AXES[*axis]),
            _ => "both axis titles".to_string(),
        };
        let names = hidden.iter().map(|(axis, _)| format!("`{}`", LABELS[*axis])).collect::<Vec<_>>().join(" or ");
        let reason = match hidden.iter().map(|(_, rule)| shown(*rule, true)).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>()[..] {
            [true] => format!(" (an axis title shows only when the chart sets a non-empty {names})"),
            [false] => " (its style hides it)".to_string(),
            _ => String::new(),
        };
        diag::warn_axis_title_already_hidden(path, value, chart_type, titles, reason)
    };
    let mut found = Vec::new();
    for slot in ["axis", "axis_x", "axis_y"] {
        let merged: Vec<_> = ladders.iter().enumerate().filter_map(|(axis, ladder)| ladder.title_hidden_by(slot).map(|rule| (axis, rule))).collect();
        let hidden: Vec<_> = merged.iter().map(|(axis, rule)| (*axis, rule.as_ref())).collect();
        if !hidden.is_empty() && hidden.iter().all(|(axis, rule)| !(pinned && *axis == 1) && !shown(*rule, labeled[*axis])) {
            found.push(warn(format!("style.{slot}.title.visible"), "false", &hidden));
        }
    }
    for (axis, label) in [&p.fields.x_label, &p.fields.y_label].into_iter().enumerate() {
        let rule = ladders[axis].title_visible();
        if label.as_deref() == Some("") && !(pinned && axis == 1) && !shown(rule, false) {
            found.push(warn(LABELS[axis].to_string(), "\"\"", &[(axis, rule)]));
        }
    }
    found
}
