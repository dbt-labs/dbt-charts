//! Chart mode's callout and error card: a payload's resolved text and style, built into
//! `layout`'s cards (`layout::families::{callout, failed}`), the one copy of their laws. This module
//! constructs; it decides nothing a card's own layout does not.
//!
//! A payload carries the error placard as `resolved.placard` beside the style the card draws with;
//! the board's failed charts reach it through the same payload.

use std::collections::BTreeMap;
use std::path::Path;

use ::bind::bound::{AuthoredText, Callout};
use ::bind::failed::FailedText;
use ::layout::families::callout::{CalloutCard, CalloutStyle, Element};
use ::layout::families::failed::{Border, ChartTitle, ErrorCard, ErrorTile, Face, Padding, Weight};
use ::layout::family::{Constraints, Family, Height};
use diagnostic::{warn, Diagnostic};
use measure::shaped::FontBook;
use print::print;
use serde::Deserialize;
use serde_json::Value;

use ::layout::chrome::font::Font;
use crate::Payload;

#[derive(Deserialize)]
struct Resolved {
    id: String,
    message: String,
    title: Option<String>,
    style: Style,
    placard: Option<PlacardData>,
}

#[derive(Deserialize)]
struct Style {
    tone: String,
    background: String,
    border: BorderStyle,
    padding: PaddingStyle,
    section_gap: f64,
    bold_font_weight: String,
    code_family: String,
    title: ElementStyle,
    message: ElementStyle,
    /// The color of the error tile's stripes; only an error tile carries one.
    stripe_color: Option<String>,
}

#[derive(Deserialize)]
struct ElementStyle {
    font: Font,
    y_offset: f64,
}

#[derive(Deserialize)]
struct BorderStyle {
    width: f64,
    color: String,
    radius: f64,
    dash_array: Option<Vec<f64>>,
    line_cap: Option<String>,
    dash_offset: Option<f64>,
}

#[derive(Deserialize)]
struct PaddingStyle {
    top: f64,
    right: f64,
    bottom: f64,
    left: f64,
}

/// `render_error_placard`'s payload.
#[derive(Deserialize)]
struct PlacardData {
    code: String,
    /// The code's own anchor on the error reference page.
    code_url: String,
    hint: Option<String>,
    /// The failed chart's own title, kept above the tile.
    chart_title: Option<String>,
    chart_title_font: Option<Font>,
    /// Where the title's first baseline sits in the slot, and where the tile starts below it.
    chart_title_baseline: f64,
    tile_top: f64,
    /// The left edge of the title and the text block.
    content_left: f64,
}

enum Card {
    Callout { id: String, callout: Callout, style: CalloutStyle },
    Failed(ErrorCard),
}

/// The shaped font book of the payload's fonts directory: chart mode measures a card through
/// `layout`'s `FontBook`, which the host's own book is not.
pub(crate) fn book_of(payload: &Payload, family: &str) -> Result<FontBook, Diagnostic> {
    let dir = payload.fonts_dir.as_deref().ok_or_else(|| format!("{family}: payload.fonts_dir is required to measure text"))?;
    Ok(FontBook::load_dir(Path::new(dir))?)
}

fn face(font: &Font, what: &str) -> Result<Face, Diagnostic> {
    let missing = |leaf: &str| format!("callout: {what}.{leaf} missing");
    let weight = match &font.weight {
        Some(Value::Number(n)) => Weight::Number(n.as_f64().ok_or_else(|| format!("callout: {what}.weight is not a number"))?),
        Some(Value::String(css)) => Weight::Css(css.clone()),
        _ => return Err(missing("weight").into()),
    };
    Ok(Face {
        family: font.family.clone().ok_or_else(|| missing("family"))?,
        size: font.size.ok_or_else(|| missing("size"))?,
        weight,
        color: font.color.clone().ok_or_else(|| missing("color"))?,
        italic: false,
        decoration: None,
    })
}

