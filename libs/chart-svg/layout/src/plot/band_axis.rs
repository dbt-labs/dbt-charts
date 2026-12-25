//! A band or point axis's labels: which angle they draw at, and the gutter
//! their ink takes below and beside the plot.

use d3rs::scale::Band;
use diagnostic::{diag, Diagnostic};
use measure::shaped::{Font, FontBook};
use scene::{Bounds, Transform};

use crate::geom::{Insets, Size};
use crate::plot::tilt::{fits_flat, label_block_height, padded_widths, pick_tilt};
use crate::plot::label::{greedy_visible, parity_visible, tilted_anchor, tilted_y_anchor, vega_baseline, vega_line, vega_space, vega_turn, Align, Baseline};
use measure::LINE_SEP;
use crate::plot::value_axis::{
    place_across_title, place_rotated_title, side_box, side_title_band, AxisTitle, PlacedRung, Placement as ValuePlacement, Side, RIGHT_GUTTER_PAD,
};

/// How an axis's labels may resolve crowding, as the axis style sets it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Overlap<'a> {
    /// No overlap handling: labels stay flat and are not checked.
    Unchecked,
    /// Labels stay flat; a crowded axis collides.
    Flat,
    /// The angles to try in order, shallowest first.
    Tilt(&'a [f64]),
    /// An authored angle: drawn as given, never checked.
    Authored(f64),
}

/// The angle the labels draw at, and whether they still collide there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tilt {
    pub angle: f64,
    pub collides: bool,
}

/// The angle for labels `widths` wide (each with its trailing word space), one
/// per band of `band` px, at `font_size`. Flat when every neighboring pair's
/// mean width fits a band; else the first ladder angle whose rotated footprint
/// `w·cos + font_size·sin` of the widest label fits a band, else the last angle,
/// colliding; an empty ladder stays flat. The footprint takes the font size as
/// the text's height; where the labels are placed and
/// inked, their height is the face's ascent plus descent (quirk class Q2d).
pub fn tilt(widths: &[f64], band: f64, overlap: &Overlap, font_size: f64) -> Tilt {
    let flat = Tilt {
        angle: 0.0,
        collides: false,
    };
    let ladder = match overlap {
        Overlap::Unchecked => return flat,
        Overlap::Authored(angle) => {
            return Tilt {
                angle: *angle,
                collides: false,
            }
        }
        Overlap::Flat | Overlap::Tilt(_) if fits_flat(widths, band) => return flat,
        Overlap::Flat => {
            return Tilt {
                angle: 0.0,
                collides: true,
            }
        }
        Overlap::Tilt(ladder) => *ladder,
    };
    let pick = pick_tilt(widths, band, ladder, font_size);
    Tilt {
        angle: pick.angle,
        collides: !pick.fits,
    }
}

/// How a band scale spreads its domain over the plot: d3's band padding and
/// alignment, `padding_inner` 1 for a point scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BandGeometry {
    pub padding_inner: f64,
    pub padding_outer: f64,
    pub align: f64,
    pub round: bool,
    /// A line's lone category: the fit seats its label ink on the plot's left edge (`pos_at` reads the
    /// fraction of one point as 0), though the label draws at the center, so the gutter counts it there.
    pub lone_at_edge: bool,
    /// Each band's label and tick stand on its start, not its center: the divide where the column begins (`label_divides`).
    pub at_start: bool,
    /// Pixels the range keeps off each end: a line's authored `scale.padding` on a point scale.
    pub inset: f64,
}

impl BandGeometry {
    /// A point scale's: every inner gap and `padding` of a step outside the first and last band. `as_band` lays it out
    /// as the unpadded band scale a mirrored text x compiles to: d3's point start term would land a center
    /// an ulp under its pixel, and a tick snaps by `floor`.
    pub fn point(padding: f64, as_band: bool, round: bool, inset: f64) -> Self {
        if as_band {
            return Self { padding_inner: padding.min(1.0), padding_outer: padding, align: 0.5, round: false, lone_at_edge: false, at_start: false, inset: 0.0 };
        }
        Self { padding_inner: 1.0, padding_outer: padding, align: 0.5, round, lone_at_edge: false, at_start: false, inset }
    }

    /// The scale over `count` bands spread across `extent` px.
    fn scale(&self, count: usize, extent: f64) -> Band {
        Band::new(count, [self.inset, extent - self.inset], self.padding_inner, self.padding_outer, self.align, self.round)
    }

    /// Where band `slot` of `count` stands on an axis `extent` px long: its center, or its start where labels stand on the divides.
    pub fn center(&self, count: usize, slot: usize, extent: f64) -> f64 {
        self.stand(&self.scale(count, extent), slot)
    }

