//! A spark cell's mark: the shapes of one `SparkMark` in the box the cell gives it
//! (`chart-renderer/src/families/table/layout.rs`, `render_spark_cell` and the `render_spark_*` marks). Bind decided
//! what each mark reads of its cell and its colors; this is the geometry.

use bind::bound::SparkMark;
use bind::table_spark::signed_fraction;
use board_model::style::table::SparkStyle;
use diagnostic::{diag, Diagnostic};
use model_core::Engine;
use scene::{Attrs, Node, Role};

/// `render_spark_line`'s `stroke_width: float = 1.5` default; `render_spark` never passes another.
const LINE_STROKE_WIDTH: &str = "1.5";
/// The cell padding `render_spark_cell` sizes its marks inside.
const CELL_PADDING: f64 = 8.0;

/// A spark bar's coordinates snap to a tenth of a pixel one by one: the snapped edges, not the exact ones, are what a
/// column of bars lines up on.
fn tenth(v: f64) -> f64 {
    format!("{v:.1}").parse().expect("a fixed-point number parses")
}

/// What a spark's shapes are; the cell's row stamps its datum on them.
fn role(row: usize) -> Role {
    Role::Mark { layer: 0, series: None, datum: Some(row) }
}

fn rounded(row: usize, (x, y, w, h): (f64, f64, f64, f64), rx: f64, fill: &str) -> Node {
    Node::new(role(row), Attrs::new().quick("fill", fill), scene::Shape::Rect { x, y, w, h, rx })
}

/// `render_spark_cell`'s sizing: the width and height of the mark in a cell `cell_width` wide and a nominal row
/// `row_height` tall. They default to the cell less the padding (a `column` to the theme's width) and are capped at it;
/// production's `int()` truncates.
pub(super) fn size(width: Option<f64>, height: Option<f64>, column: bool, theme: &SparkStyle, cell_width: f64, row_height: f64) -> (f64, f64) {
    let default_width = if column { theme.column.width.trunc() } else { (cell_width - CELL_PADDING * 2.0).trunc() };
    let default_height = (row_height - CELL_PADDING).trunc();
    (width.unwrap_or(default_width).min((cell_width - CELL_PADDING).trunc()), height.unwrap_or(default_height).min((row_height - 4.0).trunc()))
}

/// The mark's shapes in a `width` by `height` box at the origin; empty for a bar with nothing to fill.
pub(super) fn marks(mark: &SparkMark, (width, height): (f64, f64), theme: &SparkStyle, row: usize) -> Result<Vec<Node>, Diagnostic> {
    Ok(match mark {
        SparkMark::Bar { value, max, color, background, radius, normalize, signed } => bar(*value, *max, (width, height), (color, background, *radius), *normalize, *signed, row),
        SparkMark::Column { value, max, color, radius, signed } => column(*value, *max, (width, height), color, *radius, *signed, row),
        SparkMark::Columns { values, color, negative } => columns(values, (width, height), color, negative.as_deref(), theme, row),
        SparkMark::Empty => vec![empty(width, height, theme, row)?],
        SparkMark::Single { color } => {
            let y = height / 2.0;
            let inset = theme.single_value.inset_x;
            vec![
                Node::line(role(row), (inset, y), (width - inset, y), Attrs::new().quick("stroke", color.as_str()).quick("stroke-width", LINE_STROKE_WIDTH)),
                Node::circle(role(row), (width / 2.0, y), theme.single_value.marker_radius, Attrs::new().quick("fill", color.as_str())),
            ]
        }
        SparkMark::Line { values, color, last_visible, min_max_visible } => {
            let points = points(values, (width, height), theme);
            let mut nodes = Vec::new();
            line(&mut nodes, values, &points, color, (*last_visible, *min_max_visible), row);
            nodes
        }
        SparkMark::Area { values, color, fill_opacity, last_visible } => {
            let points = points(values, (width, height), theme);
            let padding = &theme.padding;
            let bottom_y = height - padding.bottom;
            let first_x = padding.left;
            let last_x = padding.left + (width - (padding.left + padding.right));
            let outline = std::iter::once((first_x, bottom_y)).chain(points.iter().copied()).chain([(last_x, bottom_y)]).collect();
            let mut nodes = vec![Node::poly(role(row), outline, true, Attrs::new().quick("fill", color.as_str()).num("fill-opacity", *fill_opacity))];
            line(&mut nodes, values, &points, color, (*last_visible, false), row);
            nodes
        }
    })
}

