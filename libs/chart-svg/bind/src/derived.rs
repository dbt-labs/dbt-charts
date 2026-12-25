//! The style facts a drawn cartesian chart needs beyond its data: its frame, single-series fill
//! and walked legend, derived from the placement's styles as the engine's style finalization does
//! (`merge_chart_style`, `get_chart_content_height`).
//! What a tier sets that no walk reads yet is refused by name.
//!
//! Derived per placement for a bar, line or scatter:
//! - The canvas is the chart's own background, else an opaque or clear `charts.background`,
//!   over each body's background from the root, the root's over the theme's (`_canvases`,
//!   `own_canvas`); the card fill counts only when some layer authored it.
//! - The padding and aspect ratio come from the folded family style, the min and max height
//!   from the chart's own, else the board's `charts.*` (`get_chart_content_height`).
//! - The title and legend are the board's total with the leaves `style/title.rs` and
//!   `style/legend.rs` walk (`walked_title`, `walked_legend`), every leaf of each slot.
//! - The single-series fill and the canvas read the chart's own tier alone (`own`), never the
//!   family's: the single-series fill takes the primary mark's paint, then
//!   the chart's own palette, then the board palette's first stop for a chart with layers, else
//!   the own or board single-series ink at the rhythm slot.
//!
//! `engine`'s `tests/it/derived.rs` replays `derived_recording.json`, the derivation's answers per chart.

use crate::context::Context;
use board_model::board::BoardBody;
use board_model::chart::Chart;
use board_model::primitives::{CategoricalColorStyle, PaletteChoice};
use board_model::rule::Auto;
use board_model::style::key::{DirectPosition, DirectEdge, KeyType};
use board_model::style::marks::SeriesLabelFontStyle;
use board_model::style::legend::LegendStyle;
use board_model::style::style::Style;
use color::Rgba;
use diagnostic::{diag, Diagnostic};
use board_model::facet::{Color, DisplayText};
use board_model::ids::ChartId;
use crate::run::RunResult;
use model_core::{Engine, Leaf, Patch, Resolved, Tri};

/// The least contrast a value label's neutral ink keeps against the canvas it sits on.
pub const OUTSIDE_INK_CONTRAST: f64 = 4.5;

/// A style as one layer authored it, leaf by leaf.
pub type StylePatch = <Style as Leaf>::Patch;

use crate::bound::{CardFill, Frame, Sizing};
use crate::style::fonts::expand_direct_font;
use crate::style::legend::{walked_key_visible, walked_legend, walked_position};
use crate::style::title::walked_title;
use crate::style::{set, Tiers};

/// The board's ink: `style.roles.ink` where it is a hex, which no label or mark derivation moves
/// (`color::is_board_ink`). A themed role (a palette token) is no board ink.
pub fn board_ink(style: &Style) -> Option<&str> {
    style.roles.get("ink").map(String::as_str).filter(|ink| ink.starts_with('#'))
}

/// [`board_ink`] filtered as `board.py` filters it (`draws_in_ink(token_style, ink)`, `charts` included).
pub fn scoped_ink<'a>(style: &'a Style, scope: &Resolved<Style>) -> Option<&'a str> {
    board_ink(style).filter(|ink| draws_in_ink(scope, ink) || charts_draw_in_ink(scope, ink))
}

/// Whether a leaf the scope's layers set, outside `charts` (whose text paints on each chart's own canvas), is `ink`.
pub fn draws_in_ink(scope: &Resolved<Style>, ink: &str) -> bool {
    holds(&model_core::spell_leaves_where(&*scope.folded, |at| !matches!(at.split('.').next(), Some("roles" | "palettes" | "charts"))), ink)
}

/// Whether the scope's inherited `charts` leaves hold `ink`. The chart title is left out: it inherits the board title's ink
/// whether or not a chart draws one, so a titled chart is checked on its own.
pub fn charts_draw_in_ink(scope: &Resolved<Style>, ink: &str) -> bool {
    holds(&model_core::spell_leaves_where(&*scope.inherited, |at| at.starts_with("charts") && !at.starts_with("charts.title")), ink)
}

fn holds(node: &serde_json::Value, ink: &str) -> bool {
    match node {
        serde_json::Value::String(text) => text.eq_ignore_ascii_case(ink),
        serde_json::Value::Array(items) => items.iter().any(|item| holds(item, ink)),
        serde_json::Value::Object(fields) => fields.values().any(|item| holds(item, ink)),
        _ => false,
    }
}

/// A palette token (`chrome[3]`, `single_series[0]`) or a bare theme role (`ink`) is its hex against the
/// scope's total style; any other value stands. A token no palette resolves is `ERR-COLOR-TOKEN` at `scope`.
pub fn resolve_color_token(style: &Style, value: &str, scope: &str) -> Result<String, Diagnostic> {
    if !color::is_color_token(value) && !style.roles.contains_key(value) {
        return Ok(value.to_string());
    }
    let palettes = style.palettes.iter().map(|(role, name)| (role.clone(), name.as_str().to_string())).collect();
    let theme = board_model::palette::ThemeColors { palettes: &palettes, roles: &style.roles, single_series: Some(&crate::single_series_colors(style)?), category: Some(&crate::palette_of(style)?) };
    board_model::palette::resolve_token(value, &theme).map_err(|why| diag::err_color_token(scope, why.0))
}

