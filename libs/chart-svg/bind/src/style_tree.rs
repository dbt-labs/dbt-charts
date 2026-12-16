//! A custom template's `style` context: the cascaded style as pydantic dumps it, with what a
//! template should not have to decide already decided.
//!
//! The steps, in order: the dump ([`Schema::dump`] over the null rule) of the
//! cascade as its graph shapes it ([`Resolved::view`]: no link only the spine has,
//! [`is_rust_only_link`], and no fill literal in a patch model's field the engine leaves `None`, `PATCH_UNSET`);
//! the spark inks; the words a theme leaves on `auto`
//! ([`crate::theme_words`]); an `AutoUnset` field's `auto` as `null` (`unset_autos`); the support
//! inks of `concrete_family_defaults`; `concrete_title_style`; the concrete pass; each legend's decided placement; and
//! `palettes` as the colors each role names (pattern palettes dropped).

use crate::legend_position::decide_placed;
use board_model::style::legend::{LegendAlign, LegendEdge};
use diagnostic::{diag, Diagnostic};
use crate::plot::domain::AUTO_TICK_TARGET;
use board_model::palette::{palette_family, role_palette_list, tone_colors, PaletteError, ThemeColors};
use board_model::rust_only_links::is_rust_only_link;
use board_model::style::dump_shape::{AUTO_UNSET, FILLED_WHEN_UNSET, PATCH_UNSET};
use board_model::style::style::Style;
use model_core::schema::Schema;
use model_core::Resolved;
use indexmap::IndexMap;
use serde_json::{Map, Value};
use std::sync::OnceLock;

/// The `style` a custom template reads for a board whose cascaded style is `style`, with the card canvas its `theme.background`
/// tokens name already in it, in the board language of the scope it is called in.
pub fn style_tree(style: &Resolved<Style>) -> Result<Value, Diagnostic> {
    let mut tree = undecided(style)?;
    concrete(&mut tree, &mut Vec::new());
    decided_positions(&mut tree)?;
    if let Some(Value::Object(palettes)) = tree.get_mut("palettes") {
        *palettes = palette_values(palettes, style).map_err(|PaletteError(e)| diag::err_internal(e))?;
    }
    Ok(tree)
}

/// `style.background` and `style.charts.background` as the opaque colors painted there: `page`, the board canvas, and
/// `card`, the chart's canvas. A leaf already spelling its painted color keeps its spelling; a transparent or
/// translucent one, which a nested board's scope pins, is what shows through it.
pub fn paint_backgrounds(tree: &mut Value, page: &str, card: &str) -> Result<(), Diagnostic> {
    for (path, painted) in [("/background", page), ("/charts/background", card)] {
        let leaf = tree.pointer_mut(path).ok_or_else(|| diag::err_internal(format!("the style dump has no {path}")))?;
        if !leaf.as_str().is_some_and(|text| text.eq_ignore_ascii_case(painted)) {
            *leaf = Value::from(painted);
        }
    }
    Ok(())
}