/// render_spark_bar's `visible_length`: a nonzero value never shrinks below one pixel, so it stays visible beside the column's max.
fn visible_length(fraction: f64, extent: f64) -> f64 {
    if fraction > 0.0 { (fraction * extent).max(1.0) } else { 0.0 }
}

/// `render_spark_bar`: a signed column grows each bar from its midline; `normalize` draws the track under the fill.
fn bar(value: f64, max: f64, (width, height): (f64, f64), (color, background, radius): (&str, &str, f64), normalize: bool, signed: bool, row: usize) -> Vec<Node> {
    let (fraction, is_negative) = signed_fraction(value, max, signed);
    let (fill_x, fill_width) = if signed {
        let half_width = width / 2.0;
        let fill_width = visible_length(fraction, half_width);
        (if is_negative { half_width - fill_width } else { half_width }, fill_width)
    } else {
        (0.0, visible_length(fraction, width))
    };
    let mut nodes = Vec::new();
    if normalize {
        nodes.push(rounded(row, (0.0, 0.0, width, height), radius, background));
    }
    if fill_width > 0.0 {
        nodes.push(rounded(row, (tenth(fill_x), 0.0, tenth(fill_width), height), radius, color));
    }
    nodes
}

/// `render_spark_column`: one bottom-anchored vertical bar, midline-anchored in a signed column.
fn column(value: f64, max: f64, (width, height): (f64, f64), color: &str, radius: f64, signed: bool, row: usize) -> Vec<Node> {
    let (fraction, is_negative) = signed_fraction(value, max, signed);
    let (fill_y, fill_height) = if signed {
        let half_height = height / 2.0;
        let fill_height = visible_length(fraction, half_height);
        (if is_negative { half_height } else { half_height - fill_height }, fill_height)
    } else {
        let fill_height = visible_length(fraction, height);
        (height - fill_height, fill_height)
    };
    if fill_height > 0.0 { vec![rounded(row, (0.0, tenth(fill_y), width, tenth(fill_height)), radius, color)] } else { Vec::new() }
}

/// `render_spark_columns`: laid out from the array's own values, min-rebased when every value is non-negative and
/// about a zero midline the moment any is negative. A non-finite value keeps its slot and draws no bar.
fn columns(values: &[f64], (width, height): (f64, f64), color: &str, negative: Option<&str>, theme: &SparkStyle, row: usize) -> Vec<Node> {
    let style = &theme.columns;
    let plot_height = height - 2.0 * style.padding;
    let bar_width = (width - style.gap * (values.len() as f64 - 1.0)) / values.len() as f64;
    let finite: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    let has_negative = finite.iter().any(|v| *v < 0.0);
    let mut nodes = Vec::new();
    let mut bar = |x: f64, y: f64, bar_height: f64, fill: &str| nodes.push(rounded(row, (tenth(x), tenth(y), tenth(bar_width), tenth(bar_height)), style.border.radius, fill));
    if has_negative {
        let max_abs = finite.iter().fold(0.0_f64, |acc, v| acc.max(v.abs()));
        let half = plot_height / 2.0;
        let mid_y = style.padding + half;
        for (i, &val) in values.iter().enumerate().filter(|(_, v)| v.is_finite()) {
            let x = i as f64 * (bar_width + style.gap);
            let (fraction, is_negative) = signed_fraction(val, max_abs, true);
            let bar_height = style.min_bar_height.max(fraction * half);
            let (y, fill) = if is_negative { (mid_y, negative.unwrap_or(color)) } else { (mid_y - bar_height, color) };
            bar(x, y, bar_height, fill);
        }
    } else {
        let min_val = finite.iter().copied().fold(f64::INFINITY, f64::min);
        let max_val = finite.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let value_range = max_val - min_val;
        for (i, &val) in values.iter().enumerate().filter(|(_, v)| v.is_finite()) {
            let x = i as f64 * (bar_width + style.gap);
            let bar_height = if value_range > 0.0 { style.min_bar_height.max(((val - min_val) / value_range) * plot_height) } else { plot_height / 2.0 };
            bar(x, height - style.padding - bar_height, bar_height, color);
        }
    }
    nodes
}

