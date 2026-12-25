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

use bind::bound::{Choropleth, Coloring, GeoStroke, Geoshape, KeyRun, MapKey, MapPattern, StrokePatch, SymbolKey, TintSpan};
use board_model::chart::projection::ProjectionChoice;
use board_model::style::style::Style;
use d3rs::geojson::{FeatureCollection, GeoJson};
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use model_core::Spell;
use scene::{Attrs, Extent, Node, PathCommand, PathData, Role, Shape};
use serde_json::{Map, Value};

use super::projection::{is_fit, Fitter};
use super::LabelFace;
use crate::contract::link;
use crate::family::{Constraints, Family, Layout};
use crate::geom::{Insets, Rect, Size};
use crate::knockout::{clip, knock_out, placed_scope};
use crate::plot::gradient_legend::GradientLegend;
use crate::plot::key::Key;
use crate::plot::legend::{entry_flow, wrap_columns, SideLegend, Unfit};
use crate::pattern::{library, Paint, PatternPlan, OUTLINE_W};
use crate::plot::negotiate::{body, negotiate};
use crate::plot::strip_key::{row_baseline, row_height, StripKey};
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
    /// Under a category pattern: how each region paints, and the tiles they define.
    patterns: Option<Painted>,
    /// What the dashed no-data outlines mean, drawn right-aligned on the strip's row over the plot.
    no_data_key: Option<NoDataKey>,
}

struct NoDataKey {
    text: String,
    face: LabelFace,
}

/// The dash and ink of the outline a region with no value is drawn in, under `tints` or a category pattern.
fn no_data_outline<'a>(geo: &'a Geoshape, tints: Option<&'a (Vec<Option<String>>, String)>, patterns: Option<&'a Painted>) -> Option<(&'a str, &'a str)> {
    tints
        .zip(geo.tints.as_ref().and_then(|tints| tints.no_data_dash.as_deref()))
        .map(|((_, ink), dash)| (dash, ink.as_str()))
        .or_else(|| patterns.and_then(|painted| painted.no_data.as_ref()).map(|(dash, ink)| (dash.as_str(), ink.as_str())))
}

/// The features a region with a fill or a tint draws; every other feature is a region with no value.
fn valued_features(geo: &Geoshape, tints: Option<&(Vec<Option<String>>, String)>) -> HashSet<usize> {
    let tint_of = |at: usize| tints.and_then(|(fills, _)| fills.get(at)).and_then(|fill| fill.as_deref());
    geo.choropleth.iter().flat_map(|choropleth| choropleth.regions.iter().enumerate().filter(|&(at, region)| region.fill.is_some() || tint_of(at).is_some()).map(|(_, region)| region.feature)).collect()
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

    /// The strip's steps: every one, or the ramp's middle alone over one value.
    fn strip(&self, span: &TintSpan, strip: &bind::bound::StripKey, width: f64, book: &FontBook) -> Result<Option<StripKey>, Diagnostic> {
        let Some((lo, hi)) = span.extent else { return Ok(None) };
        let steps = self.plan.spec().and_then(|spec| spec.steps).ok_or_else(|| diag::err_internal("geoshape: tints resolve a ramp's step count (resolver required)"))?;
        let fills = if lo == hi { vec![self.tint(steps / 2)?] } else { (0..steps).map(|step| self.tint(step)).collect::<Result<Vec<_>, _>>()? };
        let label = LabelFace::of(&strip.base)?;
        let face = label.face();
        let advance = |text: &str| label.advance(book, text);
        let key = StripKey::new(&fills, strip.ends.clone(), &strip.title, &face, &advance).map_err(diag::err_internal)?;
        Ok(Some(key.fits(width).map_err(Diagnostic::refused)?))
    }
}

/// A category map's regions in their patterns: each region's fill and, where its paint is outlined (a motif, an open rung), the ink
/// of that outline, parallel to the regions; the tiles they define; and the dash and ink a region with no row is outlined in.
struct Painted {
    regions: Vec<Option<(String, Option<String>)>>,
    defs: Option<Node>,
    no_data: Option<(String, String)>,
}

