//! A pie or donut's data: each wedge's value, fill, tooltip text and label, and a donut's center
//! total, and the attached tables a pie lists its slices in when the wheel cannot label them all.
//! What this slice does not model is refused by name.
//!
//! A chart naming neither `theta:` nor `color:` binds the query's columns by position (`positional.py`'s
//! `POSITIONAL_CHANNELS["pie"]` and `["donut"]`: one column is `theta`, two are `color, theta`; any other count is
//! `ERR-CHART-CHANNELS-UNBOUND`; a zero-row result draws the empty card), and one naming a channel but not `theta` is `ERR-CHART-CHANNELS-INCOMPLETE` (`diagnostic::channels`, which `normalize` checks by too). With no
//! `color:` channel every wedge paints one fill and no legend is drawn; the one column besides `theta`, if there is
//! exactly one (`infer_implicit_color_field`), still names the wedges in labels, tooltips and the attached table.
//!
//! Read off `charts.pie` with the family tier's background and padding. The data is each
//! wedge's theta, the compensated shares the label floor reads, the default label template with
//! the tooltip's voted format, wedge fills by row position, companion ink, tooltip text and a
//! donut's center total with its auto caption. A donut reads `charts.donut` over it
//! (`engine`'s style seam). The chart's own `style:`, a shared color field
//! and every field the slice does not draw are refused by name. `engine`'s `tests/it/board.rs`
//! draws the pie cases of `engine/tests/it/board_inputs/`.

use crate::context::Context;
use board_model::board::Board;
use board_model::chart::PieChart;
use board_model::ids::ChartId;
use board_model::primitives::{LinkOpen, PaletteChoice};
use board_model::rule::Auto;
use board_model::style::key::KeyType;
use board_model::style::pie::PieChartStyle;
use board_model::style::style::Style;
use column_types::ColumnType;
use d3rs::py_float::py_float_sum;
use diagnostic::{diag, Diagnostic};
use indexmap::IndexMap;
use model_core::{Engine, Tri};
use serde_json::{Map, Value};

use crate::derived::Placed;
use crate::formats::locale::{d3_format};
use crate::formats::{column_format, resolve_format_parts, AuthoredFormat, Formats, Kind, ResolvedFormat, Tiers};
use crate::board::declared_query;
use crate::kpi::{declared_column_format, declared_column_formats};
use crate::table;
use board_model::facet::FormatName;
use board_model::primitives::FormatSpec;
use board_model::style::table::TableColumnConfig;
use column_types::{ColumnTypes, Dataset};
use crate::label_template::{Scope, Template, TemplateError, Where, WhereError};
use board_model::variable_value::{Atom, VariableValue};
use d3rs::js_math::js_number_string;
use crate::bound::{SetterLink, TablePosition, CategoryExcess, Dominant, Empty, Failure, Family, Href, Listed, Pie, PieCenter, EmptyCard, PieLabel, PieLabeled, PieShort, PieSlice, PieTable, SlicePatch, Table};
use board_model::chart::conditional_formatting::Predicate;
use board_model::style::axis::AxisLabelFontConditional;
use board_model::style::marks::FontStyleConditional;
use board_model::style::pie::PieChartStyleConditional;
use crate::mark_conditional::{self, MarkPatch, Rule};
use board_model::style::table::CellAlign;
use crate::legend_position::placed_edge;
use crate::run::RunResult;
use std::borrow::Cow;

use crate::channels::infers_quantitative;
use crate::column_refs;
use crate::column_kind;
use crate::pattern::{self, PatternInput, ResolvedPattern};
use crate::category_colors::{self, CategoryColorScale};
use crate::rows::{cell_str, row_str_ref};
use crate::legend_view::{held_series, present_series, Variable};
use board_model::variable::InputType;

/// `WEDGE_LABEL_MIN_SHARE` in `core/constants/pie.py`: a slice labels only past this share.
const WEDGE_LABEL_MIN_SHARE: f64 = 0.08;
/// `INVISIBLE_SLICE_SHARE` in `core/constants/pie.py`: a slice under it is too small to print its share on.
const INVISIBLE_SLICE_SHARE: f64 = 0.02;

/// One slice at or above this share of the positive total makes the rest visually negligible (`pie_dominant_segment`).
const DOMINANT_SHARE: f64 = 0.95;

/// The tooltip role markers (`ROLE_HEADER_SWATCHED`, `MUTED`, `ROLE_TOTAL`): invisible code
/// points the front end splits a tooltip's rows by.
pub(crate) const ROLE_HEADER_SWATCHED: char = '\u{2064}';
pub(crate) const ROLE_TOTAL: char = '\u{2063}';
pub(crate) const MUTED: char = '\u{2060}';

