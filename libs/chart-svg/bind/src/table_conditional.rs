//! What a table's conditional rules paint on a cell: `style.columns.<col>.conditional` (tested against the cell's own
//! value) and `style.row.conditional` (tested against any column of the row, painting every cell of the row or
//! the cells it names). Every matching rule applies, the later
//! winning per key, and a `default: true` rule applies only when no other rule matched. A cell's own rules sit
//! over the row's, which sit over the column's static paint. A rule the table cannot paint
//! (a glyph, a named font, a color or weight the engine drops, or a row rule the engine
//! rejects) is refused by name.

use std::collections::HashMap;

use board_model::facet::{Color, ColorOrColumn};
use board_model::primitives::{ColumnPalette, GlyphText, ScalePalette, Tone};
use board_model::style::font::NamedFont;
use board_model::style::kpi::KpiTonesStyle;
use board_model::style::table::{ColumnFontStyleConditional, ColumnScaleConfig, ColumnScaleTargetConfig, TableColumnConfig, TableColumnConfigConditional, TableRowStyleConditional};
use indexmap::IndexMap;
use serde_json::{Map, Value};

use crate::bound::{CellPaint, RowRole};
use crate::color_scale::{self, interpolate_scale_color, nice_domain, resolve_hinge, scale_domain};
use crate::table::{sanitized_color, VALID_FONT_WEIGHTS};
use diagnostic::{diag, Diagnostic};
use pyrepr::py_repr;
use crate::conditional::{
    has_aggregate, matching, named_font, resolve_column_aggregates, tone_color,
};
use column_types::Dataset;

/// A tested column's rules, as `style.row.conditional` keys them.
pub type RowRules = IndexMap<String, Vec<TableRowStyleConditional>>;

/// The keys the matched rules set, each unset until a rule sets it.
#[derive(Default)]
struct Set {
    background: Option<String>,
    ink: Option<String>,
    weight: Option<String>,
    slant: Option<String>,
    decoration: Option<String>,
    glyph: Option<String>,
    glyph_color: Option<String>,
}

impl Set {
    fn glyph(&mut self, glyph: Option<&GlyphText>, color: Option<&Color>, tone: Option<Tone>, tones: &KpiTonesStyle) {
        let tone_hex = tone.map(|tone| tone_color(tones, tone));
        apply_glyph_keys(&mut self.glyph, &mut self.glyph_color, glyph.map(GlyphText::as_str), color.map(Color::as_str), tone_hex);
    }
}

/// A cell's glyph and the `fill` that paints it.
pub type GlyphPaint = (Option<String>, Option<String>);

/// `apply_rule_outputs`' glyph keys, over the rule's values: a rule that sets a `glyph` clears the color an earlier
/// rule left, then its own `glyph_color`, or else its `tone`'s color (`tone_hex`), paints it.
pub fn apply_glyph_keys(glyph_out: &mut Option<String>, color_out: &mut Option<String>, glyph: Option<&str>, color: Option<&str>, tone_hex: Option<&str>) {
    if let Some(glyph) = glyph {
        *glyph_out = Some(glyph.to_string());
        *color_out = None;
    }
    if let Some(color) = color.or(tone_hex) {
        *color_out = Some(color.to_string());
    }
}

/// `resolve_cell_style`'s glyph precedence: a column rule's glyph (with its own color) beats a row rule's patch, which
/// beats the column's; the column's glyph takes the patch's color, else its own.
pub fn resolve_glyph(rule: GlyphPaint, row: GlyphPaint, column: GlyphPaint) -> GlyphPaint {
    if rule.0.is_some() {
        rule
    } else if row.0.is_some() {
        row
    } else {
        (column.0, row.1.or(column.1))
    }
}

/// Whether some source (the column, one of its rules, a row rule's patch for it) can set a glyph on its cells.
pub fn glyph_possible(column: bool, rule: bool, row_patch: bool) -> bool {
    column || rule || row_patch
}

/// `glyph_run`: the text painted ahead of a text cell's value, the glyph and its separating space.
pub fn glyph_run(glyph: Option<&str>) -> String {
    glyph.map_or_else(String::new, |glyph| format!("{glyph} "))
}

/// A Python list of strings as `repr` prints it.
fn py_names(mut names: Vec<&str>) -> String {
    names.sort_unstable();
    format!("[{}]", names.iter().map(|name| py_repr(&Value::String((*name).to_string()))).collect::<Vec<_>>().join(", "))
}

