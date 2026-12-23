//! Shared plot edges: the charts stacked in one column draw their plots between one left and one right edge, and the
//! charts side by side in one row between one top and one bottom, so wider y-axis labels or a taller legend do not
//! leave the neighbors' plots drifting. Each chart's natural plot gives a span along the board's axis; the group shares
//! the innermost start and end, and every member's plot shrinks to them. A chart that would lose more than the axis's
//! share of its plot is never squeezed: the group's outlier leaves it and keeps its own edges, and the rest align
//! without it.

use bind::bound::{Orient, PaddedAxis, Plane, Scale, ScaleKind, Side};
use diagnostic::Diagnostic;

use crate::board::assemble::{Facts, LaidBoard, LaidItem, Placed};
use crate::board::tree::Kind;
use crate::family::{Reach, Ring};
use crate::geom::Rect;

/// The most of a plot's width a column's edges may take before the group drops its outlier. A y-axis label a digit or
/// two wider than its neighbors' costs a typical plot a few percent; a label of a different order of magnitude, a right
/// axis, or a card of another width costs far more. Past a seventh of the plot the shrink reads as a smaller chart
/// rather than an aligned one, so the outlier keeps its edges instead.
pub const MAX_WIDTH_SHRINK: f64 = 0.15;

/// The most of a plot's height a row's top and bottom may take. A plot is far shorter than it is wide, so the same
/// pixels are a larger share: a top legend's row or a second line of x labels costs a typical 160 to 200 px plot 15 to
/// 20%. Past a quarter (labels tilted on end, a tall legend) the plot reads as squashed, and the outlier keeps its edges.
pub const MAX_HEIGHT_SHRINK: f64 = 0.25;

/// Edges closer than this already line up: no chart is laid out again for them.
const ALIGNED: f64 = 0.5;

/// How a plot reads: plots share edges only with plots that read alike along the board's axis, so an aligned edge always
/// lines up a comparable axis. A horizontal bar beside a vertical one, a band of categories above a time line, a
/// waterfall's numbers above a Gantt's dates, or labels on the other side share no scale with their neighbors to line up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub orient: Orient,
    /// The scale that runs across the card: a vertical plot's x, a horizontal bar's values.
    pub across: Option<Scaled>,
    /// The scale that runs down the card: a vertical plot's values, a horizontal bar's categories.
    pub down: Option<Scaled>,
    pub x_side: Side,
    pub y_side: Option<Side>,
}

impl Reading {
    pub fn of(plane: &Plane) -> Self {
        let (across, down) = match plane.orient() {
            Orient::Vertical => (Some(plane.x()), plane.y().first()),
            Orient::Horizontal => (plane.y().first(), Some(plane.x())),
        };
        let scaled = |scale: Option<&Scale>| scale.map(|scale| Scaled::of(&scale.kind));
        Reading {
            orient: plane.orient(),
            across: scaled(across),
            down: scaled(down),
            x_side: plane.axis_styles().x.side,
            y_side: plane.axis_styles().y.first().map(|axis| axis.side),
        }
    }

    /// Whether two plots in a column lie the same way, with their y labels on one side, over comparable scales across the card.
    pub fn reads_alike_across(&self, other: &Reading) -> bool {
        self.orient == other.orient && self.y_side == other.y_side && Scaled::both_comparable(self.across, other.across)
    }

    /// Whether two plots in a row lie the same way, with their x labels on one side, over comparable scales down the card.
    pub fn reads_alike_down(&self, other: &Reading) -> bool {
        self.orient == other.orient && self.x_side == other.x_side && Scaled::both_comparable(self.down, other.down)
    }
}

/// The kind of scale an axis places its marks on; a number scale with the bounds its axis draws (niced, pinned or authored).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scaled {
    Categories,
    Numbers { lo: f64, hi: f64 },
    Time,
}

impl Scaled {
    fn of(kind: &ScaleKind) -> Self {
        match kind {
            ScaleKind::Band(_) | ScaleKind::Point { .. } | ScaleKind::Plateau { .. } => Scaled::Categories,
            ScaleKind::Linear(axis) | ScaleKind::Padded(PaddedAxis { axis, .. }) => Scaled::Numbers { lo: axis.domain.bounds.extent.lo(), hi: axis.domain.bounds.extent.hi() },
            ScaleKind::NoNumbers => Scaled::Numbers { lo: f64::NAN, hi: f64::NAN },
            ScaleKind::Time(_) => Scaled::Time,
        }
    }