fn border(style: &BorderStyle) -> Border {
    Border {
        width: style.width,
        color: style.color.clone(),
        radius: style.radius,
        dash_array: style.dash_array.clone(),
        line_cap: style.line_cap.clone(),
        dash_offset: style.dash_offset,
    }
}

fn padding(style: &PaddingStyle) -> Padding {
    Padding { top: style.top, right: style.right, bottom: style.bottom, left: style.left }
}

fn card_of(payload: &Payload) -> Result<Card, Diagnostic> {
    let resolved = Resolved::deserialize(&payload.resolved).map_err(|e| format!("callout: payload.resolved: {e}"))?;
    let style = resolved.style;
    let (title_face, message_face) = (face(&style.title.font, "title.font")?, face(&style.message.font, "message.font")?);
    let Some(placard) = resolved.placard else {
        let element = |face: Face, element: &ElementStyle| Element { face, y_offset: element.y_offset };
        let style = CalloutStyle {
            tone: style.tone,
            background: style.background,
            border: border(&style.border),
            padding: padding(&style.padding),
            section_gap: style.section_gap,
            bold_font_weight: style.bold_font_weight,
            code_family: style.code_family,
            title: element(title_face, &style.title),
            message: element(message_face, &style.message),
        };
        // Resolve already checked the images against the authored text, so the text stands for itself here.
        let title = resolved.title.filter(|title| !title.is_empty());
        let callout = Callout { authored: AuthoredText { title: title.clone(), message: resolved.message.clone() }, title, message: resolved.message };
        return Ok(Card::Callout { id: resolved.id, callout, style });
    };
    let chart_title = match placard.chart_title.filter(|text| !text.is_empty()) {
        Some(text) => {
            let font = placard.chart_title_font.ok_or("callout: placard.chart_title_font missing")?;
            Some(ChartTitle {
                text: display_text::case::apply_case(&text, font.case.as_deref().unwrap_or("none"))?,
                face: face(&font, "placard.chart_title_font")?,
                baseline: placard.chart_title_baseline,
                tile_top: placard.tile_top,
            })
        }
        None => None,
    };
    let tile = ErrorTile {
        tone: style.tone,
        background: style.background,
        border: border(&style.border),
        padding: padding(&style.padding),
        section_gap: style.section_gap,
        title: title_face,
        message: message_face,
        code_family: style.code_family,
        stripe_color: style.stripe_color.ok_or("callout: style.stripe_color missing")?,
    };
    let text = FailedText {
        code: placard.code,
        href: bind::links::checked_href(&placard.code_url).map_err(|refusal| refusal.to_string())?.to_string(),
        message: resolved.message,
        hint: placard.hint.filter(|hint| !hint.is_empty()),
        link_text: display_text::language::tr("placard.about_this_error", None, &[])?,
    };
    Ok(Card::Failed(ErrorCard { id: resolved.id, text, tile, content_left: placard.content_left, title: chart_title }))
}

/// The card laid out at the payload's width and filled to its height when that is taller than the
/// card's own: the printed SVG and the card's natural height.
fn drawn<F: Family>(family: &F, payload: &Payload) -> Result<(String, f64), Diagnostic> {
    let book = &book_of(payload, "callout")?;
    let natural = family.layout(&Constraints::natural(payload.width), book)?;
    natural.diagnostics.into_iter().for_each(warn);
    if payload.height <= natural.min_height {
        return Ok((print(&natural.nodes), natural.min_height));
    }
    let fill = Constraints { height: Height::Fill(payload.height), frozen: Some(natural.decisions), ..Constraints::natural(payload.width) };
    Ok((print(&family.layout(&fill, book)?.nodes), natural.min_height))
}

/// The SVG and the height it draws at when no slot height is given, which core's sizing pass reads.
pub fn render_sized(payload: &Payload) -> Result<(String, f64), Diagnostic> {
    match card_of(payload)? {
        Card::Callout { id, callout, style } => drawn(&CalloutCard { callout: &callout, style: &style, id: &id, images: &BTreeMap::new(), scope: None }, payload),
        Card::Failed(card) => drawn(&card, payload),
    }
}