/// Everything about the rules that does not depend on a row. A row rule the engine rejects
/// (`resolve_mark_conditional`, the row-conditional resolve) is its `ERR-INTERNAL` `ValueError`, raised in its order;
/// a rule the table cannot paint is refused by name. `shown` is the query's visible columns,
/// which a row rule's `columns` may name.
pub fn check(row_rules: &RowRules, first: Option<&Map<String, Value>>, shown: &[&str], transposed: bool) -> Result<(), Diagnostic> {
    if transposed && !row_rules.is_empty() {
        return Err(Diagnostic::raised_by_resolve("ValueError: style.row.conditional is not supported with transpose: true: the rows become columns. Use style.columns.<col>.conditional."));
    }
    let mut owners: HashMap<String, &str> = HashMap::new();
    for (tested, rules) in row_rules {
        // With no row there is no column to name: the engine skips the lookup.
        if let Some(first) = first.filter(|first| !first.contains_key(tested)) {
            let available = py_names(first.keys().map(String::as_str).collect());
            return Err(Diagnostic::raised_by_resolve(format!("ValueError: style.row.conditional targets column '{tested}' which is not in the query result. Available: {available}")));
        }
        for path in rules.iter().flat_map(patched) {
            let owner = *owners.entry(path.clone()).or_insert(tested);
            if owner != tested {
                return Err(Diagnostic::raised_by_resolve(format!("ValueError: style.row.conditional columns '{owner}' and '{tested}' both patch {path}; rules on two columns may not set the same property")));
            }
        }
    }
    for (tested, rules) in row_rules.iter().filter(|_| first.is_some()) {
        for (target, _) in rules.iter().flat_map(|rule| &rule.columns) {
            if !shown.contains(&target.as_str()) {
                return Err(Diagnostic::raised_by_resolve(format!("ValueError: style.row.conditional.{tested} targets columns.{target}, which is not a visible query column. Visible: {}", py_names(shown.to_vec()))));
            }
        }
    }
    Ok(())
}

/// A column's own rules, which the engine checks before any row rule: its column must be in
/// the query result, a rule's tone or glyph color needs a glyph, then an aggregate is refused.
pub fn check_column_rules(authored: &IndexMap<String, TableColumnConfig>, first: Option<&Map<String, Value>>, pivot: bool) -> Result<(), Diagnostic> {
    for (name, config) in authored.iter().filter(|(_, config)| !config.conditional.is_empty()) {
        // A pivot's leaf names only exist after its reshape, and with no row there is no column to name.
        if let Some(first) = first.filter(|first| !pivot && !first.contains_key(name)) {
            let available = py_names(first.keys().map(String::as_str).collect());
            return Err(Diagnostic::raised_by_resolve(format!("ValueError: style.columns.{name}.conditional targets column '{name}' which is not in the query result. Available: {available}")));
        }
        let sets_color = config
            .conditional
            .iter()
            .any(|rule| rule.tone.is_some() || rule.glyph_color.is_some());
        if sets_color
            && !glyph_possible(
                config.glyph.is_some(),
                config.conditional.iter().any(|rule| rule.glyph.is_some()),
                false,
            )
        {
            return Err(Diagnostic::raised_by_resolve(format!("ValueError: style.columns.{name}.conditional sets tone or glyph_color without a glyph: set glyph in a rule or in style.columns.{name}.")));
        }
        if pivot
            && config
                .conditional
                .iter()
                .any(|rule| has_aggregate(&rule.predicate))
        {
            return Err(Diagnostic::raised_by_resolve(format!("ValueError: style.columns.{name}.conditional: a pivot table's rule cannot take an aggregate function; name a literal")));
        }
    }
    Ok(())
}

/// Whether any column or row rule compares to an aggregate.
pub fn has_aggregates(columns: &IndexMap<String, TableColumnConfig>, row_rules: &RowRules) -> bool {
    columns.values().flat_map(|config| &config.conditional)
        .any(|rule| has_aggregate(&rule.predicate))
        || row_rules
            .values()
            .flatten()
            .any(|rule| has_aggregate(&rule.predicate))
}

/// `columns` and `row_rules` with each aggregate operand computed over its
/// column's non-null cells in `dataset`. A pivot's rules take no aggregate and a transposed table's row rules paint nothing, so
/// neither is resolved (`check_column_rules` and `check` raise their errors).
pub fn resolve_aggregates(
    columns: &mut IndexMap<String, TableColumnConfig>,
    row_rules: &mut RowRules,
    dataset: &Dataset,
    pivot: bool,
    transposed: bool) -> Result<(), Diagnostic> {
    if !pivot {
        for (name, config) in columns.iter_mut() {
            let at = format!("style.columns.{name}.conditional");
            config.conditional = resolve_column_aggregates(&config.conditional, |rule| &rule.predicate, |rule| &mut rule.predicate, name, dataset, &at)?;
        }
    }
    if !transposed && !pivot {
        for (name, rules) in row_rules.iter_mut() {
            let at = format!("style.row.conditional.{name}");
            *rules = resolve_column_aggregates(rules, |rule| &rule.predicate, |rule| &mut rule.predicate, name, dataset, &at)?;
        }
        row_rules.retain(|_, rules| !rules.is_empty());
    }
    Ok(())
}