/// `render_empty_spark`: a dashed rule across the vertical middle, for a `line` or `columns` cell over no value.
fn empty(width: f64, height: f64, theme: &SparkStyle, row: usize) -> Result<Node, Diagnostic> {
    let stroke = &theme.empty.stroke;
    let (Engine::Value(color), Engine::Value(stroke_width), Some(dasharray)) = (&stroke.color, &stroke.width, &stroke.dasharray) else {
        return Err(diag::err_internal("the table spark theme's empty stroke is not resolved"));
    };
    let inset = theme.empty.inset_x;
    let attrs = Attrs::new().quick("stroke", color.as_str()).num("stroke-width", stroke_width.get()).quick("stroke-dasharray", dasharray.as_str());
    Ok(Node::line(role(row), (inset, height / 2.0), (width - inset, height / 2.0), attrs))
}

/// `_normalize_points` for a series of two or more values: x is `padding.left + i/(n-1) * plot_width`, y maps
/// `[min, max]` onto the plot height (a flat series sits on `padding.top + plot_height/2`), both snapped to a tenth.
fn points(values: &[f64], (width, height): (f64, f64), theme: &SparkStyle) -> Vec<(f64, f64)> {
    let padding = &theme.padding;
    let min_val = values.iter().cloned().fold(f64::INFINITY, f64::min);
    let max_val = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let value_range = max_val - min_val;
    let plot_width = width - (padding.left + padding.right);
    let plot_height = height - (padding.top + padding.bottom);
    let last_index = (values.len() - 1) as f64;
    values
        .iter()
        .enumerate()
        .map(|(i, &val)| {
            let x = padding.left + (i as f64 / last_index) * plot_width;
            let y = if value_range > 0.0 { padding.top + (1.0 - (val - min_val) / value_range) * plot_height } else { padding.top + plot_height / 2.0 };
            (tenth(x), tenth(y))
        })
        .collect()
}

/// `emit_spark_line`: the polyline through `points`, then the optional dots: the last point with `r="2.5"`, then the
/// first minimum and first maximum with `r="2"` (the same index twice for a flat series).
fn line(nodes: &mut Vec<Node>, values: &[f64], points: &[(f64, f64)], color: &str, (last_visible, min_max_visible): (bool, bool), row: usize) {
    let attrs = Attrs::new().quick("fill", "none").quick("stroke", color).quick("stroke-width", LINE_STROKE_WIDTH).quick("stroke-linecap", "round").quick("stroke-linejoin", "round");
    nodes.push(Node::poly(role(row), points.to_vec(), false, attrs));
    let mut dot = |index: usize, radius: f64| nodes.push(Node::circle(role(row), points[index], radius, Attrs::new().quick("fill", color)));
    if last_visible {
        dot(points.len() - 1, 2.5);
    }
    if min_max_visible {
        let min_val = values.iter().cloned().fold(f64::INFINITY, f64::min);
        let max_val = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let first_of = |target: f64| values.iter().position(|&v| v == target).expect("min and max come from the values");
        dot(first_of(min_val), 2.0);
        dot(first_of(max_val), 2.0);
    }
}
