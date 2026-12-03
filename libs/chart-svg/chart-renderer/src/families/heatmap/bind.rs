//! Heatmap bind: what the rows and the authored style decide before any pixel is placed.
//! The band domains, the color scale and its ladder, every label's text, and each cell's
//! fill, description and link. It measures nothing and holds no size but the slot height
//! the payload carries.

use column_types::{ColumnType, ColumnTypes};
use serde::Deserialize;
use serde_json::Value;

use super::{
    bind_cells, CellLabeling, color_categories, date_color, date_color_extent, date_legend_ticks,
    drop_invalid_color_rows, legend_labels, tooltip_value_title, Cell, CellFill, CellMarks, CellPaint,
    CategoryScale, ColorKind, GradientColors, HeaderFmt, HeatmapResolved, SYMBOL_LEGEND_TICK_COUNT, FLAT_COLOR,
};
use crate::common::{MirrorGhost};
use ::bind::rows::{dimension_sort_domain, row_str, SortAggregate};
use diagnostic::{diag, Diagnostic};
use crate::families::color_scale::ContinuousColor;
use crate::families::heatmap_facet::{axis_sort, date_dimension, first_appearance};
use ::bind::temporal::{infer_vega_type, VegaType};
use ::bind::temporal::{TimeUnit};
use crate::{BoardStyle, Padding, Payload};

/// A bound heatmap: the resolved chart as deserialized, with what the data derives from it.
pub struct Bound {
    pub(crate) r: HeatmapResolved,
    /// The card's chrome, which `ChartFrame` reads at layout.
    pub(crate) padding: Option<Padding>,
    pub(crate) board_style: Option<BoardStyle>,
    /// The height the payload's slot gives the chart. A heatmap has no height of its own: it
    /// fills what sizing hands it.
    pub(crate) height: f64,
    pub(crate) x: Dimension,
    pub(crate) y: Dimension,
    pub(crate) coloring: Coloring,
    /// `axis_y.mirror`: the far edge repeats the y labels.
    pub(crate) ghost: Option<MirrorGhost>,
    /// The ghost's own text per band, when its format relabels them.
    pub(crate) ghost_texts: Option<Vec<String>>,
    /// The id of the legend bar's gradient, namespaced to the chart.
    pub(crate) gradient_id: String,
    /// The gradient legend's tick labels.
    pub(crate) gradient_labels: Vec<String>,
    pub(crate) legend_title: String,
    /// A numeric color's symbol legend (a mirrored chart draws one): each rung's label and fill.
    pub(crate) ladder: Vec<(String, String)>,
    pub(crate) cells: Vec<Cell>,
    pub(crate) marks: CellMarks,
    /// `style.conditional`'s color for each x category's label.
    pub(crate) x_label_fills: std::collections::HashMap<String, String>,
}

/// One band dimension.
pub(crate) struct Dimension {
    /// The bands in drawn order: first appearance, or the authored `chart.sort`'s.
    pub(crate) domain: Vec<String>,
    /// The bands in query order, which a date axis's calendar ladder reads.
    pub(crate) first_seen: Vec<String>,
    /// The calendar grain of a date column.
    pub(crate) grain: Option<TimeUnit>,
    /// A category axis's label per band, after an authored `labels.expr`; empty on a date axis.
    pub(crate) texts: Vec<String>,
    /// The axis title before it wraps.
    pub(crate) title: String,
}

/// What the color channel paints, owned: a gradient over a measure, or one palette slot per
/// category.
pub(crate) enum Coloring {
    Gradient { min: f64, max: f64, ticks: Vec<f64>, scale: Option<ContinuousColor> },
    /// A date-like color: Vega's time scale over its `heatmap` range.
    DateGradient { min: f64, max: f64, aware: bool },
    Categories(CategoryScale),
}

/// The chart a payload describes, read before the plot or the facet composite takes it.
pub(crate) struct Prelude {
    pub(crate) r: HeatmapResolved,
    pub(crate) rows: Vec<serde_json::Map<String, Value>>,
    pub(crate) x_grain: Option<TimeUnit>,
    pub(crate) y_grain: Option<TimeUnit>,
    pub(crate) kind: ColorKind,
    /// The payload's declared types, plus the synthetic flat color column of a colorless heatmap.
    pub(crate) types: ColumnTypes,
}