/// The patched properties over a row rule: the dotted path of every key the rule sets.
fn patched(rule: &TableRowStyleConditional) -> Vec<String> {
    let font = |prefix: &str, font: &ColumnFontStyleConditional| -> Vec<String> {
        [("extends", font.extends.is_some()), ("color", font.color.is_some()), ("weight", font.weight.is_some()), ("style", font.style.is_some()), ("decoration", font.decoration.is_some())]
            .into_iter()
            .filter(|(_, set)| *set)
            .map(|(key, _)| format!("{prefix}font.{key}"))
            .collect()
    };
    let mut paths: Vec<String> = rule.background.iter().map(|_| "background".to_string()).chain(rule.font.iter().flat_map(|f| font("", f))).collect();
    for (target, patch) in &rule.columns {
        let prefix = format!("columns.{target}.");
        let before = [("tone", patch.tone.is_some()), ("background", patch.background.is_some())];
        let after = [("glyph", patch.glyph.is_some()), ("glyph_color", patch.glyph_color.is_some())];
        paths.extend(before.into_iter().filter(|(_, set)| *set).map(|(key, _)| format!("{prefix}{key}")));
        paths.extend(patch.font.iter().flat_map(|f| font(&prefix, f)));
        paths.extend(after.into_iter().filter(|(_, set)| *set).map(|(key, _)| format!("{prefix}{key}")));
    }
    paths
}

/// Whether any rule or the column itself can set a `glyph` on `column`'s cells.
pub fn can_glyph(config: Option<&TableColumnConfig>, column: &str, row_rules: &RowRules) -> bool {
    glyph_possible(
        config.is_some_and(|config| config.glyph.is_some()),
        config.is_some_and(|config| config.conditional.iter().any(|rule| rule.glyph.is_some())),
        row_rules.values().flatten().any(|rule| rule.columns.get(column).is_some_and(|patch| patch.glyph.is_some())),
    )
}

/// What one matched rule sets, a color through `color` (a color it reads as none clears what an earlier
/// rule set, as the engine's merge then drops it). A rule's font takes the color and weight of the named font it extends under
/// its own (`rule_font`, against `fonts`).
fn apply(out: &mut Set, background: Option<&ColorOrColumn>, font: Option<&ColumnFontStyleConditional>, fonts: &IndexMap<String, NamedFont>) -> Result<(), Diagnostic> {
    if let Some(background) = background {
        out.background = Some(background.as_str().to_string());
    }
    if let Some(font) = font {
        // `check_named_fonts` raised an unknown name before any rule is applied.
        let named = named_font(font.extends.as_ref(), fonts, "a table rule font")?;
        if let Some(ink) = font.color.as_ref().map(ColorOrColumn::as_str).or(named.and_then(|named| named.color.as_ref()).map(Color::as_str)) {
            out.ink = Some(ink.to_string());
        }
        if let Some(weight) = font.weight.as_ref().or(named.and_then(|named| named.weight.as_ref())) {
            out.weight = Some(crate::table::css_weight(weight));
        }
        if let Some(slant) = font.style.or(named.and_then(|named| named.style)) {
            out.slant = Some(slant.as_str().to_string());
        }
        if let Some(decoration) = font.decoration.or(named.and_then(|named| named.decoration)) {
            out.decoration = Some(decoration.as_str().to_string());
        }
    }
    Ok(())
}

/// One `scale` target (`background` or `color`) of a column: the stops, the bounds and pivot it authors and the color a
/// null takes (`resolve_cell_style`'s scale layer). Its domain is the rows a page paints, so it is fixed at paint.
#[derive(Debug, Clone, PartialEq)]
pub struct ScaleTarget {
    stops: Vec<String>,
    target: color_scale::ScaleTarget,
    null_color: Option<String>,
    /// The spec the column prints through, whose `%` an `auto` hinge reads.
    format: Option<String>,
    /// `(canvas, ink)` for a diverging palette under `scale_palettes_follow_ink`: a cell is the canvas, textured in the ink at
    /// its step of the diverging ramp, hatch below the hinge and dots above, denser with distance from it.
    folded: Option<(String, String)>,
    /// `(text, canvas)` when `stops` are tints of the ink: a number on a cell takes whichever reads more on its tint.
    text_on: Option<(String, String)>,
}

