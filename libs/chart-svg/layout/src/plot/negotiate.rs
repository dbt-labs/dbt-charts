//! The plot-box negotiation: what is left of a chart's cell for its plot once the
//! padding, the title, the reserved strips and the axis gutters take theirs.
//!
//! Strips (legend, endpoint rail, support table) are reserved at their own size.
//! Gutters depend on the plot they surround (a tick count by plot height, a
//! label tilt by plot width, an end label's overhang by its band), so the plot is
//! the fixed point of `plot = area − gutters(plot)`, with no rounding of a gutter
//! (quirk class Q2a: no bounded pass count, no ceil'd overhangs).

use diagnostic::Diagnostic;

use crate::geom::{Insets, Rect, Size};
use crate::plot::value_axis::ValueAxis;
use crate::title::TitleMetrics;

/// The plot is within this of its fixed point: half of print's 0.01 px grid, so the fixed point
/// could not draw differently.
const SETTLED: f64 = 0.005;

/// A gutter that is a contraction gives back at most this share of the plot's growth per step. The
/// reviewed slice 2a example hangs a label from a tick at a tenth of its domain and gives back 0.9;
/// 0.95 bounds it with margin. It is not a bound on every gutter: a label wider than the plot gives
/// back everything (slope 1) and a flush switch jumps. Those do not contract; [`negotiate`] gives
/// them production's three rounded passes.
const MAX_SLOPE: f64 = 0.95;

/// The plot has settled once no edge moves by more than this: a contraction of slope
/// [`MAX_SLOPE`] still has `step · slope / (1 − slope)` to go, which this keeps within [`SETTLED`].
const SETTLED_STEP: f64 = SETTLED * (1.0 - MAX_SLOPE) / MAX_SLOPE;

/// Production's padding passes (`AUTOSIZE_PADDING_PASSES`).
pub(crate) const PRODUCTION_PASSES: usize = 3;

/// The largest distance a first candidate can be from its fixed point: a card's width.
const MAX_OFFSET: f64 = 10_000.0;

/// More steps than it takes the error to shrink from [`MAX_OFFSET`] to [`SETTLED_STEP`] at
/// [`MAX_SLOPE`], and the gutters are not settling: a law bug, not an input.
fn max_steps() -> usize {
    ((SETTLED_STEP / MAX_OFFSET).ln() / MAX_SLOPE.ln()).ceil() as usize
}

/// The negotiated plot and the gutters around it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    pub plot: Rect,
    pub gutters: Insets,
}

/// The area the plot and its gutters share: the cell less `padding`, the title's
/// band and the reserved `strips`.
pub fn body(cell: Rect, padding: Insets, title: Option<&TitleMetrics>, strips: Insets) -> Rect {
    let inner = cell.inset(padding);
    let band = title.map_or(0.0, TitleMetrics::height);
    let below_title = inner.inset(Insets {
        top: band,
        ..Insets::ZERO
    });
    below_title.inset(strips)
}

/// The plot in `area`. `gutters` answers, for a candidate plot size, how far the
/// axes' ink reaches past each edge of the plot; ink inside an edge takes no
/// gutter. The first candidate is the whole area. A gutter wider than the area
/// leaves a plot of zero extent on that axis, drawn by production's passes below.
///
/// A gutter that jumps (a label flushing to an edge once it is within a pixel of it) or hands
/// back more than the plot's growth (a label wider than the plot) can have no fixed point. On
/// that path only, production's bounded rule is the law: three passes from the whole area, each
/// rounding the overhangs it measures up to whole pixels, the third drawn with its own margins
/// (`vega_fit::fit_passes`, `AUTOSIZE_PADDING_PASSES`). Plots that settle keep the unrounded
/// fixed point (quirk class Q2a).
pub fn negotiate(area: Rect, gutters: impl FnMut(Size) -> Result<Insets, Diagnostic>) -> Result<Fit, Diagnostic> {
    negotiate_from(area, Passes::Settle, gutters)
}

/// How a plot's gutters reach their size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Passes {
    /// The fixed point, where one settles.
    Settle,
    /// Production's three padding passes (`fit_from`: each side's overhang ceiled, the plot refit to it), the first measured
    /// at a plot of `start`, the whole view. A gutter that scales with the plot (bars hanging from a zero the scale leaves out)
    /// never settles, and a log axis's overlap pass alternates between two plots, so these passes are the law, not an
    /// approximation of a fixed point.
    Bounded { start: Size },
}

/// [`negotiate`] under `passes`.
pub fn negotiate_from(area: Rect, passes: Passes, mut gutters: impl FnMut(Size) -> Result<Insets, Diagnostic>) -> Result<Fit, Diagnostic> {
    let start = match passes {
        Passes::Settle => area.size(),
        Passes::Bounded { start } => start,
    };
    crate::plot::label_view::fit(area, start, &mut gutters, |gutters| match passes {
        Passes::Settle => settle(area, gutters),
        Passes::Bounded { start } => bounded(area, start, gutters),
    })
}

