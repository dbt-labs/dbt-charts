//! Heatmap small multiples: one band x band panel per baked partition cell,
//! composed by the shared facet composer.
//!
//! Production compiles a `multiples` heatmap to a Vega-Lite `facet` over one
//! `rect` unit. What the composite draws is decided by three facts:
//!
//! * **The color scale is shared** — the gradient ladder is read off every
//!   row, and one horizontal `orient: top` gradient legend hangs above the
//!   grid (the resolver hides its title).
//! * **The x band scale is shared** — its domain is the whole chart's, in
//!   query order (`sort: null`), so a panel missing a month keeps the empty
//!   band. The axis is drawn once per column under the last row.
//! * **The y band scale is shared unless narrowed** — `FacetFeature` frees
//!   it (`resolve.scale.y: independent`) only when a panel holds a proper
//!   subset of the y domain (`_domain_subset_narrowing_candidates`) and
//!   either no columns facet exists or the extra per-column axis is
//!   affordable (`extra_axis_is_affordable`). A narrowed row draws its own
//!   y axis inside its cell; a shared one is a single `row_header` axis at
//!   the left of every grid row.

use diagnostic::Diagnostic;
use std::collections::HashSet;

use serde_json::{Map, Value};

use crate::common::{AxisLabels, AxisStyle};
use ::bind::rows::{dimension_sort_domain, row_str, ChartSort, SortAggregate};
use crate::families::axis_caption::category_axis_caption;
use crate::families::bar::CHROME_PX;
use crate::families::cartesian::BandScale;
use crate::families::facet_compose::{
    self, FacetChrome, FacetSpec, FacetXAxis, LegendChrome, PanelGeometry, PanelXAxis, RowAxisSpec, TitleChrome,
};
use ::layout::facet::compose::GhostCaption;
use ::layout::families::heatmap_facet::{CellX, PanelPlan, RightAxis, RowBand, RowStyle};
use ::layout::geom::Size;
use crate::families::facet_title::{layout_title, TitleLayout, TitleSource};
use crate::families::heatmap::bind::{fold_wide_y, Prelude};
use crate::families::heatmap::{
    dated_bands,
    category_legend_entries, color_categories, date_color, date_color_extent, date_legend_ticks, ColorKind, drop_invalid_color_rows, GradientColors, SYMBOL_LEGEND_TICK_COUNT, CategoryScale, flat_label, rotated_label, LabelFace, legend_labels, svg_text_anchor, bind_cells, cell_nodes, CellLabeling, tooltip_value_title, CellFill, CellMarks, CellPaint, HeaderFmt,
    HeatmapResolved, AXIS_TRANSLATE, BREATHING_ROOM_PX,
};
use crate::families::color_scale::{
    continuous_gradient_def, stops_gradient_def, ContinuousColor, GradientAt, VerticalGradient,
};
use crate::contract;
use measure::baseline_shift;
use print::print;
use scene::{Attrs, Node, Role};
use crate::families::legend::{
    drawn_symbol_legend, vega_legend, LegendConfig, LegendEntry, LegendSymbol,
    VEGA_GRADIENT_THICKNESS,
};
use ::bind::multiples::Panel;
use ::layout::facet::budget;
use ::bind::time_format::AuthoredTimeFormat;
use ::layout::time_labels::{ordinal_date_labels, ExprBands, LabelUnit, TemporalLabel};
use crate::families::temporal::{axis_time_format};
use ::bind::temporal::{TimeUnit};
use measure::FontBook;
use crate::vega_fit;
use crate::Payload;


/// One drawn x tick: a band index and the (up to two) text rows it carries,
/// each with its measured width for the fit.
#[derive(Clone)]
pub(crate) struct AxisLabel {
    pub(crate) domain_idx: usize,
    pub(crate) row1: String,
    pub(crate) row2: String,
    pub(crate) w1: f64,
    pub(crate) w2: f64,
}

impl AxisLabel {
    pub(crate) fn measured(
        domain_idx: usize,
        row1: String,
        row2: String,
        measure: &dyn Fn(&str) -> Result<f64, String>,
    ) -> Result<Self, String> {
        let width = |row: &str| if row.is_empty() { Ok(0.0) } else { measure(row) };
        Ok(AxisLabel { domain_idx, w1: width(&row1)?, w2: width(&row2)?, row1, row2 })
    }
}

/// The heatmap x band axis a facet composite draws once per column, below the
/// last row, and a single chart draws for a date x: a tick and label at every
/// band for a category x, at every visible opener of the calendar ladder for
/// a date x.
#[derive(Clone)]
pub(crate) struct HeatmapXAxis {
    domain: Vec<String>,
    labels: Vec<AxisLabel>,
    tick_len: f64,
    /// Vega bounds a tick by its full stroke width.
    tick_width: f64,
    offset: f64,
    label_pad: f64,
    font_size: f64,
    family: String,
    /// `labels.visible: false`: the axis keeps its ticks and draws no label.
    labels_hidden: bool,
    /// The rotation of the labels, normalized to `[0, 360)`.
    angle: f64,
    /// Vega's `labelOverlap: parity` over the drawn labels, at `labelSeparation`
    /// (`_generic_layout` asked for it): label text only, never ticks.
    parity_separation: Option<f64>,
    /// The axis title's text; drawn only when the style makes it visible.
    title: String,
    /// The title Vega's axis description names: the drawn one, whoever paints it.
    caption_title: String,
    /// What a visible title adds past the label ink (`x_title_extra`); `0.0` untitled.
    title_extra: f64,
    /// The edge the axis hangs from.
    edge: crate::common::XEdge,
}

impl HeatmapXAxis {
    /// `naive_panel_w` is the emitter's crowding width (`RenderBox.width`,
    /// `facet_panel_width`); `usable_ratio` the theme's `label_usable_ratio`.
    fn resolve(
        domain: &[String],
        grain: Option<TimeUnit>,
        ax_x: &AxisStyle,
        naive_panel_w: f64,
        usable_ratio: f64,
        fonts: &FontBook,
    ) -> Result<Self, String> {
        if let Some(data_tu) = grain {
            return Self::dates(domain, domain, data_tu, ax_x, naive_panel_w, usable_ratio, fonts);
        }
        // `resolve_axis_x_overlap`'s ordinal branch: a category axis whose
        // labels do not fit flat tilts, which production measures on the raw
        // bands even where an authored `labels.expr` rewrites what paints.
        let labels_cfg = &ax_x.labels;
        let angle = vega_fit::normalize_angle(match labels_cfg.angle {
            Some(angle) => angle,
            None => vega_fit::category_label_layout(
                labels_cfg,
                domain,
                naive_panel_w,
                Some(usable_ratio),
                fonts,
                labels_cfg.font.size_or(11.0),
            )?
            .angle,
        });
        let measure = Self::measurer(ax_x, fonts);
        let texts = crate::labels_expr::band_texts("x", domain, labels_cfg).map_err(|e| format!("heatmap: {e}"))?;
        let labels = texts
            .into_iter()
            .enumerate()
            .map(|(domain_idx, d)| AxisLabel::measured(domain_idx, d, String::new(), &measure))
            .collect::<Result<_, _>>()?;
        let mut axis = Self::new(domain, ax_x, labels)?;
        axis.angle = if axis.labels_hidden { 0.0 } else { angle };
        Ok(axis)
    }