/// One placement of a cartesian chart: the chart, the bodies from the root to the one that places
/// it (the last), its folded family style, its own tier alone (the only one the engine reads for
/// the fill and the canvas) and its place in the single-series rhythm.
pub struct Placed<'a> {
    pub chart: &'a Chart,
    pub chain: Vec<&'a BoardBody>,
    pub style: &'a Style,
    pub own: &'a StylePatch,
    pub scope: &'a Resolved<Style>,
    pub rhythm_slot: Option<u32>,
    /// The author asked for the chart's value labels (`ChartStyles::asks_labels`): one left out is told.
    pub asks_labels: bool,
    /// The author set the ink of the line or area value labels (`ChartStyles::inks_labels`).
    pub inks_labels: bool,
    /// The author asked for the chart's stack totals (`ChartStyles::asks_totals`): one left out is told.
    pub asks_totals: bool,
    /// The looks the author set (`authored_looks`), as against a theme: a heat map key reads an authored `tooltip_format`.
    pub authored_looks: &'a [&'static str],
    /// The family label `visible`s a board above the chart sets (`ChartStyles::board_layer_labels`): they label its layers too.
    pub board_layer_labels: &'a [&'static str],
    /// The chart's `Chart.id`: the name the engine writes in its errors, which for an inline
    /// chart is not its position.
    pub public_id: &'a str,
    /// The board's chart styles: the queries a chart's text reads.
    pub styles: &'a crate::board::ChartStyles,
    /// The board's context, with the week start the chart's rows take.
    pub context: &'a Context,
}

/// The leaves of a chart's direct key: the endpoint rail's gap to the plot, its strip height and its label font.
#[derive(Debug, Clone)]
pub struct DirectKey {
    pub offset: f64,
    pub height: f64,
    /// Where a horizontal stacked bar's label strip stands.
    pub edge: DirectEdge,
    pub font: SeriesLabelFontStyle,
    /// Where a line or area names its series: beside the lines' end, over the plot, or `auto` to pick. A bar has none.
    pub position: Engine<DirectPosition, Auto>,
    /// The chart's own tier's `overlay_x`: where each series prefers its name inside the plot, by series name.
    pub overlay_x: Vec<(String, board_model::chart::annotation::AnchorScalar)>,
}

/// What one tier authors of the direct key.
struct DirectTier<'a> {
    offset: Option<f64>,
    height: Option<f64>,
    edge: Option<DirectEdge>,
    font: &'a Patch<SeriesLabelFontStyle>,
    position: Option<Engine<DirectPosition, Auto>>,
    overlay_x: Vec<(String, board_model::chart::annotation::AnchorScalar)>,
}

#[derive(Debug, Clone)]
pub struct DerivedChart {
    pub frame: Frame,
    pub legend: LegendStyle,
    /// `key.visible`: false hides the legend however it is styled.
    pub key_visible: bool,
    /// Whether the engine paints a box behind the legend: it has a border, or a background other than the chart's canvas.
    pub legend_boxed: bool,
    pub key_tick: crate::legend::KeyTick,
    /// The author's `key.type` is `direct` on a family that can draw it, hidden key or not (`Placed::typed_asks`).
    pub asked_endpoints: bool,
}

/// The legend and title walks of a family whose `charts.<slot>` carries an edge legend, and the painted
/// base, the own painted base and the authored height they leave to the frame.
macro_rules! walked_family {
    ($placed:ident, $scope:ident, $slot:ident, $chart:ident) => {{
        let o = &*$placed.own.charts.$slot;
        (&$placed.style.charts.$slot.cartesian.painted, &o.cartesian.painted, $chart.cartesian.height)
    }};
}

/// `secondary_ink`: the secondary-text color, `style.fonts.secondary.color`.
pub(crate) fn secondary_ink(style: &Style) -> Result<String, Diagnostic> {
    style
        .fonts
        .get("secondary")
        .and_then(|font| font.color.as_ref())
        .map(|color| color.as_str().to_string())
        .ok_or_else(|| diag::err_internal("style.fonts.secondary.color is unset after the theme cascade".to_string()))
}

