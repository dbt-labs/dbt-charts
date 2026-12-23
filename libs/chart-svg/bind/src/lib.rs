//! The bind stage: a normalized board plus its datasets to a bound board.
//! Everything data-derived and size-independent; no text is measured and no
//! node is built, which is why this crate depends on neither `measure` nor `scene`.
//!
//! `plan_colors_ranked` walks the spine's `board_model::Board`: the category plan over
//! its `Board`, with the palette read off the board's total style
//! (`charts.color.categorical.palette`, already resolved to colors). `seat` is the plan over a
//! list of encodings; `plan_colors_ranked` is the plan over a board's placed charts that
//! `board::bind` seats once and hands each chart. The datasets are `column-types`'
//! `{rows, schema}` per query, the engine's payload shape. Data-derived facts only, with no
//! direct dependency on `measure` or `scene` (the transitive `scene` edge through `d3rs` goes
//! away with the d3rs task). No `bind` code builds a node.
//!
//! Passes and laws: `decode` is the first board-wide pass; `category_colors` the board-wide
//! value-to-slot plan; `channels` a chart's gradient and magnitude-color verdicts;
//! `column_kind` a column's kind and, per channel role, its quantitative/temporal/nominal
//! verdict; `formats/` the formats law (resolution, tier merge, painter, number locale); `walk` and
//! `style/` the declared priority-list walk and the slots' lists over `board-model`.
//!
//! It also owns the data-only halves of the shared modules
//! (`::bind::...`): `time_axis`; `temporal` (the time unit and its date arithmetic, bucket
//! detection and completion, labeled-bucket normalizing); `x_type` (the x-type law); `rows` (row
//! readers and the color domain); `wide` (the wide fold); `stack` (the stack grammar); `bound`
//! (the bound model, spec § 5.2: `Chart.family`, `Family`, `Cartesian`, `Plane`, `Kpi`, `Callout`, its domains and `Key`, the
//! decoded-cell value; only the engine calls it); `multiples` (the small-multiples partition and
//! `regroup`); `layers` (a layer's row scope and color grouping); `legend` (`legend.values`
//! resolution and the symbol-limit fold); `callout`, `pie`, `geoshape`, `table`, `kpi`, `variables` and
//! `failed` (each chart family's or card's data and text); `geo_source` (a geo source's decode and
//! cache, and the host's `geo_inputs`); `time_locale`, `time_zone` and
//! `label_template`. `data/` holds the en-US number-locale JSON; the de-DE locale is a
//! test-support builder in `formats::locale`.
//!
//! `feature = "test-support"` exposes the scope guards and locale builders engine tests use, and
//! `fixtures::run_result`, the one constructor of a test's `RunResult`.
//! Tests replay recorded answers (`tests/it/*_recording.json`, regenerated with `UPDATE_RECORDINGS=1`) and the
//! recorded style walks (`tests/oracle/walks.rs` over `tests/it/walks_recording.json`).

#[cfg(test)]
#[path = "../../test_support/recording.rs"]
mod recording;