    /// The calendar labels of a date x: `resolve_axis_x_overlap`'s temporal
    /// branch keeps only the openers of the grain the crowding width affords
    /// (`resolve_temporal_labels`); an authored `labels.angle` returns before
    /// it, so every bucket speaks at the label grain. `crowd_w` is the chart's
    /// box width (`RenderBox.width`), the same input the ordinal ladder reads.
    /// `dates` is the domain in query (first-seen) order, which the ladder reads; `domain` the bands in drawn order, which an
    /// authored `sort:` permutes: a label stands over the band of its own date.
    pub(crate) fn dates(
        dates: &[String],
        domain: &[String],
        data_tu: TimeUnit,
        ax_x: &AxisStyle,
        crowd_w: f64,
        usable_ratio: f64,
        fonts: &FontBook,
    ) -> Result<Self, String> {
        let bands = dated_bands(dates);
        let dated: Vec<String> = bands.iter().map(|&i| dates[i].clone()).collect();
        let labels_cfg = &ax_x.labels;
        let unit = LabelUnit::resolve(data_tu, labels_cfg.time_unit.as_deref()).map_err(|e| format!("heatmap: {e}"))?;
        let authored = AuthoredTimeFormat::parse(
            "heatmap",
            axis_time_format(labels_cfg.spec(), &ax_x.grain_formats, unit.grain()),
        )?;
        let font_size = labels_cfg.font.size_or(11.0);
        let mut measure = |s: &str| labels_cfg.measure(fonts, s, font_size);
        let expr = labels_cfg
            .expr
            .as_deref()
            .map(|expr| ::layout::labels_expr::parse_on(expr, "x").map_err(|e| format!("heatmap: {e}")))
            .transpose()?;
        // A heatmap collapses `values` to the ticks the ladder keeps.
        let resolved = ordinal_date_labels(
            &::bind::time_axis::Dates::read(&dated),
            data_tu,
            unit,
            labels_cfg.angle,
            labels_cfg.overlap.as_ref(),
            labels_cfg.tilt_increments.as_deref(),
            labels_cfg.time_unit.as_deref(),
            labels_cfg.values.as_deref(),
            ax_x.fiscal_year_start_month,
            authored,
            true,
            false,
            crowd_w * usable_ratio,
            crowd_w,
            Some(usable_ratio),
            expr.as_ref(),
            ExprBands::KeptByLadder,
            &crate::labels_expr::env(),
            &mut measure,
            font_size,
        )
        .map_err(|e| format!("heatmap: {e}"))?;
        let angle = labels_cfg.angle.or(resolved.angle);
        let parity = resolved.parity;
        let temporal = labels_cfg.cased_labels(resolved.labels)?;
        let measure = Self::measurer(ax_x, fonts);
        let labels: Vec<AxisLabel> = temporal
            .into_iter()
            .map(|TemporalLabel { domain_idx, row1, row2 }| {
                let date = &dates[bands[domain_idx]];
                let band = domain.iter().position(|band| band == date).expect("a ladder date is a band of its own axis");
                AxisLabel::measured(band, row1, row2, &measure)
            })
            .collect::<Result<_, _>>()?;
        let mut axis = Self::new(domain, ax_x, labels)?;
        // Hidden labels paint ticks only, whatever angle is authored.
        axis.angle = if axis.labels_hidden { 0.0 } else { angle.map_or(0.0, vega_fit::normalize_angle) };
        axis.parity_separation = parity.then(|| labels_cfg.min_gap.unwrap_or(0.0));
        Ok(axis)
    }

    /// A label's width as the fit measures it: the raw advance, capped at the
    /// axis label limit Vega enforces.
    fn measurer<'a>(ax_x: &'a AxisStyle, fonts: &'a FontBook) -> impl Fn(&str) -> Result<f64, String> + 'a {
        let font_size = ax_x.labels.font.size_or(11.0);
        let family = ax_x.labels.font.family_or("sans-serif");
        let limit = ax_x.labels.max_width.unwrap_or(vega_fit::DEFAULT_VL_LABEL_LIMIT);
        move |text| fonts.measure(text, family, font_size).map(|w| w.min(limit))
    }

    fn new(domain: &[String], ax_x: &AxisStyle, labels: Vec<AxisLabel>) -> Result<Self, String> {
        Ok(HeatmapXAxis {
            domain: domain.to_vec(),
            labels,
            tick_len: if ax_x.ticks.visible.unwrap_or(true) { ax_x.ticks.length.unwrap_or(6.0) } else { 0.0 },
            tick_width: ax_x.ticks.width.unwrap_or(1.0),
            offset: ax_x.ticks.offset.unwrap_or(0.0),
            label_pad: ax_x.labels.padding.ok_or("heatmap: axis_x.labels.padding absent (theme required)")?,
            font_size: ax_x.labels.font.size_or(11.0),
            family: ax_x.labels.font.family_or("sans-serif").to_string(),
            labels_hidden: ax_x.labels.visible == Some(false),
            angle: 0.0,
            parity_separation: None,
            title: String::new(),
            caption_title: String::new(),
            title_extra: 0.0,
            edge: ax_x.x_edge(),
        })
    }

    pub(crate) fn with_title(mut self, title: String, style: &::layout::chrome::axis_style::AxisTitleStyle) -> Self {
        self.title_extra = crate::common::x_title_extra(style, &title);
        self.caption_title = title.clone();
        self.title = title;
        self
    }

    /// The axis whose title a single chart paints itself.
    pub(crate) fn with_caption_title(mut self, title: &str) -> Self {
        self.caption_title = title.to_string();
        self
    }

    /// One label's ink in the axis frame, below a plot whose bottom edge is at
    /// `row_y - offset - label_pad`: a rotated block turns about its
    /// anchor, a flat one is centered on its band. A second row hangs a line
    /// advance below the first.
    fn label_ink(&self, scale: &BandScale, row_y: f64, label: &AxisLabel) -> vega_fit::Bounds {
        let center = scale.position(&self.domain[label.domain_idx]).expect("a label names a band of its own domain")
            + scale.bandwidth() / 2.0;
        let (align, baseline) = self.anchor();
        crate::common::rotated_category_label_ink(
            center,
            row_y,
            label.w1.max(label.w2),
            self.font_size,
            align,
            baseline,
            self.angle,
            usize::from(!label.row2.is_empty()),
        )
    }

    /// A label's `(align, baseline)`: flat ones center on the edge's own baseline, rotated ones
    /// take Vega-Lite's default for the axis side.
    fn anchor(&self) -> (&'static str, &'static str) {
        if self.angle == 0.0 {
            ("center", self.edge.baseline())
        } else {
            vega_fit::vl_x_label_anchor(self.angle, self.edge == crate::common::XEdge::Bottom)
        }
    }

    /// Which labels `labelOverlap: parity` leaves visible below a plot of
    /// `plot_w`; every label without the transform.
    fn visible(&self, plot_w: f64) -> Vec<bool> {
        let Some(separation) = self.parity_separation else { return vec![true; self.labels.len()] };
        let scale = BandScale::new(self.domain.clone(), 0.0, plot_w, 0.0, 0.0);
        let ink: Vec<vega_fit::Bounds> =
            self.labels.iter().map(|label| self.label_ink(&scale, self.label_row(0.0), label)).collect();
        vega_fit::parity_visible(&ink, separation)
    }

    /// The axis frame's label row below a plot whose bottom edge sits at `plot_h`.
    fn label_row(&self, plot_h: f64) -> f64 {
        self.edge.at(plot_h, self.offset + self.label_pad)
    }

    /// How far a rotated label column reaches below the plot (bounds drop the
    /// axis group's crisp half pixel); `None` for flat labels, whose painted
    /// `y` attributes carry their own reach.
    pub(crate) fn rotated_footer_reach(&self) -> Option<f64> {
        if self.angle == 0.0 {
            // Hidden labels draw no text whose `y` the composer could read off the paint.
            return (self.labels_hidden && self.title_extra > 0.0)
                .then(|| self.offset + self.tick_len + self.tick_width + self.title_extra);
        }
        let row_y = self.label_row(0.0);
        let scale = BandScale::new(self.domain.clone(), 0.0, 1.0, 0.0, 0.0);
        let outer = |ink: vega_fit::Bounds| match self.edge {
            crate::common::XEdge::Bottom => ink.y2,
            crate::common::XEdge::Top => -ink.y1,
        };
        let reach = self.labels.iter().fold(self.edge.sign() * row_y, |acc, label| acc.max(outer(self.label_ink(&scale, row_y, label))));
        Some(reach + self.title_extra)
    }

    /// The chart-wide ladder narrowed to the bands one panel holds: production
    /// resolves the cadence once over the whole chart (`resolve_axis_x_overlap`),
    /// so a panel keeps only the labels that ladder drew on its own bands.
    pub(crate) fn restricted_to(&self, domain: &[String]) -> Self {
        let labels = self
            .labels
            .iter()
            .filter_map(|label| {
                let band = &self.domain[label.domain_idx];
                domain.iter().position(|d| d == band).map(|domain_idx| AxisLabel { domain_idx, ..label.clone() })
            })
            .collect();
        HeatmapXAxis { domain: domain.to_vec(), labels, ..self.clone() }
    }

