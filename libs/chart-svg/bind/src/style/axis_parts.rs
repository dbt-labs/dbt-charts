//! An axis's parts as walked: grid, domain line, ticks, labels and title. The rungs of an
//! [`AxisLadder`] are projected onto the shared axis shape and laid, lowest first, over the
//! placing scope's `charts.axis`, so the cascade resolves tokens, named fonts and inherited
//! leaves once; the axis's total is what the scope's `charts.axis` ends as (the scope is
//! `ChartStyles.scope`).

use board_model::style::axis::{
    AxisMirror, AxisYLabelPosition, SwitchOrPixels, TextAlign, ValueAxisPosition, XAxisPosition,
    AxisTicksStylePatch, BaseAxisStyle, BaseAxisStylePatch,
};
use board_model::style::font::{FontSlant, LetterCase};
use board_model::style::charts::ChartsStyle;
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic};
use display_text::font::font_is_tabular;
use model_core::{DropNulls, Engine, Patch, Resolved, Tri};

use super::axis::{AxisLadder, AxisName, AxisRung, TicksShown};
use crate::column_kind::ChannelType;
use crate::formats::{is_time_format, ResolvedFormat};
use crate::families::cartesian::unsupported;
use crate::walk::sparse;
use crate::bound::{TickCadence, AxisLabeling, AxisStyle, Side, Face, LabelCrowding, Labels, Line, Ticks, Title, TornBaseline};

/// An `auto` x tick visibility is unset after the cascade, as `unset_autos` leaves it.
fn visible(rule: &Option<Engine<bool, board_model::rule::Auto>>) -> Option<bool> {
    match rule {
        Some(Engine::Value(shown)) => Some(*shown),
        Some(Engine::Rule(_)) | None => None,
    }
}

impl AxisRung<'_> {
    /// The rung on the shared axis shape; `None` for the rungs that are not a style layer here.
    fn shared(&self) -> Option<Patch<BaseAxisStyle>> {
        Some(match self {
            AxisRung::Axis(p) => (*p).clone(),
            AxisRung::Quantitative(p) => p.base.clone(),
            AxisRung::Band(p) => p.base.clone(),
            AxisRung::X(p) => BaseAxisStylePatch {
                grid: p.grid.clone(),
                line: p.line.clone(),
                ticks: AxisTicksStylePatch { visible: visible(&p.ticks.visible), rest: p.ticks.rest.clone() },
                labels: p.labels.label.clone(),
                title: p.title.clone(),
                scale: Tri::Unset,
            },
            AxisRung::Y(p) => BaseAxisStylePatch {
                grid: p.grid.clone(),
                line: p.line.clone(),
                ticks: p.ticks.clone(),
                labels: p.labels.label.clone(),
                title: p.title.clone(),
                scale: Tri::Unset,
            },
            AxisRung::Total(_) | AxisRung::Column(_) => return None,
        })
    }
}