impl Prelude {
    pub(crate) fn of(payload: &Payload) -> Result<Self, Diagnostic> {
        let mut r = HeatmapResolved::from_payload(payload)?;
        // `_flag_quantitative_color` stamps every resolved color channel, so a
        // series color without the flag is a payload no resolver produced.
        let categorical = match r.resolved_channels.get("color") {
            Some(ch) if ch.mode == "series" => {
                ch.categorical
                    || !ch.quantitative_data.ok_or(
                        "heatmap: a series color channel carries no quantitative_data flag (resolver required)",
                    )?
            }
            _ => false,
        };
        let (rows, x_grain, _) = date_dimension(&payload.schema.rows, &payload.rows, &r.x, &r.style.axis_x.x_axis(), true)?;
        let (rows, y_grain, _) = date_dimension(&payload.schema.rows, &rows, &r.y, &r.style.axis_y.x_axis(), false)?;
        let rows = r.flatten_color(rows);
        let categorical = categorical || r.is_flat();
        let types = if r.is_flat() {
            payload.schema.rows.clone().with(FLAT_COLOR, ColumnType::String)
        } else {
            payload.schema.rows.clone()
        };
        // A date-like column types temporal: a time-scale gradient (`DateGradient`).
        let date_color = categorical && infer_vega_type(&types, &rows, &r.color)? == VegaType::Temporal;
        let categorical = categorical && !date_color;
        let kind = if date_color {
            ColorKind::Dates
        } else if categorical {
            ColorKind::Categories
        } else {
            ColorKind::Gradient
        };
        if let Some(spec) = r.patterns.spec() {
            let ramp = spec.scale != board_model::palette::PatternKind::Categorical;
            match kind {
                ColorKind::Dates => return Err(format!("heatmap: pattern on {:?}: a date column has no pattern scale", spec.field).into()),
                ColorKind::Categories if ramp => return Err(format!("heatmap: pattern on {:?}: a ramp scale needs a numeric color column", spec.field).into()),
                ColorKind::Gradient if !ramp => return Err(format!("heatmap: pattern on {:?}: a category scale needs a discrete color column", spec.field).into()),
                _ => {}
            }
        }
        Ok(Prelude { r, rows, x_grain, y_grain, kind, types })
    }
}

