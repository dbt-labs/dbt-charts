//! The data half of a layered chart: which rows a layer draws, how its color field groups, orders and
//! titles them, the ink each layer paints and the shared color scale the base and its
//! layers claim entries on (`LayerScale`). Marks and legend glyphs are layout's.

use crate::context::Context;
use crate::formats::Formats;
use crate::legend_numerals::column_key_format;
use board_model::board::Board;
use board_model::ids::QueryId;
use board_model::chart::layer::{AreaLayer, BarLayer, CartesianLayer, LayerBase as AuthoredLayerBase, LineLayer, ScatterLayer};
use board_model::chart::{ChartQuery, LayerQuery};
use board_model::style::marks::labels_drawn;
use diagnostic::{diag, Diagnostic};
use board_model::primitives::{CategoricalColorStyle, LayerCategoricalColorStyle};
use model_core::{Engine, Leaf, Tri};
use serde_json::Value;

use board_model::style::style::Style;
use crate::bound::{Authored, AxisLabeling, Bounds, BoundsReason, DotRing, DotStyle, EdgeInk, Extent, FixedLadder, Invalid, Ladder, LayerPrinter, Rung, RungPrinter, Scale, ScaleKind, ValueAxis, ValueDomain, ValueScale, Zero};
use crate::derived::Placed;
use crate::families::cartesian;
use crate::formats::ResolvedFormat;
use crate::rows::{row_num, row_str};

/// One layer a cartesian chart draws.
#[derive(Clone, Copy)]
pub enum Layer<'a> {
    Line(&'a LineLayer),
    Scatter(&'a ScatterLayer),
    Bar(&'a BarLayer),
    Area(&'a AreaLayer),
}

/// The mark family of a layer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LayerType {
    Line,
    Area,
    Scatter,
    Bar,
}

impl LayerType {
    /// Whether the layer's legend entries draw as circles beside a line layer's strokes: an area's fill and a scatter's dots.
    pub fn legend_circle(self) -> bool {
        matches!(self, Self::Area | Self::Scatter)
    }
}

impl<'a> Layer<'a> {
    pub fn layer_type(self) -> LayerType {
        match self {
            Layer::Line(_) => LayerType::Line,
            Layer::Scatter(_) => LayerType::Scatter,
            Layer::Bar(_) => LayerType::Bar,
            Layer::Area(_) => LayerType::Area,
        }
    }

    pub fn base(self) -> &'a AuthoredLayerBase {
        match self {
            Layer::Line(layer) => &layer.base,
            Layer::Scatter(layer) => &layer.base,
            Layer::Bar(layer) => &layer.base,
            Layer::Area(layer) => &layer.base,
        }
    }

    /// Whether the layer reads its chart's own rows: it names no query, or the chart's (the one divergence signal).
    /// Under `multiples:` such a layer draws its panel's slice and any other its whole dataset in
    /// every panel .
    pub fn shares_rows(self, chart_query: Option<&ChartQuery>) -> bool {
        match (&self.base().query, chart_query) {
            (None, _) => true,
            (Some(LayerQuery::Hoisted(layer)), Some(ChartQuery::Hoisted(chart))) => layer == chart,
            _ => false,
        }
    }
}

/// The layers of a chart, in authored order.
pub fn drawn_layers(layers: &[CartesianLayer]) -> Vec<Layer<'_>> {
    layers
        .iter()
        .map(|layer| match layer {
            CartesianLayer::Line(line) => Layer::Line(line),
            CartesianLayer::Scatter(scatter) => Layer::Scatter(scatter),
            CartesianLayer::Bar(bar) => Layer::Bar(bar),
            CartesianLayer::Area(area) => Layer::Area(area),
        })
        .collect()
}

/// How a layer's own `color:` splits it, read off its rows.
#[derive(Debug, Clone, PartialEq)]
pub enum LayerColor {
    /// No `color:`: the layer is one series.
    None,
    /// A numeric `color:`: a gradient with a scale of its own, which takes no slot on the shared one.
    Gradient(Gradient),
    /// A numeric `color:` a facet scales over each panel's own rows, one gradient per panel in panel order: a layer on the bars' own
    /// rows, which the engine draws in each panel as a chart of its own.
    PanelGradients(Vec<Option<Gradient>>),
    /// A categorical `color:`: its distinct non-null values, sorted; `unscaled` where a row holds a null, which draws as a
    /// series the scale has no color for. `unbaked` where Vega-Lite types the field quantitative or temporal yet it draws no
    /// gradient (a boolean, or a sample of nulls): the engine bakes no ink for its values, so each must already be on the
    /// shared scale.
    Values { field: String, values: Vec<String>, unscaled: bool, unbaked: bool },
}

/// A numeric layer color's own scale and the series it splits the layer's rows into: one per distinct color text, in first-appearance
/// order (Vega-Lite's facet), each with the fill the scale gives its value.
#[derive(Debug, Clone)]
pub struct Gradient {
    pub scale: crate::color_scale::ContinuousColor,
    pub series: Vec<(String, String)>,
    /// A row with a null color draws as a series of its own with no color.
    pub unscaled: bool,
}

impl PartialEq for Gradient {
    fn eq(&self, other: &Self) -> bool {
        (self.scale.lo, self.scale.hi, &self.series, self.unscaled) == (other.scale.lo, other.scale.hi, &other.series, other.unscaled)
    }
}

/// What one layer asks of the shared color scale.
#[derive(Debug, Clone, PartialEq)]
pub struct InkAsk {
    /// The layer names its own `y:`; one that does not paints the base's single-series fill.
    pub has_y: bool,
    /// Its legend name: its `label:`, else its y column's title.
    pub name: Option<String>,
    /// The one color it authors for its series: a line's stroke, a scatter's point.
    pub own: Option<String>,
    pub color: LayerColor,
    /// The layer's own `style.color.categorical.palette`, as colors: the palette its series paint from, slot for slot against the chart's.
    pub palette: Option<Vec<String>>,
}

/// What one layer paints: one color, or one per value of its own `color`.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerInk {
    pub ink: Option<String>,
    /// Each color value with its color, in sorted value order.
    pub series: Vec<(String, String)>,
    /// Rows with a null color draw as a series of their own, with no color.
    pub unscaled: bool,
    pub gradient: bool,
    /// A gradient a facet scales over each panel's own rows: each panel's ink in panel order, the layer's own fields unset.
    pub panels: Vec<LayerInk>,
    /// `ink` is a palette slot the theme turned from a chrome token into the ink (`gray_series: light_ink`).
    pub gray: bool,
}

/// What the base puts on the shared scale ahead of its layers: each legend entry it draws with its color.
/// `shared` is false where the base's color cannot be joined (a gradient or conditional scale): its layers
/// then paint the base's single-series fill.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerBase {
    pub shared: bool,
    pub series: Vec<(String, String)>,
    /// Entries the shared scale holds that `series` leaves out (a category y's color values): only a layer palette reads them,
    /// for the slot a value shared with the base already holds.
    pub known: Vec<(String, String)>,
}