/// The looks some charts of a family cannot draw (a heatmap's `label_divides` on a date x, a map's `tints` over a category value, a
/// scatter's `frame: range` over dots sized by a value, a bar's `overlap` on a time x),
/// as the ones `patch`, a tier an author wrote (a chart's own `style:` or a board's), sets for a chart in the family slot `slot`.
/// Also `tooltip_format`: a hover keeps recorded places under the theme's and not an author's, and a heat map's color bar
/// reads one only when written.
/// A theme sets them for every chart, and one a chart cannot draw stays off; one the author sets is that chart's error.
/// A KPI's `compact_spec` is here too: the theme's takes the numeral law, an author's prints as written.
pub fn authored_looks(patch: &StylePatch, slot: &str) -> Vec<&'static str> {
    use model_core::IsAuthored;
    let (heatmap, geoshape, point_map, scatter) = (&patch.charts.heatmap, &patch.charts.geoshape, &patch.charts.point_map, &patch.charts.scatter);
    let looks: Vec<(&'static str, bool)> = match slot {
        "heatmap" => vec![("tints", heatmap.tints.is_authored()), ("strip_key", heatmap.strip_key.is_authored()), ("label_divides", heatmap.label_divides.is_authored()), ("tooltip_format", patch.charts.tooltip.format.is_authored())],
        "geoshape" => vec![("tooltip_format", patch.charts.tooltip.format.is_authored()), ("tints", geoshape.tints.is_authored()), ("strip_key", geoshape.strip_key.is_authored()), ("canvas_borders", geoshape.canvas_borders.is_authored())],
        "point_map" => vec![("tooltip_format", patch.charts.tooltip.format.is_authored()), ("tints", point_map.tints.is_authored()), ("named", point_map.named.is_authored()), ("size_key", point_map.size_key.is_authored())],
        "scatter" => vec![("tooltip_format", patch.charts.tooltip.format.is_authored()), ("frame", scatter.frame.is_authored())],
        "pie" | "donut" => vec![("tooltip_format", patch.charts.tooltip.format.is_authored())],
        "kpi" => vec![("compact_spec", patch.charts.kpi.value.compact.spec.is_authored())],
        "bar" => vec![("tooltip_format", patch.charts.tooltip.format.is_authored()), ("preferred_labels", patch.charts.marks.bar.labels.preferred.is_authored() || patch.charts.bar.marks.bar.labels.preferred.is_authored()), ("overlap", patch.charts.bar.overlap.is_authored()), ("value_axis_labels", value_axis_labels_authored(patch))],
        "area" => {
            let (marks, area) = (&patch.charts.marks, &patch.charts.area.marks);
            let visible = [&marks.line.labels, &marks.point.labels, &area.line.labels, &area.point.labels];
            vec![("area_labels", visible.iter().any(|labels| labels.base.visible.is_authored()))]
        }
        "line" => vec![("tooltip_format", patch.charts.tooltip.format.is_authored()), ("line_labels", patch.charts.marks.line.labels.base.visible.is_authored() || patch.charts.line.marks.line.labels.base.visible.is_authored())],
        _ => Vec::new(),
    };
    looks.into_iter().filter_map(|(look, set)| set.then_some(look)).collect()
}

/// Whether `patch` sets the labels' `visible` of a bar chart's measure axis: through `axis`, `axis_y` or `axis_quantitative`, the
/// board's or the bar family's.
fn value_axis_labels_authored(patch: &StylePatch) -> bool {
    use model_core::{IsAuthored, Tri};
    fn set<T>(slot: &Tri<T>, leaf: impl Fn(&T) -> bool) -> bool {
        match slot {
            Tri::Value(value) => leaf(value),
            Tri::Null => true,
            Tri::Unset => false,
        }
    }
    let (charts, bar) = (&patch.charts, &patch.charts.bar.cartesian);
    charts.axis.labels.visible.is_authored()
        || set(&charts.axis_y, |axis| axis.labels.label.visible.is_authored())
        || set(&charts.axis_quantitative, |axis| axis.base.labels.visible.is_authored())
        || set(&bar.axis, |axis| axis.labels.visible.is_authored())
        || set(&bar.axis_y, |axis| axis.labels.label.visible.is_authored())
        || set(&patch.charts.bar.quantitative.axis_quantitative, |axis| axis.base.labels.visible.is_authored())
}

impl<'a> Placed<'a> {
    /// Whether the author set `look` (`authored_looks`), as against a theme setting it.
    pub fn authored(&self, look: &str) -> bool {
        self.authored_looks.contains(&look)
    }

    /// `format`, a hover's, keeping the `written` decimal places its measure records: a house format does, and so does
    /// the theme's default `style.tooltip.format`; a format the author wrote prints as written.
    pub fn recorded_hover(&self, format: crate::formats::ResolvedFormat, written: u32) -> crate::formats::ResolvedFormat {
        let theme_default = !self.authored("tooltip_format") && format.raw.as_deref() == Some(self.style.charts.tooltip.format.as_str());
        if theme_default { crate::formats::ResolvedFormat { written, ..format } } else { format.recorded(written) }
    }

    /// A title or subtitle as drawn (`filled_chart_text`): its template filled from the run's
    /// variables and the queries it reads, in the scope's formats; none when it is empty.
    pub fn chart_text(&self, context: &Context, id: &ChartId, text: Option<&DisplayText>, run: &RunResult) -> Result<Option<String>, Diagnostic> {
        let aliases = crate::formats::aliases(&self.scope().formats);
        crate::display_text::filled_chart_text(context, id, text.map(DisplayText::as_str), self.styles, run, &aliases)
    }

    /// A layer's `label:` as drawn (`resolve_layer_labels`): its template filled like the chart's title; none when there is no label or
    /// it renders empty, which leaves the layer named by its y column's title.
    pub fn layer_label(&self, context: &Context, id: &ChartId, label: Option<&str>, run: &RunResult) -> Result<Option<String>, Diagnostic> {
        let aliases = crate::formats::aliases(&self.scope().formats);
        crate::display_text::filled_chart_text(context, id, label, self.styles, run, &aliases)
    }

    /// The body that places the chart, whose style it draws with.
    pub fn body(&self) -> Result<&BoardBody, Diagnostic> {
        self.chain.last().copied().ok_or_else(|| diag::err_internal("a placement has a placing body"))
    }

