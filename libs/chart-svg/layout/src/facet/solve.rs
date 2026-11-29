//! Solving a composed facet against the box its card gives it.

use diagnostic::Diagnostic;
use scene::Node;

/// Production sizes a chart's box from a first render at the static estimate and keeps THAT render, so a
/// composite that overshoots the estimate by more than this is placed in a box exactly as tall as its
/// own canvas.
pub const SIZING_CLAMP_PX: f64 = 2.0;
/// A faceted card's box (`_fix_slot_heights_in_tree`): `drawn(height, sizing)` draws the card at `height` and returns it with
/// its canvas height. A sizing render at the `natural` estimate that overshoots it by more than [`SIZING_CLAMP_PX`] keeps
/// its own canvas as the box, drawn again at that height; a card whose `slot` is not that box draws again at the slot.
pub fn fit_box<T>(natural: f64, slot: Option<f64>, mut drawn: impl FnMut(f64, bool) -> Result<(T, f64), Diagnostic>) -> Result<T, Diagnostic> {
    let measured = drawn(natural, true)?;
    let kept = if measured.1 - natural > SIZING_CLAMP_PX { measured.1 } else { natural };
    let boxed = if kept == natural { measured } else { drawn(kept, false)? };
    match slot {
        Some(height) if (boxed.1 - height).abs() >= 1.0 => Ok(drawn(height, false)?.0),
        _ => Ok(boxed.0),
    }
}

const MAX_SOLVES: usize = 24;

/// Composes the facet against `box_h` as the box the chart must fill. `compose_at(h)` composes with `h`
/// as the card height and returns the composite with its canvas height; it is first asked for `box_h`
/// itself. A render at the box height would overshoot again, so the target is solved back to the
/// estimate whose canvas lands on the box. A sizing render (`measuring`) measures the natural overshoot
/// and never solves.
pub fn solve_to_box(
    family: &str,
    box_h: f64,
    measuring: bool,
    mut compose_at: impl FnMut(f64) -> Result<(Node, f64), Diagnostic>,
) -> Result<Node, Diagnostic> {
    let (mut svg, mut canvas_h) = compose_at(box_h)?;
    if measuring || box_h <= 0.0 || canvas_h - box_h <= SIZING_CLAMP_PX {
        return Ok(svg);
    }
    // The canvas is a step function of the target (every ink term is
    // ceiled), so `target -= canvas - box` can straddle the box; walking the
    // integer targets down from the first clamp-exceeding one finds the
    // nearest estimate that lands exactly on it.
    // The step can jump over the box (a canvas just under it, then one just over), so
    // no estimate lands on it exactly: the tallest canvas that fits inside is the nearest.
    let mut nearest: Option<(f64, f64)> = None;
    for step in 0..MAX_SOLVES {
        let height = box_h - SIZING_CLAMP_PX - 1.0 - step as f64;
        (svg, canvas_h) = compose_at(height)?;
        if canvas_h == box_h {
            return Ok(svg);
        }
        if canvas_h < box_h && nearest.as_ref().is_none_or(|(best, _)| canvas_h > *best) {
            nearest = Some((canvas_h, height));
        }
    }
    match nearest {
        // Drawn again so the pass the fallback counts come from is the one returned.
        Some((_, height)) => Ok(compose_at(height)?.0),
        None => Err(format!(
            "{family}: no estimate within {MAX_SOLVES}px below the {box_h} box lands the composite canvas inside it (last {canvas_h})"
        )
        .into()),
    }
}
