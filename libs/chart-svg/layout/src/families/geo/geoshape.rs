//! A geoshape's base map: every region of its source drawn in one neutral fill under the chart's
//! title, in the box the size stage gives the card.
//!
//! The rules are the map layout's, on the clean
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

use bind::context::Context;
use crate::board::cut_marker::CutMarker;
use board_model::style::legend::LegendEdge;
use std::collections::HashSet;

use bind::bound::{GeoStroke, Geoshape, KeyRun, MapKey, StrokePatch, SymbolKey, TintSpan};
use board_model::chart::projection::ProjectionChoice;
use board_model::style::style::Style;
use d3rs::geojson::{FeatureCollection, GeoJson};
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use model_core::Spell;
use scene::{Attrs, Extent, Node, PathCommand, PathData, Role, Shape};
use serde_json::{Map, Value};

use super::projection::{is_fit, Fitter};
use crate::contract::link;
use crate::family::{Constraints, Family, Layout};
use crate::geom::{Insets, Rect, Size};
use crate::knockout::{clip, knock_out, placed_scope};
use crate::plot::gradient_legend::GradientLegend;
use crate::plot::key::Key;
use crate::plot::legend::{entry_flow, wrap_columns, SideLegend, Unfit};
use crate::pattern::PatternPlan;
use crate::plot::negotiate::{body, negotiate};
use crate::plot::strip_key::StripKey;
use crate::scene_path::scene_path;
use crate::title::{chart_title, ChartTitle};

/// The chart's geoshape and the placement it draws in.
pub struct GeoshapeCard<'a> {
    pub context: &'a Context,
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
    /// A cut chart's marker, the last row of its title block.
    pub cut: Option<&'a CutMarker>,
}

/// A solved map: the title block, the plot box in the card and every region's path in it.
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
    /// Under `tints`: the flat tint each choropleth region paints, parallel to its regions, and the ink a region with no value
    /// outlines itself in.
    tints: Option<(Vec<Option<String>>, String)>,
    /// The `strip_key` standing over the map, which takes the legend's place.
    strip: Option<StripKey>,
}

pub(super) struct Tinted {
    plan: PatternPlan,
    ink: String,
}

impl Tinted {
    fn of(geo: &Geoshape, chart_id: &str) -> Result<Option<Self>, Diagnostic> {
        geo.tints.as_ref().map(|tints| Self::new(chart_id, &tints.pattern)).transpose()
    }

    /// The flat tints of `pattern`'s sequential ramp, every one inked in the ramp's own color.
    pub(super) fn new(chart_id: &str, pattern: &bind::bound::PlanePattern) -> Result<Self, Diagnostic> {
        let plan = PatternPlan::new(chart_id, Some(pattern.resolved.clone()), &pattern.canvas).map_err(diag::err_internal)?.tinted();
        plan.refuse_unsequential_tints().map_err(Diagnostic::refused)?;
        let ink = plan.spec().and_then(|spec| spec.color.clone()).ok_or_else(|| diag::err_internal("`tints` resolve a pattern ink (resolver required)"))?;
        Ok(Self { plan, ink })
    }

    /// The ramp step of `n` over the drawn values `(lo, hi)`; a range of no width takes the ramp's middle step.
    fn step(&self, n: f64, (lo, hi): (f64, f64)) -> Result<usize, Diagnostic> {
        if lo == hi {
            return self.plan.spec().and_then(|spec| spec.steps).map(|steps| steps / 2).ok_or_else(|| diag::err_internal("geoshape: tints resolve a ramp's step count (resolver required)"));
        }
        self.plan.step_of(n, lo, hi).map_err(diag::err_internal)
    }

    pub(super) fn tint(&self, step: usize) -> Result<String, Diagnostic> {
        Ok(self.plan.step(step, &self.ink).map_err(diag::err_internal)?.color().to_string())
    }

    /// `key` with each entry's fill, which bind left as its ramp step's index, painted.
    fn key(&self, key: &MapKey) -> Result<MapKey, Diagnostic> {
        let MapKey::Symbols(symbols) = key else { return Ok(key.clone()) };
        let paint = |entries: &[(String, String)]| {
            entries
                .iter()
                .map(|(label, step)| Ok((label.clone(), self.tint(step.parse().map_err(|_| diag::err_internal("a tinted key's fill names its ramp step"))?)?)))
                .collect::<Result<Vec<_>, Diagnostic>>()
        };
        Ok(MapKey::Symbols(SymbolKey { entries: paint(&symbols.entries)?, folded: paint(&symbols.folded)?, ..symbols.clone() }))
    }