    /// A layer's family marks: the chart's own, with the layer's own `style.marks` laid over
    /// them in the chart's scope (its color tokens resolve there, and its `theme.background` is the chart's canvas, as
    /// `with_canvas_tokens` substitutes a layer's style) where it authors one. `lay` puts the layer's marks at its
    /// family's slot of a style patch, `read` takes them back out of the resolved style.
    ///
    /// A layer's value labels are its own to ask for: the labels the theme, the board or the chart turn on label the chart's
    /// own marks, so a label `visible` the layer's own style leaves unset is off (`unasked_labels_off`).
    pub fn layer_marks<P, M: Clone>(&self, own: Option<&P>, lay: impl FnOnce(&mut StylePatch, &P), read: impl Fn(&Style) -> &M) -> Result<M, Diagnostic> {
        let mut upper = StylePatch::default();
        let mut total = match own {
            None => self.style.clone(),
            Some(own) => {
                lay(&mut upper, own);
                let canvas = crate::families::cartesian::hex(self.derive()?.frame.canvas);
                let scope = self
                    .scope
                    .apply(self.own)
                    .and_then(|chart| chart.apply_on(&upper, Some(&canvas)))
                    .map_err(|e| diag::err_internal(format!("a layer's style failed to lay over its scope: {e:?}")))?;
                (*scope.total).clone()
            }
        };
        unasked_labels_off(&mut total, &upper, self.board_layer_labels);
        Ok(read(&total).clone())
    }

    /// The legend as this chart draws it: each leaf from the chart's own tier, its
    /// family's, then the board's.
    pub fn legend(&self) -> Result<LegendStyle, Diagnostic> {
        let tiers = Tiers::of(self.chart, self.own, &self.scope().charts)?;
        let (own_at, family_at) = self.slot_paths("key.legend");
        let own_as_written = matches!(self.chart, Chart::PointMap(_) | Chart::Geoshape(_)).then(|| board_model::style::font::hook::emoji_family(&self.scope().font.emoji)).flatten();
        let base = walked_legend(&tiers, &self.scope().fonts, (&own_at, &family_at), own_as_written)?.ok_or_else(|| diag::err_internal("the total style ends every title and legend walk"))?;
        Ok(LegendStyle { base, position: walked_position(&tiers) })
    }

    /// `key.visible` as this chart draws it: its own tier, its family's, then the board's.
    pub fn key_visible(&self) -> Result<bool, Diagnostic> {
        Ok(walked_key_visible(&Tiers::of(self.chart, self.own, &self.scope().charts)?))
    }

    /// The author named the series on the chart itself: a visible key of `type: direct`.
    pub fn asks_endpoints(&self) -> Result<bool, Diagnostic> {
        Ok(self.key_asks()? == Some(true))
    }

    /// Whether the endpoint rail names a colored line's or stack's series (`endpoint_rail_request`): a hidden key names
    /// nothing and `type: legend` rules the rail out, `direct` asks for it, and under `auto` a placed edge, align or
    /// overlay is a legend that was placed, so only an unplaced one leaves the rail to the chart's shape.
    pub fn rail_wanted(&self) -> Result<bool, Diagnostic> {
        Ok(match self.key_asks()? {
            Some(asked) => asked,
            None => self.legend_unplaced()?,
        })
    }

    /// The author wrote nothing about the legend itself: a key `type` left on `auto` and a position with no edge, align or overlay.
    pub fn legend_is_automatic(&self) -> Result<bool, Diagnostic> {
        Ok(self.key_asks()?.is_none() && self.legend_unplaced()?)
    }

    /// No edge, align or overlay of the legend's position is written.
    fn legend_unplaced(&self) -> Result<bool, Diagnostic> {
        let position = self.legend()?.position;
        Ok(matches!(position.edge, Engine::Rule(_)) && matches!(position.leaves.align, Engine::Rule(_)) && matches!(position.leaves.overlay, Engine::Rule(_)))
    }

    /// What the visible key's `type` asks of the rail: `Some(true)` for `direct`, `Some(false)` for a hidden key or `legend`, none for `auto`.
    fn key_asks(&self) -> Result<Option<bool>, Diagnostic> {
        if !self.key_visible()? {
            return Ok(Some(false));
        }
        self.typed_asks()
    }

    /// What the cascaded `key.type` says, visible or not. Only a bar (a funnel is one), line or area can name its series
    /// on the chart, so for any other family `direct` reads as `auto` (`cascaded_key(direct=False)`).
    pub fn typed_asks(&self) -> Result<Option<bool>, Diagnostic> {
        let tiers = Tiers::of(self.chart, self.own, &self.scope().charts)?;
        Ok(match tiers.own.key_type.or(tiers.family.key_type).unwrap_or(&tiers.charts.key.r#type) {
            Engine::Value(KeyType::Direct) => matches!(self.chart, Chart::Bar(_) | Chart::Funnel(_) | Chart::Line(_) | Chart::Area(_)).then_some(true),
            Engine::Value(KeyType::Legend) => Some(false),
            Engine::Rule(_) => None,
        })
    }

