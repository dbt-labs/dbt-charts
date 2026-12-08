//! A chart title as Vega draws it: the overflow wrap, the ink the
//! fit reserves for it, the nodes it paints as, and the card's [`FrameTitle`]. It lives in
//! `layout` so a family crate (`custom`) shares one copy.

use crate::chrome::font::{Font, RawWidth, TitleWidths};
use crate::chrome::title_style::{effective_title_style, TitleStyle};
use crate::title::TitleInk;
use board_model::primitives::LineLimit;
use diagnostic::{codes, Diagnostic};
use measure::fit::{fit_without_orphan, fit_lines, FittedText};
use scene::{Attrs, Node, Role};
use serde_json::json;

/// The lines a title or subtitle draws in `limit` px, and whether the line cap cut text (never
/// for `all`). A payload that carries no limit takes two lines. A whitespace-only string survives
/// a one-line limit, so Vega reserves its full band; the wrapping limits join an empty list into
/// `""`, which reserves nothing (probe: title group origin y 49 for `"   "` against 21 for `""`).
/// Callers measure in Inter —
/// regardless of the family the text paints in.
pub fn prepare_title_lines(
    text: &str,
    max_lines: Option<LineLimit>,
    limit: f64,
    font_size: f64,
    family: &str,
    fonts: &impl RawWidth,
) -> Result<FittedText, String> {
    let limit_lines = max_lines.unwrap_or(DEFAULT_TITLE_WRAP);
    let mut fitted = fit_lines(text, limit, &|t| fonts.raw_width(t, family, font_size), limit_lines.max_lines())?;
    if fitted.lines.is_empty() && limit_lines.is_one_line() {
        fitted.lines = vec![text.to_string()];
    }
    Ok(fitted)
}

/// The lines a title or subtitle takes when its payload carries no `max_lines`.
const DEFAULT_TITLE_WRAP: LineLimit = LineLimit::Lines(std::num::NonZeroU32::new(2).unwrap());

/// The size a titled chart's title paints at, from the width-resolved
/// `title_font`. A chart with a title and no size is a payload error; an
/// untitled chart has no title to size, so the value is 0 and unread.
pub fn painted_title_size(titled: bool, style: Option<&TitleStyle>) -> Result<f64, String> {
    match (titled, style.and_then(|ts| ts.font.size)) {
        (_, Some(size)) => Ok(size),
        (true, None) => Err("a titled chart's resolved title font carries no size".to_string()),
        (false, None) => Ok(0.0),
    }
}


/// A title block after the overflow processing: the drawn lines
/// plus the `TitleInk` the fit margins reserve for them.
pub struct TitleBlock {
    pub title_lines: Vec<String>,
    pub sub_lines: Vec<String>,
    /// What each drawn line of the two measures painted, in the row's own face: the width its text node's box spans.
    pub title_widths: Vec<f64>,
    pub sub_widths: Vec<f64>,
    /// `None` when there is neither title nor subtitle: nothing paints and
    /// no band is reserved.
    pub ink: Option<crate::title::TitleInk>,
    /// Whether the pre-pass cut the title / subtitle;
    /// Vega's native clip below it
    /// does not count.
    pub title_truncated: bool,
    pub subtitle_truncated: bool,
}

