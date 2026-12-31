//! The board's drawn frame: the root `<svg>`, layout rectangle, rows/cols/grid stacking,
//! nested boards and chart cards written on nodes. It paints what
//! `layout::board::assemble::lay_out` decided and decides no layout across charts.
//!
//! A card draws at the larger of its slot and its own height, and the next row stacks by
//! what was drawn, not by the slot: the drawn board grows past its sized extent, and the report keeps
//! the sized boxes.
//!
//! The root closes with the footer and timestamp row (`layout::board::bands`, measured in the host's font
//! book). The timestamp prints `RunResult.env.data_as_of` (else `rendered_at`) in the board's zone.
//!
//! Above the layout the root draws its title, text and variables bands (`Header`,
//! the board's own title and text with their authoring blocks), and the page title. They are sized
//! through `Facts::root_band`, which carries the title alone, as the root's sizing does. A
//! variables band that fits beside the title shares its row, and the title's content is unwrapped
//! from its `<svg>` so its markdown rules dedupe with the text's. A board that does not author its
//! `width:` takes the width its title and text ask for (`Facts::own`). A nested board's own title, text and variables
//! band draw under one `header` block, inside its border. A `cols` row draws a pie no taller than it sizes.

use layout::board::cut_marker::CutMarker;
use bind::bound::{self, Family};
use bind::run::RunResult;
use bind::variables::Controls;
use board_model::board::layout::LayoutItem;
use board_model::board::BoardBody;
use board_model::board::Layout;
use board_model::board::{items, Board};
use board_model::chart::Chart as ModelChart;
use board_model::ids::{BoardId, ChartId, ItemId};
use board_model::style::page::TimestampPosition;
use board_model::style::variables::VariablesPosition;
use board_model::style::style::Style;
use pyrepr::float_repr;
use diagnostic::{diag, Diagnostic};
use display_text::language::tr;
use layout::board::assemble::{board_geometry, Laid, LaidBoard, LaidItem, Placed, PlacedBoard};
use layout::board::band::TitleShift;
use layout::board::bands::{self, Page};
use layout::board::prose_plan::{Plan, ProsePlans};
use layout::board::prose::ContentBox;
use layout::board::tree::Kind;
use layout::board::{card, chrome, contrast, frame, prose, variables};
use layout::families::callout::{CalloutCard, CalloutStyle};
use layout::families::kpi::{KpiCard, KpiFaces};
use layout::families::spark_bar::{self, SparkBarCard};
use layout::families::table::{Cell as TableCell, TableCard, TableFaces};
use layout::family::{Constraints, Family as CardFamily, Height, Layout as Laying};
use layout::geom::{Insets, Rect, Size};
use measure::shaped::FontBook;
use scene::{Attrs, Chars, Escape, Extent, Node, Role, Shape};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use crate::plot;
use crate::slot::{total_style, Slots, Words};
use crate::spacing::{self, Space, SpaceBox};
use crate::{Background, EngineFacts};
use layout::board::assemble::leaf;
use layout::geom::px;

/// `translate_group`: no wrapper for a translate that does nothing.
fn translated(nodes: Vec<Node>, x: f64, y: f64) -> Vec<Node> {
    if x == 0.0 && y == 0.0 {
        return nodes;
    }
    vec![Node::group(Role::Chrome, Attrs::new(), nodes).translate(x, y)]
}

/// `translate_group` for a flowing item: on a live page an item carries the top and height it
/// reflows by, which keeps its wrapper even at a zero translate.
fn translated_flowing(nodes: Vec<Node>, x: f64, y: f64, flow: Option<(f64, f64)>) -> Vec<Node> {
    let Some((flow_y, flow_h)) = flow else {
        return translated(nodes, x, y);
    };
    vec![Node::group(
        Role::Chrome,
        Attrs::new()
            .num("data-dbt-flow-y", flow_y)
            .num("data-dbt-flow-h", flow_h),
        nodes,
    )
    .translate(x, y)]
}

/// Every drawn chart's cell in sizing's frame: its place in its board's layout area plus each
/// enclosing nested board's own.
pub(crate) fn boxes(
    board: &Board,
    laid: &Laid,
    slots: &Slots,
    drawn: &bind::bound::DrawnSet,
) -> Vec<(ItemId, ChartId, Rect)> {
    /// A collapsed details board sizes its charts at nothing, where its content would start.
    fn collapsed(
        body: &BoardBody,
        at: &ItemId,
        (x, y): (f64, f64),
        out: &mut Vec<(ItemId, ChartId, Rect)>,
    ) {
        for placement in items(body, at) {
            sized_at_nothing(placement.item, placement.id, (x, y), out);
        }
    }
    fn sized_at_nothing(
        item: &LayoutItem,
        at: ItemId,
        (x, y): (f64, f64),
        out: &mut Vec<(ItemId, ChartId, Rect)>,
    ) {
        match item {
            LayoutItem::Chart { id, .. } => out.push((
                at,
                id.clone(),
                Rect {
                    x,
                    y,
                    width: 0.0,
                    height: 0.0,
                },
            )),
            LayoutItem::Board(nested) => collapsed(&nested.body, &at, (x, y), out),
        }
    }
    fn walk(
        board: &LaidBoard,
        (x0, y0): (f64, f64),
        slots: &Slots,
        drawn: &bind::bound::DrawnSet,
        out: &mut Vec<(ItemId, ChartId, Rect)>,
    ) {
        for item in &board.items {
            match item {
                LaidItem::Chart(p) => out.push((
                    p.item.clone(),
                    p.chart.clone(),
                    Rect {
                        x: x0 + p.x,
                        y: y0 + p.y + p.sized_dy,
                        width: p.width,
                        height: p.height,
                    },
                )),
                LaidItem::Board(b) => match slots.boards.get(&b.item) {
                    Some(body)
                        if body.details.is_some() && drawn.details_open(&body.id) != Some(true) =>
                    {
                        collapsed(body, &b.item, (x0 + b.x, y0 + b.y), out)
                    }
                    _ => walk(
                        &b.layout,
                        (x0 + b.x, y0 + b.y + b.sized_dy),
                        slots,
                        drawn,
                        out,
                    ),
                },
            }
        }
    }
    /// A hidden item is sized at nothing, at the origin, with every chart beneath it.
    fn hidden(
        body: &BoardBody,
        at: &ItemId,
        drawn: &bind::bound::DrawnSet,
        out: &mut Vec<(ItemId, ChartId, Rect)>,
    ) {
        if body.details.is_some() && drawn.details_open(&body.id) != Some(true) {
            return;
        }
        for placement in items(body, at) {
            if !drawn.in_open_tab(&body.id, &placement.pane) {
                continue;
            }
            if drawn.is_hidden(&placement.id) {
                sized_at_nothing(placement.item, placement.id, (0.0, 0.0), out);
            } else if let LayoutItem::Board(nested) = placement.item {
                hidden(&nested.body, &placement.id, drawn, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&laid.root, (0.0, 0.0), slots, drawn, &mut out);
    hidden(&board.body, &ItemId::root(), drawn, &mut out);
    out
}

/// The selection boxes of a card with no padding (`selection_boxes`, the outer and inner boxes are
/// one) and its content: the children of a chart wrapper whose card fills it.
fn unpadded(width: f64, height: f64, content: Vec<Node>) -> Vec<Node> {
    let selection = |class: &str| {
        Node::rect(
            Role::Chrome,
            (0.0, 0.0, px(width), px(height)),
            Attrs::new().set("class", class).set("fill", "transparent"),
        )
    };
    [
        vec![selection("dbt-box-outer"), selection("dbt-box-inner")],
        content,
    ]
    .concat()
}

/// A card moved inside its padding (left, right, top, bottom; `padded_authoring_content`): the outer
/// and inner selection boxes, then the content.
fn padded(
    extent: Extent,
    content: Vec<Node>,
    (left, right, top, bottom): (f64, f64, f64, f64),
    grows: bool,
) -> Vec<Node> {
    let boxes = [
        (
            "dbt-box-outer",
            (
                0.0,
                0.0,
                px(extent.width + left + right),
                px(extent.height + top + bottom),
            ),
        ),
        (
            "dbt-box-inner",
            (px(left), px(top), px(extent.width), px(extent.height)),
        ),
    ]
    .map(|(class, rect)| {
        Node::rect(
            Role::Chrome,
            rect,
            Attrs::new()
                .set("class", class)
                .set("fill", "transparent")
                .set_if(grows, "data-dbt-flow-bg", ""),
        )
    });
    [boxes.to_vec(), translated(content, px(left), px(top))].concat()
}

/// A rectangle as `(x, y, width, height)` or insets as `(left, right, top, bottom)`.
type Quad = (f64, f64, f64, f64);

/// A pie's or map's card: its height, its `<svg>`, the card's inner box and the title's warnings.
type DrawnCard = (f64, Node, Quad, Vec<Diagnostic>);

/// The box a card is laid out in, and what a height below the card's `min_height` means.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CardBox {
    pub width: f64,
    /// `None` is the card's natural height.
    pub height: Option<f64>,
}

/// A KPI card drawn in `cell`, the cell inside `pad` (left, right, top, bottom), the padding the host shrank
/// it by. Its `<svg>` extent, its content with the card's background reaching back out over the padding, and the
/// warnings it raises, in their order. The board's slot draws a KPI through this.
pub(crate) fn kpi_card(
    placed: &Style,
    kpi: &bind::bound::Kpi,
    id: &str,
    (row_labeled, cut): (bool, Option<&CutMarker>),
    pad: (f64, f64, f64, f64),
    cell: CardBox,
    book: &FontBook,
) -> Result<(Extent, Vec<Node>, Vec<Diagnostic>), Diagnostic> {
    let chart_style = &placed.charts.kpi;
    let faces = KpiFaces::of(chart_style).ruled_by(kpi);
    let (left, right, top, bottom) = pad;
    let card = KpiCard {
        id,
        kpi,
        style: chart_style,
        faces: &faces,
        pad: Insets {
            top,
            right,
            bottom,
            left,
        },
        row_labeled,
        cut,
    };
    let Laying {
        nodes,
        diagnostics: warnings,
        ..
    } = laid(&card, cell, None, book)?;
    let (extent, content) = card_svg(nodes)?;
    Ok((extent, content, warnings))
}

/// A card's `children` under `marker` at its top: the outer selection box grows by the band, and the rest moves down it.
fn atop_marker(children: Vec<Node>, marker: &CutMarker, card_padding: f64) -> Result<Vec<Node>, Diagnostic> {
    let mut rest = children.into_iter();
    let Some(mut outer) = rest.next() else { return Err(diag::err_internal("a card leads with its outer selection box")) };
    match &mut outer.shape {
        scene::Shape::Rect { h, .. } => *h += marker.height,
        _ => return Err(diag::err_internal("a card leads with its outer selection box")),
    }
    let marked = marker.node((card_padding, card_padding));
    Ok([vec![outer, marked], translated(rest.collect(), 0.0, marker.height)].concat())
}

/// The view root of a Vega-family chart's card is the `<svg class="marks">` the page runtime finds its marks by: a root whose layout drew it bare (a heatmap's, a facet's) takes it here.
fn marks_root(nodes: Vec<Node>) -> Vec<Node> {
    nodes
        .into_iter()
        .map(|mut node| {
            if matches!(node.shape, Shape::Svg { .. }) && node.attrs.get("class").is_none() {
                node.attrs = node.attrs.set("class", "marks");
            }
            node
        })
        .collect()
}

/// A callout card at its content's height, `width` wide or its least width if that is larger, with the project `images` its host read: its `<svg>` extent, its content and the warnings it raises. The board's
/// slot draws a callout through this.
pub(crate) fn callout_card(
    placed: &Style,
    body: &BoardBody,
    source: CalloutSource<'_>,
    width: f64,
    book: &FontBook,
) -> Result<(Extent, Vec<Node>, Vec<Diagnostic>), Diagnostic> {
    let CalloutSource { callout, id, images, scope } = source;
    let style = CalloutStyle::of(&placed.charts.callout, total_style(body)?)?;
    let card = CalloutCard {
        callout,
        style: &style,
        id,
        images,
        scope,
    };
    let Laying {
        nodes,
        diagnostics: warnings,
        ..
    } = laid(&card, CardBox { width, height: None }, None, book)?;
    let (extent, content) = card_svg(nodes)?;
    Ok((extent, content, warnings))
}

/// What a callout's card reads besides its style.
pub(crate) struct CalloutSource<'a> {
    pub callout: &'a bind::bound::Callout,
    pub id: &'a str,
    pub images: &'a bind::run::Images,
    pub scope: Option<&'a RefCell<mdsvg::StyleScope>>,
}

/// A spark_bar's card at `width`, drawn `height` tall (a board's cell already holds its row's `band.body_dy`; a
/// host's caller adds it), or at its natural height with no height; the host pads it from outside.
/// Its extent, its content and the warnings its natural layout raised.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spark_bar_card(
    placed: &Style,
    spark: &bind::bound::SparkBar,
    heading: &spark_bar::Heading,
    id: &str,
    cell: CardBox,
    band: TitleShift,
    book: &FontBook,
) -> Result<(Extent, Vec<Node>, Vec<Diagnostic>), Diagnostic> {
    let chart_style = &placed.charts.spark_bar;
    let face = spark_bar::face_of(chart_style);
    let fill = spark_bar::fill_of(placed)?;
    let placeholder = spark_bar::overlay_of(spark, placed, &face)?;
    let card = SparkBarCard {
        id,
        spark,
        heading,
        style: chart_style,
        face: &face,
        fill: &fill,
        placeholder,
    };
    let Laying {
        nodes, diagnostics, ..
    } = laid(&card, cell, Some(band), book)?;
    let (extent, content) = card_svg(nodes)?;
    Ok((extent, content, diagnostics))
}

/// A card laid out at its natural height, then, given a `height`, again filling it with the natural
/// pass's decisions frozen. The diagnostics are the natural pass's. A cell below the card's
/// `min_height` is a request: the card draws at its `min_height` and the caller reads the height back
/// (a card draws at least that tall and the next row stacks by what it drew). A height the natural
/// layout already has is that layout: the fill would lay the same nodes out again.
fn laid<F: CardFamily>(
    card: &F,
    CardBox { width, height }: CardBox,
    band: Option<TitleShift>,
    book: &FontBook,
) -> Result<Laying<F::Decisions>, Diagnostic> {
    layout::spacing::restart();
    let natural = card.layout(
        &Constraints {
            band,
            ..Constraints::natural(width)
        },
        book,
    )?;
    let Some(height) = height else {
        return Ok(natural);
    };
    let height = height.max(natural.min_height);
    if height == natural.extent()?.height {
        return Ok(natural);
    }
    let fill = Constraints {
        height: Height::Fill(height),
        frozen: Some(natural.decisions),
        band,
        ..Constraints::natural(width)
    };
    layout::spacing::restart();
    let drawn = card.layout(&fill, book)?;
    Ok(Laying {
        diagnostics: F::settled(natural.diagnostics, drawn.diagnostics.clone()),
        ..drawn
    })
}

/// What a row's `stretch` may be before it counts: the layout's own arithmetic leaves float noise at zero.
pub(crate) const STRETCH_NOISE: f64 = 1e-9;

