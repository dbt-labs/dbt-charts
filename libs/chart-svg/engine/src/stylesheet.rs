//! The body of a board's `<style>`: the `@font-face` block a host serves, then the page's rules.
//! The faces are `font_faces::SERVED`, generated from the Python registry.

use crate::font_faces::SERVED;

pub struct Face {
    pub family: &'static str,
    /// Further `@font-face` names for the same file (`fonts.py::VendoredFace.aliases`).
    pub aliases: &'static [&'static str],
    pub italic: bool,
    pub web_file: &'static str,
    pub weight: Option<(u32, u32)>,
    pub unicode_range: &'static [&'static str],
}

const EMOJI_FAMILY: &str = "Noto Emoji";
const FONTS_URL: &str = "/static/fonts";

/// One face's `@font-face` block under `family`, its `src` the url of the file a host serves or the bytes inline.
pub(crate) fn face_css(face: &Face, family: &str, src: &str) -> String {
    let format = if face.weight.is_some() { "woff2-variations" } else { "woff2" };
    let mut css = format!("@font-face {{\n  font-family: '{family}';\n  src: {src} format('{format}');\n");
    if let Some((low, high)) = face.weight {
        css.push_str(&format!("  font-weight: {low} {high};\n"));
    }
    if face.italic {
        css.push_str("  font-style: italic;\n");
    } else if face.weight.is_some() {
        css.push_str("  font-style: normal;\n");
    }
    css.push_str("  font-display: swap;\n");
    if !face.unicode_range.is_empty() {
        css.push_str(&format!("  unicode-range:\n    {};\n", face.unicode_range.join(",\n    ")));
    }
    css.push_str("}\n");
    css
}

/// The served `@font-face` declarations. The emoji face is declared only under `monochrome`;
/// otherwise the reader's own emoji font paints, or nothing does.
pub(crate) fn font_face_css(emoji_monochrome: bool) -> String {
    SERVED
        .iter()
        .filter(|face| face.family != EMOJI_FAMILY || emoji_monochrome)
        .flat_map(|face| {
            let src = format!("url('{FONTS_URL}/{}')", face.web_file);
            std::iter::once(face.family).chain(face.aliases.iter().copied()).map(move |family| face_css(face, family, &src))
        })
        .collect()
}

/// Whether the board's `style.emoji_mode` (`monochrome`, `system_default` or `disabled`) paints the emoji face.
pub fn emoji_monochrome(emoji_mode: &str) -> Result<bool, String> {
    match emoji_mode {
        "monochrome" => Ok(true),
        "system_default" | "disabled" => Ok(false),
        other => Err(format!("unknown emoji_mode {other:?}")),
    }
}

pub fn board_stylesheet(emoji_mode: &str) -> Result<String, String> {
    let monochrome = emoji_monochrome(emoji_mode)?;
    let text_presentation = if monochrome { "svg text { font-variant-emoji: text; }" } else { "" };
    Ok(format!(
        "\n\n\n{}\n{text_presentation}\n\n\n.dbt-chart {{\n    position: relative;\n}}\n\n",
        font_face_css(monochrome)
    ))
}
