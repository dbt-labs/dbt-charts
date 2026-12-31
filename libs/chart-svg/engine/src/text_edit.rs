//! One board text while its author edits it: [`TextEdit::open`] draws the board once and keeps what that block was laid out in, and
//! [`TextEdit::paint`] paints any markdown there through the same [`prose::text`] the board paints with. A keystroke costs the block, not the board.

use std::collections::BTreeMap;

use bind::board::ChartStyles;
use bind::links::rewrite_board_links;
use bind::run::RunResult;
use board_model::ids::BoardId;
use board_model::regional::Regional;
use diagnostic::{diag, Diagnostic};
use layout::board::assemble::StylePatch;
use layout::board::prose::{self, Placed, Pictures, TextBlock};
use mdparse::types::is_project_image;
use measure::shaped::FontBook;

use crate::facts::EngineFacts;
use crate::host::{self, RunFacts};
use crate::wire_render::{prepared_run, Refusal};

/// Why an image typed since the board last rendered paints as its error: the host reads images when it renders.
const IMAGE_UNREAD: &str = "it is read when the board next renders";

pub struct TextEdit {
    placed: Box<Placed>,
    /// The board's language, which image errors and title case are set in.
    regional: Option<Regional>,
    run: RunResult,
    styles: ChartStyles,
    /// The board or tab pane a template in the text is filled as, and its own style.
    owner: (BoardId, StylePatch),
}

/// A painted text: the markup inside its block, and the height it takes.
#[derive(Debug, Clone, PartialEq)]
pub struct Painted {
    pub svg: String,
    pub height: f64,
}

impl TextEdit {
    /// The text authored at `path` (`text`, `rows.0.text`), as `compiled` over `facts` lays it out.
    pub fn open(compiled: &normalize::CompiledBoard, facts: RunFacts, path: &str, book: &FontBook) -> Result<Self, Refusal> {
        let ((board, styles, resolved, nested), run) = prepared_run(compiled, facts)?;
        let mut engine_facts = host::Facts::of(&board, styles, &resolved, nested, String::new());
        engine_facts.edited_text = Some(path.to_string());
        let styles = std::mem::take(&mut engine_facts.styles);
        let rendered = crate::render_board(&board, &styles, &run, book, &mut engine_facts)?;
        let placed = rendered.edited_text.ok_or_else(|| diag::err_engine_refused(format!("the board draws no text at {path}")))?;
        let id = placed.board.clone();
        let style = if id == board.body.id { engine_facts.style(&board.body)? } else { engine_facts.pane_style(&id)? }.clone();
        Ok(Self { placed, regional: board.regional, run, styles, owner: (id, style) })
    }

    /// `source`, any part of the text's markdown, with its templates filled from the run.
    pub fn fill(&self, source: &str) -> Result<String, Diagnostic> {
        let (board, style) = &self.owner;
        crate::scope::of(self.regional.as_ref())?.within(|| crate::texts::words(source, board, style, &self.styles, &self.run, None))
    }

    /// The height the board drew the text at, its templates filled.
    pub fn drawn_height(&self, book: &FontBook) -> Result<f64, Diagnostic> {
        Ok(self.block(&self.placed.words, book)?.height)
    }

    /// `markdown` as this block paints it.
    pub fn paint(&self, markdown: &str, book: &FontBook) -> Result<Painted, Diagnostic> {
        let block = self.block(&rewrite_board_links(markdown, self.run.env.link_context.as_ref()), book)?;
        Ok(Painted { svg: print::print(&block.nodes), height: block.height })
    }

    fn block(&self, markdown: &str, book: &FontBook) -> Result<TextBlock, Diagnostic> {
        let mut failures = self.run.image_failures.clone();
        for url in mdparse::types::image_urls(&mdparse::parse(markdown)) {
            if is_project_image(url) && !self.run.images.contains_key(url) {
                failures.entry(url.to_string()).or_insert_with(|| IMAGE_UNREAD.to_string());
            }
        }
        let pictures = Pictures { uris: &self.run.images, failures: &failures, templated: &BTreeMap::new(), links: self.run.env.link_context.as_ref(), unfilled: false };
        let Placed { style, slot, trusted_raw, .. } = &*self.placed;
        crate::scope::of(self.regional.as_ref())?.within(|| prose::text(style, markdown, book, *slot, pictures, *trusted_raw, &mut mdsvg::StyleScope::default(), &mut Default::default()))
    }
}