/// A category map's pattern plan: each domain entry's paint, in the slot the board seats it.
struct Motifs<'a> {
    plan: PatternPlan,
    pattern: &'a MapPattern,
    hues: &'a [String],
}

impl<'a> Motifs<'a> {
    fn of(chart_id: &str, choropleth: &'a Choropleth) -> Result<Option<Self>, Diagnostic> {
        let (Some(pattern), Coloring::Categories { fills, .. }) = (&choropleth.pattern, &choropleth.coloring) else { return Ok(None) };
        let plan = PatternPlan::new(chart_id, Some(pattern.plane.resolved.clone()), &pattern.plane.canvas).map_err(diag::err_internal)?;
        Ok(Some(Self { plan, pattern, hues: fills }))
    }

    fn paint(&self, at: usize) -> Result<Paint, Diagnostic> {
        Ok(self.plan.category(None, self.pattern.slots[at], at, self.hues.len(), &self.hues[at])?)
    }
}

/// `key` with each entry's fill, which bind left as an index into the map's steps or categories, painted.
fn painted_key(key: &MapKey, paint: impl Fn(usize) -> Result<String, Diagnostic>) -> Result<MapKey, Diagnostic> {
    let MapKey::Symbols(symbols) = key else { return Ok(key.clone()) };
    let painted = |entries: &[(String, String)]| {
        entries
            .iter()
            .map(|(label, index)| Ok((label.clone(), paint(index.parse().map_err(|_| diag::err_internal("a painted key's fill names its index"))?)?)))
            .collect::<Result<Vec<_>, Diagnostic>>()
    };
    Ok(MapKey::Symbols(Box::new(SymbolKey { entries: painted(&symbols.entries)?, folded: painted(&symbols.folded)?, ..SymbolKey::clone(symbols) })))
}

/// A map drawn at least this many pixels wide draws its region borders at twice their width, so they hold their weight against
/// the larger regions.
const WIDE_MAP: f64 = 900.0;

/// The factor a map drawn `drawn_width` wide scales its region borders by: two on a wide map, else one. A no-data dash keeps its
/// width.
fn border_scale(drawn_width: f64) -> f64 {
    if drawn_width >= WIDE_MAP { 2.0 } else { 1.0 }
}

/// How wide the projected regions stand, from the leftmost point any of them reaches to the rightmost: a map fitted to a wide but
/// short plot is drawn no wider than its height allows.
fn drawn_width(paths: &[Option<PathData>]) -> f64 {
    let xs = paths.iter().flatten().flat_map(|d| d.commands().iter()).filter_map(|command| match *command {
        PathCommand::M(x, _) | PathCommand::L(x, _) | PathCommand::C(.., x, _) | PathCommand::A { x, .. } => Some(x),
        _ => None,
    });
    let (lo, hi) = xs.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)));
    if lo.is_finite() { hi - lo } else { 0.0 }
}

/// The edges two or more of `paths` share, each once, joined into runs: where touching regions meet.
fn shared_edges(paths: &[&PathData]) -> PathData {
    let (mut seen, mut twice, mut segments) = (HashSet::new(), HashSet::new(), Vec::new());
    for (from, to) in paths.iter().flat_map(|d| super::path_edges(d)) {
        if let Some(edge) = super::edge_key(from, to) {
            if !seen.insert(edge) && twice.insert(edge) {
                segments.push((from, to));
            }
        }
    }
    let mut out = PathData::new();
    let mut pen = None;
    for (from, to) in segments {
        if pen != Some(from) {
            out = out.move_to(from.0, from.1);
        }
        out = out.line_to(to.0, to.1);
        pen = Some(to);
    }
    out
}