pub mod annotation;
pub mod annotation_stats;
pub mod annotation_text;
pub mod board;
pub(crate) mod callout;
pub mod category_colors;
pub mod channels;
pub mod checks;
pub(crate) mod conditional;
pub mod mark_conditional;
pub mod color_scale;
pub mod column_kind;
pub mod column_refs;
pub(crate) mod custom;
pub mod constants;
pub mod context;
pub mod dash;
pub(crate) mod decode;
pub mod derived;
pub mod display_text;
pub(crate) mod duration;
pub mod failed;
pub mod families;
#[cfg(feature = "test-support")]
pub mod fixtures;
pub mod formats;
pub(crate) mod geo_join;
pub mod geo_source;
pub(crate) mod geoshape;
pub(crate) mod point_map;
pub(crate) mod kpi;
pub mod label_template;
pub(crate) mod layer_axis;
pub(crate) mod layer_checks;
pub(crate) mod layer_x;
pub(crate) mod layers;
pub mod legend;
pub mod legend_view;
pub mod legend_numerals;
pub mod legend_position;
pub mod links;
pub mod bound;
pub mod mirror;
pub mod multiples;
pub mod pattern;
pub(crate) mod pie;
pub mod positional;
pub mod restated;
pub mod palette_warning;
pub(crate) mod period_order;
pub mod visibility;
pub mod placeholder;
pub mod plot;
pub(crate) mod parity;
pub(crate) mod v8_sort;
pub mod rows;
pub mod run;
pub(crate) mod span_block;
pub mod stack;
pub mod style_tree;
pub mod style;
pub(crate) mod summary;
pub mod support_table;
pub mod table;
pub(crate) mod torn_outlier;
pub mod table_conditional;
pub(crate) mod table_column_type;
pub mod table_dates;
pub mod table_pivot;
pub mod table_spark;
pub(crate) mod table_numeral;
pub(crate) mod table_text_format;
pub mod temporal;
pub mod theme_words;
pub mod time_axis;
pub mod time_format;
pub mod time_locale;
pub(crate) mod weekly;
pub mod time_zone;
pub mod tooltip;
pub mod value_labels;
pub mod variables;
pub mod walk;
pub(crate) mod wide;
pub(crate) mod x_errors;
pub mod x_type;

use std::collections::HashSet;

pub use board::bind;

use board_model::board::{items, Board, BoardBody, LayoutItem};
use board_model::chart::{Chart, ChartQuery, ColorColumn};
use board_model::ids::{ChartId, ItemId, QueryId};
use board_model::primitives::PaletteChoice;
use board_model::style::style::Style;
use category_colors::{
    observe_ranked, plan_category_colors, series_sizes, CategoryColorScale, ChartFieldValues, FieldObservation, Pins, Sizing,
};
use column_types::Dataset;
use diagnostic::{diag, Diagnostic};
use indexmap::IndexMap;
use model_core::Tri;

/// A palette as colors. Resolving a palette name to its colors is the cascade's; a name that
/// arrives here is a defect.
pub fn colors_of(palette: &PaletteChoice) -> Result<Vec<String>, Diagnostic> {
    match palette {
        PaletteChoice::Colors(colors) | PaletteChoice::Grayed(colors, _) => Ok(colors.iter().map(|c| c.as_str().to_string()).collect()),
        PaletteChoice::Name(name) => Err(diag::err_internal(format!(
            "the palette {name:?} reached bind unresolved"
        ))),
    }
}

fn categorical_of(style: &Style) -> Result<&board_model::primitives::CategoricalColorStyle, Diagnostic> {
    style.charts.color.categorical.as_ref().ok_or_else(|| diag::err_internal("the total style carries `charts.color.categorical`"))
}

/// Whether the style's theme draws a gray series in light ink (`charts.color.categorical.gray_series: light_ink`).
pub fn draws_light_ink(style: &Style) -> Result<bool, Diagnostic> {
    Ok(categorical_of(style)?.gray_series == board_model::primitives::GraySeries::LightInk)
}

/// The categorical palette of a scope's total style as colors (`charts.color.categorical`).
pub fn palette_of(style: &Style) -> Result<Vec<String>, Diagnostic> {
    colors_of(&categorical_of(style)?.palette)
}

/// The ink a table spark or a spark_bar takes when it sets
/// none, the first stop of the style's `single_series_palette`, which no chart rhythm slot touches.
pub fn single_series_ink(style: &Style) -> Result<String, Diagnostic> {
    single_series_colors(style)?.into_iter().next().ok_or_else(|| diag::err_internal("a single-series palette has a color"))
}

/// The single-series palette of a scope's total style as colors (`charts.color.categorical`).
pub(crate) fn single_series_colors(style: &Style) -> Result<Vec<String>, Diagnostic> {
    colors_of(&categorical_of(style)?.single_series_palette)
}

