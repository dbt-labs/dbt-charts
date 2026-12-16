//! A chart's title block: its title and subtitle as they draw in the width the
//! card gives.

use board_model::facet::FontWeightValue;
use board_model::primitives::LineLimit;
use board_model::style::board::ChartTitleStyle;
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic};
use measure::fit::{fit_without_orphan, fit_lines};
use measure::shaped::{Font, FontBook};
use model_core::Engine;
use scene::{Attrs, Node, Role};

use crate::board::cut_marker::CutMarker;
use crate::facet::constants::VEGA_SUBTITLE_PADDING;
use crate::families::failed::Weight;
use crate::markdown_style::heading_ramp;
use crate::spacing::{self, Space, SpaceBox};
use crate::text::text_revealing_full_name;
use crate::tier::WidthTier;

/// An object title sits at this heading level before its width tier's offset
/// (`OBJECT_TITLE_ANCHOR_LEVEL`).
const OBJECT_TITLE_ANCHOR_LEVEL: i64 = 2;

/// The size, weight and family stack an object title of the chart `title` paints in at a card's
/// outer `width` (`chart_title_spec`): an authored size as `int(size)`, else the chart title
/// ramp (`style.fonts.chart_title.sizes`, apart from the headline's) at the tier's level; an authored weight, else the compact weight on a tiny card and the board
/// title's above; an authored family at every tier, else the board title's on a medium or wide card
/// and the chart font's below. `title` is the chart's walked title, or the board's for a family whose
/// title is not walked; `style` is the board's.
pub fn chart_title_spec(style: &Style, title: &ChartTitleStyle, width: f64) -> Result<(f64, FontWeightValue, String), Diagnostic> {
    let tier = WidthTier::of(width);
    let offset = match tier {
        WidthTier::Tiny => title.base.width_offsets.tiny,
        WidthTier::Narrow => title.base.width_offsets.narrow,
        WidthTier::Medium => title.base.width_offsets.medium,
        WidthTier::Wide => title.base.width_offsets.wide,
    };
    let size = match &title.font.size {
        Engine::Value(size) => size.trunc(),
        Engine::Rule(_) => {
            let sizes = heading_ramp(style, "chart_title")?;
            let level = (OBJECT_TITLE_ANCHOR_LEVEL + i64::from(offset)).clamp(1, sizes.len() as i64);
            sizes[(level - 1) as usize].trunc()
        }
    };
    // An authored weight wins at every tier; an `auto` one is the compact weight on a tiny card, else
    // the board title's (`style.title.font`, which the chart slot inherits). An `auto` family is the board title's too.
    let weight = match (tier, &title.font.weight) {
        (_, Engine::Value(weight)) => weight.clone(),
        (WidthTier::Tiny, Engine::Rule(_)) => title.base.compact_weight.clone(),
        (_, Engine::Rule(_)) => style.title.font.weight.clone(),
    };
    let family = match (tier, &title.font.family) {
        (_, Engine::Value(family)) => family.as_str().to_string(),
        (WidthTier::Medium | WidthTier::Wide, Engine::Rule(_)) => style.title.font.family.as_str().to_string(),
        (WidthTier::Tiny | WidthTier::Narrow, Engine::Rule(_)) => style.font.family.as_str().to_string(),
    };
    Ok((size, weight, family))
}

/// The width a chart needs to draw its title uncut on
/// one line, `chrome` included (the card padding on both sides and the family's own side padding); 0
/// when the title's `max_lines` does not limit it to one line. The title paints in `width`'s tier, and it
/// is measured as the pre-pass measures it, in the plain Inter face and in the painted
/// weight, taking the wider, and rounded up to a whole pixel.
pub fn one_line_title_width(style: &Style, slot: &ChartTitleStyle, title: &str, width: f64, chrome: f64, book: &FontBook) -> Result<f64, Diagnostic> {
    if !slot.base.max_lines.is_one_line() {
        return Ok(0.0);
    }
    let (size, weight, family) = chart_title_spec(style, slot, width)?;
    let title_features = tags(&slot.font.features);
    let cased = display_text::case::apply_case(title, slot.font.case.as_str()).map_err(diag::err_internal)?;
    let plain = book.raw_advance(&cased, &Font { family: "Inter Variable", size, weight: Some(400.0), italic: false, features: &[] }).map_err(diag::err_internal)?;
    let painted = book.weighted_advance(&cased, &painted_font(&family, &title_features, size, &weight, slot.font.style.as_str() == "italic")?).map_err(diag::err_internal)?;
    Ok(plain.max(painted).ceil() + chrome)
}