/// The fill and ink a scale paints on one cell, and the texture over the fill of a folded scale's cell: its step of the diverging
/// ramp and the color it is drawn in.
pub type ScaledPaint = (Option<String>, Option<String>, Option<(usize, String)>);
/// One cell's fill and, on a folded scale, its texture: the step of the diverging ramp and the color it is drawn in.
type CellFill = Option<(String, Option<(usize, String)>)>;

/// What a cell holds for a scale: nothing, text (which no scale paints), or a number.
#[derive(Debug, Clone, PartialEq)]
enum ScaleCell {
    Null,
    Other,
    Number(f64),
}

/// A column's `scale`: what it paints on each cell's fill and ink, over the cells of the rows each page draws.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ColumnScale {
    background: Option<ScaleTarget>,
    ink: Option<ScaleTarget>,
    cells: Vec<ScaleCell>,
}

/// Every named scale palette of `columns` carved, in the scale-stops bake' order (a column's background, then its ink), so the first
/// one the engine raises on is the error.
pub fn check_carves(columns: &IndexMap<String, TableColumnConfig>, carve: &Carve<'_>) -> Result<(), board_model::palette::Raised> {
    for scale in columns.values().filter_map(|column| column.scale.as_ref()) {
        for target in [&scale.background, &scale.color].into_iter().flatten() {
            if let ColumnPalette::Name(name) = &target.palette {
                board_model::palette::table_palette_list(name.as_str(), carve.text_color, carve.dark_canvas)?;
            }
        }
    }
    Ok(())
}

/// What a table's named scale palettes are carved against: the cell text's color and whether the canvas is dark.
pub struct Carve<'a> {
    pub text_color: &'a str,
    pub dark_canvas: bool,
    /// `(canvas, ink)` when the theme sets `scale_palettes_follow_ink`: a named sequential palette shades in tints of the ink.
    pub ink_tints: Option<(String, &'a str)>,
}

impl ScaleTarget {
    fn new(config: &ColumnScaleTargetConfig, format: Option<&str>, carve: Option<&Carve<'_>>) -> Result<Self, Diagnostic> {
        let (mut folded, mut text_on) = (None, None);
        let (stops, palette) = match (&config.palette, carve) {
            (ColumnPalette::Colors(colors), _) => (colors.iter().map(|color| color.as_str().to_string()).collect(), ScalePalette::Colors(colors.clone())),
            (ColumnPalette::Name(name), Some(carve)) => {
                // `check_carves` raised what the engine raises.
                let named = board_model::palette::table_palette_list(name.as_str(), carve.text_color, carve.dark_canvas)
                    .map_err(|_| diag::err_internal("a named scale palette that passed check_carves is carved again"))?;
                let family = board_model::palette::palette_family(name.as_str()).map_err(|e| diag::err_internal(e.to_string()))?;
                let stops = match &carve.ink_tints {
                    Some((canvas, ink)) if matches!(family, "sequential" | "diverging") => {
                        folded = (family == "diverging").then(|| (canvas.clone(), ink.to_string()));
                        text_on = Some((carve.text_color.to_string(), canvas.clone()));
                        board_model::palette::table_tint_list(canvas, ink, named.len()).map_err(|e| diag::err_internal(e.to_string()))?
                    }
                    _ => named,
                };
                (stops, ScalePalette::Name(name.clone()))
            }
            (ColumnPalette::Name(_), None) => return Err(diag::err_internal("a named scale palette is carved against the table's text and canvas")),
        };
        let target = color_scale::ScaleTarget::read(palette, &config.rest);
        Ok(ScaleTarget { stops, target, null_color: config.rest.null_color.as_ref().map(|color| color.as_str().to_string()), format: format.map(str::to_string), folded, text_on })
    }