/// The palette a chart's `color:` series paint from: the chart's own
/// `color.categorical.palette` when it sets one, else its scope's. `own` is the chart's own
/// `color.categorical` leaf and `palette` reads the palette off it.
pub fn effective_palette<'a, T>(
    own: &'a Tri<T>,
    palette: impl FnOnce(&'a T) -> Option<&'a PaletteChoice>,
    style: &'a Style,
) -> Result<Vec<String>, Diagnostic> {
    colors_of(effective_choice(own, palette, style)?)
}

/// The slots of [`effective_palette`] the theme's `gray_series: light_ink` turned from a chrome token into the ink.
pub fn effective_gray<'a, T>(
    own: &'a Tri<T>,
    palette: impl FnOnce(&'a T) -> Option<&'a PaletteChoice>,
    style: &'a Style,
) -> Result<Vec<usize>, Diagnostic> {
    Ok(effective_choice(own, palette, style)?.gray_slots().to_vec())
}

fn effective_choice<'a, T>(
    own: &'a Tri<T>,
    palette: impl FnOnce(&'a T) -> Option<&'a PaletteChoice>,
    style: &'a Style,
) -> Result<&'a PaletteChoice, Diagnostic> {
    match own {
        Tri::Value(own) => match palette(own) {
            Some(palette) => Ok(palette),
            None => Ok(&categorical_of(style)?.palette),
        },
        Tri::Unset | Tri::Null => Ok(&categorical_of(style)?.palette),
    }
}

/// The root board's palette: the plan seats every chart's values from it, and a nested board
/// repaints a slot from its own palette.
fn palette(board: &Board) -> Result<Vec<String>, Diagnostic> {
    let style = board
        .body
        .style
        .as_deref()
        .ok_or_else(|| diag::err_internal("a normalized board carries its total style"))?;
    palette_of(style)
}

/// A chart that names a category with its `color:`: the dataset it reads and the field.
pub struct Encoding<'a> {
    pub dataset: &'a Dataset,
    /// The rows that rank the series: the board under its variables' defaults, or `dataset` itself.
    pub ranking: &'a Dataset,
    pub field: &'a str,
    /// How the chart sizes the series it colors.
    pub sizing: Sizing<'a>,
}

