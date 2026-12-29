//! A board card's footer, and the one picture a host serves of a board with its title already in that footer. A page draws
//! the frame and loads the picture into it, so both take the footer's geometry and type from here.

use std::sync::LazyLock;

use measure::shaped::{Font, FontBook};

/// A card's frame, footer and title, as the host's folder pages draw a board: `_dashboard_card.html`.
pub const CARD_RADIUS: f64 = 8.0;
pub const CARD_FOOTER_PADDING_X: f64 = 12.0;
const CARD_FOOTER_PADDING_Y: f64 = 10.0;
pub const TITLE_FAMILY: &str = "'Inter Variable', 'Noto Emoji', Inter, system-ui, sans-serif";
pub const TITLE_SIZE: f64 = 13.0;
pub const TITLE_WEIGHT: f32 = 550.0;
/// In ems.
pub const TITLE_TRACKING: f64 = -0.02;
const TITLE_LINE: f64 = 18.0;
pub const CARD_FOOTER_HEIGHT: f64 = TITLE_LINE + 2.0 * CARD_FOOTER_PADDING_Y;

const TITLE_FONT: Font = Font { family: TITLE_FAMILY, size: TITLE_SIZE, weight: Some(TITLE_WEIGHT), italic: false, features: &[] };

/// `title`, or as much of it as the footer of a card `width` wide holds with an ellipsis.
pub fn cut_title(book: &FontBook, title: &str, width: f64) -> Result<String, String> {
    measure::fit::truncate(title, width - 2.0 * CARD_FOOTER_PADDING_X, |text| Ok(book.run(text, &TITLE_FONT)?.advance))
}

/// How far below the picture the title's baseline sits.
pub fn title_baseline(book: &FontBook) -> Result<f64, String> {
    let line = book.run("x", &TITLE_FONT)?;
    Ok(CARD_FOOTER_PADDING_Y + (TITLE_LINE - line.ascent - line.descent) / 2.0 + line.ascent)
}

/// A board's `thumbnail` drawn `width` by `height` from its top, over a footer with `title` in `ink` on `paper` (CSS
/// colors): what a card that writes no title loads. A picture inside a page loads no font, so the title is outlines; one the shipped faces
/// cannot draw is text in the viewer's own fonts. No thumbnail leaves the picture's area clear, for what is beneath to show.
pub fn titled_thumbnail(book: &FontBook, thumbnail: Option<&str>, title: &str, width: f64, height: f64, ink: &str, paper: &str) -> Result<String, String> {
    let picture = thumbnail.map_or(Ok(String::new()), |svg| placed(svg, width, height))?;
    let shown = cut_title(book, title, width)?;
    let (x, y) = (CARD_FOOTER_PADDING_X, height + title_baseline(book)?);
    let ink = print::xml_escape_attr(ink);
    let words = match book.outline(&shown, &TITLE_FONT, TITLE_TRACKING * TITLE_SIZE)? {
        Some(path) => format!(r#"<path transform="translate({x} {y:.2})" fill="{ink}" d="{path}"/>"#),
        None => format!(
            r#"<text x="{x}" y="{y:.2}" font-family="{TITLE_FAMILY}" font-size="{TITLE_SIZE}" font-weight="{TITLE_WEIGHT}" letter-spacing="{TITLE_TRACKING}em" fill="{ink}">{}</text>"#,
            print::xml_escape(&shown)
        ),
    };
    let total = height + CARD_FOOTER_HEIGHT;
    Ok(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{total}" viewBox="0 0 {width} {total}" preserveAspectRatio="none"><title>{}</title>{picture}<rect y="{height}" width="{width}" height="{CARD_FOOTER_HEIGHT}" fill="{}"/>{words}</svg>"#,
        print::xml_escape(title),
        print::xml_escape_attr(paper),
    ))
}

/// The drawing `svg` as a nested one `width` by `height`, filled from its top.
fn placed(svg: &str, width: f64, height: f64) -> Result<String, String> {
    static ROOT: LazyLock<Result<regex::Regex, regex::Error>> = LazyLock::new(|| regex::Regex::new(r#"<svg\b(?:[^>"']|"[^"]*"|'[^']*')*>"#));
    static BOX: LazyLock<Result<regex::Regex, regex::Error>> = LazyLock::new(|| regex::Regex::new(r#"\s(?:x|y|width|height|preserveAspectRatio)=(?:"[^"]*"|'[^']*')"#));
    let (root, sides) = (ROOT.as_ref().map_err(|e| e.to_string())?, BOX.as_ref().map_err(|e| e.to_string())?);
    let found = root.find(svg).ok_or("a thumbnail has no <svg> root")?;
    let kept = sides.replace_all(found.as_str(), "");
    let drawing = svg.get(found.end()..).unwrap_or_default();
    Ok(format!(
        r#"<svg x="0" y="0" width="{width}" height="{height}" preserveAspectRatio="xMinYMin slice"{}{drawing}"#,
        kept.trim_start_matches("<svg")
    ))
}

#[cfg(test)]
#[path = "card_tests.rs"]
mod tests;
