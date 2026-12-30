//! What the caller supplies beside the board and its run.
//!
//! The scope's total style comes from `Resolved::base` over the theme (a nested board's from
//! `CompiledBoard.nested`). The engine reads the error tile and the root font stack off it, and
//! the KPI faces and the callout style off the placement's `ChartStyles` (`placed`; `own` is
//! filled from `CompiledBoard.placed_own` beside it and read by the bind's cartesian families).
//! Layout still takes the all-leaves-set patch through `EngineFacts::style`.

use board_model::board::BoardBody;
use board_model::ids::BoardId;
use diagnostic::Diagnostic;
use layout::board::assemble::StylePatch;

/// What paints the page's background rectangle.
#[derive(Debug, Clone, PartialEq)]
pub enum Background {
    /// The board's own `style.background`, none when it is `transparent`.
    Own,
    /// No rectangle.
    Transparent,
    /// A fill the host names (a color, or a paint server such as `url(#id)`), over the board's own.
    Override(String),
}

/// How the host paints the page beyond what its boards author: the debug overlays are drawn by the engine.
#[derive(Debug, Clone, PartialEq)]
pub struct Chrome {
    pub background: Background,
    /// The 100-pixel grid pattern fills the background.
    pub grid: bool,
    /// Vertical guides at the page padding and 16 pixels in from each side.
    pub margins: bool,
    /// Every margin, padding and gap the layout adds is a see-through box over the render, labeled with its setting.
    pub spacing: bool,
}

impl Chrome {
    /// The board's own background and no overlay.
    pub fn own() -> Self {
        Self { background: Background::Own, grid: false, margins: false, spacing: false }
    }
}

/// The facts the engine does not derive. Each is the one place that changes when the spine's total
/// `Style` takes it over.
pub trait EngineFacts {
    /// The effective style patch `body` lays out with: the theme, its `extends:` and its own `style:`.
    fn style(&self, body: &BoardBody) -> Result<&StylePatch, Diagnostic>;
    /// The effective style patch of tab `tab` of the tabs board `body`: a pane has no body of its own.
    fn pane_style(&self, pane: &BoardId) -> Result<&StylePatch, Diagnostic>;
    /// The docs site URL error codes link to, without a trailing slash.
    fn docs_site(&self) -> &str;
    /// The body of the root's `<style>`: the served `@font-face` block and the page's rules. Which
    /// faces are served from where is the host's fact until the fonts slice.
    fn stylesheet(&self) -> &str;
    /// How the page's background and overlays are painted.
    fn chrome(&self) -> &Chrome;
    /// The authored path of the board text whose placement the render hands back ([`crate::Rendered::edited_text`]).
    fn edited_text(&self) -> Option<&str> {
        None
    }
}