/// Each layer's ink, in authored order (`layer_inks`). An unauthored layer whose name is
/// already on the scale wears that entry's color, since the legend draws one swatch per name; any other
/// unauthored layer takes the first palette color the board (`board`: every color a board category scale
/// binds), the base and the layers before it have not taken, rotating through the palette once it is spent. A color split's value
/// that its field's authored `category_colors` pins (`pins`) paints the pinned color, as the base's series of that field does.
/// A layer with its own `palette` paints, for each ink chosen that way, its palette's color at the slot the ink holds in `palette`
/// (the chart's), rotating when it lists fewer. What the layer is first to claim goes on the scale in the color it paints.
pub fn layer_inks(
    asks: &[InkAsk],
    base: &LayerBase,
    (palette, gray): (&[String], &[usize]),
    board: &[String],
    pins: &crate::category_colors::Pins,
    single_series_fill: &str,
    chart_id: &str,
) -> Result<Vec<LayerInk>, Diagnostic> {
    /// `slot` is `Err(ink)` for an ink that is no stop of the chart's palette; `scale_only` is a `known` entry.
    struct Claim {
        name: String,
        slot: Result<usize, String>,
        shown: String,
        scale_only: bool,
    }
    let slot_of = |ink: &str| palette.iter().position(|c| c.eq_ignore_ascii_case(ink)).ok_or_else(|| ink.to_string());
    let mut painted: Vec<String> = base.series.iter().map(|(_, ink)| ink.clone()).collect();
    let mut claimed: Vec<Claim> = base.series.iter().map(|(name, ink)| Claim { name: name.clone(), slot: slot_of(ink), shown: ink.clone(), scale_only: false }).collect();
    claimed.extend(base.known.iter().map(|(name, ink)| Claim { name: name.clone(), slot: slot_of(ink), shown: ink.clone(), scale_only: true }));
    let free_slot = |painted: &[String]| -> usize {
        let used: Vec<String> = board.iter().chain(painted).map(|c| c.to_lowercase()).collect();
        palette.iter().position(|c| !used.contains(&c.to_lowercase())).unwrap_or(painted.len() % palette.len())
    };
    let mut inks = Vec::with_capacity(asks.len());
    for ask in asks {
        let claim_of = |claimed: &[Claim], name: &str| claimed.iter().position(|claim| claim.name == name && (!claim.scale_only || ask.palette.is_some()));
        let paint = |claim: &Claim| -> Result<String, Diagnostic> {
            match (&ask.palette, &claim.slot) {
                (None, _) => Ok(claim.shown.clone()),
                (Some(layer_palette), Ok(slot)) => Ok(layer_palette[slot % layer_palette.len()].clone()),
                (Some(_), Err(ink)) => Err(no_slot(&claim.name, ink)),
            }
        };
        if !ask.has_y {
            inks.push(LayerInk { ink: Some(single_series_fill.to_string()), series: Vec::new(), unscaled: false, gradient: false, panels: Vec::new(), gray: false });
            continue;
        }
        if ask.palette.is_some() {
            if let Some(own) = &ask.own {
                return Err(diag::err_layer_style_invalid(format!("it sets both a marks color ({own}) and a style.color.categorical.palette; drop one, since the palette colors the layer's series and the marks color would override it")));
            }
            if matches!(ask.color, LayerColor::Gradient(_) | LayerColor::PanelGradients(_)) {
                return Err(diag::err_layer_style_invalid("its style.color.categorical.palette cannot color a number color's scale; color the layer by a categorical column, or drop the palette".to_string()));
            }
        }
        match &ask.color {
            LayerColor::Gradient(gradient) => {
                inks.push(LayerInk { ink: None, series: gradient.series.clone(), unscaled: gradient.unscaled, gradient: true, panels: Vec::new(), gray: false });
            }
            LayerColor::PanelGradients(gradients) => {
                // A panel whose rows hold no number has no scale to paint by: its marks take no paint, as a null color does.
                let panels = gradients.iter().map(|gradient| match gradient {
                    Some(gradient) => LayerInk { ink: None, series: gradient.series.clone(), unscaled: gradient.unscaled, gradient: true, panels: Vec::new(), gray: false },
                    None => LayerInk { ink: None, series: Vec::new(), unscaled: true, gradient: true, panels: Vec::new(), gray: false },
                }).collect();
                inks.push(LayerInk { ink: None, series: Vec::new(), unscaled: false, gradient: true, panels, gray: false });
            }
            LayerColor::None => {
                if let (None, Some(at)) = (&ask.own, ask.name.as_deref().and_then(|name| claim_of(&claimed, name))) {
                    inks.push(LayerInk { ink: Some(paint(&claimed[at])?), series: Vec::new(), unscaled: false, gradient: false, panels: Vec::new(), gray: false });
                    continue;
                }
                let (chosen, slot) = match &ask.own {
                    Some(own) => (own.clone(), Err(own.clone())),
                    None if base.shared && !palette.is_empty() => {
                        let slot = free_slot(&painted);
                        (palette[slot].clone(), Ok(slot))
                    }
                    None if ask.palette.is_some() => {
                        return Err(diag::err_layer_style_invalid("its style.color.categorical.palette slots against the chart's categorical palette, which a chart colored by a number or a condition has none of; drop the layer's palette".to_string()));
                    }
                    None => (single_series_fill.to_string(), Err(single_series_fill.to_string())),
                };
                let name = ask.name.clone().unwrap_or_default();
                // A slot the theme grays stays gray unless the layer paints its own palette.
                let is_gray = ask.palette.is_none() && slot.as_ref().is_ok_and(|slot| gray.contains(slot));
                let claim = Claim { name, slot, shown: chosen.clone(), scale_only: false };
                let ink = paint(&claim)?;
                painted.push(chosen);
                if let Some(name) = &ask.name {
                    if claim_of(&claimed, name).is_none() {
                        claimed.push(Claim { shown: ink.clone(), ..claim });
                    }
                }
                inks.push(LayerInk { ink: Some(ink), series: Vec::new(), unscaled: false, gradient: false, panels: Vec::new(), gray: is_gray });
            }
            LayerColor::Values { values, unscaled, unbaked: true, .. } => {
                // The engine bakes nothing here (`vega_infers_quantitative`), so a value the shared scale lacks has no ink.
                let mut series = Vec::with_capacity(values.len());
                for value in values {
                    let at = claim_of(&claimed, value).ok_or_else(|| diag::err_layer_style_invalid(format!("its color value {value:?} is not in the chart's color scale")))?;
                    series.push((value.clone(), paint(&claimed[at])?));
                }
                inks.push(LayerInk { ink: None, series, unscaled: *unscaled, gradient: false, panels: Vec::new(), gray: false });
            }
            LayerColor::Values { field, values, unscaled, unbaked: false } => {
                if palette.is_empty() {
                    return Err(diag::err_layered_no_palette(chart_id));
                }
                let mut series = Vec::with_capacity(values.len());
                for value in values {
                    let ink = match claim_of(&claimed, value) {
                        Some(at) => paint(&claimed[at])?,
                        None => {
                            // A `category[N]` pin is the slot it names; any other pin is a color that holds none.
                            let (chosen, slot) = match pins.get(field).and_then(|pinned| pinned.get(value)) {
                                Some(pin) => {
                                    let chosen = crate::category_colors::pin_color(pin, palette).map_err(diag::err_internal)?.to_string();
                                    let slot = board_model::palette::category_stop(pin).ok_or_else(|| pin.clone());
                                    (chosen, slot)
                                }
                                None => {
                                    let slot = free_slot(&painted);
                                    (palette[slot].clone(), Ok(slot))
                                }
                            };
                            let claim = Claim { name: value.clone(), slot, shown: chosen.clone(), scale_only: false };
                            let ink = paint(&claim)?;
                            painted.push(chosen);
                            claimed.push(Claim { shown: ink.clone(), ..claim });
                            ink
                        }
                    };
                    series.push((value.clone(), ink));
                }
                inks.push(LayerInk { ink: None, series, unscaled: *unscaled, gradient: false, panels: Vec::new(), gray: false });
            }
        }
    }
    Ok(inks)
}

/// A layer's own `style.color.categorical.palette` as colors, its tokens resolved in the chart's scope; none where it sets none.
pub fn layer_palette(placed: &Placed<'_>, layer: Layer<'_>) -> Result<Option<Vec<String>>, Diagnostic> {
    match layer {
        Layer::Line(layer) => palette_written(placed, layer.style.as_ref(), |own| &own.color.categorical),
        Layer::Scatter(layer) => palette_written(placed, layer.style.as_ref(), |own| &own.color.categorical),
        Layer::Bar(layer) => palette_written(placed, layer.style.as_ref(), |own| &own.color.categorical),
        Layer::Area(layer) => palette_written(placed, layer.style.as_ref(), |own| &own.color.categorical),
    }
}

type CategoricalPatch = <CategoricalColorStyle as Leaf>::Patch;

fn palette_written<P>(placed: &Placed<'_>, own: Option<&P>, categorical: impl Fn(&P) -> &Tri<<LayerCategoricalColorStyle as Leaf>::Patch>) -> Result<Option<Vec<String>>, Diagnostic> {
    let Some(Tri::Value(written)) = own.map(&categorical) else { return Ok(None) };
    let resolved = placed.layer_marks(
        own,
        |upper, _| upper.charts.color.categorical = Tri::Value(CategoricalPatch { palette: written.palette.clone(), ..Default::default() }),
        |style| &style.charts.color.categorical,
    )?;
    let categorical = resolved.as_ref().ok_or_else(|| diag::err_internal("the total style carries `charts.color.categorical`"))?;
    crate::colors_of(&categorical.palette).map(Some)
}

