//! Heatmap: a grid of cells over a nominal x and y, each filled by its row's color. The engine's laws composed:
//! both axes are bands in first-appearance order, and a
//! cell's hover is its two headers over `color title: value` (`heatmap_aria_label`). A numeric color paints a
//! gradient: a row whose color is no finite number leaves the grid (`drop_invalid_color_rows`: Vega-Lite filters
//! it before any scale reads it; a null one stays when the scale authors a `null_color`, and is painted in it), and the color scale and its legend ladder come from `color_scale::heatmap_ladder`.
//! A text color is a category (`color_categories`): Vega's ascending domain (`rows::category_domain`), each entry
//! the fill [`series_colors`] gives it, a board category-color scale's slot where the board seats the field.
//! A cell's link is the chart's `link` (or the host's automatic one) with `{{ x }}`, `{{ y }}` and `{{ color }}` read
//! from the row's own cells, a date band's or a date color's as its date (`links::row_link`).
//! A wide `y: [a, b]` is a long fold (`fold_wide_y`): the y band is each row's measure value and the measure's label
//! colors the cell.
//! A matched `style.conditional` rule paints its cells and x labels through `mark_conditional`.
//! `marks.rect.labels` prints each cell's value (the color measure in the labels' format over the tooltip's, a category's name, a date as
//! the legend spells it, or the `labels.field` cell) as [`HeatCell::label`]; layout fits it into its cell and picks the ink. An anchor list
//! is refused.
//!
//! `multiples:` splits the rows into panels (`plot::facets`) on the shared bands and color scale, as the engine's
//! facet composite does (`heatmap_facet.rs::render_facet`). The engine narrows a panel's own bands when it holds a
//! proper subset of them (x for a columns-only facet, y when the extra axis is
//! affordable), a decision that reads the card's width, so the bind hands layout each panel's own bands (`Narrowing`) and
//! the cells keep their indices into the chart's.
//!
//! Binds a heatmap to [`bound::Family::Heatmap`]; no rows is [`bound::Cartesian::NoData`] in the chart's frame.

use crate::context::Context;
use std::borrow::Cow;
use std::collections::HashMap;

use board_model::board::Board;
use board_model::chart::conditional_formatting::Predicate;
use board_model::chart::{ColorColumn, Columns, HeatmapChart};
use board_model::style::axis::AxisLabelFontConditional;
use board_model::style::heatmap::HeatmapChartStyleConditional;
use board_model::style::marks::{labels_drawn, FontStyleConditional, LabelVisible};
use board_model::ids::ChartId;
use crate::style::axis::{AxisLadder, AxisName, TicksShown};
use column_types::{ColumnTypes, Dataset};
use board_model::primitives::LinkOpen;
use board_model::style::legend::{LegendAlign, LegendDirection, LegendEdge};
use diagnostic::{diag, Diagnostic};
use model_core::{Engine, Tri};
use serde_json::{Map, Value};

use crate::bound::{self, AuthoredLegend, CellLabel, CellLabelFace, Dimension, Failure, HeatCell, HeatColoring, Heatmap, LabelText, PanelId, Tooltip, TooltipEntry, TooltipHeader};
use crate::category_colors::{scale_for, series_colors, CategoryColorScale};
use crate::channels::style_gradient;
use d3rs::calendar::MS_PER_DAY;
use crate::color_scale::{heatmap_ladder, ContinuousColor, ScaleTarget};
use crate::legend_numerals::{column_key_format, legend_numerals};
use crate::column_kind::{field_channel, ChannelType, Role};
use crate::decode::decode;
use crate::plot::facets;
use crate::multiples::some_panel_narrower;
use crate::derived::Placed;
use crate::mark_conditional::{self, MarkPatch, Rule};
use crate::legend::legend_order;
use crate::legend_position::{decide, placed_edge, Placement};
use crate::families::cartesian::{self, Prelude};
use crate::plot::time::MAX_ORDINAL_BUCKETS;
use crate::formats::{hover_register, Notation, authored_over, resolve_format_parts, column_format, AuthoredFormat, Kind, Tiers};
use crate::pie::field_display_text;
use crate::rows::{category_domain, dimension_sort_domain, first_appearance, row_num, row_str, ChartSort, SortAggregate, NULL_CATEGORY};
use crate::run::RunResult;
use crate::plot::wide::WideY;
use crate::wide::{unfold_wide_dataset, WIDE_KEY_FIELD, WIDE_LABEL_FIELD};
use crate::value_labels::{field_is_text, field_text};
use crate::links::{LinkField, LinkFields, LinkText};
use crate::temporal::{date_cell_day, date_color_extent, infer_vega_type, is_clock_time, normalize_labeled_temporal, tooltip_header_date, TimeUnit, VegaType};
use crate::time_axis::Dates;
use crate::time_format::AuthoredTimeFormat;
use crate::x_type::{parse_date, resolve_cartesian_x_type, Grain, XAxis};

/// The color column a colorless heatmap stands for: no row holds it, and nothing reads it.
const FLAT_COLOR: &str = "\u{0}flat";

/// The long fold of a wide `y:` list (`fold_wide_y`): a row per measure value, the measure's raw name in its key field and
/// its label, from `field_labels`, in its label field.
fn fold_wide(chart: &str, source: &Dataset, measures: &[String], field_labels: &HashMap<String, String>) -> Result<Dataset, Diagnostic> {
    let labels = WideY { chart, measures, field_labels, dimension: None }.check()?.labels;
    let mut folded = unfold_wide_dataset(source, measures, measures, None).map_err(Diagnostic::refused)?;
    let rows: Vec<_> = folded
        .rows
        .iter()
        .map(|row| {
            let mut row = row.clone();
            let label = labels[&row_str(&row, WIDE_KEY_FIELD)].clone();
            row.insert(WIDE_LABEL_FIELD.to_string(), Value::String(label));
            row
        })
        .collect();
    folded.rows = rows.into();
    Ok(folded)
}

/// `drop_invalid_color_rows`: whether a gradient row stays on the grid. Its color is a finite number, a row Vega-Lite keeps, or
/// a null the scale paints (`null_painted`: the author gave it a `null_color`).
pub fn keeps_gradient_row(row: &Map<String, Value>, field: &str, null_painted: bool) -> bool {
    row_num(row, field).is_some_and(f64::is_finite) || (null_painted && row.get(field).is_none_or(Value::is_null))
}

impl Rule for HeatmapChartStyleConditional {
    fn predicate(&self) -> &Predicate {
        &self.predicate
    }

    fn predicate_mut(&mut self) -> &mut Predicate {
        &mut self.predicate
    }

    fn text_font(&self) -> Option<&FontStyleConditional> {
        self.marks.as_ref()?.text.as_ref()?.font.as_ref()
    }

    fn axis_font(&self) -> Option<&AxisLabelFontConditional> {
        self.axis_x.as_ref()?.labels.as_ref()?.font.as_ref()
    }

