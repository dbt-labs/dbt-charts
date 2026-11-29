//! The channel-set law `positional.py` raises its errors by, shared by every stage that checks a chart's channels.

use crate::{diag, Diagnostic};

/// `_names`: each channel in backticks, the last joined by `joiner`.
pub fn names(channels: &[&str], joiner: &str) -> String {
    let quoted: Vec<String> = channels.iter().map(|channel| format!("`{channel}`")).collect();
    match quoted.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} {joiner} {last}", init.join(", ")),
    }
}

/// `channel_error`'s partial-set case: a chart naming some of its `channels` or `pinned` columns but not all of
/// the `required` ones is `ERR-CHART-CHANNELS-INCOMPLETE`; `None` when it names none (it binds by position) or all.
pub fn incomplete(chart_id: &str, chart_type: &str, named: &[&str], pinned: &[&str], required: &[&str]) -> Option<Diagnostic> {
    let all: Vec<&str> = named.iter().chain(pinned).copied().collect();
    if all.is_empty() {
        return None;
    }
    let missing: Vec<&str> = required.iter().copied().filter(|channel| !named.contains(channel)).collect();
    (!missing.is_empty()).then(|| diag::err_chart_channels_incomplete(chart_id, chart_type, names(&all, "and"), names(&missing, "and"), names(required, "and")))
}
