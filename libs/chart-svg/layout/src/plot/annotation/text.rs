//! Text box measurement and the text, halo and box nodes.

use super::model::{FontStyle, TextStyle};
use super::place::{TextAnchor, TextBox};
use diagnostic::Diagnostic;
use scene::{Attrs, Bounds, Chars, Escape, Node, Role, Run, Shape};

pub(crate) fn css_family(families: &[String]) -> String {
    mdsvg::css::css_font_family_stack(&families.join(","))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Metrics {
    pub w: f64,
    pub h: f64,
    pub ascent: f64,
}

/// What annotation text is measured with: a font book.
pub trait Fonts {
    /// The advance of `text` in the face `family` names with `features` on, at `size` px and the weight axis `weight`.
    fn advance(&self, text: &str, family: &str, features: &[String], size: f64, weight: Option<f32>) -> Result<f64, String>;
    /// The face's `(ascent, descent)` in em.
    fn extent_em(&self, family: &str) -> Result<(f64, f64), String>;
}

impl Fonts for measure::FontBook {
    fn advance(&self, text: &str, family: &str, features: &[String], size: f64, weight: Option<f32>) -> Result<f64, String> {
        self.measure_at_weight_featured(text, family, features, size, weight)
    }

    fn extent_em(&self, family: &str) -> Result<(f64, f64), String> {
        let face = self.measurer(family)?;
        Ok((face.ascent_em(), face.descent_em()))
    }
}

impl Fonts for measure::shaped::FontBook {
    fn advance(&self, text: &str, family: &str, features: &[String], size: f64, weight: Option<f32>) -> Result<f64, String> {
        self.weighted_advance(text, &measure::shaped::Font { family, size, weight, italic: false, features })
    }

    fn extent_em(&self, family: &str) -> Result<(f64, f64), String> {
        let face = self.stack_measurer(family);
        Ok((face.ascent_em(), face.descent_em()))
    }
}

pub(crate) fn measure(fonts: &dyn Fonts, text: &str, style: &TextStyle) -> Result<Metrics, Diagnostic> {
    let font = &style.font;
    // The raw list, not the escaped CSS stack: a font book matches names.
    let family = font.family.join(",");
    let weight = measure::fonts::css_weight_axis(&font.weight.to_string())?;
    let w = fonts.advance(text, &family, &font.features, font.size, weight)?;
    let (ascent_em, descent_em) = fonts.extent_em(&family)?;
    Ok(Metrics { w, h: (ascent_em + descent_em) * font.size, ascent: ascent_em * font.size })
}

/// Text measured as a block: `lines` word-wrapped to the wrap width, `w` the
/// widest line, `h` the first line's face height plus `line_h` per further line.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Block {
    pub lines: Vec<String>,
    pub line_h: f64,
    pub w: f64,
    pub h: f64,
    pub ascent: f64,
}

/// Greedy word wrap on spaces; a word wider than `limit` keeps its own line.
pub(crate) fn measure_block(fonts: &dyn Fonts, text: &str, style: &TextStyle, limit: Option<f64>) -> Result<Block, Diagnostic> {
    let first = measure(fonts, text, style)?;
    let line_h = style.font.size * style.font.line_height;
    let single = || Block { lines: vec![text.to_string()], line_h, w: first.w, h: first.h, ascent: first.ascent };
    let Some(limit) = limit.filter(|l| first.w > *l) else {
        return Ok(single());
    };
    let mut lines: Vec<String> = Vec::new();
    for word in text.split(' ').filter(|w| !w.is_empty()) {
        if let Some(last) = lines.last_mut() {
            let joined = format!("{last} {word}");
            if measure(fonts, &joined, style)?.w <= limit {
                *last = joined;
                continue;
            }
        }
        lines.push(word.to_string());
    }
    if lines.is_empty() {
        return Ok(single());
    }
    let mut w: f64 = 0.0;
    for line in &lines {
        w = w.max(measure(fonts, line, style)?.w);
    }
    let h = first.h + line_h * (lines.len() - 1) as f64;
    Ok(Block { lines, line_h, w, h, ascent: first.ascent })
}