/// The edges of `d` no earlier region stroked, joined into runs; every edge it keeps joins `stroked`.
/// Two regions share an edge when it joins the same two points, in either direction, to 0.01 px.
/// A region sharing none keeps its path as drawn, so its closed corner stays joined.
fn owned_edges(d: &PathData, stroked: &mut HashSet<(super::PointKey, super::PointKey)>) -> PathData {
    let (mut owned, mut pen, mut shared) = (PathData::new(), None::<(f64, f64)>, false);
    for (from, to) in super::path_edges(d) {
        let Some(edge) = super::edge_key(from, to) else { continue };
        if !stroked.insert(edge) {
            shared = true;
            pen = None;
            continue;
        }
        if pen != Some(from) {
            owned = owned.move_to(from.0, from.1);
        }
        owned = owned.line_to(to.0, to.1);
        pen = Some(to);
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
    let paths_at = |(width, height): (f64, f64)| -> Result<Vec<Option<scene::PathData>>, Diagnostic> {
        let path = fitter.at((width, height))?.into_path((!fit).then_some((width, height)));
        geo.features.features.iter().map(|feature| Ok(path.path(&GeoJson::Feature(feature.clone()))?.map(|commands| scene_path(&commands)))).collect()
    };
    let stroke_reach = stroke_reach(geo.stroke.as_ref());
    let tinted = Tinted::of(geo, card.chart_id)?;
    let span = geo.choropleth.as_ref().and_then(|choropleth| choropleth.tint.as_ref());
    let motifs = geo.choropleth.as_ref().map(|choropleth| Motifs::of(card.chart_id, choropleth)).transpose()?.flatten();
    let painted;
    let key = match (geo.choropleth.as_ref().and_then(|choropleth| choropleth.key.as_ref()), &tinted, &motifs) {
        (Some(key), Some(tinted), _) => {
            painted = painted_key(key, |step| tinted.tint(step))?;
            Some(&painted)
        }
        (Some(key), None, Some(motifs)) => {
            painted = painted_key(key, |at| Ok(motifs.paint(at)?.swatch("none", 0.0).fill))?;
            Some(&painted)
        }
        (key, ..) => key,
    };
    let strip = match (&tinted, span.and_then(|span| Some((span, span.strip.as_ref()?)))) {
        (Some(tinted), Some((span, strip))) => tinted.strip(span, strip, w - pad.0 - pad.1, book)?,
        _ => None,
    };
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
    let mut patterns = match (&motifs, geo.choropleth.as_ref()) {
        (Some(motifs), Some(choropleth)) => {
            let paint = |at: usize| -> Result<(String, Option<String>), Diagnostic> {
                let mark = motifs.paint(at)?.for_mark(f64::INFINITY, "none", 0.0);
                Ok((mark.fill, mark.ink))
            };
            let regions = choropleth.regions.iter().map(|region| region.category.map(paint).transpose()).collect::<Result<Vec<_>, Diagnostic>>()?;
            let ink = motifs.plan.spec().and_then(|spec| spec.color.clone());
            let no_data = motifs.pattern.no_data_dash.clone().zip(ink);
            Some(Painted { regions, defs: motifs.plan.finish(true)?, no_data })
        }
        _ => None,
    };
    // A feature the projection leaves out draws no outline, at any size.
    let valued = valued_features(geo, tints.as_ref());
    let unvalued = paths_at((area.width, area.height))?.iter().enumerate().any(|(feature, path)| path.is_some() && !valued.contains(&feature));
    // A category map names the regions with no row last in its key, drawn as they are: the basemap's fill, or the dashed outline.
    let no_results = match (key, unvalued) {
        (Some(MapKey::Symbols(symbols)), true) if tints.is_none() => {
            let label = display_text::language::tr("chart.no_results", None, &[]).map_err(diag::err_internal)?;
            let dashed = no_data_outline(geo, tints.as_ref(), patterns.as_ref()).map(|(dash, ink)| (dash.to_string(), ink.to_string()));
            let fill = match (dashed, patterns.as_mut()) {
                (Some((dash, ink)), Some(painted)) => {
                    let id = format!("{}{}-no-data", library::KEY_PREFIX, placed_scope(card.chart_id, card.placement));
                    let swatch = library::dashed_key_node(&id, &geo.canvas, &ink, &dash);
                    painted.defs = Some(match painted.defs.take() {
                        Some(Node { role, transform, attrs, shape: Shape::Defs(mut nodes) }) => {
                            nodes.push(swatch);
                            Node { role, transform, attrs, shape: Shape::Defs(nodes) }
                        }
                        _ => Node::new(Role::Chrome, Attrs::new(), Shape::Defs(vec![swatch])),
                    });
                    format!("url(#{id})")
                }
                _ => geo.fill.clone(),
            };
            Some(MapKey::Symbols(Box::new(with_no_results(symbols, label, fill))))
        }
        _ => None,
    };
    let key = no_results.as_ref().or(key);
    let no_data_key = match no_data_outline(geo, tints.as_ref(), patterns.as_ref()) {
        // A key that names the regions with no row needs no note for their dash.
        Some(_) if unvalued && no_results.is_none() => {
            let base = span.and_then(|span| span.strip.as_ref()).map(|strip| &strip.base).or(match key {
                Some(MapKey::Symbols(key)) => Some(&key.base),
                Some(MapKey::Gradient(key)) => Some(&key.base),
                None => None,
            });
            base.map(|base| Ok::<_, Diagnostic>(NoDataKey { text: display_text::language::tr("map.no_data_key", None, &[]).map_err(diag::err_internal)?, face: LabelFace::of(base)?.body(&card.placed.font.weight)? })).transpose()?
        }
        _ => None,
    };
    let strip_h = strip.as_ref().map_or(0.0, |strip| strip.height).max(no_data_key.as_ref().map_or(0.0, |key| row_height(key.face.size)));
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
    let paths = paths_at((fitted.plot.width, fitted.plot.height))?;
    // Only a region with no row is generalized, and only when a dash outlines it: a dash cannot show finer detail, and a filled
    // region draws as projected.
    let paths = match no_data_outline(geo, tints.as_ref(), patterns.as_ref()) {
        Some(_) => super::simplify::simplified(&paths, super::simplify::DASH_DETAIL, |feature| !valued.contains(&feature)),
        None => paths,
    };
    let legend = key
        .map(|key| {
            let legend = legend_of(context, key, &gradient_id, book, w, fitted.plot.size())?;
            let at = legend.placed(card.chart_id, fitted.plot.size(), Insets::ZERO)?;
            Ok::<_, Diagnostic>((legend, at))
        })
        .transpose()?;
    Ok(Plan { title, title_at: (pad.0, pad.2), plot: fitted.plot, paths, fit, legend, tints, strip, patterns, no_data_key })
}

/// A card's root `<svg class="marks">` of `(w, h)`: the background, the title and the regions.
fn draw(card: &GeoshapeCard, plan: &Plan, book: &FontBook, (w, h): (f64, f64)) -> Result<Node, Diagnostic> {
    let geo = card.geo;
    let internal = |e: String| diag::err_internal(e);
    let scope = placed_scope(card.chart_id, card.placement);
    let mut nodes = vec![Node::rect(Role::Chrome, (0.0, 0.0, w, h), Attrs::new().set("fill", geo.background.as_str()))];
    if let Some(title) = &plan.title {
        nodes.extend(title.nodes(plan.title_at, &card.placed.charts.title));
    }

    let scale = border_scale(drawn_width(&plan.paths));
    let stroke = geo.stroke.as_ref().map(|stroke| (stroke.color.as_str(), stroke.width));
    let item_role = display_text::language::tr("aria.role_geoshape", None, &[]).map_err(internal)?;
    let container = display_text::language::tr("aria.container_shape", None, &[]).map_err(internal)?;
    // Under the x-ray, a region's key, which tells apart two regions its description (its value alone) cannot.
    let key = |feature: usize| format!("{scope}.{feature}");
    // A region: its path in `layer`, with the paint of its layer and, in the overlay, Vega-Lite's description of it (and its key).
    let shape = |layer: usize, feature: usize, fill: Option<&str>, label: Option<&str>, own: Option<&StrokePatch>| {
        let path = plan.paths[feature].as_ref()?;
        let mut attrs = Attrs::new();
        if let Some(label) = label {
            attrs = attrs.set("aria-label", label).set("role", "graphics-symbol").set("aria-roledescription", item_role.as_str()).set_if(geo.xray.is_some(), "data-dbt-key", key(feature));
        }
        if let Some(fill) = fill {
            attrs = attrs.set("fill", fill);
        }
        // A rule's color over no static stroke draws no width; a rule's width over a map's color draws at it.
        let ink = own.and_then(|own| own.color.as_deref()).or(stroke.map(|(ink, _)| ink));
        if let Some(ink) = ink {
            attrs = attrs.set("stroke", ink);
            if let Some(width) = own.and_then(|own| own.width).or(stroke.and_then(|(_, width)| width)) {
                attrs = attrs.num("stroke-width", width * scale);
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
    let valued = valued_features(geo, plan.tints.as_ref());
    let no_data = no_data_outline(geo, plan.tints.as_ref(), plan.patterns.as_ref());
    let (mut outlines, mut base) = (Vec::new(), Vec::new());
    let mut stroked = HashSet::new();
    let width = OUTLINE_W * scale;
    for (feature, path) in plan.paths.iter().enumerate() {
        let Some(path) = path else { continue };
        match no_data.filter(|_| !valued.contains(&feature)) {
            Some((dash, ink)) => {
                // A border two regions share is stroked once, by the first, or the dashes of the two overlap.
                let owned = owned_edges(path, &mut stroked);
                if owned.commands().is_empty() {
                    continue;
                }
                let attrs = Attrs::new().set("fill", "none").set("stroke", ink).num("stroke-width", OUTLINE_W).set("stroke-dasharray", dash);
                outlines.push(Node::path(Role::Mark { layer: 0, series: None, datum: Some(feature) }, owned, attrs).translate(0.0, 0.0));
            }
            None => base.extend(shape(0, feature, Some(geo.fill.as_str()), None, None)),
        }
    }
    let mut layers = Vec::new();
    if let Some(choropleth) = &geo.choropleth {
        layers.push(group(0, "layer_0_marks", false, base));
        let painted = |at: usize| plan.patterns.as_ref().and_then(|painted| painted.regions[at].as_ref());
        let pattern_of = |at: usize| painted(at).map(|(fill, _)| fill.as_str());
        // A region with no row has no fill, and SVG paints a path with none black: it draws nothing, and the basemap shows.
        let overlay = choropleth.regions.iter().enumerate().filter_map(|(at, region)| shape(1, region.feature, Some(pattern_of(at).or(region.fill.as_deref()).or(tint_of(at))?), Some(region.label.as_str()), Some(&region.stroke))).collect();
        layers.push(group(1, "layer_1_marks", true, overlay));
        // An outlined paint's ink edge: an open rung reads only by it, and a motif's states by it. A border it shares with a state
        // with no row stays that state's dash, which claimed it first, or the missing state would read as an open one.
        let mut edges: Vec<Node> = choropleth
            .regions
            .iter()
            .enumerate()
            .filter_map(|(at, region)| {
                let ink = painted(at)?.1.as_deref()?;
                let owned = owned_edges(plan.paths[region.feature].as_ref()?, &mut stroked);
                (!owned.commands().is_empty()).then(|| Node::path(Role::Chrome, owned, Attrs::new().set("fill", "none").set("stroke", ink).num("stroke-width", width)).translate(0.0, 0.0))
            })
            .collect();
        // Two touching solid regions part with a canvas border as wide as the ink ones, so each reads as its own region; a solid
        // region's border with a lighter one is that one's ink edge.
        if choropleth.pattern.as_ref().is_some_and(|pattern| pattern.canvas_borders) {
            let solid: Vec<&PathData> = choropleth.regions.iter().enumerate().filter(|(at, _)| painted(*at).is_some_and(|(fill, ink)| ink.as_deref().is_none_or(|ink| fill.eq_ignore_ascii_case(ink)))).filter_map(|(_, region)| plan.paths[region.feature].as_ref()).collect();
            let shared = shared_edges(&solid);
            if !shared.commands().is_empty() {
                edges.push(Node::path(Role::Chrome, shared, Attrs::new().set("fill", "none").set("stroke", geo.canvas.as_str()).num("stroke-width", width)).translate(0.0, 0.0));
            }
        }
        let outlines: Vec<Node> = edges.into_iter().chain(std::mem::take(&mut outlines)).collect();
        // The x-ray's values: each region's at the point of its largest piece farthest from the piece's edge, horizontal
        // distances counted at half, where the value fits there; a region too small for its value prints none.
        if let Some(xray) = &geo.xray {
            let ink = crate::plot::cartesian::Ink::of(&xray.face)?;
            let mut values = Vec::new();
            for (at, region) in choropleth.regions.iter().enumerate() {
                let (Some(text), Some(Some(path)), Some(fill)) = (&region.value, plan.paths.get(region.feature), region.fill.as_deref().or(tint_of(at))) else { continue };
                let Some(((x, y), room)) = pole(path, X_WEIGHT) else { continue };
                let width = book.advance(text, &ink.font()).map_err(diag::err_internal)?;
                if room < (width / 2.0 * X_WEIGHT).max(ink.size / 2.0) {
                    continue;
                }
                // A value takes the canvas or the text ink, whichever reads on its fill (as a bar's label does); where that clears no
                // text contrast, the text ink on a canvas ground.
                let text_ink = ink.color.as_str();
                let over = crate::plot::bar_labels::ink_over(&geo.canvas, text_ink, fill)?;
                let (paint, ground) = match dbt_charts_color::wcag_contrast(&over, fill).map_err(diag::err_internal)? >= dbt_charts_color::TEXT_MIN_RATIO {
                    true => (over, false),
                    false => (text_ink.to_string(), true),
                };
                if ground {
                    let pad = xray.inset;
                    values.push(Node::rect(Role::Xray, (x - width / 2.0 - pad, y - ink.size / 2.0 - pad, width + 2.0 * pad, ink.size + 2.0 * pad), Attrs::new().set("fill", geo.canvas.as_str())));
                }
                let baseline = crate::plot::label::vega_baseline(y, crate::plot::label::Baseline::Middle, ink.size);
                let bounds = scene::Bounds { x1: x - width / 2.0, y1: y - ink.size / 2.0, x2: x + width / 2.0, y2: y + ink.size / 2.0 };
                values.push(Node::text(Role::Xray, (x, baseline), ink.inked(&paint).attrs(Some("middle")).set("data-dbt-on", key(region.feature)), text.as_str(), bounds));
            }
            layers.push(crate::plot::xray::values(values, xray.on_hover));
        }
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
    if let Some(key) = &plan.no_data_key {
        let baseline = row_baseline(plan.plot.y - row_height(key.face.size), key.face.size);
        nodes.push(key.face.text(book, (w - card.pad.1, baseline), &key.text, true).map_err(diag::err_internal)?);
    }
    if let Some(painted) = &plan.patterns {
        nodes.extend(painted.defs.clone());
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

/// How much a horizontal distance counts toward a region value's room: the value is wider than it is tall.
const X_WEIGHT: f64 = 0.5;
/// The point of `path`'s largest ring farthest from that ring's edge, with horizontal distances counted at `x_weight`, and
/// that distance: the pole of inaccessibility, found to within a pixel by splitting cells, the most promising first. `None`
/// for a path with no closed area.
fn pole(path: &PathData, x_weight: f64) -> Option<((f64, f64), f64)> {
    let mut rings: Vec<Vec<(f64, f64)>> = Vec::new();
    for command in path.commands() {
        match *command {
            PathCommand::M(x, y) => rings.push(vec![(x * x_weight, y)]),
            PathCommand::L(x, y) | PathCommand::C(.., x, y) | PathCommand::A { x, y, .. } => rings.last_mut()?.push((x * x_weight, y)),
            PathCommand::Z => {}
        }
    }
    let area = |ring: &[(f64, f64)]| ring.iter().zip(ring.iter().cycle().skip(1)).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f64>().abs() / 2.0;
    let ring = rings.into_iter().filter(|ring| ring.len() >= 3).max_by(|a, b| area(a).total_cmp(&area(b)))?;
    // Signed distance from a point to the ring's edge: positive inside.
    let distance = |(px, py): (f64, f64)| {
        let mut inside = false;
        let mut least = f64::INFINITY;
        for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            if (a.1 > py) != (b.1 > py) && px < (b.0 - a.0) * (py - a.1) / (b.1 - a.1) + a.0 {
                inside = !inside;
            }
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let t = if dx == 0.0 && dy == 0.0 { 0.0 } else { (((px - a.0) * dx + (py - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0) };
            least = least.min((px - a.0 - t * dx).hypot(py - a.1 - t * dy));
        }
        if inside { least } else { -least }
    };
    let (x1, x2) = ring.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p.0), hi.max(p.0)));
    let (y1, y2) = ring.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p.1), hi.max(p.1)));
    let size = (x2 - x1).min(y2 - y1);
    if size <= 0.0 {
        return None;
    }
    // A cell: its center, half its side, its center's distance, and the most any point in it could reach.
    let cell = |c: (f64, f64), h: f64| {
        let d = distance(c);
        (c, h, d, d + h * std::f64::consts::SQRT_2)
    };
    let mut queue = Vec::new();
    let mut x = x1;
    while x < x2 {
        let mut y = y1;
        while y < y2 {
            queue.push(cell((x + size / 2.0, y + size / 2.0), size / 2.0));
            y += size;
        }
        x += size;
    }
    let mut best = cell(((x1 + x2) / 2.0, (y1 + y2) / 2.0), 0.0);
    while let Some(at) = queue.iter().enumerate().max_by(|a, b| a.1 .3.total_cmp(&b.1 .3)).map(|(at, _)| at) {
        let (c, h, d, max) = queue.swap_remove(at);
        if d > best.2 {
            best = (c, h, d, max);
        }
        if max - best.2 <= 1.0 {
            continue;
        }
        let h = h / 2.0;
        for (dx, dy) in [(-h, -h), (h, -h), (-h, h), (h, h)] {
            queue.push(cell((c.0 + dx, c.1 + dy), h));
        }
    }
    (best.2 > 0.0).then_some(((best.0 .0 / x_weight, best.0 .1), best.2))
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
            let node = draw(self, &plan, book, (c.width, height))?;
            Ok((plan.plot, node, plan.diagnostics().to_vec()))
        })
    }
}