fn no_slot(name: &str, ink: &str) -> Diagnostic {
    diag::err_layer_style_invalid(format!("its style.color.categorical.palette cannot recolor {name:?}, which paints {ink}: that color is no stop of the chart's palette, so it has no slot to map; pin it as `category[N]` in `category_colors`, or drop the layer's palette"))
}

/// The chart's shared color scale (`scale_domain`/`scale_range`): the base's entries, then
/// each layer's claims in authored order, each painted with the ink resolve baked for it. A label already on
/// the scale paints with its first occurrence, as Vega's ordinal domain dedupes.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerScale {
    color_split_base: bool,
    /// The layered endpoint-label rail keys its anchors by label, so a repeat would collapse two of them.
    rail_may_fire: bool,
    base_len: usize,
    domain: Vec<String>,
    range: Vec<String>,
    /// Indices into `domain` of the claims whose layer declined its legend entry: they keep their place on
    /// the scale, so their marks paint, and draw no entry.
    declined: Vec<usize>,
}

impl LayerScale {
    /// `base` is every color the base paints on the scale: one entry per series, or its one labeled fill.
    pub fn new(base: &[(String, String)], color_split_base: bool) -> Self {
        LayerScale {
            color_split_base,
            rail_may_fire: false,
            base_len: base.len(),
            domain: base.iter().map(|(label, _)| label.clone()).collect(),
            range: base.iter().map(|(_, fill)| fill.clone()).collect(),
            declined: Vec::new(),
        }
    }

    pub fn with_rail(mut self, rail_may_fire: bool) -> Self {
        self.rail_may_fire = rail_may_fire;
        self
    }

    /// The number of claims on the scale: a mark for [`Self::decline_since`].
    pub fn claimed(&self) -> usize {
        self.domain.len()
    }

    /// A layer that keeps its entries restores any of `values` an earlier declining layer introduced: the
    /// entry belongs to whoever keeps it.
    pub fn keep_entries(&mut self, values: &[String]) {
        for value in values {
            if let Some(index) = self.domain.iter().position(|d| d == value) {
                self.declined.retain(|declined| *declined != index);
            }
        }
    }

    /// Drops the legend entries of every claim made since `mark`.
    pub fn decline_since(&mut self, mark: usize) {
        self.declined.extend(mark..self.domain.len());
    }

    /// A layer claims `label` with its baked `ink`.
    pub fn claim(&mut self, label: &str, ink: &str) {
        self.domain.push(label.to_string());
        self.range.push(ink.to_string());
    }

    /// `ERR-LAYER-LABEL-COLLISION` for a label the scale already holds, where a repeated domain entry would
    /// merge two legend rows of a color-split base or collapse two rail anchors; elsewhere a repeat is legal
    /// (the ordinal scale dedupes it).
    pub fn refuse_repeat(&self, label: &str) -> Result<(), Diagnostic> {
        if (self.color_split_base || self.rail_may_fire) && self.domain.iter().any(|d| d == label) {
            return Err(diag::err_layer_label_collision(label));
        }
        Ok(())
    }

    /// A color-grouped layer claims each of its values the scale lacks, with the ink resolve baked for it; the
    /// first value with none is the error, which each caller names in its own terms.
    pub fn claim_values<'v>(&mut self, values: &'v [String], ink_of: impl Fn(&str) -> Option<String>) -> Result<(), &'v str> {
        for value in values {
            if !self.domain.contains(value) {
                let ink = ink_of(value).ok_or(value.as_str())?;
                self.claim(value, &ink);
            }
        }
        Ok(())
    }

    /// The fill `label` paints with. Vega's ordinal scale dedupes the domain and indexes the range by the
    /// deduped position, so a repeated label's own claim shifts nothing but its (wasted) range entry.
    pub fn color_of(&self, label: &str) -> Result<&str, Diagnostic> {
        let mut distinct: Vec<&str> = Vec::new();
        for entry in &self.domain {
            if !distinct.contains(&entry.as_str()) {
                distinct.push(entry);
            }
            if entry == label {
                return Ok(&self.range[distinct.len() - 1]);
            }
        }
        Err(diag::err_internal(format!("{label:?} is not on the layered chart's color scale")))
    }

    /// The layers' own entries: each distinct label past the base, once, with its fill.
    pub fn layer_entries(&self) -> Result<Vec<(&str, &str)>, Diagnostic> {
        let mut seen: Vec<&str> = self.domain[..self.base_len].iter().map(String::as_str).collect();
        let mut out = Vec::new();
        for (index, label) in self.domain.iter().enumerate().skip(self.base_len) {
            if !self.declined.contains(&index) && !seen.contains(&label.as_str()) {
                seen.push(label);
                out.push((label.as_str(), self.color_of(label)?));
            }
        }
        Ok(out)
    }
}

/// A layer's color domain: the distinct non-null values of `field`, sorted
/// (`distinct_series_values`). A null value is no domain entry:
/// a row carrying one still draws, as a series the scale has no color for.
pub fn layer_color_values(rows: &[serde_json::Map<String, Value>], field: &str) -> Vec<String> {
    crate::rows::color_domain_of(rows.iter().filter(|row| row.get(field).is_some_and(|v| !v.is_null())), field)
}

/// The extent of a layer's numeric `color:` over `rows`, when Vega-Lite types the field quantitative (`infer_vega_type_from_data`):
/// its first 10 rows hold only numbers and nulls, at least one a number. `None` for any other color, a boolean or an all-null
/// sample included, which Vega-Lite types quantitative with no gradient to draw (`color_ask` refuses those by name).
pub fn numeric_color_extent(rows: &[serde_json::Map<String, Value>], field: &str) -> Option<(f64, f64)> {
    if !rows.first()?.contains_key(field) {
        return None;
    }
    let sample = || rows.iter().take(10).filter_map(|row| row.get(field)).filter(|v| !v.is_null());
    if sample().next().is_none() || !sample().all(Value::is_number) {
        return None;
    }
    Some(rows.iter().filter_map(|row| row_num(row, field)).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v))))
}

/// The gradient a numeric `color:` `field` draws over `rows`: the scale over their extent and a series per distinct color text, in
/// first-appearance order, each with the fill the scale gives its value. `None` where the field is no number (`numeric_color_extent`).
fn gradient_over(style: &Style, rows: &[serde_json::Map<String, Value>], field: &str, legend_drawn: bool) -> Result<Option<Gradient>, Diagnostic> {
    let Some((lo, hi)) = numeric_color_extent(rows, field) else { return Ok(None) };
    let scale = crate::color_scale::ContinuousColor::sequence(style, lo, hi, legend_drawn)?;
    let mut series: Vec<(String, String)> = Vec::new();
    for row in rows {
        let (Some(text), Some(value)) = (layer_color_of(row, field), row_num(row, field)) else { continue };
        if !series.iter().any(|(seen, _)| *seen == text) {
            series.push((text, scale.fill(value)));
        }
    }
    let unscaled = rows.iter().any(|row| layer_color_of(row, field).is_none());
    Ok(Some(Gradient { scale, series, unscaled }))
}

/// [`color_ask`] for a layer on the bars' own rows under `multiples:`: a numeric `color:` scales over each of `panels` panels' own
/// rows (`panel_of_row` names each row's panel) each panel as a chart of its own. A panel whose rows hold no
/// number where the whole holds some is a field the engine types per panel: it has no scale, and its marks take no paint.
pub fn color_ask_in_panels(style: &Style, dataset: &column_types::Dataset, field: Option<&str>, (panel_of_row, panels): (&[usize], usize), legend_drawn: bool) -> Result<LayerColor, Diagnostic> {
    let whole = color_ask(style, dataset, field, legend_drawn)?;
    let (LayerColor::Gradient(_), Some(field)) = (&whole, field) else { return Ok(whole) };
    let gradients = (0..panels)
        .map(|panel| {
            let rows: Vec<_> = dataset.rows.iter().zip(panel_of_row).filter(|(_, of)| **of == panel).map(|(row, _)| row.clone()).collect();
            gradient_over(style, &rows, field, legend_drawn)
        })
        .collect::<Result<_, _>>()?;
    Ok(LayerColor::PanelGradients(gradients))
}

