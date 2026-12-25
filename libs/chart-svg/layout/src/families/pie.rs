//! A pie or donut: every wedge with its slice label and a donut's center total, in the box the size
//! stage gives the wheel, and in the table modes beside or under a table that lists its slices.
//! The pie lays out under the family contract (`family.rs`): [`PieCard`] is a `Family` whose
//! `layout` decides the mode, solves the wheel the box lets it draw (`d3rs::radial_fit`), composes
//! the table and draws the nodes under the chart's root `<svg>`.
//!
//! The rules are cited at each law.
//!
//! The size stage decides the mode at one box (`pie_layout_classified`, [`PieBoxes::mode`], never the cell
//! the pie ends up in): the labeled mode the data allows (`Pie::labeled`) stands when its wheel keeps 0.6
//! of the bare wheel's radius and its hole holds the center total, else the pie is drawn as the table of
//! every slice (`Pie::full`), which always stands; a hidden key (`PieLabeled::Bare`) is the wheel whatever
//! the box holds. The mode is a [`PieDecisions`] with what it places (the table's placement and columns),
//! and a `Fill` pass takes it frozen. The table modes draw the wheel at the theme's plot height beside,
//! above or under the table, which the table family lays out; the canvas takes its height from them. The
//! authored `key.legend.position` places the table (`choose_table_placement`, `decide_table_align`); a table side the card is
//! too narrow for is placed under the wheel with a warning.
//!
//! A wheel alone takes any `Fill` height from its `min_height`: the padding, the title and
//! the smallest wheel `radial_fit` solves with its labels around it. A table pie takes none:
//! its canvas is its table's, so its `min_height` is its natural height and a `Fill` above it is an
//! internal error: the caller fills only wheels (`compose::pie_card`). A pie over no rows is the title and
//! the "No results" card in whatever height holds the padding and the title. The `data_box` is the
//! box the wheel is fitted in (under the title), moved
//! across to where a table pie places its wheel; the `insets` are the chrome between the root and it.
//!
//! The drawing is the chart's root `<svg class="marks">` with the wedges under [`crate::knockout`]'s mask,
//! the center total and the slice labels. The stroke's `theme.background` names the board's card
//! canvas, not the chart's own. A pie over no rows draws no wheel: its title and the shared "No results" card
//! ([`crate::plot::empty::body`]).

use bind::context::Context;
use crate::board::cut_marker::CutMarker;
use board_model::style::legend::LegendEdge;
use std::convert::Infallible;

use bind::bound::{ColumnWidth, EmptyCard, Href, Listed, Pie, PieLabeled, PieShort, PieTable, SlicePatch, TableCell, TableColumn};
use board_model::style::legend::LegendAlign;
use board_model::style::pie::PieChartStyle;
use board_model::style::style::Style;
use board_model::style::table::TableChartStyle;
use d3rs::arc::Arc;
use d3rs::pie::pie;
use d3rs::radial_fit::{self, Callout, Ink, SolveError, Wedge, WEDGE_LABEL_MIN_GAP_EM};
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use measure::baseline_shift;
use model_core::Engine;
use scene::{Attrs, Chars, Escape, Extent, Node, Role, Run, Shape};

use super::failed::Weight;
use super::table::{Cell, TableCard, TableFaces};
use crate::contract::{aria_attrs, hidden_mark_group, linked_receded, mark_group, ItemRole};
use crate::knockout::{knock_out, placed_scope};
use crate::pattern::{inner_rule_nodes, Paint, PatternPlan};
use crate::selected::{settled, Recede, Selection};
use crate::scene_path::scene_path;
use crate::geom::Rect;
use crate::text_ink;
use crate::board::band::TitleShift;
use crate::family::{Align, Reach, Constraints, Family, Height, Layout};
use crate::title::{chart_title, ChartTitle, TitleMetrics};

/// `WHEEL_DOMINANCE_MIN_RATIO`: below this fraction of the bare wheel's radius, a labeled mode
/// starves the wheel badly enough to prefer the table.
const WHEEL_DOMINANCE_MIN_RATIO: f64 = 0.6;
/// `HOLE_TOTAL_MARGIN_PX`: the gap the center total keeps from the inner ring.
const HOLE_TOTAL_MARGIN_PX: f64 = 4.0;
/// A label that collides with a seated one moves outward by a line height at a time, this many times,
/// before it has no seat.
const SEAT_PUSHES: usize = 3;
/// The gap two labels' ink keeps between them.
const SEAT_GAP_PX: f64 = 2.0;
/// Two wedges whose angles differ by less than this are the same size.
const TIE_RADIANS: f64 = 1e-9;
/// `OUTER_FRACTION` in `core/constants/pie.py`: a wheel with nothing to make room for leaves its
/// box a tenth of whitespace.
const OUTER_FRACTION: f64 = 0.9;
/// `ATTACHED_TABLE_GAP_PX` in `core/constants/pie.py`: the gap between the wheel and its table.
const ATTACHED_TABLE_GAP: f64 = 12.0;
/// `SIDE_TABLE_INK_GAP_PX`: the gap between a table beside the wheel and the wheel's ink.
const SIDE_TABLE_INK_GAP: f64 = 24.0;
/// `HYBRID_HEADING_GAP_PX`: the gap under the hybrid table's heading.
const HYBRID_HEADING_GAP: f64 = 6.0;
/// `RIGHT_PLACEMENT_MIN_WIDTH_FRACTION` and `_PX`: the table goes beside the wheel only when the wheel
/// region it leaves is at least this share of the card and this wide; `RIGHT_PLACEMENT_MAX_WHEEL_PX`
/// caps that region.
const BESIDE_MIN_FRACTION: f64 = 0.5;
const BESIDE_MIN_PX: f64 = 280.0;
const BESIDE_MAX_WHEEL_PX: f64 = 480.0;
/// `build_attached_table_columns`: the swatch column's width, and the floors of the others.
const SWATCH_COLUMN_PX: f64 = 24.0;
const SHARE_COLUMN_FLOOR: f64 = 36.0;
const NAME_COLUMN_FLOOR: f64 = 60.0;
const VALUE_COLUMN_FLOOR: f64 = 50.0;

/// A length as `print::number` words it in an error: shortest round trip, `-0` as `0`. The layout
/// crate may not depend on `print` (`engine/tests/it/crate_graph.rs`).
fn shown(v: f64) -> String {
    if v == 0.0 { "0".to_string() } else { v.to_string() }
}

/// A text face as the pie paints and measures it.
#[derive(Debug, Clone, PartialEq)]
pub struct PieFace {
    family: String,
    size: f64,
    weight: Weight,
    italic: bool,
    color: String,
    features: Vec<String>,
}

impl PieFace {
    fn of(family: &str, size: f64, weight: &board_model::facet::FontWeightValue, italic: bool, color: &str, features: &[board_model::facet::FontFeature]) -> Self {
        Self {
            family: family.to_string(),
            size,
            weight: Weight::of(weight),
            italic,
            color: color.to_string(),
            features: features.iter().map(|feature| feature.as_str().to_string()).collect(),
        }
    }

    fn width(&self, book: &FontBook, text: &str) -> Result<f64, Diagnostic> {
        let axis = measure::fonts::css_weight_axis(&self.weight.attr()).map_err(diag::err_internal)?;
        book.run(text, &measure::shaped::Font { family: &self.family, size: self.size, weight: axis, italic: self.italic, features: &self.features }).map(|run| run.advance).map_err(diag::err_internal)
    }

    fn attrs(&self, anchor: &str) -> Attrs {
        Attrs::new()
            .set("text-anchor", anchor)
            .vega("font-family", self.family.as_str())
            .num("font-size", self.size)
            .set("font-style", if self.italic { "italic" } else { "normal" })
            .set("font-weight", self.weight.attr())
            .set("fill", self.color.as_str())
            .font_features(&self.features)
    }
}

/// The chart's pie and the style it draws with.
pub struct PieCard<'a> {
    pub context: &'a Context,
    pub pie: &'a Pie,
    pub style: &'a PieChartStyle,
    /// The placement's total style, which the chart title slot is read from.
    pub placed: &'a Style,
    pub chart_id: &'a str,
    /// Which of the chart's placements on the board this is, in drawing order: a later one scopes its ids apart.
    pub placement: usize,
    /// The card width whose tier picks the title's face: the chart's first placement's under an equal style.
    pub title_width: f64,
    /// A cut chart's marker, the last row of its title block.
    pub cut: Option<&'a CutMarker>,
    /// The card's padding (left, right, top, bottom): the board's card padding and the chart's own.
    pub pad: (f64, f64, f64, f64),
    /// The boxes the size stage gives this pie at a card width.
    pub boxes: Box<dyn Fn(f64) -> Result<PieBoxes, Diagnostic> + 'a>,
}

/// The two boxes the size stage gives a pie at a width (`pie_box` and the slot), as heights that
/// include the card's padding.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PieBoxes {
    /// The box the mode is decided in, never the box the wheel is drawn in.
    pub mode: f64,
    /// The height a wheel alone is drawn at when the board asks for none.
    pub natural: f64,
}

/// What a pie decides at a width, and every later layout of it keeps: the mode (a wheel alone, a wheel
/// beside a table of the slices the wheel does not label, or the table of every slice) with what the
/// mode places: the table's placement and columns. Decided in the size stage's box, never in the cell the pie is drawn in.
#[derive(Debug, Clone, PartialEq)]
pub enum PieDecisions {
    /// A pie over no rows: its title and the "No results" card.
    Empty,
    /// The labeled wheel.
    Direct,
    /// The labeled wheel beside or under the table of the slices it does not label.
    Hybrid(Attached),
    /// The wheel with no labels beside or under the table of every slice.
    Full(Attached),
}

impl PieDecisions {
    /// The pie composes its own canvas around a table.
    pub fn is_table(&self) -> bool {
        matches!(self, PieDecisions::Hybrid(_) | PieDecisions::Full(_))
    }
}