/// The gap between an object title's block and its body when `title.position.offset` is unset
/// (common.rs:`wrap_title_block`'s `unwrap_or(10.0)`).
const DEFAULT_TITLE_OFFSET: f64 = 10.0;

/// `title_ascent`'s ratio of a title's size to its first baseline (sizing.rs:`title_ascent`).
pub(crate) const TITLE_ASCENT_RATIO: f64 = 0.8;

/// A chart's title as it draws: its lines, its subtitle's, the bands they take and the face they
/// paint in.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartTitle {
    pub lines: Vec<String>,
    /// What each drawn line measures painted in the title's face: the width its text node's box spans.
    pub widths: Vec<f64>,
    /// The whole title when the lines cut it, which the last line's hover shows.
    pub cut: Option<String>,
    pub subtitle: Option<ChartSubtitle>,
    /// The block's top to the first baseline, and that baseline to the body, as the sizing
    /// has it (`vega_title_block`): one title line, one subtitle line. A `cols` row aligns by this.
    pub metrics: TitleMetrics,
    /// What the drawn block takes above the body: `metrics`, a line pitch for each line past the
    /// first of the title and of the subtitle, and Vega's `dy_quirk` terms.
    pub band: TitleMetrics,
    pub size: f64,
    pub weight: FontWeightValue,
    /// The family stack as it paints.
    pub family: String,
    /// The title slot's OpenType features.
    pub features: Vec<String>,
    /// The widest drawn line of the title and the subtitle.
    pub width: f64,
    /// The gap between the block and the body (`title.position.offset`).
    pub offset: f64,
    /// `WARN-CHART-TITLE-TRUNCATED` for the title and the subtitle a width cut.
    pub diagnostics: Vec<Diagnostic>,
    /// A cut chart's marker, the block's last row above the offset: `metrics` and `band` hold its height.
    pub marker: Option<CutMarker>,
}

/// A chart's subtitle lines and the face they paint in.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartSubtitle {
    pub lines: Vec<String>,
    /// What each drawn line measures painted in the subtitle's face.
    pub widths: Vec<f64>,
    /// The whole subtitle when the lines cut it.
    pub cut: Option<String>,
    pub size: f64,
    pub weight: FontWeightValue,
    pub family: String,
    pub features: Vec<String>,
}

/// How far a size's Vega text baseline (`round(0.79 * size)`) sits off its title ascent (`round(0.8 * size)`):
/// `vega_fit::TitleInk::dy_quirk`. It is 0 or -1: the title row sits `-dy_quirk` below the block's top, and the
/// drawn band takes it from the body's offset: `margin = ink_h + offset - dy_quirk`, where a subtitle adds its
/// own quirk less the title's to `ink_h`.
pub fn dy_quirk(size: f64) -> f64 {
    measure::baseline_shift("top", size) - (size * TITLE_ASCENT_RATIO).round()
}

impl ChartTitle {
    /// The block as Vega's title group inks it (`vega_fit::TitleInk`): what a facet composite stacks
    /// above its grid. With no title the subtitle is the block's only row.
    pub fn ink(&self) -> TitleInk {
        match (self.lines.len(), &self.subtitle) {
            (0, Some(sub)) => TitleInk::with_lines(sub.size, sub.lines.len(), self.offset, self.width),
            (lines, Some(sub)) => TitleInk::with_subtitle_lines(self.size, lines, sub.size, sub.lines.len(), self.offset, self.width, 0.0),
            (lines, None) => TitleInk::with_lines(self.size, lines, self.offset, self.width),
        }
    }

    /// Each title line with its baseline from the block's top.
    pub fn title_lines(&self) -> impl Iterator<Item = (&str, f64)> {
        let pitch = crate::text::line_height(self.size);
        self.lines.iter().enumerate().map(move |(i, line)| (line.as_str(), self.metrics.ascent + i as f64 * pitch))
    }

    /// Each subtitle line with its baseline from the block's top: the subtitle's first row starts
    /// `size + SUBTITLE_PADDING` under the last title row's top, or at the block's top when there is
    /// no title. The first row's top sits `ascent - baseline_shift` (0 or 1 px) below the block's top (Vega's
    /// `dy_quirk`, `vega_fit::TitleInk`), the leading row being the title, or the subtitle alone.
    pub fn subtitle_lines(&self) -> impl Iterator<Item = (&str, f64)> {
        let title_pitch = crate::text::line_height(self.size);
        let above = match self.lines.len() {
            0 => 0.0,
            n => (n - 1) as f64 * title_pitch + self.size + SUBTITLE_PADDING,
        };
        self.subtitle.iter().flat_map(move |sub| {
            let lead = if self.lines.is_empty() { sub.size } else { self.size };
            let first = above - dy_quirk(lead) + measure::baseline_shift("top", sub.size);
            sub.lines.iter().enumerate().map(move |(i, line)| (line.as_str(), first + i as f64 * crate::text::line_height(sub.size)))
        })
    }
}