pub fn bind(payload: &Payload) -> Result<Bound, Diagnostic> {
    let folded = fold_wide_y(payload)?;
    let payload = folded.as_ref().unwrap_or(payload);
    let Prelude { r, rows, x_grain, y_grain, kind, types } = Prelude::of(payload)?;
    if r.multiples.is_some() {
        return Err(Diagnostic::refused("heatmap: a multiples chart is the facet composite's, not a plot to bind"));
    }
    let rows = drop_invalid_color_rows(rows, &r.color, kind, r.style.color_gradient.null_color.is_some());

    // ── Band domains: first appearance over the rows, or an authored
    // `chart.sort`'s per-category MIN order on a category axis. A date axis
    // keeps its calendar order (`axis_sort`), so with both axes dates a sort
    // has nothing to rank.
    if let (Some(sort), Some(_), Some(_)) = (&r.sort, x_grain, y_grain) {
        return Err(diag::err_heatmap_sort_date_axes(sort.by.as_str(), r.x.as_str(), r.y.as_str()));
    }
    let dimension_domain = |field: &str, grain: Option<TimeUnit>| -> Result<Vec<String>, String> {
        let sort = axis_sort(r.sort.as_ref(), grain);
        dimension_sort_domain(&rows, field, first_appearance(&rows, field), sort, SortAggregate::Min, "heatmap")
    };
    let x_domain = dimension_domain(&r.x, x_grain)?;
    let y_domain = dimension_domain(&r.y, y_grain)?;

    let coloring = if kind == ColorKind::Dates {
        let (min, max, aware) = date_color_extent(&types, &rows, &r.color)?;
        Coloring::DateGradient { min, max, aware }
    } else if kind == ColorKind::Categories {
        Coloring::Categories(color_categories(&types, &r, &rows)?)
    } else {
        let (min, max, ticks, scale) = r.style.color_gradient.ladder(&rows, &r.color, r.legend.visible)?;
        Coloring::Gradient { min, max, ticks, scale }
    };

    // Production keeps the nominal band scale and borrows a date ladder's labels
    // (`build_cartesian_x_encoding`); it paints from query order.
    let x_texts = match x_grain {
        Some(_) => Vec::new(),
        None => crate::labels_expr::band_texts("x", &x_domain, &r.style.axis_x.labels)
            .map_err(|e| format!("heatmap: {e}"))?,
    };
    let ghost = r.style.axis_y.mirror_ghost("heatmap")?;
    let y_texts = match y_grain {
        Some(_) => Vec::new(),
        None => crate::labels_expr::band_texts("y", &y_domain, &r.style.axis_y.labels)
            .map_err(|e| format!("heatmap: {e}"))?,
    };
    let ghost_texts = match &ghost {
        // The ghost's own format reads each category as the number d3 sees (`gate_label_format`).
        Some(ghost) if ghost.format.is_some() || ghost.ruler.is_some() => {
            let values: Vec<f64> = y_domain.iter().map(|cat| crate::common::js_number(cat)).collect();
            Some(ghost.texts(&values, &y_domain)?)
        }
        _ => None,
    };

    // A title is drawn unless the style hides it (`axis_to_vl` sets
    // `title: null` only for an explicit `visible: false`); the text is the
    // authored label, else the field's own name.
    let x_title = crate::common::axis_title_text(&r.x, r.x_label.as_deref(), &r.field_labels)?;
    let y_title = crate::common::axis_title_text(&r.y, r.y_label.as_deref(), &r.field_labels)?;

    let gradient_labels = match &coloring {
        Coloring::Gradient { ticks, scale, .. } => {
            legend_labels(ticks, r.style.tooltip_format.as_ref().map(|f| f.spec.as_str()), scale.as_ref().and_then(ContinuousColor::pivot_span))?
        }
        Coloring::Categories(_) | Coloring::DateGradient { .. } => Vec::new(),
    };
    let legend_title = crate::families::legend::legend_title_text(&r.color, &r.legend, &r.field_labels)?;
    // The mirror's ghost rule layer strokes the same color, which turns a numeric
    // gradient into a symbol legend too: a stroked circle per rung.
    let ramp_legend = r.patterns.spec().is_some_and(|spec| spec.scale != board_model::palette::PatternKind::Categorical);
    let ladder = if ghost.is_some() || ramp_legend { symbol_ladder(&r, &coloring, &gradient_labels)? } else { Vec::new() };

    let (x_first_seen, y_first_seen) = (first_appearance(&rows, &r.x), first_appearance(&rows, &r.y));
    let (ax_x, ax_y) = (&r.style.axis_x, &r.style.axis_y);
    let paint = CellPaint {
        x_field: &r.x,
        y_field: &r.y,
        color_field: &r.color,
        fill: match &coloring {
            Coloring::Gradient { min, max, scale, .. } => CellFill::Gradient {
                colors: GradientColors::new(&r.style.color_gradient, scale.as_ref()),
                min: *min,
                max: *max,
                null_fill: r.style.color_gradient.null_color.as_deref(),
            },
            Coloring::Categories(scale) => CellFill::Categories(scale),
            Coloring::DateGradient { min, max, aware } => CellFill::Dates { min: *min, max: *max, aware: *aware },
        },
        tooltip: tooltip_value_title(&r)?.zip(r.style.tooltip_format.as_ref()).filter(|_| !r.wide_native_aria),
        native_aria: r.wide_native_aria,
        x_header: HeaderFmt::of(&payload.schema.rows, &rows, &r.x, ax_x)?,
        y_header: HeaderFmt::of(&payload.schema.rows, &rows, &r.y, ax_y)?,
        link: r.datum_link((x_grain.is_some(), y_grain.is_some(), kind == ColorKind::Dates)),
        mirror: ghost.is_some(),
        ghost_titles: None,
        patterns: &r.patterns,
        conditional: r.style.conditional.as_ref(),
        labels: CellLabeling::of(&r, &rows),
    };
    let cells = bind_cells(&rows, &x_domain, &y_domain, &paint)?;
    let marks = CellMarks::of(&r.style.rect_mark, payload.board_style.as_ref())?;
    let axis_rules = crate::families::heatmap::axis_label_rules(&r);
    if x_grain.is_some() {
        axis_rules.refuse_all("a date x axis draws its labels per tick")?;
    }
    let x_label_fills = axis_rules.category_fills(&x_domain, &rows)?;

    Ok(Bound {
        padding: payload.padding,
        board_style: payload.board_style.clone(),
        height: payload.height,
        x: Dimension { domain: x_domain, first_seen: x_first_seen, grain: x_grain, texts: x_texts, title: x_title },
        y: Dimension { domain: y_domain, first_seen: y_first_seen, grain: y_grain, texts: y_texts, title: y_title },
        coloring,
        ghost,
        ghost_texts,
        gradient_id: format!("heat_grad-{}", crate::contract::scoped_id(&r.id)),
        gradient_labels,
        legend_title,
        ladder,
        cells,
        marks,
        x_label_fills,
        r,
    })
}

