//! A custom chart's card inputs, read from the placement's style as the engine resolves them: the
//! width-tiered title font and the title style the Vega title block reads, the board's plain-digit
//! format specs `format` falls back to, the `variables` a template reads, and the failure of a
//! template that does not draw.

use bind::context::Context;
use std::collections::BTreeMap;

use board_model::style::style::Style;
use custom::family::{CustomRun, CustomStyle};
use bind::run::RunResult;
use board_model::ids::ItemId;
use diagnostic::{diag, Diagnostic};
use serde_json::{Map, Value as Json};

/// What a custom chart's card reads from `placed` at card width `width` (the width tier picks the title
/// font), inside `pad` (left, right, top, bottom).
pub(crate) fn style_of(placed: &Style, width: f64, pad: (f64, f64, f64, f64)) -> Result<CustomStyle, Diagnostic> {
    let (title_font, title_style) = layout::title::vega_title_style(placed, width)?;
    Ok(CustomStyle { title_font, title_style, padding: pad })
}

/// `board_sub_unit_specs` over the placement's formats.
pub(crate) fn sub_unit_specs(context: &Context, placed: &Style) -> Result<BTreeMap<String, String>, Diagnostic> {
    let aliases = bind::formats::aliases(&placed.formats);
    bind::formats::board_sub_unit_specs(bind::formats::Formats::new(&context.number_locale, Some(&aliases)))
}

/// Everything a custom chart's [`CustomRun`] and [`CustomStyle`] own for one placement at one card width.
pub(crate) struct Inputs {
    context: Context,
    pub style: CustomStyle,
    specs: BTreeMap<String, String>,
    family: String,
    numeral_features: Vec<String>,
    scope: String,
    suffix: String,
    board_ink: Option<String>,
}

impl Inputs {
    /// The inputs of chart `id`'s placement number `placement` (drawing order) in a card `width` wide.
    pub fn of(context: &Context, placed: &Style, board_ink: Option<&str>, id: &str, placement: usize, width: f64, card_padding: f64) -> Result<Self, Diagnostic> {
        let own = &placed.charts.padding;
        let pad = crate::slot::additive_padding(card_padding, own);
        Ok(Inputs {
            context: context.clone(),
            style: style_of(placed, width, pad)?,
            specs: sub_unit_specs(context, placed)?,
            family: placed.charts.font.family.as_str().to_string(),
            numeral_features: placed.fonts.get("numeral").and_then(|font| font.features.as_ref()).ok_or_else(|| diag::err_internal("style.fonts.numeral.features is unset after the theme cascade"))?.iter().map(|tag| tag.as_ref().to_string()).collect(),
            scope: layout::knockout::placed_scope(id, placement),
            suffix: if placement == 0 { String::new() } else { format!(".placed{placement}") },
            board_ink: board_ink.map(str::to_string),
        })
    }

    /// The run of one draw, with `budget` bytes of template output left.
    pub fn run<'a>(&'a self, variables: &'a Map<String, Json>, link_context: Option<&'a bind::links::LinkContext>, budget: u64) -> CustomRun<'a> {
        CustomRun { context: &self.context, variables, link_context, family: &self.family, numeral_features: &self.numeral_features, sub_unit_specs: &self.specs, board_ink: self.board_ink.as_deref(), budget, scope: &self.scope, placement_suffix: &self.suffix }
    }
}

/// The `variables` a template reads: the payload value of each (`build_chart_layout`, through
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

/// A template failure that draws as the chart's error card, a template past the
/// board's output budget included (`ERR-CUSTOM-RENDER`), becomes that chart's failure at `at`, whose card the slot's box holds.
pub(crate) fn failed(at: &ItemId, error: custom::family::DrawError) -> Diagnostic {
    crate::slot::scoped(at, error.diagnostic)
}
