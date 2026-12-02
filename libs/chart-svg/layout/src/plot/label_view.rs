//! The plot's scales and negotiated size as an authored axis `labels.expr` reads them (`scale('x')`, `width`, `range`, ...).
//!
//! Vega paints an axis's labels inside its autosize-fit loop, so an expression that reads the view sees the scales at the
//! plot size of the pass it runs in (`vega_fit.rs`, `AUTOSIZE_PADDING_PASSES`). [`replay`] plays that loop: one run to
//! collect the scales' domains and learn where the first fit starts, one run per padding pass, each fitting once from the
//! plot the pass before negotiated and showing its expressions that plot, and a last run pinned to the final pass's fit.
//! `negotiate_from` consults [`fit`] for every plot it negotiates, so the passes need no cooperation from the families.

use std::cell::RefCell;

use bind::bound::{Plane, Scale, ScaleKind};
use diagnostic::{diag, Diagnostic};

use crate::geom::{Insets, Rect, Size};
use crate::labels_expr::view::{self, Span};
use crate::plot::negotiate::{self, Fit, PRODUCTION_PASSES};

/// What the run in progress is doing to settle the plot the expressions read.
#[derive(Default)]
enum Mode {
    /// No expression reads the view: plots are negotiated as they are.
    #[default]
    Off,
    /// Collecting the scales; expressions that read the view see nothing yet.
    Discover,
    /// One padding pass, at the plot size the pass before negotiated.
    Measure(Size),
    /// The final run: each fit is the one the last padding pass negotiated, in call order.
    Draw(Vec<Fit>),
}

/// A fit the run asked for: where its first pass started and what it negotiated.
#[derive(Clone, Copy)]
struct Fitted {
    start: Size,
    fit: Fit,
}

#[derive(Default)]
struct Passes {
    mode: Mode,
    calls: Vec<Fitted>,
}

thread_local! {
    static PASSES: RefCell<Passes> = RefCell::new(Passes::default());
}

/// Whether an axis of `styles` authors a `labels.expr` that reads the plot's scales or label geometry.
pub(crate) fn reads(styles: &bind::bound::AxisStyles) -> bool {
    std::iter::once(&styles.x).chain(&styles.y).filter_map(|axis| axis.labels.as_ref()?.expr.as_deref()).any(|src| crate::labels_expr::Expr::parse(src).is_ok_and(|expr| expr.reads_view()))
}

fn begin(mode: Mode, plot: Size) {
    PASSES.with(|passes| *passes.borrow_mut() = Passes { mode, calls: Vec::new() });
    view::set_plot(plot.width, plot.height);
}

fn take_calls() -> Vec<Fitted> {
    PASSES.with(|passes| std::mem::take(&mut passes.borrow_mut().calls))
}

/// Runs `lay_out` the way Vega paints a chart whose expressions read the view. `pinned` is a plot box the caller fixed: it
/// is the one plot every expression sees, with no passes to play.
pub(crate) fn replay<T>(pinned: Option<Rect>, mut lay_out: impl FnMut() -> Result<T, Diagnostic>) -> Result<T, Diagnostic> {
    let _open = view::enter();
    let _passes = Closing;
    if let Some(plot) = pinned {
        begin(Mode::Off, plot.size());
        return lay_out();
    }
    view::set_discovering(true);
    begin(Mode::Discover, Size { width: 0.0, height: 0.0 });
    let discovered = lay_out();
    view::set_discovering(false);
    let calls = take_calls();
    let Some(first) = calls.first() else {
        discovered?;
        return Err(diag::err_internal("a labels.expr reads the plot's scales, but the chart negotiated no plot box"));
    };
    let mut plot = first.start;
    let mut negotiated = Vec::new();
    for _ in 0..PRODUCTION_PASSES {
        begin(Mode::Measure(plot), plot);
        lay_out()?;
        negotiated = take_calls();
        plot = negotiated.last().map_or(plot, |last| last.fit.plot.size());
    }
    begin(Mode::Draw(negotiated.into_iter().map(|call| call.fit).collect()), plot);
    lay_out()
}

/// Ends the replay's passes however the run leaves.
struct Closing;

