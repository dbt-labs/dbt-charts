//! Whether two compiles of a board ask the same of a host: [`routing_key`] is the digest a host keys the facts it recorded for a run by (rows,
//! query errors, images, empty filters, ...). It changes when the plan does, and when anything of the board those facts read does: its
//! queries, variables, layout and board texts, and of each chart only what the host reads (its query and directory, the variables it reads,
//! whether it is a table, a callout's text, its authored `link:`), and the format names `style.formats` declares. A chart's type, channels,
//! titles and style are the engine's to draw from the rows, so editing them keeps it. On a `links.auto` board the links the host synthesizes
//! also read a chart's `x` and `color` columns and, for a chart naming no channel, the shape its columns bind by position, so those change
//! it there too.

use diagnostic::{diag, Diagnostic};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// The sha256 (hex) of `plan_json` (the text `plan` returned) as canonical JSON, a newline and [`run_key`]. Canonical because the plan echoes
/// host inputs in the order they arrived, and a store between server and browser (Postgres jsonb) reorders their keys.
pub fn routing_key(compiled: &normalize::CompiledBoard, plan_json: &str) -> Result<String, Diagnostic> {
    let plan: Value = serde_json::from_str(plan_json).map_err(|e| diag::err_internal(format!("the plan is not JSON: {e}")))?;
    Ok(format!("{:x}", Sha256::digest(format!("{}\n{}", canonical(&plan), run_key(compiled)?))))
}

/// The sha256 (hex), as canonical JSON, of what the host's facts read of the compiled board.
fn run_key(compiled: &normalize::CompiledBoard) -> Result<String, Diagnostic> {
    let document = to_value(compiled.document()?)?;
    let mut facts = to_value(crate::host::Derived::default().host_facts(compiled)?)?;
    let links_auto = facts["links_auto"] == true;
    let unbound: Vec<&Value> = facts["unbound_charts"].as_array().into_iter().flatten().map(|chart| &chart["chart"]).collect();
    let charts: serde_json::Map<String, Value> = document["charts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|chart| {
            let id = chart["id"].as_str().unwrap_or_default();
            let host = &facts["charts"][id];
            let callout = (chart["type"] == "callout").then(|| json!([chart["title"], chart["message"]]));
            let mut read = json!({"query": host["query"], "base_dir": host["base_dir"], "variables": chart["variable_dependencies"], "table": chart["type"] == "table", "callout": callout, "link": host["link"]});
            if links_auto {
                let positional = unbound.contains(&&chart["id"]).then(|| host["positional_channels"].clone());
                read["links"] = json!({"x": chart["encoding"]["x"], "color": chart["encoding"]["color"], "positional": positional});
            }
            (id.to_string(), read)
        })
        .collect();
    if let Some(fields) = facts.as_object_mut() {
        for unread in ["charts", "column_refs", "unbound_charts", "links", "warnings_ignore"] {
            fields.remove(unread);
        }
    }
    let board: serde_json::Map<String, Value> = ["default_source", "queries", "variables", "variable_presets", "layout"].iter().map(|field| (field.to_string(), document[*field].clone())).collect();
    let read = json!({"charts": charts, "document": board, "host_facts": facts});
    Ok(format!("{:x}", Sha256::digest(canonical(&read))))
}

fn to_value(wire: impl serde::Serialize) -> Result<Value, Diagnostic> {
    serde_json::to_value(wire).map_err(|e| diag::err_internal(format!("the board's wire does not serialize: {e}")))
}

/// `value` as JSON text with every object's keys sorted: the same bytes whichever order a build keeps them in.
fn canonical(value: &Value) -> String {
    match value {
        Value::Object(fields) => {
            let sorted: std::collections::BTreeMap<_, _> = fields.iter().collect();
            let members: Vec<String> = sorted.into_iter().map(|(key, member)| format!("{}:{}", Value::String(key.clone()), canonical(member))).collect();
            format!("{{{}}}", members.join(","))
        }
        Value::Array(items) => format!("[{}]", items.iter().map(canonical).collect::<Vec<_>>().join(",")),
        scalar => scalar.to_string(),
    }
}
