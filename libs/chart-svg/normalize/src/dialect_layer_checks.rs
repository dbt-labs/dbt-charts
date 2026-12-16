//! Two Python checks with no home in the passes before them: `check_dialect_composition`
//! (`core/template/jinja.py`, the dialect half) and the layer half of
//! Python's `chart_color_tokens` check.

use crate::compile::{public_id, CompileError, Structure};
use board_model::chart::annotation::AnnotationPatch;
use board_model::chart::layer::CartesianLayerPatch as Layer;
use board_model::chart::ChartPatch;
use board_model::primitives::CategoricalColorStyle;
use board_model::query::QueryPatch;
use board_model::style::charts::ChartsStyle;
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic};
use model_core::{CascadeError, Leaf, Resolved, Tri};
use std::collections::BTreeMap;

type Patch = <board_model::board::Board as Leaf>::Patch;
type StylePatch = <Style as Leaf>::Patch;
type CategoricalPatch = <CategoricalColorStyle as Leaf>::Patch;

/// The names `{{ queries.NAME }}` embeds in `sql`, exactly as Python's `_QUERY_REF_RE` reads them:
/// the bare reference, not `queries.NAME.cache`, a column read or `setup_sql`.
fn embedded(sql: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = sql;
    while let Some(at) = rest.find("{{") {
        rest = rest.get(at + 2..).unwrap_or_default();
        let Some(end) = rest.find("}}") else { break };
        let inner = rest.get(..end).unwrap_or_default().trim();
        if let Some(name) = inner.strip_prefix("queries.") {
            if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                found.push(name);
            }
        }
    }
    found
}

/// Every `{{ queries.X }}` embedding must share its host's `dialect:`, an unset one counting as a
/// value. Python raises at the first violation.
pub fn dialect_mixed(patch: &Patch) -> Result<(), CompileError> {
    let queries = &patch.body.queries;
    for (name, query) in queries {
        let Some(QueryPatch::Sql(host)) = query else {
            continue;
        };
        let Some(sql) = host.sql.as_deref() else {
            continue;
        };
        for dep_name in embedded(sql) {
            let Some(Some(QueryPatch::Sql(dep))) = queries.get(dep_name) else {
                continue;
            };
            let (dialect, dep_dialect) = (label(&host.dialect), label(&dep.dialect));
            if dialect != dep_dialect {
                return Err(CompileError::Invalid(vec![diag::err_query_dialect_mixed(
                    name.as_str(),
                    dialect,
                    dep_name,
                    dep_dialect,
                )]));
            }
        }
    }
    Ok(())
}

fn label(dialect: &Tri<board_model::query::QueryDialect>) -> &'static str {
    match dialect {
        Tri::Value(d) => d.as_str(),
        Tri::Unset | Tri::Null => "unset",
    }
}

/// The first failure (`ERR-COLOR-TOKEN` or `ERR-FONT-UNKNOWN`) of each placed cartesian chart whose layer or annotation style
/// names a color no palette resolves or a font the registry lacks, against the chart's own scope (`placed`), with the chart's
/// name. Python stops a chart at its first bad token.
pub fn layer_color_tokens(
    structure: &Structure,
    placed: &BTreeMap<String, Resolved<Style>>,
) -> Result<Vec<(String, Diagnostic)>, CompileError> {
    let mut found = Vec::new();
    for (pos, name) in &structure.layout.charts {
        let (Some(Some(chart)), Some(scope)) = (
            structure.patch.body.charts.get(name),
            placed.get(pos.as_str()),
        ) else {
            continue;
        };
        for layer in layers(chart).into_iter().chain(annotation_layers(chart)) {
            let Err(error @ CascadeError::Refused(_)) = scope.apply(&layer) else {
                continue;
            };
            let label = format!("chart '{}'", public_id(&structure.index, name)?);
            if let Some(first) = crate::scope::cascade_diagnostics(crate::scope::StyleAt::Chart(&label), &error).into_iter().next() {
                found.push((name.clone(), first));
            }
            break;
        }
    }
    Ok(found)
}

/// Each annotation's own `style:` as a board-style layer, under its kind's slot.
fn annotation_layers(chart: &ChartPatch) -> Vec<StylePatch> {
    let authored = match chart {
        ChartPatch::Bar(c) => &c.annotations,
        ChartPatch::Line(c) => &c.annotations,
        ChartPatch::Area(c) => &c.annotations,
        ChartPatch::Scatter(c) => &c.annotations,
        _ => return Vec::new(),
    };
    authored
        .iter()
        .flatten()
        .filter_map(|annotation| {
            let mut patch = StylePatch::default();
            match annotation {
                AnnotationPatch::Rule(a) => patch.annotations.rule.merge(style(&a.style)?.clone()),
                AnnotationPatch::Band(a) => patch.annotations.band.merge(style(&a.style)?.clone()),
                AnnotationPatch::Note(a) => patch.annotations.note.note.merge(style(&a.style)?.clone()),
                AnnotationPatch::Trend(a) => patch.annotations.trend.trend.merge(style(&a.style)?.clone()),
            }
            Some(patch)
        })
        .collect()
}

/// Each layer's `style:` as a board-style layer: its `marks` under its own family's slot and its categorical palette under `charts.color`.
fn layers(chart: &ChartPatch) -> Vec<StylePatch> {
    let authored = match chart {
        ChartPatch::Bar(c) => &c.layers,
        ChartPatch::Line(c) => &c.layers,
        ChartPatch::Area(c) => &c.layers,
        ChartPatch::Scatter(c) => &c.layers,
        _ => return Vec::new(),
    };
    let mut out = Vec::new();
    for layer in authored.iter().flatten() {
        let mut charts = <ChartsStyle as Leaf>::Patch::default();
        match layer {
            Layer::Bar(l) => charts.bar.marks = marks(&l.style, |s| s.marks.clone()),
            Layer::Line(l) => charts.line.marks = marks(&l.style, |s| s.marks.clone()),
            Layer::Area(l) => charts.area.marks = marks(&l.style, |s| s.marks.clone()),
            Layer::Scatter(l) => {
                if let Some(s) = style(&l.style) {
                    charts.scatter.marks.point.point = s.marks.point.clone();
                    charts.scatter.marks.text = s.marks.text.clone();
                }
            }
        }
        let categorical = match layer {
            Layer::Bar(l) => style(&l.style).map(|s| &s.color.categorical),
            Layer::Line(l) => style(&l.style).map(|s| &s.color.categorical),
            Layer::Area(l) => style(&l.style).map(|s| &s.color.categorical),
            Layer::Scatter(l) => style(&l.style).map(|s| &s.color.categorical),
        };
        if let Some(Tri::Value(written)) = categorical {
            charts.color.categorical = Tri::Value(CategoricalPatch { palette: written.palette.clone(), ..Default::default() });
        }
        out.push(StylePatch {
            charts: model_core::Shared::new(charts),
            ..Default::default()
        });
    }
    out
}

fn marks<S, M: Default>(slot: &Tri<S>, take: impl Fn(&S) -> M) -> M {
    style(slot).map_or_else(M::default, take)
}

fn style<T>(slot: &Tri<T>) -> Option<&T> {
    match slot {
        Tri::Value(v) => Some(v),
        Tri::Unset | Tri::Null => None,
    }
}