impl Drop for Closing {
    fn drop(&mut self) {
        PASSES.with(|passes| *passes.borrow_mut() = Passes::default());
    }
}

/// The plot `area` negotiates to, as the replay's current run decides: `free` is the negotiation as it stands (`start` is where
/// its first padding pass measures), and a run that is not the replay's gets no other.
pub(crate) fn fit<G: FnMut(Size) -> Result<Insets, Diagnostic>>(area: Rect, start: Size, gutters: &mut G, free: impl FnOnce(&mut G) -> Result<Fit, Diagnostic>) -> Result<Fit, Diagnostic> {
    enum Plan {
        Free,
        Discover,
        Measure(Size),
        Pinned(Option<Fit>),
    }
    let plan = PASSES.with(|passes| {
        let passes = passes.borrow();
        match &passes.mode {
            Mode::Off => Plan::Free,
            Mode::Discover => Plan::Discover,
            Mode::Measure(plot) => Plan::Measure(*plot),
            Mode::Draw(pins) => Plan::Pinned(pins.get(passes.calls.len()).copied()),
        }
    });
    let fit = match plan {
        Plan::Free => return free(gutters),
        Plan::Discover => free(gutters)?,
        Plan::Measure(plot) => negotiate::pass(area, plot, gutters)?,
        Plan::Pinned(Some(fit)) => fit,
        // A run that asks for more fits than the passes measured is not the chart they measured.
        Plan::Pinned(None) => return Err(diag::err_internal("the final run of a labels.expr replay negotiated a plot the passes did not")),
    };
    PASSES.with(|passes| passes.borrow_mut().calls.push(Fitted { start, fit }));
    Ok(fit)
}

/// Registers `plane`'s position scales, as the families Vega-Lite compiles name them: `x` along the bottom edge and `y`
/// beside the plot. A scale whose domain depends on the plot (a padded or time x) is not registered.
pub(crate) fn register(plane: &Plane, (x, y): (&Scale, &Scale)) -> Result<(), Diagnostic> {
    if !view::active() {
        return Ok(());
    }
    one("x", x, Span::Width, plane)?;
    one("y", y, Span::Height, plane)
}

/// Registers a heatmap's grid: two band scales with no padding, the rows running down from the plot's top.
pub(crate) fn register_grid(x: &[String], y: &[String]) -> Result<(), Diagnostic> {
    if !view::active() {
        return Ok(());
    }
    view::register_band("x", x, 0.0, 0.0, Span::Width).map_err(crate::labels_expr::raised)?;
    view::register_band("y", y, 0.0, 0.0, Span::HeightDown).map_err(crate::labels_expr::raised)
}

fn one(name: &'static str, scale: &Scale, span: Span, plane: &Plane) -> Result<(), Diagnostic> {
    let raised = crate::labels_expr::raised;
    // A category axis runs down from the plot's top, whichever side it stands on.
    let down = if name == "y" { Span::HeightDown } else { Span::Width };
    match &scale.kind {
        ScaleKind::Band(domain) => {
            let Some(bars) = &plane.mark_style().bars else {
                return Err(diag::err_internal("a band axis on a plot with no bar mark"));
            };
            view::register_band(name, domain.text(), bars.padding_inner, bars.padding_outer, down).map_err(raised)
        }
        ScaleKind::Point { domain, padding, as_band, .. } => {
            if *as_band {
                view::register_band(name, domain.text(), 0.0, 0.0, down).map_err(raised)
            } else {
                view::register_point_padded(name, domain.text(), *padding, down).map_err(raised)
            }
        }
        ScaleKind::Plateau { domain, .. } => view::register_band(name, domain.text(), 0.0, 0.0, down).map_err(raised),
        ScaleKind::Linear(value) => {
            let extent = value.domain.bounds.extent;
            view::register_continuous(name, value.domain.scale.transform(), extent.lo(), extent.hi(), span);
            Ok(())
        }
        // A scale with no tick to label registers no `labels.expr` view.
        ScaleKind::Padded(_) | ScaleKind::Time(_) | ScaleKind::NoNumbers => Ok(()),
    }
}