    /// The direct key as this chart draws it: `offset` and `height` from the chart's own tier, its family's, then the
    /// board's `charts.key.direct`. The font walks leaf by leaf the same tiers, a named font expanded as written.
    pub fn direct_key(&self) -> Result<DirectKey, Diagnostic> {
        let total = &self.scope().charts.key.direct;
        let style = self.scope();
        let own = &self.own.charts;
        let tiers = match self.chart {
            Chart::Bar(_) | Chart::Funnel(_) => [
                set(&own.bar.keyed.key).map(|k| DirectTier { edge: k.direct.edge, offset: k.direct.base.offset, height: k.direct.height, font: &k.direct.base.font, position: None, overlay_x: Vec::new() }),
                style.charts.bar.keyed.key.as_ref().map(|k| DirectTier { edge: k.direct.edge, offset: k.direct.base.offset, height: k.direct.height, font: &k.direct.base.font, position: None, overlay_x: Vec::new() }),
            ],
            Chart::Line(_) => [
                set(&own.line.keyed.key).map(|k| DirectTier { edge: None, offset: k.direct.base.offset, height: None, font: &k.direct.base.font, position: k.direct.position.clone(), overlay_x: k.direct.overlay_x.iter().filter_map(|(series, anchor)| anchor.clone().map(|anchor| (series.clone(), anchor))).collect() }),
                style.charts.line.keyed.key.as_ref().map(|k| DirectTier { edge: None, offset: k.direct.base.offset, height: None, font: &k.direct.base.font, position: k.direct.position.clone(), overlay_x: Vec::new() }),
            ],
            Chart::Area(_) => [
                set(&own.area.keyed.key).map(|k| DirectTier { edge: None, offset: k.direct.base.offset, height: None, font: &k.direct.base.font, position: k.direct.position.clone(), overlay_x: k.direct.overlay_x.iter().filter_map(|(series, anchor)| anchor.clone().map(|anchor| (series.clone(), anchor))).collect() }),
                style.charts.area.keyed.key.as_ref().map(|k| DirectTier { edge: None, offset: k.direct.base.offset, height: None, font: &k.direct.base.font, position: k.direct.position.clone(), overlay_x: Vec::new() }),
            ],
            _ => return Err(diag::err_internal("the direct key is asked of a bar, line or area chart")),
        };
        let (own_at, family_at) = self.slot_paths("key.direct.font");
        // The named font a tier extends is merged as written: the board's emoji family is stacked once, on the total's.
        let written;
        let fonts = match board_model::style::font::hook::emoji_family(&self.scope().font.emoji) {
            Some(emoji) => {
                written = crate::style::fonts::as_written(&self.scope().fonts, emoji)?;
                &written
            }
            None => &self.scope().fonts,
        };
        let expanded = [
            tiers[0].as_ref().map(|tier| expand_direct_font(tier.font, fonts, &own_at)).transpose()?,
            tiers[1].as_ref().map(|tier| expand_direct_font(tier.font, fonts, &family_at)).transpose()?,
        ];
        let mut font = total.base.base.font.clone();
        macro_rules! walk {
            ($($leaf:ident),*) => {$(
                if let Some(set) = expanded.iter().flatten().find_map(|tier| tier.font.$leaf.clone()) {
                    font.font.$leaf = set;
                }
            )*};
        }
        walk!(family, color, size, weight, style, decoration, case, line_height);
        if let Some(set) = expanded.iter().flatten().find_map(|tier| tier.compact_size) {
            font.compact_size = set;
        }
        if let Some(set) = expanded.iter().flatten().find_map(|tier| tier.compact_weight.clone()) {
            font.compact_weight = set;
        }
        Ok(DirectKey {
            offset: tiers.iter().flatten().find_map(|t| t.offset).unwrap_or(total.base.base.offset),
            height: tiers.iter().flatten().find_map(|t| t.height).unwrap_or(total.height),
            edge: tiers.iter().flatten().find_map(|t| t.edge).unwrap_or(total.edge),
            font,
            position: tiers.iter().flatten().find_map(|t| t.position.clone()).unwrap_or_else(|| total.base.position.clone()),
            overlay_x: tiers.iter().flatten().find(|t| !t.overlay_x.is_empty()).map_or_else(Vec::new, |t| t.overlay_x.clone()),
        })
    }

    /// The series a line or area's `key.direct.overlay_x` names, in authored order: its family's tier (the board's `charts.<family>`), then the chart's
    /// own, whose `null` removes a name. Empty for any other chart.
    pub fn overlay_x_names(&self) -> Vec<String> {
        let own = &self.own.charts;
        let style = self.scope();
        let (family, own) = match self.chart {
            Chart::Line(_) => (
                style
                    .charts
                    .line
                    .keyed
                    .key
                    .as_ref()
                    .map(|k| k.direct.overlay_x.keys().cloned().collect::<Vec<_>>()),
                set(&own.line.keyed.key).map(|k| {
                    k.direct
                        .overlay_x
                        .iter()
                        .map(|(name, anchor)| (name.clone(), anchor.is_some()))
                        .collect::<Vec<_>>()
                }),
            ),
            Chart::Area(_) => (
                style
                    .charts
                    .area
                    .keyed
                    .key
                    .as_ref()
                    .map(|k| k.direct.overlay_x.keys().cloned().collect::<Vec<_>>()),
                set(&own.area.keyed.key).map(|k| {
                    k.direct
                        .overlay_x
                        .iter()
                        .map(|(name, anchor)| (name.clone(), anchor.is_some()))
                        .collect::<Vec<_>>()
                }),
            ),
            _ => return Vec::new(),
        };
        let mut names = family.unwrap_or_default();
        for (name, kept) in own.unwrap_or_default() {
            names.retain(|held| *held != name);
            if kept {
                names.push(name);
            }
        }
        names
    }

