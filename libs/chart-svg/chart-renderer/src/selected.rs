//! The payload's side of sticky click-to-filter: the law itself (`Selection`, `Recede`, `settled`) is
//! `layout::selected`, the one copy the engine's pie draws with too. This reads what the law is handed
//! from a `Payload` (the held variable, the theme's hover emphasis over the chart's canvas, whether the
//! color is a magnitude) and maps a selection onto the legend's entries.

use serde_json::Value;

use crate::families::legend::{LegendAction, LegendEntry};
use bind::links::js_string;
use crate::legend_view::LegendView;
use crate::Payload;
pub(crate) use layout::selected::{ink, settled, LegendLink, Recede, Selection};

/// The variable `name`'s held value as a link writes it, `None` when it holds nothing.
fn held(payload: &Payload, name: &str) -> Result<Option<String>, String> {
    Ok(match payload.variables.get(name) {
        Some(Value::String(value)) if !value.is_empty() => Some(value.clone()),
        Some(value @ (Value::Number(_) | Value::Bool(_))) => Some(js_string(Some(value))?),
        _ => None,
    })
}

/// The recede the theme's hover emphasis asks for over the chart's canvas; `None` when the
/// theme resolved no visible emphasis.
pub(crate) fn recede(payload: &Payload) -> Result<Option<Recede>, String> {
    let Some(emphasis) = payload.board_style.as_ref().and_then(|s| s.hover_emphasis.as_ref()).filter(|e| e.visible) else {
        return Ok(None);
    };
    let canvas = crate::common::de_canvas(payload.resolved.get("canvas").cloned().unwrap_or(Value::Null)).map_err(|e| e.to_string())?;
    Ok(Some(Recede::new(&canvas, emphasis.recede_contrast)))
}

/// The selection `payload` holds over the variable `link` sets (`Selection::of`).
pub(crate) fn selection(payload: &Payload, link: Option<&str>, keys: &[(&str, &str)]) -> Result<Selection, String> {
    Selection::of(link, keys, crate::board::is_magnitude_colored(&payload.resolved), |name| held(payload, name), || recede(payload))
}

/// A chart whose marks never recede (a line): its legend entries still set the variable.
pub(crate) fn linking(payload: &Payload, link: Option<&str>, keys: &[(&str, &str)]) -> Result<Selection, String> {
    Selection::linking(link, keys, |name| held(payload, name))
}

/// `entries`, each receded and linked as the series `keys` names it: the raw value its marks
/// link by. An entry with no key (a layer, a y title, a "+N more" fold) is no series: it
/// never recedes and links nowhere. A chart whose legend hides series by `view` toggles them instead.
pub(crate) fn legend<'a>(selection: &'a Selection, view: Option<&'a LegendView>, entries: Vec<LegendEntry<'a>>, keys: &[Option<&'a str>]) -> Vec<LegendEntry<'a>> {
    assert_eq!(entries.len(), keys.len(), "one key per legend entry");
    if let Some(view) = view {
        return crate::legend_view::entries(view, entries, keys);
    }
    entries
        .into_iter()
        .zip(keys)
        .map(|(entry, key)| LegendEntry {
            recede: key.and_then(|key| selection.recede_of_series(key)),
            action: key.and_then(|key| selection.legend_link(key)).map(LegendAction::Link),
            ..entry
        })
        .collect()
}

/// Per entry, the link key of the series whose painted `label` it carries, `None` when no series
/// paints that label. `series` pairs each series' painted label with its link key. Run it on the
/// whole labels, before any is cut to `labelLimit`.
pub(crate) fn series_keys<'s>(entries: &[LegendEntry], series: &[(String, &'s str)]) -> Vec<Option<&'s str>> {
    entries.iter().map(|entry| series.iter().find(|(label, _)| entry.label == label).map(|(_, key)| *key)).collect()
}
