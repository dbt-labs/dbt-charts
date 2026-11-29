//! What a table derives from its chart and rows before any size is known: columns
//! resolved against the rows, cells formatted, the per-column demand scans and
//! the pivot reshape. Per-row styles, links and glyphs resolve in `lay_out`.
//! `bind` is the entry point.

use crate::families::color_scale::nice_domain;
use d3rs::color::{format_hex, interpolate_rgb, piecewise, Color, Rgb};
use super::sanitize_color;
use ::bind::table::sanitized_color;
use super::svg_font_family;
use super::text_format;
use super::column_type;
use super::Blank;
use super::BoardFormats;
use super::Bound;
use super::Cell;
use super::Chart;
use super::ColConfig;
use super::ColMeta;
use super::Drawn;
use super::EmptyResolved;
use super::Look;
use super::PivotLeaf;
use super::Resolved;
use super::Rows;
use super::RowRole;
use super::RowRules;
use super::RuleOverrides;
use super::Source;
use super::SuffixMode;
use super::WhenRule;
use crate::conditional;
use crate::conditional::coerce_numeric_cell;
use super::BOARD_FORMATS;
use super::NULL_DISPLAY;
use super::VALID_FONT_WEIGHTS;
use ::bind::table_conditional::{apply_glyph_keys, glyph_possible as glyph_possible_in, glyph_run, resolve_glyph};
use column_types::{ColumnType, ColumnTypes};
use ::bind::table_numeral::{is_date_lane, is_date_text, wants_tabular_font};
use diagnostic::codes;
use crate::common::format_kpi_parts;
use crate::common::KpiParts;
use crate::common::py_rstrip;
use crate::common::FormatParts;
use crate::common::{Notation, Repeat, ResolvedFormat};
use crate::common::PartsOptions;
use crate::common::ScaleTarget;
use crate::common::ScaledColumn;
use diagnostic::py_str;
use diagnostic::Diagnostic;
use ::bind::table_dates;
pub(super) use ::bind::table::resolve_row_roles;
use ::bind::table_pivot::{authored_spanner_level, pivot_for, PivotFields};
use ::bind::table_pivot::{PivotLevel, PivotResult, PIVOT_LEAF_SEP};
use crate::Payload;
use crate::TonesStyle;
use d3rs::py_float::float_repr;
use d3rs::py_str::is_py_space;
use d3rs::py_str::is_py_word;
use serde::Deserialize;
use serde_json::json;
use serde_json::Value;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

/// What the board redefined `name` to (`style.formats`), if it did.
pub(super) fn board_alias_format(name: &str) -> Result<Option<ResolvedFormat>, String> {
    BOARD_FORMATS.with(|slot| {
        slot.borrow()
            .0
            .get(name)
            .map(|alias| {
                Deserialize::deserialize(alias)
                    .map_err(|e| format!("table: board format {name:?}: {e}"))
            })
            .transpose()
    })
}

/// The board's plain-digit sibling of each adaptive member
/// (`board_style.sub_unit_specs`); `None` outside a payload scope.
pub(super) fn board_sub_unit_specs() -> Option<BTreeMap<String, String>> {
    BOARD_FORMATS.with(|slot| slot.borrow().1.clone())
}

/// The spec the board redefined `name` to.
pub(super) fn board_alias(name: &str) -> Result<Option<String>, String> {
    Ok(board_alias_format(name)?.map(|format| format.spec))
}

/// A column's symbol mode: its format's `repeat`, else the table's
/// (`column_symbol_mode`, `compile/format.py:488`). The one read of a column
/// `repeat`, shared by the prefix/unit lane and the shared-scale magnitude
/// word gate.
pub(super) fn column_symbol_mode<'a>(format: Option<&ResolvedFormat>, table_mode: &'a str) -> &'a str {
    match format.and_then(|f| f.repeat.map(Repeat::as_str)) {
        None => table_mode,
        Some("anchor") => "anchors",
        Some(_) => "all",
    }
}

/// `font_weight_as_css` (theme/board.py): a whole-number JSON float prints
/// as its bare integer string ("700"), a fractional one prints via Rust's
/// own `Display` (matching Python's `str(w)`), a JSON string passes
/// through unchanged.
pub(crate) fn font_weight_as_css(w: &Value) -> String {
    match w {
        Value::String(s) => s.clone(),
        Value::Number(n) => {
            let f = n.as_f64().unwrap_or(0.0);
            if f.fract() == 0.0 {
                format!("{}", f as i64)
            } else {
                float_repr(f)
            }
        }
        _ => String::new(),
    }
}

/// Merge one matched (or default) rule's style keys
/// into `result`, last-match-wins per key. A rule that sets `glyph` clears
/// any `glyph_color` an earlier rule left behind — a later rule swapping
/// the glyph without naming its own color must not inherit the previous
/// rule's ink; it leaves `tone_color` alone, so a derived tone survives a
/// later glyph-only rule. `tone` supplies `tone_color`, and `glyph_color`
/// only when the rule didn't set `glyph_color` itself, resolved when `tones` is present;
/// `tones` absent is a by-design SKIP here (
/// comment: "a reachable, by-design skip"), never an error — a caller that
/// actually needs the resolved color reads
/// `RuleOverrides::tone_needs_board_tones` and refuses itself
/// (`resolve_cell_style`).
pub(super) fn apply_rule_outputs(
    rule: &WhenRule,
    result: &mut RuleOverrides,
    tones: Option<&TonesStyle>,
) -> Result<(), String> {
    if let Some(bg) = &rule.background {
        result.background = Some(bg.clone());
    }
    if let Some(font) = &rule.font {
        if let Some(c) = &font.color {
            result.color = Some(c.clone());
        }
        if let Some(w) = &font.weight {
            result.weight = Some(font_weight_as_css(w));
        }
        if let Some(s) = &font.style {
            result.style = Some(s.clone());
        }
        if let Some(d) = &font.decoration {
            result.decoration = Some(d.clone());
        }
    }
    let mut tone_hex = None;
    if let (None, Some(tone)) = (&rule.glyph_color, &rule.tone) {
        match tones {
            Some(tones) => {
                tone_hex = Some(
                    tones
                        .resolve(tone)
                        .ok_or_else(|| format!("conditional rule tone '{tone}' not recognized"))?,
                );
            }
            None => result.tone_needs_board_tones = true,
        }
    }
    apply_glyph_keys(
        &mut result.glyph,
        &mut result.glyph_color,
        rule.glyph.as_deref(),
        rule.glyph_color.as_deref(),
        tone_hex,
    );
    if let Some(hex) = tone_hex {
        result.tone_color = Some(hex.to_string());
    }
    Ok(())
}

/// `resolve_conditional_styles`: every non-default rule that matches
/// contributes (last-match-wins per key); a trailing `default: true` rule
/// fires only when nothing else matched. Empty `rules` short-circuits to
/// "no overrides", same as production's `if not when_rules: return {}`.
pub(crate) fn resolve_conditional_styles(
    rules: &[WhenRule],
    column: &str,
    value: Option<&Value>,
    tones: Option<&TonesStyle>,
) -> Result<RuleOverrides, Diagnostic> {
    let mut result = RuleOverrides::default();
    for rule in conditional::matching(rules, |r| &r.predicate, column, value)? {
        apply_rule_outputs(rule, &mut result, tones)?;
    }
    Ok(result)
}

/// What `style.row.conditional` sets on `column`'s cell of `row`: every matching rule applies,
/// the later winning per key, and a rule's patch for this cell beats its row-level paint.
/// Names that match a column of the row (`background`, `font.color`, `font.weight`) read that
/// row's value, as a column's static paint does.
pub(super) fn resolve_row_cell_style(
    rules: &RowRules,
    column: &str,
    row: &serde_json::Map<String, Value>,
    tones: Option<&TonesStyle>,
) -> Result<RuleOverrides, Diagnostic> {
    let mut paint = RuleOverrides::default();
    let mut cell = RuleOverrides::default();
    for (tested, column_rules) in rules {
        let value = row.get(tested).filter(|v| !v.is_null());
        for rule in conditional::matching(column_rules, |r| &r.row.predicate, tested, value)? {
            apply_rule_outputs(&rule.row, &mut paint, tones)?;
            if let Some(patch) = rule.cell(column) {
                apply_rule_outputs(patch, &mut cell, tones)?;
            }
        }
    }
    let resolved = |own: Option<String>, under: Option<String>| own.or(under);
    let mut merged = RuleOverrides {
        background: resolved(cell.background, paint.background),
        color: resolved(cell.color, paint.color),
        weight: resolved(cell.weight, paint.weight),
        style: resolved(cell.style, paint.style),
        decoration: resolved(cell.decoration, paint.decoration),
        glyph: cell.glyph,
        glyph_color: cell.glyph_color,
        tone_color: cell.tone_color,
        tone_needs_board_tones: cell.tone_needs_board_tones || paint.tone_needs_board_tones,
    };
    merged.background = merged
        .background
        .and_then(|spec| resolve_style_input(&spec, row))
        .and_then(|raw| sanitized_color(&raw));
    merged.color = merged
        .color
        .and_then(|spec| resolve_style_input(&spec, row))
        .and_then(|raw| sanitized_color(&raw));
    merged.weight = merged
        .weight
        .and_then(|spec| resolve_style_input(&spec, row))
        .filter(|w| VALID_FONT_WEIGHTS.contains(&w.as_str()));
    Ok(merged)
}

/// `resolve_cell_glyph_from_overrides`: a matched rule's `glyph` wins
/// (with its own `glyph_color`, possibly `None`), then a row rule's patch for the cell;
/// otherwise the column's static `glyph`/`glyph_color`. `tones` is `None` here — glyph-only
/// callers (the measurement sites) never need a tone-resolved color,
/// only the glyph string itself.
pub(super) fn resolve_cell_glyph(
    col: &ColMeta,
    row: &serde_json::Map<String, Value>,
    value: Option<&Value>,
) -> Result<Option<String>, Diagnostic> {
    let overrides = resolve_conditional_styles(&col.when_rules, &col.name, value, None)
        .map_err(|e| e.in_context("table"))?;
    if overrides.glyph.is_some() {
        return Ok(overrides.glyph);
    }
    let row_style = resolve_row_cell_style(&col.row_rules, col.name.as_str(), row, None)
        .map_err(|e| e.in_context("table"))?;
    Ok(row_style.glyph.or_else(|| col.cfg.glyph.clone()))
}

