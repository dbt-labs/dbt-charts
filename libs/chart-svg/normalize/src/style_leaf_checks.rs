//! A slice label's `template:` must parse as Jinja and its `where:` must compile
//! (`validate_label_template`, `validate_label_where`), wherever the style that holds them is authored.

use crate::compile::CompileError;
use board_model::chart::ChartAuthored;
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic};
use model_core::{Leaf, LeafValues, ToPatch, Tri};
use std::collections::BTreeMap;
use template::{parse, Kind};

type Patch = <board_model::board::Board as Leaf>::Patch;

fn slice_label_refusal(path: &str, source: &str) -> Option<Diagnostic> {
    let (kind, what) = match path.rsplit_once('.')? {
        (head, "template") if head.ends_with("slice.labels") => (Kind::Label, "template"),
        (head, "where") if head.ends_with("slice.labels") => (Kind::Where, "expression"),
        _ => return None,
    };
    let message = parse(source, kind).err()?.into_iter().next()?.message;
    Some(diag::err_validation_field(path, format!("Value error, Invalid Jinja {what}: {message}")))
}

fn first_refusal(patch: &impl LeafValues, at: &dyn Fn(&str) -> String) -> Option<Diagnostic> {
    let mut found = None;
    patch.leaf_values("", &mut |path, value| {
        if found.is_some() {
            return;
        }
        found = value.spell().as_str().and_then(|source| slice_label_refusal(&at(path), source));
    });
    found
}

/// The first refusal among the board style, each nested board's style and each chart's own.
pub fn style_leaf_checks(
    patch: &Patch,
    nested: &BTreeMap<String, <Style as Leaf>::Patch>,
    public: &dyn Fn(&str) -> Result<String, CompileError>,
) -> Result<(), CompileError> {
    let style = |path: &str| format!("style.{path}");
    let scopes = nested.values().map(|s| first_refusal(s, &style));
    let root = match &patch.body.style {
        Tri::Value(s) => first_refusal(&**s, &style),
        _ => None,
    };
    if let Some(d) = scopes.chain([root]).flatten().next() {
        return Err(CompileError::Invalid(vec![d]));
    }
    for (key, chart) in &patch.body.charts {
        let Some(chart) = chart else { continue };
        let id = public(key)?;
        let at = |path: &str| format!("charts.{id}.{path}");
        if let Some(d) = chart_refusal(chart, &at) {
            return Err(CompileError::Invalid(vec![d]));
        }
    }
    Ok(())
}

fn chart_refusal(chart: &ChartAuthored, at: &dyn Fn(&str) -> String) -> Option<Diagnostic> {
    match chart {
        ChartAuthored::Pie(c) | ChartAuthored::Donut(c) => first_refusal(&c.clone().to_patch(), at),
        _ => None,
    }
}