    /// Two plots' scales along one axis compare when both are comparable, or neither plot has one.
    fn both_comparable(a: Option<Scaled>, b: Option<Scaled>) -> bool {
        match (a, b) {
            (Some(a), Some(b)) => a.comparable(b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }

    /// Number scales are comparable where their domains overlap: a bridge of revenue from zero and a run of day numbers
    /// in the tens of thousands share no range to line up.
    fn comparable(self, other: Scaled) -> bool {
        match (self, other) {
            (Scaled::Numbers { lo, hi }, Scaled::Numbers { lo: other_lo, hi: other_hi }) => lo <= other_hi && other_lo <= hi,
            (a, b) => std::mem::discriminant(&a) == std::mem::discriminant(&b),
        }
    }
}

/// A plot's extent along one axis of the board: its start and end edges.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub start: f64,
    pub end: f64,
}

impl Span {
    fn length(self) -> f64 {
        self.end - self.start
    }

    /// The share of this span that drawing it within `shared` takes away.
    fn shrink(self, shared: Span) -> f64 {
        ((shared.start - self.start).max(0.0) + (self.end - shared.end).max(0.0)) / self.length()
    }
}

/// Gives each chart of every `rows` layout in `board` the left and right edges its column's plots share, and of every
/// `cols` row the top and bottom its row's share ([`crate::board::assemble::Placed::align`]), nested layouts included.
/// Plots align only with plots that read alike along the axis, and a nested board (a text block, a layout of its own)
/// ends the run: the charts past it start a new one.
pub fn align_plots(board: &mut LaidBoard, facts: &mut impl Facts) -> Result<(), Diagnostic> {
    let axis = match board.kind {
        Kind::Rows if board.align_plots => Some(Axis::X),
        Kind::Cols if board.align_plots => Some(Axis::Y),
        _ => None,
    };
    if let Some(axis) = axis.filter(|_| board.items.iter().filter(|item| matches!(item, LaidItem::Chart(_))).count() >= 2) {
        let (mut run, mut plots) = (0, Vec::with_capacity(board.items.len()));
        for item in &board.items {
            let LaidItem::Chart(placed) = item else {
                run += 1;
                plots.push(None);
                continue;
            };
            let plot = facts.alignable_plot(placed)?;
            plots.push(plot.map(|(plot, reading)| ((run, reading), axis.span(plot, (placed.x, placed.y)))));
        }
        let (alike, max_shrink): (fn(&Reading, &Reading) -> bool, f64) = match axis {
            Axis::X => (Reading::reads_alike_across, MAX_WIDTH_SHRINK),
            Axis::Y => (Reading::reads_alike_down, MAX_HEIGHT_SHRINK),
        };
        // Each plot joins the first group of its run whose first plot reads alike, else starts its own. Reading alike is
        // not transitive (overlapping ranges), so a group is judged by its first plot alone.
        let mut groups: Vec<(usize, Reading)> = Vec::new();
        let grouped: Vec<Option<(usize, Span)>> = plots
            .iter()
            .map(|plot| {
                plot.map(|((run, reading), span)| {
                    let group = groups.iter().position(|(of, first)| *of == run && alike(first, &reading)).unwrap_or_else(|| {
                        groups.push((run, reading));
                        groups.len() - 1
                    });
                    (group, span)
                })
            })
            .collect();
        let mut shared = vec![None; plots.len()];
        for group in 0..groups.len() {
            let members: Vec<Option<Span>> = grouped.iter().map(|plot| plot.filter(|(of, _)| *of == group).map(|(_, span)| span)).collect();
            for (slot, span) in shared.iter_mut().zip(shared_spans(&members, max_shrink)) {
                *slot = slot.or(span);
            }
        }
        for (item, span) in board.items.iter_mut().zip(shared) {
            if let (LaidItem::Chart(placed), Some(span)) = (item, span) {
                match axis {
                    Axis::X => placed.align.x = Some(Span { start: span.start - placed.x, end: span.end - placed.x }),
                    Axis::Y => placed.align.y = Some(Span { start: span.start - placed.y, end: span.end - placed.y }),
                }
            }
        }
    }
    match board.kind {
        Kind::Cols => share_rings(board, Axis::Y, facts)?,
        Kind::Rows => share_rings(board, Axis::X, facts)?,
        Kind::Grid { .. } | Kind::Tabs { .. } => {}
    }
    for item in &mut board.items {
        if let LaidItem::Board(nested) = item {
            align_plots(&mut nested.layout, facts)?;
        }
    }
    Ok(())
}

/// Gives every wheel of a `cols` row, or of one width in a `rows` stack, the radius of its smallest, so they read at one
/// size, and one center line across `axis`: the least of their centers (a row's highest), moved as little as lets every
/// wheel reach it, and only where one line is within every wheel's reach. A column's wheel sits mid-card unless a label
/// or table pushes it, so a column's line is the middle or the pushed wheel. No `align_plots` setting turns it off.
fn share_rings(board: &mut LaidBoard, axis: Axis, facts: &mut impl Facts) -> Result<(), Diagnostic> {
    let mut groups: Vec<Vec<&mut Placed>> = Vec::new();
    for item in &mut board.items {
        let LaidItem::Chart(placed) = item else { continue };
        match groups.iter_mut().find(|group| matches!(axis, Axis::Y) || (group[0].width - placed.width).abs() < ALIGNED) {
            Some(group) => group.push(placed),
            None => groups.push(vec![placed]),
        }
    }
    for group in &mut groups {
        share_among(group, axis, facts)?;
    }
    Ok(())
}

fn share_among(charts: &mut [&mut Placed], axis: Axis, facts: &mut impl Facts) -> Result<(), Diagnostic> {
    if charts.len() < 2 {
        return Ok(());
    }
    let rings = wheels(charts, facts)?;
    if rings.iter().flatten().count() < 2 {
        return Ok(());
    }
    let least = rings.iter().flatten().map(|ring| ring.r).fold(f64::INFINITY, f64::min);
    for (placed, ring) in charts.iter_mut().zip(rings) {
        if ring.is_some_and(|ring| ring.r - least > ALIGNED) {
            placed.align.ring = Some(least);
        }
    }
    // Read again: a wheel drawn smaller has more room to move. One that draws under the shared size, its inside labels
    // gone outside, keeps its own.
    let mut rings = wheels(charts, facts)?;
    let mut released = false;
    for (placed, ring) in charts.iter_mut().zip(&rings) {
        if placed.align.ring.is_some() && ring.as_ref().is_none_or(|ring| ring.r < least - ALIGNED) {
            placed.align.ring = None;
            released = true;
        }
    }
    if released {
        rings = wheels(charts, facts)?;
    }
    let reaches: Vec<Option<Reach>> = rings
        .iter()
        .map(|ring| ring.map(|ring| match axis {
            Axis::X => ring.x,
            Axis::Y => ring.y,
        }))
        .collect();
    let of = |pick: fn(&Reach) -> f64, fold: fn(f64, f64) -> f64, start: f64| reaches.iter().flatten().map(pick).fold(start, fold);
    let from = of(|reach| reach.least, f64::max, f64::NEG_INFINITY);
    let to = of(|reach| reach.most, f64::min, f64::INFINITY);
    // A line one wheel cannot reach would leave the set half moved: then none moves.
    if from - to > ALIGNED {
        return Ok(());
    }
    let line = of(|reach| reach.at, f64::min, f64::INFINITY).max(from).min(to);
    for (placed, reach) in charts.iter_mut().zip(reaches) {
        if reach.is_some_and(|reach| (reach.at - line).abs() > ALIGNED) {
            match axis {
                Axis::X => placed.align.center_x = Some(line),
                Axis::Y => placed.align.center_y = Some(line),
            }
        }
    }
    Ok(())
}

/// The wheel each of `charts` draws as it is aligned now.
fn wheels(charts: &[&mut Placed], facts: &mut impl Facts) -> Result<Vec<Option<Ring>>, Diagnostic> {
    charts.iter().map(|placed| facts.ring(placed)).collect()
}

/// The board axis a layout's charts share plot edges along: a column's left and right, a row's top and bottom.
#[derive(Clone, Copy)]
enum Axis {
    X,
    Y,
}

impl Axis {
    /// `plot`, a box in a cell at `at`, along this axis in the board's coordinates.
    fn span(self, plot: Rect, at: (f64, f64)) -> Span {
        match self {
            Axis::X => Span { start: at.0 + plot.x, end: at.0 + plot.x + plot.width },
            Axis::Y => Span { start: at.1 + plot.y, end: at.1 + plot.y + plot.height },
        }
    }
}

/// The span each plot draws at: the group's shared span for each member, `None` for a chart that keeps its own (no plot
/// to align, the group's outlier, or a group of one). `plots` are the natural spans in one coordinate system, in order;
/// `max_shrink` is the axis's share ([`MAX_WIDTH_SHRINK`], [`MAX_HEIGHT_SHRINK`]).
pub fn shared_spans(plots: &[Option<Span>], max_shrink: f64) -> Vec<Option<Span>> {
    let mut members: Vec<usize> = (0..plots.len()).filter(|&i| plots[i].is_some_and(|span| span.length() > 0.0)).collect();
    while members.len() >= 2 {
        let (shared, worst) = squeeze(plots, &members);
        if worst <= max_shrink {
            let aligned = |i: usize| plots[i].is_some_and(|span| (span.start - shared.start).abs() < ALIGNED && (span.end - shared.end).abs() < ALIGNED);
            if members.iter().all(|&i| aligned(i)) {
                break;
            }
            return (0..plots.len()).map(|i| members.contains(&i).then_some(shared)).collect();
        }
        // The outlier is the member whose leaving squeezes the rest least; a tie drops the later one.
        let outlier = members
            .iter()
            .copied()
            .min_by(|&a, &b| {
                let without = |out: usize| squeeze(plots, &members.iter().copied().filter(|&i| i != out).collect::<Vec<_>>()).1;
                without(a).total_cmp(&without(b)).then(b.cmp(&a))
            })
            .expect("a group has members");
        members.retain(|&i| i != outlier);
    }
    vec![None; plots.len()]
}

/// The span `members` share, and the largest share of a member's plot that drawing within it takes.
fn squeeze(plots: &[Option<Span>], members: &[usize]) -> (Span, f64) {
    let spans: Vec<Span> = members.iter().filter_map(|&i| plots[i]).collect();
    let shared = Span {
        start: spans.iter().map(|span| span.start).fold(f64::NEG_INFINITY, f64::max),
        end: spans.iter().map(|span| span.end).fold(f64::INFINITY, f64::min),
    };
    (shared, spans.iter().map(|span| span.shrink(shared)).fold(0.0, f64::max))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: f64, end: f64) -> Option<Span> {
        Some(Span { start, end })
    }

