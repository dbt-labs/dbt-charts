//! WARN-FONT-NOT-SHIPPED: an authored `family:` whose stack starts with a font the engine does not serve.
//! Layout measures every unserved family with Inter, so text set in one is laid out for widths it does not paint at.

use crate::compile::CompileError;
use crate::format_checks::{chart_leaves, leaves_of};
use crate::shipped_fonts::SHIPPED;
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic, ModelPath};
use model_core::{Leaf, Tri};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

type Patch = <board_model::board::Board as Leaf>::Patch;

/// A family name as CSS writes it in a stack: quoted when it holds a space.
fn css_name(name: &str) -> String {
    if name.contains(' ') {
        format!("'{name}'")
    } else {
        name.to_string()
    }
}

fn check(path: &str, value: &Value, out: &mut Vec<Diagnostic>) {
    match value {
        Value::String(stack) if path.ends_with(".family") => {
            let head = stack.split(',').next().unwrap_or_default().trim().trim_matches(|c| c == '\'' || c == '"');
            if head == "auto" || SHIPPED.iter().any(|name| name.eq_ignore_ascii_case(head)) {
                return;
            }
            let shipped = SHIPPED.iter().map(|name| css_name(name)).collect::<Vec<_>>().join(", ");
            out.push(diag::warn_font_not_shipped(path, stack.as_str(), head, shipped).at_path(ModelPath(path.split('.').map(str::to_string).collect())));
        }
        Value::Object(map) => map.iter().for_each(|(key, v)| check(&format!("{path}.{key}"), v, out)),
        Value::Array(items) => items.iter().enumerate().for_each(|(i, v)| check(&format!("{path}.{i}"), v, out)),
        _ => {}
    }
}

fn in_leaves(leaves: &[(String, Value)], at: &dyn Fn(&str) -> String, out: &mut Vec<Diagnostic>) {
    for (path, value) in leaves {
        check(&at(path), value, out);
    }
}

/// The warnings of the board style, each nested board's style and each chart's own.
pub fn unshipped_fonts(
    patch: &Patch,
    nested: &BTreeMap<String, <Style as Leaf>::Patch>,
    public: &dyn Fn(&str) -> Result<String, CompileError>,
) -> Result<Vec<Diagnostic>, CompileError> {
    let mut out = Vec::new();
    let style = |path: &str| format!("style.{path}");
    for scope in nested.values() {
        in_leaves(&leaves_of(scope), &style, &mut out);
    }
    if let Tri::Value(root) = &patch.body.style {
        in_leaves(&leaves_of(&**root), &style, &mut out);
    }
    for (key, chart) in &patch.body.charts {
        let Some(chart) = chart else { continue };
        let id = public(key)?;
        in_leaves(&chart_leaves(chart), &|path| format!("charts.{id}.{path}"), &mut out);
    }
    // A subtree leaf and the leaves under it name one `family:` twice; scopes sharing a path keep theirs.
    let mut seen = BTreeSet::new();
    out.retain(|d| seen.insert((d.path.as_ref().map(ToString::to_string), d.params.get("value").map(ToString::to_string))));
    Ok(out)
}
