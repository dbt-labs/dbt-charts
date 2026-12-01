//! The inherit links the generated cascade (`cascade.rs`) carries and production's `inherit_graph.py`
//! does not: where production reads a fallback at its consumer, the spine links it once. The inherit
//! ratchet (`tests/it/inherit/`) admits exactly these, and a host that reads the cascade as
//! production shapes it (`bind::style_tree`) drops them.

/// Whether the link `to <- from` (paths below `Style`) is the spine's alone:
/// - the bar value labels' font from the text mark's, at the global mount (`project_effective_tiers`);
/// - a map family's chart-level font from the enclosing `charts.font` (no production consumer reads
///   the family-root font's own leaves);
/// - a chart family's categorical color, whole when the family has none, else its single-series ink,
///   from the enclosing `charts.color.categorical` (`chart_style.py`'s chart-local fold and
///   `shared.py`'s `effective_single_series_palette` when the family's value is `None`).
pub fn is_rust_only_link(to: &str, from: &str) -> bool {
    let under = |to_root: &str, from_root: &str| {
        to.strip_prefix(to_root)
            .is_some_and(|rest| from.strip_prefix(from_root) == Some(rest))
    };
    under("charts.marks.bar.labels.font", "charts.marks.text.font")
        || ["geoshape", "point_map"]
            .iter()
            .any(|family| under(&format!("charts.{family}.font"), "charts.font"))
        || [
            "bar",
            "line",
            "area",
            "scatter",
            "histogram",
            "heatmap",
            "pie",
        ]
        .iter()
        .any(|family| {
            let base = format!("charts.{family}.color.categorical");
            (to == base && from == "charts.color.categorical")
                || (to == format!("{base}.single_series_palette")
                    && from == "charts.color.categorical.single_series_palette")
        })
}
