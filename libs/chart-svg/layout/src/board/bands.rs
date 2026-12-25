//! The board's own bands, measured and drawn from the total [`Style`]: what a body adds to its
//! intrinsic width and its band height ([`own`]), and the root's footer and timestamp row
//! ([`footer_height`], [`draw`]).
//!
//! The footer's laws: `board_own_width` and `footer_text_width` for the width a board asks for.
//!
//! The timestamp prints through `d3rs::py_strftime`.

use bind::context::Context;
use board_model::style::page::{TimestampAlign, TimestampPosition};
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic};
use fancy_regex::Regex;
use measure::shaped::{Font, FontBook};
use scene::{Attrs, Chars, Child, Element, Escape, Node};
use std::sync::LazyLock;

use crate::board::assemble::Own;
use crate::board::width::IntrinsicWidth;
use crate::geom::px;

/// `FOOTER_BRAND_WORD_RE`: ASCII neighbors only, since a translated footer may
/// run the brand into non-Latin text.
static BRAND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?<![A-Za-z0-9_])dbt charts(?![A-Za-z0-9_])").expect("the brand pattern compiles")
});

/// Python's `\d`: any Unicode decimal digit, so a locale's own numerals (`ar-SY`'s `ت١`) swap too.
static DIGIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d").expect("the digit pattern compiles"));

/// Fixed instants, so the floor never depends on when the
/// board renders. Every month (both sides of any DST switch), a run of days covering every weekday,
/// and two hours 12 apart (one AM, one PM in any zone), each at :22 UTC.
static SAMPLE_INSTANTS: LazyLock<Vec<jiff::Timestamp>> = LazyLock::new(|| {
    let mut out = Vec::new();
    for month in 1..=12 {
        for day in 22..=28 {
            for hour in [10, 22] {
                let at = jiff::civil::datetime(2026, month, day, hour, 22, 0, 0).to_zoned(jiff::tz::TimeZone::UTC);
                out.push(at.expect("a 2026 instant converts").timestamp());
            }
        }
    }
    out
});

/// `body`'s own footer: at the root the footer row's minimum width. A title and text band is
/// `prose.rs`'s, and a variables band is not modeled.
/// A footer or timestamp left on `auto` takes the words of the active board language.
pub fn own(context: &Context, root: bool, style: &Style, book: &FontBook) -> Result<Own, Diagnostic> {
    let width = if root {
        IntrinsicWidth { min: Some(row_width(context, style, book)?), preferred: None }
    } else {
        IntrinsicWidth::NONE
    };
    Ok(Own { width })
}

/// The attribution, plus the timestamp and its gap when it shares the row, and the card padding
/// either side that keeps it to the content edge. The width is measured in the board's font, not the footer's own.
fn row_width(context: &Context, style: &Style, book: &FontBook) -> Result<f64, Diagnostic> {
    let footer = &style.footer;
    if !footer.visible {
        return Ok(0.0);
    }
    let family = style.font.family.as_str();
    let mut width = Attribution::measure(&bind::theme_words::footer_text(style)?, weight_axis(&footer.font.weight)?, footer.brand_weight, footer.font.size, family, &feature_tags(&style.font.features), book)?.width();
    let stamp = &style.timestamp;
    if stamp.visible && stamp.position == TimestampPosition::Footer {
        width += stamp.gap.get();
        width += widest_stamp(context, style, book, family, stamp.font.size)?;
    }
    Ok(width + 2.0 * style.frame.card_padding)
}

fn advance(book: &FontBook, text: &str, family: &str, size: f64, weight: Option<f32>, features: &[String]) -> Result<f64, Diagnostic> {
    let font = Font { family, size, weight, italic: false, features };
    book.run(text, &font).map(|run| run.advance).map_err(diag::err_internal)
}

/// A slot's features as `measure` takes them: the run is measured with what it is painted with.
fn feature_tags(features: &[board_model::facet::FontFeature]) -> Vec<String> {
    features.iter().map(|tag| tag.as_ref().to_string()).collect()
}