impl ChartTitle {
    /// The gap between the block drawn from its top left `(x, top)` and the body under it, across `width`.
    pub fn offset_box(&self, (x, top): (f64, f64), width: f64) -> SpaceBox {
        SpaceBox { kind: Space::Gap, setting: "style.title.position.offset".to_string(), px: self.offset, rect: (x, top + self.band.height() - self.offset, width, self.offset) }
    }

    /// [`Self::offset_box`], recorded as the layout draws the block.
    pub fn record_offset(&self, at: (f64, f64), width: f64) {
        let SpaceBox { kind, setting, px, rect } = self.offset_box(at, width);
        spacing::record(kind, &setting, px, rect);
    }

    /// The block as text nodes from its top left `(x, top)`: the title's lines and the subtitle's, each
    /// face's ink and slant from the chart title slot `style`. The first line of each carries its
    /// `data-authored-kind`, stamped once per `role-title-text` group.
    pub fn nodes(&self, (x, top): (f64, f64), style: &ChartTitleStyle) -> Vec<Node> {
        let face = |family: &str, features: &[String], size: f64, weight: &FontWeightValue, slant: &str, color: &str| {
            Attrs::new()
                .vega("font-family", family)
                .font_features(features)
                .num("font-size", size)
                .set("font-style", if slant == "italic" { "italic" } else { "normal" })
                .set("font-weight", Weight::of(weight).attr())
                .set("fill", color)
        };
        let title = face(&self.family, &self.features, self.size, &self.weight, style.font.style.as_str(), style.font.color.as_str()).set("class", "role-title-text");
        let last = self.lines.len().saturating_sub(1);
        let lines = self.title_lines().zip(&self.widths).enumerate().map(|(i, ((text, baseline), width))| {
            let attrs = if i == 0 { title.clone().set("data-authored-kind", "title") } else { title.clone() };
            text_revealing_full_name(Role::Title, (x, top + baseline), attrs, (text, *width), self.size, self.cut.as_deref().filter(|_| i == last))
        });
        let sub = self.subtitle.as_ref().map(|sub| {
            let font = &style.base.subtitle.font;
            let attrs = face(&sub.family, &sub.features, sub.size, &sub.weight, font.style.as_str(), font.color.as_str()).set("class", "role-title-subtitle");
            let last = sub.lines.len().saturating_sub(1);
            self.subtitle_lines().zip(&sub.widths).enumerate().map(move |(i, ((text, baseline), width))| {
                let attrs = if i == 0 { attrs.clone().set("data-authored-kind", "subtitle") } else { attrs.clone() };
                text_revealing_full_name(Role::Title, (x, top + baseline), attrs, (text, *width), sub.size, sub.cut.as_deref().filter(|_| i == last))
            }).collect::<Vec<_>>()
        });
        let marker = self.marker.as_ref().map(|marker| marker.node((x, top + self.band.height() - self.offset - marker.height)));
        lines.chain(sub.into_iter().flatten()).chain(marker).collect()
    }
}

/// A chart's title at its card's outer `width`, in the `avail_w` the card's padding leaves: the one
/// place a family gets a title. The face is `chart_title_spec`'s, the case the chart title slot's,
/// the line limit `charts.title.max_lines`, and the gap under the text `title.position.offset`; the
/// subtitle (when non-empty) paints in `charts.title.subtitle`'s face and
/// line limit. The sizing block is the Vega-Lite title (title_shift.rs:`vega_title_block`):
/// the first baseline at `round(0.8 * size)`, the body `size` plus the subtitle's size and gap plus
/// `offset` under the top. With no title the subtitle is the block's only row: the first baseline at
/// `round(0.8 * subtitle size)` and the body that size plus `offset`, with no gap; each wrapped line past the first moves the body down by its size and 2 px
/// (`vega_fit::TitleInk::with_subtitle_lines`). The font's own ascent and descent (`title_block`)
/// only decide how the text wraps or is cut, which each `diagnostics` entry reports.
///
/// The wrap and the cut are one measure, in the face each line paints in at its painted size,
/// kerned: a line prints as many characters as fit its width and is never cut early (`clip` keeps the
/// longest prefix that fits, `truncate` the longest that fits with its ellipsis).
/// A `cut` chart's marker is the block's last row, under the subtitle and above the offset; with no text it is the
/// block's only row, with no offset under it.
/// `None` when neither the title nor the subtitle has text, or the title is blank in a wrapping mode, and no marker.
pub fn chart_title(chart_id: &str, text: &str, subtitle: Option<&str>, cut: Option<&CutMarker>, style: &Style, slot: &ChartTitleStyle, width: f64, avail_w: f64, book: &FontBook) -> Result<Option<ChartTitle>, Diagnostic> {
    Ok(titled((Law::Card, Measure::Painted), chart_id, (text, subtitle, cut), (style, slot), (width, avail_w), book)?.map(|(title, _)| title))
}

