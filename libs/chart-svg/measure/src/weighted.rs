//! The width of text set in one weighted, possibly italic or tabular face: the
//! HVAR-exact `mdsvg` measurer Python's `get_weighted_font_measurer` models.

use crate::FontBook;

/// `fonts.registry_family` (`core/fonts.py`): the first stack entry, with any
/// `Source Serif` spelling naming the one vendored cut.
pub fn registry_family(family: &str) -> &str {
    let primary = family
        .split(',')
        .next()
        .unwrap_or_default()
        .trim()
        .trim_matches(|c| c == '\'' || c == '"');
    if primary.starts_with("Source Serif") {
        "Source Serif 4"
    } else {
        primary
    }
}

/// `FONT_REGISTRY`'s families (`fonts.py`), pinned by `tests/fixtures/registry_families.json`.
pub const REGISTRY_FAMILIES: &[&str] = &[
    "Inter Variable",
    "Noto Emoji",
    "Source Code Pro",
    "Source Serif 4",
];

/// Whether the Python registry vendors the stack's primary family (`_face_for` finds a registry
/// row). A family it does not vendor has no bold or italic face: mdsvg estimates those runs from
/// the regular face.
pub fn is_registry_family(family: &str) -> bool {
    REGISTRY_FAMILIES.contains(&registry_family(family))
}

/// The vendored font `get_weighted_font_measurer` measures with: the family's
/// italic when one is registered (Inter Variable, Source Serif 4), else
/// `get_font_path` (`core/fonts.py`) — Source Serif keeps its own file, every other family is Inter.
pub fn font_file(family: &str, italic: bool) -> &'static str {
    match (registry_family(family), italic) {
        ("Source Serif 4", true) => "Source Serif 4 Italic",
        ("Inter Variable", true) => "Inter Variable Italic",
        ("Source Serif 4", false) => "Source Serif 4",
        _ => "Inter Variable",
    }
}

/// `get_weighted_font_measurer(family, weight, italic=)`
/// (`core/font_measure.py`) at `size`, through the HVAR-exact `mdsvg` measurer, with the slot's
/// OpenType `features` on.
pub fn weighted_width(
    book: &FontBook,
    family: &str,
    features: &[String],
    weight: &str,
    italic: bool,
    size: f64,
    text: &str,
) -> Result<f64, String> {
    let file = book.measurer(font_file(family, italic))?;
    let axis = crate::fonts::css_weight_axis(weight)?;
    crate::fonts::cached_measurer(&file.font_path, 0, axis).measure_featured(text, size, features)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registry_family_is_the_first_stack_entry_with_every_source_serif_spelling_folded() {
        assert_eq!(registry_family("'Inter Variable', 'Noto Emoji', sans-serif"), "Inter Variable");
        assert_eq!(registry_family("\"Georgia\", serif"), "Georgia");
        assert_eq!(registry_family("Source Serif Pro, serif"), "Source Serif 4");
        assert_eq!(registry_family(""), "");
    }

    #[test]
    fn the_font_file_follows_family_and_italic() {
        assert_eq!(font_file("'Source Serif Pro', serif", true), "Source Serif 4 Italic");
        assert_eq!(font_file("Source Serif 4", false), "Source Serif 4");
        assert_eq!(font_file("Inter Variable, sans-serif", true), "Inter Variable Italic");
        assert_eq!(font_file("Georgia", false), "Inter Variable");
    }
}