    fn reading(orient: Orient, across: Scaled, y_side: Side) -> Reading {
        Reading { orient, across: Some(across), down: None, x_side: Side::Bottom, y_side: Some(y_side) }
    }

    #[test]
    fn plots_read_alike_only_on_one_side_and_one_orientation_over_comparable_scales() {
        let bridge = reading(Orient::Horizontal, Scaled::Numbers { lo: 0.0, hi: 161.0 }, Side::Left);
        let plan = reading(Orient::Horizontal, Scaled::Numbers { lo: 20458.0, hi: 20553.0 }, Side::Left);
        let hours = reading(Orient::Vertical, Scaled::Numbers { lo: 0.0, hi: 23.0 }, Side::Right);
        assert!(hours.reads_alike_across(&reading(Orient::Vertical, Scaled::Numbers { lo: 6.0, hi: 59.0 }, Side::Right)), "overlapping ranges compare");
        assert!(!bridge.reads_alike_across(&plan), "disjoint ranges share no scale");
        assert!(!hours.reads_alike_across(&reading(Orient::Horizontal, Scaled::Numbers { lo: 0.0, hi: 23.0 }, Side::Right)), "perpendicular plots never align");
        assert!(!hours.reads_alike_across(&reading(Orient::Vertical, Scaled::Numbers { lo: 0.0, hi: 23.0 }, Side::Left)), "y labels on the other side");
        assert!(!hours.reads_alike_across(&reading(Orient::Vertical, Scaled::Time, Side::Right)), "numbers and dates");
        assert!(reading(Orient::Vertical, Scaled::Categories, Side::Right).reads_alike_across(&reading(Orient::Vertical, Scaled::Categories, Side::Right)));
    }