/// Cheap gate ahead of the
/// per-cell `resolve_cell_glyph` call, which otherwise evaluates every
/// `when` rule against every sampled value at each of this file's five
/// glyph-aware measurement sites.
pub(super) fn glyph_possible(col: &ColMeta) -> bool {
    glyph_possible_in(
        col.cfg.glyph.is_some(),
        col.when_rules.iter().any(|rule| rule.glyph.is_some()),
        col.row_rules
            .values()
            .flatten()
            .any(|rule| rule.cell(&col.name).is_some_and(|patch| patch.glyph.is_some())),
    )
}

/// A cell's glyph run composed in front of `rendered`: the string every
/// glyph-aware measurement site measures ("every width measurement composes this
/// in front of the cell text"). The other, additive shape (`glyph width + widest
/// token width`, summed separately rather than concatenated) belongs to
/// `column_inputs`' word floors, which compose it locally instead.
pub(super) fn cell_text_with_glyph(
    col: &ColMeta,
    row: &serde_json::Map<String, Value>,
    raw_value: Option<&Value>,
    rendered: &str,
) -> Result<String, Diagnostic> {
    if !glyph_possible(col) {
        return Ok(rendered.to_string());
    }
    let glyph = resolve_cell_glyph(col, row, raw_value)?;
    Ok(format!("{}{rendered}", glyph_run(glyph.as_deref())))
}

pub(super) fn expand_hex(c: &str) -> String {
    let h = c.trim_start_matches('#');
    if h.len() == 3 {
        let mut out = String::with_capacity(7);
        out.push('#');
        for ch in h.chars() {
            out.push(ch);
            out.push(ch);
        }
        out
    } else {
        format!("#{h}")
    }
}

/// `_parse_hex` over `_expand_hex`: a `#rgb` or `#rrggbb` stop, which production's `int(h[0:2], 16)` raises on
/// when it is anything else.
fn parse_stop(c: &str) -> Result<Rgb, String> {
    d3rs::color::parse_hex(&expand_hex(c)).ok_or_else(|| format!("table: scale palette stop {c:?} is not a #rgb or #rrggbb color"))
}

/// `_lerp_color` along the whole of `stops` (the palette, or one diverging arm) at `t`: production's
/// `segment = t * n_segments; i = min(int(segment), n_segments - 1)` is d3's `piecewise(interpolateRgb)`, and its
/// `int(a + (b - a) * t + 0.5)` is `Math.round` for the non-negative channels here.
fn lerp_stops(stops: &[Rgb], t: f64) -> Result<String, String> {
    let mixed = piecewise(interpolate_rgb, stops, t).map_err(|e| format!("table: scale palette {e}"))?;
    Ok(format_hex(Color::opaque(mixed)))
}

/// `resolve_palette_stops`: an inline literal hex list passes through; a
/// named palette's baked `resolved_stops` is used otherwise. Refuses a
/// named-palette scheme with no baked stops (a caller bug in production,
/// per `resolve_palette_stops`'s own docstring — reachable here only from a
/// hand-built payload).
pub(crate) fn resolve_palette_stops(target: &ScaleTarget) -> Result<Vec<String>, String> {
    if let Value::Array(items) = &target.palette {
        if items.is_empty() {
            return Err("table: scale palette must not be empty".into());
        }
        return items
            .iter()
            .map(|v| {
                v.as_str()
                    .map(String::from)
                    .ok_or_else(|| "table: scale palette entry is not a string".to_string())
            })
            .collect();
    }
    match &target.resolved_stops {
        Some(stops) if !stops.is_empty() => Ok(stops.clone()),
        _ => Err("table: scale palette without resolved stops not supported".into()),
    }
}

/// `resolve_hinge`: `None` for sequential; a degenerate domain (`lo == hi`)
/// falls back to sequential regardless of what was authored; an explicit
/// float short-circuits; `"auto"` runs the zero-crossing → percent-crosses-
/// one → midpoint decision tree.
pub(crate) fn resolve_hinge(
    hinge: Option<&Value>,
    lo: f64,
    hi: f64,
    col_format: Option<&str>,
) -> Option<f64> {
    let hinge = hinge?;
    if lo == hi {
        return None;
    }
    if let Some(f) = hinge.as_f64() {
        return Some(f);
    }
    if hinge.as_str() != Some("auto") {
        return None;
    }
    if lo < 0.0 && 0.0 <= hi {
        return Some(0.0);
    }
    let is_percent = col_format.is_some_and(|f| f.contains('%'));
    if is_percent && lo < 1.0 && 1.0 < hi {
        return Some(1.0);
    }
    Some((lo + hi) / 2.0)
}

/// `diverging_arm_denominators`: the distance each arm's ramp runs over, one
/// shared wider-arm width when asymmetric.
pub(crate) fn arm_denominators(pivot: f64, (lo, hi): (f64, f64), asymmetric: bool) -> (f64, f64) {
    let (neg, pos) = (pivot - lo, hi - pivot);
    if asymmetric {
        let wider = neg.max(pos).max(1e-12);
        return (wider, wider);
    }
    (neg.max(1e-12), pos.max(1e-12))
}

/// `interpolate_scale_color`: sequential (`hinge: None`) linearly
/// interpolates the whole palette across `[min_val, max_val]`; diverging
/// splits the (odd-length, >= 3 stop) palette at its middle stop and maps
/// each side of `hinge` onto its own arm, `arm_mode` deciding whether the
/// two arms share one intensity unit (`asymmetric`, the longer arm) or each
/// stretches fully to its own extreme (`symmetric`).
pub(crate) fn interpolate_scale_color(
    value: f64,
    min_val: f64,
    max_val: f64,
    palette: &[String],
    hinge: Option<f64>,
    arm_mode: &str,
) -> Result<String, String> {
    let palette: Vec<Rgb> = palette.iter().map(|c| parse_stop(c)).collect::<Result<_, _>>()?;
    let Some(hinge) = hinge else {
        if min_val == max_val {
            return Ok(format_hex(Color::opaque(palette[palette.len() / 2])));
        }
        let t = ((value - min_val) / (max_val - min_val)).clamp(0.0, 1.0);
        return lerp_stops(&palette, t);
    };
    if palette.len() < 3 || palette.len().is_multiple_of(2) {
        return Err(format!(
            "table: diverging palette must have an odd number of stops >= 3, got {}",
            palette.len()
        ));
    }
    let hinge = hinge.clamp(min_val, max_val);
    let (neg_denom, pos_denom) =
        arm_denominators(hinge, (min_val, max_val), arm_mode == "asymmetric");
    let mid = palette.len() / 2;
    let mut neg_stops: Vec<Rgb> = palette[..=mid].to_vec();
    neg_stops.reverse();
    let pos_stops: Vec<Rgb> = palette[mid..].to_vec();
    let clamped = value.clamp(min_val, max_val);
    if clamped <= hinge {
        lerp_stops(&neg_stops, ((hinge - clamped) / neg_denom).clamp(0.0, 1.0))
    } else {
        lerp_stops(&pos_stops, ((clamped - hinge) / pos_denom).clamp(0.0, 1.0))
    }
}

/// `compute_scale_domain`: explicit `min`/`max` win outright; otherwise the
/// domain is `rows`' own numeric extent over `fields` (`(0, 1)` when no row
/// has a numeric value — production's "no numerics" fallback). `rows` must
/// already exclude summary/total rows (`scale_rows` in production — a
/// grand-total value would otherwise skew the gradient toward one end).
pub(crate) fn compute_scale_domain(
    rows: &[&serde_json::Map<String, Value>],
    fields: &[impl AsRef<str>],
    min: Option<f64>,
    max: Option<f64>,
) -> (f64, f64) {
    if let (Some(lo), Some(hi)) = (min, max) {
        return (lo, hi);
    }
    let values: Vec<f64> = rows
        .iter()
        .flat_map(|r| fields.iter().map(move |f| coerce_numeric_cell(r.get(f.as_ref()))))
        .flatten()
        .collect();
    if values.is_empty() {
        return (min.unwrap_or(0.0), max.unwrap_or(1.0));
    }
    let lo = min.unwrap_or_else(|| values.iter().cloned().fold(f64::INFINITY, f64::min));
    let hi = max.unwrap_or_else(|| values.iter().cloned().fold(f64::NEG_INFINITY, f64::max));
    (lo, hi)
}

/// `resolve_table_style_value`: a spec naming a row field
/// takes that row's value (null or empty is no value), anything else is the
/// literal.
pub(super) fn resolve_style_input(
    spec: &str,
    row: &serde_json::Map<String, Value>,
) -> Option<String> {
    match row.get(spec) {
        None => Some(spec.to_string()),
        Some(Value::Null) => None,
        Some(Value::String(s)) if s.is_empty() => None,
        Some(v) => Some(py_str(v)),
    }
}

/// A column's static `font.color` and `font.weight` for one row: each resolves column-ID-first like `background`. The color is `None`
/// when unauthored or unusable (the caller keeps the body color — the branch is
/// taken either way, so the link color never shows through); the weight is
/// `None` unless it resolves to a valid CSS weight.
pub(super) fn column_font_lanes(
    col: &ColMeta,
    row: &serde_json::Map<String, Value>,
) -> (Option<String>, Option<String>) {
    let Some(font) = &col.cfg.font else {
        return (None, None);
    };
    let color = font
        .color
        .as_deref()
        .filter(|c| !c.is_empty())
        .and_then(|spec| resolve_style_input(spec, row))
        .and_then(|raw| sanitized_color(&raw));
    let weight = font
        .weight
        .as_ref()
        .filter(|w| !matches!(w, Value::Null) && !matches!(w, Value::String(s) if s.is_empty()))
        .and_then(|w| resolve_style_input(&font_weight_as_css(w), row))
        .filter(|w| VALID_FONT_WEIGHTS.contains(&w.as_str()));
    (color, weight)
}

