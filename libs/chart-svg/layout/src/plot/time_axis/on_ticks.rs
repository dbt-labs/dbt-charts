//! A grained axis whose labels stand on its ticks: the native cadence (a tick at every bucket of the
//! data's grain), the openers of a coarser or thinned one (a tick where a label is), the first and
//! last data points named where there is room, and a tilt or Vega's parity pass over the lot.
//!
//! Vega decides this when the interval axis returns none, and takes the
//! ticks from `native_candidate` `:2565` or the opener rows `:3595`, the labels from `grain_labels`
//! `:2813` and the end points from `with_edge_point_labels` (`temporal.rs:2659`), and thins by
//! `labelOverlap: parity` over the labels' ink `:3549`.

use bind::context::Context;
use bind::temporal::TimeUnit;
use d3rs::calendar::{civil_from_days, days_from_civil, MS_PER_DAY};
use diagnostic::{diag, Diagnostic};
use scene::{Bounds, Transform};

use super::{gutter_of, thin_around_ends, Grained, PlacedLabel, Placement};
use crate::geom::Size;
use crate::plot::label::{
    close, flush_align, parity_advance, parity_visible, vega_space, Align, Baseline,
};
use crate::plot::time_axis::TimeAxis;
use crate::plot::time_cadence::{
    cased, decision_width, label_rows, labeled, Date, Rows, TEMPORAL_LABEL_GAP_PX,
};
use crate::time_labels::{is_opener, none_label_text, opens_label_period};
use crate::time_ladder::{interval_instants, native_tick_interval, AuthoredTickCadence};

/// Whether an end label `w` wide keeps its place beside the label it neighbors. `inset` is the end label's own distance from
/// the plot's end (0 at the edge, a fraction of the plot `plot_w`, as is a tick step `pitch`); `beside` is the neighbor's
/// distance from that end and its width. The neighbor stands at least half a step from the end label, so it does not read
/// as the neighbor's own tick, and the two keep the room the ladder keeps between any two labels
/// ([`TEMPORAL_LABEL_GAP_PX`]); an end label near the edge reaches no further in than its full width. An end label is
/// dropped only for want of that room. A label with no width, or no neighbor, always fits.
pub(super) fn edge_clear(plot_w: f64, (inset, w): (f64, f64), beside: Option<(f64, f64)>, pitch: f64) -> bool {
    match beside {
        Some((at, beside_w)) if w > 0.0 => {
            at - inset >= pitch / 2.0 && at * plot_w - beside_w / 2.0 - (inset * plot_w + w / 2.0).max(w) >= TEMPORAL_LABEL_GAP_PX
        }
        _ => true,
    }
}

/// A label before it is measured: the day it stands on and what it says.
pub(super) struct Slot {
    pub(super) day: f64,
    pub(super) rows: Rows,
    /// A label the fit adds at the data's first or last point (`with_end_points`): it names no period, so a support table's
    /// buckets take no label from it.
    pub(super) edge: bool,
}