/// Binds `chart` to its query's rows at the placement `placed`.
pub fn bind_pie(
    id: &ChartId,
    chart: &PieChart,
    donut: bool,
    board: &Board,
    run: &RunResult,
    placed: &Placed,
    scales: &[CategoryColorScale],
) -> Result<Result<Family, Failure>, Diagnostic> {
    let context = placed.context;
    let style = &placed.style.charts.pie;
    // A donut's style is already its `charts.donut` over `charts.pie` (the engine's style seam, `styles::donut_total`).
    let hole = style.inner_radius.get();
    let query = crate::hoisted(chart.radial.shared.base.query.as_ref())?;
    let spec = crate::placeholder::Spec { chart_type: if donut { "donut" } else { "pie" }, x: None, y: None, multiples: None };
    let dataset = run.rows_or_placeholder(context, query, id, &spec)?;
    let rows = dataset.rows.as_slice();
    // `expand_named_fonts` runs before resolve reads the chart: an unknown named font in any rule is
    // the chart's error, matched or not.
    let expanded = match mark_conditional::expand("pie", placed.public_id, &style.conditional, &placed.style.fonts) {
        Ok(expanded) => expanded,
        Err(diagnostic) => return Ok(Err(Failure { chart: id.clone(), diagnostic: diagnostic.with_sink_param("chart_id", placed.public_id.into()), table: None })),
    };
    // The engine raises, as the chart's error, a null or negative theta
    // (`validate_theta_values`), then a bad rule column (`resolve_mark_conditional`), then a visible
    // total with no hole to sit in.
    let resolve_error = |rows: &[Map<String, Value>]| {
        let total = (chart
            .radial
            .total
            .as_ref()
            .is_some_and(|total| total.visible)
            && hole <= 0.0)
            .then(|| {
                diag::err_pie_total_without_hole(format!("charts.{}.total", placed.public_id))
            });
        expanded
            .check(rows, &[])
            .err()
            .or(total)
            .map(|diagnostic| Failure {
                chart: id.clone(),
                diagnostic: diagnostic.with_sink_param("chart_id", placed.public_id.into()),
 table: None,
            })
    };
    let (theta, color) = match bound_channels(chart, query.is_some(), if donut { "donut" } else { "pie" }, placed.public_id, &dataset.rows) {
        Ok(channels) => channels,
        Err(diagnostic) => return Ok(Err(Failure { chart: id.clone(), diagnostic: diagnostic.with_sink_param("chart_id", placed.public_id.into()), table: None })),
    };
    let (theta, authored_color) = (theta.as_deref(), color.as_deref());
    // `pattern_series`: a pattern that is not the chart's `color:` splits the series on its own, so it is the color field.
    let authored_pattern = chart.pattern.pattern.as_ref().map(|column| column.as_str());
    // A theme that binds `palettes.fill_category` patterns a pie that authors no `pattern:` by its `color:` field (`identity_series`).
    let fill_series = crate::pattern::identity_series(placed.style.palettes.contains_key(crate::pattern::FILL_CATEGORY), authored_pattern, chart.radial.color.as_ref().map(|color| color.as_str()), &[], false, 0);
    let pattern_field = authored_pattern.or(fill_series);
    let color = pattern::series_field(pattern_field, authored_color, &[]);
    let automatic = match crate::tooltip::automatic_link(&chart.tooltip.tooltip, &chart.radial.shared.base, placed, board, run) {
        Err(error) if crate::tooltip::is_chart_error(&error) => return Ok(Err(Failure { chart: id.clone(), diagnostic: error, table: None })),
        automatic => automatic?,
    };
    let link = crate::links::chart_link(chart.radial.shared.base.link.as_ref(), automatic, board)?;
    // `?name={{ color }}` writes a board variable from the clicked slice (`layout::selected`); a select, radio
    // or multiselect it names lists its options in the legend (`legend_view`).
    let setter = link.and_then(|(template, _)| board_model::primitives::link_setter(template)).filter(|(_, channel)| *channel == "color");
    let held_view = crate::legend_view::chart_view(run, placed.public_id)?;
    let link_open = link.map_or(LinkOpen::Page, |(_, open)| open);
    let scope = placed.scope();
    let canvas = placed.canvas(&style.base.background.clone().map_or(Tri::Unset, Tri::Value), scope)?;
    let background = style.base.background.as_ref().map_or(placed.style.charts.background.as_str(), |c| c.as_str()).to_string();
    let title = placed.chart_text(context, id, chart.radial.shared.title.as_ref(), run)?;
    let subtitle = placed.chart_text(context, id, chart.radial.shared.subtitle.as_ref(), run)?;
    // `no_results::nothing_to_plot`: a query with no row draws the card's "No results" before any
    // column is read.
    if rows.is_empty() {
        if let Some(failure) = resolve_error(rows) {
            return Ok(Err(failure));
        }
        let headline = placed.style.charts.key.legend.base.label.element.font.clone();
        let empty = Some(EmptyCard { empty: Empty { filters: run.empty_filters_line(placed.public_id) }, headline });
        // No slice, so no table: layout draws the card and never reads these.
        let full = Ok(PieTable { heading: None, table: Table { columns: Vec::new(), empty: None, header_spans: Vec::new(), links: None, page: 1, page_runtime: false, row_levels: Vec::new(), row_roles: Vec::new(), pins: Default::default(), truncation: None, column_order: None }, value_widths: Vec::new(), slices: Vec::new() });
        return Ok(Ok(Family::Pie(Box::new(Pie { canvas, background, title, subtitle, hole, pattern: None, slices: Vec::new(), link_open, link: None, total: 0.0, center: None, held_view, table_position: table_position(placed, style), labeled: PieLabeled::Direct, listing_heading: String::new(), full, excess_categories: None, dominant: None, summary: None, magnitude_colored: false, empty, faded: run.env.is_placeholder }))));
    }
    let Some(theta) = theta else {
        return Err(diag::err_internal("a pie over rows binds its `theta` column"));
    };
    let identity = color.or_else(|| implicit_identity(rows, theta));
    // `validate_pie_theta` (resolve): a null theta, then a negative one, is the chart's error; a
    // text theta is `refuse_text_measures`' at render.
    let chart_error = |diagnostic: Diagnostic| Ok(Err(Failure { chart: id.clone(), diagnostic, table: None }));
    let null_rows = rows.iter().filter(|row| matches!(row.get(theta), Some(Value::Null))).count();
    if null_rows > 0 {
        return chart_error(diag::err_pie_null_theta(placed.public_id, null_rows, theta));
    }
    let negative_rows = rows.iter().filter(|row| row.get(theta).and_then(Value::as_f64).is_some_and(|v| v < 0.0)).count();
    if negative_rows > 0 {
        return chart_error(diag::err_pie_negative_theta(placed.public_id, negative_rows, theta));
    }
    if let Some(failure) = resolve_error(rows) {
        return Ok(Err(failure));
    }
    // `resolve_mark_conditional` computes the rules' aggregates after its column checks.
    let rules = match expanded.resolve(&dataset, &[]) {
        Ok(rules) => rules,
        Err(diagnostic) => return chart_error(diagnostic.with_sink_param("chart_id", placed.public_id.into())),
    };
    // `raise_missing_chart_column`: a channel naming a column the rows lack, in the model's field order.
    if let Some(error) = missing_column(chart, placed.public_id, theta, authored_color, pattern_field, query, rows) {
        return chart_error(error.with_sink_param("chart_id", placed.public_id.into()));
    }
    let color_kind = match identity {
        Some(field) => dataset.schema.get(field).map_err(diag::err_internal)?,
        None => &ColumnType::String,
    };
    if matches!(dataset.schema.get(theta).map_err(diag::err_internal)?, ColumnType::String) {
        let source_path = format!("charts.{}", placed.public_id);
        return chart_error(diag::err_chart_measure_is_text(theta).with_sink_param("source_path", source_path.into()).with_sink_param("chart_id", placed.public_id.into()));
    }
    // `python_float`: a cell Python's `float(cell or 0)` reads; `None` is a cell it cannot.
    let parsed: Option<Vec<f64>> = rows.iter().map(|row| python_float(row.get(theta))).collect();
    let mut names = Vec::with_capacity(rows.len());
    for row in rows {
        // `row_str`: a null color names the slice "", any other non-text value its JSON text.
        names.push(identity.map_or(Cow::Borrowed(""), |field| row_str_ref(row, field)));
    }
    let colored: Vec<bool> = rows.iter().map(|row| color.is_some_and(|field| !matches!(row.get(field), None | Some(Value::Null)))).collect();
    let palette = palette(style, scope)?;
    // With no `color:` channel every wedge paints the slice mark's authored color, else the
    // palette's first stop, and its label the authored label ink, else that stop's companion.
    let single_fill = match &style.marks.slice.color {
        Engine::Value(authored) => authored.as_str().to_string(),
        Engine::Rule(_) => palette[0].clone(),
    };
    let pattern = match pattern_field {
        Some(field) => resolved_pattern(placed, &dataset, field, authored_color.filter(|_| fill_series.is_none()), fill_series.is_some()).map(Some),
        None => authored_color.map(|field| pinned_pattern(placed, field)).transpose().map(Option::flatten),
    };
    let pattern = match pattern {
        Ok(pattern) => pattern,
        Err(diagnostic) => return chart_error(diagnostic.with_sink_param("chart_id", placed.public_id.into())),
    };
    let palette = pattern::inked_palette(palette, pattern.as_ref());
    let companions = palette.iter().map(|c| color::mark_ink(c, &canvas, placed.ink())).collect::<Result<Vec<_>, _>>().map_err(diag::err_internal)?;
    // `category_scale_for`: a field the board's plan seats (shared by charts, or pinned) paints each
    // slice its board slot (`category_paint`); any other paints the row's own palette slot
    // (`palette_slot`).
    let scale = color.and_then(|field| category_colors::scale_for(scales, field, &palette));
    // The shared reading of the first ten cells. A pie
    // that authors a gradient is refused by the board's bind, so the series reading is the only one.
    let magnitude_colored = match color {
        Some(field) => infers_quantitative(&dataset, field)?,
        None => false,
    };
    let linked = legend_variable(placed, board, run, authored_color, setter, magnitude_colored, scale, rows)?;
    let labels = &style.marks.slice.labels;
    // The numeric theta cells, then their sum.
    let numeric: Vec<f64> = parsed.clone().unwrap_or_else(|| rows.iter().filter_map(|row| row.get(theta).and_then(Value::as_f64)).collect());
    let vote: Vec<f64> = numeric.iter().copied().chain([py_float_sum(&numeric)]).collect();
    let board_tooltip = AuthoredFormat::named(placed.style.charts.tooltip.format.as_str());
    let aliases = crate::formats::aliases(&placed.style.formats);
    let formats = Formats::new(&context.number_locale, Some(&aliases));
    let declared = declared_column_format(board, query, &[theta], formats, false)?;
    let tooltip = column_format(Kind::Number, Tiers { column: declared.as_ref(), board: Some(&board_tooltip), ..Tiers::default() }, formats, None, None, &vote)?;
    let locale = &context.number_locale;
    let extra = match crate::tooltip::resolve(&chart.tooltip.tooltip, &chart.radial.labels.field_labels, board, query, rows, formats, placed.public_id) {
        Err(error) if crate::tooltip::is_chart_error(&error) => return Ok(Err(Failure { chart: id.clone(), diagnostic: error, table: None })),
        extra => extra?,
    };
    // A column's declared format is the author's; otherwise the default label shares the slices' places, where the
    // tooltip's format would print each at its own.
    let printed = if declared.is_some() { tooltip.clone() } else { tooltip.shared_places(&numeric)? };
    let template = match &labels.template {
        Some(authored) => authored.clone(),
        None => match default_label_template(if identity.is_some() { &labels.default_template.with_color } else { &labels.default_template.no_color }, &printed.prefix, &printed.spec, &printed.suffix, placed.public_id) {
            Ok(template) => template,
            Err(diagnostic) => {
                return chart_error(diagnostic.with_sink_param("chart_id", placed.public_id.into()))
            }
        },
    };
    // The template filter prints a raw spec, so a default label bounding a slice under 1 spells the bound out.
    let under_one = match labels.template.is_none() && printed.floors_under_one {
        true => {
            let theme = if identity.is_some() { &labels.default_template.with_color } else { &labels.default_template.no_color };
            let step = d3_format(&context.number_locale, &printed.spec, 1.0).map_err(diag::err_internal)?;
            let value_line = format!("{}{}{}", printed.prefix, crate::value_labels::bound(1.0, &step), printed.suffix);
            Some(Template::parse(&theme.replace("{value_line}", &value_line)))
        }
        false => None,
    };
    // `compute_shares` (resolve) reads the compensated sum and raises on a non-finite one; then the render stage's
    // `pie_totals` reads the plain sum, refusing a cell that is not a number and a total that is not positive.
    let render_failure = |diagnostic: Diagnostic, at_sizing: bool| {
        let mut diagnostic = diagnostic.with_sink_param("chart_id", placed.public_id.into());
        if at_sizing {
            diagnostic = diagnostic.with_sink_param("source_path", format!("charts.{}", placed.public_id).into());
        }
        Ok(Err(Failure { chart: id.clone(), diagnostic, table: None }))
    };
    let Some(thetas) = parsed else {
        return render_failure(diag::err_pie_theta_invalid(placed.public_id, format!("theta {theta:?} holds a value that is not a number")), true);
    };
    let shares_total = py_float_sum(&thetas);
    if !shares_total.is_finite() {
        let shown = if shares_total.is_nan() { "nan" } else if shares_total < 0.0 { "-inf" } else { "inf" };
        return render_failure(diag::err_pie_theta_invalid(placed.public_id, format!("theta {} sums to a non-finite total ({shown})", pyrepr::py_str_repr(theta))), true);
    }
    let total: f64 = thetas.iter().sum();
    if total <= 0.0 {
        return render_failure(diag::err_pie_theta_invalid(placed.public_id, "the total is zero, so there is nothing to draw"), true);
    }
    let shares: Vec<f64> = thetas.iter().map(|v| v / shares_total).collect();
    let field_labels = &chart.radial.labels.field_labels;
    let parsed_template = Template::parse(&template);
    let template = match parsed_template {
        Ok(template) => Some(template),
        Err(_) if !shares.iter().any(|&share| share > WEDGE_LABEL_MIN_SHARE) => None,
        Err(unmodeled) => return render_failure(Diagnostic::refused(unmodeled), false),
    };
    // A donut recipe's `where` is refused above, so only the chart's own reaches here.
    let keep = match labels.r#where.as_ref().map(|source| Where::parse(context, source.as_str())).transpose() {
        Ok(keep) => keep,
        Err(why) => return chart_error(diag::err_pie_label_where_unsupported(placed.public_id, why)),
    };
    if tooltip.spec.is_empty() {
        return Err(diag::err_internal("the tooltip format settles a spec"));
    }
    let value_title = field_display_text(theta, field_labels, placed.style.charts.key.legend.base.title.element.font.case.as_str())?;
    let key = pie_key(placed, style);
    let mut slices = Vec::with_capacity(rows.len());
    let mut swatches = Vec::with_capacity(rows.len());
    // `prepare_label_data` renders the authored template for every row its `where` keeps, whether or not the slice paints one.
    let mut label_chunks = Vec::new();
    for (idx, row) in rows.iter().enumerate() {
        let ruled = rules.patch(row)?;
        let patch = SlicePatch { fill: ruled.color.clone(), opacity: ruled.opacity, stroke: ruled.stroke.clone(), stroke_width: ruled.stroke_width };
        // A linked legend seats a series at its option's position, so a filter that leaves fewer slices recolors none.
        let slot = linked.as_ref().zip(authored_color).and_then(|(variable, field)| variable.slot(&row_str_ref(row, field))).unwrap_or(idx) % palette.len();
        let pattern_slot = match scale {
            Some(scale) if colored[idx] => category_colors::slot_for(scale, &names[idx], palette.len()).map_err(diag::err_internal)?,
            _ => slot,
        };
        let fill = match scale {
            Some(scale) if colored[idx] => category_colors::color_at(scale, &names[idx], &palette).map_err(diag::err_internal)?,
            _ if color.is_none() => single_fill.clone(),
            _ => palette[slot].clone(),
        };
        // An attached table's swatch is the row's palette slot even where the wedges share one fill; a rule's color is what its wedge paints.
        swatches.push(ruled.color.clone().unwrap_or_else(|| if color.is_none() { palette[slot].clone() } else { fill.clone() }));
        let share = thetas[idx] / total;
        let mut aria = Vec::new();
        if let Some(field) = identity {
            aria.push(format!("{ROLE_HEADER_SWATCHED}{}", tooltip_name(row, field)));
        }
        aria.extend([
            format!("%: {}", crate::formats::hover_share(&context.number_locale, share)?),
            format!("{MUTED}{value_title}: {}", tooltip.paint_hover(locale, thetas[idx])?),
        ]);
        aria.extend(extra.rows(context, row, &dataset.schema, locale)?);
        aria.push(format!("{MUTED}{ROLE_TOTAL}Σ: {}", tooltip.paint_hover(locale, total)?));
        let aria = aria.join("; ");
        let scope = Scope { row, theta_field: theta, color_field: identity, percent: share, total };
        // `prepare_label_data`: a slice its `where` rejects gets no label.
        let kept = match keep.as_ref().map(|w| w.holds(&scope.where_scope(&dataset, idx, rows.len()))) {
            None => true,
            Some(Ok(kept)) => kept,
            Some(Err(WhereError::Raised(message))) => {
                return chart_error(
                    Diagnostic::raised_by_resolve(message)
                        .with_sink_param("chart_id", serde_json::json!(placed.public_id)),
                );
            }
            Some(Err(WhereError::Unmodeled(why))) => return chart_error(diag::err_pie_label_where_unsupported(placed.public_id, why)),
        };
        if let (true, Some(_), Some(template)) = (kept, &labels.template, template.as_ref()) {
            if let Ok(chunks) = template.chunks(context, formats, &scope) {
                label_chunks.extend(chunks);
            }
        }
        let drawn = kept && key.visible && key.kind != KeyKind::Legend;
        // Drawn on a flat, fully opaque wedge the label takes the authored ink, else the wedge's own hue, pushed
        // light or dark until it reads; a donut, a patterned wedge or a faded one has no single color to judge by.
        let wedge = patch.fill.as_ref().unwrap_or(&fill);
        let opacity = patch.opacity.or(match style.marks.slice.opacity {
            Engine::Value(opacity) => Some(opacity),
            Engine::Rule(_) => None,
        });
        let on_fill = if !drawn || shares[idx] < INVISIBLE_SLICE_SHARE || hole > 0.0 || pattern.is_some() || opacity.is_some_and(|opacity| opacity < 1.0) {
            None
        } else {
            let authored = match (&ruled.label_color, color, &labels.font.color) {
                (Some(ink), _, _) => Some(ink.as_str()),
                (None, None, Engine::Value(authored)) => Some(authored.as_str()),
                _ => None,
            };
            Some(color::readable_ink_on_fill(authored.unwrap_or(wedge), wedge, color::label_ink_min_contrast()).map_err(diag::err_internal)?)
        };
        let short = on_fill.clone().map(|on_fill| d3_format(&context.number_locale, ".0%", share).map(|text| PieShort { text, on_fill })).transpose().map_err(diag::err_internal)?;
        let label = if drawn && shares[idx] >= INVISIBLE_SLICE_SHARE {
            let Some(template) = template.as_ref() else { return Err(diag::err_internal("a pie labels a slice only under a template that parses")) };
            let template = match &under_one {
                Some(Ok(under)) if thetas[idx] > 0.0 && thetas[idx] < 1.0 => under,
                _ => template,
            };
            let lines = match template.render(context, formats, &scope) {
                Ok(lines) => lines,
                Err(TemplateError::Raised(why)) => return render_failure(diag::err_labels_template_invalid(placed.public_id, why), false),
                Err(unmodeled) => return render_failure(Diagnostic::refused(unmodeled), false),
            };
            // A rule's fill replaces the slice's paint, so its label ink follows it unless the rule
            // inks the label itself.
            let ink = match (&ruled.label_color, &patch.fill) {
                (Some(ink), _) => ink.clone(),
                (None, Some(paint)) => color::label_ink(paint, &canvas, placed.ink()).map_err(diag::err_internal)?,
                (None, None) => match scale {
                    Some(scale) if colored[idx] => category_colors::ink_at(scale, &names[idx], &companions, &canvas, placed.ink()).map_err(diag::err_internal)?,
                    _ => match (color, &labels.font.color) {
                        (None, Engine::Value(authored)) => authored.as_str().to_string(),
                        (None, Engine::Rule(_)) => companions[0].clone(),
                        (Some(_), _) => companions[slot].clone(),
                    },
                },
            };
            (!lines.is_empty()).then_some(PieLabel { lines, ink, on_fill: on_fill.clone().filter(|_| shares[idx] > WEDGE_LABEL_MIN_SHARE), weight: ruled.label_weight.clone() })
        } else {
            None
        };
        let href = link.map(|(template, _)| slice_href(template, row, theta, color, run, placed.public_id)).transpose()?;
        slices.push(PieSlice { value: thetas[idx], fill, slot: pattern_slot, category: names[idx].to_string(), aria, label, short, href, patch });
    }
    // `merge_unset(board_pie, primary)`: a pie-typed chart whose own `style:` sets the hole takes the
    // donut's derived caption too.
    let auto = hole > 0.0 && (donut || own_hole(placed).is_some());
    if labels.template.is_some() {
        run.env.record(crate::run::Ledger::Labels(id.clone()), label_chunks);
    }
    let center = match center_caption(chart, auto, theta, field_labels)? {
        Some(caption) => Some(center(placed, donut, caption, declared.as_ref(), total, &vote, locale)?),
        None => None,
    };
    let link = link.zip(setter).map(|((template, _), (name, _))| SetterLink {
        template: template.to_string(),
        held: held_value(run, name),
        recede_contrast: Some(&placed.style.charts.hover_emphasis).filter(|hover| hover.visible).map(|hover| hover.recede_contrast),
        canvas: canvas.clone(),
    });
    let declared_name = declared.as_ref().map(|_| {
        let query = query.expect("a declared format names the chart's query");
        declared_column_formats(query.name().as_str(), declared_query(board, query).expect("a declared format names a query of the board"), &[theta]).map(|names| names[theta].clone())
    }).transpose()?;
    let attached = Attached { placed, board, run, rows, shares: &shares, swatches: &swatches, slices: &slices, identity, identity_kind: color_kind, theta, theta_kind: dataset.schema.get(theta).map_err(diag::err_internal)?, declared: declared.as_ref().zip(declared_name), formats };
    let attach = |listed: Vec<usize>, heading: Option<String>| attached_table(context, &attached, &listed, heading);
    let listing_heading = display_text::language::tr("pie.too_small_to_label", None, &[]).map_err(diag::err_internal)?;
    let labeled = labeled_mode(&shares, key, || {
        let small = (0..shares.len()).filter(|&i| shares[i] <= WEDGE_LABEL_MIN_SHARE).collect();
        attach(small, Some(listing_heading.clone()))
    });
    let full = attach((0..shares.len()).collect(), None);
    let excess_categories = color.and_then(|field| {
        let distinct = rows.iter().map(|row| distinct_key(row.get(field))).collect::<std::collections::BTreeSet<_>>().len();
        CategoryExcess::over(field, distinct, palette.len())
    });
    // `pie_dominant_segment`: two or more positive slices, one of them at or above `DOMINANT_SHARE` of their sum.
    let dominant = dominant_slice(&thetas, theta);
    let background = style.base.background.as_ref().map_or(placed.style.charts.background.as_str(), |c| c.as_str()).to_string();
    let summary = match identity {
        Some(field) => {
            let points = rows.iter().zip(&thetas).map(|(row, theta)| crate::summary::Point { x: tooltip_name(row, field), value: *theta }).collect();
            let facts = crate::summary::Facts { kind: crate::summary::Kind::Pie, ordered: false, measure: value_title, series: vec![crate::summary::Series { name: String::new(), points }] };
            crate::summary::describe(context, &facts, &|value| tooltip.paint_hover(locale, value))?
        }
        None => None,
    };
    Ok(Ok(Family::Pie(Box::new(Pie { canvas, background, title, subtitle, hole, pattern, slices, link_open, link, total, center, held_view, table_position: table_position(placed, style), labeled, listing_heading, full, excess_categories, dominant, summary, magnitude_colored, empty: None, faded: run.env.is_placeholder }))))
}

