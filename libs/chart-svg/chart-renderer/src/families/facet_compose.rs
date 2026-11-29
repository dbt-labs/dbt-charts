//! The payload adapter of the small-multiples composer (`layout::facet::compose`): the
//! per-panel x axes chart-renderer's families paint, and the card a facet composes into.

use diagnostic::Diagnostic;
use measure::FontBook;
use scene::Node;

use crate::common::AxisStyle;
use crate::families::bar::axes::{BandXAxis, ContinuousXAxis, HorizontalValueAxis};
use crate::families::heatmap_facet::HeatmapXAxis;
use crate::families::line::LineXAxis;
use crate::families::scatter::PlainXAxis;
use crate::families::scatter_axis::TemporalXAxis;
use crate::Payload;
pub(crate) use layout::facet::chrome::{facet_legend_edge, far_corner, stack_chrome_above, FacetChrome, LegendChrome, LegendOrient, TitleChrome};
pub(crate) use layout::facet::compose::{FacetAxes, FacetBox, FacetSpec, FacetXAxis, GhostStyle};
use layout::facet::compose::RenderPass;
pub(crate) use layout::facet::panel::{facet_value_label, ghost_rows, union_embedded_label_ink, FacetLegend, LeftEdges, PanelInk, RowAxisSpec, ValueAxisAt, ValueAxisInk};

/// A panel's geometry as chart-renderer's families draw it.
pub(crate) type PanelGeometry = layout::facet::compose::PanelGeometry<PanelXAxis>;

/// One per-panel x-axis painter, whichever family/arm drew the panel — see
/// each variant's own family module for its construction.
pub(crate) enum PanelXAxis {
    Band(BandXAxis),
    Continuous(ContinuousXAxis),
    Line(LineXAxis),
    Temporal(TemporalXAxis),
    Plain(PlainXAxis),
    Heat(HeatmapXAxis),
    Value(HorizontalValueAxis),
}

impl FacetXAxis for PanelXAxis {
    type Style = AxisStyle;
    type Fonts = FontBook;

    fn label_left_reach(&self, plot_w: f64, fonts: &FontBook) -> Result<f64, String> {
        match self {
            PanelXAxis::Line(x) => Ok(x.label_left_reach()),
            PanelXAxis::Plain(x) => Ok(x.label_left_reach()),
            PanelXAxis::Value(x) => Ok(x.left_reach()),
            PanelXAxis::Temporal(x) => x.label_left_reach(plot_w, fonts),
            PanelXAxis::Band(_) | PanelXAxis::Continuous(_) | PanelXAxis::Heat(_) => Ok(0.0),
        }
    }

    fn label_right_reach(&self) -> f64 {
        match self {
            PanelXAxis::Value(x) => x.right_reach(),
            _ => 0.0,
        }
    }

    fn rotated_footer_reach(&self, plot_w: f64, fonts: &FontBook) -> Result<Option<f64>, String> {
        Ok(match self {
            PanelXAxis::Band(x) => x.rotated_footer_reach(),
            PanelXAxis::Heat(x) => x.rotated_footer_reach(),
            PanelXAxis::Line(x) => x.rotated_footer_reach(),
            PanelXAxis::Plain(x) => x.rotated_footer_reach(),
            PanelXAxis::Temporal(x) => x.rotated_footer_reach(plot_w, fonts)?,
            PanelXAxis::Continuous(_) | PanelXAxis::Value(_) => None,
        })
    }

    fn top_offset(&self) -> f64 {
        match self {
            PanelXAxis::Line(_) | PanelXAxis::Plain(_) | PanelXAxis::Temporal(_) => 1.0,
            PanelXAxis::Band(_) | PanelXAxis::Continuous(_) | PanelXAxis::Heat(_) | PanelXAxis::Value(_) => 0.0,
        }
    }

    fn nodes(
        &self,
        ax_x: &AxisStyle,
        plot_left: f64,
        plot_w: f64,
        edge: (f64, f64),
        fonts: &FontBook,
    ) -> Result<Vec<Node>, String> {
        match self {
            PanelXAxis::Band(x) => x.nodes(ax_x, plot_left, plot_w, edge),
            PanelXAxis::Continuous(x) => x.nodes(ax_x, plot_left, plot_w, edge),
            PanelXAxis::Line(x) => x.nodes(ax_x, plot_left, plot_w, edge, fonts),
            PanelXAxis::Temporal(x) => x.nodes(ax_x, plot_left, plot_w, edge, fonts),
            PanelXAxis::Plain(x) => x.nodes(ax_x, plot_left, plot_w, edge, fonts),
            PanelXAxis::Heat(x) => x.nodes(ax_x, plot_left, plot_w, edge),
            PanelXAxis::Value(x) => x.nodes(ax_x, plot_left, plot_w, edge.0),
        }
    }
}

/// `svg`, a composed facet, with the tiles its panels painted with defined once at the root:
/// a panel draws no `<defs>` of its own, so a tile is not repeated under one id per panel.
pub(crate) fn with_pattern_defs(svg: String, patterns: &::layout::pattern::PatternPlan) -> Result<String, diagnostic::Diagnostic> {
    let Some(defs) = patterns.finish(true)? else { return Ok(svg) };
    let open_end = svg.find("<svg").and_then(|at| svg[at..].find('>').map(|end| at + end + 1)).expect("a composed facet is an <svg> document");
    Ok(format!("{}{}{}", &svg[..open_end], print::print(&[defs]), &svg[open_end..]))
}

/// [`layout::facet::compose::compose_facet_full`] in `payload`'s card.
pub(crate) fn compose_facet_full(
    payload: &Payload,
    fonts: &FontBook,
    spec: &FacetSpec<PanelXAxis>,
    chrome: Option<&FacetChrome>,
    row_axis: Option<&RowAxisSpec<'_>>,
    render_pass: &RenderPass<PanelXAxis>,
) -> Result<Node, Diagnostic> {
    let padding = payload.padding.unwrap_or(layout::geom::Insets::ZERO);
    let at = FacetBox {
        width: payload.width,
        height: payload.height,
        padding,
        continuous_height: payload.board_style.as_ref().and_then(|s| s.continuous_height),
        measuring: payload.measuring,
        chart_id: payload.chart_id()?,
    };
    layout::facet::compose::compose_facet_full(&at, fonts, spec, chrome, row_axis, render_pass)
}
