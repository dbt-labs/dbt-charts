//! The card canvas a style's `theme.background` names: one walk over the whole style tree of each
//! scope, after its palette tokens resolved.  A board's own tiers sit on the canvas its board
//! paints over its parents' (`ground`, spelled as the card or page fill that is it); a chart's own
//! `style:` sits on the canvas its own fill makes over that, and so does its family's
//! `charts.<slot>` tier, inherited with its tokens, when the chart paints a fill
//! (`merge_chart_style` substitutes `own_canvas` in each patched family it inherits from the
//! token-bearing `canvas_token_charts`). Every scope, placement and chart style the compile holds
//! is resolved here once, so no reader below it meets the token; a layer's own style is laid over
//! its placement's scope on the chart's canvas (`Placed::layer_marks`).

use crate::compile::{innermost, Structure};
use crate::compile::CompileError;
use board_model::palette::{canvas_over, spelled_ground};
use board_model::style::style::Style;
use diagnostic::diag;
use model_core::{CascadeError, Empty, Leaf, Resolved, Tri};
use std::collections::BTreeMap;

type Patch = <Style as Leaf>::Patch;

/// A chart's style on its canvas, its own tier there, and its scope when that takes the chart's canvas too.
type ChartOn = (Resolved<Style>, Patch, Option<Resolved<Style>>);

/// The styles the compile resolves.
pub(crate) struct Styles {
    pub root: Resolved<Style>,
    pub nested: BTreeMap<String, Resolved<Style>>,
    pub placed: BTreeMap<String, Resolved<Style>>,
    pub placed_own: BTreeMap<String, Patch>,
    pub charts: BTreeMap<String, Resolved<Style>>,
    /// The scope of each placement whose chart paints its own fill, its family's tier on that chart's canvas.
    pub placed_scope: BTreeMap<String, Resolved<Style>>,
}

fn refused(what: &str, e: CascadeError) -> CompileError {
    CompileError::internal(format!("the card canvas names {what}: {e:?}"))
}

/// A background layer written as a hex or a color function must be one the engine's color parser reads: passing over an
/// unreadable one would draw the board on the theme's canvas without saying so. A word (`theme.background`, `by_tone`) is a
/// token or keyword another pass owns.
fn readable(layer: &str, field_path: &str) -> Result<(), CompileError> {
    if !layer.starts_with('#') && !layer.contains('(') {
        return Ok(());
    }
    color::parse_css_color(layer).map(drop).map_err(|e| CompileError::Invalid(vec![diag::err_validation_field(field_path, format!("Value error, {e}"))]))
}

/// The canvas the board tiers of `scope` sit on, over the background of each body from the root to it.
struct Ground<'a> {
    scope: &'a Resolved<Style>,
    chain: Vec<&'a str>,
    card: Option<&'a str>,
}

impl<'a> Ground<'a> {
    /// The scope at `key` (the root's when `None`) and the bodies that hold it.
    fn of(root: &'a Resolved<Style>, nested: &'a BTreeMap<String, Resolved<Style>>, key: Option<&str>) -> Result<Self, CompileError> {
        let held = |held: &str| key.is_some_and(|key| key == held || key.strip_prefix(held).is_some_and(|rest| rest.starts_with('.')));
        let mut holding: Vec<(&String, &Resolved<Style>)> = nested.iter().filter(|(held_key, _)| held(held_key)).collect();
        holding.sort_by_key(|(key, _)| key.len());
        let bodies: Vec<(String, &Resolved<Style>)> = std::iter::once(("style".to_string(), root)).chain(holding.iter().map(|(held_key, style)| (format!("{held_key}.style"), *style))).collect();
        let chain: Vec<&str> = bodies.iter().map(|(_, style)| style.total.background.as_str()).collect();
        let scope = match key {
            Some(key) => nested.get(key).ok_or_else(|| CompileError::internal(format!("no scope is held at {key}")))?,
            None => root,
        };
        let card = scope.authored(|patch| &patch.charts.background).then_some(scope.total.charts.background.as_str());
        for ((at, _), layer) in bodies.iter().zip(&chain) {
            readable(layer, &format!("{at}.background"))?;
        }
        let scope_at = bodies.last().map_or("style", |(at, _)| at.as_str());
        card.map_or(Ok(()), |layer| readable(layer, &format!("{scope_at}.charts.background")))?;
        Ok(Self { scope, chain, card })
    }

    /// The canvas of a board, spelled as the card or page fill that is it.
    fn ground(&self, theme_background: &str) -> Result<String, CompileError> {
        let style = &self.scope.total;
        let composited = canvas_over(None, self.card, &self.chain, theme_background).map_err(CompileError::internal)?;
        Ok(spelled_ground(composited, style.charts.background.as_str(), style.background.as_str()))
    }

