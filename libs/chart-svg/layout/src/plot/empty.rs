//! A chart bound over no rows ([`bound::Cartesian::NoData`]): its marks background, its title band
//! when it has a title or a subtitle (laid out as a plane's is), and the "No results" card:
//! the headline centered in the plot box, which
//! is the cell inside the card and chart padding and under the title's band, and under it the filters
//! that reach the chart. There are no scales, so there are no axes, grids or marks to lay out.

use bind::bound::{self, Family};
use board_model::style::font::FontStyle;
use diagnostic::{diag, Diagnostic};
use measure::shaped::{Font, FontBook};
use measure::{baseline_shift, stand_in_family};
use scene::{Attrs, Extent, Node, Role, Shape};

use crate::board::band::TitleShift;
use crate::geom::{Insets, Rect, Size};
use crate::plot::cartesian::{heading_block, marks_background, Heading, Ink};
use crate::plot::legend::ink;
use crate::plot::negotiate::body as plot_box;

/// The gap between the headline and the filters line under it (`no_results::LINE_GAP`).
const LINE_GAP: f64 = 6.0;

/// The "No results" card's text centered in `area` (`no_results::render`): the headline in `text_face`
/// (`data-authored-kind="no_results"`), and under it, when the chart has a filters line, that line in
/// its own face (`no_results_filters`), cut to `area`'s width.
pub fn body(text_face: &FontStyle, filters: Option<(&FontStyle, &str)>, area: Rect, book: &FontBook) -> Result<Vec<Node>, Diagnostic> {
    let center = (area.x + area.width / 2.0, area.y + area.height / 2.0);
    let headline = ink(text_face)?;
    let text = display_text::language::tr("chart.no_results", None, &[])?;
    let line = |ink: &Ink, at: (f64, f64), text: &str, kind: &str| crate::text::plain(book, Role::Label, (at.0, at.1 + baseline_shift("middle", ink.size)), ink.attrs(Some("middle")).set("data-authored-kind", kind), text).map_err(diag::err_internal);
    let mut nodes = vec![line(&headline, center, text.as_str(), "no_results")?];
    if let Some((face, filters)) = filters {
        let ink = ink(face)?;
        let measured = Font { family: stand_in_family(face.family.as_ref()), size: face.size, weight: Some(400.0), italic: false, features: &[] };
        let fitted = measure::fit::truncate_label_by(filters, area.width, |text| book.raw_advance(text, &measured).map_err(diag::err_internal))?;
        let at = (center.0, center.1 + headline.size / 2.0 + LINE_GAP + ink.size / 2.0);
        let full = (fitted != filters).then_some(filters);
        let attrs = ink.attrs(Some("middle")).set("data-authored-kind", "no_results_filters");
        nodes.push(crate::text::lines_label_node(book, Role::Label, (at.0, at.1 + baseline_shift("middle", ink.size)), attrs, &[fitted], full, at.0, 0.0).map_err(diag::err_internal)?);
    }
    Ok(nodes)
}

/// The chart's root `<svg>` for a cell of `cell`, inside the board's `card_padding`: the marks
/// background, the title band when the chart has a title or a subtitle and [`body`] in the plot
/// box under it. `heading` is the chart's title resolved, present exactly when the chart has a
/// title or a subtitle. `band` is the title shift of a `cols` row.
pub fn draw(chart: &bound::Chart, heading: Option<&Heading>, cell: Size, book: &FontBook, card_padding: f64, band: TitleShift) -> Result<(Vec<Node>, Vec<Diagnostic>), Diagnostic> {
    let (Ok(Family::Cartesian(bound::Cartesian::NoData { empty, headline })), Some(frame)) = (&chart.family, &chart.frame) else {
        return Err(diag::err_internal("an empty plot reached a chart that is not bound over no rows with a frame"));
    };
    // A `cols` row's title shift pads the body down and lifts the title back, as a plot card's.
    let ((left, right, top, bottom), lift) = band.padded((frame.padding.left, frame.padding.right, frame.padding.top, frame.padding.bottom));
    let padding = Insets { top: top + card_padding, right: right + card_padding, bottom: bottom + card_padding, left: left + card_padding };
    let title = heading_block((chart.title.as_deref(), chart.subtitle.as_deref()), heading, cell.width, (padding.left, padding.top - lift), padding.right, book)?;
    let area = plot_box(Rect { x: 0.0, y: 0.0, width: cell.width, height: cell.height }, padding, title.as_ref().map(|(title, _)| &title.metrics), Insets::ZERO);
    let filters = empty.filters.as_deref().map(|line| (&frame.title.base.subtitle.font, line));
    let text = body(headline, filters, area, book)?;
    let mut children = vec![Node::rect(Role::Chrome, (0.0, 0.0, cell.width, cell.height), Attrs::new().set("fill", marks_background(frame)))];
    if let Some((_, nodes)) = &title {
        children.extend(nodes.iter().cloned());
    }
    children.extend(text);
    let extent = Extent { width: cell.width, height: cell.height };
    let diagnostics = title.map_or_else(Vec::new, |(title, _)| title.diagnostics);
    Ok((vec![Node::new(Role::Chrome, Attrs::new().set("class", "marks"), Shape::Svg { extent, children })], diagnostics))
}