    #[test]
    fn plots_in_a_row_read_alike_over_comparable_scales_down_the_card() {
        let down = |down: Scaled, x_side: Side| Reading { orient: Orient::Vertical, across: None, down: Some(down), x_side, y_side: None };
        let revenue = down(Scaled::Numbers { lo: 0.0, hi: 140_000.0 }, Side::Bottom);
        assert!(revenue.reads_alike_down(&down(Scaled::Numbers { lo: 0.0, hi: 80_000.0 }, Side::Bottom)), "two zero-based value axes");
        assert!(!revenue.reads_alike_down(&down(Scaled::Numbers { lo: 4.1e11, hi: 6.2e11 }, Side::Bottom)), "disjoint value ranges");
        assert!(!revenue.reads_alike_down(&down(Scaled::Numbers { lo: 0.0, hi: 80_000.0 }, Side::Top)), "x labels on the other side");
    }

    #[test]
    fn a_column_shares_the_innermost_edges() {
        let shared = span(48.0, 580.0);
        assert_eq!(shared_spans(&[span(40.0, 590.0), span(48.0, 580.0), span(44.0, 585.0)], MAX_WIDTH_SHRINK), vec![shared; 3]);
    }

    #[test]
    fn a_chart_with_no_plot_keeps_out_of_the_group() {
        assert_eq!(shared_spans(&[span(40.0, 590.0), None, span(48.0, 590.0)], MAX_WIDTH_SHRINK), vec![span(48.0, 590.0), None, span(48.0, 590.0)]);
    }

