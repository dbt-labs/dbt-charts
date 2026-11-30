//! An axis's parts as walked: grid, domain line, ticks, labels and title. The rungs of an
//! [`AxisLadder`] are projected onto the shared axis shape and laid, lowest first, over the
//! placing scope's `charts.axis`, so the cascade resolves tokens, named fonts and inherited
//! leaves once; the axis's total is what the scope's `charts.axis` ends as (the scope is
//! `ChartStyles.scope`). Any set leaf the walk does not read is refused by name.

use board_model::board::theme::{built_in_theme, BASE_THEME};
use board_model::style::axis::{
    AxisMirror, AxisYLabelPosition, SwitchOrPixels, TextAlign, TimeUnit, ValueAxisPosition, XAxisPosition,
    AxisTicksStylePatch, BaseAxisStyle, BaseAxisStylePatch,
};
use board_model::style::font::{FontSlant, LetterCase, TextDecoration};
use board_model::style::charts::ChartsStyle;
use board_model::style::style::Style;
use diagnostic::{diag, refuse, Diagnostic};
use display_text::font::family_is_tabular;
use model_core::{DropNulls, Engine, Patch, Resolved, SetLeaves, Tri};

use super::axis::{AxisLadder, AxisName, AxisRung, TicksShown};
use crate::column_kind::ChannelType;
use crate::formats::{is_time_format, ResolvedFormat};
use crate::families::cartesian::unsupported;
use crate::walk::sparse;
use crate::bound::{TickCadence, AxisLabeling, AxisStyle, Side, Face, LabelCrowding, Labels, Line, Ticks, Title, TornBaseline};

/// The leaves of the x axis that act only on a time axis. Every theme sets them, so a rung may
/// hold them only at the theme's value; `time_unit` may hold `none`, or any unit on a family that reads it into
/// the x-type law (`reads_time_unit`).
const TIME_ONLY: [&str; 4] = ["labels.tilt_increments", "fiscal_year_start_month", "fill", "time_unit"];

/// The x-axis leaves a time or ordinal axis reads: the label and tick grains, the tick step and the dates a label keeps
/// (`label_crowding`), the month its fiscal year opens in (`AxisLadder::fiscal_start`) and how it fills a missing bucket
/// (`AxisLadder::fill_mode`).
const TIME_AXIS_READ: [&str; 6] = ["labels.time_unit", "ticks.time_unit", "ticks.step", "labels.values", "fiscal_year_start_month", "fill"];

/// The leaves of a rung the walk reads (`type`, by the x-type law), besides the `scale` block, the band position and the
/// leaves `AxisLadder::unwalked_leaf` already refuses; any other set leaf is refused by name.
const WALKED: [&str; 46] = [
    "type",
    "grid.visible",
    "grid.color",
    "grid.width",
    "grid.opacity",
    "grid.dash",
    "grid.torn_baseline.enabled",
    "grid.torn_baseline.amplitude",
    "line.visible",
    "line.color",
    "line.width",
    "ticks.visible",
    "ticks.color",
    "ticks.length",
    "ticks.width",
    "ticks.offset",
    "ticks.count",
    "labels.visible",
    "labels.format",
    "labels.expr",
    "labels.padding",
    "labels.min_gap",
    "labels.position",
    "position",
    "labels.max_width",
    "labels.angle",
    "labels.align",
    "labels.clock",
    "labels.font.extends",
    "labels.font.family",
    "labels.font.size",
    "labels.font.weight",
    "labels.font.color",
    "labels.font.style",
    "labels.font.case",
    "title.visible",
    "title.padding",
    "title.angle",
    "title.align",
    "title.font.extends",
    "title.font.family",
    "title.font.size",
    "title.font.weight",
    "title.font.color",
    "title.font.style",
    "title.font.case",
];

/// `labels.flush` is read by a quantitative or time axis, whose labels anchor on it; a band axis
/// never flushes, so there it may hold only the theme's value.
fn walked(path: &str, flushes: bool) -> bool {
    WALKED.contains(&path) || path.starts_with("scale") || path == "band_position" || flushes && path == "labels.flush"
}