    fn stand(&self, scale: &Band, slot: usize) -> f64 {
        scale.position(slot) + if self.at_start { 0.0 } else { scale.bandwidth / 2.0 }
    }
}

/// A band axis's labels as resolved: their text in domain order, the face they
/// paint in, how crowding resolves, the width they truncate at, the width the
/// tilt is decided against (the card's width times the theme's usable ratio),
/// and how far below the axis line they hang (tick size plus label padding).
#[derive(Debug, Clone, Copy)]
pub struct BandLabels<'a> {
    pub text: &'a [String],
    pub font: Font<'a>,
    pub overlap: Overlap<'a>,
    pub limit: f64,
    pub tilt_width: f64,
    pub offset: f64,
    /// What stands between a plain right axis's plot and its labels: a support block on the labels' side, whose footprint
    /// the labels clear (`labelPadding` widened by it). Zero on every other side, which `offset` already counts it in.
    pub beside: f64,
    /// Labels named over a calendar period coarser than the bands: each label stands at the middle of its period.
    pub periods: Option<Periods<'a>>,
    /// Vega's `labelOverlap: parity` over the labels: the separation they keep, the odd survivors drawn hidden.
    pub parity: Option<f64>,
    /// An authored `labels.align`: it replaces the horizontal anchor the angle gives (`labelAlign`), not the baseline.
    pub align: Option<Align>,
}

/// The periods a dated band axis's labels name, in bucket coordinates (bucket `i` spans `i..i + 1`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Periods<'a> {
    /// The coordinate each label (in `BandLabels::text` order) centers on.
    pub centers: &'a [f64],
    /// The bands the periods run over.
    pub bands: usize,
}

/// The x on `scale` of bucket coordinate `at` over `count` bands: inside a bucket its own bar span, on a
/// boundary the middle of the gap between the neighboring bars.
pub fn bucket_x(scale: &Band, count: usize, at: f64) -> f64 {
    let edges = |i: usize| (scale.position(i), scale.position(i) + scale.bandwidth);
    let i = at.floor() as usize;
    if at.fract() != 0.0 {
        return edges(i).0 + at.fract() * scale.bandwidth;
    }
    match (i.checked_sub(1).map(edges), (i < count).then(|| edges(i))) {
        (Some(prev), Some(next)) => (prev.1 + next.0) / 2.0,
        (None, Some(next)) => next.0,
        (Some(prev), None) => prev.1,
        (None, None) => 0.0,
    }
}

/// A drawn label: its text, its anchor in plot coordinates (the axis line at
/// `y = 0`), how the text sits on the anchor, its ink, and the room
/// reserved for it ([`vega_space`]), which the gutter reads.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedLabel {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub angle: f64,
    pub align: Align,
    pub baseline: Baseline,
    pub ink: Bounds,
    pub space: Bounds,
    /// False where the parity rule hides the label: it is still painted, at no opacity.
    pub visible: bool,
}

/// How a beside axis drops labels its rows are too short for: a dropped label is painted at no opacity and reserves nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Thin {
    /// Vega's `labelOverlap: greedy` at this `labelSeparation`: a date y axis whose ladder left its labels crowded.
    Greedy(f64),
    /// The parity pass the axis below the plot thins by, over labels that overlap: names keep an even cadence.
    Parity,
}

impl Thin {
    /// Which of a beside axis's `labels` show, each its text, its advance and its row's y. Labels turned `angle` degrees run
    /// parallel, so their unturned boxes are compared in the text's own frame, where they meet exactly when the drawn ones do.
    /// A label that prints nothing crowds no other.
    pub(crate) fn shown<'t>(self, labels: impl Iterator<Item = (&'t str, f64, f64)>, size: f64, angle: f64, align: Align) -> Vec<bool> {
        let (sin, cos) = angle.to_radians().sin_cos();
        let labels: Vec<_> = labels.collect();
        let named: Vec<usize> = (0..labels.len()).filter(|&index| !labels[index].0.is_empty()).collect();
        let boxes: Vec<Bounds> = named
            .iter()
            .map(|&index| {
                let (text, advance, y) = labels[index];
                let start = y * sin
                    - match align {
                        Align::Left => 0.0,
                        Align::Center => advance / 2.0,
                        Align::Right => advance,
                    };
                vega_space((start, start + advance), (0.0, y * cos), Baseline::Middle, size, text.matches(LINE_SEP).count() + 1, 0.0)
            })
            .collect();
        let kept = match self {
            Self::Greedy(separation) => greedy_visible(&boxes, separation),
            Self::Parity => parity_visible(&boxes, 0.0),
        };
        let mut shown = vec![true; labels.len()];
        for (&index, kept) in named.iter().zip(kept) {
            shown[index] = kept;
        }
        shown
    }
}

