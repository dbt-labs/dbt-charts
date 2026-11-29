//! The legend view's glue over chart-renderer's `Payload` and `LegendEntry`: reading a view from a payload, narrowing a
//! chart's rows to it, and toggling a legend entry. The view and its laws live in `layout::legend_view`.

use scene::Node;
use serde_json::Value;

use crate::families::legend::{LegendAction, LegendConfig, LegendEntry, VegaLegend};
use bind::legend_view::{present_series, Variable};
use ::bind::links::setter;
use crate::Payload;
use measure::FontBook;
pub(crate) use ::layout::legend_view::{ClearBox, axis_rows, clear_control, direct_label, pin_plot_box, refit, shown, shown_among, unbake, Family, Inset, LegendView, Source, ViewFacts};

/// The view `payload` holds, `None` when the chart's legend does not hide series: `facts`
/// rules the shape out, a color-keyed link sets its variable instead (unless the variable
/// declares its options, which the legend then lists whole), a magnitude color has no
/// series, and a chart without a visible hover emphasis has no way to show an entry hidden.
/// A null param is a cleared one.
pub(crate) fn of(payload: &Payload, facts: &ViewFacts) -> Result<Option<LegendView>, String> {
    let Some(color) = facts.color else { return Ok(None) };
    let panel_axis = facts.panel_fields.contains(&color);
    if facts.wide || facts.layered || facts.continuous_color || panel_axis {
        return Ok(None);
    }
    let link = payload.resolved.get("link").and_then(Value::as_str).and_then(setter).filter(|(_, channel)| *channel == "color");
    let declared = link
        .and_then(|(name, _)| payload.variable_options.get(name).map(|options| (name, options)))
        .filter(|(_, declared)| seats_options(payload, color, &declared.options));
    let variable = declared.is_some();
    let unhideable = match facts.family {
        Family::Pie => !variable,
        Family::Scatter => variable,
        Family::Bar | Family::Line => false,
    };
    if unhideable || (facts.normalized && !variable) || (link.is_some() && !variable) || crate::board::is_magnitude_colored(&payload.resolved) {
        return Ok(None);
    }
    let Some(recede) = crate::selected::recede(payload)? else { return Ok(None) };
    let source = match declared {
        Some((name, declared)) => {
            let options = declared.options.iter().map(|option| ::bind::rows::cell_str(Some(option))).collect();
            let held = bind::legend_view::names(name, payload.variables.get(name))?;
            Source::Variable(Variable::new(name, declared.multiple, options, held, present_series(&payload.rows, color)))
        }
        // A faceted chart's panels would reflow or vanish as series hide: its legend only previews.
        None if !facts.panel_fields.is_empty() => return Ok(None),
        None => {
            let param = ::bind::legend_view::param(payload.chart_id()?);
            let shown = bind::legend_view::names(&param, payload.variables.get(&param))?;
            Source::Param(Variable::view(&param, shown, present_series(&payload.rows, color)))
        }
    };
    Ok(Some(LegendView::new(source, recede)))
}

/// Whether the board's scale for `color`, if it binds one, has a slot for every option.
fn seats_options(payload: &Payload, color: &str, options: &[Value]) -> bool {
    let scales = payload.resolved.get("category_colors").and_then(Value::as_array);
    let scale = scales.and_then(|scales| scales.iter().find(|scale| scale["field"] == color));
    let options: Vec<String> = options.iter().map(|option| ::bind::rows::cell_str(Some(option))).collect();
    scale.is_none_or(|scale| options.iter().all(|option| scale["slots"].get(option).is_some()))
}

/// A chart's payload over the rows a legend view leaves, and every row of the chart: the series,
/// their colors and the legend come from the whole rows, the marks from the shown ones.
pub(crate) struct Narrowed {
    pub(crate) payload: Payload,
    pub(crate) whole: Vec<serde_json::Map<String, Value>>,
}

