//! A custom chart's card inputs, read from the placement's style as production resolves them
//! (`_resolve_custom`, `compile/resolve/chart/custom.py`): the width-tiered title font and the title
//! style the Vega title block reads, the board's plain-digit format specs `format` falls back to, the
//! `variables` a template reads, and the failure of a template that does not draw.

use std::collections::BTreeMap;

use board_model::facet::FontWeightValue;
use board_model::style::font::FontStyle;
use board_model::style::style::Style;
use custom::family::{CustomRun, CustomStyle};
use bind::run::RunResult;
use board_model::ids::ItemId;
use diagnostic::{diag, Diagnostic};
use layout::chrome::font::Font;
use layout::chrome::title_style::{SubtitleStyle, TitlePosition, TitleStyle};
use serde_json::{Map, Value as Json};

fn weight(weight: &FontWeightValue) -> Json {
    match weight {
        FontWeightValue::Number(n) => Json::from(*n),
        FontWeightValue::Name(name) => Json::from(name.as_str()),
    }
}

fn font_of(font: &FontStyle) -> Font {
    Font {
        family: Some(font.family.as_str().to_string()),
        color: Some(font.color.as_str().to_string()),
        size: Some(font.size),
        weight: Some(weight(&font.weight)),
        line_height: Some(font.line_height),
        case: Some(font.case.as_str().to_string()),
        style: Some(font.style.as_str().to_string()),
        tabular_figures: false,
    }
}

/// What a custom chart's card reads from `placed` at card width `width` (the width tier picks the title
/// font), inside `pad` (left, right, top, bottom).
pub(crate) fn style_of(placed: &Style, width: f64, pad: (f64, f64, f64, f64)) -> Result<CustomStyle, Diagnostic> {
    let slot = &placed.charts.title;
    let (size, painted, family) = layout::title::chart_title_spec(placed, slot, width)?;
    let font = &slot.font;
    let title_font = Font {
        family: Some(family),
        color: Some(font.color.as_str().to_string()),
        size: Some(size),
        weight: Some(weight(&painted)),
        line_height: Some(font.line_height),
        case: Some(font.case.as_str().to_string()),
        style: Some(font.style.as_str().to_string()),
        tabular_figures: false,
    };
    let subtitle = &slot.base.subtitle;
    let title_style = TitleStyle {
        font: title_font.clone(),
        position: Some(TitlePosition { offset: slot.base.position.offset }),
        subtitle: Some(SubtitleStyle { font: font_of(&subtitle.font), max_lines: Some(subtitle.max_lines) }),
        max_lines: Some(slot.base.max_lines),
    };
    Ok(CustomStyle { title_font, title_style, padding: pad })
}

/// `board_sub_unit_specs` over the placement's formats.
pub(crate) fn sub_unit_specs(placed: &Style) -> Result<BTreeMap<String, String>, Diagnostic> {
    let aliases = bind::formats::aliases(&placed.formats);
    bind::formats::board_sub_unit_specs(bind::formats::Formats::new(Some(&aliases)))
}

/// Everything a custom chart's [`CustomRun`] and [`CustomStyle`] own for one placement at one card width.
pub(crate) struct Inputs {
    pub style: CustomStyle,
    specs: BTreeMap<String, String>,
    family: String,
    scope: String,
    suffix: String,
    board_ink: Option<String>,
}

impl Inputs {
    /// The inputs of chart `id`'s placement number `placement` (drawing order) in a card `width` wide.
    pub fn of(placed: &Style, board_ink: Option<&str>, id: &str, placement: usize, width: f64, card_padding: f64) -> Result<Self, Diagnostic> {
        let own = &placed.charts.padding;
        let pad = crate::slot::additive_padding(card_padding, own);
        Ok(Inputs {
            style: style_of(placed, width, pad)?,
            specs: sub_unit_specs(placed)?,
            family: placed.charts.font.family.as_str().to_string(),
            scope: layout::knockout::placed_scope(id, placement),
            suffix: if placement == 0 { String::new() } else { format!(".placed{placement}") },
            board_ink: board_ink.map(str::to_string),
        })
    }

    /// The run of one draw, with `budget` bytes of template output left.
    pub fn run<'a>(&'a self, variables: &'a Map<String, Json>, link_context: Option<&'a bind::links::LinkContext>, budget: u64) -> CustomRun<'a> {
        CustomRun { variables, link_context, family: &self.family, sub_unit_specs: &self.specs, board_ink: self.board_ink.as_deref(), budget, scope: &self.scope, placement_suffix: &self.suffix }
    }
}

/// The `variables` a template reads: production's payload value of each (`build_chart_layout`, through
/// `json_default`): the host's directory variables under the board's own, a variable with no value
/// `null`, a multiselect a list, a daterange its two ends (each `null` where it holds none) or the `[]`
/// a caller set, a date its ISO text.
pub(crate) fn context_variables(run: &RunResult) -> Result<Map<String, Json>, Diagnostic> {
    let mut variables = run.builtins.clone();
    for (name, value) in &run.variables {
        variables.insert(name.clone(), value.plain().map_err(diag::err_internal)?);
    }
    Ok(variables)
}

/// A template failure production draws as the chart's error card (`_render_callout_block`), a template past the
/// board's output budget included (`ERR-CUSTOM-RENDER`), becomes that chart's failure at `at`, whose card the slot's box holds.
pub(crate) fn failed(at: &ItemId, error: Box<custom::family::DrawError>) -> Diagnostic {
    crate::slot::scoped(at, error.diagnostic)
}