/// One of production's padding passes: the overhangs the axes reach at a plot of `size`, each ceiled, and the plot refit to them.
pub(crate) fn pass(area: Rect, size: Size, gutters: &mut impl FnMut(Size) -> Result<Insets, Diagnostic>) -> Result<Fit, Diagnostic> {
    let reach = gutters(size)?;
    let margins = Insets {
        top: reach.top.max(0.0).ceil(),
        right: reach.right.max(0.0).ceil(),
        bottom: reach.bottom.max(0.0).ceil(),
        left: reach.left.max(0.0).ceil(),
    };
    Ok(Fit { plot: area.inset(margins), gutters: margins })
}

/// [`PRODUCTION_PASSES`] padding passes, the first measured at a plot of `start`.
fn bounded(area: Rect, start: Size, gutters: &mut impl FnMut(Size) -> Result<Insets, Diagnostic>) -> Result<Fit, Diagnostic> {
    let mut fit = pass(area, start, gutters)?;
    for _ in 1..PRODUCTION_PASSES {
        fit = pass(area, fit.plot.size(), gutters)?;
    }
    Ok(fit)
}

fn settle(area: Rect, gutters: &mut impl FnMut(Size) -> Result<Insets, Diagnostic>) -> Result<Fit, Diagnostic> {
    match settled(area, gutters)? {
        Some(fit) => Ok(fit),
        None => bounded(area, area.size(), gutters),
    }
}

/// The fixed point of the gutters, or `None` where the plot never settles.
fn settled(area: Rect, gutters: &mut impl FnMut(Size) -> Result<Insets, Diagnostic>) -> Result<Option<Fit>, Diagnostic> {
    let mut plot = area;
    // A step is a function of the plot alone, so a plot seen before repeats its cycle forever.
    let mut seen = Vec::new();
    for _ in 0..max_steps() {
        if seen.contains(&plot) {
            break;
        }
        seen.push(plot);
        let reach = gutters(plot.size())?;
        let around = Insets {
            top: reach.top.max(0.0),
            right: reach.right.max(0.0),
            bottom: reach.bottom.max(0.0),
            left: reach.left.max(0.0),
        };
        // Gutters wider than the area clamp the plot to nothing, and a clamp settles any slope: that
        // is no fixed point. Skipping the settle here is intended: production's three passes are
        // the law in that case.
        if around.left + around.right > area.width || around.top + around.bottom > area.height {
            break;
        }
        let next = area.inset(around);
        let moved = [
            next.x - plot.x,
            next.y - plot.y,
            next.width - plot.width,
            next.height - plot.height,
        ];
        if moved.iter().all(|d| d.abs() <= SETTLED_STEP) {
            return Ok(Some(Fit {
                plot: next,
                gutters: around,
            }));
        }
        plot = next;
    }
    Ok(None)
}

/// Production's bounded rule: three passes from the whole area, each rounding the overhangs it measures up to whole
/// pixels. A gutter that reads the plot's size through placed text (a bar's annotation) settles on whichever pass
/// production stops at, not on the fixed point, so it is negotiated here.
pub fn rounded(area: Rect, gutters: impl FnMut(Size) -> Result<Insets, Diagnostic>) -> Result<Fit, Diagnostic> {
    negotiate_from(area, Passes::Bounded { start: area.size() }, gutters)
}

/// The times production fits a data-sized ladder's plot again after its first fit (`line/layout.rs`: `rungs_at`).
pub const RUNG_REFITS: usize = 4;

/// Production's fit of a plot whose ladder is chosen by its size: the passes run over the ladder chosen once at `length`, the card's
/// height; the ladder is then chosen again at the fitted plot's height and the passes run again, up to [`RUNG_REFITS`] more times,
/// until the ladder repeats. `gutters` measures the axes' ink with the axis it is given, pinned to the length its fit chose at.
///
/// Where the ladder never repeats, production draws the ladder its last fit measured, chosen at the plot height before: that axis
/// comes back beside the fit, and the drawn axis is that one, not the axis chosen at the plot it draws.
pub fn refit_rungs<'a>(
    axis: &ValueAxis<'a>,
    (area, start): (Rect, Size),
    mut gutters: impl FnMut(&ValueAxis<'a>, Size) -> Result<Insets, Diagnostic>,
) -> Result<(Fit, Option<ValueAxis<'a>>), Diagnostic> {
    let mut length = start.height;
    let mut refits = 0;
    loop {
        let pinned = axis.pinned_at(length);
        let fit = negotiate_from(area, Passes::Bounded { start }, |size| gutters(&pinned, size))?;
        if axis.rungs(length)? == axis.rungs(fit.plot.height)? {
            return Ok((fit, None));
        }
        if refits == RUNG_REFITS {
            return Ok((fit, Some(pinned)));
        }
        refits += 1;
        length = fit.plot.height;
    }
}
