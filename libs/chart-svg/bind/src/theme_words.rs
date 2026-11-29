//! The words a theme leaves on `auto`, in the board language (`_bake_theme_words`,
//! `compile/resolve/style/board.py`).

use board_model::style::board::PlaceholderStyle;
use board_model::style::style::Style;
use diagnostic::{diag, Diagnostic};

/// The brand the footer's `auto` words name.
const BRAND_NAME: &str = "dbt Charts";

/// The footer's words.
pub fn footer_text(style: &Style) -> Result<String, Diagnostic> {
    match style.footer.text.as_str() {
        "auto" => display_text::language::tr("footer.made_with", None, &[("brand", BRAND_NAME)]).map_err(diag::err_internal),
        text => Ok(text.to_string()),
    }
}

/// The timestamp's strftime format: the board language's words around the time and date.
pub fn stamp_format(style: &Style) -> Result<String, Diagnostic> {
    match style.timestamp.format.as_str() {
        "auto" => display_text::language::tr("footer.data_as_of", None, &[("time", "%H:%M %Z"), ("date", "%-d %b %Y")])
            .map_err(diag::err_internal),
        format => Ok(format.to_string()),
    }
}

/// The placeholder overlay's words.
pub fn overlay_text(style: &PlaceholderStyle) -> Result<String, Diagnostic> {
    match style.overlay.text.as_str() {
        "auto" => display_text::language::tr("placeholder.add_data", None, &[]).map_err(diag::err_internal),
        text => Ok(text.to_string()),
    }
}