/// The labels placed for one plot width, and how far their ink reaches past the plot.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub labels: Vec<PlacedLabel>,
    pub gutter: Insets,
}

/// A bottom band axis's labels once their size-free decisions are made: the
/// angle (measured on the full text) and the drawn text (truncated at the limit).
#[derive(Debug, Clone)]
pub struct BandAxis {
    tilt: Tilt,
    offset: f64,
    beside: f64,
    /// Each label's drawn text (its rows joined by [`LINE_SEP`]), its widest row's advance, and its full advance
    /// capped at the limit.
    drawn: Vec<(String, f64, f64)>,
    /// The most rows any label paints on: a dated band's label names its year on a second row.
    rows: usize,
    font_size: f64,
    ascent: f64,
    descent: f64,
    /// The widest label's rotated box height at the picked angle (`AxisLabelLayout.label_block_height`).
    block: f64,
    /// The bucket coordinate each label centers on, and the bands they run over, when the labels name periods.
    periods: Option<(Vec<f64>, usize)>,
    parity: Option<f64>,
    /// A ladder tilt turned every label to an angle where each fits its band: the remedy for crowding, so parity leaves them all shown
    /// unless the labels stand on divides, where a level thinned axis stands in (`heatmap.rs`).
    tilt_fits: bool,
    align: Option<Align>,
}

/// The crisp half pixel, on which an axis group sits.
pub const CRISP: f64 = 0.5;

impl BandAxis {
    /// The text label `slot` draws, its rows joined by [`LINE_SEP`].
    pub fn drawn_text(&self, slot: usize) -> &str {
        &self.drawn[slot].0
    }

    pub fn new(labels: &BandLabels, book: &FontBook) -> Result<Self, String> {
        Self::new_over(labels, labels.text, book)
    }

    /// [`BandAxis::new`] with the tilt and the block measured over `measured` instead of the text it draws: a strip's
    /// composed arm reads the raw categories a `labels.expr` rewrites.
    pub fn new_over(labels: &BandLabels, measured: &[String], book: &FontBook) -> Result<Self, String> {
        let widest = |text: &str| -> Result<f64, String> {
            text.split(LINE_SEP).try_fold(0.0_f64, |widest, row| Ok(widest.max(book.run(row, &labels.font)?.advance)))
        };
        // The tilt is picked from each label and one word space shaped in the painted face (`category_label_widths`),
        // which a strip clears the labels' block by as well.
        let painted = Font { family: labels.font.family, ..labels.font };
        let space = book.run(" ", &painted).map(|run| run.advance)?;
        let widths = padded_widths(measured, space, |text| book.run(text, &painted).map(|run| run.advance))?;
        let band = labels.tilt_width / measured.len().max(1) as f64;
        let tilt = tilt(&widths, band, &labels.overlap, labels.font.size);
        let mut drawn = Vec::with_capacity(labels.text.len());
        let (mut ascent, mut descent) = (0.0_f64, 0.0_f64);
        for text in labels.text {
            let mut cut = Vec::new();
            for row in text.split(LINE_SEP) {
                let shown = measure::fit::truncate(row, labels.limit, |t| book.advance(t, &labels.font))?;
                let run = book.run(&shown, &labels.font)?;
                ascent = ascent.max(run.ascent);
                descent = descent.max(run.descent);
                cut.push(shown);
            }
            let cut = cut.join(&LINE_SEP.to_string());
            let full = widest(text)?.min(labels.limit);
            drawn.push((cut.clone(), widest(&cut)?, full));
        }
        let rows = labels.text.iter().map(|text| text.matches(LINE_SEP).count() + 1).max().unwrap_or(1);
        // A strip clears the labels' block by the widest of those widths.
        let widest = widths.into_iter().fold(0.0_f64, f64::max);
        let block = label_block_height(widest, labels.font.size, tilt.angle);
        Ok(Self {
            tilt,
            block,
            offset: labels.offset,
            beside: labels.beside,
            drawn,
            rows,
            font_size: labels.font.size,
            ascent,
            descent,
            periods: labels.periods.map(|periods| (periods.centers.to_vec(), periods.bands)),
            parity: labels.parity,
            tilt_fits: matches!(labels.overlap, Overlap::Tilt(_)) && tilt.angle != 0.0 && !tilt.collides,
            align: labels.align,
        })
    }

    /// Whether the parity rule runs over the labels.
    pub fn parity(&self) -> bool {
        self.parity.is_some()
    }

    /// The bands the axis stands over: a label each, or the bands its period labels run over.
    fn bands(&self) -> usize {
        self.periods.as_ref().map_or(self.drawn.len(), |(_, bands)| *bands)
    }