/// `resolve_pattern` over the chart's `pattern:` column and merged `style.pattern`.
/// `pie_dominant_segment`: two or more positive slices, one at or above [`DOMINANT_SHARE`] of their sum.
pub(crate) fn dominant_slice(thetas: &[f64], field: &str) -> Option<Dominant> {
    let positive: Vec<f64> = thetas.iter().copied().filter(|value| *value > 0.0).collect();
    let share = positive.iter().copied().fold(f64::NEG_INFINITY, f64::max) / py_float_sum(&positive);
    (positive.len() >= 2 && share >= DOMINANT_SHARE).then(|| Dominant { field: field.to_string(), share })
}

fn resolved_pattern(placed: &Placed, dataset: &Dataset, field: &str, color: Option<&str>, by_series: bool) -> Result<ResolvedPattern, Diagnostic> {
    let scale = pattern::pattern_scale(column_kind::field_kind(&dataset.schema, &dataset.rows, field)?, field)?;
    let local_ink = match placed.own.charts.pie.pattern.color.as_ref() {
        Tri::Value(ink) => Some(ink.as_str()),
        Tri::Unset | Tri::Null => None,
    };
    let single_color = placed.pie_single_series_ink()?;
    let resolved = pattern::resolve(&PatternInput { board_ink: placed.ink(), by_series, ..PatternInput::of(field, color, &placed.style.charts.pie.pattern, local_ink, &single_color) }, scale, &pattern::roles(placed.style))?;
    Ok(ResolvedPattern { pins: pattern::pins(placed.style, field), ..resolved })
}