/// The height the card draws at in `payload.width` with no slot height given.
pub fn natural_height(payload: &Payload) -> Result<f64, Diagnostic> {
    let book = &book_of(payload, "callout")?;
    let natural = Constraints::natural(payload.width);
    match card_of(payload)? {
        Card::Callout { id, callout, style } => Ok(CalloutCard { callout: &callout, style: &style, id: &id, images: &BTreeMap::new(), scope: None }.layout(&natural, book)?.min_height),
        Card::Failed(card) => Ok(card.layout(&Constraints::natural(payload.width), book)?.min_height),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn render(payload: &Payload) -> Result<String, Diagnostic> {
        render_sized(payload).map(|(svg, _)| svg)
    }

    fn fonts_dir() -> String {
        let manifest = env!("CARGO_MANIFEST_DIR");
        format!("{manifest}/../../../src/dbt_charts/core/render/fonts")
    }

    fn test_fonts() -> measure::FontBook {
        measure::FontBook::load_dir(&fonts_dir()).expect("test fonts load")
    }

    fn font_json(color: &str, size: f64, weight: &str) -> serde_json::Value {
        serde_json::json!({
            "family": "Inter Variable, sans-serif",
            "color": color,
            "size": size,
            "weight": weight,
        })
    }

    fn callout_payload(title: Option<&str>, message: &str) -> serde_json::Value {
        serde_json::json!({
            "resolved": {
                "id": "t",
                "chart_type": "callout",
                "title": title,
                "message": message,
                "style": {
                    "preferred_width": 300.0,
                    "tone": "positive",
                    "background": "#e6f4ea",
                    "border": {"width": 1.0, "color": "#0f7b3e", "radius": 6.0},
                    "padding": {"top": 16.0, "right": 16.0, "bottom": 16.0, "left": 16.0},
                    "section_gap": 8.0,
                    "bold_font_weight": "600",
                    "code_family": "'Source Code Pro', monospace",
                    "title": {"font": font_json("#0f7b3e", 14.0, "600"), "y_offset": 0.0},
                    "message": {"font": font_json("#1a3d29", 13.0, "400"), "y_offset": 0.0}
                }
            },
            "rows": [],
            "width": 300.0,
            "height": 100.0,
            "background": null,
            "fonts_dir": fonts_dir(),
            "padding": null
        })
    }

    #[test]
    fn renders_title_and_message_as_svg_text() {
        let json = callout_payload(Some("**Checks passed**"), "All good.");
        let payload: Payload = serde_json::from_value(json).unwrap();
        let svg = render(&payload).expect("callout renders");
        assert!(svg.starts_with("<svg"), "{svg}");
        assert!(svg.contains("dbt-chart-callout"), "{svg}");
        assert!(svg.contains("data-authored-kind=\"title\""), "{svg}");
        assert!(svg.contains("Checks"), "{svg}");
        assert!(svg.contains("All good."), "{svg}");
        assert!(svg.contains("fill=\"#e6f4ea\""), "{svg}");
        assert!(svg.contains("stroke=\"#0f7b3e\""), "{svg}");
    }

    #[test]
    fn a_code_chip_starts_where_the_painted_bold_before_it_ends() {
        let mut json = callout_payload(None, "**Owner role:** `role_group` rest");
        json["width"] = serde_json::json!(600.0);
        let payload: Payload = serde_json::from_value(json).unwrap();
        let svg = render(&payload).expect("callout renders");
        let chip = svg.split("<rect").find(|r| r.contains("rgba(0,0,0,0.07)")).expect("a chip");
        let x: f64 = chip.split("x=\"").nth(1).unwrap().split('"').next().unwrap().parse().unwrap();
        let inter = format!("{}/InterVariable.ttf", fonts_dir());
        let bold = measure::fonts::cached_measurer(&inter, 0, Some(600.0));
        let regular = measure::fonts::cached_measurer(&inter, 0, None);
        let chip_left = bold.measure("Owner role:", 13.0) + regular.measure(" ", 13.0);
        assert!((x - chip_left).abs() < 0.01, "chip x {x}, preceding text ends at {chip_left}");
    }

    #[test]
    fn markdown_code_paints_in_the_theme_code_font_it_is_measured_in() {
        let json = callout_payload(None, "use `x`");
        let payload: Payload = serde_json::from_value(json).unwrap();
        let svg = render(&payload).expect("callout renders");
        let code_rule = svg.lines().find(|l| l.contains("-code {")).expect("a code rule");
        assert!(code_rule.contains("Source Code Pro"), "{code_rule}");
    }

    #[test]
    fn no_title_skips_the_title_group() {
        let json = callout_payload(None, "Just a message.");
        let payload: Payload = serde_json::from_value(json).unwrap();
        let svg = render(&payload).expect("callout renders");
        assert!(!svg.contains("data-authored-kind=\"title\""), "{svg}");
        assert!(svg.contains("Just a message."), "{svg}");
    }

    #[test]
    fn height_grows_to_fit_natural_content() {
        let long = "Line one.\n\nLine two.\n\nLine three.\n\nLine four.\n\nLine five.";
        let mut json = callout_payload(Some("Title"), long);
        json["height"] = serde_json::json!(60.0);
        let payload: Payload = serde_json::from_value(json).unwrap();
        let svg = render(&payload).expect("callout renders");
        let h: f64 = svg
            .split("height=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!(h > 60.0, "grows past the requested slot height: {h}");
    }

    #[test]
    fn card_rect_prints_whole_numbers_bare() {
        let mut json = callout_payload(Some("Title"), "Message.");
        json["resolved"]["style"]["border"] =
            serde_json::json!({"width": 1.0, "color": "#0f7b3e", "radius": 4.0});
        let payload: Payload = serde_json::from_value(json).unwrap();
        let svg = render(&payload).expect("callout renders");
        assert!(svg.contains("width=\"300\""), "{svg}");
        assert!(svg.contains("stroke-width=\"1\""), "{svg}");
        assert!(svg.contains("rx=\"4\""), "{svg}");
    }

    /// `_callout_md_renderer` builds the renderer with `fetch_image_sizes=False`
    /// (`callout.py:123`), so `renderer.py::_render_image_block:2207-2208` never
    /// reads a source: authored dims size the image, and the block flows between
    /// paragraphs at the message's own content width (300 - 16 - 16).
    #[test]
    fn message_image_with_authored_dims_flows_between_paragraphs() {
        let message =
            "Thanks.\n\n![Acme Corp](https://example.com/acme.svg){width=48 height=24}\n\nMore.";
        let payload: Payload = serde_json::from_value(callout_payload(None, message)).unwrap();
        let svg = render(&payload).expect("callout renders");
        assert!(
            svg.contains(
                "<image x=\"0\" y=\"24.05\" width=\"48\" height=\"24\" \
                 href=\"https://example.com/acme.svg\" \
                 preserveAspectRatio=\"xMidYMid meet\"/>"
            ),
            "{svg}"
        );
        assert!(svg.contains("<title>Acme Corp</title>"), "{svg}");
    }

    /// A width with no height takes `width / image_fallback_aspect_ratio`
    /// (`renderer.py:2270-2272`, 16:9 by `style.py:252`); the alt and the
    /// href collapse space runs as `collapse_spaces` does (`renderer.py:2280,2290`).
    #[test]
    fn message_image_without_a_height_paints_at_the_fallback_ratio() {
        let message = "![A \"quoted\" <alt> & more](https://example.com/missing.png){width=120}";
        let payload: Payload = serde_json::from_value(callout_payload(None, message)).unwrap();
        let svg = render(&payload).expect("callout renders");
        assert!(
            svg.contains(
                "<image x=\"0\" y=\"0\" width=\"120\" height=\"67.5\" \
                 href=\"https://example.com/missing.png\" preserveAspectRatio=\"xMidYMid meet\"/>"
            ),
            "{svg}"
        );
        assert!(
            svg.contains("<title>A &quot;quoted&quot; &lt;alt&gt; &amp; more</title>"),
            "{svg}"
        );
    }

    /// Python rewrites a project image to the `data:` URI its host read before the payload is built,
    /// so one that arrives as a path is the host's broken contract rather than drawn from a file.
    #[test]
    fn a_project_image_path_in_a_payload_is_a_broken_contract() {
        let message = "![Logo](assets/logo.png){width=32}";
        let payload: Payload = serde_json::from_value(callout_payload(None, message)).unwrap();
        let err = render(&payload).expect_err("refuses");
        assert!(err.contains("reaches layout with no `data:` URI"), "{err}");
    }

    /// The title takes the same fetch-off renderer (`callout.py:218-226`).
    #[test]
    fn title_image_is_laid_out_without_a_size_fetch() {
        let title = "Release notes\n\n![Logo](https://example.com/logo.svg){width=32 height=32}";
        let payload: Payload =
            serde_json::from_value(callout_payload(Some(title), "Shipped.")).unwrap();
        let svg = render(&payload).expect("callout renders");
        assert!(
            svg.contains(
                "<image x=\"0\" y=\"25.9\" width=\"32\" height=\"32\" \
                 href=\"https://example.com/logo.svg\" \
                 preserveAspectRatio=\"xMidYMid meet\"/>"
            ),
            "{svg}"
        );
    }

    const CODE_URL: &str = "https://docs.example.com/reference/errors/#err-kpi-no-data";

    fn placard_payload(hint: Option<&str>, code_url: &str) -> serde_json::Value {
        let mut json = callout_payload(None, "Query returned <0 rows> for _name_.");
        json["resolved"]["placard"] = serde_json::json!({
            "code": "ERR-KPI-NO-DATA",
            "code_url": code_url,
            "hint": hint,
            "chart_title": null,
            "chart_title_font": font_json("#222222", 16.0, "600"),
            "chart_title_baseline": 0.0,
            "tile_top": 0.0,
            "content_left": 16.0,
        });
        json["resolved"]["style"]["stripe_color"] = serde_json::json!("#e0e0e0");
        json
    }

    fn placard_svg(json: serde_json::Value) -> String {
        let payload: Payload = serde_json::from_value(json).unwrap();
        render(&payload).expect("placard renders")
    }

    #[test]
    fn the_placard_link_speaks_the_board_language() {
        let mut json = placard_payload(None, CODE_URL);
        json["board_style"] = serde_json::json!({
            "font": "Inter", "text_mark_font": {"family": "Inter", "size": 11.0}, "secondary_color": null, "tones": null,
            "title_case": null, "continuous_height": null,
            "format_locale": ::bind::formats::locale::en_us_wire(), "language": "de", "time_locale": ::bind::time_locale::en_us_wire()
        });
        let payload: Payload = serde_json::from_value(json).unwrap();
        let svg = display_text::language::with_language(display_text::language::Language::new("de").unwrap(), || {
            render(&payload)
        })
        .expect("placard renders");
        assert!(svg.contains(">Über diesen Fehler</text></a>"), "{svg}");
        assert!(!svg.contains("About this error"), "{svg}");
    }

    #[test]
    fn a_card_with_no_board_names_its_language_on_the_payload() {
        let mut json = placard_payload(None, CODE_URL);
        json["language"] = serde_json::json!("de");
        let payload: Payload = serde_json::from_value(json).unwrap();
        let (svg, _) = crate::render_sized(&payload, &test_fonts()).expect("placard renders");
        assert!(svg.contains(">Über diesen Fehler</text></a>"), "{svg}");
    }

    #[test]
    fn placard_paints_headline_message_hint_and_a_closing_link() {
        let svg = placard_svg(placard_payload(Some("Check the \"query\"."), CODE_URL));
        let at = |needle: &str| svg.find(needle).unwrap_or_else(|| panic!("{needle}: {svg}"));
        // Headline code, message, hint, then the link last.
        assert!(
            at("ERR-KPI-NO-DATA") < at("Query returned")
                && at("Query returned") < at("Check the")
                && at("Check the") < at("About this error"),
            "{svg}"
        );
        // The code is mono body ink, neither a link nor underlined.
        assert!(
            svg.contains("font-family=\"&apos;Source Code Pro&apos;, monospace\" fill=\"#1a3d29\">ERR-KPI-NO-DATA</text>"),
            "{svg}"
        );
        assert!(!svg.contains("ERR-KPI-NO-DATA</text></a>"), "{svg}");
        // The one link is underlined ink and ends on the code's own anchor.
        assert_eq!(svg.matches("<a ").count(), 1, "{svg}");
        assert!(
            svg.contains(&format!(
                "<a href=\"{CODE_URL}\" target=\"_blank\"><text x=\"28\""
            )) && svg.contains("text-decoration=\"underline\" fill=\"#1a3d29\">About this error</text></a>"),
            "{svg}"
        );
        // Plain text: markdown specials stay literal, quotes use html.escape.
        assert!(svg.contains(">Query returned &lt;0 rows&gt; for _name_.</text>"), "{svg}");
        assert!(svg.contains(">Check the &quot;query&quot;.</text>"), "{svg}");
        assert!(!svg.contains("font-style=\"italic\"") && !svg.contains("<style"), "{svg}");
    }

    #[test]
    fn placard_draws_the_warning_glyph_from_primitives() {
        let svg = placard_svg(placard_payload(None, CODE_URL));
        assert!(svg.contains("<path d=\"M6.5,0.9L12.3,11.1L0.7,11.1Z\" fill=\"none\""), "{svg}");
        assert!(svg.contains("<circle"), "{svg}");
        assert!(!svg.contains('\u{26a0}'), "{svg}");
    }

    #[test]
    fn placard_stripes_are_a_static_pattern_the_tile_fills_with() {
        let svg = placard_svg(placard_payload(None, CODE_URL));
        assert!(svg.contains("<pattern width=\"8\" height=\"8\" patternTransform=\"rotate(45)\" id=\"err-stripes-"), "{svg}");
        assert!(svg.contains("patternTransform=\"rotate(45)\""), "{svg}");
        assert!(svg.contains("fill=\"#e0e0e0\""), "{svg}");
        assert!(svg.contains("fill=\"url(#err-stripes-"), "{svg}");
    }

    /// The plate's `(x, y, width, height)`: the one rect with the plate's radius.
    fn plate_of(svg: &str) -> (f64, f64, f64, f64) {
        let rect = svg
            .split("<rect ")
            .map(|r| r.split("/>").next().unwrap_or(r))
            .find(|r| r.contains("rx=\"3\""))
            .unwrap_or_else(|| panic!("plate: {svg}"));
        let attr = |name: &str| -> f64 {
            rect.split(&format!(" {name}=\"")).nth(1).or_else(|| rect.strip_prefix(&format!("{name}=\"")))
                .and_then(|r| r.split('"').next())
                .and_then(|v| v.parse().ok())
                .unwrap_or_else(|| panic!("{name}: {rect}"))
        };
        (attr("x"), attr("y"), attr("width"), attr("height"))
    }

    #[test]
    fn placard_plate_sits_inset_in_the_panel_and_its_text_a_padding_further() {
        let svg = placard_svg(placard_payload(None, CODE_URL));
        let (x, y, _, _) = plate_of(&svg);
        assert!(x > 0.0 && y > 0.0, "stripes show left of and above the plate: {svg}");
        // The glyph starts a plate padding in from the plate's edge.
        assert!(svg.contains(&format!("translate({},", print::geometry(x + 12.0))), "{svg}");
        assert!(svg.contains("rx=\"3\""), "{svg}");
    }

    #[test]
    fn a_wide_placard_caps_its_text_block_at_a_readable_column() {
        let mut json = placard_payload(None, CODE_URL);
        json["resolved"]["message"] = serde_json::json!("word ".repeat(200));
        json["width"] = serde_json::json!(1200.0);
        let svg = placard_svg(json);
        let (_, _, plate, _) = plate_of(&svg);
        // 40 ch of 13px body text (a "0" is about 0.62em) is well under the tile's width.
        assert!(plate < 40.0 * 13.0 * 0.7 + 2.0 * 12.0, "{plate}");
        assert!(plate > 150.0, "{plate}");
    }

    #[test]
    fn a_narrow_placard_wraps_the_code_at_its_hyphens_and_never_truncates_it() {
        let mut json = placard_payload(None, CODE_URL);
        json["resolved"]["placard"]["code"] = serde_json::json!("ERR-CHART-COLUMN-NOT-IN-RESULT");
        json["width"] = serde_json::json!(150.0);
        let svg = placard_svg(json);
        let code_lines: Vec<&str> = svg
            .split("font-family=\"&apos;Source Code Pro&apos;, monospace\"")
            .skip(1)
            .map(|rest| rest.split('>').nth(1).unwrap().split('<').next().unwrap())
            .collect();
        assert!(code_lines.len() > 1, "{svg}");
        assert!(code_lines[..code_lines.len() - 1].iter().all(|l| l.ends_with('-')), "{code_lines:?}");
        assert_eq!(code_lines.concat(), "ERR-CHART-COLUMN-NOT-IN-RESULT");
    }

    #[test]
    fn placard_keeps_the_chart_title_above_a_tile_that_moves_down_with_it() {
        let mut json = placard_payload(None, CODE_URL);
        json["resolved"]["placard"]["chart_title"] = serde_json::json!("revenue by region");
        json["resolved"]["placard"]["chart_title_baseline"] = serde_json::json!(30.0);
        json["resolved"]["placard"]["tile_top"] = serde_json::json!(40.0);
        json["resolved"]["placard"]["chart_title_font"]["case"] = serde_json::json!("title");
        let titled: Payload = serde_json::from_value(json).unwrap();
        let bare: Payload = serde_json::from_value(placard_payload(None, CODE_URL)).unwrap();
        let (svg, titled_height) = render_sized(&titled).unwrap();
        let (_, bare_height) = render_sized(&bare).unwrap();
        // The tile starts where the band says, and the title is cased as a healthy one is.
        assert!((titled_height - bare_height - 40.0).abs() < 1e-9);
        assert!(svg.contains("y=\"40\""), "{svg}");
        assert!(svg.contains("x=\"16\" y=\"30\"") && !svg.contains("revenue by region"), "{svg}");
        assert!(svg.find("Revenue by Region") < svg.find("ERR-KPI-NO-DATA"), "{svg}");
    }

    #[test]
    fn placard_without_a_hint_paints_none() {
        let svg = placard_svg(placard_payload(None, CODE_URL));
        assert!(!svg.contains("Fix it"), "{svg}");
    }

    #[test]
    fn placard_refuses_an_unsafe_href() {
        let json = placard_payload(None, "javascript:alert(1)");
        let payload: Payload = serde_json::from_value(json).unwrap();
        let err = render(&payload).expect_err("refuses");
        assert!(err.contains("ERR-LINK-SCHEME-UNSAFE-AT-RENDER"), "{err}");
    }

    #[test]
    fn placard_natural_height_counts_the_hint() {
        let bare: Payload = serde_json::from_value(placard_payload(None, CODE_URL)).unwrap();
        let full: Payload = serde_json::from_value(placard_payload(Some("Fix it."), CODE_URL)).unwrap();
        let (_, bare_height) = render_sized(&bare).unwrap();
        let (_, full_height) = render_sized(&full).unwrap();
        // One more line of body text plus its gap.
        assert!((full_height - bare_height - (4.0 + 13.0 * 1.35)).abs() < 1e-9, "{bare_height} {full_height}");
    }

    #[test]
    fn natural_height_is_independent_of_the_slot_height() {
        let mut json = callout_payload(Some("Title"), "Message.");
        json["height"] = serde_json::json!(0.0);
        let small: Payload = Deserialize::deserialize(&json).unwrap();
        json["height"] = serde_json::json!(500.0);
        let tall: Payload = serde_json::from_value(json).unwrap();
        let (small_svg, small_height) = render_sized(&small).unwrap();
        let (tall_svg, tall_height) = render_sized(&tall).unwrap();
        assert_eq!(small_height, tall_height);
        assert!(small_height >= 60.0);
        assert!(small_svg.contains(&format!("height=\"{}\"", print::number(small_height))));
        assert!(tall_svg.contains("height=\"500\""), "{tall_svg}");
    }

    #[test]
    fn placard_overflow_records_no_truncation_warning() {
        let long = "word ".repeat(400);
        let mut json = placard_payload(None, CODE_URL);
        json["resolved"]["message"] = serde_json::json!(long);
        let payload: Payload = serde_json::from_value(json).unwrap();
        let (rendered, warnings) = diagnostic::collect(|| render(&payload));
        rendered.expect("placard renders");
        assert!(warnings.is_empty(), "{warnings:?}");

        let json = callout_payload(None, &long);
        let payload: Payload = serde_json::from_value(json).unwrap();
        let (rendered, warnings) = diagnostic::collect(|| render(&payload));
        rendered.expect("callout renders");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
    }

    #[test]
    fn a_message_taller_than_its_cap_warns_with_the_authored_text() {
        let message = "line\n\n".repeat(30);
        let payload: Payload = serde_json::from_value(callout_payload(None, &message)).unwrap();
        let (svg, warnings) = diagnostic::collect(|| render(&payload));
        svg.expect("renders");
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].code, "WARN-CALLOUT-TEXT-TRUNCATED");
        assert_eq!(
            serde_json::to_value(&warnings[0].params).unwrap(),
            serde_json::json!({"chart_id": "t", "authored_field": "message", "authored_text": message})
        );
    }

    #[test]
    fn a_message_within_its_cap_warns_nothing() {
        let payload: Payload = serde_json::from_value(callout_payload(None, "Shipped.")).unwrap();
        let (svg, warnings) = diagnostic::collect(|| render(&payload));
        svg.expect("renders");
        assert!(warnings.is_empty());
    }

    /// mdsvg escapes `\t`, `\n` and `\r` as character references; the card
    /// keeps them rather than printing the raw characters.
    #[test]
    fn whitespace_in_markdown_text_prints_as_character_references() {
        let message = "a\tb\n\n```\nx\ty\n```";
        let payload: Payload = serde_json::from_value(callout_payload(None, message)).unwrap();
        let svg = render(&payload).expect("renders");
        assert!(svg.contains(">x&#9;y</text>"), "{svg}");
        assert!(!svg.contains('\t'), "{svg:?}");
    }

    /// mdsvg closes only `image`, `rect`, `line` and `circle` as `<x/>`; an
    /// empty table cell stays a `<text></text>` pair.
    #[test]
    fn an_empty_markdown_element_keeps_the_close_tag_mdsvg_wrote() {
        let payload: Payload =
            serde_json::from_value(callout_payload(None, "| h |\n|---|\n|   |")).unwrap();
        let svg = render(&payload).expect("renders");
        assert!(svg.contains("text-anchor=\"start\"></text>"), "{svg}");
    }
}
