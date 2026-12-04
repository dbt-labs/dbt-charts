//! A nested board writes numbers and dates the way its root does (Python's `_board_regional`): it
//! may restate a field of the root's `regional:`, never differ in one. Each field the nested board
//! authors is compared as resolved: an unstated number locale is `en-US`, an unstated time locale
//! `en-US`, an unstated language the time locale's, an unstated zone `UTC`, an unstated currency
//! the locale's own.

use crate::tree::nested;
use board_model::regional::RegionalAuthored;
use diagnostic::{diag, Diagnostic};
use model_core::{LeafValues, ToPatch, Tri};
use serde_json::Value;
use std::collections::BTreeMap;

type Patch = <board_model::board::Board as model_core::Leaf>::Patch;

/// The fields a nested board can author, in the order Python reports them.
const FIELDS: [&str; 6] = [
    "currency",
    "fiscal_year_start_month",
    "language",
    "locale.number",
    "locale.time",
    "time_zone",
];

/// A `regional:` as its set leaves, by dotted path.
struct Set(BTreeMap<String, Value>);

impl Set {
    fn of(regional: &impl LeafValues) -> Self {
        let mut all = BTreeMap::new();
        regional.leaf_values("", &mut |at, value| {
            all.insert(at.to_string(), value.spell());
        });
        Self(all)
    }

    /// Whether `field` is written: a name, or a locale definition's leaves.
    fn writes(&self, field: &str) -> bool {
        let under = format!("{field}.");
        self.0.keys().any(|at| at == field || at.starts_with(&under))
    }

    /// `field` as resolved: what is written, else what an unstated field means.
    fn resolved(&self, field: &str) -> Value {
        let under = format!("{field}.");
        if let Some(name) = self.0.get(field) {
            return name.clone();
        }
        let definition: serde_json::Map<String, Value> = self
            .0
            .iter()
            .filter_map(|(at, v)| Some((at.strip_prefix(&under)?.to_string(), v.clone())))
            .collect();
        if !definition.is_empty() {
            return Value::Object(definition);
        }
        match field {
            "locale.number" | "locale.time" => Value::from("en-US"),
            "time_zone" => Value::from("UTC"),
            "fiscal_year_start_month" => Value::from(1),
            "language" => {
                let time = self.resolved("locale.time");
                Value::from(display_text::language::language_of_time_locale(time.as_str()))
            }
            _ => Value::Null,
        }
    }

    fn shown(&self, field: &str) -> String {
        match self.resolved(field) {
            Value::Null => "the locale's own currency".to_string(),
            Value::String(text) => text,
            Value::Object(_) => "a custom locale".to_string(),
            other => other.to_string(),
        }
    }
}

pub(crate) fn check(patch: &Patch) -> Result<(), Diagnostic> {
    let Some(layout) = &patch.body.layout else {
        return Ok(());
    };
    let root = match &patch.regional {
        Tri::Value(regional) => Set::of(regional),
        _ => Set(BTreeMap::new()),
    };
    for board in nested(layout) {
        let Some(regional): Option<&RegionalAuthored> = board.regional else {
            continue;
        };
        let authored = Set::of(&regional.clone().to_patch());
        let differing: Vec<&str> = FIELDS
            .into_iter()
            .filter(|field| authored.writes(field) && authored.resolved(field) != root.resolved(field))
            .collect();
        if !differing.is_empty() {
            let text = |set: &Set| {
                differing
                    .iter()
                    .map(|field| format!("{field}: {}", set.shown(field)))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let name = board.title.filter(|t| !t.is_empty()).unwrap_or("A nested board");
            return Err(diag::err_regional_nested_mismatch(name, text(&authored), text(&root)));
        }
    }
    Ok(())
}
