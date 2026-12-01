//! A custom chart's template as normalize holds it: the source, the header it declares, and the
//! chart's channels and options validated against that header (`compile/normalize/charts.py`
//! `_build_custom`, `compile/template/custom_template.py` `validate_fields`).
//!
//! Python's pydantic words a malformed header's reason; the engine words its own, so the code is the
//! contract there, and the reason is exact for every other refusal.

use super::custom::CustomChartAuthored;
use super::Columns;
use diagnostic::{py_repr, py_str_repr};
use indexmap::IndexMap;
use model_core::{Spell, Tri};
use serde_json::Value as Json;

/// The name a chart authored with `svg:` goes by.
pub const INLINE: &str = "inline svg:";

const CHANNELS: [&str; 7] = ["x", "y", "color", "size", "shape", "theta", "value"];
const OPTION_TYPES: [&str; 7] = [
    "column", "columns", "string", "number", "integer", "boolean", "color",
];

/// Checked fields by name, in the header's order: a channel's column (or list, or `null`), an option's value.
pub type Fields = IndexMap<String, Json>;

/// A custom chart's template and the fields it was checked against: what `CustomChart` holds in
/// Python's normalized model.
#[derive(Debug, Clone, PartialEq)]
pub struct CustomTemplate {
    /// `templates/<name>.svg.j2`'s name, or [`INLINE`] for `svg:` source.
    pub name: String,
    pub source: String,
    pub header: Header,
    /// Each declared channel, in header order, to its column (a list for a `multiple` channel) or
    /// `null` for an unset optional one.
    pub channels: Fields,
    /// Each declared option, in header order, to its authored value or the header's default.
    pub options: Fields,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChannelSpec {
    pub multiple: bool,
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OptionSpec {
    /// One of `column`, `columns`, `string`, `number`, `integer`, `boolean`, `color`.
    pub kind: String,
    pub required: bool,
    pub default: Json,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Header {
    /// The header's own `description:`, empty when it has none.
    pub description: String,
    pub channels: IndexMap<String, ChannelSpec>,
    pub options: IndexMap<String, OptionSpec>,
}

fn keys(map: &serde_json::Map<String, Json>, allowed: &[&str], what: &str) -> Result<(), String> {
    match map.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(format!(
            "invalid template header: {what} has unknown key {}",
            py_str_repr(k)
        )),
        None => Ok(()),
    }
}

fn check_value(label: &str, kind: &str, value: &Json, place: &str) -> Result<(), String> {
    let non_empty = |s: &Json| s.as_str().is_some_and(|s| !s.is_empty());
    let ok = match kind {
        "column" => non_empty(value),
        "columns" => value
            .as_array()
            .is_some_and(|a| !a.is_empty() && a.iter().all(non_empty)),
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.is_i64() || value.is_u64(),
        "boolean" => value.is_boolean(),
        _ => value
            .as_str()
            .is_some_and(|c| color::is_color_token(c) || color::is_sanitizable_color(c)),
    };
    if ok {
        Ok(())
    } else {
        Err(format!(
            "{label} expects {kind}; {place} {} is not",
            py_repr(value)
        ))
    }
}

impl Header {
    pub fn read(text: Option<&str>) -> Result<Self, String> {
        let Some(text) = text else {
            return Ok(Self::default());
        };
        let node =
            yaml::parse_any(text).map_err(|_| "invalid template header: not YAML".to_string())?;
        let raw = node.to_json();
        let map = match &raw {
            Json::Null => return Ok(Self::default()),
            Json::Object(m) => m,
            _ => return Err("invalid template header: must be a mapping".into()),
        };
        keys(map, &["description", "channels", "options"], "the header")?;
        let mut header = Self::default();
        if let Some(Json::String(description)) = map.get("description") {
            header.description = description.clone();
        }
        let section = |name: &str| match map.get(name) {
            None | Some(Json::Null) => Ok(serde_json::Map::new()),
            Some(Json::Object(m)) => Ok(m.clone()),
            Some(_) => Err(format!(
                "invalid template header: `{name}` must be a mapping"
            )),
        };
        for (name, spec) in section("channels")? {
            if !CHANNELS.contains(&name.as_str()) {
                return Err(format!(
                    "invalid template header: unknown channel {}",
                    py_str_repr(&name)
                ));
            }
            let spec = match &spec {
                Json::Null => serde_json::Map::new(),
                Json::Object(m) => m.clone(),
                _ => return Err("invalid template header: a channel must be a mapping".into()),
            };
            if spec.contains_key("required") {
                return Err("invalid template header: `required` is not a key; omit `default` to require it".into());
            }
            keys(&spec, &["description", "multiple", "default"], "a channel")?;
            if spec.get("default").is_some_and(|d| !d.is_null()) {
                return Err(
                    "invalid template header: a channel's only `default` is null (optional)".into(),
                );
            }
            let multiple = match spec.get("multiple") {
                None => false,
                Some(Json::Bool(b)) => *b,
                Some(_) => {
                    return Err("invalid template header: `multiple` must be a boolean".into())
                }
            };
            let required = !spec.contains_key("default");
            header
                .channels
                .insert(name, ChannelSpec { multiple, required });
        }
        for (name, spec) in section("options")? {
            let Json::Object(spec) = &spec else {
                return Err(
                    "invalid template header: an option must be a mapping with a `type:`".into(),
                );
            };
            if spec.contains_key("required") {
                return Err("invalid template header: `required` is not a key; omit `default` to require it".into());
            }
            keys(spec, &["type", "description", "default"], "an option")?;
            let kind = match spec.get("type") {
                Some(Json::String(t)) if OPTION_TYPES.contains(&t.as_str()) => t.clone(),
                _ => {
                    return Err(format!(
                        "invalid template header: option {} needs a valid `type`",
                        py_str_repr(&name)
                    ))
                }
            };
            let default = spec.get("default").cloned().unwrap_or(Json::Null);
            let required = !spec.contains_key("default");
            if !required && !default.is_null() {
                check_value(
                    &format!("option {}", py_str_repr(&name)),
                    &kind,
                    &default,
                    "default",
                )?;
            }
            header.options.insert(
                name,
                OptionSpec {
                    kind,
                    required,
                    default,
                },
            );
        }
        Ok(header)
    }

    /// The chart's fields against the header, defaults filled: `Err` is the reason of
    /// `ERR-CUSTOM-FIELDS`.
    pub fn validate(&self, c: &CustomChartAuthored) -> Result<(Fields, Fields), String> {
        let authored: [(&str, &Tri<Columns>); 7] = [
            ("x", &c.x),
            ("y", &c.y),
            ("color", &c.color),
            ("size", &c.size),
            ("shape", &c.shape),
            ("theta", &c.theta),
            ("value", &c.value),
        ];
        let mut set: Vec<&str> = authored
            .iter()
            .filter(|(_, v)| matches!(v, Tri::Value(_)))
            .map(|(n, _)| *n)
            .collect();
        set.sort_unstable();
        if set.iter().any(|n| !self.channels.contains_key(*n)) {
            let undeclared: Vec<&str> = set
                .into_iter()
                .filter(|n| !self.channels.contains_key(*n))
                .collect();
            let mut declared: Vec<&String> = self.channels.keys().collect();
            declared.sort();
            return Err(format!(
                "the chart sets channel(s) {}, but the template declares channels {}",
                list(&undeclared),
                list(&declared)
            ));
        }
        let mut channels = IndexMap::new();
        for (name, spec) in &self.channels {
            let value = authored.iter().find(|(n, _)| n == name).map(|(_, v)| v);
            let Some(Tri::Value(value)) = value else {
                if spec.required {
                    return Err(format!("missing required channel {}", py_str_repr(name)));
                }
                channels.insert(name.clone(), Json::Null);
                continue;
            };
            if matches!(value, Columns::Many(_)) && !spec.multiple {
                return Err(format!(
                    "channel {} takes one column; a list needs `multiple: true` in the template header",
                    py_str_repr(name)
                ));
            }
            let blank = value.is_blank()
                || match value {
                    Columns::One(_) => false,
                    Columns::Many(m) => m.iter().any(|c| c.as_str().is_empty()),
                };
            if blank {
                return Err(format!(
                    "channel {} must name column(s); {} is not",
                    py_str_repr(name),
                    columns_repr(value)
                ));
            }
            let spelled = value.spell();
            let bound = match (spec.multiple, spelled) {
                (true, one @ Json::String(_)) => Json::Array(vec![one]),
                (_, spelled) => spelled,
            };
            channels.insert(name.clone(), bound);
        }
        let authored_options: Vec<(&str, Json)> = c
            .options
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_ref().map_or(Json::Null, Spell::spell)))
            .collect();
        if self.options.is_empty() && !authored_options.is_empty() {
            let mut names: Vec<&str> = authored_options.iter().map(|(k, _)| *k).collect();
            names.sort_unstable();
            return Err(format!(
                "the template declares no options, but options: names {}",
                list(&names)
            ));
        }
        let mut unknown: Vec<&str> = authored_options
            .iter()
            .map(|(k, _)| *k)
            .filter(|k| !self.options.contains_key(*k))
            .collect();
        unknown.sort_unstable();
        if !unknown.is_empty() {
            let mut declared: Vec<&String> = self.options.keys().collect();
            declared.sort();
            return Err(format!(
                "unknown option(s) {}; the template declares {}",
                list(&unknown),
                list(&declared)
            ));
        }
        let mut options = IndexMap::new();
        for (name, spec) in &self.options {
            match authored_options.iter().find(|(k, _)| k == name) {
                Some((_, v)) => {
                    check_value(
                        &format!("option {}", py_str_repr(name)),
                        &spec.kind,
                        v,
                        "value",
                    )?;
                    options.insert(name.clone(), v.clone());
                }
                None if spec.required => {
                    return Err(format!(
                        "missing required option {} ({})",
                        py_str_repr(name),
                        spec.kind
                    ))
                }
                None => {
                    options.insert(name.clone(), spec.default.clone());
                }
            }
        }
        Ok((channels, options))
    }
}

fn list<T: AsRef<str>>(names: &[T]) -> String {
    format!(
        "[{}]",
        names
            .iter()
            .map(|n| py_str_repr(n.as_ref()))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn columns_repr(c: &Columns) -> String {
    match c {
        Columns::One(c) => py_str_repr(c.as_str()),
        Columns::Many(m) => list(&m.iter().map(|c| c.as_str()).collect::<Vec<_>>()),
    }
}
