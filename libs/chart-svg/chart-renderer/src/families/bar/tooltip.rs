//! The structured tooltip text of a bar datum.
//!
//! Ports `features/structured_tooltip.py::_cartesian_roles`/`_stack_group_total` for bar's own
//! modeled shapes: single-series, grouped, and stacked (zero/normalize), vertical or horizontal. Wide
//! (`chart.wide_measures`) and `chart.layers` combo charts are out of scope for this pass -- their
//! base marks paint with `aria_label: None`, never an approximate label.

use ::bind::formats::locale::active_number_locale;
use crate::common::ResolvedFormat;
use crate::families::legend::LegendConfig;
use ::bind::time_format::AuthoredTimeFormat;
use ::bind::temporal::{TimeUnit};

use std::collections::HashMap;

use super::legend::grouped_legend_domain;

/// The color scale's own display-order domain for the ORDER role, or
/// `None` when this shape doesn't rank (`emitters/bar.py`'s two branches):
/// a grouped bar ranks on `grouped_legend_domain` ONLY when a board-planned
/// category-color scale binds the field (`emitters/bar.py:1066-1102`'s
/// `category_scale_for` gate) -- `category_scale` is the SAME lookup the
/// fill color already uses, never a second derivation.
///
/// A stacked bar always ranks, but on WHICH domain is orientation-specific
/// and not a blanket reversal: `_emit_vertical` (bar.py:1125) sets
/// `display_order = list(reversed(order))` and bakes THAT into
/// `scale["domain"]` (`spatial_color_scale`'s third argument) --
/// `_series_order_role` (structured_tooltip.py:126-136) ranks over
/// `scale["domain"]`, so a vertical stacked bar ranks over the REVERSED
/// baseline-first `series_order`. `_emit_horizontal` (bar.py:1522-1524)
/// bakes `order` itself with no reversal ("the 'left-first' convention IS
/// baseline-first, no reversal needed") -- `reverse_for_vertical` is that
/// one orientation switch, set by each render fn's own caller.
pub(super) fn tooltip_order_domain(
    is_stacked: bool,
    is_grouped: bool,
    reverse_for_vertical: bool,
    series_order: &[String],
    color_domain: &[String],
    legend: &LegendConfig,
    category_scale: Option<&crate::common::CategoryColorScale>,
) -> Option<Vec<String>> {
    if is_stacked {
        Some(::bind::stack::stack_listed(series_order, reverse_for_vertical).into_iter().map(String::from).collect())
    } else if is_grouped && category_scale.is_some() {
        Some(grouped_legend_domain(color_domain, legend, &HashMap::new()))
    } else {
        None
    }
}

/// The stacked group-total footer (`("Σ", sum)`) for one category --
/// `_stack_group_total`'s footer always attaches once the stack/negative
/// gate passes (`emitters/bar.py`), so a category present in `cat_domain`
/// with no entry in `category_totals` is this port's own invariant broken,
/// never a silent partial: every painted segment came from a row that also
/// contributed to `category_totals`, so a miss here means the two disagree
/// on which rows exist.
pub(super) fn stack_group_total(
    category_totals: &HashMap<String, f64>,
    cat: &str,
) -> Result<(&'static str, f64), String> {
    let t = category_totals.get(cat).copied().ok_or_else(|| {
        format!("bar: internal error -- no stacked group total computed for category {cat:?}")
    })?;
    Ok(("Σ", t))
}

/// The channel titles of Vega-Lite's own description, which a facet panel's
/// marks carry in place of the structured tooltip (`StructuredTooltipFeature`
/// does not apply under `multiples`).
pub(super) struct NativeTitles {
    pub(super) x: String,
    pub(super) series: String,
}