/// What a layer's `color:` `field` asks of the shared scale over the rows it reads: a categorical one claims each
/// value; a numeric one is a gradient with a scale of its own, painting each value by position on it.
pub fn color_ask(style: &Style, dataset: &column_types::Dataset, field: Option<&str>, legend_drawn: bool) -> Result<LayerColor, Diagnostic> {
    let Some(field) = field else { return Ok(LayerColor::None) };
    if let Some(gradient) = gradient_over(style, &dataset.rows, field, legend_drawn)? {
        return Ok(LayerColor::Gradient(gradient));
    }
    let values = layer_color_values(&dataset.rows, field);
    let vega = crate::temporal::infer_vega_type(&dataset.schema, &dataset.rows, field).map_err(Diagnostic::refused)?;
    let unbaked = matches!(vega, crate::temporal::VegaType::Quantitative | crate::temporal::VegaType::Temporal);
    let unscaled = dataset.rows.iter().any(|row| layer_color_of(row, field).is_none());
    Ok(LayerColor::Values { field: field.to_string(), values, unscaled, unbaked })
}

/// The values a layer's own `color:` puts on a layered chart's legend domain in place of its label:
/// a categorical color's distinct values. A numeric color has a scale of its own, and an
/// all-null one no value, so either names the layer by its label.
pub fn own_values(color: &LayerColor) -> Option<Vec<String>> {
    match color {
        LayerColor::Values { values, .. } if !values.is_empty() => Some(values.clone()),
        _ => None,
    }
}

/// The legends of the layers whose color is a number, in layer order: a circle per tick of the layer's own scale, or a color bar
/// over it for a scatter or bar layer, titled by the color field as authored (`NumericLegends`). `asks` pairs each layer that keeps
/// its legend with its color, field and kind.
pub fn gradient_legends<'a>(context: &Context, (board, chart_query, formats): (&Board, Option<&QueryId>, Formats<'_>), asks: impl IntoIterator<Item = (&'a LayerColor, &'a str, Layer<'a>)>) -> Result<Vec<crate::bound::LayerGradient>, Diagnostic> {
    asks.into_iter()
        .filter_map(|(color, field, layer)| {
            // A facet's legend is its first panel's (`render_facet` lifts the first panel's legend).
            let gradient = match color {
                LayerColor::Gradient(gradient) => gradient,
                LayerColor::PanelGradients(gradients) => gradients.first()?.as_ref()?,
                _ => return None,
            };
            let bar = matches!(layer, Layer::Scatter(_) | Layer::Bar(_)).then(|| gradient.scale.clone());
            let query = match &layer.base().query {
                None => Ok(chart_query),
                Some(LayerQuery::Hoisted(query)) => Ok(Some(query)),
                Some(LayerQuery::Name(name)) => Err(diag::err_internal(format!("normalize hoists layer query {name}"))),
            };
            Some(query.and_then(|query| column_key_format(board, query, field, formats)).and_then(|format| {
                let entries = gradient.scale.symbol_ladder(context, &format)?;
                Ok(crate::bound::LayerGradient { authored: false, format: Some(format), entries, title: field.to_string(), unlisted_line: matches!(layer, Layer::Line(_)), bar })
            }))
        })
        .collect()
}

/// The color a layer authors for its series from its stroke: a fixed color; none leaves the shared
/// scale to choose.
pub fn authored_ink(ink: &EdgeInk) -> Option<String> {
    match ink {
        EdgeInk::Fixed(color) => Some(color.clone()),
        EdgeInk::Series => None,
    }
}

/// as the series' paint: fully transparent, which layout writes as `none`.
pub const UNSCALED_RGBA: color::Rgba = (0.0, 0.0, 0.0, 0.0);

/// A color-grouped layer's series from the baseline up. No `order` encoding
/// reaches a layer, so Vega-Lite's stack sorts its color field descending (the
/// first value ends on top); rows with no color value sort lowest and so end on
/// top of every series.
pub fn layer_series_order(domain: &[String], any_null: bool) -> Vec<Option<String>> {
    domain.iter().rev().cloned().map(Some).chain(any_null.then_some(None)).collect()
}

/// One datum of a layer's piles: the column (x text) and series it joins, and its span on that column's pile.
/// `row` is the row it draws, `None` for a zero Vega-Lite's impute pass adds where a series has no row at an x.
#[derive(Debug, Clone, PartialEq)]
pub struct Pile {
    pub row: Option<usize>,
    pub x: String,
    pub series: Option<String>,
    pub span: (f64, f64),
}

/// Vega-Lite's stack of a color-grouped layer's marks (an area's fills, a bar layer's segments): at each x the series
/// present pile from zero in `baseline_first` order, rows of one series piling in row order, a row with no value
/// having no datum. `impute` adds a zero for each series at every x it has no row at, in first-appearance x order
/// (a numeric color's, where Vega-Lite imputes). Without a color field every row is the one series `None`. Every layer's piles are built here, over `stack::zero_piles`.
pub fn layer_piles(rows: &[serde_json::Map<String, Value>], x_field: &str, color_field: Option<&str>, y_field: &str, baseline_first: &[Option<String>], impute: bool) -> Vec<Pile> {
    let color_of = |row: &serde_json::Map<String, Value>| color_field.and_then(|field| layer_color_of(row, field));
    let mut items: Vec<(String, f64)> = Vec::new();
    let mut owners: Vec<(Option<usize>, String, Option<String>)> = Vec::new();
    let mut columns: Vec<String> = Vec::new();
    let mut present: std::collections::HashSet<(String, Option<String>)> = std::collections::HashSet::new();
    if impute {
        for row in rows.iter().filter(|row| row_num(row, y_field).is_some()) {
            let x = row_str(row, x_field);
            if !columns.contains(&x) {
                columns.push(x);
            }
        }
    }
    for series in baseline_first {
        for (at, row) in rows.iter().enumerate().filter(|(_, row)| color_of(row) == *series) {
            let Some(val) = row_num(row, y_field) else { continue };
            let x = row_str(row, x_field);
            if !columns.contains(&x) {
                columns.push(x.clone());
            }
            present.insert((x.clone(), series.clone()));
            owners.push((Some(at), x.clone(), series.clone()));
            items.push((x, val));
        }
        if impute {
            for x in &columns {
                if !present.contains(&(x.clone(), series.clone())) {
                    owners.push((None, x.clone(), series.clone()));
                    items.push((x.clone(), 0.0));
                }
            }
        }
    }
    owners.into_iter().zip(crate::stack::zero_piles(items)).map(|((row, x, series), span)| Pile { row, x, series, span }).collect()
}

/// A row's color value: `None` where it has none.
pub fn layer_color_of(row: &serde_json::Map<String, Value>, field: &str) -> Option<String> {
    row.get(field).filter(|v| !v.is_null()).map(|_| row_str(row, field))
}

/// What an aria label reads for a color value a row has none of.
pub const NULL_COLOR_TEXT: &str = "null";

/// Whether a layer's color distinguishes its rows, which promotes the color value into
/// each datum's description (`series_row_promoted`): more than one non-null value.
pub fn layer_color_promoted(rows: &[serde_json::Map<String, Value>], field: &str) -> bool {
    layer_color_values(rows, field).len() > 1
}

/// The title of an axis a layered chart's marks share: an authored `y_label` as
/// written, else the derived titles of the encodings the axis holds joined as
/// Vega-Lite joins them, each distinct one once, in layer order.
pub fn merged_axis_title(base: String, y_label_authored: bool, layer_titles: impl IntoIterator<Item = String>) -> String {
    if y_label_authored {
        return base;
    }
    let mut distinct: Vec<String> = Vec::new();
    for title in std::iter::once(base).chain(layer_titles) {
        if !distinct.contains(&title) {
            distinct.push(title);
        }
    }
    distinct.join(", ")
}

/// The title of a layered chart's one merged color legend. Vega-Lite joins the titles of the encodings the
/// legend merges, an explicit one (the base's own color field) outranking the implicit field names of the
/// layers': a base with no color field of its own takes its layers' fields as authored, once each, in layer
/// order, a hidden legend title (`legend.title.visible: false`) dropping it as ever.
pub fn merged_legend_title<'a>(base_title: String, base_has_color: bool, layer_color_fields: impl IntoIterator<Item = &'a str>, title_hidden: bool) -> String {
    if base_has_color || title_hidden {
        return base_title;
    }
    let mut fields: Vec<&str> = Vec::new();
    for field in layer_color_fields {
        if !fields.contains(&field) {
            fields.push(field);
        }
    }
    if fields.is_empty() {
        return base_title;
    }
    fields.join(", ")
}

/// One layer as the shared scale meets it: its legend name, its ink and whether it keeps its legend entries.
#[derive(Debug, Clone, PartialEq)]
pub struct Claimant {
    pub name: String,
    pub ink: LayerInk,
    pub legend: bool,
    /// The layer paints its own palette's colors, which the shared scale does not hold for a value an earlier layer claimed.
    pub paletted: bool,
}