/// A facet's chart title, and the ink its root stacks above the grid. Vega draws a facet's title rows under their
/// `limit`: the wrap measures in Inter, the cut clips in the row's own face (`vega_title::wrap_title_block`), and
/// the block reserves each row's raw width capped at that limit, which the card law does not model.
pub fn facet_title(chart_id: &str, text: &str, subtitle: Option<&str>, cut: Option<&CutMarker>, style: &Style, slot: &ChartTitleStyle, width: f64, avail_w: f64, book: &FontBook) -> Result<Option<(ChartTitle, TitleInk)>, Diagnostic> {
    Ok(titled((Law::Facet, Measure::Painted), chart_id, (text, subtitle, cut), (style, slot), (width, avail_w), book)?.map(|(title, ink)| (title, ink.expect("the facet law inks every title"))))
}

/// A title over a support strip: the composed arm wraps and cuts it in plain Inter (`WRAP_MEASURE_FAMILY`) and
/// draws the lines that leaves unclipped in the painted face, so the band and the truncation warning follow the Inter measure.
pub fn strip_title(chart_id: &str, text: &str, subtitle: Option<&str>, cut: Option<&CutMarker>, style: &Style, slot: &ChartTitleStyle, width: f64, avail_w: f64, book: &FontBook) -> Result<Option<ChartTitle>, Diagnostic> {
    Ok(titled((Law::Card, Measure::PlainInter), chart_id, (text, subtitle, cut), (style, slot), (width, avail_w), book)?.map(|(title, _)| title))
}

/// The face a title's wrap and cut are measured in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Measure {
    /// The face each line paints in.
    Painted,
    /// Inter at its regular weight, whatever the title paints in.
    PlainInter,
}

/// Which law wraps and cuts a title: a card's, or a facet root's.
enum Law {
    Card,
    Facet,
}