impl AxisLadder<'_> {
    fn y_position(&self) -> Option<&Engine<ValueAxisPosition, board_model::rule::Auto>> {
        self.merged.y(|p| sparse(&p.position))
    }

    /// Whether the highest rung that sets `position` puts the value axis above the plot.
    pub(crate) fn value_axis_top(&self) -> bool {
        matches!(self.y_position(), Some(Engine::Value(ValueAxisPosition::Top)))
    }

    /// Where the axis sits: `position` off the highest rung that sets it. A y axis' `auto` flips
    /// to the right for endpoint labels, which no ported family draws, and where the family has no
    /// rail to yield the right side to (`y_auto_right`, a scatter or a line:
    /// `bake_ay_position_right`).
    pub(crate) fn side(&self, y_auto_right: bool, family: &str) -> Result<Side, Diagnostic> {
        match self.axis {
            AxisName::X => {
                match (self.horizontal_bar, self.position_x()) {
                    (false, Some(XAxisPosition::Top)) => Ok(Side::Top),
                    (false, Some(XAxisPosition::Bottom) | None) => Ok(Side::Bottom),
                    (true, Some(XAxisPosition::Left) | None) => Ok(Side::Left),
                    (true, Some(XAxisPosition::Right)) => Ok(Side::Right),
                    // A bar settles its edges (`settle_axis_edges`): its own wrong edge was refused there, and an inherited one is dropped.
                    (false, Some(XAxisPosition::Left | XAxisPosition::Right)) if family == "bar" => Ok(Side::Bottom),
                    (false, Some(XAxisPosition::Left | XAxisPosition::Right)) => {
                        Err(unsupported(format!("a {family} x axis sits on the top or bottom edge, never `position: left` or `right`")))
                    }
                    (true, Some(XAxisPosition::Top | XAxisPosition::Bottom)) => Ok(Side::Left),
                }
            }
            AxisName::Y => {
                match self.y_position() {
                    Some(Engine::Value(ValueAxisPosition::Top)) if self.horizontal_bar => Ok(Side::Top),
                    _ if self.horizontal_bar => Ok(Side::Bottom),
                    Some(Engine::Value(ValueAxisPosition::Right)) => Ok(Side::Right),
                    Some(Engine::Value(ValueAxisPosition::Left)) => Ok(Side::Left),
                    Some(Engine::Value(ValueAxisPosition::Top | ValueAxisPosition::Bottom)) if family != "bar" => {
                        Err(unsupported(format!("a {family} y axis sits on the left or right edge, never `position: top` or `bottom`")))
                    }
                    _ if y_auto_right => Ok(Side::Right),
                    _ => Ok(Side::Left),
                }
            }
        }
    }

    /// A horizontal bar's `position` naming an edge its orientation gives the other axis
    /// (`settle_axis_edges`): the chart's own is `ERR-AXIS-POSITION-WRONG-EDGE`; a board's or theme's
    /// is dropped (the axis keeps its own edge, `side`) with `WARN-AXIS-POSITION-NOT-APPLIED`.
    pub(crate) fn wrong_edge(&self, chart_id: &str) -> Result<Option<Diagnostic>, Diagnostic> {
        if !self.horizontal_bar {
            return Ok(None);
        }
        fn y_position<'l>(layer: &'l super::axis::Layer<'_>) -> Tri<&'l Engine<ValueAxisPosition, board_model::rule::Auto>> {
            match &layer.rung {
                AxisRung::Y(p) => sparse(&p.position),
                _ => Tri::Unset,
            }
        }
        let (axis, other, role, other_role, allowed, merged, own) = match self.axis {
            AxisName::X => (
                "axis_x", "axis_y", "category", "value", "left or right",
                self.position_x().map(|p| p.as_str()),
                self.rungs.rungs().filter(|l| l.own).find_map(|l| match &l.rung {
                    AxisRung::X(p) => match p.position.as_ref() {
                        Tri::Value(p) => Some(p.as_str()),
                        _ => None,
                    },
                    _ => None,
                }),
            ),
            AxisName::Y => (
                "axis_y", "axis_x", "value", "category", "top or bottom",
                self.y_position().and_then(|p| match p { Engine::Value(p) => Some(p.as_str()), Engine::Rule(_) => None }),
                self.rungs.rungs().filter(|l| l.own).find_map(|l| match y_position(l) {
                    Tri::Value(Engine::Value(p)) => Some(p.as_str()),
                    _ => None,
                }),
            ),
        };
        let wrong = |position: &str| match self.axis {
            AxisName::X => matches!(position, "top" | "bottom"),
            AxisName::Y => matches!(position, "left" | "right"),
        };
        if let Some(position) = own.filter(|p| wrong(p)) {
            let hint = format!("To move the {other_role} axis there, use `{other}.position: {position}`.");
            return Err(diag::err_axis_position_wrong_edge(chart_id, axis, position, role, "horizontal", allowed, hint));
        }
        Ok(merged.filter(|p| wrong(p)).map(|position| diag::warn_axis_position_not_applied(chart_id, format!("{axis}.position: {position}"), format!("{other}.position: {position}")).with_field(format!("{axis}.position"))))
    }

    /// The x axis's `position`.
    pub fn position_x(&self) -> Option<&XAxisPosition> {
        self.merged.position_x()
    }

    /// The ruler layer: the shared axis face's family, when the board's tier hands this axis a
    /// tabular one.
    fn ruler_face(&self, scope: &Resolved<Style>) -> Option<Patch<BaseAxisStyle>> {
        let charts = &scope.total.charts;
        let shared = &charts.axis.labels.font;
        let by_axis = match self.axis {
            AxisName::X => &charts.axis_x.labels.label.font,
            AxisName::Y => &charts.axis_y.labels.label.font,
        };
        let by_type = (self.channel == ChannelType::Quantitative).then_some(&charts.axis_quantitative.base.labels.font);
        // Each leaf takes the most specific tier that sets it, as the cascade does.
        let family = by_type.and_then(|f| f.family.as_ref()).or(by_axis.family.as_ref()).unwrap_or(&shared.family);
        let features = by_type.and_then(|f| f.features.as_ref()).or(by_axis.features.as_ref()).unwrap_or(&shared.features);
        font_is_tabular(family.as_ref(), features).then(|| {
            let mut swap = BaseAxisStylePatch::default();
            swap.labels.font.family = Some(shared.family.clone());
            swap.labels.font.features = Some(shared.features.clone());
            swap
        })
    }

    /// The board's tiers laid over `scope` rung by rung.
    fn laid(&self, scope: &Resolved<Style>, horizontal_ruler: bool) -> Result<Resolved<Style>, Diagnostic> {
        if let Some((.., laid)) = self.laid.borrow().iter().find(|(over, ruler, _)| over.is(scope) && *ruler == horizontal_ruler) {
            return Ok(laid.clone());
        }
        let laid = self.laid_afresh(scope, horizontal_ruler)?;
        self.laid.borrow_mut().push((scope.clone(), horizontal_ruler, laid.clone()));
        Ok(laid)
    }

    fn laid_afresh(&self, scope: &Resolved<Style>, horizontal_ruler: bool) -> Result<Resolved<Style>, Diagnostic> {
        let mut ruler = horizontal_ruler.then(|| self.ruler_face(scope)).flatten();
        let mut layers = Vec::new();
        for layer in self.rungs.lowest_first() {
            // The board's layers are the overlays below the first rung that is not.
            if !layer.overlay && !matches!(layer.rung, AxisRung::Total(_)) {
                layers.extend(ruler.take().map(|ruler| (ruler, false)));
            }
            let Some(shared) = layer.rung.shared() else { continue };
            let mut dropped = shared.clone();
            dropped.drop_nulls();
            let nulls = dropped != shared;
            layers.push(if layer.overlay { (dropped, false) } else { (shared, nulls) });
        }
        layers.extend(ruler.map(|ruler| (ruler, false)));
        // Layers that each apply incrementally lay as their merge, in one cascade pass; one that restarts the cascade lays alone.
        // A null ends the merge: a later value replaces a null whole, but merges deep into what the null replaced.
        let mut resolved = scope.clone();
        let mut run: Option<Patch<Style>> = None;
        for (axis, nulls) in layers {
            let mut upper = Patch::<Style>::default();
            upper.charts.axis = axis;
            if !resolved.applies_incrementally(&upper) {
                if let Some(merged) = run.take() {
                    resolved = lay(&resolved, &merged)?;
                }
                resolved = lay(&resolved, &upper)?;
                continue;
            }
            match &mut run {
                Some(merged) => merged.merge(upper),
                None => run = Some(upper),
            }
            if let Some(merged) = run.take_if(|_| nulls) {
                resolved = lay(&resolved, &merged)?;
            }
        }
        match run {
            Some(merged) => lay(&resolved, &merged),
            None => Ok(resolved),
        }
    }

    /// What decides whether the ladder `format` labels takes a magnitude ruler and where it anchors
    /// (`build_resolved_axis`: the forced-right flags, `start_anchored`, the label
    /// font's tabular verdict), over the same walked tiers [`Self::parts`] draws. `column_forming`: its
    /// ticks stack in a column.
    #[allow(clippy::too_many_arguments)]
    pub fn labeling(&self, scope: &Resolved<Style>, chart_id: &str, family: &str, horizontal_ruler: bool, y_auto_right: bool, format: &ResolvedFormat, column_forming: bool, side: Option<Side>) -> Result<AxisLabeling, Diagnostic> {
        let resolved = self.laid(scope, horizontal_ruler)?;
        let labels = &resolved.total.charts.axis.labels;
        let font_family = labels.font.family.as_ref().to_string();
        let tabular = font_is_tabular(&font_family, &labels.font.features);
        let side = match side {
            Some(side) => side,
            None => self.side(y_auto_right, family)?,
        };
        let edge = match (side, horizontal_ruler) {
            (_, true) => None,
            (Side::Left, _) => Some("left"),
            (Side::Right, _) => Some("right"),
            _ => None,
        };
        let authored = match &labels.align {
            Engine::Value(align) => Some(align),
            Engine::Rule(_) => None,
        };
        let is_number_spec = !d3rs::format_spec::is_number_name(&format.spec) && !is_time_format(&format.spec) && d3rs::format::parse_parts(&format.spec).is_ok();
        let force_right = self.channel == ChannelType::Quantitative
            && (format.is_house() || (authored.is_none() && is_number_spec))
            && edge == Some("right")
            && (!column_forming || tabular);
        // An absolute align passes through, inward and outward resolve
        // against the edge.
        let own_side = match (authored, edge) {
            (Some(TextAlign::Left), _) => Some("left"),
            (Some(TextAlign::Right), _) => Some("right"),
            (Some(TextAlign::Center), _) => Some("center"),
            (Some(TextAlign::Inward), Some(edge)) => Some(edge),
            (Some(TextAlign::Outward), Some("right")) => Some("left"),
            (Some(TextAlign::Outward), Some(_)) => Some("right"),
            (Some(_), None) | (None, _) => None,
        };
        let align = if force_right { Some("right") } else { own_side };
        let case = labels.font.case.as_str();
        let fallback = d3rs::numeral_scale::label_align_fallback_fires(align, edge, case);
        Ok(AxisLabeling {
            chart_id: chart_id.to_string(),
            family: font_family,
            column_forming,
            label_expr: self.labels_expr().is_some(),
            tabular,
            start_anchored: d3rs::numeral_scale::render_align(align, edge, fallback) == Some("left"),
            align,
            literal_forced_right: force_right && !format.is_house(),
            axis_key: if self.axis == AxisName::X { "axis_x" } else { "axis_y" },
        })
    }

    /// The y axis's `mirror`, `None` where neither the author nor the theme sets it.
    pub fn mirror(&self) -> Option<&AxisMirror> {
        self.merged.y(|p| p.mirror.as_ref())
    }

    /// The axis's parts as if its grid and title were shown: the template a dual axis restores a hidden title in and a layer's
    /// `grid.visible: true` over a hidden grid draws with (`LayerGrid::of`).
    pub fn shown_parts(&self, scope: &Resolved<Style>, family: &str) -> Result<AxisStyle, Diagnostic> {
        let resolved = self.laid(scope, false)?;
        let mut axis = resolved.total.charts.axis.clone();
        axis.grid.visible = true;
        axis.title.visible = Engine::Value(true);
        Ok(self.without_band_flush(parts_of(&axis, self.side(true, family)?, family, None, true, None)?))
    }

    /// A band axis never flushes its end labels, whatever `labels.flush` says: only a quantitative or time axis reads it.
    fn without_band_flush(&self, mut parts: AxisStyle) -> AxisStyle {
        if !matches!(self.channel, ChannelType::Quantitative | ChannelType::Temporal) {
            for labels in parts.labels.iter_mut().chain(parts.hidden_labels.iter_mut()) {
                labels.flush = None;
            }
        }
        parts
    }

    /// The axis's parts, the rungs laid over `scope`.
    #[allow(clippy::too_many_arguments)]
    pub fn parts(&self, scope: &Resolved<Style>, family: &str, horizontal_ruler: bool, y_auto_right: bool, caps_bottom: bool, labeled: bool, band_format: Option<String>) -> Result<AxisStyle, Diagnostic> {
        let mut resolved = self.laid(scope, horizontal_ruler)?;
        if self.ignores_visibility {
            let total = std::sync::Arc::make_mut(&mut resolved.total);
            total.charts.axis.labels.visible = Engine::Value(true);
            if !total.charts.axis.ticks.visible {
                total.charts.axis.ticks.rest.length = 0.0;
                total.charts.axis.ticks.visible = true;
            }
        }
        let above = self.merged.y(|p| p.labels.position.as_ref());
        // A horizontal ruler's labels sit below it whatever `labels.position` says: the engine's
        // horizontal bar never reads it.
        let above = above == Some(&AxisYLabelPosition::AboveGridline) && !horizontal_ruler && self.channel == ChannelType::Quantitative;
        // An x axis's `auto` shows its tick stubs where the axis has no gridlines of its own or the y
        // gridlines do not reach the labels (`build_resolved_axis`); no other axis holds the rule.
        let ticks_drawn = match (self.axis, self.ticks_shown()) {
            (AxisName::X, Some(TicksShown::Auto)) => Some(self.grid_visible() != Some(true) || caps_bottom),
            _ => None,
        };
        let mut parts = self.without_band_flush(parts_of(&resolved.total.charts.axis, self.side(y_auto_right, family)?, family, ticks_drawn, labeled, band_format)?);
        if let Some(labels) = parts.labels.as_mut() {
            labels.expr = self.labels_expr().cloned();
        }
        parts.labels_above = above && parts.grid.is_some() && parts.labels.as_ref().is_some_and(|labels| matches!(labels.angle, Engine::Rule(_) | Engine::Value(0.0)));
        match self.mirror() {
            Some(AxisMirror::Relabel(_) | AxisMirror::Verbatim) => parts.mirror = true,
            Some(AxisMirror::Off) | None => {}
        }
        if self.axis == AxisName::X && self.channel != ChannelType::Quantitative {
            // A count of 0 is authored as is: Vega-Lite hands it to d3, whose time ticks at 0 are none, and so are those at a negative count.
            let ticks_count = match self.ticks_count() {
                Some(Engine::Value(n)) => Some(usize::try_from(*n).unwrap_or(0)),
                Some(Engine::Rule(_)) | None => None,
            };
            parts.crowding = Some(label_crowding(&resolved.total.charts, self.tilt_increments(), ticks_count, self.hours24(), self.tick_cadence(), self.label_unit(), self.label_values())?);
        }
        Ok(parts)
    }
}