/// `resolve_cell_conditional_styles` + the outer `overrides` call
/// The scale layer (skipped for a summary/total row,
/// `null_color` on a null value, the interpolated color on a numeric one)
/// supplies the base `background`; a matching when-rule then overrides
/// `background`/`color`/`weight`/`style`/`decoration` on top (over the
/// column's own static `style`/`decoration`), and supplies
/// `glyph`/`glyph_color` unconditionally (production's `resolve_cell_glyph_
/// from_overrides` always reads the WITH-tones `overrides`, never the
/// scale-path's own tones-less recomputation — see this file's module doc
/// for why one call covers both). One evaluation path, so both paint sites
/// (the numeric lane and the text cell) and this file's two glyph-only
/// measurement sites (via `resolve_cell_glyph`, tones-free) agree.
pub(super) fn resolve_cell_style(
    col: &ColMeta,
    row: &serde_json::Map<String, Value>,
    value: Option<&Value>,
    scale_rows: &[&serde_json::Map<String, Value>],
    row_role: RowRole,
    tones: Option<&TonesStyle>,
) -> Result<RuleOverrides, Diagnostic> {
    // With a scale the column's static fill and ink are read unresolved
    // (`resolve_cell_conditional_styles`): a field reference is no color there.
    // Without one the fill resolves per row and the ink is `column_font_lanes`'.
    let scale = col.cfg.scale.as_ref();
    let mut background: Option<String> =
        col.cfg.background.as_deref().and_then(|spec| match scale {
            Some(_) => sanitized_color(spec),
            None => resolve_style_input(spec, row).and_then(|raw| sanitized_color(&raw)),
        });
    let mut scaled_color: Option<String> = scale
        .and_then(|_| col.cfg.font.as_ref()?.color.as_deref())
        .and_then(sanitized_color);
    // Row rules sit over the static paint and under the scale and the column's own rules.
    let row_style = resolve_row_cell_style(&col.row_rules, col.name.as_str(), row, tones)
        .map_err(|e| e.in_context("table"))?;
    if row_style.tone_needs_board_tones {
        return Err("table: conditional rule tone with no board tones".into());
    }
    if row_style.background.is_some() {
        background.clone_from(&row_style.background);
    }
    if row_style.color.is_some() {
        scaled_color.clone_from(&row_style.color);
    }
    if let Some(scale) = scale.filter(|_| !is_summary_role(row_role) && !col.is_total_leaf()) {
        for (target, slot) in [
            (scale.background.as_ref(), &mut background),
            (scale.color.as_ref(), &mut scaled_color),
        ] {
            let Some(target) = target else { continue };
            match value {
                None => {
                    if target.null_color.is_some() {
                        *slot = target.null_color.clone();
                    }
                }
                Some(v) => {
                    if let Some(num) = coerce_numeric_cell(Some(v)) {
                        let bounds = target.domain.unwrap_or_default();
                        let raw = compute_scale_domain(
                            scale_rows,
                            col.scale_fields(),
                            bounds.min,
                            bounds.max,
                        );
                        let (lo, hi) = nice_domain(bounds.min, bounds.max, target.nice.unwrap_or(false), raw);
                        let palette = resolve_palette_stops(target)?;
                        let col_format = col
                            .cfg
                            .format
                            .as_ref()
                            .map(|f| f.spec.as_str())
                            .map(|f| crate::common::predefined_number_spec(f).unwrap_or(f));
                        let hinge = resolve_hinge(target.hinge.as_ref(), raw.0, raw.1, col_format);
                        *slot = Some(interpolate_scale_color(
                            num,
                            lo,
                            hi,
                            &palette,
                            hinge,
                            &target.arm_mode,
                        )?);
                    }
                }
            }
        }
    }

    let overrides = resolve_conditional_styles(&col.when_rules, &col.name, value, tones)
        .map_err(|e| e.in_context("table"))?;
    // The one caller that actually paints `glyph_color` — a matched tone
    // rule that needed board tones and had none is a genuinely malformed
    // payload here (production's own `tones` is a required board field,
    // never structurally absent at a real render), unlike a glyph-only
    // caller (`resolve_cell_glyph`), which never even looks at this flag.
    if overrides.tone_needs_board_tones {
        return Err("table: conditional rule tone with no board tones".into());
    }
    if overrides.background.is_some() {
        background = overrides.background;
    }
    let static_font = col.cfg.font.as_ref();
    let (glyph, glyph_color) = resolve_glyph(
        (overrides.glyph, overrides.glyph_color),
        (row_style.glyph, row_style.glyph_color),
        (col.cfg.glyph.clone(), col.cfg.glyph_color.clone()),
    );

    Ok(RuleOverrides {
        background,
        color: overrides.color.or(scaled_color),
        weight: overrides.weight.or(row_style.weight),
        style: overrides
            .style
            .or(row_style.style)
            .or_else(|| static_font.and_then(|f| f.style.clone())),
        decoration: overrides
            .decoration
            .or(row_style.decoration)
            .or_else(|| static_font.and_then(|f| f.decoration.clone())),
        glyph,
        glyph_color,
        tone_color: None,
        tone_needs_board_tones: false,
    })
}

// ── Per-cell links ─────────────────────────────────────────────────────────────

/// `\w+` per Python's `re` on a `str` pattern: `str.isalnum()` or `_` per
/// character, over the interpreter's Unicode data.
pub(super) fn is_word(s: &str) -> bool {
    !s.is_empty() && s.chars().all(is_py_word)
}

/// Parses the text between `{{`/`}}` against `_TEMPLATE_RE`'s inner grammar
/// (`\s*(\w+)(?:\s*\|\s*(\w+))?\s*`) — `None` when the
/// whole span doesn't match, exactly like a regex non-match: the `{{ }}` is
/// then left as literal text rather than treated as a placeholder.
pub(super) fn parse_template_inner(inner: &str) -> Option<(String, Option<String>)> {
    let trimmed = inner.trim_matches(is_py_space);
    match trimmed.split_once('|') {
        Some((col, filt)) => {
            let (col, filt) = (
                col.trim_matches(is_py_space),
                filt.trim_matches(is_py_space),
            );
            (is_word(col) && is_word(filt)).then(|| (col.to_string(), Some(filt.to_string())))
        }
        None => is_word(trimmed).then(|| (trimmed.to_string(), None)),
    }
}

/// An explicit
/// `link:` string that names a data column verbatim substitutes that
/// column's own value for THIS row (`None`/absent → no link). Otherwise
/// every `{{ col }}` / `{{ col | urlencode }}` placeholder substitutes
/// `row[col]`'s string form — `urlencode` percent-encodes it
/// (`quote_plus`), any other filter name is an
/// `Err` (never a silent pass-through), and a `None` placeholder anywhere
/// makes the WHOLE row's link `None` (production's `has_none` short-
/// circuit). A template-free string with no `{{ }}` match anywhere is the
/// href verbatim, same as production's `_TEMPLATE_RE.search()` miss. An
/// all-templates-resolved-to-empty-string result is also `None`
/// (`resolved or None`) — mirrored here as
/// `out.is_empty()`.
pub(super) fn resolve_cell_link(
    link: &str,
    row: &serde_json::Map<String, Value>,
    all_data_columns: &[String],
) -> Result<Option<String>, Diagnostic> {
    if all_data_columns.iter().any(|c| c == link) {
        // `str(val)` is returned as-is, but the caller's `if cell_link:`
        // drops an empty string — so an empty column value is no link.
        return Ok(row
            .get(link)
            .filter(|v| !v.is_null())
            .map(py_str)
            .filter(|s| !s.is_empty()));
    }

    let mut out = String::new();
    let mut has_template = false;
    let mut has_none = false;
    let mut i = 0usize;
    while i < link.len() {
        if let Some(rest) = link[i..].strip_prefix("{{") {
            if let Some(close_rel) = rest.find("}}") {
                let inner = &rest[..close_rel];
                if let Some((col_name, filter_name)) = parse_template_inner(inner) {
                    has_template = true;
                    match row.get(col_name.as_str()) {
                        None | Some(Value::Null) => has_none = true,
                        Some(v) => {
                            let raw = py_str(v);
                            match filter_name.as_deref() {
                                None => out.push_str(&raw),
                                Some("urlencode") => out.push_str(&bind::links::quote_plus(&raw)),
                                Some(other) => {
                                    return Err(Diagnostic::new(
                                        &codes::ERR_TABLE_LINK_FILTER_UNKNOWN,
                                        [("filter_name", json!(other))],
                                    ));
                                }
                            }
                        }
                    }
                    i += 2 + close_rel + 2;
                    continue;
                }
            }
        }
        let ch = link[i..].chars().next().expect("i < link.len()");
        out.push(ch);
        i += ch.len_utf8();
    }

    if !has_template {
        return Ok(Some(link.to_string()));
    }
    if has_none {
        return Ok(None);
    }
    Ok((!out.is_empty()).then_some(out))
}

pub(crate) use ::layout::chrome::axis_ladder::count_decimals;

/// Select the trailing decimal-alignment pad for `num_str` from a pre-built
/// `pad_table` — production's `decimal_pad_for` (numeral_scale.py:434-455).
/// `precision = pad_table.len() - 2`; a whole number (no fractional digits)
/// takes the `precision + 1` slot, a value with `frac` fractional digits
/// takes `precision - frac`. An empty `pad_table` means the column bakes no
/// alignment at all — every call site can call this unconditionally, the
/// Python caller's own `if pad_table` guard folded in here. A value deeper
/// than the table was built for is `Err`, named, matching production's
/// `IndexError`.
pub(crate) fn decimal_pad_for<'a>(
    pad_table: &'a [String],
    num_str: &str,
) -> Result<&'a str, String> {
    if pad_table.is_empty() {
        return Ok("");
    }
    // `build_decimal_pad_table` always emits precision + 2 entries; a
    // one-entry table names no precision at all.
    let precision = pad_table.len().checked_sub(2).ok_or_else(|| {
        format!(
            "decimal_pad_for: pad_table with {} entry names no precision",
            pad_table.len()
        )
    })?;
    let frac = count_decimals(num_str);
    if frac > precision {
        return Err(format!(
            "decimal_pad_for: pad_table precision {precision} < value {num_str:?}'s {frac} fractional digits"
        ));
    }
    let idx = if frac > 0 {
        precision - frac
    } else {
        precision + 1
    };
    Ok(pad_table[idx].as_str())
}

pub(super) fn is_summary_role(role: RowRole) -> bool {
    matches!(role, RowRole::Summary | RowRole::Total)
}

/// `row_role` names the query column that marks each row; a name the query
/// does not return would silently give no row its role.
pub(super) fn check_row_role(
    r: &Resolved,
    rows: &[serde_json::Map<String, Value>],
) -> Result<(), Diagnostic> {
    let (Some(role), Some(first)) = (r.row_role.as_deref(), rows.first()) else {
        return Ok(());
    };
    if first.contains_key(role) {
        return Ok(());
    }
    Err(Diagnostic::new(
        &codes::ERR_TABLE_ROW_ROLE_NOT_FOUND,
        [
            ("row_role", json!(role)),
            ("observed", json!(first.keys().collect::<BTreeSet<_>>())),
        ],
    ))
}

/// A suffix token that carries the number's magnitude rather than a unit like
/// "%": production's `magnitude_suffixes()` (`compile/format_value.py:104`)
/// gates `suffix_gap` on it. A magnitude suffix sits 3px off the number, a
/// unit suffix touches it directly. The set is d3's raw SI letters and both
/// registers' words of the ACTIVE locale, bare. d3's milli `m` takes a 0px gap
/// unless the locale spells a magnitude word the same way, as en-US's narrative
/// million does.
pub(crate) fn is_magnitude_suffix(s: &str) -> bool {
    let bare = s.trim();
    ::bind::formats::locale::active_number_locale()
        .magnitude_suffixes()
        .any(|suffix| suffix == bare)
}