/// The series a layer's datums name: its one series, or one per value of its `color:`.
#[derive(Debug, Clone, PartialEq)]
pub enum LayerSeries {
    One(usize),
    /// One series per color value, and `unscaled`, the series of the rows whose color is null: it paints with no color.
    ByValue { values: Vec<(String, usize)>, unscaled: Option<usize>, gradient: bool },
    /// A gradient a facet scales over each panel's own rows: the `ByValue` of each panel, in panel order.
    PerPanel(Vec<LayerSeries>),
}

impl LayerSeries {
    /// Every series the layer draws.
    pub fn series(&self) -> Vec<usize> {
        match self {
            LayerSeries::One(series) => vec![*series],
            LayerSeries::ByValue { values, unscaled, .. } => values.iter().map(|(_, series)| *series).chain(*unscaled).collect(),
            LayerSeries::PerPanel(panels) => panels.iter().flat_map(LayerSeries::series).collect(),
        }
    }

    /// Whether the layer is colored by a number, its series painted by a scale of its own.
    pub fn is_gradient(&self) -> bool {
        matches!(self, LayerSeries::ByValue { gradient: true, .. } | LayerSeries::PerPanel(_))
    }

    /// The series `panel`'s datums name: the panel's own gradient, or the layer's one claim.
    pub fn in_panel(&self, panel: usize) -> &LayerSeries {
        match self {
            LayerSeries::PerPanel(panels) => &panels[panel],
            other => other,
        }
    }

    /// The series of a datum whose color value is `value`.
    pub fn of(&self, value: Option<&str>) -> Result<usize, Diagnostic> {
        match (self, value) {
            (LayerSeries::PerPanel(_), _) => Err(diag::err_internal("a per-panel gradient names its series through `in_panel`")),
            (LayerSeries::One(series), _) => Ok(*series),
            (LayerSeries::ByValue { values, .. }, Some(value)) => values
                .iter()
                .find(|(seen, _)| seen == value)
                .map(|(_, series)| *series)
                .ok_or_else(|| diag::err_internal(format!("a layer's color value {value:?} has no series"))),
            (LayerSeries::ByValue { unscaled, .. }, None) => unscaled.ok_or_else(|| diag::err_internal("a color-grouped layer's row has no color value")),
        }
    }
}

/// What the layers claimed: the plot's series (the base's first), each layer's series, and the legend's
/// entries (the base's, then each distinct label a layer keeps).
#[derive(Debug)]
pub struct Claimed {
    pub series: Vec<crate::bound::Series>,
    pub layers: Vec<LayerSeries>,
    pub entries: Vec<crate::bound::LegendEntry>,
}

/// Every layer's claim on the chart's shared color scale, in authored order (`claim_layers`): a colorless
/// layer claims its name (`ERR-LAYER-LABEL-COLLISION` over a color-split base), a color-grouped one each value
/// the scale lacks, and a layer that declines its legend keeps its place on the scale but draws no entry. A
/// name or value already among `base`'s series (by display) is that series. `canvas` is the hex color the
/// series' label inks read on.
pub fn claim(
    base: Vec<crate::bound::Series>,
    base_entries: Vec<crate::bound::LegendEntry>,
    color_split_base: bool,
    rail_may_fire: bool,
    layers: &[Claimant],
    canvas: &str,
    board_ink: Option<&str>,
) -> Result<Claimed, Diagnostic> {
    use crate::bound::{LegendEntry, Paint, Series, SeriesKey};
    let hex = |paint: &Paint| {
        let rgba = paint.rgba();
        color::rgb01_to_hex(rgba.0, rgba.1, rgba.2)
    };
    let base_scale: Vec<(String, String)> = base.iter().map(|series| (series.display.clone(), hex(&series.paint))).collect();
    let mut scale = LayerScale::new(&base_scale, color_split_base).with_rail(rail_may_fire);
    let mut series = base;
    let mut of_layer = Vec::with_capacity(layers.len());
    let solid = |ink: &str, verbatim: bool| -> Result<(Paint, color::Rgba), Diagnostic> {
        let fill = color::parse_css_color(ink).map_err(diag::err_internal)?;
        let label = color::label_ink(&color::rgb01_to_hex(fill.0, fill.1, fill.2), canvas, board_ink).map_err(diag::err_internal)?;
        // The engine paints an authored translucent ink verbatim, which an opaque hex cannot spell; a gradient's fills print as
        // the scale's own `rgb()` text.
        let paint = if fill.3 == 1.0 && !verbatim { Paint::Solid(fill) } else { Paint::Verbatim { rgba: fill, css: ink.to_string() } };
        Ok((paint, color::parse_css_color(&label).map_err(diag::err_internal)?))
    };
    // A colorless layer's marks paint its own ink even where its name repeats an earlier entry, whose color
    // the legend keeps: the same name in another ink is a series of its own with no entry.
    let series_of = |series: &mut Vec<Series>, key: SeriesKey, display: &str, ink: &str, (verbatim, gray): (bool, bool)| -> Result<usize, Diagnostic> {
        let (paint, label_ink) = solid(ink, verbatim)?;
        if let Some(index) = series.iter().position(|s| s.display == display && s.paint == paint) {
            return Ok(index);
        }
        series.push(Series { key, display: display.to_string(), slot: 0, rung: None, paint, ink: label_ink, authored: Some(ink.to_string()), gray });
        Ok(series.len() - 1)
    };
    // The engine paints a null color's series with no stroke or fill and lists it in no legend.
    let unscaled_series = |series: &mut Vec<Series>| -> usize {
        let index = series.iter().position(|s| s.key == SeriesKey::Value(crate::bound::Key::Null) && s.paint == Paint::Solid(UNSCALED_RGBA));
        index.unwrap_or_else(|| {
            series.push(Series { key: SeriesKey::Value(crate::bound::Key::Null), display: NULL_COLOR_TEXT.to_string(), slot: 0, rung: None, paint: Paint::Solid(UNSCALED_RGBA), ink: UNSCALED_RGBA, authored: None, gray: false });
            series.len() - 1
        })
    };
    for layer in layers {
        let mark = scale.claimed();
        let values: Vec<String> = layer.ink.series.iter().map(|(value, _)| value.clone()).collect();
        let claimed = match &layer.ink.ink {
            Some(ink) if layer.ink.series.is_empty() => {
                scale.refuse_repeat(&layer.name)?;
                scale.claim(&layer.name, ink);
                LayerSeries::One(series_of(&mut series, SeriesKey::Layer(layer.name.clone()), &layer.name, ink, (false, layer.ink.gray))?)
            }
            // A gradient's series paint by their own scale: they claim no slot on the shared one and list no entry.
            _ if layer.ink.gradient => {
                let panels = if layer.ink.panels.is_empty() { std::slice::from_ref(&layer.ink) } else { &layer.ink.panels };
                let mut gradients = Vec::with_capacity(panels.len());
                for panel in panels {
                    let mut by_value = Vec::with_capacity(panel.series.len());
                    for (value, ink) in &panel.series {
                        by_value.push((value.clone(), series_of(&mut series, SeriesKey::Value(crate::bound::Key::Text(value.clone())), value, ink, (true, false))?));
                    }
                    gradients.push(LayerSeries::ByValue { values: by_value, unscaled: panel.unscaled.then(|| unscaled_series(&mut series)), gradient: true });
                }
                if layer.ink.panels.is_empty() { gradients.remove(0) } else { LayerSeries::PerPanel(gradients) }
            }
            _ => {
                scale
                    .claim_values(&values, |value| layer.ink.series.iter().find(|(v, _)| v == value).map(|(_, ink)| ink.clone()))
                    .map_err(|value| diag::err_internal(format!("a layer's color value {value:?} has no baked ink")))?;
                let mut by_value = Vec::with_capacity(values.len());
                for (value, chosen) in &layer.ink.series {
                    let ink = if layer.paletted { chosen.as_str() } else { scale.color_of(value)? };
                    let key = SeriesKey::Value(crate::bound::Key::Text(value.clone()));
                    by_value.push((value.clone(), series_of(&mut series, key, value, ink, (false, false))?));
                }
                let unscaled = layer.ink.unscaled.then(|| unscaled_series(&mut series));
                LayerSeries::ByValue { values: by_value, unscaled, gradient: false }
            }
        };
        // A gradient's series are no values on the shared scale, so there is nothing to keep or decline.
        if !layer.ink.gradient {
            if layer.legend {
                scale.keep_entries(&values);
            } else {
                scale.decline_since(mark);
            }
        }
        of_layer.push(claimed);
    }
    let mut entries = base_entries;
    for (label, _) in scale.layer_entries()? {
        let index = series.iter().position(|s| s.display == label).ok_or_else(|| diag::err_internal(format!("legend entry {label:?} names no series")))?;
        entries.push(LegendEntry { series: index, label: label.to_string() });
    }
    Ok(Claimed { series, layers: of_layer, entries })
}

