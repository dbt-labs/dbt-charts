//! A time axis whose calendar grain was dropped (for the scaffold budget, or an authored
//! `time_unit: none`): the grain still settles how crowded the labels are, but the ticks are its
//! own. The curated ladder's labels stand at their dates when the axis keeps it
//! (`keeps_dropped_grain_ladder`); otherwise d3's rung and multi-scale text, as a continuous axis over no
//! grain. Beside either, the data's end points are named where there is room (`with_end_points`).

use bind::context::Context;
use diagnostic::Diagnostic;
use d3rs::calendar::days_from_civil;

use super::on_ticks::Slot;
use super::{Grained, Placement, TimeAxis};
use crate::geom::Size;
use crate::plot::time_cadence::labeled;
use crate::time_labels::ladder_tick;

impl TimeAxis<'_> {
    /// The ticks and labels of a dropped-grain axis `plot` across.
    pub(super) fn place_dropped(
        &self, context: &Context,
        grained: &Grained,
        ladder: bool,
        plot: Size,
    ) -> Result<Placement, Diagnostic> {
        let (ticks, slots) = if ladder {
            self.ladder_slots(context, grained)?
        } else {
            self.d3_slots(context, plot.width)?
        };
        // An authored cadence pins the labels (`labels_unpinned`).
        let slots = if self.pinned() {
            slots
        } else {
            self.with_end_points(context, grained, slots, &ticks, plot.width)?
        };
        let labels = self.on_tick_labels(grained, &slots, plot)?;
        let gutter = super::gutter_of(&labels, plot.width, self.spill);
        Ok(Placement {
            ticks,
            labels,
            gutter,
            interval: false,
            title: None,
        })
    }

    /// The curated ladder's labels at the dates that open them (`ladder_bare_ticks`).
    fn ladder_slots(&self, context: &Context, grained: &Grained) -> Result<(Vec<f64>, Vec<Slot>), Diagnostic> {
        let Grained {
            data,
            fiscal_start,
            span,
            cadence,
            ..
        } = grained;
        let mut slots = Vec::new();
        for (at, rows) in labeled(context,
            span,
            *data,
            cadence,
            *fiscal_start,
            &self.labels.crowding,
            &self.labels.words(),
        )? {
            let (y, m, d) = span[at];
            if let Some((day, _)) = ladder_tick(at, days_from_civil(y, m, d) as f64, self.extent) {
                slots.push(Slot { day, rows, edge: false });
            }
        }
        Ok((slots.iter().map(|s| s.day).collect(), slots))
    }

    /// d3's ticks over the extent, each in d3's multi-scale text.
    fn d3_slots(&self, context: &Context, width: f64) -> Result<(Vec<f64>, Vec<Slot>), Diagnostic> {
        let slots: Vec<Slot> = self
            .plain_ticks(context, &self.instants(context, width)?)?
            .into_iter()
            .map(|t| Slot {
                day: t.day,
                rows: (t.row1, t.row2.unwrap_or_default()),
                edge: false,
            })
            .collect();
        Ok((slots.iter().map(|s| s.day).collect(), slots))
    }
}
