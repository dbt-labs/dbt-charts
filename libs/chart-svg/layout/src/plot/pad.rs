//! `autosize: pad`, the sizing a plot takes when a strip floats around it: the plot keeps its view
//! and each margin is the ink reach past it, rounded up, so the canvas grows around the plot
//! (`vega_fit::pad_plot`). A board's slot is the target in both directions: the first pass's overshoot
//! is taken off the view's width and the plot is padded again (`support_table_width_correction`,
//! `layout_sizing.py::_make_data_aware_height_provider`), and a canvas that overshoots its slot's height
//! is drawn again that much shorter at the width the first render settled on (`support_table_height_correction`,
//! `_align_cols_heights`); [`view_height_in_slot`] decides which render a card keeps.

use crate::geom::{Insets, Rect, Size};
use crate::plot::constants::SUPPORT_TABLE_PLOT_WIDTH_FLOOR_RATIO;
use diagnostic::Diagnostic;

/// A padded plot: the plot box in the canvas, the canvas, and the whole-pixel margins around the plot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Padded {
    pub plot: Rect,
    pub canvas: Size,
    pub margins: Insets,
}

/// What stands past a plot: the `ink` its marks and axes reach, which a margin rounds up, and the `bottom_box` a strip below
/// the plot holds on the bottom margin as laid, unrounded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reach {
    pub ink: Insets,
    pub bottom_box: f64,
}

/// One pad pass: a plot of `view`, `padding` outside it, the ceiled `reach` between.
fn pass(view: Size, padding: Insets, reach: &mut impl FnMut(Size) -> Result<Reach, Diagnostic>) -> Result<Padded, Diagnostic> {
    let Reach { ink, bottom_box } = reach(view)?;
    let margins = Insets { top: ink.top.max(0.0).ceil(), right: ink.right.max(0.0).ceil(), bottom: ink.bottom.max(0.0).ceil().max(bottom_box), left: ink.left.max(0.0).ceil() };
    let canvas = Size { width: (padding.left + margins.left + view.width + margins.right + padding.right).ceil(), height: padding.top + margins.top + view.height + margins.bottom + padding.bottom };
    Ok(Padded { plot: Rect { x: padding.left + margins.left, y: padding.top + margins.top, width: view.width, height: view.height }, canvas, margins })
}

/// `support_table_width_correction` (`layout_sizing.py`'s width correction, [`overshoot_correction`]) for a render that wore a
/// support table: where the category axis is vertical (a horizontal bar's column block) the corrected width must leave the
/// plot [`SUPPORT_TABLE_PLOT_WIDTH_FLOOR_RATIO`] of the card, or the card is a missing chart, not a squeezed one: production's
/// error, in its words.
pub fn support_table_width_correction(chart_id: &str, category_axis_vertical: bool, width: f64, actual_width: f64) -> Result<Option<f64>, String> {
    let Some(would_be_width) = overshoot(width, actual_width) else {
        return Ok(None);
    };
    let floor_px = width * SUPPORT_TABLE_PLOT_WIDTH_FLOOR_RATIO;
    if category_axis_vertical && would_be_width < floor_px {
        return Err(format!(
            "chart {chart_id:?}: attaching support_table leaves the plot an \
             estimated {would_be_width:.0}px wide on a {width:.0}px card, below \
             the {floor_px:.0}px floor it needs to stay readable. A plot this \
             narrow is a missing chart, not a squeezed one, and would paint \
             values beside nothing. Drop a support_table column, widen the \
             card, or move the block to `position: right`."
        ));
    }
    Ok(overshoot_correction(width, actual_width))
}

/// `support_table_width_correction` and `support_table_height_correction` (`layout_sizing.py`): a canvas whose `actual`
/// size overshoots the `target` it was asked for is drawn again at the target less the overshoot, floored at a pixel.
/// `None` when it does not overshoot. One law for both directions; chart-renderer's sizing imports it.
pub fn overshoot_correction(target: f64, actual: f64) -> Option<f64> {
    overshoot(target, actual).map(|corrected| corrected.max(1.0))
}

/// The target less what `actual` overshoots it by, unfloored (negative once the overshoot passes the target), `None`
/// when it does not overshoot: the width a horizontal bar's readability floor is checked against.
pub fn overshoot(target: f64, actual: f64) -> Option<f64> {
    let overhead = actual - target;
    (overhead > 0.0).then_some(target - overhead)
}