/// The built-in base theme every theme folds over: the values the board's slots hold unless the
/// board changed them.
fn theme_base() -> Result<&'static Patch<Style>, Diagnostic> {
    match &built_in_theme(BASE_THEME).map_err(|e| diag::err_internal(e.to_string()))?.style {
        Tri::Value(style) => Ok(style),
        Tri::Null | Tri::Unset => Err(diag::err_internal("the base theme has no style")),
    }
}

/// The first leaf of the board's `charts.axis` the walk does not read and the board changed from
/// the theme's. Every theme sets the leaves matched here, so a board that leaves them alone holds
/// the theme's value; `grid.threshold.*` is the paint of the zero rule, which each theme colors for
/// itself.
fn changed_total_leaf(scope: &Resolved<Style>, base: &Patch<Style>, flushes: bool) -> Option<String> {
    let raw = scope.raw();
    let (set, theme) = (&raw.charts.axis, &base.charts.axis);
    let mut found = None;
    set.set_leaves("", &mut |path| {
        let at_theme_value = match path {
            "labels.bound" => set.labels.bound == theme.labels.bound,
            "labels.flush" => set.labels.flush == theme.labels.flush,
            "labels.offset" => set.labels.offset == theme.labels.offset,
            _ if path.starts_with("labels.overlap.") => set.labels.overlap == theme.labels.overlap,
            _ => path.starts_with("grid.threshold."),
        };
        if !(walked(path, flushes) || at_theme_value) {
            found.get_or_insert_with(|| path.to_string());
        }
    });
    found
}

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

    /// The first set leaf the walk does not read, by name: one of the rung's own leaves. A time-only
    /// leaf passes at the value `theme` gives the board's `axis_x`, the one the walk assumes. `mirrors`: the
    /// family draws a y axis's `mirror` ghost, so the leaf is read (its relabeled shapes are refused by `parts`).
    fn unwalked_part(&self, theme: &Patch<Style>, flushes: bool, mirrors: bool, (time, reads_time_unit): (bool, bool)) -> Option<String> {
        let mut found = None;
        let at_theme_value = |path: &str| match self {
            AxisRung::X(p) => {
                let Tri::Value(base) = &theme.charts.axis_x else { return false };
                match path {
                    "labels.tilt_increments" => p.labels.tilt_increments == base.labels.tilt_increments,
                    "fill" => p.fill == base.fill,
                    "fiscal_year_start_month" => p.fiscal_year_start_month == base.fiscal_year_start_month,
                    "time_unit" => matches!(&p.time_unit, Tri::Value(Engine::Value(TimeUnit::None))),
                    _ => false,
                }
            }
            _ => false,
        };
        // The engine draws no tear, so a rung that turns the tear off asks for what it draws.
        let tear_off = self.shared().is_some_and(|s| s.grid.torn_baseline.enabled == Some(false));
        let mut note = |path: &str| {
            let read = walked(path, flushes)
                || path == "color" && matches!(self, AxisRung::Y(_))
                || TIME_ONLY.contains(&path) && at_theme_value(path)
                || path == "mirror" && mirrors
                || time && (TIME_AXIS_READ.contains(&path) || path == "time_unit" && reads_time_unit)
                || tear_off && path.starts_with("grid.torn_baseline.");
            if !read {
                found.get_or_insert_with(|| path.to_string());
            }
        };
        match self {
            AxisRung::Axis(p) => p.set_leaves("", &mut note),
            AxisRung::Quantitative(p) => p.set_leaves("", &mut note),
            AxisRung::Band(p) => p.set_leaves("", &mut note),
            AxisRung::X(p) => p.set_leaves("", &mut note),
            AxisRung::Y(p) => p.set_leaves("", &mut note),
            AxisRung::Total(_) | AxisRung::Column(_) => {}
        }
        found
    }
}