/// Where a pie's card is drawn: its box, whether its row stretched it, and the title's shift.
#[derive(Clone)]
pub(crate) struct PieCell {
    pub cell: CardBox,
    pub stretched: bool,
    pub shift: TitleShift,
    /// The radius and center its row's wheels share.
    pub align: layout::family::Align,
}

/// A pie's card in a box `width` wide and `height` tall, or at its natural height with no height: the
/// height it draws to, its own `<svg>`, the inner selection box and the warnings its layout raised. The
/// natural pass decides the mode in the slot's own box, and a cols row aligns a pie no taller than it
/// sizes, which under an authored `height:` is the whole cell
/// (`render_svg_family` draws at the slot). A row that makes the pie taller than its natural height by a
/// `stretch` re-renders it at the slot's (`fix_slot_heights`), which no cached capped render serves. A
/// table pie composes its own canvas, which the slot was sized to, so no height fills it: its wheel and
/// table sit in the chart's box with no card padding around them. A cell below the wheel's
/// `min_height` is a request: the wheel draws at least that tall.
pub(crate) fn pie_card(
    site: &crate::slot::ChartSite,
    sized: &crate::slot::ChartSite,
    heights: &crate::slot::Heights,
    pie: &bind::bound::Pie,
    cell: PieCell,
    book: &FontBook,
) -> Result<DrawnCard, Diagnostic> {
    let card = crate::slot::pie_card(site, sized, heights, pie)?;
    let planned = pie_laid(&card, site, sized, heights, cell.clone(), book)?;
    let (width, pad) = (cell.cell.width, card.pad);
    let drawn = planned.extent()?.height;
    let [svg] = <[Node; 1]>::try_from(planned.nodes)
        .map_err(|_| diag::err_internal("a pie lays out to one root <svg>"))?;
    let inner = if planned.decisions.is_table() {
        (0.0, 0.0, px(width), px(drawn))
    } else {
        (
            px(pad.0),
            px(pad.2),
            px(width - pad.0 - pad.1),
            px(drawn - pad.2 - pad.3),
        )
    };
    Ok((drawn, svg, inner, planned.diagnostics))
}

/// The wheel [`pie_card`] draws in `cell`; `None` for a pie over no rows.
pub(crate) fn pie_ring(
    site: &crate::slot::ChartSite,
    heights: &crate::slot::Heights,
    pie: &bind::bound::Pie,
    cell: PieCell,
    book: &FontBook,
) -> Result<Option<layout::family::Ring>, Diagnostic> {
    let card = crate::slot::pie_card(site, site, heights, pie)?;
    Ok(pie_laid(&card, site, site, heights, cell, book)?.wheel)
}

/// [`pie_card`]'s layout: the natural pass decides the mode, and a wheel given a height draws again in it.
fn pie_laid(
    card: &layout::families::pie::PieCard,
    site: &crate::slot::ChartSite,
    sized: &crate::slot::ChartSite,
    heights: &crate::slot::Heights,
    PieCell { cell: CardBox { width, height }, stretched, shift, align }: PieCell,
    book: &FontBook,
) -> Result<layout::family::Layout<layout::families::pie::PieDecisions>, Diagnostic> {
    let natural = crate::slot::pie_natural_height(sized, heights, width)? + site.cut.map_or(0.0, |marker| marker.height);
    let authored = matches!(site.chart, ModelChart::Pie(c) | ModelChart::Donut(c) if c.radial.height.is_some());
    let wheel = match height {
        Some(height) if authored => height,
        Some(height) if stretched => height,
        Some(height) => height.min(natural),
        None => natural,
    };
    let natural_pass = card.layout(
        &Constraints {
            band: Some(shift),
            align: align.clone(),
            ..Constraints::natural(width)
        },
        book,
    )?;
    // The warnings are the drawn pass's: a total wider than its hole is measured on the wheel drawn.
    let planned = match height {
        Some(_) if !natural_pass.decisions.is_table() => {
            let filled = wheel.max(natural_pass.min_height);
            card.layout(
                &Constraints {
                    height: Height::Fill(filled),
                    band: Some(shift),
                    frozen: Some(natural_pass.decisions),
                    align,
                    ..Constraints::natural(width)
                },
                book,
            )?
        }
        _ => natural_pass,
    };
    let mut planned = planned;
    // A table pie keeps its own canvas, but the slot it is drawn in is the box its mode is judged against.
    if let Some(slot) = height {
        planned.diagnostics.extend(card.hybrid_sized_mode_warning(
            book,
            &planned.decisions,
            (width, slot),
            shift,
        )?);
    }
    Ok(planned)
}

/// A map's card in `(width, height)`: its height, its `<svg>`, the card's inner box and the title's warnings. The
/// height is the slot's, or the aspect ratio's natural one when the host gives none; a cell below the map's
/// `min_height` is a request the map draws at least as tall as (see [`laid`]).
pub(crate) fn geoshape_card(
    site: &crate::slot::ChartSite,
    heights: &crate::slot::Heights,
    geo: &bind::bound::Geoshape,
    cell: CardBox,
    shift: TitleShift,
    book: &FontBook,
) -> Result<DrawnCard, Diagnostic> {
    let card = crate::slot::geoshape_card(site, heights, geo, cell.width)?;
    let pad = card.pad;
    let laying = laid(&card, cell, Some(shift), book)?;
    let height = laying.extent()?.height;
    let [svg] = <[Node; 1]>::try_from(laying.nodes)
        .map_err(|_| diag::err_internal("a map lays out to one <svg>"))?;
    let inner = (
        px(pad.0),
        px(pad.2),
        px(cell.width - pad.0 - pad.1),
        px(height - pad.2 - pad.3),
    );
    Ok((height, svg, inner, laying.diagnostics))
}

/// A point map's card in `(width, height)`, as [`geoshape_card`] gives a base map's.
pub(crate) fn point_map_card(
    site: &crate::slot::ChartSite,
    heights: &crate::slot::Heights,
    map: &bind::bound::PointMap,
    cell: CardBox,
    shift: TitleShift,
    book: &FontBook,
) -> Result<DrawnCard, Diagnostic> {
    let card = crate::slot::point_map_card(site, heights, map, cell.width)?;
    let pad = card.pad;
    let laying = laid(&card, cell, Some(shift), book)?;
    let height = laying.extent()?.height;
    let [svg] = <[Node; 1]>::try_from(laying.nodes)
        .map_err(|_| diag::err_internal("a map lays out to one <svg>"))?;
    let inner = (
        px(pad.0),
        px(pad.2),
        px(cell.width - pad.0 - pad.1),
        px(height - pad.2 - pad.3),
    );
    Ok((height, svg, inner, laying.diagnostics))
}

/// A plot's selection boxes: the slot, and the slot inside the card and chart padding.
fn selection_boxes(
    (width, height): (f64, f64),
    own: &board_model::style::board::PaddingStyle,
    card_padding: f64,
) -> Vec<Node> {
    let (left, top) = (card_padding + own.left, card_padding + own.top);
    let inner = (
        (width - left - card_padding - own.right).max(0.0),
        (height - top - card_padding - own.bottom).max(0.0),
    );
    [
        ("dbt-box-outer", (0.0, 0.0, px(width), px(height))),
        (
            "dbt-box-inner",
            (px(left), px(top), px(inner.0), px(inner.1)),
        ),
    ]
    .map(|(class, rect)| {
        Node::rect(
            Role::Chrome,
            rect,
            Attrs::new().set("class", class).set("fill", "transparent"),
        )
    })
    .to_vec()
}

/// A card or title drawn as its chrome and one `<svg>`, last: its extent, then its chrome and its children,
/// which the wrapper takes in the `<svg>`'s place.
fn card_svg(mut nodes: Vec<Node>) -> Result<(Extent, Vec<Node>), Diagnostic> {
    let card = nodes
        .pop()
        .ok_or_else(|| diag::err_internal("a card or title is laid out to nodes".to_string()))?;
    match card.shape {
        Shape::Svg { extent, children } => {
            nodes.extend(children);
            Ok((extent, nodes))
        }
        _ => Err(diag::err_internal(
            "a card or title ends in its <svg>".to_string(),
        )),
    }
}

/// The board's title when it has one: the test is the authored `not title`, which
/// `texts::filled` settles by dropping `title: ""`, so a title present here draws a heading even when its
/// template filled to nothing.
pub(crate) fn title_text(body: &BoardBody) -> Option<&str> {
    body.title.as_ref().map(|title| title.as_str())
}

/// The prose plan, pictures, style scope and heading ids a header's text is built with.
pub(crate) struct HeaderProse<'a, 's> {
    pub plan: Option<Plan>,
    pub pictures: prose::Pictures<'a>,
    pub scope: &'s mut mdsvg::StyleScope,
    /// The ids the drawn board's headings have taken; a measuring pass hands a set of its own.
    pub heading_ids: &'s mut prose::HeadingIds,
}
/// The board's own title and text above its layout: their nodes, in
/// the page's frame, and the height they stack to.
pub(crate) struct Header {
    pub nodes: Vec<Node>,
    /// What the header draws over the layout: the float chip.
    pub overlay: Vec<Node>,
    /// Whether the filters can fold and unfold: the layout below them is `data-dbt-below-variables`.
    pub folds: bool,
    pub non_layout_height: f64,
    pub gap_before_layout: f64,
    /// Whether the title and the controls share one band.
    pub inline: bool,
    /// `style.frame.card_padding` above the header's content, which the sides share; none when the header holds nothing.
    pub pad: f64,
    /// What drawing the controls reports.
    pub warnings: Vec<Diagnostic>,
}

/// What a board draws under its filters, in a group of its own when they can fold: the runtime moves it by the
/// difference between the two forms' heights.
fn below_variables(nodes: Vec<Node>, folds: bool) -> Vec<Node> {
    if folds {
        vec![Node::group(
            Role::Chrome,
            Attrs::new().set("data-dbt-below-variables", "true"),
            nodes,
        )]
    } else {
        nodes
    }
}

/// The form of the filters a board draws hidden beside the one it starts in.
enum Alt {
    /// The other form of the filters on the title's line.
    Beside(variables::BesideTitle),
    /// A strip on its own line under the title and text, open or folded.
    Stacked(Node),
}

/// A tagged authoring block: a block's selection boxes and content in a group that starts one
/// padding before the content (`selection_boxes`, `padded_authoring_content`), so the ink lands
/// where it would untagged and the tagged box is the padded outer one. `mark` is the
/// `(top, height)` of the words inside a block that reserved more height than they fill.
fn tagged(
    path: &str,
    kind: &str,
    content: Vec<Node>,
    (x, y): (f64, f64),
    (width, height): (f64, f64),
    (pad_left, pad_right, pad_top): (f64, f64, f64),
    mark: Option<(f64, f64)>,
) -> Node {
    let (outer_width, outer_height) = (width + pad_left + pad_right, height + pad_top);
    let (mark_y, mark_height) = mark.map_or((0.0, outer_height), |(top, h)| (top + pad_top, h));
    let rect = |class: &str, rect: (f64, f64, f64, f64)| {
        Node::rect(
            Role::Chrome,
            rect,
            Attrs::new().set("class", class).set("fill", "transparent"),
        )
    };
    let boxes = vec![
        rect(
            "dbt-box-outer",
            (0.0, px(mark_y), px(outer_width), px(mark_height)),
        ),
        rect(
            "dbt-box-inner",
            (px(pad_left), px(pad_top), px(width), px(height)),
        ),
    ];
    let attrs = Attrs::new()
        .set("data-authored-path", path)
        .set("data-authored-kind", kind);
    let children = [boxes, translated(content, px(pad_left), px(pad_top))].concat();
    Node::group(Role::Chrome, attrs, children).translate(px(x - pad_left), px(y - pad_top))
}

/// Where a board's own title and text open and what separates their blocks: the top left of the
/// frame they sit in, the gap between blocks, and whether a layout follows.
pub(crate) struct HeaderFrame {
    pub origin: (f64, f64),
    /// What separates one block from the next.
    pub pitch: f64,
    pub has_items: bool,
    /// Whether the first drawn item is a text block of its own (`opens_with_text`).
    pub opens_with_text: bool,
    /// Which board's title this is, and where its `cols` row moves it.
    pub title_kind: prose::TitleKind,
    pub shift: TitleShift,
    /// Where the board's title and text are authored.
    pub header_path: HeaderPath,
    /// Whether the board is a nested one: its band sits apart from its header by `style.variables.gap`.
    pub nested: bool,
}

/// Where a board's title and text sit in the file being edited.
pub(crate) enum HeaderPath {
    /// The root: its title and text are keys at the document root, each its own handle. A frame that
    /// only measures a nested board's band takes it too: the band's height is the same in every arm.
    Root,
    /// A nested board at this authored path: its title and text are one `header` handle.
    Nested(String),
    /// A board placed from another file or below one: it has no coordinates in this file, so it
    /// stamps no handle.
    Pathless,
}

impl HeaderFrame {
    /// A nested board's frame: its blocks open at its padding and are separated by its own
    /// `style.gap`. The header draws with that gap alone and sizes it with the card gap added
    /// (`nested_board_sizing_context`), so the board's draw passes a `card_gap` of 0 and its sizing
    /// the board's.
    pub(crate) fn nested(
        geometry: &layout::board::assemble::BoardGeometry,
        card_gap: f64,
        has_items: bool,
        opens_with_text: bool,
        title_kind: prose::TitleKind,
        shift: TitleShift,
        header_path: HeaderPath,
    ) -> Self {
        let gap = geometry.gap.unwrap_or(0.0) + card_gap;
        Self {
            origin: (
                geometry.padding.left + geometry.border_width,
                geometry.padding.top + geometry.border_width,
            ),
            pitch: gap,
            has_items,
            opens_with_text,
            title_kind,
            shift,
            header_path,
            nested: true,
        }
    }
}

impl Header {
    /// What the title and text take above the layout, with the gap below them.
    pub(crate) fn band(&self) -> f64 {
        self.non_layout_height + self.gap_before_layout
    }

