//! Ribbons: the quadrilateral joining each bar, or stacked segment, to the same series in the next category.

use std::collections::hash_map::Entry;
use std::collections::HashMap;

use scene::{Attrs, Bounds, Node, PathData, Role};

use crate::plot::bar_labels::LABEL_FIT_PADDING;
use crate::plot::constants::LABEL_FIT_LINE_HEIGHT_MULTIPLIER;
use crate::text_ink::text_ink;

/// The share of its bar's contrast against the canvas a ribbon keeps: the ratio raised to this.
const RIBBON_CONTRAST: f64 = 0.5;

/// The least contrast a ribbon label's ink keeps against what it sits on: the ribbon or the canvas.
const RIBBON_INK_CONTRAST: f64 = 4.5;

/// A bar's box: `(x, y, width, height)`.
pub type Rect = (f64, f64, f64, f64);

pub struct RibbonBar {
    pub cat: String,
    pub series: String,
    pub rect: Rect,
    pub color: String,
    /// The bar's own `aria-label`, which the hover runtime keeps a ribbon lit by.
    pub aria: Option<String>,
    /// The series' legend key, on a chart with more than one series.
    pub legend_key: Option<String>,
    /// The bar's datum row, which the engine's ribbon labels are keyed by.
    pub row: Option<usize>,
}

/// The type of a ribbon's label, in the CSS terms it prints.
pub struct LabelFace<'a> {
    pub family: &'a str,
    pub size: f64,
    pub weight: &'a str,
    /// `None` takes the ink the label's place gives it; `series` too.
    pub color: Option<&'a str>,
    /// The ink a label inside its ribbon takes when `color` names none: the board's text color.
    pub neutral: &'a str,
    /// The board's own `ink`, which a label keeps as written (`color::is_board_ink`).
    pub board_ink: Option<&'a str>,
}

/// The label of the ribbon from `from`'s bar to `to`'s, `width` wide as printed: centered on the ribbon where it fits,
/// else just past the bars' right edges. `flow` is the two bars' boxes, the nearer one first.
pub fn label_node(face: &LabelFace, text: &str, width: f64, (from, to): (&RibbonBar, &RibbonBar), flow: (Rect, Rect), fill: &str, canvas: &str) -> Result<Node, String> {
    let ((x, y, w, h), (x2, y2, w2, _)) = flow;
    let size = face.size;
    let (cy, thickness) = ((y + h + y2) / 2.0, y2 - (y + h));
    let fits = w.min(w2) >= width + 2.0 * LABEL_FIT_PADDING && thickness >= LABEL_FIT_LINE_HEIGHT_MULTIPLIER * size;
    let authored = face.color.filter(|color| *color != "series");
    let (at_x, anchor, align, ink) = if fits {
        // Inside, the font's color or the neutral ink, never the series': a ribbon is already its tint.
        let base = authored.unwrap_or(face.neutral);
        (((x + w / 2.0) + (x2 + w2 / 2.0)) / 2.0, "middle", "center", dbt_charts_color::ensure_readable_ink(base, fill, RIBBON_INK_CONTRAST, face.board_ink)?)
    } else {
        // As a bar's own outside label: the font's color, else the series' (here the nearer bar's).
        let base = authored.unwrap_or(&from.color);
        (((x + w) + (x2 + w2)) / 2.0 + LABEL_FIT_PADDING, "start", "left", dbt_charts_color::ensure_readable_ink(base, canvas, RIBBON_INK_CONTRAST, face.board_ink)?)
    };
    let mut attrs = Attrs::new().set("text-anchor", anchor).vega("font-family", face.family).num("font-size", size).set("font-weight", face.weight).set("fill", ink);
    if let (Some(a), Some(b)) = (&from.aria, &to.aria) {
        attrs = attrs.set("data-dbt-ribbon-from", a.as_str()).set("data-dbt-ribbon-to", b.as_str());
    }
    let ink_box = text_ink(at_x, cy, width, size, align, "middle");
    let bounds = Bounds { x1: ink_box.x1, y1: ink_box.y1, x2: ink_box.x2, y2: ink_box.y2 };
    Ok(Node::text(Role::Label, (at_x, cy + measure::baseline_shift("middle", size)), attrs, text).with_text_bounds(bounds))
}

