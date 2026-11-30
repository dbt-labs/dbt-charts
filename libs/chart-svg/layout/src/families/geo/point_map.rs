//! A point map: circles at longitude and latitude over an optional basemap, under the chart's title, in the box the size
//! stage gives the card.
//!
//! The rules are `chart-renderer/src/families/geo/point_map.rs`'s `layout` (`render`), on the clean fit (quirk class Q2a),
//! as [`super::geoshape`] lays a base map: the plot is the fixed point of `plot = area - ink(plot)`, where the ink is the
//! basemap's fitted bounds grown by its stroke and the legends' far edge. Vega-Lite fits the projection to the basemap, then
//! the points; a projection the author placed (`scale` or `translate`) is not fitted, so its basemap draws clipped to
//! the plot and takes no gutter.
//!
//! The color legend (a symbol legend or a color bar), then the size legend, stack on the right strip a margin apart
//! (`stack_legends`).

use bind::bound::{MapKey, PointMap};
use board_model::style::style::Style;
use d3rs::geojson::{Feature, FeatureCollection, GeoJson, Geometry};
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::{Attrs, Extent, Node, PathData, Role, Shape};
use serde_json::Value;

use super::geoshape::{vega_projection, legend_of};
use crate::plot::key::Key;
use super::projection::{is_fit, Fitter};
use crate::family::{Constraints, Family, Layout};
use crate::geom::{Insets, Rect, Size};
use crate::knockout::placed_scope;
use crate::plot::legend::right_origin;
use crate::plot::negotiate::{body, negotiate};
use crate::plot::size_legend::SizeLegend;
use crate::scene_path::scene_path;
use crate::title::{chart_title, ChartTitle};

/// Vega's `legend.layout` margin between legends stacked on a strip (`VEGA_LEGEND_GROUP_MARGIN`).
const GROUP_MARGIN: f64 = 8.0;

/// The chart's point map and the placement it draws in.
pub struct PointMapCard<'a> {
    pub map: &'a PointMap,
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

/// The legends laid out for one plot, color first, and where each sits down the strip.
struct Legends {
    color: Option<Key>,
    size: Option<SizeLegend>,
}

impl Legends {
    fn of(card: &PointMapCard, book: &FontBook, card_width: f64, plot: Size) -> Result<Self, Diagnostic> {
        let gradient_id = format!("geo_grad-{}", placed_scope(card.chart_id, card.placement));
        let color = card.map.color_key.as_ref().map(|key: &MapKey| legend_of(key, &gradient_id, book, card_width, plot)).transpose()?;
        let size = card.map.size_key.as_ref().map(|key| SizeLegend::lay_out(key, book)).transpose()?;
        Ok(Self { color, size })
    }

    fn blocks(&self) -> Vec<(f64, f64)> {
        self.color.iter().map(Key::size).chain(self.size.iter().map(SizeLegend::size)).collect()
    }

    /// Each box's offset down the strip and the strip's size (`stack_legends`).
    fn stack(&self) -> (Vec<f64>, (f64, f64)) {
        let (mut cursor, mut across, mut offsets) = (0.0_f64, 0.0_f64, Vec::new());
        for (w, h) in self.blocks() {
            offsets.push(cursor);
            cursor += h + GROUP_MARGIN;
            across = across.max(w);
        }
        (offsets, (across, (cursor - GROUP_MARGIN).max(0.0)))
    }
}

/// A solved map: the title block, the plot box in the card, every circle's place and the basemap's paths in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    title: Option<ChartTitle>,
    /// The title block's top left, the card's padding corner.
    title_at: (f64, f64),
    plot: Rect,
    /// One per circle, in plot coordinates.
    places: Vec<[f64; 2]>,
    /// One per basemap feature, in source order; `None` where the projection draws nothing of it.
    paths: Vec<Option<PathData>>,
    /// The projection is fitted to the data, which draws unclipped.
    fit: bool,
    /// The legends' nodes in the card's frame.
    legends: Vec<Node>,
    /// The "No results" card that stands in for the map.
    no_results: Option<Vec<Node>>,
}

