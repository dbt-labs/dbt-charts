//! A geoshape's base map: every region of its source drawn in one neutral fill under the chart's
//! title, in the box the size stage gives the card.
//!
//! The rules are `chart-renderer/src/families/geo/geoshape.rs`'s `layout` (`render`), on the clean
//! fit (quirk class Q2a): the plot is the fixed point of `plot = area - ink(plot)`, where the ink is the
//! fitted projection's bounds grown by the stroke (`boundStroke`), so a map whose stroke or reach
//! overhangs its fit takes the overhang out of its plot. A projection the author placed (`scale` or
//! `translate`) is not fitted, draws at the plot's size, is clipped to it, and its ink takes no gutter.
//!
//! A categorical map's symbol legend (`crate::plot::legend::SideLegend::symbols`) sits on any edge, a row along the top or
//! bottom, and a gradient map's color bar (`crate::plot::gradient_legend`) on the left or right strip, or across the top or bottom one or a side one that runs horizontally. They join the fit by
//! their outer edge alone, at the ceiled plot edge (`legend_origin`, `legend_fit_bounds`): they take a gutter on a placed
//! projection too. The bar is as long as the plot is tall, so it is laid out again at each plot the fit tries.
//!
//! `draw` is the chart's root `<svg class="marks">`: its background, the title block and the regions
//! under [`crate::knockout`]'s mask when the stroke is the board's background.

use board_model::style::legend::LegendEdge;
use bind::bound::{GeoStroke, Geoshape, KeyRun, MapKey, StrokePatch};
use board_model::chart::projection::ProjectionChoice;
use board_model::style::style::Style;
use d3rs::geojson::{FeatureCollection, GeoJson};
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use model_core::Spell;
use scene::{Attrs, Extent, Node, PathData, Role, Shape};
use serde_json::{Map, Value};

use super::projection::{is_fit, Fitter};
use crate::contract::link;
use crate::family::{Constraints, Family, Layout};
use crate::geom::{Insets, Rect, Size};
use crate::knockout::{clip, knock_out, placed_scope};
use crate::plot::gradient_legend::GradientLegend;
use crate::plot::key::Key;
use crate::plot::legend::{entry_flow, wrap_columns, SideLegend, Unfit};
use crate::plot::negotiate::{body, negotiate};
use crate::scene_path::scene_path;
use crate::title::{chart_title, ChartTitle};

/// The chart's geoshape and the placement it draws in.
pub struct GeoshapeCard<'a> {
    pub geo: &'a Geoshape,
    /// The placement's total style, which the chart title slot is read from.
    pub placed: &'a Style,
    pub chart_id: &'a str,
    /// Which of the chart's placements on the board this is, in drawing order: a later one scopes its ids apart.
    pub placement: usize,
    /// The card padding around the body: (left, right, top, bottom).
    pub pad: (f64, f64, f64, f64),
    /// The height the slot gives the map when nothing else does: the geo family's aspect ratio at the slot's width.
    pub natural_height: f64,
    /// The card width whose tier picks the title's face: the chart's first placement's under an equal style.
    pub title_width: f64,
}

/// A solved map: the title block, the plot box in the card and every region's path in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    title: Option<ChartTitle>,
    /// The title block's top left, the card's padding corner.
    title_at: (f64, f64),
    plot: Rect,
    /// One per feature, in source order; `None` where the projection draws nothing of it (an `albersUsa`
    /// territory outside its insets).
    paths: Vec<Option<PathData>>,
    /// The projection is fitted to the data, which draws unclipped.
    fit: bool,
    /// The legend and its top left in the plot's own coordinates.
    legend: Option<(Key, (f64, f64))>,
}

/// `key` laid out beside a `plot` in a card `card_width` wide (which wraps a horizontal row), a bar's gradient named
/// `gradient_id`.
pub(super) fn legend_of(key: &MapKey, gradient_id: &str, book: &FontBook, card_width: f64, plot: Size) -> Result<Key, Diagnostic> {
    match key {
        MapKey::Symbols(key) => {
            let flow = entry_flow(&key.base, key.run == KeyRun::Column, || match &key.run {
                KeyRun::Row { domain } => wrap_columns(&key.base, domain, card_width, book),
                KeyRun::Column => Err(diag::err_internal("a column legend wraps no columns")),
            })?;
            SideLegend::symbols(key.placement, &key.entries, &key.folded, key.title.as_deref(), &key.base, key.stroke.as_deref(), flow, key.plain, book).map(Key::Symbols).map_err(Unfit::side)
        }
        MapKey::Gradient(key) => GradientLegend::lay_out(key, gradient_id, book, plot).map(Key::Bar),
    }
}

/// `reach` grown by the strip's outer edge on its side, which is all it adds to the fit (`legend_fit_bounds`). A right strip
/// joins at the ceiled plot edge (`legend_origin`), where a cartesian one is fit unceiled, so it is read here; every other
/// strip is the shared one's.
fn widen(legend: &Key, plot: Size, reach: Insets) -> Insets {
    if legend.placement().overlay {
        return reach;
    }
    match legend.side() {
        LegendEdge::Right => Insets { right: reach.right.max(legend.origin(plot, Insets::ZERO).0 + legend.size().0 - plot.width), ..reach },
        _ => legend.widen(reach, plot, Insets::ZERO),
    }
}