    /// Each cell's color over the domain of the numbers of the rows painted: a null the `null_color` (if any), a number
    /// its place on the stops, text none (`coerce_numeric_cell` reads numbers, never text). A `summary` row is
    /// outside the domain and takes no color.
    fn colors(&self, cells: &[ScaleCell], summary: &[bool]) -> Vec<Result<CellFill, Diagnostic>> {
        let target = &self.target;
        let counted = || cells.iter().zip(summary).filter(|(_, summary)| !**summary).map(|(cell, _)| cell);
        let raw = scale_domain(counted().filter_map(|cell| if let ScaleCell::Number(number) = cell { Some(*number) } else { None }), target.min, target.max);
        let (lo, hi) = nice_domain(target.min, target.max, target.nice.unwrap_or(false), raw);
        let hinge = resolve_hinge(target.hinge.as_ref(), raw.0, raw.1, self.format.as_deref());
        cells
            .iter()
            .zip(summary)
            .map(|(cell, summary)| match cell {
                _ if *summary => Ok(None),
                ScaleCell::Null => Ok(self.null_color.clone().map(|color| (color, None))),
                ScaleCell::Other => Ok(None),
                ScaleCell::Number(number) => match (&self.folded, hinge) {
                    // A diverging palette with no hinge pivots at the middle of its domain, as an unfolded one does.
                    (Some((canvas, ink)), hinge) => {
                        let hinge = hinge.unwrap_or((lo + hi) / 2.0);
                        let step = crate::color_scale::diverging_step(*number, hinge, (lo, hi), target.arm_mode == "asymmetric");
                        Ok(Some((canvas.clone(), step.map(|step| (step, ink.clone())))))
                    }
                    // `resolve_palette_stops` and `interpolate_scale_color` raise as the first numeric cell paints, so a column with no
                    // number paints whatever palette it was given.
                    _ => interpolate_scale_color(*number, lo, hi, &self.stops, hinge, &target.arm_mode).map(|color| Some((color, None))),
                },
            })
            .collect()
    }
}

impl ColumnScale {
    /// `format`: the spec the column prints through.
    pub fn new(config: Option<&ColumnScaleConfig>, rows: &[Map<String, Value>], column: &str, format: Option<&str>, carve: Option<&Carve<'_>>) -> Result<Self, Diagnostic> {
        let Some(config) = config else { return Ok(Self::default()) };
        // The theme's ink shades a background; a number's color keeps its named palette as authored.
        let plain = carve.map(|carve| Carve { text_color: carve.text_color, dark_canvas: carve.dark_canvas, ink_tints: None });
        let target = |target: &Option<ColumnScaleTargetConfig>, carve: Option<&Carve<'_>>| target.as_ref().map(|target| ScaleTarget::new(target, format, carve)).transpose();
        let cells = rows
            .iter()
            .map(|row| match row.get(column).filter(|cell| !cell.is_null()) {
                None => ScaleCell::Null,
                Some(cell) => cell.as_f64().map_or(ScaleCell::Other, ScaleCell::Number),
            })
            .collect();
        Ok(ColumnScale { background: target(&config.background, carve)?, ink: target(&config.color, plain.as_ref())?, cells })
    }

    pub fn is_set(&self) -> bool {
        self.background.is_some() || self.ink.is_some()
    }

    /// The fill and ink the scale paints on each row of `page`, whose numbers alone fix its domain
    /// (`scale_rows` is the rows a draw call paints); a summary or total row (`roles`) is neither in the domain nor
    /// painted (`resolve_cell_style`'s `is_summary_role` gate).
    pub fn colors(&self, page: std::ops::Range<usize>, roles: &[RowRole]) -> Vec<Result<ScaledPaint, Diagnostic>> {
        let summary: Vec<bool> = roles[page.clone()].iter().map(|role| role.is_summary()).collect();
        let cells = &self.cells[page];
        let of = |target: &Option<ScaleTarget>| target.as_ref().map_or_else(|| vec![Ok(None); cells.len()], |target| target.colors(cells, &summary));
        // The engine raises a cell's palette error as it paints that cell, its background's before its ink's.
        let text_on = self.background.as_ref().and_then(|target| target.text_on.as_ref());
        of(&self.background)
            .into_iter()
            .zip(of(&self.ink))
            .map(|(background, ink)| {
                let (fill, texture) = background?.map_or((None, None), |(fill, texture)| (Some(fill), texture));
                // A number on a tint of the ink: the text or canvas color, whichever reads more on it.
                let on_tint = match (text_on, &fill) {
                    (Some((text, canvas)), Some(fill)) => {
                        let reads = |ink: &str| color::wcag_contrast(ink, fill).map_err(diag::err_internal);
                        Some(if reads(canvas)? > reads(text)? { canvas.clone() } else { text.clone() })
                    }
                    _ => None,
                };
                Ok((fill, ink?.map(|(ink, _)| ink).or(on_tint), texture))
            })
            .collect()
    }
}

