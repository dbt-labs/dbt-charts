//! The reference rules a plot draws across its marks as production paints them (`BaselineFeature`,
//! `baseline.py`): the heavy rule at zero and the one at 100% on the value axis, and the pair on a linear
//! x axis, each a mark set of its own named for its layer. The cartesian frame calls it.
//!
//! A bar paints its rules after the layers' marks, numbered past them. A point or line paints them as
//! underlays, before the marks (`_insert_rule` routes them to `spec.underlays`), in the order they fire:
//! the y zero rule, the y unity rule, then the x zero and unity rules. A point layer numbers each rule
//! from 0; a line draws every rule as its layer 0.

use bind::bound::{Line, Mark, Orient, Plane, ScaleKind, Shape, Side};
use d3rs::vega_symbol::VegaSymbol;
use diagnostic::{diag, Diagnostic};
use scene::{Attrs, Node, Role};

use crate::chrome::axis_ticks::ThresholdRule;
use crate::contract::{aria_attrs, hidden_mark_group, mark_group, ItemRole, RULE_POINT_AREA};
use crate::geom::{Insets, Size};
use crate::plot::cartesian::NestedRule;
use crate::scene_path::scene_path;
use crate::plot::points::linear;
use crate::plot::tear::{self, snap};
use crate::plot::value_axis::pixel;

/// A rule's position along the axis it crosses and its stroke.
struct Rule {
    at: f64,
    color: String,
    width: f64,
    /// The rule at the measure's zero rather than at 100%.
    zero: bool,
}

/// The rules a plot draws, placed on a plot of a known size: the horizontal ones (zero, then unity,
/// on the value axis) and the vertical ones (zero, then unity, on the x axis).
pub(crate) struct Rules {
    horizontal: Vec<Rule>,
    vertical: Vec<Rule>,
    under: bool,
    first_layer: usize,
    /// Whether each rule is a layer of its own (`layer_{first + index}`) rather than all of them layer 0.
    numbered: bool,
    /// The rules of the layers on a scale of their own, nested after their marks: they stand on the floor as the base's do.
    nested: Vec<Rule>,
    /// Each rule's point mark under a shape channel, the horizontal rules' then the vertical ones', by its description
    /// (`ShapeScale::rule_hovers`); empty where the base has no such channel.
    points: Vec<Option<String>>,
}

/// The threshold style production paints a rule in: solid and opaque.
fn stroke(style: &Option<Line>) -> Result<(String, f64), Diagnostic> {
    let Some(line) = style else {
        return Err(diag::err_internal("a baseline rule fires on an axis with no threshold style"));
    };
    if line.dash.is_some() || line.opacity != 1.0 {
        return Err(diag::err_internal("a baseline rule is solid and opaque: the threshold style has no dash or opacity"));
    }
    Ok((line.color.clone(), line.width))
}

/// The mark group name of a point layer: production numbers it after the rule layers painted before
/// it, and leaves the unlayered spec's default name when none fired.
pub fn points_group(plot: &Plane) -> String {
    let labeled = plot.mark_style().points.as_ref().is_some_and(|style| style.labels.is_some());
    match fired_rules(plot) {
        0 if !labeled => "marks".to_string(),
        rules => format!("layer_{rules}_marks"),
    }
}

/// The text group of a point plot's value labels, which production numbers one past the points' own.
pub fn labels_group(plot: &Plane) -> String {
    format!("layer_{}_marks", fired_rules(plot) + 1)
}

/// The point each rule's layer carries under a shape channel, by description (`ShapeScale::rule_hovers`).
fn rule_hovers(plot: &Plane) -> Vec<Option<String>> {
    match plot.layers().first().map(|layer| &layer.mark) {
        Some(Mark::Points { shape: Shape::Channel(scale), .. }) => scale.rule_hovers.clone(),
        _ => Vec::new(),
    }
}

fn fired_rules(plot: &Plane) -> usize {
    let fired = plot.baselines();
    [fired.zero, fired.unity, fired.x_threshold, fired.x_unity].into_iter().filter(|fires| *fires).count()
}

