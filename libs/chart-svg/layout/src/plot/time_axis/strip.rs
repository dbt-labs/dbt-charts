//! Where a support table's columns stand under a time axis: `strip_column` and `strip_labels`
//! (`line/layout.rs`). A bucket's column stands at the x of the label whose period holds it, aligned as that label is;
//! the buckets that keep a column are the first of each label's period.

use super::{Placement, TimeAxis};
use crate::plot::label::{flush_align, Align};
use crate::plot::support_table::{first_bucket_of_each_label, strip_column, strip_owners, Align as ColumnAlign, Column};
use diagnostic::{diag, Diagnostic};

impl TimeAxis<'_> {
    /// The column of each bucket standing at `days` on a plot `width` across, and the buckets that keep one (`None`
    /// keeps them all). A line (`by_labels` false) over an axis with no grain keeps every column centered on its bucket; any
    /// other mark's column stands at the label naming its period. `edge_half` is half the stroke of the rule a flushed label reaches to the outer edge of.
    pub fn strip_columns(&self, placement: &Placement, days: &[f64], width: f64, edge_half: f64, by_labels: bool) -> Result<(Vec<Column>, Option<Vec<bool>>), Diagnostic> {
        let inset = self.labels.inset;
        if !by_labels && (self.grained.is_none() || self.dropped.is_some()) {
            return Ok((days.iter().map(|&day| Column::centered(self.x_of(day, width))).collect(), None));
        }
        // A bar's bucket takes the fit-added end-point label standing on it as its period's name
        // (its last cell is drawn under it).
        let named: Vec<_> = placement.labels.iter().filter(|label| !label.text.starts_with('\n') && !label.text.is_empty() && (by_labels || label.span.0 < label.span.1)).collect();
        let spans: Vec<(f64, f64)> = named.iter().map(|label| if by_labels && label.span.0 == label.span.1 { (label.span.0, f64::INFINITY) } else { label.span }).collect();
        let owners = strip_owners(&spans, &days.iter().map(|&day| Some(day)).collect::<Vec<_>>());
        let columns = days
            .iter()
            .zip(&owners)
            .map(|(&day, owner)| match owner {
                Some(owner) => {
                    let label = named[*owner];
                    strip_column(label.x, column_align(label.align), label.angle, (!by_labels).then_some(edge_half))
                }
                None => {
                    let bucket_x = self.x_of(day, width);
                    Column { x: bucket_x, align: column_align(flush_align(bucket_x - inset.left, width - (inset.left + inset.right), self.labels.crowding.flush)) }
                }
            })
            .collect();
        Ok((columns, first_bucket_of_each_label(&owners)))
    }
}

fn column_align(align: Align) -> ColumnAlign {
    match align {
        Align::Left => ColumnAlign::Left,
        Align::Center => ColumnAlign::Center,
        Align::Right => ColumnAlign::Right,
    }
}

impl TimeAxis<'_> {
    /// How far the shown labels' ink reaches past the left and right edges of a plot `width` wide as a padded plot's fit
    /// counts it: each label's widest row, as the measurer reads it and capped at the limit,
    /// aligned on its x.
    pub fn strip_overhang(&self, placement: &Placement, width: f64) -> Result<(f64, f64), Diagnostic> {
        let (mut left, mut right) = (0.0_f64, 0.0_f64);
        for label in placement.labels.iter().filter(|label| label.visible) {
            let mut widest = 0.0_f64;
            for row in label.text.split('\n') {
                widest = widest.max(self.book.run(row, &self.labels.font).map(|run| run.advance).map_err(diag::err_internal)?);
            }
            let w = widest.min(self.labels.limit);
            let x1 = match label.align {
                Align::Left => label.x,
                Align::Center => label.x - w / 2.0,
                Align::Right => label.x - w,
            };
            left = left.max(-x1);
            right = right.max(x1 + w - width);
        }
        Ok((left, right))
    }
}
