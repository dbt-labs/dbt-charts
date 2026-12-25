//! Multi-line labels: [`LINE_SEP`]-joined lines, their count and height, and the
//! text node that paints a `tspan` per line. Measuring them is the `measure`
//! crate's.

use crate::plot::rail::RailFonts;
use measure::LINE_SEP;
use scene::{Attrs, Bounds, Chars, Escape, Node, Role, Run, Shape};

/// The number of lines a label paints on.
pub fn line_count(text: &str) -> usize {
    text.matches(LINE_SEP).count() + 1
}

/// Vega's default line height for text of `font_size`.
pub fn line_height(font_size: f64) -> f64 {
    font_size + 2.0
}

/// A stretch of one text mark's characters in one face, as SVG paints them: `x` is where the chunk it belongs to
/// begins, and `y` is its baseline.
pub struct Part<'a> {
    pub text: String,
    pub baseline: f64,
    pub face: Option<(&'a str, f64, &'a str)>,
    pub dx: f64,
}

/// The chunks `runs` paint as text anchored at `at`, each with where it begins: an absolute `x` or `y` on a `tspan`
/// starts one (at the end of the one before when it gives no `x`), and a `tspan`'s own face attributes override `base`.
/// Whitespace between the runs paints no width.
pub fn chunks<'a>(at: (f64, f64), runs: &'a [Run], base: Option<(&'a str, f64, &'a str)>, mut end_of: impl FnMut(f64, &[Part<'a>]) -> Result<f64, String>) -> Result<Vec<(f64, Vec<Part<'a>>)>, String> {
    let mut chunks: Vec<(f64, Vec<Part<'a>>)> = vec![(at.0, Vec::new())];
    let mut baseline = at.1;
    for run in runs {
        match run {
            Run::Title(_) => {}
            Run::Chars(chars) => {
                if !chars.text.trim().is_empty() {
                    chunks.last_mut().expect("starts with a chunk").1.push(Part { text: chars.text.clone(), baseline, face: base, dx: 0.0 });
                }
            }
            Run::Tspan { x, y, dx, dy, attrs, runs } => {
                if x.is_some() || y.is_some() {
                    let (start, parts) = chunks.last().expect("starts with a chunk");
                    let next = match x {
                        Some(x) => *x,
                        None => end_of(*start, parts)?,
                    };
                    chunks.push((next, Vec::new()));
                }
                baseline = y.unwrap_or(baseline) + dy.unwrap_or(0.0);
                let text: String = runs.iter().filter_map(|r| if let Run::Chars(c) = r { Some(c.text.as_str()) } else { None }).collect();
                let face = match (attrs.get("font-family").or(base.map(|b| b.0)), font_size(attrs).or(base.map(|b| b.1)), attrs.get("font-weight").or(base.map(|b| b.2))) {
                    (Some(family), Some(size), weight) => Some((family, size, weight.unwrap_or("normal"))),
                    _ => None,
                };
                if !text.trim().is_empty() {
                    chunks.last_mut().expect("starts with a chunk").1.push(Part { text, baseline, face, dx: dx.unwrap_or(0.0) });
                }
            }
        }
    }
    Ok(chunks)
}

/// The characters `runs` paint, line by line: the text of each chunk with its baseline, the first part's.
pub fn lines(at: (f64, f64), runs: &[Run]) -> Vec<(String, (f64, f64))> {
    let chunks = chunks(at, runs, None, |start, _| Ok(start)).expect("no measuring here");
    let mut lines: Vec<(String, (f64, f64))> = Vec::new();
    for (x, parts) in chunks {
        for part in parts {
            match lines.last_mut() {
                Some((text, (_, y))) if *y == part.baseline => text.push_str(&part.text),
                _ => lines.push((part.text, (x, part.baseline))),
            }
        }
    }
    lines
}

/// The `font-size` of `attrs`, written as a number or as the text a producer printed.
fn font_size(attrs: &Attrs) -> Option<f64> {
    attrs.get_num("font-size").or_else(|| attrs.get("font-size")?.parse().ok())
}

/// The box `runs` cover painted at `at` in `attrs`' face: [`ink_in`] with the family, size, weight and `text-anchor` the
/// node itself carries, which a `tspan`'s own attributes override. A face the node leaves to its page is measured with
/// [`ink_in`].
pub fn ink(fonts: &impl RailFonts, at: (f64, f64), attrs: &Attrs, runs: &[Run]) -> Result<Bounds, String> {
    let base = attrs.get("font-family").zip(font_size(attrs)).map(|(family, size)| (family, size, attrs.get("font-weight").unwrap_or("normal")));
    measured(fonts, at, runs, base, attrs.get("text-anchor").unwrap_or("start"))
}

/// The box `runs` cover painted at `at` in `face` (family, size, CSS weight), per vega-scenegraph `marks/text.js bound()`: a
/// line spans its painted advance from its anchor as `anchor` (a `text-anchor`) aligns it, and one `font-size` down from
/// `round(0.8 * font-size)` above its baseline. No characters cover no area at `at`.
pub fn ink_in(fonts: &impl RailFonts, at: (f64, f64), runs: &[Run], face: (&str, f64, &str), anchor: &str) -> Result<Bounds, String> {
    measured(fonts, at, runs, Some(face), anchor)
}

fn measured(fonts: &impl RailFonts, at: (f64, f64), runs: &[Run], base: Option<(&str, f64, &str)>, anchor: &str) -> Result<Bounds, String> {
    let width_of = |part: &Part| -> Result<f64, String> {
        let (family, size, weight) = part.face.ok_or("a text node carries its font-family and font-size")?;
        Ok(fonts.painted(&part.text, family, size, weight)? + part.dx)
    };
    let end_of = |start: f64, parts: &[Part]| -> Result<f64, String> { Ok(start + parts.iter().map(&width_of).sum::<Result<f64, String>>()?) };
    let mut union: Option<Bounds> = None;
    for (x, parts) in chunks(at, runs, base, end_of)? {
        let widths = parts.iter().map(&width_of).collect::<Result<Vec<_>, _>>()?;
        let left = x + crate::text_ink::left(widths.iter().sum(), align_of(anchor));
        let mut start = left;
        for (part, width) in parts.iter().zip(widths) {
            let (_, size, _) = part.face.expect("measured above");
            let ink = line_ink((start + part.dx, part.baseline), width - part.dx, size, "start");
            union = Some(union.map_or(ink, |u| u.union(ink)));
            start += width;
        }
    }
    Ok(union.unwrap_or_else(|| Bounds::empty_at(at)))
}

/// The `text_ink` align of a `text-anchor`.
fn align_of(anchor: &str) -> &'static str {
    match anchor {
        "middle" => "center",
        "end" => "right",
        _ => "left",
    }
}

/// The box one line `width` wide covers painted with its baseline at `at` in `size` text, anchored as `anchor` (a
/// `text-anchor`) says: [`crate::text_ink::text_ink`]'s law for a width already measured.
pub fn line_ink(at: (f64, f64), width: f64, size: f64, anchor: &str) -> Bounds {
    crate::text_ink::text_ink(at.0, at.1, width, size, align_of(anchor), "alphabetic").into()
}

/// A text node painting `runs` at `at`, carrying the box [`ink`] measures for it.
pub fn node(fonts: &impl RailFonts, role: Role, at: (f64, f64), attrs: Attrs, runs: Vec<Run>) -> Result<Node, String> {
    let bounds = ink(fonts, at, &attrs, &runs)?;
    Ok(Node::new(role, attrs, Shape::Text { at, bounds, runs }))
}

/// A text node painting `text`, whose lines [`LINE_SEP`] joins: one `tspan` per line, each after the first
/// a line height below the one before and back at the text's own `x`. Needs the `font-size` attribute.
pub fn label(fonts: &impl RailFonts, role: Role, at: (f64, f64), attrs: Attrs, text: impl AsRef<str>) -> Result<Node, String> {
    let size = attrs.get_num("font-size").expect("a label carries its font-size");
    lines_label_node(fonts, role, at, attrs, &[text.as_ref().to_string()], None, at.0, line_height(size))
}

/// The runs of a label of one or more lines: each line after the first is a `<tspan>` at `x`, a line height below the one
/// before, and a cut label carries its `full` text in a hover `<title>`.
pub fn label_runs(lines: &[String], full: Option<&str>, x: f64, line_height: f64) -> Vec<Run> {
    // A line an expression returned as several (`measure::LINE_SEP`) is several here too.
    let lines: Vec<&str> = lines.iter().flat_map(|line| line.split(measure::LINE_SEP)).collect();
    let mut runs: Vec<Run> = match lines.as_slice() {
        [line] => vec![Run::Chars(Chars::new(*line, Escape::Attr))],
        lines => lines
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
            .collect(),
    };
    runs.extend(full.map(|full| Run::Title(Chars::new(full, Escape::Attr))));
    runs
}

/// A label of one or more lines as one text mark ([`label_runs`]) carrying the box [`ink`] measures for it.
pub fn lines_label_node(fonts: &impl RailFonts, role: Role, at: (f64, f64), attrs: Attrs, lines: &[String], full: Option<&str>, x: f64, line_height: f64) -> Result<Node, String> {
    node(fonts, role, at, attrs, label_runs(lines, full, x, line_height))
}

/// A text mark painting `shown`, which measures `width` in `size` text; when `full` is the untruncated text it was
/// cut from, the full text rides a `<title>` so hover reveals it.
pub fn text_revealing_full_name(role: Role, at: (f64, f64), attrs: Attrs, (shown, width): (&str, f64), size: f64, full: Option<&str>) -> Node {
    let bounds = line_ink(at, width, size, attrs.get("text-anchor").unwrap_or("start"));
    let runs = std::iter::once(Run::Chars(Chars::new(shown, Escape::Attr))).chain(full.map(|full| Run::Title(Chars::new(full, Escape::Attr)))).collect();
    Node::new(role, attrs, Shape::Text { at, bounds, runs })
}

/// A one-line number with `gap` px between its prefix and its digits; its characters stay the plain label's, which is what a
/// reader or a hover takes from it.
pub fn gapped(fonts: &impl RailFonts, role: Role, at: (f64, f64), attrs: Attrs, text: &str, gap: f64) -> Result<Node, String> {
    let (lead, digits) = text.split_at(crate::text_ink::number_start(text).ok_or_else(|| format!("a gap before {text:?}, which holds no number"))?);
    let tail = Run::Tspan { x: None, y: None, dx: Some(gap), dy: None, attrs: Attrs::new(), runs: vec![Run::Chars(Chars::new(digits, Escape::Attr))] };
    node(fonts, role, at, attrs, vec![Run::Chars(Chars::new(lead, Escape::Attr)), tail])
}

/// A text node painting `text` on one line at `at`, which [`ink`] measures.
pub fn plain(fonts: &impl RailFonts, role: Role, at: (f64, f64), attrs: Attrs, text: &str) -> Result<Node, String> {
    node(fonts, role, at, attrs, vec![Run::Chars(Chars::new(text, Escape::Attr))])
}