/// A solved wheel: where it sits in its box and its radius, and the table composed with it.
struct Plan<'a> {
    cx: f64,
    cy: f64,
    r: f64,
    labels: Vec<Placed>,
    /// The title block in the card's padding, which the wheel's box sits under.
    title: Option<ChartTitle>,
    /// The title block's top left, the card's padding corner.
    title_at: (f64, f64),
    /// The table the wheel is drawn beside or under (`Pie::labeled`'s hybrid table or `Pie::full`).
    attached: Option<&'a Attached>,
    /// The canvas's height: the box's own for a wheel alone, else what the wheel and table stack to.
    height: f64,
    /// The box the wheel and its ink are fitted in, in the wheel's own coordinates:
    /// under the title.
    data_box: Rect,
    /// Where a table pie places its wheel's box and its table in the canvas: each one's top left.
    wheel_at: (f64, f64),
    table_at: (f64, f64),
    /// The wheel as its row reads it; `None` over no rows.
    wheel: Option<crate::family::Ring>,
    /// A pie over no rows draws no wheel: its card's "No results" text, centered in the plot box.
    no_results: Vec<Node>,
    /// The title's truncations and a center total wider than its hole.
    diagnostics: Vec<Diagnostic>,
}

/// Where the table sits (`LegendEdge`): the authored edge, else the width decides (`choose_table_placement`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placement {
    Left,
    Right,
    Top,
    Bottom,
}

/// The hybrid table's heading (`Heading`): the table's body font at the header's weight.
#[derive(Debug, Clone, PartialEq)]
struct Heading {
    text: String,
    size: f64,
    family: String,
    weight: String,
    color: String,
}

/// A pie's table measured and laid out: the synthetic table `attachment_for` resolves (no header,
/// no paging, no stripe) over the rows a mode lists.
#[derive(Debug, Clone, PartialEq)]
pub struct Attached {
    placement: Placement,
    /// The slices the table names, whose labels the wheel beside it leaves out.
    listed: Vec<usize>,
    /// The table drawn at `table_width`, its one root `<svg>`.
    laid: Vec<Node>,
    table_width: f64,
    wheel_width: f64,
    /// The theme's plot height the wheel is drawn at (`plot.continuous_height`), plus the table's room
    /// when the table sits above it.
    wheel_height: f64,
    /// Where the table starts and ends across or down its side (`decide_table_align`).
    align: LegendAlign,
    /// The top left of the wheel's box and of the table in the canvas: above or below the wheel as
    /// the table is measured, the rest once the wheel is solved (`wheel_plan`).
    wheel_at: (f64, f64),
    table_at: (f64, f64),
    /// The canvas width and its left and right padding, which a table beside the wheel stays inside.
    across: (f64, f64, f64),
    heading: Option<Heading>,
    /// The table's height with its heading.
    height: f64,
    /// The side the author asked for when the card was too narrow to hold it and the table went under the
    /// wheel (`overridden_edge`).
    overridden: Option<LegendEdge>,
}

/// Which of a wheel's ink groups a solve makes room for.
#[derive(Clone, Copy)]
struct Parts {
    labels: bool,
    total: bool,
}

/// `Mode.parts`: the direct and hybrid modes draw the labels and the total, the full table no labels; `BARE`
/// is the reference wheel with no ink group.
const LABELED: Parts = Parts { labels: true, total: true };
const BARE: Parts = Parts { labels: false, total: false };
const NO_LABELS: Parts = Parts { labels: false, total: true };

#[derive(Debug, Clone, PartialEq)]
struct Placed {
    slice: usize,
    /// The wedge's start and end angles and its mid-angle, clockwise from twelve o'clock.
    start: f64,
    end: f64,
    mid: f64,
    max_w: f64,
    /// The label block's height: the font size plus a `line_height` per line past the first.
    block: f64,
    /// The label block's ink top and bottom relative to its anchor row (`Callout::dy` and `ink`).
    ink_y: (f64, f64),
    /// The radius along `mid` the label is drawn centered at inside its wedge; none for an outside callout.
    inside: Option<f64>,
    /// How far past the rim an outside callout is anchored: the style's offset, and a line height more for each push to a seat.
    offset: f64,
    /// The least gap the label keeps from its wedge's edges and rim when inside it.
    gap: f64,
    /// The text drawn and the inks and weight it is drawn in.
    lines: Vec<String>,
    ink: String,
    on_fill: Option<String>,
    weight: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct CenterInk {
    value_w: f64,
    /// The caption's width; a total drawn with no caption has none.
    caption_w: Option<f64>,
}

/// The ink of a single line of text `width` wide at its anchor (`crate::text_ink`).
fn text_ink(width: f64, font_size: f64, align: &str, baseline: &str) -> Ink {
    let (dx, dy) = (text_ink::left(width, align), text_ink::rise(font_size, baseline));
    Ink { x1: dx, y1: dy, x2: dx + width, y2: dy + font_size }
}

struct Faces {
    label: PieFace,
    value: PieFace,
    caption: PieFace,
}

fn faces(card: &PieCard) -> Faces {
    let labels = &card.style.marks.slice.labels.font;
    let (value, caption) = (&card.style.total.value.slot.font, &card.style.total.label.font);
    let italic = |slant: &str| slant == "italic";
    Faces {
        label: PieFace::of(labels.family.as_str(), labels.size, &labels.weight, italic(labels.style.as_str()), "", &labels.features),
        value: PieFace::of(value.family.as_str(), value.size, &value.weight, italic(value.style.as_str()), value.color.as_str(), &value.features),
        caption: PieFace::of(caption.family.as_str(), caption.size, &caption.weight, italic(caption.style.as_str()), caption.color.as_str(), &caption.features),
    }
}

/// The slice stroke's leaves as the resolved payload carries them: one `auto` (or an absent join) is
/// unset, and `mark_style` paints it as `none`, a width of 1 and a miter join.
struct SliceStroke {
    color: Option<String>,
    width: Option<f64>,
    join: Option<String>,
}

impl SliceStroke {
    fn of(card: &PieCard) -> Self {
        let s = &card.style.marks.slice.stroke;
        Self {
            color: match &s.color {
                Engine::Value(color) => Some(color.as_str().to_string()),
                Engine::Rule(_) => None,
            },
            width: match &s.width {
                Engine::Value(width) => Some(width.get()),
                Engine::Rule(_) => None,
            },
            join: match &s.join {
                Some(Engine::Value(join)) => Some(join.as_str().to_string()),
                Some(Engine::Rule(_)) | None => None,
            },
        }
    }

    /// `arc_stroke_w` in `pie/layout.rs`: the wheel reserves the width the style sets, none for `auto`.
    fn reserved(&self) -> f64 {
        self.width.unwrap_or(0.0)
    }
}

/// Why a wheel could not be solved: `NoRoom` is the solve's own answer (the ink leaves no positive
/// radius), which the size stage takes as "use the table".
enum Unsolved {
    /// The solve's words, as the error card reads them.
    NoRoom(String),
    Failed(Diagnostic),
}

struct Solved {
    /// The slices whose labels the pie's table takes over: a label with no room on its wedge, and a label with no seat.
    dropped: Vec<usize>,
    wheel: radial_fit::Wheel,
    min_radius: Option<f64>,
    placed: Vec<Placed>,
    center: Option<CenterInk>,
    /// The box the wheel was fitted in.
    plot: Ink,
}

/// What a wheel's ink groups measure to, which any box fits a wheel around.
#[derive(Clone)]
struct Inked {
    /// A table beside the wheel lists slices, which a slice with no room on its wedge may join; a wheel with no table
    /// lists none, so each of its slices keeps a label there.
    tabled: bool,
    placed: Vec<Placed>,
    /// Per slice drawn with an on-fill ink, its percent alone: what a slice shows where its label has no room.
    percents: Vec<Placed>,
    center: Option<CenterInk>,
    callouts: Vec<Callout>,
    /// Per placed label: its slice carries an ink to draw on the wedge, so it may sit inside it.
    insideable: Vec<bool>,
    centered: Vec<Ink>,
    stroke_w: f64,
    /// The smallest radius whose hole holds the total.
    min_radius: Option<f64>,
    /// What a label moves outward by to find a seat.
    line_height: f64,
    /// The radius the wheel draws at most ([`crate::family::Align::ring`]).
    ring: f64,
}

/// The ink `parts` makes room for: the slice labels and the center total (`solve_wheel`).
fn inked(card: &PieCard, book: &FontBook, parts: Parts, omit: &[usize]) -> Result<Inked, Diagnostic> {
    let pie_ = card.pie;
    let faces = faces(card);
    let labels_style = &card.style.marks.slice.labels;
    let mut wedges = Vec::with_capacity(pie_.slices.len());
    let mut running = 0.0;
    for slice in &pie_.slices {
        let angle = |at: f64| std::f64::consts::TAU * at / pie_.total;
        wedges.push((angle(running), angle(running + slice.value), angle(running + slice.value / 2.0)));
        running += slice.value;
    }
    let (size, line_height, offset) = (labels_style.font.size, labels_style.line_height, labels_style.offset);
    let shaped = |slice: usize, lines: Vec<String>, ink: String, on_fill: Option<String>, weight: Option<String>| -> Result<Placed, Diagnostic> {
        let mut max_w = 0.0_f64;
        for line in &lines {
            max_w = max_w.max(faces.label.width(book, line)?);
        }
        let n = lines.len() as f64;
        let b = text_ink(max_w, size, "left", "top");
        let (start, end, mid) = wedges[slice];
        let dy = if mid.cos() >= 0.0 { -n * line_height } else { 0.0 };
        let block = size + (n - 1.0) * line_height;
        Ok(Placed { slice, start, end, mid, max_w, block, ink_y: (dy + b.y1, dy + b.y2 + (n - 1.0) * line_height), inside: None, offset, gap: WEDGE_LABEL_MIN_GAP_EM * size, lines, ink, on_fill, weight })
    };
    let mut placed = Vec::new();
    let mut percents = Vec::new();
    let mut insideable = Vec::new();
    let mut center = None;
    if parts.labels {
        for (idx, slice) in pie_.slices.iter().enumerate() {
            if let Some(label) = slice.label.as_ref().filter(|_| !omit.contains(&idx)) {
                placed.push(shaped(idx, label.lines.clone(), label.ink.clone(), label.on_fill.clone(), label.weight.clone())?);
                insideable.push(label.on_fill.is_some());
            }
            if let Some(PieShort { text, on_fill }) = &slice.short {
                let weight = slice.label.as_ref().and_then(|label| label.weight.clone());
                percents.push(shaped(idx, vec![text.clone()], on_fill.clone(), Some(on_fill.clone()), weight)?);
            }
        }
    }
    if parts.total {
        if let Some(c) = &pie_.center {
            center = Some(CenterInk { value_w: faces.value.width(book, &c.value)?, caption_w: c.caption.as_deref().map(|caption| faces.caption.width(book, caption)).transpose()? });
        }
    }
    let centered: Vec<Ink> = center
        .iter()
        .flat_map(|c| {
            let centered = |w: f64, size: f64, baseline: &str| text_ink(w, size, "center", baseline);
            std::iter::once(centered(c.value_w, faces.value.size, "bottom")).chain(c.caption_w.map(|w| centered(w, faces.caption.size, "top")))
        })
        .collect();
    let callouts: Vec<Callout> = placed
        .iter()
        .map(|sl| {
            let lines = sl.lines.len() as f64;
            let b = text_ink(sl.max_w, size, if sl.mid.sin() >= 0.0 { "left" } else { "right" }, "top");
            Callout {
                sin: sl.mid.sin(),
                cos: sl.mid.cos(),
                offset: sl.offset,
                dy: if sl.mid.cos() >= 0.0 { -lines * line_height } else { 0.0 },
                ink: Ink { x1: b.x1, y1: b.y1, x2: b.x2, y2: b.y2 + (lines - 1.0) * line_height },
            }
        })
        .collect();
    let min_radius = radial_fit::min_radius_for_hole(&centered, HOLE_TOTAL_MARGIN_PX, pie_.hole);
    let tabled = !omit.is_empty();
    Ok(Inked { tabled, placed, percents, center, callouts, insideable, centered, stroke_w: SliceStroke::of(card).reserved(), min_radius, line_height, ring: f64::INFINITY })
}

impl Inked {
    /// One solve of the wheel in `(w, h)` inside `pad` (left, right, top, bottom): the largest wheel
    /// its ink leaves room for. A label with an on-fill ink is drawn inside its wedge where its whole box fits there
    /// at the solved radius, and is an outside callout the wheel makes room for where it does not. Where exactly one
    /// such label has no room, the pie's table takes it over, else the slices show their percent on their wedges;
    /// where more than one has none, every label is an outside callout.
    ///
    /// An outside callout seats where its ink clears the seated ones', the largest wedge first: one that collides
    /// moves outward a line height at a time, up to `SEAT_PUSHES` times, and the wheel is solved anew around it.
    /// One with no seat is left out, and its slice is `dropped` for the pie's table to name.
    fn fit(&self, size: (f64, f64), pad: (f64, f64, f64, f64)) -> Result<Solved, Unsolved> {
        let mut pushes = vec![0; self.placed.len()];
        loop {
            let seated = self.seated(&pushes);
            let mut solved = seated.fit_once(size, pad)?;
            let Some(collider) = seated.collider(&solved.wheel, &solved.placed) else {
                solved.dropped.extend(self.placed.iter().zip(&pushes).filter(|(_, &pushed)| pushed > SEAT_PUSHES).map(|(label, _)| label.slice));
                solved.dropped.sort_unstable();
                return Ok(solved);
            };
            pushes[self.placed.iter().position(|label| label.slice == collider).expect("a collider is one of the labels")] += 1;
        }
    }