/// `resolve_cell_style` for the keys a rule sets: the cell of `column` in `row`, its `base` paint under the
/// row rules, which sit under the column's own rules.
pub fn cell_paint(base: &CellPaint, tones: &KpiTonesStyle, fonts: &IndexMap<String, NamedFont>, column: &str, own: &[TableColumnConfigConditional], row_rules: &RowRules, row: &Map<String, Value>) -> Result<CellPaint, Diagnostic> {
    let mut by_cell = Set::default();
    for rule in matching(own, |rule| &rule.predicate, column, row.get(column).filter(|cell| !cell.is_null()), "table")? {
        apply(&mut by_cell, rule.background.as_ref(), rule.font.as_ref(), fonts)?;
        by_cell.glyph(rule.glyph.as_ref(), rule.glyph_color.as_ref(), rule.tone, tones);
    }
    let (mut whole_row, mut named) = (Set::default(), Set::default());
    for (tested, rules) in row_rules {
        for rule in matching(rules, |rule| &rule.predicate, tested, row.get(tested).filter(|cell| !cell.is_null()), "table")? {
            apply(&mut whole_row, rule.background.as_ref(), rule.font.as_ref(), fonts)?;
            if let Some(patch) = rule.columns.get(column) {
                apply(&mut named, patch.background.as_ref(), patch.font.as_ref(), fonts)?;
                named.glyph(patch.glyph.as_ref(), patch.glyph_color.as_ref(), patch.tone, tones);
            }
        }
    }
    let (glyph, glyph_color) = resolve_glyph((by_cell.glyph, by_cell.glyph_color), (named.glyph.take(), named.glyph_color.take()), (base.glyph.clone(), base.glyph_color.clone()));
    // `resolve_row_cell_style`: a row rule's patch for the cell over the row's own outputs, each read column-ID first and then
    // `sanitized_color`'d (a weight kept only when it is a CSS weight); what reads as none leaves the static paint under it.
    let row_value = |patch: Option<String>, whole: Option<String>| patch.or(whole).and_then(|spec| crate::table::style_value(&spec, row));
    let row_paint = |patch, whole| row_value(patch, whole).and_then(|raw| sanitized_color(&raw));
    let valid = |weight: &String| VALID_FONT_WEIGHTS.contains(&weight.as_str());
    let row_weight = row_value(named.weight, whole_row.weight).filter(valid);
    Ok(CellPaint {
        glyph,
        glyph_color,
        own_background: by_cell.background.is_some(),
        own_ink: by_cell.ink.is_some(),
        ink_authored: base.ink_authored,
        // A column rule's color is painted as written: the engine validates none of it.
        background: by_cell.background.or_else(|| row_paint(named.background, whole_row.background)).or_else(|| base.background.clone()),
        ink: by_cell.ink.or_else(|| row_paint(named.ink, whole_row.ink)).or_else(|| base.ink.clone()),
        // layout.rs:`paint_data_rows`: a rule's weight over the row's, kept only when it is a CSS weight, else the column's.
        weight: by_cell.weight.or(row_weight).filter(valid).or_else(|| base.weight.clone()),
        slant: by_cell.slant.or(named.slant.or(whole_row.slant)).or_else(|| base.slant.clone()),
        decoration: by_cell.decoration.or(named.decoration.or(whole_row.decoration)).or_else(|| base.decoration.clone()),
        texture: base.texture.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tones() -> KpiTonesStyle {
        board_model::fixtures::build(&json!({"positive": "#00ff00", "negative": "#ff0000", "warning": "#ffaa00", "info": "#0000ff"})).unwrap()
    }

    fn rules(list: Value) -> Vec<TableColumnConfigConditional> {
        list.as_array().unwrap().iter().map(|rule| board_model::fixtures::build(rule).unwrap()).collect()
    }

    fn row(score: Value) -> Map<String, Value> {
        Map::from_iter([("score".to_string(), score), ("status".to_string(), json!("open"))])
    }

    fn paint(own: Value, row_rules: Value, cell: Value) -> CellPaint {
        let row_rules: RowRules = serde_json::from_value::<IndexMap<String, Vec<Value>>>(row_rules).unwrap().into_iter().map(|(column, list)| (column, list.iter().map(|rule| board_model::fixtures::build(rule).unwrap()).collect())).collect();
        cell_paint(&CellPaint { background: Some("#111111".into()), ..CellPaint::default() }, &tones(), &IndexMap::new(), "score", &rules(own), &row_rules, &row(cell)).unwrap()
    }

    #[test]
    fn a_later_matching_rule_wins_per_key_and_keeps_the_keys_it_leaves() {
        let own = json!([{"gt": 1, "background": "#aaaaaa", "font": {"weight": "bold"}}, {"gt": 50, "background": "#bbbbbb"}]);
        let painted = paint(own, json!({}), json!(60));
        assert_eq!((painted.background.as_deref(), painted.weight.as_deref()), (Some("#bbbbbb"), Some("bold")));
    }

    #[test]
    fn a_default_rule_applies_only_when_no_other_rule_matched() {
        let own = json!([{"gt": 50, "background": "#aaaaaa"}, {"default": true, "background": "#bbbbbb"}]);
        assert_eq!(paint(own.clone(), json!({}), json!(60)).background.as_deref(), Some("#aaaaaa"));
        assert_eq!(paint(own, json!({}), json!(5)).background.as_deref(), Some("#bbbbbb"));
    }

    #[test]
    fn a_numeric_string_is_no_number_to_an_ordering_rule() {
        let own = json!([{"gt": 1, "background": "#aaaaaa"}]);
        assert_eq!(paint(own, json!({}), json!("60")).background.as_deref(), Some("#111111"));
    }

    #[test]
    fn a_cells_own_rule_beats_a_named_cell_patch_which_beats_the_row_paint_over_the_column() {
        let row_rules = json!({"status": [{"eq": "open", "background": "#222222", "columns": {"score": {"background": "#333333"}}}]});
        assert_eq!(paint(json!([]), row_rules.clone(), json!(1)).background.as_deref(), Some("#333333"));
        let own = json!([{"gt": 0, "background": "#444444"}]);
        assert_eq!(paint(own, row_rules, json!(1)).background.as_deref(), Some("#444444"));
        let whole_row = json!({"status": [{"eq": "open", "background": "none"}]});
        assert_eq!(paint(json!([]), whole_row, json!(1)).background.as_deref(), Some("transparent"));
    }

    /// layout.rs:`paint_data_rows` and table/bind.rs:`resolve_row_cell_style`, as the engine's `dct render` draws them: a column rule's color
    /// is painted as written, whatever it holds; a row rule's is read column-ID first and `sanitized_color`'d, and one that reads as
    /// none leaves the column's paint; a weight outside `VALID_FONT_WEIGHTS` leaves the column's weight.
    #[test]
    fn a_rule_paints_its_color_and_weight_as_recorded() {
        let base = CellPaint { background: Some("#111111".into()), weight: Some("600".into()), ..CellPaint::default() };
        let cell = |own: Value, row_rules: Value, row: Value| {
            let row_rules: RowRules = board_model::fixtures::build(&row_rules).unwrap();
            cell_paint(&base, &tones(), &IndexMap::new(), "score", &rules(own), &row_rules, row.as_object().unwrap()).unwrap()
        };
        let one = json!({"score": 1, "status": "open", "shade": "#abcdef"});
        for (spec, painted) in [("crimson", "crimson"), ("none", "none"), ("notacolor", "notacolor"), ("#fde", "#fde")] {
            assert_eq!(cell(json!([{"gt": 0, "background": spec}]), json!({}), one.clone()).background.as_deref(), Some(painted), "{spec}");
        }
        for (spec, painted) in [("none", Some("transparent")), ("crimson", Some("#dc143c")), ("notacolor", Some("#111111")), ("shade", Some("#abcdef")), ("#fde", Some("#fde"))] {
            assert_eq!(cell(json!([]), json!({"status": [{"eq": "open", "background": spec}]}), one.clone()).background.as_deref(), painted, "{spec}");
        }
        assert_eq!(cell(json!([{"gt": 0, "font": {"weight": "heavy"}}]), json!({}), one.clone()).weight.as_deref(), Some("600"));
        assert_eq!(cell(json!([{"gt": 0, "font": {"weight": 700}}]), json!({}), one.clone()).weight.as_deref(), Some("700"));
        assert_eq!(cell(json!([]), json!({"status": [{"eq": "open", "font": {"weight": "heavy"}}]}), one).weight.as_deref(), Some("600"));
    }

    /// A column's own `font.style` and `font.decoration` paint its cells under the rules; a matching rule's key wins.
    #[test]
    fn a_columns_static_slant_and_decoration_paint_under_a_matching_rule() {
        let base = CellPaint { slant: Some("italic".into()), decoration: Some("underline".into()), ..CellPaint::default() };
        let cell = |own: Value| cell_paint(&base, &tones(), &IndexMap::new(), "score", &rules(own), &RowRules::new(), &row(json!(60))).unwrap();
        let plain = cell(json!([]));
        assert_eq!((plain.slant.as_deref(), plain.decoration.as_deref()), (Some("italic"), Some("underline")));
        let ruled = cell(json!([{"gt": 1, "font": {"decoration": "line-through"}}]));
        assert_eq!((ruled.slant.as_deref(), ruled.decoration.as_deref()), (Some("italic"), Some("line-through")));
    }

    /// A rule's `font` sets the ink, weight, slant and decoration of the cell; a weight is printed as a CSS weight.
    #[test]
    fn a_rule_font_sets_ink_weight_slant_and_decoration() {
        let own = json!([{"gt": 0, "font": {"color": "#333333", "weight": 700, "style": "italic", "decoration": "underline"}}]);
        let painted = paint(own, json!({}), json!(1));
        assert_eq!((painted.ink.as_deref(), painted.weight.as_deref(), painted.slant.as_deref(), painted.decoration.as_deref()), (Some("#333333"), Some("700"), Some("italic"), Some("underline")));
    }

    /// A later rule that sets a glyph clears the color an earlier rule left; a rule's `tone` colors its glyph from the board's tones and an
    /// explicit `glyph_color` beats the tone.
    #[test]
    fn a_glyph_rule_clears_an_earlier_glyph_color_and_a_tone_colors_its_glyph() {
        let glyphed = |own: Value, cell: i64| {
            let painted = paint(own, json!({}), json!(cell));
            (painted.glyph, painted.glyph_color)
        };
        let popped = json!([{"gt": 0, "glyph": "a", "glyph_color": "#ff0000"}, {"gt": 10, "glyph": "b"}]);
        assert_eq!(glyphed(popped.clone(), 20), (Some("b".to_string()), None));
        assert_eq!(glyphed(popped, 5), (Some("a".to_string()), Some("#ff0000".to_string())));
        assert_eq!(glyphed(json!([{"gt": 90, "glyph": "x", "tone": "warning"}]), 95), (Some("x".to_string()), Some("#ffaa00".to_string())));
        assert_eq!(glyphed(json!([{"gt": 90, "glyph": "x", "glyph_color": "#abcdef", "tone": "warning"}]), 95), (Some("x".to_string()), Some("#abcdef".to_string())));
    }

    /// A row rule paints its row's cells; a cell it names in `columns` takes that patch, glyph included, over the row's paint; a row it
    /// does not match is left to the column.
    #[test]
    fn a_row_rule_paints_the_row_and_a_named_cell_patch_beats_it() {
        let rules = json!({"status": [{"eq": "open", "background": "#111111", "columns": {"score": {"background": "#222222", "glyph": "x"}}}]});
        let named = paint(json!([]), rules.clone(), json!(1));
        assert_eq!((named.background.as_deref(), named.glyph.as_deref()), (Some("#222222"), Some("x")));
        let (row_rules, other) = (rules.as_object().unwrap().clone(), "other");
        let rules: RowRules = board_model::fixtures::build(&Value::Object(row_rules)).unwrap();
        let elsewhere = cell_paint(&CellPaint::default(), &tones(), &IndexMap::new(), other, &[], &rules, &row(json!(1))).unwrap();
        assert_eq!((elsewhere.background.as_deref(), elsewhere.glyph), (Some("#111111"), None));
        let calm = cell_paint(&CellPaint::default(), &tones(), &IndexMap::new(), "score", &[], &rules, &Map::from_iter([("status".to_string(), json!("closed")), ("score".to_string(), json!(1))])).unwrap();
        assert_eq!(calm.background, None);
    }

    fn scale(config: Value, rows: &[Map<String, Value>]) -> ColumnScale {
        ColumnScale::new(Some(&board_model::fixtures::build(&config).unwrap()), rows, "score", None, None).unwrap()
    }

    #[test]
    fn a_scale_paints_numbers_and_nulls_and_leaves_text_alone_over_the_rows_it_is_given() {
        let rows = [row(json!(0)), row(json!(10)), row(json!(5)), row(Value::Null), row(json!("5"))];
        let scale = scale(json!({"background": {"palette": ["#000000", "#ffffff"], "null_color": "#eeeeee"}}), &rows);
        let fill = |page: std::ops::Range<usize>| scale.colors(page, &[RowRole::Value; 5]).into_iter().map(|paint| paint.unwrap().0).collect::<Vec<_>>();
        assert_eq!(fill(0..5), [Some("#000000".to_string()), Some("#ffffff".into()), Some("#808080".into()), Some("#eeeeee".into()), None]);
        assert_eq!(fill(1..3), [Some("#ffffff".to_string()), Some("#000000".into())]);
    }

    #[test]
    fn a_summary_row_is_outside_the_domain_and_takes_no_color() {
        let rows = [row(json!(0)), row(json!(10)), row(json!(100))];
        let scale = scale(json!({"background": {"palette": ["#000000", "#ffffff"]}}), &rows);
        let fill = scale.colors(0..3, &[RowRole::Value, RowRole::Value, RowRole::Total]).into_iter().collect::<Result<Vec<_>, _>>().unwrap();
        assert_eq!(fill, [(Some("#000000".to_string()), None, None), (Some("#ffffff".to_string()), None, None), (None, None, None)]);
    }
}
