//! A line, area or bar chart on the family contract (D-45): the cartesian plot's own `plan`, painter
//! and `draw` ([`crate::plot`]) under [`Family`], over the bind's one `Plane`. A line or an area is one
//! layer on a time x; a bar is a band x's bar layer with any line layers drawn over it in authored order.
//!
//! The pass that decides runs at the height it is given: the natural height (`plot_height`: the
//! sizing's content height under the card and chart padding) for `Natural`, the cell's for a `Fill`
//! with nothing frozen, so a legend fits the stretched or capped cell it will be drawn in. It decides
//! where the side legend stands; a `Fill` with that position frozen ([`Strip::Keep`]) keeps it. The
//! other decisions (tick count, label tilt, title wrap) are the plot negotiation's own and follow
//! the height.
//!
//! `min_height` is the plot plan's own floor ([`crate::plot::cartesian::floor`]): the least cell it
//! accepts. It is not a plot floor: the plan has none, and the ratio it
//! estimates one by (`PLOT_HEIGHT_FLOOR_RATIO`, the draft quirk class Q2f-floor-legend) is not decided.

use crate::board::cut_marker::CutMarker;
use crate::board::align::Reading;
use bind::bound::{self, Cartesian, Family as BoundFamily, Mark, Panels, Plane};
use board_model::style::board::PaddingStyle;
use crate::legend_view::pin_plot_box;
use bind::context::Context;
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::Extent;

use crate::facet::solve::fit_box;
use crate::families::Decisions;
use crate::family::{card_extent, Align, Constraints, Family, Height, Layout};
use crate::geom::{Insets, Rect, Size};
use crate::knockout::placed_scope;
use crate::plot::seat::Seats;
use crate::plot::bars::{bars, horizontal_floor, over_bars, painted_bar_layer};
use crate::plot::cartesian::{canvas_hex, draw, floor, plan_at, plan_strip, plot_height, Env, Heading, Painted};
use crate::plot::facet::{self, mirror_ghosts};
pub use crate::plot::facet::DrawMemo;
use crate::plot::legend::Strip;
use crate::plot::strip_plan::is_hidden;
use crate::plot::pad::view_height_in_slot;
use crate::plot::placement::LABEL_GAP;
use crate::plot::lines::{layer_lines, lines, Metrics};
use crate::plot::points::{edge_pad, late_labels, layer_dots, layer_pad, points};
use crate::plot::rules::{layer_rule, points_group, trailing_rules, Rules};
use crate::plot::value_axis::GutterRule;

#[derive(Debug, Clone, Copy)]
pub struct PlotCard<'a> {
    /// The chart's public id.
    pub id: &'a str,
    /// Which placement of the chart this is (`knockout::placed_scope`).
    pub placement: usize,
    /// A line, area or bar bound over rows: one line or area layer, or a bar layer under line layers.
    pub chart: &'a bound::Chart,
    /// The style of the board body that places the chart: its title slot picks the heading's face.
    pub style: &'a Style,
    pub context: &'a Context,
    /// The board's `style.frame.card_padding`.
    pub card_padding: f64,
    /// Whether a `cols` row holds the card, which draws a strip card again at its row's height.
    pub in_cols: bool,
    /// What sits beside the card ([`crate::board::assemble::Placed::room`]).
    pub room: crate::board::assemble::Room,
    /// The card width whose tier picks the title's face: the chart's first placement's under an equal style.
    pub title_width: f64,
    /// A cut chart's marker, the last row of its title block.
    pub cut: Option<&'a CutMarker>,
    /// The render's facet draws, shared by every card of it; `None` draws each time.
    pub draws: Option<&'a DrawMemo>,
}

impl Family for PlotCard<'_> {
    type Decisions = Decisions;

    fn layout(&self, c: &Constraints<Decisions>, book: &FontBook) -> Result<Layout<Decisions>, Diagnostic> {
        self.layout_hiding(c, book).map(|(laid, _)| laid)
    }
}

