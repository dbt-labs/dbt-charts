//! The board's root `<svg>`: its identity attributes and the theme facts the hover runtime reads off
//! it (`hover_runtime_attributes`).

use board_model::facet::FontWeightValue;
use pyrepr::float_repr;
use diagnostic::Diagnostic;
use super::assemble::{leaf, StylePatch};
use scene::{Attrs, Chars, Child, Element, Escape, Node, Role, Shape};

/// The root's attributes, the hover facts and the page title included; a live page's root is a flow box.
pub fn root_attrs(style: &StylePatch, family: &str, page_title: &str, rendered_at: &jiff::Timestamp, live: bool, cut_notice: Option<&str>) -> Result<Attrs, Diagnostic> {
    let background = leaf(style.background.as_ref(), "style.background")?.as_str();
    let highlight = leaf(style.comments.highlight.as_ref(), "style.comments.highlight")?.as_str();
    let highlight_new = leaf(style.comments.highlight_new.as_ref(), "style.comments.highlight_new")?.as_str();
    let muted = leaf(model_core::first_set(style.fonts.get("secondary").map(|font| font.color.as_ref())), "style.fonts.secondary.color")?.as_str();
    Ok(Attrs::new()
        .set("preserveAspectRatio", "xMinYMin meet")
        .set("style", "display: block;")
        .set("data-rendered-at", rendered_at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
        .set("data-dbt-page-title", page_title)
        .set("data-dbt-lang", display_text::language::active_language())
        .set("data-dbt-font-family", family)
        .set("data-dbt-tooltip-style", tooltip_json(style)?)
        .set("data-dbt-hover-emphasis", hover_json(style)?)
        .set("data-dbt-comment-highlight", highlight)
        .set("data-dbt-comment-highlight-new", highlight_new)
        .set("data-dbt-page-background", background)
        .set("data-dbt-muted-color", muted)
        .set_if(cut_notice.is_some(), "data-dbt-truncated-notice", cut_notice.unwrap_or_default())
        .set("aria-label", page_title)
        .set_if(live, "data-dbt-flow-box", ""))
}

/// `defs > style`: the page's stylesheet, after the 100-pixel grid pattern (`grid_pattern.svg`) when the page draws one.
pub fn defs(stylesheet: &str, grid: bool) -> Node {
    let style = Element {
        tag: "style".to_string(),
        attrs: Attrs::new().set("type", "text/css"),
        children: vec![Child::Text(Chars::new(stylesheet, Escape::Attr))],
    };
    let pattern = grid.then(|| {
        let ruler = Element {
            tag: "path".to_string(),
            attrs: Attrs::new().set("d", "M 100 0 L 0 0 0 100").set("fill", "none").set("stroke", "#e0e0e0").set("stroke-width", "1"),
            children: Vec::new(),
        };
        Node::element(Element {
            tag: "pattern".to_string(),
            attrs: Attrs::new().set("id", GRID_PATTERN).set("width", "100").set("height", "100").set("patternUnits", "userSpaceOnUse"),
            children: vec![Child::Element(ruler)],
        })
    });
    Node::new(Role::Chrome, Attrs::new(), Shape::Defs(pattern.into_iter().chain([Node::element(style)]).collect()))
}

/// The `id` of the grid pattern `defs` draws, which the page's background paints with.
pub const GRID_PATTERN: &str = "grid-pattern";

/// Python's `json.dumps` of an object: `", "` and `": "` separators; each value is already text.
fn object(entries: &[(&str, String)]) -> String {
    let body: Vec<String> = entries.iter().map(|(k, v)| format!("\"{k}\": {v}")).collect();
    format!("{{{}}}", body.join(", "))
}

/// A JSON array as Python's `json.dumps` writes it: `", "` between items.
fn array(items: impl IntoIterator<Item = String>) -> String {
    format!("[{}]", items.into_iter().collect::<Vec<_>>().join(", "))
}

fn text(s: &str) -> String {
    d3rs::py_str::json_string(s)
}

fn num(v: f64) -> String {
    float_repr(v)
}

fn weight(w: &FontWeightValue) -> String {
    match w {
        FontWeightValue::Name(name) => text(name),
        FontWeightValue::Number(n) => num(*n),
    }
}

/// The tooltip theme facts, as the JSON the hover runtime reads.
fn tooltip_json(style: &StylePatch) -> Result<String, Diagnostic> {
    let t = &style.charts.tooltip;
    let p = &t.padding;
    let slot = |slot: &board_model::style::axis::TooltipSlotStylePatch, name: &str| -> Result<String, Diagnostic> {
        let font = &slot.font;
        Ok(object(&[(
            "font",
            object(&[
                ("color", text(leaf(font.color.as_ref(), &format!("style.charts.tooltip.{name}.font.color"))?.as_str())),
                ("weight", weight(leaf(font.weight.as_ref(), &format!("style.charts.tooltip.{name}.font.weight"))?)),
            ]),
        )]))
    };
    Ok(object(&[
        ("background", text(leaf(t.background.as_ref(), "style.charts.tooltip.background")?.as_str())),
        ("lineHeight", num(leaf(t.line_height, "style.charts.tooltip.line_height")?)),
        ("maxWidth", num(leaf(t.max_width, "style.charts.tooltip.max_width")?)),
        ("gap", num(leaf(t.gap, "style.charts.tooltip.gap")?)),
        ("font", object(&[("size", num(leaf(t.font.size, "style.charts.tooltip.font.size")?))])),
        (
            "padding",
            object(&[
                ("top", num(leaf(p.top, "style.charts.tooltip.padding.top")?)),
                ("bottom", num(leaf(p.bottom, "style.charts.tooltip.padding.bottom")?)),
                ("left", num(leaf(p.left, "style.charts.tooltip.padding.left")?)),
                ("right", num(leaf(p.right, "style.charts.tooltip.padding.right")?)),
            ]),
        ),
        ("label", slot(&t.label, "label")?),
        ("value", slot(&t.value, "value")?),
        (
            "border",
            object(&[
                ("color", text(leaf(t.border.color.as_ref(), "style.charts.tooltip.border.color")?.as_str())),
                ("width", num(leaf(t.border.width, "style.charts.tooltip.border.width")?)),
                ("radius", num(leaf(t.border.radius, "style.charts.tooltip.border.radius")?)),
            ]),
        ),
        ("shadow", object(&[("visible", leaf(t.shadow.visible, "style.charts.tooltip.shadow.visible")?.to_string())])),
        (
            "swatch",
            object(&[
                ("size", num(leaf(t.swatch.size, "style.charts.tooltip.swatch.size")?)),
                ("radius", num(leaf(t.swatch.radius, "style.charts.tooltip.swatch.radius")?)),
            ]),
        ),
        ("activeMarker", text(leaf(t.active_marker, "style.charts.tooltip.active_marker")?.as_str())),
        ("groupLimit", leaf(t.group_limit, "style.charts.tooltip.group_limit")?.to_string()),
    ]))
}

/// The hover-emphasis theme facts, as the JSON the hover runtime reads.
fn hover_json(style: &StylePatch) -> Result<String, Diagnostic> {
    let h = &style.charts.hover_emphasis;
    Ok(object(&[
        ("visible", leaf(h.visible, "style.charts.hover_emphasis.visible")?.to_string()),
        ("recedeContrast", num(leaf(h.recede_contrast, "style.charts.hover_emphasis.recede_contrast")?)),
        ("dropLineColor", text(leaf(h.drop_line_color.as_ref(), "style.charts.hover_emphasis.drop_line_color")?.as_str())),
        ("dropLineWidth", num(leaf(h.drop_line_width, "style.charts.hover_emphasis.drop_line_width")?)),
        ("textInk", text(leaf(style.font.color.as_ref(), "style.font.color")?.as_str())),
        ("dropLineDash", array(leaf(h.drop_line_dash.as_ref(), "style.charts.hover_emphasis.drop_line_dash")?.iter().map(|d| num(*d)))),
    ]))
}

/// The light-ink form a focus draws the unfocused series in, as the JSON the focus runtime reads: the light-ink line's width and
/// dash, which also draw an unfocused bar's dotted outline, and that outline's width.
pub fn light_ink_json() -> Result<String, Diagnostic> {
    use crate::plot::constants::{LIGHT_INK_DASH_PX, LIGHT_INK_GAP_PX, LIGHT_INK_LINE_WIDTH_PX};
    Ok(object(&[
        ("lineWidth", num(LIGHT_INK_LINE_WIDTH_PX)),
        ("dash", array([LIGHT_INK_DASH_PX, LIGHT_INK_GAP_PX].map(num))),
        ("outline", num(crate::pattern::OUTLINE_W)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use board_model::facet::Color;

    /// The board's data attributes are JSON the host parses and the sweep compares byte for byte with
    /// `json.dumps`: `", "` and `": "` throughout, the dash array included.
    #[test]
    fn the_hover_emphasis_blob_reads_as_json_dumps_writes_it() {
        let mut style = StylePatch::default();
        let hover = &mut style.charts.hover_emphasis;
        hover.visible = Some(true);
        hover.recede_contrast = Some(1.5);
        hover.drop_line_color = Some(Color::try_from("#8A8C8F").unwrap());
        hover.drop_line_width = Some(1.0);
        hover.drop_line_dash = Some(vec![0.1, 2.5]);
        style.font.color = Some(Color::try_from("#1F2328").unwrap());
        assert_eq!(
            hover_json(&style).unwrap(),
            r##"{"visible": true, "recedeContrast": 1.5, "dropLineColor": "#8A8C8F", "dropLineWidth": 1.0, "textInk": "#1F2328", "dropLineDash": [0.1, 2.5]}"##,
        );
    }
}
