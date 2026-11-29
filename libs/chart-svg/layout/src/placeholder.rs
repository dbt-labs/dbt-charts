//! The placeholder fade: a chart drawn over placeholder data fades its whole drawing and lays the
//! board's overlay (`placeholder.py::add_placeholder_overlay`) over the canvas. One copy for every
//! family that fades; each hands in its overlay's resolved style.

use board_model::facet::FontWeightValue;
use board_model::style::board::PlaceholderStyle;
use d3rs::py_float::float_repr;
use diagnostic::{diag, Diagnostic};
use scene::{Attrs, Chars, Escape, Node, Role, Run, Shape};


/// The overlay's resolved style and text, as printed.
#[derive(Debug, Clone)]
pub struct Overlay<'a> {
    pub opacity: f64,
    pub background: &'a str,
    pub color: &'a str,
    pub size: f64,
    pub family: &'a str,
    pub weight: String,
    pub text: String,
}

/// The overlay's `font-weight` as production prints it: a number as Python's `repr` of the float it
/// resolves to (`500.0`), a keyword as authored.
pub fn weight_attr(weight: &FontWeightValue) -> String {
    match weight {
        FontWeightValue::Number(n) => float_repr(*n),
        FontWeightValue::Name(name) => name.clone(),
    }
}

/// The overlay's words cased by `case` (the chart's own font case; `None` leaves them as written).
pub fn cased(words: &str, case: Option<&str>) -> Result<String, String> {
    match case {
        Some(case) => display_text::case::apply_case(words, case),
        None => Ok(words.to_string()),
    }
}

/// The board's overlay as `add_placeholder_overlay` reads it: its text cased by `case` (the chart's own
/// font case; `None` leaves it as written), in the board's font `family`.
pub fn overlay<'a>(style: &'a PlaceholderStyle, case: Option<&str>, family: &'a str) -> Result<Overlay<'a>, Diagnostic> {
    let font = &style.overlay.font;
    let words = bind::theme_words::overlay_text(style)?;
    let text = cased(&words, case).map_err(diag::err_internal)?;
    Ok(Overlay {
        opacity: style.opacity,
        background: style.overlay.background.as_str(),
        color: font.color.as_str(),
        size: font.size,
        family,
        weight: weight_attr(&font.weight),
        text,
    })
}

/// `drawing` faded to the overlay's opacity, then the overlay over a `width` x `height` canvas.
pub fn faded(drawing: Vec<Node>, (width, height): (f64, f64), overlay: &Overlay) -> Vec<Node> {
    let wash = Node::rect(
        Role::Chrome,
        (0.0, 0.0, width, height),
        Attrs::new().quick("class", "dbt-pointer-inert").quick("fill", overlay.background),
    );
    let attrs = Attrs::new()
        .quick("class", "dbt-pointer-inert")
        .quick("text-anchor", "middle")
        .quick("dominant-baseline", "middle")
        .quick("font-family", overlay.family)
        .num("font-size", overlay.size)
        .quick("font-weight", overlay.weight.as_str())
        .quick("fill", overlay.color);
    let runs = vec![Run::Chars(Chars::new(overlay.text.clone(), Escape::Quick))];
    let label = Node::new(Role::Label, attrs, Shape::Text { at: (width / 2.0, height / 2.0), bounds: None, runs });
    vec![
        Node::group(Role::Chrome, Attrs::new().num("opacity", overlay.opacity), drawing),
        Node::group(Role::Chrome, Attrs::new().quick("class", "placeholder-overlay"), vec![wash, label]),
    ]
}