    /// The canvas a chart's own tokens name (`with_canvas_tokens`): the card canvas, composited, under the chart's own `fill` when it paints one.
    fn under(&self, fill: Option<&str>, fill_at: &str, theme_background: &str) -> Result<String, CompileError> {
        fill.map_or(Ok(()), |layer| readable(layer, fill_at))?;
        canvas_over(fill, self.card, &self.chain, theme_background).map_err(CompileError::internal)
    }
}

/// The fill a chart paints on its own, which the canvas its own tokens name is composited over: a token is the canvas beneath
/// the fill, never a fill, so only a color counts. A cartesian chart's is its own tier's, a pie's or geoshape's the family's
/// after the board's (`merged`), a callout's its own tier's.
fn own_fill(family: &str, own: &Patch, merged: &Style) -> Option<String> {
    let painted = |tri: &Tri<board_model::facet::Color>| match tri {
        Tri::Value(color) => Some(color.as_str().to_string()),
        Tri::Unset | Tri::Null => None,
    };
    let fill = match family {
        "bar" | "histogram" => painted(&own.charts.bar.cartesian.painted.base.background),
        "line" => painted(&own.charts.line.cartesian.painted.base.background),
        "area" => painted(&own.charts.area.cartesian.painted.base.background),
        "scatter" => painted(&own.charts.scatter.cartesian.painted.base.background),
        "heatmap" => painted(&own.charts.heatmap.cartesian.painted.base.background),
        "callout" => own.charts.callout.background.as_ref().map(|color| color.as_str().to_string()),
        "pie" | "donut" => merged.charts.pie.base.background.as_ref().map(|color| color.as_str().to_string()),
        "geoshape" => merged.charts.geoshape.geo.base.background.as_ref().map(|color| color.as_str().to_string()),
        _ => None,
    };
    fill.filter(|fill| fill != "theme.background")
}

