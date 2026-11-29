//! The outer chrome of a chart card: the canvas `<svg>` and the padded rect the body fits into.

use crate::title::TitleInk;
use crate::vega_bounds::Bounds;
use scene::{Attrs, Extent, Node, Role, Shape};

/// The card: the canvas `<svg>` and the padded rect the body fits into.
pub struct ChartFrame<'a> {
    /// The card's width, which the emitters' own decisions read.
    pub w: f64,
    /// The width the view fits to and the canvas prints: the card's, unless the
    /// card has no room (`Payload::view_width`).
    pub view_w: f64,
    pub h: f64,
    /// `(left, right, top, bottom)`.
    pub pad: (f64, f64, f64, f64),
    pub background: &'a str,
}

impl<'a> ChartFrame<'a> {
    pub fn new(w: f64, h: f64, pad: (f64, f64, f64, f64), background: &'a str) -> Self {
        ChartFrame { w, view_w: w, h, pad, background }
    }

    /// The root `<svg>` around `children`.
    pub fn root_node(&self, children: Vec<Node>) -> Node {
        Node::new(Role::Chrome, Attrs::new(), Shape::Svg { extent: Extent { width: self.view_w, height: self.h }, children })
    }

    pub fn background_node(&self) -> Node {
        Node::rect(Role::Chrome, (0.0, 0.0, self.view_w, self.h), Attrs::new().set("fill", self.background))
    }

    /// The width a title wraps against.
    pub fn avail_w(&self) -> f64 {
        self.w - self.pad.0 - self.pad.1
    }

    /// The body origin a fit yields, in canvas coordinates.
    pub fn origin(&self, m: &FitMargins) -> (f64, f64) {
        (self.pad.0 + m.left, self.pad.2 + m.top)
    }

    /// The whole card: root and background around `body`.
    pub fn svg(&self, body: Vec<Node>) -> Node {
        self.root_node(std::iter::once(self.background_node()).chain(body).collect())
    }
}

/// The negotiated plot rectangle: margins are relative to the padded view
/// (`plot_left = padding.left + left`).
#[derive(Debug, Clone, PartialEq)]
pub struct FitMargins {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub plot_w: f64,
    pub plot_h: f64,
    /// Title group position in plot coordinates (anchor start / frame
    /// bounds: x at the view ink's left edge in the FINAL layout pass, y
    /// stacked above it), already clamped to `padding.left` the way
    /// production's `fix_title_alignment` post-pass does — where the title
    /// must actually be drawn. `None` for an untitled chart.
    pub title_pos: Option<(f64, f64)>,
    /// `left` before the `.ceil()` — the drawn ink's own raw `-b.x1`, never
    /// negative. Real Vega's cell bounds are the union of the group rect
    /// `[0, width]`, the mark ink, and the zero/baseline rule, ceiled ONCE
    /// on whichever side a caller needs; this is that same union's LEFT
    /// side, unceiled, so a caller measuring the RIGHT-side reach past
    /// `plot_w` (real Vega ceils `bounds.x2` once, never a hand-rolled
    /// mark-only term) can read this field instead of re-deriving one.
    /// NOT symmetric in general: this closure also measures a left value
    /// axis (its own gutter joins the SAME left union), a title, and a
    /// legend, none of which have a right-side counterpart — a caller may
    /// only treat `raw_left` as the right reach too on a shape with NO
    /// left value axis, title, or legend in its own `ink` closure (a
    /// facet's right-axis arm); a left-axis arm reads [`Self::raw_right`].
    pub raw_left: f64,
    /// `right` before the `.ceil()`: the drawn ink's own raw `b.x2 - pw`, never
    /// negative. The right-side reach of a shape whose left side carries a value
    /// axis, where [`Self::raw_left`] is the gutter instead.
    pub raw_right: f64,
}

/// Vega `titleLayout`: the title group lands at
/// `y = viewBounds.y1 − tempBounds.height() − offset`, anchored
/// (`anchor: start`, `frame: bounds`) at `x = viewBounds.x1`.
pub fn title_layout(b: &Bounds, t: &TitleInk) -> (f64, f64) {
    (b.x1, b.y1 - t.ink_h - t.offset)
}