    pub(crate) fn of(
        words: &Words,
        frame: &HeaderFrame,
        book: &FontBook,
        controls: &Controls,
        content_width: f64,
        canvas: Option<&str>,
        prose: HeaderProse<'_, '_>,
    ) -> Result<Self, Diagnostic> {
        let HeaderProse { plan, pictures, scope, heading_ids } = prose;
        let Words {
            title: title_words,
            text: text_words,
            total,
            trusted_raw,
        } = *words;
        let (page_padding, card_padding) = (frame.origin.0, total.frame.card_padding);
        let HeaderFrame {
            pitch, has_items, ..
        } = frame;
        let (pitch, has_items) = (*pitch, *has_items);
        let header_path = &frame.header_path;
        let prose_width = prose::title_width(content_width, card_padding);
        let title = title_words
            .map(|text| prose::title(total, text, book, prose_width, frame.title_kind, pictures))
            .transpose()?;
        let title_height = title
            .as_ref()
            .map_or(0.0, |t| t.height.max(total.title.base.min_height));
        // A nested board's controls are tagged by its own path.
        let variables_path = match header_path {
            HeaderPath::Root => "variables".to_string(),
            HeaderPath::Nested(path) => format!("{path}.variables"),
            HeaderPath::Pathless => String::new(),
        };
        let heading = title.as_ref().map(|t| variables::Headline {
            height: title_height,
            baseline: t.baseline,
            first_line_middle: t.first_line_middle,
            one_line_width: t.one_line_width,
        });
        // `should_use_title_inline_band`: the controls share the title's row when they fit beside it.
        let mut inline = match &heading {
            Some(heading) if !controls.list.is_empty() => variables::inline(
                controls,
                heading,
                (content_width - 2.0 * card_padding).max(1.0),
                card_padding,
                &variables_path,
                total,
                book,
            )?,
            _ => None,
        };
        // The inline band holds the title's content, not its `<svg>`, so its markdown rules and the
        // text's are one scope; a title that is an `<svg>` of its own shares none.
        if let (Some(title), Some(_)) = (&title, &inline) {
            scope.note(&title.rules);
        }
        let text = text_words
            .map(|t| {
                let plan = plan.ok_or_else(|| {
                    diag::err_internal("a board's text is planned before it is drawn")
                })?;
                prose::text(
                    total,
                    t,
                    book,
                    prose::Slot {
                        width: prose::slot_width(content_width, card_padding),
                        plan,
                    },
                    pictures,
                    trusted_raw,
                    scope,
                    heading_ids,
                )
            })
            .transpose()?;
        let text_height = text.as_ref().map_or(0.0, |t| t.height);
        let inline_used = inline.is_some();
        // Resolving the title's and the text's images reports first, as they draw before the
        // controls.
        let mut warnings = [
            title
                .as_ref()
                .map(|t| t.diagnostics.clone())
                .unwrap_or_default(),
            text.as_ref()
                .map(|t| t.diagnostics.clone())
                .unwrap_or_default(),
            inline
                .as_mut()
                .map(|band| std::mem::take(&mut band.warnings))
                .unwrap_or_default(),
        ]
        .concat();
        // A float board is a chip over the board's corner, drawn once and never folded. Every other board has
        // two forms of its filters, open and folded, and a reader can switch between them: the board is laid out
        // as the form it starts in, the other is drawn hidden beside it.
        let vars_style = &total.variables;
        let floats = vars_style.position == VariablesPosition::Float;
        let has_controls = !controls.list.is_empty();
        let start_folded = vars_style.collapsed.unwrap_or(floats);
        let titled = title_words.is_some();
        // "Inline" is beside the title when the fields fit its line, `block` otherwise: a live strip that did not fit
        // is drawn exactly as `block` draws it. An export keeps its one line of read-out whichever it is.
        let as_block = (controls.live && has_controls && titled && inline.is_none() && vars_style.position == VariablesPosition::Inline).then(|| {
            let mut block = total.clone();
            block.variables.position = VariablesPosition::Block;
            block
        });
        let strip_style = as_block.as_ref().unwrap_or(total);
        let draw_open = || {
            let (width, align) = variables::standalone(titled, content_width, card_padding, strip_style, false);
            variables::band(controls, width, align, &variables_path, strip_style, book)
        };
        let draw_folded = || {
            let (width, align) = variables::standalone(titled, content_width, card_padding, strip_style, false);
            variables::folded::bar(controls, width, align, &variables_path, strip_style, book)
        };
        let mut overlay_start = None;
        if floats && has_controls {
            let canvas = canvas.ok_or_else(|| {
                diag::err_style_css_value_invalid(
                    "a float filter bar needs a solid board background to fill its menu with; \
                     style.background is a gradient, pattern or url()",
                )
            })?;
            // A nested board's chip says which section it opens; the board's says Filters.
            let filters = tr("controls.filters", None, &[]).map_err(diag::err_internal)?;
            let label = match (header_path, title_words) {
                (HeaderPath::Nested(_), Some(title)) => title,
                _ => &filters,
            };
            // The chip keeps the title's one line, and the gap after it, free of readout.
            let reserve = heading.as_ref().map_or(0.0, |t| t.one_line_width + vars_style.gap);
            let (width, _) = variables::standalone(titled, content_width, card_padding, total, true);
            overlay_start = Some(if controls.live {
                // The page draws the chip itself, at the window's edge and the UI's own size.
                variables::folded::overlay(controls, width, label, &variables_path, canvas, !start_folded, total, book)?
            } else {
                variables::folded::chip(controls, width, label, &variables_path, canvas, total, book, reserve)?
            });
        }
        // An export has no runtime to fold the strip: it draws the one line of read-out alone.
        let foldable = has_controls && !floats && controls.live;
        // The beside-the-title twin of the inline band, when the title shares its line with the controls.
        let mut beside = match (&inline, &heading) {
            (Some(open), Some(heading)) if foldable => Some(variables::inline_folded(open, heading, controls, &variables_path, total, book)?),
            _ => None,
        };
        // Starting folded beside the title: the folded bar takes the band's place, the open strip becomes the alt.
        if start_folded {
            if let (Some(band), Some(folded)) = (inline.as_mut(), beside.as_mut()) {
                std::mem::swap(&mut band.strip, &mut folded.strip);
                std::mem::swap(&mut band.strip_dy, &mut folded.strip_dy);
                std::mem::swap(&mut band.height, &mut folded.height);
            }
        }
        let strip = if !has_controls || floats || inline.is_some() {
            None
        } else {
            let (strip, height) = if !controls.live {
                let (width, align) = variables::standalone(titled, content_width, card_padding, total, false);
                let (strip, height, _) = variables::folded::export_bar(controls, width, align, total, book)?;
                (strip, height)
            } else if start_folded {
                draw_folded()?
            } else {
                let (strip, height, strip_warnings) = draw_open()?;
                warnings.extend(strip_warnings);
                (strip, height)
            };
            Some((strip, height))
        };
        let variables_height = strip.as_ref().map_or(0.0, |(_, height)| *height);
        let inline_height = inline.as_ref().map_or(0.0, |band| band.height);
        let shift = frame.shift;
        // The space above the variables band: a nested board's is `style.variables.gap`, the root's its board gap.
        let variables_gap = if frame.nested {
            total.variables.gap
        } else {
            pitch
        };
        // What stacking the header comes to with the filters in a form that shares the title's band
        // (`inline_used`, `inline_height`) or sits under it (`variables_height`).
        let box_of = |inline_used: bool, inline_height: f64, variables_height: f64| {
            // Text that opens a nested board with no title is its row's title: it moves onto the shared baseline as a title
            // would, and the card is as much taller (the text shift).
            let text_shift = if text.is_some() && (title.is_none() || inline_used) {
                frame.shift.title_dy
            } else {
                0.0
            };
            let stacked_title_height = if inline_used {
                0.0
            } else if title.is_some() {
                title_height + shift.body_dy
            } else {
                title_height
            };
            (
                prose::content_box(
                    stacked_title_height,
                    inline_height,
                    text_height + text_shift,
                    variables_height,
                    pitch,
                    variables_gap,
                    has_items,
                    frame.opens_with_text,
                    card_padding,
                ),
                text_shift,
            )
        };
        let (band, text_shift) = box_of(inline_used, inline_height, variables_height);
        // The other form, drawn hidden, and what a reader's switch moves: `fold_open_height` and
        // `fold_folded_height` are what each form adds to the header beyond a board with no filters.
        let fold = if !foldable {
            None
        } else {
            let (form, alt_box, alt) = if let Some(beside) = beside {
                let form = if start_folded { "open" } else { "folded" };
                (form, box_of(true, beside.height, 0.0).0, Alt::Beside(beside))
            } else if start_folded {
                let (node, height, open_warnings) = draw_open()?;
                warnings.extend(open_warnings);
                ("open", box_of(false, 0.0, height).0, Alt::Stacked(node))
            } else {
                let (node, height) = draw_folded()?;
                ("folded", box_of(false, 0.0, height).0, Alt::Stacked(node))
            };
            let adds = |b: ContentBox| {
                let none = box_of(false, 0.0, 0.0).0;
                let rounded = |h: f64| float_repr((h * 100.0).round() / 100.0);
                rounded(
                    b.non_layout_height + b.gap_before_layout
                        - none.non_layout_height
                        - none.gap_before_layout,
                )
            };
            let (open, folded) = if form == "open" {
                (adds(alt_box), adds(band))
            } else {
                (adds(band), adds(alt_box))
            };
            let marks = Attrs::new()
                .set("data-dbt-fold-start", if start_folded { "folded" } else { "open" })
                .set("data-dbt-fold-open-height", open)
                .set("data-dbt-fold-folded-height", folded)
                .set("data-dbt-fold-text", tr("controls.fold_filters", None, &[]).map_err(diag::err_internal)?)
                .set("data-dbt-unfold-text", tr("controls.unfold_filters", None, &[]).map_err(diag::err_internal)?);
            Some((form, alt_box, alt, marks))
        };
        // Under `inline` the text follows the band, whose height a swap changes: the text moves with the layout.
        let text_follows_band = inline_used && fold.is_some();
        let under_band = |nodes: Vec<Node>| below_variables(nodes, text_follows_band);
        let mark = |node: Node| match &fold {
            Some((_, _, _, marks)) => variables::marked(node, marks.clone()),
            None => Ok(node),
        };
        let inline_dx = inline.as_ref().map(|band| band.strip_dx);
        let inline = match inline {
            Some(band) => Some(variables::Inline { strip: mark(band.strip)?, ..band }),
            None => None,
        };
        let strip = match strip {
            Some((node, height)) => Some((mark(node)?, height)),
            None => None,
        };
        let hidden = |form: &str, node: Node, (x, y): (f64, f64)| {
            Node::group(
                Role::Chrome,
                Attrs::new()
                    .set("data-dbt-fold-alt", form)
                    .set("display", "none"),
                vec![node],
            )
            .translate(px(x), px(y))
        };
        let (x, mut y) = (
            page_padding + card_padding,
            frame.origin.1 + band.content_top,
        );
        let header_start = y;
        // The handle's mark follows a stacked title only: an inline band draws none of its own.
        let line_box = title.as_ref().filter(|_| !inline_used).map(|t| t.line_box);
        // A nested board's title and text are one `header` block: each piece sits at its offset from the
        // block's own origin (`header_piece`).
        let mut pieces: Vec<Node> = Vec::new();
        let piece = |kind: &str, content: Vec<Node>, at: f64| {
            Node::group(
                Role::Chrome,
                Attrs::new().set("data-authored-kind", kind),
                content,
            )
            .translate(0.0, px(at) - px(header_start))
        };
        let mut nodes = Vec::new();
        match (title, inline) {
            (Some(title), Some(inline)) => {
                // The inline band: the title's block claims no more on its right than
                // the gap to the strip, and the band claims the top inset once, where it is placed.
                let pad = (card_padding, card_padding.min(total.variables.gap), 0.0);
                // `extract_svg_inner_content`: the band holds the title's content, not its `<svg>`, so
                // its markdown rules dedupe against the text's in one scope.
                let (_, content) = card_svg(vec![title.svg])?;
                let strip =
                    translated(vec![inline.strip], px(inline.strip_dx), px(inline.strip_dy));
                // Under a header handle, or with no handle at all, the title carries its bare kind.
                let bare = || {
                    Node::group(
                        Role::Chrome,
                        Attrs::new().set("data-authored-kind", "title"),
                        content.clone(),
                    )
                    .translate(px(card_padding), px(inline.title_dy))
                };
                match header_path {
                    // A nested board's header handle covers the band: the band is one piece of the handle,
                    // offset from the content's origin.
                    HeaderPath::Nested(_) => pieces.extend(translated(
                        [vec![bare()], strip].concat(),
                        px(page_padding) - px(x),
                        px(y) - px(header_start),
                    )),
                    HeaderPath::Pathless => nodes.extend(translated(
                        [vec![bare()], strip].concat(),
                        px(page_padding),
                        px(y),
                    )),
                    HeaderPath::Root => {
                        let block = tagged(
                            "title",
                            "title",
                            content,
                            (card_padding, inline.title_dy),
                            (inline.title_width, title_height),
                            pad,
                            Some(title.line_box),
                        );
                        nodes.extend(translated(
                            [vec![block], strip].concat(),
                            px(page_padding),
                            px(y),
                        ));
                    }
                }
                y += inline.height;
                if text_words.is_some() {
                    y += pitch;
                }
            }
            (Some(title), None) if matches!(header_path, HeaderPath::Nested(_)) => {
                pieces.push(piece("title", vec![title.svg], y + shift.title_dy));
                y += title_height + shift.body_dy;
            }
            (Some(title), None) if matches!(header_path, HeaderPath::Pathless) => {
                nodes.extend(translated(vec![title.svg], px(x), px(y + shift.title_dy)));
                y += title_height + shift.body_dy;
            }
            (Some(title), None) => {
                let block = tagged(
                    "title",
                    "title",
                    vec![title.svg],
                    (x, y),
                    (prose_width, title_height),
                    (card_padding, card_padding, band.content_top),
                    Some(title.line_box),
                );
                nodes.push(block);
                y += title_height;
            }
            _ => {}
        }
        if let Some(text) = text {
            y += text_shift;
            // The band's top inset is claimed once, by whichever block opens it.
            let top = if title_words.is_some() {
                0.0
            } else {
                band.content_top
            };
            if matches!(header_path, HeaderPath::Nested(_)) {
                pieces.extend(under_band(vec![piece("text", text.nodes, y)]));
            } else if matches!(header_path, HeaderPath::Pathless) {
                nodes.extend(under_band(translated(text.nodes, px(x), px(y))));
            } else {
                nodes.extend(under_band(vec![tagged(
                    "text",
                    "text",
                    text.nodes,
                    (x, y),
                    (prose_width, text_height),
                    (card_padding, card_padding, top),
                    None,
                )]));
            }
            y += text_height;
        }
        if let (HeaderPath::Nested(path), false) = (header_path, pieces.is_empty()) {
            // A combined header opening with a title is seated the way the standalone title is, and ends
            // where the header ends: the title's trailing margin is the rhythm to the text under it.
            let height = y - header_start;
            let mark = line_box.map(|(top, line_height)| {
                (
                    top,
                    if text_words.is_some() {
                        height - top
                    } else {
                        line_height
                    },
                )
            });
            nodes.push(tagged(
                path,
                "header",
                pieces,
                (x, header_start),
                (prose_width, height),
                (card_padding, card_padding, band.content_top),
                mark,
            ));
        }
        let after_text = y;
        // Title or text above a strip: one gap (`compute_board_content_box`).
        let strip_gap = if title_words.is_some() || text_words.is_some() {
            variables_gap
        } else {
            0.0
        };
        if let Some((strip, _)) = strip {
            y += strip_gap;
            nodes.extend(translated(vec![strip], px(x), px(y)));
        }
        // The float chip's row is centered on the middle of the title's first line, else it opens at the
        // content top; it is drawn after the layout so no card covers it.
        let mut overlay = Vec::new();
        if let Some(chip) = overlay_start {
            let top = frame.origin.1 + band.content_top;
            let chip_y = match &heading {
                Some(heading) => {
                    top + shift.title_dy + heading.first_line_middle - total.variables.container_height / 2.0
                }
                None => top,
            };
            overlay.extend(translated(vec![chip], px(x), px(chip_y)));
        }
        let mut folds = false;
        if let Some((form, alt_box, alt, _)) = fold {
            folds = true;
            match alt {
                Alt::Beside(beside) => nodes.push(hidden(
                    form,
                    beside.strip,
                    (
                        page_padding + inline_dx.ok_or_else(|| diag::err_internal("a folded bar beside the title follows an inline band"))?,
                        header_start + beside.strip_dy,
                    ),
                )),
                Alt::Stacked(node) => nodes.push(hidden(
                    form,
                    node,
                    (x, after_text - band.content_top + alt_box.content_top + strip_gap),
                )),
            }
        }
        Ok(Header {
            nodes,
            overlay,
            folds,
            non_layout_height: band.non_layout_height,
            gap_before_layout: band.gap_before_layout,
            inline: inline_used,
            pad: band.content_top,
            warnings,
        })
    }
}

