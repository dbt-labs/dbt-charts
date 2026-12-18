//! A stepped key drawn as one horizontal strip above a chart (the ink theme's `strip_key`): square
//! swatches, one per ramp step, side by side, the strip's two ends labeled and the value named
//! after the last (`0 ▮▮▮▮▮ 74 signups`). A strip wider than its card is refused.

use scene::{Attrs, Node, Role};

use crate::chrome::font::Font;

/// A swatch's side, and the distance from one swatch's start to the next's in a run.
const SWATCH: f64 = 12.0;
const SWATCH_PITCH: f64 = 14.0;
/// The space between a label and the swatch beside it.
const LABEL_GAP: f64 = 5.0;
/// The space between the strip and the chart under it.
const STRIP_GAP: f64 = 12.0;

/// The height of a strip's row, and the gap under it, for labels of `size`.
pub fn row_height(size: f64) -> f64 {
    SWATCH.max(size) + STRIP_GAP
}

/// The baseline of a strip's labels in a row starting at `y`.
pub fn row_baseline(y: f64, size: f64) -> f64 {
    y + (SWATCH.max(size) + size * 0.7) / 2.0
}

enum Item {
    Swatch { x: f64, fill: String },
    Label { x: f64, text: String, width: f64 },
}

/// The face a strip's two labels are set in.
pub struct Face<'a> {
    pub family: &'a str,
    pub size: f64,
    pub weight: &'a str,
    pub color: &'a str,
    pub features: &'a [String],
}

/// A strip laid out from its left edge.
pub struct StripKey {
    items: Vec<Item>,
    family: String,
    size: f64,
    weight: String,
    color: String,
    features: Vec<String>,
    pub width: f64,
    /// The strip's row and the gap under it.
    pub height: f64,
}

impl StripKey {
    /// `fills` are the steps' colors, `ends` the labels of the strip's two ends, and `title`
    /// what the values count, printed after the last value. `advance` is a label's width in `face`.
    pub fn new(fills: &[String], ends: [String; 2], title: &str, face: &Face, advance: &dyn Fn(&str) -> Result<f64, String>) -> Result<Self, String> {
        let size = face.size;
        let measure = advance;
        let [first, last] = ends;
        // One value is named once, after its swatch.
        let single = first == last;
        let last = if title.is_empty() { last } else { format!("{last} {title}") };
        let (mut x, mut items) = if single {
            (0.0, Vec::new())
        } else {
            let width = measure(&first)?;
            (width + LABEL_GAP, vec![Item::Label { x: 0.0, text: first, width }])
        };
        for fill in fills {
            items.push(Item::Swatch { x, fill: fill.clone() });
            x += SWATCH_PITCH;
        }
        x += LABEL_GAP - (SWATCH_PITCH - SWATCH);
        let last_width = measure(&last)?;
        let width = x + last_width;
        items.push(Item::Label { x, text: last, width: last_width });
        Ok(StripKey { items, family: face.family.to_string(), size, weight: face.weight.to_string(), color: face.color.to_string(), features: face.features.to_vec(), width, height: row_height(size) })
    }

    /// [`Self::new`] in a legend label's `font`, the face the measurer
    /// weighs.
    pub fn in_font(fills: &[String], ends: [String; 2], title: &str, font: &Font, fonts: &measure::FontBook) -> Result<Self, String> {
        let size = font.size_or(11.0);
        let face = Face { family: font.family_or("sans-serif"), size, weight: &font.weight_str(), color: font.color.as_deref().unwrap_or("#000"), features: &font.features };
        let axis = measure::fonts::css_weight_axis(face.weight)?;
        Self::new(fills, ends, title, &face, &|text| fonts.measure_at_weight_featured(text, measure::stand_in_family(face.family), face.features, size, axis))
    }

    /// The strip with its top-left at `(x, y)`.
    pub fn nodes(&self, (x, y): (f64, f64)) -> Vec<Node> {
        let size = self.size;
        let row = SWATCH.max(size);
        let baseline = row_baseline(y, size);
        self.items
            .iter()
            .map(|item| match item {
                Item::Swatch { x: sx, fill } => Node::rect(Role::Legend, (x + sx, y + (row - SWATCH) / 2.0, SWATCH, SWATCH), Attrs::new().set("fill", fill.as_str())),
                Item::Label { x: lx, text, width } => {
                    let attrs = Attrs::new()
                        .vega("font-family", self.family.as_str())
                        .num("font-size", size)
                        .set("font-weight", self.weight.as_str())
                        .set("fill", self.color.as_str())
                        .font_features(&self.features);
                    Node::text(Role::Legend, (x + lx, baseline), attrs, text.as_str(), crate::text::line_ink((x + lx, baseline), *width, size, "start"))
                }
            })
            .collect()
    }

    /// Refuses a strip wider than the `avail` px its card gives it.
    pub fn fits(self, avail: f64) -> Result<Self, String> {
        if self.width > avail {
            return Err(format!("a strip key wider than its card ({:.0} px of {avail:.0}) is not supported", self.width));
        }
        Ok(self)
    }
}