/// The title overflow pass, run before the chart render:
/// `limit = int(width − pad_l − pad_r)`, the title wrapped/truncated per its
/// own `max_lines` and the subtitle per its own (both default
/// `wrap-two`), each extra line advancing the title block by
/// `fontSize + 2` — Vega's default text lineHeight.
///
/// `cased_title` is the title with `font.case` already applied (the case
/// is applied at spec-build time; the subtitle never takes one).
/// Both wraps measure in Inter whatever family the text paints in: no
/// family is passed, so the measurer resolves InterVariable regardless.
///
/// `title_font_size` is the size the title PAINTS at (the width-resolved
/// `style.title_font.size`). The pre-pass wrap, the reserved `ink`, the native
/// `limit` clip pass, and the subtitle's fallback size all read that one
/// number, so a title fits exactly when it paints within its limit.
pub fn wrap_title_block(
    cased_title: Option<&str>,
    subtitle: Option<&str>,
    style: Option<&TitleStyle>,
    title_font_size: f64,
    avail_w: f64,
    fonts: &impl TitleWidths,
) -> Result<TitleBlock, String> {
    const WRAP_MEASURE_FAMILY: &str = "Inter";
    // `compute_title_limit`: `int(width − l − r)`, and no processing at all
    // when that is non-positive.
    let limit = (avail_w.trunc() > 0.0).then(|| avail_w.trunc());
    let wrap = |text: &str, max_lines: Option<LineLimit>, font_size: f64, limit: f64| {
        prepare_title_lines(text, max_lines, limit, font_size, WRAP_MEASURE_FAMILY, fonts).map(|fitted| (fitted.lines, fitted.cut))
    };
    let (wrap_lines, title_truncated) = match (cased_title, limit) {
        (None, _) => (vec![], false),
        (Some(text), None) => (vec![text.to_string()], false),
        (Some(text), Some(limit)) => wrap(
            text,
            style.and_then(|ts| ts.max_lines),
            title_font_size,
            limit,
        )?,
    };
    let sub_style = style.and_then(|ts| ts.subtitle.as_ref());
    // The subtitle falls back to the title's paint size when its slot carries none.
    let sub_fs = sub_style.and_then(|f| f.font.size).unwrap_or(title_font_size);
    let (wrap_sub_lines, subtitle_truncated) = match (subtitle, limit) {
        (None, _) => (vec![], false),
        (Some(sub), None) => (vec![sub.to_string()], false),
        (Some(sub), Some(limit)) => {
            let max_lines = sub_style.and_then(|f| f.max_lines);
            let fitted = prepare_title_lines(sub, max_lines, limit, sub_fs, WRAP_MEASURE_FAMILY, fonts)?;
            let fitted = if fitted.natural_lines == 2 && !fitted.cut {
                fit_without_orphan(sub, limit, &|t| fonts.raw_width(t, WRAP_MEASURE_FAMILY, sub_fs), None)?
            } else {
                fitted
            };
            (fitted.lines, fitted.cut)
        }
    };
    let family = style.and_then(|ts| ts.font.family.as_deref()).unwrap_or("serif");
    let sub_family = sub_style.and_then(|f| f.font.family.as_deref()).unwrap_or("sans-serif");
    let offset = style
        .and_then(|ts| ts.position.as_ref())
        .and_then(|pos| pos.offset)
        .unwrap_or(10.0);
    // An overflowing row reserves the `limit` the spec carries, exactly
    // — Vega bounds the mark at its limit, not at the ellipsized string
    // it drew (probe: limit 320, the truncated string measures 314
    // standalone, the laid-out title reserves 320.0). The wrap measures
    // in Inter and the ink in the row's own family, so a wider family
    // can keep one line and still overrun. Measured off the pre-native-clip
    // lines — the reservation is unaffected by whether the DRAWN text below
    // gets shortened further; it was already `min`-ed to `limit` here
    // regardless.
    let widest = |lines: &[String], family: &str, size: f64| -> Result<f64, String> {
        let mut width = 0.0_f64;
        for line in lines {
            width = width.max(fonts.raw_width(line, family, size)?);
        }
        Ok(limit.map_or(width, |l| width.min(l)))
    };
    let ink = match (wrap_lines.is_empty(), wrap_sub_lines.is_empty()) {
        (true, true) => None,
        // A subtitle with no title is the block's only row: the band a title
        // of the subtitle's size and line count would reserve.
        (true, false) => Some(crate::title::TitleInk::with_lines(
            sub_fs,
            wrap_sub_lines.len(),
            offset,
            widest(&wrap_sub_lines, sub_family, sub_fs)?,
        )),
        (false, true) => Some(crate::title::TitleInk::with_lines(
            title_font_size,
            wrap_lines.len(),
            offset,
            widest(&wrap_lines, family, title_font_size)?,
        )),
        (false, false) => Some(crate::title::TitleInk::with_subtitle_lines(
            title_font_size,
            wrap_lines.len(),
            sub_fs,
            wrap_sub_lines.len(),
            offset,
            widest(&wrap_lines, family, title_font_size)?,
            widest(&wrap_sub_lines, sub_family, sub_fs)?,
        )),
    };
    // Vega draws every title/subtitle text mark with `limit` set and
    // enforces it NATIVELY at render time, in the row's own paint family —
    // a separate mechanism from the wrap pass above, which
    // measures in Inter. A row that fits under Inter's
    // estimate can still overflow in its own, usually wider, family; Vega
    // clips it with an ellipsis at render time regardless of what the
    // pre-pass decided. Probed: `dual-y-axis-lab/revenue_vs_conversion_
    // auto_split`'s compiled spec carries `limit: 568` with the FULL title
    // text (Python's own pre-pass measured ~550px in Inter and left it
    // alone), yet the reference SVG draws "...Only …" — ellipsized by Vega
    // itself. `truncate_label` already ports Vega's own `truncate` rule;
    // `shaped` picks the "Vega measures itself" branch of that law. This
    // runs AFTER `ink` (which reserves the wrap pass's own `limit`-capped
    // width regardless of what ends up drawn) — the DRAWN row can only get
    // shorter here, never wider, so the reservation above already covers it.
    let (title_lines, sub_lines) = match limit {
        None => (wrap_lines, wrap_sub_lines),
        Some(l) => {
            let clip = |lines: Vec<String>, fam: &str, fs: f64| -> Result<Vec<String>, String> {
                lines.into_iter().map(|line| crate::chrome::axis_labels::truncate_label(&line, l, fam, fs, fonts, true)).collect()
            };
            (clip(wrap_lines, family, title_font_size)?, clip(wrap_sub_lines, sub_family, sub_fs)?)
        }
    };
    let painted = |lines: &[String], family: &str, size: f64| -> Result<Vec<f64>, String> {
        lines.iter().map(|line| fonts.shaped_width(line, measure::Typeface::plain(family), size)).collect()
    };
    let (title_widths, sub_widths) = (painted(&title_lines, family, title_font_size)?, painted(&sub_lines, sub_family, sub_fs)?);
    Ok(TitleBlock { title_lines, sub_lines, title_widths, sub_widths, ink, title_truncated, subtitle_truncated })
}