/// The four bands of width `[top, right, bottom, left]` inside `(x, y, w, h)`, the top and bottom spanning it and the sides between them.
fn ring((x, y, w, h): (f64, f64, f64, f64), [top, right, bottom, left]: [f64; 4]) -> [(&'static str, f64, Quad); 4] {
    let between = h - top - bottom;
    [
        ("top", top, (x, y, w, top)),
        ("right", right, (x + w - right, y + top, right, between)),
        ("bottom", bottom, (x, y + h - bottom, w, bottom)),
        ("left", left, (x, y + top, left, between)),
    ]
}

/// The settings that pitch a board's items: its own gap, then the card gap. A nested board's is `style.gap`; the root's is its layout's.
fn gap_settings(kind: Kind, gap: f64, pitch: f64, nested: bool) -> Vec<(&'static str, f64)> {
    let own = match (nested, kind) {
        (true, _) => "style.gap",
        (false, Kind::Rows) => "style.layout.rows.gap",
        (false, Kind::Cols) => "style.layout.cols.gap",
        (false, Kind::Grid { .. }) => "style.layout.grid.gap",
        // A tabs layout has no gap of its own.
        (false, Kind::Tabs { .. }) => return vec![("style.frame.card_gap", pitch)],
    };
    vec![(own, gap), ("style.frame.card_gap", pitch - gap)]
}

struct Composer<'a, F> {
    run: &'a RunResult,
    /// The project images the board's words write, and the words that build one.
    pictures: prose::Pictures<'a>,
    bound: &'a bound::Board,
    slots: &'a Slots<'a>,
    facts: &'a F,
    book: &'a FontBook,
    /// The warnings the drawn charts raised against their widths, in the order they draw.
    warnings: RefCell<Vec<Diagnostic>>,
    /// The canvas the board being drawn paints for what it contains (`composite_over_canvas`); `None` when unknown.
    canvas: RefCell<Option<String>>,
    /// The height each drawn pie came to, by its placement: the pie's sized box is its own
    /// height, never the taller cell a `cols` row gives it.
    pie_heights: RefCell<BTreeMap<ItemId, f64>>,
    /// The first placement drawn of each pie at a width: a pie is sized once per `(id, width)` and
    /// draws a later placement at that width in those boxes, painted under its own style.
    first_pies: RefCell<BTreeMap<(String, u64), ItemId>>,
    /// How many placements of each chart are drawn so far, in drawing order: the next one's number
    /// (every drawn chart counts, an error card's included).
    placements: RefCell<BTreeMap<String, usize>>,
    /// The narrowest width each map placed more than once has drawn at so far, whose warnings speak for it.
    claims: RefCell<BTreeMap<String, f64>>,
    /// A bar's plot-height estimate at its narrowest placement so far (a later placement at the same width replaces an earlier one's), with that width.
    plot_heights: RefCell<BTreeMap<String, (f64, layout::plot::plot_height::Facts)>>,
    prose: &'a ProsePlans,
    /// The markdown rules written so far into the `<svg>` being composed.
    scope: RefCell<mdsvg::StyleScope>,
    /// The heading ids the board has given out, shared by every text it draws: a nested board is an
    /// `<svg>` of its own, and an id is still the whole document's.
    heading_ids: RefCell<prose::HeadingIds>,
    /// Where the board or card being drawn has its origin on the page, which the spacing boxes are recorded against.
    origin: Cell<(f64, f64)>,
    /// The spacing boxes drawn so far; recorded only under `Chrome::spacing`.
    spacing: RefCell<Vec<SpaceBox>>,
}

/// What the board's painted render reads: the board, its bound form, its slot plan and layout, and the run.
pub(crate) struct Painted<'a> {
    pub board: &'a Board,
    pub bound: &'a bound::Board,
    pub slots: &'a Slots<'a>,
    pub laid: &'a Laid,
    pub run: &'a RunResult,
}

type Composed = (
    Vec<Node>,
    Vec<Diagnostic>,
    BTreeMap<ItemId, f64>,
    Vec<(String, layout::plot::plot_height::Facts)>,
);

pub(crate) fn board<F: EngineFacts>(
    painted: Painted<'_>,
    pictures: prose::Pictures<'_>,
    facts: &F,
    book: &FontBook,
) -> Result<Composed, Diagnostic> {
    let Painted { board, bound, slots, laid, run } = painted;
    let style = facts.style(&board.body)?;
    let body = &board.body;
    let total = total_style(body)?;
    let page_padding = board_geometry(style)?.frame_margin;
    let background = leaf(style.background.as_ref(), "style.background")?.as_str();
    let root_canvas = contrast::composite_over_canvas(background, None);
    let _spacing = facts.chrome().spacing.then(layout::spacing::open);
    let composer = Composer {
        bound,
        slots,
        facts,
        book,
        run,
        pictures,
        warnings: RefCell::new(Vec::new()),
        canvas: RefCell::new(root_canvas.clone()),
        pie_heights: RefCell::new(BTreeMap::new()),
        first_pies: RefCell::new(BTreeMap::new()),
        placements: RefCell::new(BTreeMap::new()),
        claims: RefCell::new(BTreeMap::new()),
        plot_heights: RefCell::new(BTreeMap::new()),
        prose: &laid.prose,
        scope: RefCell::default(),
        heading_ids: RefCell::default(),
        origin: Cell::new((0.0, 0.0)),
        spacing: RefCell::new(Vec::new()),
    };
    let content_width = (laid.width - 2.0 * page_padding).max(0.0);
    let none = Controls { list: Vec::new(), reset_enabled: false, language: None, live: run.env.interactive_controls };
    let controls = slots.controls.get(&ItemId::root()).unwrap_or(&none);
    // The root's layout keeps the items it hides and then draws as an empty rectangle
    // with the gap before it: a layout "has items" when it authors any, hidden ones included.
    let has_items = crate::slot::authored_items(body);
    let frame = HeaderFrame {
        origin: (page_padding, page_padding),
        pitch: laid.root.pitch,
        has_items,
        opens_with_text: layout::board::assemble::opens_with_text(
            body,
            &ItemId::root(),
            bound.drawn(),
        ),
        title_kind: slots.title_kind(&ItemId::root(), true)?,
        shift: TitleShift::default(),
        header_path: HeaderPath::Root,
        nested: false,
    };
    let words = Words {
        title: title_text(body),
        text: prose::board_text(body),
        total,
        trusted_raw: prose::trusts_raw_html(body),
    };
    let header = Header::of(
        &words,
        &frame,
        book,
        controls,
        content_width,
        root_canvas.as_deref(),
        HeaderProse {
            plan: laid.prose.get(&ItemId::root()),
            pictures,
            scope: &mut composer.scope.borrow_mut(),
            heading_ids: &mut composer.heading_ids.borrow_mut(),
        },
    )?;
    if let Some(ink) = slots.styles.board_inks.get(&ItemId::root()) {
        composer
            .warnings
            .borrow_mut()
            .extend(contrast::check_ink_contrast(ink, root_canvas.as_deref())?);
    }
    // The root's title is resolved once more by the title_inline check, and its band resolves it five times in
    // place of a stacked title's three passes (`should_use_title_inline_band`).
    let checked = total.variables.position == board_model::style::variables::VariablesPosition::Inline && words.title.is_some() && !controls.list.is_empty();
    let failed: std::collections::BTreeSet<ItemId> = bound.drawn().charts(board).into_iter().filter(|(at, _)| bound.charts().get(at).is_some_and(|chart| chart.family.is_err())).map(|(at, _)| at).collect();
    crate::charges::painting(board, bound.drawn(), &failed, crate::charges::TitlePasses { checked, banded: header.inline }, run)?;
    composer.header_spacing(
        &frame,
        content_width,
        &header,
        (0.0, 0.0),
        &gap_settings(laid.root.kind, laid.root.gap, laid.root.pitch, false),
    );
    composer.note_edited_text(&words, &frame.header_path, content_width, &ItemId::root());
    composer.warnings.borrow_mut().extend(header.warnings.iter().cloned());
    if let Some(text) = words.text.filter(|text| !text.is_empty()) {
        composer
            .warnings
            .borrow_mut()
            .extend(contrast::check_markdown_contrast(
                text,
                total,
                root_canvas.as_deref(),
                Some("text"),
            )?);
    }
    composer
        .origin
        .set((page_padding, page_padding + header.band()));
    let (items, layout_height) = composer.layout(&laid.root, content_width, false)?;
    composer.origin.set((0.0, 0.0));
    let actual_height = header.non_layout_height + header.gap_before_layout + layout_height;
    let mut layout = header.nodes;
    // The layout's own rectangle, under its items.
    let mut below = Vec::new();
    if has_items {
        let layout_bg = Node::new(
            Role::Chrome,
            Attrs::new().set("fill", background).set_if(
                run.env.page_runtime,
                "data-dbt-flow-bg",
                "",
            ),
            Shape::Rect {
                x: 0.0,
                y: 0.0,
                w: content_width,
                h: layout_height,
                rx: 4.0,
            },
        );
        below = translated(
            [vec![layout_bg], items].concat(),
            px(page_padding),
            px(page_padding + header.non_layout_height + header.gap_before_layout),
        );
    }
    layout.extend(below_variables(below, header.folds));
    layout.extend(header.overlay);
    let total_width = laid.width.max(content_width + 2.0 * page_padding);
    let stamp = bands::stamp_text(&slots.styles.context, total, run.env.data_as_of.unwrap_or(run.env.rendered_at))?;
    let footer_height = bands::footer_height(total, book, total_width, &stamp)?;
    let total_height = laid.height.max(actual_height + 2.0 * page_padding) + footer_height;
    let chrome = facts.chrome();
    if chrome.spacing {
        let setting = "style.frame.margin";
        let (above, below) = (page_padding, total_height - footer_height - page_padding);
        let sides = [
            (0.0, 0.0, total_width, page_padding),
            (0.0, below, total_width, page_padding),
            (0.0, above, page_padding, below - above),
            (total_width - page_padding, above, page_padding, below - above),
        ];
        for rect in sides {
            composer.space(Space::Margin, setting, page_padding, rect);
        }
    }
    let mut children = vec![frame::defs(facts.stylesheet(), chrome.grid)];
    let page_fill = if chrome.grid {
        Some(format!("url(#{})", frame::GRID_PATTERN))
    } else {
        match &chrome.background {
            Background::Own => (background != "transparent").then(|| background.to_string()),
            Background::Transparent => None,
            Background::Override(fill) => Some(fill.clone()),
        }
    };
    if let Some(fill) = page_fill {
        children.push(Node::new(
            Role::Chrome,
            Attrs::new()
                .set("fill", fill)
                .set_if(run.env.page_runtime, "data-dbt-flow-bg", ""),
            Shape::Rect {
                x: 0.0,
                y: 0.0,
                w: total_width,
                h: total_height,
                rx: 0.0,
            },
        ));
    }
    children.extend(layout);
    if chrome.margins {
        // Print-media alignment guides: the page padding and 16 pixels in, on each side.
        const MARGIN_INSET: f64 = 16.0;
        let (left, right) = (page_padding, total_width - page_padding);
        for x in [left, left + MARGIN_INSET, right, right - MARGIN_INSET] {
            children.push(Node::line(
                Role::Chrome,
                (x, 0.0),
                (x, total_height),
                Attrs::new()
                    .set("stroke", "rgba(219, 112, 147, 0.45)")
                    .set("stroke-width", "1"),
            ));
        }
    }
    // `{layout}\n\n{timestamp}\n{footer}\n`: the row closes the root.
    let row = bands::draw(
        total,
        book,
        Page {
            width: total_width,
            height: total_height,
        },
        &stamp,
    )?;
    let newline = || Node::chars(Chars::new("\n", Escape::Attr));
    children.push(Node::chars(Chars::new("\n\n", Escape::Attr)));
    // On a live page the footer, and a timestamp that is not at the top, ride the bottom edge down.
    let live = run.env.page_runtime;
    let follow = |nodes: Vec<Node>| {
        Node::group(
            Role::Chrome,
            Attrs::new().set("data-dbt-flow-follow", ""),
            nodes,
        )
    };
    if !live {
        children.extend(row.timestamp);
        children.push(newline());
        children.extend(row.footer);
    } else if row.timestamp.is_some() && total.timestamp.position == TimestampPosition::Top {
        children.extend(row.timestamp);
        children.push(newline());
        children.push(follow(row.footer));
    } else {
        let tail = [
            row.timestamp.into_iter().collect(),
            vec![newline()],
            row.footer,
        ]
        .concat();
        children.push(follow(tail));
    }
    children.push(newline());
    if chrome.spacing {
        let boxes = composer.spacing.take();
        children.push(spacing::draw(&boxes, (total_width, total_height), total.font.family.as_str(), book)?);
        children.push(newline());
    }
    let page_title = title_text(body).unwrap_or("dbt Charts");
    let cut_notice = if composer.slots.any_cut() {
        Some(display_text::language::tr("board.cut_notice", None, &[]).map_err(diag::err_internal)?)
    } else {
        None
    };
    let attrs = frame::root_attrs(
        style,
        total.font.family.as_str(),
        page_title,
        &run.env.rendered_at,
        run.env.page_runtime,
        cut_notice.as_deref(),
    )?;
    let svg = Node::new(
        Role::Chrome,
        attrs,
        Shape::Svg {
            extent: Extent {
                width: total_width,
                height: total_height,
            },
            children,
        },
    );
    let plot_heights = composer
        .plot_heights
        .into_inner()
        .into_iter()
        .map(|(id, (_, facts))| (id, facts))
        .collect();
    Ok((
        vec![svg],
        contrast::without_repeated_inks(composer.warnings.into_inner()),
        composer.pie_heights.into_inner(),
        plot_heights,
    ))
}