fn titled((law, measure): (Law, Measure), chart_id: &str, (text, subtitle, cut): (&str, Option<&str>, Option<&CutMarker>), (style, slot): (&Style, &ChartTitleStyle), (width, avail_w): (f64, f64), book: &FontBook) -> Result<Option<(ChartTitle, Option<TitleInk>)>, Diagnostic> {
    let subtitle = subtitle.filter(|text| !text.is_empty());
    let (size, weight, family) = chart_title_spec(style, slot, width)?;
    let (title_features, sub_features) = (tags(&slot.font.features), tags(&slot.base.subtitle.font.features));
    let marker_only = || {
        cut.map(|marker| {
            let metrics = TitleMetrics { ascent: marker.baseline, tail: marker.height - marker.baseline };
            let ink = matches!(law, Law::Facet).then(|| TitleInk { ink_h: marker.height, dy_quirk: 0.0, offset: 0.0, width: 0.0 });
            let title = ChartTitle { lines: Vec::new(), widths: Vec::new(), cut: None, subtitle: None, metrics, band: metrics, size, weight: weight.clone(), family: family.clone(), features: title_features.clone(), width: 0.0, offset: 0.0, diagnostics: Vec::new(), marker: Some(marker.clone()) };
            (title, ink)
        })
    };
    if text.is_empty() && subtitle.is_none() {
        return Ok(marker_only());
    }
    let cased = display_text::case::apply_case(text, slot.font.case.as_str()).map_err(diag::err_internal)?;
    let face = |family, features, size, weight: &FontWeightValue, italic| match measure {
        Measure::Painted => painted_font(family, features, size, weight, italic),
        Measure::PlainInter => Ok(Font { family: "Inter Variable", size, weight: Some(400.0), italic: false, features: &[] }),
    };
    let title_font = face(&family, &title_features, size, &weight, slot.font.style.as_str() == "italic")?;
    let offset = slot.base.position.offset.unwrap_or(DEFAULT_TITLE_OFFSET);
    let fitted = TitleText { text: &cased, font: title_font, max_lines: slot.base.max_lines };
    let sub_face = &slot.base.subtitle;
    let sub_family = sub_face.font.family.as_str();
    let sub_italic = sub_face.font.style.as_str() == "italic";
    let sub_fitted = subtitle
        .map(|text| Ok::<_, Diagnostic>(TitleText { text, font: face(sub_family, &sub_features, sub_face.font.size, &sub_face.font.weight, sub_italic)?, max_lines: sub_face.max_lines }))
        .transpose()?;
    let fitted = (!text.is_empty()).then_some(fitted);
    let (title_rows, sub_rows, drawn_width, diagnostics, ink, (title_cut, sub_cut)) = match law {
        Law::Card => {
            let Some(block) = title_block(chart_id, fitted.as_ref(), sub_fitted.as_ref(), offset, avail_w, book).map_err(diag::err_internal)? else {
                return Ok(marker_only());
            };
            let cuts = (block.title_cut, block.subtitle_cut);
            (block.title.into_iter().map(|line| line.text).collect::<Vec<_>>(), block.subtitle.into_iter().map(|line| line.text).collect::<Vec<_>>(), block.width, block.diagnostics, None, cuts)
        }
        Law::Facet => {
            let face = |font: &measure::shaped::Font| crate::chrome::font::Font { family: Some(font.family.to_string()), features: font.features.iter().map(|tag| tag.to_string()).collect(), size: Some(font.size), ..crate::chrome::font::Font::default() };
            let vega = crate::chrome::title_style::TitleStyle {
                font: fitted.as_ref().map_or_else(Default::default, |title| face(&title.font)),
                position: Some(crate::chrome::title_style::TitlePosition { offset: Some(offset) }),
                subtitle: sub_fitted.as_ref().map(|sub| crate::chrome::title_style::SubtitleStyle { font: face(&sub.font), max_lines: Some(slot.base.subtitle.max_lines) }),
                max_lines: Some(slot.base.max_lines),
            };
            let cased_title = fitted.as_ref().map(|title| title.text);
            let block = crate::chrome::vega_title::wrap_title_block(cased_title, subtitle, Some(&vega), size, avail_w, book).map_err(diag::err_internal)?;
            let Some(ink) = block.ink else { return Ok(marker_only()) };
            let diagnostics = crate::chrome::vega_title::title_truncations(chart_id, (cased_title, block.title_truncated), (subtitle, block.subtitle_truncated));
            let width = ink.width;
            (block.title_lines, block.sub_lines, width, diagnostics, Some(ink), (block.title_truncated, block.subtitle_truncated))
        }
    };
    let (lines, sub_lines) = (title_rows.len(), sub_rows.len());
    // With no title the subtitle is the block's only row: it leads at its own size, with no gap above.
    let (lead, sub_block) = match (lines, &sub_fitted) {
        (0, _) => (sub_face.font.size, 0.0),
        (_, Some(_)) => (size, sub_face.font.size + SUBTITLE_PADDING),
        (_, None) => (size, 0.0),
    };
    let ascent = (lead * TITLE_ASCENT_RATIO).round_ties_even();
    let row = cut.map_or(0.0, |marker| marker.height);
    let metrics = TitleMetrics { ascent, tail: lead + sub_block + row + offset - ascent };
    let extra = lines.saturating_sub(1) as f64 * crate::text::line_height(size) + sub_lines.saturating_sub(1) as f64 * crate::text::line_height(sub_face.font.size);
    let body_quirk = -dy_quirk(lead) + if lines > 0 && sub_fitted.is_some() { dy_quirk(sub_face.font.size) - dy_quirk(size) } else { 0.0 };
    let painted = |rows: &[String], family: &str, features: &[String], size: f64, weight: &FontWeightValue, italic: bool| -> Result<Vec<f64>, Diagnostic> {
        let font = painted_font(family, features, size, weight, italic)?;
        rows.iter().map(|row| book.weighted_advance(row, &font).map_err(diag::err_internal)).collect()
    };
    let title_widths = painted(&title_rows, &family, &title_features, size, &weight, slot.font.style.as_str() == "italic")?;
    let sub_widths = painted(&sub_rows, sub_family, &sub_features, sub_face.font.size, &sub_face.font.weight, sub_italic)?;
    let subtitle = sub_fitted.as_ref().map(|sub| ChartSubtitle {
        lines: sub_rows,
        widths: sub_widths,
        cut: sub_cut.then(|| sub.text.to_string()),
        size: sub_face.font.size,
        weight: sub_face.font.weight.clone(),
        family: sub_family.to_string(),
        features: sub_features.clone(),
    });
    Ok(Some((ChartTitle {
        lines: title_rows,
        widths: title_widths,
        cut: title_cut.then(|| cased.clone()),
        subtitle,
        metrics,
        band: TitleMetrics { ascent, tail: metrics.tail + extra + body_quirk },
        size,
        weight,
        family,
        features: title_features.clone(),
        width: drawn_width,
        offset,
        diagnostics,
        marker: cut.cloned(),
    }, ink.map(|ink| TitleInk { ink_h: ink.ink_h + row, ..ink }))))
}