/// The bars a panel draws, kept while it draws them so the ribbons between them can be painted under.
pub struct RibbonDraft {
    /// The color is 1:1 with the category: each category is its own series, so a ribbon joins a
    /// category's bar to the next category's, whatever its series.
    by_category: bool,
    bars: Vec<RibbonBar>,
}

impl RibbonDraft {
    pub fn new(by_category: bool) -> Self {
        Self { by_category, bars: Vec::new() }
    }

    /// Notes the bar at `key`, `(category, series)`, in `color` (the series' base color, never a pattern).
    pub fn record(&mut self, key: &(String, String), rect: Rect, aria: Option<&str>, legend_key: Option<String>, color: String, row: Option<usize>) {
        self.bars.push(RibbonBar { cat: key.0.clone(), series: key.1.clone(), rect, color, aria: aria.map(str::to_string), legend_key, row });
    }

    /// Paints the ribbons into `plot` at `at`, under the bars drawn from there. `cats` is the drawn
    /// category order, so a ribbon joins neighbors only. `label` is called once per ribbon with the bars it joins,
    /// `(the series' first bar, from, to)`, their boxes (the nearer first) and the ribbon's fill.
    pub fn paint(
        self,
        plot: &mut Vec<Node>,
        at: usize,
        horizontal: bool,
        cats: &[String],
        canvas: &str,
        mut label: impl FnMut((Option<&RibbonBar>, &RibbonBar, &RibbonBar), (Rect, Rect), &str) -> Result<(), String>,
    ) -> Result<(), String> {
        // One bar per (category, series), the first drawn; a category's series keep their drawn order.
        let mut by_key: HashMap<(&str, &str), &RibbonBar> = HashMap::new();
        let mut by_cat: HashMap<&str, Vec<&RibbonBar>> = HashMap::new();
        for bar in &self.bars {
            if let Entry::Vacant(slot) = by_key.entry((&bar.cat, &bar.series)) {
                slot.insert(bar);
                by_cat.entry(&bar.cat).or_default().push(bar);
            }
        }
        let mut ribbons = Vec::new();
        for pair in cats.windows(2) {
            for from in by_cat.get(pair[0].as_str()).into_iter().flatten() {
                let to = if self.by_category { by_cat.get(pair[1].as_str()).and_then(|bars| bars.first()) } else { by_key.get(&(pair[1].as_str(), from.series.as_str())) };
                let Some(to) = to else { continue };
                // The edge that faces the other bar is the one nearer it along the category axis.
                let ((x, y, w, h), (x2, y2, w2, h2)) = match (horizontal, from.rect, to.rect) {
                    (true, a, b) if a.1 > b.1 => (b, a),
                    (false, a, b) if a.0 > b.0 => (b, a),
                    (_, a, b) => (a, b),
                };
                if (if horizontal { w.min(w2) } else { h.min(h2) }) <= 0.0 {
                    continue;
                }
                let outline = if horizontal {
                    PathData::new().move_to(x, y + h).line_to(x + w, y + h).line_to(x2 + w2, y2).line_to(x2, y2)
                } else {
                    PathData::new().move_to(x + w, y).line_to(x + w, y + h).line_to(x2, y2 + h2).line_to(x2, y2)
                };
                let fill = dbt_charts_color::recede(&from.color, canvas, RIBBON_CONTRAST)?;
                let first = cats.first().and_then(|cat| by_key.get(&(cat.as_str(), from.series.as_str()))).copied();
                label((first, from, to), ((x, y, w, h), (x2, y2, w2, h2)), &fill)?;
                // Hover keeps a ribbon lit while either bar it joins is, and a legend preview recedes it with its series.
                let mut attrs = Attrs::new().set("fill", fill);
                if let Some(key) = &from.legend_key {
                    attrs = attrs.set("data-dbt-series", key.as_str());
                }
                if let (Some(a), Some(b)) = (&from.aria, &to.aria) {
                    attrs = attrs.set("data-dbt-ribbon-from", a.as_str()).set("data-dbt-ribbon-to", b.as_str());
                }
                ribbons.push(Node::path(Role::Chrome, outline.close(), attrs));
            }
        }
        if ribbons.is_empty() {
            return Ok(());
        }
        let attrs = Attrs::new().set("class", "role-ribbon").set("data-dct-role", "ribbon").set("aria-hidden", "true");
        plot.insert(at, Node::group(Role::Chrome, attrs, ribbons));
        Ok(())
    }
}
