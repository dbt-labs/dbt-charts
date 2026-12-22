//! A custom chart (`type: custom`) as bound: the template's resolved chart.
//!
//! What it reads: the template and its checked fields from normalize (`ChartStyles::templates`),
//! each color option resolved as a token against the scope's palettes and roles, the format every
//! returned column prints with on a built-in chart, the board's category pins and categorical
//! palette, the canvas, and the `style` tree (`style_tree`), its backgrounds the page and card colors painted
//! behind the chart. Also the color the board's category plan paints each value of each column it seats,
//! `color_for`'s color for a value no pin names. Layout
//! decides the width-tiered title font and the frame; none of it is bound here.

use crate::board::ChartStyles;
use crate::category_colors::{color_at, scale_for, CategoryColorScale};
use crate::bound::{Chart, Custom, CustomLink, Failure, Family};
use crate::derived::Placed;
use crate::formats::{column_format, Formats, Kind, Notation, Tiers};
use crate::kpi::declared_column_format;
use crate::links;
use crate::pattern::{self, PatternInput, PatternScale};
use crate::run::RunResult;
use board_model::board::Board;
use board_model::chart::custom_template::CustomTemplate;
use board_model::chart::CustomChart;
use board_model::ids::ChartId;
use board_model::palette::{resolve_token, ThemeColors};
use diagnostic::{diag, Diagnostic};
use model_core::Tri;
use serde_json::{json, Value as Json};
use std::collections::BTreeMap;

pub fn bind_custom(id: &ChartId, chart: &CustomChart, placed: &Placed, board: &Board, styles: &ChartStyles, run: &RunResult, scales: &[CategoryColorScale]) -> Result<Chart, Diagnostic> {
    let context = placed.context;
    let template: &CustomTemplate = styles.templates.get(id).ok_or_else(|| diag::err_internal(format!("the compiled board holds no template for the custom chart {id}")))?;
    let scope = placed.scope();
    let query = crate::hoisted(chart.shared.base.query.as_ref())?;
    let dataset = run.rows_of(query, id)?;
    if let Err(mismatch) = dataset.schema.check_rows(&dataset.rows) {
        let diagnostic = mismatch.into_diagnostic().with_sink_param("chart_id", json!(id.as_str()));
        let family = Err(Failure { chart: id.clone(), diagnostic: diagnostic.with_sink_param("source_path", json!(format!("charts.{id}"))), table: None });
        return Ok(Chart { title: None, subtitle: None, frame: None, family });
    }
    let aliases = crate::formats::aliases(&scope.formats);
    let formats = Formats::new(&context.number_locale, Some(&aliases));
    let public = placed.public_id;
    let palette = crate::palette_of(scope)?;
    let colors = ThemeColors {
        palettes: &scope.palettes.iter().map(|(role, name)| (role.clone(), name.as_str().to_string())).collect(),
        roles: &scope.roles,
        single_series: Some(&crate::single_series_colors(scope)?),
        category: Some(&palette),
    };
    let mut options = template.options.clone();
    for name in template.header.options.iter().filter(|(_, spec)| spec.kind == "color").map(|(name, _)| name) {
        if let Some(Json::String(token)) = options.get_mut(name) {
            *token = color_option(public, name, token, &colors)?;
        }
    }
    let first = dataset.rows.first();
    let mut column_formats = BTreeMap::new();
    for column in first.into_iter().flat_map(|row| row.keys()) {
        let declared = declared_column_format(board, query, &[column], formats, false)?;
        let tiers = Tiers { column: declared.as_ref(), ..Tiers::default() };
        // A template's `format` filter prints one value per call, so each stands alone: narrative (`$1.2k`).
        column_formats.insert(column.clone(), column_format(Kind::Number, tiers, formats, None, Some(Notation::Narrative), &[])?);
    }
    let category_pins = scope
        .charts
        .category_colors
        .iter()
        .map(|(column, binding)| {
            let pins = binding.values.iter().map(|(value, color)| Ok((value.clone(), crate::category_colors::pin_color(color.as_str(), &palette)?.to_string())));
            Ok((column.clone(), pins.collect::<Result<_, String>>()?))
        })
        .collect::<Result<_, String>>()
        .map_err(diag::err_internal)?;
    let mut board_colors = BTreeMap::new();
    for scale in scales {
        if scale_for(scales, &scale.field, &palette).is_none() {
            continue;
        }
        let colors = scale.slots.keys().map(|value| Ok((value.clone(), color_at(scale, value, &palette)?))).collect::<Result<BTreeMap<_, _>, String>>().map_err(diag::err_internal)?;
        board_colors.insert(scale.field.clone(), colors);
    }
    // A per-row link (one that names placeholders) is the template's own `<a>`, which always navigates the page: the
    // board's default `links.open` never reaches it, only an `open` the chart authors.
    let per_row_open = |template: &str, open| if template.contains("{{") { links::authored_open(chart.shared.base.link.as_ref()).unwrap_or(board_model::primitives::LinkOpen::Page) } else { open };
    let link = links::chart_link(chart.shared.base.link.as_ref(), links::automatic(run, public), board)?.map(|(template, open)| CustomLink { template: template.to_string(), open: per_row_open(template, open) });
    let fill = |text: &Option<board_model::facet::DisplayText>| crate::display_text::filled_chart_text(context, id, text.as_ref().map(|text| text.as_str()), styles, run, &aliases);
    let (title, subtitle) = (fill(&chart.shared.title)?, fill(&chart.shared.subtitle)?);
    let canvas = placed.canvas(&Tri::Unset, scope)?;
    // Series told apart by pattern take the bar's pattern style, drawn in the scope's first categorical color.
    let pattern = match (scope.palettes.contains_key(pattern::FILL_CATEGORY), palette.first()) {
        (true, Some(ink)) => {
            let input = PatternInput { board_ink: placed.ink(), by_series: true, ..PatternInput::of("series", None, &scope.charts.bar.pattern, None, ink) };
            Some(pattern::resolve(&input, PatternScale::Category, &pattern::roles(placed.style))?)
        }
        _ => None,
    };
    let mut style = crate::style_tree::style_tree(placed.scope)?;
    crate::style_tree::paint_backgrounds(&mut style, &placed.board_canvas()?, &canvas)?;
    let family = Ok(Family::Custom(Box::new(Custom {
        id: public.to_string(),
        link,
        template_name: template.name.clone(),
        template_source: template.source.clone(),
        channels: template.channels.clone(),
        options,
        column_options: template.header.options.iter().filter(|(_, spec)| matches!(spec.kind.as_str(), "column" | "columns")).map(|(name, _)| name.clone()).collect(),
        column_formats,
        category_pins,
        board_colors,
        palette,
        pattern,
        canvas,
        card: placed.card(&Tri::Unset, scope)?,
        style,
        rows: dataset.rows.clone(),
    })));
    Ok(Chart { title, subtitle, frame: None, family })
}

/// A color option that is a palette token is its hex; any other value stands.
/// A token no palette resolves is `ERR-CUSTOM-FIELDS`, the chart's error card.
fn color_option(chart: &str, name: &str, value: &str, colors: &ThemeColors) -> Result<String, Diagnostic> {
    if !color::is_color_token(value) {
        return Ok(value.to_string());
    }
    resolve_token(value, colors).map_err(|why| diag::err_custom_fields(chart, format!("option {} value {}: {}", pyrepr::py_str_repr(name), pyrepr::py_str_repr(value), why.0)))
}
