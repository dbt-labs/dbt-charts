//! `render/contrast_warning.py`: the check that a board's text paints legibly on the canvas under it, and the walk
//! that gives each text block that canvas. A block's heading and body ink are each held to the WCAG floor
//! ([`check_markdown_contrast`]); a canvas no color parser can read (a pattern, a gradient, a `url()`) makes the
//! result unknown from that layer down, and an unknown canvas is never warned on ([`composite_over_canvas`]).

use board_model::facet::FontWeightValue;
use board_model::style::style::Style;
use dbt_charts_color::{composite_over, parse_css_color, rgb01_to_hex, wcag_contrast, LARGE_TEXT_MIN_RATIO, TEXT_MIN_RATIO};
use diagnostic::{diag, Diagnostic};
use mdsvg::types::AnyBlock;
use serde_json::Value;

use crate::markdown_style::heading_ramp;

/// WCAG's "large text": at least 24px at any weight, or 14pt (18.67px) bold.
const LARGE_TEXT_PX: f64 = 24.0;
const LARGE_BOLD_TEXT_PX: f64 = 18.6667;

/// The painted canvas of a layer drawing `background` over `parent` (`composite_over_canvas`): `None` when
/// `background` is no color the parser reads, or is not opaque and `parent` is itself unknown.
pub fn composite_over_canvas(background: &str, parent: Option<&str>) -> Option<String> {
    let (r, g, b, a) = parse_css_color(background).ok()?;
    if a >= 1.0 {
        return Some(rgb01_to_hex(r, g, b));
    }
    let (under_r, under_g, under_b, _) = parse_css_color(parent?).ok()?;
    let (r, g, b, _) = composite_over((r, g, b, a), (under_r, under_g, under_b, 1.0));
    Some(rgb01_to_hex(r, g, b))
}

/// The canvas a layout's items paint on: its own background over the canvas it sits on, `parent` (`_build_board_content_items`),
/// which is that canvas itself when the background is empty.
pub fn items_canvas(background: &str, parent: Option<&str>) -> Option<String> {
    if background.is_empty() {
        return parent.map(str::to_string);
    }
    composite_over_canvas(background, parent)
}

/// `is_large_text`.
fn is_large_text(size: f64, weight: &FontWeightValue) -> bool {
    if size >= LARGE_TEXT_PX {
        return true;
    }
    if size < LARGE_BOLD_TEXT_PX {
        return false;
    }
    match weight {
        FontWeightValue::Number(n) => *n >= 700.0,
        FontWeightValue::Name(name) => matches!(name.trim().to_lowercase().as_str(), "bold" | "700" | "800" | "900"),
    }
}

/// `check_text_contrast`: the warning for `ink` painted on the opaque `background`, when the pair misses its floor.
/// An ink no parser reads, or one fully transparent, paints nothing to check.
fn check_text_contrast(element: &str, key: &str, ink: &str, background: &str, (size, weight): (f64, &FontWeightValue), path: Option<&str>) -> Result<Option<Diagnostic>, Diagnostic> {
    let Ok((r, g, b, a)) = parse_css_color(ink) else { return Ok(None) };
    if a <= 0.0 {
        return Ok(None);
    }
    let ink_hex = if a >= 1.0 {
        rgb01_to_hex(r, g, b)
    } else {
        let (under_r, under_g, under_b, _) = parse_css_color(background).map_err(diag::err_internal)?;
        let (r, g, b, _) = composite_over((r, g, b, a), (under_r, under_g, under_b, 1.0));
        rgb01_to_hex(r, g, b)
    };
    let ratio = wcag_contrast(&ink_hex, background).map_err(diag::err_internal)?;
    let large = is_large_text(size, weight);
    let floor = if large { LARGE_TEXT_MIN_RATIO } else { TEXT_MIN_RATIO };
    if ratio >= floor {
        return Ok(None);
    }
    let warning = diag::warn_low_text_contrast(element, ink_hex, background, ratio, floor, if large { "large" } else { "normal" }, key);
    let fix = format!("Set {key} to a color with more contrast against {background}.");
    let warning = warning.with_fix(fix);
    Ok(Some(match path {
        Some(path) => warning.at_path(diagnostic::ModelPath(path.split('.').map(String::from).collect())),
        None => warning,
    }))
}