/// How an x axis crowds its labels: the walked `labels.overlap` switches and the walked tilt
/// ladder (`labels.tilt_increments`, the theme's where no rung sets it) and usable ratio.
fn label_crowding(charts: &ChartsStyle, authored_tilt: Option<Vec<f64>>, ticks_count: Option<usize>, hours24: bool, tick_cadence: Option<TickCadence>, label_unit: Option<String>, values: Option<Vec<serde_json::Value>>) -> Result<LabelCrowding, Diagnostic> {
    let overlap = &charts.axis.labels.overlap;
    let tilt = match (overlap.tilt, authored_tilt.or_else(|| match charts.axis_x.labels.tilt_increments.as_ref() {
        Tri::Value(angles) => Some(angles.0.clone()),
        Tri::Null | Tri::Unset => None,
    })) {
        (true, Some(angles)) => Some(angles),
        (true, None) => return Err(diag::err_internal("`labels.overlap.tilt` is on but the theme leaves `labels.tilt_increments` unset")),
        (false, _) => None,
    };
    Ok(LabelCrowding { skip: overlap.skip, tilt, usable_ratio: charts.label_usable_ratio, ticks_count, hours24, tick_cadence, label_unit, values })
}

fn lay(scope: &Resolved<Style>, upper: &Patch<Style>) -> Result<Resolved<Style>, Diagnostic> {
    scope
        .apply_as_written(upper)
        .map_err(|e| diag::err_internal(format!("an axis rung failed to lay over its scope: {e:?}")))
}

