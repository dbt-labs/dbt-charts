//! The project's `geo_sources:` registry: the descriptor a chart's geo source name resolves to.
//! A registered entry states every field but the ones optional by nature (`feature`, `property`,
//! `projection`); a name that is neither registered nor a URL is refused, never guessed.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Format {
    Topojson,
    Geojson,
    Json,
}

impl Format {
    fn name(&self) -> &'static str {
        match self {
            Format::Topojson => "topojson",
            Format::Geojson => "geojson",
            Format::Json => "json",
        }
    }
}

#[derive(Deserialize)]
struct Entry {
    url: String,
    format: Format,
    feature: Option<String>,
    property: Option<String>,
    projection: Option<Value>,
    key: String,
    key_format: String,
    key_examples: Vec<String>,
}

/// A geo source as the engine's `GeoInput` takes it, less the document the host fetches.
#[derive(Debug, Serialize)]
pub struct GeoDescriptor {
    pub url: String,
    pub format_type: &'static str,
    pub feature: Option<String>,
    pub property: Option<String>,
    pub join_key: String,
    pub key_format: String,
    pub key_examples: Vec<String>,
    /// The registry name, empty for a raw URL.
    pub source_name: String,
    pub projection: Option<Value>,
}

/// The descriptor of `source` (a key of `registry`, a JSON mapping, else a URL), or why it has none.
pub fn geo_descriptor(registry: &str, source: &str) -> Result<GeoDescriptor, String> {
    let registry: BTreeMap<String, Value> =
        serde_json::from_str(registry).map_err(|e| format!("the geo_sources registry is not a mapping: {e}"))?;
    let Some(entry) = registry.get(source) else {
        if ["http://", "https://", "bundled:"].iter().any(|p| source.starts_with(p)) {
            return Ok(GeoDescriptor {
                url: source.to_string(),
                format_type: "topojson",
                feature: Some("features".to_string()),
                property: None,
                join_key: "id".to_string(),
                key_format: String::new(),
                key_examples: Vec::new(),
                source_name: String::new(),
                projection: None,
            });
        }
        return Err(format!("'{source}' is neither a registered geo source nor a URL"));
    };
    let e = Entry::deserialize(entry).map_err(|e| format!("the geo_sources entry '{source}' is invalid: {e}"))?;
    Ok(GeoDescriptor {
        url: e.url,
        format_type: e.format.name(),
        feature: e.feature,
        property: e.property,
        join_key: e.key,
        key_format: e.key_format,
        key_examples: e.key_examples,
        source_name: source.to_string(),
        projection: e.projection,
    })
}
