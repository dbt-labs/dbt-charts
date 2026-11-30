//! `WARN-TITLE-UNIT-MISMATCH` for the legacy draw: the painted SVG's quantitative axes' tick
//! labels, handed to `layout::axis_unit::mismatches`, the one copy of the law.

use layout::axis_unit::mismatches;
use serde_json::Value;

/// The tick labels of each of the chart's quantitative axes, read off its painted SVG.
fn axis_labels(svg: &str) -> Result<Vec<Vec<String>>, String> {
    let doc = roxmltree::Document::parse(svg).map_err(|e| format!("chart svg does not parse: {e}"))?;
    let has_class = |node: roxmltree::Node, class: &str| {
        node.attribute("class").is_some_and(|c| c.split_whitespace().any(|c| c == class))
    };
    let mut axes = Vec::new();
    for axis in doc.descendants().filter(|n| n.attribute("data-dct-role").is_some_and(|r| r.ends_with("-axis"))) {
        let caption = axis.attribute("aria-label").unwrap_or_default();
        if !["linear scale", "log scale", "sqrt scale"].iter().any(|scale| caption.contains(scale)) {
            continue;
        }
        let ticks = axis
            .descendants()
            .filter(|n| n.has_tag_name("text") && !n.ancestors().any(|a| has_class(a, "role-axis-title")))
            .map(|n| n.descendants().filter_map(|t| t.text()).collect::<String>());
        axes.push(ticks.collect());
    }
    Ok(axes)
}

/// Warn when the chart's title or subtitle names a unit no axis carries.
pub(crate) fn check(resolved: &Value, svg: &str) -> Result<(), String> {
    let text = |key: &str| resolved.get(key).and_then(Value::as_str);
    if text("title").is_none_or(str::is_empty) && text("subtitle").is_none_or(str::is_empty) {
        return Ok(());
    }
    let chart_id = text("id").ok_or("payload.resolved.id missing")?;
    let axes = axis_labels(svg)?;
    for warning in mismatches(chart_id, text("title"), text("subtitle"), axes.iter().map(|labels| labels.iter().map(String::as_str))) {
        diagnostic::warn(warning);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis_svg(labels: &[&str]) -> String {
        let texts: String = labels.iter().map(|l| format!("<text>{l}</text>")).collect();
        format!(r#"<svg><g data-dct-role="y-axis" aria-label="linear scale">{texts}</g></svg>"#)
    }

    fn warnings(title: &str, labels: &[&str]) -> usize {
        let resolved = serde_json::json!({"id": "c", "title": title});
        let (checked, warnings) = diagnostic::collect(|| check(&resolved, &axis_svg(labels)));
        checked.unwrap();
        warnings.len()
    }

    #[test]
    fn an_axis_repeating_its_unit_on_every_tick_still_declares_it() {
        assert_eq!(warnings("Sales in M", &["0", "500k", "1,000k", "1,500k"]), 1);
        assert_eq!(warnings("Sales in M", &["0", "0.5m", "1m"]), 0);
    }

    #[test]
    fn an_anchored_axis_still_names_its_unit() {
        assert_eq!(warnings("Sales in K", &["0", "0.5", "1", "1.5M"]), 1);
        assert_eq!(warnings("Sales in M", &["0", "0.5", "1", "1.5M"]), 0);
    }
}