/// The pattern of a pie that authors no `pattern:` but whose `color:` column the board pins in `category_patterns`.
fn pinned_pattern(placed: &Placed, field: &str) -> Result<Option<ResolvedPattern>, Diagnostic> {
    let single_color = placed.pie_single_series_ink()?;
    pattern::pinned(&PatternInput { board_ink: placed.ink(), ..PatternInput::of(field, Some(field), &placed.style.charts.pie.pattern, None, &single_color) }, placed.style)
}

/// A value as a link writes it: text, a number or a flag, as JS `String` prints it.
fn series_text(atom: &Atom) -> String {
    match atom {
        Atom::Text(text) | Atom::Date(text) => text.clone(),
        Atom::Int(number) => js_number_string(*number as f64),
        Atom::Float(number) => js_number_string(*number),
        Atom::Bool(flag) => flag.to_string(),
    }
}

/// The variable `name`'s held value as a link writes it, `None` when it holds nothing. A list or a date range is no series.
pub(crate) fn held_value(run: &RunResult, name: &str) -> Option<String> {
    match run.variables.get(name)? {
        VariableValue::One(atom) => Some(series_text(atom)).filter(|text| !text.is_empty()),
        VariableValue::Unset | VariableValue::Multiselect(_) | VariableValue::Daterange { .. } | VariableValue::EmptyRange => None,
    }
}