fn weight_axis(weight: &board_model::facet::FontWeightValue) -> Result<Option<f32>, Diagnostic> {
    measure::fonts::css_weight_axis(&bind::table::css_weight(weight)).map_err(diag::err_internal)
}

fn stamp_features(style: &Style) -> Vec<String> {
    feature_tags(&style.timestamp.font.features)
}

/// The widest the timestamp prints over [`SAMPLE_INSTANTS`] in the active board zone, each digit
/// swapped for the face's widest one: digits are proportional, so no one instant is the widest.
fn widest_stamp(context: &Context, style: &Style, book: &FontBook, family: &str, size: f64) -> Result<f64, Diagnostic> {
    let features = stamp_features(style);
    let weight = weight_axis(&style.timestamp.font.weight)?;
    let mut digit = '0';
    let mut digit_width = f64::NEG_INFINITY;
    for d in '0'..='9' {
        let w = advance(book, &d.to_string(), family, size, weight, &features)?;
        if w > digit_width {
            (digit, digit_width) = (d, w);
        }
    }
    let mut widest = f64::NEG_INFINITY;
    for &at in SAMPLE_INSTANTS.iter() {
        let swapped = DIGIT.replace_all(&stamp_text(context, style, at)?, digit.to_string()).into_owned();
        widest = widest.max(advance(book, &swapped, family, size, weight, &features)?);
    }
    Ok(widest)
}

/// The timestamp row's text for the render at `rendered_at`, printed in the active board zone
/// (`portable_strftime(data_as_of.astimezone(zone), format)`).
pub fn stamp_text(context: &Context, style: &Style, rendered_at: jiff::Timestamp) -> Result<String, Diagnostic> {
    strftime(context, style, &bind::time_zone::py_instant(&context.zone, rendered_at).map_err(diag::err_internal)?)
}

/// The timestamp format printed at `instant` in the active time locale.
fn strftime(context: &Context, style: &Style, instant: &d3rs::py_strftime::Instant) -> Result<String, Diagnostic> {
    let format = bind::theme_words::stamp_format(style)?;
    let locale = &context.time_locale;
    d3rs::py_strftime::portable_strftime(&format, instant, locale).map_err(diag::err_internal)
}

/// The footer's text split around the brand phrase, each run measured (`footer_text_width`,
/// `footer_attribution_svg`). A space separates the brand from a neighbor only where the text had one
/// (CJK runs the brand straight into its words).
struct Attribution {
    prefix: Run,
    /// `None` when the text has no brand phrase; the whole text is then `prefix`.
    brand: Option<Run>,
    suffix: Run,
    prefix_gap: f64,
    suffix_gap: f64,
}

struct Run {
    text: String,
    width: f64,
}

impl Attribution {
    fn measure(text: &str, weight: Option<f32>, brand_weight: u32, size: f64, family: &str, features: &[String], book: &FontBook) -> Result<Self, Diagnostic> {
        let run = |text: &str, weight: Option<f32>| Ok::<_, Diagnostic>(Run { text: text.to_string(), width: advance(book, text, family, size, weight, features)? });
        let Some(found) = BRAND.find(text).map_err(|e| diag::err_internal(e.to_string()))? else {
            return Ok(Attribution { prefix: run(text, weight)?, brand: None, suffix: run("", weight)?, prefix_gap: 0.0, suffix_gap: 0.0 });
        };
        let (before, after) = (&text[..found.start()], &text[found.end()..]);
        let (prefix, suffix) = (before.trim_end(), after.trim_start());
        let space = advance(book, " ", family, size, weight, features)?;
        Ok(Attribution {
            prefix: run(prefix, weight)?,
            // Measured at the weight it is painted at: the regular instance is narrower.
            brand: Some(run(found.as_str(), Some(brand_weight as f32))?),
            suffix: run(suffix, weight)?,
            prefix_gap: if prefix.len() != before.len() { space } else { 0.0 },
            suffix_gap: if suffix.len() != after.len() { space } else { 0.0 },
        })
    }