/// `payload` over the rows of the shown series, with the whole rows beside it; `None` when this
/// view hides no row. `color` names each row's series.
pub(crate) fn narrowed(view: &LegendView, payload: &Payload, color: &str) -> Option<Narrowed> {
    let Source::Param(held) = view.source() else { return None };
    if !held.is_held() {
        return None;
    }
    let shown: Vec<_> = payload.rows.iter().filter(|row| view.shows(&::bind::rows::row_str(row, color))).cloned().collect();
    (shown.len() < payload.rows.len()).then(|| Narrowed { payload: payload.with_inputs(payload.resolved.clone(), shown), whole: payload.rows.to_vec() })
}

impl Narrowed {
    /// Whether the value axes refit to the shown rows. A view that shows no row leaves the axes
    /// of the whole chart: there is nothing to fit.
    pub(crate) fn refits_axes(&self) -> bool {
        !self.payload.rows.is_empty()
    }
}

/// `payload` as the chart would be drawn with no view: the plot box a view must keep.
pub(crate) fn unviewed(view: &LegendView, payload: &Payload) -> Box<Payload> {
    let mut whole = payload.clone();
    whole.variables.remove(view.param());
    Box::new(whole)
}

/// `entries` with each series' entry toggling this view, and a hidden series' receded. `keys`
/// pairs each entry with the series it names; an entry with none (a layer, a y title) is no series.
pub(crate) fn entries<'a>(view: &'a LegendView, entries: Vec<LegendEntry<'a>>, keys: &[Option<&'a str>]) -> Vec<LegendEntry<'a>> {
    assert_eq!(entries.len(), keys.len(), "one key per legend entry");
    entries
        .into_iter()
        .zip(keys)
        .map(|(entry, key)| LegendEntry {
            recede: key.and_then(|series| view.recede_of(series)),
            action: key.map(|series| LegendAction::Toggle { view, series }),
            ..entry
        })
        .collect()
}

/// The view `entries` toggle, if any.
pub(crate) fn toggled<'a>(entries: &[LegendEntry<'a>]) -> Option<&'a LegendView> {
    entries.iter().find_map(|entry| match entry.action {
        Some(LegendAction::Toggle { view, .. }) => Some(view),
        _ => None,
    })
}

/// The control of a boxed legend drawn at `origin`, in absolute coordinates, or `None` when the view
/// hides nothing or no candidate stays inside `inset`. Candidates in order: after the last entry
/// of a horizontal legend with no numeric legends stacked beside it, below the box, above the
/// box. "× CLEAR" wherever it fits, else "×" at the first candidate it fits. The box keeps its
/// size.
pub(crate) fn legend_clear(
    legend: &VegaLegend,
    entries: &[LegendEntry],
    cfg: &LegendConfig,
    origin: (f64, f64),
    inset: Inset,
    fonts: &FontBook,
) -> Result<Option<Node>, String> {
    let Some(view) = toggled(entries).filter(|view| view.clearable()) else { return Ok(None) };
    let ink = cfg.label.font.color.as_deref().ok_or("legend.label.font.color absent (theme required)")?;
    let (family, size, weight) = (cfg.label.font.family_or("sans-serif"), cfg.label.font.size_or(11.0), cfg.label.font.weight_str());
    let font = (family, size, weight.as_str(), cfg.label.font.style.as_deref().unwrap_or("normal"));
    let boxed = ClearBox {
        last_row: legend.grid.row_y.last().copied().unwrap_or(0.0),
        grid_width: legend.grid.width,
        swatch: legend.grid.size,
        pad: legend.pad,
        title_band: legend.title_band,
        height: legend.box_h(),
        vertical: cfg.direction == "vertical",
        numeric_beside: legend.stack.as_ref().is_some_and(|stack| stack.offsets.len() > usize::from(stack.base_block)),
    };
    ::layout::legend_view::legend_clear(view, &boxed, ink, font, origin, inset, |text, size| ::layout::chrome::font::measure_at_css_weight(fonts, text, family, size, &weight))
}