/// Vega's autosize-fit resize loop over `ink` and the title, from a first pass at `start` (the plot
/// size the loop's first layout runs at: the full view unless an expression-driven plan says
/// otherwise) or, with `pinned`, no passes at all: the margins a settled earlier pass produced.
/// `chart-renderer`'s `fit_passes` chooses the start and pin from the labels-expression plan; a body
/// with no such axes (`custom`) starts at the view.
pub fn fit_from(
    view: (f64, f64),
    pad: (f64, f64, f64, f64),
    passes: usize,
    fixed_width: bool,
    start: (f64, f64),
    pinned: Option<&FitMargins>,
    mut ink: impl FnMut(f64, f64, &mut Bounds),
    title: Option<&TitleInk>,
) -> FitMargins {
    let (view_w, view_h) = view;
    let (pad_l, pad_r, pad_t, pad_b) = pad;
    let avail_w = view_w - pad_l - pad_r;
    let avail_h = view_h - pad_t - pad_b;
    let (mut pw, mut ph) = start;
    let (mut left, mut top, mut right, mut bottom) = (0.0, 0.0, 0.0, 0.0);
    let mut raw_left = 0.0;
    let mut raw_right = 0.0;
    if let Some(m) = pinned {
        (left, top, right, bottom, pw, ph) = (m.left, m.top, m.right, m.bottom, m.plot_w, m.plot_h);
        raw_left = m.raw_left;
    }
    for _ in 0..passes {
        let mut b = Bounds::new(0.0, 0.0, pw, ph);
        ink(pw, ph, &mut b);
        if let Some(t) = title {
            let (tx, ty) = title_layout(&b, t);
            b.union(&Bounds::new(tx, ty + t.dy_quirk, tx + t.width, ty + t.dy_quirk + t.ink_h));
        }
        raw_left = (-b.x1).max(0.0);
        left = raw_left.ceil();
        top = (-b.y1).ceil().max(0.0);
        raw_right = (b.x2 - pw).max(0.0);
        right = raw_right.ceil();
        bottom = (b.y2 - ph).ceil().max(0.0);
        if !fixed_width {
            pw = (avail_w - left - right).max(0.0);
        }
        ph = (avail_h - top - bottom).max(0.0);
    }
    // The layout `_resizeView` triggers inside the last padding pass runs
    // with `_autosize = 0`: it re-places every mark at the negotiated size
    // and never revisits the margins. This is the DRAWN layout, so it runs
    // unconditionally — callers whose `ink` closure records a decision as it
    // measures (a legend x, which tick labels survive) must record it at the
    // size the chart is drawn at, not at the size pass 3 measured.
    let mut drawn = Bounds::new(0.0, 0.0, pw, ph);
    ink(pw, ph, &mut drawn);
    // The title group is placed in that same layout, so its x is the drawn
    // ink's `x1` — on a sequence that has not converged that is left of the
    // `x1` whose ceil fixed `left`, and the title hangs outside the padded
    // view. Production then post-processes the rendered SVG with
    // `title_overflow.py::fix_title_alignment`: whenever `padding.left` is
    // positive, a title group whose absolute x (`main_group_x +
    // title_group_x`) sits below it is moved right to exactly
    // `padding.left`. Absolute x here is `pad_l + left + tx`.
    let title_pos = title.map(|t| {
        let (tx, ty) = title_layout(&drawn, t);
        (if pad_l > 0.0 { tx.max(-left) } else { tx }, ty)
    });
    FitMargins { left, top, right, bottom, plot_w: pw, plot_h: ph, title_pos, raw_left, raw_right }
}

/// Vega's autosize-fit resize loop is BOUNDED — it does not run to a fixed
/// point. Each `runAsync()` drains exactly one generation of the dataflow's
/// postrun queue (`evaluate` snapshots `_postrun`, rebinds the field, then
/// iterates the snapshot, so callbacks queued while draining wait for the
/// next run), and one generation is one padding computation: `viewSizeLayout`
/// measures the view ink and calls `_resizeView`, whose queued callback sets
/// `_autosize = 0` and re-runs the marks at the negotiated size — that layout
/// skips the autosize block — before `autosize.resize` re-arms
/// `view.resize()` for the run after. vl-convert's `vegaToSvg` makes three
/// such calls (run → the `geo_interval_init_tick` poke → run → `toSVG()`,
/// whose headless render awaits a third), so the THIRD pass's margins and
/// origin are what renders, and the layout it triggers — at the third pass's
/// plot size — is the drawn scenegraph.
///
/// `vegaToScenegraph` makes only two of those calls, so its `origin` is one
/// pass behind the SVG whenever the sequence has not converged: probe the
/// rendered SVG, not the scenegraph, on a diverging chart.
///
/// Shared with the legacy scatter arm's top-margin solve, which runs the same
/// passes over the one margin it derives from tick-label ink.
pub const AUTOSIZE_PADDING_PASSES: usize = 3;
