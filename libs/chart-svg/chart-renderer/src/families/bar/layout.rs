//! Bar layout: the card, plot, axes, marks, legends and annotations laid out in the cell and
//! returned as nodes, with the WARNs the layout raises. Every pixel decision is made by the panel
//! the chart's orientation and x scale pick.

use ::bind::rows::{distinct_values, row_num};
use diagnostic::Diagnostic;
use crate::layout::{IntrinsicWidth, Layout, Rect};
use crate::{Padding, Payload};

use measure::{FontBook, Measure};
use scene::Node;
use serde_json::Value;
use std::borrow::Cow;

use super::bind::Bound;
use super::continuous::{XLayers, render_vertical_continuous_x};
use super::horizontal::render_horizontal;
use super::off_chart::warn_if_undrawable;
use super::vertical::render_vertical;
use super::{BarResolved, x_resolution};
use ::layout::plot::continuous_bars::{band_too_narrow, warn_continuous_bars_overlap};

/// A bar chart fills the width it is given: nothing to hug.
pub fn intrinsic(_bound: &Bound, _measure: &Measure) -> Result<Option<IntrinsicWidth>, Diagnostic> {
    Ok(None)
}

/// A bar chart draws in the slot sizing hands it: that slot's height is its natural height at any
/// width, and [`layout`] draws the cell it is given.
pub fn height_for_width(bound: &Bound, _width: f64, _measure: &Measure) -> Result<f64, Diagnostic> {
    Ok(bound.payload.height)
}

/// One plot in `cell`. A `multiples` chart is composed panel by panel at `render`'s string boundary.
pub fn layout(bound: &Bound, cell: Rect, measure: &Measure) -> Result<Layout, Diagnostic> {
    if bound.r.multiples.is_some() {
        return Err("bar: layout draws one plot; a multiples chart is composed by render".into());
    }
    ::layout::plot::annotation::reserve_key(
        || layout_once(bound, cell, measure),
        || {
            ::layout::plot::annotation::force_numbers(&bound.r.annotations);
            layout_once(bound, cell, measure)
        },
        |laid| &laid.diagnostics,
    )
}

fn layout_once(bound: &Bound, cell: Rect, measure: &Measure) -> Result<Layout, Diagnostic> {
    let Some(unviewed) = &bound.r.unviewed else { return laid_out(bound, cell, measure, None) };
    let whole = super::bind::bind(unviewed)?;
    let whole_box = laid_out(&whole, cell, measure, None)?.data_box;
    crate::legend_view::pin_plot_box(whole_box, bound.payload.padding, |padding| {
        laid_out(bound, cell, measure, Some(padding)).map(|laid| (laid.data_box, laid))
    })
}

/// `bound` laid out in `cell`, its card padded by `padding` when given.
fn laid_out(bound: &Bound, cell: Rect, measure: &Measure, padding: Option<Padding>) -> Result<Layout, Diagnostic> {
    let payload: Cow<Payload> = if padding.is_none() && (cell.width, cell.height) == (bound.payload.width, bound.payload.height) {
        Cow::Borrowed(&*bound.payload)
    } else {
        Cow::Owned(Payload { width: cell.width, height: cell.height, padding: padding.or(bound.payload.padding), ..Payload::clone(&bound.payload) })
    };
    let (drawn, diagnostics) = diagnostic::collect(|| draw(bound, &payload, measure.fonts));
    // A layout that fails has no `Layout` to carry what it found: those WARNs reach the sink, as
    // they did when the render wrote to it directly.
    let drawn = drawn.inspect_err(|_| diagnostics.iter().cloned().for_each(diagnostic::warn))?;
    Ok(Layout {
        insets: drawn.canvas.insets_of(&drawn.data_box),
        data_box: drawn.data_box,
        nodes: ::layout::contract::tick_stubs_under_marks(vec![drawn.svg]),
        diagnostics,
        title_pos: drawn.title_pos,
    })
}