impl AxisLadder<'_> {
    fn y_position(&self) -> Option<&Engine<ValueAxisPosition, board_model::rule::Auto>> {
        self.rungs.walk(|layer| match &layer.rung {
            AxisRung::Y(p) => sparse(&p.position),
            _ => Tri::Unset,
        })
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
                    (false, Some(XAxisPosition::Left | XAxisPosition::Right)) => {
                        Err(unsupported(format!("a {family} x axis sits on the top or bottom edge, never `position: left` or `right`")))
                    }
                    (true, Some(XAxisPosition::Top | XAxisPosition::Bottom)) => Ok(Side::Left),
                }
            }
            AxisName::Y => {
                match self.y_position() {
                    Some(Engine::Value(ValueAxisPosition::Top)) if self.horizontal_bar => {
                        Err(unsupported(refuse!("a horizontal {family} with its value axis above the plot (`axis_y.position: top`) is not supported")))
                    }
                    _ if self.horizontal_bar => Ok(Side::Bottom),
                    Some(Engine::Value(ValueAxisPosition::Right)) => Ok(Side::Right),
                    Some(Engine::Value(ValueAxisPosition::Left)) => Ok(Side::Left),
                    Some(Engine::Value(ValueAxisPosition::Top | ValueAxisPosition::Bottom)) => {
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
                self.rungs.walk(y_position).and_then(|p| match p { Engine::Value(p) => Some(p.as_str()), Engine::Rule(_) => None }),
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

    /// The x axis's `position` as the rungs walk it.
    pub fn position_x(&self) -> Option<&XAxisPosition> {
        self.rungs.walk(|layer| match &layer.rung {
            AxisRung::X(p) => p.position.as_ref(),
            _ => Tri::Unset,
        })
    }

    /// The ruler layer: the shared axis face's family, when the board's tier hands this axis a
    /// tabular one.
    fn ruler_face(&self, scope: &Resolved<Style>) -> Option<Patch<BaseAxisStyle>> {
        let charts = &scope.total.charts;
        let shared = &charts.axis.labels.font.family;
        let by_axis = match self.axis {
            AxisName::X => charts.axis_x.labels.label.font.family.as_ref(),
            AxisName::Y => charts.axis_y.labels.label.font.family.as_ref(),
        };
        let by_type = (self.channel == ChannelType::Quantitative)
            .then_some(charts.axis_quantitative.base.labels.font.family.as_ref())
            .flatten();
        let handed = by_type.or(by_axis).unwrap_or(shared);
        family_is_tabular(handed.as_ref()).then(|| {
            let mut swap = BaseAxisStylePatch::default();
            swap.labels.font.family = Some(shared.clone());
            swap
        })
    }

    /// The board's tiers laid over `scope` rung by rung. A leaf the walk does not read, set on any
    /// rung, is refused for `family` by name. `mirrors`: a y axis's `mirror: true` draws its ghost.
    fn laid(&self, scope: &Resolved<Style>, family: &str, horizontal_ruler: bool, mirrors: bool) -> Result<Resolved<Style>, Diagnostic> {
        let theme = theme_base()?;
        let flushes = matches!(self.channel, ChannelType::Quantitative | ChannelType::Temporal);
        let time = self.axis == AxisName::X && self.channel != ChannelType::Quantitative;
        // A bar's channel is the x-type law's own verdict; a line, area or scatter decides a text x before the law reads
        // the unit, so only a temporal x takes it. A heatmap's law axis carries none.
        let reads_time_unit = family == "bar" || matches!(family, "line" | "area" | "scatter") && self.channel == ChannelType::Temporal;
        if let Some(leaf) = changed_total_leaf(scope, theme, flushes) {
            return Err(unsupported(refuse!("a {family} axis that sets `{leaf}` is not supported")));
        }
        let mut resolved = scope.clone();
        let mut ruler = horizontal_ruler.then(|| self.ruler_face(scope)).flatten();
        for layer in self.rungs.lowest_first() {
            // The board's layers are the overlays below the first rung that is not.
            if !layer.overlay && !matches!(layer.rung, AxisRung::Total(_)) {
                if let Some(swap) = ruler.take() {
                    resolved = lay(&resolved, swap)?;
                }
            }
            if let Some(leaf) = layer.rung.unwalked_part(theme, flushes, mirrors, (time, reads_time_unit)) {
                return Err(unsupported(refuse!("a {family} axis that sets `{leaf}` is not supported")));
            }
            let Some(mut shared) = layer.rung.shared() else { continue };
            if layer.overlay {
                shared.drop_nulls();
            }
            resolved = lay(&resolved, shared)?;
        }
        if let Some(swap) = ruler {
            resolved = lay(&resolved, swap)?;
        }
        Ok(resolved)
    }

    /// What decides whether the ladder `format` labels takes a magnitude ruler and where it anchors
    /// (`build_resolved_axis`: `_force_right`, `_literal_forced_right`, `start_anchored`, the label
    /// font's tabular verdict), over the same walked tiers [`Self::parts`] draws. `column_forming`: its
    /// ticks stack in a column.
    #[allow(clippy::too_many_arguments)]
    pub fn labeling(&self, scope: &Resolved<Style>, chart_id: &str, family: &str, horizontal_ruler: bool, y_auto_right: bool, mirrors: bool, format: &ResolvedFormat, column_forming: bool, side: Option<Side>) -> Result<AxisLabeling, Diagnostic> {
        let resolved = self.laid(scope, family, horizontal_ruler, mirrors)?;
        let labels = &resolved.total.charts.axis.labels;
        let font_family = labels.font.family.as_ref().to_string();
        let tabular = family_is_tabular(&font_family);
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
        // `_resolve_own_side_align`: an absolute align passes through, inward and outward resolve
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

    /// The y axis's `mirror` as the rungs walk it, `None` where neither the author nor the theme sets it.
    pub fn mirror(&self) -> Option<&AxisMirror> {
        self.rungs.walk(|layer| match &layer.rung {
            AxisRung::Y(p) => p.mirror.as_ref(),
            _ => Tri::Unset,
        })
    }

    /// The axis's parts as if its grid and title were shown: the template a dual axis restores a hidden title in and a layer's
    /// `grid.visible: true` over a hidden grid draws with (`LayerGrid::of`).
    pub fn shown_parts(&self, scope: &Resolved<Style>, family: &str, mirrors: bool) -> Result<AxisStyle, Diagnostic> {
        let resolved = self.laid(scope, family, false, mirrors)?;
        let mut axis = resolved.total.charts.axis.clone();
        axis.grid.visible = true;
        axis.title.visible = Engine::Value(true);
        parts_of(&axis, self.side(true, family)?, family, None, true, false, None)
    }

    /// The axis's parts, the rungs laid over `scope`.
    #[allow(clippy::too_many_arguments)]
    pub fn parts(&self, scope: &Resolved<Style>, family: &str, horizontal_ruler: bool, y_auto_right: bool, caps_bottom: bool, labeled: bool, cased: bool, mirrors: bool, band_format: Option<String>) -> Result<AxisStyle, Diagnostic> {
        let mut resolved = self.laid(scope, family, horizontal_ruler, mirrors)?;
        if self.ignores_visibility {
            let total = std::sync::Arc::make_mut(&mut resolved.total);
            total.charts.axis.labels.visible = Engine::Value(true);
            if !total.charts.axis.ticks.visible {
                total.charts.axis.ticks.rest.length = 0.0;
                total.charts.axis.ticks.visible = true;
            }
        }
        let above = self.rungs.walk(|layer| match &layer.rung {
            AxisRung::Y(p) => p.labels.position.as_ref(),
            _ => Tri::Unset,
        });
        // A horizontal ruler's labels sit below it whatever `labels.position` says: production's
        // horizontal bar never reads it.
        let above = above == Some(&AxisYLabelPosition::AboveGridline) && !horizontal_ruler;
        // An x axis's `auto` shows its tick stubs where the axis has no gridlines of its own or the y
        // gridlines do not reach the labels (`build_resolved_axis`); no other axis holds the rule.
        let ticks_drawn = match (self.axis, self.ticks_shown()) {
            (AxisName::X, Some(TicksShown::Auto)) => Some(self.grid_visible() != Some(true) || caps_bottom),
            _ => None,
        };
        // Only a family whose time x axis layout draws cased (`cased`) reads the labels' letter case:
        // production cases the text it paints and measures (`AxisLabels::cased`).
        let cases_labels = cased && self.axis == AxisName::X && (self.channel == ChannelType::Temporal || family == "bar");
        let mut parts = parts_of(&resolved.total.charts.axis, self.side(y_auto_right, family)?, family, ticks_drawn, labeled, cases_labels, band_format)?;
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
            parts.crowding = Some(label_crowding(&resolved.total.charts, ticks_count, self.hours24(), self.tick_cadence(), self.label_unit(), self.label_values())?);
        }
        Ok(parts)
    }
}

/// How an x axis crowds its labels: the walked `labels.overlap` switches and the theme's tilt
/// ladder (`labels.tilt_increments`, which no rung may move off the theme's value) and usable ratio.
fn label_crowding(charts: &ChartsStyle, ticks_count: Option<usize>, hours24: bool, tick_cadence: Option<TickCadence>, label_unit: Option<String>, values: Option<Vec<serde_json::Value>>) -> Result<LabelCrowding, Diagnostic> {
    let overlap = &charts.axis.labels.overlap;
    let tilt = match (overlap.tilt, charts.axis_x.labels.tilt_increments.as_ref()) {
        (true, Tri::Value(angles)) => Some(angles.0.clone()),
        (true, _) => return Err(diag::err_internal("`labels.overlap.tilt` is on but the theme leaves `labels.tilt_increments` unset")),
        (false, _) => None,
    };
    Ok(LabelCrowding { skip: overlap.skip, tilt, usable_ratio: charts.label_usable_ratio, ticks_count, hours24, tick_cadence, label_unit, values })
}

fn lay(scope: &Resolved<Style>, axis: Patch<BaseAxisStyle>) -> Result<Resolved<Style>, Diagnostic> {
    let mut upper = Patch::<Style>::default();
    upper.charts.axis = axis;
    scope
        .apply_as_written(&upper)
        .map_err(|e| diag::err_internal(format!("an axis rung failed to lay over its scope: {e:?}")))
}

fn line(color: &impl AsRef<str>, width: f64) -> Line {
    Line { color: color.as_ref().to_string(), width, opacity: 1.0, dash: None }
}

fn face(font: &board_model::style::font::FontStyle, family: &str) -> Result<Face, Diagnostic> {
    if font.style != FontSlant::Normal || font.case != LetterCase::None || font.decoration != TextDecoration::None {
        return Err(unsupported(refuse!("a {family} axis face with a `font.style`, `font.case` or `font.decoration` is not supported")));
    }
    Ok(Face {
        family: font.family.as_ref().to_string(),
        size: font.size,
        weight: font.weight.clone(),
        color: font.color.as_ref().to_string(),
    })
}

fn parts_of(axis: &BaseAxisStyle, side: Side, family: &str, ticks_drawn: Option<bool>, labeled: bool, cases_labels: bool, band_format: Option<String>) -> Result<AxisStyle, Diagnostic> {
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
                let case = if cases_labels { labels.font.case } else { LetterCase::None };
                let uncased = board_model::style::font::FontStyle { case: LetterCase::None, ..labels.font.clone() };
                Ok::<_, Diagnostic>(Labels {
                    face: face(if cases_labels { &uncased } else { &labels.font }, family)?,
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
    let title_shown = shown(&title.visible, labeled);
    let built_title = || {
        Ok::<_, Diagnostic>(Title {
            face: face(&title.font, family)?,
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
        // An `auto` title shows only when the chart authors an `x_label` or `y_label`.
        title: title_shown.then(built_title).transpose()?,
        hidden_title: (!title_shown).then(built_title).transpose()?,
        hidden_title_text: None,
        crowding: None,
        mirror: false,
        mirror_relabel: None,
        moved: false,
    })
}