    /// How far the label rows reach below the axis's label anchor: the
    /// rotated block's own ink, a line (or two) flat, and nothing under hidden
    /// labels, whose axis ends at its ticks.
    pub(crate) fn label_reach(&self) -> f64 {
        if self.labels_hidden {
            return -self.label_pad;
        }
        if self.angle != 0.0 {
            let scale = BandScale::new(self.domain.clone(), 0.0, 1.0, 0.0, 0.0);
            return self.labels.iter().fold(0.0, |acc, label| {
                let ink = self.label_ink(&scale, 0.0, label);
                acc.max(match self.edge {
                    crate::common::XEdge::Bottom => ink.y2,
                    crate::common::XEdge::Top => -ink.y1,
                })
            });
        }
        if self.labels.iter().any(|l| !l.row2.is_empty()) {
            self.font_size + crate::text::line_height(self.font_size)
        } else {
            self.font_size
        }
    }

    /// Joins every drawn label row to the fit's bounds, below a plot
    /// `plot_w` x `plot_h`. A second row sits `fontSize + 2` under the first.
    pub(crate) fn union_ink(&self, b: &mut vega_fit::Bounds, plot_w: f64, plot_h: f64) {
        self.union_label_ink(b, plot_w, plot_h);
        if self.title_extra > 0.0 {
            let (y1, y2) = match self.edge {
                crate::common::XEdge::Bottom => (b.y2, b.y2 + self.title_extra),
                crate::common::XEdge::Top => (b.y1 - self.title_extra, b.y1),
            };
            b.union(&vega_fit::Bounds::new(plot_w / 2.0, y1, plot_w / 2.0, y2));
        }
    }

    fn union_label_ink(&self, b: &mut vega_fit::Bounds, plot_w: f64, plot_h: f64) {
        let scale = BandScale::new(self.domain.clone(), 0.0, plot_w, 0.0, 0.0);
        if self.labels_hidden {
            let tick_far = self.edge.at(plot_h, self.offset + self.tick_len);
            let tick_near = self.edge.at(plot_h, self.offset);
            for label in &self.labels {
                let x = scale.position(&self.domain[label.domain_idx]).expect("a band of its own domain")
                    + scale.bandwidth() / 2.0;
                let tick_x = x.floor() + AXIS_TRANSLATE;
                b.union(&vega_fit::Bounds::new(tick_x, tick_near.min(tick_far), tick_x, tick_near.max(tick_far)));
            }
            return;
        }
        let row_y = self.label_row(plot_h);
        for (label, _) in self.labels.iter().zip(self.visible(plot_w)).filter(|(_, visible)| *visible) {
            let mut ink = self.label_ink(&scale, row_y, label);
            // A band label sits inside the axis group's crisp half-pixel translate.
            ink.x1 -= AXIS_TRANSLATE;
            ink.x2 += AXIS_TRANSLATE;
            b.union(&ink);
        }
    }

    /// How the labels lie, for an expression that reads its label `item`.
    pub(crate) fn item_axis(&self, ax_x: &AxisStyle) -> Result<::layout::labels_expr::view::AxisSpec, String> {
        use ::layout::labels_expr::view::{anchor, AxisSpec, Orient};
        let (align, baseline) = if self.angle == 0.0 { ("center", "top") } else { vega_fit::vl_x_label_anchor(self.angle, true) };
        let (align, baseline) = (Some(anchor(align)?), Some(anchor(baseline)?));
        let (offset, angle) = (self.label_pad, vega_fit::normalize_angle(self.angle));
        Ok(AxisSpec { orient: Orient::Bottom, offset, shift: -0.5, align, baseline, angle, flush: None, style: ax_x.labels.item_style()? })
    }

    /// The axis at the CALLER's `plot_left`/`plot_w`/`plot_edge`, the y of the plot edge the axis
    /// hangs from. The axis group sits `offset` plus Vega's half-pixel crisp translate past
    /// it; a tick snaps to a whole pixel (`floor(center) + 0.5`) while its label keeps the
    /// exact band center.
    pub(crate) fn nodes(&self, ax_x: &AxisStyle, plot_left: f64, plot_w: f64, (plot_edge, floor_y): (f64, f64)) -> Result<Vec<Node>, String> {
        let scale = BandScale::new(self.domain.clone(), 0.0, plot_w, 0.0, 0.0);
        let sign = self.edge.sign();
        let axis_top = plot_edge + sign * self.offset + AXIS_TRANSLATE;
        let label_y = axis_top + sign * self.label_pad + measure::baseline_shift(self.edge.baseline(), self.font_size);
        let row_advance = crate::text::line_height(self.font_size);
        let label_color = ax_x.labels.font.color.as_deref().unwrap_or("#626366");
        let label_weight = ax_x.labels.font.weight_str();
        let caption = category_axis_caption(&self.caption_title, ax_x, &self.domain)?;
        let (align, baseline) = self.anchor();
        let anchor_y = axis_top + sign * self.label_pad;
        let dy = measure::baseline_shift(baseline, self.font_size);
        // A flat label is `middle`-anchored whatever the side; a rotated one follows the angle.
        let face = LabelFace { anchor: svg_text_anchor(align), family: &self.family, size: self.font_size, weight: &label_weight, style: ax_x.labels.font.style.as_deref(), fill: label_color };
        let flat_face = LabelFace { anchor: "middle", ..face };
        let visible = self.visible(plot_w);
        let center_of = |label: &AxisLabel| {
            scale.position(&self.domain[label.domain_idx]).expect("a label names a band of its own domain") + scale.bandwidth() / 2.0
        };
        let mut items = Vec::new();
        if self.tick_len > 0.0 {
            let xs = self.labels.iter().map(|label| plot_left + center_of(label).floor() + AXIS_TRANSLATE);
            items.extend(crate::common::x_tick_marks(&ax_x.ticks, None, &[], xs, (floor_y, axis_top + sign * self.tick_len))?);
        }
        for (label, &shown) in self.labels.iter().zip(&visible) {
            let center = center_of(label);
            if self.labels_hidden {
                continue;
            }
            if self.angle != 0.0 {
                items.push(rotated_label(
                    (plot_left + center, anchor_y, self.angle, dy),
                    &face,
                    (&label.row1, &label.row2),
                    !shown,
                ));
                continue;
            }
            // The label block anchors on its far baseline: a second row hangs below the first on
            // the bottom edge and the first sits above the second on the top.
            let (row1_y, row2_y) = match self.edge {
                crate::common::XEdge::Bottom => (label_y, label_y + row_advance),
                crate::common::XEdge::Top if label.row2.is_empty() => (label_y, label_y),
                crate::common::XEdge::Top => (label_y - row_advance, label_y),
            };
            for (text, y) in [(&label.row1, row1_y), (&label.row2, row2_y)] {
                if !text.is_empty() {
                    items.push(flat_label(Role::Axis, (plot_left + center, y), &flat_face, !shown, text));
                }
            }
        }
        if self.angle != 0.0 || self.labels_hidden {
            // `axisTitleLayout`: the title sits at the axis bounds' bottom plus its padding.
            let bounds_bottom = if self.angle != 0.0 {
                self.rotated_footer_reach().expect("a rotated axis has a footer reach") - self.title_extra - self.offset
            } else {
                self.tick_len + self.tick_width
            };
            let title_fs = ax_x.title.font.size_or(11.0);
            let title_y = axis_top
                + sign * (bounds_bottom + ax_x.title.padding.unwrap_or(10.0))
                + measure::baseline_shift(self.edge.baseline(), title_fs);
            items.extend(crate::common::axis_title_at(&self.title, &ax_x.title, plot_left + plot_w / 2.0, title_y, None));
        } else if crate::common::axis_title_band(&ax_x.title, &self.title) > 0.0 {
            let rows_offset = if self.labels.iter().any(|l| !l.row2.is_empty()) {
                crate::text::line_height(self.font_size)
            } else {
                0.0
            };
            items.extend(match self.edge {
                crate::common::XEdge::Bottom => crate::common::axis_title_bottom(
                    &self.title,
                    &ax_x.title,
                    plot_left + plot_w / 2.0,
                    label_y + rows_offset,
                    self.font_size,
                    None,
                ),
                crate::common::XEdge::Top => crate::common::axis_title_at(
                    &self.title,
                    &ax_x.title,
                    plot_left + plot_w / 2.0,
                    label_y - rows_offset - self.font_size - ax_x.title.padding.unwrap_or(10.0),
                    None,
                ),
            });
        }
        contract::axis_group(contract::AxisChannel::X, &caption, (plot_left + AXIS_TRANSLATE, axis_top), items)
    }
}