    /// Where the chart's own tier and its family's author `slot` names them when a named font in it is unknown.
    fn slot_paths(&self, slot: &str) -> (String, String) {
        (format!("charts.{}.style.{slot}", self.public_id), format!("style.charts.{}.{slot}", crate::board::family(self.chart)))
    }

    pub fn scope(&self) -> &Style {
        &self.scope.total
    }

    /// The board ink the engine's `board.py` keeps: a hex `roles.ink` only where a leaf outside `roles` and
    /// `palettes` (the `charts` leaves included) holds it, so a hex that only a palette carries is derived
    /// like any other color. Every `ensure_readable_ink`, `label_ink` and `mark_ink` exemption reads this.
    pub fn ink(&self) -> Option<&'a str> {
        scoped_ink(self.style, self.scope)
    }

    /// An unauthored value label's ink (main's 68f51c7f8e): the board's text color, lifted until it keeps
    /// [`OUTSIDE_INK_CONTRAST`] against the chart's canvas it would vanish into.
    pub fn label_ink(&self) -> Result<String, Diagnostic> {
        let canvas = self.derive()?.frame.canvas;
        let canvas = color::rgb01_to_hex(canvas.0, canvas.1, canvas.2);
        color::ensure_readable_ink(self.scope().font.color.as_str(), &canvas, OUTSIDE_INK_CONTRAST, self.ink()).map_err(diag::err_internal)
    }

    pub fn derive(&self) -> Result<DerivedChart, Diagnostic> {
        let scope = self.scope();
        let (painted, own_painted, height) = match self.chart {
            Chart::Bar(c) | Chart::Funnel(c) => walked_family!(self, scope, bar, c),
            Chart::Line(c) => walked_family!(self, scope, line, c),
            Chart::Area(c) => walked_family!(self, scope, area, c),
            Chart::Scatter(c) => {
                let o = &*self.own.charts.scatter;
                (&self.style.charts.scatter.cartesian.painted, &o.cartesian.painted, c.cartesian.height)
            }
            // `family_slots!` folds a histogram's own style into `charts.bar`.
            Chart::Histogram(c) => {
                let o = &*self.own.charts.bar;
                (&self.style.charts.histogram.cartesian.painted, &o.cartesian.painted, c.cartesian.height)
            }
            Chart::Heatmap(c) => {
                let o = &*self.own.charts.heatmap;
                (&self.style.charts.heatmap.cartesian.painted, &o.cartesian.painted, c.cartesian.height)
            }
            other => {
                return Err(diag::err_internal(format!(
                    "style is derived for bar, heatmap, histogram, line, area and scatter, asked of a {} chart",
                    crate::board::family(other)
                )))
            }
        };
        let tiers = Tiers::of(self.chart, self.own, &scope.charts)?;
        let ended = || diag::err_internal("the total style ends every title and legend walk");
        let (own_at, family_at) = self.slot_paths("title");
        let title = walked_title(&tiers, &scope.fonts, (&own_at, &family_at))?.ok_or_else(ended)?;
        let legend = self.legend()?;
        let key_visible = walked_key_visible(&tiers);
        let canvas = self.canvas(&own_painted.base.background, scope)?;
        let frame = Frame {
            canvas: color::parse_css_color(&canvas).map_err(diag::err_internal)?,
            card: self.card(&own_painted.base.background, scope)?,
            plot_fill: scope.charts.plot.background.as_ref().map(|fill| fill.as_str().to_string()),
            padding: painted.base.padding.clone(),
            title,
            sizing: Sizing {
                height: height.map(|h| h.get()),
                aspect_ratio: painted.aspect_ratio,
                min_height: own_painted.min_height.as_ref().map_or(scope.charts.min_height, |own| *own),
                max_height: own_painted.max_height.as_ref().map_or(scope.charts.max_height, |own| *own),
                own_max_height: own_painted.max_height.as_ref().copied(),
                default_height: scope.charts.default_chart_height,
            },
        };
        let background = legend.base.background.as_str();
        let legend_boxed = legend.base.border.width > 0.0 || !(background == "theme.background" || background.eq_ignore_ascii_case(&canvas));
        Ok(DerivedChart { frame, legend, key_visible, legend_boxed, key_tick: crate::legend::KeyTick::of(scope), asked_endpoints: self.typed_asks()? == Some(true) })
    }

    /// The chart's canvas (`_canvases`, `merge_chart_style`'s `own_canvas`): its own background, else
    /// the card fill `charts.background` when some layer of the lineage authored one, over the
    /// board canvas. The board canvas is each body's background over its parent's, the root's over
    /// the theme's. An unauthored `charts.background` is only the board background echoed, which
    /// the board canvas already holds, so it is not composited again.
    pub fn canvas(&self, own: &Tri<Color>, scope: &Style) -> Result<String, Diagnostic> {
        let own = match own {
            Tri::Value(own) => Some(own.as_str()),
            Tri::Unset | Tri::Null => None,
        };
        board_model::palette::canvas_over(own, self.card_authored().then_some(scope.charts.background.as_str()), &self.backgrounds()?, &self.styles.theme_background).map_err(diag::err_internal)
    }

    /// The board canvas the chart's card sits on: each body's background over its parent's, the root's over the theme's.
    pub fn board_canvas(&self) -> Result<String, Diagnostic> {
        board_model::palette::canvas_over(None, None, &self.backgrounds()?, &self.styles.theme_background).map_err(diag::err_internal)
    }

    fn backgrounds(&self) -> Result<Vec<&str>, Diagnostic> {
        self.chain
            .iter()
            .map(|body| body.style.as_deref().map(|style| style.background.as_str()).ok_or_else(|| diag::err_internal("a normalized board carries its total style")))
            .collect()
    }

    /// `card_authored`: some layer of this lineage wrote `charts.background`.
    fn card_authored(&self) -> bool {
        self.scope.authored(|patch| &patch.charts.background)
    }

    /// The card fill the chart's marks root paints (`card_fill`): the chart's own
    /// background, else the card fill `charts.background`, which is clear where the chart sits in a
    /// scope that paints none (a `cols` row). A translucent fill nobody authored is the board
    /// background's echo, which the board already paints: `transparent`.
    pub fn card(&self, own: &Tri<Color>, scope: &Style) -> Result<CardFill, Diagnostic> {
        let card = match own {
            Tri::Value(own) => own.as_str(),
            Tri::Unset | Tri::Null => scope.charts.background.as_str(),
        };
        let rgba = color::parse_css_color(card).map_err(diag::err_internal)?;
        let echo = matches!(own, Tri::Unset | Tri::Null) && !self.card_authored() && rgba.3 > 0.0 && rgba.3 < 1.0;
        Ok(if echo { CardFill { rgba: (0.0, 0.0, 0.0, 0.0), text: "transparent".to_string() } } else { CardFill { rgba, text: card.to_string() } })
    }

    /// The single-series fill. It reads the chart's own tier alone: its primary mark's paint,
    /// else its own categorical palette's first stop; then a chart with layers takes the board
    /// categorical palette's first stop, and one without takes its own `single_series_palette`
    /// or the board's at the chart's rhythm slot. A family's or the board's `color` is not
    /// consulted for the first two.
    pub fn single_series_fill(&self) -> Result<Rgba, Diagnostic> {
        color::parse_css_color(&self.single_series_ink()?).map_err(diag::err_internal)
    }

    /// Whether [`Self::single_series_ink`] is a chrome token the theme paints in the ink (`gray_series: light_ink`).
    pub fn single_series_gray(&self) -> Result<bool, Diagnostic> {
        Ok(self.single_ink(|| self.rhythm_slot.ok_or_else(|| diag::err_internal("normalize gives every single-ink chart a rhythm slot")))?.1)
    }

    /// [`Self::single_series_fill`] as authored: the text the engine's `series_fill` carries.
    pub fn single_series_ink(&self) -> Result<String, Diagnostic> {
        Ok(self.single_ink(|| self.rhythm_slot.ok_or_else(|| diag::err_internal("normalize gives every single-ink chart a rhythm slot")))?.0)
    }

    /// How many colors the chart's own `style.color.categorical.single_series_palette` lists (0 where it sets none):
    /// a one-color bar, line, area or scatter chart draws [`Self::single_series_ink`] alone.
    pub fn own_single_series_colors(&self) -> Result<usize, Diagnostic> {
        let own = match self.chart {
            Chart::Bar(_) => &self.own.charts.bar.cartesian.painted,
            Chart::Line(_) => &self.own.charts.line.cartesian.painted,
            Chart::Area(_) => &self.own.charts.area.cartesian.painted,
            Chart::Scatter(_) => &self.own.charts.scatter.cartesian.painted,
            _ => return Ok(0),
        };
        let Tri::Value(categorical) = &own.color.categorical else { return Ok(0) };
        match categorical.single_series_palette.as_ref() {
            Some(PaletteChoice::Colors(colors) | PaletteChoice::Grayed(colors, _)) => Ok(colors.len()),
            Some(PaletteChoice::Name(name)) => Err(diag::err_internal(format!("a palette name {name:?} reaches bind unresolved"))),
            None => Ok(0),
        }
    }

    /// [`Self::single_series_ink`] for a chart that may split its series (a `color:` or a `pattern:` naming them), which
    /// holds the field's default slot, 0, where normalize gave it none.
    pub fn pattern_ink(&self) -> Result<String, Diagnostic> {
        Ok(self.single_ink(|| Ok(self.rhythm_slot.unwrap_or(0)))?.0)
    }

    fn single_ink(&self, rhythm_slot: impl FnOnce() -> Result<u32, Diagnostic>) -> Result<(String, bool), Diagnostic> {
        let (own, paint, family) = match self.chart {
            Chart::Bar(_) | Chart::Histogram(_) | Chart::Funnel(_) => {
                let own = &self.own.charts.bar;
                (&own.cartesian.painted, own.marks.bar.color.as_ref(), &self.style.charts.bar.cartesian.painted)
            }
            Chart::Line(_) => {
                let own = &self.own.charts.line;
                (&own.cartesian.painted, own.marks.line.stroke.color.as_ref(), &self.style.charts.line.cartesian.painted)
            }
            Chart::Area(_) => {
                let own = &self.own.charts.area;
                (&own.cartesian.painted, own.marks.area.color.as_ref(), &self.style.charts.area.cartesian.painted)
            }
            Chart::Scatter(_) => {
                let own = &self.own.charts.scatter;
                (&own.cartesian.painted, own.marks.point.point.color.as_ref(), &self.style.charts.scatter.cartesian.painted)
            }
            Chart::Heatmap(_) => {
                let own = &self.own.charts.heatmap;
                (&own.cartesian.painted, own.marks.rect.color.as_ref(), &self.style.charts.heatmap.cartesian.painted)
            }
            other => {
                return Err(diag::err_internal(format!(
                    "style is derived for bar, histogram, line, area, scatter and heatmap, asked of a {} chart",
                    crate::board::family(other)
                )))
            }
        };
        let has_layers = match self.chart {
            Chart::Bar(c) | Chart::Histogram(c) | Chart::Funnel(c) => !c.layers.is_empty(),
            Chart::Line(c) => !c.layers.is_empty(),
            Chart::Area(c) => !c.layers.is_empty(),
            Chart::Scatter(c) => !c.layers.is_empty(),
            _ => false,
        };
        // `auto` reads as unset.
        let paint = match paint {
            Some(Engine::Value(color)) => Some(color),
            Some(Engine::Rule(_)) | None => None,
        };
        self.fill(&own.color.categorical, family.color.categorical.as_ref(), paint, self.scope(), has_layers, rhythm_slot)
    }

    /// [`Self::single_series_ink`] of a pie or donut, whose primary mark is the slice.
    pub fn pie_single_series_ink(&self) -> Result<String, Diagnostic> {
        let own = &self.own.charts.pie;
        let paint = match &own.marks.slice.color {
            Some(Engine::Value(color)) => Some(color),
            Some(Engine::Rule(_)) | None => None,
        };
        // A pie is no single-ink family, so it holds the field's default slot, 0.
        Ok(self.fill(&own.color.categorical, self.style.charts.pie.color.categorical.as_ref(), paint, self.scope(), false, || Ok(self.rhythm_slot.unwrap_or(0)))?.0)
    }

    fn fill(&self, categorical: &Tri<Patch<CategoricalColorStyle>>, family: Option<&CategoricalColorStyle>, paint: Option<&Color>, scope: &Style, has_layers: bool, rhythm_slot: impl FnOnce() -> Result<u32, Diagnostic>) -> Result<(String, bool), Diagnostic> {
        let parse = |c: &str, gray: bool| Ok((c.to_string(), gray));
        if let Some(fixed) = paint {
            return parse(fixed.as_str(), false);
        }
        let board = scope
            .charts
            .color
            .categorical
            .as_ref()
            .ok_or_else(|| diag::err_internal("the total style holds `charts.color.categorical`"))?;
        let colors = |choice: &PaletteChoice| match choice {
            PaletteChoice::Colors(colors) | PaletteChoice::Grayed(colors, _) => Ok(colors.iter().map(|c| c.as_str().to_string()).collect::<Vec<_>>()),
            PaletteChoice::Name(name) => Err(diag::err_internal(format!("a palette name {name:?} reaches bind unresolved"))),
        };
        if let Tri::Value(own) = categorical {
            if let Some(palette) = &own.palette {
                // An empty authored palette names no stop, as in the engine's `if chart_palette:`.
                if let Some(first) = colors(palette)?.first() {
                    return parse(first, palette.gray_slots().contains(&0));
                }
            }
        }
        // A chart with `layers:` is a multi-series chart in disguise: its base shares the category
        // palette with the layers, so the board's first stop paints it.
        if has_layers {
            let palette = crate::palette_of(scope)?;
            let first = palette.first().ok_or_else(|| diag::err_internal("the board's categorical palette is empty"))?;
            return parse(first, board.palette.gray_slots().contains(&0));
        }
        let own_ink = match categorical {
            Tri::Value(own) => own.single_series_palette.as_ref(),
            Tri::Unset | Tri::Null => None,
        };
        let choice = own_ink.unwrap_or(&family.unwrap_or(board).single_series_palette);
        let ink = colors(choice)?;
        let at = rhythm_slot()? as usize % ink.len();
        parse(&ink[at], choice.gray_slots().contains(&at))
    }
}