/// The rungs of a symbol legend over a numeric color: each label with its fill.
fn symbol_ladder(r: &HeatmapResolved, coloring: &Coloring, labels: &[String]) -> Result<Vec<(String, String)>, String> {
    match coloring {
        Coloring::Gradient { min, max, ticks, scale } => labels
            .iter()
            .zip(ticks)
            .map(|(label, &tick)| {
                let colors = GradientColors::new(&r.style.color_gradient, scale.as_ref());
                let fill = match r.patterns.spec() {
                    Some(spec) if spec.scale != board_model::palette::PatternKind::Categorical => {
                        let end = if spec.scale == board_model::palette::PatternKind::Diverging && tick < 0.0 { min } else { max };
                        r.patterns.step(r.patterns.step_of(tick, *min, *max)?, &colors.at(*min, *max, *end)?)?.swatch("none", 0.0).fill
                    }
                    _ => colors.at(*min, *max, tick)?,
                };
                Ok((label.clone(), fill))
            })
            .collect(),
        Coloring::DateGradient { min, max, aware } => {
            date_legend_ticks(*min, *max, SYMBOL_LEGEND_TICK_COUNT, r.legend.values.as_deref(), *aware)?
                .into_iter()
                .map(|day| Ok((::bind::temporal::date_label(day, *aware, true)?, date_color(*min, *max, day))))
                .collect()
        }
        Coloring::Categories(_) => Ok(Vec::new()),
    }
}

/// A multi-measure heatmap (`y: [a, b]`) draws one rect layer per measure: x is the
/// row's x, the y band is the measure's own VALUE, and the measure's label colors
/// the cell on a shared categorical scale. The same cells fall out of a long fold
/// whose y is the folded value and whose color is the folded label.
pub(crate) fn fold_wide_y(payload: &Payload) -> Result<Option<Payload>, String> {
    let Some(names) = payload.resolved.get("y").and_then(Value::as_array) else { return Ok(None) };
    let measures: Vec<String> = names
        .iter()
        .map(|m| m.as_str().map(str::to_string).ok_or_else(|| format!("heatmap: y names the non-text measure {m}")))
        .collect::<Result<_, _>>()?;
    let field_labels: crate::common::FieldLabels = payload
        .resolved
        .get("field_labels")
        .map(|labels| Deserialize::deserialize(labels).map_err(|e| format!("heatmap payload: field_labels: {e}")))
        .transpose()?
        .unwrap_or_default();
    let labels = display_text::wide_measure_labels(&measures, &field_labels)?.labels;
    let mut rows = ::bind::wide::unfold_wide_rows(&payload.rows, &measures, None);
    for row in &mut rows {
        let measure = row_str(row, ::bind::wide::WIDE_KEY_FIELD);
        row.insert(::bind::wide::WIDE_LABEL_FIELD.to_string(), Value::String(labels[&measure].clone()));
    }
    let mut resolved = payload.resolved.clone();
    let fields = resolved.as_object_mut().ok_or("heatmap payload: resolved is not an object")?;
    if fields.get("y_label").is_none_or(Value::is_null) {
        fields.insert("y_label".into(), Value::String(crate::common::wide_measures_title(&measures, &field_labels)?));
    }
    fields.insert("wide_native_aria".into(), Value::Bool(true));
    fields.insert("y".into(), Value::String(::bind::wide::WIDE_VALUE_FIELD.into()));
    fields.insert("color".into(), Value::String(::bind::wide::WIDE_LABEL_FIELD.into()));
    fields.insert(
        "resolved_channels".into(),
        serde_json::json!({"color": {
            "channel": "color", "mode": "series", "data_field": ::bind::wide::WIDE_LABEL_FIELD, "quantitative_data": false
        }}),
    );
    Ok(Some(payload.with_inputs(resolved, rows).with_row_types(::bind::wide::unfold_wide_types(&payload.schema.rows, &measures)?)))
}