/// The width one extra per-column-panel y axis would cost
/// (`facet_extra_axis_width_px`, `_cartesian.py:1081-1156`): the chrome plus the
/// widest band label, clamped to the label limit. The labels are measured at the
/// weight they paint at (`:1151`), so a bold axis costs more than a regular one.
pub(crate) fn facet_extra_axis_px(labels: &AxisLabels, bands: &[String], fonts: &FontBook) -> Result<f64, String> {
    let size = labels.font.size_or(11.0);
    let limit = labels.max_width.unwrap_or(vega_fit::DEFAULT_VL_LABEL_LIMIT);
    let widest = bands.iter().try_fold(0.0_f64, |acc, band| {
        labels.measure(fonts, band, size).map(|w| acc.max(w))
    })?;
    Ok(CHROME_PX + widest.min(limit))
}

/// The values a field takes inside one panel. A partition field is not in a
/// panel's rows (`regroup` strips it); its one value is the panel's key.
fn panel_values(panel: &Panel, axes: &[::bind::multiples::PartitionAxis], field: &str) -> HashSet<String> {
    match axes.iter().position(|a| a.field == field) {
        Some(pos) => HashSet::from([facet_compose::facet_value_label(&panel.key[pos])]),
        None => panel.rows.iter().map(|row| row_str(row, field)).filter(|v| !v.is_empty()).collect(),
    }
}

pub(crate) fn panel_domain_is_proper_subset(panels: &[Panel], axes: &[::bind::multiples::PartitionAxis], field: &str) -> bool {
    ::bind::multiples::some_panel_narrower(panels.iter().map(|p| panel_values(p, axes, field)))
}

pub(crate) use ::bind::rows::first_appearance;

/// The sort an axis's bands take: none on a date axis, which keeps its calendar order so the
/// ladder's labels stay under the cells they name; a category axis takes the authored sort.
pub(crate) fn axis_sort(sort: Option<&ChartSort>, grain: Option<TimeUnit>) -> Option<&ChartSort> {
    if grain.is_some() { None } else { sort }
}

pub(crate) use ::bind::rows::narrowed_domain;

pub(crate) use ::bind::families::heatmap::date_dimension;

/// Everything a panel's plan reads from the payload besides the cells' rows.
struct PanelStyle<'a> {
    ax_x: &'a AxisStyle,
    ax_y: &'a AxisStyle,
    /// Every panel draws its own x axis inside its cell.
    cell_x_axis: bool,
    cells: CellPaint<'a>,
    marks: CellMarks,
    /// The shared y axis, as the engine's panels read it too.
    row: RowStyle,
    y_label_ws: &'a [(String, f64)],
    y_title: &'a str,
    /// The ghost's own text for each band when its format relabels them.
    ghost_texts: Option<&'a std::collections::HashMap<String, String>>,
}