    /// These labels moved outward by `pushes` line heights, those pushed past `SEAT_PUSHES` left out.
    fn seated(&self, pushes: &[usize]) -> Inked {
        let mut seated = Inked { placed: Vec::new(), callouts: Vec::new(), insideable: Vec::new(), ..self.clone() };
        for (at, &pushed) in pushes.iter().enumerate().filter(|(_, &pushed)| pushed <= SEAT_PUSHES) {
            let mut label = self.placed[at].clone();
            label.offset += pushed as f64 * self.line_height;
            seated.callouts.push(Callout { offset: label.offset, ..self.callouts[at] });
            seated.placed.push(label);
            seated.insideable.push(self.insideable[at]);
        }
        seated
    }

    /// The slice of the first outside label, the largest wedge first, whose ink touches a seated label's.
    fn collider(&self, wheel: &radial_fit::Wheel, placed: &[Placed]) -> Option<usize> {
        let mut outside: Vec<&Placed> = placed.iter().filter(|label| label.inside.is_none()).collect();
        outside.sort_by(|a, b| (b.end - b.start).total_cmp(&(a.end - a.start)));
        let mut seats: Vec<Ink> = Vec::new();
        for label in outside {
            let (reach, rise) = (wheel.cx + label.mid.sin() * (wheel.r + label.offset), wheel.cy - label.mid.cos() * (wheel.r + label.offset));
            let (x1, x2) = if label.mid.sin() >= 0.0 { (reach, reach + label.max_w) } else { (reach - label.max_w, reach) };
            let ink = Ink { x1, y1: rise + label.ink_y.0, x2, y2: rise + label.ink_y.1 };
            if seats.iter().any(|seat| ink.x1 < seat.x2 + SEAT_GAP_PX && seat.x1 < ink.x2 + SEAT_GAP_PX && ink.y1 < seat.y2 + SEAT_GAP_PX && seat.y1 < ink.y2 + SEAT_GAP_PX) {
                return Some(label.slice);
            }
            seats.push(ink);
        }
        None
    }

    /// One solve of the wheel with the labels where they stand, none moved.
    fn fit_once(&self, (w, h): (f64, f64), pad: (f64, f64, f64, f64)) -> Result<Solved, Unsolved> {
        let plot = Ink { x1: pad.0, y1: pad.2, x2: w - pad.1, y2: h - pad.3 };
        let cap = ((plot.x2 - plot.x1).min(plot.y2 - plot.y1) / 2.0 * OUTER_FRACTION).min(self.ring);
        let solved = |(wheel, placed): (radial_fit::Wheel, Vec<Placed>), dropped: Vec<usize>| Solved { dropped, wheel, min_radius: self.min_radius, placed, center: self.center.clone(), plot };
        let mixed = self.cascade(plot, cap, self.insideable.clone(), None)?;
        let misfits: Vec<usize> = (0..self.placed.len()).filter(|&i| self.insideable[i] && mixed.1[i].inside.is_none()).collect();
        let [misfit] = misfits[..] else {
            return match misfits.is_empty() {
                true => Ok(solved(mixed, Vec::new())),
                false => Ok(solved(self.cascade(plot, cap, vec![false; self.placed.len()], None)?, Vec::new())),
            };
        };
        if self.tabled {
            return Ok(solved(self.cascade(plot, cap, self.insideable.clone(), Some(misfit))?, vec![self.placed[misfit].slice]));
        }
        let wheel = self.wheel(plot, cap, &self.insideable)?;
        match self.percents_on(&wheel, self.placed[misfit].slice) {
            Some(placed) => Ok(solved((wheel, placed), Vec::new())),
            None => Ok(solved(self.cascade(plot, cap, vec![false; self.placed.len()], None)?, Vec::new())),
        }
    }

    /// The wheel the labels not drawn inside leave room for.
    fn wheel(&self, plot: Ink, cap: f64, inside: &[bool]) -> Result<radial_fit::Wheel, Unsolved> {
        let outside: Vec<Callout> = self.callouts.iter().zip(inside).filter(|(_, inside)| !**inside).map(|(callout, _)| *callout).collect();
        radial_fit::solve(plot, cap, self.stroke_w, &outside, &self.centered).map_err(|e| match e {
            SolveError::NoRoom(why) => Unsolved::NoRoom(format!("pie: {why} in a {}\u{00d7}{} chart box", shown(plot.x2 - plot.x1), shown(plot.y2 - plot.y1))),
            SolveError::Inconsistent(why) => Unsolved::Failed(diag::err_internal(format!("pie: {why}"))),
        })
    }

    /// The wheel and labels where each label in `inside` is drawn on its wedge if it fits there and outside if not,
    /// leaving out the `dropped` label; a label moves outside only, so the solve repeats at most once per label.
    fn cascade(&self, plot: Ink, cap: f64, mut inside: Vec<bool>, dropped: Option<usize>) -> Result<(radial_fit::Wheel, Vec<Placed>), Unsolved> {
        for _ in 0..=self.placed.len() {
            let drawn: Vec<bool> = inside.iter().enumerate().map(|(i, &inside)| inside || Some(i) == dropped).collect();
            let wheel = self.wheel(plot, cap, &drawn)?;
            let mut placed = Vec::new();
            let mut moved = false;
            for (i, label) in self.placed.iter().enumerate().filter(|(i, _)| Some(*i) != dropped) {
                let mut label = label.clone();
                if inside[i] {
                    label.inside = fit_inside(&label, wheel.r);
                    if label.inside.is_none() {
                        inside[i] = false;
                        moved = true;
                    }
                }
                placed.push(label);
            }
            if !moved {
                return Ok((wheel, placed));
            }
        }
        Err(Unsolved::Failed(diag::err_internal("a pie's labels moved outside more times than it has labels")))
    }