impl PlotCard<'_> {
    /// How far past the card's left and right edges a lone area's end value may run: the frame margin at the board's edge;
    /// else half the gap on the left, and on the right up to the neighbor's content edge, short of it by the clearance two
    /// values keep. Beside another lone area, which may want the same gap, each side stops half that clearance short of the
    /// gap's middle.
    fn reach(&self) -> (f64, f64) {
        let margin = self.style.frame.margin;
        let middle = |half: f64| half - LABEL_GAP / 2.0;
        let room = self.room;
        let left = room.left.map_or(margin, |half| if room.lone_left { middle(half) } else { half });
        let right = room.right.map_or(margin, |half| if room.lone_right { middle(half) } else { (2.0 * half + self.card_padding - LABEL_GAP).max(0.0) });
        (left, right)
    }

    /// [`Family::layout`], and whether the strip hid itself. A strip whose cells crowd their columns is hidden whole, and
    /// the chart is then drawn exactly as authored without one: the plot is planned again with its strip off.
    pub fn layout_hiding(&self, c: &Constraints<Decisions>, book: &FontBook) -> Result<(Layout<Decisions>, bool), Diagnostic> {
        let (first, warned) = diagnostic::collect(|| self.laid(c, book, false).map(|(laid, _)| laid));
        match first {
            Err(hidden) if is_hidden(&hidden) => {
                // The bound chart dropped its series legend for the strip's rows, which the plot without a strip draws again.
                let restored;
                let card = match &self.chart.family {
                    Ok(BoundFamily::Cartesian(Cartesian::Plane(plane))) if plane.strip_names_series() => {
                        restored = bound::Chart { family: Ok(BoundFamily::Cartesian(Cartesian::Plane(Box::new(plane.with_retired_legends())))), title: self.chart.title.clone(), subtitle: self.chart.subtitle.clone(), frame: self.chart.frame.clone() };
                        PlotCard { chart: &restored, draws: None, ..*self }
                    }
                    _ => *self,
                };
                // The crowded strip's warning was raised by the pass that hid it, which the plot drawn without one never reaches.
                let mut laid = card.laid(c, book, true)?.0;
                laid.diagnostics.extend(warned.into_iter().filter(is_hidden));
                Ok((laid, true))
            }
            laid => {
                warned.into_iter().for_each(diagnostic::warn);
                Ok((laid?, false))
            }
        }
    }
}