fn line(color: &impl AsRef<str>, width: f64) -> Line {
    Line { color: color.as_ref().to_string(), width, opacity: 1.0, dash: None }
}

pub(crate) fn face(font: &board_model::style::font::FontStyle) -> Face {
    Face {
        italic: font.style == FontSlant::Italic,
        family: font.family.as_ref().to_string(),
        features: font.features.iter().map(|tag| tag.as_ref().to_string()).collect(),
        size: font.size,
        weight: font.weight.clone(),
        color: font.color.as_ref().to_string(),
    }
}

fn parts_of(axis: &BaseAxisStyle, side: Side, family: &str, ticks_drawn: Option<bool>, labeled: bool, band_format: Option<String>) -> Result<AxisStyle, Diagnostic> {
    let shown = |rule: &Engine<bool, board_model::rule::Auto>, auto: bool| match rule {
        Engine::Value(shown) => *shown,
        Engine::Rule(_) => auto,
    };
    let grid = &axis.grid;
    let ticks = &axis.ticks;
    let labels = &axis.labels;
    let title = &axis.title;
    let tick_look = Ticks { line: line(&ticks.rest.color, ticks.rest.width), length: ticks.rest.length };
    let gridline = Line { color: grid.color.as_ref().to_string(), width: grid.width, opacity: grid.opacity, dash: grid.dash.clone() };
    let labels_shown = shown(&labels.visible, true);
    let built_labels = || {
                let case = labels.font.case;
                let uncased = board_model::style::font::FontStyle { case: LetterCase::None, ..labels.font.clone() };
                Ok::<_, Diagnostic>(Labels {
                    face: face(&uncased),
                    case,
                    // Read once, by the ladder's walk, which `parts` lays over this.
                    expr: None,
                    format: band_format.clone(),
                    padding: labels.padding,
                    min_gap: labels.min_gap,
                    max_width: labels.max_width.clone(),
                    angle: labels.angle.clone(),
                    align: labels.align.clone(),
                    flush: match &labels.flush {
                        Engine::Value(SwitchOrPixels::Switch(true)) => Some(1.0),
                        Engine::Value(SwitchOrPixels::Pixels(pixels)) => Some(*pixels),
                        Engine::Value(SwitchOrPixels::Switch(false)) | Engine::Rule(_) => None,
                    },
                })
    };
    // A hidden axis (no labels, ticks, line or grid) has nothing for a title to name: an `auto` title shows only on a drawn one.
    let drawn = labels_shown || ticks_drawn.unwrap_or(ticks.visible) || axis.line.visible || grid.visible;
    let title_shown = shown(&title.visible, labeled && drawn);
    let built_title = || {
        Ok::<_, Diagnostic>(Title {
            face: face(&title.font),
            padding: title.padding,
            angle: title.angle.clone(),
            align: title.align.clone(),
        })
    };
    Ok(AxisStyle {
        side,
        offset: match &ticks.rest.offset {
            Engine::Value(offset) => *offset,
            Engine::Rule(_) => 0.0,
        },
        grid: grid.visible.then(|| gridline.clone()),
        grid_ink: gridline,
        threshold: grid.threshold.visible.then(|| line(&grid.threshold.color, grid.threshold.width)),
        torn_baseline: grid.torn_baseline.enabled.then_some(TornBaseline { amplitude: grid.torn_baseline.amplitude, bar: family == "bar" }),
        domain: axis.line.visible.then(|| line(&axis.line.color, axis.line.width)),
        ticks: ticks_drawn.unwrap_or(ticks.visible).then(|| tick_look.clone()),
        tick_look,
        labels: labels_shown.then(&built_labels).transpose()?,
        labels_above: false,
        hidden_labels: (!labels_shown).then(built_labels).transpose()?,
        // An `auto` title shows only when the chart authors an `x_label` or `y_label` and the axis is drawn.
        title: title_shown.then(built_title).transpose()?,
        hidden_title: (!title_shown).then(built_title).transpose()?,
        hidden_title_text: None,
        crowding: None,
        mirror: false,
        mirror_relabel: None,
        moved: false,
    })
}