/// `LegendView::of` for a pie: the declared select, radio or multiselect its link sets from its color, which seats
/// each series at its option's palette slot. Without a visible hover emphasis there is no way to show an entry
/// unheld, and a color scale that does not seat every option cannot swatch them.
#[allow(clippy::too_many_arguments)]
pub(crate) fn legend_variable(placed: &Placed, board: &Board, run: &RunResult, color: Option<&str>, setter: Option<(&str, &str)>, magnitude_colored: bool, scale: Option<&CategoryColorScale>, rows: &[Map<String, Value>]) -> Result<Option<Variable>, Diagnostic> {
    let (Some(color), Some((name, _))) = (color, setter) else { return Ok(None) };
    let hover = &placed.style.charts.hover_emphasis;
    let Some(variable) = crate::links::choice_variable(&board.body, name).filter(|_| !magnitude_colored && hover.visible) else { return Ok(None) };
    let mut seen = std::collections::BTreeSet::new();
    let options: Vec<String> = category_colors::option_cells(name, variable, run, placed.styles)?.iter().filter(|cell| seen.insert(distinct_key(Some(cell)))).map(|cell| cell_str(Some(cell))).collect();
    if options.is_empty() || !options.iter().all(|option| scale.is_none_or(|scale| scale.slots.contains_key(option))) {
        return Ok(None);
    }
    let multiple = matches!(variable.input, Engine::Value(InputType::Multiselect));
    Ok(Some(Variable::new(name, multiple, options, held_series(run, name)?, present_series(rows, color))))
}

/// A cell's identity in Python's `set`: a null is one value, `1`, `1.0` and `True` are one, `-0.0` is `0.0`,
/// and `1` and `"1"` are two.
fn distinct_key(cell: Option<&Value>) -> String {
    match cell {
        Some(Value::Number(n)) => n.as_f64().map_or_else(|| format!("n{n}"), |v| format!("n{}", v + 0.0)),
        Some(Value::Bool(flag)) => format!("n{}", u8::from(*flag)),
        Some(Value::String(text)) => format!("s{text}"),
        other => format!("{other:?}"),
    }
}

/// `identity_string`: the tooltip header names the slice by its JSON text, so a null color reads `null`
/// where the fill, labels and tables read it as `row_str` does.
fn tooltip_name(row: &Map<String, Value>, color: &str) -> String {
    match row.get(color) {
        Some(Value::String(name)) => name.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

/// `row_href` over `pie_link_value`: the link's `{{ color }}` is the slice's name, `{{ theta }}` its
/// value, and any other name the row's column of that name; a pie has no `x` or `y`. An authored
/// href, the host's automatic one included, resolves in the host's link context, as a bar's and a table cell's do (`href::hosted`); its
/// scheme is checked.
fn slice_href(template: &str, row: &Map<String, Value>, theta: &str, color: Option<&str>, run: &RunResult, chart_id: &str) -> Result<Href, Diagnostic> {
    let fields = crate::links::LinkFields { color: color.map(crate::links::LinkField::raw), theta: Some(crate::links::LinkField::raw(theta)), ..Default::default() };
    crate::links::require_encoded(template, fields.encoded(), chart_id)?;
    let raw = crate::links::row_link(template, &fields, row)?;
    crate::links::resolve(&raw, run)
}

/// What the pie's `style.key` decides: whether the key is shown at all and its form.
#[derive(Clone, Copy)]
struct KeyForm {
    visible: bool,
    kind: KeyKind,
}

/// `auto` leaves the form to the slices, `legend` is the full attached table with no slice labels,
/// `direct` names the slices on the wedges and lists only the unlabeled ones in a table.
#[derive(Clone, Copy, PartialEq)]
enum KeyKind {
    Auto,
    Legend,
    Direct,
}

/// The pie's key as the pie family's patch over the board's `charts.key`.
fn pie_key(placed: &Placed, style: &PieChartStyle) -> KeyForm {
    let family = style.keyed.key.as_ref();
    let charts = &placed.style.charts.key;
    let kind = match family.and_then(|key| key.r#type.as_ref()).unwrap_or(&charts.r#type) {
        Engine::Value(KeyType::Legend) => KeyKind::Legend,
        Engine::Value(KeyType::Direct) => KeyKind::Direct,
        Engine::Rule(_) => KeyKind::Auto,
    };
    KeyForm { visible: family.and_then(|key| key.visible).unwrap_or(charts.visible), kind }
}

/// `field_display_text`: the chart's `field_labels` entry for `field` verbatim,
/// else the field's derived text in `case`.
pub(crate) fn field_display_text(field: &str, field_labels: &IndexMap<String, String>, case: &str) -> Result<String, Diagnostic> {
    match field_labels.get(field) {
        Some(label) => Ok(label.clone()),
        None => display_text::case::apply_case(&display_text::slug_to_text(field).map_err(diag::err_internal)?, case).map_err(diag::err_internal),
    }
}

/// `merge_authored_position`: a leaf the pie's patch sets, else the board's; an auto edge or align is none.
fn table_position(placed: &Placed, style: &PieChartStyle) -> TablePosition {
    let board = &placed.style.charts.key.legend.position;
    let own = style.keyed.key.as_ref().map(|key| &key.legend.position);
    let edge = match own.and_then(|position| position.edge.as_ref()) {
        Some(edge) => placed_edge(edge),
        None => placed_edge(&board.edge),
    };
    let align = match own.and_then(|position| position.align.as_ref()) {
        Some(align) => align,
        None => &board.leaves.align,
    };
    TablePosition {
        edge,
        align: match align {
            Engine::Rule(Auto::Auto) => None,
            Engine::Value(align) => Some(*align),
        },
    }
}

/// The hole the chart's own `style:` sets, which the engine reads from its own tier alone
/// (`"inner_radius" in normalized.style.model_fields_set`).
fn own_hole(placed: &Placed) -> Option<f64> {
    placed.own.charts.pie.inner_radius.as_ref().map(|hole| hole.get())
}

/// `positional.py`'s `POSITIONAL_CHANNELS["pie"]` (and `"donut"`): one column binds `theta`, two bind `color, theta`.
const RADIAL_SHAPES: &[(usize, &[&str])] = &[(1, &["theta"]), (2, &["color", "theta"])];

/// A pie's `(theta, color)` columns (`bind_channels`), theta in the result's spelling and color as authored: the chart's own when it names
/// `theta`, else, naming no column at all, the result's columns by position. Naming a column but not `theta` is
/// `ERR-CHART-CHANNELS-INCOMPLETE`. A result with no rows binds nothing and draws the empty card; rows holding no columns
/// are `ERR-CHART-CHANNELS-UNBOUND` (`unbound_error`).
fn bound_channels(chart: &PieChart, has_query: bool, family: &str, chart_id: &str, rows: &[Map<String, Value>]) -> Result<(Option<String>, Option<String>), Diagnostic> {
    let radial = &chart.radial;
    let columns: Vec<&str> = rows.first().map(|row| row.keys().map(String::as_str).collect()).unwrap_or_default();
    let at = |path: &str| format!("chart {} {path}", pyrepr::py_str_repr(chart_id));
    // `color:` stays as authored: the board's color plan (`channels.rs`, `checks.rs`) reads the authored spelling.
    let color = radial.color.as_ref().map(|color| color.as_str().to_string());
    if let Some(theta) = &radial.theta {
        return Ok((Some(column_refs::renamed(theta.as_str(), &columns, &at("theta"))?), color));
    }
    let named: Vec<&str> = [color.is_some().then_some("color"), chart.pattern.pattern.is_some().then_some("pattern")].into_iter().flatten().collect();
    let pinned: Vec<&str> = (!chart.tooltip.tooltip.is_empty()).then_some("tooltip").into_iter().collect();
    if let Some(error) = diagnostic::channels::incomplete(chart_id, family, &named, &pinned, &["theta"]) {
        return Err(error);
    }
    // `channel_error`: naming nothing with no query leaves no columns to bind by position.
    if !has_query {
        return Err(diag::err_chart_channels_no_query(chart_id, family, "`theta`"));
    }
    if rows.is_empty() {
        return Ok((None, None));
    }
    if columns.is_empty() {
        return Err(column_refs::unbound(chart_id, family, RADIAL_SHAPES, &columns));
    }
    let bound = column_refs::by_position(chart_id, family, RADIAL_SHAPES, &columns)?.unwrap_or_default();
    let column = |channel: &str| bound.iter().find(|(name, _)| *name == channel).map(|(_, column)| column.to_string());
    Ok((column("theta"), column("color")))
}

/// `infer_implicit_color_field`: with no `color:` the one column besides `theta` names the wedges without painting them;
/// two or more are ambiguous and name nothing.
fn implicit_identity<'a>(rows: &'a [Map<String, Value>], theta: &str) -> Option<&'a str> {
    let mut others = rows.first()?.keys().map(String::as_str).filter(|column| *column != theta);
    others.next().filter(|_| others.next().is_none())
}