    /// The strip's steps: every one, or the ramp's middle alone over one value.
    fn strip(&self, span: &TintSpan, strip: &bind::bound::StripKey, width: f64, book: &FontBook) -> Result<Option<StripKey>, Diagnostic> {
        let Some((lo, hi)) = span.extent else { return Ok(None) };
        let steps = self.plan.spec().and_then(|spec| spec.steps).ok_or_else(|| diag::err_internal("geoshape: tints resolve a ramp's step count (resolver required)"))?;
        let fills = if lo == hi { vec![self.tint(steps / 2)?] } else { (0..steps).map(|step| self.tint(step)).collect::<Result<Vec<_>, _>>()? };
        let label = super::LabelFace::of(&strip.base)?;
        let face = label.face();
        let advance = |text: &str| label.advance(book, text);
        let key = StripKey::new(&fills, strip.ends.clone(), &strip.title, &face, &advance).map_err(diag::err_internal)?;
        Ok(Some(key.fits(width).map_err(Diagnostic::refused)?))
    }
}

/// The edges of `d` no earlier region stroked, joined into runs; every edge it keeps joins `stroked`.
/// Two regions share an edge when it joins the same two points, in either direction, to 0.01 px.
/// A region sharing none keeps its path as drawn, so its closed corner stays joined.
pub fn owned_edges(d: &PathData, stroked: &mut HashSet<((i64, i64), (i64, i64))>) -> PathData {
    let mut shared = false;
    let key = |(x, y): (f64, f64)| ((x * 100.0).round() as i64, (y * 100.0).round() as i64);
    let (mut owned, mut start, mut at, mut pen) = (PathData::new(), (0.0, 0.0), (0.0, 0.0), None::<(f64, f64)>);
    let mut edge = |owned: PathData, from: (f64, f64), to: (f64, f64), pen: &mut Option<(f64, f64)>, shared: &mut bool| {
        let (a, b) = (key(from), key(to));
        if a == b {
            return owned;
        }
        if !stroked.insert(if a < b { (a, b) } else { (b, a) }) {
            *shared = true;
            *pen = None;
            return owned;
        }
        let owned = if *pen == Some(from) { owned } else { owned.move_to(from.0, from.1) };
        *pen = Some(to);
        owned.line_to(to.0, to.1)
    };
    for command in d.commands() {
        match *command {
            PathCommand::M(x, y) => (start, at, pen) = ((x, y), (x, y), None),
            PathCommand::L(x, y) => {
                owned = edge(owned, at, (x, y), &mut pen, &mut shared);
                at = (x, y);
            }
            PathCommand::Z => {
                owned = edge(owned, at, start, &mut pen, &mut shared);
                at = start;
            }
            PathCommand::C(.., x, y) | PathCommand::A { x, y, .. } => {
                owned = edge(owned, at, (x, y), &mut pen, &mut shared);
                at = (x, y);
            }
        }
    }
    if shared {
        owned
    } else {
        d.clone()
    }
}