/// `check_ink_contrast`: the warning for a scope's `style.roles.ink` on the canvas it draws in. The ink has no one font
/// size, so the large-text exception never applies. An unknown canvas is never warned on.
pub fn check_ink_contrast(ink: &str, canvas: Option<&str>) -> Result<Option<Diagnostic>, Diagnostic> {
    let Some(canvas) = canvas else { return Ok(None) };
    check_text_contrast("The board ink", "style.roles.ink", ink, canvas, (0.0, &FontWeightValue::Number(400.0)), None)
}

/// A scope's ink warning is recorded once per (ink, canvas) pair, and a text warning on a pair an earlier ink warning
/// holds is not recorded (`check_text_contrast`): the ink one names the key to edit.
pub fn without_repeated_inks(warnings: Vec<Diagnostic>) -> Vec<Diagnostic> {
    let is_ink = |w: &Diagnostic| w.params.get("key").and_then(Value::as_str) == Some("style.roles.ink");
    let mut seen: Vec<(Value, Value)> = Vec::new();
    warnings
        .into_iter()
        .filter(|w| {
            if w.code != diagnostic::codes::WARN_LOW_TEXT_CONTRAST.id {
                return true;
            }
            let pair = (w.params["ink"].clone(), w.params["background"].clone());
            if is_ink(w) {
                let fresh = !seen.contains(&pair);
                if fresh {
                    seen.push(pair);
                }
                fresh
            } else {
                !seen.contains(&pair)
            }
        })
        .collect()
}

/// `check_markdown_contrast`: one check per role a block's markdown paints. The heading's size is the smallest among
/// the levels present, as WCAG's large-text exception is a floor per size.
pub fn check_markdown_contrast(markdown: &str, style: &Style, background: Option<&str>, path: Option<&str>) -> Result<Vec<Diagnostic>, Diagnostic> {
    let Some(background) = background else { return Ok(Vec::new()) };
    let mut levels = Vec::new();
    let mut has_body = false;
    for block in mdsvg::parser::parse(markdown) {
        match block {
            AnyBlock::Heading(heading) => levels.push(heading.level),
            AnyBlock::Paragraph(_) | AnyBlock::UnorderedList(_) | AnyBlock::OrderedList(_) | AnyBlock::Table(_) | AnyBlock::RawHtmlBlock(_) => has_body = true,
            _ => {}
        }
    }
    let mut found = Vec::new();
    if !levels.is_empty() {
        let sizes = heading_ramp(style, "heading")?;
        let size = levels
            .iter()
            .map(|&level| sizes.get(usize::from(level) - 1).copied().ok_or_else(|| diag::err_internal("style.fonts.heading.sizes holds a size for every heading level")))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .fold(f64::INFINITY, f64::min);
        found.extend(check_text_contrast("Heading", "style.title.font.color", style.title.font.color.as_str(), background, (size, &style.title.font.weight), path)?);
    }
    if has_body {
        found.extend(check_text_contrast("Body text", "style.font.color", style.text.font.color.as_str(), background, (style.text.font.size, &style.text.font.weight), path)?);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INK: &str = "#1F3A68";
    const DARK: &str = "#161616";

    fn ink() -> Diagnostic {
        check_ink_contrast(INK, Some(DARK)).unwrap().unwrap()
    }

    fn text() -> Diagnostic {
        check_text_contrast("Heading", "style.title.font.color", INK, DARK, (16.0, &FontWeightValue::Number(400.0)), None).unwrap().unwrap()
    }

    fn keys(warnings: Vec<Diagnostic>) -> Vec<String> {
        without_repeated_inks(warnings).iter().map(|w| w.params["key"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn a_text_warning_after_the_ink_warning_on_its_pair_is_dropped() {
        assert_eq!(keys(vec![ink(), text()]), ["style.roles.ink"]);
    }

    #[test]
    fn two_scopes_on_one_pair_warn_once() {
        assert_eq!(keys(vec![ink(), ink()]), ["style.roles.ink"]);
    }

    #[test]
    fn a_text_warning_before_the_ink_warning_keeps_both() {
        assert_eq!(keys(vec![text(), ink()]), ["style.title.font.color", "style.roles.ink"]);
    }
}
