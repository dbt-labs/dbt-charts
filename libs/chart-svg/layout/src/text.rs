//! Multi-line labels: [`LINE_SEP`]-joined lines, their count and height, and the
//! text node that paints a `tspan` per line. Measuring them is the `measure`
//! crate's. Moved from chart-renderer (D-45); it imports them back.

use measure::LINE_SEP;
use scene::{Attrs, Chars, Escape, Node, Role, Run, Shape};

/// The number of lines a label paints on.
pub fn line_count(text: &str) -> usize {
    text.matches(LINE_SEP).count() + 1
}

/// Vega's default line height for text of `font_size`.
pub fn line_height(font_size: f64) -> f64 {
    font_size + 2.0
}

/// A text node painting `text`, whose lines [`LINE_SEP`] joins: one `tspan` per line, each after the first
/// a line height below the one before and back at the text's own `x`. Needs the `font-size` attribute.
pub fn label(role: Role, at: (f64, f64), attrs: Attrs, text: impl AsRef<str>) -> Node {
    let size = attrs.get_num("font-size").expect("a label carries its font-size");
    lines_label_node(role, at, attrs, &[text.as_ref().to_string()], None, at.0, line_height(size))
}

/// A label of one or more lines as one text mark: each line after the first is a `<tspan>` at `x`,
/// a line height below the one before, and a cut label carries its `full` text in a hover `<title>`.
pub fn lines_label_node(role: Role, at: (f64, f64), attrs: Attrs, lines: &[String], full: Option<&str>, x: f64, line_height: f64) -> Node {
    // A line an expression returned as several (`measure::LINE_SEP`) is several here too.
    let lines: Vec<&str> = lines.iter().flat_map(|line| line.split(measure::LINE_SEP)).collect();
    match lines.as_slice() {
        [line] => text_revealing_full_name(role, at, attrs, line, full),
        lines => {
            let mut runs: Vec<Run> = lines
                .iter()
                .enumerate()
                .map(|(i, line)| Run::Tspan {
                    x: (i > 0).then_some(x),
                    y: None,
                    dx: None,
                    dy: (i > 0).then_some(line_height),
                    attrs: Attrs::new(),
                    runs: vec![Run::Chars(Chars::new(*line, Escape::Attr))],
                })
                .collect();
            runs.extend(full.map(|full| Run::Title(Chars::new(full, Escape::Attr))));
            Node::new(role, attrs, Shape::Text { at, bounds: None, runs })
        }
    }
}

/// A text mark painting `shown`; when `full` is the untruncated text it was cut from, the
/// full text rides a `<title>` so hover reveals it.
pub fn text_revealing_full_name(role: Role, at: (f64, f64), attrs: Attrs, shown: &str, full: Option<&str>) -> Node {
    match full {
        Some(full) => {
            let runs = vec![Run::Chars(Chars::new(shown, Escape::Attr)), Run::Title(Chars::new(full, Escape::Attr))];
            Node::new(role, attrs, Shape::Text { at, bounds: None, runs })
        }
        None => Node::text(role, at, attrs, shown),
    }
}
