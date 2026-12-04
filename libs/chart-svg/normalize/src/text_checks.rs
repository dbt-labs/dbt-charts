//! Python's compile-time checks of the text a board and its charts read: a `queries.<name>` the
//! board does not define (`ERR-TEXT-UNKNOWN-QUERY`), a computed `queries` or listing use
//! (`ERR-TEXT-QUERIES-NONLITERAL`, `ERR-TEXT-LISTING-NONLITERAL`) and a listing called anywhere
//! but board text (`ERR-TEXT-LISTING-PATTERN`).
//!
//! A chart another file declares reads that file's queries, which [`crate::external`] checks
//! where it binds them; the rest read the board's own, hoisted names.

use crate::compile::{public_id, CompileError};
use crate::index::BoardIndex;
use crate::tree::nested;
use diagnostic::{diag, Diagnostic};
use model_core::Tri;
use template::Kind;

type Patch = <board_model::board::Board as model_core::Leaf>::Patch;

/// One text and where it sits: `surface` leads an unknown-query message, `listed_by` completes a
/// listing refusal (`None` for board text, the one place that may list boards).
struct Text<'a> {
    text: &'a str,
    kind: Kind,
    surface: String,
    listed_by: Option<String>,
}

fn read(found: &Text<'_>, defined: &[String], out: &mut Vec<Diagnostic>) {
    let Text { text, kind, surface, listed_by } = found;
    if !(text.contains("queries") || text.contains("glob_")) {
        return;
    }
    let Ok(info) = template::parse(text, *kind) else {
        return;
    };
    if info.queries_nonliteral {
        out.push(diag::err_text_queries_nonliteral());
    }
    for name in info.queries.iter().filter(|n| !n.contains('#') && !defined.contains(n)) {
        out.push(diag::err_text_unknown_query(surface.as_str(), name.as_str(), defined.to_vec()));
    }
    if let Some(function) = &info.listings_nonliteral {
        out.push(diag::err_text_listing_nonliteral(function.as_str()));
    }
    if let Some(by) = listed_by {
        for call in &info.listings {
            out.push(diag::err_text_listing_pattern(
                call.function.as_str(),
                call.pattern.as_str(),
                format!("only board text can list boards, not {by}"),
            ));
        }
    }
}

/// The refusals of every text in `patch`: a board's title and text (nested boards and tabs
/// included), then each chart's display text.
pub(crate) fn check(patch: &Patch, index: &BoardIndex) -> Result<Vec<Diagnostic>, CompileError> {
    let mut defined: Vec<String> = patch.body.queries.keys().filter(|n| !n.starts_with('@')).cloned().collect();
    defined.sort_unstable();
    let mut out = Vec::new();
    let mut boards = vec![(
        match &patch.body.title {
            Tri::Value(t) => Some(t.as_str()),
            _ => None,
        },
        match &patch.body.text {
            Tri::Value(t) => Some(t.as_str()),
            _ => None,
        },
    )];
    let below = patch.body.layout.as_ref().map(nested).unwrap_or_default();
    boards.extend(below.iter().map(|n| (n.title, n.text)));
    for (title, text) in boards {
        let board = |text, surface: &str, listed_by| Text { text, kind: Kind::Markdown, surface: surface.to_string(), listed_by };
        if let Some(text) = title {
            read(&board(text, "Board title", Some("a board title".to_string())), &defined, &mut out);
        }
        if let Some(text) = text {
            read(&board(text, "Board text", None), &defined, &mut out);
        }
    }
    for (key, chart) in &patch.body.charts {
        let Some(chart) = chart else { continue };
        if index.text_queries.contains_key(key) {
            continue;
        }
        let id = match key.strip_prefix('@') {
            Some(position) => position.replace('[', ".").replace(']', ""),
            None => public_id(index, key)?,
        };
        for (field, text) in chart.named_display_texts() {
            let chart_field = format!("chart '{id}' {field}");
            let found = Text { text, kind: Kind::Label, surface: format!("Chart '{id}' {field}"), listed_by: Some(chart_field) };
            read(&found, &defined, &mut out);
        }
    }
    Ok(out)
}