/// The board-wide category color plan over what each encoding's dataset draws. A field that
/// one chart cannot seat is unbound for every chart, since a scale that cannot seat what one
/// chart draws cannot safely bind for any.
pub fn seat(
    encodings: &[Encoding<'_>],
    pins: &Pins,
    palette: &[String],
    seeded: &IndexMap<String, Vec<String>>,
) -> Result<Vec<CategoryColorScale>, Diagnostic> {
    let mut observations: Vec<ChartFieldValues> = Vec::new();
    let mut disqualified: HashSet<&str> = HashSet::new();
    for Encoding { dataset, ranking, field, sizing } in encodings {
        match observe_ranked(dataset, ranking, field, pins.contains_key(*field)) {
            None => {
                disqualified.insert(field);
            }
            Some(values) if !values.is_empty() => {
                let stacked = match sizing.stack_order {
                    Some("data") => values.clone(),
                    Some("alphabetical") => {
                        let mut sorted = values.clone();
                        sorted.sort();
                        sorted
                    }
                    _ => Vec::new(),
                };
                observations.push(IndexMap::from([(field.to_string(), FieldObservation { totals: series_sizes(ranking, field, sizing), values, stacked })]));
            }
            Some(_) => {}
        }
    }
    let mut scales = plan_category_colors(&observations, pins, palette, seeded)?;
    scales.retain(|field, _| !disqualified.contains(field.as_str()));
    Ok(scales.into_values().collect())
}

/// The board-wide category color plan over every placed chart's `color:` field, each read from the dataset `dataset`
/// returns for its query; a chart whose query returned no dataset is skipped. On a board focused on one chart, `siblings`
/// are the charts its layout placed before it narrowed ([`ChartStyles::focus_siblings`]): each that reads a query a placed
/// chart reads counts too, so the focused chart keeps the colors the board gives it at no cost of a query. `seeded` is each field's linked options
/// ([`category_colors::linked_options`]). `ranking` returns a query's rows under the board's variable
/// defaults, and a query it holds none for ranks from the rows it draws (the plan's `default_view`).
pub fn plan_colors_ranked<'a>(
    board: &Board,
    siblings: &[ChartId],
    dataset: impl Fn(&QueryId) -> Option<&'a Dataset>,
    ranking: impl Fn(&QueryId) -> Option<&'a Dataset>,
    seeded: &IndexMap<String, Vec<String>>,
) -> Result<Vec<CategoryColorScale>, Diagnostic> {
    let mut encodings = Vec::new();
    let placed = placed_charts(board)?;
    let read: Vec<&QueryId> = placed.iter().map(|(_, _, chart)| query_id(chart)).collect::<Result<Vec<_>, _>>()?.into_iter().flatten().collect();
    let unplaced = siblings.iter().filter(|id| !placed.iter().any(|(seen, ..)| seen == id)).filter_map(|id| board.body.charts.get(id.as_str()));
    let mut ranked: Vec<&Chart> = placed.iter().map(|(_, _, chart)| *chart).collect();
    for chart in unplaced {
        if query_id(chart)?.is_some_and(|query| read.contains(&query)) {
            ranked.push(chart);
        }
    }
    for chart in ranked {
        if let (Some(field), Some(query)) = (color_field(chart), query_id(chart)?) {
            if let Some(dataset) = dataset(query) {
                encodings.push(Encoding { dataset, ranking: ranking(query).unwrap_or(dataset), field, sizing: sizing_of(chart) });
            }
        }
    }
    let pins = authored_pins(board)?;
    // With no chart value, pin or option to seat the plan is empty whatever the palette.
    if encodings.is_empty() && pins.is_empty() && seeded.is_empty() {
        return Ok(Vec::new());
    }
    let mut scales = seat(&encodings, &pins, &palette(board)?, seeded)?;
    let gray = gray_pins(board)?;
    for scale in &mut scales {
        scale.gray = gray.get(&scale.field).cloned().unwrap_or_default();
    }
    Ok(scales)
}

/// `style.charts.category_colors` of the root board and every nested board, each color as it paints: a chrome pin the
/// theme draws in light ink ([`gray_pins`]) paints the board's ink. Pins apply to the
/// whole board wherever they are authored: the root wins a whole field over any nested board, as the outer scope;
/// sibling nested boards merge value by value, and two pinning one value differently is an error, since neither is
/// the outer scope. A body with no style authors none.
pub fn authored_pins(board: &Board) -> Result<Pins, Diagnostic> {
    let mut pins = pinned(board)?;
    if pins.values().flat_map(IndexMap::values).any(|color| color::is_chrome_token(color)) {
        let style = board.body.style.as_deref().ok_or_else(|| diag::err_internal("a normalized board carries its total style"))?;
        let ink = derived::resolve_color_token(style, "ink", "style.charts.category_colors")?;
        pins.values_mut().flat_map(IndexMap::values_mut).filter(|color| color::is_chrome_token(color)).for_each(|color| *color = ink.clone());
    }
    Ok(pins)
}

/// The values of each field a chrome pin names: the compile keeps a chrome pin's token only where the theme draws it in
/// light ink (`gray_series: light_ink`), so each is a gray series.
pub fn gray_pins(board: &Board) -> Result<IndexMap<String, Vec<String>>, Diagnostic> {
    Ok(pinned(board)?
        .into_iter()
        .map(|(field, values)| (field, values.into_iter().filter(|(_, color)| color::is_chrome_token(color)).map(|(value, _)| value).collect::<Vec<_>>()))
        .filter(|(_, values)| !values.is_empty())
        .collect())
}