    /// The x of each bucket coordinate in `at` on a plot `plot_width` wide.
    pub fn bucket_xs(&self, geometry: &BandGeometry, at: &[f64], plot_width: f64) -> Vec<f64> {
        let scale = geometry.scale(self.bands(), plot_width);
        at.iter().map(|&coord| bucket_x(&scale, self.bands(), coord)).collect()
    }

    /// The most rows any label paints on.
    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn angle(&self) -> f64 {
        self.tilt.angle
    }

    pub fn collides(&self) -> bool {
        self.tilt.collides
    }

    /// The axis with its labels hung flat.
    fn flat(&self) -> Self {
        Self { tilt: Tilt { angle: 0.0, ..self.tilt }, ..self.clone() }
    }

    /// How tall the labels stand below the axis at their angle, which a strip under them clears.
    pub fn block_height(&self) -> f64 {
        self.block
    }

    /// `WARN-AXIS-LABEL-COLLISION` when the labels still collide at their angle.
    pub fn collision(&self, chart_id: &str, field: &str) -> Option<Diagnostic> {
        self.tilt
            .collides
            .then(|| diag::warn_axis_label_collision(chart_id, field, self.drawn.len()))
    }

    /// The labels on a plot `plot_width` wide: each anchored `offset` below its
    /// band's center, aligned as Vega-Lite aligns a label at its angle, and
    /// inked as a box of its advance by the face's ascent plus descent (quirk
    /// class Q2d) turned about the anchor. The gutter is the room
    /// reserved: the full advance capped at the limit by Vega's line, turned
    /// the same way.
    pub fn place(&self, geometry: &BandGeometry, plot_width: f64) -> Placement {
        self.place_on(geometry, plot_width, false)
    }

    /// [`Self::place`] for an axis standing `above` the plot (`XEdge::Top`): the anchor `offset` above the axis line,
    /// and the label anchored as Vega-Lite anchors a turned label on a top axis (`vl_x_label_anchor`, `orient_bottom` false).
    pub fn place_on(&self, geometry: &BandGeometry, plot_width: f64, above: bool) -> Placement {
        let scale = geometry.scale(self.bands(), plot_width);
        let (angle_align, baseline) = tilted_anchor(self.tilt.angle.rem_euclid(360.0), !above);
        let offset = if above { -self.offset } else { self.offset };
        let align = self.align.unwrap_or(angle_align);
        let turn = Transform::Rotate {
            deg: self.tilt.angle,
            about: None,
        }
        .affine();
        let labels: Vec<PlacedLabel> = self
            .drawn
            .iter()
            .enumerate()
            .map(|(i, (text, width, full))| {
                let x = match &self.periods {
                    Some((centers, bands)) => bucket_x(&scale, *bands, centers[i]),
                    None => geometry.stand(&scale, i),
                };
                let across = |width: f64| match align {
                    Align::Left => (0.0, width),
                    Align::Center => (-width / 2.0, width / 2.0),
                    Align::Right => (-width, 0.0),
                };
                let (x1, x2) = across(*width);
                let (s1, s2) = across(*full);
                let height = self.ascent + self.descent + (text.matches(LINE_SEP).count()) as f64 * crate::text::line_height(self.font_size);
                let (y1, y2) = match baseline {
                    Baseline::Top => (0.0, height),
                    Baseline::Middle => (-height / 2.0, height / 2.0),
                    Baseline::Bottom => (-height, 0.0),
                };
                let local = Bounds { x1, y1, x2, y2 }.transformed(&turn);
                let ink = Bounds {
                    x1: x + local.x1,
                    y1: offset + local.y1,
                    x2: x + local.x2,
                    y2: offset + local.y2,
                };
                PlacedLabel {
                    text: text.clone(),
                    x,
                    y: offset,
                    angle: self.tilt.angle,
                    align,
                    baseline,
                    ink,
                    space: vega_space(
                        (x + s1, x + s2),
                        (x, offset),
                        baseline,
                        self.font_size,
                        text.matches(LINE_SEP).count() + 1,
                        self.tilt.angle,
                    ),
                    visible: true,
                }
            })
            .collect();
        let labels = match self.parity.filter(|_| !self.tilt_fits || geometry.at_start) {
            Some(separation) => {
                let named: Vec<usize> = (0..labels.len()).filter(|&i| !labels[i].text.is_empty()).collect();
                let shown = parity_visible(&named.iter().map(|&i| labels[i].ink).collect::<Vec<_>>(), separation);
                let mut labels = labels;
                for (&i, shown) in named.iter().zip(shown) {
                    labels[i].visible = shown;
                }
                labels
            }
            None => labels,
        };
        let fitted_at = |l: &PlacedLabel| if geometry.lone_at_edge && labels.len() == 1 { -l.x } else { 0.0 };
        let gutter = labels.iter().fold(Insets::ZERO, |g, l| Insets {
            top: 0.0,
            right: g.right.max(l.space.x2 + fitted_at(l) - plot_width),
            bottom: g.bottom.max(l.space.y2),
            left: g.left.max(-(l.space.x1 + fitted_at(l))),
        });
        Placement { labels, gutter }
    }
}