/// The string production measures a numeric/date cell by — one rule, used at
/// both of its measurement sites (`measure_column_demands` and
/// `_has_overflow`): `format_table_cell_value`'s DISPLAY string, in which a
/// magnitude word sits behind the gap it carries (`display-text/locale/magnitude_words.json`:
/// a no-break space or none) though the lanes paint the two apart. A
/// shared-scale column measures its scaled digit string
/// (`prefix + number + suffix`), since that, not the whole-precision SI
/// string, is what its cells paint.
/// Affixes are the UNGATED ones: production formats every sampled cell as its
/// own anchor, so `symbol_mode: anchors` never narrows what is measured.
pub(super) fn measured_cell_text(cell: &Cell) -> String {
    compose_measured_text(cell, &cell.text)
}

/// `measured_cell_text` without the decimal pad: the fit cascade measures the
/// text `format_table_cell_value` returns, not the padded lane text the demand
/// and floor passes read (`_has_overflow` vs `_rendered_cell_text`).
pub(super) fn unpadded_cell_text(cell: &Cell) -> String {
    let number = cell
        .text
        .strip_suffix(cell.pad.as_str())
        .expect("pad is the tail of text");
    match &cell.fit_affixes {
        Some((prefix, suffix)) => format!("{prefix}{number}{suffix}"),
        None => compose_measured_text(cell, number),
    }
}

pub(super) fn compose_measured_text(cell: &Cell, number: &str) -> String {
    let prefix = cell.full_prefix.as_deref().unwrap_or("");
    let suffix = cell.full_suffix.as_deref().unwrap_or("");
    format!("{prefix}{number}{suffix}")
}

/// A non-anchor row of a `symbol_mode: anchors` column keeps no prefix, and a
/// suffix only when it opens with a magnitude word (`table.py:2657-2663`): the
/// authored suffix is peeled off first, since it is never a magnitude
/// ("EUR" starts with E).
pub(super) fn non_anchor_suffix(suffix: String, explicit_suffix: &str) -> Option<String> {
    let computed = suffix
        .strip_suffix(py_rstrip(explicit_suffix))
        .unwrap_or(&suffix);
    let magnitude = ::bind::formats::locale::active_number_locale()
        .magnitude_suffixes()
        .any(|word| computed.starts_with(word));
    (magnitude && !suffix.is_empty()).then_some(suffix)
}

/// A refusal raised under a numeric column names the table; a registered
/// code keeps its own params.
pub(super) fn in_table(refusal: Diagnostic) -> Diagnostic {
    if refusal.code == codes::ERR_ENGINE_REFUSED.id {
        return Diagnostic::refused(format!("table: {refusal}"));
    }
    refusal
}

/// A numeric column's cells: magnitudes through the column's formatter, every
/// other non-null cell (a sentinel such as "N/A", a date) as text
/// (`format_table_cell_value`'s non-numeric arm).
pub(super) fn format_numeric_col(
    rows: &[serde_json::Map<String, Value>],
    col: &ColMeta,
    symbol_mode: &str,
    row_roles: &[RowRole],
) -> Result<Vec<Cell>, Diagnostic> {
    let mut cells = format_magnitudes(rows, col, symbol_mode, row_roles)?;
    for (cell, row) in cells.iter_mut().zip(rows) {
        let raw = row.get(col.name.as_str());
        if coerce_numeric_cell(raw).is_some() || raw.is_none_or(Value::is_null) {
            continue;
        }
        let text = match raw {
            Some(Value::String(s)) if s.trim().is_empty() => continue,
            Some(Value::String(s)) => {
                format_temporal_cell(col.cfg.format.as_ref(), &col.kind, &col.name, s)?
                    .unwrap_or_else(|| s.clone())
            }
            Some(other) => py_str(other),
            None => continue,
        };
        *cell = Cell {
            text,
            ..Default::default()
        };
    }
    Ok(cells)
}

pub(super) fn format_magnitudes(
    rows: &[serde_json::Map<String, Value>],
    col: &ColMeta,
    symbol_mode: &str,
    row_roles: &[RowRole],
) -> Result<Vec<Cell>, Diagnostic> {
    let n = rows.len();
    // Collect raw f64 values (None = null/missing).
    let raw: Vec<Option<f64>> = rows
        .iter()
        .map(|r| coerce_numeric_cell(r.get(col.name.as_str())))
        .collect();
    // A column with no format prints the engine's `number`, which the board may
    // have redefined.
    let number_alias = match col.cfg.format {
        None => board_alias_format("number")?,
        Some(_) => None,
    };
    let format_cfg = col.cfg.format.as_ref().or(number_alias.as_ref());

    // A column with no `format:` takes the theme's `number` (SI) format
    // (`format_kpi_parts(..., default_number=True)`). `raw` names the
    // predefined format whose house rules and sub-unit fallback the spec alone
    // cannot recover; a bare predefined name in `spec` resolves to it.
    let fmt_name = format_cfg.map_or("number", |fmt| {
        fmt.raw
            .as_deref()
            .filter(|raw| crate::common::predefined_number_spec(raw).is_some())
            .unwrap_or(&fmt.spec)
    });
    let (explicit_prefix, explicit_suffix) =
        format_cfg.map_or(("", ""), |fmt| (fmt.prefix.as_str(), fmt.suffix.as_str()));
    let parts = FormatParts {
        spec: Some(crate::common::predefined_number_spec(fmt_name).unwrap_or(fmt_name)),
        raw: Some(fmt_name),
        prefix: explicit_prefix,
        suffix: explicit_suffix,
        notation: format_cfg.and_then(|fmt| fmt.notation.map(Notation::as_str)),
        ..FormatParts::default()
    };
    let shared = col.cfg.shared_scale.as_ref();
    // A left-anchored column has no decimal lane to pad toward.
    let pad_table: &[String] = if col.is_numeric && col.cfg.align.as_deref() == Some("left") {
        &[]
    } else {
        &col.cfg.decimal_pad_table
    };
    let sub_unit_specs = board_sub_unit_specs();

    // symbol_mode == "anchors" limits a numeric cell's currency prefix and
    // unit suffix to the first non-null detail row plus any summary/total
    // row. A magnitude suffix carries the number's value, so it stays on
    // every row. Under "all" every row is its own anchor.
    let symbol_anchor_row = (0..n).find(|&i| raw[i].is_some() && !is_summary_role(row_roles[i]));
    let is_symbol_anchor = |i: usize| -> bool {
        symbol_mode != "anchors" || Some(i) == symbol_anchor_row || is_summary_role(row_roles[i])
    };

    let scaled = || {
        shared.map(|ss| ScaledColumn {
            exponent: ss.exponent,
            digit_spec: ss.digit_spec.as_str(),
            repeat: ss.mode == SuffixMode::Repeat,
        })
    };

    (0..n)
        .map(|i| {
            let Some(v) = raw[i] else {
                return Ok(Cell {
                    text: NULL_DISPLAY.to_string(),
                    is_null: true,
                    ..Default::default()
                });
            };
            let cell = match rows[i].get(col.name.as_str()) {
                Some(Value::Number(n)) => Some(n),
                _ => None,
            };
            let spec = parts.spec.expect("every numeric column has a spec");
            ::bind::table::refuse_dollar_percent(spec)?;
            let lanes = format_kpi_parts(
                v,
                &parts,
                &PartsOptions {
                    keep_affix_gaps: true,
                    anchored: symbol_mode == "anchors",
                    shared_scale: scaled(),
                    sub_unit_specs: sub_unit_specs.as_ref(),
                    cell,
                    ..PartsOptions::default()
                },
            )
            .map_err(in_table)?;
            // The decimal pad aligns the number lane on the locale's mark.
            let pad = decimal_pad_for(pad_table, &lanes.number)?;
            let painted = |lanes: &KpiParts, symbol_anchor: bool| {
                if symbol_anchor {
                    (
                        (!lanes.prefix.is_empty()).then(|| lanes.prefix.clone()),
                        (!lanes.suffix.is_empty()).then(|| lanes.suffix.clone()),
                    )
                } else {
                    (None, non_anchor_suffix(lanes.suffix.clone(), explicit_suffix))
                }
            };
            let (prefix, suffix) = painted(&lanes, is_symbol_anchor(i));
            let by_anchor = (symbol_mode == "anchors").then(|| {
                [false, true].map(|symbol_anchor| painted(&lanes, symbol_anchor))
            });
            // Width measurement reads the cell as every row's own anchor, in
            // the locale's own currency placement: a shared-scale cell as its
            // lanes (`_rendered_cell_text`), any other as `format_value`
            // wraps it, authored whitespace included.
            let measured = format_kpi_parts(
                v,
                &parts,
                &PartsOptions {
                    keep_affix_gaps: true,
                    shared_scale: scaled(),
                    sub_unit_specs: sub_unit_specs.as_ref(),
                    cell,
                    ..PartsOptions::default()
                },
            )
            .map_err(in_table)?;
            let (full_prefix, full_suffix) = if shared.is_some() {
                (measured.prefix, measured.suffix)
            } else {
                (measured.measured_prefix, measured.measured_suffix)
            };
            let fit_affixes = match shared {
                Some(_) => {
                    let fit = format_kpi_parts(
                        v,
                        &parts,
                        &PartsOptions {
                            keep_affix_gaps: true,
                            anchored: symbol_mode == "anchors",
                            shared_scale: scaled(),
                            cell,
                            ..PartsOptions::default()
                        },
                    )
                    .map_err(in_table)?;
                    Some((fit.prefix, fit.suffix))
                }
                None => None,
            };
            Ok(Cell {
                text: format!("{}{pad}", lanes.number),
                pad: pad.to_string(),
                prefix,
                suffix,
                by_anchor,
                full_prefix: (!full_prefix.is_empty()).then_some(full_prefix),
                full_suffix: (!full_suffix.is_empty()).then_some(full_suffix),
                fit_affixes,
                is_null: false,
            })
        })
        .collect()
}

/// A string in a right-aligned date lane that is not date-like, with no
/// authored format (a timestamp, say): it paints through the
/// text branch in the body font, end-anchored at the lane's `number_x`, not
/// as a lane cell.
pub(super) fn is_plain_date_lane_cell(col: &ColMeta, raw: Option<&Value>) -> bool {
    col.is_date
        && matches!(raw, Some(Value::String(s)) if !s.trim().is_empty())
        && !wants_tabular_font(col.cfg.format.is_some(), &col.kind, raw)
}