/// The text's box, halo and glyphs as nodes; `halo` is its color, `None` to draw none.
pub(crate) fn nodes(b: &TextBox, style: &TextStyle, halo: Option<&str>) -> Vec<Node> {
    let mut out = Vec::new();
    let frame = &style.frame;
    if frame.visible {
        let attrs = Attrs::new().set("fill", frame.fill.as_str()).num("opacity", frame.opacity);
        let attrs = match &frame.stroke {
            Some(stroke) => attrs.set("stroke", stroke.color.as_str()).num("stroke-width", stroke.width),
            None => attrs,
        };
        let shape = Shape::Rect { x: b.x, y: b.y, w: b.w, h: b.h, rx: frame.radius };
        out.push(Node::new(Role::Annotation, attrs.set("aria-hidden", "true"), shape));
    }
    let (x, anchor) = match b.anchor {
        TextAnchor::Start => (b.x + b.pad, "start"),
        TextAnchor::Middle => (b.x + b.w / 2.0, "middle"),
        TextAnchor::End => (b.x + b.w - b.pad, "end"),
    };
    // The halo is one canvas-colored, outlined copy of the text faded as a
    // group, so overlapping glyph outlines never darken.
    if let Some(canvas) = halo.filter(|_| style.halo > 0.0 && style.halo_opacity > 0.0) {
        let paint = Attrs::new()
            .set("fill", canvas)
            .set("stroke", canvas)
            .num("stroke-width", 2.0 * style.halo)
            .set("stroke-linejoin", "round");
        out.push(Node::group(
            Role::Annotation,
            Attrs::new().num("opacity", style.halo_opacity).set("aria-hidden", "true"),
            vec![text_element(b, style, (x, anchor), paint)],
        ));
    }
    out.push(text_element(b, style, (x, anchor), Attrs::new().set("fill", style.font.color.as_str())));
    out
}

fn text_element(b: &TextBox, style: &TextStyle, (x, anchor): (f64, &str), paint: Attrs) -> Node {
    let font = &style.font;
    let attrs = Attrs::new()
        .set("text-anchor", anchor)
        .set("font-family", css_family(&font.family))
        .font_features(&font.features)
        .num("font-size", font.size)
        .num("font-weight", font.weight)
        .set_if(font.style == FontStyle::Italic, "font-style", "italic")
        .extend(paint);
    let runs = b
        .lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let chars = Run::Chars(Chars::new(line.as_str(), Escape::Attr));
            if i == 0 {
                chars
            } else {
                Run::Tspan { x: Some(x), y: None, dx: None, dy: Some(b.line_h), attrs: Attrs::new(), runs: vec![chars] }
            }
        })
        .collect();
    let bounds = Bounds { x1: b.x, y1: b.y, x2: b.x + b.w, y2: b.y + b.h };
    Node::new(Role::Annotation, attrs, Shape::Text { at: (x, b.y + b.pad + b.ascent), bounds: Some(bounds), runs })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use measure::FontBook;

    pub(crate) fn fonts() -> FontBook {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../src/dbt_charts/core/render/fonts");
        FontBook::load_dir(dir).expect("shipped fonts load")
    }

    #[test]
    fn measure_is_the_weighted_advance_and_the_face_height() {
        let fonts = fonts();
        let style = &crate::plot::annotation::model::tests::contract()[0].style.text;
        let m = measure(&fonts, "FY24 goal", style).unwrap();
        let family = style.font.family.join(",");
        let w = fonts.measure_at_weight("FY24 goal", &family, 11.0, Some(400.0)).unwrap();
        assert_eq!(m.w, w);
        assert!(m.h > m.ascent && m.ascent > 0.0);
        let mut bold = style.clone();
        bold.font.weight = 700.0;
        assert!(measure(&fonts, "FY24 goal", &bold).unwrap().w > m.w);
    }

    #[test]
    fn measure_turns_on_the_slot_s_features_it_paints() {
        let fonts = fonts();
        let mut style = crate::plot::annotation::model::tests::contract()[0].style.text.clone();
        style.font.family = vec!["Inter Variable".to_string()];
        let plain = measure(&fonts, "1111.11", &style).unwrap().w;
        style.font.features = vec!["tnum".to_string()];
        let tabular = measure(&fonts, "1111.11", &style).unwrap().w;
        assert!(tabular > plain, "tnum widens the 1s: {tabular} vs {plain}");
    }

    #[test]
    fn prose_wrapped_to_twenty_eight_glyph_widths_stays_within_forty_characters_a_line() {
        let fonts = fonts();
        let style = &crate::plot::annotation::model::tests::contract()[0].style.text;
        let prose = "Renewals slipped after the pricing change in March, so the second half \
            of the year leans on expansion from the largest accounts, which closed later \
            than planned and carried smaller discounts than the committed forecast assumed.";
        let informal = "Fine, so basically the whole thing is driven by a handful of big accounts that all \
            renewed in the final week of the quarter, which is why the line jumps right at the end.";
        let little = "Still, it is too early to tell whether the retail trial is lifting sales, though the \
            early results line up with the plan that we set in the fall.";
        let limit = measure(&fonts, &"n".repeat(28), style).unwrap().w;
        for text in [prose, informal, little] {
            let block = measure_block(&fonts, text, style, Some(limit)).unwrap();
            assert!(block.lines.len() > 1);
            for line in &block.lines {
                assert!(line.chars().count() <= 40, "{line:?}");
            }
        }
    }

    #[test]
    fn blank_text_wider_than_the_limit_stays_one_line() {
        let fonts = fonts();
        let style = &crate::plot::annotation::model::tests::contract()[0].style.text;
        let block = measure_block(&fonts, &" ".repeat(40), style, Some(1.0)).unwrap();
        assert_eq!(block.lines.len(), 1);
    }
}