    /// Every slice with room on its wedge at `wheel`'s radius shows its whole label, else its percent, except that
    /// no slice shows more than every larger slice does: the largest labels go first. The `misfit` must show its
    /// percent; none when it cannot. A label with no on-fill ink stays an outside callout.
    fn percents_on(&self, wheel: &radial_fit::Wheel, misfit: usize) -> Option<Vec<Placed>> {
        let mut shown: Vec<(f64, Show)> = Vec::new();
        let mut placed: Vec<Placed> = self.placed.iter().zip(&self.insideable).filter(|(_, inside)| !**inside).map(|(label, _)| label.clone()).collect();
        let mut by_size: Vec<&Placed> = self.percents.iter().collect();
        by_size.sort_by(|a, b| (b.end - b.start).total_cmp(&(a.end - a.start)));
        let drawn = |label: &Placed| fit_inside(label, wheel.r).map(|t| Placed { inside: Some(t), ..label.clone() });
        for percent in by_size {
            let size = percent.end - percent.start;
            let ceiling = shown.iter().filter(|(larger, _)| *larger > size + TIE_RADIANS).map(|(_, show)| *show).min().unwrap_or(Show::Label);
            let whole = self.placed.iter().find(|label| label.slice == percent.slice).filter(|_| ceiling == Show::Label).and_then(drawn);
            let (show, form) = match (whole, drawn(percent).filter(|_| ceiling >= Show::Percent)) {
                (Some(whole), _) => (Show::Label, Some(whole)),
                (None, Some(percent)) => (Show::Percent, Some(percent)),
                (None, None) => (Show::Nothing, None),
            };
            shown.push((size, show));
            placed.extend(form);
        }
        placed.sort_by_key(|label| label.slice);
        placed.iter().any(|label| label.slice == misfit).then_some(placed)
    }
}

/// What a slice shows on its wedge, least to most.
#[derive(Clone, Copy, PartialEq, PartialOrd, Eq, Ord)]
enum Show {
    Nothing,
    Percent,
    Label,
}

/// The radius along `label`'s wedge's mid-angle where it has the most room at wheel radius `r`, if it has enough.
fn fit_inside(label: &Placed, r: f64) -> Option<f64> {
    radial_fit::roomiest_anchor(Wedge { start: label.start, end: label.end, r }, (label.max_w / 2.0, label.block / 2.0), label.gap)
}

/// The radius `align` lets a wheel draw at most.
fn ring_cap(align: &Align) -> f64 {
    align.ring.unwrap_or(f64::INFINITY)
}

/// One solve of the wheel in `(w, h)` inside `pad`: [`inked`] then [`Inked::fit`].
fn solve(card: &PieCard, book: &FontBook, size: (f64, f64), pad: (f64, f64, f64, f64), parts: Parts, omit: &[usize], ring: f64) -> Result<Solved, Unsolved> {
    Inked { ring, ..inked(card, book, parts, omit).map_err(Unsolved::Failed)? }.fit(size, pad)
}

/// The least height a wheel fits at, found from a `start` that may not: `fits` only gets easier as
/// the height grows. `None` when no height fits (the box is too narrow for the ink).
fn least_height(fits: impl Fn(f64) -> Result<bool, Diagnostic>, start: f64) -> Result<Option<f64>, Diagnostic> {
    /// Doublings from `start` before a box is called too narrow at any height.
    const MAX_DOUBLINGS: u32 = 40;
    let mut fitting = start.max(1.0);
    for _ in 0..MAX_DOUBLINGS {
        if fits(fitting)? {
            // A wheel fits no box of no height, so `0` is a box it does not.
            let mut cramped = 0.0;
            for _ in 0..64 {
                let mid = (cramped + fitting) / 2.0;
                if fits(mid)? {
                    fitting = mid;
                } else {
                    cramped = mid;
                }
            }
            return Ok(Some(fitting));
        }
        fitting *= 2.0;
    }
    Ok(None)
}

/// What a pie's wedges fill with: each slice's paint (a rule's color, else its slot's hue or motif), over
/// the plan that holds the tiles they define.
struct Paints {
    plan: PatternPlan,
    wedges: Vec<Paint>,
}

fn paints(card: &PieCard) -> Result<Paints, Diagnostic> {
    let pie = card.pie;
    let plan = match &pie.pattern {
        Some(pattern) => PatternPlan::new(card.chart_id, Some(pattern.clone()), &pie.canvas)?,
        None => PatternPlan::default(),
    };
    // The slices take the ladder by size, the largest on its first step; ties keep their order.
    let mut by_size: Vec<usize> = (0..pie.slices.len()).collect();
    by_size.sort_by(|&a, &b| pie.slices[b].value.abs().total_cmp(&pie.slices[a].value.abs()));
    let mut rungs = vec![0; by_size.len()];
    for (rung, &at) in by_size.iter().enumerate() {
        rungs[at] = rung;
    }
    let wedges = pie
        .slices
        .iter()
        .zip(rungs)
        .map(|(slice, rung)| match &slice.patch.fill {
            Some(color) => Ok(Paint::Color(color.clone())),
            None => plan.category(Some(&slice.category), slice.slot, rung, pie.slices.len(), &slice.fill),
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(Paints { plan, wedges })
}

/// The title block a wheel framed in `width` takes the top of the padding for, and the padding
/// the wheel then sits in.
struct Framed {
    title: Option<ChartTitle>,
    title_at: (f64, f64),
    pad: (f64, f64, f64, f64),
}

fn framed(card: &PieCard, book: &FontBook, tier: f64, width: f64, pad: (f64, f64, f64, f64)) -> Result<Framed, Diagnostic> {
    // The title takes the top of the card's padding box, in the mode guard's solve as in the drawn one.
    let title = chart_title(card.chart_id, card.pie.title.as_deref().unwrap_or_default(), card.pie.subtitle.as_deref(), card.cut, card.placed, &card.placed.charts.title, tier, width - pad.0 - pad.1, book)?;
    let title_h = title.as_ref().map_or(0.0, |t| t.band.height());
    Ok(Framed { title, title_at: (pad.0, pad.2), pad: (pad.0, pad.1, pad.2 + title_h, pad.3) })
}

/// `plan_attachment`'s `column_width` over the strings a column is measured at, at the table's body
/// weight: the share and name columns' cells (a null name measures as nothing), the value column's `value_widths`.
fn column_width<'t>(face: &PieFace, book: &FontBook, texts: impl IntoIterator<Item = std::borrow::Cow<'t, str>>, floor: f64, pad: f64) -> Result<f64, Diagnostic> {
    let mut widest = 0.0_f64;
    for text in texts {
        widest = widest.max(face.width(book, &text)?);
    }
    Ok(floor.max((widest + pad * 2.0 + 3.0).ceil()))
}

fn cell_texts(column: &TableColumn) -> impl Iterator<Item = std::borrow::Cow<'_, str>> {
    column.cells.iter().map(|cell| match cell {
        TableCell::Null => "".into(),
        cell => cell.text(),
    })
}

/// `attachment_for` and `plan_attachment`: the table measured into `width`, where it sits
/// (`choose_table_placement`: beside the wheel when the region it leaves stays wide, else under it) and
/// the width the wheel gets. The table's header is hidden, paging off and its row stripe
/// null: a wedge legend is a key, not a dense data table.
fn attach(card: &PieCard, book: &FontBook, listed: &PieTable, width: f64, card_pad: (f64, f64, f64, f64)) -> Result<Attached, Diagnostic> {
    let authored = card.pie.table_position;
    // An error the synthetic table raises is the pie's own, with the table's as its cause; a refusal or an engine bug says what it says.
    let rekeyed = |error: Diagnostic| if error.code == diagnostic::codes::ERR_ENGINE_REFUSED.id || error.code == diagnostic::codes::ERR_INTERNAL.id { error } else { error.rekeyed(card.chart_id) };
    let mut style = TableChartStyle::clone(&card.placed.charts.table);
    style.header.visible = false;
    style.pagination.enabled = false;
    style.row.stripe = None;
    let faces = TableFaces::of(&style, card.placed, None, None, width, &listed.table.pins).map_err(rekeyed)?;
    let font = &style.font;
    let face = PieFace::of(font.family.as_str(), font.size, &font.weight, font.style.as_str() == "italic", "", &font.features);
    let pad = style.column_layout.cell_padding;
    let mut table = listed.table.clone();
    let [swatch, share, name, value] = table.columns.as_mut_slice() else {
        return Err(diag::err_internal("a pie's attached table holds a swatch, share, name and value column"));
    };
    // The swatch column is a constant (`swatch_width = 24`); the others fit their widest measured text.
    swatch.width = Some(ColumnWidth::Pixels(SWATCH_COLUMN_PX));
    // A patterned wedge's row shows the wedge's own key, as a legend entry does.
    let wedges = paints(card)?.wedges;
    for (cell, &slice) in swatch.cells.iter_mut().zip(&listed.slices) {
        if let Some(paint @ Paint::Pattern(_)) = wedges.get(slice) {
            *cell = TableCell::Text(paint.swatch("none", 0.0).fill);
        }
    }
    share.width = Some(ColumnWidth::Pixels(column_width(&face, book, cell_texts(share), SHARE_COLUMN_FLOOR, pad)?));
    let name_natural = column_width(&face, book, cell_texts(name), NAME_COLUMN_FLOOR, pad)?;
    name.width = Some(ColumnWidth::Pixels(name_natural));
    value.width = Some(ColumnWidth::Pixels(column_width(&face, book, listed.value_widths.iter().map(|text| text.as_str().into()), VALUE_COLUMN_FLOOR, pad)?));
    let natural: f64 = table.columns.iter().filter_map(|column| match column.width {
        Some(ColumnWidth::Pixels(pixels)) => Some(pixels),
        _ => None,
    }).sum();
    let region = width - natural - ATTACHED_TABLE_GAP;
    let beside = region >= BESIDE_MIN_FRACTION * width && region >= BESIDE_MIN_PX;
    // `choose_table_placement`: a top or bottom edge as authored; none, beside the wheel when it fits, else under;
    // a side edge as authored when it fits. An authored side that does not fit is placed under, and
    // `WARN-LEGEND-POSITION-WIDTH-FALLBACK` names it (`overridden_edge`).
    let overridden = authored.edge.filter(|edge| matches!(edge, LegendEdge::Left | LegendEdge::Right) && !beside);
    let placement = match (authored.edge, beside) {
        (Some(LegendEdge::Top), _) => Placement::Top,
        (Some(LegendEdge::Bottom), _) => Placement::Bottom,
        (None, true) => Placement::Right,
        (None, false) => Placement::Bottom,
        (Some(LegendEdge::Left), true) => Placement::Left,
        (Some(LegendEdge::Right), true) => Placement::Right,
        (Some(LegendEdge::Left | LegendEdge::Right), false) => Placement::Bottom,
    };
    let (pad_l, pad_r, pad_t, _) = card_pad;
    let (wheel_width, table_width) = match placement {
        Placement::Left | Placement::Right => (region.min(BESIDE_MAX_WHEEL_PX), natural),
        Placement::Top | Placement::Bottom => (width, natural.min(width - pad_l)),
    };
    // Under or over the wheel the table starts at the left padding, so what the card leaves from there is the ceiling: the name column takes what the other three leave and wraps.
    if natural > table_width {
        table.columns[2].width = Some(ColumnWidth::Pixels((table_width - (natural - name_natural)).max(2.0 * pad)));
    }
    // `decide_table_align`: authored, else the center.
    let align = authored.align.unwrap_or(LegendAlign::Center);
    // The synthetic table is a chart cell of its own, `<id>__attached_table`, which names its scroll panes and clip.
    let attached_id = format!("{}__attached_table", card.chart_id);
    let laid = TableCard { context: card.context, table: &table, style: &style, faces: &faces, cell: Some(Cell { id: &attached_id, placement: card.placement, padding: (0.0, 0.0, 0.0, 0.0) }) }.layout(&Constraints::natural(table_width), book).map_err(rekeyed)?;
    let table_height = laid.extent()?.height;
    let heading = listed.heading.as_ref().map(|text| Heading { text: text.clone(), size: faces.body.size, family: faces.body.family.clone(), weight: faces.header.weight.attr(), color: faces.body.color.clone() });
    let block = heading.as_ref().map_or(0.0, |heading| heading.size + 2.0 + HYBRID_HEADING_GAP);
    let height = table_height + block;
    // A table above the wheel adds its height and the gap to the wheel's view (`placement == "top"`).
    let wheel_height = card.placed.charts.plot.continuous_height + if placement == Placement::Top { height + ATTACHED_TABLE_GAP } else { 0.0 };
    // A table above the wheel lands below the title block, which the shifted wheel clears (`top_table_y`); one
    // below it once the wheel is solved.
    let table_y = match placement {
        Placement::Top => pad_t + chart_title(card.chart_id, card.pie.title.as_deref().unwrap_or_default(), card.pie.subtitle.as_deref(), card.cut, card.placed, &card.placed.charts.title, card.title_width, wheel_width - card_pad.0 - card_pad.1, book)?.map_or(0.0, |title| title.metrics.height()),
        _ => 0.0,
    };
    let wheel_at = ((width - wheel_width) / 2.0, 0.0);
    Ok(Attached { placement, listed: listed.slices.clone(), height, laid: laid.nodes, table_width, wheel_width, wheel_height, align, wheel_at, table_at: (0.0, table_y), across: (width, pad_l, pad_r), heading, overridden })
}

/// A table pie is given no `cols` row title shift: it stays out of the title band.
fn refuse_shift(chart_id: &str, shift: TitleShift) -> Result<(), Diagnostic> {
    if shift != TitleShift::default() {
        return Err(diag::err_internal(format!("the table pie {chart_id} is given a title shift, but a table pie stays out of the title band")));
    }
    Ok(())
}

impl PieCard<'_> {
    /// `WARN-PIE-SIZED-MODE-MISSES-GUARD`: a labeled mode decided in one
    /// box and drawn in the `card` box keeps its mode, and its wheel `r` there sits below `WHEEL_DOMINANCE_MIN_RATIO` of the bare
    /// wheel in the whole card. A diagnostic never fails the render it describes: a card whose bare wheel finds no room reports nothing.
    fn sized_mode_warning(&self, book: &FontBook, mode: &'static str, r: f64, card: (f64, f64), pad: (f64, f64, f64, f64), cap: f64) -> Option<Diagnostic> {
        let free = solve(self, book, card, pad, BARE, &[], cap).ok()?;
        let ratio = r / free.wheel.r;
        (ratio < WHEEL_DOMINANCE_MIN_RATIO).then(|| diag::warn_pie_sized_mode_misses_guard(self.chart_id, mode, ratio, WHEEL_DOMINANCE_MIN_RATIO))
    }