impl Plan {
    /// What the title's wrap or cut warned of.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        self.title.as_ref().map_or(&[], |title| title.diagnostics.as_slice())
    }
}

/// The map's plan in a card of `(w, h)` with `pad` = (left, right, top, bottom) around its body, under `title` (its
/// block at the card's width).
fn plan(card: &PointMapCard, book: &FontBook, title: Option<ChartTitle>, (w, h): (f64, f64), pad: (f64, f64, f64, f64)) -> Result<Plan, Diagnostic> {
    let map = card.map;
    let padding = Insets { top: pad.2, right: pad.1, bottom: pad.3, left: pad.0 };
    let area = body(Rect { x: 0.0, y: 0.0, width: w, height: h }, padding, title.as_ref().map(|t| &t.band), Insets::ZERO);

    if let Some(empty) = &map.empty {
        // `no_results::render`: the plot box is the card inside its padding and under the title.
        let filters = empty.empty.filters.as_deref().map(|line| (&card.placed.charts.title.base.subtitle.font, line));
        let no_results = crate::plot::empty::body(&empty.headline, filters, area, book)?;
        return Ok(Plan { title, title_at: (pad.0, pad.2), plot: area, places: Vec::new(), paths: Vec::new(), fit: true, legends: Vec::new(), no_results: Some(no_results) });
    }
    let (name, params) = vega_projection(&map.projection)?;
    let fit = is_fit(params.as_ref());
    // Vega-Lite fits the layers in order: the basemap, then the points.
    let basemap = map.basemap.as_ref().map(|basemap| GeoJson::FeatureCollection(FeatureCollection { features: basemap.features.features.clone() }));
    let points = (!map.fit_points.is_empty()).then(|| {
        GeoJson::FeatureCollection(FeatureCollection {
            features: map.fit_points.iter().map(|&(lon, lat)| Feature { id: None, bbox: None, properties: Value::Null, geometry: Some(Geometry::Point { coordinates: vec![lon, lat] }) }).collect(),
        })
    });
    let has_basemap = basemap.is_some();
    let layers: Vec<GeoJson> = basemap.into_iter().chain(points).collect();
    let has_layers = !layers.is_empty();
    let fitter = Fitter::new(&name, params.as_ref(), layers);
    let stroke_reach = if map.basemap.as_ref().is_some_and(|basemap| basemap.stroke.is_some()) { 1.0 } else { 0.0 };
    let fitted = negotiate(area, |plot| {
        let mut reach = Insets::ZERO;
        if fit && has_basemap {
            let [[x0, y0], [x1, y1]] = fitter.layer_bounds((plot.width, plot.height))?;
            if [x0, y0, x1, y1].iter().all(|v| v.is_finite()) {
                reach = Insets { top: stroke_reach - y0, right: x1 + stroke_reach - plot.width, bottom: y1 + stroke_reach - plot.height, left: stroke_reach - x0 };
            }
        }
        let legends = Legends::of(card, book, w, Size { width: plot.width, height: plot.height })?;
        let (_, (strip, _)) = legends.stack();
        if strip > 0.0 || !legends.blocks().is_empty() {
            let x = right_origin(Size { width: plot.width, height: plot.height }, Insets::ZERO);
            reach.right = reach.right.max(x + strip - plot.width);
        }
        Ok(reach)
    })?;
    let plot = fitted.plot;
    // With nothing to fit (no basemap, no coordinates) no mark needs the projection.
    let projection = if has_layers { Some(fitter.at((plot.width, plot.height))?) } else { None };
    let places = map
        .points
        .iter()
        .map(|point| match point.at {
            // No coordinate fields: the mark sits at the view's center.
            None => [plot.width / 2.0, plot.height / 2.0],
            // A point the projection drops has no position, and Vega draws that mark at the view's origin; it writes
            // a position as `x || 0`, so a `NaN` becomes 0 and an infinity stays.
            Some((lon, lat)) => match projection.as_ref().and_then(|p| p.forward([lon, lat])) {
                None => [0.0, 0.0],
                Some(xy) => xy.map(|c| if c.is_nan() { 0.0 } else { c }),
            },
        })
        .collect();
    let paths = match &map.basemap {
        Some(basemap) => {
            let path = fitter.at((plot.width, plot.height))?.into_path((!fit).then_some((plot.width, plot.height)));
            basemap.features.features.iter().map(|feature| Ok(path.path(&GeoJson::Feature(feature.clone()))?.map(|commands| scene_path(&commands)))).collect::<Result<Vec<_>, Diagnostic>>()?
        }
        None => Vec::new(),
    };
    let legends = Legends::of(card, book, w, Size { width: plot.width, height: plot.height })?;
    let (offsets, _) = legends.stack();
    let x = right_origin(Size { width: plot.width, height: plot.height }, Insets::ZERO);
    let mut offsets = offsets.into_iter();
    let mut strip: Vec<Node> = Vec::new();
    if let Some(legend) = &legends.color {
        let top = offsets.next().ok_or_else(|| diag::err_internal("one offset per legend"))?;
        strip.extend(legend.nodes((plot.x + x, plot.y + top), map.canvas.as_str()));
    }
    if let Some(legend) = &legends.size {
        let top = offsets.next().ok_or_else(|| diag::err_internal("one offset per legend"))?;
        strip.extend(legend.nodes((plot.x + x, plot.y + top), map.opacity));
    }
    Ok(Plan { title, title_at: (pad.0, pad.2), plot, places, paths, fit, legends: strip, no_results: None })
}