/// A band axis as the plan lays it out: its labels, the face and title they hang with, and
/// how the band scale spreads over the plot.
pub struct BandPlan<'a> {
    pub axis: BandAxis,
    pub geometry: BandGeometry,
    pub book: &'a FontBook,
    pub title: Option<AxisTitle<'a>>,
    pub font: Font<'a>,
    /// Where the axis stands: below the plot, or beside it on a left axis or a right one whose labels
    /// start past the tick.
    pub side: Side,
    /// How far from the axis line a label's anchor hangs: below it, or off the plot's edge.
    pub offset: f64,
    /// A beside axis whose labels align on the plot's own side (`labels.align` the axis's side):
    /// each starts at the anchor, `offset` off the plot, and the labels' room is the offset alone
    /// (the measured gutter is baked into it, `horizontal.rs::cat_gutters`).
    pub flip: bool,
    /// A beside axis whose labels center on the gutter: half the widest label's width, the anchor standing that far plus the breathing room
    /// off the plot (`horizontal.rs`: `cat_center`).
    pub centered: Option<f64>,
    /// A turned title longer than the plot reaches past its ends into the fit: a plot's category axis does, a heatmap's grid axis does not.
    pub title_overhangs: bool,
    /// The bucket coordinate of each boundary tick between the periods the labels name, or under the labels that speak where
    /// the ladder skips bands.
    pub boundaries: Option<(Vec<f64>, bool)>,
    /// The axis group's crisp half pixel reaches the labels' ink on both sides (a band scale; a point scale's group carries none).
    pub crisp: bool,
    /// Some band is left unlabeled: nothing is printed for it.
    pub blanks: bool,
    /// The buckets a support strip opens a column on once a dated axis' labels thin from the bucket grain; `None` keeps every column.
    pub keep: Option<Vec<bool>>,
    /// Under period labels, the bucket coordinate each bucket's strip column stands on: the center of its label's period.
    pub column_centers: Option<Vec<Option<f64>>>,
    /// The title arrives wrapped at the panel's width, its lines joined by `\n`; any other title is one line.
    pub wraps_title: bool,
    /// A beside axis' names wider than the label limit, wrapped onto more rows: each wrapped plan with the height its rows
    /// need, tallest first. The axis stands as the first the plot's band step holds, and cuts the name on one row elsewhere.
    pub wrapped: Vec<(Box<BandPlan<'a>>, f64)>,
    /// The names the bands are called, before they wrap or are cut: what a cut label's hover reads.
    pub shown: Vec<String>,
    /// The width a name is cut at (`labels.max_width`).
    pub limit: f64,
    /// How a beside axis thins its labels; `None` draws every one.
    pub thin: Option<Thin>,
    /// A beside axis whose turned labels keep the plot's own side as their anchor, where any other takes the angle's
    /// (`heatmap/layout.rs`, `y_ink_align`).
    pub own_side: bool,
    /// `labels.visible: false` on an axis below or above the plot: the reach of the tick marks it keeps, which are all it takes
    /// room for, and its title stands past them.
    pub tick_reach: Option<f64>,
    /// A horizontal bar's base holds no row: the gutter is sized over the base's own categories, so the labels the layers
    /// name hang past the plot's edge unmeasured.
    pub unmeasured: bool,
}

impl<'a> BandPlan<'a> {
    /// The plan on a plot `height` tall: the most wrapped one whose rows a band step holds.
    pub fn at(&self, height: f64) -> &BandPlan<'a> {
        let count = self.axis.drawn.len();
        let holds = |need: f64| count < 2 || (self.geometry.center(count, 1, height) - self.geometry.center(count, 0, height)).abs() >= need;
        self.wrapped.iter().find(|(_, need)| holds(*need)).map_or(self, |(plan, _)| plan)
    }
}