    /// [`Self::sized_mode_warning`] for a hybrid pie, whose canvas is its own and which the slot `(w, slot)` it is drawn in never fills.
    pub fn hybrid_sized_mode_warning(&self, book: &FontBook, decisions: &PieDecisions, (w, slot): (f64, f64), shift: TitleShift) -> Result<Option<Diagnostic>, Diagnostic> {
        let PieDecisions::Hybrid(attached) = decisions else { return Ok(None) };
        let whole = framed(self, book, self.title_width, w, self.pad)?;
        let (plan, _) = self.tabled(book, attached, LABELED, shift, Height::Natural, &Align::default())?;
        Ok(self.sized_mode_warning(book, "hybrid", plan.r, (w, slot), whole.pad, f64::INFINITY))
    }

    /// The frame a wheel beside, above or under `attached` is drawn in, for a card `w` wide.
    fn table_frame(&self, book: &FontBook, attached: &Attached) -> Result<Framed, Diagnostic> {
        let pad = self.pad;
        // The wheel under a table above it starts below it: the top padding grows by the table's room (`bump_padding_top`).
        let room = if attached.placement == Placement::Top { attached.height + ATTACHED_TABLE_GAP } else { 0.0 };
        // A title above the table stays put while the wheel's plot moves down (`shift_vega_payload`, `title_dy` 0).
        let (padded, lift) = TitleShift { title_dy: 0.0, body_dy: room }.padded(pad);
        let mut frame = framed(self, book, self.title_width, attached.wheel_width, padded)?;
        frame.title_at.1 -= lift;
        Ok(frame)
    }

    /// The pie in the mode the size stage chooses (`pie_layout_classified`), decided in the box
    /// `mode_height` tall under a card `w` wide, which a `cols` row's `shift` has not reached (the size
    /// stage decides the mode before shifts are assigned). A labeled mode (`Pie::labeled`) stands only if
    /// its wheel keeps `WHEEL_DOMINANCE_MIN_RATIO` of the bare wheel's radius and its hole holds the center
    /// total, however narrow its table leaves the wheel box; otherwise the pie is the full table, which
    /// always stands. A bare pie (a hidden key) is the wheel whatever the box holds.
    fn decide(&self, book: &FontBook, w: f64, mode_height: f64, whole: &Framed, shift: TitleShift) -> Result<PieDecisions, Diagnostic> {
        let solve = |size: (f64, f64), frame: &Framed, parts: Parts, omit: &[usize]| match solve(self, book, size, frame.pad, parts, omit, f64::INFINITY) {
            Ok(solved) => Ok(Ok(solved)),
            Err(Unsolved::NoRoom(why)) => Ok(Err(why)),
            Err(Unsolved::Failed(e)) => Err(e),
        };
        let sized = (w, mode_height);
        let free = solve(sized, whole, BARE, &[])?.map_err(Diagnostic::refused)?;
        let stands = |ink: &Solved| ink.wheel.r >= WHEEL_DOMINANCE_MIN_RATIO * free.wheel.r && ink.min_radius.is_none_or(|min| ink.wheel.r >= min);
        // A wheel beside, above or under its table, drawn in the box the table leaves it.
        let beside = |listed: &Listed, parts: Parts| -> Result<Result<(Attached, Solved), String>, Diagnostic> {
            refuse_shift(self.chart_id, shift)?;
            let attached = attach(self, book, listed.as_ref().map_err(Clone::clone)?, w, self.pad)?;
            let frame = self.table_frame(book, &attached)?;
            Ok(solve((attached.wheel_width, attached.wheel_height), &frame, parts, &attached.listed)?.map(|solved| (attached, solved)))
        };
        match &self.pie.labeled {
            PieLabeled::Bare => return Ok(PieDecisions::Direct),
            PieLabeled::None => {}
            labeled @ (PieLabeled::Direct | PieLabeled::Hybrid(_)) => {
                let small: Vec<usize> = match labeled {
                    PieLabeled::Hybrid(small) => Listed::as_ref(small).map_err(Clone::clone)?.slices.clone(),
                    _ => Vec::new(),
                };
                // The wheel with every label and no table: the pie stands as it is if every slice carries a label (none is
                // too small to see) and each label has its seat.
                let wheel = solve(sized, whole, LABELED, &[])?;
                let labeled_all = small.iter().all(|&i| self.pie.slices[i].label.is_some());
                if labeled_all && wheel.as_ref().is_ok_and(|ink| ink.dropped.is_empty() && stands(ink)) {
                    return Ok(PieDecisions::Direct);
                }
                // Else the table names the unseated slices and every small one: the small slices are named together,
                // all on the wheel or all in the table. The wheel beside the table draws the other labels. A slice once
                // listed stays listed and off the wheel, so each slice is named once and the table only grows.
                let mut listed = [small.as_slice(), wheel.as_ref().map_or(&[][..], |ink| ink.dropped.as_slice())].concat();
                for _ in 0..self.pie.slices.len() {
                    listed.sort_unstable();
                    listed.dedup();
                    if listed.is_empty() {
                        break;
                    }
                    let Ok((attached, ink)) = beside(&Ok(self.listing(&listed)?), LABELED)? else { break };
                    if !ink.dropped.is_empty() {
                        listed.extend(&ink.dropped);
                    } else if stands(&ink) {
                        return Ok(PieDecisions::Hybrid(attached));
                    } else {
                        break;
                    }
                }
            }
        }
        let (attached, _) = beside(&self.pie.full, NO_LABELS)?.map_err(Diagnostic::refused)?;
        Ok(PieDecisions::Full(attached))
    }

    /// The full table cut to the rows of `slices` (ascending), under the heading of the slices the wheel does not label.
    fn listing(&self, slices: &[usize]) -> Result<PieTable, Diagnostic> {
        let mut table = self.pie.full.as_ref().map_err(Clone::clone)?.clone();
        for column in &mut table.table.columns {
            column.cells = slices.iter().map(|&i| column.cells[i].clone()).collect();
            column.paint = slices.iter().map(|&i| column.paint[i].clone()).collect();
            if !column.flaws.is_empty() {
                column.flaws = slices.iter().map(|&i| column.flaws[i].clone()).collect();
            }
        }
        table.table.row_roles = slices.iter().map(|&i| table.table.row_roles[i]).collect();
        table.value_widths = slices.iter().map(|&i| table.value_widths[i].clone()).collect();
        table.heading = Some(self.pie.listing_heading.clone());
        table.slices = slices.to_vec();
        Ok(table)
    }