    fn leaves(&self) -> Vec<&'static str> {
        let rect = self.marks.as_ref().and_then(|marks| marks.rect.as_ref());
        let stroke = rect.and_then(|rect| rect.stroke.as_ref());
        [
            (rect.is_some_and(|rect| rect.color.is_some()), "marks.rect.color"),
            (rect.is_some_and(|rect| rect.opacity.is_some()), "marks.rect.opacity"),
            (stroke.is_some_and(|stroke| stroke.color.is_some()), "marks.rect.stroke.color"),
            (stroke.is_some_and(|stroke| stroke.width.is_some()), "marks.rect.stroke.width"),
            (stroke.is_some_and(|stroke| stroke.dasharray.is_some()), "marks.rect.stroke.dasharray"),
        ]
        .into_iter()
        .filter_map(|(set, leaf)| set.then_some(leaf))
        .collect()
    }

    fn paint(&self, patch: &mut MarkPatch) {
        let Some(rect) = self.marks.as_ref().and_then(|marks| marks.rect.as_ref()) else { return };
        patch.color = rect.color.as_ref().map(|color| color.as_str().to_string()).or(patch.color.take());
        patch.opacity = rect.opacity.as_ref().map(|opacity| opacity.get()).or(patch.opacity);
        if let Some(stroke) = &rect.stroke {
            patch.stroke = stroke.color.as_ref().map(|color| color.as_str().to_string()).or(patch.stroke.take());
            patch.stroke_width = stroke.width.as_ref().map(|width| width.get()).or(patch.stroke_width);
        }
    }
}

/// Whether some panel holds fewer of `field`'s bands than the chart does: the rows are those of the query as authored,
/// whatever their color.
fn narrows(panels: &[facets::Panel], rows: &[Map<String, Value>], field: &str) -> bool {
    some_panel_narrower(panels.iter().map(|panel| panel.rows.iter().map(|&at| row_str(&rows[at], field)).filter(|band| !band.is_empty()).collect()))
}

/// The rows of a heatmap dimension, the calendar grain they sit on, and each row's index among the rows given
/// (the sort only permutes).
type DateRows = (Vec<Map<String, Value>>, Option<TimeUnit>, Vec<usize>);

/// A heatmap dimension's rows as the engine's emitter hands them to the band
/// scale (`canonicalize_cartesian_x_data`), and the calendar grain
/// `resolve_cartesian_x_type` gives it. A labeled bucket ("2024-Q1") becomes
/// its ISO date. Under a calendar grain a date-time collapses to its date and
/// an x sorts ascending whatever the query order (`sort=True` for x only; a
/// y keeps the query's order). A y without a calendar grain keeps its rows
/// untouched, as the emitter only canonicalizes a dated y; an authored grain
/// over a column no date reads gives no ladder either.
pub fn date_dimension(context: &Context,
    types: &ColumnTypes,
    rows: &[Map<String, Value>],
    field: &str,
    axis: &XAxis,
    is_x: bool,
) -> Result<DateRows, String> {
    let law = |rows: &[Map<String, Value>]| resolve_cartesian_x_type(context, types, rows, field, axis, "heatmap", false, &[]);
    let normalized = if is_x { normalize_labeled_temporal(types, rows, field)? } else { Cow::Borrowed(rows) };
    let resolution = law(&normalized)?;
    let identity = || (0..rows.len()).collect::<Vec<_>>();
    let Grain::Calendar(tu) = resolution.grain else { return Ok((normalized.into_owned(), None, identity())) };
    if !matches!(resolution.from_data, VegaType::Temporal | VegaType::Ordinal) {
        return Ok((normalized.into_owned(), None, identity()));
    }
    let mut rows = if is_x { normalized.into_owned() } else { normalize_labeled_temporal(types, &normalized, field)?.into_owned() };
    let mut order = identity();
    if infer_vega_type(types, &rows, field)? == VegaType::Temporal {
        for row in &mut rows {
            if let Some(((y, m, d), _)) = row.get(field).and_then(Value::as_str).and_then(|text| parse_date(context, text)) {
                row.insert(field.to_string(), Value::String(format!("{y:04}-{m:02}-{d:02}")));
            }
        }
        if is_x {
            // `canonicalize_and_sort_ordinal_x` sorts on `str(value)`, so a null sorts as "None", after every date.
            order.sort_by_key(|&at| match rows[at].get(field) {
                None | Some(Value::Null) => "None".to_string(),
                Some(_) => row_str(&rows[at], field),
            });
            rows = order.iter().map(|&at| rows[at].clone()).collect();
        }
    }
    Ok((rows, Some(tu), order))
}

/// The face the cells' value labels paint in (`CellMarks::of`, `value_label_face`) and the font color the author set on them. A
/// font the author sets is whole (the model refuses a partial one, as the engine's does) and paints as set; with none the labels
/// take the text mark's family and size, the regular weight and no slant or ink of their own. The offsets are as authored.
fn cell_label_face(chart: &HeatmapChart, placed: &Placed<'_>) -> Result<(CellLabelFace, Option<String>), Diagnostic> {
    let labels = &chart.style.marks.rect.labels;
    let offset = |pixels: &Engine<i32, board_model::rule::Auto>| match pixels {
        Engine::Value(pixels) => f64::from(*pixels),
        Engine::Rule(_) => 0.0,
    };
    let (dx, dy) = (offset(&labels.base.dx), offset(&labels.base.dy));
    // A chart's own font is merged onto the board's straight, so its family stays as written, without the emoji family the cascade
    // stacks into the tiers' own.
    let written = match placed.own.charts.heatmap.marks.rect.labels.font.as_ref() {
        Tri::Value(own) => {
            let extends = match own.extends.as_ref() { Tri::Value(name) => Some(name), Tri::Null | Tri::Unset => None };
            let named = crate::conditional::named_font(extends, &placed.style.fonts, "style.marks.rect.labels.font")?;
            let bare = |family: &board_model::facet::FontFamily| match board_model::style::font::hook::emoji_family(&placed.scope().font.emoji) {
                Some(emoji) => board_model::style::font::hook::without_emoji(emoji, family.as_ref()),
                None => family.as_ref().to_string(),
            };
            own.family.as_ref().map(|family| family.as_ref().to_string()).or_else(|| named.and_then(|named| named.family.as_ref()).map(bare))
        }
        Tri::Null | Tri::Unset => None,
    };
    let neutral = placed.label_ink()?;
    Ok(match &labels.font {
        Some(font) => (
            CellLabelFace { family: written.unwrap_or_else(|| font.family.as_ref().to_string()), size: font.size, weight: crate::table::css_weight(&font.weight), slant: Some(font.style.as_str().to_string()), dx, dy, neutral },
            Some(font.color.as_str().to_string()),
        ),
        None => {
            let text = &placed.style.charts.marks.text.font;
            (CellLabelFace { family: text.family.as_ref().to_string(), size: text.size, weight: crate::table::css_weight(&text.weight), slant: None, dx, dy, neutral }, None)
        }
    })
}

/// What a heatmap's `tints`, `strip_key` and `label_divides` cannot draw: the chart's coded error, raised by bind when the author
/// set the look (`Placed::authored`). A look only the theme sets stays off.
#[derive(Debug, Clone, Copy)]
pub enum Unsupported {
    LabelDividesDateX,
    LabelDividesMultiples,
    StripKeyNonNumericColor,
    StripKeyWithoutRamp,
    StripKeyHuedRamp,
    StripKeyMultiples,
    TintsWithoutRamp,
}