/// The face a title or subtitle paints in, as the one measure its wrap and its cut read. A weight
/// naming no axis value (`semibold`) measures at the face's default instance: it is measured
/// unweighted and the browser paints it at its default weight (`font_measure.py`).
pub(crate) fn painted_font<'a>(family: &'a str, features: &'a [String], size: f64, weight: &FontWeightValue, italic: bool) -> Result<Font<'a>, Diagnostic> {
    let weight = match weight {
        FontWeightValue::Number(n) => Some(*n as f32),
        FontWeightValue::Name(name) => measure::fonts::css_weight_axis(name).map_err(diag::err_internal)?,
    };
    Ok(Font { family: measure::stand_in_family(family), size, weight, italic, features })
}

/// A title or subtitle as resolved: its text, the face it paints in, its line limit.
#[derive(Debug, Clone, Copy)]
pub struct TitleText<'a> {
    pub text: &'a str,
    pub font: Font<'a>,
    pub max_lines: LineLimit,
}

/// The gap between a title and a subtitle under it.
const SUBTITLE_PADDING: f64 = 3.0;

/// One drawn line and its baseline, from the block's top.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub text: String,
    pub baseline: f64,
}

/// What a `cols` row aligns titles by: the block's top to the first baseline,
/// and the first baseline to the body's top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TitleMetrics {
    pub ascent: f64,
    pub tail: f64,
}

impl TitleMetrics {
    /// The band the title takes above the body.
    pub fn height(&self) -> f64 {
        self.ascent + self.tail
    }
}

/// A title and its subtitle as they draw.
#[derive(Debug, Clone, PartialEq)]
pub struct TitleBlock {
    pub title: Vec<Line>,
    pub subtitle: Vec<Line>,
    /// The widest line, never more than the limit.
    pub width: f64,
    pub metrics: TitleMetrics,
    /// `WARN-CHART-TITLE-TRUNCATED` for the title and the subtitle a line cap cut.
    pub diagnostics: Vec<Diagnostic>,
    pub title_cut: bool,
    pub subtitle_cut: bool,
}

/// The title block in `avail_w` (the card less its padding). Title and subtitle
/// each wrap once, in the face they paint in, to the whole-pixel limit, by their
/// own line limit (quirk class Q2e: no measure in a stand-in face, no second clip).
/// No limit left draws the text unbroken. Each line pitches by its face's ascent
/// plus descent, the first baseline at the title's ascent (quirk class Q2d: no
/// Vega text metrics); the subtitle sits `SUBTITLE_PADDING` under the title and
/// `offset` separates the block from the body.
///
/// With no title the subtitle is the block's only row, at the block's top. `None` when nothing
/// draws: neither text, or a blank title in a wrapping mode with a limit. A blank title in `Clip` or
/// `Truncate`, or with no limit, keeps its band.
pub fn title_block(
    chart_id: &str,
    title: Option<&TitleText>,
    subtitle: Option<&TitleText>,
    offset: f64,
    avail_w: f64,
    book: &FontBook,
) -> Result<Option<TitleBlock>, String> {
    let limit = avail_w.trunc();
    let (title_lines, title_cut) = match title {
        Some(title) => fit(title, limit, book, false)?,
        None => (vec![], false),
    };
    if title.is_some() && title_lines.is_empty() {
        return Ok(None);
    }
    let (sub_lines, sub_cut) = match subtitle {
        Some(sub) => fit(sub, limit, book, true)?,
        None => (vec![], false),
    };

    let mut pen = Pen {
        top: 0.0,
        width: 0.0,
    };
    let drawn = match title {
        Some(title) => pen.place(title_lines, &title.font, book)?,
        None => vec![],
    };
    let sub_drawn = match subtitle {
        Some(sub) if !sub_lines.is_empty() => {
            if !drawn.is_empty() {
                pen.top += SUBTITLE_PADDING;
            }
            pen.place(sub_lines, &sub.font, book)?
        }
        _ => vec![],
    };
    let Some(first) = drawn.first().or(sub_drawn.first()) else {
        return Ok(None);
    };
    let ascent = first.baseline;
    let (top, width) = (pen.top, pen.width);
    let height = top + offset;

    let mut diagnostics = Vec::new();
    for (cut, field, text) in [
        (title_cut, "title", title),
        (sub_cut, "subtitle", subtitle),
    ] {
        if let (true, Some(text)) = (cut, text) {
            diagnostics.push(diag::warn_chart_title_truncated(chart_id, field, text.text));
        }
    }
    Ok(Some(TitleBlock {
        title: drawn,
        subtitle: sub_drawn,
        width: if limit > 0.0 { width.min(limit) } else { width },
        metrics: TitleMetrics {
            ascent,
            tail: height - ascent,
        },
        diagnostics,
        title_cut,
        subtitle_cut: sub_cut,
    }))
}