impl<'a, F: EngineFacts> Composer<'a, F> {
    /// `render_rows_layout`, `render_cols_layout` and `render_grid_layout`: the items placed, and the
    /// height they actually drew.
    fn layout(
        &self,
        board: &LaidBoard,
        width: f64,
        nested: bool,
    ) -> Result<(Vec<Node>, f64), Diagnostic> {
        if let Kind::Tabs {
            pane_offset,
            pane_top,
            rail,
        } = board.kind
        {
            return self.tabs(board, (pane_offset, pane_top), rail);
        }
        let mut nodes = Vec::new();
        let (mut y, mut drawn) = (0.0, 0.0_f64);
        let base = self.origin.get();
        // Each drawn item's `(x, y, width, height)` in this layout, for the gaps between them.
        let mut cells: Vec<(f64, f64, f64, f64)> = Vec::new();
        for item in &board.items {
            let (x_at, y_at) = match item {
                LaidItem::Chart(p) => (p.x, p.y),
                LaidItem::Board(b) => (b.x, b.y),
            };
            let at = match board.kind {
                Kind::Rows => (0.0, y),
                Kind::Cols => (x_at, 0.0),
                Kind::Grid { .. } | Kind::Tabs { .. } => (x_at, y_at),
            };
            self.origin.set((base.0 + px(at.0), base.1 + px(at.1)));
            let (x_box, y_box, content, height) = match item {
                LaidItem::Chart(p) => {
                    let (content, height) = self.chart(p)?;
                    cells.push((at.0, at.1, p.width, height));
                    (p.x, p.y, content, height)
                }
                LaidItem::Board(b) => {
                    let (content, height) = self.board_item(board, b)?;
                    cells.push((at.0, at.1, b.width, height));
                    (b.x, b.y, content, height)
                }
            };
            match board.kind {
                // The next item stacks by what this one drew (`render_rows_layout`), whatever its cell was.
                Kind::Rows => {
                    nodes.extend(translated_flowing(
                        content,
                        0.0,
                        px(y),
                        self.flow(px(y), height),
                    ));
                    drawn = y + height;
                    y += height + board.pitch;
                }
                // The row is the tallest drawn cell.
                Kind::Cols => {
                    nodes.extend(translated_flowing(
                        content,
                        px(x_box),
                        0.0,
                        self.flow(0.0, height),
                    ));
                    drawn = drawn.max(height);
                }
                Kind::Grid { .. } => {
                    nodes.extend(translated_flowing(
                        content,
                        px(x_box),
                        px(y_box),
                        self.flow(px(y_box), height),
                    ));
                    drawn = drawn.max(y_box + height);
                }
                Kind::Tabs { .. } => {
                    return Err(diag::err_internal(
                        "a tabs layout composes through `tabs`".to_string(),
                    ))
                }
            }
        }
        self.origin.set(base);
        self.item_gaps(board, &cells, width, drawn, nested);
        Ok((nodes, drawn))
    }

    /// Records a box for `rect`, local to the board being drawn, when the overlay is on. A box with no area draws nothing.
    fn space(&self, kind: Space, setting: &str, px: f64, (x, y, w, h): (f64, f64, f64, f64)) {
        if !self.facts.chrome().spacing || w <= 0.0 || h <= 0.0 {
            return;
        }
        let (origin_x, origin_y) = self.origin.get();
        self.spacing.borrow_mut().push(SpaceBox {
            kind,
            setting: setting.to_string(),
            px,
            rect: (origin_x + x, origin_y + y, w, h),
        });
    }

    /// Records the boxes the chart layout just applied, laid out `(dx, dy)` into the card being drawn.
    fn chart_spacing(&self, (dx, dy): (f64, f64)) {
        for SpaceBox { kind, setting, px, rect: (x, y, w, h) } in layout::spacing::take() {
            self.space(kind, &setting, px, (x + dx, y + dy, w, h));
        }
    }

    /// The gap before each item but the first: one box per setting that pitches the items, ending where the item starts.
    fn item_gaps(
        &self,
        board: &LaidBoard,
        cells: &[(f64, f64, f64, f64)],
        width: f64,
        row_height: f64,
        nested: bool,
    ) {
        let settings = gap_settings(board.kind, board.gap, board.pitch, nested);
        // A grid item may span columns, so its row and column come from where it landed, not its index.
        let (top, start) = cells.iter().fold((f64::INFINITY, f64::INFINITY), |(t, s), c| (t.min(c.1), s.min(c.0)));
        for (i, &(x, y, w, h)) in cells.iter().enumerate() {
            let (down, right) = match board.kind {
                Kind::Rows => (i > 0, false),
                Kind::Cols => (false, i > 0),
                Kind::Grid { .. } => (y > top + 0.5, x > start + 0.5),
                Kind::Tabs { .. } => (false, false),
            };
            // A rows gap spans the layout and a cols gap its tallest cell; a grid gap runs along the cell it precedes.
            let (across_x, across_w) = if matches!(board.kind, Kind::Rows) { (0.0, width) } else { (x, w) };
            let (across_y, across_h) = if matches!(board.kind, Kind::Cols) { (0.0, row_height) } else { (y, h) };
            let (mut above, mut left) = (y - board.pitch, x - board.pitch);
            for (setting, size) in &settings {
                if down {
                    self.space(Space::Gap, setting, *size, (across_x, above, across_w, *size));
                    above += size;
                }
                if right {
                    self.space(Space::Gap, setting, *size, (left, across_y, *size, across_h));
                    left += size;
                }
            }
        }
    }

    /// The card padding around a header's content and the gap between it and the layout, at `offset` from the current origin.
    fn header_spacing(
        &self,
        frame: &HeaderFrame,
        content_width: f64,
        header: &Header,
        offset: (f64, f64),
        gaps: &[(&str, f64)],
    ) {
        let (x, y) = (offset.0 + frame.origin.0, offset.1 + frame.origin.1);
        let (pad, setting) = (header.pad, "style.frame.card_padding");
        let sides = header.non_layout_height - pad;
        let edge = x + content_width - pad;
        for rect in [
            (x, y, content_width, pad),
            (x, y + pad, pad, sides),
            (edge, y + pad, pad, sides),
        ] {
            self.space(Space::Padding, setting, pad, rect);
        }
        if header.gap_before_layout > 0.0 {
            let mut at = y + header.non_layout_height;
            for (setting, size) in gaps {
                self.space(Space::Gap, setting, *size, (x, at, content_width, *size));
                at += size;
            }
        }
    }

    /// The top and height a live page reflows an item by; none for a picture.
    fn flow(&self, y: f64, height: f64) -> Option<(f64, f64)> {
        self.run.env.page_runtime.then_some((y, height))
    }

    /// A chart placed more than once reports the warnings of its narrowest placement, a later placement at the same width replacing an
    /// earlier one's: `warnings` is what this placement raised, the ones already in the composer from index `from` and the `sunk` ones layout
    /// raised on the way. A donut's total wider than its hole and a column block's share of its card are one record per chart that the last
    /// placement raising it writes: the hole depends on the slot's height as well as its width, and the column block is measured once.
    fn claim_placement(&self, id: &str, width: f64, from: usize, sunk: Vec<Diagnostic>) {
        let mut placement = self.warnings.borrow_mut().split_off(from);
        for warning in sunk {
            if !placement.contains(&warning) {
                placement.push(warning);
            }
        }
        if self.slots.placements_of(id) <= 1 {
            self.warnings.borrow_mut().extend(placement);
            return;
        }
        let is_chart = |warning: &Diagnostic| warning.params.get("chart_id").and_then(serde_json::Value::as_str) == Some(id);
        let is_kept = |warning: &Diagnostic| warning.code == diagnostic::codes::WARN_PIE_TOTAL_EXCEEDS_INNER_RADIUS.id || warning.code == diagnostic::codes::WARN_PLOT_WIDTH_BELOW_MINIMUM.id;
        let (kept, others): (Vec<_>, Vec<_>) = placement.into_iter().partition(is_kept);
        let mut held = self.warnings.borrow_mut();
        for warning in kept {
            held.retain(|earlier| !(is_chart(earlier) && earlier.code == warning.code));
            held.push(warning);
        }
        let (own, unrelated): (Vec<_>, Vec<_>) = others.into_iter().partition(is_chart);
        for warning in unrelated {
            if !held.contains(&warning) {
                held.push(warning);
            }
        }
        let mut claims = self.claims.borrow_mut();
        if !claims.get(id).is_some_and(|narrowest| width > *narrowest) {
            claims.insert(id.to_string(), width);
            held.retain(|earlier| !is_chart(earlier) || is_kept(earlier));
            held.extend(own);
        }
    }