fn render_panel(
    style: &PanelStyle,
    rows: &[Map<String, Value>],
    (x_domain, x_axis): (&[String], &HeatmapXAxis),
    y_domain: &[String],
    (plot_w, plot_h): (f64, f64),
    right: RightAxis,
    fonts: &FontBook,
) -> Result<PanelGeometry, Diagnostic> {
    let x_scale = BandScale::new(x_domain.to_vec(), 0.0, plot_w, 0.0, 0.0);
    let y_scale = BandScale::new(y_domain.to_vec(), 0.0, plot_h, 0.0, 0.0);
    let cells = bind_cells(rows, x_scale.domain(), y_scale.domain(), &style.cells)?;
    let bands = y_domain
        .iter()
        .map(|band| {
            let ghost = style.ghost_texts.and_then(|texts| texts.get(band)).unwrap_or(band);
            let width = style.y_label_ws.iter().find(|(label, _)| label == band).map(|(_, w)| *w).expect("label measured");
            Ok(RowBand { shown: style.ax_y.labels.cased(band)?, ghost: style.ax_y.labels.cased(ghost)?, width })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let caption = GhostCaption::of(&category_axis_caption(style.y_title, style.ax_y, y_domain)?)?;
    let mut axis_ink = vega_fit::Bounds::empty_new();
    x_axis.union_ink(&mut axis_ink, plot_w, plot_h);
    let drawn = |axis: &PanelXAxis, left: f64| axis.nodes(style.ax_x, left, plot_w, (plot_h, plot_h), fonts).map_err(Diagnostic::from);
    let cell_x = style.cell_x_axis.then_some(CellX { ink: axis_ink, nodes: &drawn });
    let plan = PanelPlan {
        size: Size { width: plot_w, height: plot_h },
        cells: cell_nodes(&cells, &x_scale, &y_scale, &style.marks, fonts)?,
        bands,
        caption,
        axis: PanelXAxis::Heat(x_axis.clone()),
        cell_x,
        right,
    };
    // The panel's own fit was `pad_plot`, which records the plot rectangle a view-reading `labels.expr` renders against.
    crate::labels_expr::pad_done((plot_w, plot_h));
    ::layout::families::heatmap_facet::panel(&style.row, plan)
}

/// A gradient legend: a horizontal `length x 16` bar with its ladder labels a
/// `labelOffset` below (end labels flush to the bar's ends), or a vertical bar
/// with its labels beside it.
pub(crate) struct GradientLegend<'a> {
    grad_id: &'a str,
    paint: GradientPaint<'a>,
    values: &'a [f64],
    labels: &'a [String],
    color_min: f64,
    color_max: f64,
    label_offset: f64,
    font_size: f64,
    family: &'a str,
    color: &'a str,
    weight: String,
    legend: &'a LegendConfig,
    /// The padding around the legend's content.
    pad: f64,
    /// A vertical gradient (`legend.direction`): a bar beside its labels.
    vertical: bool,
    /// Each ladder label's shaped width (Vega measures them itself).
    label_widths: Vec<f64>,
    max_label_w: f64,
    /// The visible legend title; `None` when untitled.
    title: Option<LegendTitle<'a>>,
}

/// The color a gradient legend's bar runs through.
pub(crate) enum GradientPaint<'a> {
    /// Resolved stops, evenly spaced along the bar.
    Stops(&'a [String]),
    /// A scale sampled at `ticks` (and its two ends).
    Scale(&'a ContinuousColor, Vec<f64>),
}

struct LegendTitle<'a> {
    text: String,
    size: f64,
    family: &'a str,
    color: &'a str,
    weight: String,
    style: Option<&'a str>,
    /// Shaped width: Vega sizes the box `ceil(max(title, entries))`.
    width: f64,
}

impl<'a> GradientLegend<'a> {
    pub(crate) fn with_title(mut self, legend: &'a LegendConfig, text: String, fonts: &FontBook) -> Result<Self, String> {
        if text.is_empty() {
            return Ok(self);
        }
        let font = &legend.title.font;
        let size = font.size_or(12.0);
        let family = font.family_or("sans-serif");
        self.title = Some(LegendTitle {
            width: fonts.measure_shaped(&text, family, size)?,
            text,
            size,
            family,
            color: font.color.as_deref().unwrap_or("#313233"),
            weight: font.weight_str(),
            style: font.style.as_deref(),
        });
        Ok(self)
    }

    /// The bar's length: a vertical one follows the unit's height, clamped; a
    /// horizontal one the unit's width (`horizontal_gradient_length`).
    pub(crate) fn bar_len(&self, unit_w: f64, unit_h: f64) -> f64 {
        if self.vertical {
            crate::families::legend::gradient_length(unit_h)
        } else {
            ::layout::plot::gradient_legend::horizontal_gradient_length(self.legend.position.edge, self.legend.position.overlay, unit_w)
        }
    }

    /// The box width: a horizontal bar is `bar_len` wide, a vertical one is as
    /// wide as its bar, offset and widest label; the title can widen either.
    pub(crate) fn box_width(&self, bar_len: f64) -> f64 {
        self.content_width(bar_len) + 2.0 * self.pad
    }

    fn content_width(&self, bar_len: f64) -> f64 {
        if self.vertical {
            return self.vertical_box(bar_len).0;
        }
        let reach = ::layout::plot::gradient_legend::horizontal_reach(self.values, &self.label_widths, (self.color_min, self.color_max), bar_len);
        let width = self.title.as_ref().map_or(reach, |t| t.width.max(reach));
        if self.title.is_some() || reach > bar_len { width.ceil() } else { width }
    }

    fn vertical_box(&self, bar_len: f64) -> (f64, f64) {
        let (title_w, title_size) = self.title.as_ref().map_or((0.0, 0.0), |t| (t.width, t.size));
        crate::families::legend::gradient_legend_box(title_w, title_size, Some(self.max_label_w), self.label_offset, bar_len)
    }

    /// The legend over `r`'s resolved gradient and label style, its ladder
    /// already formatted into `labels`.
    pub(crate) fn resolve(
        r: &'a HeatmapResolved,
        colors: GradientColors<'a>,
        grad_id: &'a str,
        range: (f64, f64, &'a [f64]),
        labels: &'a [String],
        fonts: &FontBook,
    ) -> Result<Self, String> {
        let paint = match colors {
            GradientColors::Stops(stops) => GradientPaint::Stops(stops),
            GradientColors::Scale(scale) => GradientPaint::Scale(scale, scale.stop_ticks()?),
        };
        Self::over(&r.legend, paint, grad_id, range, labels, fonts).map_err(|e| format!("heatmap: {e}"))
    }

    /// The legend over `legend`'s label style, its bar painted by `paint` and
    /// its ladder already formatted into `labels`.
    pub(crate) fn over(
        legend: &'a LegendConfig,
        paint: GradientPaint<'a>,
        grad_id: &'a str,
        (color_min, color_max, values): (f64, f64, &'a [f64]),
        labels: &'a [String],
        fonts: &FontBook,
    ) -> Result<Self, String> {
        let font = &legend.label.font;
        let label_widths = labels
            .iter()
            .map(|text| fonts.measure_shaped(text, font.family_or("sans-serif"), font.size_or(11.0)))
            .collect::<Result<Vec<_>, _>>()?;
        let max_label_w = label_widths.iter().copied().fold(0.0_f64, f64::max);
        Ok(GradientLegend {
            grad_id,
            paint,
            values,
            labels,
            color_min,
            color_max,
            label_offset: legend.label.padding.ok_or("legend.label.padding absent (theme required)")?,
            font_size: font.size_or(11.0),
            family: font.family_or("sans-serif"),
            color: font.color.as_deref().unwrap_or("#626366"),
            weight: font.weight_str(),
            legend,
            pad: legend.inset(),
            vertical: legend.direction == "vertical",
            label_widths,
            max_label_w,
            title: None,
        })
    }

    /// The bar's `<linearGradient>`: vertical for a legend beside the plot,
    /// horizontal for one above or below it.
    fn def_node(&self, vertical: bool) -> Node {
        match &self.paint {
            GradientPaint::Stops(stops) => stops_gradient_def(self.grad_id, stops, vertical),
            GradientPaint::Scale(color, ticks) => continuous_gradient_def(self.grad_id, color, ticks, vertical),
        }
    }

    /// The box height: a horizontal bar sits over one label row; a vertical
    /// one is `bar_len` tall.
    pub(crate) fn height(&self, bar_len: f64) -> f64 {
        let content = if self.vertical {
            self.vertical_box(bar_len).1
        } else {
            self.title_band() + VEGA_GRADIENT_THICKNESS + self.label_offset + self.font_size
        };
        content + 2.0 * self.pad
    }

    fn title_band(&self) -> f64 {
        self.title.as_ref().map_or(0.0, |t| t.size + crate::families::legend::VEGA_LEGEND_TITLE_PADDING)
    }

    /// The legend's nodes with the bar `length` long and the group's top-left
    /// at `(x, y)`.
    pub(crate) fn nodes(&self, x: f64, y: f64, length: f64, canvas: &str) -> Vec<Node> {
        let mut nodes = Vec::new();
        if self.legend.draws_background(canvas) {
            nodes.push(crate::families::legend::legend_box_node(self.legend, (self.box_width(length), self.height(length)), (x, y)));
        }
        let (x, y) = (x + self.pad, y + self.pad);
        nodes.extend(self.content_nodes(x, y, length));
        nodes
    }

    fn content_nodes(&self, x: f64, y: f64, length: f64) -> Vec<Node> {
        if self.vertical {
            let bar = VerticalGradient {
                gradient_id: self.grad_id,
                title: self.title.as_ref().map_or("", |t| &t.text),
                range: (self.color_min, self.color_max),
                values: self.values,
                labels: self.labels,
                length,
            };
            let mut nodes = vec![self.def_node(true)];
            nodes.extend(bar.nodes(self.legend, x, y).expect("legend.label.padding is validated by `resolve`"));
            return nodes;
        }
        let mut nodes = Vec::new();
        if let Some(t) = &self.title {
            nodes.push(Node::text(
                Role::Legend,
                (x, y + baseline_shift("top", t.size)),
                Attrs::new()
                    .set("text-anchor", "start")
                    .vega("font-family", t.family)
                    .num("font-size", t.size)
                    .quick_some("font-style", t.style)
                    .set("font-weight", t.weight.clone())
                    .set("fill", t.color),
                t.text.as_str(),
            ));
        }
        let y = y + self.title_band();
        nodes.push(self.def_node(false));
        nodes.push(Node::rect(
            Role::Legend,
            (x, y, length, VEGA_GRADIENT_THICKNESS),
            Attrs::new().set("fill", format!("url(#{})", self.grad_id)),
        ));
        let label_y = y + VEGA_GRADIENT_THICKNESS + self.label_offset + baseline_shift("top", self.font_size);
        let placed = ::layout::plot::gradient_legend::horizontal_labels(self.values, &self.label_widths, (self.color_min, self.color_max), (x, label_y), length, self.font_size);
        let labels = self
            .labels
            .iter()
            .zip(placed)
            .flat_map(|(text, (anchor, px, shown))| {
                let face = Attrs::new()
                    .set("text-anchor", anchor)
                    .vega("font-family", self.family)
                    .num("font-size", self.font_size)
                    .quick_some("font-style", self.legend.label.font.style.as_deref())
                    .set("font-weight", self.weight.clone());
                let halo = self.legend.label_halo(Role::Legend, (px, label_y), face.clone(), text).filter(|_| shown);
                let label = Node::text(Role::Legend, (px, label_y), face.set("fill", self.color).set_if(!shown, "opacity", "0"), text.as_str());
                halo.into_iter().chain([label])
            })
            .collect();
        nodes.push(Node::group(Role::Legend, ::layout::contract::legend_label_attrs(None, false), labels));
        nodes
    }
}

/// What the facet's color channel paints.
enum FacetColor {
    /// A date-like color on a time scale, in day numbers.
    Dates { min: f64, max: f64, aware: bool },
    Gradient { min: f64, max: f64, ticks: Vec<f64>, scale: Option<ContinuousColor> },
    Categories(CategoryScale),
}

/// A `multiples` heatmap: the composite of one plot per panel.
pub(crate) fn render(payload: &Payload, fonts: &FontBook) -> Result<String, Diagnostic> {
    let folded = fold_wide_y(payload)?;
    let payload = folded.as_ref().unwrap_or(payload);
    let Prelude { r, kind, types, .. } = Prelude::of(payload)?;
    crate::families::heatmap::axis_label_rules(&r).refuse_all("a faceted heatmap's shared x axis does not take label rules")?;
    render_facet(payload, fonts, &r, kind, &types)
}

fn render_facet(
    payload: &Payload,
    fonts: &FontBook,
    r: &HeatmapResolved,
    kind: ColorKind,
    types: &column_types::ColumnTypes,
) -> Result<String, Diagnostic> {
    let mc = r.multiples.as_ref().expect("render dispatched on multiples");
    if r.style.strip_key {
        return Err(::bind::families::heatmap::Unsupported::StripKeyMultiples.raised(&r.id));
    }
    if r.style.label_divides {
        return Err(::bind::families::heatmap::Unsupported::LabelDividesMultiples.raised(&r.id));
    }
    let independent = mc.scale == "independent";
    let legend_edge = facet_compose::facet_legend_edge(&r.legend.position);
    let ax_x = &r.style.axis_x;
    let ax_y = &r.style.axis_y;
    if r.panel_axes.is_empty() {
        return Err("heatmap: multiples with no baked panel_axes — resolve() should always supply at least one".into());
    }
    let axes = &r.panel_axes;
    let (rows, x_grain, _) = date_dimension(&payload.schema.rows, &payload.rows, &r.x, &r.style.axis_x.x_axis(), true)?;
    let rows = if r.is_flat() { super::heatmap::with_flat_column(rows) } else { rows };
    // Vega-Lite decides which scales a panel narrows from the data as authored;
    // only the domains it then draws follow the rows with a valid color.
    let authored_panels = ::bind::multiples::regroup(axes, &rows).map_err(|e| format!("heatmap: {e}"))?;
    let rows = drop_invalid_color_rows(rows, &r.color, kind, r.style.color_gradient.null_color.is_some());
    let panels = ::bind::multiples::regroup(axes, &rows).map_err(|e| format!("heatmap: {e}"))?;
    let panel_rows_n = ::bind::multiples::panel_axis_cardinality(axes, mc.rows.as_deref());
    let panel_cols_n = ::bind::multiples::panel_axis_cardinality(axes, mc.columns.as_deref());
    let missing = ::bind::multiples::empty_leading_cells(panels.len(), panel_rows_n, panel_cols_n)?;
    let index_of = |field: &Option<String>| field.as_deref().and_then(|f| axes.iter().position(|a| a.field == f));

    // ── Which scales FacetFeature frees per panel ─────────────────────────
    let x_first = first_appearance(&rows, &r.x);
    let x_sort = axis_sort(r.sort.as_ref(), x_grain);
    let x_domain = dimension_sort_domain(&rows, &r.x, x_first, x_sort, SortAggregate::Min, "heatmap")?;
    let y_shared =
        dimension_sort_domain(&rows, &r.y, first_appearance(&rows, &r.y), r.sort.as_ref(), SortAggregate::Min, "heatmap")?;
    if x_domain.is_empty() || y_shared.is_empty() {
        return Err("heatmap: multiples with no x or y values".into());
    }
    // `_domain_subset_narrowing_candidates`: a columns-only facet narrows x
    // per panel, and Vega then draws the x axis in every cell.
    let x_narrowed = mc.rows.is_none() && panel_domain_is_proper_subset(&authored_panels, axes, &r.x);
    let naive_panel_w = budget::facet_panel_width(payload.width, panel_cols_n, false, 0.0);
    let y_label_family = ax_y.labels.font.family_or("sans-serif");
    let y_label_fs = ax_y.labels.font.size_or(11.0);
    let y_label_limit = ax_y.labels.max_width.unwrap_or(vega_fit::DEFAULT_VL_LABEL_LIMIT);
    let y_raw_widths: Vec<(String, f64)> = y_shared
        .iter()
        .map(|band| ax_y.labels.measure(fonts, band, y_label_fs).map(|w| (band.clone(), w)))
        .collect::<Result<_, _>>()?;
    let widest_y = y_raw_widths.iter().fold(0.0_f64, |acc, (_, w)| acc.max(*w));
    let y_axis_px = if mc.columns.is_some() { facet_extra_axis_px(&ax_y.labels, &y_shared, fonts)? } else { 0.0 };
    let ghost = r.style.axis_y.mirror_ghost("heatmap")?;
    let mirror = ghost.is_some();
    // The ghost's own format reads each band as the number d3 sees (`gate_label_format`).
    let ghost_texts: Option<std::collections::HashMap<String, String>> = match &ghost {
        Some(g) if g.format.is_some() || g.ruler.is_some() => {
            let values: Vec<f64> = y_shared.iter().map(|band| crate::common::js_number(band)).collect();
            Some(y_shared.iter().cloned().zip(g.texts(&values, &y_shared)?).collect())
        }
        _ => None,
    };
    // `facet_independent_channels`: a mirrored y never narrows, since the ghost
    // layer would be instantiated once per panel.
    let y_subset_narrowed = !mirror
        && panel_domain_is_proper_subset(&authored_panels, axes, &r.y)
        && budget::extra_axis_is_affordable(naive_panel_w, y_axis_px);
    // An independent scale gives every cell its own y axis, whatever its domain.
    let y_narrowed = independent || y_subset_narrowed;
    let cell_x_axis = x_narrowed;
    let extra_axis_px = if y_subset_narrowed && mc.columns.is_some() { y_axis_px } else { 0.0 };

    // ── Axes and color ───────────────────────────────────────────────────
    let usable_ratio = r
        .style
        .label_usable_ratio
        .ok_or("heatmap: label_usable_ratio absent (theme required for the x axis ladder)")?;
    let crowd_w = budget::facet_panel_width(payload.width, panel_cols_n, false, extra_axis_px);
    let x_title = crate::common::axis_title_text(&r.x, r.x_label.as_deref(), &r.field_labels)?;
    let (x_box, y_box) = budget::facet_title_boxes((payload.width, payload.height), (panel_cols_n, panel_rows_n), mirror, extra_axis_px);
    let x_title_paint = crate::common::wrapped_axis_title(&r.id, "x_label", &x_title, &ax_x.title.font, x_box.0, x_box.1, fonts)?;
    let x_axis = HeatmapXAxis::resolve(&x_domain, x_grain, ax_x, crowd_w, usable_ratio, fonts)?.with_title(x_title_paint, &ax_x.title);
    let y_tick_len = ax_y.tick_len();
    let y_own_side = crate::families::heatmap::y_labels_own_side(ax_y, false);
    let y_labels_end = ax_y.position.as_deref() != Some("right") && !y_own_side;
    let widest_label = widest_y.min(y_label_limit);
    // An own-side label grows back across the axis from its baked `labelPadding`; any other hangs
    // away from it, at the theme's padding.
    let y_label_pad = if y_own_side {
        widest_label + y_tick_len + BREATHING_ROOM_PX
    } else {
        y_tick_len + ax_y.labels.padding.ok_or("heatmap: axis_y.labels.padding absent (theme required)")?
    };
    let y_label_reach = if y_own_side { y_label_pad } else { y_label_pad + widest_label };
    let y_title = crate::common::axis_title_text(&r.y, r.y_label.as_deref(), &r.field_labels)?;
    let y_title_paint = crate::common::wrapped_axis_title(&r.id, "y_label", &y_title, &ax_y.title.font, y_box.0, y_box.1, fonts)?;
    let y_title_extra = crate::common::y_title_extra(&ax_y.title, &y_title_paint);
    let y_label_ws: Vec<(String, f64)> = y_raw_widths.iter().map(|(b, w)| (b.clone(), w.min(y_label_limit))).collect();
    let color = match kind {
        ColorKind::Categories => FacetColor::Categories(color_categories(types, r, &rows)?),
        ColorKind::Dates => {
            let (min, max, aware) = date_color_extent(types, &rows, &r.color)?;
            FacetColor::Dates { min, max, aware }
        }
        ColorKind::Gradient => {
            let (min, max, ticks, scale) = r.style.color_gradient.ladder(&rows, &r.color, r.legend.visible)?;
            FacetColor::Gradient { min, max, ticks, scale }
        }
    };
    let grad_id = format!("heat_grad-{}", crate::contract::scoped_id(&r.id));
    let cells = CellPaint {
        x_field: &r.x,
        y_field: &r.y,
        color_field: &r.color,
        fill: match &color {
            FacetColor::Gradient { min, max, scale, .. } => CellFill::Gradient {
                colors: GradientColors::new(&r.style.color_gradient, scale.as_ref()),
                min: *min,
                max: *max,
                null_fill: r.style.color_gradient.null_color.as_deref(),
            },
            FacetColor::Categories(scale) => CellFill::Categories(scale),
            FacetColor::Dates { min, max, aware } => CellFill::Dates { min: *min, max: *max, aware: *aware },
        },
        tooltip: tooltip_value_title(r)?.zip(r.style.tooltip_format.as_ref()),
        native_aria: false,
        x_header: HeaderFmt::of(&payload.schema.rows, &rows, &r.x, ax_x)?,
        y_header: HeaderFmt::of(&payload.schema.rows, &rows, &r.y, ax_y)?,
        link: r.datum_link((x_grain.is_some(), false, kind == ColorKind::Dates)),
        mirror,
        ghost_titles: Some((x_title.as_str(), y_title.as_str())),
        patterns: &r.patterns,
        conditional: r.style.conditional.as_ref(),
        labels: CellLabeling::of(r, &rows),
    };
    let marks = CellMarks::of(&r.style.rect_mark, payload.board_style.as_ref())?;
    let style = PanelStyle {
        ax_x,
        ax_y,
        cell_x_axis,
        cells,
        row: RowStyle {
            size: y_label_fs,
            weight: ax_y.labels.font.weight_str(),
            style: ax_y.labels.font.style.clone(),
            color: ax_y.labels.font.color.as_deref().unwrap_or("#626366").to_string(),
            family: y_label_family.to_string(),
            tick_len: y_tick_len,
            ticks: ax_y.ticks.clone(),
            pad: y_label_pad,
            reach: y_label_reach,
            primary: ax_y.position.as_deref() == Some("right"),
            mirror,
            own_side: y_own_side,
            title: y_title_paint.clone(),
            title_style: ax_y.title.clone(),
            title_extra: y_title_extra,
            own: y_narrowed,
            mark_reach: marks.reach,
        },
        marks,
        y_label_ws: &y_label_ws,
        y_title: &y_title_paint,
        ghost_texts: ghost_texts.as_ref(),
    };

    // A partition field the chart also encodes stays a column of its own
    // panel's rows in Vega-Lite; `regroup` strips it, so it is restored.
    let panel_rows: Vec<Vec<Map<String, Value>>> = panels
        .iter()
        .map(|panel| {
            panel
                .rows
                .iter()
                .map(|row| {
                    let mut row = row.clone();
                    for (axis, value) in axes.iter().zip(&panel.key) {
                        row.insert(axis.field.clone(), value.clone());
                    }
                    row
                })
                .collect()
        })
        .collect();
    let panel_y_domains: Vec<Vec<String>> = panel_rows
        .iter()
        .map(|rows| if y_narrowed { narrowed_domain(rows, &r.y, r.sort.as_ref()) } else { Ok(y_shared.clone()) })
        .collect::<Result<_, String>>()?;
    // A narrowed x gives every panel the bands it holds, in its own order.
    let panel_x: Vec<(Vec<String>, HeatmapXAxis)> = panel_rows
        .iter()
        .map(|rows| {
            let domain = if x_narrowed {
                narrowed_domain(rows, &r.x, x_sort)?
            } else {
                x_domain.clone()
            };
            let axis = if x_narrowed {
                x_axis.restricted_to(&domain)
            } else {
                x_axis.clone()
            };
            Ok((domain, axis))
        })
        .collect::<Result<_, String>>()?;
    let header_font_family = r.legend.label.font.family.clone().unwrap_or_else(|| "sans-serif".into());

    // ── Chrome above the grid ─────────────────────────────────────────────
    let pad = payload.padding.as_ref();
    let avail_w = payload.width - pad.map_or(0.0, |p| p.left + p.right);
    let title_src = TitleSource {
        family: "heatmap",
        title: r.title.as_deref(),
        subtitle: r.subtitle.as_deref(),
        title_font: r.style.title_font.as_ref(),
        title_style: r.title_style.as_ref(),
    };
    let title_plan = match layout_title(&title_src, fonts, avail_w)? {
        TitleLayout::Plan(plan) => {
            plan.warn_truncated(&r.id);
            Some(plan)
        }
        TitleLayout::Untitled => None,
    };
    let legend_title = crate::families::legend::legend_title_text(&r.color, &r.legend, &r.field_labels)?;
    let leg_labels: Vec<String> = match &color {
        FacetColor::Gradient { ticks, scale, .. } => {
            legend_labels(ticks, r.style.tooltip_format.as_ref().map(|f| f.spec.as_str()), scale.as_ref().and_then(ContinuousColor::pivot_span))?
        }
        FacetColor::Categories(_) | FacetColor::Dates { .. } => Vec::new(),
    };
    // The mirror's ghost rule layer strokes the same color, which turns the
    // gradient into a symbol legend: a circle per ladder rung.
    let ladder_symbols = mirror && kind != ColorKind::Categories;
    let legend = match &color {
        FacetColor::Gradient { min, max, ticks, scale } if !ladder_symbols => r
            .legend
            .visible
            .then(|| {
                let colors = GradientColors::new(&r.style.color_gradient, scale.as_ref());
                GradientLegend::resolve(r, colors, &grad_id, (*min, *max, ticks), &leg_labels, fonts)?
                    .with_title(&r.legend, legend_title.clone(), fonts)
            })
            .transpose()?,
        _ => None,
    };
    let ladder: Vec<(String, String)> = match &color {
        FacetColor::Gradient { min, max, ticks, scale } if ladder_symbols => leg_labels
            .iter()
            .zip(ticks)
            .map(|(label, &tick)| Ok((label.clone(), GradientColors::new(&r.style.color_gradient, scale.as_ref()).at(*min, *max, tick)?)))
            .collect::<Result<_, String>>()?,
        FacetColor::Dates { min, max, aware } if ladder_symbols => {
            date_legend_ticks(*min, *max, SYMBOL_LEGEND_TICK_COUNT, r.legend.values.as_deref(), *aware)?
                .into_iter()
                .map(|day| Ok((::bind::temporal::date_label(day, *aware, true)?, date_color(*min, *max, day))))
                .collect::<Result<_, String>>()?
        }
        _ => Vec::new(),
    };
    let symbol_entries: Vec<LegendEntry> = match &color {
        FacetColor::Categories(scale) => category_legend_entries(scale, r.legend.values.as_deref()),
        FacetColor::Gradient { .. } | FacetColor::Dates { .. } => ladder
            .iter()
            .map(|(label, fill)| LegendEntry { label, fill, symbol: None, series_key: None, recede: None, action: None })
            .collect(),
    };
    // A time-scale bar's ladder follows its drawn length, so it is measured and
    // painted per unit; probing both length extremes here raises its errors once.
    let dates = match &color {
        FacetColor::Dates { min, max, aware } if r.legend.visible && !ladder_symbols => Some(crate::families::heatmap::date_scale(*min, *max, *aware)),
        _ => None,
    };
    if let Some(scale) = &dates {
        for unit in [(0.0, 0.0), (f64::MAX, f64::MAX)] {
            GradientAt::measure(&r.legend, None, scale, (&grad_id, &legend_title), fonts, unit)?;
        }
    }
    let entry_symbol = if ladder_symbols { LegendSymbol::Circle } else { LegendSymbol::FilledSquare };
    let symbol_legend = (r.legend.visible && (kind == ColorKind::Categories || ladder_symbols))
        .then(|| vega_legend(&symbol_entries, false, &legend_title, &r.legend, fonts))
        .transpose()?;
    let render_pass = |plot_w: f64, plot_h: f64, value_axis_right_overhang: f64| -> Result<_, Diagnostic> {
        Ok(panel_rows
            .iter()
            .zip(&panel_y_domains)
            .zip(&panel_x)
            .enumerate()
            .map(|(i, ((rows, y_domain), (x_domain, x_axis)))| {
                let right = RightAxis {
                    paint: (missing + i) % panel_cols_n == panel_cols_n - 1,
                    fold: panel_cols_n == 1,
                    overhang: value_axis_right_overhang,
                };
                render_panel(&style, rows, (x_domain, x_axis), y_domain, (plot_w, plot_h), right, fonts)
            })
            .collect::<Result<Vec<_>, Diagnostic>>()?)
    };
    let chrome = FacetChrome {
        title: title_plan.as_ref().map(|plan| TitleChrome {
            ink: plan.ink.clone(),
            paint: Box::new(|x, y| plan.nodes(&title_src, x, y)),
        }),
        legends: legend
            .as_ref()
            .map(|legend| LegendChrome {
                edge: legend_edge,
                width: Box::new(|panel_w, panel_h| legend.box_width(legend.bar_len(panel_w, panel_h))),
                height: Box::new(|panel_h| legend.height(legend.bar_len(0.0, panel_h))),
                paint: Box::new(|x, y, panel_w, panel_h| legend.nodes(x, y, legend.bar_len(panel_w, panel_h), r.canvas.as_str())),
            })
            .into_iter()
            .chain(dates.as_ref().map(|scale| LegendChrome {
                edge: legend_edge,
                width: Box::new(|panel_w, panel_h| {
                    GradientAt::measure(&r.legend, None, scale, (&grad_id, &legend_title), fonts, (panel_w, panel_h))
                        .expect("probed at both length extremes")
                        .0
                }),
                height: Box::new(|panel_h| {
                    GradientAt::measure(&r.legend, None, scale, (&grad_id, &legend_title), fonts, (0.0, panel_h))
                        .expect("probed at both length extremes")
                        .1
                }),
                paint: Box::new(|x, y, panel_w, panel_h| {
                    GradientAt::nodes(&r.legend, None, scale, (&grad_id, &legend_title), fonts, (panel_w, panel_h), (x, y), r.canvas.as_str())
                        .expect("probed at both length extremes")
                }),
            }))
            .chain(symbol_legend.as_ref().map(|symbols| LegendChrome {
                edge: legend_edge,
                width: Box::new(|_, _| symbols.box_w),
                height: Box::new(|_| symbols.box_h()),
                paint: Box::new(|x, y, _, _| {
                    drawn_symbol_legend(&symbol_entries, symbols, &r.legend, entry_symbol, x, y, false, r.canvas.as_str()).into_iter().collect()
                }),
            }))
            .collect(),
    };
    let spec = FacetSpec {
        family: "heatmap",
        panels: &panels,
        axes,
        panel_rows_n,
        panel_cols_n,
        row_axis_idx: index_of(&mc.rows),
        col_axis_idx: index_of(&mc.columns),
        has_mirror: mirror,
        left_axis_only: false,
        left_title: None,
        mirror_in_panel: true,
        own_value_axes: independent,
        y_axes_in_cells: independent || y_narrowed,
        extra_axis_px,
        cell_x_axis,
        x_style: ax_x,
        axis_facts: facet_compose::FacetAxes::of(ax_x, &r.style.axis_y),
        header_font_family: &header_font_family,
        background: r.background.as_str(),
        panel_w_guess: crate::families::multiples::panel_width(payload, panel_cols_n, mirror, extra_axis_px, crate::ViewScale::Discrete)?,
    };
    let row_axis = (!y_narrowed && ax_y.position.as_deref() != Some("right")).then_some(RowAxisSpec {
        reserve: y_label_reach + y_title_extra,
        label_x: AXIS_TRANSLATE - y_label_pad,
        label_anchor: if y_labels_end { "end" } else { "start" },
        title_x: AXIS_TRANSLATE - y_label_reach,
        title: &y_title_paint,
        title_style: &ax_y.title,
        hugs_labels: None,
    });
    Ok(print(&[facet_compose::compose_facet_full(payload, fonts, &spec, Some(&chrome), row_axis.as_ref(), &render_pass)?]))
}

#[cfg(test)]
mod tests {
    use super::{facet_extra_axis_px, narrowed_domain, AxisLabels, CHROME_PX};
    use ::bind::rows::ChartSort;
    use measure::FontBook;
    use serde_json::{Map, Value};

    fn labels_at(weight: &str, max_width: Option<f64>) -> AxisLabels {
        serde_json::from_value(serde_json::json!({
            "font": {"family": "'Inter Variable', Inter", "size": 11.0, "weight": weight},
            "max_width": max_width,
        }))
        .expect("axis labels parse")
    }

    fn shipped_fonts() -> FontBook {
        FontBook::load_dir(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../src/dbt_charts/core/render/fonts"
        ))
        .expect("shipped fonts load")
    }

    /// A narrowed panel is Vega's own sort over its rows: the bands it holds,
    /// ranked by the `min` of the sort field in that panel alone.
    #[test]
    fn a_narrowed_panel_ranks_its_bands_by_its_own_rows() {
        let rows: Vec<Map<String, Value>> = [("a", 5.0), ("b", 1.0), ("c", 9.0), ("a", 2.0)]
            .iter()
            .map(|(x, v)| serde_json::json!({"x": x, "v": v}).as_object().unwrap().clone())
            .collect();
        let sort = |order| ChartSort { by: "v".into(), order };
        assert_eq!(narrowed_domain(&rows, "x", None).unwrap(), ["a", "b", "c"]);
        assert_eq!(narrowed_domain(&rows, "x", Some(&sort(::bind::rows::SortDir::Asc))).unwrap(), ["b", "a", "c"]);
        assert_eq!(narrowed_domain(&rows, "x", Some(&sort(::bind::rows::SortDir::Desc))).unwrap(), ["c", "a", "b"]);
    }

    /// `facet_extra_axis_width_px` (`_cartesian.py:1151`) sizes the extra axis
    /// with the labels' painted weight, and clamps the widest at the label limit.
    #[test]
    fn the_extra_axis_costs_more_when_its_labels_paint_bold() {
        let fonts = shipped_fonts();
        let bands = ["Northeast Territory".to_string(), "Southwest".to_string()];
        let regular = facet_extra_axis_px(&labels_at("400", None), &bands, &fonts).unwrap();
        let bold = facet_extra_axis_px(&labels_at("800", None), &bands, &fonts).unwrap();
        assert!(bold - regular > 1.0, "{regular} vs {bold}");
        assert_eq!(facet_extra_axis_px(&labels_at("semibold", None), &bands, &fonts).unwrap(), regular);
        assert_eq!(facet_extra_axis_px(&labels_at("800", Some(40.0)), &bands, &fonts).unwrap(), CHROME_PX + 40.0);
    }

    /// The extra axis budgets the cased text it paints: capitals run wider than lowercase.
    #[test]
    fn the_extra_axis_costs_what_the_cased_labels_measure() {
        let fonts = shipped_fonts();
        let bands = ["Northeast Territory".to_string(), "Southwest".to_string()];
        let at = |case: &str| {
            let mut labels = labels_at("400", None);
            labels.font.case = Some(case.into());
            facet_extra_axis_px(&labels, &bands, &fonts).unwrap()
        };
        assert!(at("upper") > at("none") && at("none") > at("lower"), "{} {} {}", at("upper"), at("none"), at("lower"));
    }
}

#[cfg(test)]
mod composite {
    use super::*;
    use serde_json::json;

    fn set(p: &mut Payload, path: &str, value: Value) {
        let mut at = &mut p.resolved;
        let keys: Vec<&str> = path.split('.').collect();
        for key in &keys[..keys.len() - 1] {
            at = at.as_object_mut().unwrap().entry(*key).or_insert_with(|| json!({}));
        }
        at[keys[keys.len() - 1]] = value;
    }

    fn fonts() -> FontBook {
        FontBook::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../src/dbt_charts/core/render/fonts"))
            .expect("shipped fonts load")
    }

    fn fixture(name: &str) -> Payload {
        let text = match name {
            "rows" => include_str!("../../../fixtures/scatter-heatmap/heatmap-rows-color-title.json"),
            "columns" => include_str!("../../../fixtures/scatter-heatmap/heatmap-columns-color-title.json"),
            "grid" => include_str!("../../../fixtures/scatter-heatmap/heatmap-grid-color-title.json"),
            other => panic!("no fixture {other}"),
        };
        serde_json::from_str(text).expect("fixture deserializes")
    }

    /// The composite prints its panels, axes and legends from nodes; the bytes are the ones the
    /// string-building composite wrote.
    #[test]
    fn the_composite_prints_the_pinned_bytes() {
        let mut cases: Vec<(&str, Payload, &str)> = vec![("rows", fixture("rows"), include_str!("heatmap_facet_golden/rows.svg"))];
        let mut mirror = fixture("grid");
        set(&mut mirror, "style.axis_y.mirror", json!(true));
        set(&mut mirror, "style.axis_y.ticks.visible", json!(true));
        cases.push(("grid_mirror", mirror, include_str!("heatmap_facet_golden/grid_mirror.svg")));
        let mut independent = fixture("columns");
        set(&mut independent, "multiples.scale", json!("independent"));
        set(&mut independent, "style.axis_y.title.visible", json!(true));
        set(&mut independent, "y_label", json!("Series <&>"));
        set(&mut independent, "style.axis_y.ticks.visible", json!(true));
        cases.push(("columns_independent", independent, include_str!("heatmap_facet_golden/columns_independent.svg")));
        let mut right = fixture("grid");
        set(&mut right, "style.axis_y.position", json!("right"));
        set(&mut right, "style.axis_y.labels.align", json!("right"));
        set(&mut right, "style.axis_y.title.visible", json!(true));
        set(&mut right, "legend.position.edge", json!("bottom"));
        cases.push(("grid_right", right, include_str!("heatmap_facet_golden/grid_right.svg")));
        for (name, payload, golden) in cases {
            let svg = crate::in_payload_scope(&payload, || render(&payload, &fonts())).expect("renders");
            assert!(svg == golden.trim_end_matches('\n'), "{name}: printed bytes differ from heatmap_facet_golden/{name}.svg");
        }
    }
}