/// The strftime spec a temporal cell paints through: the authored `format:`
/// (`date_short`/`time_short` are the engine's two predefined time specs,
/// `PREDEFINED_TIME_SPECS`), else `date_short`.
pub(super) fn temporal_spec(format: Option<&ResolvedFormat>) -> Result<String, String> {
    let authored = format.map(|f| f.spec.as_str()).filter(|s| !s.is_empty());
    let name = authored.unwrap_or("date_short");
    let Some(engine_spec) = d3rs::format::predefined_time_spec(name) else {
        return Ok(name.to_string());
    };
    Ok(board_alias(name)?.unwrap_or_else(|| engine_spec.to_string()))
}

/// `format_table_cell_value`'s temporal path for a cell of a declared date or
/// timestamp column: it paints through the strftime spec. `Ok(None)` (verbatim)
/// for any other cell: a `string` column's text prints as the source spelled it. A non-strftime
/// spec meeting a temporal value is production's
/// `ERR_TABLE_FORMAT_KIND_MISMATCH`; a directive `table_dates::strftime` does
/// not reach errs by name.
pub(super) fn format_temporal_cell(
    format: Option<&ResolvedFormat>,
    kind: &ColumnType,
    name: &str,
    s: &str,
) -> Result<Option<String>, Diagnostic> {
    if !kind.is_temporal() {
        return Ok(None);
    }
    let spec_owned = temporal_spec(format)?;
    let spec = spec_owned.as_str();
    let refuse = |why: String| format!("table: column '{name}' format {spec:?}: {why}");
    let parsed = table_dates::parse_temporal(s.trim(), kind);
    if matches!(parsed, Ok(None)) {
        return Ok(None);
    }
    if !table_dates::is_time_format(spec) {
        return Err(format_kind_mismatch(spec, table_dates::STRFTIME_REMEDY));
    }
    // The format's own affixes ride around the date (`format_table_cell_value`).
    let prefix = format.map(|f| f.prefix.as_str()).unwrap_or("");
    let suffix = format.map(|f| f.suffix.as_str()).unwrap_or("");
    table_dates::paint_cell(parsed, spec, prefix, suffix).map_err(|e| match e {
        table_dates::TemporalError::Invalid(reason) => Diagnostic::new(
            &codes::ERR_TABLE_TEMPORAL_FORMAT_INVALID,
            [("cell", json!(s)), ("spec", json!(spec)), ("reason", json!(reason))],
        ),
        table_dates::TemporalError::Unported(why) => refuse(why).into(),
    })
}

pub(super) fn format_kind_mismatch(fmt: &str, remedy: &str) -> Diagnostic {
    Diagnostic::new(
        &codes::ERR_TABLE_FORMAT_KIND_MISMATCH,
        [("fmt", json!(fmt)), ("remedy", json!(remedy))],
    )
}

/// Format a date-lane column (invariant #11: right-aligned + date-like
/// content). Every temporal string paints through `format_temporal_cell`; every
/// other string (US/short/quarter/year-month/year shapes, and an impossible
/// calendar date) falls through verbatim. A shape production would format that
/// the port does not reach (a timestamp under an authored format) errs by name.
pub(super) fn format_date_col(
    rows: &[serde_json::Map<String, Value>],
    col: &ColMeta,
) -> Result<Vec<Cell>, Diagnostic> {
    let authored = col.cfg.format.as_ref();
    let spec_owned = temporal_spec(authored)?;
    let spec = spec_owned.as_str();
    let refuse = |why: String| {
        format!(
            "table: date column '{}' format {spec:?}: {why}",
            col.name.as_str()
        )
    };
    rows.iter()
        .map(|row| -> Result<Cell, Diagnostic> {
            match row.get(col.name.as_str()) {
                Some(Value::String(s)) if !s.trim().is_empty() => {
                    let text = match format_temporal_cell(authored, &col.kind, &col.name, s)? {
                        // A timestamp is not `is_date_like`, so under an authored
                        // format it takes the numeric lane's paint path, which
                        // this lane never draws.
                        Some(_) if authored.is_some() && !column_types::is_date_like(s) => {
                            return Err(Diagnostic::from(refuse(format!(
                            "the timestamp {s:?} under an authored format paints on the numeric \
                             lane, which is not supported"
                        ))));
                        }
                        Some(text) => text,
                        None => s.clone(),
                    };
                    Ok(Cell {
                        text,
                        ..Default::default()
                    })
                }
                Some(other @ (Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_))) => {
                    Err(Diagnostic::refused(format!(
                        "table: date column '{}' holds {other}",
                        col.name
                    )))
                }
                _ => Ok(Cell {
                    text: NULL_DISPLAY.to_string(),
                    is_null: true,
                    ..Default::default()
                }),
            }
        })
        .collect()
}

/// The wall day an ISO date or timestamp cell prints in, as `YYYY-MM-DD`; a
/// year, a month or a date followed by anything but a clock has none.
pub(super) fn iso_day(value: Option<&Value>) -> Option<String> {
    let Some(Value::String(text)) = value else {
        return None;
    };
    if text.len() < 10 {
        return None;
    }
    ::bind::time_axis::date_text_day(text)?;
    let (y, m, d) = ::bind::time_axis::parse_iso_date(text)?;
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

/// Whether a `style.columns` entry authors `visible: false`.
pub(super) fn is_hidden(cfg: &Value) -> bool {
    cfg.get("visible") == Some(&Value::Bool(false))
}

/// `_transpose_data_for_render`'s two input errors: a transposed table reads
/// exactly one row, and a `visible: false` entry must name one of its columns.
pub(super) fn check_transpose_input(
    columns: &serde_json::Map<String, Value>,
    rows: &[serde_json::Map<String, Value>],
) -> Result<(), Diagnostic> {
    let hidden = columns.iter().filter(|(_, cfg)| is_hidden(cfg)).map(|(key, _)| key.as_str());
    ::bind::table::check_transpose_input(hidden, rows)
}

/// A transposed table: its one row becomes N `(label, value)` rows, each value
/// formatted as its source column would print it, drawn as a two-column table
/// headed by the board language's "Metric" and "Value" words (`_transpose_data_for_render`).
pub(super) fn transposed_inputs(
    resolved: &Value,
    rows: &[serde_json::Map<String, Value>],
    types: &ColumnTypes,
) -> Result<(Value, Vec<serde_json::Map<String, Value>>), Diagnostic> {
    let mut flat = resolved.clone();
    flat["style"]["table"]["transpose"] = json!(false);
    let flat_resolved: Resolved =
        Deserialize::deserialize(&flat).map_err(|e| format!("table payload: {e}"))?;
    check_transpose_input(&flat_resolved.columns, rows)?;
    let (cols, ..) = visible_columns(&flat_resolved, rows, types, &None)?;
    let row_roles = resolve_row_roles(rows, flat_resolved.row_role.as_deref());
    let cell_data = build_cell_data(rows, &cols, "all", &row_roles)?;
    let pairs = cols.iter().zip(&cell_data).map(|(col, cells)| {
        let label = match col.cfg.label.clone() {
            Some(label) => label,
            None => display_text::slug_to_text(col.name.as_str())?,
        };
        Ok((label, unpadded_cell_text(&cells[0])))
    });
    let pivoted = ::bind::table::transposed_rows(pairs.collect::<Result<Vec<_>, String>>()?);
    let (metric, value) = ::bind::table::transposed_headers()?;
    let (metric_key, value_key) = (::bind::table::METRIC_KEY, ::bind::table::VALUE_KEY);
    flat["columns"] = json!({
        metric_key: {"label": metric, "width": format!("{}%", ::bind::table::METRIC_WIDTH_PERCENT), "link_open": "page", "header_link_open": "page"},
        value_key: {"label": value, "align": ::bind::table::VALUE_ALIGN.as_str(), "link_open": "page", "header_link_open": "page"},
    });
    flat["spanners"] = Value::Null;
    flat["row_role"] = Value::Null;
    Ok((flat, pivoted))
}

/// The declared types of `transposed_inputs`' rows: the labels and the values,
/// already formatted as their source columns print them, are text.
pub(super) fn transposed_types() -> ColumnTypes {
    ColumnTypes::default().with(::bind::table::METRIC_KEY, ColumnType::String).with(::bind::table::VALUE_KEY, ColumnType::String)
}

/// A `visible: false` entry must address a post-pivot column or a measure key
/// the pivot fanned out; anything else is a typo that would silently hide
/// nothing (`_prepare_columns`).
pub(super) fn check_visible_addressable(
    chart_id: &str,
    columns: &serde_json::Map<String, Value>,
    rows: &[serde_json::Map<String, Value>],
    row_role: Option<&str>,
    fanned_measures: &BTreeSet<&str>,
) -> Result<(), Diagnostic> {
    let Some(first) = rows.first() else {
        return Ok(());
    };
    let addressable: BTreeSet<&str> = first
        .keys()
        .map(String::as_str)
        .chain(fanned_measures.iter().copied())
        .filter(|k| Some(*k) != row_role)
        .collect();
    let style_inputs: BTreeSet<&str> = columns
        .values()
        .flat_map(|cfg| {
            [
                cfg.get("background"),
                cfg.get("font").and_then(|f| f.get("color")),
                cfg.get("font").and_then(|f| f.get("weight")),
            ]
        })
        .filter_map(|v| v.and_then(Value::as_str))
        .collect();
    let unaddressed: BTreeSet<&str> = columns
        .iter()
        .filter(|(key, cfg)| {
            is_hidden(cfg)
                && !addressable.contains(key.as_str())
                && !style_inputs.contains(key.as_str())
                && Some(key.as_str()) != row_role
        })
        .map(|(key, _)| key.as_str())
        .collect();
    if unaddressed.is_empty() {
        return Ok(());
    }
    let shown: BTreeSet<String> = addressable
        .iter()
        .map(|k| k.replace(PIVOT_LEAF_SEP, " / "))
        .collect();
    Err(Diagnostic::new(
        &codes::ERR_TABLE_VISIBLE_UNKNOWN_COLUMN,
        [
            ("chart_id", json!(chart_id)),
            ("unaddressed", json!(unaddressed)),
            ("addressable", json!(shown)),
        ],
    ))
}

pub(super) use ::bind::table::swatch_color;

pub(super) fn is_swatch(col: &ColMeta) -> bool {
    col.cfg.swatch == Some(true)
}

pub(super) fn is_list(col: &ColMeta) -> bool {
    col.cfg.list == Some(true)
}

/// The gutter a table with a list column keeps left of its first column for
/// each list row's chevron.
pub(super) fn list_gutter(cols: &[ColMeta]) -> f64 {
    ::layout::families::table::list::gutter(cols.iter().any(is_list))
}

/// A pivot dimension's values print as a flat column of that dimension would:
/// a date through the dimension's own `format:`, else the date default; any
/// other value verbatim. Rewrites `col_labels` and the group-header levels.
fn label_column_dimensions(
    pivot: &mut PivotResult,
    r: &Resolved,
    columns: &[String],
    types: &ColumnTypes,
) -> Result<(), Diagnostic> {
    for (dim, name) in columns.iter().enumerate() {
        let kind = types.get(name)?;
        let format = match r.columns.get(name) {
            Some(cfg) => Deserialize::deserialize(cfg)
                .map(|cfg: ColConfig| cfg.format)
                .map_err(|e| format!("table: column '{name}' config parse error: {e}"))?,
            None => None,
        };
        for tuple in &mut pivot.col_labels {
            if let Some(text) = format_temporal_cell(format.as_ref(), kind, name, &tuple[dim])? {
                tuple[dim] = text;
            }
        }
    }
    let per_tuple = if pivot.values.len() > 1 { pivot.values.len() } else { 1 };
    for (dim, level) in pivot.levels.iter_mut().enumerate() {
        for (label, first_leaf, _) in level.iter_mut() {
            label.clone_from(&pivot.col_labels[*first_leaf / per_tuple][dim]);
        }
    }
    Ok(())
}

/// The cell's series as a `line` spark reads it:
/// `None` is an empty series, a list is itself, anything else is one value.
pub(super) fn spark_series(value: &Value) -> &[Value] {
    match value {
        Value::Null => &[],
        Value::Array(items) => items,
        single => std::slice::from_ref(single),
    }
}

/// `SparkConfig.thresholds` as `_get_threshold_color` walks it: ascending by
/// numeric key. Keys reach the payload as JSON object keys (strings).
pub(super) fn parse_spark_thresholds(
    column: &str,
    thresholds: &Value,
) -> Result<Vec<(f64, String)>, String> {
    let Value::Object(map) = thresholds else {
        return Err(format!(
            "table: spark thresholds on column '{column}' is not a mapping"
        ));
    };
    let mut parsed: Vec<(f64, String)> = map
        .iter()
        .map(|(key, color)| {
            let at = key.parse::<f64>().map_err(|_| {
                format!("table: spark thresholds on column '{column}' has non-numeric key '{key}'")
            })?;
            let Value::String(color) = color else {
                return Err(format!(
                    "table: spark thresholds on column '{column}' key '{key}' is not a color string"
                ));
            };
            Ok((at, color.clone()))
        })
        .collect::<Result<_, String>>()?;
    parsed.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(parsed)
}

/// Start at the theme bar color and
/// take each threshold the value reaches (`value >= threshold`) in ascending
/// key order, so the highest reached wins.
pub(super) fn spark_threshold_color<'a>(
    value: f64,
    thresholds: &'a [(f64, String)],
    default: &'a str,
) -> &'a str {
    thresholds
        .iter()
        .filter(|(at, _)| value >= *at)
        .last()
        .map_or(default, |(_, c)| c)
}