    /// `footer_text_width`: the sizing pass's sum.
    fn width(&self) -> f64 {
        let Some(brand) = &self.brand else { return self.prefix.width };
        let before = if self.prefix.text.is_empty() { 0.0 } else { self.prefix_gap + self.prefix.width };
        let after = if self.suffix.text.is_empty() { 0.0 } else { self.suffix.width + self.suffix_gap };
        brand.width + before + after
    }

    /// The runs set right-aligned at `x`, each with the x its right edge lands on, and the width they
    /// take, the way the painter steps leftward from `x` (its sums differ from [`Self::width`]'s in the
    /// last bits, which the timestamp's x keeps).
    fn place(&self, x: f64) -> (Vec<(&Run, bool, f64)>, f64) {
        let Some(brand) = &self.brand else { return (vec![(&self.prefix, false, x)], self.prefix.width) };
        let mut runs = Vec::new();
        let mut right = x;
        if !self.suffix.text.is_empty() {
            runs.push((&self.suffix, false, x));
            right -= self.suffix.width + self.suffix_gap;
        }
        runs.push((brand, true, right));
        right -= brand.width;
        if !self.prefix.text.is_empty() {
            runs.push((&self.prefix, false, right - self.prefix_gap));
            right -= self.prefix_gap + self.prefix.width;
        }
        runs.reverse();
        (runs, x - right)
    }
}

/// The page the row sits on: the root `<svg>`'s width and height, the footer's height included.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Page {
    pub width: f64,
    pub height: f64,
}

/// The root's timestamp and footer as drawn, in the order the root `<svg>` holds them.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub timestamp: Option<Node>,
    /// The divider and the attribution (the brand's link around its run), `\n` between the two.
    pub footer: Vec<Node>,
}

/// What the footer adds to the root's height: its offset from the bottom edge, its text, the gap
/// its divider reserves (`render_board_in_scope`) and the line a wrapped timestamp takes
/// ([`wrap_step`]); nothing when it is not visible.
pub fn footer_height(style: &Style, book: &FontBook, page_width: f64, stamp: &str) -> Result<f64, Diagnostic> {
    let footer = &style.footer;
    if !footer.visible {
        return Ok(0.0);
    }
    let rule_gap = if footer.divider.divider.visible { footer.divider.gap.get() } else { 0.0 };
    Ok(footer.y_offset + footer.font.size + rule_gap + wrap_step(style, book, page_width, stamp)?)
}

/// The wrap step: an authored width wins over the footer row's
/// floor, so a timestamp and credit that cannot share the row wrap, the credit keeping the last
/// line and the timestamp taking the line above it. The row is measured in the timestamp's family
/// for the stamp and the footer's for the credit.
fn wrap_step(style: &Style, book: &FontBook, page_width: f64, stamp: &str) -> Result<f64, Diagnostic> {
    let (footer, stamp_style) = (&style.footer, &style.timestamp);
    if !(footer.visible && stamp_style.visible && stamp_style.position == TimestampPosition::Footer) {
        return Ok(0.0);
    }
    let credit = Attribution::measure(&bind::theme_words::footer_text(style)?, weight_axis(&footer.font.weight)?, footer.brand_weight, footer.font.size, footer.font.family.as_str(), &feature_tags(&footer.font.features), book)?;
    let row = advance(book, stamp, stamp_style.font.family.as_str(), stamp_style.font.size, weight_axis(&stamp_style.font.weight)?, &stamp_features(style))? + stamp_style.gap.get() + credit.width();
    Ok(if row > page_width - 2.0 * edge(style) { stamp_style.font.size * stamp_style.font.line_height } else { 0.0 })
}

/// How far in from the page's side the row keeps: the content edge the board title and variables
/// use, the card padding inside the margin.
fn edge(style: &Style) -> f64 {
    style.frame.margin + style.frame.card_padding
}

fn element(tag: &str, attrs: Attrs, children: Vec<Child>) -> Element {
    Element { tag: tag.to_string(), attrs, children }
}

fn text(content: &str) -> Vec<Child> {
    vec![Child::Text(Chars::new(content, Escape::Attr))]
}