/// Stacks lines down from the block's top, tracking the widest.
struct Pen {
    top: f64,
    width: f64,
}

impl Pen {
    fn place(
        &mut self,
        lines: Vec<String>,
        font: &Font,
        book: &FontBook,
    ) -> Result<Vec<Line>, String> {
        lines
            .into_iter()
            .map(|text| {
                let run = book.run(&text, font)?;
                self.width = self.width.max(run.advance);
                let line = Line {
                    text,
                    baseline: self.top + run.ascent,
                };
                self.top += run.ascent + run.descent;
                Ok(line)
            })
            .collect()
    }
}

/// A text's lines in `limit`, and whether a line cap cut it. A `no_orphan` text that takes two lines never leaves one word
/// alone on the second (`measure::fit::fit_without_orphan`).
pub fn fit(t: &TitleText, limit: f64, book: &FontBook, no_orphan: bool) -> Result<(Vec<String>, bool), String> {
    if limit <= 0.0 {
        return Ok((vec![t.text.to_string()], false));
    }
    if t.text.trim().is_empty() {
        let lines = if t.max_lines.is_one_line() { vec![t.text.to_string()] } else { vec![] };
        return Ok((lines, false));
    }
    // The cut measures the face at its default instance whatever weight it paints at (`dct render` cuts a
    // 500- and an 800-weight title at the same character).
    let t = &TitleText { font: Font { weight: None, ..t.font }, ..*t };
    let wrap = if no_orphan { fit_without_orphan } else { fit_lines };
    let fitted = wrap(t.text, limit, &|piece| book.run(piece, &t.font).map(|run| run.advance), t.max_lines.max_lines())?;
    Ok((fitted.lines, fitted.cut))
}

/// Title (and optional subtitle) contribution, stacked above the view per
/// layout/title.js. `ink_h` is the group's stacked ink height
/// (`fs` for a lone single-line title; `title_fs + padding + subtitle_fs`
/// with a subtitle). `dy_quirk` is the title text's own local bounds shift
/// `round(0.79·fs) − round(0.8·fs)` (0 or −1 depending on font size).
#[derive(Clone)]
pub struct TitleInk {
    pub ink_h: f64,
    pub dy_quirk: f64,
    /// Gap between the view ink and the title group (`title.offset`).
    pub offset: f64,
    /// Rendered text width — measured, capped at the compiled title
    /// `limit` (observed in every captured spec as the padded view width,
    /// e.g. 568 on a 600-wide card with 16px padding); anchored at
    /// `viewBounds.x1`. That anchoring plus that cap leave it inert on the
    /// horizontal for every width but the last pixel before the cap — see
    /// `a_capped_title_reaches_the_right_margin_only_at_its_cap`.
    pub width: f64,
}

impl TitleInk {
    pub fn single(font_size: f64, offset: f64, width: f64) -> Self {
        TitleInk {
            ink_h: font_size,
            dy_quirk: dy_quirk(font_size),
            offset,
            width,
        }
    }

    /// Each line past the first advances the title block by the Vega text
    /// mark's default lineHeight, `fontSize + 2` (oracle-probed: a wheel
    /// spec's origin moves exactly +16 per extra 14px title line and +13
    /// per extra 11px subtitle line, at any of the probed sizes).
    pub const LINE_ADVANCE_EXTRA: f64 = 2.0;

    /// `single`, wrapped onto `lines` lines (wrap-two overflow).
    pub fn with_lines(font_size: f64, lines: usize, offset: f64, width: f64) -> Self {
        let mut t = Self::single(font_size, offset, width);
        t.ink_h += (lines.max(1) - 1) as f64 * (font_size + Self::LINE_ADVANCE_EXTRA);
        t
    }