#[cfg(test)]
mod tests {
    use super::*;
    use scene::Shape;

    /// A horizontal legend of one chart's series, holding a view that hides all but `EMEA`, with
    /// numeric legends stacked beside it when `stacked`, and a box of `box_padding` around it when set.
    fn horizontal_legend_clear(stacked: bool, box_padding: Option<f64>) -> (Node, VegaLegend) {
        let payload: Payload = {
            let mut json: Value = serde_json::from_str(include_str!("../../fixtures/line_multi.json")).unwrap();
            json["board_style"]["hover_emphasis"] = serde_json::json!({"visible": true, "recede_contrast": 1.5});
            json["variables"] = serde_json::json!({"_dct_legend_line_multi": "EMEA"});
            json["resolved"]["legend"]["direction"] = serde_json::json!("horizontal");
            if let Some(padding) = box_padding {
                json["resolved"]["legend"]["background"] = serde_json::json!("#ffd966");
                json["resolved"]["legend"]["padding"] = serde_json::json!(padding);
            }
            serde_json::from_value(json).unwrap()
        };
        let facts = ViewFacts { family: Family::Line, color: Some("region"), panel_fields: vec![], wide: false, normalized: false, layered: false, continuous_color: false };
        let view = of(&payload, &facts).unwrap().expect("a view");
        let cfg: LegendConfig = serde_json::from_value(payload.resolved["legend"].clone()).unwrap();
        let fonts = FontBook::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../src/dbt_charts/core/render/fonts")).unwrap();
        let entries: Vec<LegendEntry> = ["EMEA", "AMER", "APAC"]
            .iter()
            .map(|series| LegendEntry { label: series, fill: "#336699", symbol: None, series_key: None, recede: None, action: Some(LegendAction::Toggle { view: &view, series }) })
            .collect();
        let mut legend = crate::families::legend::vega_legend(&entries, false, "", &cfg, &fonts).unwrap();
        if stacked {
            let beside = legend.box_w + 8.0;
            legend.stack = Some(crate::families::color_scale::LegendStack { offsets: vec![(0.0, 0.0), (beside, 0.0)], size: (beside + 120.0, legend.box_h()), base_block: true });
            legend.box_w = beside + 120.0;
        }
        let inset = Inset { top: 0.0, right: 600.0, bottom: 300.0 };
        let node = legend_clear(&legend, &entries, &cfg, (20.0, 100.0), inset, &fonts).unwrap().expect("a control fits");
        (node, legend)
    }

    #[test]
    fn clear_follows_a_horizontal_legends_last_entry_unless_numeric_legends_stand_beside_it() {
        let x = |node: &Node| match node.shape {
            Shape::Text { at, .. } => at.0,
            _ => unreachable!("the control is text"),
        };
        let (alone, legend) = horizontal_legend_clear(false, None);
        assert!(x(&alone) >= 20.0 + legend.grid.width, "after the entries: {}", x(&alone));
        let (stacked, _) = horizontal_legend_clear(true, None);
        assert_eq!(x(&stacked), 20.0, "below the stacked legends, not over them");
    }

    /// A boxed legend's entries sit its padding inside the box, and the control keeps to their row and
    /// stays past the box's right edge.
    #[test]
    fn clear_keeps_to_the_entry_row_of_a_boxed_legend() {
        let at = |node: &Node| match node.shape {
            Shape::Text { at, .. } => at,
            _ => unreachable!("the control is text"),
        };
        let (plain, _) = horizontal_legend_clear(false, None);
        let (boxed, legend) = horizontal_legend_clear(false, Some(7.0));
        assert_eq!(at(&boxed).1 - at(&plain).1, 7.0, "one padding down, on the entry row");
        assert!(at(&boxed).0 >= 20.0 + legend.block.0, "past the box: {}", at(&boxed).0);
    }
}