// ── Main render ───────────────────────────────────────────────────────────────

/// Format every column's cells over `rows`, called with
/// whatever row slice its caller passes. A numeric column's `symbol_mode:
/// anchors` prefix/suffix (`format_numeric_col`'s `is_symbol_anchor`) reads
/// `i == 0` relative to THIS slice — production's own `row_idx == 0`/
/// `shared_scale_anchor_row` are computed the same way, over whichever
/// `rows` `_render_data_rows`'s caller handed it: the caller decides whether that is the whole table
/// or one page. `render()`'s single global call feeds MEASUREMENT (which
/// reads only the anchor-independent `.full_prefix`/`.full_suffix`) and the
/// non-paginated paint path; the paginated `static_multi_page` loop below
/// calls this AGAIN per page, over that page's own row slice, so each
/// page's own row 0 anchors independently — matching production's
/// `page_visible_data`/`_paint_data_rows` call, never the whole dataset's.
pub(super) fn build_cell_data(
    rows: &[serde_json::Map<String, Value>],
    cols: &[ColMeta],
    symbol_mode: &str,
    row_roles: &[RowRole],
) -> Result<Vec<Vec<Cell>>, Diagnostic> {
    cols.iter()
        .map(|col| {
            if col.is_numeric {
                if let Some(spec) = col.cfg.format.as_ref().map(|f| f.spec.as_str()) {
                    if table_dates::is_time_format(spec) {
                        return Err(format_kind_mismatch(
                            spec,
                            table_dates::NUMERIC_REMEDY,
                        ));
                    }
                }
                Ok(format_numeric_col(
                    rows,
                    col,
                    column_symbol_mode(
                        col.cfg.format.as_ref(),
                        // A cross-tab has no top row to carry a unit down.
                        if col.pivot_leaf.is_some() { "all" } else { symbol_mode },
                    ),
                    row_roles,
                )?)
            } else if col.is_date {
                format_date_col(rows, col)
            } else {
                // Text-column cells go through production's
                // format_table_cell_value too: a None or whitespace-only
                // string renders the em-dash, never a blank cell.
                rows.iter()
                    .map(|row| {
                        Ok(match row.get(col.name.as_str()) {
                            Some(Value::String(v)) if !v.trim().is_empty() => {
                                if let Some(text) =
                                    format_temporal_cell(col.cfg.format.as_ref(), &col.kind, &col.name, v)?
                                {
                                    return Ok(Cell {
                                        text,
                                        ..Default::default()
                                    });
                                }
                                Cell {
                                    text: v.clone(),
                                    ..Default::default()
                                }
                            }
                            Some(Value::Null) | None | Some(Value::String(_)) => Cell {
                                text: NULL_DISPLAY.to_string(),
                                is_null: true,
                                ..Default::default()
                            },
                            // A list rule, checked ahead of
                            // every other shape: a spark `columns` cell's own
                            // array measures/paints as "[N items]" — never the
                            // raw JSON array text — so its column's demand (and
                            // therefore compact-pinned width) matches
                            // production exactly.
                            // A list cell's values, one per line: the column measures
                            // its widest value (`measure` takes the widest line).
                            Some(Value::Array(items)) if is_list(col) => Cell {
                                text: items
                                    .iter()
                                    .map(::bind::table::list_item_text)
                                    .collect::<Vec<_>>()
                                    .join(&measure::LINE_SEP.to_string()),
                                ..Default::default()
                            },
                            Some(Value::Array(items)) => Cell {
                                text: format!("[{} items]", items.len()),
                                ..Default::default()
                            },
                            // `str(True)`.
                            Some(Value::Bool(b)) => Cell {
                                text: (if *b { "True" } else { "False" }).to_string(),
                                ..Default::default()
                            },
                            Some(other) => Cell {
                                text: other.to_string(),
                                ..Default::default()
                            },
                        })
                    })
                    .collect()
            }
        })
        .collect::<Result<Vec<_>, _>>()
}