    /// The labeled wheel in a card `w` wide and `height` tall, which a `cols` row's `shift` moves: the
    /// top padding grows by `body_dy`, the title moves by `body_dy` less the whole pixels
    /// `round(body_dy - title_dy)` the title-to-wheel gap takes, and the wheel's box by all of
    /// `body_dy`. Its `min_height` is the least the wheel and its ink fit.
    fn direct<'a>(&self, book: &FontBook, w: f64, shift: TitleShift, natural: f64, height: Height, align: &Align) -> Result<(Plan<'a>, f64), Diagnostic> {
        let pad = self.pad;
        let (padded, lift) = shift.padded(pad);
        let mut frame = framed(self, book, self.title_width, w, padded)?;
        frame.title_at.1 -= lift;
        let ink = Inked { ring: ring_cap(align), ..inked(self, book, LABELED, &[])? };
        // A direct pie names every slice on the wheel: a height that leaves a label without its seat does not fit.
        let fits = |h: f64| match ink.fit((w, h), frame.pad) {
            Ok(solved) => Ok(solved.dropped.is_empty()),
            Err(Unsolved::NoRoom(_)) => Ok(false),
            Err(Unsolved::Failed(e)) => Err(e),
        };
        let start = match height {
            Height::Fill(filled) => filled.max(natural),
            Height::Natural => natural,
        };
        let Some(min_height) = least_height(fits, start)? else {
            return Err(match ink.fit((w, start), frame.pad) {
                Err(Unsolved::NoRoom(why)) => diag::err_chart_slot_too_small(why),
                Err(Unsolved::Failed(e)) => e,
                Ok(_) => diag::err_internal("a pie that never fits at its least height fits at its start"),
            });
        };
        let h = height.resolve(self.chart_id, natural, min_height)?;
        let drawn = ink.fit((w, h), frame.pad).map_err(|unsolved| match unsolved {
            Unsolved::NoRoom(why) => diag::err_chart_slot_too_small(why),
            Unsolved::Failed(e) => e,
        })?;
        if !drawn.dropped.is_empty() {
            return Err(diag::err_internal(format!("a direct pie drawn {h} tall leaves slices {:?} unnamed", drawn.dropped)));
        }
        Ok((wheel_plan(self, drawn, frame, None, h, align), min_height))
    }

    /// The wheel beside, above or under `attached`: a table pie composes its own canvas, so its
    /// `min_height` is its height, and a `Fill` below or above it is an internal error.
    fn tabled<'a>(&self, book: &FontBook, attached: &'a Attached, parts: Parts, shift: TitleShift, height: Height, align: &Align) -> Result<(Plan<'a>, f64), Diagnostic> {
        refuse_shift(self.chart_id, shift)?;
        let frame = self.table_frame(book, attached)?;
        let solved = match solve(self, book, (attached.wheel_width, attached.wheel_height), frame.pad, parts, &attached.listed, ring_cap(align)) {
            Ok(solved) => solved,
            Err(Unsolved::NoRoom(why)) => return Err(diag::err_chart_slot_too_small(why)),
            Err(Unsolved::Failed(e)) => return Err(e),
        };
        let mut plan = wheel_plan(self, solved, frame, Some(attached), 0.0, align);
        if let Some(authored) = attached.overridden {
            plan.diagnostics.push(crate::plot::legend::width_fallback_warning(self.chart_id, crate::plot::legend::authored_edge(authored), "bottom"));
        }
        height.resolve(self.chart_id, plan.height, plan.height)?;
        if let Height::Fill(filled) = height {
            if filled > plan.height {
                return Err(diag::err_internal(format!("the table pie {} is asked to fill {filled} but composes its own canvas {} tall", self.chart_id, plan.height)));
            }
        }
        let min_height = plan.height;
        Ok((plan, min_height))
    }

    /// A pie over no rows: its title and the shared "No results" card in a card `w` wide and `height`
    /// tall, at least tall enough for the padding and the title.
    fn no_results(&self, empty: &EmptyCard, book: &FontBook, w: f64, whole: Framed, natural: f64, height: Height) -> Result<(Plan<'static>, f64), Diagnostic> {
        let pad = self.pad;
        let min_height = whole.pad.2 + pad.3;
        let h = height.resolve(self.chart_id, natural, min_height)?;
        // `no_results::render`: the plot box is the card inside its padding and under the title.
        let area = Rect { x: pad.0, y: whole.pad.2, width: w - pad.0 - pad.1, height: h - whole.pad.2 - pad.3 };
        let filters = empty.empty.filters.as_deref().map(|line| (&self.placed.charts.title.base.subtitle.font, line));
        let no_results = crate::plot::empty::body(&empty.headline, filters, area, book)?;
        let diagnostics = whole.title.as_ref().map_or_else(Vec::new, |title| title.diagnostics.clone());
        Ok((Plan { cx: 0.0, cy: 0.0, r: 0.0, labels: Vec::new(), title: whole.title, title_at: whole.title_at, attached: None, height: h, data_box: area, wheel_at: (0.0, 0.0), table_at: (0.0, 0.0), wheel: None, no_results, diagnostics }, min_height))
    }
}

impl Family for PieCard<'_> {
    type Decisions = PieDecisions;

    /// The pie in the mode the natural pass decides in the size stage's box (`PieBoxes::mode`); a later
    /// pass takes it from `frozen`. A wheel alone is drawn at the natural height `PieBoxes::natural` or
    /// the `Fill` height, at least its `min_height`. A table pie composes its own canvas, the wheel at the
    /// theme's plot height beside, above or under the table: that is its natural height and its
    /// `min_height`, and a taller `Fill` leaves it that height, as the board's slot sizes it. The
    /// `band` is the `cols` row's title shift (`title_shift.rs::shift_vega_payload`); a shift with no
    /// title to move is an internal error and a table pie takes none. The `align` is honored in none of
    /// its fields.
    fn layout(&self, c: &Constraints<PieDecisions>, book: &FontBook) -> Result<Layout<PieDecisions>, Diagnostic> {
        Align { ring: None, center_x: None, center_y: None, ..c.align.clone() }.refuse_unhonored("a pie")?;
        let (w, shift) = (c.width, c.band.unwrap_or_default());
        let boxes = (self.boxes)(w)?;
        let whole = framed(self, book, self.title_width, w, self.pad)?;
        if let Some(empty) = &self.pie.empty {
            let (plan, min_height) = self.no_results(empty, book, w, whole, boxes.natural, c.height)?;
            let (root, data_box, title, diagnostics) = drawn(self, plan, w, book)?;
            return Layout::boxed(vec![root], |_| data_box, min_height, title, PieDecisions::Empty, diagnostics);
        }
        if shift != TitleShift::default() && whole.title.is_none() {
            return Err(diag::err_internal(format!("the pie {} is given a title shift with no title block to move", self.chart_id)));
        }
        let decisions = match &c.frozen {
            Some(frozen) => frozen.clone(),
            None => self.decide(book, w, boxes.mode, &whole, shift)?,
        };
        let (mut plan, min_height) = match &decisions {
            PieDecisions::Direct => self.direct(book, w, shift, boxes.natural, c.height, &c.align)?,
            PieDecisions::Hybrid(attached) => self.tabled(book, attached, LABELED, shift, c.height, &c.align)?,
            PieDecisions::Full(attached) => self.tabled(book, attached, NO_LABELS, shift, c.height, &c.align)?,
            PieDecisions::Empty => return Err(diag::err_internal(format!("the pie {} has rows but is frozen as empty", self.chart_id))),
        };
        // A wheel pie drawn in a box other than the one it was decided in keeps its mode, never re-decided; its wheel there may sit
        // below the dominance floor, which is reported, not corrected (`PieCard::sized_mode_warning`).
        if let (PieDecisions::Direct, Height::Fill(filled)) = (&decisions, c.height) {
            // The bare wheel is solved in the same shifted padding the drawn wheel is (`direct`).
            let (padded, _) = shift.padded(self.pad);
            let shifted = framed(self, book, self.title_width, w, padded)?;
            plan.diagnostics.extend(self.sized_mode_warning(book, "direct", plan.r, (w, filled), shifted.pad, ring_cap(&c.align)));
        }
        let wheel = plan.wheel;
        let (root, data_box, title, diagnostics) = drawn(self, plan, w, book)?;
        Ok(Layout { wheel, ..Layout::boxed(vec![root], |_| data_box, min_height, title, decisions, diagnostics)? })
    }
}

/// The plan drawn as the chart's one root `<svg>` `w` wide, with the boxes its layout returns:
/// the `data_box` is the plot the wheel is fitted in, in the root's coordinates; the title's metrics,
/// which a table pie has none of (it stays out of a `cols` row's title band); the warnings.
fn drawn(card: &PieCard, plan: Plan, w: f64, book: &FontBook) -> Result<(Node, Rect, Option<TitleMetrics>, Vec<Diagnostic>), Diagnostic> {
    let root = draw(card, &plan, (w, plan.height), book)?;
    let data_box = match plan.attached {
        Some(_) => Rect { x: plan.data_box.x + plan.wheel_at.0, y: plan.data_box.y + plan.wheel_at.1, ..plan.data_box },
        None => plan.data_box,
    };
    let title = plan.title.as_ref().filter(|_| plan.attached.is_none()).map(|title| title.metrics);
    Ok((root, data_box, title, plan.diagnostics))
}

/// `compose`'s `beside`: where the wheel's center and a table beside it (on the `right`, else the
/// left) sit across a canvas `w` wide inside its `pad` (left, right). The wheel centers in the
/// canvas and the table sits the gap past the wheel's farther ink reach (`ink`: left, right of the
/// center), so the two sides mirror. A table that would cross the padding stops there and takes
/// the wheel along, but never past the wheel's far ink: on a card too tight for both, the gap
/// shrinks. `to` moves the center, the table with it, as far as the padding holds them: the reach returned.
fn beside(right: bool, w: f64, pad: (f64, f64), table_w: f64, ink: (f64, f64), to: Option<f64>) -> (Reach, f64) {
    let gap = SIDE_TABLE_INK_GAP;
    // Solved for a right table; a left one is its mirror image.
    let solve = |(pad_far, pad_table): (f64, f64), (near, far): (f64, f64), to: Option<f64>| {
        let half = near.max(far);
        let edge = w - pad_table - table_w - gap;
        let at = if w / 2.0 + half > edge { (edge - half).max(pad_far + far) } else { w / 2.0 };
        let reach = Reach { at, least: at.min(pad_far + far), most: at.max(edge - half) };
        let x = to.map_or(at, |to| to.clamp(reach.least, reach.most));
        (reach, x, (x + half + gap).min(w - pad_table - table_w))
    };
    if right {
        let (reach, x, table_x) = solve(pad, (ink.1, ink.0), to);
        (Reach { at: x, ..reach }, table_x)
    } else {
        let (reach, x, table_x) = solve((pad.1, pad.0), ink, to.map(|to| w - to));
        (Reach { at: w - x, least: w - reach.most, most: w - reach.least }, w - table_x - table_w)
    }
}