    /// A chart's card in its wrapper, in the card's chrome. A failed
    /// chart's is the error card on the error path (no padding inset);
    /// a KPI's is its card inset by the card padding and its own.
    fn chart(&self, placed: &Placed) -> Result<(Vec<Node>, f64), Diagnostic> {
        let context = &self.slots.styles.context;
        let id = placed.chart.as_str();
        let before = self.warnings.borrow().len();
        let slot = self.slots.get(&placed.item)?;
        let placement = {
            let mut placements = self.placements.borrow_mut();
            let drawn = placements.entry(id.to_string()).or_default();
            *drawn += 1;
            *drawn - 1
        };
        if let Some((ink, canvas)) = &slot.ink_check {
            self.warnings
                .borrow_mut()
                .extend(contrast::check_ink_contrast(ink, Some(canvas))?);
        }
        let style = self.facts.style(slot.body)?;
        let drawn = self.bound.charts().get(&placed.item);
        let body = drawn.map(|c| &c.family);
        // A plot that binds as a tiny card draws it raises the error on a card above the tiny tier.
        let wide_failure;
        let body = match body {
            Some(Ok(Family::Cartesian(bound::Cartesian::Plane(plane))))
                if layout::plot::legend::wide_error(plane, placed.width).is_some() =>
            {
                let diagnostic = layout::plot::legend::wide_error(plane, placed.width)
                    .cloned()
                    .ok_or_else(|| diag::err_internal("a wide error is read twice"))?;
                self.warnings.borrow_mut().push(diagnostic.clone());
                wide_failure = Err(bound::Failure {
                    chart: placed.chart.clone(),
                    diagnostic,
 table: None,
                });
                Some(&wide_failure)
            }
            other => other,
        };
        // A cut chart's marker follows the bound chart, as its natural height did, so a wide error card keeps it too. A
        // family with a chart title draws it in its header; any other card takes its band off the top of its slot.
        let marker = match drawn.map(|chart| &chart.family) {
            Some(Ok(_)) => crate::slot::cut_marker(self.facts, slot, placed.width, self.book)?,
            _ => None,
        };
        let atop = marker.as_ref().filter(|_| {
            !matches!(
                body,
                Some(Ok(Family::Cartesian(_)
                    | Family::Heatmap(_)
                    | Family::Pie(_)
                    | Family::Geoshape(_)
                    | Family::PointMap(_)
                    | Family::Kpi(_)))
            )
        });
        let below = Placed {
            height: placed.height - atop.map_or(0.0, |marker| marker.height),
            ..placed.clone()
        };
        let placed = &below;
        // A live table placed on a board opens rows in place, and its card grows with them.
        let grows = self.run.env.page_runtime && matches!(body, Some(Ok(Family::Table(_))));
        // A family's own plan or draw that refuses is this chart's refusal; the error card's is the board's.
        let card = || -> Result<(&str, String, f64, Vec<Node>), Diagnostic> {
            Ok(match body {
                Some(Err(failure)) => {
                    // The legend's width fallback is decided at resolve, so a chart that fails at render still reports it.
                    if let Some((authored, asked_endpoints)) = self.bound.held_legend(&placed.item)
                    {
                        self.warnings
                            .borrow_mut()
                            .extend(layout::plot::legend::width_fallback_of(
                                authored,
                                *asked_endpoints,
                                placed.width,
                                id,
                            ));
                    }
                    let card = crate::slot::error_card(
                        self.facts,
                        slot,
                        failure,
                        placed.width,
                        placed.shift,
                        self.slots.root_style()?,
                        self.book,
                    )?;
                    let (extent, children) = card_svg(
                        laid(
                            &card,
                            CardBox {
                                width: placed.width,
                                height: Some(placed.height),
                            },
                            None,
                            self.book,
                        )?
                        .nodes,
                    )?;
                    let children = unpadded(placed.width, extent.height, children);
                    (
                        "dbt-chart dbt-chart-callout",
                        id.to_string(),
                        extent.height,
                        children,
                    )
                }
                Some(Ok(Family::Kpi(kpi))) => {
                    let chart_style = &slot.placed.charts.kpi;
                    let card_padding = leaf(style.frame.card_padding, "style.frame.card_padding")?;
                    let pad = crate::slot::additive_padding(card_padding, &chart_style.padding);
                    // A KPI draws at its own height wherever its cell stands: the host gives it no height, so a taller slot,
                    // a `cols` row beside a taller chart or table included, leaves room below the card (#14879).
                    let inner_width = (placed.width - pad.0 - pad.1).max(0.0);
                    let (extent, content, warnings) = kpi_card(
                        slot.placed,
                        kpi,
                        id,
                        (slot.row_labeled, marker.as_ref()),
                        pad,
                        CardBox {
                            width: inner_width,
                            height: None,
                        },
                        self.book,
                    )?;
                    self.warnings.borrow_mut().extend(warnings);
                    let children = padded(extent, content, pad, false);
                    // The wrapper names the chart by its authored label, not the one the slot's case transform drew.
                    let authored = kpi.title.clone();
                    let title = authored.unwrap_or_else(|| id.to_string());
                    (
                        "dbt-chart",
                        title,
                        extent.height + px(pad.2) + px(pad.3),
                        children,
                    )
                }
                Some(Ok(Family::Table(bound_table))) => {
                    let chart_style = &slot.placed.charts.table;
                    let faces = TableFaces::of(
                        chart_style,
                        slot.placed,
                        slot.title,
                        slot.subtitle,
                        slot.tier()?,
                        &bound_table.pins,
                    )?;
                    let card_padding = leaf(style.frame.card_padding, "style.frame.card_padding")?;
                    let pad = crate::slot::additive_padding(card_padding, &chart_style.padding);
                    let card = TableCard {
                        context,
                        table: bound_table,
                        style: chart_style,
                        faces: &faces,
                        cell: Some(TableCell {
                            id,
                            placement,
                            padding: pad,
                        }),
                    };
                    let inner = Constraints {
                        band: Some(placed.shift),
                        ..Constraints::natural((placed.width - pad.0 - pad.1).max(0.0))
                    };
                    // A cell shorter than the table can draw is a request: the table draws at its own least height.
                    let least = card.layout(&inner, self.book)?.min_height;
                    let planned = card.layout(
                        &Constraints {
                            height: Height::Fill(
                                (placed.height - px(pad.2) - px(pad.3)).max(least),
                            ),
                            ..inner
                        },
                        self.book,
                    )?;
                    self.warnings.borrow_mut().extend(planned.diagnostics);
                    let (extent, content) = card_svg(planned.nodes)?;
                    let children = padded(extent, content, pad, grows);
                    (
                        "dbt-chart",
                        slot.title.map_or_else(|| id.to_string(), str::to_string),
                        extent.height + px(pad.2) + px(pad.3),
                        children,
                    )
                }
                Some(Ok(Family::Pie(bound_pie))) => {
                    let first = self
                        .first_pies
                        .borrow_mut()
                        .entry((id.to_string(), placed.width.to_bits()))
                        .or_insert_with(|| placed.item.clone())
                        .clone();
                    let first_slot = self.slots.get(&first)?;
                    let heights =
                        crate::slot::Heights::of_patch(self.facts.style(first_slot.body)?)?;
                    let sized = crate::slot::ChartSite {
                        placement,
                        ..first_slot.site()?
                    };
                    let (height, svg, inner, warnings) = pie_card(
                        &crate::slot::ChartSite {
                            placement,
                            cut: marker.as_ref(),
                            ..slot.site()?
                        },
                        &sized,
                        &heights,
                        bound_pie,
                        PieCell {
                            cell: CardBox {
                                width: placed.width,
                                height: Some(placed.height),
                            },
                            stretched: placed.stretch > STRETCH_NOISE,
                            shift: placed.shift,
                            align: placed.align.clone(),
                        },
                        self.book,
                    )?;
                    self.warnings.borrow_mut().extend(warnings);
                    self.pie_heights
                        .borrow_mut()
                        .insert(placed.item.clone(), height);
                    let selection = |class: &str, rect: (f64, f64, f64, f64)| {
                        Node::rect(
                            Role::Chrome,
                            rect,
                            Attrs::new().set("class", class).set("fill", "transparent"),
                        )
                    };
                    let children = vec![
                        selection("dbt-box-outer", (0.0, 0.0, px(placed.width), px(height))),
                        selection("dbt-box-inner", inner),
                        svg,
                    ];
                    (
                        "dbt-chart",
                        bound_pie.title.clone().unwrap_or_else(|| id.to_string()),
                        height,
                        children,
                    )
                }
                Some(Ok(Family::Geoshape(geo))) => {
                    let (height, svg, inner, warnings) = geoshape_card(
                        &crate::slot::ChartSite {
                            placement,
                            cut: marker.as_ref(),
                            ..slot.site()?
                        },
                        &crate::slot::Heights::of_patch(style)?,
                        geo,
                        CardBox {
                            width: placed.width,
                            height: Some(placed.height),
                        },
                        placed.shift,
                        self.book,
                    )?;
                    self.warnings.borrow_mut().extend(warnings);
                    let selection = |class: &str, rect: (f64, f64, f64, f64)| {
                        Node::rect(
                            Role::Chrome,
                            rect,
                            Attrs::new().set("class", class).set("fill", "transparent"),
                        )
                    };
                    let children = vec![
                        selection("dbt-box-outer", (0.0, 0.0, px(placed.width), px(height))),
                        selection("dbt-box-inner", inner),
                        svg,
                    ];
                    (
                        "dbt-chart",
                        geo.title.clone().unwrap_or_else(|| id.to_string()),
                        height,
                        children,
                    )
                }
                Some(Ok(Family::PointMap(map))) => {
                    let (height, svg, inner, warnings) = point_map_card(
                        &crate::slot::ChartSite {
                            placement,
                            cut: marker.as_ref(),
                            ..slot.site()?
                        },
                        &crate::slot::Heights::of_patch(style)?,
                        map,
                        CardBox {
                            width: placed.width,
                            height: Some(placed.height),
                        },
                        placed.shift,
                        self.book,
                    )?;
                    self.warnings.borrow_mut().extend(warnings);
                    let selection = |class: &str, rect: (f64, f64, f64, f64)| {
                        Node::rect(
                            Role::Chrome,
                            rect,
                            Attrs::new().set("class", class).set("fill", "transparent"),
                        )
                    };
                    let children = vec![
                        selection("dbt-box-outer", (0.0, 0.0, px(placed.width), px(height))),
                        selection("dbt-box-inner", inner),
                        svg,
                    ];
                    (
                        "dbt-chart",
                        map.title.clone().unwrap_or_else(|| id.to_string()),
                        height,
                        children,
                    )
                }
                Some(Ok(Family::SparkBar(bound_spark))) => {
                    let chart_style = &slot.placed.charts.spark_bar;
                    let card_padding = leaf(style.frame.card_padding, "style.frame.card_padding")?;
                    let pad = crate::slot::additive_padding(card_padding, &chart_style.padding);
                    let inner = (
                        (placed.width - pad.0 - pad.1).max(0.0),
                        Some((placed.height - px(pad.2) - px(pad.3)).max(0.0)),
                    );
                    let heading = spark_bar::Heading::of(
                        bound_spark.title.as_deref(),
                        bound_spark.subtitle.as_deref(),
                        slot.placed,
                        slot.tier()?,
                    )?;
                    let (extent, content, warnings) = spark_bar_card(
                        slot.placed,
                        bound_spark,
                        &heading,
                        id,
                        CardBox {
                            width: inner.0,
                            height: inner.1,
                        },
                        placed.shift,
                        self.book,
                    )?;
                    self.warnings.borrow_mut().extend(warnings);
                    self.chart_spacing((pad.0, pad.2));
                    // The selection boxes are the slot's (`padded_authoring_content`), though a card floored at
                    // `min_width` draws wider than the slot leaves it.
                    let boxed = Extent {
                        width: inner.0,
                        height: extent.height,
                    };
                    (
                        "dbt-chart",
                        bound_spark.title.clone().unwrap_or_else(|| id.to_string()),
                        extent.height + px(pad.2) + px(pad.3),
                        padded(boxed, content, pad, false),
                    )
                }
                Some(Ok(Family::Callout(callout))) => {
                    // The shadow is the bordered box's, drawn here: the shared `card_chrome` call below skips callouts.
                    let card_padding = leaf(style.frame.card_padding, "style.frame.card_padding")?;
                    let pad = (card_padding, card_padding, card_padding, card_padding);
                    let inner = (placed.width - pad.0 - pad.1).max(0.0);
                    let (extent, content, warnings) = callout_card(
                        slot.placed,
                        slot.body,
                        CalloutSource {
                            callout,
                            id,
                            images: &self.run.images,
                            scope: Some(&self.scope),
                        },
                        inner,
                        self.book,
                    )?;
                    self.warnings.borrow_mut().extend(warnings);
                    let content = self.card_chrome(slot, body, None, content, (extent.width, extent.height), None)?;
                    let title = callout.title.clone().unwrap_or_else(|| id.to_string());
                    (
                        "dbt-chart dbt-chart-callout",
                        title,
                        extent.height + px(pad.2) + px(pad.3),
                        padded(Extent { width: inner, height: extent.height }, content, pad, false),
                    )
                }
                Some(Ok(Family::Custom(custom))) => {
                    let heights = crate::slot::Heights::of_patch(style)?;
                    let inputs = crate::custom_card::Inputs::of(context,
                        slot.placed,
                        bind::derived::scoped_ink(
                            slot.placed,
                            self.slots.styles.scope_at(&placed.item)?,
                        ),
                        id,
                        placement,
                        slot.tier()?,
                        heights.card_padding,
                    )?;
                    let variables = crate::custom_card::context_variables(self.run)?;
                    let run = inputs.run(
                        &variables,
                        self.run.env.link_context.as_ref(),
                        self.run.env.template_left(),
                    );
                    let card = custom::family::CustomCard {
                        custom,
                        title: slot.title,
                        subtitle: slot.subtitle,
                        style: &inputs.style,
                        run: &run,
                        natural_height: placed.height - placed.shift.body_dy,
                    };
                    // The template draws once, at the cell's height: the card has no natural pass to decide.
                    let height = placed.height.max(card.min_height(
                        placed.width,
                        placed.shift,
                        self.book,
                    )?);
                    let planned = card
                        .draw(
                            &Constraints {
                                height: Height::Fill(height),
                                band: Some(placed.shift),
                                ..Constraints::natural(placed.width)
                            },
                            self.book,
                        )
                        .map_err(|error| crate::custom_card::failed(&placed.item, *error))?;
                    let used = print::print(&planned.nodes).len() as u64;
                    if !self.run.env.charge(used as usize) {
                        // `draw_down_template_output`: the framed SVG crossed the ceiling, which is that chart's `ERR-CUSTOM-RENDER`.
                        let env = &self.run.env;
                        let emitted = env
                            .template_spent
                            .load(std::sync::atomic::Ordering::Relaxed);
                        let reason = format!("template output exceeded {} bytes (emitted {emitted} bytes before stopping)", env.template_output_bytes);
                        return Err(crate::slot::scoped(
                            &placed.item,
                            diag::err_custom_render(id, reason),
                        ));
                    }
                    self.warnings.borrow_mut().extend(planned.diagnostics);
                    let (extent, content) = card_svg(planned.nodes)?;
                    let card_padding = leaf(style.frame.card_padding, "style.frame.card_padding")?;
                    (
                        "dbt-chart",
                        slot.title.map_or_else(|| id.to_string(), str::to_string),
                        extent.height,
                        [
                            selection_boxes(
                                (placed.width, extent.height),
                                &slot.placed.charts.padding,
                                card_padding,
                            ),
                            content,
                        ]
                        .concat(),
                    )
                }
                Some(Ok(Family::Cartesian(cartesian))) => {
                    let drawn = drawn
                        .ok_or_else(|| diag::err_internal(format!("chart {id} is not bound")))?;
                    let frame = drawn
                        .frame
                        .as_ref()
                        .ok_or_else(|| diag::err_internal("a plot carries its frame"))?;
                    // A chart over no rows draws no plot, whose layout would have reported the legend's width fallback.
                    if let (bound::Cartesian::NoData { .. }, Some((authored, asked_endpoints))) =
                        (cartesian, self.bound.held_legend(&placed.item))
                    {
                        self.warnings
                            .borrow_mut()
                            .extend(layout::plot::legend::width_fallback_of(
                                authored,
                                *asked_endpoints,
                                placed.width,
                                id,
                            ));
                    }
                    let card_padding = leaf(style.frame.card_padding, "style.frame.card_padding")?;
                    let cell = Size {
                        width: placed.width,
                        height: placed.height,
                    };
                    let (drawn_height, nodes, warnings) = plot::draw_plot(
                        drawn,
                        (id, placement),
                        cell,
                        placed.shift,
                        self.book,
                        &self.slots.draws,
                        slot.placed,
                        card_padding,
                        (placed.in_cols, placed.room),
                        slot.tier()?,
                        marker.as_ref(),
                        placed.align.clone(),
                    )?;
                    self.warnings.borrow_mut().extend(warnings);
                    self.chart_spacing((0.0, 0.0));
                    if let Some(facts) = crate::plot::plot_height(
                        drawn,
                        (id, placement),
                        placed.width,
                        placed.shift,
                        self.book,
                        (slot.placed, slot.tier()?, card_padding),
                    )? {
                        let mut heights = self.plot_heights.borrow_mut();
                        if !heights
                            .get(id)
                            .is_some_and(|(narrowest, _)| placed.width > *narrowest)
                        {
                            heights.insert(id.to_string(), (placed.width, facts));
                        }
                    }
                    (
                        "dbt-chart",
                        drawn.title.clone().unwrap_or_else(|| id.to_string()),
                        drawn_height,
                        [
                            selection_boxes(
                                (placed.width, drawn_height),
                                &frame.padding,
                                card_padding,
                            ),
                            marks_root(nodes),
                        ]
                        .concat(),
                    )
                }
                Some(Ok(Family::Heatmap(heat))) => {
                    let drawn = drawn
                        .ok_or_else(|| diag::err_internal(format!("chart {id} is not bound")))?;
                    let frame = drawn
                        .frame
                        .as_ref()
                        .ok_or_else(|| diag::err_internal("a heatmap carries its frame"))?;
                    let card_padding = leaf(style.frame.card_padding, "style.frame.card_padding")?;
                    let laying = laid(
                        &crate::slot::heatmap_card(slot, heat, card_padding, placement, marker.as_ref())?,
                        CardBox {
                            width: placed.width,
                            height: Some(placed.height),
                        },
                        Some(placed.shift),
                        self.book,
                    )?;
                    let height = laying.extent()?.height;
                    self.chart_spacing((0.0, 0.0));
                    self.warnings.borrow_mut().extend(laying.diagnostics);
                    (
                        "dbt-chart",
                        drawn.title.clone().unwrap_or_else(|| id.to_string()),
                        height,
                        [
                            selection_boxes((placed.width, height), &frame.padding, card_padding),
                            marks_root(laying.nodes),
                        ]
                        .concat(),
                    )
                }
                _ => {
                    return Err(diag::err_internal(format!(
                        "chart {id} is not drawn by the engine"
                    )))
                }
            })
        };
        let (carded, sunk) = diagnostic::collect(card);
        let (class, title, extent_height, children) = carded.map_err(|refusal| {
            if matches!(body, Some(Err(_))) {
                refusal
            } else {
                crate::slot::scoped(&placed.item, refusal)
            }
        })?;
        self.claim_placement(id, placed.width, before, sunk);
        let (extent_height, children) = match atop {
            Some(marker) => (
                extent_height + marker.height,
                atop_marker(children, marker, leaf(style.frame.card_padding, "style.frame.card_padding")?)?,
            ),
            None => (extent_height, children),
        };
        let family = match slot.chart {
            ModelChart::Kpi(_) => "kpi",
            ModelChart::Table(_) => "table",
            ModelChart::Callout(_) => "callout",
            ModelChart::SparkBar(_) => "spark_bar",
            ModelChart::Pie(_) => "pie",
            ModelChart::Donut(_) => "pie",
            ModelChart::Scatter(_) => "scatter",
            ModelChart::Line(_) => "line",
            ModelChart::Bar(_) | ModelChart::Funnel(_) => "bar",
            ModelChart::Histogram(_) => "histogram",
            ModelChart::Area(_) => "area",
            ModelChart::Heatmap(_) => "heatmap",
            ModelChart::Geoshape(_) => "geoshape",
            // A drawn `map` is the resolved `geoshape`, as a drawn bubble map is the resolved `point_map`; its error card names the authored type.
            ModelChart::Map(_) if matches!(body, Some(Ok(_))) => "geoshape",
            ModelChart::Map(_) => "map",
            ModelChart::PointMap(_) => "point_map",
            // A drawn bubble map is the resolved `point_map`; its error card names the authored type.
            ModelChart::BubbleMap(_) if matches!(body, Some(Ok(_))) => "point_map",
            ModelChart::BubbleMap(_) => "bubble_map",
            ModelChart::Custom(_) => "custom",
        };
        // Where the chart was authored: the `charts:` of the nested board that declares it, else the root's.
        // A chart an imported file declares has no coordinates in this one.
        // The chart's `Chart.id`, which for an inline chart is not its position.
        let public_id = self
            .slots
            .styles
            .public_ids
            .get(&placed.chart)
            .map(String::as_str)
            .ok_or_else(|| diag::err_internal(format!("no public id for chart {id}")))?;
        let chart_path = match &slot.authored_in {
            // A chart a `charts:` ref brought in is declared in another file: it is no handle here.
            _ if self.slots.styles.imported_charts.contains(id) => None,
            Some(board) if self.slots.styles.pathless(board) => None,
            Some(board) => Some(format!(
                "{}.charts.{id}",
                match &self.slots.styles.focused_board_path {
                    Some(path) => path.clone(),
                    None => self.authored_path(board)?,
                }
            )),
            // An inline chart has no key under `charts:`: it is stamped with its item's path.
            None if id.to_string().starts_with('@') => (!self.slots.styles.pathless(&placed.item))
                .then(|| self.authored_path(&placed.item))
                .transpose()?,
            None => Some(format!("charts.{id}")),
        };
        let attrs = Attrs::new()
            .set("class", class)
            .set("id", format!("chart-{public_id}"))
            .set("data-chart-id", public_id)
            .set("data-chart-type", family)
            .set("data-chart-title", title.as_str())
            .set("data-chart-width", float_repr(placed.width))
            .set("data-chart-height", float_repr(extent_height))
            .set("role", "group")
            .set_if(grows, "data-dbt-flow-box", "")
            .set(
                "aria-roledescription",
                display_text::language::tr("aria.chart", None, &[])?,
            )
            .set("aria-label", title.as_str());
        let attrs = match chart_path {
            Some(path) => attrs
                .set("data-authored-path", path)
                .set("data-authored-kind", "chart"),
            None => attrs,
        };
        // `data-chart-notes`: the authored notes, for the runtime's info button and AI search, never painted; an empty note writes none.
        let attrs = match slot
            .chart
            .base()
            .and_then(|base| base.notes.as_ref())
            .map(|notes| notes.as_str())
            .filter(|notes| !notes.is_empty())
        {
            Some(notes) => attrs.set("data-chart-notes", notes),
            None => attrs,
        };
        let attrs = self
            .slots
            .styles
            .chart_variables
            .get(&placed.chart)
            .into_iter()
            .flatten()
            .fold(attrs, |attrs, name| {
                attrs.set(format!("data-var-{name}"), "true")
            });
        let attrs = match body {
            Some(Ok(Family::Pie(pie))) if pie.magnitude_colored => {
                attrs.set("data-dbt-magnitude-colored", "true")
            }
            Some(Ok(Family::Cartesian(bind::bound::Cartesian::Plane(plane))))
                if plane.magnitude_colored() =>
            {
                attrs.set("data-dbt-magnitude-colored", "true")
            }
            Some(Ok(Family::Heatmap(heat))) if heat.magnitude_colored => {
                attrs.set("data-dbt-magnitude-colored", "true")
            }
            Some(Err(failure))
                if bind::checks::raised_at_render(&failure.diagnostic)
                    && bind::channels::failed_magnitude_colored(
                        slot.chart,
                        self.slots.styles.own_at(&placed.item)?,
                        self.run,
                    )? =>
            {
                attrs.set("data-dbt-magnitude-colored", "true")
            }
            _ => attrs,
        };
        let attrs = match (slot.cut, drawn.map(|chart| &chart.family)) {
            (Some(reason), Some(Ok(_))) => attrs.set("data-dbt-truncated", reason.as_str()),
            _ => attrs,
        };
        let canvas = match (body, drawn.and_then(|chart| chart.frame.as_ref())) {
            (Some(Ok(Family::Pie(pie))), _) => Some(pie.canvas.clone()),
            (Some(Ok(Family::Geoshape(geo))), _) => Some(geo.canvas.clone()),
            (Some(Ok(Family::PointMap(map))), _) => Some(map.canvas.clone()),
            (Some(Ok(Family::Custom(custom))), _) => Some(custom.canvas.clone()),
            // The ground label ink is judged on, which the chart's runtime reads off its wrapper.
            (Some(Ok(Family::Cartesian(_) | Family::Heatmap(_))), Some(frame)) => {
                let (r, g, b, _) = frame.canvas;
                Some(color::rgb01_to_hex(r, g, b))
            }
            _ => slot.canvas.clone(),
        };
        let attrs = match body {
            Some(Ok(Family::Geoshape(geo))) if geo.magnitude_colored => {
                attrs.set("data-dbt-magnitude-colored", "true")
            }
            Some(Ok(Family::PointMap(map))) if map.magnitude_colored => {
                attrs.set("data-dbt-magnitude-colored", "true")
            }
            _ => attrs,
        };
        let attrs = match &canvas {
            Some(canvas) => attrs.set("data-dbt-chart-canvas", canvas.as_str()),
            None => attrs,
        };
        let attrs = match bind::draws_light_ink(self.slots.styles.at(&placed.item)?)? {
            true => attrs.set("data-dbt-light-ink", frame::light_ink_json()?),
            false => attrs,
        };
        // The chart's view param and its value, for a host that replaces its variable state and for Reset: a chart that
        // draws no entry to change it still holds the view.
        let attrs = match body {
            Some(Ok(Family::Pie(pie))) => match &pie.held_view {
                Some(held) => attrs
                    .set("data-dbt-legend-view", held.param.as_str())
                    .set("data-dbt-legend-active", held.value.as_str()),
                None => attrs,
            },
            Some(Ok(Family::Cartesian(bound::Cartesian::Plane(plane)))) => match plane.held_view() {
                Some(held) => attrs
                    .set("data-dbt-legend-view", held.param.as_str())
                    .set("data-dbt-legend-active", held.value.as_str()),
                None => attrs,
            },
            _ => attrs,
        };
        // The authored subtitle rides in a leading `<desc>`, written through `xml_escape_attr` (the
        // `Mdsvg` escape) even as element text; never a `<title>`, which browsers paint as a hover tooltip.
        let subtitle = match body {
            // A failed chart's card carries no description (the wrapper is handed the subtitle only of a chart that drew).
            Some(Err(_)) => None,
            Some(Ok(Family::Pie(pie))) => pie.subtitle.as_deref(),
            Some(Ok(Family::Geoshape(geo))) => geo.subtitle.as_deref(),
            Some(Ok(Family::PointMap(map))) => map.subtitle.as_deref(),
            Some(Ok(Family::SparkBar(spark))) => spark.subtitle.as_deref(),
            _ => drawn.and_then(|chart| chart.subtitle.as_deref()),
        };
        let placement_key = if placement == 0 {
            id.to_string()
        } else {
            format!("{id}#{}", placement + 1)
        };
        self.card_spacing(style, slot, body, (placed.width, extent_height))?;
        let children = match body {
            Some(Ok(Family::Callout(_))) => children,
            _ => self.card_chrome(
                slot,
                body,
                canvas.as_deref(),
                children,
                (placed.width, extent_height),
                grows.then_some(placement_key.as_str()),
            )?,
        };
        let generated = match body {
            Some(Ok(Family::Pie(pie))) => pie.summary.as_deref(),
            Some(Ok(Family::Cartesian(bound::Cartesian::Plane(plane)))) => plane.summary(),
            _ => None,
        };
        let authored = match body {
            Some(Err(_)) => None,
            _ => slot.chart.base().and_then(|base| base.alt.as_ref()).map(|alt| alt.as_str()),
        };
        // An authored `alt:` replaces the generated text; a `<desc>` holding either says which. The subtitle alone carries no marker.
        let described = match (authored, subtitle, generated) {
            (Some(alt), ..) => Some((alt.to_string(), Some("authored"))),
            (None, Some(subtitle), Some(summary)) if subtitle.ends_with(['.', '!', '?', '\u{3002}', '\u{ff01}', '\u{ff1f}']) => Some((format!("{subtitle} {summary}"), Some("generated"))),
            (None, Some(subtitle), Some(summary)) => Some((format!("{subtitle}. {summary}"), Some("generated"))),
            (None, None, Some(summary)) => Some((summary.to_string(), Some("generated"))),
            (None, Some(subtitle), None) => Some((subtitle.to_string(), None)),
            (None, None, None) => None,
        };
        let description = described.map(|(text, source)| {
            let desc = scene::Element {
                tag: "desc".to_string(),
                attrs: Attrs::new().set_if(source.is_some(), "data-dbt-description", source.unwrap_or_default()),
                children: vec![scene::Child::Text(Chars::new(&text, Escape::Mdsvg))],
            };
            Node::element(desc)
        });
        Ok((
            vec![Node::group(
                Role::Chrome,
                attrs,
                description.into_iter().chain(children).collect(),
            )],
            extent_height,
        ))
    }

