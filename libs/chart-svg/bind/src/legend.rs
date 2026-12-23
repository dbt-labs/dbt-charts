//! The data half of a legend: how an authored `legend.values` resolves against a color domain and where
//! `symbolLimit` folds the entries.

use board_model::style::legend::LegendEdge;
use board_model::rule::Auto;
use board_model::chart::Chart;
use board_model::style::legend::LegendDirection;
use board_model::style::legend::LegendStyleBase;
use diagnostic::{diag, Diagnostic};
use model_core::Engine;

use crate::bound::{LegendEntry, LegendSection};
use crate::derived::Placed;
use crate::legend_position::{decide, validate_cartesian_position, Placement};

/// The group each series' bars stand in (`of_row` and `group_of_row` run row by row), where every series stands in one: a color
/// under two groups leaves the legend flat.
pub fn series_groups(of_row: &[usize], group_of_row: &[usize], series: usize) -> Option<Vec<usize>> {
    let mut found: Vec<Option<usize>> = vec![None; series];
    for (&at, &group) in of_row.iter().zip(group_of_row) {
        if *found[at].get_or_insert(group) != group {
            return None;
        }
    }
    found.into_iter().collect()
}

/// `entries` sorted under their series' group (`group_of_series`), the entries of no group (a layer's) last, and the section each
/// group's run makes under its `headings` entry; a group left with no entry has none.
pub fn sectioned(entries: &mut [LegendEntry], group_of_series: &[usize], headings: &[String]) -> Vec<LegendSection> {
    let group_of = |entry: &LegendEntry| group_of_series.get(entry.series).copied();
    entries.sort_by_key(|entry| group_of(entry).unwrap_or(usize::MAX));
    headings
        .iter()
        .enumerate()
        .map(|(group, heading)| LegendSection { heading: heading.clone(), len: entries.iter().filter(|entry| group_of(entry) == Some(group)).count() })
        .filter(|section| section.len > 0)
        .collect()
}

/// The tick a color bar's numbers hang from, in the theme's axis tick look.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyTick {
    pub color: String,
    pub width: f64,
    pub length: f64,
}

impl KeyTick {
    pub fn of(style: &board_model::style::style::Style) -> Self {
        let ticks = &style.charts.axis.ticks.rest;
        Self { color: ticks.color.as_str().to_string(), width: ticks.width, length: ticks.length }
    }
}

/// `decide_legend_direction`: the authored direction, else horizontal along the top and bottom and vertical beside the plot.
pub fn runs_vertical(base: &LegendStyleBase, edge: LegendEdge) -> bool {
    match base.direction {
        Engine::Value(direction) => direction == LegendDirection::Vertical,
        Engine::Rule(Auto::Auto) => !matches!(edge, LegendEdge::Top | LegendEdge::Bottom),
    }
}

/// The placement for a chart of any family that draws a legend slot (every one but a kpi, table, spark bar and
/// callout, which are legendless, and a pie or donut, which is radial): the placement of the walked leaves, raising
/// `ERR-LEGEND-POSITION-UNSUPPORTED` for one no one draws, whether the legend is hidden or the chart colors nothing. A custom
/// chart has no style patch of its own, so only the board's leaves place it.
pub fn validated_placement(placed: &Placed) -> Result<Placement, Diagnostic> {
    let placement = match placed.chart {
        Chart::Custom(_) => {
            let position = &placed.scope().charts.key.legend.position;
            decide(&position.edge, &position.leaves, false, false)
        }
        _ => {
            let position = placed.legend()?.position;
            decide(&position.edge, &position.leaves, false, false)
        }
    };
    validate_cartesian_position(placement, placed.public_id)?;
    Ok(placement)
}

/// The values an authored `legend.values` makes a color bar label in place of the scale's own ticks, each token read as the
/// number d3's scale coerces it to (`NaN` when it is none).
pub fn authored_ends(base: &LegendStyleBase) -> Option<Vec<f64>> {
    base.values.as_ref().map(|tokens| tokens.iter().map(|token| crate::rows::js_string_to_number(token).unwrap_or(f64::NAN)).collect())
}