#[cfg(test)]
mod pole_tests {
    use super::pole;
    use scene::{PathCommand, PathData};

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Vec<PathCommand> {
        vec![PathCommand::M(x, y), PathCommand::L(x + w, y), PathCommand::L(x + w, y + h), PathCommand::L(x, y + h), PathCommand::Z]
    }

    #[test]
    fn a_square_holds_its_value_at_its_center() {
        let ((x, y), room) = pole(&PathData(rect(0.0, 0.0, 40.0, 40.0)), 1.0).unwrap();
        assert!((x - 20.0).abs() <= 1.0 && (y - 20.0).abs() <= 1.0 && (room - 20.0).abs() <= 1.0, "{x} {y} {room}");
    }

    #[test]
    fn the_largest_piece_holds_the_value_and_horizontal_room_counts_at_half() {
        let mut both = rect(0.0, 0.0, 10.0, 10.0);
        both.extend(rect(100.0, 0.0, 80.0, 20.0));
        let ((x, y), room) = pole(&PathData(both), 0.5).unwrap();
        assert!((x - 140.0).abs() <= 2.0 && (y - 10.0).abs() <= 1.0, "in the larger piece's middle: {x} {y}");
        assert!((room - 10.0).abs() <= 1.0, "its height bounds it, its width counted at half: {room}");
    }

    #[test]
    fn a_path_with_no_area_has_no_pole() {
        assert!(pole(&PathData(vec![PathCommand::M(0.0, 0.0), PathCommand::L(10.0, 0.0)]), 0.5).is_none());
    }
}