/// A card's root `<svg class="marks">` of `(w, h)`: the background, the title, the basemap, the circles and the legends.
fn draw(card: &PointMapCard, plan: &Plan, (w, h): (f64, f64)) -> Result<Node, Diagnostic> {
    let map = card.map;
    let internal = |e: String| diag::err_internal(e);
    let scope = placed_scope(card.chart_id, card.placement);
    let mut nodes = vec![Node::rect(Role::Chrome, (0.0, 0.0, w, h), Attrs::new().set("fill", map.background.as_str()))];
    if let Some(title) = &plan.title {
        nodes.extend(title.nodes(plan.title_at, &card.placed.charts.title));
    }
    if let Some(no_results) = &plan.no_results {
        nodes.extend(no_results.iter().cloned());
        return Ok(Node::new(Role::Chrome, Attrs::new().set("class", "marks"), Shape::Svg { extent: Extent { width: w, height: h }, children: nodes }));
    }
    let layered = map.basemap.is_some();
    let clip_ids = ["geo-clip-0", "geo-clip-1"].map(|id| format!("{id}-{scope}"));
    let group = |name: &str, kind: &str, clip: Option<&str>, role: &str, children: Vec<Node>| -> Result<Node, Diagnostic> {
        let mut attrs = Attrs::new().set("class", format!("mark-{kind} role-mark {name}"));
        if let Some(id) = clip {
            attrs = attrs.set("clip-path", format!("url(#{id})"));
        }
        let container = display_text::language::tr(&format!("aria.container_{kind}"), None, &[]).map_err(internal)?;
        Ok(Node::group(Role::Chrome, attrs.set("role", role).set("aria-roledescription", container), children))
    };

    let mut layers = Vec::new();
    if let Some(basemap) = &map.basemap {
        let shapes = plan
            .paths
            .iter()
            .enumerate()
            .filter_map(|(i, d)| d.as_ref().map(|d| (i, d)))
            .map(|(i, d)| {
                let mut attrs = Attrs::new().set("fill", basemap.fill.as_str());
                if let Some(stroke) = &basemap.stroke {
                    attrs = attrs.set("stroke", stroke.as_str());
                }
                Node::path(Role::Mark { layer: 0, series: None, datum: Some(i) }, d.clone(), attrs).translate(0.0, 0.0)
            })
            .collect();
        // Vega-Lite clips a basemap whose projection the author placed.
        layers.push(group("layer_0_marks", "shape", (!plan.fit).then_some(clip_ids[0].as_str()), "graphics-symbol", shapes)?);
    }
    let mut circles = Vec::new();
    for (i, (point, xy)) in map.points.iter().zip(&plan.places).enumerate() {
        // A pole projects to an infinite position, which Vega writes as `translate(x,Infinity)` and draws nowhere; a
        // coordinate cannot print it, so that circle is left out.
        if !xy.iter().all(|c| c.is_finite()) {
            continue;
        }
        let attrs = Attrs::new().set("aria-label", point.label.as_str()).set("role", "graphics-symbol").set("aria-roledescription", "circle");
        // A cell the color scale does not know gets no fill attribute.
        let attrs = match &point.fill {
            Some(fill) => attrs.set("fill", fill.as_str()),
            None => attrs,
        };
        let attrs = match &point.look.stroke {
            Some(stroke) => attrs.set("stroke", stroke.as_str()),
            None => attrs,
        };
        let attrs = attrs.num("stroke-width", point.look.stroke_width).num("opacity", point.look.opacity);
        let glyph = scene_path(&point.look.shape.draw(point.area));
        // The points draw under a clip of the plot, so a glyph wholly past it paints nothing; left in, one far off the
        // view widens the clipped group past what resvg draws (see `projection::CLIP_BLEED`).
        let reach = point.look.stroke_width;
        let (plot_w, plot_h) = (plan.plot.width, plan.plot.height);
        if glyph.bounds().is_some_and(|b| b.x2 + xy[0] + reach < 0.0 || b.y2 + xy[1] + reach < 0.0 || b.x1 + xy[0] - reach > plot_w || b.y1 + xy[1] - reach > plot_h) {
            continue;
        }
        let path = Node::path(Role::Mark { layer: usize::from(layered), series: None, datum: Some(i) }, glyph, attrs).translate(xy[0], xy[1]);
        circles.push(match &point.href {
            Some(url) => crate::contract::link(Attrs::new().set("href", url.as_str()), map.link_open, vec![path]),
            None => path,
        });
    }
    let points_clip = &clip_ids[usize::from(layered)];
    layers.push(group(if layered { "layer_1_marks" } else { "marks" }, "symbol", Some(points_clip), "graphics-object", circles)?);
    nodes.push(Node::group(Role::Chrome, Attrs::new(), layers).translate(plan.plot.x, plan.plot.y));
    nodes.extend(plan.legends.iter().cloned());

    let clip_of = |id: &String| {
        let area = Node::rect(Role::Chrome, (0.0, 0.0, plan.plot.width, plan.plot.height), Attrs::new());
        Node::new(Role::Chrome, Attrs::new().set("id", id.as_str()), Shape::ClipPath(vec![area]))
    };
    let mut defs = Vec::new();
    if layered && !plan.fit {
        defs.push(clip_of(&clip_ids[0]));
    }
    defs.push(clip_of(points_clip));
    nodes.push(Node::new(Role::Chrome, Attrs::new(), Shape::Defs(defs)));
    Ok(Node::new(Role::Chrome, Attrs::new().set("class", "marks"), Shape::Svg { extent: Extent { width: w, height: h }, children: nodes }))
}

impl Family for PointMapCard<'_> {
    type Decisions = ();

    fn layout(&self, c: &Constraints<()>, book: &FontBook) -> Result<Layout<()>, Diagnostic> {
        let map = self.map;
        if let Some(rows) = map.no_marks {
            return Err(crate::labels_expr::painted_no_marks(c.width, self.chart_id.into(), rows));
        }
        let pad = self.pad;
        let title = chart_title(self.chart_id, map.title.as_deref().unwrap_or_default(), map.subtitle.as_deref(), self.placed, &self.placed.charts.title, self.title_width, c.width - pad.0 - pad.1, book)?;
        super::lay_out_map(c, "a point map", self.chart_id, (pad, self.natural_height), title.as_ref(), |height, pad, lift| {
            let mut plan = plan(self, book, title.clone(), (c.width, height), pad)?;
            plan.title_at.1 -= lift;
            let node = draw(self, &plan, (c.width, height))?;
            Ok((plan.plot, node, plan.diagnostics().to_vec()))
        })
    }
}