/// `python_float`: the number Python's `float(cell or 0)` reads from a cell; `None` for a cell it cannot.
fn python_float(cell: Option<&Value>) -> Option<f64> {
    match cell {
        None | Some(Value::Null) => Some(0.0),
        Some(Value::Bool(flag)) => Some(f64::from(u8::from(*flag))),
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(text)) if text.is_empty() => Some(0.0),
        Some(Value::Array(items)) if items.is_empty() => Some(0.0),
        Some(Value::Object(fields)) if fields.is_empty() => Some(0.0),
        Some(_) => None,
    }
}

/// `raise_missing_chart_column` over a pie's channels (`color`, `pattern`, `theta`, then each tooltip column):
/// the first naming a column the rows lack. A result with no column passes.
fn missing_column(chart: &PieChart, chart_id: &str, theta: &str, color: Option<&str>, pattern: Option<&str>, query: Option<&board_model::ids::QueryId>, rows: &[Map<String, Value>]) -> Option<Diagnostic> {
    let mut available: Vec<&str> = rows.iter().flat_map(|row| row.keys().map(String::as_str)).collect();
    available.sort_unstable();
    available.dedup();
    let tooltips = chart.tooltip.tooltip.iter().enumerate().map(|(i, entry)| (format!("tooltip[{i}]"), entry.column.as_str()));
    let channels = [("color".to_string(), color), ("pattern".to_string(), pattern), ("theta".to_string(), Some(theta))].into_iter().filter_map(|(channel, column)| column.map(|column| (channel, column))).chain(tooltips);
    let (channel, column) = channels.into_iter().find(|(_, column)| !available.is_empty() && !available.contains(column))?;
    Some(diag::err_chart_column_not_in_result(chart_id, channel, column, query.map_or_else(String::new, |query| query.name().as_str().to_string()), available))
}

impl Rule for PieChartStyleConditional {
    fn predicate(&self) -> &Predicate {
        &self.predicate
    }

    fn predicate_mut(&mut self) -> &mut Predicate {
        &mut self.predicate
    }

    fn text_font(&self) -> Option<&FontStyleConditional> {
        self.marks.text.as_ref()?.font.as_ref()
    }

    fn axis_font(&self) -> Option<&AxisLabelFontConditional> {
        None
    }

    fn leaves(&self) -> Vec<&'static str> {
        let slice = self.marks.slice.as_ref();
        let stroke = slice.and_then(|s| s.stroke.as_ref());
        [
            (slice.is_some_and(|s| s.color.is_some()), "marks.slice.color"),
            (slice.is_some_and(|s| s.opacity.is_some()), "marks.slice.opacity"),
            (stroke.is_some_and(|s| s.color.is_some()), "marks.slice.stroke.color"),
            (stroke.is_some_and(|s| s.width.is_some()), "marks.slice.stroke.width"),
            (stroke.is_some_and(|s| s.dasharray.is_some()), "marks.slice.stroke.dasharray"),
        ]
        .into_iter()
        .filter_map(|(set, leaf)| set.then_some(leaf))
        .collect()
    }

    fn paint(&self, patch: &mut MarkPatch) {
        let Some(slice) = &self.marks.slice else { return };
        patch.color = slice.color.as_ref().map(|c| c.as_str().to_string()).or(patch.color.take());
        patch.opacity = slice.opacity.or(patch.opacity);
        if let Some(stroke) = &slice.stroke {
            patch.stroke = stroke.color.as_ref().map(|c| c.as_str().to_string()).or(patch.stroke.take());
            patch.stroke_width = stroke.width.as_ref().map(|w| w.get()).or(patch.stroke_width);
        }
    }
}

/// `labeled_mode` (resolve): the key decides first (`legend` is the full table alone, a hidden key the bare
/// wheel); otherwise a pie labels its big slices on the wheel, with a table of the slices too small to label
/// (at or under `WEDGE_LABEL_MIN_SHARE`), so every slice is named. Under an automatic key, a pie where no slice
/// clears that floor is only the table of every slice. Whether the box lets the labels stand is the size stage's call.
fn labeled_mode(shares: &[f64], key: KeyForm, small: impl FnOnce() -> Listed) -> PieLabeled {
    let smallest = shares.iter().copied().fold(f64::INFINITY, f64::min);
    if !key.visible {
        PieLabeled::Bare
    } else if key.kind == KeyKind::Legend || (key.kind != KeyKind::Direct && !shares.iter().any(|&share| share > WEDGE_LABEL_MIN_SHARE)) {
        PieLabeled::None
    } else if smallest <= WEDGE_LABEL_MIN_SHARE {
        PieLabeled::Hybrid(Box::new(small()))
    } else {
        PieLabeled::Direct
    }
}

/// Everything a pie's attached table reads besides the slices it lists.
struct Attached<'a> {
    placed: &'a Placed<'a>,
    board: &'a Board,
    run: &'a RunResult,
    rows: &'a [Map<String, Value>],
    shares: &'a [f64],
    swatches: &'a [String],
    slices: &'a [PieSlice],
    /// The column that names a slice, and its declared type.
    identity: Option<&'a str>,
    identity_kind: &'a ColumnType,
    theta: &'a str,
    theta_kind: &'a ColumnType,
    /// The format the query declares for the theta, as authored and as the value column's own.
    declared: Option<(&'a AuthoredFormat, FormatName)>,
    formats: Formats<'a>,
}

