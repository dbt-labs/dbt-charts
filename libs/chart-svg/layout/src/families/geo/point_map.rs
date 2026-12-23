//! A point map: circles at longitude and latitude over an optional basemap, under the chart's title, in the box the size
//! stage gives the card.
//!
//! The plot is laid on the clean fit (quirk class Q2a), as [`super::geoshape`] lays a base map: the plot is the fixed point of `plot = area - ink(plot)`, where the ink is the
//! basemap's fitted bounds grown by its stroke and the legends' far edge. Vega-Lite fits the projection to the basemap, then
//! the points; a projection the author placed (`scale` or `translate`) is not fitted, so its basemap draws clipped to
//! the plot and takes no gutter.
//!
//! The color legend (a symbol legend or a color bar), then the size legend, stack on the right strip a margin apart
//! (`stack_legends`).

use std::collections::HashSet;

use bind::context::Context;
use crate::board::cut_marker::CutMarker;
use bind::bound::{MapKey, PointMap, SizeKey};
use board_model::style::style::Style;
use d3rs::geojson::{Feature, FeatureCollection, GeoJson, Geometry};
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::{Attrs, Extent, Node, PathData, Role, Shape};
use serde_json::Value;

use super::geoshape::{legend_of, vega_projection, Tinted};
use super::{symbol_radius, LabelFace};
use crate::plot::key::Key;
use super::projection::{is_fit, Fitted, Fitter};
use crate::family::{Constraints, Family, Layout};
use crate::geom::{Insets, Rect, Size};
use crate::knockout::placed_scope;
use crate::plot::legend::right_origin;
use crate::plot::negotiate::{body, negotiate};
use crate::plot::legend::SizeLegend;
use crate::plot::points::auto_area;
use crate::vega_bounds::Bounds;
use crate::scene_path::scene_path;
use crate::title::{chart_title, ChartTitle};

/// Vega's `legend.layout` margin between legends stacked on a strip (`VEGA_LEGEND_GROUP_MARGIN`).
const GROUP_MARGIN: f64 = 8.0;

/// The chart's point map and the placement it draws in.
pub struct PointMapCard<'a> {
    pub context: &'a Context,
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
    /// A cut chart's marker, the last row of its title block.
    pub cut: Option<&'a CutMarker>,
}

/// The legends laid out for one plot, color first, and where each sits down the strip.
struct Legends {
    color: Option<Key>,
    size: Option<SizeLegend>,
}

