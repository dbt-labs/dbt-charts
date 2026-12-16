//! The language a board's words print in, opened for the whole render.
//!
//! It comes from the board's `regional:`, never from the host: a board with none prints in the language its time
//! locale names (en-US's: English). The thread-local the catalog readers in `display-text` consult is only the
//! transport. The time zone, the locales and the week start are a [`bind::context::Context`], held by the board's
//! `ChartStyles` and passed to what reads them.

use board_model::regional::{Regional, TimeLocaleChoice};
use diagnostic::{diag, Diagnostic};
use display_text::language::{language_of_time_locale, with_language, Language};

pub(crate) struct Scope {
    language: Language,
}

/// The scope a board's `regional:` names.
pub(crate) fn of(regional: Option<&Regional>) -> Result<Scope, Diagnostic> {
    let tag = match bind::context::stated_time(regional) {
        None => Some("en-US"),
        Some(TimeLocaleChoice::Name(name)) => Some(name.as_str()),
        Some(TimeLocaleChoice::Definition(_)) => None,
    };
    let language = regional.and_then(|r| r.language.as_ref()).map(|l| l.as_str());
    let code = language.unwrap_or_else(|| language_of_time_locale(tag));
    Ok(Scope { language: Language::new(code).map_err(diag::err_internal)? })
}

impl Scope {
    pub(crate) fn within<T>(&self, render: impl FnOnce() -> T) -> T {
        with_language(self.language, render)
    }
}
