//! The marker of a chart card whose data a limit cut: one static line, in the chart subtitle's face, saying the values
//! shown are incomplete, with the longer sentence as the native tooltip of its `<title>`. It is a row of the card's
//! header: under the title block (`ChartTitle`), under a stacked KPI's label, or at the top of a card with neither.

use board_model::style::style::Style;
use column_types::TruncationReason;
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::{Attrs, Chars, Child, Element, Escape, Node, PathData, Role};

use crate::families::failed::Weight;
use crate::families::table::numeral_paint_family;

/// A cut card's marker, laid out: the band it adds to the card's header.
#[derive(Debug, Clone, PartialEq)]
pub struct CutMarker {
    pub height: f64,
    /// The band's top to the label's baseline.
    pub baseline: f64,
    label: String,
    label_width: f64,
    size: f64,
    tooltip: String,
    attrs: Attrs,
    /// The warning triangle's size (its height is the label's cap height) and fill, and the label's indent after it.
    icon: (f64, String),
    indent: f64,
}

/// The limit's name as the table pager's note and the marker both say it.
pub fn reason_text(reason: TruncationReason) -> Result<String, Diagnostic> {
    let id = match reason {
        TruncationReason::MaxRows => "controls.rows_cut_by_row_limit",
        TruncationReason::MaxResultBytes => "controls.rows_cut_by_byte_limit",
    };
    display_text::language::tr(id, None, &[]).map_err(diag::err_internal)
}

/// The marker of a chart cut for `reason`, in `placed`'s subtitle face. A text wider than the card is clipped by its edge.
pub fn cut_marker(placed: &Style, reason: TruncationReason, book: &FontBook) -> Result<CutMarker, Diagnostic> {
    let font = &placed.charts.title.base.subtitle.font;
    let family = numeral_paint_family(placed.font.family.as_str());
    let weight = Weight::of(&font.weight).attr();
    let label = display_text::language::tr("chart.cut_marker", None, &[("reason", &reason_text(reason)?)]).map_err(diag::err_internal)?;
    let face = crate::title::painted_font(placed.font.family.as_str(), &[], font.size, &font.weight, false)?;
    let label_width = book.run(&label, &face).map(|run| run.advance).map_err(diag::err_internal)?;
    let tooltip = display_text::language::tr("chart.cut_tooltip", None, &[]).map_err(diag::err_internal)?;
    let attrs = Attrs::new()
        .set("class", "dbt-chart-cut-label")
        .set("font-family", family)
        .set("font-size", crate::board::card::numeric(font.size))
        .set("font-weight", weight)
        .set("fill", font.color.as_str());
    let line = font.size.ceil();
    let cap = (font.size * 0.72).round();
    let indent = warning_width(cap) + (font.size * 0.4).round();
    Ok(CutMarker { height: line + 8.0, baseline: line + 2.0, label, label_width, size: font.size, tooltip, attrs, icon: (cap, placed.tones.warning.as_str().to_string()), indent })
}

impl CutMarker {
    /// The marker's nodes in a band whose top left is `(x, top)`.
    pub fn node(&self, (x, top): (f64, f64)) -> Node {
        let tooltip = Element { tag: "title".to_string(), attrs: Attrs::new(), children: vec![Child::Text(Chars::new(self.tooltip.as_str(), Escape::Mdsvg))] };
        let at = (x + self.indent, top + self.baseline);
        let label = Node::text(Role::Label, at, self.attrs.clone(), self.label.as_str(), crate::text::line_ink(at, self.label_width, self.size, "start"));
        Node::group(Role::Chrome, Attrs::new().set("class", "dbt-chart-cut"), vec![Node::element(tooltip), self.triangle((x, top)), label])
    }

    fn triangle(&self, (x0, top): (f64, f64)) -> Node {
        let (cap, fill) = &self.icon;
        warning_triangle((x0, top + self.baseline), *cap, Attrs::new().set("class", "dbt-chart-cut-icon").set("fill", fill.as_str()))
    }
}

/// The warning sign's width at `cap` tall.
fn warning_width(cap: f64) -> f64 {
    (cap * 1.15).round()
}

/// The warning sign: a filled triangle `cap` tall standing on `baseline` from `x0`, with its "!" cut out of it (even-odd), so
/// the ground shows through.
pub(crate) fn warning_triangle((x0, baseline): (f64, f64), cap: f64, attrs: Attrs) -> Node {
    let width = warning_width(cap);
    let (y0, mid) = (baseline - cap, x0 + width / 2.0);
    let bar = (cap * 0.14).max(1.0);
    let rect = |path: PathData, y: f64, h: f64| path.move_to(mid - bar / 2.0, y).line_to(mid + bar / 2.0, y).line_to(mid + bar / 2.0, y + h).line_to(mid - bar / 2.0, y + h).close();
    let path = PathData::new().move_to(mid, y0).line_to(x0 + width, baseline).line_to(x0, baseline).close();
    let path = rect(path, y0 + cap * 0.38, cap * 0.3);
    let path = rect(path, y0 + cap * 0.76, bar);
    Node::path(Role::Chrome, path, attrs.set("fill-rule", "evenodd"))
}

/// The negative sign, "no entry": a regular octagon `side` wide and tall standing on `baseline` from `x0`, with a bar cut out of its
/// middle (even-odd), so the ground shows through. The octagon's straight sides and the bar's edges sit on whole pixels: the bar is
/// 3/5 of the side wide and 1/5 tall, each nudged to the side's parity so it centers on a pixel edge.
pub(crate) fn negative_octagon((x0, baseline): (f64, f64), side: f64, attrs: Attrs) -> Node {
    let y0 = baseline - side;
    let cut = side / (2.0 + std::f64::consts::SQRT_2);
    let (x1, y1) = (x0 + side, baseline);
    let octagon = [(x0 + cut, y0), (x1 - cut, y0), (x1, y0 + cut), (x1, y1 - cut), (x1 - cut, y1), (x0 + cut, y1), (x0, y1 - cut), (x0, y0 + cut)];
    let centered = |share: f64| {
        let size = (side * share).round();
        if (side - size) % 2.0 == 0.0 { size } else { size + 1.0 }
    };
    let (w, h) = (centered(0.6), centered(0.2));
    let (bx, by) = (x0 + (side - w) / 2.0, y0 + (side - h) / 2.0);
    let outline = |path: PathData, points: &[(f64, f64)]| {
        let path = points.iter().enumerate().fold(path, |path, (i, &(x, y))| if i == 0 { path.move_to(x, y) } else { path.line_to(x, y) });
        path.close()
    };
    let path = outline(outline(PathData::new(), &octagon), &[(bx, by), (bx + w, by), (bx + w, by + h), (bx, by + h)]);
    Node::path(Role::Chrome, path, attrs.set("fill-rule", "evenodd"))
}