/// The visible columns of the table, in paint order, with each one's resolved
/// config — `_prepare_columns`. Returns the pivot's visible
/// row-dimension count and its group-header levels remapped onto the visible
/// leaves (both empty for a flat table). Shared by the render and the
/// natural-width measure, which size the same columns.
pub(super) fn visible_columns<'a>(
    r: &'a Resolved,
    rows: &'a [serde_json::Map<String, Value>],
    types: &ColumnTypes,
    pivot: &'a Option<PivotResult>,
) -> Result<(Vec<ColMeta>, usize, Vec<Vec<PivotLevel>>), Diagnostic> {
    let row_role = r.row_role.as_deref();
    let chart_id = r.id.as_deref().unwrap_or_default();
    // Visible-column set mirrors production's `_render_table_svg_core`
    // When style.columns was authored, ITS keys are
    // the whole visible list — any query column the author didn't name
    // (a measure like `nrr`, or the row.role marker column) stays hidden,
    // never a "missing config" error. Only when nothing was authored does
    // the visible set fall back to every query column, minus row.role. A
    // pivot's own leaf/row-dim column order (`pivot_table_data`'s output)
    // overrides both — the raw query columns (and r.columns' own keys,
    // which still list the pre-pivot dimension fields) are never the
    // visible set once a pivot reshape ran.
    let col_names: Vec<&str> = if let Some(p) = &pivot {
        p.col_order.iter().map(|s| s.as_str()).collect()
    } else if !r.columns.is_empty() {
        r.columns.keys().map(|k| k.as_str()).collect()
    } else if let Some(first) = rows.first() {
        first
            .keys()
            .map(|k| k.as_str())
            .filter(|&k| Some(k) != row_role)
            .collect()
    } else {
        Vec::new()
    };

    if col_names.is_empty() && !r.style.table.row_numbers.visible {
        return Err("table: no columns".into());
    }

    let header_font_case = r
        .style
        .table
        .header
        .font
        .case
        .as_deref()
        .ok_or("table: header requires table.header.font.case")?;

    // `visible: false` is the sole mechanism that removes a column from the
    // rendered set. Production applies this filter to the
    // *post-pivot* column list too, then remaps every group-span descriptor
    // onto the surviving leaves — hiding a leaf narrows
    // the span that covers it instead of leaving a phantom column in its
    // index math.
    // `pivot` itself stays untouched — its col_order Strings are still
    // borrowed by every ColMeta::name in `cols` below — so the post-filter
    // shape is tracked in these two standalone locals instead of mutating
    // PivotResult in place.
    // Measure keys a pivot fanned onto its leaves (`_addressed_via_expansion`).
    let mut fanned_measures: BTreeSet<&str> = BTreeSet::new();
    if let Some(p) = &pivot {
        let values: &[String] = &p.values;
        let leaves = col_names.iter().skip(p.n_row_dims).copied();
        if p.levels.is_empty() {
            let measure = values.first().filter(|m| r.columns.contains_key(*m));
            if let Some(m) = measure {
                if leaves.clone().any(|leaf| !r.columns.contains_key(leaf)) {
                    fanned_measures.insert(m);
                }
            }
        } else {
            for leaf in leaves {
                let last = leaf.rsplit(PIVOT_LEAF_SEP).next().unwrap_or(leaf);
                if r.columns.contains_key(last) {
                    fanned_measures.insert(last);
                } else if !values.iter().any(|v| v == last) && values.len() == 1 {
                    if let Some(m) = values.first().filter(|m| r.columns.contains_key(*m)) {
                        fanned_measures.insert(m);
                    }
                }
            }
        }
    }
    check_visible_addressable(chart_id, &r.columns, rows, row_role, &fanned_measures)?;

    let row_rules = std::rc::Rc::new(r.style.table.row.conditional.clone().unwrap_or_default());

    // One scale and one spark max per measure: its non-total leaves.
    let mut scale_leaves: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    if let Some(p) = &pivot {
        for (leaf, kind) in col_names[p.n_row_dims..].iter().zip(&p.leaves) {
            let measure_leaves = scale_leaves.entry(kind.measure.as_str()).or_default();
            if !kind.total {
                measure_leaves.push(leaf.to_string());
            }
        }
    }
    let scale_leaves: BTreeMap<&str, std::rc::Rc<[String]>> =
        scale_leaves.into_iter().map(|(m, leaves)| (m, leaves.into())).collect();

    // Build column metadata.
    let cols: Vec<ColMeta> = col_names
        .iter()
        .enumerate()
        .map(|(idx, &name)| {
            // A pivot leaf column's own config key is the measure name
            // (multi-measure) or the innermost dimension value
            // (multi-dim single-measure) — the part after the last
            // separator — never the full synthesized leaf key. A
            // single-dim single-measure leaf (no separator) and any
            // row-dim column look themselves up directly, same as a plain
            // query column.
            let config_key = match name.rfind(PIVOT_LEAF_SEP) {
                Some(idx) => &name[idx + PIVOT_LEAF_SEP.len()..],
                None => name,
            };
            let is_leaf = pivot.as_ref().is_some_and(|p| idx >= p.n_row_dims);
            // col_names is derived above either from r.columns' own keys (every
            // name is present by construction) or, when r.columns is empty,
            // from the query's own columns — production's "no column-level
            // config" fallback (ResolvedTableChart.columns docstring), so an
            // absent entry there is a plain-query column, not an error.
            //
            // Single-dim single-measure pivot only: a leaf-keyed entry
            // (config_key == name, e.g. "Electronics") wins when present;
            // absent that, a measure-keyed entry fans out to every leaf —
            // same authoring shape as the multi-measure branch — but its
            // `label` doesn't fan (`_fanned_leaf_config`,
            // `measure_identity=False`): the header still names the leaf.
            // Every single-measure pivot leaf — single-dim (config_key ==
            // name) AND multi-dim (leaf carries no measure suffix, so a
            // measure-keyed lookup can never hit on its own) — fans the
            // measure's entry when no leaf-keyed entry exists
            let raw_cfg = r.columns.get(config_key).or_else(|| {
                if is_leaf {
                    pivot
                        .as_ref()?
                        .single_measure
                        .as_deref()
                        .and_then(|m| r.columns.get(m))
                } else {
                    None
                }
            });
            let fan_out_via_measure = raw_cfg.is_some() && r.columns.get(config_key).is_none();
            // A pivot with `pivot.levels` non-empty is the multi-dim-or-
            // multi-measure shape: EVERY leaf carrying a config — fanned via the
            // measure fallback or matched directly under its own leaf-part
            // key — goes through `_fanned_leaf_config`. Only the single-dim
            // single-measure shape (empty `levels`) lets a leaf-keyed direct
            // match skip it and keep its own authored width.
            let levels_nonempty = pivot.as_ref().is_some_and(|p| !p.levels.is_empty());
            let is_fanned_leaf = is_leaf && (fan_out_via_measure || levels_nonempty);
            let mut cfg: ColConfig = match raw_cfg {
                Some(v) => Deserialize::deserialize(v)
                    .map_err(|e| format!("table: column '{config_key}' config parse error: {e}"))?,
                None => ColConfig::default(),
            };
            if fan_out_via_measure {
                cfg.label = None;
                cfg.header_link = None;
            }
            if is_fanned_leaf {
                // The sizing slot never fans: a per-column width multiplied
                // across N leaves would inflate the table
                // (`_fanned_leaf_config` nulls both
                // `width` and `max_width` before `fill_table_column_defaults`
                // runs, so a leaf's own `max_width` doesn't block the
                // `column_defaults.width` fill below either).
                cfg.width = None;
                cfg.max_width = None;
            }
            // column_defaults fills each field independently (never gated on
            // another field).
            if let Some(defaults) = &r.column_defaults {
                if let (None, Some(format)) = (&cfg.format, &defaults.format) {
                    if column_type::format_fits(cfg.r#type, format)? {
                        cfg.format = Some(format.clone());
                    }
                }
                if cfg.width.is_none() && cfg.max_width.is_none() {
                    cfg.width = defaults.width.clone();
                }
                if cfg.align.is_none() {
                    cfg.align = defaults.align.clone();
                }
                if cfg.background.is_none() {
                    cfg.background = defaults.background.clone();
                }
                if cfg.font.is_none() {
                    cfg.font.clone_from(&defaults.font);
                }
            }

            // A pivot leaf is built at render time, so its align verdict is too:
            // `classify_date_column_align` (right for a declared `date` column).
            let kind = types.get(name)?;
            // A string column's text prints as stored, so a date format over ISO-dated text
            // would change nothing: it is refused rather than ignored, whether the column
            // authored it or inherited it from `column_defaults`.
            if let (ColumnType::String, None, Some(format)) = (kind, cfg.r#type, &cfg.format) {
                let dated = rows.iter().any(|row| {
                    matches!(row.get(name), Some(Value::String(s)) if matches!(table_dates::parse_iso(s.trim()), Ok(Some(_))))
                });
                if dated && column_type::format_fits(Some(column_type::CellType::Date), format)? {
                    return Err(format_kind_mismatch(
                        &format.spec,
                        &format!("column '{name}' holds text, so the format would not apply: add `type: date` (or `datetime`) to the column, or cast it in SQL"),
                    ));
                }
            }
            if is_leaf && cfg.align.is_none() {
                let mut values = rows
                    .iter()
                    .filter_map(|row| row.get(name))
                    .filter(|v| {
                        !v.is_null() && !matches!(v, Value::String(s) if s.trim().is_empty())
                    })
                    .peekable();
                if values.peek().is_some() && values.all(|v| is_date_text(kind, Some(v))) {
                    cfg.align = Some("right".to_string());
                }
            }

            // A column's rules sit on its own entry: a pivot leaf finds them
            // under its `config_key` (the measure/dimension suffix) and never
            // inherits a fanned measure's.
            let when_rules: Vec<WhenRule> = if fan_out_via_measure {
                Vec::new()
            } else {
                cfg.conditional.take().unwrap_or_default()
            };

            // A column has a numeric lane when some cell is a magnitude;
            // a text or date cell beside them is painted on its own terms.
            let is_numeric = rows
                .iter()
                .any(|row| coerce_numeric_cell(row.get(name)).is_some());

            // Date lane (invariant #11): a non-numeric declared `date` column
            // that is right-aligned, or that mixes in a cell the numeric lane
            // would take (an authored `format:` makes every cell one). Trusts
            // the resolved `align` verdict as *whether* the column
            // right-aligns; a plain right-aligned text column (e.g. a pie
            // attachment's percent-string column) never earns this lane.
            let has_date_like = rows.iter().any(|row| is_date_text(kind, row.get(name)));
            let has_lane_cell = rows
                .iter()
                .any(|row| !is_date_text(kind, row.get(name)) && cfg.format.is_some());
            let is_date = is_date_lane(is_numeric, has_date_like, cfg.align.as_deref() == Some("right"), has_lane_cell);
            // A day column: every non-blank cell is an ISO date or timestamp,
            // so the in-page menu can filter it by a range of days.
            let mut filled = rows
                .iter()
                .filter_map(|row| row.get(name))
                .filter(|v| !v.is_null() && !matches!(v, Value::String(s) if s.trim().is_empty()))
                .peekable();
            let is_day = !is_numeric
                && kind.is_temporal()
                && filled.peek().is_some()
                && filled.all(|v| iso_day(Some(v)).is_some());

            // Production cases the AUTHORED label too: `display_name =
            // (label or slug_to_text(col))` then `apply_case(display_name,
            // header_case)` — an authored lowercase
            // label is not exempt from the header font case. An authored
            // `""` is an intentional blank header, as on a support table.
            // A leaf named by a dimension value (every single-measure leaf) heads
            // with that value as `label_column_dimensions` printed it, as the
            // group levels above it do.
            let value_label = pivot
                .as_ref()
                .filter(|p| is_leaf && p.values.len() == 1)
                .and_then(|p| p.col_labels[idx - p.n_row_dims].last().cloned());
            let header = match (cfg.label.clone(), value_label) {
                (Some(l), _) => display_text::case::apply_case(&l, header_font_case)?,
                (None, Some(label)) => label,
                (None, None) => display_text::case::apply_case(
                    &display_text::slug_to_text(config_key)?,
                    header_font_case,
                )?,
            };

            Ok(ColMeta {
                name: name.to_string(),
                header,
                cfg,
                kind: kind.clone(),
                is_numeric,
                is_date,
                is_day,
                when_rules,
                row_rules: row_rules.clone(),
                pivot_leaf: pivot.as_ref().filter(|_| is_leaf).map(|p| {
                    let kind = &p.leaves[idx - p.n_row_dims];
                    PivotLeaf {
                        scale_leaves: scale_leaves[kind.measure.as_str()].clone(),
                        total: kind.total,
                    }
                }),
            })
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;

    let visible_flags: Vec<bool> = cols.iter().map(|c| c.cfg.visible != Some(false)).collect();
    let (pivot_n_row_dims, pivot_levels_visible): (usize, Vec<Vec<PivotLevel>>) = match &pivot {
        Some(p) => {
            let n_leaves_total = cols.len() - p.n_row_dims;
            let mut leaf_map: Vec<Option<usize>> = Vec::with_capacity(n_leaves_total);
            let mut next_new = 0usize;
            for i in 0..n_leaves_total {
                if visible_flags[p.n_row_dims + i] {
                    leaf_map.push(Some(next_new));
                    next_new += 1;
                } else {
                    leaf_map.push(None);
                }
            }
            let remapped_levels: Vec<Vec<PivotLevel>> = p
                .levels
                .iter()
                .map(|level| {
                    level
                        .iter()
                        .filter_map(|(label, first_leaf, n_leaves)| {
                            let new_indices: Vec<usize> = (*first_leaf..first_leaf + n_leaves)
                                .filter_map(|old| leaf_map[old])
                                .collect();
                            match (new_indices.first(), new_indices.last()) {
                                (Some(&new_first), Some(&new_last)) => {
                                    Some((label.clone(), new_first, new_last - new_first + 1))
                                }
                                _ => None,
                            }
                        })
                        .collect::<Vec<_>>()
                })
                // A level whose every group lost all its leaves paints no band.
                .filter(|level| !level.is_empty())
                .collect();
            let new_n_row_dims = visible_flags[..p.n_row_dims].iter().filter(|&&v| v).count();
            (new_n_row_dims, remapped_levels)
        }
        None => (0, Vec::new()),
    };
    let cols: Vec<ColMeta> = cols
        .into_iter()
        .zip(visible_flags)
        .filter(|(_, v)| *v)
        .map(|(c, _)| c)
        .collect();
    if cols.is_empty() {
        return Err("table: no visible columns".into());
    }
    Ok((cols, pivot_n_row_dims, pivot_levels_visible))
}

/// The rows the table lays out and their declared types: the pivot's
/// reshaped rows, else the query's.
pub(super) fn table_rows<'a>(
    query_rows: &'a [serde_json::Map<String, Value>],
    query_types: &'a ColumnTypes,
    pivot: &'a Option<PivotResult>,
) -> (&'a [serde_json::Map<String, Value>], &'a ColumnTypes) {
    match pivot {
        Some(p) => (&p.rows, &p.types),
        None => (query_rows, query_types),
    }
}

pub(super) fn bind_chart(src: Source) -> Result<Chart, Diagnostic> {
    let _formats = BoardFormats::enter(src.formats, src.sub_unit_specs);
    if let Some((resolved, rows)) = text_format::lower(src.resolved, src.rows) {
        return bind_chart(Source {
            resolved: &resolved,
            rows: &rows,
            ..src
        });
    }
    let typed = column_type::lower(src.resolved, src.rows, src.types, src.cell_text)?;
    let src = match &typed {
        Some((rows, types)) => Source { rows, types, ..src },
        None => src,
    };
    let r: Resolved =
        Deserialize::deserialize(src.resolved).map_err(|e| format!("table payload: {e}"))?;
    check_row_role(&r, src.rows)?;
    let has_row_rules = r.style.table.row.conditional.as_ref().is_some_and(|rules| !rules.is_empty());
    if has_row_rules && r.style.table.transpose {
        return Err("table: style.row.conditional is not supported with transpose".into());
    }
    if r.style.table.transpose && !src.rows.is_empty() {
        let (resolved, rows) = transposed_inputs(src.resolved, src.rows, src.types)?;
        return bind_chart(Source {
            resolved: &resolved,
            rows: &rows,
            types: &transposed_types(),
            ..src
        });
    }

    let fields = PivotFields { rows: r.rows.as_deref().unwrap_or_default(), columns: r.pivot_columns.as_deref().unwrap_or_default(), values: r.values.as_deref() };
    let mut pivot = pivot_for(&fields, r.row_role.as_deref(), r.link.is_some(), src.rows, src.types, src.cell_text)?;
    if let Some(pivot) = &mut pivot {
        label_column_dimensions(pivot, &r, fields.columns, src.types)?;
    }
    if has_row_rules && pivot.is_some() {
        return Err("table: style.row.conditional is not supported on a pivot table".into());
    }
    let (rows, types) = table_rows(src.rows, src.types, &pivot);
    let (cols, pivot_n_row_dims, pivot_levels_visible) = visible_columns(&r, rows, types, &pivot)?;
    let pivoted = pivot.is_some();
    let th = &r.style.table;
    let row_roles = resolve_row_roles(rows, r.row_role.as_deref());

    // Spark `bar` auto-max + midline refusal,
    // scanned over the FULL dataset minus summary
    // rows (a grand-total value would otherwise re-anchor every detail
    // row's bar scale). `bar-normalize`/`columns` are excluded: normalize
    // always uses an explicit `max:`/theme default, and `columns` decides
    // its own layout from its own cell array (render_spark_columns below),
    // not a table-column-wide scan.
    let mut bar_auto_max: BTreeMap<String, f64> = BTreeMap::new();
    let mut signed_columns: BTreeSet<String> = BTreeSet::new();
    for col in &cols {
        let Some(spark) = &col.cfg.spark else {
            continue;
        };
        if !matches!(spark.spark_type.as_str(), "bar" | "column") {
            continue;
        }
        let detail_values: Vec<f64> = rows
            .iter()
            .zip(row_roles.iter())
            .filter(|(_, role)| !is_summary_role(**role))
            .flat_map(|(row, _)| {
                col.scale_fields().iter().map(|f| coerce_numeric_cell(row.get(f.as_str())))
            })
            .flatten()
            .collect();
        if detail_values.iter().any(|v| *v < 0.0) {
            signed_columns.insert(col.name.clone());
        }
        if spark.spark_type == "bar" && spark.max.is_none() {
            if let Some(max_abs) = detail_values
                .iter()
                .map(|v| v.abs())
                .fold(None, |acc: Option<f64>, v| {
                    Some(acc.map_or(v, |a| a.max(v)))
                })
            {
                bar_auto_max.insert(col.name.clone(), max_abs);
            }
        }
    }

    let force_compact: BTreeSet<String> = cols
        .iter()
        .filter(|c| c.cfg.spark.is_some())
        .map(|c| c.name.clone())
        .collect();

    // Format all numeric/date-lane cells, over the FULL dataset — this
    // array feeds MEASUREMENT (column demand/word-floor/wrap, all reading
    // `.text`/`.full_prefix`/`.full_suffix`, never the anchor-masked
    // `.prefix`/`.suffix`), so it stays global regardless of pagination —
    // see `build_cell_data`'s own doc for why a paginated PAINT call
    // recomputes its own copy instead of slicing this one.
    let cell_data = build_cell_data(rows, &cols, &th.symbol_mode, &row_roles)?;
    let rows = rows.to_vec();

    Ok(Chart {
        resolved: r,
        rows,
        cols,
        pivoted,
        pivot_n_row_dims,
        pivot_levels_visible,
        row_roles,
        cell_data,
        bar_auto_max,
        signed_columns,
        force_compact,
        formats: src.formats.cloned(),
        sub_unit_specs: src.sub_unit_specs.cloned(),
    })
}

/// What drawing the chart reads of `payload`; every check here is one only a
/// drawn table makes, so the natural-width measure binds none of it.
pub(super) fn bind_drawn(chart: &Chart, payload: &Payload) -> Result<Drawn, Diagnostic> {
    let r = &chart.resolved;
    let th = &r.style.table;
    let pagination_control_height = payload
        .board_style
        .as_ref()
        .and_then(|b| b.pagination_control_height)
        .ok_or("table: the payload carries no board_style.pagination_control_height")?;

    // Authored spanners apply only when no pivot built the header groups.
    let mut header_levels = chart.pivot_levels_visible.clone();
    let row_role = r.row_role.as_deref();
    let chart_id = r.id.as_deref().unwrap_or_default();
    if let (true, Some(spanners), false) = (
        !chart.pivoted,
        r.spanners.as_deref().filter(|s| !s.is_empty()),
        chart.rows.is_empty(),
    ) {
        let queried: Vec<&str> = chart.rows[0]
            .keys()
            .map(String::as_str)
            .filter(|k| Some(*k) != row_role)
            .collect();
        let visible: Vec<&str> = chart.cols.iter().map(|c| c.name.as_str()).collect();
        let level = authored_spanner_level(chart_id, spanners, &queried, &visible)?;
        if !level.is_empty() {
            header_levels = vec![level];
        }
    }

    let font_size = th.font.size_or(11.0);
    let body_family = svg_font_family(th.font.family_or("sans-serif"));
    let numeral_family = payload
        .board_style
        .as_ref()
        .and_then(|b| b.numeral_family.clone())
        .ok_or("table: board_style.numeral_family (style.fonts.numeral) is missing")?;
    // The column-default font color replaces the font's; every authored table
    // color is validated up front. A column ID there is per-row paint, not an ink.
    let default_ink = th
        .column_defaults
        .as_ref()
        .and_then(|d| d.font.as_ref())
        .and_then(|f| f.color.as_deref())
        .filter(|c| !chart.rows.first().is_some_and(|row| row.contains_key(*c)));
    let body_color = sanitize_color(default_ink)?
        .or_else(|| th.font.color.clone())
        .unwrap_or_else(|| "#222222".to_string());
    sanitize_color(th.row.stripe.as_ref().and_then(|s| s.color.as_deref()))?;
    let link_color = sanitize_color(
        payload
            .board_style
            .as_ref()
            .and_then(|b| b.font_color.as_deref()),
    )?;
    let header_size = th.header.font.size_or(font_size);
    let header_family = th
        .header
        .font
        .family
        .as_deref()
        .map(svg_font_family)
        .unwrap_or_else(|| body_family.clone());
    let header_color = sanitize_color(th.header.font.color.as_deref())?.unwrap_or_else(|| body_color.clone());
    let header_weight = match th
        .header
        .font_compact
        .as_ref()
        .filter(|c| c.weight.is_some())
    {
        Some(compact) if font_size.trunc() <= 11.0 => compact.weight_str(),
        _ => th.header.font.weight_str(),
    };
    let look = Look {
        font_size,
        header_size,
        header_family,
        header_weight,
        header_color,
        body_color,
        link_color,
        body_family,
        numeral_family,
        pad: th.column_layout.cell_padding.trunc(),
        outer: th.outer_padding,
        row_h: th.row.height,
    };
    Ok(Drawn {
        look,
        header_levels,
        board_style: payload.board_style.clone(),
        padding: payload.padding,
        variables: payload.variables.clone(),
        filter_variables: payload.filter_variables.clone(),
        interactive_controls: payload.interactive_controls,
        truncation: payload.truncation.clone(),
        link_context: payload.link_context.clone(),
        title_shift: payload.title_shift,
        pagination_control_height,
        empty_line: crate::families::no_results::context_line(payload),
    })
}

pub fn bind(payload: &Payload) -> Result<Bound, Diagnostic> {
    if payload.is_empty_result() {
        let resolved: EmptyResolved = Deserialize::deserialize(&payload.resolved)
            .map_err(|e| format!("table payload: {e}"))?;
        // A table with columns draws their header band too, as does one with row
        // numbers, so those bind their rows. A pivot's leaf columns come from its
        // rows, so an empty pivot with none resolved has no header, row numbers or not.
        let pivoted = resolved.pivot_columns.as_ref().is_some_and(|c| !c.is_empty());
        if resolved.columns.as_ref().is_none_or(|c| c.is_empty())
            && (pivoted || !resolved.style.table.row_numbers.visible)
        {
            return Ok(Bound::Empty(Blank {
                resolved,
                padding: payload.padding,
                title_shift: payload.title_shift,
                empty_line: crate::families::no_results::context_line(payload),
            }));
        }
    }
    let chart = bind_chart(Source {
        resolved: &payload.resolved,
        rows: &payload.rows,
        types: &payload.schema.rows,
        cell_text: &payload.cell_text,
        formats: payload
            .board_style
            .as_ref()
            .and_then(|b| b.formats.as_ref()),
        sub_unit_specs: payload
            .board_style
            .as_ref()
            .and_then(|b| b.sub_unit_specs.as_ref()),
    })?;
    let drawn = bind_drawn(&chart, payload)?;
    Ok(Bound::Rows(Rows { chart, drawn }))
}