/// `WARN-CHART-TITLE-TRUNCATED` for each of the title and subtitle the pre-pass
/// cut, with `cased_title` and `subtitle` as `wrap_title_block` received
/// them. Each text pairs with whether the pre-pass cut it.
pub fn warn_title_truncations(
    chart_id: &str,
    title: (Option<&str>, bool),
    subtitle: (Option<&str>, bool),
) {
    for diagnostic in title_truncations(chart_id, title, subtitle) {
        diagnostic::warn(diagnostic);
    }
}

/// The `WARN-CHART-TITLE-TRUNCATED` findings for the rows the title pre-pass cut, for a layout
/// that returns its own.
pub fn title_truncations(
    chart_id: &str,
    (cased_title, title_truncated): (Option<&str>, bool),
    (subtitle, subtitle_truncated): (Option<&str>, bool),
) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for (cut, field, text) in [
        (title_truncated, "title", cased_title),
        (subtitle_truncated, "subtitle", subtitle),
    ] {
        if let (true, Some(text)) = (cut, text) {
            found.push(Diagnostic::new(
                &codes::WARN_CHART_TITLE_TRUNCATED,
                [
                    ("authored_field", json!(field)),
                    ("authored_text", json!(text)),
                    ("chart_id", json!(chart_id)),
                ],
            ));
        }
    }
    found
}