/// The zero rule of layer `index`, which draws on a scale of its own after its marks (`ScaledLayer::zero_rule_width`): a bar
/// or an area paints from zero and a line or a dot where its values reach it, while the grid and its threshold show. A layer
/// on the base's own side relies on the base's rule and draws none.
/// `at` is where its marks end and `past_rules` the layers and rules painted before it.
pub(crate) fn layer_rule(plot: &Plane, index: usize, size: Size, at: usize, past_rules: usize) -> Result<Option<NestedRule>, Diagnostic> {
    let (style, layer) = (&plot.axis_styles().y[plot.layers()[index].y_scale], &plot.layers()[index]);
    let datums = &layer.panels[0];
    let values = datums.iter().filter(|datum| datum.defined).map(|datum| datum.y1);
    let reaches = values.clone().fold(f64::INFINITY, f64::min) <= 0.0 && 0.0 <= values.fold(f64::NEG_INFINITY, f64::max);
    let fires = matches!(layer.mark, Mark::Areas(_) | Mark::BarLayer(_)) || reaches;
    // A bar layer's rows that read as no number (dates) draw no mark and still rule zero: production's `rows` are the layer's whole query.
    if !fires || (datums.is_empty() && !matches!(layer.mark, Mark::BarLayer(_))) || style.grid.is_none() || style.threshold.is_none() || style.side == plot.axis_styles().y[0].side {
        return Ok(None);
    }
    let domain = &linear(&plot.y()[layer.y_scale], "y")?.domain;
    let edge = axis_edge(style.side, size.width, style.offset);
    Ok(Some(NestedRule { at, y: tear::down(tear::LineTear::on(plot, layer.y_scale).as_ref(), domain, 0.0, size.height), layer: past_rules + index, edge }))
}

/// An area's zero rule drawn a second time after its layers' ink: production paints a rule over the base's fills and, once a
/// layer shares the scale, appends it again after every layer (`baseline_rules` in the line layout). `at` is where the marks end.
pub(crate) fn trailing_rules(plot: &Plane, size: Size, at: usize) -> Result<Vec<NestedRule>, Diagnostic> {
    let style = &plot.axis_styles().y[0];
    let edge = axis_edge(style.side, size.width, style.offset);
    Ok(Rules::of(plot, size)?.horizontal.iter().map(|rule| NestedRule { at, y: rule.at, layer: 0, edge }).collect())
}

/// Where a rule runs out to on the axis at `side` of a plot `width` wide: the axis line, which hangs `offset` (`ticks.offset`)
/// off the plot's edge.
fn axis_edge(side: Side, width: f64, offset: f64) -> f64 {
    if side == Side::Right { width + offset + 0.5 } else { 0.5 - offset }
}

impl Rules {
    /// A plot that draws no reference rules: a heatmap's, whose axes are bands.
    pub(crate) fn none() -> Self {
        Self { horizontal: Vec::new(), vertical: Vec::new(), under: true, first_layer: 0, numbered: true, nested: Vec::new(), points: Vec::new() }
    }