/// The dotted path of each leaf the cascade leaves on `auto` in the dump, `concrete` decides: what
/// a host reads to tell an `auto` from the value the dump decided it as.
pub fn autos(style: &Resolved<Style>) -> Result<Vec<String>, Diagnostic> {
    fn walk(node: &Value, path: &mut Vec<String>, found: &mut Vec<String>) {
        match node {
            Value::String(word) if word == "auto" => found.push(path.join(".")),
            Value::Object(fields) => {
                for (key, value) in fields {
                    path.push(key.clone());
                    walk(value, path, found);
                    path.pop();
                }
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    walk(&undecided(style)?, &mut Vec::new(), &mut found);
    Ok(found)
}

/// The dump up to `concrete`: every step that reads the cascade alone, before the engine-decided
/// leaves are decided.
fn undecided(style: &Resolved<Style>) -> Result<Value, Diagnostic> {
    static SCHEMA: OnceLock<Result<Schema, String>> = OnceLock::new();
    let schema = SCHEMA.get_or_init(|| Schema::of::<Style>().map_err(|e| format!("{e:?}"))).as_ref().map_err(|e| diag::err_internal(e.clone()))?;
    let view = style.view(|to, from| !is_rust_only_link(to, from), |at| PATCH_UNSET.binary_search(&at).is_err()).map_err(|e| diag::err_internal(e.to_string()))?;
    let mut tree = schema.dump(&model_core::Spell::spell(&view), FILLED_WHEN_UNSET);
    // A spark the cascade leaves uncolored takes the single-series ink.
    let ink = crate::single_series_ink(&style.total)?;
    for path in ["/charts/table/spark/color", "/charts/table/spark/bar/color", "/charts/spark_bar/bar/color"] {
        if let Some(color @ Value::Null) = tree.pointer_mut(path) {
            *color = Value::String(ink.clone());
        }
    }
    let words = [
        ("/footer/text", crate::theme_words::footer_text(&style.total)?),
        ("/timestamp/format", crate::theme_words::stamp_format(&style.total)?),
        ("/placeholder/overlay/text", crate::theme_words::overlay_text(&style.total.placeholder)?),
    ];
    for (path, word) in words {
        if let Some(leaf) = tree.pointer_mut(path) {
            *leaf = Value::String(word);
        }
    }
    // `unset_autos`: the finished cascade reads these fields' `auto` as unset.
    for path in AUTO_UNSET {
        if let Some(leaf) = tree.pointer_mut(&format!("/{}", path.replace('.', "/"))).filter(|leaf| leaf.as_str() == Some("auto")) {
            *leaf = Value::Null;
        }
    }
    support_inks(&mut tree);
    concrete_title(&mut tree);
    Ok(tree)
}

/// `concrete_family_defaults`: every support table's `auto` ink is
/// its `neutral_color`, and its label's `auto` ink the table's (`bake_neutral_ink`); a KPI's `auto` support inks are `""`, which the renderer picks
/// itself (`unset_auto_support_ink`).
fn support_inks(tree: &mut Value) {
    let Some(Value::Object(charts)) = tree.get_mut("charts") else { return };
    let auto = |v: Option<&Value>| v.and_then(Value::as_str) == Some("auto");
    let tables = charts.iter_mut().filter_map(|(name, node)| if name == "support_table" { Some(node) } else { node.get_mut("support_table") });
    for table in tables.filter(|table| table.is_object()) {
        let text = |path: &str| table.pointer(path).and_then(Value::as_str).map(str::to_string);
        if let (Some(font), Some(label), Some(neutral)) = (text("/font/color"), text("/label/font/color"), text("/neutral_color")) {
            let (cells, label) = crate::support_table::bake_neutral_ink(&font, &label, &neutral);
            let (cells, label) = (cells.to_string(), label.to_string());
            table["font"]["color"] = Value::from(cells);
            table["label"]["font"]["color"] = Value::from(label);
        }
    }
    for path in ["/support/font/color", "/support/glyph/font/color"] {
        if let Some(ink) = charts.get_mut("kpi").and_then(|kpi| kpi.pointer_mut(path)).filter(|ink| auto(Some(ink))) {
            *ink = Value::from("");
        }
    }
}

/// The board's legend and each family's that
/// sets one (`key.legend`) carry the placement a chart of the family with no style of its own gets. A family's
/// placed leaves layer on the board's (`merge_authored_position`), and
/// [`crate::legend_position::decide_placed`] decides them with no top strip; only the pie
/// is radial.
fn decided_positions(tree: &mut Value) -> Result<(), Diagnostic> {
    let Some(Value::Object(charts)) = tree.get_mut("charts") else { return Err(diag::err_internal("the style dump has no charts")) };
    let board = charts.get("key").and_then(|key| key.get("legend")).and_then(|legend| legend.get("position")).cloned().unwrap_or(Value::Null);
    let decide = |own: Option<&Value>, radial: bool| -> Result<Value, Diagnostic> {
        let leaf = |key: &str| own.and_then(|own| own.get(key)).filter(|v| !v.is_null()).or_else(|| board.get(key)).and_then(|v| match v.as_str() {
            Some("auto") => None,
            _ => Some(v).filter(|v| !v.is_null()),
        });
        let edge = leaf("edge").and_then(Value::as_str).filter(|edge| *edge != "endpoints").map(LegendEdge::try_from).transpose().map_err(diag::err_internal)?;
        let align = leaf("align").and_then(Value::as_str).map(LegendAlign::try_from).transpose().map_err(diag::err_internal)?;
        let overlay = leaf("overlay").and_then(Value::as_bool);
        let placed = decide_placed(edge, align, overlay, false, radial);
        Ok(Value::Object(Map::from_iter([
            ("edge".to_string(), Value::from(placed.edge.as_str())),
            ("align".to_string(), Value::from(placed.align.as_str())),
            ("overlay".to_string(), Value::Bool(placed.overlay)),
        ])))
    };
    for (name, node) in charts.iter_mut() {
        if let Some(Value::Object(legend)) = node.get_mut("key").and_then(|key| key.get_mut("legend")) {
            let position = decide(legend.get("position"), name == "pie")?;
            place(legend, position);
        }
    }
    if let Some(Value::Object(legend)) = charts.get_mut("key").and_then(|key| key.get_mut("legend")) {
        place(legend, decide(None, false)?);
    }
    Ok(())
}

/// `_place`: the decided placement of a legend node, and its `auto` padding decided with it.
fn place(legend: &mut Map<String, Value>, position: Value) {
    if legend.get("padding").is_some_and(|padding| padding.is_null() || padding.as_str() == Some("auto")) {
        let overlay = position.get("overlay").and_then(Value::as_bool).unwrap_or(false);
        legend.insert("padding".to_string(), Value::from(if overlay { crate::constants::LEGEND_OVERLAID_PADDING_PX } else { 0.0 }));
    }
    legend.insert("position".to_string(), position);
}

/// `concrete_title_style`: the chart title's `auto` family
/// and weight are the board title's, and its size, which the width tier paints, is left out.
fn concrete_title(tree: &mut Value) {
    let board = tree.pointer("/title/font").cloned();
    if let (Some(board), Some(Value::Object(font))) = (board, tree.pointer_mut("/charts/title/font")) {
        for leaf in ["weight", "family"] {
            if let (Some("auto"), Some(value)) = (font.get(leaf).and_then(Value::as_str), board.get(leaf)) {
                font.insert(leaf.to_string(), value.clone());
            }
        }
        font.shift_remove("size");
    }
}

/// `_concrete`: each engine-decided leaf as the resolvers decide it, children first, the rules in
/// the engine's order (a legend title's `visible: auto` meets the title rule before its own).
fn concrete(node: &mut Value, path: &mut Vec<String>) {
    match node {
        Value::Array(items) => items.iter_mut().for_each(|v| concrete(v, path)),
        Value::Object(o) => {
            for (key, v) in o.iter_mut() {
                path.push(key.clone());
                concrete(v, path);
                path.pop();
            }
            for key in ["weight", "compact_weight"] {
                if let Some(whole) = o.get(key).and_then(whole_number) {
                    o.insert(key.to_string(), Value::from(whole));
                }
            }
            let last = path.last().map(String::as_str);
            let is_auto = |o: &Map<String, Value>, key: &str| o.get(key).and_then(Value::as_str) == Some("auto");
            if last == Some("ticks") && is_auto(o, "count") {
                o.insert("count".to_string(), Value::from(AUTO_TICK_TARGET));
            }
            if last == Some("title") && is_auto(o, "visible") {
                o.insert("visible".to_string(), Value::Bool(false));
            }
            if last == Some("labels") && is_auto(o, "format") {
                o.insert("format".to_string(), Value::Null);
            }
            let legend_title = path.len() >= 2 && path[path.len() - 2] == "legend" && last == Some("title");
            if legend_title && is_auto(o, "visible") {
                o.insert("visible".to_string(), Value::Null);
            }
        }
        _ => {}
    }
}

fn whole_number(v: &Value) -> Option<i64> {
    let f = v.as_f64().filter(|_| v.is_f64())?;
    (f.fract() == 0.0 && f.abs() < 9.0e15).then_some(f as i64)
}

/// Per role: a palette's colors, a tone role's alias colors, no pattern or line palette.
fn palette_values(roles: &Map<String, Value>, style: &Resolved<Style>) -> Result<Map<String, Value>, PaletteError> {
    let bound: IndexMap<String, String> = style.total.palettes.iter().map(|(role, name)| (role.clone(), name.as_str().to_string())).collect();
    let theme = ThemeColors { palettes: &bound, roles: &style.total.roles, single_series: None, category: None };
    let mut out = Map::new();
    for (role, name) in roles {
        let Some(name) = name.as_str() else { continue };
        let value = match palette_family(name)? {
            "pattern" | "line" => continue,
            "tone" => Value::from(tone_colors(name)?.into_iter().map(|(k, v)| (k, Value::from(v))).collect::<Map<_, _>>()),
            _ => Value::from(role_palette_list(role, name, &theme)?),
        };
        out.insert(role.clone(), value);
    }
    Ok(out)
}