/// The wheel solved in its frame as a plan; a table pie's height is what the wheel and table stack to
/// (`compose`): the table under the wheel (the gap between), or beside it aligned down the wheel's
/// ink box. A side table that would ride above the plot's top, into the title, stays there and the
/// wheel moves down to align on it. Beside the wheel the wheel centers in the card and the table
/// sits the gap past its ink (the slice labels' offset places them), so the sides mirror; a table
/// that would cross the card's padding stops there and takes the wheel along. The title stays on
/// the card's own corner.
fn wheel_plan<'a>(card: &PieCard, solved: Solved, mut frame: Framed, attached: Option<&'a Attached>, h: f64, to: &Align) -> Plan<'a> {
    let wheel = &solved.wheel;
    let mut diagnostics = frame.title.as_ref().map_or_else(Vec::new, |title| title.diagnostics.clone());
    // `WARN-PIE-TOTAL-EXCEEDS-INNER-RADIUS`: the total is drawn over the ring, measured on the hole the wheel draws.
    if let (Some(ink), Some(center)) = (&solved.center, &card.pie.center) {
        let hole_diameter = 2.0 * wheel.r * card.pie.hole;
        if hole_diameter > 0.0 && ink.value_w > hole_diameter {
            diagnostics.push(diag::warn_pie_total_exceeds_inner_radius(card.chart_id, center.value.as_str(), ink.value_w, hole_diameter, solved.plot.x2 - solved.plot.x1, solved.plot.y2 - solved.plot.y1));
        }
    }
    // The box the whole wheel consumes around its center: the disk, the slice labels and the center
    // total (left, right, top, bottom). A table aligns on it, not on the disk.
    let total = solved.center.as_ref().map_or(0.0, |center| center.value_w.max(center.caption_w.unwrap_or(0.0)) / 2.0);
    let ink = solved.placed.iter().filter(|placed| placed.inside.is_none()).fold((wheel.r.max(total), wheel.r.max(total), wheel.r, wheel.r), |(left, right, top, bottom), placed| {
        let (reach, rise) = (placed.mid.sin() * (wheel.r + placed.offset), -placed.mid.cos() * (wheel.r + placed.offset));
        let (top, bottom) = (top.max(-(rise + placed.ink_y.0)), bottom.max(rise + placed.ink_y.1));
        if reach >= 0.0 { (left, right.max(reach + placed.max_w), top, bottom) } else { (left.max(placed.max_w - reach), right, top, bottom) }
    });
    // The center moves toward the line its row or column shares, as far as the plot holds the ink box. A table beside the
    // wheel places the pair off the center (`beside`), and one that would ride above the plot holds the wheel at `floor`
    // or under it.
    let floor = match attached {
        Some(a) if matches!(a.placement, Placement::Left | Placement::Right) => {
            frame.pad.2 + match a.align {
                LegendAlign::Start => ink.2,
                LegendAlign::Center => a.height / 2.0 - (ink.3 - ink.2) / 2.0,
                LegendAlign::End => a.height - ink.3,
            }
        }
        _ => f64::NEG_INFINITY,
    };
    let (highest, lowest) = (wheel.cy.min(solved.plot.y1 + ink.2), wheel.cy.max(solved.plot.y2 - ink.3));
    let y = Reach { at: wheel.cy.max(floor), least: highest.max(floor), most: lowest.max(floor) };
    let across_card = |a: &Attached, to| {
        let (width, pad_l, pad_r) = a.across;
        beside(a.placement == Placement::Right, width, (pad_l, pad_r), a.table_width, (ink.0, ink.1), to)
    };
    let (x, cx) = match attached {
        Some(a) if matches!(a.placement, Placement::Left | Placement::Right) => (across_card(a, None).0, wheel.cx),
        _ => {
            let left = attached.map_or(0.0, |a| a.wheel_at.0);
            let (least, most) = (wheel.cx.min(solved.plot.x1 + ink.0), wheel.cx.max(solved.plot.x2 - ink.1));
            let cx = to.center_x.map_or(wheel.cx, |to| (to - left).clamp(least, most));
            (Reach { at: left + cx, least: left + least, most: left + most }, cx)
        }
    };
    let ring = crate::family::Ring { r: wheel.r, x, y };
    let wheel = radial_fit::Wheel { cx, cy: to.center_y.map_or(wheel.cy, |to| to.clamp(highest, lowest)), ..*wheel };
    let wheel = &wheel;
    // Above or below the wheel the table aligns across the ink box, inside the card's padding.
    let across = |a: &Attached| {
        let (width, pad_l, pad_r) = a.across;
        let cx = a.wheel_at.0 + wheel.cx;
        match a.align {
            LegendAlign::Start => cx - ink.0,
            LegendAlign::Center => cx + (ink.1 - ink.0) / 2.0 - a.table_width / 2.0,
            LegendAlign::End => cx + ink.1 - a.table_width,
        }
        .min(width - pad_r - a.table_width)
        .max(pad_l)
    };
    let (mut wheel_at, mut table_at) = attached.map_or(((0.0, 0.0), (0.0, 0.0)), |a| (a.wheel_at, a.table_at));
    let height = match attached {
        None => h,
        Some(a) if a.placement == Placement::Bottom => {
            table_at = (across(a), a.wheel_height + ATTACHED_TABLE_GAP);
            a.wheel_height + ATTACHED_TABLE_GAP + a.height
        }
        Some(a) if a.placement == Placement::Top => {
            table_at.0 = across(a);
            a.wheel_height
        }
        Some(a) => {
            let table_y = match a.align {
                LegendAlign::Start => wheel.cy - ink.2,
                LegendAlign::Center => wheel.cy + (ink.3 - ink.2) / 2.0 - a.height / 2.0,
                LegendAlign::End => wheel.cy + ink.3 - a.height,
            };
            let wheel_y = (frame.pad.2 - table_y).max(0.0);
            let (center, table_x) = across_card(a, to.center_x);
            wheel_at = (center.at - wheel.cx, wheel_y);
            table_at = (table_x, table_y + wheel_y);
            (wheel_y + a.wheel_height).max(table_y + wheel_y + a.height)
        }
    };
    if attached.is_some() {
        frame.title_at = (frame.title_at.0 - wheel_at.0, frame.title_at.1 - wheel_at.1);
    }
    Plan { cx: wheel.cx, cy: wheel.cy, r: wheel.r, labels: solved.placed, title: frame.title, title_at: frame.title_at, attached, height, data_box: Rect { x: solved.plot.x1, y: solved.plot.y1, width: solved.plot.x2 - solved.plot.x1, height: solved.plot.y2 - solved.plot.y1 }, wheel_at, table_at, wheel: Some(ring), no_results: Vec::new(), diagnostics }
}

/// The chart's root `<svg class="marks">`: the background, the wheel, the center total and the
/// slice labels, in `(w, h)`. A table pie is the wheel (`wheel_nodes` in the box the table leaves
/// it) and the table, in `w` by `Plan::height`.
fn draw(card: &PieCard, plan: &Plan, size: (f64, f64), book: &FontBook) -> Result<Node, Diagnostic> {
    settled(|| draw_once(card, plan, size, book))
}

fn draw_once(card: &PieCard, plan: &Plan, (w, h): (f64, f64), book: &FontBook) -> Result<Node, Diagnostic> {
    let Some(attached) = plan.attached else {
        let wheel = wheel_nodes(card, plan, (w, h), book)?;
        // `render_vega_spec`'s placeholder arm: the whole drawing faded under the overlay, in the board's font.
        let body = match card.pie.faded {
            true => {
                let placeholder = &card.placed.placeholder;
                let family = placeholder.overlay.font.family.as_str();
                let overlay = crate::placeholder::overlay(placeholder, None, family)?;
                crate::placeholder::faded(wheel, (w, h), &overlay, book).map_err(diag::err_internal)?
            }
            false => wheel,
        };
        return Ok(root(w, h, body));
    };
    let wheel = Node::group(Role::Chrome, Attrs::new(), wheel_nodes(card, plan, (attached.wheel_width, attached.wheel_height), book)?);
    let mut table_nodes = attached.laid.clone();
    if let Some(heading) = &attached.heading {
        let block = heading.size + 2.0 + HYBRID_HEADING_GAP;
        let text = crate::text::plain(
            book,
            Role::Title,
            (0.0, heading.size * 0.8),
            Attrs::new().set("font-family", heading.family.as_str()).num("font-size", heading.size).set("font-weight", heading.weight.as_str()).set("fill", heading.color.as_str()),
            heading.text.as_str(),
        )
        .map_err(diag::err_internal)?;
        let table = Node::group(Role::Chrome, Attrs::new(), table_nodes).translate(0.0, block);
        table_nodes = vec![Node::new(Role::Chrome, Attrs::new(), Shape::Svg { extent: Extent { width: attached.table_width, height: attached.height }, children: vec![text, table] })];
    }
    let table = Node::group(Role::Chrome, Attrs::new(), table_nodes);
    Ok(root(w, plan.height, vec![wheel.translate(plan.wheel_at.0, plan.wheel_at.1), table.translate(plan.table_at.0, plan.table_at.1)]))
}

/// A card's `<svg class="marks">` of `(w, h)`, the only root of the chart's nodes.
fn root(w: f64, h: f64, children: Vec<Node>) -> Node {
    Node::new(Role::Chrome, Attrs::new().set("class", "marks"), Shape::Svg { extent: Extent { width: w, height: h }, children })
}

/// The selection the chart's `?name={{ color }}` link makes over its variable; none when it links nowhere else.
fn selection(pie: &Pie) -> Selection {
    let Some(link) = &pie.link else { return Selection::default() };
    let recede = || Ok::<_, Infallible>(link.recede_contrast.map(|contrast| Recede::new(&pie.canvas, contrast)));
    let Ok(selection) = Selection::of(Some(&link.template), &[("color", "color")], pie.magnitude_colored, |_| Ok(link.held.clone()), recede);
    selection
}

/// What a receded wedge mixes: its fill, and its outline only where a rule drew one of its own (the canvas
/// outline is the knockout's, cut from the wedge before it is drawn).
fn wedge_paints(patch: &SlicePatch) -> &'static [&'static str] {
    if patch.stroke.is_some() { &["fill", "stroke"] } else { &["fill"] }
}