/// `attachment_for`: the synthetic `<id>__attached_table` chart over `plan_attachment`'s rows
/// (`project_pie_table_rows`), bound by the table family as any table is, with no header, no paging and no stripe
/// (layout sets those). The value column is under the format the query declares for the theta, else the type default.
/// An error the table raises is re-keyed to the pie, with the table's own as its cause.
fn attached_table(context: &Context, at: &Attached<'_>, listed: &[usize], heading: Option<String>) -> Result<PieTable, Diagnostic> {
    let scalar = |cell: Option<&Value>| match cell {
        None | Some(Value::Null) => Value::String(String::new()),
        Some(cell @ (Value::String(_) | Value::Number(_) | Value::Bool(_))) => cell.clone(),
        Some(other) => Value::String(pyrepr::py_str(other)),
    };
    let mut data = Vec::with_capacity(listed.len());
    for &i in listed {
        let share = d3_format(&context.number_locale, ".0%", at.shares[i]).map_err(diag::err_internal)?;
        let name = at.identity.map_or_else(|| Value::String(String::new()), |field| scalar(at.rows[i].get(field)));
        let row = [("swatch", Value::String(at.swatches[i].clone())), ("share", Value::String(share)), ("name", name), ("value", at.rows[i].get(at.theta).cloned().unwrap_or(Value::Null))];
        data.push(row.into_iter().map(|(key, cell)| (key.to_string(), cell)).collect::<Map<String, Value>>());
    }
    let schema = ColumnTypes::default().with("swatch", ColumnType::String).with("share", ColumnType::String).with("name", at.identity_kind.clone()).with("value", at.theta_kind.clone());
    let dataset = Dataset { truncation: None, rows: data.into(), schema, cell_text: Vec::new() };
    let column = |swatch: Option<bool>, align: Option<CellAlign>, format: Option<FormatSpec>| TableColumnConfig { visible: None, label: None, r#type: None, format, spark: None, swatch, list: None, width: None, max_width: None, align, header_max_lines: None, header_link: None, link: None, background: None, font: None, scale: None, glyph: None, glyph_color: None, conditional: Vec::new(), tooltip: Vec::new() };
    let columns: IndexMap<String, TableColumnConfig> = [
        ("swatch", column(Some(true), None, None)),
        ("share", column(None, Some(CellAlign::Right), None)),
        ("name", column(None, None, None)),
        ("value", column(None, Some(CellAlign::Right), at.declared.as_ref().map(|(_, name)| FormatSpec::Name(name.clone())))),
    ]
    .into_iter()
    .map(|(key, config)| (key.to_string(), config))
    .collect();
    let mut style = at.placed.style.clone();
    style.charts.table.columns = columns;
    let public_id = format!("{}__attached_table", at.placed.public_id);
    let id = ChartId::try_from(public_id.as_str()).map_err(diag::err_internal)?;
    let placed = Placed { chart: at.placed.chart, chain: at.placed.chain.clone(), style: &style, own: at.placed.own, scope: at.placed.scope, rhythm_slot: None, asks_labels: at.placed.asks_labels, asks_totals: at.placed.asks_totals, inks_labels: at.placed.inks_labels, authored_looks: at.placed.authored_looks, board_layer_labels: at.placed.board_layer_labels, public_id: &public_id, styles: at.placed.styles, context: at.placed.context };
    // The table reads no variable and no link: a wedge key is not a filter. It is never a row pool either, whatever the
    // page ships (an attached table is never a row pool).
    let run = RunResult { variables: IndexMap::new(), automatic_links: IndexMap::new(), env: crate::run::RenderEnv { page_runtime: false, ..at.run.env.clone() }, ..at.run.clone() };
    let source = table::Source { dataset: &dataset, query: None, chart: None, shared_scale: false, authored: None };
    let table = match table::bind_table(&id, &placed, at.board, &run, source)? {
        Ok(Family::Table(table)) => table,
        Ok(_) => return Err(diag::err_internal("a pie's attached table binds a table")),
        Err(failure) => return Err(failure.diagnostic.rekeyed(at.placed.public_id)),
    };
    let measured_format = at.declared.as_ref().map(|(format, _)| resolve_format_parts(format, at.formats)).transpose()?;
    let value_widths = listed.iter().map(|&i| value_width_text(context, at.slices[i].value, measured_format.as_ref())).collect::<Result<_, _>>()?;
    Ok(PieTable { heading, table, value_widths, slices: listed.to_vec() })
}

/// The value column is measured at its value under `,.0f` (or the column
/// format's own `.0%` or `$,.0f`) between the format's affixes, whatever the cell prints.
fn value_width_text(context: &Context, value: f64, format: Option<&ResolvedFormat>) -> Result<String, Diagnostic> {
    let spec = format.and_then(|f| f.raw.as_deref()).filter(|raw| matches!(*raw, ".0%" | "$,.0f")).unwrap_or(",.0f");
    let (prefix, suffix) = format.map_or(("", ""), |f| (f.prefix.as_str(), f.suffix.as_str()));
    Ok(format!("{prefix}{}{suffix}", d3_format(&context.number_locale, spec, value).map_err(diag::err_internal)?))
}

/// The palette a pie paints with: the board's categorical one.
pub(crate) fn palette(style: &PieChartStyle, scope: &Style) -> Result<Vec<String>, Diagnostic> {
    let board = style
        .color
        .categorical
        .as_ref()
        .or(scope.charts.color.categorical.as_ref())
        .ok_or_else(|| diag::err_internal("the total style holds `charts.color.categorical`"))?;
    match &board.palette {
        PaletteChoice::Colors(colors) | PaletteChoice::Grayed(colors, _) if !colors.is_empty() => Ok(colors.iter().map(|c| c.as_str().to_string()).collect()),
        PaletteChoice::Colors(_) | PaletteChoice::Grayed(..) => Err(diag::err_internal("the board palette names no color")),
        PaletteChoice::Name(name) => Err(diag::err_internal(format!("a palette name {name:?} reaches bind unresolved"))),
    }
}

/// `default_slice_label_template`: the theme's default label with `{value_line}` filled by the
/// tooltip's format, its affixes around `{{ value | format(<spec>) }}`. An affix holding `{` would
/// read as template syntax.
fn default_label_template(
    theme: &str,
    prefix: &str,
    spec: &str,
    suffix: &str,
    chart_id: &str,
) -> Result<String, Diagnostic> {
    for affix in [prefix, suffix] {
        if affix.contains('{') {
            return Err(diag::err_pie_slice_affix_brace(chart_id, affix));
        }
    }
    // The spec embedded in the quote kind it does not hold.
    let quote = match (spec.contains('\''), spec.contains('"')) {
        (false, _) => '\'',
        (true, false) => '"',
        (true, true) => return Err(diag::err_pie_slice_format_quotes(chart_id, spec)),
    };
    let value_line = format!("{prefix}{{{{ value | format({quote}{}{quote}) }}}}{suffix}", spec.replace('\\', "\\\\"));
    Ok(theme.replace("{value_line}", &value_line))
}

/// The center total's caption (`ChartTotal`): `None` for no center at all, else
/// `Some` of a donut's derived caption unless `total:` names one, the authored `total.label` of a
/// visible one (painted as written, never rendered as a template), or `Some(None)` for a visible
/// total with neither, which draws its value alone.
fn center_caption(chart: &PieChart, auto: bool, theta: &str, field_labels: &IndexMap<String, String>) -> Result<Option<Option<String>>, Diagnostic> {
    match &chart.radial.total {
        Some(total) if !total.visible => Ok(None),
        Some(total) => match &total.label {
            Some(label) => Ok(Some(Some(label.as_str().to_string()))),
            None if auto => auto_caption(theta, field_labels).map(|caption| Some(Some(caption))),
            None => Ok(Some(None)),
        },
        None if auto => auto_caption(theta, field_labels).map(|caption| Some(Some(caption))),
        None => Ok(None),
    }
}

/// The theta column's name as a total's caption, its `field_labels` entry when
/// the chart has one (painted as authored), else its derived name lowered inline.
fn auto_caption(theta: &str, field_labels: &IndexMap<String, String>) -> Result<String, Diagnostic> {
    let authored = field_labels.get(theta);
    let label = match authored {
        Some(label) => label.clone(),
        None => display_text::slug_to_text(theta).map_err(diag::err_internal)?,
    };
    let total_word = display_text::language::tr("pie.total_word", None, &[]).map_err(diag::err_internal)?;
    if label.to_lowercase().contains(&total_word.to_lowercase()) {
        return Ok(label);
    }
    let inline = match authored {
        Some(_) => label,
        None => display_text::inline_derived_label(&label).map_err(diag::err_internal)?,
    };
    display_text::language::tr("pie.total", None, &[("label", inline.as_str())]).map_err(diag::err_internal)
}

/// A pie's center total (`bind_center`): the formatted sum over `caption`.
fn center(
    placed: &Placed,
    donut: bool,
    caption: Option<String>,
    column: Option<&AuthoredFormat>,
    total: f64,
    vote: &[f64],
    locale: &crate::formats::locale::NumberLocale,
) -> Result<PieCenter, Diagnostic> {
    let context = placed.context;
    // `chart_total_format`: the chart's own `total.value.format`, its strongest layer.
    let own = match &placed.own.charts.pie.total.value.format {
        Tri::Value(format) => Some(crate::kpi::authored_number_time_format(format)),
        Tri::Unset | Tri::Null => None,
    };
    // `board_total_format`: the board's family tier, where a donut reads `charts.donut` over
    // `charts.pie` (the patch holds the board's pie copied in) and a pie reads `charts.pie`.
    let scope = placed.scope();
    let donut = scope.charts.donut.as_ref().filter(|_| donut).map_or(Tri::Unset, |patch| patch.total.value.format.as_ref());
    let pie = scope.charts.pie.total.value.format.as_ref().map_or(Tri::Unset, Tri::Value);
    let board = crate::formats::authored_over(&[donut, pie]);
    let aliases = crate::formats::aliases(&placed.style.formats);
    let tiers = Tiers { own: own.as_ref(), column, board: board.as_ref(), ..Tiers::default() };
    let format = column_format(Kind::Number, tiers, Formats::new(&context.number_locale, Some(&aliases)), Some("integer"), None, vote)?;
    Ok(PieCenter { value: format.paint(locale, total)?, caption })
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUTO: KeyForm = KeyForm { visible: true, kind: KeyKind::Auto };

    #[test]
    fn the_shares_alone_decide_the_labeled_mode() {
        let small = || Ok(PieTable { heading: None, table: Table { columns: Vec::new(), empty: None, header_spans: Vec::new(), links: None, page: 1, page_runtime: false, row_levels: Vec::new(), row_roles: Vec::new(), pins: Default::default(), truncation: None, column_order: None }, value_widths: Vec::new(), slices: Vec::new() });
        assert_eq!(labeled_mode(&[0.5, 0.3, 0.2], AUTO, small), PieLabeled::Direct);
        assert!(matches!(labeled_mode(&[0.6, 0.25, 0.14, 0.01], AUTO, small), PieLabeled::Hybrid(_)));
        assert_eq!(labeled_mode(&[1.0 / 14.0; 14], AUTO, small), PieLabeled::None);
        // A slice at the label floor is not labeled (`share > WEDGE_LABEL_MIN_SHARE`), so the table names it.
        assert!(matches!(labeled_mode(&[0.08, 0.08, 0.84 / 2.0, 0.84 / 2.0], AUTO, small), PieLabeled::Hybrid(_)));
        assert!(matches!(labeled_mode(&[0.35, 0.21, 0.14, 0.10, 0.08, 0.07, 0.05], AUTO, small), PieLabeled::Hybrid(_)));
        assert_eq!(labeled_mode(&[0.08; 12].iter().chain(&[0.04]).copied().collect::<Vec<_>>(), AUTO, small), PieLabeled::None);
    }

    #[test]
    fn a_legend_key_is_the_full_table_alone_whatever_the_shares() {
        let small = || Ok(PieTable { heading: None, table: Table { columns: Vec::new(), empty: None, header_spans: Vec::new(), links: None, page: 1, page_runtime: false, row_levels: Vec::new(), row_roles: Vec::new(), pins: Default::default(), truncation: None, column_order: None }, value_widths: Vec::new(), slices: Vec::new() });
        let legend = KeyForm { visible: true, kind: KeyKind::Legend };
        assert_eq!(labeled_mode(&[0.5, 0.3, 0.2], legend, small), PieLabeled::None);
        assert_eq!(labeled_mode(&[0.6, 0.25, 0.14, 0.01], legend, small), PieLabeled::None);
    }

    #[test]
    fn a_direct_key_labels_the_wedges_and_never_reaches_the_full_table() {
        let small = || Ok(PieTable { heading: None, table: Table { columns: Vec::new(), empty: None, header_spans: Vec::new(), links: None, page: 1, page_runtime: false, row_levels: Vec::new(), row_roles: Vec::new(), pins: Default::default(), truncation: None, column_order: None }, value_widths: Vec::new(), slices: Vec::new() });
        let direct = KeyForm { visible: true, kind: KeyKind::Direct };
        assert_eq!(labeled_mode(&[1.0 / 14.0; 14], AUTO, small), PieLabeled::None);
        assert!(matches!(labeled_mode(&[1.0 / 14.0; 14], direct, small), PieLabeled::Hybrid(_)));
        assert!(matches!(labeled_mode(&[0.6, 0.35, 0.05], direct, small), PieLabeled::Hybrid(_)));
        assert_eq!(labeled_mode(&[0.5, 0.3, 0.2], direct, small), PieLabeled::Direct);
    }

    #[test]
    fn a_hidden_key_is_the_bare_wheel_whatever_its_type() {
        let small = || Ok(PieTable { heading: None, table: Table { columns: Vec::new(), empty: None, header_spans: Vec::new(), links: None, page: 1, page_runtime: false, row_levels: Vec::new(), row_roles: Vec::new(), pins: Default::default(), truncation: None, column_order: None }, value_widths: Vec::new(), slices: Vec::new() });
        for kind in [KeyKind::Auto, KeyKind::Legend, KeyKind::Direct] {
            let hidden = KeyForm { visible: false, kind };
            assert_eq!(labeled_mode(&[1.0 / 14.0; 14], hidden, small), PieLabeled::Bare);
            assert_eq!(labeled_mode(&[0.6, 0.25, 0.14, 0.01], hidden, small), PieLabeled::Bare);
        }
    }

    #[test]
    fn a_spec_holding_both_quote_kinds_is_the_charts_error() {
        let refused = default_label_template("{value_line}", "", "a'b\"c", "", "p").unwrap_err();
        assert_eq!(
            refused.code,
            diagnostic::codes::ERR_PIE_SLICE_FORMAT_QUOTES.id
        );
    }

    #[test]
    fn an_affix_holding_a_brace_is_the_charts_error() {
        let refused = default_label_template("{value_line}", "{", ",.0f", "", "p").unwrap_err();
        assert_eq!(
            refused.code,
            diagnostic::codes::ERR_PIE_SLICE_AFFIX_BRACE.id
        );
    }

    #[test]
    fn one_slice_at_ninety_five_percent_of_two_or_more_positive_slices_dominates() {
        assert_eq!(dominant_slice(&[95.0, 5.0], "n"), Some(Dominant { field: "n".to_string(), share: 0.95 }));
        assert_eq!(dominant_slice(&[94.0, 6.0], "n"), None);
        // Zero slices count for nothing and a lone positive slice has nothing to dominate.
        assert_eq!(dominant_slice(&[100.0, 0.0], "n"), None);
        assert_eq!(dominant_slice(&[], "n"), None);
        assert_eq!(dominant_slice(&[97.0, 0.0, 3.0], "n").map(|d| d.share), Some(0.97));
    }

    #[test]
    fn a_spec_is_embedded_in_the_quote_kind_it_does_not_hold() {
        assert_eq!(default_label_template("{value_line}", "$", ",.0f", "!", "p").unwrap(), "${{ value | format(',.0f') }}!");
        assert_eq!(default_label_template("{value_line}", "", "a'b", "", "p").unwrap(), "{{ value | format(\"a'b\") }}");
    }
}
