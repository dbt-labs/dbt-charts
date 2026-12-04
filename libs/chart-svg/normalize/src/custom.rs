//! Custom chart templates: the file a `template:` names (or the inline `svg:`), its syntax, and the
//! chart's channels and options against the header the template declares.
//! What it finds is the chart's [`CustomTemplate`], which bind reads.

use crate::compile::CompileError;
use crate::files::{ProjectFiles, ReadError};
use board_model::chart::custom_template::{CustomTemplate, Header, INLINE};
use board_model::chart::ChartAuthored;
use board_model::ids::ChartId;
use diagnostic::diag;
use model_core::Tri;
use project::ProjectPath;
use std::collections::BTreeMap;
use template::{parse, Kind};

fn refuse(
    kind: fn(String, String) -> diagnostic::Diagnostic,
    id: &str,
    why: String,
) -> CompileError {
    CompileError::Invalid(vec![kind(id.to_string(), why)])
}

/// Loads each custom chart's template and checks its fields, returning each chart's template; the
/// first chart that fails is the refusal, as Python compiles charts in order.
pub fn check(
    charts: &indexmap::IndexMap<String, Option<ChartAuthored>>,
    public_ids: &BTreeMap<ChartId, String>,
    files: &dyn ProjectFiles,
) -> Result<BTreeMap<ChartId, CustomTemplate>, CompileError> {
    let mut templates = BTreeMap::new();
    for (id, chart) in charts {
        let Some(ChartAuthored::Custom(c)) = chart else {
            continue;
        };
        let (key, id) = public_ids
            .iter()
            .find(|(k, _)| k.as_str() == id)
            .ok_or_else(|| {
                CompileError::Invalid(vec![diag::err_internal(format!(
                    "no public id for the chart {id}"
                ))])
            })?;
        let template_fail = |why: String| refuse(diag::err_custom_template, id, why);
        let (name, source) = match (&c.template, &c.svg) {
            (Tri::Value(t), _) => {
                let rel = format!("templates/{}.svg.j2", t.as_str());
                let path = ProjectPath::try_from(rel.as_str())
                    .map_err(|e| template_fail(e.to_string()))?;
                let Some(source) = files.read(&path)? else {
                    let names = available(files)?;
                    let avail = if names.is_empty() {
                        "templates/ has no templates".to_string()
                    } else {
                        format!("available: {}", names.join(", "))
                    };
                    return Err(template_fail(format!(
                        "template file {rel} not found in the project; {avail}"
                    )));
                };
                (t.as_str().to_string(), source)
            }
            (_, Tri::Value(svg)) => (INLINE.to_string(), svg.clone()),
            _ => continue,
        };
        let info = parse(&source, Kind::Svg).map_err(|errs| {
            let why = errs.first().map_or_else(String::new, |d| d.message.clone());
            template_fail(format!("{name}: {why}"))
        })?;
        let header = Header::read(info.header.as_deref())
            .map_err(|why| template_fail(format!("{name}: {why}")))?;
        let (channels, options) = header
            .validate(c)
            .map_err(|why| refuse(diag::err_custom_fields, id, why))?;
        templates.insert(
            key.clone(),
            CustomTemplate { name, source, header, channels, options },
        );
    }
    Ok(templates)
}

/// `available_template_names`: the sorted names directly under `templates/`.
pub(crate) fn available(files: &dyn ProjectFiles) -> Result<Vec<String>, ReadError> {
    let mut names: Vec<String> = files
        .list("templates")?
        .iter()
        .filter_map(|p| {
            p.as_str()
                .strip_prefix("templates/")?
                .strip_suffix(".svg.j2")
                .map(str::to_string)
        })
        .collect();
    names.sort();
    Ok(names)
}