/// The one plot of `bound` in the card `payload` describes.
fn draw(bound: &Bound, payload: &Payload, fonts: &FontBook) -> Result<Drawn, Diagnostic> {
    let r = &bound.r;
    match r.orientation.as_str() {
        "horizontal" => {
            Ok(render_horizontal(payload, fonts, r, &bound.wide_series, &bound.layers, bound.support_table.as_ref())?)
        }
        "vertical" => {
            // Quantitative-x bars compile to a LINEAR x scale (type_inference: an all-numeric x
            // field), not a band scale — production sizes the bars with
            // `continuous_bar_size_prop`'s clamp expression and pads the scale by the half-bar
            // reservation. That shape has its own closed-form arm; `None` means a sub-shape
            // outside its gate (see `render_vertical_continuous_x`) and falls through to the band
            // arm.
            if bound.support_table.is_none() {
                let x_layers = XLayers { all: &bound.layers, payload };
                if let Some(drawn) = render_vertical_continuous_x(payload, fonts, r, &x_layers)? {
                    // A linear x has no off-chart bar: resolve left the axis plain.
                    warn_if_undrawable(r);
                    warn_vertical_density(
                        payload.chart_id()?,
                        r,
                        &payload.rows,
                        payload.width,
                        1,
                        XScale::of(&x_resolution(r, &payload.rows)?.resolution),
                    )?;
                    return Ok(drawn);
                }
            }
            let (drawn, _, composed_done) =
                render_vertical(payload, fonts, r, bound.support_table.as_ref(), &bound.wide_series, &bound.layers)?;
            // Every strip shape takes a pad arm that draws its own rows.
            if bound.support_table.is_some() && !composed_done {
                return Err("bar: a support_table strip reached an arm that draws no rows".into());
            }
            Ok(drawn)
        }
        other => Err(format!("bar: orientation {other:?} is neither vertical nor horizontal").into()),
    }
}

/// The scale a vertical bar's x draws on, as the density warnings read it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum XScale {
    Band,
    /// A linear scale over numeric x: no bands to subdivide or count.
    Numeric,
    /// A time axis that kept its calendar grain: production emits a `timeUnit`, so its
    /// offset channel still has bands to divide, though no band is counted.
    GrainedTemporal,
    /// A time axis with no grain: a continuous scale.
    ContinuousTemporal,
}

impl XScale {
    /// The scale the one x-type law resolved for the chart.
    pub(super) fn of(law: &::bind::x_type::XResolution) -> Self {
        use ::bind::temporal::VegaType;
        use ::bind::x_type::Grain;
        match law.vl_type {
            VegaType::Quantitative => Self::Numeric,
            VegaType::Temporal => match law.grain {
                Grain::None => Self::ContinuousTemporal,
                Grain::Calendar(_) | Grain::Part(_) => Self::GrainedTemporal,
            },
            VegaType::Ordinal | VegaType::Nominal => Self::Band,
        }
    }
}

/// The density warnings of a vertical bar chart's x axis over `width` px:
/// production's detectors read the spec's own `width`, which is the card
/// width (or a facet's naive panel width), never the fitted plot.
pub(super) fn warn_vertical_density(
    chart_id: &str,
    r: &BarResolved,
    rows: &[serde_json::Map<String, Value>],
    width: f64,
    series: usize,
    x: XScale,
) -> Result<(), String> {
    match x {
        XScale::GrainedTemporal | XScale::ContinuousTemporal => Ok(()),
        XScale::Numeric => warn_continuous_bars_overlap(chart_id, &r.style.mark.sizing(), rows.iter().filter_map(|row| row_num(row, &r.x)).collect(), width),
        XScale::Band => {
            band_too_narrow(chart_id, width, distinct_values(rows, &r.x), series).into_iter().for_each(diagnostic::warn);
            Ok(())
        }
    }
}

/// A drawn panel: the card as a node, the plot box in it and where the title sits in that box.
pub(crate) struct Drawn {
    pub(crate) svg: Node,
    pub(crate) canvas: Rect,
    pub(crate) data_box: Rect,
    pub(crate) title_pos: Option<(f64, f64)>,
}

/// `nodes` under the plot-sized layer clip when `clipped`, the clip defined the first time the
/// chart asks for it.
pub(super) fn clipped_if(
    clipped: bool,
    clips: &crate::families::layers::PlotClips,
    plot: (f64, f64),
    nodes: Vec<Node>,
) -> Vec<Node> {
    if clipped {
        clips.wrap(plot, nodes)
    } else {
        nodes
    }
}
