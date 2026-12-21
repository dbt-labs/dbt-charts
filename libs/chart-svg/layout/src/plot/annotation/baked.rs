//! The engine's door into the pipeline: what bind baked ([`bind::bound::Annotation`]) as the payload
//! shape the pipeline reads ([`model::Annotation`]), and the scales of a line plot as its [`AxisMap`]s.

use bind::context::Context;
use bind::bound::{
    self, AnnotationAnchor, AnnotationConnector, AnnotationEnclose, AnnotationKind, AnnotationPlane, AnnotationScalar, AnnotationSize, AnnotationStroke, AnnotationText,
    TimeDomain, ValueDomain,
};
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::Node;
use d3rs::scale::Band;

use super::model::{
    Align, Anchor, Annotation, AreaStyle, BoxStroke, BoxStyle, CircleStyle, Connector, Curve, Edge, Enclose, Font, FontStyle, Kind, LineStyle, Plane, Position,
    RectStyle, RuleStyle, Scalar, Stroke, Style, TextStyle, Trend, YAxis,
};
use super::text::measure;
use super::axis_map::Site;
use super::{bounds, margin_overrun, text_x2, AnnotationCtx, AxisMap, DataMark, Orientation, PlotRect, Reach, Reserved};
use crate::geom::{Insets, EdgePad, Size};

/// What a line plot's annotations read of it: the scales the marks draw with, at the plot's size.
pub struct Maps<'a> {
    pub x: XMap<'a>,
    /// The pixels the x range keeps off each plot edge.
    pub pad: EdgePad,
    pub y: YMap<'a>,
    /// The y domain of each `layers:` entry that pins its own axis, indexed by layer; empty when no layer does.
    pub layers: Vec<&'a ValueDomain>,
    /// The tear the y axis states, which squeezes its range.
    pub tear: Option<crate::plot::tear::LineTear>,
    /// The area of each point the line draws, px squared; `None` when it draws none.
    pub point: Option<f64>,
    pub size: Size,
    pub chart_id: &'a str,
    /// The facet panel drawing, which numbers its clip so no two panels share an id (`panel_ordinal`).
    pub panel: usize,
    /// `panel` as the key a computed annotation names its panel by.
    pub panel_key: String,
    pub canvas: &'a str,
    /// The namespace the plot's ids are minted in (`knockout::placed_scope`).
    pub scope: &'a str,
    pub book: &'a FontBook,
    /// The room past the plot an endpoint rail reserves for annotation text; `None` on a chart that grows its margin.
    pub reserved: Option<Reserved>,
    /// The chart's own ink past each plot edge, which text there clears.
    pub reach: Reach,
}

