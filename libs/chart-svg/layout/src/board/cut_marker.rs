//! The marker under a chart card whose data a limit cut: one static line, in the chart subtitle's face, saying the values
//! shown are incomplete, with the longer sentence as the native tooltip of its `<title>`. Every card carries it the same
//! way, so the band it takes is added to the card's height here and not in any family.

use board_model::style::style::Style;
use column_types::TruncationReason;
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::{Attrs, Chars, Child, Element, Escape, Node, PathData, Role};

use crate::families::failed::Weight;
use crate::families::table::numeral_paint_family;

/// A cut card's marker, laid out: the band it adds below the card's content.
#[derive(Debug, Clone)]
pub struct CutMarker {
    pub height: f64,
    label: String,
    label_width: f64,
    size: f64,
    tooltip: String,
    attrs: Attrs,
    left: f64,
    baseline: f64,
    /// The warning triangle's size (its height is the label's cap height) and fill, and the label's indent after it.
    icon: (f64, String),
    label_left: f64,
}

/// The limit's name as the table pager's note and the marker both say it.
pub fn reason_text(reason: TruncationReason) -> Result<String, Diagnostic> {
    let id = match reason {
        TruncationReason::MaxRows => "controls.rows_cut_by_row_limit",
        TruncationReason::MaxResultBytes => "controls.rows_cut_by_byte_limit",
    };
    display_text::language::tr(id, None, &[]).map_err(diag::err_internal)
}

/// The marker of a chart cut for `reason`, in `placed`'s subtitle face, indented by `card_padding`. A text wider than the card is clipped by its edge.
pub fn cut_marker(placed: &Style, reason: TruncationReason, card_padding: f64, book: &FontBook) -> Result<CutMarker, Diagnostic> {
    let font = &placed.charts.title.base.subtitle.font;
    let family = numeral_paint_family(placed.font.family.as_str());
    let weight = Weight::of(&font.weight).attr();
    let label = display_text::language::tr("chart.cut_marker", None, &[("reason", &reason_text(reason)?)]).map_err(diag::err_internal)?;
    let face = crate::title::painted_font(placed.font.family.as_str(), &[], font.size, &font.weight, false)?;
    let label_width = book.raw_advance(&label, &face).map_err(diag::err_internal)?;
    let tooltip = display_text::language::tr("chart.cut_tooltip", None, &[]).map_err(diag::err_internal)?;
    let attrs = Attrs::new()
        .set("class", "dbt-chart-cut-label")
        .set("font-family", family)
        .set("font-size", crate::board::card::numeric(font.size))
        .set("font-weight", weight)
        .set("fill", font.color.as_str());
    let line = font.size.ceil();
    let cap = (font.size * 0.72).round();
    let label_left = card_padding + (cap * 1.15).round() + (font.size * 0.4).round();
    Ok(CutMarker { height: line + 8.0, label, label_width, size: font.size, tooltip, attrs, left: card_padding, baseline: line + 2.0, icon: (cap, placed.tones.warning.as_str().to_string()), label_left })
}

impl CutMarker {
    /// The marker's nodes in a card whose content ends at `top`.
    pub fn node(&self, top: f64) -> Node {
        let tooltip = Element { tag: "title".to_string(), attrs: Attrs::new(), children: vec![Child::Text(Chars::new(self.tooltip.as_str(), Escape::Mdsvg))] };
        let at = (self.label_left, top + self.baseline);
        let label = Node::text(Role::Label, at, self.attrs.clone(), self.label.as_str(), crate::text::line_ink(at, self.label_width, self.size, "start"));
        Node::group(Role::Chrome, Attrs::new().set("class", "dbt-chart-cut"), vec![Node::element(tooltip), self.triangle(top), label])
    }

    /// A filled triangle with its "!" cut out of it (even-odd), so the card shows through.
    fn triangle(&self, top: f64) -> Node {
        let (cap, fill) = &self.icon;
        let (width, y1) = ((cap * 1.15).round(), top + self.baseline);
        let (x0, y0, mid) = (self.left, y1 - cap, self.left + width / 2.0);
        let bar = (cap * 0.14).max(1.0);
        let rect = |path: PathData, y: f64, h: f64| path.move_to(mid - bar / 2.0, y).line_to(mid + bar / 2.0, y).line_to(mid + bar / 2.0, y + h).line_to(mid - bar / 2.0, y + h).close();
        let path = PathData::new().move_to(mid, y0).line_to(x0 + width, y1).line_to(x0, y1).close();
        let path = rect(path, y0 + cap * 0.38, cap * 0.3);
        let path = rect(path, y0 + cap * 0.76, bar);
        Node::path(Role::Chrome, path, Attrs::new().set("class", "dbt-chart-cut-icon").set("fill", fill.as_str()).set("fill-rule", "evenodd"))
    }
}