    pub(crate) fn of(plot: &Plane, size: Size) -> Result<Self, Diagnostic> {
        let (styles, fired) = (plot.axis_styles(), plot.baselines());
        // A horizontal bar's measure runs along x, so its zero and unity rules stand upright
        // (`horizontal.rs`: `rule_x`).
        if plot.orient() == Orient::Horizontal {
            if fired.x_threshold || fired.x_unity {
                return Err(diag::err_internal("a horizontal bar's rules are its measure's zero and unity"));
            }
            let vertical = [(fired.zero, 0.0), (fired.unity, 1.0)]
                .into_iter()
                .filter(|(fires, _)| *fires)
                .map(|(_, datum)| {
                    let (color, width) = stroke(&styles.y[0].threshold)?;
                    let domain = &linear(&plot.y()[0], "y")?.domain;
                    Ok(Rule { at: pixel(domain, datum, 0.0, size.width), color, width, zero: datum == 0.0 })
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            return Ok(Self { horizontal: Vec::new(), vertical, under: false, first_layer: plot.layers().iter().filter(|layer| layer.mark == Mark::Bars).count() + usize::from(plot.mark_style().bars.as_ref().is_some_and(|bars| bars.sign_layers)), numbered: true, nested: Vec::new(), points: Vec::new() });
        }
        let (styles, fired) = (plot.axis_styles(), plot.baselines());
        let horizontal = [(fired.zero, 0.0), (fired.unity, 1.0)]
            .into_iter()
            .filter(|(fires, _)| *fires)
            .map(|(_, datum)| {
                let (color, width) = stroke(&styles.y[0].threshold)?;
                let domain = &linear(&plot.y()[0], "y")?.domain;
                Ok(Rule { at: tear::down(tear::LineTear::of(plot, 0).as_ref(), domain, datum, size.height), color, width, zero: datum == 0.0 })
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        let vertical = [(fired.x_threshold, 0.0), (fired.x_unity, 1.0)]
            .into_iter()
            .filter(|(fires, _)| *fires)
            .map(|(_, datum)| {
                let (color, width) = stroke(&styles.x.threshold)?;
                let domain = match &plot.x().kind {
                    ScaleKind::Padded(padded) => padded.domain_at(size.width)?,
                    _ => linear(plot.x(), "x")?.domain.clone(),
                };
                Ok(Rule { at: pixel(&domain, datum, 0.0, size.width), color, width, zero: datum == 0.0 })
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?;
        let under = plot.layers().iter().all(|layer| layer.mark != Mark::Bars);
        // A bar's rule is numbered past the layers painted: the bar layers, and the sign split of a color-split bar,
        // each rule after the one before it. A line, area or dot layer's own marks are named apart, so a rule
        // over a base with none of them stands on the first number, and the unity rule past the zero rule.
        let bar_layers = plot.layers().iter().filter(|layer| layer.mark == Mark::Bars).count();
        let signed = plot.mark_style().bars.as_ref().is_some_and(|bars| bars.sign_layers);
        let numbered = !under || plot.layers().iter().all(|layer| !matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_) | Mark::Dots(_)));
        // A layer on its own scale is painted after the rule, which production nests in the base's wrapper.
        let under_layers = plot.y().len() > plot.layer_scales_from();
        Ok(Self { horizontal, vertical, under: under || under_layers, first_layer: if under { 0 } else { bar_layers + usize::from(signed) }, numbered, nested: Vec::new(), points: rule_hovers(plot) })
    }

    /// The layer number a bar's value labels take (`vertical.rs`, `painted_layers`): past the bar layers and every
    /// rule drawn, which a bar counts even where line layers name their own marks apart.
    pub(crate) fn past_rules(&self) -> usize {
        self.first_layer + self.horizontal.len() + self.vertical.len()
    }

    /// Whether the rules paint before the marks (an underlay) rather than after them.
    pub(crate) fn under(&self) -> bool {
        self.under
    }

    /// How far the rules' ink reaches past a plot of `size`: each is a stroke the plot's full width
    /// or height, its extent grown by the stroke's full width on every side (`Bounds.expand`).
    pub(crate) fn ink(&self, size: Size) -> Insets {
        let lines = self
            .horizontal
            .iter()
            .map(|rule| ((0.0, rule.at), (size.width, rule.at), rule.width))
            .chain(self.vertical.iter().map(|rule| ((rule.at, 0.0), (rule.at, size.height), rule.width)));
        // The rule's point mark, under a shape channel, reaches its own radius past where it stands (`rule_point`).
        let reach = VegaSymbol::radius(RULE_POINT_AREA);
        let stands = self.horizontal.iter().map(|rule| (0.0, rule.at)).chain(self.vertical.iter().map(|rule| (rule.at, 0.0))).take(self.points.len());
        let points = stands.map(|(x, y)| ((x, y), (x, y), reach));
        lines.chain(points).fold(Insets::ZERO, |reach, ((x1, y1), (x2, y2), width)| Insets {
            top: reach.top.max(width - y1.min(y2)),
            right: reach.right.max(x1.max(x2) + width - size.width),
            bottom: reach.bottom.max(y1.max(y2) + width - size.height),
            left: reach.left.max(width - x1.min(x2)),
        })
    }

    /// Each horizontal rule's y and stroke width, in plot coordinates, as a facet cell's ink reads them: the rule
    /// at zero stays on the plot, the one at 100% is where its value stands (`vertical.rs`, the panel's `ink`).
    pub(crate) fn horizontal_in_cell(&self, plot_height: f64) -> impl Iterator<Item = (f64, f64)> + '_ {
        self.horizontal.iter().map(move |rule| (if rule.zero { rule.at.clamp(0.0, plot_height) } else { rule.at }, rule.width))
    }

    /// Each vertical rule's x and stroke width, in plot coordinates.
    pub(crate) fn vertical(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        self.vertical.iter().map(|rule| (rule.at, rule.width))
    }

    /// Adds the layers' own rules, each `(y, stroke, width)`, to those a floor stands on.
    pub(crate) fn with_nested(self, nested: impl IntoIterator<Item = (f64, String, f64)>) -> Self {
        Self { nested: nested.into_iter().map(|(at, color, width)| Rule { at, color, width, zero: true }).collect(), ..self }
    }

    /// The stroke of a horizontal rule standing on the plot's bottom edge, which the x axis's tick
    /// marks then take (`rule_on_edge`, `common.rs`).
    pub(crate) fn floor_color(&self, plot_height: f64) -> Option<&str> {
        self.horizontal.iter().chain(&self.nested).find(|rule| (rule.at - plot_height).abs() < 0.5).map(|rule| rule.color.as_str())
    }

    /// The vertical rule's `(position, stroke, width)` when the x tick mark snapped to `stop` stands at
    /// its value: that tick is the rule continued past the plot edge (`tick_look`, `common.rs`).
    pub(crate) fn tick_look(&self, stop: f64) -> Option<(f64, &str, f64)> {
        self.vertical.iter().find(|rule| (snap(rule.at) - stop).abs() < 1e-6).map(|rule| (rule.at, rule.color.as_str(), rule.width))
    }

    /// The horizontal rules as the y axis's tick marks read them: the stub snapped to a rule's value is that
    /// rule continued, at the rule's own row and in its stroke (`y_rules`, `line/layout.rs`).
    pub(crate) fn horizontal_thresholds(&self) -> Vec<ThresholdRule<'_>> {
        self.horizontal.iter().map(|rule| ThresholdRule { at: rule.at, tick_at: snap(rule.at), stroke: &rule.color, width: rule.width }).collect()
    }

    /// The rule mark sets in paint order, the horizontal rules spanning `floor` across the plot. Under a shape channel each
    /// rule's layer holds a second mark, a circle in the rule's ink at the rule's end: the rule is then layer `n`'s first
    /// mark set and the point its second (`rule_point`), described and grouped as a mark set.
    pub(crate) fn nodes(&self, size: Size, floor: (f64, f64)) -> Result<Vec<Node>, Diagnostic> {
        let horizontal = self.horizontal.iter().map(|rule| ((floor.0, rule.at), (floor.1, rule.at), (0.0, rule.at), rule));
        let vertical = self.vertical.iter().map(|rule| ((rule.at, 0.0), (rule.at, size.height), (rule.at, 0.0), rule));
        let mut nodes = Vec::new();
        for (index, (from, to, point, rule)) in horizontal.chain(vertical).enumerate() {
            let attrs = Attrs::new().set("stroke", rule.color.as_str()).num("stroke-width", rule.width);
            let layer = self.first_layer + if self.numbered { index } else { 0 };
            let Some(hover) = self.points.get(index) else {
                nodes.push(hidden_mark_group("rule", &format!("layer_{layer}_marks"), vec![Node::line(Role::Rule, from, to, attrs)]));
                continue;
            };
            nodes.push(hidden_mark_group("rule", &format!("layer_{layer}_layer_0_marks"), vec![Node::line(Role::Rule, from, to, attrs)]));
            let circle = scene_path(&VegaSymbol::Circle.draw(RULE_POINT_AREA));
            let described = aria_attrs(hover.as_deref(), ItemRole::Point).map_err(diag::err_internal)?;
            let point = Node::path(Role::Chrome, circle, Attrs::new().set("fill", rule.color.as_str()).num("stroke-width", rule.width).num("opacity", 1.0).extend(described)).translate(point.0, point.1);
            // An undescribed point stands bare, not as a mark set (`rule_point`).
            nodes.push(if hover.is_some() { mark_group("symbol", &format!("layer_{layer}_layer_1_marks"), vec![point]).map_err(diag::err_internal)? } else { point });
        }
        Ok(nodes)
    }
}

/// The span a horizontal rule on the floor paints across a plot `width` wide: it covers the outermost
/// stroke of every x tick mark and vertical gridline standing at `stops` (their snapped positions),
/// never shorter than the plot (`floor_rule_span`, `common.rs`). `grid` and `ticks` are those strokes'
/// widths where they draw. The caller joins it to the y axis's tick edge (`join_rule_to_edges`) and, for labels
/// above their gridline, runs it out to the gutter's outer edge (`reach_label_edges`).
pub(crate) fn floor_span(width: f64, grid: Option<f64>, ticks: Option<f64>, stops: impl IntoIterator<Item = f64>) -> (f64, f64) {
    let Some(stroke) = grid.into_iter().chain(ticks).reduce(f64::max) else {
        return (0.0, width);
    };
    stops.into_iter().fold((0.0, width), |(lo, hi), stop| (lo.min(stop - stroke / 2.0), hi.max(stop + stroke / 2.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(at: f64, width: f64) -> Rule {
        Rule { at, color: "#333".to_string(), width, zero: false }
    }

    fn rules(y: Option<Rule>, x: Option<Rule>, under: bool) -> Rules {
        Rules { horizontal: y.into_iter().collect(), vertical: x.into_iter().collect(), under, first_layer: if under { 0 } else { 2 }, numbered: true, nested: Vec::new(), points: Vec::new() }
    }

    const SIZE: Size = Size { width: 100.0, height: 50.0 };

    /// The floor span is the plot, widened only by a tick or gridline stroke that overhangs it.
    #[test]
    fn the_floor_span_covers_the_outermost_stroke_and_never_less_than_the_plot() {
        assert_eq!(floor_span(100.0, None, None, [0.5, 99.5]), (0.0, 100.0));
        assert_eq!(floor_span(100.0, Some(1.0), None, [10.5]), (0.0, 100.0));
        assert_eq!(floor_span(100.0, Some(1.0), Some(3.0), [0.5, 100.5]), (-1.0, 102.0));
        assert_eq!(floor_span(100.0, None, Some(2.0), []), (0.0, 100.0));
    }

    /// A layer's own zero rule on the plot's floor gives the x axis's tick marks its stroke, after the base's own rules.
    #[test]
    fn the_floor_rule_is_read_from_a_nested_layer_rule() {
        let none = rules(None, None, false);
        assert_eq!(none.floor_color(50.0), None);
        let nested = rules(None, None, false).with_nested([(50.0, "#c00".to_string(), 2.0), (20.0, "#0c0".to_string(), 2.0)]);
        assert_eq!(nested.floor_color(50.0), Some("#c00"));
        assert_eq!(nested.floor_color(35.0), None);
        let both = rules(Some(rule(50.0, 2.0)), None, false).with_nested([(50.0, "#c00".to_string(), 2.0)]);
        assert_eq!(both.floor_color(50.0), Some("#333"));
    }

    /// A nested rule runs out to its axis line, which stands `ticks.offset` past the plot's edge on either side.
    #[test]
    fn a_nested_rule_runs_out_past_the_axis_offset() {
        assert_eq!(axis_edge(Side::Right, 100.0, 0.0), 100.5);
        assert_eq!(axis_edge(Side::Right, 100.0, 4.0), 104.5);
        assert_eq!(axis_edge(Side::Left, 100.0, 0.0), 0.5);
        assert_eq!(axis_edge(Side::Left, 100.0, 4.0), -3.5);
    }

    /// A rule's ink is its stroke width past each edge it reaches: the horizontal rule on the bottom
    /// edge grows the bottom and both sides, an interior one only the sides.
    #[test]
    fn a_rule_s_ink_reaches_its_stroke_past_every_edge_it_touches() {
        let on_edge = rules(Some(rule(50.0, 2.0)), None, true).ink(SIZE);
        assert_eq!((on_edge.top, on_edge.right, on_edge.bottom, on_edge.left), (0.0, 2.0, 2.0, 2.0));
        let inside = rules(Some(rule(20.0, 2.0)), None, true).ink(SIZE);
        assert_eq!((inside.top, inside.right, inside.bottom, inside.left), (0.0, 2.0, 0.0, 2.0));
        let vertical = rules(None, Some(rule(30.0, 3.0)), true).ink(SIZE);
        assert_eq!((vertical.top, vertical.right, vertical.bottom, vertical.left), (3.0, 0.0, 3.0, 0.0));
    }

    /// Only a horizontal rule standing on the bottom edge gives its stroke to the x tick marks.
    #[test]
    fn only_a_rule_on_the_bottom_edge_colors_the_floor() {
        let floor = rules(Some(rule(50.0, 2.0)), None, true);
        assert_eq!(floor.floor_color(50.0), Some("#333"));
        assert_eq!(rules(Some(rule(20.0, 2.0)), None, true).floor_color(50.0), None);
        assert_eq!(rules(None, None, true).floor_color(50.0), None);
    }

    /// The tick snapped to a vertical rule's value is that rule continued: the rule's own position and
    /// stroke replace the tick's; any other tick is left to the axis.
    #[test]
    fn the_tick_at_a_vertical_rule_takes_the_rules_look() {
        let vertical = rules(None, Some(rule(30.2, 3.0)), true);
        assert_eq!(vertical.tick_look(30.5), Some((30.2, "#333", 3.0)));
        assert_eq!(vertical.tick_look(31.5), None);
        assert_eq!(rules(None, None, true).tick_look(30.5), None);
    }

    /// The y rule paints first, then the x rule, each a mark set numbered from the first layer it
    /// owns: from 0 as an underlay, past the marks' layers after them.
    #[test]
    fn the_rules_paint_the_horizontal_first_and_number_from_their_first_layer() {
        let names = |rules: Rules| -> Vec<String> { rules.nodes(SIZE, (0.0, 100.0)).unwrap().iter().map(|node| format!("{:?}", node.attrs.get("class"))).collect() };
        let under = names(rules(Some(rule(20.0, 2.0)), Some(rule(30.0, 3.0)), true));
        assert!(under[0].contains("layer_0_marks") && under[1].contains("layer_1_marks"), "{under:?}");
        let over = names(rules(Some(rule(20.0, 2.0)), Some(rule(30.0, 3.0)), false));
        assert!(over[0].contains("layer_2_marks") && over[1].contains("layer_3_marks"), "{over:?}");
    }

    /// The unity rule is a second horizontal rule after the zero rule and a second vertical one after the
    /// x zero rule: each takes the next layer, the horizontals first. A line numbers none of them.
    #[test]
    fn the_unity_rules_follow_the_zero_rules_and_a_line_numbers_none() {
        let both = |numbered: bool| Rules {
            horizontal: vec![rule(20.0, 2.0), rule(10.0, 2.0)],
            vertical: vec![rule(30.0, 3.0), rule(60.0, 3.0)],
            under: true,
            first_layer: 0,
            numbered,
            nested: Vec::new(), points: Vec::new(),
        };
        let classes = |rules: Rules| -> Vec<String> { rules.nodes(SIZE, (0.0, 100.0)).unwrap().iter().map(|node| format!("{:?}", node.attrs.get("class"))).collect() };
        for (index, class) in classes(both(true)).iter().enumerate() {
            assert!(class.contains(&format!("layer_{index}_marks")), "{class}");
        }
        assert!(classes(both(false)).iter().all(|class| class.contains("layer_0_marks")));
    }

    /// The y stub snapped to a horizontal rule's row is that rule continued; the rest keep the axis's look.
    #[test]
    fn the_y_stub_at_a_horizontal_rule_takes_the_rules_look() {
        let floor = rules(Some(rule(49.7, 2.0)), None, true);
        let stubs = crate::chrome::axis_ticks::value_stubs(("#999", 1.5), [10.5, 50.5], 0.5, -1.0, 6.0, &floor.horizontal_thresholds());
        let ends = |node: &Node| match &node.shape {
            scene::Shape::Line { x1, y1, x2, y2 } => ((*x1, *y1), (*x2, *y2), node.attrs.get("stroke").map(str::to_string)),
            other => panic!("{other:?}"),
        };
        assert_eq!(ends(&stubs[0]), ((-5.5, 10.5), (0.5, 10.5), Some("#999".to_string())));
        assert_eq!(ends(&stubs[1]), ((-5.5, 49.7), (0.5, 49.7), Some("#333".to_string())));
    }

    /// Either horizontal rule standing on the bottom edge colors the floor, and either vertical rule
    /// at a tick takes its place.
    #[test]
    fn the_unity_rule_on_an_edge_or_a_tick_is_read_as_the_zero_rule_is() {
        let floor = Rules { horizontal: vec![rule(20.0, 2.0), rule(50.0, 2.0)], vertical: vec![rule(30.2, 3.0), rule(60.2, 3.0)], under: true, first_layer: 0, numbered: true, nested: Vec::new(), points: Vec::new() };
        assert_eq!(floor.floor_color(50.0), Some("#333"));
        assert_eq!(floor.tick_look(60.5), Some((60.2, "#333", 3.0)));
    }
}