/// What a plot's y axis is to its annotations: a value domain, or a text axis' categories and the pixel each sits at.
pub enum YMap<'a> {
    Value(&'a ValueDomain),
    Points { domain: &'a [String], positions: Vec<f64> },
}

/// What a plot's x axis is to its annotations.
pub enum XMap<'a> {
    /// A date axis: the time domain and the first and last day it spans; `grained` whether a band's end reads the data's bucket
    /// (a line's timeUnit does, a scatter's plain dates do not).
    Time { time: &'a TimeDomain, extent: (f64, f64), grained: bool },
    /// A number axis, from the number at one end of the plot to the number at the other.
    Linear { extent: (f64, f64), scale: bound::ValueScale },
    /// A text axis: each category and the pixel it sits at, and the day each calendar bucket starts on.
    Points { domain: &'a [String], positions: Vec<f64>, days: Option<Vec<f64>> },
    /// A bar's category axis: each category's band, running across the plot, or down it when `horizontal`; `days` the day each
    /// band's date text names, when every one is a date (a date anchor lands between their centers).
    Bands { domain: &'a [String], geometry: Band, horizontal: bool, days: Option<Vec<f64>> },
}

fn named<T: Copy>(what: &str, name: &str, table: &[(&str, T)]) -> Result<T, Diagnostic> {
    table
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, value)| *value)
        .ok_or_else(|| diag::err_internal(format!("a baked annotation {what} `{name}`")))
}

fn scalar(scalar: &AnnotationScalar) -> Result<Scalar, Diagnostic> {
    match scalar {
        AnnotationScalar::Number(n) => Ok(Scalar::Number(*n)),
        AnnotationScalar::Date(text) => Ok(Scalar::Date(text.clone())),
        AnnotationScalar::Text(text) => Err(diag::err_internal(format!("a baked anchor is the text {text:?}, which only a mark prints"))),
    }
}

fn anchor(anchor: &AnnotationAnchor) -> Result<Anchor, Diagnostic> {
    Ok(match anchor {
        AnnotationAnchor::Value { value } => Anchor::Value { value: scalar(value)? },
        AnnotationAnchor::Category { value } => Anchor::Category { value: value.clone() },
        AnnotationAnchor::Range { from, to } => Anchor::Range { from: from.as_ref().map(scalar).transpose()?, to: to.as_ref().map(scalar).transpose()? },
    })
}

fn stroke(stroke: &AnnotationStroke) -> Stroke {
    Stroke { color: stroke.color.clone(), width: stroke.width, dasharray: stroke.dasharray.clone() }
}

fn text_style(text: &AnnotationText, maps: &Maps) -> Result<TextStyle, Diagnostic> {
    let (font, frame, position) = (&text.font, &text.frame, &text.position);
    let mut style = TextStyle {
        font: Font {
            family: font.family.clone(),
            features: font.features.clone(),
            size: font.size,
            weight: font.weight,
            style: named("font style", font.style, &[("normal", FontStyle::Normal), ("italic", FontStyle::Italic)])?,
            line_height: font.line_height,
            color: font.color.clone(),
        },
        halo: text.halo,
        halo_opacity: text.halo_opacity,
        halo_over_marks: text.halo_over_marks,
        frame: BoxStyle {
            visible: frame.visible,
            fill: frame.fill.clone(),
            opacity: frame.opacity,
            padding: frame.padding,
            radius: frame.radius,
            stroke: frame.stroke.as_ref().map(|s| BoxStroke { color: s.color.clone(), width: s.width }),
        },
        position: Position {
            edge: named("text edge", position.edge, &[("top", Edge::Top), ("bottom", Edge::Bottom), ("left", Edge::Left), ("right", Edge::Right)])?,
            align: named("text align", position.align, &[("start", Align::Start), ("center", Align::Center), ("end", Align::End)])?,
            overlay: position.overlay,
            auto_edge: position.auto_edge,
            auto_align: position.auto_align,
        },
        dx: text.dx,
        dy: text.dy,
        max_width: None,
        max_share: text.max_share,
    };
    // An `auto` wrap is about 28 characters of the text's own font, kept inside the plot by placement.
    style.max_width = match text.max_width {
        None => None,
        Some(AnnotationSize::Px(px)) => Some(px),
        Some(AnnotationSize::Auto) => Some(measure(maps.book, &"n".repeat(AUTO_WRAP_CHARS), &style)?.w),
    };
    Ok(style)
}

const AUTO_WRAP_CHARS: usize = 28;
/// An `auto` circle clears the annotated point by this gap, and is at least `MIN_AUTO_RADIUS`.
const TEXT_GAP: f64 = 4.0;
const MIN_AUTO_RADIUS: f64 = 6.0;

/// A baked annotation as the pipeline reads it.
fn annotation(ann: &bound::Annotation, maps: &Maps) -> Result<Annotation, Diagnostic> {
    Ok(Annotation {
        index: ann.index,
        kind: match ann.kind {
            AnnotationKind::Rule => Kind::Rule,
            AnnotationKind::Band => Kind::Band,
            AnnotationKind::Note => Kind::Note,
            AnnotationKind::Trend => Kind::Trend,
        },
        plane: match ann.plane {
            AnnotationPlane::Background => Plane::Background,
            AnnotationPlane::Foreground => Plane::Foreground,
        },
        panel: ann.panel.map(|panel| panel.to_string()),
        series: None,
        y_axis: ann.layer.map_or(YAxis::Base, YAxis::Layer),
        x: ann.x.as_ref().map(anchor).transpose()?,
        y: ann.y.as_ref().map(anchor).transpose()?,
        text: ann.text.clone(),
        connector: match ann.connector {
            AnnotationConnector::None => Connector::None,
            AnnotationConnector::Line => Connector::Line,
            AnnotationConnector::Arrow => Connector::Arrow,
        },
        enclose: ann.enclose.map(|enclose| match enclose {
            AnnotationEnclose::Circle => Enclose::Circle,
            AnnotationEnclose::Rect => Enclose::Rect,
        }),
        trend: ann
            .trend
            .as_ref()
            .map(|trend| {
                Ok::<_, Diagnostic>(Trend {
                    line: trend.line.iter().map(|(x, y)| Ok((scalar(x)?, *y))).collect::<Result<_, Diagnostic>>()?,
                    interval: trend.interval.as_ref().map(|band| band.iter().map(|(x, low, high)| Ok((scalar(x)?, *low, *high))).collect::<Result<_, Diagnostic>>()).transpose()?,
                })
            })
            .transpose()?,
        style: Style {
            rule: ann.style.rule.as_ref().map(|rule| RuleStyle {
                opacity: rule.opacity,
                stroke: stroke(&rule.stroke),
                ladder: rule.ladder.clone(),
                avoid: rule.avoid.clone(),
            }),
            rect: ann.style.rect.as_ref().map(|rect| RectStyle { opacity: rect.opacity, fill: rect.fill.clone(), stroke: rect.stroke.as_ref().map(stroke), padding: rect.padding, halftone: rect.halftone }),
            line: ann
                .style
                .line
                .as_ref()
                .map(|line| {
                    Ok::<_, Diagnostic>(LineStyle { opacity: line.opacity, curve: named("curve", line.curve, &[("linear", Curve::Linear), ("natural", Curve::Natural)])?, stroke: stroke(&line.stroke), length: line.length })
                })
                .transpose()?,
            area: ann.style.area.as_ref().map(|area| AreaStyle { opacity: area.opacity, fill: area.fill.clone() }),
            circle: ann.style.circle.as_ref().map(|circle| {
                // `point_radius`: the outer radius of the points the chart draws, 0 when it draws none.
                let dot = maps.point.filter(|size| *size > 0.0).map_or(0.0, |size| size.sqrt() / 2.0);
                let radius = match circle.radius {
                    AnnotationSize::Px(px) => px,
                    AnnotationSize::Auto => (dot + TEXT_GAP).max(MIN_AUTO_RADIUS),
                };
                CircleStyle { opacity: circle.opacity, radius, point_radius: dot, stroke: stroke(&circle.stroke) }
            }),
            text: text_style(&ann.style.text, maps)?,
        },
        tip: ann.tip.as_ref().map(|(x, y)| Ok::<_, Diagnostic>([x.as_ref().map(anchor).transpose()?, y.as_ref().map(anchor).transpose()?])).transpose()?,
        numbered: ann.numbered.clone(),
    })
}

fn annotations(maps: &Maps, baked: &[bound::Annotation]) -> Result<Vec<Annotation>, Diagnostic> {
    baked.iter().map(|ann| annotation(ann, maps)).collect()
}

/// The plot's x axis as the annotations read it: widened by the plot's padding to the whole plot, so an open bound or a rule
/// reaches the plot edge.
fn x_axis(maps: &Maps) -> AxisMap {
    let (w, h) = (maps.size.width, maps.size.height);
    let widened = |(lo, hi): (f64, f64)| {
        let per_px = (hi - lo) / (w - (maps.pad.left + maps.pad.right)).max(f64::MIN_POSITIVE);
        (lo - maps.pad.left * per_px, hi + maps.pad.right * per_px)
    };
    match &maps.x {
        XMap::Time { time, extent, grained } => {
            // A data value's written day: a band's `to` on the data's weekday stops before its week.
            let first_mark = time.buckets.first().map(|bucket| d3rs::calendar::days_from_civil(bucket.date.0, bucket.date.1, bucket.date.2) as f64);
            AxisMap::Time { extent: widened(*extent), range: (0.0, w), grain: time.unit.filter(|_| *grained && time.grain_drop.is_none()).zip(first_mark) }
        }
        XMap::Linear { extent, scale } => match scale {
            bound::ValueScale::Linear => AxisMap::Linear { domain: widened(*extent), range: (0.0, w) },
            bound::ValueScale::Log { .. } => AxisMap::Log { domain: *extent, range: (0.0, w) },
            scale => AxisMap::Bent { transform: scale.transform(), domain: *extent, range: (0.0, w) },
        },
        XMap::Points { domain, positions, days } => AxisMap::Point { domain: domain.to_vec(), positions: positions.clone(), days: days.clone(), range: (0.0, w) },
        XMap::Bands { domain, geometry, horizontal, days } => AxisMap::Band { domain: domain.to_vec(), geometry: *geometry, days: days.clone(), range: (0.0, if *horizontal { h } else { w }) },
    }
}

/// The pixel a series prefers its name at inside the plot (`key.direct.overlay_x`); `None` where the anchor names no slot.
pub fn overlay_x_at(maps: &Maps, x: &AnnotationAnchor) -> Result<Option<f64>, Diagnostic> {
    x_axis(maps).at(&anchor(x)?, &Site { chart_id: maps.chart_id, index: 0 })
}

/// The pipeline's context at the plot's size: the x axis widened by its padding to the whole plot, so an
/// open bound or a rule reaches the plot edge, and the y axis on the scale it draws with.
fn annotation_ctx<'a>(maps: &'a Maps, annotations: &'a [Annotation], occupied: Vec<DataMark>) -> AnnotationCtx<'a> {
    let (w, h) = (maps.size.width, maps.size.height);
    // The inset range, as a widened extent over the whole plot: an open bound or a rule reaches the plot edge.
    let x = x_axis(maps);
    let horizontal = matches!(maps.x, XMap::Bands { horizontal: true, .. });
    let (y, paper) = match &maps.y {
        YMap::Value(value) => {
            let (start, stop) = crate::plot::value_axis::direction(value);
            let (domain, range) = ((start, stop), if horizontal { (0.0, w) } else { (crate::plot::tear::down(maps.tear.as_ref(), value, start, h), crate::plot::tear::down(maps.tear.as_ref(), value, stop, h)) });
            let axis = match value.scale {
                bound::ValueScale::Linear => AxisMap::Linear { domain, range },
                bound::ValueScale::Log { .. } => AxisMap::Log { domain, range },
                scale => AxisMap::Bent { transform: scale.transform(), domain, range },
            };
            (axis, maps.tear.as_ref().and_then(|tear| tear.paper(value, maps.size)).map(|paper| paper.for_annotation()))
        }
        YMap::Points { domain, positions } => (AxisMap::Point { domain: domain.to_vec(), positions: positions.clone(), days: None, range: (h, 0.0) }, None),
    };
    AnnotationCtx {
        annotations,
        chart_id: maps.chart_id,
        panel: Some(maps.panel_key.as_str()),
        plot: PlotRect { x: 0.0, y: 0.0, w, h },
        reach: maps.reach,
        x,
        layer_y: maps
            .layers
            .iter()
            .map(|layer| {
                let (start, stop) = crate::plot::value_axis::direction(layer);
                let range = if horizontal { (0.0, w) } else { (h, 0.0) };
                match layer.scale {
                    bound::ValueScale::Linear => AxisMap::Linear { domain: (start, stop), range },
                    bound::ValueScale::Log { .. } => AxisMap::Log { domain: (start, stop), range },
                    scale => AxisMap::Bent { transform: scale.transform(), domain: (start, stop), range },
                }
            })
            .collect(),
        y,
        orientation: if horizontal { Orientation::Horizontal } else { Orientation::Vertical },
        fonts: maps.book,
        canvas: maps.canvas,
        clip_id: format!("{}-ann{}", maps.scope, maps.panel),
        occupied,
        inked: Vec::new(),
        tear: paper,
    }
}

/// How far the annotation text reaches past each edge of the plot, which a fit-shape chart grows its margin by, and how far above the
/// plot it pushes a top legend (`text_y1`, as a positive reach).
pub fn overhang(context: &Context, maps: &Maps, baked: &[bound::Annotation]) -> Result<(Insets, f64), Diagnostic> {
    let anns = annotations(maps, baked)?;
    let ctx = annotation_ctx(maps, &anns, Vec::new());
    Ok((overhang_of(context, maps, &ctx), -super::text_y1(context, &ctx)))
}

fn overhang_of(context: &Context, maps: &Maps, ctx: &AnnotationCtx) -> Insets {
    // The top margin is whole pixels (`top_margin`'s `ceil`).
    bounds(context, ctx).map_or(Insets::ZERO, |ink| {
        let past = Reach::past(&ink, maps.size.width, maps.size.height).insets();
        Insets { top: past.top.ceil(), ..past }
    })
}

/// The background plane: the clip and the tints, behind the line. A chart with a rail reserves its own
/// room past the plot for text, and refuses what overruns it; any other chart grew its margin
/// to hold the text ([`overhang`]). `occupied` is what the text moves off, as the foreground plane reads it, so both
/// planes seat the text alike; `inked` is the chart's ink, outlines included, that a halftone keeps clear of.
pub fn background(context: &Context, maps: &Maps, baked: &[bound::Annotation], occupied: Vec<DataMark>, inked: Vec<DataMark>) -> Result<Vec<Node>, Diagnostic> {
    let anns = annotations(maps, baked)?;
    let ctx = AnnotationCtx { inked, ..annotation_ctx(maps, &anns, occupied) };
    if let Some(reserved) = maps.reserved {
        if let Some(index) = margin_overrun(context, &ctx, reserved)? {
            return Err(diag::err_annotation_margin_unsupported(maps.chart_id, index));
        }
    }
    super::nodes(context, &ctx, Plane::Background)
}

/// The foreground plane, painted over the axes; `occupied` is the ink the chart drew in the plot.
pub fn foreground(context: &Context, maps: &Maps, baked: &[bound::Annotation], occupied: Vec<DataMark>) -> Result<Vec<Node>, Diagnostic> {
    let anns = annotations(maps, baked)?;
    let ctx = annotation_ctx(maps, &anns, occupied);
    super::nodes(context, &ctx, Plane::Foreground)
}

/// What the annotations draw in the plot that a series name keeps off.
pub fn name_obstacles(context: &Context, maps: &Maps, baked: &[bound::Annotation]) -> Result<Vec<crate::plot::placement::Obstacle>, Diagnostic> {
    let anns = annotations(maps, baked)?;
    super::name_obstacles(context, &annotation_ctx(maps, &anns, Vec::new()))
}

/// A bar plot's annotation scales on a plot of `size`; none when the plot has no annotation.
fn bar_maps<'a>(plot: &'a bound::Plane, panel: usize, size: Size, reach: Reach, (book, chart_id, canvas, scope): (&'a FontBook, &'a str, &'a str, &'a str)) -> Result<Option<Maps<'a>>, Diagnostic> {
    let context = plot.context();
    if plot.annotations(panel).is_empty() {
        return Ok(None);
    }
    let horizontal = plot.orient() == bound::Orient::Horizontal;
    let x = match &plot.x_scale(panel).kind {
        bound::ScaleKind::Band(domain) => {
            let (geometry, _) = crate::plot::bars::band_of(plot, panel, if horizontal { size.height } else { size.width })?;
            // A date anchor reads these; a category anchor never does.
            let days = domain
                .keys()
                .iter()
                .map(|key| match key {
                    bound::Key::Text(text) => Some(text.clone()),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
                .and_then(|texts| ::bind::time_axis::Dates::read(context, &texts).day.into_iter().collect());
            XMap::Bands { domain: domain.text(), geometry, horizontal, days }
        }
        // A number x's padded domain already carries the bars' padding, as a scatter's does; an `x` anchor has widened it (see `bar/continuous.rs`, `widen_numbers` over the x extent, and `annotation_ctx`'s `AxisMap`).
        bound::ScaleKind::Padded(padded) => XMap::Linear { extent: crate::plot::value_axis::direction(&padded.domain_at(context, size.width)?), scale: bound::ValueScale::Linear },
        _ => return Err(diag::err_internal("a bar's annotations need its x scale to be a band or a number scale")),
    };
    let y = &crate::plot::points::linear(&plot.y()[if plot.panels_own_scales() { panel } else { 0 }], "y")?.domain;
    // Once a layer pins its own axis every layer reads its own scale; the base's answers for the annotations on the base axis.
    let own_axes = (1..plot.layers().len()).any(|at| matches!(plot.layer_scale(at, panel), Some(bound::LayerScale::Own { .. })));
    let layers = if own_axes {
        (1..plot.layers().len())
            .map(|at| match plot.layer_scale(at, panel) {
                Some(bound::LayerScale::Own { scale, .. }) => Ok(&crate::plot::points::linear(scale, "y")?.domain),
                _ => Ok(y),
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?
    } else {
        Vec::new()
    };
    Ok(Some(Maps { x, pad: EdgePad::default(), y: YMap::Value(y), layers, tear: None, point: None, size, chart_id, panel, panel_key: panel.to_string(), canvas, scope, book, reserved: plot.naming().rail.is_some().then_some(Reserved { top: false, right: !horizontal }), reach }))
}

/// How far a bar or scatter plot's annotation text reaches past each edge of a plot of `size`: the room its margin
/// grows by, the right edge of the text, which a side legend stands beyond (`text_x2`), and how far above the plot the text
/// pushes a top legend (`text_y1`, as a positive reach).
pub fn text_reach(plot: &bound::Plane, panel: usize, size: Size, reach: Reach, (book, chart_id, canvas): (&FontBook, &str, &str)) -> Result<(Insets, f64, f64), Diagnostic> {
    let context = plot.context();
    // The reach reads no id, so the chart's own scope stands in for the placement's.
    let scope = crate::knockout::safe_scope(chart_id);
    let chart = (book, chart_id, canvas, scope.as_str());
    let maps = if plot.mark_style().bars.is_some() { bar_maps(plot, panel, size, reach, chart)? } else { point_maps(plot, panel, size, reach, chart)? };
    let Some(maps) = maps else { return Ok((Insets::ZERO, 0.0, 0.0)) };
    let anns = annotations(&maps, plot.annotations(panel))?;
    let ctx = annotation_ctx(&maps, &anns, Vec::new());
    Ok((overhang_of(context, &maps, &ctx), text_x2(context, &ctx), -super::text_y1(context, &ctx)))
}

/// A bar plot's annotations laid over its `painted` marks: the background plane after the knockout undercoat and ahead
/// of the bars, the foreground plane over the axes.
pub fn over_bars(plot: &bound::Plane, panel: usize, size: Size, reach: Reach, chart: (&FontBook, &str, &str, &str), painted: &mut crate::plot::cartesian::Painted) -> Result<(), Diagnostic> {
    let context = plot.context();
    let Some(maps) = bar_maps(plot, panel, size, reach, chart)? else { return Ok(()) };
    let under = painted.marks.iter().take_while(|node| crate::knockout::is_undercoat(node)).count();
    let labels = DataMark::labels_in(&painted.labels, (0.0, 0.0));
    let occupied = [DataMark::plot_marks(&painted.marks[under..]), labels.clone()].concat();
    let inked = [DataMark::outlined(&painted.marks[under..]), labels].concat();
    let planes = background(context, &maps, plot.annotations(panel), occupied, inked)?;
    let added = planes.len();
    painted.marks.splice(under..under, planes);
    // What was placed among the marks keeps its place among them.
    if painted.rules_at >= under {
        painted.rules_at += added;
    }
    painted.nested_rules.iter_mut().filter(|nested| nested.at >= under).for_each(|nested| nested.at += added);
    // The value labels are ink the text clears, in the plot's own frame.
    let mut occupied = DataMark::plot_marks(&painted.marks);
    occupied.extend(DataMark::labels_in(&painted.labels, (0.0, 0.0)));
    painted.foreground.extend(foreground(context, &maps, plot.annotations(panel), occupied)?);
    Ok(())
}

/// A scatter plot's annotation scales on a plot of `size`; none when the plot has no annotation. The linear x domain
/// carries the points' padding already, so the map insets none.
fn point_maps<'a>(plot: &'a bound::Plane, panel: usize, size: Size, reach: Reach, (book, chart_id, canvas, scope): (&'a FontBook, &'a str, &'a str, &'a str)) -> Result<Option<Maps<'a>>, Diagnostic> {
    let context = plot.context();
    if plot.annotations(panel).is_empty() {
        return Ok(None);
    }
    let (x, pad) = match &plot.x().kind {
        // A time x keeps the points' own pad off each edge, which the annotations' axis widens back over.
        bound::ScaleKind::Time(time) => (XMap::Time { time, extent: crate::plot::time_axis::day_extent(time, false), grained: false }, crate::plot::points::edge_pad(plot)?),
        bound::ScaleKind::Point { domain, padding, as_band, round, inset, .. } => {
            let geometry = crate::plot::band_axis::BandGeometry::point(*padding, *as_band, *round, *inset);
            let positions = (0..domain.keys().len()).map(|slot| geometry.center(domain.keys().len(), slot, size.width)).collect();
            (XMap::Points { domain: domain.text(), positions, days: None }, 0.0)
        }
        kind => {
            let x_domain = match kind {
                bound::ScaleKind::Padded(padded) => padded.domain_at(context, size.width)?,
                _ => crate::plot::points::linear(plot.x(), "x")?.domain.clone(),
            };
            (XMap::Linear { extent: crate::plot::value_axis::direction(&x_domain), scale: x_domain.scale }, 0.0)
        }
    };
    let y_scale = &plot.y()[if plot.panels_own_scales() { panel } else { 0 }];
    let y = match &y_scale.kind {
        bound::ScaleKind::Point { domain, padding, as_band, round, inset, .. } => {
            let geometry = crate::plot::band_axis::BandGeometry::point(*padding, *as_band, *round, *inset);
            YMap::Points { domain: domain.text(), positions: (0..domain.keys().len()).map(|slot| geometry.center(domain.keys().len(), slot, size.height)).collect() }
        }
        _ => YMap::Value(&crate::plot::points::linear(y_scale, "y")?.domain),
    };
    Ok(Some(Maps { x, pad: pad.into(), y, layers: Vec::new(), tear: None, point: Some(crate::plot::points::annotated_area(plot)?), size, chart_id, panel, panel_key: panel.to_string(), canvas, scope, book, reserved: None, reach }))
}

/// A scatter plot's annotations laid over its `painted` points: the background plane ahead of the baseline rules and the
/// points, the foreground plane over the axes.
pub fn over_points(plot: &bound::Plane, panel: usize, size: Size, reach: Reach, chart: (&FontBook, &str, &str, &str), painted: &mut crate::plot::cartesian::Painted) -> Result<(), Diagnostic> {
    let context = plot.context();
    let Some(maps) = point_maps(plot, panel, size, reach, chart)? else { return Ok(()) };
    let planes = background(context, &maps, plot.annotations(panel), DataMark::plot_marks(&painted.marks), DataMark::outlined(&painted.marks))?;
    painted.rules_at += planes.len();
    painted.nested_rules.iter_mut().for_each(|nested| nested.at += planes.len());
    painted.marks.splice(0..0, planes);
    painted.foreground.extend(foreground(context, &maps, plot.annotations(panel), DataMark::plot_marks(&painted.marks))?);
    Ok(())
}