/// The pins as the compile left them: a `category[N]` or a light-ink chrome pin keeps its token.
fn pinned(board: &Board) -> Result<Pins, Diagnostic> {
    fn walk(body: &BoardBody, at: &ItemId) -> Result<Pins, Diagnostic> {
        let mut pins = Pins::new();
        for placement in items(body, at) {
            let LayoutItem::Board(nested) = placement.item else { continue };
            for (field, values) in walk(&nested.body, &placement.id)? {
                let merged = pins.entry(field.clone()).or_default();
                for (value, color) in values {
                    match merged.get(&value) {
                        Some(first) if first.to_lowercase() != color.to_lowercase() => {
                            return Err(diag::err_category_color_pin_conflict(field, value, first.as_str(), color));
                        }
                        Some(_) => {}
                        None => {
                            merged.insert(value, color);
                        }
                    }
                }
            }
        }
        for (field, binding) in body.style.iter().flat_map(|s| &s.charts.category_colors) {
            let values = binding.values.iter().map(|(v, c)| (v.clone(), c.as_str().to_string()));
            pins.insert(field.clone(), values.collect());
        }
        Ok(pins)
    }
    walk(&board.body, &ItemId::root())
}

/// How `chart` sizes the series it colors: a cartesian
/// chart by its single `y:` column, a pie by its `theta:`, a scatter by the average of it, a ranged bar by each bar's
/// drawn length.
fn sizing_of(chart: &Chart) -> Sizing<'_> {
    fn single(columns: &Option<board_model::chart::Columns>) -> Option<&str> {
        match columns {
            Some(board_model::chart::Columns::One(channel)) => Some(channel.as_str()),
            _ => None,
        }
    }
    let backwards = |axis_y| style::axis::runs_backwards(axis_y);
    match chart {
        Chart::Bar(c) | Chart::Funnel(c) => Sizing {
            measure: single(&c.cartesian.y),
            start: c.y_start.as_ref().map(|start| start.as_str()),
            backwards: backwards(c.style.cartesian.axis_y.as_ref()),
            stack_order: c.style.series_order.map(board_model::style::bar::SeriesOrder::as_str),
            ..Sizing::default()
        },
        Chart::Line(c) => Sizing { measure: single(&c.cartesian.y), backwards: backwards(c.style.cartesian.axis_y.as_ref()), ..Sizing::default() },
        Chart::Area(c) => Sizing {
            measure: single(&c.cartesian.y),
            backwards: backwards(c.style.cartesian.axis_y.as_ref()),
            stack_order: c.style.series_order.map(board_model::style::bar::SeriesOrder::as_str),
            ..Sizing::default()
        },
        Chart::Scatter(c) => Sizing { measure: single(&c.cartesian.y), mean: true, backwards: backwards(c.style.cartesian.axis_y.as_ref()), ..Sizing::default() },
        Chart::Heatmap(c) => Sizing { measure: single(&c.cartesian.y), ..Sizing::default() },
        Chart::Pie(c) | Chart::Donut(c) => Sizing { measure: c.radial.theta.as_ref().map(|theta| theta.as_str()), ..Sizing::default() },
        _ => Sizing::default(),
    }
}

/// Every chart placement in layout order, with the board that holds it (`normalize`'s rhythm walk): a chart
/// placed twice appears twice.
pub(crate) fn placements(board: &Board) -> Vec<(ItemId, ItemId, &ChartId)> {
    fn walk<'a>(body: &'a BoardBody, owner: &ItemId, out: &mut Vec<(ItemId, ItemId, &'a ChartId)>) {
        for placement in items(body, owner) {
            match placement.item {
                LayoutItem::Chart { id, .. } => out.push((owner.clone(), placement.id.clone(), id)),
                LayoutItem::Board(nested) => walk(&nested.body, &placement.id, out),
            }
        }
    }
    let mut out = Vec::new();
    walk(&board.body, &ItemId::root(), &mut out);
    out
}

