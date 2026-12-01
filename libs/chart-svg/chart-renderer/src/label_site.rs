//! `bind::value_labels::labels_site` fed from a payload's resolved chart: the anchor the value-label warnings of a chart the engine's
//! board draw refuses carry, as the engine's own draw anchors them from its bind. `resolved` names each mark's `labels` style as the
//! family's resolve baked it.

use ::bind::value_labels::{anchor_warnings, labels_site, LabelMarks, MarkLabels};
use diagnostic::Diagnostic;
use serde_json::Value;

use crate::Payload;

fn labels(mark: &Value, key: &str) -> MarkLabels {
    let labels = &mark[key]["labels"];
    MarkLabels { drawn: labels["visible"] == Value::Bool(true), field: labels["field"].as_str().map(str::to_string) }
}

/// The marks a chart (or layer) of `kind` paints its value labels on, `style` holding the mark styles; none for a family that has no
/// `style.marks.<mark>.labels` to name.
fn marks(kind: &str, style: &Value, own_keys: [&str; 3]) -> Option<LabelMarks> {
    let [bar, line, point] = own_keys;
    match kind {
        "bar" | "histogram" => Some(LabelMarks::Bar(labels(style, bar))),
        "line" => Some(LabelMarks::LineOrPoint { line: labels(style, line), point: labels(style, point) }),
        "area" => Some(LabelMarks::Line(labels(style, line))),
        "scatter" => Some(LabelMarks::Point(labels(style, point))),
        "point_map" | "bubble_map" => Some(LabelMarks::Named),
        _ => None,
    }
}

/// Anchors the value-label warnings `warnings` holds for the chart `payload` renders.
pub fn anchor(payload: &Payload, warnings: &mut Vec<Diagnostic>) -> Result<(), Diagnostic> {
    let resolved = &payload.resolved;
    let kind = resolved["chart_type"].as_str().unwrap_or_default();
    anchor_warnings(warnings, |chart, layer| {
        let found = match layer {
            None => marks(kind, &resolved["style"], ["mark", "line_mark", "point_mark"]).map(|marks| (marks, resolved["y"].as_str())),
            Some(n) => {
                let layer = &resolved["layers"][n];
                marks(layer["type"].as_str().unwrap_or_default(), layer, ["bar_mark", "line_mark", "point_mark"]).map(|marks| (marks, layer["y"].as_str()))
            }
        };
        Ok(found.map(|(marks, measure)| labels_site(chart, layer, &marks, measure)))
    })
}

/// The warnings only the bind or the fed laws decide, for a chart the engine's board draw refused: chart-renderer's own bind of the payload
/// run through the engine's laws, each with the `path` and `field` the engine's diagnostic carries in its sink params.
pub fn bound_warnings(payload: &Payload, warnings: &mut Vec<Diagnostic>) -> Result<(), Diagnostic> {
    use ::bind::owner::{speaker, Speaker::ChartRenderer};
    use diagnostic::codes;
    let family = payload.resolved["chart_type"].as_str().unwrap_or_default();
    if speaker(codes::WARN_ANNOTATION_NOTHING_DRAWN.id, family, true) == ChartRenderer {
        warnings.extend(annotation_gaps(payload)?);
    }
    let draw_areas = match family {
        "line" => false,
        "area" => true,
        _ => return Ok(()),
    };
    if speaker(codes::WARN_LINE_JOINS_MISSING_PERIODS.id, family, true) == ChartRenderer {
        warnings.extend(crate::families::line::bind::missing_periods(payload, draw_areas)?);
    }
    if speaker(codes::WARN_LEGEND_VALUES_UNRESOLVED.id, family, true) == ChartRenderer {
        warnings.extend(crate::families::line::bind::unresolved_legend_values(payload, draw_areas)?);
    }
    Ok(())
}

/// `WARN-ANNOTATION-NOTHING-DRAWN` for each annotation the payload's resolve found empty in some scope: the gaps the bind's `annotation::bake`
/// finds for a chart it binds, read from the payload that carries the annotations chart-renderer draws.
fn annotation_gaps(payload: &Payload) -> Result<Vec<Diagnostic>, Diagnostic> {
    #[derive(serde::Deserialize)]
    struct Gap {
        index: usize,
        reason: String,
    }
    let chart_id = payload.chart_id()?;
    let gaps: Vec<Gap> = match payload.resolved.get("annotation_gaps") {
        Some(gaps) => serde_json::from_value(gaps.clone()).map_err(|e| format!("annotation_gaps: payload.resolved: {e}"))?,
        None => Vec::new(),
    };
    Ok(gaps.into_iter().map(|gap| ::bind::annotation::nothing_drawn(chart_id, gap.index, gap.reason)).collect())
}