impl Plan {
    /// What the title's wrap or cut warned of.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        self.title.as_ref().map_or(&[], |title| title.diagnostics.as_slice())
    }
}

/// The Vega projection type and params a chart's `projection:` is: a name, or the block less its `type`.
pub(super) fn vega_projection(choice: &ProjectionChoice) -> Result<(String, Option<Map<String, Value>>), Diagnostic> {
    match choice {
        ProjectionChoice::Name(name) => Ok((name.as_str().to_string(), None)),
        ProjectionChoice::Block(block) => {
            let Value::Object(mut params) = block.spell() else {
                return Err(diag::err_internal("a projection block spells an object".to_string()));
            };
            let Some(Value::String(name)) = params.remove("type") else {
                return Err(diag::err_internal("a projection block spells its type".to_string()));
            };
            Ok((name, (!params.is_empty()).then_some(params)))
        }
    }
}

/// How far the stroke grows the regions' bounds (`boundStroke`): its width, none for no stroke or a
/// transparent one.
fn stroke_reach(stroke: Option<&GeoStroke>) -> f64 {
    match stroke {
        Some(GeoStroke { color, .. }) if color == "transparent" => 0.0,
        Some(stroke) => stroke.width.unwrap_or(1.0),
        None => 0.0,
    }
}

/// The map's plan in a card of `(w, h)` with `pad` = (left, right, top, bottom) around its body, under `title` (its
/// block at the card's width).
fn plan(card: &GeoshapeCard, book: &FontBook, title: Option<ChartTitle>, (w, h): (f64, f64), pad: (f64, f64, f64, f64)) -> Result<Plan, Diagnostic> {
    let geo = card.geo;
    let padding = Insets { top: pad.2, right: pad.1, bottom: pad.3, left: pad.0 };
    let area = body(Rect { x: 0.0, y: 0.0, width: w, height: h }, padding, title.as_ref().map(|t| &t.band), Insets::ZERO);

    let (name, params) = vega_projection(&geo.projection)?;
    let fit = is_fit(params.as_ref());
    let layer = GeoJson::FeatureCollection(FeatureCollection { features: geo.features.features.clone() });
    let fitter = Fitter::new(&name, params.as_ref(), vec![layer]);
    let stroke_reach = stroke_reach(geo.stroke.as_ref());
    let key = geo.choropleth.as_ref().and_then(|choropleth| choropleth.key.as_ref());
    let gradient_id = format!("geo_grad-{}", placed_scope(card.chart_id, card.placement));
    let fitted = negotiate(area, |plot| {
        let mut reach = Insets::ZERO;
        // A source with no region has empty bounds, which grow nothing.
        if fit {
            let [[x0, y0], [x1, y1]] = fitter.layer_bounds((plot.width, plot.height))?;
            if [x0, y0, x1, y1].iter().all(|v| v.is_finite()) {
                reach = Insets { top: stroke_reach - y0, right: x1 + stroke_reach - plot.width, bottom: y1 + stroke_reach - plot.height, left: stroke_reach - x0 };
            }
        }
        if let Some(key) = key {
            let legend = legend_of(key, &gradient_id, book, w, plot)?;
            reach = widen(&legend, plot, reach);
        }
        Ok(reach)
    })?;
    let path = fitter.at((fitted.plot.width, fitted.plot.height))?.into_path((!fit).then_some((fitted.plot.width, fitted.plot.height)));
    let paths = geo
        .features
        .features
        .iter()
        .map(|feature| Ok(path.path(&GeoJson::Feature(feature.clone()))?.map(|commands| scene_path(&commands))))
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    let legend = key
        .map(|key| {
            let legend = legend_of(key, &gradient_id, book, w, fitted.plot.size())?;
            let at = legend.placed(card.chart_id, fitted.plot.size(), Insets::ZERO)?;
            Ok::<_, Diagnostic>((legend, at))
        })
        .transpose()?;
    Ok(Plan { title, title_at: (pad.0, pad.2), plot: fitted.plot, paths, fit, legend })
}

