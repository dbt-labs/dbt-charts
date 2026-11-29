//! `validate/table_glyphs.py`: a row rule's `columns.<col>` that sets `tone` or `glyph_color` needs a glyph to
//! color, from the same cell or from the chart's `style.columns.<col>`.

use board_model::chart::ChartAuthored as C;
use diagnostic::{diag, Diagnostic};
use model_core::Tri;

/// The first row-rule cell that colors a glyph it does not have, as Python raises it.
pub fn row_rule_glyph_error(id: &str, chart: &C) -> Option<Diagnostic> {
    let C::Table(table) = chart else { return None };
    let style = &table.style;
    style.row.conditional.iter().find_map(|(tested, rules)| {
        rules.iter().flatten().find_map(|rule| {
            rule.columns.iter().find_map(|(target, cell)| {
                let ink = if matches!(cell.tone, Tri::Value(_)) {
                    "tone"
                } else if matches!(cell.glyph_color, Tri::Value(_)) {
                    "glyph_color"
                } else {
                    return None;
                };
                let column_glyph = style.columns.get(target).is_some_and(|c| matches!(c.glyph, Tri::Value(_)));
                (!matches!(cell.glyph, Tri::Value(_)) && !column_glyph)
                    .then(|| diag::err_table_glyph_ink_without_glyph(id, tested.as_str(), ink, target.as_str()))
            })
        })
    })
}