/// A legend drops its title when the style hides it, and so does a top legend that runs horizontally unless
/// one was authored.
pub fn hides_title(base: &LegendStyleBase, edge: LegendEdge, vertical: bool) -> bool {
    base.title.visible == Engine::Value(false) || (edge == LegendEdge::Top && !vertical && base.title.visible == Engine::Rule(Auto::Auto))
}

/// Case/separator-fold a legend token for alias matching: collapse `-`, `_`
/// and runs of whitespace to a single space, then lowercase, so
/// `net_revenue`, `Net-Revenue` and `net revenue` all fold to the same key.
///
/// Folds with `to_lowercase()`, not Python's `casefold()`, so the two
/// disagree where casefold expands a character: `straße` folds to
/// `strasse` in Python and stays `straße` here.
pub fn fold_legend_token(token: &str) -> String {
    let mut out = String::with_capacity(token.len());
    let mut last_was_sep = false;
    for c in token.chars() {
        if c == '-' || c == '_' || c.is_whitespace() {
            if !last_was_sep {
                out.push(' ');
            }
            last_was_sep = true;
        } else {
            out.push(c);
            last_was_sep = false;
        }
    }
    out.trim().to_lowercase()
}

/// The domain entry `token` names (`resolve_legend_values`' tiers), none when it matches nothing or more than one entry.
/// `aliases` is each entry's extra spellings.
fn resolve_token(token: &str, domain: &[&str], aliases: Option<&[&[&str]]>) -> Option<usize> {
    let alias_of = |idx: usize| aliases.map_or(&[][..], |spellings| spellings[idx]);
    if let Some(idx) = domain.iter().position(|entry| *entry == token) {
        return Some(idx);
    }
    let mut aliased = (0..domain.len()).filter(|&idx| alias_of(idx).contains(&token));
    if let (Some(idx), None) = (aliased.next(), aliased.next()) {
        return Some(idx);
    }
    let folded = fold_legend_token(token);
    let mut matches = (0..domain.len()).filter(|&idx| {
        fold_legend_token(domain[idx]) == folded
            || alias_of(idx).iter().any(|alias| !domain.contains(alias) && fold_legend_token(alias) == folded)
    });
    match (matches.next(), matches.next()) {
        (Some(idx), None) => Some(idx),
        _ => None,
    }
}

/// The tokens of `authored` that name no one entry of `domain`, in authored order, which the engine drops and warns of
/// (`resolve_legend_entries`' `unmatched`, `WARN-LEGEND-VALUES-UNRESOLVED`). `aliases` is each entry's extra spellings.
pub fn unresolved_values<'a>(authored: &'a [String], domain: &[&str], aliases: Option<&[&[&str]]>) -> Vec<&'a str> {
    authored.iter().map(String::as_str).filter(|token| resolve_token(token, domain, aliases).is_none()).collect()
}

/// `legend_values_unresolved`'s warning, the one builder every family raises it through: the authored tokens that name no one
/// entry of `domain` (`unresolved_values`), the domain as the legend lists it, `field` the color column (none for a wide fold).
pub fn unresolved_warning(chart_id: &str, authored: Option<&[String]>, domain: &[&str], aliases: Option<&[&[&str]]>, field: Option<&str>) -> Option<Diagnostic> {
    let unmatched = unresolved_values(authored?, domain, aliases);
    if unmatched.is_empty() {
        return None;
    }
    let values = unmatched.iter().map(|value| pyrepr::py_str_repr(value)).collect::<Vec<_>>().join(", ");
    let listed = if domain.is_empty() { "none configured".to_string() } else { domain.join(", ") };
    let path = diagnostic::ModelPath(["charts", chart_id, "style", "key", "legend", "values"].map(String::from).to_vec());
    let warning = diag::warn_legend_values_unresolved(chart_id, values, listed).at_path(path);
    Some(match field {
        Some(field) => warning.with_field(field),
        None => warning,
    })
}

