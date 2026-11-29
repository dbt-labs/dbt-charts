//! The resolved payload's `pattern` block as [`layout::pattern`]'s plan: the payload contract, parsed once.

use bind::pattern::{Ground, ResolvedPattern};
use board_model::palette::PatternKind;
use ::layout::pattern::PatternPlan;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Scale {
    Category,
    Sequential,
    Diverging,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Grounds {
    Slots(Vec<String>),
    Named(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Block {
    field: String,
    scale: Scale,
    #[serde(default)]
    motifs: Vec<String>,
    #[serde(default)]
    ladder: Option<String>,
    #[serde(default)]
    ramp: Option<String>,
    #[serde(default)]
    steps: Option<usize>,
    #[serde(default)]
    color: Option<String>,
    ground: Grounds,
    #[serde(default)]
    inverse: bool,
    #[serde(default)]
    ink: Option<String>,
}

impl From<Block> for ResolvedPattern {
    fn from(block: Block) -> Self {
        Self {
            field: block.field,
            scale: match block.scale {
                Scale::Category => PatternKind::Categorical,
                Scale::Sequential => PatternKind::Sequential,
                Scale::Diverging => PatternKind::Diverging,
            },
            motifs: block.motifs,
            ladder: block.ladder,
            ramp: block.ramp,
            steps: block.steps,
            color: block.color,
            ground: match block.ground {
                Grounds::Slots(slots) => Ground::Slots(slots),
                Grounds::Named(name) => Ground::Named(name),
            },
            inverse: block.inverse,
            ink: block.ink,
        }
    }
}

/// The plan of a family's resolved payload: its optional `pattern` block. A chart without one
/// needs nothing else from the payload; a patterned one lies on its `canvas`, which resolve
/// composites chart over card over board, always opaque, so a transparent chart background
/// still has the color that really sits behind it.
pub fn plan(resolved: &serde_json::Value) -> Result<PatternPlan, String> {
    let chart_id = resolved["id"].as_str().ok_or("pattern: payload.resolved.id missing")?;
    let block: Option<Block> = resolved
        .get("pattern")
        .filter(|p| !p.is_null())
        .map(|p| serde_json::from_value(p.clone()))
        .transpose()
        .map_err(|e| format!("pattern block: {e}"))?;
    let Some(block) = block else {
        return Ok(PatternPlan::default());
    };
    let ground = resolved
        .get("canvas")
        .and_then(serde_json::Value::as_str)
        .ok_or("pattern: a patterned chart needs the `canvas` it is drawn on")?;
    PatternPlan::new(chart_id, Some(block.into()), ground)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resolved_payload_carries_the_pattern_block() {
        let none = plan(&serde_json::json!({"id": "c"})).unwrap();
        assert!(!none.is_active());
        let spec = serde_json::json!({"id": "c", "pattern": {"field": "s", "scale": "category", "motifs": ["hatch-45"], "color": "#2b4c7e", "ground": ["#fff", "#eee"], "inverse": false}, "canvas": "#fff"});
        let patterned = plan(&spec).unwrap();
        assert_eq!(patterned.spec().map(|spec| spec.field.as_str()), Some("s"));
        assert_eq!(patterned.spec().unwrap().ground, Ground::Slots(vec!["#fff".into(), "#eee".into()]));
        let err = plan(&serde_json::json!({"id": "c", "pattern": {"field": "s"}})).err().unwrap();
        assert!(err.starts_with("pattern block:"), "{err}");
    }

    #[test]
    fn a_patterned_chart_lies_on_its_composited_canvas_not_its_background() {
        let block = serde_json::json!({"field": "s", "scale": "category", "motifs": ["hatch-45"], "ground": "background"});
        let missing = plan(&serde_json::json!({"id": "c", "pattern": block, "background": "#fafafa"})).err().unwrap();
        assert!(missing.contains("`canvas`"), "{missing}");
        let patterned = plan(&serde_json::json!({"id": "c", "pattern": block, "background": "transparent", "canvas": "#f4efe6"})).unwrap();
        patterned.category(0, 0, 1, "#4c78a8").unwrap();
        assert!(patterned.finish(true).unwrap().is_some());
    }
}