/// `styles` with every canvas token replaced by the canvas it names.
pub(crate) fn resolve(structure: &Structure, failed: impl Fn(&str) -> bool, theme_background: &str, styles: Styles) -> Result<Styles, CompileError> {
    let Styles { root, nested, placed, placed_own, charts, .. } = styles;
    let root_ground = Ground::of(&root, &nested, None)?;
    let root_on = root.on_canvas(&root_ground.ground(theme_background)?).map_err(|e| refused("the root's style", e))?;
    let mut nested_on = BTreeMap::new();
    for (key, scope) in &nested {
        let ground = Ground::of(&root, &nested, Some(key))?.ground(theme_background)?;
        nested_on.insert(key.clone(), scope.on_canvas(&ground).map_err(|e| refused(&format!("the style of the scope at {key}"), e))?);
    }
    let scope_of = |pos: &str| innermost(nested.keys(), pos);
    // A chart's own tier on the canvas its own fill makes, over its scope's resolved tiers, whose `charts` tiers take that
    // canvas too when the chart paints a fill.
    let chart_on = |name: &str, pos: &str, merged: &Resolved<Style>, own: &Patch| -> Result<ChartOn, CompileError> {
        let key = scope_of(pos);
        let (scope, tokens) = match key {
            Some(key) => {
                let held = || CompileError::internal(format!("no scope is held at {key}"));
                (nested_on.get(key).ok_or_else(held)?, nested.get(key).ok_or_else(held)?)
            }
            None => (&root_on, &root),
        };
        if failed(name) {
            return Ok((scope.clone(), own.clone(), None));
        }
        let chart = structure.patch.body.charts.get(name).and_then(|chart| chart.as_ref()).ok_or_else(|| CompileError::internal(format!("the chart {name} placed at {pos} is not defined")))?;
        let ground = Ground::of(&root, &nested, key.map(String::as_str))?;
        let fill = own_fill(chart.family(), own, &merged.total);
        let canvas = ground.under(fill.as_deref(), &format!("charts.{}.style.background", crate::compile::public_id(&structure.index, name)?), theme_background)?;
        let own_refused = |e| refused(&format!("the own style of the chart at {pos}"), e);
        let own_on = scope.canvas_layer(own, &canvas).map_err(own_refused)?;
        let Some(_) = fill else { return Ok((scope.apply_on(&own_on, None).map_err(own_refused)?, own_on, None)) };
        // A chart that paints a fill: the board-wide legend fill it leaves at `theme.background` is
        // that chart's canvas, and, where it styles its family, that family's tiers, inherited with
        // their tokens, take the chart's canvas (only a family the chart's own style patches is
        // re-inherited).
        let family = chart.family_slot().filter(|_| !own.is_empty()).map(|slot| format!("charts.{slot}."));
        let unders: Vec<&str> = std::iter::once("charts.key.legend.background").chain(family.as_deref()).collect();
        let board = ground.ground(theme_background)?;
        // Off the chart's own canvas the scope is the one placed on the board's: share what it holds.
        let scope_on = tokens.on_canvases((&unders, &canvas), &board).map_err(|e| refused(&format!("the scope of the chart at {pos}, on its own canvas"), e))?.shared_with(scope);
        let on = match family {
            Some(_) => tokens.apply(own).and_then(|chart| chart.on_canvases((&unders, &canvas), &board)).map_err(own_refused)?.shared_with(&scope_on),
            None => scope_on.apply_on(&own_on, None).map_err(own_refused)?,
        };
        Ok((on, own_on, Some(scope_on)))
    };
    let mut placed_on = BTreeMap::new();
    let mut own_on = BTreeMap::new();
    let mut placed_scope = BTreeMap::new();
    for (pos, name) in &structure.layout.charts {
        let (Some(merged), Some(own)) = (placed.get(pos.as_str()), placed_own.get(pos.as_str())) else { continue };
        let (style, own, scope) = chart_on(name.as_str(), pos.as_str(), merged, own)?;
        placed_on.insert(pos.as_str().to_string(), style);
        own_on.insert(pos.as_str().to_string(), own);
        if let Some(scope) = scope {
            placed_scope.insert(pos.as_str().to_string(), scope);
        }
    }
    // A chart placed at the root scope has its style among the placements'; any other is its own tier over the scope of
    // its first placement (the root's when it has none), as `chart_styles` folds it.
    let mut charts_on = BTreeMap::new();
    for (name, merged) in &charts {
        let at_root = structure.layout.charts.iter().find(|(pos, placed_name)| placed_name.as_str() == name && scope_of(pos.as_str()).is_none()).map(|(pos, _)| pos.as_str().to_string());
        let first = structure.layout.charts.iter().find(|(_, placed_name)| placed_name.as_str() == name).map_or("", |(pos, _)| pos.as_str());
        let style = match at_root.and_then(|pos| placed_on.get(&pos)) {
            Some(style) => style.clone(),
            // A chart that failed takes its scope's style, as `chart_on` gives it, and its own layer is never resolved.
            None if failed(name) => chart_on(name, first, merged, &Patch::default())?.0,
            None => {
                let scope = scope_of(first).and_then(|key| nested.get(key)).unwrap_or(&root);
                let layer = structure.patch.body.charts.get(name).and_then(|chart| chart.as_ref()).and_then(|chart| crate::compile::chart_layer(chart, scope)).map(|layer| scope.resolved_layer(&layer)).transpose().map_err(|e| refused(&format!("the own style of the chart {name}"), e))?.unwrap_or_default();
                chart_on(name, first, merged, &layer)?.0
            }
        };
        charts_on.insert(name.clone(), style);
    }
    Ok(Styles { root: root_on, nested: nested_on, placed: placed_on, placed_own: own_on, charts: charts_on, placed_scope })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use board_model::facet::Color;

    fn color(text: &str) -> Color {
        Color::try_from(text.to_string()).expect("a color")
    }

    /// `chart_style.with_canvas_tokens`: a chart's own tokens name the card canvas, or a fill the chart paints over it. The
    /// expected canvases are `ink_canvas(fill, board_canvas)` over a white board.
    #[test]
    fn a_chart_s_own_canvas_is_its_fill_over_the_card_and_a_token_is_never_a_fill() {
        let merged = board_model::fixtures::resolved_style("clarity").expect("clarity");
        let over = |fill: Option<&str>| canvas_over(fill, None, &["#ffffff"], "#ffffff").expect("opaque");
        assert_eq!(over(None), "#ffffff");
        assert_eq!(over(Some("#00000040")), "#bfbfbf");
        assert_eq!(over(Some("#ff000080")), "#ff7f7f");
        let mut own = Patch::default();
        assert_eq!(own_fill("bar", &own, &merged), None);
        own.charts.bar.cartesian.painted.base.background = Tri::Value(color("#00000040"));
        assert_eq!(own_fill("bar", &own, &merged).as_deref(), Some("#00000040"));
        // Only a cartesian chart's own tier counts for it; a histogram's own style folds into `charts.bar`.
        assert_eq!(own_fill("histogram", &own, &merged).as_deref(), Some("#00000040"));
        assert_eq!(own_fill("line", &own, &merged), None);
        own.charts.bar.cartesian.painted.base.background = Tri::Value(color("theme.background"));
        assert_eq!(own_fill("bar", &own, &merged), None);
        // A pie's is the family's after the board's.
        let mut pie = (*merged).clone();
        pie.charts.pie.base.background = Some(color("#00000040"));
        assert_eq!(own_fill("pie", &Patch::default(), &pie).as_deref(), Some("#00000040"));
        assert_eq!(own_fill("donut", &Patch::default(), &pie).as_deref(), Some("#00000040"));
        pie.charts.pie.base.background = Some(color("theme.background"));
        assert_eq!(own_fill("pie", &Patch::default(), &pie), None);
    }
}