impl Legends {
    fn of(context: &Context, card: &PointMapCard, book: &FontBook, card_width: f64, plot: Size) -> Result<Self, Diagnostic> {
        let gradient_id = format!("geo_grad-{}", placed_scope(card.chart_id, card.placement));
        let color = card.map.color_key.as_ref().filter(|_| card.map.key_visible).map(|key: &MapKey| legend_of(context, key, &gradient_id, book, card_width, plot)).transpose()?;
        let size = card.map.size_key.as_ref().filter(|_| card.map.key_visible && card.map.baseline_key.is_none()).map(|key| SizeLegend::keyed(context, key, card.map.opacity, book)).transpose()?;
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
pub struct Plan {
    title: Option<ChartTitle>,
    /// The title block's top left, the card's padding corner.
    title_at: (f64, f64),
    plot: Rect,
    /// One per circle, in plot coordinates.
    places: Vec<[f64; 2]>,
    /// One per circle: its area, an `auto` point's by the scatter rule over this plot.
    areas: Vec<f64>,
    /// One per basemap feature, in source order; `None` where the projection draws nothing of it.
    paths: Vec<Option<PathData>>,
    /// The projection is fitted to the data, which draws unclipped.
    fit: bool,
    /// The named points' labels and the baseline size key, in the card's frame.
    notes: Vec<Node>,
    /// The legends' nodes in the card's frame.
    legends: Vec<Node>,
    /// Under `tints`: the flat tint the basemap fills with.
    basemap_tint: Option<String>,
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
fn plan(context: &Context, card: &PointMapCard, book: &FontBook, title: Option<ChartTitle>, (w, h): (f64, f64), pad: (f64, f64, f64, f64)) -> Result<Plan, Diagnostic> {
    let map = card.map;
    let padding = Insets { top: pad.2, right: pad.1, bottom: pad.3, left: pad.0 };
    let area = body(Rect { x: 0.0, y: 0.0, width: w, height: h }, padding, title.as_ref().map(|t| &t.band), Insets::ZERO);

    if let Some(empty) = &map.empty {
        // `no_results::render`: the plot box is the card inside its padding and under the title.
        let filters = empty.empty.filters.as_deref().map(|line| (&card.placed.charts.title.base.subtitle.font, line));
        let no_results = crate::plot::empty::body(&empty.headline, filters, area, book)?;
        return Ok(Plan { title, title_at: (pad.0, pad.2), plot: area, places: Vec::new(), areas: Vec::new(), paths: Vec::new(), fit: true, notes: Vec::new(), legends: Vec::new(), basemap_tint: None, no_results: Some(no_results) });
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
    let baseline = match (&map.baseline_key, &map.size_key) {
        (Some(ink), Some(sizes)) if map.key_visible => Some((BaselineKey::new(sizes, book)?.fits(w - pad.0 - pad.1)?, ink)),
        _ => None,
    };
    let key_h = baseline.as_ref().map_or(0.0, |(key, _)| key.height);
    // The scatter rule counts spots: circles on one coordinate take one circle's room.
    let spots = map.points.iter().map(|point| point.at.map(|(x, y)| ((x + 0.0).to_bits(), (y + 0.0).to_bits()))).collect::<HashSet<_>>().len();
    let areas_at = |plot: Size| -> Vec<f64> {
        let auto = auto_area(spots, plot);
        map.points.iter().map(|point| point.area.unwrap_or(auto)).collect()
    };
    let fitted = negotiate(area, |plot| {
        let mut reach = Insets { top: key_h, ..Insets::ZERO };
        if fit && has_basemap {
            let [[x0, y0], [x1, y1]] = fitter.layer_bounds((plot.width, plot.height))?;
            if [x0, y0, x1, y1].iter().all(|v| v.is_finite()) {
                reach = Insets { top: (stroke_reach - y0).max(key_h), right: x1 + stroke_reach - plot.width, bottom: y1 + stroke_reach - plot.height, left: stroke_reach - x0 };
            }
        }
        // A fitted projection places the circles' centers inside the plot; each circle's radius reaches past it.
        if fit && has_layers {
            let projection = fitter.at((plot.width, plot.height))?;
            let size = Size { width: plot.width, height: plot.height };
            for ([x, y], area) in places(map, Some(&projection), size).into_iter().zip(areas_at(size)) {
                let r = symbol_radius(area);
                if [x, y, r].iter().all(|v| v.is_finite()) {
                    reach = Insets { top: reach.top.max(r - y), right: reach.right.max(x + r - plot.width), bottom: reach.bottom.max(y + r - plot.height), left: reach.left.max(r - x) };
                }
            }
        }
        let legends = Legends::of(context, card, book, w, Size { width: plot.width, height: plot.height })?;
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
    let places = places(map, projection.as_ref(), Size { width: plot.width, height: plot.height });
    let areas = areas_at(Size { width: plot.width, height: plot.height });
    let paths = match &map.basemap {
        Some(basemap) => {
            let path = fitter.at((plot.width, plot.height))?.into_path((!fit).then_some((plot.width, plot.height)));
            basemap.features.features.iter().map(|feature| Ok(path.path(&GeoJson::Feature(feature.clone()))?.map(|commands| scene_path(&commands)))).collect::<Result<Vec<_>, Diagnostic>>()?
        }
        None => Vec::new(),
    };
    let legends = Legends::of(context, card, book, w, Size { width: plot.width, height: plot.height })?;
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
        strip.extend(legend.nodes((plot.x + x, plot.y + top), map.canvas.as_str()));
    }
    let mut notes = Vec::new();
    if let Some(sizes) = map.size_key.as_ref().filter(|_| map.named > 0) {
        notes = named_labels(card, sizes, (&places, &areas), plot, w, book)?;
    }
    if let Some((key, ink)) = &baseline {
        let face = LabelFace::of(&map.size_key.as_ref().ok_or_else(|| diag::err_internal("a baseline size key keys a size ladder"))?.base)?;
        notes.extend(key.nodes((pad.0, plot.y - KEY_GAP), ink, &face, book)?);
    }
    let basemap_tint = match (&map.tints, &map.basemap) {
        (Some(pattern), Some(_)) => Some(Tinted::new(card.chart_id, pattern)?.tint(0)?),
        _ => None,
    };
    Ok(Plan { title, title_at: (pad.0, pad.2), plot, places, areas, paths, fit, notes, legends: strip, basemap_tint, no_results: None })
}

/// Each circle's center in a plot of `plot` size under `projection`.
fn places(map: &PointMap, projection: Option<&Fitted>, plot: Size) -> Vec<[f64; 2]> {
    map.points
        .iter()
        .map(|point| match point.at {
            // No coordinate fields: the mark sits at the view's center.
            None => [plot.width / 2.0, plot.height / 2.0],
            // A point the projection drops has no position, and Vega draws that mark at the view's origin; it writes
            // a position as `x || 0`, so a `NaN` becomes 0 and an infinity stays.
            Some((lon, lat)) => match projection.and_then(|p| p.forward([lon, lat])) {
                None => [0.0, 0.0],
                Some(xy) => xy.map(|c| if c.is_nan() { 0.0 } else { c }),
            },
        })
        .collect()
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
                let mut attrs = Attrs::new().set("fill", plan.basemap_tint.as_deref().unwrap_or(basemap.fill.as_str()));
                if let Some(stroke) = &basemap.stroke {
                    attrs = attrs.set("stroke", stroke.as_str());
                }
                Node::path(Role::Mark { layer: 0, series: None, datum: Some(i) }, d.clone(), attrs).translate(0.0, 0.0)
            })
            .collect();
        // Vega-Lite clips a basemap whose projection the author placed.
        layers.push(group("layer_0_marks", "shape", (!plan.fit).then_some(clip_ids[0].as_str()), "graphics-symbol", shapes)?);
    }
    // Each dot as drawn: its glyph, and its drawn radius with the radius of what it paints (its edge plus half its own
    // outline); a dot with no extent has neither. A pole projects to
    // an infinite position, which Vega writes as `translate(x,Infinity)` and draws nowhere, and the points draw under a clip of
    // the plot, so a glyph wholly past it paints nothing; left in, one far off the view widens the clipped group past what
    // resvg draws (see `projection::CLIP_BLEED`). Both are left out.
    let (plot_w, plot_h) = (plan.plot.width, plan.plot.height);
    let drawn: Vec<Option<(PathData, Option<(f64, f64)>)>> = map
        .points
        .iter()
        .zip(&plan.places)
        .zip(&plan.areas)
        .map(|((point, xy), &area)| {
            if !xy.iter().all(|c| c.is_finite()) {
                return None;
            }
            let glyph = scene_path(&point.look.shape.draw(area));
            let reach = point.look.stroke_width;
            if glyph.bounds().is_some_and(|b| b.x2 + xy[0] + reach < 0.0 || b.y2 + xy[1] + reach < 0.0 || b.x1 + xy[0] - reach > plot_w || b.y1 + xy[1] - reach > plot_h) {
                return None;
            }
            let radius = glyph.bounds().map(|b| (b.x2 - b.x1) / 2.0).filter(|&r| r > 0.0);
            let painted = radius.map(|r| (r, r + if point.look.stroke.is_some() { point.look.stroke_width / 2.0 } else { 0.0 }));
            Some((glyph, painted))
        })
        .collect();
    // A dot touches another when their painted edges meet or overlap; only a dot that touches wears a ring.
    let touches = |i: usize| {
        let Some((_, Some((_, edge)))) = &drawn[i] else { return false };
        let at = plan.places[i];
        drawn.iter().enumerate().any(|(j, other)| {
            j != i && matches!(other, Some((_, Some((_, reach)))) if (plan.places[j][0] - at[0]).hypot(plan.places[j][1] - at[1]) <= edge + reach)
        })
    };
    let mut circles = Vec::new();
    // Circles draw largest first, so a small one sits on top with its whole ring showing.
    let mut order: Vec<usize> = (0..map.points.len()).collect();
    order.sort_by(|&a, &b| plan.areas[b].total_cmp(&plan.areas[a]));
    for i in order {
        let (point, xy) = (&map.points[i], &plan.places[i]);
        let Some((glyph, painted)) = &drawn[i] else { continue };
        let attrs = if point.label.is_empty() { Attrs::new() } else { Attrs::new().set("aria-label", point.label.as_str()) };
        let attrs = attrs.set("role", "graphics-symbol").set("aria-roledescription", "circle");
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
        // A dot that touches another wears the whole ring, in the color the land is painted (its tint, else the theme's land
        // fill), wholly outside what the dot paints, so the dot's area reads as its value: the same ring over land or water,
        // with a basemap or none, and never a part of one. The ring is the glyph grown by the halo with the dot's painted extent
        // cut out (even-odd); a glyph's extent grows with the square root of its area, whatever its shape.
        if let (Some(halo), Some((radius, edge))) = (map.halo.filter(|&halo| halo > 0.0 && touches(i)), *painted) {
            let grown = |r: f64| scene_path(&point.look.shape.draw(plan.areas[i] * (r / radius).powi(2)));
            let ring = PathData([grown(edge + halo).0, grown(edge).0].concat());
            circles.push(Node::path(Role::Chrome, ring, Attrs::new().set("fill", plan.basemap_tint.as_deref().unwrap_or(map.land.as_str())).set("fill-rule", "evenodd").set("pointer-events", "none")).translate(xy[0], xy[1]));
        }
        let path = Node::path(Role::Mark { layer: usize::from(layered), series: None, datum: Some(i) }, glyph.clone(), attrs).translate(xy[0], xy[1]);
        circles.push(match &point.href {
            Some(url) => crate::contract::link(Attrs::new().set("href", url.as_str()), map.link_open, vec![path]),
            None => path,
        });
    }
    let points_clip = &clip_ids[usize::from(layered)];
    layers.push(group(if layered { "layer_1_marks" } else { "marks" }, "symbol", Some(points_clip), "graphics-object", circles)?);
    nodes.push(Node::group(Role::Chrome, Attrs::new(), layers).translate(plan.plot.x, plan.plot.y));
    nodes.extend(plan.notes.iter().cloned());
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
        let context = self.context;
        let map = self.map;
        if let Some(rows) = map.no_marks {
            return Err(crate::labels_expr::painted_no_marks(c.width, self.chart_id.into(), rows));
        }
        let pad = self.pad;
        let title = chart_title(self.chart_id, map.title.as_deref().unwrap_or_default(), map.subtitle.as_deref(), self.cut, self.placed, &self.placed.charts.title, self.title_width, c.width - pad.0 - pad.1, book)?;
        super::lay_out_map(c, "a point map", self.chart_id, (pad, self.natural_height), title.as_ref(), |height, pad, lift| {
            let mut plan = plan(context, self, book, title.clone(), (c.width, height), pad)?;
            plan.title_at.1 -= lift;
            let node = draw(self, &plan, (c.width, height))?;
            Ok((plan.plot, node, plan.diagnostics().to_vec()))
        })
    }
}

/// The gap between a named point's dot and its name, and between a baseline key and the map.
const NAME_GAP: f64 = 4.0;
const KEY_GAP: f64 = 8.0;
/// The space after a baseline key entry's label before the next circle.
const KEY_ENTRY_GAP: f64 = 16.0;

/// The size key as open circles standing on one baseline: the smallest, middle and largest rungs of the size ladder, each labeled
/// to its right.
struct BaselineKey {
    /// Each rung's circle radius, label and label width.
    entries: Vec<(f64, String, f64)>,
    width: f64,
    height: f64,
}

impl BaselineKey {
    fn new(sizes: &SizeKey, book: &FontBook) -> Result<Self, Diagnostic> {
        let face = LabelFace::of(&sizes.base)?;
        let n = sizes.areas.len();
        if n == 0 {
            return Err(Diagnostic::refused("point_map: a baseline size key needs a size ladder".to_string()));
        }
        let mut picks = vec![0, n / 2, n - 1];
        picks.dedup();
        let entries = picks
            .into_iter()
            .map(|i| Ok((symbol_radius(sizes.areas[i]), sizes.labels[i].as_ref().to_string(), face.advance(book, sizes.labels[i].as_ref())?)))
            .collect::<Result<Vec<_>, String>>()
            .map_err(diag::err_internal)?;
        let tallest = entries.iter().map(|(r, ..)| 2.0 * r).fold(face.size, f64::max);
        let width = entries.iter().map(|(r, _, w)| 2.0 * r + NAME_GAP + w).sum::<f64>() + KEY_ENTRY_GAP * (entries.len() - 1) as f64;
        Ok(BaselineKey { entries, width, height: tallest + KEY_GAP })
    }