/// A layer's share of a layered chart's legend domain.
pub struct LayerEntry<'a> {
    pub label: String,
    pub y: &'a str,
    /// `layer.legend`: a layer that opts out contributes nothing.
    pub legend: bool,
    /// The distinct values of the layer's own nominal `color:`, which stand in for its label.
    pub own_values: Option<Vec<String>>,
}

/// An overlay's shared scale as `legend_values_unresolved` rebuilds it: the base's contribution (`base`, its label and
/// y column, or the color values when the base is colored), then each opted-in layer's own values or its label, which also
/// answers to its raw y column and that column's default title (`layer_label_and_aliases`). Returns the domain and each entry's
/// spellings.
pub fn layered_domain(base: Vec<(String, Vec<String>)>, layers: &[LayerEntry<'_>], field_labels: &std::collections::HashMap<String, String>) -> Result<(Vec<String>, Vec<Vec<String>>), Diagnostic> {
    let (mut domain, mut spellings): (Vec<String>, Vec<Vec<String>>) = base.into_iter().unzip();
    for layer in layers.iter().filter(|layer| layer.legend) {
        if let Some(values) = &layer.own_values {
            for value in values {
                if !domain.contains(value) {
                    domain.push(value.clone());
                    spellings.push(Vec::new());
                }
            }
            continue;
        }
        let title = display_text::field_title(layer.y, field_labels).map_err(diag::err_internal)?;
        let aliases = vec![layer.label.clone(), layer.y.to_string(), title];
        match domain.iter().position(|entry| *entry == layer.label) {
            Some(at) => spellings[at] = aliases,
            None => {
                domain.push(layer.label.clone());
                spellings.push(aliases);
            }
        }
    }
    Ok((domain, spellings))
}

/// The base of a colorless overlay: its label and the spellings `layer_label_and_aliases` gives it.
pub fn colorless_base(label: &str, y: &str, field_labels: &std::collections::HashMap<String, String>) -> Result<(String, Vec<String>), Diagnostic> {
    let title = display_text::field_title(y, field_labels).map_err(diag::err_internal)?;
    Ok((label.to_string(), vec![label.to_string(), y.to_string(), title]))
}

/// Where an unlayered chart's legend series come from.
pub enum SeriesSource<'a> {
    /// The plain `color:` column: its distinct values, sorted.
    Color { field: &'a str, rows: &'a [serde_json::Map<String, serde_json::Value>] },
    /// A wide chart's series: its measures (the labels they paint), each crossed with the `color:` dimension's values where one is authored.
    Wide { measures: &'a [String], dimension: Option<&'a str>, rows: &'a [serde_json::Map<String, serde_json::Value>], field_labels: &'a std::collections::HashMap<String, String> },
}

/// A wide chart's legend entries in the order the legend lists them: each series' shown label and the raw name it also answers to
/// (`wide_series_names`, shown by `wide_series_display`).
pub fn wide_entries(measures: &[String], dimension: Option<&str>, rows: &[serde_json::Map<String, serde_json::Value>], field_labels: &std::collections::HashMap<String, String>) -> Result<Vec<(String, String)>, Diagnostic> {
    let labels = display_text::wide_measure_labels(measures, field_labels).map_err(diag::err_internal)?;
    Ok(crate::wide::wide_series_names(measures, dimension, rows).into_iter().map(|raw| (crate::wide::wide_series_display(&raw, &labels.labels), raw)).collect())
}