/// The charts the board renders, in layout order, one per chart: a chart placed twice
/// draws the same values both times, and counting it twice would carry a single-chart
/// board over the two-chart threshold.
pub fn placed_charts(board: &Board) -> Result<Vec<(&ChartId, ItemId, &Chart)>, Diagnostic> {
    fn walk<'a>(
        board: &'a Board,
        body: &'a BoardBody,
        at: &ItemId,
        out: &mut Vec<(&'a ChartId, ItemId, &'a Chart)>,
    ) -> Result<(), Diagnostic> {
        for placement in items(body, at) {
            match placement.item {
                LayoutItem::Chart { id, .. } if !out.iter().any(|(seen, ..)| *seen == id) => {
                    let chart = board.body.charts.get(id.as_str()).ok_or_else(|| {
                        diag::err_unknown_chart(id.as_str(), board.body.charts.keys().map(String::as_str).collect::<Vec<_>>())
                    })?;
                    out.push((id, placement.id.clone(), chart));
                }
                LayoutItem::Chart { .. } => {}
                LayoutItem::Board(nested) => walk(board, &nested.body, &placement.id, out)?,
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(board, &board.body, &ItemId::root(), &mut out)?;
    Ok(out)
}

/// The name of the query `chart` reads, as `board::bind` looks its dataset up; `None` for a chart
/// that reads none.
pub fn query_name(chart: &Chart) -> Result<Option<&str>, Diagnostic> {
    Ok(query_id(chart)?.map(|id| id.name().as_str()))
}

/// The hoisted query a chart reads; `None` for a callout or a chart that names no query.
/// Normalize hoists every query; one still in its authored form is an internal error: it
/// breaks normalize's contract.
pub fn query_id(chart: &Chart) -> Result<Option<&QueryId>, Diagnostic> {
    hoisted(chart.base().and_then(|base| base.query.as_ref()))
}

/// The cut a limit made to the result `chart` reads, if it made one: the chart's own query, or a composed result built from a cut
/// `{{ queries.X.cache }}` upstream (`QueryCut.upstreams`), which the host records under the chart's own query.
pub fn cut_of<'r>(chart: &Chart, run: &'r run::RunResult) -> Result<Option<&'r column_types::QueryCut>, Diagnostic> {
    Ok(query_id(chart)?.and_then(|query| run.truncations.get(query)))
}

/// The hoisted query `query` names; `None` for no query.
pub fn hoisted(query: Option<&ChartQuery>) -> Result<Option<&QueryId>, Diagnostic> {
    match query {
        None => Ok(None),
        Some(ChartQuery::Hoisted(id)) => Ok(Some(id)),
        Some(_) => Err(diag::err_internal(
            "a chart query that normalize has not hoisted reached bind",
        )),
    }
}

/// Only an authored `color:` channel names a category, and only on the families
/// whose marks paint from a board scale (a histogram's do not).
pub(crate) fn color_field(chart: &Chart) -> Option<&str> {
    let color: &Option<ColorColumn> = match chart {
        Chart::Bar(c) | Chart::Funnel(c) => &c.cartesian.color,
        Chart::Line(c) => &c.cartesian.color,
        Chart::Area(c) => &c.cartesian.color,
        Chart::Scatter(c) => &c.cartesian.color,
        Chart::Heatmap(c) => &c.cartesian.color,
        Chart::Pie(c) | Chart::Donut(c) => &c.radial.color,
        Chart::PointMap(c) | Chart::BubbleMap(c) => &c.map.color,
        // A choropleth's `value:` fills it, so its color then names nothing.
        Chart::Geoshape(c) | Chart::Map(c) if c.value.is_none() => &c.map.color,
        Chart::Histogram(_)
        | Chart::Geoshape(_)
        | Chart::Map(_)
        | Chart::SparkBar(_)
        | Chart::Table(_)
        | Chart::Kpi(_)
        | Chart::Callout(_)
        | Chart::Custom(_) => return None,
    };
    color
        .as_ref()
        .map(ColorColumn::as_str)
        .filter(|field| !field.is_empty())
}