/// A layer value label's hover: `x_title` over the x as the datum's own hover heads it
/// (`row_x` where it has no header), then the layer's value as that hover prints it.
pub fn layer_caption(x_title: &str, datum: &crate::bound::Datum, row_x: impl FnOnce() -> String, name: &str) -> Result<String, Diagnostic> {
    let x = datum.tooltip.heads.iter().find(|head| head.marker == crate::bound::ROLE_HEADER).map_or_else(row_x, |head| head.text.clone());
    let value = datum.tooltip.entries.iter().find(|entry| entry.title == name).ok_or_else(|| diag::err_internal(format!("a labeled layer datum's hover has no {name:?} row")))?;
    Ok(format!("{x_title}: {x}; {name}: {}", value.value))
}

/// A layer's legend name: its `label:` with its newlines read as spaces, else its y column's title.
pub fn layer_name(label: Option<&str>, y: &str, labels: &std::collections::HashMap<String, String>) -> Result<String, Diagnostic> {
    match label {
        Some(label) => Ok(display_text::collapse_title_newlines(label)),
        None => display_text::field_title(y, labels).map_err(diag::err_internal),
    }
}

/// A scatter layer's point as the engine's layer painter draws it (the scatter point mark laid over
/// the theme's, `scatter_layer_marks`), for every base: a circle at the point mark's size, whatever its `shape` and
/// `opacity`, which the engine never reads for a layer. Its color is the layer's ink, read apart. A size or stroke
/// width the engine cannot read is its error, in its words (`family` names the base); `labels` are the point mark's value
/// labels where it draws them.
pub struct ScatterDots {
    pub style: DotStyle,
    pub own: Option<String>,
    /// The point mark's value labels, where it draws them.
    pub labels: Option<board_model::style::marks::PointLabelsStyle>,
}

pub fn scatter_dots(placed: &Placed<'_>, layer: &ScatterLayer, family: &str) -> Result<ScatterDots, Diagnostic> {
    let marks = placed.layer_marks(layer.style.as_ref(), |upper, own| { upper.charts.scatter.marks.point.point = own.marks.point.clone(); upper.charts.scatter.marks.text = own.marks.text.clone(); }, |style| &style.charts.scatter.marks)?;
    let point = &marks.point.point;
    // The point mark's payload parse (`OverlayScatterLayer::parse`): an `auto` width is no number, a negative size no size.
    let Engine::Value(stroke_width) = point.stroke_width else {
        return Err(diag::err_layer_style_invalid(format!("the {family} chart's scatter layer has a point stroke_width of `auto`, not a number")));
    };
    let size = match point.size {
        Engine::Value(size) if size >= 0.0 => size,
        Engine::Value(size) => return Err(diag::err_layer_style_invalid(format!("the {family} chart's scatter layer has a negative point size, {size}"))),
        Engine::Rule(_) => crate::bound::AUTO_POINT_MAX_AREA,
    };
    let ring = if point.filled {
        None
    } else {
        Some(DotRing { interior: cartesian::point_interior(point.fill.as_ref())?, stroke_width })
    };
    // The layer's own ink is its point's authored color, else the scale's.
    let own = match &point.color {
        Engine::Rule(_) => None,
        Engine::Value(color) => Some(color.as_str().to_string()),
    };
    Ok(ScatterDots { style: DotStyle { size, ring, link_open: board_model::primitives::LinkOpen::Page, clip: false, halo: marks.point.halo }, own, labels: labels_drawn(&point.labels.base.visible).then(|| point.labels.clone()) })
}

/// Whether the bars' zero baseline lies outside the domain resolve baked: the authored pair, else the baked edges, which
/// the scale's nice step may later pull back over zero (`layers.rs::baseline_outside_shared_domain`). A bar layer paints
/// under the plot clip then (`layer_clip`).
pub fn baseline_outside_domain(domain: &ValueDomain) -> bool {
    let (lo, hi) = match domain.authored {
        Some(authored) => (Some(authored.extent.lo()), Some(authored.extent.hi())),
        None => (domain.min.map(|pin| pin.value), domain.max.map(|pin| pin.value)),
    };
    lo.is_some_and(|lo| lo > 0.0) || hi.is_some_and(|hi| hi < 0.0)
}

/// The dataset a layer reads: its own `query:`, else the chart's.
pub fn layer_dataset<'a>(id: &board_model::ids::ChartId, layer: Layer<'_>, base: &'a column_types::Dataset, run: &'a crate::run::RunResult) -> Result<&'a column_types::Dataset, Diagnostic> {
    match &layer.base().query {
        None => Ok(base),
        Some(board_model::chart::LayerQuery::Hoisted(query)) => run.dataset(query, id),
        Some(board_model::chart::LayerQuery::Name(name)) => Err(diag::err_internal(format!("normalize hoists layer query {name}"))),
    }
}

/// Each series of the base with the hex it paints: what the base puts on the shared color scale.
pub fn base_entries(series: &[crate::bound::Series]) -> Vec<(String, String)> {
    series.iter().map(|s| { let fill = s.paint.rgba(); (s.display.clone(), color::rgb01_to_hex(fill.0, fill.1, fill.2)) }).collect()
}

/// Every color the chart's board category scale binds over `palette`: the colors an unauthored layer's ink skips.
pub fn board_colors(scale: Option<&crate::category_colors::CategoryColorScale>, palette: &[String]) -> Result<Vec<String>, Diagnostic> {
    scale
        .into_iter()
        .flat_map(|scale| scale.slots.keys().map(|value| crate::category_colors::color_at(scale, value, palette)))
        .collect::<Result<Vec<_>, _>>()
        .map_err(diag::err_internal)
}

/// The label padding Vega falls back to once a dual axis re-pins the base axis and pops its own.
pub const MOVED_BASE_LABEL_PAD: f64 = 2.0;

/// A number as Python prints it in a diagnostic: a whole one without its fraction.
pub fn number(n: f64) -> Value {
    if n.fract() == 0.0 { serde_json::json!(n as i64) } else { serde_json::json!(n) }
}

/// The value scale over `bounds` a pinned layer draws on, its rungs `ticks` printed as `texts`.
/// Each candidate step of a layer's own axis with its spelled labels and rungs.
pub type OwnSteps = Vec<(f64, Vec<String>, Vec<f64>)>;

#[allow(clippy::too_many_arguments)]
pub fn own_scale((bounds, authored): ((f64, f64), Option<Authored>), fit: Option<&ValueDomain>, (ticks, steps): (&[f64], OwnSteps), texts: Vec<String>, title: String, format: ResolvedFormat, (composed, printer): (bool, LayerPrinter), labeling: AxisLabeling) -> Result<Scale, Invalid> {
    let bounds = Extent::new(bounds.0, bounds.1)?;
    let spelled = |ticks: &[f64], texts: Vec<String>| ticks.iter().zip(texts).map(|(&value, text)| Rung { value, text, pad: None }).collect::<Vec<_>>();
    let by_step = steps.into_iter().map(|(step, texts, rungs)| Ok((step, FixedLadder::new(spelled(&rungs, texts), bounds)?))).collect::<Result<Vec<_>, Invalid>>()?;
    let rungs = spelled(ticks, texts);
    let ladder = Ladder::Fixed(FixedLadder::new(rungs, bounds)?.with_steps(by_step));
    let domain = match fit {
        Some(fit) => ValueDomain { ladder, gutter: None, ..fit.clone() },
        None => ValueDomain {
            scale: ValueScale::Linear,
            extent: bounds,
            zero: Zero::Anchored,
            headroom: 0.0,
            authored,
            ladder,
            min: None,
            max: None,
            bounds: Bounds { extent: bounds, reason: if authored.is_some() { BoundsReason::Authored } else { BoundsReason::Niced } },
            gutter: None,
        },
    };
    Ok(Scale { kind: ScaleKind::Linear(ValueAxis { domain, format, composed, estimate: None, labeling, ordinal: false, printer: RungPrinter::Layer(printer) }), title: Some(title) })
}