/// A card's root `<svg class="marks">` of `(w, h)`: the background, the title and the regions.
fn draw(card: &GeoshapeCard, plan: &Plan, (w, h): (f64, f64)) -> Result<Node, Diagnostic> {
    let geo = card.geo;
    let internal = |e: String| diag::err_internal(e);
    let scope = placed_scope(card.chart_id, card.placement);
    let mut nodes = vec![Node::rect(Role::Chrome, (0.0, 0.0, w, h), Attrs::new().set("fill", geo.background.as_str()))];
    if let Some(title) = &plan.title {
        nodes.extend(title.nodes(plan.title_at, &card.placed.charts.title));
    }

    let stroke = geo.stroke.as_ref().map(|stroke| (stroke.color.as_str(), stroke.width));
    let item_role = display_text::language::tr("aria.role_geoshape", None, &[]).map_err(internal)?;
    let container = display_text::language::tr("aria.container_shape", None, &[]).map_err(internal)?;
    // A region: its path in `layer`, with the paint of its layer and, in the overlay, Vega-Lite's description of it.
    let shape = |layer: usize, feature: usize, fill: Option<&str>, label: Option<&str>, own: Option<&StrokePatch>| {
        let path = plan.paths[feature].as_ref()?;
        let mut attrs = Attrs::new();
        if let Some(label) = label {
            attrs = attrs.set("aria-label", label).set("role", "graphics-symbol").set("aria-roledescription", item_role.as_str());
        }
        if let Some(fill) = fill {
            attrs = attrs.set("fill", fill);
        }
        // A rule's color over no static stroke draws no width; a rule's width over a map's color draws at it.
        let ink = own.and_then(|own| own.color.as_deref()).or(stroke.map(|(ink, _)| ink));
        if let Some(ink) = ink {
            attrs = attrs.set("stroke", ink);
            if let Some(width) = own.and_then(|own| own.width).or(stroke.and_then(|(_, width)| width)) {
                attrs = attrs.num("stroke-width", width);
            }
        }
        let region = Node::path(Role::Mark { layer, series: None, datum: Some(feature) }, path.clone(), attrs).translate(0.0, 0.0);
        Some(match &geo.href {
            Some(href) => link(Attrs::new().set("href", href.as_str()), geo.link_open, vec![region]),
            None => region,
        })
    };
    let layered = geo.choropleth.is_some();
    let clip_ids = [0, 1].map(|layer| format!("geo-clip-{layer}-{scope}"));
    let region = (0.0, 0.0, plan.plot.width, plan.plot.height);
    let group = |layer: usize, name: &str, described: bool, regions: Vec<Node>| {
        // Regions sit on the canvas, so only the mask matters: the undercoat has nothing to cut.
        let knocked = knock_out(regions, &geo.canvas, &format!("ko{layer}"), &scope, region);
        let mut attrs = Attrs::new().set("class", format!("mark-shape role-mark {name}"));
        let mut marks = knocked.marks;
        if !plan.fit {
            let url = format!("url(#{})", clip_ids[layer]);
            // A masked layer carries the clip on its masked group (`knockout::clip`).
            if marks.iter().any(|node| node.attrs.get("mask").is_some()) {
                marks = clip(marks, &url);
            } else {
                attrs = attrs.set("clip-path", url);
            }
        }
        let role = if described { "graphics-object" } else { "graphics-symbol" };
        Node::group(Role::Chrome, attrs.set("role", role).set("aria-roledescription", container.as_str()), marks)
    };
    let base = (0..plan.paths.len()).filter_map(|feature| shape(0, feature, Some(geo.fill.as_str()), None, None)).collect();
    let mut layers = vec![group(0, if layered { "layer_0_marks" } else { "marks" }, false, base)];
    if let Some(choropleth) = &geo.choropleth {
        let overlay = choropleth.regions.iter().filter_map(|region| shape(1, region.feature, region.fill.as_deref(), Some(region.label.as_str()), Some(&region.stroke))).collect();
        layers.push(group(1, "layer_1_marks", true, overlay));
    }
    nodes.push(Node::group(Role::Chrome, Attrs::new(), layers).translate(plan.plot.x, plan.plot.y));
    if let Some((legend, at)) = &plan.legend {
        nodes.extend(legend.nodes((plan.plot.x + at.0, plan.plot.y + at.1), geo.canvas.as_str()));
    }
    if !plan.fit {
        let clip_of = |id: &String| {
            let area = Node::rect(Role::Chrome, (0.0, 0.0, plan.plot.width, plan.plot.height), Attrs::new());
            Node::new(Role::Chrome, Attrs::new().set("id", id.as_str()), Shape::ClipPath(vec![area]))
        };
        let used = if layered { &clip_ids[..] } else { &clip_ids[..1] };
        nodes.push(Node::new(Role::Chrome, Attrs::new(), Shape::Defs(used.iter().map(clip_of).collect())));
    }
    Ok(Node::new(Role::Chrome, Attrs::new().set("class", "marks"), Shape::Svg { extent: Extent { width: w, height: h }, children: nodes }))
}

impl Family for GeoshapeCard<'_> {
    type Decisions = ();

    fn layout(&self, c: &Constraints<()>, book: &FontBook) -> Result<Layout<()>, Diagnostic> {
        let geo = self.geo;
        let pad = self.pad;
        let title = chart_title(self.chart_id, geo.title.as_deref().unwrap_or_default(), geo.subtitle.as_deref(), self.placed, &self.placed.charts.title, self.title_width, c.width - pad.0 - pad.1, book)?;
        super::lay_out_map(c, "a geoshape", self.chart_id, (pad, self.natural_height), title.as_ref(), |height, pad, lift| {
            let mut plan = plan(self, book, title.clone(), (c.width, height), pad)?;
            plan.title_at.1 -= lift;
            let node = draw(self, &plan, (c.width, height))?;
            Ok((plan.plot, node, plan.diagnostics().to_vec()))
        })
    }
}