/// An unlayered chart's warning, the one law the bind of a chart the engine refuses reads: the
/// authored `legend.values` against the series the legend lists (`wide_series_names`, shown by `wide_series_display`, each answering to its raw name).
pub fn series_warning(chart_id: &str, authored: &[String], source: &SeriesSource<'_>) -> Result<Option<Diagnostic>, Diagnostic> {
    match source {
        SeriesSource::Wide { measures, dimension, rows, field_labels } => {
            let entries = wide_entries(measures, *dimension, rows, field_labels)?;
            let names: Vec<&str> = entries.iter().map(|(shown, _)| shown.as_str()).collect();
            let sets: Vec<Vec<&str>> = entries.iter().map(|(_, raw)| vec![raw.as_str()]).collect();
            let slices: Vec<&[&str]> = sets.iter().map(Vec::as_slice).collect();
            Ok(unresolved_warning(chart_id, Some(authored), &names, Some(&slices), None))
        }
        SeriesSource::Color { field, rows } => {
            let domain = crate::rows::color_domain_of(*rows, field);
            let names: Vec<&str> = domain.iter().map(String::as_str).collect();
            Ok(unresolved_warning(chart_id, Some(authored), &names, None, Some(field)))
        }
    }
}

/// What a layered chart's `legend_values_unresolved` warning reads of its base.
pub struct LayeredBase<'a> {
    pub chart_id: &'a str,
    /// The base's `color:` column and its values, none for a colorless base.
    pub color: Option<(&'a str, Vec<String>)>,
    /// A list `y:` base's series, each its shown label and the raw name it also answers to (`wide_entries`): they stand in for the colorless
    /// base's single entry.
    pub wide: Option<Vec<(String, String)>>,
    /// The base series' own name and y column, which name a colorless base.
    pub name: &'a str,
    pub y: &'a str,
    /// The engine builds a shared color scale only over a quantitative base y: over any other the layers add nothing to it, and a
    /// colorless base has none.
    pub quantitative_y: bool,
}