impl BandPlan<'_> {
    /// The widest line of the axis title at Vega's shaped width, which takes no weight (`widest_title_line`): how far a turned title reaches along its axis.
    pub fn title_reach(&self) -> Result<f64, Diagnostic> {
        let Some(title) = self.title else { return Ok(0.0) };
        let unweighted = Font { weight: None, ..title.font };
        title.text.split('\n').try_fold(0.0_f64, |widest, line| self.book.run(line, &unweighted).map(|run| widest.max(run.advance))).map_err(diag::err_internal)
    }

    /// The x of each boundary tick on a plot `width` wide.
    pub fn boundary_xs(&self, width: f64) -> Option<Vec<f64>> {
        self.boundaries.as_ref().map(|(at, _)| self.axis.bucket_xs(&self.geometry, at, width))
    }

    /// Whether tick marks show at the boundaries (a bar's do; a line's or scatter's gridlines stand there bare).
    pub fn marks_boundaries(&self) -> bool {
        self.boundaries.as_ref().is_some_and(|(_, marks)| *marks)
    }

    /// `gutter` widened by the crisp half pixel where the axis group carries it, on a plot `width` wide.
    pub fn with_crisp(&self, gutter: Insets, width: f64) -> Insets {
        if !self.crisp {
            return gutter;
        }
        let (left, right) = self.crisp_overhang(width);
        Insets { left: gutter.left.max(left), right: gutter.right.max(right), ..gutter }
    }

    /// How far the labels' ink reaches past the left and right edges of a plot `width` wide as a padded plot counts it:
    /// each label's ink spans the axis group's crisp half pixel on both sides (`vertical.rs`, `x1 - 0.5`, `x2 + 0.5`).
    pub fn crisp_overhang(&self, width: f64) -> (f64, f64) {
        let labels = self.axis.place(&self.geometry, width).labels;
        let left = labels.iter().map(|label| CRISP - label.space.x1).fold(0.0, f64::max);
        let right = labels.iter().map(|label| label.space.x2 + CRISP - width).fold(0.0, f64::max);
        (left, right)
    }

    /// The axis on a plot of `plot`: the labels as value-axis rungs and the title beyond them, with the
    /// gutter the labels' room and the title's band make, as [`ValueAxis::place`] counts it.
    pub fn place(&self, plot: Size) -> Result<ValuePlacement, Diagnostic> {
        let this = self.at(plot.height);
        match this.side {
            Side::Bottom => this.place_below(plot, 0.0),
            Side::Top => this.place_above(plot),
            Side::Left | Side::Right | Side::RightAway => this.place_beside(plot, 0.0),
        }
    }

    /// A left or right axis: every label centered on its band's row and flat, the widest one (its full
    /// text capped at the limit) setting the gutter beside the plot, and the title turned past it. `thin`
    /// hides the labels its rows have no room for.
    fn place_beside(&self, plot: Size, clear: f64) -> Result<ValuePlacement, Diagnostic> {
        let left = self.side == Side::Left;
        let ends = self.side == Side::Right;
        // A plain right axis ends its labels at the gutter's far edge, past the widest label and the gutter pad
        // (`horizontal.rs`: `Side::Right`); one moved to the right by a reversed axis starts them past the tick.
        let count = self.axis.drawn.len();
        let angle = self.axis.angle();
        // A turned label anchors where Vega-Lite's default puts a label of its angle, unless it keeps the plot's own side.
        let turn = (angle != 0.0).then(|| tilted_y_anchor(angle.rem_euclid(360.0), left));
        let flat_align = if self.centered.is_some() { Align::Center } else if ends || left != self.flip { Align::Right } else { Align::Left };
        let (align, baseline) = match turn {
            Some((turned, baseline)) => (if self.own_side { flat_align } else { turned }, baseline),
            None => (flat_align, Baseline::Middle),
        };
        let shown = match self.thin {
            Some(thin) => thin.shown(self.axis.drawn.iter().enumerate().map(|(index, (text, advance, _))| (text.as_str(), *advance, self.geometry.center(count, index, plot.height))), self.axis.font_size, angle, align),
            None => vec![true; count],
        };
        let widest = if self.unmeasured { 0.0 } else { self.axis.drawn.iter().zip(&shown).filter(|(_, shown)| **shown).map(|((.., full), _)| *full).fold(0.0, f64::max) };
        let distance = if left {
            -(self.offset + clear)
        } else if let Some(half) = self.centered.filter(|_| ends) {
            plot.width + clear + self.axis.beside + half + RIGHT_GUTTER_PAD
        } else if ends {
            plot.width + clear + self.axis.beside + widest + RIGHT_GUTTER_PAD
        } else {
            plot.width + self.offset + clear
        };
        let height = self.axis.ascent + self.axis.descent;
        let rungs: Vec<PlacedRung> = self
            .axis
            .drawn
            .iter()
            .enumerate()
            .map(|(index, (text, advance, full))| {
                let y = self.geometry.center(self.axis.drawn.len(), index, plot.height);
                let across = |width: f64| match align {
                    Align::Left => (distance, distance + width),
                    Align::Right => (distance - width, distance),
                    Align::Center => (distance - width / 2.0, distance + width / 2.0),
                };
                let (ink, space) = if turn.is_some() {
                    let rows = text.matches(LINE_SEP).count();
                    let (x1, x2) = across(*advance);
                    (vega_turn(Bounds { x1, y1: y - height / 2.0, x2, y2: y + height / 2.0 + rows as f64 * crate::text::line_height(self.axis.font_size) }, angle, (distance, y)), vega_space(across(*full), (distance, y), baseline, self.axis.font_size, rows + 1, angle))
                } else {
                    let ink = if self.centered.is_some() { side_box(distance - advance / 2.0, false, y, *advance, height) } else { side_box(distance, ends || left != self.flip, y, *advance, height) };
                    (ink, vega_space((ink.x1, ink.x2), (distance, y), Baseline::Middle, self.axis.font_size, 1, 0.0))
                };
                PlacedRung { dx: 0.0, gap: 0.0,
                    value: index as f64,
                    text: text.clone(),
                    x: distance,
                    y,
                    align,
                    baseline,
                    visible: shown[index],
                    ink,
                    space,
                    width: ink.x2 - ink.x1,
                }
            })
            .collect();
        // A hidden axis has no label to end at the gutter's far edge: it reserves its block and offset alone.
        let turned_reach = rungs.iter().filter(|rung| rung.visible).map(|rung| if left { -rung.space.x1 } else { rung.space.x2 - plot.width }).fold(0.0_f64, f64::max);
        let reach = if turn.is_some() && !rungs.is_empty() { turned_reach } else { clear + if let Some(half) = self.centered { if ends { self.axis.beside + 2.0 * half + RIGHT_GUTTER_PAD } else { self.offset + half } } else if ends && self.axis.drawn.is_empty() { self.axis.beside + self.offset } else if ends { self.axis.beside + widest + RIGHT_GUTTER_PAD } else if self.flip { self.offset } else if self.axis.drawn.is_empty() { 0.0 } else { self.offset + widest } };
        let (mut top, mut bottom) = (0.0_f64, 0.0_f64);
        for rung in rungs.iter().filter(|rung| rung.visible) {
            top = top.max(-rung.space.y1);
            bottom = bottom.max(rung.space.y2 - plot.height);
        }
        let past = reach + side_title_band(self.title);
        // The fit reserves a turned title's own ink where it overhangs the plot's top and bottom (`horizontal.rs`: `cat_title_w`).
        let overhang = if self.title_overhangs { (self.title_reach()? - plot.height) / 2.0 } else { 0.0 };
        let (top, bottom) = (top.max(overhang), bottom.max(overhang));
        let gutter = if left { Insets { top, right: 0.0, bottom, left: past } } else { Insets { top, right: past, bottom, left: 0.0 } };
        let title = self
            .title
            .map(|title| place_rotated_title(self.book, title, plot, if left { -reach } else { plot.width + reach }, left))
            .transpose()?;
        Ok(ValuePlacement { rungs, gutter, title, ghost: None, mirror: Vec::new() })
    }

    /// The axis below a plot of `plot` with its labels moved `clear` further down, clear of the value labels hanging
    /// past the plot's bottom (`bar_labels::category_clearance`).
    pub fn place_cleared(&self, plot: Size, clear: f64) -> Result<ValuePlacement, Diagnostic> {
        let this = self.at(plot.height);
        match this.side {
            Side::Bottom => this.place_below(plot, clear),
            Side::Top => this.place_above(plot),
            Side::Left => this.place_beside(plot, clear),
            Side::Right | Side::RightAway => Err(diag::err_internal("only a band axis below or left of the plot clears value labels")),
        }
    }

    /// The axis above a plot of `plot`: the one top-edge placement law of a band axis (`BandXAxis::nodes`, `XEdge::Top`).
    /// Each label's anchor stands `offset` above the plot, anchored as Vega-Lite anchors a label of its angle on a top axis
    /// (`vl_x_label_anchor`); a flat label's box ends on it (its baseline `bottom`, a dated label's first row stacked above the
    /// second), a turned one reaches up from it. The ticks rise from the plot's top edge. A flat title stands past the labels'
    /// rows, a turned one past the widest turned ink (`axisTitleLayout`, `cat_title_reach`).
    pub fn place_above(&self, plot: Size) -> Result<ValuePlacement, Diagnostic> {
        let placed = self.axis.place_on(&self.geometry, plot.width, true);
        let anchor = -self.offset;
        let rungs: Vec<PlacedRung> = placed
            .labels
            .iter()
            .enumerate()
            .map(|(index, label)| PlacedRung { dx: 0.0, gap: 0.0,
                value: index as f64,
                text: label.text.clone(),
                x: label.x,
                y: anchor,
                align: label.align,
                baseline: label.baseline,
                visible: label.visible,
                ink: label.ink,
                space: label.space,
                width: label.ink.x2 - label.ink.x1,
            })
            .collect();
        let reach = rungs.iter().map(|r| -r.space.y1).fold(0.0_f64, f64::max);
        let label_baseline = (!rungs.is_empty()).then(|| match self.title {
            // The title clears every row the labels paint, standing above the topmost.
            _ if self.axis.angle() == 0.0 => (anchor - (self.axis.rows() - 1) as f64 * crate::text::line_height(self.font.size), self.font.size),
            // Turned labels set the title by the reach of their ink past the anchor, and its baseline's shift.
            Some(title) => (-reach + self.font.size + vega_baseline(0.0, Baseline::Bottom, title.font.size), self.font.size),
            None => (-reach, self.font.size),
        });
        let ticks = self.tick_reach.unwrap_or(0.0);
        let title = self.title.map(|title| place_across_title(self.book, title, plot, label_baseline, ticks, (false, self.wraps_title))).transpose()?;
        let band = self.title.map_or(0.0, |title| title.padding + vega_line(0.0, Baseline::Top, title.font.size).1);
        let gutter = Insets { top: reach + ticks + band, bottom: 0.0, ..placed.gutter };
        Ok(ValuePlacement { rungs, gutter, title, ghost: None, mirror: Vec::new() })
    }

    fn place_below(&self, plot: Size, clear: f64) -> Result<ValuePlacement, Diagnostic> {
        self.place_below_of(&self.axis, plot, clear)
    }

    /// How far below a plot the axis reaches with its labels hung flat: Vega's legend layout clears the axis at this
    /// reach even where the labels turn (`xBounds`/`yBounds` take the unturned label row).
    pub fn flat_gutter(&self, plot: Size, clear: f64) -> Result<Insets, Diagnostic> {
        if self.side != Side::Bottom || self.axis.angle() == 0.0 {
            return Ok(self.place_cleared(plot, clear)?.gutter);
        }
        Ok(self.place_below_of(&self.axis.flat(), plot, clear)?.gutter)
    }

    fn place_below_of(&self, axis: &BandAxis, plot: Size, clear: f64) -> Result<ValuePlacement, Diagnostic> {
        let placed = axis.place(&self.geometry, plot.width);
        let anchor = plot.height + self.offset + clear;
        let rungs: Vec<PlacedRung> = placed
            .labels
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let shift = |b: Bounds| Bounds { x1: b.x1, y1: b.y1 + plot.height + clear, x2: b.x2, y2: b.y2 + plot.height + clear };
                PlacedRung { dx: 0.0, gap: 0.0,
                    value: index as f64,
                    text: label.text.clone(),
                    x: label.x,
                    y: anchor,
                    align: label.align,
                    baseline: label.baseline,
                    visible: label.visible,
                    ink: shift(label.ink),
                    space: shift(label.space),
                    width: label.ink.x2 - label.ink.x1,
                }
            })
            .collect();
        // Turned labels set the title by the reach of their ink below the anchor (`axisTitleLayout`),
        // flat ones by their row: the title's baseline sits `label size + padding` past `at`.
        let label_baseline = (!rungs.is_empty() && self.tick_reach.is_none()).then(|| {
            if axis.angle() == 0.0 {
                // The title clears every row the labels paint (`axis_title_flat`).
                let rows_below = (axis.rows() - 1) as f64 * crate::text::line_height(self.font.size);
                return (vega_baseline(anchor, Baseline::Top, self.font.size) + rows_below, self.font.size);
            }
            let reach = rungs.iter().map(|r| r.space.y2).fold(anchor, f64::max) - anchor;
            let title_rise = self.title.map_or(0.0, |title| vega_baseline(0.0, Baseline::Top, title.font.size));
            (anchor + reach + title_rise - self.font.size, self.font.size)
        });
        // An axis over no value at all measures no label, and Vega stands its title one pixel further off the plot.
        let bare = if rungs.is_empty() && self.tick_reach.is_none() { 1.0 } else { 0.0 };
        let ticks = self.tick_reach.unwrap_or(0.0);
        let mut title = self.title.map(|title| place_across_title(self.book, title, plot, label_baseline, ticks, (true, self.wraps_title))).transpose()?;
        if let Some(title) = &mut title {
            title.y += bare;
        }
        let band = self.title.map_or(0.0, |title| bare + title.padding + vega_line(0.0, Baseline::Top, title.font.size).1 + crate::chrome::axis_title::extra_title_lines(title.text, title.font.size));
        // An axis that keeps its ticks alone reserves no room for its labels, painted or not.
        let reach = if self.tick_reach.is_some() { plot.height } else { rungs.iter().map(|r| r.space.y2).fold(plot.height, f64::max) } + ticks;
        let gutter = Insets { bottom: reach - plot.height + band, ..placed.gutter };
        Ok(ValuePlacement { rungs, gutter, title, ghost: None, mirror: Vec::new() })
    }
}