/// `key` laid out beside a `plot` in a card `card_width` wide (which wraps a horizontal row), a bar's gradient named
/// `gradient_id`.
pub(super) fn legend_of(context: &Context, key: &MapKey, gradient_id: &str, book: &FontBook, card_width: f64, plot: Size) -> Result<Key, Diagnostic> {
    match key {
        MapKey::Symbols(key) => {
            let flow = entry_flow(&key.base, key.run == KeyRun::Column, || match &key.run {
                KeyRun::Row { domain } => wrap_columns(&key.base, domain, card_width, book),
                KeyRun::Column => Err(diag::err_internal("a column legend wraps no columns")),
            })?;
            SideLegend::symbols(key.placement, &key.entries, &key.folded, key.title.as_deref(), &key.base, key.stroke.as_deref(), flow, key.plain, book).map(Key::Symbols).map_err(Unfit::side)
        }
        MapKey::Gradient(key) => GradientLegend::lay_out(context, key, gradient_id, book, plot).map(Key::Bar),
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

/// Whether the projection fitted to `size` draws a region that has no row: a feature no region of the choropleth fills.
fn draws_a_region_with_no_row(geo: &Geoshape, fitter: &Fitter, (width, height): (f64, f64), fit: bool) -> Result<bool, Diagnostic> {
    let Some(choropleth) = &geo.choropleth else { return Ok(false) };
    let valued: HashSet<usize> = choropleth.regions.iter().filter(|region| region.fill.is_some()).map(|region| region.feature).collect();
    let path = fitter.at((width, height))?.into_path((!fit).then_some((width, height)));
    for (feature, region) in geo.features.features.iter().enumerate() {
        if !valued.contains(&feature) && path.path(&GeoJson::Feature(region.clone()))?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `key` with the entry of the regions that have no row, last (before a "+N more" note, which stands for the entries past the
/// symbol limit).
fn with_no_results(key: &SymbolKey, label: String, fill: String) -> SymbolKey {
    let at = if key.folded.is_empty() { key.entries.len() } else { key.entries.len() - 1 };
    let mut entries = key.entries.clone();
    entries.insert(at, (label.clone(), fill));
    let run = match &key.run {
        KeyRun::Row { domain } => {
            let mut domain = domain.clone();
            domain.push(label);
            KeyRun::Row { domain }
        }
        KeyRun::Column => KeyRun::Column,
    };
    SymbolKey { entries, run, ..key.clone() }
}

/// The map's plan in a card of `(w, h)` with `pad` = (left, right, top, bottom) around its body, under `title` (its
/// block at the card's width).
fn plan(context: &Context, card: &GeoshapeCard, book: &FontBook, title: Option<ChartTitle>, (w, h): (f64, f64), pad: (f64, f64, f64, f64)) -> Result<Plan, Diagnostic> {
    let geo = card.geo;
    let padding = Insets { top: pad.2, right: pad.1, bottom: pad.3, left: pad.0 };
    let area = body(Rect { x: 0.0, y: 0.0, width: w, height: h }, padding, title.as_ref().map(|t| &t.band), Insets::ZERO);

    let (name, params) = vega_projection(&geo.projection)?;
    let fit = is_fit(params.as_ref());
    let layer = GeoJson::FeatureCollection(FeatureCollection { features: geo.features.features.clone() });
    let fitter = Fitter::new(&name, params.as_ref(), vec![layer]);
    let stroke_reach = stroke_reach(geo.stroke.as_ref());
    let tinted = Tinted::of(geo, card.chart_id)?;
    let span = geo.choropleth.as_ref().and_then(|choropleth| choropleth.tint.as_ref());
    let painted_key;
    let key = match (&tinted, geo.choropleth.as_ref().and_then(|choropleth| choropleth.key.as_ref())) {
        (Some(tinted), Some(key)) => {
            painted_key = tinted.key(key)?;
            Some(&painted_key)
        }
        // A category map names the regions with no row last, in the basemap fill they draw, when the projection draws one.
        (None, Some(MapKey::Symbols(symbols))) if draws_a_region_with_no_row(geo, &fitter, (area.width, area.height), fit)? => {
            let label = display_text::language::tr("chart.no_results", None, &[]).map_err(diag::err_internal)?;
            painted_key = MapKey::Symbols(with_no_results(symbols, label, geo.fill.clone()));
            Some(&painted_key)
        }
        (_, key) => key,
    };
    let strip = match (&tinted, span.and_then(|span| Some((span, span.strip.as_ref()?)))) {
        (Some(tinted), Some((span, strip))) => tinted.strip(span, strip, w - pad.0 - pad.1, book)?,
        _ => None,
    };
    let strip_h = strip.as_ref().map_or(0.0, |strip| strip.height);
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
        reach.top = reach.top.max(strip_h);
        if let Some(key) = key {
            let legend = legend_of(context, key, &gradient_id, book, w, plot)?;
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
            let legend = legend_of(context, key, &gradient_id, book, w, fitted.plot.size())?;
            let at = legend.placed(card.chart_id, fitted.plot.size(), Insets::ZERO)?;
            Ok::<_, Diagnostic>((legend, at))
        })
        .transpose()?;
    let tints = match (&tinted, &geo.tints) {
        (Some(tinted), Some(_)) => {
            let regions = geo.choropleth.as_ref().map_or(&[][..], |choropleth| choropleth.regions.as_slice());
            let fills = regions
                .iter()
                .map(|region| match (region.tint, span.and_then(|span| span.extent)) {
                    (Some(n), Some(extent)) => tinted.tint(tinted.step(n, extent)?).map(Some),
                    (Some(_), None) => Err(diag::err_internal("a tinted region stands in a map with no drawn value")),
                    (None, _) => Ok(None),
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            Some((fills, tinted.ink.clone()))
        }
        _ => None,
    };
    Ok(Plan { title, title_at: (pad.0, pad.2), plot: fitted.plot, paths, fit, legend, tints, strip })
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
    // A region with no value is its outline alone, dashed in the tints ink. It paints after every fill and border, or a neighbor's
    // fill and canvas gap cover it.
    let tint_of = |at: usize| plan.tints.as_ref().and_then(|(fills, _)| fills.get(at)).and_then(|fill| fill.as_deref());
    let valued: HashSet<usize> = geo.choropleth.iter().flat_map(|choropleth| choropleth.regions.iter().enumerate().filter(|&(at, region)| region.fill.is_some() || tint_of(at).is_some()).map(|(_, region)| region.feature)).collect();
    let no_data = plan.tints.as_ref().zip(geo.tints.as_ref().and_then(|tints| tints.no_data_dash.as_deref())).map(|((_, ink), dash)| (dash, ink.as_str()));
    let (mut outlines, mut base) = (Vec::new(), Vec::new());
    let mut stroked = HashSet::new();
    for (feature, path) in plan.paths.iter().enumerate() {
        let Some(path) = path else { continue };
        match no_data.filter(|_| !valued.contains(&feature)) {
            Some((dash, ink)) => {
                // A border two regions share is stroked once, by the first, or the dashes of the two overlap.
                let owned = owned_edges(path, &mut stroked);
                if owned.commands().is_empty() {
                    continue;
                }
                let attrs = Attrs::new().set("fill", "none").set("stroke", ink).num("stroke-width", 1.0).set("stroke-dasharray", dash);
                outlines.push(Node::path(Role::Mark { layer: 0, series: None, datum: Some(feature) }, owned, attrs).translate(0.0, 0.0));
            }
            None => base.extend(shape(0, feature, Some(geo.fill.as_str()), None, None)),
        }
    }
    let mut layers = Vec::new();
    if let Some(choropleth) = &geo.choropleth {
        layers.push(group(0, "layer_0_marks", false, base));
        // A region with no row has no fill, and SVG paints a path with none black: it draws nothing, and the basemap shows.
        let overlay = choropleth.regions.iter().enumerate().filter_map(|(at, region)| shape(1, region.feature, Some(region.fill.as_deref().or(tint_of(at))?), Some(region.label.as_str()), Some(&region.stroke))).collect();
        layers.push(group(1, "layer_1_marks", true, overlay));
        if !outlines.is_empty() {
            // Outside the knockout mask, which would cut the outlines along every shared border.
            let mut attrs = Attrs::new().set("class", "mark-shape role-mark layer_2_marks");
            if !plan.fit {
                attrs = attrs.set("clip-path", format!("url(#{})", clip_ids[1]));
            }
            layers.push(Node::group(Role::Chrome, attrs, outlines));
        }
    } else {
        base.append(&mut outlines);
        layers.push(group(0, "marks", false, base));
    }
    nodes.push(Node::group(Role::Chrome, Attrs::new(), layers).translate(plan.plot.x, plan.plot.y));
    if let Some(strip) = &plan.strip {
        nodes.extend(strip.nodes((card.pad.0, plan.plot.y - strip.height)));
    }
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
        let context = self.context;
        let geo = self.geo;
        let pad = self.pad;
        let title = chart_title(self.chart_id, geo.title.as_deref().unwrap_or_default(), geo.subtitle.as_deref(), self.cut, self.placed, &self.placed.charts.title, self.title_width, c.width - pad.0 - pad.1, book)?;
        super::lay_out_map(c, "a geoshape", self.chart_id, (pad, self.natural_height), title.as_ref(), |height, pad, lift| {
            let mut plan = plan(context, self, book, title.clone(), (c.width, height), pad)?;
            plan.title_at.1 -= lift;
            let node = draw(self, &plan, (c.width, height))?;
            Ok((plan.plot, node, plan.diagnostics().to_vec()))
        })
    }
}