impl TimeAxis<'_> {
    /// The ticks and labels of a grained axis `plot` across whose labels stay on their ticks.
    pub(super) fn place_on_ticks(
        &self, context: &Context,
        grained: &Grained,
        plot: Size,
    ) -> Result<Placement, Diagnostic> {
        let (ticks, slots) = self.tick_slots(context, grained)?;
        let slots = self.worded_by_expr(context, grained, slots)?;
        // An authored cadence or `labels.values` pins its labels: no end point is named (`labels_unpinned`).
        let slots = if self.pinned() {
            slots
        } else {
            self.with_end_points(context, grained, slots, &ticks, plot.width)?
        };
        let labels = self.on_tick_labels(grained, &slots, plot)?;
        let gutter = gutter_of(&labels, plot.width, self.spill);
        Ok(Placement {
            ticks,
            labels,
            gutter,
            interval: false,
            title: None,
        })
    }

    /// An authored `labels.expr` words each tick on its own (`datum.value` the instant, `datum.label` the data grain's text), the one row
    /// under which the ladder's openers and context rows are gone.
    fn worded_by_expr(&self, context: &Context, grained: &Grained, slots: Vec<Slot>) -> Result<Vec<Slot>, Diagnostic> {
        let Some(expr) = &self.expr else { return Ok(slots) };
        let count = slots.len();
        slots
            .into_iter()
            .enumerate()
            .map(|(index, slot)| {
                let (y, m, d) = civil_from_days(slot.day.floor() as i64);
                // The quarter reads `Q1 2024` here, where the `time_unit: none` text is `2024 Q1`.
                let label = match grained.data {
                    TimeUnit::YearQuarter => format!("Q{} {y}", (m - 1) / 3 + 1),
                    data => none_label_text(context, y, m, d, data, None).map_err(diag::err_internal)?,
                };
                let text = crate::labels_expr::speak_instant(context, expr, slot.day * MS_PER_DAY, &label, index, count)?;
                Ok(Slot { rows: (text, String::new()), ..slot })
            })
            .collect()
    }

    /// Whether the ladder lands on the data's own grain, which ticks every bucket. One bucket has no extent to tick or
    /// measure against: the axis (`label_extent` is `None`) labels the openers it holds and d3
    /// centers them, so no
    /// native tick, no clip.
    fn native(&self, grained: &Grained) -> bool {
        let Grained { data, cadence, raw, .. } = grained;
        let one = self.extent.1 <= self.extent.0;
        *raw || !one && cadence.visibility == *data && cadence.year_step == 1 && cadence.format == *data
    }

    /// Whether a bar's thinned axis draws its tick marks under the labels it paints alone, whatever the theme says
    /// of ticks (`TemporalXAxis::tick_under_labels`): bars sized by a calendar grain, no authored count, and a ladder thinner than it.
    pub(crate) fn ticks_under_labels(&self) -> bool {
        self.labels.spans_buckets && self.labels.tick_count.is_none() && self.grained.as_ref().is_some_and(|grained| !self.native(grained))
    }

    /// The ticks and the labels on them, before the end points. The native cadence ticks every
    /// bucket of the data's grain, a week's tick and its label standing on the week's first day; any
    /// other cadence ticks its openers, a week's raw date when the labels name a coarser period.
    /// An opener the data's span does not hold has no tick (`drop_off_domain_openers`).
    fn tick_slots(&self, context: &Context, grained: &Grained) -> Result<(Vec<f64>, Vec<Slot>), Diagnostic> {
        let Grained {
            data,
            fiscal_start,
            span,
            cadence,
            raw,
        } = grained;
        let (lo, hi) = self.extent;
        let words = self.labels.words();
        let one = hi <= lo;
        let native = self.native(grained);
        // A bar's or scatter's authored cadence ticks only where the ladder lands on the data's own grain; a thinner
        // ladder labels its own openers whatever the cadence (`TemporalXAxis::resolve`'s `native` arm). A line's axis
        // ticks the cadence either way, and an authored count over an authored domain ticks that domain.
        let counted_domain = self.authored_domain && matches!(self.cadence, Some(AuthoredTickCadence::Count(_) | AuthoredTickCadence::UncappedCount(_)));
        if let Some(cadence) = self.cadence.filter(|_| native || self.is_line() || counted_domain) {
            // A bar's authored cadence ticks over the rows' own dates, so no tick stands past
            // the last bucket's start though the marks span to its end; an authored domain is the scale's own span.
            let last = span.last().map_or(hi, |&(y, m, d)| days_from_civil(y, m, d) as f64);
            let ticks = cadence
                .bucketed_ticks(context, *data, (lo, if self.labels.spans_buckets && !self.authored_domain { hi.min(last) } else { hi }))
                .map_err(Diagnostic::refused)?;
            let slots = self.authored_slots(context, grained, &ticks)?;
            return Ok((ticks, slots));
        }
        if native {
            let ticks = interval_instants(context, native_tick_interval(*data), lo, hi, None)
                .map_err(Diagnostic::refused)?;
            let slots = ticks
                .iter()
                .enumerate()
                .map(|(k, &day)| {
                    let rows = if *raw {
                        self.raw_rows(context, day, *data)?
                    } else {
                        let date = civil_from_days(day as i64);
                        label_rows(context, date, cadence.format, k == 0, *fiscal_start, &words)?
                    };
                    Ok(Slot { day, rows, edge: false })
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            return Ok((ticks, slots));
        }
        let mut slots = Vec::new();
        for (at, rows) in labeled(context,
            span,
            *data,
            cadence,
            *fiscal_start,
            &self.labels.crowding,
            &words,
        )? {
            let (y, m, d) = span[at];
            // The span's date is its bucket's start, except a week's, which keeps the weekday the
            // rows are on: it floors only for a week-visibility cadence, which is always
            // the native one above (`label_raw_openers`, `line/layout.rs:2804`).
            let day = days_from_civil(y, m, d) as f64;
            if one || (lo..=hi).contains(&day) {
                slots.push(Slot { day, rows, edge: false });
            }
        }
        Ok((slots.iter().map(|s| s.day).collect(), slots))
    }

    /// The labels on an authored cadence's ticks (`interval_tick_labels`): a tick speaks because its own
    /// date opens a label period, never because a row sits on it. The anchor, which carries the year
    /// context, is the tick on the first opener of the data's span when the labels name a coarser
    /// period than the data (the first tick otherwise). Only the years divisible by the cadence's year step speak.
    fn authored_slots(&self, context: &Context, grained: &Grained, ticks: &[f64]) -> Result<Vec<Slot>, Diagnostic> {
        let Grained {
            data,
            fiscal_start,
            span,
            cadence,
            raw,
            ..
        } = grained;
        if *raw {
            return ticks
                .iter()
                .map(|&day| Ok(Slot { day, rows: self.raw_rows(context, day, *data)?, edge: false }))
                .collect();
        }
        // `anchor_formats`: the data grain's own `utcFormat` pattern, a week comparing as `%Y-%U`.
        let locale = &context.time_locale;
        let spec = match data {
            TimeUnit::Year => "%Y",
            TimeUnit::YearQuarter | TimeUnit::YearMonth => "%Y-%m",
            TimeUnit::YearWeek => "%Y-%U",
            TimeUnit::YearMonthDate => "%Y-%m-%d",
        };
        let key = |(y, m, d): Date| {
            let ms = days_from_civil(y, m, d) as f64 * MS_PER_DAY;
            d3rs::time_format::format(spec, ms, 0.0, locale).map_err(diag::err_internal)
        };
        let anchor = if cadence.visibility == *data {
            None
        } else {
            let first = span
                .iter()
                .find(|&&(y, m, d)| is_opener(y, m, d, *data, cadence.visibility, *fiscal_start))
                .unwrap_or(&span[0]);
            Some(key(*first)?)
        };
        let mut slots = Vec::new();
        for (k, &day) in ticks.iter().enumerate() {
            let date = civil_from_days(day.floor() as i64);
            if date.0 % cadence.year_step != 0 {
                continue;
            }
            let anchored = match &anchor {
                Some(anchor) => key(date)? == *anchor,
                None => k == 0,
            };
            if anchored || opens_label_period(date.0, date.1, date.2, *data, cadence.visibility, *fiscal_start) {
                let rows = label_rows(context,
                    date,
                    cadence.format,
                    anchored,
                    *fiscal_start,
                    &self.labels.words(),
                )?;
                slots.push(Slot { day, rows, edge: false });
            }
        }
        Ok(slots)
    }

    /// What Vega paints at a tick of a `labels.time_unit: none` axis: one row, the author's format
    /// or the grain's own default text.
    fn raw_rows(&self, context: &Context, day: f64, data: TimeUnit) -> Result<Rows, Diagnostic> {
        let (y, m, d) = civil_from_days(day.floor() as i64);
        let words = self.labels.words();
        let text = none_label_text(context, y, m, d, data, words.format).map_err(diag::err_internal)?;
        Ok((cased(words.case, &text)?, String::new()))
    }

    /// The width a text advances, uncut, as painted: ink and positions.
    pub(super) fn advance(&self, text: &str) -> Result<f64, Diagnostic> {
        Ok(self
            .book
            .run(text, &self.labels.font)
            .map_err(diag::err_internal)?
            .advance)
    }

    /// An end-point label's row as the clearance reads it.
    fn end_point_width(&self, text: &str) -> Result<f64, Diagnostic> {
        decision_width(self.book, text, &self.labels.font)
    }

    /// The data's first and last points are named at the plot's edges when each has room beside the label
    /// it neighbors ([`edge_clear`]: row one against the nearest label, the context row against the
    /// nearest label that has one). The first takes the context row, and the month, the first tick's label would
    /// have carried for being first; a month or coarser that repeats its outermost tick's name is not repeated.
    pub(super) fn with_end_points(
        &self, context: &Context,
        grained: &Grained,
        mut slots: Vec<Slot>,
        ticks: &[f64],
        width: f64,
    ) -> Result<Vec<Slot>, Diagnostic> {
        let (lo, hi) = self.extent;
        if hi <= lo || ticks.len() < 2 || slots.is_empty() {
            return Ok(slots);
        }
        let Grained {
            fiscal_start,
            cadence,
            ..
        } = grained;
        let point = |day: f64, first: bool| {
            label_rows(context,
                civil_from_days(day.floor() as i64),
                cadence.format,
                first,
                *fiscal_start,
                &self.labels.words(),
            )
        };
        // The last label is one more tick on the cadence's grid: the period holding the data's last day, at its start.
        let (y, m, d) = ::bind::temporal::floor_to_bucket_start(civil_from_days(hi.floor() as i64), cadence.format, *fiscal_start);
        let last_day = days_from_civil(y, m, d) as f64;
        let (first, last) = (point(lo, true)?, point(last_day, false)?);
        let first_context = std::mem::take(&mut slots[0].rows.1);
        let handed_over = first_context == first.1;
        if !handed_over {
            slots[0].rows.1.clone_from(&first_context);
        }
        // On a fiscal board the first tick's label named its month only for being first: beside a named first point
        // it reads as any other tick of its day does.
        let first_tick = slots[0].rows.0.clone();
        if handed_over && point(slots[0].day, true)?.0 == first_tick {
            slots[0].rows.0 = point(slots[0].day, false)?.0;
        }
        let widths = |rows: &Rows| -> Result<(f64, f64), Diagnostic> {
            let context = if rows.1.is_empty() {
                0.0
            } else {
                self.end_point_width(&rows.1)?
            };
            Ok((self.end_point_width(&rows.0)?, context))
        };
        let frac = |day: f64| (day - lo) / (hi - lo);
        let tick_fracs: Vec<f64> = ticks.iter().map(|&day| frac(day)).collect();
        let slot_widths = slots
            .iter()
            .map(|s| widths(&s.rows))
            .collect::<Result<Vec<_>, _>>()?;
        let (first_w, last_w) = (widths(&first)?, widths(&last)?);
        let end = slots.len() - 1;
        let clear = |inset: f64, w: f64, beside: Option<(f64, f64)>, pitch: f64| edge_clear(width, (inset, w), beside, pitch);
        let last_inset = 1.0 - frac(last_day);
        let n = tick_fracs.len();
        let (head_pitch, tail_pitch) = (
            tick_fracs[1] - tick_fracs[0],
            tick_fracs[n - 1] - tick_fracs[n - 2],
        );
        let row_one = |k: usize| (frac(slots[k].day), slot_widths[k].0);
        let context_of = |k: usize| (frac(slots[k].day), slot_widths[k].1);
        let has_context = |&k: &usize| !slots[k].rows.1.is_empty();
        let first_fits = clear(0.0, first_w.0, Some(row_one(0)), head_pitch);
        let last_fits = last_day > slots[end].day && clear(
            last_inset,
            last_w.0,
            Some((1.0 - row_one(end).0, row_one(end).1)),
            tail_pitch,
        );
        let first_context_fits = clear(
            0.0,
            first_w.1,
            (0..slots.len()).find(has_context).map(context_of),
            head_pitch,
        );
        let last_context_fits = clear(
            last_inset,
            last_w.1,
            (0..slots.len())
                .rev()
                .find(has_context)
                .map(context_of)
                .map(|(at, w)| (1.0 - at, w)),
            tail_pitch,
        );
        let names_period = super::rank(cadence.format) >= super::rank(TimeUnit::YearMonth);
        let first_repeats = names_period && first.0 == slots[0].rows.0;
        let last_repeats = names_period && last.0 == slots[end].rows.0;
        if first_fits && first_context_fits && !first_repeats {
            slots.insert(
                0,
                Slot {
                    day: lo,
                    rows: first,
                    edge: true,
                },
            );
        } else if handed_over {
            slots[0].rows = (first_tick, first_context);
        }
        if last_fits && last_context_fits && !last_repeats {
            slots.push(Slot {
                day: last_day,
                rows: last,
                edge: true,
            });
        }
        Ok(slots)
    }

    /// Places each label: flat it anchors on its tick and flushes to an edge within a pixel; turned
    /// by the cadence's tilt it takes Vega-Lite's anchor for that angle, a steep one (90 degrees or
    /// more) printing its context inline. Vega's parity pass runs over the boxes
    /// measured by `text_ink`, the drawn ink being the face's own lines (quirk class Q2d).
    pub(super) fn on_tick_labels(
        &self,
        grained: &Grained,
        slots: &[Slot],
        plot: Size,
    ) -> Result<Vec<PlacedLabel>, Diagnostic> {
        let width = plot.width;
        let (lo, hi) = self.extent;
        let cadence = &grained.cadence;
        let angle = cadence.angle;
        let steep = angle.abs() >= 90.0;
        let super::TimeLabels {
            font,
            limit,
            offset,
            min_gap,
            ..
        } = self.labels;
        let line = self.ascent + self.descent;
        let mut placed = Vec::new();
        let mut vega = Vec::new();
        let mut painted = Vec::new();
        for slot in slots {
            let (row1, row2) = &slot.rows;
            let inline = || match cadence.format {
                TimeUnit::YearWeek | TimeUnit::YearMonthDate => format!("{row1} {row2}"),
                _ => format!("{row2} {row1}"),
            };
            let (rows, row1) = match (steep, row2.is_empty()) {
                (true, false) => (1, inline()),
                (_, empty) => (if empty { 1 } else { 2 }, row1.clone()),
            };
            let widest = |measure: &dyn Fn(&str) -> Result<f64, Diagnostic>| {
                let context = if row2.is_empty() { 0.0 } else { measure(row2)? };
                Ok::<_, Diagnostic>(measure(&row1)?.max(context).min(limit))
            };
            let ink_width = widest(&|t| self.advance(t))?;
            let verdict_width = widest(&|t| parity_advance(self.book, t, &self.labels.font))?;
            let frac = if hi <= lo {
                0.5
            } else {
                (slot.day - lo) / (hi - lo)
            };
            let x = self.x_of(slot.day, width);
            let anchor = if angle == 0.0 {
                // A dropped grain's axis is a bare one: it flushes on the fraction of the whole plot
                // (`bare_label_anchor`).
                let align = if self.dropped.is_some() {
                    flush_align(frac * width, width, self.labels.crowding.flush)
                } else {
                    self.range_align(frac, width)
                };
                (align, Baseline::Top)
            } else {
                self.tilt_anchor(angle)
            };
            let cut = |text: &str| -> Result<String, Diagnostic> {
                measure::fit::truncate(text, limit, |t| self.book.advance(t, &font)).map_err(diag::err_internal)
            };
            let text = if rows == 2 {
                format!("{}\n{}", cut(&row1)?, cut(row2)?)
            } else {
                cut(&row1)?
            };
            let boxes = tilted(anchor, angle, x, (offset, plot.height), (font.size, line), rows, (ink_width, verdict_width));
            let mut widths = vec![self.advance(&row1)?.min(limit)];
            if rows == 2 {
                widths.push(self.advance(row2)?.min(limit));
            }
            vega.push(boxes.vega);
            // A second row stands under its neighbors' first, so only the first row's paint can meet theirs.
            let first = widths[0];
            painted.push(tilted(anchor, angle, x, (offset, plot.height), (font.size, line), rows, (first, first)).vega);
            placed.push(PlacedLabel {
                text,
                rows: widths,
                day: slot.day,
                x,
                y: offset,
                align: boxes.align,
                baseline: boxes.baseline,
                angle,
                visible: true,
                span: (slot.day, if slot.edge { slot.day } else { f64::INFINITY }),
                ink: boxes.ink,
                space: boxes.space,
            });
        }
        // A bare axis also thins what still collides once the ladder has tried every strategy
        // (`bare_label_layout`).
        let thin = cadence.parity
            || self.dropped.is_some_and(|dropped| dropped.thins)
            || self.dropped.is_some()
                && cadence.collision.is_some()
                && self.labels.crowding.skip;
        // A dropped grain's ticks are not the ladder's, so its verdict says nothing about them: flat labels also thin
        // where their paint overlaps. A turned label's box overlaps its neighbor's where the text does not.
        let touching = self.dropped.is_some()
            && self.labels.crowding.skip
            && angle == 0.0
            && painted.windows(2).any(|pair| close(&pair[0], &pair[1], 0.0));
        let shown = if thin {
            parity_visible(&vega, min_gap)
        } else if touching {
            thin_around_ends(&painted, &slots.iter().map(|slot| slot.edge).collect::<Vec<_>>(), min_gap)
        } else {
            vec![true; placed.len()]
        };
        for (label, keep) in placed.iter_mut().zip(shown) {
            label.visible = keep;
        }
        for label in &mut placed {
            label.visible &= self.is_listed(label.day);
        }
        Ok(placed)
    }
}

/// A label's boxes on one anchor.
pub(super) struct Tilted {
    pub align: Align,
    pub baseline: Baseline,
    pub ink: Bounds,
    pub space: Bounds,
    pub vega: Bounds,
}

/// A label's boxes on its anchor (Vega-Lite's for a turned label, [`TimeAxis::tilt_anchor`]), turned about the tick by `angle`. The ink is
/// the painted run (`ink_width`), the parity box the one Vega measures (`verdict_width`); `offset` is the label row below the
/// plot's bottom edge, `plot_height` the plot's.
// The box sits in the plot's frame, the row `offset` below its bottom edge, and turns about that
// anchor with
// `vega_bounds::Bounds::rotate`'s arithmetic; a gap that ties the separation is decided by its rounding.
pub(super) fn tilted(anchor: (Align, Baseline), angle: f64, x: f64, (offset, plot_height): (f64, f64), (font_size, line): (f64, f64), rows: usize, (ink_width, verdict_width): (f64, f64)) -> Tilted {
    let (align, baseline) = anchor;
    let across = |w: f64| match align {
        Align::Left => (x, x + w),
        Align::Center => (x - w / 2.0, x + w / 2.0),
        Align::Right => (x - w, x),
    };
    let (x1, x2) = across(ink_width);
    let top = offset
        - line
            * match baseline {
                Baseline::Top => 0.0,
                Baseline::Middle => 0.5,
                Baseline::Bottom => 1.0,
            };
    let flat = Bounds { x1, y1: top, x2, y2: top + rows as f64 * line };
    Tilted {
        align,
        baseline,
        ink: if angle == 0.0 { flat } else { flat.transformed(&Transform::Rotate { deg: angle, about: Some((x, offset)) }.affine()) },
        space: vega_space((x1, x2), (x, offset), baseline, font_size, rows, angle),
        vega: vega_space(across(verdict_width), (x, plot_height + offset), baseline, font_size, rows, angle),
    }
}