    /// Title with a subtitle stacked under it. The group's box top follows
    /// the title row (so `dy_quirk` stays the title's, as in `single`), and
    /// its bottom is the subtitle line at
    /// `title_fs + VEGA_SUBTITLE_PADDING + sub_fs + q(sub)` below that row — so
    /// the box height carries both quirks: `t + 3 + s + q(s) − q(t)`.
    /// Oracle: scenegraph origin sweeps over (t, s) ∈ {12,14,17,18} ×
    /// {11,12,17} all land `margin = ink_h + offset − dy_quirk` exactly.
    pub fn with_subtitle(
        font_size: f64,
        subtitle_font_size: f64,
        offset: f64,
        width: f64,
        subtitle_width: f64,
    ) -> Self {
        Self::with_subtitle_lines(font_size, 1, subtitle_font_size, 1, offset, width, subtitle_width)
    }

    /// `with_subtitle`, with either block wrapped onto multiple lines: each
    /// extra line advances by its own `fontSize + 2` (see `with_lines`),
    /// additive across the title and subtitle blocks (oracle-probed).
    pub fn with_subtitle_lines(
        font_size: f64,
        title_lines: usize,
        subtitle_font_size: f64,
        subtitle_lines: usize,
        offset: f64,
        width: f64,
        subtitle_width: f64,
    ) -> Self {
        let q = dy_quirk;
        let extra = (title_lines.max(1) - 1) as f64
            * (font_size + Self::LINE_ADVANCE_EXTRA)
            + (subtitle_lines.max(1) - 1) as f64
                * (subtitle_font_size + Self::LINE_ADVANCE_EXTRA);
        TitleInk {
            ink_h: font_size + VEGA_SUBTITLE_PADDING + subtitle_font_size
                + q(subtitle_font_size)
                - q(font_size)
                + extra,
            dy_quirk: q(font_size),
            offset,
            width: width.max(subtitle_width),
        }
    }
}

fn weight_json(weight: &FontWeightValue) -> serde_json::Value {
    match weight {
        FontWeightValue::Number(n) => serde_json::Value::from(*n),
        FontWeightValue::Name(name) => serde_json::Value::from(name.as_str()),
    }
}

fn font_of(font: &board_model::style::font::FontStyle) -> crate::chrome::font::Font {
    crate::chrome::font::Font {
        family: Some(font.family.as_str().to_string()),
        features: font.features.iter().map(|tag| tag.as_ref().to_string()).collect(),
        color: Some(font.color.as_str().to_string()),
        size: Some(font.size),
        weight: Some(weight_json(&font.weight)),
        line_height: Some(font.line_height),
        case: Some(font.case.as_str().to_string()),
        style: Some(font.style.as_str().to_string()),
        tabular_figures: false,
    }
}

/// The width-tiered title font and the title style the Vega title block reads (`chart_title_spec` over the placement's chart
/// title slot), for a card `width` wide.
pub fn vega_title_style(placed: &Style, width: f64) -> Result<(crate::chrome::font::Font, crate::chrome::title_style::TitleStyle), Diagnostic> {
    use crate::chrome::title_style::{SubtitleStyle, TitlePosition, TitleStyle};
    let slot = &placed.charts.title;
    let (size, painted, family) = chart_title_spec(placed, slot, width)?;
    let font = &slot.font;
    let title_font = crate::chrome::font::Font {
        family: Some(family),
        features: font.features.iter().map(|tag| tag.as_ref().to_string()).collect(),
        color: Some(font.color.as_str().to_string()),
        size: Some(size),
        weight: Some(weight_json(&painted)),
        line_height: Some(font.line_height),
        case: Some(font.case.as_str().to_string()),
        style: Some(font.style.as_str().to_string()),
        tabular_figures: false,
    };
    let subtitle = &slot.base.subtitle;
    let title_style = TitleStyle {
        font: title_font.clone(),
        position: Some(TitlePosition { offset: slot.base.position.offset }),
        subtitle: Some(SubtitleStyle { font: font_of(&subtitle.font), max_lines: Some(subtitle.max_lines) }),
        max_lines: Some(slot.base.max_lines),
    };
    Ok((title_font, title_style))
}

/// A slot's OpenType tags as the strings a painted face and a measured one carry.
fn tags(features: &[board_model::facet::FontFeature]) -> Vec<String> {
    features.iter().map(|tag| tag.as_ref().to_string()).collect()
}