/// Each value-label `visible` a layer reads (`Placed::layer_marks`) turned off in `total` where neither the layer's own `layer` nor a
/// board above the chart (`board`, `value_labels::board_layer_labels`) sets it: a theme's default never reaches a layer.
fn unasked_labels_off(total: &mut Style, layer: &StylePatch, board: &[&str]) {
    use board_model::style::marks::LabelVisible;
    let off = |family: &str, visible: &mut Engine<LabelVisible, Auto>, asked: &Option<Engine<LabelVisible, Auto>>| {
        if asked.is_none() && !board.contains(&family) {
            *visible = Engine::Value(LabelVisible::Off);
        }
    };
    let (charts, asked) = (&mut *total.charts, &*layer.charts);
    off("line.line", &mut charts.line.marks.line.labels.base.visible, &asked.line.marks.line.labels.base.visible);
    off("line.point", &mut charts.line.marks.point.labels.base.visible, &asked.line.marks.point.labels.base.visible);
    off("area.line", &mut charts.area.marks.line.labels.base.visible, &asked.area.marks.line.labels.base.visible);
    off("area.point", &mut charts.area.marks.point.labels.base.visible, &asked.area.marks.point.labels.base.visible);
    off("bar", &mut charts.bar.marks.bar.labels.labels.base.visible, &asked.bar.marks.bar.labels.labels.base.visible);
    off("scatter", &mut charts.scatter.marks.point.point.labels.base.visible, &asked.scatter.marks.point.point.labels.base.visible);
}
