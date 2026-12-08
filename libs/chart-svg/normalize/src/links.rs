//! An authored `link:` or `header_link:` has a board path, http, https or
//! mailto scheme, and a template whose literal prefix leaves the scheme to row data is anchored.

use crate::chart_checks::Patch;
use crate::compile::CompileError;
use crate::host_facts::link_slots;
use board_model::primitives::link_scheme;
use diagnostic::{diag, Diagnostic};

/// A scheme holds none of `/?#`, so a prefix with one cannot be completed into a scheme by data.
const ANCHOR_CHARS: [char; 3] = ['/', '?', '#'];

/// `exempt`: the render re-checks the resolved value whatever the prefix holds (a table's links).
fn check(link: &str, path: &str, exempt: bool) -> Option<Diagnostic> {
    let prefix = link.split("{{").next().unwrap_or(link);
    let scheme = link_scheme(prefix);
    if let Some(scheme) = scheme
        .as_deref()
        .filter(|s| !matches!(*s, "http" | "https" | "mailto"))
    {
        return Some(diag::err_link_scheme_unsafe(link, path, scheme));
    }
    let anchored = scheme.is_some() || prefix.contains(ANCHOR_CHARS);
    (link.contains("{{") && !anchored && !exempt)
        .then(|| diag::err_link_scheme_unanchored(link, path))
}

/// The first unsafe or unanchored link of the board's slots (`host_facts::link_slots`).
pub fn link_error(
    patch: &Patch,
    public: &dyn Fn(&str) -> Result<String, CompileError>,
) -> Result<Option<Diagnostic>, CompileError> {
    let mut ids = std::collections::BTreeMap::new();
    for key in patch.body.charts.keys() {
        ids.insert(key.clone(), public(key)?);
    }
    let slots = link_slots(patch, &|key| ids.get(key).cloned().unwrap_or_default());
    Ok(slots
        .iter()
        .find_map(|(path, link, exempt)| check(link, path, *exempt)))
}
