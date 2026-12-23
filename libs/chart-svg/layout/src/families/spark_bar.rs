//! A spark_bar: an optional title row, a label column, a proportional bar track per row and a
//! tabular count column. Its natural pass decides the card's width floor and each label's cut; a
//! later pass freezes them and draws in the height it is given, never below the card's natural one.
//!
//! The rules are cited at
//! each constant; the card's `<svg>` is part of the DOM contract and is emitted here.

use bind::bound::SparkBar;
use board_model::style::spark_bar::SparkBarChartStyle;
use board_model::style::style::Style;
use crate::family::{Constraints, Family, Layout};
use crate::placeholder::Overlay;
use bind::table_spark::signed_fraction;
use crate::title::TitleMetrics;
use diagnostic::{diag, Diagnostic};
use measure::shaped::FontBook;
use scene::{Attrs, Chars, Escape, Extent, Node, Role, Run, Shape};

use super::failed::{Face, Weight};
use crate::board::band::TitleShift;

/// spark_bar.rs:`TEXT_BASELINE_OFFSET`, `SIDE_PADDING`, `AVG_CHAR_WIDTH_PX`, `TABULAR_NUMS`.
const TEXT_BASELINE_OFFSET: f64 = 4.0;
const SIDE_PADDING: f64 = 4.0;
const AVG_CHAR_WIDTH_PX: f64 = 7.0;
const TABULAR_NUMS: &str = "font-variant-numeric: tabular-nums lining-nums;";
/// spark_bar.rs:`layout`. The bar area is never narrower than this.
const MIN_BAR_AREA: f64 = 20.0;
/// spark_bar.rs:`MORE_ROWS_OFFSET_Y`, `MORE_ROWS_BOTTOM_PADDING`: the "+N" note's baseline under the
/// last row, and the room under it.
const MORE_ROWS_OFFSET_Y: f64 = 12.0;
const MORE_ROWS_BOTTOM_PADDING: f64 = 8.0;
/// estimates.py:`SPARK_BAR_TITLE_HEIGHT_PX`, `SPARK_BAR_TITLE_BASELINE_Y_PX`: the title row's height
/// and its baseline, which are fixed rather than measured.
const TITLE_ROW: f64 = 24.0;
const TITLE_BASELINE: f64 = 16.0;

#[derive(Debug, Clone)]
pub struct SparkBarCard<'a> {
    /// The chart's public id, which a warning names.
    pub id: &'a str,
    pub spark: &'a SparkBar,
    pub heading: &'a Heading,
    pub style: &'a SparkBarChartStyle,
    pub face: &'a Face,
    /// The bar fill: [`fill_of`].
    pub fill: &'a str,
    /// The overlay a placeholder card draws faded under: [`overlay_of`].
    pub placeholder: Option<Overlay<'a>>,
}

/// The overlay of a spark_bar the host asked placeholders for (spark_bar.rs:`bind`'s `Placeholder`), in the
/// card's own font family and case.
pub fn overlay_of<'a>(spark: &SparkBar, placed: &'a Style, face: &'a Face) -> Result<Option<Overlay<'a>>, Diagnostic> {
    if !spark.faded {
        return Ok(None);
    }
    crate::placeholder::overlay(&placed.placeholder, Some(placed.charts.spark_bar.font.case.as_str()), face.family.as_str()).map(Some)
}

/// A spark_bar's title and subtitle above its rows (spark_bar.rs:`title_block`, `vertical`), in the
/// fixed title row.
#[derive(Debug, Clone, PartialEq)]
pub struct Heading {
    title: Option<TitleLine>,
    subtitle: Option<SubtitleLine>,
    /// The title's whole-pixel size, which a subtitle under it moves down by.
    title_size: f64,
}

#[derive(Debug, Clone, PartialEq)]
struct TitleLine {
    text: String,
    size: f64,
    weight: String,
    slant: String,
    family: String,
}

#[derive(Debug, Clone, PartialEq)]
struct SubtitleLine {
    text: String,
    size: f64,
    color: String,
    slant: Option<String>,
}