/// The wheel's nodes in a `(w, h)` box: its background, the wedges, the center total and the slice labels.
fn wheel_nodes(card: &PieCard, plan: &Plan, (w, h): (f64, f64), book: &FontBook) -> Result<Vec<Node>, Diagnostic> {
    let internal = |e: String| diag::err_internal(e);
    let (pie_, style) = (card.pie, card.style);
    let selection = selection(pie_);
    let recede_of = |bound: &bind::bound::PieSlice| selection.recede_of(bound.href.as_ref().map(Href::as_str));
    let mut nodes = vec![Node::rect(Role::Chrome, (0.0, 0.0, w, h), Attrs::new().set("fill", pie_.background.as_str()))];
    if let Some(title) = &plan.title {
        nodes.extend(title.nodes(plan.title_at, &card.placed.charts.title));
    }
    if pie_.empty.is_some() {
        nodes.extend(plan.no_results.iter().cloned());
        return Ok(nodes);
    }
    let faces = faces(card);
    let themed = SliceStroke::of(card);
    let (radius, inner) = (plan.r, plan.r * pie_.hole);
    let slice = &style.marks.slice;
    let thetas: Vec<f64> = pie_.slices.iter().map(|s| s.value).collect();
    let slices = pie(&thetas, 0.0, std::f64::consts::TAU, slice.gap);
    let paints = paints(card)?;
    let mut wedges = Vec::with_capacity(slices.len());
    for wedge in &slices {
        let arc = Arc {
            inner_radius: inner,
            outer_radius: radius,
            corner_radius: slice.corner_radius,
            pad_radius: None,
            start_angle: wedge.start_angle,
            end_angle: wedge.end_angle,
            pad_angle: wedge.pad_angle,
        };
        let bound = &pie_.slices[wedge.index];
        let patch = &bound.patch;
        // The wedge's short side: its radial depth, or its arc at the mid radius.
        let short_side = (radius - inner).min((wedge.end_angle - wedge.start_angle).abs() * (radius + inner) / 2.0);
        let mark = paints.wedges[wedge.index].for_mark(short_side, "none", 0.0);
        // A patterned wedge parts from its neighbors by the same themed canvas gap a plain one does (its
        // stroke is knocked out below), then draws its ink line just inside that gap.
        let gap = (themed.color.is_some() || themed.width.is_some() || patch.stroke.is_some() || patch.stroke_width.is_some()).then(|| {
            (
                patch.stroke.as_deref().or(themed.color.as_deref()).unwrap_or("none"),
                patch.stroke_width.or(themed.width).unwrap_or(1.0),
                themed.join.as_deref().unwrap_or("miter"),
            )
        });
        let mut attrs = Attrs::new().set("fill", mark.fill.as_str());
        if let Some(ink) = &mark.ink {
            attrs = attrs.set("data-dbt-ink", ink.as_str());
        }
        match (&mark.ink, gap) {
            (_, Some((color, width, join))) => attrs = attrs.set("stroke", color).num("stroke-width", width).set("stroke-linejoin", join),
            (None, None) => attrs = attrs.set("stroke", "none").num("stroke-width", 1.0).set("stroke-linejoin", "miter"),
            (Some(_), None) => {}
        }
        let opacity = patch.opacity.or(match slice.opacity {
            Engine::Value(opacity) => Some(opacity),
            Engine::Rule(_) => None,
        });
        if let Some(opacity) = opacity {
            attrs = attrs.num("opacity", opacity);
        }
        let attrs = attrs.extend(aria_attrs(Some(&bound.aria), ItemRole::ArcMark).map_err(internal)?);
        let role = Role::Mark { layer: 0, series: None, datum: Some(wedge.index) };
        let outline = scene_path(&arc.path());
        let path = Node::path(role, outline.clone(), attrs);
        wedges.push(mark_group("arc", "layer_0_marks", vec![linked_receded(bound.href.as_ref(), pie_.link_open, recede_of(bound), wedge_paints(&bound.patch), path)]).map_err(internal)?);
        if mark.ink.is_some() {
            // A stroke of no color knocks nothing out, so it leaves no gap for the ink line to sit beside.
            let gap_w = gap.filter(|(color, ..)| *color != "none").map_or(0.0, |(_, width, _)| width);
            let id = format!("{}-rim{}", placed_scope(card.chart_id, card.placement), wedge.index);
            wedges.extend(inner_rule_nodes(&id, outline, &mark.stroke, gap_w, mark.edge_w));
        }
    }
    let knocked = knock_out(wedges, &pie_.canvas, "ko0", &placed_scope(card.chart_id, card.placement), (-radius, -radius, 2.0 * radius, 2.0 * radius));
    nodes.push(Node::group(Role::Chrome, Attrs::new(), knocked.marks).translate(plan.cx, plan.cy));

    if let Some(center) = &pie_.center {
        // `row_number === 1`: the total's texts take the first row's link.
        let href = pie_.slices.first().and_then(|slice| slice.href.as_ref());
        let value_y = plan.cy + baseline_shift("bottom", faces.value.size);
        let value = crate::text::plain(book, Role::Label, (plan.cx, value_y), faces.value.attrs("middle"), center.value.as_str()).map_err(internal)?;
        nodes.push(hidden_mark_group("text", "layer_1_marks", vec![linked_receded(href, pie_.link_open, None, &[], value)]));
        if let Some(text) = &center.caption {
            let caption_y = plan.cy + baseline_shift("top", faces.caption.size);
            let caption = crate::text::plain(book, Role::Label, (plan.cx, caption_y), faces.caption.attrs("middle"), text.as_str()).map_err(internal)?;
            nodes.push(hidden_mark_group("text", "layer_2_marks", vec![linked_receded(href, pie_.link_open, None, &[], caption)]));
        }
    }

    let labels = &slice.labels;
    // Where a label stands: its anchor, its anchoring, its ink and its box.
    let stands = |placed: &Placed| -> Result<(f64, f64, &'static str, String, Ink), Diagnostic> {
        let (top, right) = (placed.mid.cos() >= 0.0, placed.mid.sin() >= 0.0);
        let lines = placed.lines.len() as f64;
        let (x, y, anchor, ink) = match placed.inside {
            Some(t) => {
                let Some(on_fill) = &placed.on_fill else { return Err(diag::err_internal("a label drawn inside its wedge has an on-fill ink")) };
                (plan.cx + placed.mid.sin() * t, plan.cy - placed.mid.cos() * t - placed.block / 2.0, "middle", on_fill.clone())
            }
            None => (
                plan.cx + placed.mid.sin() * (radius + placed.offset),
                plan.cy - placed.mid.cos() * (radius + placed.offset) + if top { -(lines * labels.line_height) } else { 0.0 },
                if right { "start" } else { "end" },
                placed.ink.clone(),
            ),
        };
        let (x1, x2) = match anchor {
            "middle" => (x - placed.max_w / 2.0, x + placed.max_w / 2.0),
            "start" => (x, x + placed.max_w),
            _ => (x - placed.max_w, x),
        };
        Ok((x, y, anchor, ink, Ink { x1, y1: y, x2, y2: y + placed.block }))
    };
    let text = |placed: &Placed, (x, y, anchor, ink): (f64, f64, &str, String), owned: Attrs| -> Result<Node, Diagnostic> {
        let tspans = placed
            .lines
            .iter()
            .enumerate()
            .map(|(i, line)| Run::Tspan {
                x: Some(x),
                y: None,
                dx: None,
                dy: Some(if i == 0 { 0.0 } else { labels.line_height }),
                attrs: Attrs::new(),
                runs: vec![Run::Chars(Chars::new(line.as_str(), Escape::Attr))],
            })
            .collect();
        let weight = placed.weight.clone().map_or_else(|| faces.label.weight.clone(), Weight::Css);
        let face = PieFace { color: ink, weight, ..faces.label.clone() };
        crate::text::node(book, Role::Label, (x, y + baseline_shift("top", faces.label.size)), face.attrs(anchor).extend(owned), tspans).map_err(internal)
    };
    let mut resting = Vec::with_capacity(plan.labels.len());
    for placed in &plan.labels {
        let bound = &pie_.slices[placed.slice];
        let (x, y, anchor, ink, at) = stands(placed)?;
        resting.push(at);
        let owned = aria_attrs(Some(&bound.aria), ItemRole::TextMark).map_err(internal)?.extend(crate::contract::owner_attrs(Some(&bound.aria)));
        let node = text(placed, (x, y, anchor, ink), owned)?;
        nodes.push(mark_group("text", "layer_3_marks", vec![linked_receded(bound.href.as_ref(), pie_.link_open, recede_of(bound), &["fill"], node)]).map_err(internal)?);
    }
    // A label that gains its value on hover draws that form hidden where it stands, if it seats there: on its wedge where it
    // drew there, else inside the card and clear of every other label. One that cannot seat draws nothing, and names what the
    // label leaves unsaid for the box to hold.
    for (index, placed) in plan.labels.iter().enumerate() {
        let bound = &pie_.slices[placed.slice];
        let Some((hovered, unsaid)) = bound.label.as_ref().and_then(|label| label.hovered.clone()) else { continue };
        let mut max_w = 0.0_f64;
        for line in &hovered {
            max_w = max_w.max(faces.label.width(book, line)?);
        }
        let block = labels.font.size + (hovered.len() as f64 - 1.0) * labels.line_height;
        let mut twin = Placed { lines: hovered, max_w, block, ..placed.clone() };
        // The first row is the value, which a seated twin says itself.
        let attrs = |seated: bool| Attrs::new().set("class", crate::plot::xray::WEDGE).set("data-dbt-on", bound.aria.as_str()).set("data-dbt-unsaid", unsaid[usize::from(seated)..].join("; ")).set("visibility", "hidden");
        if placed.inside.is_some() {
            twin.inside = fit_inside(&twin, radius);
            if twin.inside.is_none() {
                nodes.push(Node::group(Role::Xray, attrs(false), Vec::new()));
                continue;
            }
        }
        let (x, y, anchor, ink, at) = stands(&twin)?;
        let clear = |other: &Ink| at.x2 <= other.x1 || other.x2 <= at.x1 || at.y2 <= other.y1 || other.y2 <= at.y1;
        let seats = twin.inside.is_some() || (at.x1 >= 0.0 && at.x2 <= w && at.y1 >= 0.0 && at.y2 <= h && resting.iter().enumerate().all(|(other, ink)| other == index || clear(ink)));
        let drawn = if seats { vec![text(&twin, (x, y, anchor, ink), Attrs::new())?] } else { Vec::new() };
        nodes.push(Node::group(Role::Xray, attrs(seats), drawn));
    }
    if let Some(defs) = paints.plan.finish(true)? {
        nodes.insert(1, defs);
    }
    Ok(nodes)
}

#[cfg(test)]
mod tests {
    use super::beside;

    /// `compose`'s `beside` pins: a centered wheel the sides mirror around, and on a tight card the
    /// far ink kept inside it (700px, a 246px reach away from a left table: the center stops at 438).
    #[test]
    fn a_table_beside_the_wheel_mirrors_and_keeps_the_far_ink_in_the_card() {
        let (pad, ink) = ((16.0, 16.0), (156.0, 246.0));
        let placed = |right, w, ink, to| {
            let (center, table_x) = beside(right, w, pad, 200.0, ink, to);
            (center.at, table_x)
        };
        assert_eq!(placed(true, 1200.0, ink, None), (600.0, 870.0));
        assert_eq!(placed(false, 1200.0, ink, None), (600.0, 130.0));
        assert_eq!(placed(false, 700.0, ink, None), (438.0, 16.0));
        assert_eq!(placed(true, 700.0, (246.0, 156.0), None), (262.0, 484.0));
        // A column's center line moves the wheel and its table together, no further than the padding holds them.
        assert_eq!(placed(true, 1200.0, ink, Some(500.0)), (500.0, 770.0));
        assert_eq!(placed(false, 1200.0, ink, Some(700.0)), (700.0, 230.0));
        assert_eq!(placed(true, 1200.0, ink, Some(0.0)), (172.0, 442.0));
    }
}