/// A layered chart's warning, the one law the drawn bars, lines and scatter and the refused path read: the base's color values (sorted, as
/// `distinct_series_values` lists them) or its label, then each opted-in layer's own values or label (`layered_domain`).
pub fn layered_warning(base: &LayeredBase<'_>, authored: Option<&[String]>, layers: &[LayerEntry<'_>], field_labels: &std::collections::HashMap<String, String>) -> Result<Option<Diagnostic>, Diagnostic> {
    let entries: &[LayerEntry<'_>] = if base.quantitative_y { layers } else { &[] };
    let (shared, field) = match (&base.wide, &base.color) {
        (Some(entries), _) if base.quantitative_y => (entries.iter().map(|(shown, raw)| (shown.clone(), vec![raw.clone()])).collect(), None),
        (_, Some((field, values))) => {
            let mut sorted = values.clone();
            sorted.sort();
            (sorted.into_iter().map(|value| (value, Vec::new())).collect(), Some(*field))
        }
        (_, None) if base.quantitative_y => (vec![colorless_base(base.name, base.y, field_labels)?], Some(base.y)),
        (_, None) => return Ok(None),
    };
    let (domain, spellings) = layered_domain(shared, entries, field_labels)?;
    Ok(spelled_warning(base.chart_id, authored, &domain, &spellings, field))
}

/// [`unresolved_warning`] over a domain that carries its own spellings (`layered_domain`'s result).
pub fn spelled_warning(chart_id: &str, authored: Option<&[String]>, domain: &[String], spellings: &[Vec<String>], field: Option<&str>) -> Option<Diagnostic> {
    let names: Vec<&str> = domain.iter().map(String::as_str).collect();
    let sets: Vec<Vec<&str>> = spellings.iter().map(|set| set.iter().map(String::as_str).collect()).collect();
    let slices: Vec<&[&str]> = sets.iter().map(Vec::as_slice).collect();
    unresolved_warning(chart_id, authored, &names, Some(&slices), field)
}

/// The entry order for an authored `legend.values` (after the dedupe and the
/// nothing-matched fallback): indices into `domain` in authored order. A
/// token takes the domain entry it spells exactly, else the one entry whose
/// alias it spells exactly, else the one entry it folds to
/// (`fold_legend_token`); a token matching nothing, or more than one entry at
/// its tier, is dropped, never guessed. When no token resolves the whole
/// domain keeps its own order. `authored` is never empty here (an explicit
/// `values: []` draws a title-only legend, which callers handle before this).
///
/// `aliases`, when given, is one extra spelling per `domain` entry (a wide
/// fold's raw measure name for its humanized label, `wide_legend_aliases`);
/// an alias spelling another entry's own name never resolves to this one.
pub fn resolve_legend_values(
    authored: &[String],
    domain: &[&str],
    aliases: Option<&[&str]>,
) -> Vec<usize> {
    let sets: Option<Vec<&[&str]>> = aliases.map(|spellings| spellings.iter().map(std::slice::from_ref).collect());
    let mut resolved: Vec<usize> = Vec::new();
    for token in authored {
        if let Some(idx) = resolve_token(token, domain, sets.as_deref()).filter(|idx| !resolved.contains(idx)) {
            resolved.push(idx);
        }
    }
    if resolved.is_empty() {
        (0..domain.len()).collect()
    } else {
        resolved
    }
}

/// The domain entries a legend lists, in order, under the chart's authored `legend.values`: the whole domain
/// where none is authored, none for an explicit `values: []` (a title-only legend), else
/// [`resolve_legend_values`] (`aliases`: a wide fold's raw measure names).
pub fn legend_order(authored: Option<&[String]>, domain: &[&str], aliases: Option<&[&str]>) -> Vec<usize> {
    match authored {
        None => (0..domain.len()).collect(),
        Some([]) => Vec::new(),
        Some(authored) => resolve_legend_values(authored, domain, aliases),
    }
}

/// A stacked bar's legend series under an authored `legend.values`: the indices of `order` (the stack's own order
/// as the legend reads it), narrowed and ordered by the values as [`resolve_legend_values`] reads them, a
/// wide fold's `painted` label answering to its raw name. An empty list keeps the whole order: only a layered
/// chart, whose entries are [`legend_order`]'s, draws a title-only legend.
pub fn stacked_legend_order(authored: Option<&[String]>, order: &[&str], painted: &[&str]) -> Vec<usize> {
    match authored {
        Some(authored) if !authored.is_empty() => resolve_legend_values(authored, order, Some(painted)),
        _ => (0..order.len()).collect(),
    }
}

/// A grouped bar's legend order under an authored `legend.values`: `domain` (alphabetical, the Vega-Lite default)
/// unless the values are a full reordering of it (same members, an exact or `fold_legend_token`-folded spelling of the
/// entry or its `painted` label, in another order), which then wins outright. A value naming no one entry, or a
/// subset of the domain, leaves the domain's order and drops nothing: a curated subset is never a usable
/// domain here (`bar.py`'s `not unmatched and sorted(resolved) == sorted(series)` gate).
pub fn grouped_legend_order(authored: Option<&[String]>, domain: &[&str], painted: &[&str]) -> Vec<usize> {
    let natural: Vec<usize> = (0..domain.len()).collect();
    let Some(authored) = authored else { return natural };
    let mut resolved: Vec<usize> = Vec::with_capacity(authored.len());
    for token in authored {
        let exact = (0..domain.len()).find(|&idx| domain[idx] == token || painted[idx] == token);
        let folded = fold_legend_token(token);
        let mut folds = (0..domain.len()).filter(|&idx| fold_legend_token(domain[idx]) == folded || fold_legend_token(painted[idx]) == folded);
        let hit = exact.or(match (folds.next(), folds.next()) {
            (Some(idx), None) => Some(idx),
            _ => None,
        });
        match hit {
            Some(idx) if !resolved.contains(&idx) => resolved.push(idx),
            Some(_) => {}
            None => return natural,
        }
    }
    let mut sorted = resolved.clone();
    sorted.sort_unstable();
    if sorted == natural { resolved } else { natural }
}

/// Vega's default `symbolLimit` (`VEGA_LEGEND_SYMBOL_LIMIT`): the entries a legend lists before it folds the rest.
pub const SYMBOL_LIMIT: usize = 30;

/// `symbolLimit`: vega-encode's `LegendEntries` keeps the first `limit - 1` of `count` entries and
/// folds the rest into one "+N more" note, which draws no swatch of its own. `None` where
/// the entries fit.
pub fn fold_symbol_limit(count: usize, limit: usize) -> Option<(usize, String)> {
    (limit > 0 && count > limit).then(|| (limit - 1, more_note(count - (limit - 1))))
}

/// The note that stands for `hidden` entries a legend or an endpoint rail has no room to list.
pub fn more_note(hidden: usize) -> String {
    format!("+{hidden} more")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No `legend.values` keeps the domain's order, `[]` lists nothing, and a
    /// list resolves through `resolve_legend_values`.
    #[test]
    fn a_legend_order_is_the_domain_nothing_or_the_resolved_values() {
        let domain = ["a", "b", "c"];
        assert_eq!(legend_order(None, &domain, None), [0, 1, 2]);
        assert_eq!(legend_order(Some(&[]), &domain, None), Vec::<usize>::new());
        assert_eq!(legend_order(Some(&["c".to_string(), "A".to_string()]), &domain, None), [2, 0]);
    }

    /// `resolve_legend_entries`' two tiers: the exact spelling, else the one
    /// folded match; an unmatched or ambiguous token drops; nothing resolving
    /// leaves the domain's own order.
    #[test]
    fn authored_values_resolve_exact_then_folded_and_drop_what_does_not_match() {
        let domain = ["Net Revenue", "Net-Revenue 2", "Tools"];
        let authored = |tokens: &[&str]| tokens.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        let resolve = |tokens: &[&str]| resolve_legend_values(&authored(tokens), &domain, None);
        assert_eq!(resolve(&["Tools", "net_revenue"]), [2, 0]);
        assert_eq!(resolve(&["tools", "Tools", "nothing"]), [2]);
        // "net revenue 2" folds to exactly one entry; "net-revenue" to the
        // first only, so each resolves.
        assert_eq!(resolve_legend_values(&authored(&["net revenue 2"]), &domain, None), [1]);
        // Nothing resolves: the whole domain, in its own order.
        assert_eq!(resolve_legend_values(&authored(&["x", "y"]), &domain, None), [0, 1, 2]);
        // Two entries folding to one key make the token ambiguous: dropped.
        assert_eq!(resolve_legend_values(&authored(&["a b"]), &["A-B", "a_b"], None), [0, 1]);
    }

    /// A wide fold's raw measure name resolves to its humanized entry
    /// (`wide_legend_aliases`); an alias two entries share, or one that spells
    /// another entry's own name, resolves to neither.
    #[test]
    fn authored_values_resolve_an_alias_after_the_exact_spelling() {
        let authored = |tokens: &[&str]| tokens.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        let domain = ["growth %", "total cost"];
        let aliases: &[&str] = &["growth_pct", "total_cost"];
        let resolve =
            |tokens: &[&str]| resolve_legend_values(&authored(tokens), &domain, Some(aliases));
        assert_eq!(resolve(&["growth_pct", "total cost"]), [0, 1]);
        assert_eq!(resolve(&["total_cost", "growth %"]), [1, 0]);
        assert_eq!(resolve(&["Total-Cost"]), [1]);
        assert_eq!(resolve(&["growth pct"]), [0]);
        let shared: &[&str] = &["x", "x"];
        assert_eq!(resolve_legend_values(&authored(&["x"]), &domain, Some(shared)), [0, 1]);
        let stolen: &[&str] = &["total cost", "total_cost"];
        assert_eq!(resolve_legend_values(&authored(&["total cost"]), &domain, Some(stolen)), [1]);
        assert_eq!(resolve_legend_values(&authored(&["total-cost"]), &domain, Some(stolen)), [1]);
    }
}