impl Heading {
    /// The `title` and `subtitle` as drawn (an empty one is none) of a chart whose slot is `width`
    /// wide. The title paints in `chart_title_spec`'s face at that width with the title slot's slant,
    /// cased as the board title is; the subtitle in `charts.spark_bar.subtitle.font`.
    pub fn of(title: Option<&str>, subtitle: Option<&str>, placed: &Style, width: f64) -> Result<Self, Diagnostic> {
        let (size, weight, family) = crate::title::chart_title_spec(placed, &placed.charts.title, width)?;
        let title = title
            .filter(|text| !text.is_empty())
            .map(|text| {
                // The board title's case, not the chart title slot's: the board style's
                // `title.font.case`.
                let text = display_text::case::apply_case(text, placed.title.font.case.as_str()).map_err(diag::err_internal)?;
                Ok::<_, Diagnostic>(TitleLine { text, size, weight: Weight::of(&weight).attr(), slant: placed.charts.title.font.style.as_str().to_string(), family })
            })
            .transpose()?;
        let subtitle = subtitle
            .filter(|text| !text.is_empty())
            .map(|text| {
                let unset = |leaf: &str| diag::err_internal(format!("the theme's `charts.spark_bar.subtitle.font.{leaf}` is unset"));
                let font = placed.charts.spark_bar.subtitle.font.as_ref().ok_or_else(|| unset("*"))?;
                Ok::<_, Diagnostic>(SubtitleLine {
                    text: display_text::case::apply_case(text, font.case.map_or("none", |case| case.as_str())).map_err(diag::err_internal)?,
                    size: font.size.ok_or_else(|| unset("size"))?,
                    color: font.color.as_ref().ok_or_else(|| unset("color"))?.as_str().to_string(),
                    slant: font.style.map(|slant| slant.as_str().to_string()),
                })
            })
            .transpose()?;
        Ok(Self { title, subtitle, title_size: size.trunc() })
    }

    /// The block's height before the shift: a row for a title or a subtitle, and a subtitle under a
    /// title adds the title's size.
    fn block(&self) -> f64 {
        match (&self.title, &self.subtitle) {
            (None, None) => 0.0,
            (Some(_), Some(_)) => TITLE_ROW + self.title_size,
            _ => TITLE_ROW,
        }
    }

    /// Where the rows start: under the block shifted by its row's band, at the top when there is none.
    fn top(&self, shift: TitleShift) -> f64 {
        if self.title.is_some() || self.subtitle.is_some() { self.block() + shift.body_dy } else { 0.0 }
    }

    /// A titled card's `(ascent, tail)` in its row's band from the card's top (`chart_title_metrics`); a subtitle alone keeps a card out of the band.
    pub fn band(&self) -> Option<(f64, f64)> {
        self.title.as_ref().map(|_| (TITLE_BASELINE, self.block() - TITLE_BASELINE))
    }

    fn nodes(&self, book: &FontBook, ink: &str, body_family: &str, shift: TitleShift) -> Result<Vec<Node>, Diagnostic> {
        let baseline = TITLE_BASELINE + shift.title_dy;
        let mut nodes = Vec::new();
        if let Some(title) = &self.title {
            let attrs = Attrs::new().num("font-size", title.size).quick("font-style", title.slant.as_str()).quick("font-weight", title.weight.as_str()).quick("fill", ink).quick("font-family", title.family.as_str()).quick("data-authored-kind", "title");
            nodes.push(text(book, Role::Title, (0.0, baseline), attrs, vec![Run::Chars(Chars::new(&title.text, Escape::Quick))])?);
        }
        if let Some(subtitle) = &self.subtitle {
            let at = if self.title.is_some() { baseline + self.title_size } else { baseline };
            let mut attrs = Attrs::new().num("font-size", subtitle.size);
            if let Some(slant) = &subtitle.slant {
                attrs = attrs.quick("font-style", slant.as_str());
            }
            let attrs = attrs.quick("fill", subtitle.color.as_str()).quick("font-family", body_family).quick("data-authored-kind", "subtitle");
            nodes.push(text(book, Role::Title, (0.0, at), attrs, vec![Run::Chars(Chars::new(&subtitle.text, Escape::Quick))])?);
        }
        Ok(nodes)
    }
}

/// The face every label and count paints in: the family's body font.
pub fn face_of(style: &SparkBarChartStyle) -> Face {
    let font = &style.font;
    Face { italic: font.style.as_str() == "italic", ..Face::of(font.family.as_str(), &font.features, font.size, &font.weight, font.color.as_str()) }
}

/// The bar fill: the chart's own color, else the first stop of the board's single-series palette.
pub fn fill_of(placed: &Style) -> Result<String, Diagnostic> {
    match &placed.charts.spark_bar.bar.color {
        Some(color) => Ok(color.as_str().to_string()),
        None => bind::single_series_ink(placed),
    }
}