/// `companion_for_fill`: the companion ink in `fill`'s palette slot, else the fill itself.
pub fn companion_for_fill(fill: &str, palette: &[String], companions: &[String]) -> String {
    palette.iter().position(|c| c == fill).and_then(|slot| companions.get(slot)).map_or_else(|| fill.to_string(), Clone::clone)
}

/// Each measure's support-table header ink, by the mark that reads it (`series_header_inks`). Empty when the legend is
/// shown, the base is colored by a channel (`base_fill` is `None`) or reads several measures (`base_y` is `None`), or any
/// layer has no single color to read; a measure two marks claim stays uncolored, since either header would name the wrong
/// series. `layers` is each layer's `y:` and the color a reader sees on its mark.
pub fn series_header_inks(base_y: Option<&str>, base_fill: Option<&str>, layers: &[(Option<&str>, Option<String>)], legend_visible: bool, canvas: &str, board_ink: Option<&str>) -> Result<indexmap::IndexMap<String, String>, Diagnostic> {
    let (Some(base_y), Some(base_fill), false, false) = (base_y, base_fill, legend_visible, layers.is_empty()) else { return Ok(indexmap::IndexMap::new()) };
    let mut seen: indexmap::IndexMap<&str, Option<&str>> = indexmap::IndexMap::from([(base_y, Some(base_fill))]);
    for (y, color) in layers {
        let (Some(y), Some(color)) = (y, color) else { return Ok(indexmap::IndexMap::new()) };
        let claimed = seen.contains_key(y);
        seen.insert(y, if claimed { None } else { Some(color) });
    }
    seen.into_iter().filter_map(|(y, color)| color.map(|color| color::mark_ink(color, canvas, board_ink).map(|ink| (y.to_string(), ink)).map_err(diag::err_internal))).collect()
}


#[cfg(test)]
mod tests {
    use super::*;

    /// No `order` channel reaches a layer: color descending from the baseline, the
    /// first value on top, and no-color rows sorting lowest so they end on top.
    #[test]
    fn a_layer_stacks_its_color_descending_from_the_baseline_with_no_color_last() {
        let domain = ["a".to_string(), "b".to_string()];
        assert_eq!(layer_series_order(&domain, false), [Some("b".to_string()), Some("a".to_string())]);
        assert_eq!(layer_series_order(&domain, true), [Some("b".to_string()), Some("a".to_string()), None]);
    }

