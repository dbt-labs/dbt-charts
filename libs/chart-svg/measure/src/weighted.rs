//! The families `FONT_REGISTRY` vendors.

/// `fonts.registry_family` (`core/fonts.py`): the first stack entry, with any
/// `Source Serif` spelling naming the one vendored cut and an alias naming its family.
pub fn registry_family(family: &str) -> &str {
    let primary = family
        .split(',')
        .next()
        .unwrap_or_default()
        .trim()
        .trim_matches(|c| c == '\'' || c == '"');
    if primary.starts_with("Source Serif") {
        return "Source Serif 4";
    }
    aliased(primary)
}

/// The registry family `name` is an alias of, else `name`.
pub fn aliased(name: &str) -> &str {
    REGISTRY_ALIASES
        .iter()
        .find(|(alias, _)| alias.eq_ignore_ascii_case(name))
        .map_or(name, |(_, family)| family)
}

/// `FONT_REGISTRY`'s aliases: a further `@font-face` name for a family's files.
const REGISTRY_ALIASES: &[(&str, &str)] = &[("Inter", "Inter Variable")];

/// `FONT_REGISTRY`'s families, pinned with [`REGISTRY_ALIASES`] by `tests/fixtures/registry_families.json`.
pub const REGISTRY_FAMILIES: &[&str] = &[
    "Inter Variable",
    "Noto Emoji",
    "Source Code Pro",
    "Source Serif 4",
];

/// Whether the Python registry vendors the stack's primary family: a family it does not vendor
/// has no bold or italic face.
pub fn is_registry_family(family: &str) -> bool {
    REGISTRY_FAMILIES.contains(&registry_family(family))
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
}
