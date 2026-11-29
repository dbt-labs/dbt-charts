//! Where a single line of text's ink box sits against its anchor, per vega-scenegraph
//! `marks/text.js bound()`: the box top sits at `baseline_shift - round(0.8 * fs)` and spans one
//! `fs`, and horizontally it spans the text's width from the anchor per `align`.

use crate::vega_bounds::Bounds;
use measure::baseline_shift;

/// How far the box's top sits from the anchor's y.
pub fn rise(font_size: f64, baseline: &str) -> f64 {
    baseline_shift(baseline, font_size) - (0.8 * font_size).round()
}

/// How far the box's left edge sits from the anchor's x, for text `width` wide.
pub fn left(width: f64, align: &str) -> f64 {
    match align {
        "center" => -width / 2.0,
        "right" => -width,
        _ => 0.0,
    }
}

/// Ink bounds of a single-line text item: the box spans one `font_size` of height from
/// [`rise`] below the anchor, and `width` from [`left`] of it.
pub fn text_ink(x: f64, y: f64, width: f64, font_size: f64, align: &str, baseline: &str) -> Bounds {
    let (dx, dy) = (left(width, align), rise(font_size, baseline));
    Bounds::new(x + dx, y + dy, x + dx + width, y + dy + font_size)
}

/// [`text_ink`] of a label that paints on `rows` lines: each line after the first adds a line height below.
pub fn text_ink_rows(x: f64, y: f64, width: f64, font_size: f64, align: &str, baseline: &str, rows: usize) -> Bounds {
    let mut ink = text_ink(x, y, width, font_size, align, baseline);
    ink.y2 += rows.saturating_sub(1) as f64 * crate::text::line_height(font_size);
    ink
}

/// How far a text of the given Vega `baseline` hangs above its anchor: the ink rise (`0.8 * font_size`, rounded) less Vega's baseline shift.
pub fn baseline_rise(font_size: f64, baseline: &str) -> f64 {
    -rise(font_size, baseline)
}

/// How far a `middle`-baselined text hangs above its anchor.
pub fn middle_rise(font_size: f64) -> f64 {
    -rise(font_size, "middle")
}