    fn ask(name: &str, own: Option<&str>, color: LayerColor) -> InkAsk {
        InkAsk { has_y: true, name: Some(name.to_string()), own: own.map(str::to_string), color, palette: None }
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    /// `layer_inks`, case by case: (base series, board-bound colors, asks, expected inks).
    #[test]
    fn each_layer_takes_the_ink_the_shared_scale_leaves_it() {
        let palette = strings(&["#a", "#b", "#c", "#d"]);
        let base = |series: &[(&str, &str)]| LayerBase { shared: true, series: series.iter().map(|(n, c)| (n.to_string(), c.to_string())).collect(), known: Vec::new() };
        let one = |ink: &str| LayerInk { ink: Some(ink.to_string()), series: Vec::new(), unscaled: false, gradient: false, panels: Vec::new(), gray: false };
        type Case = (&'static str, LayerBase, Vec<String>, Vec<InkAsk>, Vec<LayerInk>);
        let cases: Vec<Case> = vec![
            ("the first color nobody painted", base(&[("y", "#a")]), vec![], vec![ask("z", None, LayerColor::None)], vec![one("#b")]),
            ("a board-bound color is never taken", base(&[("y", "#a")]), strings(&["#B"]), vec![ask("z", None, LayerColor::None)], vec![one("#c")]),
            ("an authored ink is the layer's", base(&[("y", "#a")]), vec![], vec![ask("z", Some("#f00"), LayerColor::None), ask("w", None, LayerColor::None)], vec![one("#f00"), one("#b")]),
            ("a name on the scale wears its color", base(&[("y", "#a")]), vec![], vec![ask("y", None, LayerColor::None)], vec![one("#a")]),
            ("a spent palette rotates", base(&[("y", "#a")]), strings(&["#b", "#c", "#d"]), vec![ask("z", None, LayerColor::None)], vec![one("#b")]),
            (
                "a color split claims each value it lacks",
                base(&[("east", "#a")]),
                vec![],
                vec![ask("z", None, LayerColor::Values { field: "g".into(), values: strings(&["east", "west"]), unscaled: false, unbaked: false })],
                vec![LayerInk { ink: None, series: vec![("east".into(), "#a".into()), ("west".into(), "#b".into())], unscaled: false, gradient: false, panels: Vec::new(), gray: false }],
            ),
            ("a gradient takes no slot", base(&[("y", "#a")]), vec![], vec![ask("g", None, LayerColor::Gradient(Gradient { scale: crate::color_scale::ContinuousColor::blues(1.0, 2.0), series: vec![("1".into(), "#lo".into()), ("2".into(), "#hi".into())], unscaled: false })), ask("z", None, LayerColor::None)], vec![LayerInk { ink: None, series: vec![("1".into(), "#lo".into()), ("2".into(), "#hi".into())], unscaled: false, gradient: true, panels: Vec::new(), gray: false }, one("#b")]),
            ("an unshared base leaves its fill", LayerBase { shared: false, series: Vec::new(), known: Vec::new() }, vec![], vec![ask("z", None, LayerColor::None)], vec![one("#fill")]),
        ];
        for (name, base, board, asks, expected) in cases {
            assert_eq!(layer_inks(&asks, &base, (&palette, &[]), &board, &Default::default(), "#fill", "c").unwrap(), expected, "{name}");
        }
        let split = [ask("z", None, LayerColor::Values { field: "g".into(), values: strings(&["a"]), unscaled: false, unbaked: false })];
        let error = layer_inks(&split, &base(&[]), (&[], &[]), &[], &Default::default(), "#fill", "c").unwrap_err();
        assert_eq!(error.code, diagnostic::codes::ERR_LAYERED_NO_PALETTE.id);
    }

    fn values(field: &str, names: &[&str]) -> LayerColor {
        LayerColor::Values { field: field.into(), values: strings(names), unscaled: false, unbaked: false }
    }

    fn with_palette(layer_palette: &[&str], ask: InkAsk) -> InkAsk {
        InkAsk { palette: Some(strings(layer_palette)), ..ask }
    }

    /// A value the base holds keeps its slot, so the layer paints that slot of its palette; a value the layer is first to claim takes the
    /// next free slot and goes on the scale in the layer's color, which a later layer without a palette then reuses.
    #[test]
    fn a_layer_palette_paints_the_slot_each_ink_holds_in_the_charts_palette() {
        let palette = strings(&["#a", "#b", "#c"]);
        let base = LayerBase { shared: true, series: vec![("east".into(), "#b".into())], known: Vec::new() };
        let split = |palette: Option<&[&str]>| InkAsk { palette: palette.map(strings), ..ask("z", None, values("g", &["east", "north", "west"])) };
        let asks = [split(Some(&["#A", "#B", "#C"])), split(None)];
        let inks = layer_inks(&asks, &base, (&palette, &[]), &[], &Default::default(), "#fill", "c").unwrap();
        let pairs = |at: usize, items: &[(&str, &str)]| assert_eq!(inks[at].series, items.iter().map(|(v, ink)| (v.to_string(), ink.to_string())).collect::<Vec<_>>());
        pairs(0, &[("east", "#B"), ("north", "#A"), ("west", "#C")]);
        pairs(1, &[("east", "#b"), ("north", "#A"), ("west", "#C")]);
    }

    #[test]
    fn a_shorter_layer_palette_rotates() {
        let palette = strings(&["#a", "#b", "#c"]);
        let base = LayerBase { shared: true, series: Vec::new(), known: Vec::new() };
        let asks = [with_palette(&["#x", "#y"], ask("z", None, values("g", &["p", "q", "r"])))];
        let inks = layer_inks(&asks, &base, (&palette, &[]), &[], &Default::default(), "#fill", "c").unwrap();
        assert_eq!(inks[0].series.iter().map(|(_, ink)| ink.as_str()).collect::<Vec<_>>(), ["#x", "#y", "#x"]);
    }

    #[test]
    fn a_colorless_layer_with_a_palette_claims_its_name_in_the_layers_color() {
        let palette = strings(&["#a", "#b", "#c"]);
        let base = LayerBase { shared: true, series: vec![("base".into(), "#a".into())], known: Vec::new() };
        let asks = [with_palette(&["#x", "#y", "#z"], ask("target", None, LayerColor::None)), ask("target", None, LayerColor::None)];
        let inks = layer_inks(&asks, &base, (&palette, &[]), &[], &Default::default(), "#fill", "c").unwrap();
        assert_eq!((inks[0].ink.as_deref(), inks[1].ink.as_deref()), (Some("#y"), Some("#y")));
    }

    #[test]
    fn a_category_pin_maps_to_the_layer_palettes_stop() {
        let palette = strings(&["#a", "#b", "#c"]);
        let base = LayerBase { shared: true, series: Vec::new(), known: Vec::new() };
        let pins: crate::category_colors::Pins = [("g".to_string(), [("west".to_string(), "category[3]".to_string())].into_iter().collect())].into_iter().collect();
        let asks = [with_palette(&["#x", "#y", "#z"], ask("z", None, values("g", &["east", "west"])))];
        let inks = layer_inks(&asks, &base, (&palette, &[]), &[], &pins, "#fill", "c").unwrap();
        assert_eq!(inks[0].series, [("east".to_string(), "#x".to_string()), ("west".to_string(), "#z".to_string())]);
    }

    #[test]
    fn a_layer_palette_refuses_what_it_cannot_map() {
        let palette = strings(&["#a", "#b", "#c"]);
        let base = LayerBase { shared: true, series: Vec::new(), known: Vec::new() };
        let layer_palette = ["#x", "#y", "#z"];
        let refused = |asks: &[InkAsk], pins: &crate::category_colors::Pins| {
            let error = layer_inks(asks, &base, (&palette, &[]), &[], pins, "#fill", "c").unwrap_err();
            assert_eq!(error.code, diagnostic::codes::ERR_LAYER_STYLE_INVALID.id);
            error.message().unwrap()
        };
        let hex_pin: crate::category_colors::Pins = [("g".to_string(), [("west".to_string(), "#123456".to_string())].into_iter().collect())].into_iter().collect();
        let said = refused(&[with_palette(&layer_palette, ask("z", None, values("g", &["west"])))], &hex_pin);
        assert!(said.contains("\"west\"") && said.contains("#123456") && said.contains("category[N]"), "{said}");
        let said = refused(&[with_palette(&layer_palette, ask("z", Some("#fedcba"), LayerColor::None))], &Default::default());
        assert!(said.contains("#fedcba") && said.contains("marks color"), "{said}");
        let unshared = LayerBase { shared: false, series: Vec::new(), known: Vec::new() };
        let error = layer_inks(&[with_palette(&layer_palette, ask("z", None, LayerColor::None))], &unshared, (&palette, &[]), &[], &Default::default(), "#fill", "c").unwrap_err();
        let said = error.message().unwrap();
        assert!(said.contains("categorical palette") && said.contains("number") && !said.contains("category[N]"), "{said}");
        let gradient = LayerColor::Gradient(Gradient { scale: crate::color_scale::ContinuousColor::blues(1.0, 2.0), series: vec![("1".into(), "#lo".into())], unscaled: false });
        let said = refused(&[with_palette(&layer_palette, ask("z", None, gradient))], &Default::default());
        assert!(said.contains("number color"), "{said}");
    }

    #[test]
    fn a_layer_palette_paints_an_unbaked_layers_values_by_the_slot_the_scale_holds() {
        let palette = strings(&["#a", "#b", "#c"]);
        let base = LayerBase { shared: true, series: vec![("east".into(), "#c".into())], known: Vec::new() };
        let unbaked = |values: &[&str]| LayerColor::Values { field: "g".into(), values: strings(values), unscaled: false, unbaked: true };
        let inks = layer_inks(&[with_palette(&["#x", "#y", "#z"], ask("z", None, unbaked(&["east"])))], &base, (&palette, &[]), &[], &Default::default(), "#fill", "c").unwrap();
        assert_eq!(inks[0].series, [("east".to_string(), "#z".to_string())]);
        let error = layer_inks(&[with_palette(&["#x"], ask("z", None, unbaked(&["west"])))], &base, (&palette, &[]), &[], &Default::default(), "#fill", "c").unwrap_err();
        assert_eq!(error.code, diagnostic::codes::ERR_LAYER_STYLE_INVALID.id);
    }

    fn series(name: &str, hex: &str) -> crate::bound::Series {
        let fill = color::parse_css_color(hex).unwrap();
        crate::bound::Series { key: crate::bound::SeriesKey::Layer(name.to_string()), display: name.to_string(), slot: 0, rung: None, paint: crate::bound::Paint::Solid(fill), ink: fill, authored: None, gray: false }
    }

    fn claimant(name: &str, ink: LayerInk, legend: bool) -> Claimant {
        Claimant { name: name.to_string(), ink, legend, paletted: false }
    }

    /// The scale dedupes a repeated name onto its first entry, keeps a declining layer's marks off the legend, and
    /// refuses a repeat over a color-split base, whose legend rows it would merge.
    #[test]
    fn layers_claim_series_and_legend_entries_on_the_shared_scale() {
        let ink = |hex: &str| LayerInk { ink: Some(hex.to_string()), series: Vec::new(), unscaled: false, gradient: false, panels: Vec::new(), gray: false };
        let base_entry = || vec![crate::bound::LegendEntry { series: 0, label: "y".to_string() }];
        let claimed = claim(vec![series("y", "#111111")], base_entry(), false, false, &[claimant("z", ink("#222222"), true), claimant("w", ink("#333333"), false)], "#ffffff", None).unwrap();
        assert_eq!(claimed.layers, [LayerSeries::One(1), LayerSeries::One(2)]);
        assert_eq!(claimed.entries.iter().map(|e| e.label.as_str()).collect::<Vec<_>>(), ["y", "z"]);
        let repeat = claim(vec![series("y", "#111111")], base_entry(), false, false, &[claimant("y", ink("#111111"), true), claimant("y", ink("#444444"), true)], "#ffffff", None).unwrap();
        assert_eq!(repeat.layers, [LayerSeries::One(0), LayerSeries::One(1)]);
        assert_eq!(repeat.entries.len(), 1);
        let split = LayerInk { ink: None, series: vec![("y".into(), "#111111".into()), ("v".into(), "#555555".into())], unscaled: false, gradient: false, panels: Vec::new(), gray: false };
        let by_value = claim(vec![series("y", "#111111")], base_entry(), true, false, &[claimant("z", split, true)], "#ffffff", None).unwrap();
        assert_eq!(by_value.layers, [LayerSeries::ByValue { values: vec![("y".into(), 0), ("v".into(), 1)], unscaled: None, gradient: false }]);
        // A null color is a series of its own with a clear paint, listed in no legend.
        let nulled = LayerInk { ink: None, series: vec![("v".into(), "#555555".into())], unscaled: true, gradient: false, panels: Vec::new(), gray: false };
        let unscaled = claim(vec![series("y", "#111111")], base_entry(), false, false, &[claimant("z", nulled, true)], "#ffffff", None).unwrap();
        assert_eq!(unscaled.layers, [LayerSeries::ByValue { values: vec![("v".into(), 1)], unscaled: Some(2), gradient: false }]);
        assert_eq!(unscaled.series[2].paint, crate::bound::Paint::Solid(UNSCALED_RGBA));
        assert_eq!(unscaled.entries.iter().map(|e| e.label.as_str()).collect::<Vec<_>>(), ["y", "v"]);
        let error = claim(vec![series("y", "#111111")], base_entry(), true, false, &[claimant("y", ink("#222222"), true)], "#ffffff", None).unwrap_err();
        assert_eq!(error.code, diagnostic::codes::ERR_LAYER_LABEL_COLLISION.id);
    }

    #[test]
    fn merged_axis_title_joins_each_distinct_title_once_in_layer_order() {
        let layers = ["z", "y", "w"].map(String::from);
        assert_eq!(merged_axis_title("y".to_string(), false, layers), "y, z, w");
        assert_eq!(merged_axis_title("y".to_string(), false, []), "y");
    }

    #[test]
    fn an_authored_y_label_is_the_whole_shared_axis_title() {
        let layers = ["Fitted".to_string()];
        assert_eq!(merged_axis_title("My Y title".to_string(), true, layers), "My Y title");
    }
}