/// One datum's structured-tooltip aria-label, or `None` when
/// `tooltip_labels` is false -- the shared body every one of bar's six
/// paint-loop arms (grouped/stacked/single-series, vertical/horizontal)
/// calls with its own `series`/`order`/`percent`/`total`, so the role
/// assembly is written once, not duplicated six times.
#[allow(clippy::too_many_arguments)]
pub(super) fn bar_datum_aria(
    tooltip_labels: bool,
    cat: &str,
    time: Option<&::bind::time_axis::TimeAxis>,
    detected_tu: Option<TimeUnit>,
    is_standard_date: bool,
    grain_format: Option<AuthoredTimeFormat>,
    series: Option<&str>,
    order: Option<i64>,
    value_title: &str,
    value_format: &ResolvedFormat,
    value: f64,
    percent: Option<f64>,
    total: Option<(&'static str, f64)>,
    extra: &[String],
    native: Option<&NativeTitles>,
) -> Result<Option<String>, String> {
    if !tooltip_labels {
        return Ok(None);
    }
    if let Some(titles) = native {
        let mut rows = vec![(titles.x.as_str(), cat.to_string()), (value_title, value_format.paint_hover(&active_number_locale(), value).map_err(|e| e.to_string())?)];
        rows.extend(series.map(|s| (titles.series.as_str(), s.to_string())));
        let mut label = crate::contract::native_label(&rows);
        for row in extra {
            label.push_str("; ");
            label.push_str(row);
        }
        return Ok(Some(label));
    }
    // `is_standard_date` is broader than `detected_tu.is_some()`: a standard-date x with no detected bucket still
    // heads its tooltip with its date, never the raw ISO text.
    let header = crate::contract::tooltip_header_text(cat, time.and_then(|t| t.date(cat)), detected_tu, is_standard_date, grain_format)?;
    let tt = crate::contract::BarTooltip {
        header: &header,
        series,
        order,
        value_title,
        value_format,
        percent,
        total,
        extra,
    };
    Ok(Some(crate::contract::bar_aria_label(&tt, value)?))
}

/// The description of a (category, series) pair a sparse stack lacks a row for:
/// Vega imputes it as a null datum, which the hover band still draws a bar for.
#[allow(clippy::too_many_arguments)]
pub(super) fn imputed_datum_aria(
    tooltip_labels: bool,
    cat: &str,
    time: Option<&::bind::time_axis::TimeAxis>,
    detected_tu: Option<TimeUnit>,
    is_standard_date: bool,
    grain_format: Option<AuthoredTimeFormat>,
    series: &str,
    order: Option<i64>,
) -> Result<Option<String>, String> {
    if !tooltip_labels {
        return Ok(None);
    }
    let header = crate::contract::tooltip_header_text(cat, time.and_then(|t| t.date(cat)), detected_tu, is_standard_date, grain_format)?;
    Ok(Some(crate::contract::imputed_aria_label(&header, series, order)))
}

#[cfg(test)]
mod tooltip_order_domain_tests {
    use super::*;

    /// `charts/bar-charts_7/region_revenue_by_category_vertical` (vertical,
    /// stack: zero): `series_order` is the descending-global-sum baseline
    /// order `[Electronics(197199), Accessories(152504), Tools(93320)]`;
    /// the reference ranks `Tools`=0, `Accessories`=1, `Electronics`=2 --
    /// the REVERSED domain.
    #[test]
    fn vertical_stacked_bar_ranks_over_the_reversed_domain() {
        let series_order =
            vec!["Electronics".to_string(), "Accessories".to_string(), "Tools".to_string()];
        let legend: LegendConfig = serde_json::from_value(serde_json::json!({
            "visible": true, "position": {"edge": "right", "align": "start", "overlay": false, "corners": [{"edge": "right", "align": "start"}]}, "direction": "vertical",
            "entry_gap": 10.0, "symbol": {"shape": null, "fill": null, "size": 10.0}, "background": "#ffffff", "opacity": 0.92, "padding": 0.0, "border": {"width": 0.0, "color": "#cccccc", "radius": 3.0}, "label": {"halo": 0.0, "font": {"size": 11.0}}, "title": {"font": {}},
        }))
        .unwrap();
        let domain =
            tooltip_order_domain(true, true, true, &series_order, &[], &legend, None).unwrap();
        assert_eq!(crate::contract::tooltip_order_rank(&domain, "Electronics"), 2);
        assert_eq!(crate::contract::tooltip_order_rank(&domain, "Accessories"), 1);
        assert_eq!(crate::contract::tooltip_order_rank(&domain, "Tools"), 0);
    }

    /// `charts/bar-charts_8/region_revenue_by_category` (horizontal, stack:
    /// zero): same `series_order`, but the reference ranks `Electronics`=0,
    /// `Tools`=2 -- the UNREVERSED domain ("left-first IS baseline-first").
    #[test]
    fn horizontal_stacked_bar_ranks_over_the_unreversed_domain() {
        let series_order =
            vec!["Electronics".to_string(), "Accessories".to_string(), "Tools".to_string()];
        let legend: LegendConfig = serde_json::from_value(serde_json::json!({
            "visible": true, "position": {"edge": "right", "align": "start", "overlay": false, "corners": [{"edge": "right", "align": "start"}]}, "direction": "vertical",
            "entry_gap": 10.0, "symbol": {"shape": null, "fill": null, "size": 10.0}, "background": "#ffffff", "opacity": 0.92, "padding": 0.0, "border": {"width": 0.0, "color": "#cccccc", "radius": 3.0}, "label": {"halo": 0.0, "font": {"size": 11.0}}, "title": {"font": {}},
        }))
        .unwrap();
        let domain =
            tooltip_order_domain(true, true, false, &series_order, &[], &legend, None).unwrap();
        assert_eq!(crate::contract::tooltip_order_rank(&domain, "Electronics"), 0);
        assert_eq!(crate::contract::tooltip_order_rank(&domain, "Accessories"), 1);
        assert_eq!(crate::contract::tooltip_order_rank(&domain, "Tools"), 2);
    }
}