    /// A chart card's padding: `style.frame.card_padding` on every side, with the chart's own `style.padding` added on the families that add it.
    fn card_spacing(
        &self,
        style: &layout::board::assemble::StylePatch,
        slot: &crate::slot::Slot,
        body: Option<&Result<Family, bound::Failure>>,
        (width, height): (f64, f64),
    ) -> Result<(), Diagnostic> {
        if !self.facts.chrome().spacing {
            return Ok(());
        }
        let charts = &slot.placed.charts;
        let own = match body {
            Some(Ok(Family::Kpi(_))) => Some(&charts.kpi.padding),
            Some(Ok(Family::Table(_))) => Some(&charts.table.padding),
            Some(Ok(Family::SparkBar(_))) => Some(&charts.spark_bar.padding),
            Some(Ok(
                Family::Cartesian(_) | Family::Heatmap(_) | Family::Pie(_) | Family::Callout(_),
            )) => None,
            _ => return Ok(()),
        };
        let card = leaf(style.frame.card_padding, "style.frame.card_padding")?;
        for (_, size, rect) in ring((0.0, 0.0, width, height), [card; 4]) {
            self.space(Space::Padding, "style.frame.card_padding", size, rect);
        }
        if let Some(own) = own {
            let inside = (card, card, width - 2.0 * card, height - 2.0 * card);
            for (side, size, rect) in ring(inside, [own.top, own.right, own.bottom, own.left]) {
                self.space(Space::Padding, &format!("style.padding.{side}"), size, rect);
            }
        }
        Ok(())
    }

    /// The chrome around a chart's card `content`: the board's drop shadow
    /// under it, filled with the canvas the card paints on, and the border over it
    ///. A callout draws its own border, and its `size` is its own box inside the card padding; a KPI, a table, a geoshape and a point map carry theirs on their own
    /// style, a failed chart and every other family the board's `charts.border`.
    fn card_chrome(
        &self,
        slot: &crate::slot::Slot,
        body: Option<&Result<Family, bound::Failure>>,
        canvas: Option<&str>,
        content: Vec<Node>,
        size: (f64, f64),
        grows_with: Option<&str>,
    ) -> Result<Vec<Node>, Diagnostic> {
        let charts = &slot.placed.charts;
        let (border, inked) = match (body, slot.chart) {
            (Some(Err(_)), _) => (Some(&charts.border), true),
            (_, ModelChart::Callout(_)) => (None, true),
            (_, ModelChart::Kpi(_)) => (Some(&charts.kpi.border), true),
            (_, ModelChart::Table(_)) => (Some(&charts.table.border), false),
            (_, ModelChart::Geoshape(_) | ModelChart::Map(_)) => {
                (Some(&charts.geoshape.geo.border), false)
            }
            (_, ModelChart::PointMap(_) | ModelChart::BubbleMap(_)) => {
                (Some(&charts.point_map.geo.border), false)
            }
            _ => (Some(&charts.border), false),
        };
        // A callout's shadow follows its own radius; every other card's the border it draws.
        let radius = match border {
            Some(border) => border.radius,
            None => charts.callout.border.radius,
        };
        let shadow = match &slot.placed.box_shadow {
            None => None,
            Some(shadow) => {
                let fill = if inked { slot.ink.as_deref() } else { canvas };
                let fill = fill.ok_or_else(|| {
                    diag::err_internal("a chart card under a drop shadow knows its canvas")
                })?;
                Some(card::Shadow {
                    shadow,
                    fill,
                    radius,
                })
            }
        };
        let radius = if border.is_some() || shadow.is_some() {
            radius
        } else {
            0.0
        };
        card::card_layers(content, size, radius, border, shadow, grows_with)
    }

    /// An item's authored path as the report writes it: `@rows[1]` is `rows.1`, a tab its label.
    fn authored_path(&self, at: &ItemId) -> Result<String, Diagnostic> {
        board_model::board::layout::authored_path_in(
            self.body(&ItemId::root())?,
            at,
            self.run.focused_item,
        )
        .map(|segments| diagnostic::dotted(&segments))
        .map_err(diag::err_internal)
    }

    /// Reports the placement of the text at `at` when it is the one [`EngineFacts::edited_text`] asks for.
    fn note_edited_text(&self, words: &Words, header: &HeaderPath, content_width: f64, at: &ItemId) {
        let owner = self.slots.boards.get(at).map(|body| &body.id).or_else(|| self.slots.panes.get(at).map(|pane| &pane.id));
        let (Some(wanted), Some(plan), Some(text), Some(board)) = (self.facts.edited_text(), self.prose.get(at), words.text, owner) else { return };
        let path = match header {
            HeaderPath::Root => "text".to_string(),
            HeaderPath::Nested(board) => format!("{board}.text"),
            HeaderPath::Pathless => return,
        };
        if path == wanted {
            let slot = prose::Slot { width: prose::slot_width(content_width, words.total.frame.card_padding), plan };
            layout::observed::edited_text(Box::new(prose::Placed { board: board.clone(), words: text.to_string(), style: words.total.clone(), slot, trusted_raw: words.trusted_raw }));
        }
    }