impl Unsupported {
    pub fn raised(self, chart_id: &str) -> Diagnostic {
        match self {
            Self::LabelDividesDateX => diag::err_heatmap_label_divides_unsupported(chart_id, "on a date x axis, which draws its own calendar ladder"),
            Self::LabelDividesMultiples => diag::err_heatmap_label_divides_unsupported(chart_id, "on small multiples"),
            Self::StripKeyNonNumericColor => diag::err_heatmap_strip_key_unsupported(chart_id, "on a color that is not numeric", "color by a column that holds numbers"),
            Self::StripKeyWithoutRamp => diag::err_heatmap_strip_key_unsupported(chart_id, "without a sequential pattern ramp", "set `tints` over a sequential `style.pattern` ramp"),
            Self::StripKeyHuedRamp => diag::err_heatmap_strip_key_unsupported(chart_id, "on a ramp a `color:` channel hues, which has no single ink to key", "drop `color:` from the pattern ramp"),
            Self::StripKeyMultiples => diag::err_heatmap_strip_key_unsupported(chart_id, "on small multiples", "remove `multiples:`"),
            Self::TintsWithoutRamp => diag::err_heatmap_tints_no_ramp(chart_id),
        }
    }
}

/// `chart` bound over its run, in the style of the board body that places it.
pub fn bind(id: &ChartId, chart: &HeatmapChart, board: &Board, run: &RunResult, placed: &Placed<'_>, scales: &[CategoryColorScale]) -> Result<bound::Chart, Diagnostic> {
    let context = placed.context;
    let title = placed.chart_text(context, id, chart.cartesian.shared.title.as_ref(), run)?;
    let subtitle = placed.chart_text(context, id, chart.cartesian.shared.subtitle.as_ref(), run)?;
    // A wide `y: [a, b]` is a long fold: the y band is each row's measure value, and the measure's label colors the cell on a
    // categorical scale, whatever `color:` says (`fold_wide_y`).
    let measures: Option<Vec<String>> = match &chart.cartesian.y {
        Some(Columns::Many(measures)) => Some(measures.iter().map(|measure| measure.as_str().to_string()).collect()),
        _ => None,
    };
    let mut p = match &measures {
        Some(measures) => Prelude::wide(&chart.cartesian, board, ChannelType::Nominal, ChannelType::Nominal, measures, placed)?,
        None => Prelude::of(&chart.cartesian, board, ChannelType::Nominal, ChannelType::Nominal, placed)?,
    };
    let failed = |diagnostic: Diagnostic| bound::Chart { title: None, subtitle: None, frame: None, family: Err(Failure { chart: id.clone(), diagnostic: diagnostic.with_sink_param("chart_id", placed.public_id.into()), table: None }) };
    let (mut tints, mut strip_key, mut label_divides) = (chart.style.tints == Some(true), chart.style.strip_key == Some(true), chart.style.label_divides == Some(true));
    // A look this chart cannot draw is its error when the author set it; a theme's stays off.
    let cannot = |look: &str, why: Unsupported| placed.authored(look).then(|| failed(why.raised(placed.public_id)));
    // A faceted heatmap draws the side key, and centers its x labels on their cells.
    if chart.cartesian.multiples.is_some() {
        if strip_key {
            if let Some(error) = cannot("strip_key", Unsupported::StripKeyMultiples) {
                return Ok(error);
            }
            strip_key = false;
        }
        if label_divides {
            if let Some(error) = cannot("label_divides", Unsupported::LabelDividesMultiples) {
                return Ok(error);
            }
            label_divides = false;
        }
    }
    // `CellMarks::of` refuses anchors: a heatmap's cells are not a series' marks.
    let labels = &chart.style.marks.rect.labels;
    let authored = labels_drawn(&labels.base.visible);
    let labels_xray = (p.style.charts.hover_emphasis.details.visible && !authored).then_some(run.env.page_runtime);
    let drawn = authored || labels_xray.is_some();
    if let Engine::Value(LabelVisible::Anchors(_)) = &labels.base.visible {
        return Err(diag::err_labels_anchor_unsupported(placed.public_id, format!("charts.{}.style.marks.rect.labels.visible", placed.public_id), "a heatmap"));
    }
    p.reject_unfitted_open_domain()?;
    // Both axes read as nominal, a date band included, so an affixed format on either is rejected at
    // resolve: before the rules, the rows and the render-time x gates.
    cartesian::check_text_axis_affix(&p.x_ladder, p.formats(context), placed.public_id, "axis_x")?;
    cartesian::check_text_axis_affix(&p.y_ladder, p.formats(context), placed.public_id, "axis_y")?;
    // A pattern with no `color:` is the cells' value: the same column, drawn in one color.
    let authored_color = if measures.is_some() { Some(WIDE_LABEL_FIELD) } else { chart.cartesian.color.as_ref().map(ColorColumn::as_str) };
    let pattern_field = chart.pattern.pattern.as_ref().map(|column| column.as_str());
    // A heatmap with neither paints every cell in one fill: one category, no legend and no hover value (`FLAT_COLOR`).
    let flat = authored_color.or(pattern_field).is_none();
    let color_field = authored_color.or(pattern_field).unwrap_or(FLAT_COLOR);
    let source_dataset = cartesian::dataset(id, &chart.cartesian, run)?;
    let folded;
    let dataset = match &measures {
        Some(measures) => {
            folded = match fold_wide(placed.public_id, source_dataset, measures, &chart.cartesian.labels.field_labels.clone().into_iter().collect()) {
                Ok(folded) => folded,
                Err(error) if error.code == diagnostic::codes::ERR_FIELD_LABELS_WIDE_COLLISION.id => {
                    let diagnostic = error.with_sink_param("chart_id", placed.public_id.into());
                    return Ok(bound::Chart { title: None, subtitle: None, frame: None, family: Err(Failure { chart: id.clone(), diagnostic, table: None }) });
                }
                Err(error) => return Err(error),
            };
            &folded
        }
        None => source_dataset,
    };
    let derived = placed.derive()?;
    // The rules resolve over the query's rows before anything else reads them.
    let rules = match mark_conditional::resolve("heatmap", placed.public_id, &chart.style.conditional, dataset, &placed.style.fonts, &[]) {
        Ok(rules) => rules,
        Err(diagnostic) => return Ok(bound::Chart { title: None, subtitle: None, frame: None, family: Err(Failure { chart: id.clone(), diagnostic: diagnostic.with_sink_param("chart_id", placed.public_id.into()), table: None }) }),
    };
    let multiples = chart.cartesian.multiples.as_ref();
    // `no_results::nothing_to_plot`: a heatmap whose color column holds no value is the quiet card, decided before the gradient raises
    // `ERR-HEATMAP-COLOR-NO-VALUES`; a column the rows lack is no such card, the family refuses it by name.
    let color_held = |field: &str| dataset.rows.iter().any(|row| row.contains_key(field));
    let color_empty = authored_color.or(pattern_field).filter(|_| measures.is_none()).is_some_and(|field| color_held(field) && dataset.rows.iter().all(|row| row.get(field).is_none_or(Value::is_null)));
    if dataset.rows.is_empty() || color_empty {
        return Ok(cartesian::no_data(derived, placed.public_id, run, title, subtitle));
    }
    let is_dated = |field: &str| -> Result<bool, Diagnostic> {
        Ok(field_channel(&dataset.schema, &dataset.rows, field, Role::Dimension)? == ChannelType::Temporal
            || matches!(infer_vega_type(&dataset.schema, &dataset.rows, field).map_err(Diagnostic::refused)?, VegaType::Temporal | VegaType::Ordinal))
    };
    cartesian::check_x(placed, &p, "heatmap", false, (authored_color, None), measures.as_deref().unwrap_or(&[]), dataset)?;
    let x_fiscal = p.x_ladder.fiscal_start(context);
    let law_axis = XAxis { time_unit: None, authored_type: None, raw_type: None, fill: None, fiscal_year_start_month: x_fiscal.map_or(1, crate::bound::Month::get), max_ordinal_buckets: MAX_ORDINAL_BUCKETS };
    let y_law_axis = XAxis { time_unit: None, authored_type: None, raw_type: None, fill: None, fiscal_year_start_month: 1, max_ordinal_buckets: MAX_ORDINAL_BUCKETS };
    // A date column no calendar grain names is a plain band, its rows as they came.
    let (source, x_grain, source_of) = if is_dated(p.x_field)? {
        let (rows, grain, order) = date_dimension(context, &dataset.schema, &dataset.rows, p.x_field, &law_axis, true).map_err(Diagnostic::refused)?;
        (Cow::Owned(rows), grain, order)
    } else {
        (Cow::Borrowed(dataset.rows.as_slice()), None, (0..dataset.rows.len()).collect())
    };
    // A date y keeps the query's order: only an x sorts (`canonicalize_and_sort_ordinal_x`).
    let (source, y_grain) = if is_dated(p.y_field)? {
        let (rows, grain, _) = date_dimension(context, &dataset.schema, &source, p.y_field, &y_law_axis, false).map_err(Diagnostic::refused)?;
        (Cow::Owned(rows), grain)
    } else {
        (source, None)
    };
    // An authored time format prints every label of a date band axis; the x gates have already raised a number one
    // (`ERR-LABEL-FORMAT-AXIS-MISMATCH`).
    let time_format = |ladder: &AxisLadder, grain: Option<TimeUnit>| -> Result<Option<String>, Diagnostic> {
        let (Some(_), Some(authored)) = (grain, ladder.labels_format()) else { return Ok(None) };
        let resolved = resolve_format_parts(&authored, p.formats(context))?;
        let parsed = AuthoredTimeFormat::parse(context, "heatmap", Some(&resolved.spec)).map_err(diag::err_internal)?;
        parsed.ok_or_else(|| diag::err_internal("the x gates pass a heatmap's date axis no number format"))?;
        Ok(Some(resolved.spec))
    };
    // The ghost relabels the shared y scale, which is categorical on a heatmap, so a number format can only read numeric-looking categories (`mirror_format`).
    if let Some(board_model::style::axis::AxisMirror::Relabel(relabel)) = p.y_ladder.mirror() {
        let spec = crate::formats::authored_over(&[relabel.format.as_ref()]).and_then(|authored| authored.spec);
        let remedy = format!("axis_y.mirror.format relabels the shared y-scale on the opposite edge, and that scale is categorical here \u{2014} it can't carry a number format. {}", crate::x_errors::HEATMAP_FORMAT_REMEDY);
        crate::x_errors::gate_label_format(context, spec.as_deref(), "axis_y.mirror.format", p.y_field, crate::temporal::VegaType::Nominal, &source, Some(remedy.as_str()))?;
    }
    let (x_format, y_format) = (time_format(&p.x_ladder, x_grain)?, time_format(&p.y_ladder, y_grain)?);
    // A date band axis skips the board's `axis_band` and stays on its `axis` voice.
    for (axis, dated) in [(AxisName::X, x_grain.is_some()), (AxisName::Y, y_grain.is_some())] {
        if dated {
            let ladder = AxisLadder::new(axis, ChannelType::Nominal, &p.tiers, None, true)?;
            match axis {
                AxisName::X => p.x_ladder = ladder,
                AxisName::Y => p.y_ladder = ladder,
            }
        }
    }
    // A faceted heatmap's y axis labels never read `labels.visible`, though its caption does.
    let y_parts_authored_off = chart.cartesian.multiples.is_some() && p.y_ladder.labels_visible() == Some(&Engine::Value(false)) && p.y_ladder.ticks_shown() == Some(TicksShown::No);
    if chart.cartesian.multiples.is_some() {
        p.y_ladder = p.y_ladder.ignoring_visibility();
    }
    // An authored gradient makes the channel a continuous scale over the column's numbers whatever its type.
    let gradient = style_gradient(placed.chart, placed.own);
    let vega_type = if flat { VegaType::Nominal } else if gradient.is_some() { VegaType::Quantitative } else { infer_vega_type(&dataset.schema, &dataset.rows, color_field).map_err(Diagnostic::refused)? };
    let categorical = matches!(vega_type, VegaType::Nominal | VegaType::Ordinal);
    let dated = vega_type == VegaType::Temporal;
    // Only a numeric color reads its column's declared format (legend, hover, cell labels); a category's or date's keeps the dataset gate's refusal.
    let query = crate::hoisted(chart.cartesian.shared.base.query.as_ref())?;
    let declared_color = if vega_type == VegaType::Quantitative { crate::kpi::declared_column_format(board, query, &[color_field], p.formats(context), false)? } else { None };
    if vega_type != VegaType::Quantitative {
        cartesian::dataset(id, &chart.cartesian, run)?;
    }
    // `resolve_pattern`, ahead of which the engine refuses a date column (it has no pattern scale), then the palette every
    // series paints in the pattern's one ink (`inked_palette`).
    // A date color's labels read as the legend spells its dates, which no number format reshapes.
    let date_color = !flat && field_channel(&dataset.schema, &dataset.rows, color_field, Role::Dimension).is_ok_and(|channel| channel == ChannelType::Temporal);
    if authored && date_color && labels.base.format.is_some() {
        let text = format!("ValueError: style.marks.rect.labels.format does not apply to the date color {}: its labels print as the legend spells its dates.", pyrepr::py_str_repr(color_field));
        return Ok(failed(Diagnostic::raised_by_resolve(text)));
    }
    // `tints` over a numeric color with no `pattern:` of its own tints that color's own ramp (`tinted_field`), which `color:` never names for a pattern.
    let tinted = tints && pattern_field.is_none() && measures.is_none() && authored_color.is_some_and(|field| matches!(infer_vega_type(&dataset.schema, &dataset.rows, field), Ok(VegaType::Quantitative)));
    let (pattern_source, pattern_color) = if tinted { (authored_color, None) } else { (pattern_field, authored_color) };
    // A color scale that names a diverging palette keeps its hinge under `tints`: its pattern is the theme's diverging ramp, drawn as textures.
    let diverging_ramp = tinted && crate::channels::style_gradient(placed.chart, placed.own).is_some_and(|gradient| crate::color_scale::scale_family(&gradient.palette) == Some("diverging"));
    let diverging_style;
    let pattern_style = if diverging_ramp {
        let palette = board_model::names::PatternPaletteName::try_from("pattern_diverging").map_err(diag::err_internal)?;
        // Three hatch steps below the hinge and three dots above, whatever step count the theme's palette or the board author.
        diverging_style = board_model::primitives::PatternStyle { palette: Some(palette), steps: Some(2 * crate::color_scale::DIVERGING_SIDE_STEPS as u32), ..placed.style.charts.heatmap.pattern.clone() };
        &diverging_style
    } else {
        &placed.style.charts.heatmap.pattern
    };
    // A theme that binds `palettes.fill_category` patterns a category color the chart authors no `pattern:` for (`identity_series`),
    // as a bar's: one ink tells categories apart only by motif.
    let axes: Vec<&str> = chart.cartesian.x.iter().map(|x| x.as_str()).chain(match &chart.cartesian.y {
        Some(Columns::One(y)) => Some(y.as_str()),
        _ => None,
    }).collect();
    let identity = if categorical && !flat { crate::pattern::identity_series(placed.style.palettes.contains_key(crate::pattern::FILL_CATEGORY), pattern_field, authored_color, &axes, false, 0) } else { None };
    let (style, local_ink, canvas) = (pattern_style, placed.own.charts.heatmap.pattern.color.as_ref(), cartesian::hex(derived.frame.canvas));
    let resolved = match (pattern_source, identity) {
        // A board that pins the color column's values in `category_patterns` patterns them where no theme identity does, as a bar's.
        (None, None) => match authored_color.filter(|_| categorical).map(|field| cartesian::pinned_pattern(placed, field, (style, local_ink), &canvas)).transpose() {
            Ok(pinned) => pinned.flatten().map(Ok),
            Err(error) => Some(Err(error)),
        },
        (Some(field), _) if dated => {
            let text = format!("ValueError: chart.pattern ({}) names a date column, which has no pattern scale: pattern a discrete or numeric column.", pyrepr::py_str_repr(field));
            return Ok(failed(Diagnostic::raised_by_resolve(text)));
        }
        (Some(field), _) => Some(cartesian::plane_pattern(placed, dataset, (field, pattern_color), (style, local_ink), &canvas)),
        (None, Some(series)) => Some(cartesian::identity_pattern(placed, Some(dataset), series, (style, local_ink), &canvas)),
    };
    let pattern = match resolved.transpose() {
        Ok(pattern) => pattern,
        Err(error) if crate::pattern::is_raised(&error) => return Ok(failed(error)),
        Err(error) => return Err(error),
    };
    if tints && pattern.is_none() {
        if let Some(error) = cannot("tints", Unsupported::TintsWithoutRamp) {
            return Ok(error);
        }
        tints = false;
    }
    // A theme's tints would flatten every motif of a category pattern to one tint.
    if tints && !placed.authored("tints") && pattern.as_ref().is_some_and(|pattern| pattern.resolved.scale == board_model::palette::PatternKind::Categorical) {
        tints = false;
    }
    if let Some(pattern) = &pattern {
        let ramp = pattern.resolved.scale != board_model::palette::PatternKind::Categorical;
        if categorical && ramp {
            return Err(diag::err_heatmap_pattern_color_mismatch(placed.public_id, pattern.resolved.field.as_str(), "a ramp scale needs a numeric color column"));
        }
        if !categorical && !dated && !ramp {
            return Err(diag::err_heatmap_pattern_color_mismatch(placed.public_id, pattern.resolved.field.as_str(), "a category scale needs a discrete color column"));
        }
    }
    let position = &derived.legend.position;
    // Under `multiples:` a color that names series rides one horizontal row above the panels
    // (`cartesian_series_naming`, ignoring an authored direction), unless the author moved the legend to another edge.
    let top_strip = multiples.is_some() && vega_type != VegaType::Quantitative && !flat && placed_edge(&position.edge).is_none_or(|edge| edge == LegendEdge::Top);
    let placement = decide(&position.edge, &position.leaves, top_strip, false);
    let Placement { align, overlay, .. } = placement;
    // The engine raises `ERR-LEGEND-ALIGN-UNSUPPORTED` here: a drawn legend slid along its edge has no single plot to slide in.
    if multiples.is_some() && !overlay && align == LegendAlign::Center && derived.key_visible {
        let diagnostic = diag::err_legend_align_unsupported(placed.public_id, "small multiples and endpoint-label rails have no single plot to align in").with_sink_param("source_path", format!("charts.{}", placed.public_id).into());
        return Ok(bound::Chart { title: None, subtitle: None, frame: None, family: Err(Failure { chart: id.clone(), diagnostic, table: None }) });
    }
    let authored_values = derived.legend.base.values.as_deref();
    let decoded;
    let partition = match multiples {
        Some(multiples) => {
            decoded = decode(context, dataset)?;
            facets::partition_rows(Some(multiples), &decoded, dataset, false, facets::view_width(placed.style, facets::ViewScale::Discrete))?
        }
        None => facets::partition(&dataset.rows, None)?,
    };
    // The panels a facet narrows hold their own bands: a columns-only facet
    // narrows x, and a y narrows when the extra axis fits the card, which only layout knows. A date x never narrows: its
    // panels line up bucket for bucket.
    let narrows_x = x_grain.is_none() && multiples.is_some_and(|multiples| multiples.rows.is_none() && narrows(&partition.panels, &dataset.rows, p.x_field));
    let narrows_y = multiples.is_some() && narrows(&partition.panels, &dataset.rows, p.y_field);
    // `source` is the rows a date x sorted; `source_of` names each one's row of the query, which the partition indexes.
    let mut query_panel = vec![PanelId(0); dataset.rows.len()];
    for (panel, held) in partition.panels.iter().enumerate() {
        for &row in &held.rows {
            query_panel[row] = PanelId(panel);
        }
    }
    let panel_of: Vec<PanelId> = source_of.iter().map(|&row| query_panel[row]).collect();
    // The scale's `null_color`: a gradient cell with no value is drawn in it, and with none authored leaves the grid.
    let null_fill: Option<String> = (vega_type == VegaType::Quantitative)
        .then(|| chart.style.cartesian.painted.color.base.gradient.as_ref().and_then(|config| config.rest.null_color.as_ref()).map(|color| color.as_str().to_string()))
        .flatten();
    // Every row paints a category; a numeric color keeps the rows whose number is finite, and the null ones when the scale paints them.
    let kept: Vec<(usize, &Map<String, Value>)> = source
        .iter()
        .enumerate()
        .filter(|(_, row)| match vega_type {
            VegaType::Nominal | VegaType::Ordinal => true,
            VegaType::Temporal => row.get(color_field).and_then(date_cell_day).is_some(),
            VegaType::Quantitative => keeps_gradient_row(row, color_field, null_fill.is_some()),
        })
        .collect();
    let rows: Vec<&Map<String, Value>> = kept.iter().map(|&(_, row)| row).collect();
    // An authored `sort:` ranks each category band by its least `by` value, nothing authored keeps first appearance; a date band always keeps its calendar.
    let sort = chart.cartesian.sort.as_ref().map(ChartSort::from);
    if let (Some(sort), Some(_), Some(_)) = (&sort, x_grain, y_grain) {
        return Ok(failed(diag::err_heatmap_sort_date_axes(sort.by.as_str(), p.x_field, p.y_field)));
    }
    let (x_sort, y_sort) = (sort.as_ref().filter(|_| x_grain.is_none()), sort.as_ref().filter(|_| y_grain.is_none()));
    let owned: Vec<Map<String, Value>> = rows.iter().map(|&row| row.clone()).collect();
    let band_domain = |field: &str, sort: Option<&ChartSort>| dimension_sort_domain(&owned, field, first_appearance(rows.iter().copied(), field), sort, SortAggregate::Min, "heatmap").map_err(Diagnostic::refused);
    let domains = [band_domain(p.x_field, x_sort)?, band_domain(p.y_field, y_sort)?];
    let values: Vec<f64> = dataset.rows.iter().filter_map(|row| row_num(row, color_field)).collect();
    let board_format = AuthoredFormat::named(p.style.charts.tooltip.format.as_str());
    let format = column_format(Kind::Number, Tiers { own: declared_color.is_none().then_some(&board_format), column: declared_color.as_ref(), ..Tiers::default() }, p.formats(context), None, Some(hover_register(1)), &values)?;
    // `reject_native(tooltip_format)`: a native formatter has no d3 spec the legend, hover or cell labels could print with.
    if d3rs::predefined_formats::PREDEFINED_NATIVE.contains(&format.spec.as_str()) {
        return Ok(failed(diag::err_format_native_in_chart_slot(format.spec.clone(), "style.tooltip.format", crate::formats::non_native_names())));
    }
    let written = crate::rows::recorded_places(&dataset.cell_text, &[color_field]);
    let cell_format = placed.recorded_hover(format.clone(), written);
    // An authored `labels.format` resolves over the color values, else the labels take the tooltip's
    // format, a house percent trimming its trailing zero.
    let label_format = match (drawn, labels.base.format.as_ref().filter(|_| !date_color)) {
        (false, _) => None,
        (true, Some(spec)) => {
            let own = authored_over(&[Tri::Value(spec)]).expect("a set `format:` reads as a format");
            Some(column_format(Kind::Number, Tiers { own: Some(&own), ..Tiers::default() }, p.formats(context), None, Some(Notation::Narrative), &values)?.recorded(written))
        }
        (true, None) => Some(cell_format.trimmed_house_percent().unwrap_or_else(|| cell_format.clone()).with_register(Notation::Narrative)),
    };
    let (label_face, label_ink) = match drawn.then(|| cell_label_face(chart, placed)).transpose()? {
        Some((face, ink)) => (Some(face), ink),
        None => (None, None),
    };
    let label_is_text = labels.base.field.as_deref().is_some_and(|field| field_is_text(rows.iter().copied(), field));
    let mut date_aware = false;
    let mut null_entry = None;
    let mut palette_len = 0;
    let mut heat_slots = Vec::new();
    let mut legend_order_of = Vec::new();
    let mut wrap_entries = Vec::new();
    let mut unresolved = None;
    let (coloring, gradient_labels, key_format) = if categorical {
        let (domain, null_is_js) = if flat { (vec![String::new()], false) } else { category_domain(&source, color_field) };
        null_entry = Some(null_is_js);
        let mut slots = Vec::new();
        let fills = if flat {
            slots = vec![0];
            // The rect's authored paint, else the effective categorical palette's first color.
            let painted = match &placed.own.charts.heatmap.marks.rect.color {
                Some(Engine::Value(color)) => Some(color.as_str().to_string()),
                Some(Engine::Rule(_)) | None => None,
            };
            match painted {
                Some(fill) => vec![fill],
                None => {
                    let effective = crate::effective_palette(&placed.own.charts.heatmap.cartesian.painted.color.categorical, |own| own.palette.as_ref(), p.style)?;
                    vec![effective.into_iter().next().ok_or_else(|| diag::err_internal("a colorless heatmap's effective palette holds a color"))?]
                }
            }
        } else if vega_type == VegaType::Ordinal && pattern.is_none() {
            // A date-like column typed ordinal takes Vega's `ordinal` range: the Blues ramp sampled at `(i + 1) / (n + 1)`.
            (0..domain.len()).map(|at| d3rs::color::rgb_text(d3rs::color::quantize_sample(&d3rs::vega_schemes::BLUES, domain.len(), at))).collect()
        } else {
            let effective = crate::effective_palette(
                &placed
                    .own
                    .charts
                    .heatmap
                    .cartesian
                    .painted
                    .color
                    .categorical,
                |own| own.palette.as_ref(),
                p.style,
            )?;
            let effective = crate::pattern::inked_palette(
                effective,
                pattern.as_ref().map(|pattern| &pattern.resolved),
            );
            palette_len = effective.len();
            let palette = effective;
            let scale = scale_for(scales, color_field, &palette);
            slots = domain
                .iter()
                .enumerate()
                .map(|(position, value)| match scale {
                    Some(scale) => crate::category_colors::slot_for(scale, value, palette.len()).map_err(diag::err_internal),
                    None => Ok(position),
                })
                .collect::<Result<_, Diagnostic>>()?;
            series_colors(&domain, &palette, scale)?
        };
        heat_slots = slots;
        // An authored `legend.values` picks and orders the entries, each keeping its palette slot (`category_legend_entries`); an
        // entry naming none is dropped and reported (`legend_values_unresolved`, which reads the domain without a null cell's entry).
        let names: Vec<&str> = domain.iter().map(String::as_str).collect();
        if !flat {
            legend_order_of = legend_order(authored_values, &names, None);
            wrap_entries = names[usize::from(null_is_js)..].iter().map(|name| name.to_string()).collect();
        }
        if !flat && derived.key_visible {
            unresolved = crate::legend::unresolved_warning(placed.public_id, authored_values, &names[usize::from(null_is_js)..], None, Some(color_field));
        }
        // A wide heatmap's categories are its measures, which no `pattern:` can name.
        let (named, fix) = if color_field == crate::wide::WIDE_LABEL_FIELD {
            ("y", "give `style.color.categorical.palette` more than one color".to_string())
        } else {
            (color_field, format!("set `pattern: {color_field}` to tell them apart by fill pattern, or give `style.color.categorical.palette` more than one color"))
        };
        if let (None, Some(error)) = (&pattern, crate::category_colors::indistinct(placed.public_id, named, &fills, &fix)) {
            return Ok(failed(error));
        }
        (HeatColoring::Categories { domain, fills }, Vec::new(), None)
    } else if dated {
        let (lo, hi, aware) = date_color_extent(&dataset.schema, &rows, color_field).map_err(diag::err_internal)?;
        date_aware = aware;
        let ends = authored_values.map(|values| values.iter().map(|value| d3rs::js_date::parse_days(value).unwrap_or(f64::NAN)).collect());
        let scale = ContinuousColor::dates(&d3rs::vega_schemes::YELLOWGREENBLUE, lo, hi, aware);
        let scale = match crate::temporal::color_periods(context, &rows, color_field).filter(|_| !aware) {
            Some((grain, starts)) => scale.bucketed(grain, starts),
            None => scale,
        };
        (HeatColoring::Dates { scale, ends }, Vec::new(), None)
    } else {
        let legend_drawn = derived.key_visible;
        let config = chart.style.cartesian.painted.color.base.gradient.as_ref().ok_or_else(|| diag::err_internal("a heatmap's style holds `color.gradient`"))?;
        let (min, max, ticks, colors) = heatmap_ladder(rows.iter().copied(), color_field, &ScaleTarget::of(config), legend_drawn)?;
        // The bar ticks as a value axis over the column does. Over a column declaring no format, a hover format the author wrote
        // is the bar's too, its digits alone.
        let key_format = if declared_color.is_none() && placed.authored("tooltip_format") { format.digits_only() } else { column_key_format(board, query, color_field, p.formats(context))? };
        let gradient_labels = legend_numerals(context, &key_format, &ticks, true)?;
        (HeatColoring::Gradient { min, max, ticks, colors }, gradient_labels, Some(key_format))
    };
    // A date x draws its own calendar ladder; divide labels are for a category x of time buckets.
    if label_divides && x_grain.is_some() {
        if let Some(error) = cannot("label_divides", Unsupported::LabelDividesDateX) {
            return Ok(error);
        }
        label_divides = false;
    }
    // A theme's divides are for buckets named by the moment they start; any other text names its whole cell. A null's band has no name.
    if label_divides && !placed.authored("label_divides") && !is_dated(p.x_field)? {
        label_divides = domains[0].iter().any(|name| is_clock_time(name)) && domains[0].iter().all(|name| name.is_empty() || is_clock_time(name));
    }
    // The strip keys the ink of a sequential or diverging ramp over a numeric color; a hued ramp has no single ink to key it in.
    if strip_key {
        let unkeyable = match (&coloring, pattern.as_ref().map(|pattern| &pattern.resolved)) {
            (HeatColoring::Gradient { .. }, Some(ramp)) if ramp.scale == board_model::palette::PatternKind::Sequential || diverging_ramp => {
                if ramp.steps.is_none() {
                    return Err(diag::err_internal("a resolved ramp carries its step count"));
                }
                ramp.color.is_none().then_some(Unsupported::StripKeyHuedRamp)
            }
            (HeatColoring::Gradient { .. }, _) => Some(Unsupported::StripKeyWithoutRamp),
            _ => Some(Unsupported::StripKeyNonNumericColor),
        };
        if let Some(why) = unkeyable {
            if let Some(error) = cannot("strip_key", why) {
                return Ok(error);
            }
            strip_key = false;
        }
    }
    // The strip steps a sequential pattern ramp over a numeric color, and prints its two ends in the color bar's format, spelled as a horizontal axis spells them.
    let strip_ends = if strip_key {
        let (HeatColoring::Gradient { min, max, .. }, Some(key_format)) = (&coloring, &key_format) else {
            return Err(diag::err_internal("a strip key keys a numeric color"));
        };
        let [low, high] = <[_; 2]>::try_from(legend_numerals(context, key_format, &[*min, *max], false)?).map_err(|_| diag::err_internal("a numeral per end"))?;
        Some([low.as_ref().to_string(), high.as_ref().to_string()])
    } else {
        None
    };
    let field_labels = &chart.cartesian.labels.field_labels;
    // The tooltip names the value whether or not the legend shows its title.
    let value_title = if flat || measures.is_some() { String::new() } else { field_display_text(color_field, field_labels, derived.legend.base.title.element.font.case.as_str())? };

    let band_of = |domain: &[String]| -> HashMap<String, usize> { domain.iter().enumerate().map(|(at, band)| (band.clone(), at)).collect() };
    // A narrowed dimension's panels hold the bands of their own rows that draw, ranked by an authored sort over them.
    let own_bands = |narrows: bool, field: &str, sort: Option<&ChartSort>| -> Result<Vec<Vec<String>>, Diagnostic> {
        if !narrows {
            return Ok(Vec::new());
        }
        (0..partition.panels.len())
            .map(|panel| {
                let held: Vec<Map<String, Value>> = kept.iter().filter(|(at, _)| panel_of[*at].0 == panel).map(|(_, row)| (*row).clone()).collect();
                crate::rows::narrowed_domain(&held, field, sort).map_err(Diagnostic::refused)
            })
            .collect()
    };
    let narrowing = bound::Narrowing { x: own_bands(narrows_x, p.x_field, x_sort)?, y: own_bands(narrows_y, p.y_field, y_sort)? };
    let [x_index, y_index] = [band_of(&domains[0]), band_of(&domains[1])];
    // A date band heads its cells' hover with its bucket (`header_tooltip_field`), any other band with its text.
    let headers = |domain: &[String], grain: Option<TimeUnit>| -> Result<Vec<String>, Diagnostic> {
        let Some(grain) = grain else { return Ok(domain.to_vec()) };
        // A band holding no date has no header to print; a colorless heatmap paints no hover, so none is asked for.
        if flat {
            return Ok(domain.to_vec());
        }
        Dates::read(context, domain).date.iter().map(|date| tooltip_header_date(context, date.ok_or_else(|| diag::err_internal("a normalized date band reads as a date"))?, Some(grain)).map_err(diag::err_internal)).collect()
    };
    // `tooltip_header_text`: a date band that reads as no date is an error, raised on the chart's own card.
    for (domain, grain) in [(&domains[0], x_grain), (&domains[1], y_grain)] {
        if !flat && grain.is_some() && domain.iter().any(String::is_empty) {
            return Ok(failed(diag::err_date_axis_value_unparsed("heatmap", "")));
        }
    }
    let (x_headers, y_headers) = (headers(&domains[0], x_grain)?, headers(&domains[1], y_grain)?);
    let link = crate::links::chart_link(chart.cartesian.shared.base.link.as_ref(), crate::links::automatic(run, placed.public_id), board)?;
    let href = |template: &str, row: &Map<String, Value>| -> Result<bound::Href, Diagnostic> {
        // A date band's or a date color's cell links its date through `timeFormat` (`datum_link`).
        let text = |grain: Option<TimeUnit>| if grain.is_some() { LinkText::Date } else { LinkText::Raw };
        let fields = LinkFields {
            x: Some(LinkField { name: p.x_field, text: text(x_grain) }),
            y: Some(LinkField { name: p.y_field, text: text(y_grain) }),
            color: (!flat).then_some(LinkField { name: color_field, text: if dated { LinkText::Date } else { LinkText::Raw } }),
            theta: None,
        };
        crate::links::require_encoded(template, fields.encoded(), placed.public_id)?;
        crate::links::resolve(&crate::links::row_link(template, &fields, row)?, run)
    };
    let locale = &context.number_locale;
    let cells = kept
        .iter()
        .map(|&(at, row)| {
            let (x_band, y_band) = (row_str(row, p.x_field), row_str(row, p.y_field));
            let (fill, value, shown) = match &coloring {
                // A kept row with no number is a null the scale paints (`null_fill`), which Vega prints as the text `null`.
                HeatColoring::Gradient { .. } if row_num(row, color_field).is_none() => (null_fill.clone(), "null".to_string(), None),
                HeatColoring::Gradient { colors, .. } => {
                    let value = row_num(row, color_field).ok_or_else(|| diag::err_internal("a kept heatmap row carries its color number"))?;
                    let shown = label_format.as_ref().map(|format| format.paint_label(locale, value).map(LabelText::Text)).transpose()?;
                    (Some(colors.fill(value)), cell_format.paint_hover(locale, value)?, shown)
                }
                HeatColoring::Dates { scale, .. } => {
                    let day = row.get(color_field).and_then(date_cell_day).ok_or_else(|| diag::err_internal("a kept heatmap row carries its color date"))?;
                    (Some(scale.fill(day)), format.paint_hover(locale, day * MS_PER_DAY)?, label_format.as_ref().map(|_| LabelText::Day { day, aware: date_aware }))
                }
                HeatColoring::Categories { domain, fills } => {
                    // Vega keys a null by the text `null`, so a null and that text share one entry, held by whichever came
                    // first; the other kind of cell then paints no fill (`CategoryScale::null_is_js`).
                    let null_cell = !flat && row.get(color_field).is_none_or(Value::is_null);
                    let category = if flat { String::new() } else if null_cell { NULL_CATEGORY.to_string() } else { row_str(row, color_field) };
                    if category == NULL_CATEGORY && Some(null_cell) != null_entry {
                        (None, category, None)
                    } else {
                        let slot = domain.iter().position(|entry| *entry == category).ok_or_else(|| diag::err_internal("a heatmap's category domain holds every row's color"))?;
                        // A null category has no name to print.
                        let shown = (label_format.is_some() && !null_cell).then(|| LabelText::Text(category.clone()));
                        (Some(fills[slot].clone()), category, shown)
                    }
                }
            };
            let number = match &coloring {
                HeatColoring::Gradient { .. } => row_num(row, color_field),
                HeatColoring::Categories { .. } | HeatColoring::Dates { .. } => None,
            };
            // The slot a category cell's motif is: its entry's, unless the cell paints no fill.
            let cell_slot = match (&coloring, &fill) {
                (HeatColoring::Categories { domain, .. }, Some(_)) => {
                    domain.iter().position(|entry| *entry == value).map(|entry| heat_slots[entry])
                }
                _ => None,
            };
            let heads = vec![TooltipHeader::plain(x_headers[x_index[&x_band]].clone()), TooltipHeader::plain(y_headers[y_index[&y_band]].clone())];
            let tooltip = (!flat && measures.is_none()).then(|| Tooltip { heads, entries: vec![TooltipEntry { title: value_title.clone(), value }] });
            // Vega's own description of a fold's cell: its x column and the measure it stands for, each `field: value`.
            let native_aria = measures.is_some().then(|| format!("{}: {x_band}; {}: {y_band}", p.x_field, row_str(row, WIDE_KEY_FIELD)));
            let href = link.map(|(template, _)| href(template, row)).transpose()?;
            let patch = rules.patch(row)?;
            let label = match &label_format {
                None => None,
                Some(format) => match (&labels.base.field, shown) {
                    (None, shown) => shown,
                    // `labels.field`'s column prints whatever the cell's own color, a blank cell nothing.
                    (Some(field), _) => field_text(row.get(field), field, label_is_text, |number| format.own_letters().paint_label(locale, number).map_err(String::from)).map_err(Diagnostic::refused)?.map(LabelText::Text),
                }
                .map(|text| CellLabel { text, names_series: labels.base.field.is_none() && matches!(coloring, HeatColoring::Categories { .. }), states_value: labels.base.field.is_none(), ink: patch.label_color.clone().or_else(|| label_ink.clone()), weight: patch.label_weight.clone() }),
            };
            Ok(HeatCell { x: x_index[&x_band], y: y_index[&y_band], panel: panel_of[at], fill, value: number, slot: cell_slot, tooltip, native_aria, href, patch, label })
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;

    // A date x axis draws its labels per tick, and a facet's shared x axis is one for every panel: neither reads a rule per band.
    if let Some(column) = rules.label_column() {
        if x_grain.is_some() {
            return Err(diag::err_conditional_axis_label_rule(column, "a heatmap's date x axis draws its labels per tick"));
        }
        if multiples.is_some() {
            return Err(diag::err_conditional_axis_label_rule(column, "a faceted heatmap's shared x axis does not take label rules"));
        }
    }
    let fills = rules.label_fills(p.x_field, &domains[0], &source)?;
    // A verbatim `mirror` repeats the y labels on the far edge; one that relabels them is refused by the walk.
    let (axes, [x_shown, y_shown]) = cartesian::axes(context, &p, None, placed.scope, "heatmap", false, false, false, true, false, false)?;
    let x_label_fills = domains[0].iter().map(|band| fills.get(band).cloned()).collect();
    let [x_domain, y_domain] = domains;
    let [y_style] = axes.y.as_slice() else { return Err(diag::err_internal("a heatmap binds its one y axis")) };
    let y_axis_bare = y_parts_authored_off && y_style.title.is_none() && y_style.domain.is_none();
    let texture = match (&coloring, &pattern, diverging_ramp) {
        (HeatColoring::Gradient { min, max, colors, .. }, Some(pattern), true) => {
            let config = chart.style.cartesian.painted.color.base.gradient.as_ref().ok_or_else(|| diag::err_internal("a heatmap's style holds `color.gradient`"))?;
            Some(bound::DivergingTexture { hinge: colors.pivot.unwrap_or((min + max) / 2.0), shared_arm: ScaleTarget::of(config).arm_mode == "asymmetric", canvas: pattern.canvas.clone() })
        }
        _ => None,
    };
    let heatmap = Heatmap {
        x: Dimension { domain: x_domain, title: x_shown },
        y: Dimension { domain: y_domain, title: y_shown },
        y_axis_bare,
        magnitude_colored: crate::channels::magnitude_colored(placed.chart, placed.own, dataset, authored_color)?,
        coloring,
        slots: heat_slots,
        pattern,
        tints,
        texture,
        label_divides,
        gap: chart.style.gap,
        strip_ends,
        rows: dataset.rows.len(),
        x_grain,
        x_fiscal,
        y_grain,
        x_format,
        y_format,
        cells,
        panels: partition.layout,
        narrowing,
        gradient_labels,
        legend_title: measures.is_none().then(|| value_title.clone()),
        rect: chart.style.marks.rect.clone(),
        labels: label_face,
        labels_xray,
        x_label_fills,
        link_open: link.map_or(LinkOpen::Page, |(_, open)| open),
        axes,
        legend: {
            let mut style = derived.legend.clone();
            if top_strip {
                style.base.direction = Engine::Value(LegendDirection::Horizontal);
            }
            AuthoredLegend { style, visible: derived.key_visible && !flat, boxed: derived.legend_boxed, tick: derived.key_tick.clone() }
        },
        key_visible: derived.key_visible,
        placement,
        legend_order: legend_order_of,
        wrap_entries,
        diagnostics: crate::restated::axes(&p.tiers, [&p.x_ladder, &p.y_ladder], placed.public_id)
            .into_iter()
            .chain(crate::restated::hidden_titles(&p, "heatmap", false))
            .chain(unresolved)
            .chain(crate::checks::too_many_color_categories(
                placed.public_id,
                (!flat && categorical).then_some(crate::checks::Series::Field(color_field)),
                dataset,
                palette_len,
            ))
            .chain(crate::checks::too_many_x_categories(
                placed.public_id,
                p.x_field,
                &dataset.rows,
                false,
            ))
            .collect(),
    };
    Ok(bound::Chart { title, subtitle, frame: Some(derived.frame), family: Ok(bound::Family::Heatmap(Box::new(heatmap))) })
}