    #[test]
    fn edges_that_already_line_up_lay_out_nothing_again() {
        assert_eq!(shared_spans(&[span(40.0, 590.0), span(40.3, 589.8)], MAX_WIDTH_SHRINK), vec![None, None]);
    }

    #[test]
    fn a_lone_plot_has_nothing_to_align_with() {
        assert_eq!(shared_spans(&[span(40.0, 590.0), None], MAX_WIDTH_SHRINK), vec![None, None]);
        assert_eq!(shared_spans(&[], MAX_WIDTH_SHRINK), Vec::<Option<Span>>::new());
    }

    /// A plot 550 px long gives up at most 82.5 px.
    #[test]
    fn a_shrink_up_to_the_threshold_aligns() {
        assert_eq!(shared_spans(&[span(40.0, 590.0), span(122.5, 590.0)], MAX_WIDTH_SHRINK), vec![span(122.5, 590.0); 2]);
    }

    /// One wide y axis would take more than the threshold from every other plot: it keeps its own edges, and the rest
    /// align among themselves.
    #[test]
    fn the_outlier_past_the_threshold_keeps_its_own_edges() {
        let plots = [span(40.0, 590.0), span(160.0, 590.0), span(46.0, 590.0), span(52.0, 584.0)];
        assert_eq!(shared_spans(&plots, MAX_WIDTH_SHRINK), vec![span(52.0, 584.0), None, span(52.0, 584.0), span(52.0, 584.0)]);
    }

    /// A narrow card's right edge would squeeze the full-width plots: the narrow card is the outlier.
    #[test]
    fn a_narrow_card_is_the_outlier_on_its_end_edge() {
        let plots = [span(40.0, 590.0), span(40.0, 290.0), span(44.0, 590.0)];
        assert_eq!(shared_spans(&plots, MAX_WIDTH_SHRINK), vec![span(44.0, 590.0), None, span(44.0, 590.0)]);
    }

    /// Two charts that cannot align leave a group of one: neither moves.
    #[test]
    fn two_charts_past_the_threshold_both_keep_their_edges() {
        assert_eq!(shared_spans(&[span(40.0, 590.0), span(200.0, 590.0)], MAX_WIDTH_SHRINK), vec![None, None]);
    }

    /// A tiny plot loses a larger share for the same pixels: it is measured against its own length, and a full-width card
    /// beside two short ones is their outlier.
    #[test]
    fn the_threshold_is_each_plot_s_own_share() {
        assert_eq!(shared_spans(&[span(40.0, 140.0), span(60.0, 140.0), span(40.0, 590.0)], MAX_WIDTH_SHRINK), vec![None; 3]);
        assert_eq!(shared_spans(&[span(40.0, 140.0), span(50.0, 140.0), span(40.0, 590.0)], MAX_WIDTH_SHRINK), vec![span(50.0, 140.0), span(50.0, 140.0), None]);
    }

    /// A row shares a quarter of a plot's height: a top legend's row aligns where the same share of a width would not.
    #[test]
    fn a_row_tolerates_a_larger_share_than_a_column() {
        let plots = [span(37.0, 202.0), span(68.0, 202.0)];
        assert_eq!(shared_spans(&plots, MAX_WIDTH_SHRINK), vec![None, None]);
        assert_eq!(shared_spans(&plots, MAX_HEIGHT_SHRINK), vec![span(68.0, 202.0); 2]);
    }
}