/// What the natural pass decides and every later pass keeps: the card's width, floored at the style's
/// `min_width`, and each row's label as drawn, cut to its column.
#[derive(Debug, Clone, PartialEq)]
pub struct Decisions {
    width: f64,
    labels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct MoreNote {
    size: f64,
    color: String,
    slant: &'static str,
}

/// The height a spark_bar with no rows to measure is estimated at (`get_chart_content_height`):
/// `max_bars` rows and the padding under the last, under the title row when the chart is titled.
pub fn estimated_height(style: &SparkBarChartStyle, titled: bool) -> f64 {
    let body = f64::from(style.max_bars) * (style.bar.height + style.bar.padding) + style.bar.padding;
    if titled { body + TITLE_ROW } else { body }
}

/// spark_bar.rs:`vertical`: the title block shifted by its row's `shift`, the rows and the padding under
/// the last, or, for a chart cut to `max_bars`, the "+N" note's baseline under the rows and the room
/// under it. The row's shift is added to the block even when the card has no title.
pub fn natural_height(spark: &SparkBar, heading: &Heading, style: &SparkBarChartStyle, shift: TitleShift) -> f64 {
    let bars = spark.rows.len() as f64 * (style.bar.height + style.bar.padding);
    if spark.more > 0 { heading.top(shift) + bars + MORE_ROWS_OFFSET_Y + MORE_ROWS_BOTTOM_PADDING } else { heading.block() + shift.body_dy + bars + style.bar.padding }
}

/// spark_bar.rs:`layout`: a label is cut by character count, not measured, to two characters
/// short of the column's count followed by "...".
fn cut_label(label: &str, max_chars: usize) -> Option<String> {
    (label.chars().count() > max_chars).then(|| format!("{}...", label.chars().take(max_chars.saturating_sub(2)).collect::<String>()))
}

/// The "+N" note's slot: the theme binds its size, color and slant.
fn more_note(style: &SparkBarChartStyle) -> Result<MoreNote, Diagnostic> {
    let unset = |leaf: &str| diag::err_internal(format!("the theme's `charts.spark_bar.more_rows.font.{leaf}` is unset"));
    let font = style.more_rows.font.as_ref().ok_or_else(|| unset("*"))?;
    Ok(MoreNote {
        size: font.size.ok_or_else(|| unset("size"))?,
        color: font.color.as_ref().ok_or_else(|| unset("color"))?.as_str().to_string(),
        slant: font.style.ok_or_else(|| unset("style"))?.as_str(),
    })
}

/// The card at `width`: its floored width and the label column's cuts, with the warning a cut raises.
fn decide(card: &SparkBarCard, width: f64) -> (Decisions, Vec<Diagnostic>) {
    let style = card.style;
    // A cut is counted (and warned) whether or not the label column is drawn.
    let max_chars = (style.label.width / AVG_CHAR_WIDTH_PX) as usize;
    let mut truncated = 0;
    let labels = card.spark.rows.iter().map(|row| cut_label(&row.label, max_chars).inspect(|_| truncated += 1).unwrap_or_else(|| row.label.clone())).collect();
    let diagnostics = if truncated > 0 { vec![diag::warn_spark_label_truncated(card.id, truncated)] } else { Vec::new() };
    (Decisions { width: width.max(style.min_width), labels }, diagnostics)
}

fn text(book: &FontBook, role: Role, at: (f64, f64), attrs: Attrs, runs: Vec<Run>) -> Result<Node, Diagnostic> {
    crate::text::node(book, role, at, attrs, runs).map_err(diag::err_internal)
}

/// The card as nodes: its root `<svg>`, `height` tall. A chart cut to `max_bars` (`more`) is drawn at its
/// natural height whatever it is given (spark_bar.rs:`layout`: the note's bottom edge replaces the slot's).
fn draw(card: &SparkBarCard, decided: &Decisions, more: Option<MoreNote>, shift: TitleShift, height: f64, book: &FontBook) -> Result<Vec<Node>, Diagnostic> {
    let (style, face) = (card.style, card.face);
    let row_height = style.bar.height + style.bar.padding;
    // spark_bar.rs:`layout`: the row renderer takes `int(bar_height)`, and baselines derive from it.
    let bar_height = style.bar.height.trunc();
    let radius = |width: f64| crate::geom::bar_corner_radius(style.border.radius, bar_height, width);
    let rect = |role: Role, x: f64, y: f64, w: f64, fill: &str| {
        Node::new(role, Attrs::new().quick("fill", fill), Shape::Rect { x, y, w, h: bar_height, rx: radius(w) })
    };
    let left = if style.label.visible { style.label.width } else { SIDE_PADDING };
    let right = if style.count.visible { style.count.width } else { SIDE_PADDING };
    let bar_area = (decided.width - left - right).max(MIN_BAR_AREA);
    let (track_x, half) = (left.trunc(), bar_area / 2.0);
    let top = card.heading.top(shift);
    let mut nodes = card.heading.nodes(book, face.color.as_str(), face.family.as_str(), shift)?;
    for (i, (row, label)) in card.spark.rows.iter().zip(&decided.labels).enumerate() {
        let y = top + i as f64 * row_height;
        let (share, negative) = signed_fraction(row.value, card.spark.max_value, card.spark.signed);
        let (width, x) = match card.spark.signed {
            true => (share * half, track_x + if negative { half - share * half } else { half }),
            false => (share * bar_area, track_x),
        };
        let baseline = y + bar_height / 2.0 + TEXT_BASELINE_OFFSET;
        // A regular upright face is SVG's own default.
        let weight = Some(face.weight.attr()).filter(|weight| weight != "400");
        let ink = || Attrs::new().num("font-size", face.size).set_if(face.italic, "font-style", "italic").quick_some("font-weight", weight.as_deref()).quick("fill", face.color.as_str()).quick("font-family", face.family.as_str()).font_features(&face.features);
        if style.label.visible {
            let full = (*label != row.label).then(|| Run::Title(Chars::new(&row.label, Escape::Quick)));
            let runs = full.into_iter().chain([Run::Chars(Chars::new(label, Escape::Quick))]).collect();
            nodes.push(text(book, Role::Label, (0.0, baseline), ink(), runs)?);
        }
        nodes.push(rect(Role::Chrome, track_x, y, bar_area, style.bar.background.as_str()));
        if width > 0.0 {
            let mark = Role::Mark { layer: 0, series: None, datum: Some(i) };
            nodes.push(rect(mark, x, y, width, card.fill));
        }
        if let Some(count) = &row.count {
            let attrs = ink().quick("text-anchor", "end").quick("style", TABULAR_NUMS);
            nodes.push(text(book, Role::Label, (decided.width - SIDE_PADDING, baseline), attrs, vec![Run::Chars(Chars::new(count, Escape::Quick))])?);
        }
    }
    if let Some(note) = &more {
        let at = (decided.width / 2.0, top + card.spark.rows.len() as f64 * row_height + MORE_ROWS_OFFSET_Y);
        let attrs = Attrs::new().num("font-size", note.size).quick("fill", note.color.as_str()).quick("text-anchor", "middle").quick("font-style", note.slant).quick("font-family", face.family.as_str()).font_features(&face.features).quick("style", TABULAR_NUMS);
        nodes.push(text(book, Role::Label, at, attrs, vec![Run::Chars(Chars::new(format!("+{}", card.spark.more), Escape::Quick))])?);
    }
    let extent = Extent { width: decided.width, height };
    let children = match &card.placeholder {
        Some(overlay) => crate::placeholder::faded(nodes, (extent.width, extent.height), overlay, book).map_err(diag::err_internal)?,
        None => nodes,
    };
    Ok(vec![Node::new(Role::Chrome, Attrs::new(), Shape::Svg { extent, children })])
}

impl Family for SparkBarCard<'_> {
    type Decisions = Decisions;

    fn layout(&self, c: &Constraints<Decisions>, book: &FontBook) -> Result<Layout<Decisions>, Diagnostic> {
        c.align.refuse_unhonored("a spark_bar")?;
        let shift = c.band.unwrap_or_default();
        let (decided, diagnostics) = c.decided(|| Ok(decide(self, c.width)))?;
        let more = if self.spark.more > 0 { Some(more_note(self.style)?) } else { None };
        let natural = natural_height(self.spark, self.heading, self.style, shift);
        let height = c.height.resolve(self.id, natural, natural)?;
        let drawn = if more.is_some() { natural } else { height };
        let nodes = draw(self, &decided, more, shift, drawn, book)?;
        let title = self.heading.band().map(|(ascent, tail)| TitleMetrics { ascent, tail });
        Layout::card(nodes, natural, title, decided, diagnostics)
    }
}
