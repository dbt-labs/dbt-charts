//! `palette_unsupported.py`: `WARN-PALETTE-UNSUPPORTED` for each discouraged palette name a chart authors, as its categorical
//! palette or as a continuous color scale. The palette still draws as authored.
//!
//! A categorical palette name is baked to stops by the cascade, so the name is read off the layers it was merged from
//! (`Resolved::raw`, the scope's, and the chart's own tier), as `_effective_warned_palette` does.

use board_model::chart::Chart;
use board_model::palette::warned_palette;
use board_model::primitives::{ColumnPalette, PaletteChoice, ScalePalette};
use diagnostic::{diag, Diagnostic, ModelPath};
use model_core::Tri;

use board_model::ids::ItemId;
use board_model::style::style::Style;
use model_core::Leaf;

use crate::derived::Placed;

fn warning(chart_id: &str, path: Option<String>, authored: &str) -> Option<Diagnostic> {
    let (requested, recommended) = warned_palette(authored)?;
    let found = diag::warn_palette_unsupported(chart_id, requested, recommended).with_field("palette");
    Some(match path {
        Some(path) => found.at_path(ModelPath(path.split('.').map(String::from).collect())),
        None => found,
    })
}

fn name_of(choice: &PaletteChoice) -> Option<&str> {
    match choice {
        PaletteChoice::Name(name) => Some(name.as_str()),
        PaletteChoice::Colors(_) => None,
    }
}

/// The `color.categorical.palette` a chart's own style `layer` authors, as `ChartStyles::own_palette_names` holds it, read before the
/// cascade bakes a name to stops. `slot` is the chart's `style.charts.<slot>` family; a family with no categorical color has none.
pub fn authored_palette(slot: &str, layer: &<Style as Leaf>::Patch) -> Option<Option<String>> {
    let charts = &layer.charts;
    let categorical = match slot {
        "bar" => &charts.bar.cartesian.painted.color.categorical,
        "line" => &charts.line.cartesian.painted.color.categorical,
        "area" => &charts.area.cartesian.painted.color.categorical,
        "scatter" => &charts.scatter.cartesian.painted.color.categorical,
        "heatmap" => &charts.heatmap.cartesian.painted.color.categorical,
        "pie" => &charts.pie.color.categorical,
        _ => return None,
    };
    match categorical {
        Tri::Value(own) => own.palette.as_ref().map(|palette| name_of(palette).map(str::to_string)),
        Tri::Unset | Tri::Null => None,
    }
}

/// The warnings of the chart `placed`: its categorical palette, then each named color scale it binds.
pub(crate) fn of(placed: &Placed, at: &ItemId) -> Vec<Diagnostic> {
    let id = placed.public_id;
    let mut found = Vec::new();
    // A chart's own `color.categorical.palette` always wins over the board's, warned or not.
    let authored = match placed.styles.own_palette_names.get(at) {
        Some(name) => name.clone(),
        None => match &placed.scope.raw().charts.color.categorical {
            Tri::Value(board) => [board.palette.as_ref(), board.single_series_palette.as_ref().map(|ink| &ink.0)].into_iter().flatten().find_map(name_of).map(str::to_string),
            Tri::Unset | Tri::Null => None,
        },
    };
    let categorical = format!("charts.{id}.style.color.categorical.palette");
    found.extend(authored.and_then(|name| warning(id, Some(categorical), &name)));
    match placed.chart {
        Chart::Table(_) => {
            for (name, column) in &placed.own.charts.table.columns {
                let Tri::Value(scale) = &column.scale else { continue };
                for (slot, target) in [("background", &scale.background), ("color", &scale.color)] {
                    if let Tri::Value(target) = target {
                        let Some(ColumnPalette::Name(palette)) = &target.palette else { continue };
                        found.extend(warning(id, Some(format!("charts.{id}.style.columns.{name}.scale.{slot}")), palette.as_str()));
                    }
                }
            }
        }
        Chart::Geoshape(_) | Chart::Map(_) => {
            if let Some(ScalePalette::Name(palette)) = placed.style.charts.geoshape.geo.color.gradient.as_ref().map(|gradient| &gradient.palette) {
                found.extend(warning(id, Some(format!("charts.{id}.style.color.gradient")), palette.as_str()));
            }
        }
        chart => {
            if let Some(ScalePalette::Name(palette)) = crate::channels::style_gradient(chart, placed.own).map(|gradient| &gradient.palette) {
                found.extend(warning(id, None, palette.as_str()));
            }
        }
    }
    found
}
