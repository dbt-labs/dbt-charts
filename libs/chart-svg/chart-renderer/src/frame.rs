//! The outer chrome of a chart card: root `<svg>`, background rect and Vega's
//! title band, plus the fit that negotiates the body ("data box") inside the
//! padding. A family draws its body into the origin and size this yields;
//! a body with no axes or legend (`custom`) fits with no ink and gets the box
//! below the title.

pub use ::layout::chrome::vega_title::FrameTitle;
use ::layout::chrome::frame::ChartFrame;
use print::print;
use crate::vega_fit::{self, Bounds, FitMargins};
use crate::Payload;

/// The card's inherent methods that read chart-renderer's own types (`Payload`, the fit's margins) or
/// print.
pub trait ChartFrameExt<'a>: Sized {
    /// [`Self::of`] over a card with no room: the view takes the theme's default width.
    fn of_view(payload: &Payload, background: &'a str, x_scale: crate::ViewScale) -> Result<Self, String>;
    fn at_view(
        w: f64,
        h: f64,
        padding: Option<&crate::Padding>,
        board_style: Option<&crate::BoardStyle>,
        background: &'a str,
        x_scale: crate::ViewScale,
    ) -> Result<Self, String>;
    /// The payload's own card.
    fn of(payload: &Payload, background: &'a str) -> Self;
    /// A `w` x `h` card.
    fn at(w: f64, h: f64, padding: Option<&crate::Padding>, background: &'a str) -> Self;
    /// The frame over a canvas of its own size: a plot laid out under
    /// `autosize: pad` grows the canvas around its ink.
    fn sized(&self, w: f64, h: f64) -> ChartFrame<'a>;
    fn fit(&self, title: &FrameTitle, ink: impl FnMut(f64, f64, &mut Bounds)) -> FitMargins;
    fn fit_beside(&self, reserve: f64, title: &FrameTitle, ink: impl FnMut(f64, f64, &mut Bounds)) -> FitMargins;
    /// Writes the opening `<svg>` tag.
    fn root(&self, out: &mut String);
    /// Writes the background rect.
    fn background(&self, out: &mut String);
    /// Root and background; returns the byte offset where the background
    /// starts, for a composite that splices the body out from under its own
    /// background.
    fn open(&self, out: &mut String) -> usize;
}

impl<'a> ChartFrameExt<'a> for ChartFrame<'a> {
    /// [`Self::of`] over a card with no room: the view takes the theme's default width.
    fn of_view(payload: &Payload, background: &'a str, x_scale: crate::ViewScale) -> Result<Self, String> {
        Self::at_view(payload.width, payload.height, payload.padding.as_ref(), payload.board_style.as_ref(), background, x_scale)
    }

    /// [`Self::at`] over a card with no room: the view takes the theme's default width.
    fn at_view(
        w: f64,
        h: f64,
        padding: Option<&crate::Padding>,
        board_style: Option<&crate::BoardStyle>,
        background: &'a str,
        x_scale: crate::ViewScale,
    ) -> Result<Self, String> {
        Ok(ChartFrame { view_w: crate::view_width(w, board_style, x_scale)?, ..Self::at(w, h, padding, background) })
    }

    /// The payload's own card.
    fn of(payload: &Payload, background: &'a str) -> Self {
        Self::at(payload.width, payload.height, payload.padding.as_ref(), background)
    }

    /// A `w` x `h` card.
    fn at(w: f64, h: f64, padding: Option<&crate::Padding>, background: &'a str) -> Self {
        Self::new(
            w,
            h,
            (
                padding.map_or(0.0, |p| p.left),
                padding.map_or(0.0, |p| p.right),
                padding.map_or(0.0, |p| p.top),
                padding.map_or(0.0, |p| p.bottom),
            ),
            background,
        )
    }

    /// The frame over a canvas of its own size: a plot laid out under
    /// `autosize: pad` grows the canvas around its ink.
    fn sized(&self, w: f64, h: f64) -> ChartFrame<'a> {
        ChartFrame { w, view_w: w, h, pad: self.pad, background: self.background }
    }

    /// `fit_plot` over `ink` and the title. A card with no room fits a plot
    /// with no width or height, as Vega's `max(0, …)` clamp does. Pass a no-op
    /// `ink` for a body with no axes.
    fn fit(&self, title: &FrameTitle, ink: impl FnMut(f64, f64, &mut Bounds)) -> FitMargins {
        self.fit_beside(0.0, title, ink)
    }

    /// [`Self::fit`] for a plot that shares the card's width with a pane of
    /// `reserve` px beside it (an endpoint rail's concat).
    fn fit_beside(&self, reserve: f64, title: &FrameTitle, ink: impl FnMut(f64, f64, &mut Bounds)) -> FitMargins {
        vega_fit::fit_plot(self.view_w - reserve, self.h, self.pad, ink, title.ink())
    }

    /// Writes the opening `<svg>` tag.
    fn root(&self, out: &mut String) {
        let printed = print(&[self.root_node(Vec::new())]);
        out.push_str(printed.strip_suffix("</svg>").expect("a childless root prints its end tag"));
    }

    /// Writes the background rect.
    fn background(&self, out: &mut String) {
        out.push_str(&print(&[self.background_node()]));
    }

    /// Root and background; returns the byte offset where the background
    /// starts, for a composite that splices the body out from under its own
    /// background.
    fn open(&self, out: &mut String) -> usize {
        self.root(out);
        let rect_at = out.len();
        self.background(out);
        rect_at
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scene::{Attrs, Node, Role};

    #[test]
    fn the_card_node_prints_what_open_and_the_closing_tag_write() {
        let frame = ChartFrame::new(600.0, 400.5, (0.0, 0.0, 0.0, 0.0), "#f<f");
        let mut written = String::new();
        frame.open(&mut written);
        let body = Node::rect(Role::Chrome, (0.0, 0.0, 1.0, 1.0), Attrs::new());
        written.push_str(&print(std::slice::from_ref(&body)));
        written.push_str("</svg>");
        assert_eq!(print(&[frame.svg(vec![body])]), written);
    }
}