impl PlotCard<'_> {
    /// The plot box of the card laid out at `c`, where the card can draw its plot between edges a column shares
    /// ([`crate::family::Align::x`]): a single plot with no strip, rail, names above its bars or legend view. `None` for
    /// any other: it keeps its own edges. With it, how the plot reads, which decides which neighbors it aligns with.
    pub fn alignable_plot(&self, c: &Constraints<Decisions>, book: &FontBook) -> Result<Option<(Rect, Reading)>, Diagnostic> {
        let Ok(BoundFamily::Cartesian(Cartesian::Plane(plane))) = &self.chart.family else { return Ok(None) };
        let alone = plane.frame().is_none() && plane.panels() == &Panels::Single && plane.support().is_none() && plane.names_above().is_none() && plane.naming().rail.is_none() && plane.view().is_none_or(|view| view.unviewed.is_none());
        if !alone {
            return Ok(None);
        }
        let (laid, hidden) = self.layout_hiding(c, book)?;
        Ok((!hidden).then_some((laid.data_box, Reading::of(plane))))
    }

    /// The layout, and the series its plot's in-plot names left to a key (none where the plot draws no names).
    pub(crate) fn laid(&self, c: &Constraints<Decisions>, book: &FontBook, strip_hidden: bool) -> Result<(Layout<Decisions>, Vec<String>), Diagnostic> {
        let attempt = |reserve: f64, standoff: f64| diagnostic::collect(|| self.laid_reserving(c, book, strip_hidden, (reserve, standoff)));
        let (mut laid, mut warned) = attempt(0.0, 0.0);
        // The x-ray's labels stand where a value axis would, at rest as on hover: a right legend stands off past them.
        let labels_right = |laid: &Layout<Decisions>| {
            let labels = scene::drawn(&laid.nodes, |role| matches!(role, scene::Role::Xray));
            labels.iter().filter(|drawn| matches!(drawn.node.shape, scene::Shape::Text { .. })).map(|drawn| drawn.bounds.x2).fold(0.0, f64::max)
        };
        let mut standoff = 0.0;
        if let Ok(first) = &laid {
            let plot_right = first.0.data_box.x + first.0.data_box.width;
            let legend_beside = scene::drawn(&first.0.nodes, |role| matches!(role, scene::Role::Legend)).iter().any(|drawn| drawn.bounds.x1 >= plot_right);
            let past = (labels_right(&first.0) - plot_right).ceil();
            if legend_beside && past > 0.0 {
                if let (Ok(wider), warnings) = attempt(0.0, past) {
                    standoff = past;
                    (laid, warned) = (Ok(wider), warnings);
                }
            }
        }
        // They stay out of the next card: where they would pass half the gap to it, the plot gives up the width they pass it
        // by. The narrower plot is measured again and may give up once more.
        if let (Some(room), Ok(first)) = (self.room.right, &laid) {
            let past = |laid: &Layout<Decisions>| labels_right(laid) - (c.width + room);
            let (mut over, mut reserve) = (past(&first.0), 0.0);
            for _ in 0..2 {
                if over <= 0.0 {
                    break;
                }
                reserve += over.ceil();
                // A plot with no width left to give keeps the last layout that drew.
                let (Ok(narrower), warnings) = attempt(reserve, standoff) else { break };
                over = past(&narrower.0);
                (laid, warned) = (Ok(narrower), warnings);
            }
        }
        warned.into_iter().for_each(diagnostic::warn);
        laid
    }

    /// [`Self::laid`] with `right_reserve` pixels more kept right of the plot and a right legend `legend_standoff` further out.
    fn laid_reserving(&self, c: &Constraints<Decisions>, book: &FontBook, strip_hidden: bool, (right_reserve, legend_standoff): (f64, f64)) -> Result<(Layout<Decisions>, Vec<String>), Diagnostic> {
        if let Some(named) = crate::plot::named_layout::named(self, c, book, strip_hidden)? {
            return Ok((named, Vec::new()));
        }
        if let Ok(BoundFamily::Cartesian(Cartesian::Plane(plane))) = &self.chart.family {
            if let Some(spec) = plane.frame() {
                return crate::families::scatter_frame::lay_out(self, plane, spec, c, book).map(|laid| (laid, Vec::new()));
            }
        }
        let band = c.band.unwrap_or_default();
        let (Ok(BoundFamily::Cartesian(Cartesian::Plane(plane))), Some(frame)) = (&self.chart.family, &self.chart.frame) else {
            return Err(diag::err_internal(format!("chart {} is not a plot with a frame", self.id)));
        };
        let [layer, over @ ..] = plane.layers() else {
            return Err(diag::err_internal(format!("chart {} has no mark layer", self.id)));
        };
        let line = match layer.mark {
            Mark::Lines(_) if over.iter().all(|layer| matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_) | Mark::Dots(_) | Mark::BarLayer(_))) => Some(Metrics::of_plot(plane, c.width)?),
            Mark::Areas(_) if over.iter().all(|layer| matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_) | Mark::Dots(_) | Mark::BarLayer(_))) => Some(Metrics::of_plot(plane, c.width)?),
            Mark::Points { .. } if over.iter().all(|layer| matches!(layer.mark, Mark::Dots(_) | Mark::Lines(_) | Mark::Areas(_) | Mark::BarLayer(_))) => None,
            Mark::Bars if over.iter().all(|layer| matches!(layer.mark, Mark::Lines(_) | Mark::Areas(_) | Mark::Dots(_) | Mark::BarLayer(_))) => None,
            _ => return Err(diag::err_internal(format!("chart {} is not one line, area or points layer, or bars under line, dot or bar layers", self.id))),
        };
        let (rule, x_inset) = match (line, &layer.mark) {
            (Some(metrics), _) => (GutterRule::LINE_FIT, Some(metrics.pad)),
            (None, Mark::Points { .. }) => (GutterRule::BAR_FIT, Some(edge_pad(plane)?.into())),
            (None, Mark::Bars) => (GutterRule::BAR_FIT, plane.mark_style().bars.as_ref().and_then(|bars| bars.time.as_ref()).map(|time| time.pad.into())),
            (None, _) => (GutterRule::BAR_FIT, None),
        };
        let canvas = canvas_hex(frame);
        let heading = (self.chart.title.is_some() || self.chart.subtitle.is_some() || self.cut.is_some()).then_some(Heading { chart_id: self.id, style: self.style, title: &frame.title, tier: self.title_width, cut: self.cut });
        let env = |legend: Strip| Env { book, context: self.context, rule, card_padding: self.card_padding, x_inset, x_spill: Default::default(), chart_id: self.id, placement: self.placement, legend, strip_hidden, band, railless: false, right_reserve, legend_standoff };
        let natural = plot_height(frame, crate::plot::bars::torn_growth(plane, frame.sizing.height), self.card_padding, c.width)?;
        // A horizontal bar's pane also grows to the height its categories need (`horizontal.rs`: `payload_height.max(derived)`).
        let natural = if plane.support().is_some() { natural.max(horizontal_floor(plane)?.unwrap_or(0.0)) } else { natural };
        // A view that hides rows draws its plot where the chart with no view puts it: the card's padding gives up what the
        // refit value axis's labels gain (`pin_plot_box`), in a cell the unviewed chart's height fixes.
        // A tiny card draws the plane with its rail off, and that plane holds the view's own unviewed chart.
        let drawn = crate::plot::legend::plane(plane, plane.tier_width(c.width), &env(Strip::Decide))?;
        // A tiny card draws a plane of its own (its rail gone, its series in a legend), whose legend warning the bind leaves to it: the bind
        // speaks for the plane the rail stands on, and a mirrored plane that errors above the tiny width has no warning beside that error.
        let tiny_drawn = !std::ptr::eq(drawn, &**plane);
        // The bind reports the rail plane's warnings itself, unless its rail-off plane errors above the tiny width.
        let rail_reported = !plane.wide_error().is_some_and(bind::mirror::is_render_error);
        let tiny_values: Vec<Diagnostic> = if tiny_drawn || plane.wide_error().is_some_and(bind::mirror::is_render_error) {
            // The rail plane may already warn of the same entries (a layered chart's does beside a direct key): one warning, not two.
            drawn.diagnostics().iter().filter(|d| d.code == diagnostic::codes::WARN_LEGEND_VALUES_UNRESOLVED.id && !(rail_reported && plane.diagnostics().iter().any(|rail| rail.code == d.code && rail.message() == d.message()))).cloned().collect()
        } else {
            Vec::new()
        };
        if let Some(unviewed) = drawn.view().filter(|view| !view.pinned).and_then(|view| view.unviewed.as_ref()) {
            c.align.refuse_unhonored("a plot with a legend view")?;
            let fixed = |height: f64| Constraints { width: c.width, height: Height::Fill(height), band: c.band, frozen: c.frozen, align: c.align.clone() };
            let chart_of = |plane: &Plane, padding: PaddingStyle| bound::Chart { title: self.chart.title.clone(), subtitle: self.chart.subtitle.clone(), frame: Some(bound::Frame { padding, ..frame.clone() }), family: Ok(BoundFamily::Cartesian(Cartesian::Plane(Box::new(plane.clone())))) };
            let height = match c.height {
                Height::Fill(height) => height,
                Height::Natural => natural,
            };
            // The card's own padding gives way too: both charts lay out under one padding that holds it.
            let held = self.card_padding;
            let held_padding = |padding: &PaddingStyle| PaddingStyle { top: padding.top + held, right: padding.right + held, bottom: padding.bottom + held, left: padding.left + held };
            let whole_chart = chart_of(&unviewed.viewed_alone(), held_padding(&frame.padding));
            let whole = PlotCard { chart: &whole_chart, draws: None, card_padding: 0.0, ..*self }.laid(&fixed(height), book, strip_hidden)?.0.data_box;
            let authored = Insets { top: frame.padding.top + held, right: frame.padding.right + held, bottom: frame.padding.bottom + held, left: frame.padding.left + held };
            let viewed = drawn.viewed_alone();
            return pin_plot_box(whole, Some(authored), |padding| {
                let chart = chart_of(&viewed, PaddingStyle { top: padding.top, right: padding.right, bottom: padding.bottom, left: padding.left });
                let laid = PlotCard { chart: &chart, draws: None, card_padding: 0.0, ..*self }.laid(&fixed(height), book, strip_hidden)?;
                Ok((laid.0.data_box, laid))
            });
        }
        let strip = c.frozen.map_or(Strip::Decide, |frozen| Strip::Keep(frozen.legend));
        let min_height = floor(self.chart, heading.as_ref(), c.width, &env(strip))?;
        // A strip pads its plot: the card grows around it, to a canvas the slot's height and the strip's overshoot decide.
        let (height, held_width) = match (c.height, plane.support()) {
            (Height::Fill(height), None) => (height, None),
            (Height::Fill(slot), Some(_)) => {
                let settle_at = |view: f64, held: Option<f64>| {
                    let planned = plan_strip(self.chart, heading.as_ref(), Size { width: c.width, height: view }, held, &env(strip))?;
                    Ok((planned.canvas().height, planned.plot.width))
                };
                let (height, width) = view_height_in_slot(natural, slot, self.in_cols, settle_at)?;
                (height, Some(width))
            }
            (Height::Natural, _) => (natural, None),
        };
        let cell = Size { width: c.width, height };
        // A point, line, area or bar layer's panels are composed; every other plot of panels is refused by its plan.
        if plane.panels() != &Panels::Single && matches!(layer.mark, Mark::Points { .. } | Mark::Bars | Mark::Lines(_) | Mark::Areas(_)) {
            c.align.refuse_unhonored("a plot of panels")?;
            // `title_shift.rs::shift_vega_payload`: the padding carries the shift less the whole pixels the title's offset takes back
            // (`facet::draw` adds them there), so the title lands near its own shift and the plot a body shift lower.
            let ((left, right, top, bottom), lift) = band.padded((frame.padding.left, frame.padding.right, frame.padding.top, frame.padding.bottom));
            let padding = Insets { top: top - lift + self.card_padding, right: right + self.card_padding + right_reserve, bottom: bottom + self.card_padding, left: left + self.card_padding };
            // The sizing render at the estimate is kept as the card's box once it overshoots by more than
            // `SIZING_CLAMP_PX`, and the box is then the canvas of the render at that height.
            // A card still at that box keeps the render; one moved away from it draws again at its own height.
            // A horizontal facet's render raises every height to its categories' floor (`bar/facet.rs`), the sizing
            // render's too, so the estimate's overshoot is measured from the floored canvas.
            let categories = horizontal_floor(plane)?.unwrap_or(0.0);
            let drawn = |height: f64, sizing: bool| {
                let card = facet::FacetCard { cell: Size { width: c.width, height: height.max(categories) }, padding, frame, sizing };
                match self.draws {
                    None => facet::draw_fitted(self.chart, plane, card, heading.as_ref(), &env(strip)),
                    Some(memo) => facet::draw_fitted_memoized(memo, self.chart, plane, card, heading.as_ref(), &env(strip)),
                }
            };
            // The composer warns through the sink, which the card's `Layout` reports as a single plot's `diagnostics` do:
            // the warnings of the draw the card keeps, never those of a height it measured and moved away from.
            let slot = match c.height {
                Height::Fill(height) => Some(height),
                Height::Natural => None,
            };
            let ((nodes, title), warnings) = fit_box(natural, slot, |height, sizing| {
                let (card, warnings) = diagnostic::collect(|| drawn(height, sizing));
                let card = card?;
                let canvas = card_extent(&card.0)?.height;
                Ok(((card, warnings), canvas))
            })?;
            c.height.resolve(self.id, natural, min_height)?;
            let inside = |extent: Extent| Rect { x: padding.left, y: padding.top, width: extent.width - padding.left - padding.right, height: extent.height - padding.top - padding.bottom };
            return Layout::boxed(nodes, inside, min_height, title, Decisions { legend: None }, warnings).map(|laid| (laid, Vec::new()));
        }
        // The plan refuses a legend taller than its cell by name; the contract's error is for the cell
        // it accepts and the floor still rules out (no legend: a caller's bug).
        let planned = plan_strip(self.chart, heading.as_ref(), cell, held_width, &env(strip))?;
        // Names above their bars give each category a row of its own, which the card grows to hold (`horizontal.rs`: `h` is the payload's
        // height raised to `horizontal_min_height`).
        let (cell, planned) = match plane.names_above().filter(|_| planned.names_above()).map(|(_, above)| above) {
            Some(above) => {
                let derived = horizontal_floor(above?)?.unwrap_or(0.0);
                if derived > cell.height {
                    let cell = Size { height: derived, ..cell };
                    (cell, plan_strip(self.chart, heading.as_ref(), cell, held_width, &env(strip))?)
                } else {
                    (cell, planned)
                }
            }
            None => (cell, planned),
        };
        let mut planned = planned;
        // A rail concat's sizing render (the natural pass) is taller than its estimate by the title lines its wide probe wrap missed, and
        // its plot is as much taller: the pane's shrink never saw them.
        if matches!((c.height, plane.support()), (Height::Natural, None)) {
            let growth = planned.rail_probe_growth((self.chart.title.as_deref(), self.chart.subtitle.as_deref()), heading.as_ref(), c.width, book)?;
            if growth > 0.0 {
                planned = plan_strip(self.chart, heading.as_ref(), Size { height: cell.height + growth, ..cell }, held_width, &env(strip))?;
            }
        }
        // A column's or a row's shared edges: the plot is drawn again at them, its title and its other edges where they settled.
        if c.align != Align::default() {
            if plane.support().is_some() {
                c.align.refuse_unhonored("a plot with a support strip")?;
            }
            let natural = planned.plot;
            let (x, width) = c.align.x.map_or((natural.x, natural.width), |x| (x.start, x.end - x.start));
            let (y, height) = c.align.y.map_or((natural.y, natural.height), |y| (y.start, y.end - y.start));
            planned = plan_at(self.chart, heading.as_ref(), cell, Rect { x, y, width, height }, &env(strip))?;
        }
        // The plane the last plan drew for, where that is not the card's own.
        let keyed = planned.keyed.clone();
        let plane = keyed.as_deref().unwrap_or(plane);
        // The plan seated the ends a drawn line stands on, and the marks stand where its axes do.
        let line = line.zip(planned.x_pad).map(|(metrics, pad)| Metrics { pad, spill: planned.x_spill, ..metrics });
        c.height.resolve(self.id, natural, min_height)?;
        crate::observed::axes(self.id, planned.axes.clone());
        crate::observed::y_rungs(self.id, planned.y.placement.rungs.iter().filter(|rung| rung.visible).map(|rung| rung.value).collect());
        // A single bar plot with no length along the measure draws nothing (`collapsed_bars`).
        if layer.mark == Mark::Bars && line.is_none() && plane.panels() == &Panels::Single {
            let horizontal = plane.orient() == bind::bound::Orient::Horizontal;
            let stroked = plane.layers().iter().any(|layer| matches!(layer.mark, Mark::Lines(_) | Mark::Dots(_)));
            let holds_value = layer.panels.iter().flatten().any(|datum| datum.y1 != datum.y0);
            crate::plot::bars::collapsed_bars(horizontal, (planned.plot.width, planned.plot.height), stroked, (self.id, cell.width), plane.rows(), holds_value)?;
        }
        planned.reach = self.reach();
        let decisions = Decisions { legend: planned.legend_side() };
        let painted_warnings = std::cell::RefCell::new(Vec::new());
        let mirrored = plane.axis_styles().y[0].mirror;
        let scope = placed_scope(self.id, self.placement);
        // The late-placed value labels warn through the sink, which only a facet's composer opened.
        let (drawn, sunk) = diagnostic::collect(|| draw(plane, &planned, |plot, size, off| match line {
            Some(metrics) => {
                let mut clip_defined = false;
                // A line palette's slots are chosen once here, over the plot's own pixels: the marks and the legend read the one map.
                let slots = if plane.line_palette().is_empty() { Vec::new() } else { crate::plot::lines::line_slots(plot, metrics, size)? };
                let mut painted = lines(plot, 0, metrics, self.id, (&canvas, &scope), book, size, planned.ink, &mut clip_defined, &slots)?;
                let (mut undercoat, mut bar_layers) = (Vec::new(), 0);
                // The layers' marks follow the base's, and the rules lie over them all.
                for index in 1..plot.layers().len() {
                    painted.marks.extend(match &plot.layers()[index].mark {
                        Mark::Dots(_) => layer_dots(plot, (index, 0), size, metrics.pad, (book, self.id), (&canvas, &painted.marks, &Seats::default()), Some((&scope, &mut clip_defined)))?,
                        Mark::BarLayer(mark) => {
                            bar_layers += 1;
                            let (nodes, crowded) = painted_bar_layer(plot, (index, bar_layers - 1, 0), (&plot.layers()[index], mark), size, (&canvas, &scope), Some(metrics.pad), &mut clip_defined, (&mut undercoat, &painted.marks, &Seats::default()), (book, self.id))?;
                            painted_warnings.borrow_mut().extend(crowded);
                            nodes
                        }
                        _ => {
                            // The x scale's inset is the base's alone (`bake_edge_size`); the layer keeps its own stroke and points.
                            let own = Metrics { pad: metrics.pad, spill: metrics.spill, ..Metrics::of_layer(plot, c.width, index)? };
                            layer_lines(plot, (index, 0), Some(own), size, Some((&scope, &mut clip_defined)), (book, self.id), (&canvas, &painted.marks, &Seats::default()), &painted.line_slots)?
                        }
                    });
                    // A layer on a scale of its own nests its zero rule after its marks (`over_bars`); a line's halo is a layer of its own, which numbers the layers past it from 2.
                    if plot.y().len() > plot.layer_scales_from() && matches!(layer.mark, Mark::Lines(_)) {
                        painted.nested_rules.extend(layer_rule(plot, index, size, painted.marks.len(), Rules::of(plot, size)?.past_rules() + 1)?);
                    }
                }
                if mirrored {
                    painted.marks.extend(mirror_ghosts(plot, (0, layer, &layer.panels[0]), Some(metrics), size, &planned.y.labels.color)?);
                }
                // The bar layers' undercoats lie under every mark, the base's halo included.
                let undercoated = undercoat.len();
                painted.marks.splice(0..0, undercoat);
                painted.rules_at += undercoated;
                painted.nested_rules.iter_mut().for_each(|nested| nested.at += undercoated);
                if plot.layers().len() > 1 {
                    if matches!(layer.mark, Mark::Areas(_)) {
                        painted.nested_rules.extend(trailing_rules(plot, size, painted.marks.len())?);
                    } else {
                        painted.rules_at = painted.marks.len();
                    }
                }
                Ok(painted)
            }
            None if matches!(layer.mark, Mark::Points { .. }) => {
                // The plot's own base layer: a padded y domain has cut its points at the height it settled on.
                let layer = &plot.layers()[0];
                let mut marks = points(plot, (0, 0), layer, &layer.panels[0], size, &points_group(plot), &canvas)?;
                let base_marks = marks.len();
                let (mut undercoat, mut bar_layers, mut clip_defined) = (Vec::new(), 0, false);
                let mut nested_rules = Vec::new();
                for (index, over) in plot.layers().iter().enumerate().skip(1) {
                    marks.extend(match &over.mark {
                        Mark::Dots(_) => layer_dots(plot, (index, 0), size, layer_pad(plot)?, (book, self.id), (&canvas, &marks, &Seats::default()), Some((&scope, &mut clip_defined)))?,
                        Mark::BarLayer(mark) => {
                            bar_layers += 1;
                            let (nodes, crowded) = painted_bar_layer(plot, (index, bar_layers - 1, 0), (over, mark), size, (&canvas, &scope), Some(layer_pad(plot)?), &mut clip_defined, (&mut undercoat, &marks, &Seats::default()), (book, self.id))?;
                            painted_warnings.borrow_mut().extend(crowded);
                            nodes
                        }
                        _ => layer_lines(plot, (index, 0), None, size, Some((&scope, &mut clip_defined)), (book, self.id), (&canvas, &marks, &Seats::default()), &[])?,
                    });
                    // A layer on a scale of its own nests its zero rule after its marks.
                    if plot.y().len() > plot.layer_scales_from() {
                        nested_rules.extend(layer_rule(plot, index, size, marks.len(), Rules::of(plot, size)?.past_rules())?);
                    }
                }
                // The bar layers' undercoats lie under every mark, the base's points included.
                let base_marks = base_marks + undercoat.len();
                nested_rules.iter_mut().for_each(|nested| nested.at += undercoat.len());
                marks.splice(0..0, undercoat);
                // The base's labels lie over its points and under its layers' dots.
                let late = late_labels(plot, 0, size, (book, self.id))?.map(|late| late.after(base_marks));
                if mirrored {
                    marks.extend(mirror_ghosts(plot, (0, layer, &layer.panels[0]), None, size, &planned.y.labels.color)?);
                }
                let mut painted = Painted { marks, y_first: false, rules_at: 0, nested_rules, labels: Vec::new(), late, names: None, early_ends: None, diagnostics: Vec::new(), foreground: Vec::new(), defs: None, line_slots: Vec::new() };
                crate::plot::annotation::over_points(plot, 0, size, planned.ink, (book, self.id, &canvas, &scope), &mut painted)?;
                Ok(painted)
            }
            None => {
                let over = |painted: &mut Painted| over_bars(plot, 0, painted, &Seats::default(), size, (&canvas, &scope), (book, self.id));
                let patterns = crate::plot::patterns::plan(plot, self.id)?;
                // An outermost bar's label may shift into the canvas past the plot's edge that no axis, legend or card edge takes.
                let free = if plot.orient() == bind::bound::Orient::Horizontal {
                    (0.0, 0.0)
                } else {
                    use board_model::style::legend::LegendEdge;
                    let room = |reach: f64, edge: f64, legend: bool| if legend { 0.0 } else { (edge - reach - crate::plot::seat::FILL_GAP_PX).max(0.0) };
                    let right = cell.width - planned.plot.x - planned.plot.width;
                    (room(planned.ink.left, planned.plot.x, planned.legend_side() == Some(LegendEdge::Left)), room(planned.ink.right, right, planned.legend_side() == Some(LegendEdge::Right)))
                };
                let (mut painted, ahead) = bars(plot, 0, 0, layer, &layer.panels[0], (size, cell, free), (&canvas, &scope, mirrored.then_some(planned.ghost_ink())), book, self.id, &patterns, strip_hidden, off, &over)?;
                // A lone plot's ghost rules follow its rules and lead its value labels, ahead of the axes (a facet's lie over them).
                painted.labels.splice(0..0, std::mem::take(&mut painted.foreground));
                over_bars(plot, 0, &mut painted, &ahead, size, (&canvas, &scope), (book, self.id))?;
                crate::plot::annotation::over_bars(plot, 0, size, planned.ink, (book, self.id, &canvas, &scope), &mut painted)?;
                painted_warnings.borrow_mut().append(&mut painted.diagnostics);
                Ok(painted)
            }
        }, book));
        let drawn = drawn?;
        let plot = planned.plot;
        let insets = Insets { top: plot.y, left: plot.x, right: cell.width - plot.x - plot.width, bottom: cell.height - plot.y - plot.height };
        let nodes = drawn.nodes;
        let diagnostics = if c.frozen.is_some() { Vec::new() } else { [planned.diagnostics(), painted_warnings.into_inner(), drawn.warnings, sunk, tiny_values].concat() };
        // A strip pads the plot, so the canvas it draws is the card's box, whatever the cell it was asked to fill.
        if plane.support().is_some() {
            return Layout::boxed(nodes, |_| plot, min_height, planned.title(), decisions, diagnostics).map(|laid| (laid, drawn.unnamed));
        }
        Ok((Layout { nodes, data_box: plot, insets, min_height, title: planned.title(), decisions, diagnostics, wheel: None }, drawn.unnamed))
    }
}