/// The timestamp and footer a root of `page` draws; `stamp` is the timestamp's text, which the caller
/// formats from the render's clock (`render_timestamp_text`).
pub fn draw(style: &Style, book: &FontBook, page: Page, stamp: &str) -> Result<Row, Diagnostic> {
    let footer = &style.footer;
    let padding = edge(style);
    let footer_x = page.width - padding;
    let footer_y = page.height - footer.y_offset;
    let family = footer.font.family.as_str();
    let mut nodes = Vec::new();
    let mut footer_width = 0.0;
    let footer_weight = bind::table::css_weight(&footer.font.weight);
    let wrap = wrap_step(style, book, page.width, stamp)?;
    if footer.visible {
        let size = footer.font.size;
        if footer.divider.divider.visible {
            let rule = &footer.divider.divider;
            let rule_y = footer_y - size - footer.divider.gap.get() - wrap;
            let line = Attrs::new()
                .num("x1", padding)
                .num("y1", rule_y)
                .num("x2", footer_x)
                .num("y2", rule_y)
                .set("stroke", rule.color.as_str())
                .num("stroke-width", rule.width)
                .set_if(rule.dasharray.is_some(), "stroke-dasharray", rule.dasharray.as_ref().map_or(String::new(), |d| crate::dash::fit_pattern(d.as_str(), footer_x - padding, false)));
            nodes.push(Node::element(element("line", line, vec![])));
            nodes.push(Node::chars(Chars::new("\n", Escape::Attr)));
        }
        let attribution = Attribution::measure(&bind::theme_words::footer_text(style)?, weight_axis(&footer.font.weight)?, footer.brand_weight, size, family, &feature_tags(&footer.font.features), book)?;
        let (runs, width) = attribution.place(footer_x);
        footer_width = width;
        for (run, brand, end) in runs {
            let attrs = Attrs::new()
                .num("x", px(end))
                .num("y", footer_y)
                .set("text-anchor", "end")
                .num("font-size", size)
                .set("fill", footer.font.color.as_str())
                .set("font-family", family)
                .set("data-dct-role", "footer-text")
                .set_if(brand || footer_weight != "400", "font-weight", if brand { footer.brand_weight.to_string() } else { footer_weight.clone() })
                .font_features(&footer.font.features);
            let run_node = element("text", attrs, text(&run.text));
            nodes.push(Node::element(match (&footer.link, brand) {
                (Some(link), true) => element(
                    "a",
                    Attrs::new().set("class", "dbt-footer-link").set("href", link.as_str()).set("target", "_blank").set("rel", "noopener noreferrer"),
                    vec![Child::Element(run_node)],
                ),
                _ => run_node,
            }));
        }
    }
    let stamp_style = &style.timestamp;
    let timestamp = stamp_style.visible.then(|| {
        let y = if stamp_style.position == TimestampPosition::Top { stamp_style.y } else { footer_y - wrap };
        let (x, anchor) = if wrap > 0.0 {
            (footer_x, "end")
        } else if stamp_style.align == TimestampAlign::Left {
            (padding, "start")
        } else if stamp_style.position == TimestampPosition::Footer && footer.visible {
            (footer_x - footer_width - stamp_style.gap.get(), "end")
        } else {
            (footer_x, "end")
        };
        let stamp_weight = bind::table::css_weight(&stamp_style.font.weight);
        let attrs = Attrs::new()
            .set("data-role", "render-timestamp")
            .num("x", x)
            .num("y", y)
            .set("text-anchor", anchor)
            .num("font-size", stamp_style.font.size)
            .set("fill", stamp_style.font.color.as_str())
            .set("font-family", stamp_style.font.family.as_str())
            .set_if(stamp_weight != "400", "font-weight", stamp_weight.as_str())
            .font_features(&stamp_style.font.features)
            .set("style", "font-variant-numeric: tabular-nums lining-nums;");
        Node::element(element("text", attrs, text(stamp)))
    });
    Ok(Row { timestamp, footer: nodes })
}