    /// Refuses a key wider than the `avail` px its card gives it.
    fn fits(self, avail: f64) -> Result<Self, Diagnostic> {
        if self.width > avail {
            return Err(diag::err_chart_slot_too_small(format!("the baseline size key is wider than its card ({:.0} px of {avail:.0})", self.width)));
        }
        Ok(self)
    }

    /// The key with its baseline at `y` and its left edge at `x`: circles in `ink`, open.
    fn nodes(&self, (x, y): (f64, f64), ink: &str, face: &LabelFace, book: &FontBook) -> Result<Vec<Node>, Diagnostic> {
        let mut at = x;
        let mut nodes = Vec::new();
        for (r, label, w) in &self.entries {
            let ring = Attrs::new().set("fill", "none").set("stroke", ink).num("stroke-width", 1.0);
            nodes.push(Node::circle(Role::Legend, (at + r, y - r), *r, ring));
            nodes.push(face.text(book, (at + 2.0 * r + NAME_GAP, y), label, false).map_err(diag::err_internal)?);
            at += 2.0 * r + NAME_GAP + w + KEY_ENTRY_GAP;
        }
        Ok(nodes)
    }
}

/// The `named` largest circles' sizes, each right of its dot, else left; a spot past the card or on another dot or label is taken.
/// When neither side is free the label is left out, as an auto value label is.
fn named_labels(card: &PointMapCard, sizes: &SizeKey, (places, areas): (&[[f64; 2]], &[f64]), plot: Rect, card_width: f64, book: &FontBook) -> Result<Vec<Node>, Diagnostic> {
    let map = card.map;
    let face = LabelFace::of(&sizes.base)?;
    let mut ranked: Vec<usize> = (0..map.points.len()).filter(|&i| map.points[i].name.is_some()).collect();
    ranked.sort_by(|&a, &b| map.points[b].value.partial_cmp(&map.points[a].value).unwrap_or(std::cmp::Ordering::Equal));
    ranked.truncate(map.named);
    let size = face.size;
    let dot_at = |i: usize| (plot.x + places[i][0], plot.y + places[i][1], symbol_radius(areas[i]));
    let drawn: Vec<usize> = (0..map.points.len()).filter(|&i| places[i].iter().all(|c| c.is_finite())).collect();
    let mut taken: Vec<Bounds> = Vec::new();
    let named_points: Vec<usize> = ranked.iter().copied().filter(|i| drawn.contains(i)).collect();
    let (mut dropped, mut nodes) = (0, Vec::new());
    for &i in &named_points {
        let text = map.points[i].name.as_deref().ok_or_else(|| diag::err_internal("a ranked point carries its name"))?;
        let width = face.advance(book, text).map_err(diag::err_internal)?;
        let (cx, cy, radius) = dot_at(i);
        let baseline = cy + size * 0.35;
        let spots = [(cx + radius + NAME_GAP, false), (cx - radius - NAME_GAP, true)].map(|(edge, to_the_left)| {
            let (x0, x1) = if to_the_left { (edge - width, edge) } else { (edge, edge + width) };
            (edge, to_the_left, Bounds::new(x0, baseline - size * 0.8, x1, baseline + size * 0.25))
        });
        let in_card = |b: &Bounds| b.x1 >= 0.0 && b.x2 <= card_width;
        if !spots.iter().any(|(_, _, b)| in_card(b)) {
            return Err(diag::err_chart_slot_too_small(format!("a named point's label reaches past its card ({width:.0} px of {card_width:.0})")));
        }
        let on_a_dot = |b: &Bounds| {
            drawn.iter().filter(|&&j| j != i).any(|&j| {
                let (x, y, dot) = dot_at(j);
                (x - x.clamp(b.x1, b.x2)).hypot(y - y.clamp(b.y1, b.y2)) < dot + crate::plot::placement::LABEL_PAD
            })
        };
        let free = spots.iter().find(|(_, _, b)| in_card(b) && !on_a_dot(b) && taken.iter().all(|o| crate::plot::placement::intersection(b, o) == 0.0));
        match free {
            Some((edge, to_the_left, b)) => {
                nodes.push(face.text(book, (*edge, baseline), text, *to_the_left).map_err(diag::err_internal)?);
                taken.push(b.expand(crate::plot::placement::LABEL_GAP));
            }
            None => dropped += 1,
        }
    }
    if map.named_asked && dropped > 0 {
        diagnostic::warn(bind::value_labels::left_out(card.chart_id, &[(None, dropped, named_points.len())]));
    }
    Ok(nodes)
}
