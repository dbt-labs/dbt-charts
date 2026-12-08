//! Utility functions for mdsvg.
//!
//! Transliterated from `libs/markdown-svg/src/mdsvg/utils.py`.

/// Collapse runs of 2+ spaces to one (single spaces kept): an SVG `<text>`
/// renders them as one anyway, and layout measured them as one.
pub fn collapse_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        out.push(ch);
        if ch == ' ' {
            while chars.peek() == Some(&' ') {
                chars.next();
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapse_spaces_keeps_single_spaces() {
        assert_eq!(collapse_spaces("a   b"), "a b");
        assert_eq!(collapse_spaces("a b"), "a b");
    }
}
