//! The vendored families whose font has a `tnum` feature.

/// The vendored families whose font has `tnum`.
const TNUM_FAMILIES: &[&str] = &["Inter Variable", "Source Serif 4"];

/// Whether a font slot paints tabular digits. The PRIMARY
/// (first-listed) family in a CSS font stack, quote/whitespace-stripped, is a vendored family with
/// a `tnum` feature, and `tnum` is among the slot's `features` -- correct regardless of what a later
/// stack entry (an emoji fallback) happens to be.
pub fn font_is_tabular(family_stack: &str, features: &[impl AsRef<str>]) -> bool {
    let primary = family_stack.split(',').next().unwrap_or("").trim().trim_matches(['\'', '"']);
    TNUM_FAMILIES.contains(&primary) && features.iter().any(|f| f.as_ref() == "tnum")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_primary_stack_entry_and_the_tnum_feature_decide() {
        assert!(font_is_tabular("'Inter Variable', Inter, sans-serif", &["tnum"]));
        assert!(font_is_tabular("Source Serif 4", &["onum", "tnum"]));
        assert!(!font_is_tabular("'Inter Variable', Inter, sans-serif", &[] as &[&str]));
        assert!(!font_is_tabular("'Inter Variable'", &["onum"]));
        assert!(!font_is_tabular("Inter, 'Inter Variable'", &["tnum"]));
        assert!(!font_is_tabular("Georgia, serif", &["tnum"]));
        assert!(!font_is_tabular("", &["tnum"]));
    }

    #[test]
    fn an_emoji_fallback_after_the_primary_changes_nothing() {
        assert!(font_is_tabular("'Inter Variable', 'Noto Emoji', Inter, system-ui, sans-serif", &["tnum"]));
    }
}