/// The plot padded to land on `cell`'s width: laid out at the cell's size, then again at the cell's width less what
/// the first pass overshot it by, the height the cell's. `held` is the view width a render before this one settled
/// on, which the plot keeps without correcting it again. `floored` names the chart whose corrected width must leave
/// its plot the readability floor ([`support_table_width_correction`]): a horizontal bar's column block. `reach` is what
/// stands past a plot of the size it is given, unrounded.
pub fn pad(cell: Size, padding: Insets, held: Option<f64>, floored: Option<&str>, mut reach: impl FnMut(Size) -> Result<Reach, Diagnostic>) -> Result<Padded, Diagnostic> {
    let width = match held {
        Some(width) => width,
        None => {
            let canvas = pass(cell, padding, &mut reach)?.canvas.width;
            match floored {
                Some(chart_id) => support_table_width_correction(chart_id, true, cell.width, canvas)?,
                None => overshoot_correction(cell.width, canvas),
            }
            .unwrap_or(cell.width)
        }
    };
    pass(Size { width, height: cell.height }, padding, &mut reach)
}

/// A plot a render settled on: its canvas height and the view width it kept.
pub type Settled = (f64, f64);

/// The plot height a strip card draws at in a slot `slot` tall, and the view width it holds there. `settle_at(height,
/// held)` is the canvas height and view width a plot of that height pads to, its width corrected unless `held`
/// (`render_fitted_with_payload`). A card drawn at `target` that overshoots it is drawn again, shorter by the
/// overshoot, at the width the first render settled on. A card keeps its `natural` render while the slot holds the
/// canvas it measured to within a pixel, and is drawn at the slot's height otherwise. A card in a `cols` row is first
/// fixed at its natural canvas (`fix_slot_heights`), and that render is kept while the row's height holds its
/// corrected canvas to within a pixel (`_align_cols_heights`).
pub fn view_height_in_slot(natural: f64, slot: f64, in_cols: bool, mut settle_at: impl FnMut(f64, Option<f64>) -> Result<Settled, Diagnostic>) -> Result<Settled, Diagnostic> {
    let natural_settled = settle_at(natural, None)?;
    let drawn_at = |settle_at: &mut dyn FnMut(f64, Option<f64>) -> Result<Settled, Diagnostic>, target: f64| -> Result<Settled, Diagnostic> {
        let (canvas, width) = settle_at(target, None)?;
        Ok((overshoot_correction(target, canvas).unwrap_or(target), width))
    };
    if in_cols {
        let fixed = drawn_at(&mut settle_at, natural_settled.0)?;
        if (settle_at(fixed.0, Some(fixed.1))?.0 - slot).abs() < 1.0 {
            return Ok(fixed);
        }
        return drawn_at(&mut settle_at, slot);
    }
    if (natural_settled.0 - slot).abs() >= 1.0 {
        return drawn_at(&mut settle_at, slot);
    }
    Ok((overshoot_correction(slot, natural_settled.0).unwrap_or(natural), natural_settled.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Insets = Insets { top: 0.0, right: 0.0, bottom: 0.0, left: 0.0 };

    /// Each case: the cell, the padding, a constant reach, and the plot and canvas it pads to.
    #[test]
    fn the_width_overshoot_of_the_first_pass_comes_off_the_view() {
        let cases = [
            ("no ink: the padding is the width overshoot, and the height grows", Size { width: 400.0, height: 300.0 }, Insets { top: 10.0, right: 10.0, bottom: 10.0, left: 10.0 }, NONE, (380.0, 300.0, 400.0, 320.0)),
            ("ink is ceiled", Size { width: 400.0, height: 300.0 }, NONE, Insets { top: 4.2, right: 0.0, bottom: 0.0, left: 30.5 }, (369.0, 300.0, 400.0, 305.0)),
        ];
        for (name, cell, padding, reach, (plot_w, plot_h, canvas_w, canvas_h)) in cases {
            let padded = pad(cell, padding, None, None, |_| Ok(Reach { ink: reach, bottom_box: 0.0 })).unwrap();
            assert_eq!((padded.plot.width, padded.plot.height, padded.canvas.width, padded.canvas.height), (plot_w, plot_h, canvas_w, canvas_h), "{name}");
        }
    }

    /// Each case: the target, the actual size, and the size it is drawn at again.
    #[test]
    fn an_overshoot_is_taken_off_the_target_and_floored_at_a_pixel() {
        let cases = [
            ("no overhead", 400.0, 400.0, None),
            ("negative overhead", 400.0, 380.0, None),
            ("shrinks by the overhead", 400.0, 460.0, Some(340.0)),
            ("floors at a pixel", 100.0, 5000.0, Some(1.0)),
        ];
        for (name, target, actual, drawn) in cases {
            assert_eq!(overshoot_correction(target, actual), drawn, "{name}");
        }
    }

    /// Each case: the natural plot height, the slot, the constant overhead, and the height the card draws at (outside a `cols` row).
    #[test]
    fn a_strip_card_draws_at_the_height_the_slot_and_its_overshoot_leave() {
        let cases = [
            ("a slot that holds the natural canvas keeps the natural render", 400.0, 504.0, 104.0, 400.0),
            ("a canvas half a pixel over the slot is drawn again at the slot less the overshoot, as production writes it", 400.0, 503.5, 104.0, 503.0),
            ("a slot a pixel over the canvas keeps it", 400.0, 504.5, 104.0, 400.0),
            ("a taller slot draws fresh at the slot, less the overhead", 400.0, 732.0, 104.0, 628.0),
            ("a shorter slot draws fresh at the slot, less the overhead", 400.0, 300.0, 104.0, 196.0),
            ("a slot under the overhead floors at a pixel", 400.0, 50.0, 104.0, 1.0),
        ];
        for (name, natural, slot, overhead, drawn) in cases {
            assert_eq!(view_height_in_slot(natural, slot, false, |view, _| Ok((view + overhead, 500.0))).unwrap().0, drawn, "{name}");
        }
        let in_cols = |slot: f64| view_height_in_slot(400.0, slot, true, |view, _| Ok((view + 104.0, 500.0))).unwrap().0;
        assert_eq!(in_cols(732.0), 628.0, "a `cols` card in a taller row is drawn at the row's height, less the overhead");
        assert_eq!(in_cols(504.0), 400.0, "a `cols` card at its natural canvas keeps the fixed render");
        let third = 500.0 + 1.0 / 3.0;
        let (fixed, _) = view_height_in_slot(third - 104.0, third, true, |view, _| Ok((view + 104.0, 500.0))).unwrap();
        assert_eq!(fixed + 104.0, third + 5.684341886080802e-14, "a fractional canvas lands a bit off where the fixed render put it");
    }

    /// A y gutter that widens with the plot's height: the shorter render keeps the width the first render corrected to, and
    /// does not correct again at its own height.
    #[test]
    fn the_height_corrected_render_keeps_the_width_of_the_first() {
        let settle = |height: f64, held: Option<f64>| Ok((height + 100.0, held.unwrap_or(1000.0 - height / 2.0)));
        let (height, width) = view_height_in_slot(400.0, 732.0, false, settle).unwrap();
        assert_eq!((height, width), (632.0, 1000.0 - 732.0 / 2.0));
    }

    #[test]
    fn a_held_width_is_not_corrected_again() {
        let cell = Size { width: 400.0, height: 300.0 };
        let padding = Insets { top: 0.0, right: 10.0, bottom: 0.0, left: 10.0 };
        assert_eq!(pad(cell, padding, Some(250.0), None, |_| Ok(Reach { ink: NONE, bottom_box: 0.0 })).unwrap().plot.width, 250.0);
        assert_eq!(pad(cell, padding, None, None, |_| Ok(Reach { ink: NONE, bottom_box: 0.0 })).unwrap().plot.width, 380.0);
    }

    #[test]
    fn a_view_never_shrinks_below_a_pixel() {
        let padded = pad(Size { width: 100.0, height: 100.0 }, NONE, None, None, |_| Ok(Reach { ink: Insets { top: 500.0, right: 500.0, bottom: 500.0, left: 500.0 }, bottom_box: 0.0 })).unwrap();
        assert_eq!((padded.plot.width, padded.plot.height), (1.0, 100.0));
    }

    /// A strip's box holds the bottom margin as laid; ink under it rounds up.
    #[test]
    fn a_bottom_box_is_held_unrounded_and_ink_past_it_is_ceiled() {
        let cell = Size { width: 400.0, height: 300.0 };
        let pad_at = |ink: f64, bottom_box: f64| pad(cell, NONE, Some(400.0), None, |_| Ok(Reach { ink: Insets { bottom: ink, ..NONE }, bottom_box })).unwrap().canvas.height;
        assert_eq!(pad_at(10.2, 40.5), 340.5);
        assert_eq!(pad_at(50.2, 40.5), 351.0);
    }

    #[test]
    fn a_support_table_width_correction_floors_a_column_block_card_and_shrinks_a_row_strip_card() {
        assert_eq!(support_table_width_correction("x", true, 400.0, 460.0).unwrap(), Some(340.0), "clears the floor");
        let err = support_table_width_correction("narrow_chart", true, 400.0, 720.0).unwrap_err();
        assert!(err.contains("narrow_chart") && err.contains("below"), "{err}");
        let err = support_table_width_correction("wide_table", true, 100.0, 250.0).unwrap_err();
        assert!(err.contains("estimated -50px wide"), "{err}");
        assert_eq!(support_table_width_correction("x", false, 400.0, 720.0).unwrap(), Some(80.0), "a row strip reserves no width: no floor");
    }
}