/// [`emit_title_block_vega`] as nodes.
pub fn title_block_nodes(
    block: &TitleBlock,
    style: Option<&TitleStyle>,
    x: f64,
    y: f64,
    title_font_size: f64,
) -> Vec<Node> {
    let advance = title_font_size + crate::title::TitleInk::LINE_ADVANCE_EXTRA;
    // Every title line is wrapped in ONE `role-title-text` group
    // (the kind stamp matches the group, not each
    // line), so `data-authored-kind="title"` appears exactly once
    // regardless of wrap -- stamp only the first line here too.
    let mut nodes: Vec<Node> = block
        .title_lines
        .iter()
        .enumerate()
        .zip(&block.title_widths)
        .map(|((i, line), width)| title_node(line, *width, style, x, y + i as f64 * advance, i == 0))
        .collect();
    if block.title_lines.is_empty() {
        nodes.extend(subtitle_lines_from(&block.sub_lines, &block.sub_widths, style, x, y, title_font_size));
    } else if !block.sub_lines.is_empty() {
        let last_title_y = y + (block.title_lines.len() - 1) as f64 * advance;
        nodes.extend(subtitle_nodes(&block.sub_lines, &block.sub_widths, style, x, last_title_y, title_font_size));
    }
    nodes
}


/// The wrapped subtitle lines under a title whose last line's top is `title_row_y`.
pub fn subtitle_nodes(
    subs: &[String],
    widths: &[f64],
    style: Option<&TitleStyle>,
    x: f64,
    title_row_y: f64,
    title_font_size: f64,
) -> Vec<Node> {
    let top = title_row_y + title_font_size + crate::facet::constants::VEGA_SUBTITLE_PADDING;
    subtitle_lines_from(subs, widths, style, x, top, title_font_size)
}

/// The wrapped subtitle lines with the first line's top at `top`: under a
/// title, or alone where a title's first line would sit.
pub fn subtitle_lines_from(
    subs: &[String],
    widths: &[f64],
    style: Option<&TitleStyle>,
    x: f64,
    top: f64,
    title_font_size: f64,
) -> Vec<Node> {
    let sf = style.and_then(|ts| ts.subtitle.as_ref());
    // Same fallback the wrap/ink path uses (the
    // effective title size) — box and text agree.
    let sub_fs = sf.and_then(|f| f.font.size).unwrap_or(title_font_size);
    let sub_family = sf.and_then(|f| f.font.family.as_deref()).unwrap_or("sans-serif");
    let sub_color = sf.and_then(|f| f.font.color.as_deref()).unwrap_or("#8A8C8F");
    let sub_weight = sf.map(|f| f.font.weight_str()).unwrap_or_else(|| "400".into());
    let sy = top + measure::baseline_shift("top", sub_fs);
    // Extra lines advance by the Vega text mark's default lineHeight
    // (fontSize + LINE_ADVANCE_EXTRA) — same term the fit margins reserve.
    subs.iter()
        .zip(widths)
        .enumerate()
        .map(|(i, (sub, width))| {
            let ly = sy + i as f64 * (sub_fs + crate::title::TitleInk::LINE_ADVANCE_EXTRA);
            // Same one-group-not-one-per-line law as the title above.
            Node::text(Role::Title, (x, ly), Attrs::new().set("class", "role-title-subtitle").vega("font-family", sub_family).font_features(sf.map_or(&[][..], |f| &f.font.features)).num("font-size", sub_fs).quick_some("font-style", sf.and_then(|f| f.font.style.as_deref())).set("font-weight", sub_weight.clone()).set("fill", sub_color).set_if(i == 0, "data-authored-kind", "subtitle"), sub.as_str(), crate::text::line_ink((x, ly), *width, sub_fs, "start"))
        })
        .collect()
}