    fn body(&self, at: &ItemId) -> Result<&'a BoardBody, Diagnostic> {
        self.slots
            .boards
            .get(at)
            .copied()
            .ok_or_else(|| diag::err_internal(format!("board {at} has no body")))
    }

    /// A nested board in the layout of `parent`: a details section draws its bar and, when open, the board
    /// beneath it (`section`), any other board is itself.
    fn board_item(
        &self,
        parent: &LaidBoard,
        placed: &PlacedBoard,
    ) -> Result<(Vec<Node>, f64), Diagnostic> {
        let body = self.body(&placed.item)?;
        let Some(details) = &body.details else {
            return self.nested(placed, self.facts.style(body)?);
        };
        self.section(parent, placed, &body.id, details, self.facts.style(body)?)
    }

    /// `render_details_item`: the section `placed` of `parent` draws its bar and, when open, its board
    /// (in `content_style`) beneath it.
    fn section(
        &self,
        parent: &LaidBoard,
        placed: &PlacedBoard,
        id: &BoardId,
        details: &board_model::board::BoardDetails,
        content_style: &layout::board::assemble::StylePatch,
    ) -> Result<(Vec<Node>, f64), Diagnostic> {
        // The bar is drawn in the style of the layout that holds the section.
        let style = self.slots.style_of(&parent.at)?;
        let facts = self.slots.styles.details.get(&placed.item).ok_or_else(|| {
            diag::err_internal(format!("no details facts for the board at {}", placed.item))
        })?;
        let open = self.bound.drawn().details_open(id) == Some(true);
        // The summary is drawn as authored: no template is resolved in it.
        let label = match (&details.expanded_title, open) {
            (Some(title), true) => title.as_str(),
            _ => details.summary.as_str(),
        };
        let href = bind::variables::variable_link(
            self.run,
            &facts.variable,
            if open { "false" } else { "true" },
        )?;
        let bar = chrome::draw_details_bar(self.book, style, label, open, &href, placed.width)?;
        let summary_height = chrome::summary_height(style);
        if !open {
            return Ok((vec![bar], summary_height));
        }
        // The cell less the chrome sizing reserved above the content (`details_chrome_height`: the bar, the
        // container's item gap and its card gap) is the content's box; the content draws `content_y_offset` below the bar.
        let content_offset = style.layout.details.content_y_offset;
        let content = PlacedBoard {
            height: (placed.height - summary_height - parent.pitch).max(0.0),
            ..placed.clone()
        };
        let content_y = px(summary_height + content_offset);
        let base = self.origin.get();
        self.origin.set((base.0, base.1 + content_y));
        let (nested, height) = self.nested(&content, content_style)?;
        self.origin.set(base);
        let actual = content_y + height;
        let mut nodes = vec![
            chrome::draw_details_border(style, placed.width, actual, self.run.env.page_runtime),
            bar,
        ];
        nodes.extend(translated(nested, 0.0, content_y));
        // On a live page the section grows, border and all, with a table inside it that opens rows.
        if self.run.env.page_runtime {
            nodes = vec![Node::group(
                Role::Chrome,
                Attrs::new().set("data-dbt-flow-box", ""),
                nodes,
            )];
        }
        Ok((nodes, actual))
    }

    /// `render_tabs_layout`: the tab strip and the open tab's pane at `pane` (below a top bar, beside a
    /// rail), the layout never shorter than `rail`.
    fn tabs(
        &self,
        board: &LaidBoard,
        pane: (f64, f64),
        rail: f64,
    ) -> Result<(Vec<Node>, f64), Diagnostic> {
        // The tabs layout a board arranges, or a tab pane written as one.
        let (tabs, owner, style) = match (
            self.slots.boards.get(&board.at),
            self.slots.panes.get(&board.at),
        ) {
            (Some(body), _) => match &body.layout {
                Layout::Tabs(tabs) => (tabs, &body.id, total_style(body)?),
                _ => {
                    return Err(diag::err_internal(format!(
                        "board {} has no tabs",
                        board.at
                    )))
                }
            },
            (None, Some(pane)) => match &pane.tab.body.layout {
                Layout::Tabs(tabs) => (tabs, &pane.id, pane.total),
                _ => return Err(diag::err_internal(format!("pane {} has no tabs", board.at))),
            },
            (None, None) => {
                return Err(diag::err_internal(format!(
                    "no board or pane at {}",
                    board.at
                )))
            }
        };
        // A hidden tab is not in the strip; with every tab hidden there is no strip and no pane.
        let kept: Vec<usize> = (0..tabs.len())
            .filter(|&i| !self.bound.drawn().is_hidden(&board.at.key("tabs").index(i)))
            .collect();
        let Some(open) = self.bound.drawn().active_tab(owner) else {
            return if kept.is_empty() {
                Ok((Vec::new(), 0.0))
            } else {
                Err(diag::err_internal(format!(
                    "no open tab for the board {owner}"
                )))
            };
        };
        let labels: Vec<&String> = tabs.keys().collect();
        let titles = kept.iter().map(|&i| labels[i].as_str()).collect::<Vec<_>>();
        let strip = chrome::tab_strip(style, &titles, self.book)?;
        let facts = self.slots.styles.tabs.get(&board.at).ok_or_else(|| {
            diag::err_internal(format!("no tabs facts for the board at {}", board.at))
        })?;
        let active = kept.iter().position(|&i| i == open).ok_or_else(|| {
            diag::err_internal(format!("the open tab of the board {owner} is hidden"))
        })?;
        let hrefs = kept
            .iter()
            .map(|&i| bind::variables::variable_link(self.run, &facts.variable, &facts.slugs[i]))
            .collect::<Result<Vec<_>, _>>()?;
        // A tab is keyed by its label; a pane under an import has no path, so its tab carries none.
        let authored = kept
            .iter()
            .map(|&i| board.at.key("tabs").index(i))
            .map(|pane| {
                if self.slots.styles.pathless(&pane) {
                    Ok(String::new())
                } else {
                    self.authored_path(&pane)
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let [LaidItem::Board(placed)] = board.items.as_slice() else {
            return Err(diag::err_internal(
                "a tabs layout draws its open tab alone".to_string(),
            ));
        };
        let pane_style = self.facts.pane_style(&owner.pane(open))?;
        let base = self.origin.get();
        self.origin.set((base.0 + px(pane.0), base.1 + px(pane.1)));
        let (content, content_height) = match &tabs[open].body.details {
            None => self.nested(placed, pane_style)?,
            Some(details) => self.section(board, placed, &tabs[open].body.id, details, pane_style)?,
        };
        self.origin.set(base);
        let height = (pane.1 + content_height).max(rail);
        let pane_fill = leaf(pane_style.background.as_ref(), "style.background")?.as_str();
        let pane_ink = leaf(
            pane_style.title.font.color.as_ref(),
            "style.title.font.color",
        )?
        .as_str();
        let fill_canvas = self.slots.canvas_of(&board.at.key("tabs").index(open))?;
        let fill = (pane_fill, pane_ink, fill_canvas.as_deref());
        let mut nodes = vec![chrome::draw_tab_strip(
            self.book,
            style,
            &strip,
            fill,
            active,
            &hrefs,
            &authored,
            placed.width,
            height,
        )?];
        // `render_layout_item`: a tab's notes wrap its pane in a group that paints nothing; an empty note
        // writes none. Notes are written as authored, a template unresolved.
        let notes = tabs[open]
            .body
            .notes
            .as_ref()
            .map(|notes| notes.as_str())
            .filter(|notes| !notes.is_empty());
        let content = match notes {
            Some(notes) => vec![Node::group(
                Role::Chrome,
                Attrs::new()
                    .set("class", "dbt-layout-item")
                    .set("data-layout-notes", notes),
                content,
            )],
            None => content,
        };
        nodes.extend(translated_flowing(
            content,
            px(pane.0),
            px(pane.1),
            self.flow(px(pane.1), content_height),
        ));
        Ok((nodes, height))
    }

    /// `render_nested_board` for a board without variables, in `style`: its own title and text, its layout, then its border over them.
    fn nested(
        &self,
        placed: &PlacedBoard,
        style: &layout::board::assemble::StylePatch,
    ) -> Result<(Vec<Node>, f64), Diagnostic> {
        // The board is an `<svg>` of its own: its rules are written once there, in document order.
        let outer = self.scope.replace(mdsvg::StyleScope::default());
        let drawn = self.nested_in_scope(placed, style);
        self.scope.replace(outer);
        drawn
    }

    /// A nested board's margin outside its border and its padding inside it, one box per side, in a card of `size`.
    fn board_spacing(
        &self,
        geometry: &layout::board::assemble::BoardGeometry,
        (width, height): (f64, f64),
    ) {
        let (margin, padding, stroke) = (geometry.margin, geometry.padding, geometry.border_width);
        let all = |sides: layout::board::assemble::Sides| [sides.top, sides.right, sides.bottom, sides.left];
        for (side, size, rect) in ring((0.0, 0.0, width, height), all(margin)) {
            self.space(Space::Margin, &format!("style.margin.{side}"), size, rect);
        }
        let inside = (
            margin.left + stroke,
            margin.top + stroke,
            width - margin.left - margin.right - 2.0 * stroke,
            height - margin.top - margin.bottom - 2.0 * stroke,
        );
        for (side, size, rect) in ring(inside, all(padding)) {
            self.space(Space::Padding, &format!("style.padding.{side}"), size, rect);
        }
    }

    fn nested_in_scope(
        &self,
        placed: &PlacedBoard,
        style: &layout::board::assemble::StylePatch,
    ) -> Result<(Vec<Node>, f64), Diagnostic> {
        let geometry = board_geometry(style)?;
        // The border's width on each side is padding too.
        let stroke = geometry.border_width;
        let (padding, margin) = (geometry.padding, geometry.margin);
        let (inset_left, inset_top, inset_bottom) = (
            padding.left + stroke,
            padding.top + stroke,
            padding.bottom + stroke,
        );
        let background = leaf(style.background.as_ref(), "style.background")?.as_str();
        // This board's own fill over its parent's is what its text paints on, and its items too: the layout inside paints no fill of its own.
        let parent_canvas = self.canvas.borrow().clone();
        let own_canvas = contrast::composite_over_canvas(background, parent_canvas.as_deref());
        let controls = self.slots.controls.get(&placed.item);
        let words = self
            .slots
            .own_words(&placed.item)?
            .filter(|w| w.title.is_some() || w.text.is_some() || controls.is_some());
        let warned = self.warnings.borrow().len();
        // The board's own title and text above its layout, in this board's frame (`render_nested_board`); drawn first, so
        // its markdown rules are written into the scope before the items'.
        let header = if let Some(words) = &words {
            let kind = self.slots.title_kind(&placed.item, false)?;
            let opens = self.slots.opens_with_text(&placed.item);
            let has_items = match self.slots.panes.get(&placed.item) {
                Some(pane) => crate::slot::layout_has_items(&pane.tab.body.layout),
                None => crate::slot::authored_items(self.body(&placed.item)?),
            };
            let frame = HeaderFrame::nested(
                &geometry,
                0.0,
                has_items,
                opens,
                kind,
                placed.shift,
                if self.slots.styles.pathless(&placed.item) {
                    HeaderPath::Pathless
                } else {
                    HeaderPath::Nested(self.authored_path(&placed.item)?)
                },
            );
            let content_width = placed.width - geometry.chrome().0;
            let header = Header::of(
                words,
                &frame,
                self.book,
                controls.unwrap_or(&Controls {
                    list: Vec::new(),
                    reset_enabled: false,
                    language: None,
                    live: true,
                }),
                content_width,
                own_canvas.as_deref(),
                HeaderProse {
                    plan: self.prose.get(&placed.item),
                    pictures: self.pictures,
                    scope: &mut self.scope.borrow_mut(),
                    heading_ids: &mut self.heading_ids.borrow_mut(),
                },
            )?;
            self.note_edited_text(words, &frame.header_path, content_width, &placed.item);
            self.header_spacing(
                &frame,
                content_width,
                &header,
                (margin.left, margin.top),
                &[("style.gap", frame.pitch)],
            );
            Some(header)
        } else {
            None
        };
        *self.canvas.borrow_mut() = contrast::items_canvas(background, parent_canvas.as_deref());
        let band = header.as_ref().map_or(0.0, Header::band);
        let base = self.origin.get();
        self.origin.set((
            base.0 + px(margin.left + inset_left),
            base.1 + px(margin.top + inset_top + band),
        ));
        let laid_out = self.layout(&placed.layout, placed.width - geometry.chrome().0, true);
        self.origin.set(base);
        *self.canvas.borrow_mut() = parent_canvas;
        let (layout, layout_height) = laid_out?;
        let inked: Vec<Diagnostic> = match self.slots.styles.board_inks.get(&placed.item) {
            Some(ink) => contrast::check_ink_contrast(ink, own_canvas.as_deref())?
                .into_iter()
                .collect(),
            None => Vec::new(),
        };
        let ink_warned = inked.len();
        let at = warned.min(self.warnings.borrow().len());
        self.warnings.borrow_mut().splice(at..at, inked);
        if let Some(header) = &header {
            // `render_nested_board` draws its own header before its layout, so its warnings come first.
            let at = (warned + ink_warned).min(self.warnings.borrow().len());
            self.warnings
                .borrow_mut()
                .splice(at..at, header.warnings.iter().cloned());
        }
        if let Some((text, total)) = words.as_ref().and_then(|words| {
            words
                .text
                .filter(|text| !text.is_empty())
                .map(|text| (text, words.total))
        }) {
            let path = (!self.slots.styles.pathless(&placed.item))
                .then(|| self.authored_path(&placed.item))
                .transpose()?;
            let found = contrast::check_markdown_contrast(
                text,
                total,
                own_canvas.as_deref(),
                path.as_deref(),
            )?;
            let at =
                (warned + ink_warned + header.as_ref().map_or(0, |header| header.warnings.len()))
                    .min(self.warnings.borrow().len());
            self.warnings.borrow_mut().splice(at..at, found);
        }
        let natural = inset_top + band + layout_height + inset_bottom;
        let margin_vertical = margin.top + margin.bottom;
        let board_height = natural.max((placed.height - margin_vertical).max(0.0));
        let board_width = placed.width - (margin.left + margin.right);
        let radius = leaf(style.border.radius, "style.border.radius")?;
        let live = self.run.env.page_runtime;
        let mut group = Vec::new();
        if !background.is_empty() {
            group.push(Node::new(
                Role::Chrome,
                Attrs::new()
                    .set("fill", background)
                    .set_if(live, "data-dbt-flow-bg", ""),
                Shape::Rect {
                    x: 0.0,
                    y: 0.0,
                    w: board_width,
                    h: board_height,
                    rx: radius,
                },
            ));
        }
        // `border_rect`: a stroke-only rectangle inset by half the stroke, so the border stays inside the box.
        let mut border_node = None;
        let color = if stroke > 0.0 {
            leaf(style.border.color.as_ref(), "style.border.color")?.as_str()
        } else {
            ""
        };
        if stroke > 0.0 && !color.is_empty() {
            let half = stroke / 2.0;
            let border = &style.border;
            let dashes = match &border.dash_array {
                model_core::Tri::Value(dashes) => Some(dashes.as_slice()),
                _ => None,
            };
            let cap = match &border.line_cap {
                model_core::Tri::Value(cap) => Some(cap.as_str()),
                _ => None,
            };
            let offset = match &border.dash_offset {
                model_core::Tri::Value(offset) => Some(*offset),
                _ => None,
            };
            let (w, h, rx) = (
                (board_width - stroke).max(0.0),
                (board_height - stroke).max(0.0),
                (radius - half).max(0.0),
            );
            let attrs = layout::board::card::dash_attrs(
                Attrs::new()
                    .set("fill", "none")
                    .set("stroke", color)
                    .num("stroke-width", stroke),
                dashes,
                cap,
                offset,
                layout::dash::rect_perimeter(w, h, rx),
            );
            border_node = Some(Node::new(
                Role::Chrome,
                attrs.set_if(live, "data-dbt-flow-bg", ""),
                Shape::Rect {
                    x: half,
                    y: half,
                    w,
                    h,
                    rx,
                },
            ));
        }
        let (folds, overlay) = match header {
            Some(header) => {
                group.extend(header.nodes);
                (header.folds, header.overlay)
            }
            None => (false, Vec::new()),
        };
        let below = if placed.layout.items.is_empty() {
            Vec::new()
        } else {
            translated(layout, px(inset_left), px(inset_top + band))
        };
        group.extend(below_variables(below, folds));
        // A chart's x-ray scale, or a value beside a lone area, may run past this nested board's edge: a board holding one is not clipped.
        let overflows = scene::walk(&group).any(|(node, _)| node.role == Role::Xray || node.attrs.get("overflow") == Some("visible"));
        if !overflows {
            group = layout::board::card::round_clipped(
                group,
                (board_width, board_height),
                radius,
                live.then_some(placed.item.as_str()),
            );
        }
        group.extend(border_node);
        group.extend(overlay);
        let total_height = board_height + margin_vertical;
        self.board_spacing(&geometry, (placed.width, total_height));
        let children = translated(group, px(margin.left), px(margin.top));
        let svg = Node::new(
            Role::Chrome,
            Attrs::new().set_if(live, "data-dbt-flow-box", "").set_if(overflows, "overflow", "visible"),
            Shape::Svg {
                extent: Extent {
                    width: placed.width,
                    height: total_height,
                },
                children,
            },
        );
        Ok((vec![svg], total_height))
    }
}