/// [`emit_title_vega`] as a node.
pub fn title_node(text: &str, width: f64, style: Option<&TitleStyle>, x: f64, y: f64, stamp_kind: bool) -> Node {
    let f = style.map(|t| &t.font);
    let family = f.and_then(|f| f.family.as_deref()).unwrap_or("serif");
    let size = f.and_then(|f| f.size).unwrap_or(18.0);
    let color = f.and_then(|f| f.color.as_deref()).unwrap_or("#1a1a1a");
    let weight = f.map(|f| f.weight_str()).unwrap_or_else(|| "600".into());
    let baseline = y + measure::baseline_shift("top", size);
    Node::text(Role::Title, (x, baseline), Attrs::new().set("class", "role-title-text").vega("font-family", family).font_features(f.map_or(&[][..], |f| &f.features)).num("font-size", size).quick_some("font-style", f.and_then(|f| f.style.as_deref())).set("font-weight", weight).set("fill", color).set_if(stamp_kind, "data-authored-kind", "title"), text, crate::text::line_ink((x, baseline), width, size, "start"))
}

/// A chart title after the overflow wrap, with the fit ink it
/// reserves and the style it paints in.
pub struct FrameTitle {
    block: TitleBlock,
    style: Option<TitleStyle>,
    /// The size the title paints at.
    pub font_size: f64,
    /// The title with `font.case` applied.
    pub text: Option<String>,
    subtitle: Option<String>,
}

impl FrameTitle {
    /// `common::wrap_title_block` over the resolved title fields, `wrap_w`
    /// wide. `title_font` is the width-resolved `style.title_font`, which
    /// overrides `title_style`'s font; pass `None` for a family that never
    /// tiers it.
    pub fn new(
        title: Option<&str>,
        subtitle: Option<&str>,
        title_font: Option<&Font>,
        title_style: Option<&TitleStyle>,
        wrap_w: f64,
        fonts: &impl TitleWidths,
    ) -> Result<Self, String> {
        let style = effective_title_style(title_font, title_style)
            .or_else(|| title_style.cloned());
        let font_size = painted_title_size(title.is_some() || subtitle.is_some(), style.as_ref())?;
        let text = title
            .map(|t| {
                let case = style.as_ref().and_then(|s| s.font.case.as_deref()).unwrap_or("none");
                display_text::case::apply_case(t, case)
            })
            .transpose()?;
        let block = wrap_title_block(
            text.as_deref(),
            subtitle,
            style.as_ref(),
            font_size,
            wrap_w,
            fonts,
        )?;
        Ok(FrameTitle { block, style, font_size, text, subtitle: subtitle.map(str::to_string) })
    }

    /// `WARN-CHART-TITLE-TRUNCATED` for each row the pre-pass cut.
    pub fn warn_truncated(&self, chart_id: &str) {
        warn_title_truncations(
            chart_id,
            (self.text.as_deref(), self.block.title_truncated),
            (self.subtitle.as_deref(), self.block.subtitle_truncated),
        );
    }

    /// [`Self::warn_truncated`]'s findings, for a layout that returns its own.
    pub fn truncations(&self, chart_id: &str) -> Vec<diagnostic::Diagnostic> {
        title_truncations(
            chart_id,
            (self.text.as_deref(), self.block.title_truncated),
            (self.subtitle.as_deref(), self.block.subtitle_truncated),
        )
    }

    pub fn ink(&self) -> Option<&TitleInk> {
        self.block.ink.as_ref()
    }

    pub fn block(&self) -> &TitleBlock {
        &self.block
    }

    /// The title group with its top-left at `(x, y)`.
    pub fn nodes_at(&self, x: f64, y: f64) -> Vec<Node> {
        title_block_nodes(&self.block, self.style.as_ref(), x, y, self.font_size)
    }

    /// The title nodes at the fit's `title_pos` relative to the body
    /// `origin`; none when there is nothing to paint.
    pub fn nodes(&self, title_pos: Option<(f64, f64)>, origin: (f64, f64)) -> Vec<Node> {
        match title_pos {
            Some((tx, ty)) if self.block.ink.is_some() => self.nodes_at(origin.0 + tx, origin.1 + ty),
            _ => Vec::new(),
        }
    }
}
